"""Runs rust-lang/rust's tests/coverage and tests/coverage-run-rustdoc with the GPU backend.

Usage: python tests/coverage.py [--jobs N] [filter...]
Fetch the tests first with scripts/fetch-rust-tests.sh.

Each test is a program. Its counters, as llvm-cov shows them next to the source code, must match the
report in the test's .coverage file. A test that fails is repeated with LLVM, like in tests/ui.py.
"""
import argparse, collections, concurrent.futures as cf, difflib, os, re, shutil, subprocess, sys
from pathlib import Path
import ui

TESTS = ui.ROOT / ".toolchain/rust/tests"
SUITES = ["coverage", "coverage-run-rustdoc"]
EXE = ".exe" if os.name == "nt" else ""
# What compiletest's own demangler does.
DEMANGLER = """fn main() {
    for line in std::io::stdin().lines() { println!("{:#}", rustc_demangle::demangle(&line.unwrap())) }
}
"""


def prepare():
    global TOOLS, DEMANGLE
    ui.EXTRA = ["-Cinstrument-coverage", "-Copt-level=2"]
    ui.SRC_BASE = TESTS / "coverage"
    ui.prepare()
    host = re.search(r"host: (\S+)", subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True, cwd=ui.ROOT).stdout)[1]
    TOOLS = Path(ui.SYSROOT) / "lib/rustlib" / host / "bin"
    proj = ui.OUT / "demangle"
    (proj / "src").mkdir(parents=True, exist_ok=True)
    (proj / "Cargo.toml").write_text('[package]\nname = "demangle"\nedition = "2024"\n[dependencies]\nrustc-demangle = "0.1.28"\n[workspace]\n')
    (proj / "src/main.rs").write_text(DEMANGLER)
    subprocess.run(["cargo", "build", "-q", "--manifest-path", proj / "Cargo.toml", "--target-dir", proj / "target"], check=True)
    DEMANGLE = proj / f"target/debug/demangle{EXE}"


def normal(text, src):
    """Without line numbers, and in an order that does not depend on the compiler."""
    text = text.replace("\r\n", "\n").replace(str(src.parent), "$DIR").replace("\\", "/")
    text = re.sub(r"^((?:  \|)*) *[0-9]+\|", r"\1   LL|", text, flags=re.M)
    text = re.sub(r"^((?:  \|)+  Branch \()[0-9]+:", r"\1LL:", text, flags=re.M)
    files = text.split("\n\n")
    text = "\n\n".join(sorted(f.strip("\n") for f in files if f.strip("\n")))
    out, views = [], []
    for line in text.split("\n") + [""]:
        if line.startswith("  ------------------"):
            views.append([line])
        elif line.startswith("  |") and views:
            views[-1].append(line)
        else:
            # The last one is only the line at the end.
            out += [l for v in sorted(views[:-1]) + views[-1:] for l in v] + [line]
            views = []
    return "\n".join(out).strip("\n")


