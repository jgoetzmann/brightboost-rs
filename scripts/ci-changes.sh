#!/usr/bin/env bash
# Says which jobs of ci-cd.yml a change can affect. Usage: ci-changes.sh <base-sha>
#   code   false if every changed file is documentation or something only Rust reads
#   e2e    false if every changed file is documentation: the browser tests run the server too
# No base (a push to main, a manual run) means everything runs.
set -euo pipefail

base="${1:-}"
# Documentation is checked by the `web` job, which always runs, and Rust by rust.yml and parity.yml.
docs='^(docs/|[A-Z]+\.md$|deny\.toml$|\.github/workflows/(rust|parity|nightly)\.yml$)'
rust='^(crates/|port/|migrations/|seed/|Cargo\.(toml|lock)$|clippy\.toml$|rust-toolchain\.toml$|\.cargo/|\.sqlx/)'
# What the client's tests compare the client with, so a change there runs them.
client='^(seed/curriculum\.json|crates/server/(data/teacher-prep|tests/golden/workshop)\.json|crates/engine/tests/goldens\.tsv)$'

files=""
if [[ -n "$base" ]]; then
  files="$(git diff --name-only "$base"...HEAD)"
fi

# Whether a file remains that the pattern does not cover. With no file at all, everything runs.
affected() {
  if [[ -n "$files" ]] && ! grep -qvE "$1" <<<"$files"; then
    echo false
  else
    echo true
  fi
}

if grep -qE "$client" <<<"$files"; then
  echo "code=true"
else
  echo "code=$(affected "$docs|$rust")"
fi
echo "e2e=$(affected "$docs")"
