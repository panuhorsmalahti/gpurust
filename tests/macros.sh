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
# The files of the standard library that have macros
std=("$library"/core/src/{macros,panic.rs,ptr/mod.rs,task/ready.rs} "$library"/alloc/src/macros.rs "$library"/std/src/{macros.rs,thread/local.rs})
echo "Whole programs, with the macros that are known at each call:"
missing=0
for f in "${programs[@]}"; do
    grep -q trace_macro "$out/$(basename "$f").json" || continue
    # Some calls are only made by macros that are built into rustc.
    MISSING=36 "$expand" $flags --rounds "$out/$(basename "$f").json" "$f" "${std[@]}" > "$out/rounds.txt" || { echo "$f:"; cat "$out/rounds.txt"; exit 1; }
    last=$(tail -n 1 "$out/rounds.txt")
    echo "$f: $last"
    missing=$((missing + $(sed 's/.* \([0-9]*\) only by rustc.*/\1/' <<< "$last")))
done
echo "$missing calls are missing"
[ $missing -le 60 ]
echo "A program that uses macros of another crate:"
rm -rf "$out/crates"
mkdir -p "$out/crates"
compile() { # name, edition and other arguments
    local name=$1 edition=$2 base="$out/crates/$1-1"
    shift 2
    local args=(--crate-name "$name" --edition="$edition" "$@" -C extra-filename=-1 "tests/$name.rs")
    rustc "${args[@]}" -Ztrace-macros --error-format=json --emit=metadata --out-dir "$out/crates" 2> "$base.json" || { cat "$base.json"; exit 1; }
    { native "$PWD"; printf '%s\n' "${args[@]}"; } > "$base.args"
    echo "$CFG" > "$base.cfg"
}
native() { if command -v cygpath > /dev/null; then cygpath -m "$1"; else echo "$1"; fi; }
compile macros_dep 2018 --crate-type=lib
compile macros_user 2021 --crate-type=bin --extern "macros_dep=$out/crates/libmacros_dep-1.rmeta"
# The one that is missing is in assert!.
MISSING=1 "$expand" $flags --crate "$out/crates/macros_user-1" "${std[@]}"
