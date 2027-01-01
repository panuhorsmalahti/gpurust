"""Runs rust-lang/rust's tests/debuginfo with the GPU backend.

Usage: python tests/debuginfo.py [--jobs N] [--gdb PATH] [filter...]
Fetch the tests first with scripts/fetch-rust-tests.sh.

Each test is a program with commands for a debugger and what it should print. This needs GDB, and
drives it in the same way as rustc's own test runner. A test that fails is repeated with LLVM, like in
tests/ui.py.
"""
import argparse, collections, concurrent.futures as cf, os, re, shutil, subprocess, sys, threading, time
from pathlib import Path
import ui

TESTS = ui.ROOT / ".toolchain/rust/tests/debuginfo"
ETC = ui.ROOT / ".toolchain/rust/src/etc"
GDB = "gdb"
VERSION = (0, 0)
EXTRA_STOP = "expects a second stop in a println!, which comes from how LLVM orders blocks"
EXCLUDED = {
    "macro-stepping.rs#opt-level-0": EXTRA_STOP,
    "macro-stepping.rs#maximally-steppable": EXTRA_STOP,
    "opt/dead_refs.rs": "variables in optimized builds are not described",
}


def version(s):
    return tuple(map(int, (re.findall(r"\d+", s) + ["0"])[:2]))


def skip_reason(name, d):
    if "ignore-gdb" in d or any(k.startswith("only-") and k[5:] in ("cdb", "lldb") for k in d):
        return "for another debugger"
    for v in d["min-gdb-version"]:
        if VERSION < version(v):
            return f"needs GDB {v}"
    for v in d["ignore-gdb-version"]:
        first, _, last = v.partition(" - ")
        if version(first) <= VERSION <= version(last or first):
            return f"not for GDB {v}"
    return EXCLUDED.get(name) or ui.skip_reason(name, d)


def parse(src, rev):
    """Lines with breakpoints, commands, and expected output."""
    breaks, commands, checks = [], [], []
    for n, line in enumerate(src.read_text(encoding="utf-8").splitlines(), 1):
        if "#break" in line:
            breaks.append(n)
            continue
        m = re.match(r"\s*//@\s*(?:\[([^\]]*)\]\s*)?gdb-(command|check|repr):\s*(.*)$", line)
        if not m or m[1] and rev not in [r.strip() for r in m[1].split(",")]:
            continue
        if m[2] == "check":
            checks.append((n, m[3]))
        elif m[2] == "command":
            commands.append(m[3])
        else:
            commands.append(f"repr {m[3]}")
            checks.append((n, f"{m[3]}: Ok"))
    return breaks, commands, checks


def matches(line, check):
    line, check = line.strip(), check.strip()
    parts = [p for p in check.split("[...]") if p]
    for k, p in enumerate(parts):
        at = line.find(p)
        if at < 0:
            return False
        line = line[at + len(p):]
    return not parts or check.endswith("[...]") or not line


def missing(checks, out):
    lines, at, bad = out.splitlines(), 0, []
    for n, c in checks:
        found = next((k for k in range(at, len(lines)) if matches(lines[k], c)), None)
        if found is None:
            bad.append(f"line {n}: {c}")
        else:
            at = found
    return bad


def limit():
    """Wrong debug info can make GDB read a list of any length."""
    import resource
    os.setsid()
    resource.setrlimit(resource.RLIMIT_AS, (3 << 30, 3 << 30))


