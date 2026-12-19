#!/usr/bin/env bash
set -euo pipefail

# Construct the retired integration token without embedding it in this file,
# so the repository-wide search does not match its own verifier.
needle="$(printf '\\155\\164\\065')"
content_matches="$(git grep -I -n -i -- "$needle" -- . || true)"
path_matches="$(git ls-files | grep -i -- "$needle" || true)"

if [[ -n "$content_matches" || -n "$path_matches" ]]; then
  if [[ -n "$content_matches" ]]; then
    echo "Tracked content matches:"
    printf '%s\\n' "$content_matches"
  fi
  if [[ -n "$path_matches" ]]; then
    echo "Tracked path matches:"
    printf '%s\\n' "$path_matches"
  fi
  echo "Retired terminal references remain in tracked file contents or paths." >&2
  exit 1
fi

echo "Verified: zero matches in tracked text contents and paths."
