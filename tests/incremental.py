"""Runs rust-lang/rust's tests/incremental with the GPU backend.

Usage: python tests/incremental.py [--jobs N] [filter...]
Fetch the tests first with scripts/fetch-rust-tests.sh.

Each test builds several versions of one program with a shared incremental cache. The names of the
versions say what must happen: rpass builds and runs, bpass builds, cpass checks, bfail fails to
build. Attributes in the tests make rustc verify which codegen units were reused. A test that fails
is repeated with LLVM, like in tests/ui.py.
"""
import argparse, collections, concurrent.futures as cf, os, re, shutil, sys
import ui

TESTS = ui.ROOT / ".toolchain/rust/tests/incremental"
# These check that a unit goes through LLVM's link-time optimization again, or is reused from before
# it. This backend has no such step, so it always reuses the finished object.
LTO = "expects LLVM's separate step for link-time optimization"
EXCLUDED = {
    "lto.rs": LTO,
    "thinlto/cgu_invalidated_via_import.rs": LTO,
    "thinlto/cgu_keeps_identical_fn.rs": LTO,
    "thinlto/independent_cgus_dont_affect_each_other.rs": LTO,
}


def attempt(src, revs, work, gpu, env):
    shutil.rmtree(work, ignore_errors=True)
    for rev in revs:
        d = ui.directives(src, rev)
        d["compile-flags"] = [f"-Cincremental={work / 'cache'} -Zincremental-verify-ich -Cdebuginfo=0"] + d["compile-flags"]
        kind = rev.rstrip("0123456789")
        if kind == "cpass":
            d["compile-flags"].append("--emit=metadata")
        code, err = ui.build(src, rev, d, work / "out", gpu, env, src.parent)
        expected = int((d["failure-status"] or [1])[0]) if kind == "bfail" else 0
        if code != expected:
            return f"{rev}: compiler exit {code}", err
        if kind == "rpass":
            vars = dict(v.split("=", 1) for v in d["exec-env"] if "=" in v)
            code, out, err = ui.run([work / "out/a.exe"], dict(env, **vars), work, 60)
            if code != 0:
                return f"{rev}: runs, but exit {code}", out + err
    return None, ""


def one(src):
    name = src.relative_to(TESTS).as_posix()
    d = ui.directives(src)
    revs = " ".join(d["revisions"]).split()
    if not revs:
        return name, "skipped", "module of another test, not a program", ""
    if s := EXCLUDED.get(name) or ui.skip_reason(name, d):
        return name, "skipped", s, ""
    env = {k: v for k, v in os.environ.items() if not k.startswith("RUST_")}
    env.update(RUSTUP_TOOLCHAIN=ui.CHANNEL)
    work = ui.OUT / "incremental" / re.sub(r"[^A-Za-z0-9]+", "-", name)
    bad, err = attempt(src, revs, work / "gpu", True, env)
    if "should-fail" in d:  # tests of the test attributes themselves
        return name, "pass" if bad and "CGU-reuse" in err else "fail", bad or "should fail, but does not", err
    if bad and (theirs := attempt(src, revs, work / "llvm", False, env))[0]:
        return name, "no baseline", theirs[0], theirs[1]
    if not bad:
        shutil.rmtree(work, ignore_errors=True)
    return name, "fail" if bad else "pass", bad or "", err


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--jobs", type=int, default=6)
    ap.add_argument("filter", nargs="*")
    a = ap.parse_args()
    ui.prepare()
    ui.SRC_BASE = TESTS
    ui.UNSTABLE = []  # one test checks that adding it has an effect
    files = [p for p in sorted(TESTS.rglob("*.rs")) if "auxiliary" not in p.parts and (not a.filter or any(f in p.as_posix() for f in a.filter))]
    with cf.ThreadPoolExecutor(a.jobs) as pool:
        results = list(pool.map(one, files))
    for name, status, why, err in results:
        if status in ("fail", "no baseline"):
            print(f"{status}: {name}: {why}\n" + "\n".join("    " + l for l in err[err.find("error"):].splitlines()[:6]))
    count = collections.Counter(r[1] for r in results)
    for why, n in collections.Counter(r[2] for r in results if r[1] == "skipped").most_common():
        print(f"skipped {n}: {why}")
    print(f"{count['pass']} of {count['pass'] + count['fail']} pass; {count['skipped']} skipped, {count['no baseline']} without a working LLVM baseline")
    return 1 if count["fail"] else 0


if __name__ == "__main__":
    sys.exit(main())
