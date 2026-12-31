#!/usr/bin/env bash
# Links tests/interop/{caller,callee}.rs in all four combinations of LLVM and GPU code. Every
# combination must print the same as LLVM with LLVM.
cd "$(dirname "$0")/.." || exit 1
source tests/backend.sh
OUT=target/interop; rm -rf $OUT
F="--edition 2024 $PANIC -Cdebuginfo=0 $FLAGS"
for b in llvm gpu; do
    mkdir -p $OUT/$b
    [ $b = gpu ] && F="$F -Zcodegen-backend=$BACKEND"
    rustc $F tests/interop/callee.rs --out-dir $OUT/$b || { echo "FAIL callee with $b"; exit 1; }
done
fail=0
for caller in llvm gpu; do for callee in llvm gpu; do
    n=$caller-$callee; F="--edition 2024 $PANIC -Cdebuginfo=0 $FLAGS"
    [ $caller = gpu ] && F="$F -Zcodegen-backend=$BACKEND"
    rustc $F tests/interop/caller.rs --extern callee=$OUT/$callee/libcallee.rlib -o $OUT/$n.exe || { echo "FAIL $n: compile error"; fail=1; continue; }
    $OUT/$n.exe 2>&1 | sed -E "s/^(thread .*) \([0-9]+\) panicked/\1 panicked/" > $OUT/$n.txt; echo "exit ${PIPESTATUS[0]}" >> $OUT/$n.txt
    if cmp -s $OUT/llvm-llvm.txt $OUT/$n.txt && grep -q "^exit 0" $OUT/$n.txt; then echo "ok   interop $n"
    else echo "FAIL interop $n"; diff $OUT/llvm-llvm.txt $OUT/$n.txt | head -20; fail=1; fi
done; done
exit $fail
