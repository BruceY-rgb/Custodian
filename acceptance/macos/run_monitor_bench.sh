#!/bin/sh
# One command: build the probe at BASE_REF and at the working tree, then run the paired bench.
# usage: acceptance/macos/run_monitor_bench.sh LABEL BASE_REF [RUNS]
set -eu
label=$1; base=$2; runs=${3:-7}
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'git -C "$root" worktree remove --force "$tmp/base" 2>/dev/null || true; rm -rf "$tmp"' EXIT
git -C "$root" worktree add -q --detach "$tmp/base" "$base"
cp "$root"/crates/platform/examples/*_probe.rs "$tmp/base/crates/platform/examples/"
for side in "$tmp/base" "$root"; do
  (cd "$side/crates/platform" && cargo build -q --release --offline --locked --example chain_probe)
done
cp "$tmp/base/crates/platform/target/release/examples/chain_probe" "$tmp/a"
cp "$root/crates/platform/target/release/examples/chain_probe" "$tmp/b"
python3 "$root/acceptance/macos/monitor_bench.py" "$label" "$tmp/a" "$tmp/b" --runs "$runs"
