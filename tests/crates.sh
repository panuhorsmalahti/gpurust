#!/usr/bin/env bash
# Builds a program that uses many popular crates with LLVM and with the GPU backend, dependencies
# included, and compares what it prints.
cd "$(dirname "$0")/.." || exit 1
export PATH="$PWD/target/debug:$PATH"
OUT=${OUT:-$PWD/target/crates} M="--manifest-path tests/crates/Cargo.toml --locked"
mkdir -p "$OUT"
CARGO_TARGET_DIR=$OUT/llvm cargo run $M $FLAGS >"$OUT/llvm.txt" 2>"$OUT/llvm.log" || { echo "FAIL crates: LLVM build, see $OUT/llvm.log"; exit 1; }
CARGO_TARGET_DIR=$OUT/gpu cargo gpurust run $M $FLAGS >"$OUT/gpu.txt" 2>"$OUT/gpu.log" || { echo "FAIL crates"; grep -A12 "^error" "$OUT/gpu.log" | head -60; exit 1; }
diff "$OUT/llvm.txt" "$OUT/gpu.txt" && echo "ok   crates"
