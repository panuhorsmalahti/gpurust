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
expand="target/${GPURUST_BUILD:-debug}/gpurust-expand"
library="$sysroot/lib/rustlib/src/rust/library"
programs=(tests/macros.rs tests/macros_cfg.rs tests/run/*.rs)
export CFG=$(rustc --print cfg)
for f in "${programs[@]}"; do
    rustc --edition 2021 -Ztrace-macros --error-format=json --emit=metadata -o "$out/macros.rmeta" "$f" 2> "$out/$(basename "$f").json" || { echo "$f does not compile" >&2; exit 1; }
done
cat "$out"/*.rs.json > "$out/trace.json"
echo "Every call on its own, with any macro of that name:"
"$expand" $flags --all-known "$out/trace.json" tests/macros.rs tests/macros_cfg.rs tests/run "$library"
echo "Whole programs, with the macros that are known at each call:"
for f in "${programs[@]}"; do
    grep -q trace_macro "$out/$(basename "$f").json" || continue
    "$expand" $flags --rounds "$out/$(basename "$f").json" "$f" "$library/core/src/macros" "$library"/{alloc,std}/src/macros.rs > "$out/rounds.txt" || { echo "$f:"; cat "$out/rounds.txt"; exit 1; }
    echo "$f: $(tail -n 1 "$out/rounds.txt")"
done
