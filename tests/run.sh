#!/usr/bin/env bash
# Compiles each program in tests/run with LLVM and with the GPU backend, then compares
# stdout, stderr and exit code. Programs that LLVM gets wrong have their expected stdout in a file
# next to them instead. Usage: tests/run.sh [name...]   (JOBS=n limits parallelism, FLAGS adds rustc flags)
cd "$(dirname "$0")/.." || exit 1
export ROOT=$PWD OUT=${OUT:-$PWD/target/run-tests}
source tests/backend.sh
mkdir -p "$OUT"
one() {
    n=$1; src=tests/run/$n.rs; o=$OUT/$n; mkdir -p "$o"
    if [[ "$FLAGS" == *panic=abort* ]] && grep -q "^// needs-unwind" "$src"; then echo "skip $n: needs unwinding"; return 0; fi
    flags="--edition 2024 -Ccodegen-units=1 -Cdebuginfo=0 $FLAGS"
    known=tests/run/$n.out; [ -f "$known" ] || known=
    [ -n "$known" ] || rustc $flags "$src" -o "$o/llvm.exe" 2>"$o/llvm.log" || { echo "SKIP $n: LLVM build failed, see $o/llvm.log"; return 1; }
    rm -f "$o/gpu.exe"
    rustc $flags -Zcodegen-backend="$BACKEND" "$src" -o "$o/gpu.exe" 2>"$o/gpu.log" || { echo "FAIL $n: compile error, see $o/gpu.log"; return 1; }
    for b in ${known:-llvm} gpu; do
        if [ "$b" = "$known" ]; then cp "$known" "$o/llvm.out"; continue; fi
        timeout 60 "$o/$b.exe" >"$o/$b.out" 2>"$o/$b.err"; echo "exit $?" >>"$o/$b.out"
        sed -i -E "s/thread '([^']*)' \([0-9]+\)/thread '\1'/" "$o/$b.err"
        # Aborting panics print a backtrace, which names inlined functions and line numbers.
        sed -i -E '/^ +[0-9]+: /d; /^ +at /d' "$o/$b.err"
    done
    [ -z "$known" ] || cp "$o/gpu.err" "$o/llvm.err"
    if cmp -s "$o/llvm.out" "$o/gpu.out" && cmp -s "$o/llvm.err" "$o/gpu.err"; then echo "ok   $n"
    else echo "FAIL $n: output differs, compare $o/{llvm,gpu}.{out,err}"; diff "$o/llvm.out" "$o/gpu.out" | head -20; diff "$o/llvm.err" "$o/gpu.err" | head -20; return 1; fi
}
export -f one
names=("$@"); [ $# -eq 0 ] && names=($(basename -s .rs tests/run/*.rs))
printf '%s\n' "${names[@]}" | xargs -P "${JOBS:-4}" -I{} bash -c 'one {}'
