#!/usr/bin/env bash
# Compares the speed of optimized programs with LLVM's. Best of seven runs, in milliseconds.
cd "$(dirname "$0")/.." || exit 1
source tests/backend.sh
out=target/programs; mkdir -p $out
rustc -O --edition 2024 scripts/programs.rs -o $out/llvm.exe && $out/llvm.exe > $out/llvm.txt || exit 1
rustc -O --edition 2024 -Zcodegen-backend="$BACKEND" scripts/programs.rs -o $out/gpurust.exe && $out/gpurust.exe > $out/gpurust.txt || exit 1
paste -d' ' $out/llvm.txt $out/gpurust.txt | awk '{ printf "%-9s LLVM %6s  gpurust %6s  %.1fx%s\n", $1, $2, $5, $5 / $2, $3 == $6 ? "" : "  DIFFERENT RESULT" }'
