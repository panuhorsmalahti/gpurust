//! Shared by the `gpurust` and `cargo-gpurust` wrappers.
use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
use std::path::PathBuf;
use std::process::{Command, exit};

/// The backend only works with the exact compiler it was built against.
pub fn toolchain() -> &'static str {
    include_str!("../rust-toolchain.toml")
        .lines()
        .find_map(|l| l.strip_prefix("channel = \"")?.strip_suffix('"'))
        .expect("rust-toolchain.toml has a channel")
}

/// The backend library is built next to the wrappers.
pub fn backend() -> PathBuf {
    let dll = std::env::current_exe().expect("own path").with_file_name(format!("{DLL_PREFIX}rustc_codegen_gpu{DLL_SUFFIX}"));
    if !dll.exists() {
        eprintln!("gpurust: {} not found; run `cargo build` in the gpurust repository", dll.display());
        exit(1);
    }
    dll
}

pub fn flags() -> Vec<String> {
    vec![format!("-Zcodegen-backend={}", backend().display())]
}

/// Runs the command and returns its exit code.
pub fn status(mut cmd: Command) -> i32 {
    match cmd.env("RUSTUP_TOOLCHAIN", toolchain()).status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("gpurust: cannot run {:?}: {e}", cmd.get_program());
            1
        }
    }
}
