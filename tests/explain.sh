#!/usr/bin/env bash
# Usage: explain.sh command [arguments...]
#
# Runs a command in CI. If it fails, the end of its output also goes on the
# run's summary page, so nobody has to search the log for the reason.
log=$(mktemp)
"$@" 2>&1 | tee "$log"
code=${PIPESTATUS[0]}
if [ "$code" != 0 ]; then
  echo "::error::$(tail -n 80 "$log" | tail -c 3600 | tr -d '\r' | sed 's/%/%25/g' | awk '{ printf "%s%%0A", $0 }')"
fi
exit "$code"
