#!/usr/bin/env bash
#
# fail-on-reported-error.sh <command> [args...]
#
# Runs the command, passes its output through unchanged, and fails when the
# command fails or when it printed an error line. Some tools report a refused
# request as an error line and still exit 0, which leaves the step green with
# nothing delivered.
set -uo pipefail

if [ "$#" -eq 0 ]; then
  echo "usage: fail-on-reported-error.sh <command> [args...]" >&2
  exit 2
fi

OUTPUT="$(mktemp)"
trap 'rm -f "$OUTPUT"' EXIT

"$@" 2>&1 | tee "$OUTPUT"
STATUS="${PIPESTATUS[0]}"

if [ "$STATUS" -ne 0 ]; then
  echo "::error::The command exited with status ${STATUS}." >&2
  exit "$STATUS"
fi

if grep -Eq '(^|[[:space:]])ERROR:|\*\*\* Error' "$OUTPUT"; then
  echo "::error::The command exited 0 but reported an error, so nothing was delivered." >&2
  exit 1
fi
