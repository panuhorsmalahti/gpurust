//! `gpurust <rustc arguments>`: rustc with GPU code generation.
#[path = "../cli.rs"]
mod cli;

fn main() {
    let mut cmd = std::process::Command::new("rustc");
    // User arguments come last, so they can override the defaults.
    cmd.args(cli::flags()).args(std::env::args_os().skip(1));
    std::process::exit(cli::status(cmd))
}
