#!/usr/bin/env bash
#
# fail-on-reported-error.sh [--expect <extended regex>] <command> [args...]
#
# Runs the command, passes its output through unchanged, and fails unless the
# result can be trusted. Some tools report a refused request as an error line
# and still exit 0, which leaves the step green with nothing delivered.
#
# It fails when the command fails, when it printed an error line, when the
# output could not be captured or read, and, with --expect, when the output
# does not contain the line the tool prints on success.
set -uo pipefail

EXPECT=""
if [ "${1:-}" = "--expect" ]; then
  EXPECT="${2:-}"
  if [ -z "$EXPECT" ]; then
    echo "fail-on-reported-error.sh: --expect needs a pattern." >&2
    exit 2
  fi
  shift 2
fi

if [ "$#" -eq 0 ]; then
  echo "usage: fail-on-reported-error.sh [--expect <extended regex>] <command> [args...]" >&2
  exit 2
fi

if ! OUTPUT="$(mktemp "${TMPDIR:-/tmp}/reported-error.XXXXXX")"; then
  echo "::error::The output could not be captured, so the command was not run." >&2
  exit 1
fi
trap 'rm -f "$OUTPUT"' EXIT

"$@" 2>&1 | tee "$OUTPUT"
STATUSES=("${PIPESTATUS[@]}")

if [ "${STATUSES[0]}" -ne 0 ]; then
  echo "::error::The command exited with status ${STATUSES[0]}." >&2
  exit "${STATUSES[0]}"
fi

if [ "${STATUSES[1]}" -ne 0 ]; then
  echo "::error::The output could not be captured, so the result is unknown." >&2
  exit 1
fi

# grep exits 0 on a match, 1 on no match and 2 or more when it could not read.
grep -Eq '(^|[[:space:]])ERROR:|\*\*\* Error' "$OUTPUT"
case "$?" in
  0)
    echo "::error::The command exited 0 but reported an error, so nothing was delivered." >&2
    exit 1
    ;;
  1) ;;
  *)
    echo "::error::The output could not be read, so the result is unknown." >&2
    exit 1
    ;;
esac

if [ -n "$EXPECT" ]; then
  grep -Eq -- "$EXPECT" "$OUTPUT"
  case "$?" in
    0) ;;
    1)
      echo "::error::The command did not report success, so the result is unknown." >&2
      exit 1
      ;;
    *)
      echo "::error::The output could not be read, so the result is unknown." >&2
      exit 1
      ;;
  esac
fi
