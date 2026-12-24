#!/usr/bin/env bash
# Usage: links.sh android|ios
#
# Checks an app that is installed on the running emulator or simulator: a link
# starts it, a second link reaches the open app, and both times it asks the
# server in the link and draws the answer.
set -euo pipefail
cd "$(dirname "$0")"

platform=$1
app=io.github.janavishal9027.evalora
port=8099
work=$(mktemp -d)

case "$platform" in
  android)
    # What an emulator calls the computer it runs on.
    host=10.0.2.2
    open_link() { adb shell "am start -W -a android.intent.action.VIEW -d '$1'"; }
    screen() { adb exec-out uiautomator dump /dev/tty; }
    windows() { adb shell dumpsys activity activities | grep -c "Hist .*$app"; }
    ;;
  ios)
    host=127.0.0.1
    # Without this, iOS asks first whether to open the app.
    xcrun simctl spawn booted defaults write com.apple.launchservices.schemeapproval \
      "com.apple.CoreSimulator.CoreSimulatorBridge-->evalora" -string "$app"
    swiftc read-image.swift -o "$work/read-image"
    open_link() { xcrun simctl openurl booted "$1"; }
    screen() { xcrun simctl io booted screenshot "$work/screen.png" >&2 && "$work/read-image" "$work/screen.png"; }
    windows() { echo 1; }
    ;;
esac

# Repeats a command until it succeeds, for up to a minute and a half.
wait_for() {
  local what=$1; shift
  for _ in $(seq 45); do
    if "$@"; then return; fi
    sleep 2
  done
  echo "::error::$platform: waited for $what. Request: $(head -c 300 "$work/request" | tr '\r\n' '  '). Screen: $(screen 2>&1 | tr '\n' ' ' | head -c 1500)"
  exit 1
}

shows() {
  screen > "$work/text" 2> /dev/null && grep -q "$1" "$work/text"
}

for name in first second; do
  # Answers one request with a message that only this link leads to.
  body="{\"error\":{\"code\":\"not_found\",\"message\":\"The $name link arrived.\"}}"
  printf 'HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: %s\r\nConnection: close\r\n\r\n%s' \
    "${#body}" "$body" | nc -4 -l "$port" > "$work/request" &
  open_link "evalora://open?link=http%3A%2F%2F$host%3A$port%2Fi%2F$name-link"
  wait_for "the request" grep -q "GET /api/v1/public/interviews/$name-link " "$work/request"
  wait_for "the message" shows "The $name link arrived"
  echo "::notice::$platform: the $name link arrived, sent by $(grep -i '^user-agent' "$work/request" | tr -d '\r')"
done

if [ "$(windows)" != 1 ]; then
  echo "::error::$platform: the second link opened a second copy of the app"
  exit 1
fi
