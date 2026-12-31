//! `cargo gpurust <cargo arguments>`: cargo with GPU code generation.
#[path = "../cli.rs"]
mod cli;

use std::process::Command;
use std::time::UNIX_EPOCH;

fn main() {
    // Cargo runs `cargo-gpurust gpurust <args>`; direct runs lack the repeated name.
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "gpurust") {
        args.remove(0);
    }

    // Keep any flags the user set through the environment.
    let mut flags: Vec<String> = match (std::env::var("CARGO_ENCODED_RUSTFLAGS"), std::env::var("RUSTFLAGS")) {
        (Ok(f), _) => f.split('\x1f').filter(|s| !s.is_empty()).map(Into::into).collect(),
        (_, Ok(f)) => f.split_whitespace().map(Into::into).collect(),
        _ => vec![],
    };
    flags.extend(cli::flags());
    if cfg!(windows) {
        flags.push("-Zpanic-abort-tests".into()); // lets `cargo gpurust test` work without unwinding
    }
    // Cargo does not notice when the backend itself is rebuilt, so make that change the flags.
    let built = std::fs::metadata(cli::backend()).and_then(|m| m.modified()).ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis());
    flags.push(format!("-Cmetadata=gpurust{built}"));

    let mut cmd = Command::new("cargo");
    cmd.args(args).env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"));
    // With an explicit target, cargo applies these flags only to the program itself. Build scripts
    // and proc macros keep using LLVM: they run on the host, and proc macros need unwinding.
    if std::env::var_os("CARGO_BUILD_TARGET").is_none() {
        cmd.env("CARGO_BUILD_TARGET", if cfg!(windows) { "x86_64-pc-windows-msvc" } else { "x86_64-unknown-linux-gnu" });
    }
    cli::run(cmd)
}
