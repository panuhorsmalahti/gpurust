"""Runs rust-lang/rust's tests/run-make, or run-make-cargo and build-std, with the GPU backend.

Usage: python tests/run_make.py [--cargo] [--jobs N] [filter...]
Fetch the tests first with scripts/fetch-rust-tests.sh.

Each test is a program, rmake.rs, that calls rustc, linkers and so on, and checks what they do. A test
that fails is repeated with LLVM, like in tests/ui.py.
"""
import argparse, collections, concurrent.futures as cf, os, re, shutil, subprocess, sys
import ui

RUST = ui.ROOT / ".toolchain/rust"
SUITES = ["run-make"]
WORK = ui.ROOT / "target/run-make"
EXE = ".exe" if os.name == "nt" else ""
PATH = "PATH" if os.name == "nt" else "LD_LIBRARY_PATH"
PGO = "profile-guided optimization, which LLVM does"
EXCLUDED = {
    "optimization-remarks-dir-pgo": PGO,
    "pgo-gen": PGO,
    "pgo-gen-lto": PGO,
    "track-pgo-dep-info": PGO,
    "linker-plugin-lto-fat": "link-time optimization by LLVM",
    "rustdoc/flag-namespaces-from-rustc": "compares the list of LLVM's passes with rustdoc's, which uses LLVM",
}
# What the backend says when a test asks for something that only LLVM has.
NOT_APPLICABLE = {
    "does not use LLVM, so `--emit=": "asks for LLVM IR or bitcode",
    "only generates code for x86_64": "generates code for another target",
}

# Cargo does not know which backend a test wants, so it calls rustc through this program.
WRAPPER = """fn main() {
    let mut args = std::env::args_os().skip(1);
    let backend = std::env::var("RUSTC_CODEGEN_BACKEND").unwrap();
    std::fs::write(std::env::var_os("WRAPPER_USED").unwrap(), "").unwrap();
    let status = std::process::Command::new(args.next().unwrap()).arg(format!("-Zcodegen-backend={backend}")).args(args).status();
    std::process::exit(status.unwrap().code().unwrap_or(101))
}
"""
# Targets that the backend generates code for. Tests that go through all targets get these.
ONLY_OURS = ("if tier == 1 {", 'if tier == 1 && matches!(&*target, "x86_64-pc-windows-msvc" | "x86_64-unknown-linux-gnu") {')


def command(*args):
    return subprocess.run([str(a) for a in args], capture_output=True, text=True, check=True, cwd=ui.ROOT).stdout.strip()


def c_compiler():
    """The environment of the C compiler."""
    if os.name != "nt":
        return {"CC": "cc", "CXX": "c++", "AR": "ar"}
    roots = [os.environ.get(v, "") for v in ("ProgramFiles(x86)", "ProgramFiles")]
    where = command(roots[0] + "/Microsoft Visual Studio/Installer/vswhere.exe", "-products", "*", "-latest", "-property", "installationPath")
    script = WORK / "vars.bat"
    script.write_text(f'@call "{where}\\VC\\Auxiliary\\Build\\vcvars64.bat" >nul\n@set\n')
    env = dict(l.split("=", 1) for l in command("cmd", "/c", script).splitlines() if "=" in l)
    env = {k.upper(): v for k, v in env.items()}
    cl = shutil.which("cl", path=env["PATH"])
    lib = os.path.join(os.path.dirname(cl), "lib.exe")
    return {"PATH": env["PATH"], "INCLUDE": env["INCLUDE"], "LIB": env["LIB"], "CC": cl, "CXX": cl, "MSVC_LIB": f"'{lib}' -nologo", "MSVC_LIB_PATH": lib, "IS_MSVC": "1", "IS_WINDOWS": "1"}


def prepare():
    """Builds the library that all tests use, and collects what they expect in the environment."""
    global ENV, ARGS, RUSTC
    ui.CHANNEL = re.search(r'channel = "([^"]+)"', (ui.ROOT / "rust-toolchain.toml").read_text())[1]
    sysroot = command("rustc", "--print", "sysroot")
    target = re.search(r"host: (\S+)", command("rustc", "-vV"))[1]
    # In a workspace of its own, as the whole one is not here.
    ws = WORK / "support"
    for d in ("src/tools/run-make-support", "src/build_helper", "src/rustdoc-json-types"):
        shutil.copytree(RUST / d, ws / d, dirs_exist_ok=True)
    shutil.copy(RUST / "src/stage0", ws / "src")
    (ws / "Cargo.toml").write_text('[workspace]\nresolver = "2"\nmembers = ["src/tools/run-make-support"]\n')
    if not (ws / "Cargo.lock").exists():
        shutil.copy(RUST / "Cargo.lock", ws)
    subprocess.run(["cargo", "build", "-q", "--manifest-path", ws / "Cargo.toml"], check=True, cwd=ui.ROOT)
    # Cargo keeps every package in a directory of its own. All paths together are too long for a command.
    built = max((ws / "target/debug").rglob("librun_make_support*.rlib"), key=lambda p: p.stat().st_mtime)
    dirs = (ws / "target/debug/build").glob("*/*/out")
    ARGS = WORK / "args"
    ARGS.write_text("".join(f"-Ldependency={d}\n" for d in dirs) + "".join(f"--extern=run_make_support={built.with_suffix(x)}\n" for x in (".rlib", ".rmeta")))
    RUSTC = f"{sysroot}/bin/rustc{EXE}"
    libs = f"{sysroot}/lib/rustlib/{target}/lib"
    ENV = {k.upper() if os.name == "nt" else k: v for k, v in os.environ.items() if not k.startswith(("RUST", "CARGO"))}
    ENV.update(c_compiler())
    flags = "-nologo" if os.name == "nt" else "-ffunction-sections -fdata-sections -fPIC -m64"
    if not (RUST / "library").exists():  # some tests build parts of the standard library
        shutil.copytree(f"{sysroot}/lib/rustlib/src/rust/library", RUST / "library")
    ENV.update(
        LD_LIB_PATH_ENVVAR=PATH,
        HOST_RUSTC_DYLIB_PATH=f"{sysroot}/{'bin' if os.name == 'nt' else 'lib'}",
        TARGET_EXE_DYLIB_PATH=libs,
        TARGET=target,
        PYTHON=sys.executable,
        SOURCE_ROOT=str(RUST),
        BUILD_ROOT=str(WORK),
        CARGO=f"{sysroot}/bin/cargo{EXE}",
        RUSTC=RUSTC,
        RUSTDOC=f"{sysroot}/bin/rustdoc{EXE}",
        LLVM_COMPONENTS="x86",
        LLVM_BIN_DIR=f"{sysroot}/lib/rustlib/{target}/bin",
        CC_DEFAULT_FLAGS=flags,
        CXX_DEFAULT_FLAGS=flags,
        __BOOTSTRAP_JOBS="2",
    )
    ENV[PATH] = os.pathsep.join(filter(None, [libs, ENV.get(PATH)]))
    if SUITES != ["run-make"]:
        (WORK / "wrapper.rs").write_text(WRAPPER)
        command(RUSTC, WORK / "wrapper.rs", "-o", WORK / f"wrapper{EXE}")


