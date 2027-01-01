#!/usr/bin/env python3
"""Runs the executable tests of rust-lang/rust's tests/ui with the GPU backend.

Usage: python tests/ui.py [--jobs N] [--shard I/N] [--optimize] [--suite NAME] [filter...]
       python tests/ui.py --report results.json...
Fetch the tests first with scripts/fetch-rust-tests.sh.

Covers tests marked run-pass, run-fail or run-crash. When the GPU build misbehaves, the same test
is repeated with LLVM and identical flags. If that fails too, this runner is to blame,
and the test is reported as "no baseline" rather than as a backend failure.
"""
import argparse, collections, concurrent.futures as cf, ctypes, difflib, json, os, re, shutil, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
UI = ROOT / ".toolchain/rust/tests/ui"
SRC_BASE = UI
OUT = ROOT / "target/ui"
PLATFORM = {"x86_64", "64bit", "nightly", "endian-little"}
if os.name == "nt":
    DLL = ROOT / "target/debug/rustc_codegen_gpu.dll"
    DYLIB = ("", ".dll")
    PLATFORM |= {"windows", "msvc", "windows-msvc", "x86_64-pc-windows-msvc"}
else:
    DLL = ROOT / "target/debug/librustc_codegen_gpu.so"
    DYLIB = ("lib", ".so")
    PLATFORM |= {"linux", "unix", "gnu", "elf", "x86_64-unknown-linux-gnu"}
EXTRA = []
UNSTABLE = ["-Zunstable-options"]
# Tests of behaviour that Rust does not promise and that depends on LLVM, or that LLVM fails at random.
# Keep the reasons specific.
EXCLUDED = {
    "consts/chained-constants-stackoverflow.rs": "rustc reports overflowing queries at random, also with LLVM",
    "statics/const_generics.rs#opt": "expects LLVM's -O to lose track of an address; the test says this is not guaranteed",
}
DIRECTIVE = re.compile(r"^\s*//@\s*(?:\[([^\]]*)\]\s*)?([A-Za-z0-9_-]+)(?:\s*:\s*|\s+|$)(.*)$")


def directives(path, rev=None):
    out = collections.defaultdict(list)
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        m = DIRECTIVE.match(line)
        if m and (m[1] is None or rev in [r.strip() for r in m[1].split(",")]):
            out[m[2]].append(m[3].strip())
    return out


def skip_reason(name, d):
    if name in EXCLUDED:
        return EXCLUDED[name]
    if "known-bug" in d:
        return "known-bug: asserts the wrong behaviour of an existing compiler bug"
    if any(n.startswith("needs-sanitizer") for n in d):
        return "needs-sanitizer: instrumentation done by LLVM"
    for name in d:
        if name.startswith("only-") and name[5:] not in PLATFORM:
            return name
        if name in ("ignore-test", "ignore-auxiliary") or name.startswith("ignore-") and name[7:] in PLATFORM:
            return name
    if any("gpu" not in v for v in d["needs-backends"]):
        return "needs-backends: " + d["needs-backends"][0]
    if "llvm" in d["ignore-backends"]:
        return "ignore-backends: llvm, so there is nothing to compare with"
    return None


def common_flags(d):
    # What a test itself asks for comes later and wins.
    flags = list(EXTRA)
    for e in d["edition"]:
        flags += ["--edition", re.match(r"\d+", e)[0]]
    for f in d["compile-flags"]:
        flags += f.replace("{{src-base}}", str(SRC_BASE)).split()
    return flags


def run(cmd, env, cwd, timeout, **options):
    try:
        p = subprocess.run([str(c) for c in cmd], env=env, cwd=cwd, timeout=timeout, stdin=subprocess.DEVNULL, capture_output=True, **options)
        return p.returncode & 0xFFFFFFFF, p.stdout.decode("utf-8", "replace"), p.stderr.decode("utf-8", "replace")
    except subprocess.TimeoutExpired:
        return "timeout", "", ""


