#!/usr/bin/env bash
# Usage: links.sh android|ios
#
# Checks an app that is installed on the running emulator or simulator: a link
# starts it, a second link reaches the open app, and both times it asks the
# server in the link and draws the answer. On Android, also the Back button, a new
# system theme, a second window, the end of the app's process, several first starts,
# and closing the app at once.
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
    open_link() { adb shell "am start ${2:-} -a android.intent.action.VIEW -d '$1'"; }
    screen() { adb exec-out uiautomator dump /dev/tty | grep -oE '(text|package)="[^"]+"' | uniq; }
    phone_log() {
      adb logcat -d -b crash | tail -n 18 | note "Crashes"
      adb logcat -d -s RustStdoutStderr | grep -v glBind | tail -n 8 | note "Messages from Rust"
      adb logcat -d -s chromium | tail -n 8 | note "Messages from the page"
      # Such as "Killing ... depends on provider ... in dying proc".
      adb logcat -d -b system | grep -E "ActivityManager.*($app|dying)" | tail -n 14 | note "What Android did"
      adb logcat -d -b events | grep -E "(am|wm)_[a-z_]+ *:.*$app" | tail -n 18 | note "The app's events"
    }
    forget() {
      adb shell pm clear "$app" > /dev/null
      # Android goes on cleaning up, and would also remove a window that is opened now.
      sleep 3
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

# Puts its input on the run's summary page.
note() {
  echo "::warning::$1:%0A$(cut -c1-220 | tr -d '\r' | sed 's/%/%25/g' | awk '{ printf "%s%%0A", $0 }')"
}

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

asks_for() {
  wait_for "the request" grep -q "/public/interviews/$1-link " "$work/requests"
}

arrives() {
  asks_for "$1"
  wait_for "the message" shows "The $1 link arrived"
}

touch "$work/requests"
python3 server.py "$port" "$work/requests" &
trap 'kill %1' EXIT

if [ -n "${STRESS:-}" ]; then
  for number in 1 2 3 4 5; do
    forget
    open_link "evalora://open?link=http%3A%2F%2F$host%3A$port%2Fi%2Fstress$number-link"
    for _ in 1 2 3 4 5 6 7 8; do adb shell am force-stop com.google.android.gms; sleep 1.5; done
    arrives "stress$number"
    kills=$(adb logcat -d -b system | grep -c "Killing .*:$app/.* depends on" || true)
    echo "::notice::android ($SECONDS s): start $number worked, Android ended the app $kills times so far"
  done
  exit
fi

for name in first second; do
  open_link "evalora://open?link=http%3A%2F%2F$host%3A$port%2Fi%2F$name-link"
  arrives "$name"
  echo "::notice::$platform ($SECONDS s): the $name link arrived, sent by $(tail -n 1 "$work/requests")"
done

if [ "$(windows)" != 1 ]; then
  echo "$platform: the second link opened a second copy of the app"
  exit 1
fi

if [ "$platform" = android ]; then
  adb shell input keyevent BACK
  arrives first
  echo "::notice::android ($SECONDS s): the Back button returned to the first link"

  # A theme changes the resources of every app. Android would open the window again
  # for that, and an interview would stop.
  process=$(adb shell pidof "$app")
  for bar in gestural threebutton; do
    adb shell cmd overlay enable-exclusive --category "com.android.internal.systemui.navbar.$bar"
    sleep 5
  done
  if [ -n "${EXPECT_RESTART:-}" ]; then
    arrives first
    now=$(adb shell pidof "$app")
    echo "::notice::android ($SECONDS s): the theme replaced process $process by $now, and the app came back"
    [ "$now" != "$process" ]
  elif [ "$(adb shell pidof "$app")" != "$process" ] || ! shows "The first link arrived"; then
    phone_log || true
    echo "android: a new theme restarted the app. Screen: $(tr '\n' ' ' < "$work/text")"
    exit 1
  fi
  echo "::notice::android ($SECONDS s): the app stayed open while the theme changed"

  # A window that replaces another one, which needs a new process.
  open_link "evalora://open?link=http%3A%2F%2F$host%3A$port%2Fi%2Fagain-link" --activity-clear-task
  arrives again
  echo "::notice::android ($SECONDS s): a second window replaced the first one"

  # Android ends the process of an open app when memory runs out, or when another app
  # that it was using ends. It should then open the app again, with the same link.
  : > "$work/requests"
  adb shell su 0 kill -9 "$(adb shell pidof "$app")"
  arrives again
  echo "::notice::android ($SECONDS s): the app came back after its process ended"

  # The first start sets up the web view, so it is the one most likely to go wrong.
  for number in 1 2 3 4; do
    forget
    open_link "evalora://open?link=http%3A%2F%2F$host%3A$port%2Fi%2Fstart$number-link"
    arrives "start$number"
  done
  echo "::notice::android ($SECONDS s): four more first starts worked"

  # The app has only just saved which server the link belongs to.
  forget
  open_link "evalora://open?link=http%3A%2F%2F$host%3A$port%2Fi%2Fsaved-link"
  asks_for saved
  adb shell am force-stop "$app"
  adb shell am start -n "$app/dev.dioxus.main.MainActivity"
  wait_for "the saved server" shows "$host:$port"
  echo "::notice::android ($SECONDS s): the app remembered the server after it was closed at once"

  if adb logcat -d -b crash | grep "$app"; then
    phone_log || true
    echo "android: the app crashed during the test"
    exit 1
  fi
fi