def attempt(src, rev, d, work, gpu, env):
    """Error, details"""
    shutil.rmtree(work, ignore_errors=True)
    code, err = ui.build(src, rev, d, work, gpu, env, src.parent)
    if code != 0:
        return f"compiler exit {code}", err
    program, profiles = work / "a.exe", [work / "default.profraw"]
    code, _, err = ui.run([program], dict(env, LLVM_PROFILE_FILE=str(profiles[0])), work, 60)
    want = int(d["failure-status"][0]) if d["failure-status"] else 0
    if code != want:
        return f"exit {code}", err
    programs = [program]
    if src.parent.name == "coverage-run-rustdoc":
        raw, bins = work / "doc_profraws", work / "doc_bins"
        cmd = ["rustdoc", "--test", "-Cinstrument-coverage", "--crate-name", "workaround_for_79771", "-Zunstable-options", "--persist-doctests", bins, "-L", work]
        cmd += [a for a in ui.common_flags(d) if a != "-Cinstrument-coverage"] + [src] + ([f"-Zcodegen-backend={ui.DLL}"] if gpu else [])
        code, out, err = ui.run(cmd, dict(env, LLVM_PROFILE_FILE=str(raw / "%p-%m.profraw")), ui.ROOT / ".toolchain/rust", 180)
        if code != 0:
            return f"rustdoc exit {code}", out + err
        profiles += raw.glob("*.profraw")
        programs += [p for p in bins.rglob("*") if p.is_file() and p.suffix == EXE]
    code, _, err = ui.run([TOOLS / f"llvm-profdata{EXE}", "merge", "--sparse", "--output", work / "default.profdata", *profiles], env, work, 60)
    if code != 0:
        return "llvm-profdata fails", err
    cmd = [TOOLS / f"llvm-cov{EXE}", "show", "--format=text", "--show-line-counts-or-regions", "--Xdemangler", DEMANGLE, "--instr-profile", work / "default.profdata"]
    cmd += [x for p in programs for x in ("--object", p)] + " ".join(d["llvm-cov-flags"]).split()
    code, out, err = ui.run(cmd, env, work, 60)
    if code != 0:
        return "llvm-cov fails", err
    expected = src.with_name(f"{src.stem}.{rev}.coverage")
    if not expected.exists():
        expected = src.with_suffix(".coverage")
    # There is no file if llvm-cov has nothing to show, as when it cannot find the source code.
    want = expected.read_text(encoding="utf-8") if expected.exists() else ""
    a, b = normal(want, src), normal(out, src)
    if a != b:
        return "another report", "\n".join(difflib.unified_diff(a.split("\n"), b.split("\n"), "expected", "actual", "", "", 1, ""))
    return None, ""


def one(job):
    src, rev = job
    name = src.relative_to(TESTS).as_posix() + (f"#{rev}" if rev else "")
    d = ui.directives(src, rev)
    if "ignore-coverage-run" in d:
        return name, "skipped", "ignore-coverage-run", ""
    if s := ui.skip_reason(name, d):
        return name, "skipped", s, ""
    env = {k: v for k, v in os.environ.items() if not k.startswith("RUST_")}
    env.update(RUSTUP_TOOLCHAIN=ui.CHANNEL)
    work = ui.OUT / "coverage" / re.sub(r"[^A-Za-z0-9]+", "-", name)
    bad, err = attempt(src, rev, d, work / "gpu", True, env)
    if bad and (theirs := attempt(src, rev, d, work / "llvm", False, env))[0]:
        return name, "no baseline", theirs[0], theirs[1]
    if not bad:
        shutil.rmtree(work, ignore_errors=True)
    return name, "fail" if bad else "pass", bad or "", err


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--jobs", type=int, default=6)
    ap.add_argument("--lines", type=int, default=12, help="how much to show of each failure")
    ap.add_argument("filter", nargs="*")
    a = ap.parse_args()
    prepare()
    files = [p for s in SUITES for p in sorted((TESTS / s).rglob("*.rs")) if "auxiliary" not in p.parts]
    jobs = [(p, r) for p in files if not a.filter or any(f in p.as_posix() for f in a.filter) for r in " ".join(ui.directives(p)["revisions"]).split() or [None]]
    with cf.ThreadPoolExecutor(a.jobs) as pool:
        results = list(pool.map(one, jobs))
    for name, status, why, err in results:
        if status in ("fail", "no baseline"):
            print(f"{status}: {name}: {why}\n" + "\n".join("    " + l[:200] for l in err.splitlines()[:a.lines]))
    for why, n in collections.Counter(r[2] for r in results if r[1] == "skipped").most_common():
        print(f"skipped {n}: {why}")
    count = collections.Counter(r[1] for r in results)
    print(f"{count['pass']} of {count['pass'] + count['fail']} pass; {count['skipped']} skipped, {count['no baseline']} without a working LLVM baseline")
    return 1 if count["fail"] else 0


if __name__ == "__main__":
    sys.exit(main())
