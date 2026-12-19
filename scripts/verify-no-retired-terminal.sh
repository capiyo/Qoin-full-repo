#!/usr/bin/env bash
set -euo pipefail

# Construct the retired integration token without embedding it in this file,
# so the repository-wide search does not match its own verifier.
needle="$(printf '\\155\\164\\065')"
if git grep -I -n -i -- "$needle" -- .; then
  echo "Retired terminal references remain in the tracked repository tree." >&2
  exit 1
fi

echo "Verified: no retired terminal token appears in tracked text files."
