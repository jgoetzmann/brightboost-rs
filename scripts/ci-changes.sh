#!/usr/bin/env bash
# Prints `code=true` unless every changed file is documentation or a Rust crate,
# which the Node jobs in ci-cd.yml cannot see. Usage: ci-changes.sh <base-sha>
# No base (a push to main, a manual run) means everything runs.
set -euo pipefail

base="${1:-}"
if [[ -z "$base" ]]; then
  echo "code=true"
  exit 0
fi

# Rust is checked by rust.yml and parity.yml, documentation by the `web` job,
# which always runs.
skippable='^(docs/|crates/|port/|Cargo\.(toml|lock)$|deny\.toml$|clippy\.toml$|rust-toolchain\.toml$|\.cargo/|\.sqlx/|\.github/workflows/(rust|parity|nightly)\.yml$|[A-Z]+\.md$)'

files="$(git diff --name-only "$base"...HEAD)"
if [[ -n "$files" ]] && ! grep -qvE "$skippable" <<<"$files"; then
  echo "code=false"
else
  echo "code=true"
fi
