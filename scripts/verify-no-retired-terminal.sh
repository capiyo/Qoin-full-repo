#!/usr/bin/env bash
set -euo pipefail

# Match the retired product name as a whole word. Exclude pnpm-lock.yaml:
# its Base64 SHA-512 integrity values can contain the same character sequence
# by chance; changing those values would corrupt package integrity metadata.
needle="$(printf '\\155\\164\\065')"
content_matches="$(git grep -I -n -i -w -- "$needle" -- . ':(exclude)pnpm-lock.yaml' || true)"
path_matches="$(git ls-files | grep -i -w -- "$needle" || true)"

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

echo "Verified: zero whole-word matches in tracked text contents (excluding pnpm-lock.yaml integrity metadata) and tracked paths."