def build(src, rev, d, dest, gpu, env, test_dir, aux_name=None, extra=(), out=None):
    """Compiles one crate and, first, its auxiliary crates. Returns (code, stderr). The output of the
    compiler for the crate itself is added to the list `out`."""
    dest.mkdir(parents=True, exist_ok=True)
    externs = []
    auxes = [(a, None, False) for a in d["aux-build"]] + [(a, "", True) for a in d["proc-macro"]]
    auxes += [(a.split("=", 1)[1], a.split("=", 1)[0], False) for a in d["aux-crate"]]
    for rel, name, pm in auxes:
        name, _ = (name, None) if name is None else (name.split(":")[-1], None)
        found = [p for b in (src.parent, test_dir, *src.parents) if (p := b / "auxiliary" / rel).is_file()]
        if not found:
            return 1, f"runner: auxiliary file {rel} not found"
        ad = directives(found[0], rev)
        text = found[0].read_text(encoding="utf-8", errors="replace")
        pm = pm or bool(re.search(r'crate_type\s*=\s*"proc-macro"', text))
        crate = found[0].stem.replace("-", "_")
        code, err = build(found[0], rev, ad, dest, gpu and not pm, env, test_dir, "proc-macro" if pm else "lib")
        if code != 0:
            return code, err
        if name is not None:
            m = re.search(r'#!\[crate_name\s*=\s*"([^"]+)"', text)
            externs += ["--extern", f"{name or crate}={dest / ((DYLIB[0] if pm else 'lib') + (m[1] if m else crate) + (DYLIB[1] if pm else '.rlib'))}"]
    cmd = ["rustc", src, "-L", dest, "-L", OUT / "native", "-L", f"dependency={LIBC.parent}", "-Cdebuginfo=0", *UNSTABLE, "-Ainternal_features", "-Aunused", "-Aincomplete_features"]
    if rev:
        cfg = rev.replace("-", "_")
        cmd += ["--cfg", cfg, f"--check-cfg=cfg(test,FALSE,{cfg})"]
    cmd += common_flags(d) + externs + list(extra)
    if "extern crate libc" in src.read_text(encoding="utf-8", errors="replace"):
        cmd += ["--extern", f"libc={LIBC}"]
        if LIBC.with_suffix(".rmeta").exists():  # the rlib may hold only a stub of the metadata
            cmd += ["--extern", f"libc={LIBC.with_suffix('.rmeta')}"]
    if aux_name:
        cmd += ["--out-dir", dest, "--crate-type", aux_name]
        if aux_name == "proc-macro":
            cmd += ["--extern", "proc_macro"]
    else:
        cmd += ["-o", dest / "a.exe"]
    if gpu:
        cmd.append(f"-Zcodegen-backend={DLL}")
    env = dict(env, **dict(v.split("=", 1) for v in d["rustc-env"] if "=" in v))
    code, text, err = run(cmd, env, ROOT / ".toolchain/rust", 180)
    if out is not None:
        out.append(text)
    return code, err


def attempt(src, rev, d, dest, gpu, env):
    code, err = build(src, rev, d, dest, gpu, env, src.parent)
    if code != 0:
        return {"stage": "compile", "code": code, "err": err}
    env = dict(env, **dict(v.split("=", 1) for v in d["exec-env"] if "=" in v))
    if UI.name == "ui-fulldeps":  # the compiler's own libraries
        path, libs = ("PATH", "bin") if os.name == "nt" else ("LD_LIBRARY_PATH", "lib")
        env[path] = os.pathsep.join(filter(None, [os.path.join(SYSROOT, libs), env.get(path)]))
    args = " ".join(d["run-flags"]).split()
    code, out, err = run([dest / "a.exe", *args], env, dest, 60)
    return {"stage": "run", "code": code, "out": out, "err": err}


def normal(out):
    out = re.sub(r"(thread '[^']*') \(\d+\)", r"\1", out)
    return re.sub(r"finished in [\d.]+s", "finished in $TIME", out)


def reasons(r):
    err = r["err"]
    if r["stage"] == "run":
        code = r["code"]
        if isinstance(code, int):
            code = f"signal {2**32 - code}" if code > 2**32 - 65 else hex(code)
        return [f"runs, but wrong result (exit {code})"]
    if found := set(re.findall(r"does not support (.+?) yet", err)):
        return sorted(found)
    if m := re.search(r"panicked at ([^\n]+)\n([^\n]*)", err):
        return [f"backend panic: {m[1].split('compiler')[-1]} {m[2][:110]}"]
    m = re.search(r"^(?:error[^\n]*|runner:[^\n]*)", err, re.M)
    line = m[0] if m else f"compiler exit {r['code']}"
    if "linking with" in line:
        syms = re.findall(r"unresolved external symbol (\S+)", err)
        line = "link error: " + (syms[0] if syms else (re.findall(r"LNK\d+[^\n]*", err) or ["?"])[0])[:110]
    return [line[:160]]


def one(job):
    src, rev = job
    name = src.relative_to(UI).as_posix() + (f"#{rev}" if rev else "")
    d = directives(src, rev)
    if "main" not in src.read_text(encoding="utf-8", errors="replace"):
        return name, "skipped", ["module of another test, not a program"]
    if s := skip_reason(name, d):
        return name, "skipped", [s]
    env = {k: v for k, v in os.environ.items() if not k.startswith("RUST_")}
    env.update(RUSTUP_TOOLCHAIN=CHANNEL)
    work = OUT / "work" / re.sub(r"[^A-Za-z0-9]+", "-", name)
    shutil.rmtree(work, ignore_errors=True)
    gpu = attempt(src, rev, d, work / "gpu", True, env)
    ran = gpu["stage"] == "run"
    if ran and gpu["code"] == 0 and "run-pass" in d and "check-run-results" not in d:
        shutil.rmtree(work, ignore_errors=True)
        return name, "pass", []
    llvm = attempt(src, rev, d, work / "llvm", False, env)
    if llvm["stage"] == "compile" or "run-pass" in d and llvm["code"] != 0:
        shutil.rmtree(work, ignore_errors=True)
        return name, "no baseline", reasons(llvm)
    same = ran and gpu["code"] == llvm["code"] and ("check-run-results" not in d or normal(gpu["out"]) == normal(llvm["out"]))
    if same:
        shutil.rmtree(work, ignore_errors=True)
        return name, "pass", []
    (work / "gpu.log").write_text(gpu["err"], encoding="utf-8")
    detail = gpu["err"][-1500:]
    if ran:
        detail += "\n".join(difflib.unified_diff(normal(llvm.get("out", "")).splitlines(), normal(gpu["out"]).splitlines(), "llvm", "gpu", "", "", 1, ""))[:1500]
    return name, "fail", reasons(gpu), detail


