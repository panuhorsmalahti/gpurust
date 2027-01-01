#!/usr/bin/env bash
# Downloads rust-lang/rust's tests, from the commit the pinned compiler was built from.
set -euo pipefail
cd "$(dirname "$0")/.."
commit=$(rustc -vV | sed -n 's/^commit-hash: //p')
retry() { "$@" || { sleep 5; "$@"; } || { sleep 30; "$@"; }; }
mkdir -p .toolchain/rust && cd .toolchain/rust
[ -d .git ] || git init -q
git config core.longpaths true
git config core.autocrlf false
retry git sparse-checkout set tests/ui tests/auxiliary tests/incremental tests/run-make \
    tests/ui-fulldeps tests/codegen-units tests/debuginfo tests/run-make-cargo tests/build-std tests/coverage tests/coverage-run-rustdoc \
    src/etc src/tools/run-make-support src/build_helper src/rustdoc-json-types
if [ "$(git rev-parse -q --verify HEAD || true)" = "$commit" ]; then echo "Tests for $commit are already here"; exit 0; fi
retry git fetch -q --depth 1 --filter=blob:none https://github.com/rust-lang/rust "$commit"
git remote get-url origin >/dev/null 2>&1 || git remote add origin https://github.com/rust-lang/rust
git config remote.origin.promisor true
git config remote.origin.partialclonefilter blob:none
retry git checkout -q --detach "$commit"
mkdir -p src && git show HEAD:src/version > src/version # a test reads it
echo "Fetched the tests for $commit"