def attempt(src, work, backend):
    shutil.rmtree(work / "out", ignore_errors=True)
    shutil.copytree(src, work / "out", ignore=shutil.ignore_patterns("rmake.rs"))
    env = dict(ENV, RUSTC_CODEGEN_BACKEND=str(ui.DLL)) if backend else ENV
    used = work / "wrapper-used"
    if backend and SUITES != ["run-make"]:
        used.unlink(missing_ok=True)
        env.update(RUSTC_WRAPPER=str(WORK / f"wrapper{EXE}"), WRAPPER_USED=str(used))
    code, out, err = ui.run([work / f"rmake{EXE}"], env, work / "out", 300 if SUITES == ["run-make"] else 1500)
    if code == 0 and "RUSTC_WRAPPER" in env and not used.exists():
        return 1, "error: Cargo did not use the backend"
    return code, out + err


def one(src):
    name = src.relative_to(RUST / "tests").as_posix().removeprefix("run-make/")
    d = ui.directives(src / "rmake.rs")
    if s := EXCLUDED.get(name) or ui.skip_reason(name, d):
        return name, "skipped", s, ""
    work = WORK / "t" / name
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir(parents=True)
    program = src / "rmake.rs"
    text = program.read_text(encoding="utf-8")
    if ONLY_OURS[0] in text:
        program = work / "rmake.rs"
        program.write_text(text.replace(*ONLY_OURS), encoding="utf-8")
    cmd = [RUSTC, program, "-o", work / f"rmake{EXE}", "--edition=2024", "-Cprefer-dynamic", f"@{ARGS}"]
    code, _, err = ui.run(cmd, ENV, work, 300)
    if code != 0:
        return name, "no baseline", "rmake.rs does not build", err
    code, log = attempt(src, work, True)
    (work / "gpu.log").write_text(log, encoding="utf-8")
    status = "pass"
    for message, why in NOT_APPLICABLE.items():
        if code != 0 and message in log:
            shutil.rmtree(work / "out", ignore_errors=True)
            return name, "skipped", why, log
    if code != 0:
        theirs, text = attempt(src, work, False)
        status = "fail" if theirs == 0 else "no baseline"
        (work / "llvm.log").write_text(text, encoding="utf-8")
        log = log if theirs == 0 else text
    shutil.rmtree(work / "out", ignore_errors=True)
    return name, status, "", log


def summary(log):
    """The lines that say what went wrong."""
    lines = [l.strip() for l in log.splitlines()]
    found = [l for l in lines if re.match(r"(error|LINK : fatal|.*panicked at|.*: fatal error|command (failed|unexpectedly))", l)]
    for i, l in enumerate(lines):
        if "panicked at" in l:
            found += lines[i + 1 : i + 3]
    return "\n".join("    " + l[:230] for l in found[:6] or lines[-5:])


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--jobs", type=int, default=6)
    ap.add_argument("--cargo", action="store_true", help="the tests that run Cargo, often to build the standard library")
    ap.add_argument("filter", nargs="*")
    a = ap.parse_args()
    if a.cargo:
        SUITES[:] = ["run-make-cargo", "build-std"]
    WORK.mkdir(parents=True, exist_ok=True)
    prepare()
    tests = sorted(p.parent for s in SUITES for p in (RUST / "tests" / s).rglob("rmake.rs"))
    tests = [t for t in tests if not a.filter or any(f in t.as_posix() for f in a.filter)]
    with cf.ThreadPoolExecutor(a.jobs) as pool:
        results = list(pool.map(one, tests))
    for name, status, why, log in results:
        if status in ("fail", "no baseline"):
            print(f"{status}: {name}: {why}\n{summary(log)}")
    count = collections.Counter(r[1] for r in results)
    for why, n in collections.Counter(r[2] for r in results if r[1] == "skipped").most_common():
        print(f"skipped {n}: {why}")
    print(f"{count['pass']} of {count['pass'] + count['fail']} pass; {count['skipped']} skipped, {count['no baseline']} without a working LLVM baseline")
    return 1 if count["fail"] else 0


if __name__ == "__main__":
    sys.exit(main())
