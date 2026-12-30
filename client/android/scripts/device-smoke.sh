#!/usr/bin/env bash
# Opt-in test. Installs a debug build and opens its activity on the named device.
# Does not request root, start interception, change network state or read logs.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${ANDROID_SERIAL:?Explicitly select an authorized test device with ANDROID_SERIAL}"
adb_cmd=(adb -s "$ANDROID_SERIAL")
test "$("${adb_cmd[@]}" get-state)" = device
"${adb_cmd[@]}" shell getprop ro.build.version.sdk
"${adb_cmd[@]}" shell getprop ro.product.cpu.abilist | grep -q 'arm64-v8a'
"${adb_cmd[@]}" shell getconf PAGE_SIZE
"${adb_cmd[@]}" install -r app/build/outputs/apk/debug/app-debug.apk
"${adb_cmd[@]}" shell am start -W -n org.lyris.client/.MainActivity | grep 'Status: ok'
"${adb_cmd[@]}" shell dumpsys package org.lyris.client | grep -E '(primaryCpuAbi|versionName|nativeLibraryDir|targetSdk=)'
