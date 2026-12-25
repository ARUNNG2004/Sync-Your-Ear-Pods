#!/usr/bin/env bash
# Runs e2e-sound.sh and shows its result on the summary page of the GitHub run.
set -o pipefail
LOG="$(mktemp)"
bash -x "$(dirname "$0")/e2e-sound.sh" "$@" 2> "$LOG.trace" | tee "$LOG"
code=$?
kind=notice; [ "$code" = 0 ] || { kind=error; tail -n 25 "$LOG.trace" >> "$LOG"; }
echo "::$kind title=Sound test on $(uname)::$(awk '{ printf "%s%%0A", $0 }' "$LOG")"
exit "$code"
