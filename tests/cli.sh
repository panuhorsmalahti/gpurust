#!/usr/bin/env bash
# Checks the `gpurust` and `cargo gpurust` wrappers.
cd "$(dirname "$0")/.." || exit 1
export PATH="$PWD/target/debug:$PATH" CARGO_TARGET_DIR="$PWD/target/cli" GPURUST_STATS=1
mkdir -p target/cli
fail=0
check() { # name, expected text, actual text
    if [[ "$3" == *"$2"* ]]; then echo "ok   $1"; else echo "FAIL $1: expected '$2' in:"; echo "$3"; fail=1; fi
}
out=$(gpurust --edition 2024 tests/run/hello.rs -o target/cli/hello.exe 2>&1); check "gpurust uses the backend" "[gpurust] ${GPURUST_BACKEND:-gpu}:" "$out"
check "gpurust output runs" "Hello from the GPU!" "$(target/cli/hello.exe)"
gpurust --edition 2024 tests/missing.rs >/dev/null 2>&1; check "gpurust forwards the exit code" 1 $?
P="--manifest-path tests/cargo-project/Cargo.toml"
check "cargo gpurust run" 'HELLO built Some("arg")' "$(cargo gpurust run $P -- arg 2>&1)"
check "cargo gpurust test" "2 passed" "$(cargo gpurust test $P 2>&1)"
check "cargo gpurust build --release" "Finished" "$(cargo gpurust build --release $P 2>&1)"
exit $fail
