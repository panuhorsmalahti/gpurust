"""Runs rust-lang/rust's tests/codegen-units with the GPU backend.

Usage: python tests/codegen_units.py [--jobs N] [filter...]
Fetch the tests first with scripts/fetch-rust-tests.sh.

Each test lists the functions and statics that the compiler should generate code for, and some say in
which codegen units. A test that fails is repeated with LLVM, like in tests/ui.py.
"""
import argparse, concurrent.futures as cf, os, re, shutil, sys
import ui

TESTS = ui.ROOT / ".toolchain/rust/tests/codegen-units"


def item(line, hashes):
    """Name and codegen units. The compiler adds hashes to the names of crates."""
    name, _, units = line.strip().removeprefix("MONO_ITEM ").partition("@@")
    units = units.split()
    if hashes:
        units = ["--".join(re.sub(r"^([^.]+)\.\w+(?:(-in-[^.]+)\.\w+)?", r"\1\2", u) for u in one.split("--")) for one in units]
    return name.strip(), sorted(units)


def attempt(src, d, work, gpu, env):
    shutil.rmtree(work, ignore_errors=True)
    out = []
    extra = ["-Zprint-mono-items", "-Zhuman-readable-cgu-names"] + ([f"-Cincremental={work / 'incremental'}"] if "incremental" in d else [])
    code, err = ui.build(src, None, d, work, gpu, env, src.parent, extra=extra, out=out)
    if code != 0:
        return f"compiler exit {code}", err
    have = dict(item(l.replace(str(src), "TEST_PATH"), True) for l in out[-1].splitlines() if l.startswith("MONO_ITEM "))
    want = dict(item(m[1], False) for m in re.finditer(r"//~\s*(MONO_ITEM .*)", src.read_text(encoding="utf-8")))
    bad = [f"missing: {n}" for n in want if n not in have] + [f"not expected: {n}" for n in have if n not in want]
    bad += [f"{n}: in {have[n]}, not in {u}" for n, u in want.items() if u and n in have and have[n] != u]
    return (f"{len(bad)} differences", "\n".join(bad)) if bad else (None, "")


def one(src):
    name = src.relative_to(TESTS).as_posix()
    d = ui.directives(src)
    incremental = d.pop("incremental", None) is not None
    if s := ui.skip_reason(name, d):
        return name, "skipped", s, ""
    if incremental:
        d["incremental"] = [""]
    env = {k: v for k, v in os.environ.items() if not k.startswith("RUST_")}
    env.update(RUSTUP_TOOLCHAIN=ui.CHANNEL)
    work = ui.OUT / "codegen-units" / re.sub(r"[^A-Za-z0-9]+", "-", name)
    bad, err = attempt(src, d, work / "gpu", True, env)
    if bad and (theirs := attempt(src, d, work / "llvm", False, env))[0]:
        return name, "no baseline", theirs[0], theirs[1]
    return name, "fail" if bad else "pass", bad or "", err


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--jobs", type=int, default=6)
    ap.add_argument("filter", nargs="*")
    a = ap.parse_args()
    ui.prepare()
    ui.SRC_BASE = TESTS
    tests = [p for p in sorted(TESTS.rglob("*.rs")) if "auxiliary" not in p.parts and (not a.filter or any(f in p.as_posix() for f in a.filter))]
    with cf.ThreadPoolExecutor(a.jobs) as pool:
        results = list(pool.map(one, tests))
    for name, status, why, err in results:
        if status != "pass":
            print(f"{status}: {name}: {why}\n" + "\n".join("    " + l[:300] for l in err.splitlines()[:12]))
    count = lambda s: sum(r[1] == s for r in results)
    print(f"{count('pass')} of {count('pass') + count('fail')} pass; {count('skipped')} skipped, {count('no baseline')} without a working LLVM baseline")
    return 1 if count("fail") else 0


if __name__ == "__main__":
    sys.exit(main())
