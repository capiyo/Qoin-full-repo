#!/usr/bin/env bash
set -euo pipefail

# Construct the retired integration token without embedding it in this file,
# so the repository-wide search does not match its own verifier.
needle="$(printf '\155\164\065')"
if git grep -I -n -i -- "$needle" -- . || git ls-files | grep -i -- "$needle"; then
  echo "Retired terminal references remain in tracked file contents or paths." >&2
  exit 1
fi

echo "Verified: zero matches in tracked text contents and paths."
