#!/usr/bin/env bash
# Generates Linux code for the test programs without running it. With GPURUST_BACKEND=verify this
# compares the GPU's Linux output with the CPU encoder's on a machine that does not run Linux.
cd "$(dirname "$0")/.." || exit 1
source tests/backend.sh
mkdir -p target/cross; fail=0
for t in tests/run/*.rs tests/interop/callee.rs; do
    n=$(basename "$t" .rs)
    if rustc --edition 2024 --target x86_64-unknown-linux-gnu -Cpanic=abort -Cdebuginfo=0 -Ccodegen-units=1 \
        -Zcodegen-backend="$BACKEND" --emit=obj "$t" -o "target/cross/$n.o" 2>"target/cross/$n.log"; then echo "ok   linux $n"
    else echo "FAIL linux $n: see target/cross/$n.log"; fail=1; fi
done
exit $fail
