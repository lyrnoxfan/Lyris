#!/usr/bin/env bash
# Run from anywhere on Linux x86-64 with the official SDK/NDK, JDK 21 and Rust.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${ANDROID_HOME:?Set ANDROID_HOME to the Android SDK}"
ndk=${LYRIS_NDK_HOME:-"$ANDROID_HOME/ndk/29.0.14206865"}
tools="$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin"
export CC_aarch64_linux_android="$tools/aarch64-linux-android29-clang"
export AR_aarch64_linux_android="$tools/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_aarch64_linux_android"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384"
test -x "$CC_aarch64_linux_android"
./scripts/build-bridge.sh
cargo build --manifest-path ../../Cargo.toml --locked --release --target aarch64-linux-android
# Surface failed tests and compiler locations in the Actions checks view.
log=$(mktemp)
trap 'rm -f "$log"' EXIT
if ! ./gradlew :app:testDebugUnitTest :app:assembleDebug :app:lintDebug 2>&1 | tee "$log"; then
    if [[ ${GITHUB_ACTIONS:-} == true ]]; then
        awk '/^e: file:| FAILED$|Exception at .*kt:|Error: |AssertionError at |^Execution failed for task|^\* What went wrong:|^> Could not|^Plugin \[id:/ {
            gsub(/%/, "%25")
            gsub(/\r/, "%0D")
            print "::error::" substr($0, 1, 240)
            if (++n == 12) exit
        }' "$log"
    fi
    exit 1
fi
./scripts/verify-apk.sh
