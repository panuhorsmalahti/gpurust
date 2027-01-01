#!/usr/bin/env bash
# Compares the tokens of the GPU lexer with those of rustc's: for files of random, tricky pieces, for
# this repository and the standard library, and for more files or folders given as arguments.
# GPURUST_BACKEND=cpu only tests the CPU build of the same code.
set -euo pipefail
cd "$(dirname "$0")/.."
export RUSTUP_TOOLCHAIN=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
sysroot=$(rustc --print sysroot)
case "$(uname -s)" in
    # Windows also looks next to the program.
    Linux) export LD_LIBRARY_PATH="$PWD/target/${GPURUST_BUILD:-debug}:$sysroot/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" ;;
    *) export PATH="$(cygpath "$sysroot")/bin:$PATH" ;;
esac
[ "${GPURUST_BACKEND:-gpu}" = cpu ] && flags=--cpu || flags=
"target/${GPURUST_BUILD:-debug}/gpurust-lex" $flags --random 100000 src tests "$sysroot/lib/rustlib" "$@"
