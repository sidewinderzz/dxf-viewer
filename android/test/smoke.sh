#!/usr/bin/env bash
# Runs in the emulator job: list the drawings, open each kind, measure a hole, "Open with".
# smoke.sh <screenshot folder> <signed apk> <a dwg>
set -euxo pipefail
OUT="$1"; APK="$2"; DWG="$3"; ID=io.github.sidewinderzz.dxfviewer
here="$(cd "$(dirname "$0")" && pwd)"
rm -rf "$OUT"; mkdir -p "$OUT"
# The whole run, with Android's own record of why a process ended (am_crash, am_kill, am_proc_died).
save_log() {
  adb logcat -d -b main,system,crash,events | grep -iE "chromium|FATAL|AndroidRuntime: |DEBUG +:|dxfviewer|webview|am_(crash|kill|proc_died|anr)|lowmemorykiller" \
    | grep -vE "nativeloader|com.android.internal.os.RuntimeInit uid|boot image|lock profiling|uiautomator.Launcher|Shutting down VM" | tail -1500 > "$OUT/log.txt" || true
}
trap save_log EXIT
adb logcat -G 16M || true; adb logcat -c || true
shot() { adb exec-out screencap -p > "$OUT/$1.png"; }
# Waits until the screen has the text, and says where it is: "x y".
find_text() {
  for _ in $(seq 1 20); do
    adb shell uiautomator dump /sdcard/ui.xml > /dev/null 2>&1 || true
    if adb exec-out cat /sdcard/ui.xml | python3 "$here/find_text.py" "$1"; then return 0; fi
    sleep 1
  done
  echo "never saw: $1" >&2; adb exec-out cat /sdcard/ui.xml > "$OUT/missing.xml"; shot missing; return 1
}
tap() { local at; at=$(find_text "$1"); adb shell input tap $at; }

adb install -r "$APK"
adb shell mkdir -p /sdcard/Download/Trailer
adb push "$here/../../examples/sample-plate.dxf" /sdcard/Download/Trailer/plate.dxf
adb push "$DWG" /sdcard/Download/Trailer/plate.dwg
adb push "$here/gusset.svg" /sdcard/Download/gusset.svg

# 1. First start: no file access yet, so it asks.
adb shell am start -W -n $ID/.MainActivity
find_text "Allow access"; shot 1-first-start

# 2. With access (the switch in Settings), it lists all three.
adb shell appops set --uid $ID MANAGE_EXTERNAL_STORAGE allow
adb shell am force-stop $ID; adb shell am start -W -n $ID/.MainActivity
find_text "plate.dwg"; find_text "gusset.svg"; sleep 4; shot 2-list

# 3. DXF, DWG and SVG open and show the right size.
for f in plate.dxf plate.dwg; do
  tap "$f"; sleep 1; shot tapped; find_text "7.874 × 4.724 in"; sleep 1; shot "3-$f"; rm -f "$OUT/tapped.png"
  adb shell input keyevent KEYCODE_BACK
done
tap "gusset.svg"; find_text "5.500 × 3.500 in"; sleep 1; shot 3-gusset.svg

# 4. "Open with" from another app, with the app already running and from cold.
adb shell am force-stop $ID
adb shell am start -W -a android.intent.action.VIEW -t application/octet-stream -d file:///sdcard/Download/Trailer/plate.dxf -n $ID/.MainActivity
find_text "7.874 × 4.724 in"; shot 4-open-with

# 5. Measure: tap down the right side, where the large holes are, until something is picked.
size=$(adb shell wm size | grep -oE '[0-9]+x[0-9]+' | tail -1); W=${size%x*}; H=${size#*x}
ok=0
for pct in 42 44 46 48 50 52; do
  adb shell input tap $((W * 75 / 100)) $((H * pct / 100)); sleep 1
  adb shell uiautomator dump /sdcard/ui.xml > /dev/null 2>&1 || true
  if adb exec-out cat /sdcard/ui.xml | python3 "$here/find_text.py" "Clear" > /dev/null; then ok=1; break; fi
done
shot 5-measured; [ $ok = 1 ]
adb shell settings put system accelerometer_rotation 0; adb shell settings put system user_rotation 1
sleep 3; shot 6-landscape
echo "SMOKE TEST PASSED" | tee "$OUT/result.txt"
