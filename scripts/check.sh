#!/usr/bin/env bash
# Every check a change must pass, in one run. It needs no key and no network beyond
# crates.io. cargo-deny and gitleaks are required too, so a missing one is a failure
# and not a check that was quietly skipped.
set -euo pipefail
cd "$(dirname "$0")/.."

for tool in cargo-deny gitleaks; do
  command -v "$tool" >/dev/null || { echo "check: install $tool first" >&2; exit 2; }
done

step() {
  echo "== $*"
  "$@"
}

step cargo fmt --all --check
step cargo clippy --workspace --all-targets --locked -- -D warnings
step cargo clippy -p orb_app --all-targets --features shots --locked -- -D warnings
step cargo test --workspace --locked
step cargo deny check
# This reads the whole history, so run it in a clone and not in a copy of the files.
step gitleaks detect --no-banner
echo "check: all passed"
