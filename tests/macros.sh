#!/usr/bin/env bash
# Expands the macro calls of some programs on the GPU, and compares the results with those of rustc.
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
out=${OUT:-target/rt-macros}
mkdir -p "$out"
[ "${GPURUST_BACKEND:-gpu}" = cpu ] && flags=--cpu || flags=
for f in tests/macros.rs tests/run/*.rs; do
    rustc --edition 2021 -Ztrace-macros --error-format=json --emit=metadata -o "$out/macros.rmeta" "$f" 2>&1 || { echo "$f does not compile" >&2; exit 1; }
done > "$out/trace.json"
"target/${GPURUST_BUILD:-debug}/gpurust-expand" $flags --all-known "$out/trace.json" tests/macros.rs tests/run "$sysroot/lib/rustlib/src/rust/library"
