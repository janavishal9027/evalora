#!/usr/bin/env bash
# Starts an Android 14 emulator without a window on a Linux CI machine.
set -euo pipefail

tools=$ANDROID_HOME/cmdline-tools/latest/bin
# Without Google Play services. They restart several times after the first start of a
# phone, and Android then also ends the apps that are using them.
image="system-images;android-34;default;x86_64"
adb=$ANDROID_HOME/platform-tools/adb

# Lets this user run virtual machines at full speed.
echo 'KERNEL=="kvm", GROUP="kvm", MODE="0666", OPTIONS+="static_node=kvm"' | sudo tee /etc/udev/rules.d/99-kvm.rules
sudo udevadm control --reload-rules
sudo udevadm trigger --name-match=kvm

# The licences were accepted when the machine image was made. Google's server sometimes
# cuts off a download, and trying again helps.
download() { "$tools/sdkmanager" --install emulator platform-tools "$image" < /dev/null | tail -n 3; }
download || { sleep 15; download; } || { sleep 60; download; }
export ANDROID_AVD_HOME=$HOME/.android/avd
mkdir -p "$ANDROID_AVD_HOME"
"$tools/avdmanager" create avd --name phone --package "$image" --device pixel_6 <<< no

nohup "$ANDROID_HOME/emulator/emulator" -avd phone -no-window -no-audio -no-boot-anim -no-snapshot \
  -gpu swiftshader_indirect > "$RUNNER_TEMP/emulator.log" 2>&1 &

for _ in $(seq 100); do
  if [ "$("$adb" shell getprop sys.boot_completed 2> /dev/null | tr -d '\r')" = 1 ]; then
    echo "The emulator is ready."
    exit
  fi
  sleep 3
done
echo "The emulator did not start:"
"$adb" devices
tail -n 30 "$RUNNER_TEMP/emulator.log"
exit 1