def report(results):
    count = collections.Counter(r[1] for r in results)
    judged = count["pass"] + count["fail"]
    print(f"\n{count['pass']} of {judged} pass ({100 * count['pass'] / max(judged, 1):.1f}%); "
          f"{count['skipped']} skipped for this platform, {count['no baseline']} without a working LLVM baseline")
    for status in ("fail", "no baseline", "skipped"):
        rs = [r for r in results if r[1] == status]
        every = collections.Counter(x for r in rs for x in r[2])
        sole = collections.Counter(r[2][0] for r in rs if len(r[2]) == 1)
        print(f"\n{status}: tests affected / affected by this alone / reason")
        for reason, c in every.most_common(60 if status == "fail" else 20):
            print(f"{c:6}{sole[reason]:6}  {reason}")
    return 1 if count["fail"] else 0


def prepare():
    """Settings and libraries that all tests need."""
    global CHANNEL, LIBC, SYSROOT
    CHANNEL = re.search(r'channel = "([^"]+)"', (ROOT / "rust-toolchain.toml").read_text())[1]
    SYSROOT = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True, check=True, cwd=ROOT).stdout.strip()
    if os.name == "nt":
        ctypes.windll.kernel32.SetErrorMode(0x8003)  # crashing tests must not open dialogs
    (OUT / "native").mkdir(parents=True, exist_ok=True)
    # A package that builds the C library that the tests call, and the libc crate that many of them
    # use, of which rustup's toolchains contain only a stub.
    proj = OUT / "libc"
    (proj / "src").mkdir(parents=True, exist_ok=True)
    (proj / "Cargo.toml").write_text('[package]\nname = "uses-libc"\nedition = "2021"\n[dependencies]\nlibc = "0.2"\n[build-dependencies]\ncc = "1"\n[workspace]\n')
    (proj / "src/lib.rs").write_text("pub use libc;\n")
    helpers = (ROOT / ".toolchain/rust/tests/auxiliary/rust_test_helpers.c").as_posix()
    (proj / "build.rs").write_text('fn main() { cc::Build::new().file("%s").opt_level(1).warnings(false).out_dir("%s").compile("rust_test_helpers"); }' % (helpers, (OUT / "native").as_posix()))
    subprocess.run(["cargo", "build", "-q", "--manifest-path", proj / "Cargo.toml", "--target-dir", proj / "target"], check=True)
    LIBC = max((proj / "target").rglob("liblibc-*.rlib"), key=lambda p: p.stat().st_mtime)


def main():
    global OUT, EXTRA, UI, SRC_BASE
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--jobs", type=int, default=6)
    ap.add_argument("--shard", default="1/1", help="I/N: run every Nth test, starting at the Ith")
    ap.add_argument("--report", action="store_true", help="summarize result files instead of running tests")
    ap.add_argument("--optimize", action="store_true", help="build with -Copt-level=2, still with debug assertions")
    ap.add_argument("--suite", default="ui", help="ui, or ui-fulldeps: programs that use the compiler as a library")
    ap.add_argument("filter", nargs="*")
    a = ap.parse_args()
    if a.report:
        return report([r for f in a.filter for r in json.loads(Path(f).read_text())])
    UI = SRC_BASE = UI.parent / a.suite
    if a.optimize:
        OUT = ROOT / "target/ui-opt"
        EXTRA = ["-Copt-level=2", "-Cdebug-assertions=on"]
    prepare()
    jobs = []
    for p in sorted(UI.rglob("*.rs")):
        if "auxiliary" in p.parts or a.filter and not any(f in p.as_posix() for f in a.filter):
            continue
        if not re.search(r"^\s*//@.*\brun-(pass|fail|crash)\b", p.read_text(encoding="utf-8", errors="replace"), re.M):
            continue
        for rev in " ".join(directives(p)["revisions"]).split() or [None]:
            if directives(p, rev).keys() & {"run-pass", "run-fail", "run-crash"}:
                jobs.append((p, rev))
    i, n = map(int, a.shard.split("/"))
    jobs = jobs[i - 1 :: n]
    results = []
    with cf.ThreadPoolExecutor(a.jobs) as pool:
        for k, r in enumerate(pool.map(one, jobs), 1):
            results.append(r)
            if k % 250 == 0:
                print(f"{k}/{len(jobs)}", flush=True)
    (OUT / "results.json").write_text(json.dumps(results, indent=1))
    return report(results)

if __name__ == "__main__":
    sys.exit(main())
