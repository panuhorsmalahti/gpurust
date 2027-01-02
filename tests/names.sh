#!/usr/bin/env bash
# Parses some expanded crates on the GPU and resolves their imports. Compares the syntax trees and all names in modules with those of rustc.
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
out=${OUT:-target/rt-names}
mkdir -p "$out"
[ "${GPURUST_BACKEND:-gpu}" = cpu ] && flags=--cpu || flags=
library="$sysroot/lib/rustlib/src/rust/library"
std=("$library"/core/src/{macros,panic.rs,ptr/mod.rs,task/ready.rs} "$library"/alloc/src/macros.rs "$library"/std/src/{macros.rs,panic.rs,thread/local.rs,sys/thread_local/native/mod.rs} "$library"/std_detect/src/lib.rs)
here=$PWD
command -v cygpath > /dev/null && here=$(cygpath -m "$PWD")
cfg=$(rustc --print cfg)
compare() { # name, file, edition and other arguments
    local name=$1 base="$out/$1" args=(--crate-name "$1" --edition="$3" -C extra-filename=-1 "${@:4}" "$2")
    rustc "${args[@]}" --emit=metadata --out-dir "$out" 2> "$out/$name.txt" || { cat "$out/$name.txt"; exit 1; }
    printf '%s\n' "$here" "${args[@]}" > "$base.args"
    echo "$cfg" > "$base.cfg"
    "target/${GPURUST_BUILD:-debug}/gpurust-resolve" $flags "$base" "${std[@]}" > "$out/$name.txt" 2>&1 || { cat "$out/$name.txt"; echo "$2 is DIFFERENT"; exit 1; }
    echo "$2: $(grep "names in" "$out/$name.txt"), $(grep " paths$" "$out/$name.txt"), $(grep " parts: " "$out/$name.txt"), $(grep "types of expressions" "$out/$name.txt")"
}
compare names_dep tests/names/dep.rs 2021 --crate-type=lib
compare names_main tests/names/main.rs 2021 --extern "names_dep=$out/libnames_dep-1.rmeta"
compare names_old tests/names/old.rs 2015 --extern "names_dep=$out/libnames_dep-1.rmeta"
compare names_bodies tests/names/bodies.rs 2024
LATER=9 compare names_types tests/names/types.rs 2024 --extern "names_dep=$out/libnames_dep-1.rmeta"
OPEN=98 compare names_infer tests/names/infer.rs 2024 --crate-type=lib
compare macros_dep tests/macros_dep.rs 2018 --crate-type=lib
compare macros_user tests/macros_user.rs 2021 --extern "macros_dep=$out/libmacros_dep-1.rmeta"
compare syntax tests/syntax.rs 2018
compare threads tests/run/threads.rs 2021
# Errors: each on the line that says so
rejects() { # name, file, edition
    local name=$1 base="$out/$1"
    printf '%s\n' "$here" --crate-name "$1" --edition="$3" -C extra-filename=-1 "$2" > "$base.args"
    echo "$cfg" > "$base.cfg"
    CHECK=1 "target/${GPURUST_BUILD:-debug}/gpurust-resolve" $flags "$base" "${std[@]}" > "$out/$name.txt" 2>&1 && { echo "$2 has no errors"; exit 1; }
    sed -n 's/^error\[\(E[0-9]*\)\] in file [0-9]*, line \([0-9]*\)$/\2 \1/p' "$out/$name.txt" | sort > "$out/$name.found"
    grep -n '//~ E' "$2" | sed 's/^\([0-9]*\):.*\/\/~ /\1 /' | awk '{ for (i = 2; i <= NF; i++) print $1, $i }' | sort > "$out/$name.expected"
    diff "$out/$name.expected" "$out/$name.found" || { grep -v "^error.E" "$out/$name.txt" | head; echo "$2 is DIFFERENT"; exit 1; }
    echo "$2: $(wc -l < "$out/$name.found") errors, as expected"
}
rejects names_errors tests/names/errors.rs 2021
rejects names_twice tests/names/twice.rs 2021
rejects names_unknown tests/names/unknown.rs 2021
rejects names_imports tests/names/imports.rs 2021
rejects names_mismatched tests/names/mismatched.rs 2021
rejects names_members tests/names/members.rs 2021
rejects names_unsafe tests/names/unsafe.rs 2021
