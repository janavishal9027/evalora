#!/usr/bin/env bash
# Usage: explain.sh command [arguments...]
#
# Runs a command in CI. If it fails, the end of its output also goes on the
# run's summary page, so nobody has to search the log for the reason.
#
# The output goes to a file and not through a pipe: a program that the command
# leaves running would keep a pipe open, and the job would wait for it.
export CARGO_TERM_COLOR=never
log=$(mktemp)
"$@" > "$log" 2>&1
code=$?
cat "$log"
if [ "$code" != 0 ]; then
  echo "::error::$(tail -n 80 "$log" | tail -c 3600 | tr -d '\r' | sed 's/%/%25/g' | awk '{ printf "%s%%0A", $0 }')"
fi
exit "$code"
