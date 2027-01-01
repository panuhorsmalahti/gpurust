#!/usr/bin/env bash
# Times builds of tests/crates: LLVM, Cranelift and this backend, on the GPU and on the CPU.
# Usage: [FLAGS=--release] scripts/bench.sh [rounds]. Cranelift takes part if its rustup component is installed.
cd "$(dirname "$0")/.." || exit 1
cargo build --release 2>/dev/null || exit 1
export PATH="$PWD/target/release:$PATH" CARGO_INCREMENTAL=0 OUT=$PWD/target/bench
TOOLCHAIN=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
TARGET=$(rustc -vV | sed -n 's/^host: //p')
mkdir -p "$OUT"
names="llvm gpu cpu"
[ -n "$(ls "$(rustc --print sysroot)/lib/rustlib/$TARGET/codegen-backends" 2>/dev/null)" ] && names="llvm cranelift gpu cpu"

build() { # backend, log
  local flags=""; [ "$1" = cranelift ] && flags=-Zcodegen-backend=cranelift
  local cargo=(cargo); [[ $1 = gpu || $1 = cpu ]] && cargo=(cargo gpurust)
  # An explicit target keeps build scripts and proc macros on LLVM for all backends.
  RUSTUP_TOOLCHAIN=$TOOLCHAIN RUSTFLAGS=$flags GPURUST_BACKEND=$1 CARGO_TARGET_DIR=$OUT/$1 \
    "${cargo[@]}" build --manifest-path tests/crates/Cargo.toml --locked --target "$TARGET" $FLAGS >"$OUT/$1.log" 2>&1 || { tail "$OUT/$1.log"; exit 1; }
}
ms() { local s=$(date +%s%N); "$@"; echo $((($(date +%s%N) - s) / 1000000)); }

for n in $names; do build $n; done # downloads, and the first run of everything
for ((i = 0; i < ${1:-3}; i++)); do
  for n in $names; do
    rm -rf "${OUT:?}/$n"
    echo "$n all $(ms build $n)"
    touch tests/crates/src/main.rs
    echo "$n last $(ms build $n)"
  done
done | awk '{ k = $1 " " $2; if (!(k in best) || $3 < best[k]) best[k] = $3; names[$1] }
  END { printf "%-10s %18s %22s\n", "backend", "all crates (ms)", "last crate + link (ms)"
        for (n in names) printf "%-10s %18d %22d\n", n, best[n " all"], best[n " last"] }'
