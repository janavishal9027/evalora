#!/bin/sh
# Installs languages, given as name=version, into the Piston sandbox.
# Running it again is safe: installed languages are left as they are.
set -eu
packages="${SANDBOX_URL:-http://sandbox:2000}/api/v2/packages"

until curl -fsS -o /dev/null "$packages"; do
  echo "Waiting for the sandbox..."
  sleep 2
done

for package in "$@"; do
  name="${package%%=*}"
  version="${package#*=}"
  echo "$package: $(curl -sS -H 'Content-Type: application/json' \
    -d "{\"language\":\"$name\",\"version\":\"$version\"}" "$packages")"
done

installed="$(curl -fsS "$packages")"
missing=""
for package in "$@"; do
  name="${package%%=*}"
  version="${package#*=}"
  case "$installed" in
    *"\"language\":\"$name\",\"language_version\":\"$version\",\"installed\":true"*) ;;
    *) missing="$missing $package" ;;
  esac
done
if [ -n "$missing" ]; then
  echo "Not installed:$missing" >&2
  exit 1
fi
echo "All languages are installed."
