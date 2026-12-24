#!/usr/bin/env bash
# Usage: links.sh android|ios
#
# Checks an app that is installed on the running emulator or simulator: a link
# starts it, a second link reaches the open app, and both times it asks the
# server in the link and draws the answer. On Android, also the Back button and
# several first starts.
set -euo pipefail
cd "$(dirname "$0")"
trap 'echo "links.sh stopped at line $LINENO: $BASH_COMMAND"' ERR

platform=$1
app=io.github.janavishal9027.evalora
port=8099
work=$(mktemp -d)

case "$platform" in
  android)
    # What an emulator calls the computer it runs on.
    host=10.0.2.2
    open_link() { adb shell "am start -W -a android.intent.action.VIEW -d '$1'"; }
    screen() { adb exec-out uiautomator dump /dev/tty | grep -oE '(text|package)="[^"]+"' | uniq; }
    # Crashes, and what Android did with the app and the home screen.
    phone_log() {
      adb logcat -d -b crash | tail -n 25 | cut -c1-160
      adb logcat -d -s RustStdoutStderr | tail -n 8 | cut -c1-160
      adb logcat -d -b system,events | grep -E "$app|am_(crash|anr|proc_died|kill|low_memory)|wm_(set_resumed|stop)" |
        tail -n 25 | cut -c1-160
    }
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
    phone_log() { :; }
    ;;
esac

# Repeats a command until it succeeds, for up to a minute and a half.
wait_for() {
  local what=$1; shift
  for _ in $(seq 45); do
    if "$@"; then return; fi
    sleep 2
  done
  phone_log || true
  echo "$platform: waited for $what. Requests: $(tr '\n' ',' < "$work/requests"). Screen: $(screen 2>&1 | tr '\n' ' ' | cut -c1-600)"
  exit 1
}

shows() {
  screen > "$work/text" 2> /dev/null && grep -q "$1" "$work/text"
}

arrives() {
  wait_for "the request" grep -q "/public/interviews/$1-link " "$work/requests"
  wait_for "the message" shows "The $1 link arrived"
}

touch "$work/requests"
python3 server.py "$port" "$work/requests" &
trap 'kill %1' EXIT

for name in first second; do
  open_link "evalora://open?link=http%3A%2F%2F$host%3A$port%2Fi%2F$name-link"
  arrives "$name"
  echo "::notice::$platform: the $name link arrived, sent by $(tail -n 1 "$work/requests")"
done

if [ "$(windows)" != 1 ]; then
  echo "$platform: the second link opened a second copy of the app"
  exit 1
fi

if [ "$platform" = android ]; then
  adb shell input keyevent BACK
  arrives first
  echo "::notice::android: the Back button returned to the first link"

  # The first start sets up the web view, so it is the one most likely to go wrong.
  for number in 1 2 3 4; do
    adb shell pm clear "$app" > /dev/null
    open_link "evalora://open?link=http%3A%2F%2F$host%3A$port%2Fi%2Fstart$number-link"
    arrives "start$number"
  done
  echo "::notice::android: four more first starts worked"
fi