def attempt(src, rev, d, work, gpu, env):
    shutil.rmtree(work, ignore_errors=True)
    code, err = ui.build(src, rev, d, work, gpu, env, src.parent)
    if code != 0:
        return f"compiler exit {code}", err
    breaks, commands, checks = parse(src, rev)
    script = ["py import debugger_tester", "set charset UTF-8", "show version"]
    if "disable-gdb-pretty-printers" not in d:
        script += [f"add-auto-load-safe-path {ETC}", f"add-auto-load-safe-path {work}"]
    script += ["set print pretty off", f"directory {ETC}", f"file {work / 'a.exe'}", "set language rust"]
    script += [f"break '{src.name}':{n}" for n in breaks] + commands + ["", "repr_finalize", "", "quit", ""]
    (work / "script").write_text("\n".join(script))
    env = dict(env, PYTHONPATH=str(ETC), DEBUGGER_TESTER_DEBUGGER="gdb", DEBUGGER_TESTER_BLESS_TEST_DATA="0",
               DEBUGGER_TESTER_TARGET_TRIPLE="x86_64-unknown-linux-gnu",
               DEBUGGER_TESTER_INPUT_DATA_PATH=str(src.parent / "gdb_input/x86_64-unknown-linux-gnu.json"))
    code, out, err = ui.run([GDB, "-quiet", "-batch", "-nx", f"-command={work / 'script'}"], env, work, 60, preexec_fn=limit)
    (work / "log").write_text(out + "\n--- stderr\n" + err)
    out = out.partition('Type "apropos word" to search for commands related to "word".\n')[2]
    if code != 0:
        return f"GDB exit {code}", "\n".join(out.splitlines()[-8:] + err.splitlines()[-4:])
    bad = missing(checks, out)
    return (f"{len(bad)} of {len(checks)} checks", "\n".join(bad[:3] + ["output:"] + out.splitlines())) if bad else (None, "")


RUNNING = set()


def watch():
    while True:
        time.sleep(10)
        free = re.search(r"MemAvailable:\s*(\d+)", Path("/proc/meminfo").read_text())[1]
        print(f"{int(free) >> 10} MB free, running {sorted(RUNNING)}", flush=True)


def one(job):
    RUNNING.add(job)
    try:
        return test(job)
    finally:
        RUNNING.discard(job)


def test(job):
    src, rev = job
    name = src.relative_to(TESTS).as_posix() + (f"#{rev}" if rev else "")
    d = ui.directives(src, rev)
    if s := skip_reason(name, d):
        return name, "skipped", s, ""
    env = {k: v for k, v in os.environ.items() if not k.startswith("RUST_")}
    env.update(RUSTUP_TOOLCHAIN=ui.CHANNEL)
    work = ui.OUT / "debuginfo" / re.sub(r"[^A-Za-z0-9]+", "-", name)
    bad, err = attempt(src, rev, d, work / "gpu", True, env)
    if "should-fail" in d:
        return name, "pass" if bad else "fail", "should fail, but does not", err
    if bad and (theirs := attempt(src, rev, d, work / "llvm", False, env))[0]:
        return name, "no baseline", theirs[0], theirs[1]
    return name, "fail" if bad else "pass", bad or "", err


def main():
    global GDB, VERSION
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--jobs", type=int, default=6)
    ap.add_argument("--gdb", default="gdb")
    ap.add_argument("--lines", type=int, default=12, help="how much to show of each failure")
    ap.add_argument("filter", nargs="*")
    a = ap.parse_args()
    GDB = a.gdb
    shown = subprocess.run([GDB, "--version"], capture_output=True, text=True, check=True).stdout.splitlines()[0]
    VERSION = version(shown.rsplit(" ", 1)[-1])
    print(shown)
    ui.prepare()
    ui.SRC_BASE = TESTS
    jobs = []
    for p in sorted(TESTS.rglob("*.rs")):
        if "auxiliary" in p.parts or a.filter and not any(f in p.as_posix() for f in a.filter):
            continue
        jobs += [(p, rev) for rev in " ".join(ui.directives(p)["revisions"]).split() or [None]]
    threading.Thread(target=watch, daemon=True).start()
    with cf.ThreadPoolExecutor(a.jobs) as pool:
        results = []
        for r in pool.map(one, jobs):
            results.append(r)
            name, status, why, err = r
            if status in ("fail", "no baseline"):
                print(f"{status}: {name}: {why}\n" + "\n".join("    " + l[:300] for l in err.splitlines()[:a.lines if status == "fail" else 4]), flush=True)
    count = collections.Counter(r[1] for r in results)
    for why, n in collections.Counter(r[2] for r in results if r[1] == "skipped").most_common():
        print(f"skipped {n}: {why}")
    print(f"{count['pass']} of {count['pass'] + count['fail']} pass; {count['skipped']} skipped, {count['no baseline']} without a working LLVM baseline")
    return 1 if count["fail"] else 0


if __name__ == "__main__":
    sys.exit(main())
