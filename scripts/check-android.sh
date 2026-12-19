#!/usr/bin/env bash
# Clippy, with warnings denied, for Android (aarch64-linux-android for phones, x86_64-linux-android for the emulator),
# on the client crate, the client glue the apps share (crates/moqui-client-tauri) and the mobile app
# (plans/archive/Mobile-Desktop.md §5, MD6): moqui-client, which has no Tauri, no
# framework and no async API, so the client host keeps building for the mobile app, and crates/moqui-mobile, the Tauri
# app that links it, also as the phone APK (--features phone) with its plugin crates (crates/tauri-plugin-sim-sms and
# -sim-dialer). Their TLS (rustls on aws-lc, and rustls-platform-verifier) compiles C with the NDK's clang, so
# this needs:
#   rustup target add aarch64-linux-android x86_64-linux-android
#   an Android NDK and CMake (scripts/android-env.sh finds the NDK: ANDROID_NDK_HOME, an SDK's, or Homebrew's)
#   (aws-lc-sys may need libclang for bindgen where it has no pregenerated bindings for the target)
# Then the plugin crates' Kotlin, by Gradle (below), with a JDK and an Android SDK: skipped without them.
# A run on a device needs more than this build: ./moq android (crates/moqui-mobile/README.md).
#   scripts/check-android.sh [extra clippy args, for the moqui-client runs only]
# ANDROID_TARGETS names the targets (default both); ANDROID_API the API level of the NDK compilers (default 26).
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
targets=${ANDROID_TARGETS:-aarch64-linux-android x86_64-linux-android}
for target in $targets; do
    rustup target list --installed | grep -qxF "$target" \
        || { echo "the $target target is not installed: rustup target add $target" >&2; exit 1; }
done
# shellcheck source=scripts/android-env.sh
. scripts/android-env.sh
mobile=crates/moqui-mobile
# Seeded from the repository's lock file, as ./moq android does.
if [ ! -f "$mobile/Cargo.lock" ] || [ Cargo.lock -nt "$mobile/Cargo.lock" ]; then
    cp Cargo.lock "$mobile/Cargo.lock"
fi
for target in $targets; do
    echo "== cargo clippy -p moqui-client --target $target (NDK $(basename "$android_ndk"), API ${ANDROID_API:-26})" >&2
    # the client's own lints (its dependencies, moqui-lib among them, are linted on the desktops by cargo lint; they
    # are still compiled for the target here)
    cargo clippy -p moqui-client --no-deps --target "$target" --all-targets "$@" -- -D warnings
    # its speech on the device (feature speech, which the app's build turns on), the library as the app links it
    echo "== cargo clippy -p moqui-client --features speech --target $target" >&2
    cargo clippy -p moqui-client --no-deps --features speech --target "$target" "$@" -- -D warnings
    # the app as built by default, with speech on the device (plans/archive/Machine-Learning.md §2.10, D40: the built-in
    # engine in the app, and the commands on moqui-client's speech)
    echo "== cargo clippy in $mobile --target $target" >&2
    (cd "$mobile" && CARGO_TARGET_DIR="$root/target" cargo clippy --no-deps --target "$target" -- -D warnings)
    # and without it (./moq android --no-speech)
    echo "== cargo clippy in $mobile --no-default-features --target $target" >&2
    (cd "$mobile" && CARGO_TARGET_DIR="$root/target" cargo clippy --no-deps --no-default-features --target "$target" \
        -- -D warnings)
    echo "== cargo clippy -p moqui-client-tauri in $mobile --target $target" >&2
    (cd "$mobile" && CARGO_TARGET_DIR="$root/target" cargo clippy -p moqui-client-tauri --no-deps --target "$target" -- -D warnings)
    # its speech commands, in its own workspace (a dependency's features cannot be named from the app's)
    echo "== cargo clippy in crates/moqui-client-tauri --features speech --target $target" >&2
    (cd crates/moqui-client-tauri && CARGO_TARGET_DIR="$root/target" cargo clippy --no-deps --features speech \
        --target "$target" -- -D warnings)
    # the phone APK (plans/archive/Comms-Messaging2.md §2): the app with its plugins, and the plugin crates (members of the app's
    # workspace, crates/tauri-plugin-sim-*), whose JNI is Android's only
    echo "== cargo clippy in $mobile --features phone, with its plugin crates, --target $target" >&2
    (cd "$mobile" && CARGO_TARGET_DIR="$root/target" cargo clippy --workspace --features moqui-mobile/phone --no-deps \
        --target "$target" -- -D warnings)
done

# The plugins' Kotlin (crates/tauri-plugin-sim-*/android), which cargo does not compile: a system API once broke
# ./moq android build --phone with every check green. First the phone APK's Gradle sync, as the Tauri CLI makes it for
# ./moq android build --phone: a cargo run of the app with the feature and TAURI_ANDROID_PROJECT_PATH, where the app's
# tauri-build writes gen/android/tauri.settings.gradle and app/tauri.build.gradle.kts with each plugin's Android library
# (its Gradle project named by its crate's `links`: :tauri-plugin-sim-dialer, :tauri-plugin-sim-sms). Then the
# sim-dialer library's JVM tests (SimCallRulesTest) and the sim-sms library's compile. Skipped, with a word, where there
# is no JDK or no Android SDK (Gradle needs both); ANDROID_CHECK_GRADLE=0 skips it too. The Gradle and ProGuard files are put
# back as they were however the script ends (or removed, when there were none), so a default APK built after it never
# merges the plugins; written then, they are newer than tauri-build's last run, which reruns at the next build.
gradle_dir=$mobile/gen/android
gradle_files=(tauri.settings.gradle app/tauri.build.gradle.kts app/proguard-tauri.pro)
gradle_saved=
restore_gradle() {
    trap '' INT TERM HUP
    [ -n "$gradle_saved" ] || return 0
    local file
    for file in "${gradle_files[@]}"; do
        if [ -f "$gradle_saved/${file//\//_}" ]; then
            cp "$gradle_saved/${file//\//_}" "$gradle_dir/$file"
        else
            rm -f "$gradle_dir/$file"
        fi
    done
    rm -rf "$gradle_saved"
}
if [ "${ANDROID_CHECK_GRADLE:-1}" = 0 ]; then
    echo "== the plugins' Kotlin: skipped (ANDROID_CHECK_GRADLE=0)" >&2
elif [ -z "${JAVA_HOME:-}" ] || [ ! -x "$JAVA_HOME/bin/javac" ]; then
    echo "== the plugins' Kotlin: skipped, no JDK (set JAVA_HOME, or put a JDK's javac on the PATH)" >&2
elif [ -z "${android_sdk:-}" ]; then
    echo "== the plugins' Kotlin: skipped, no Android SDK (set ANDROID_HOME)" >&2
else
    sync_target=${targets%% *}
    settings=$gradle_dir/tauri.settings.gradle
    # Tauri writes the keep rule for TauriActivity using the Kotlin namespace, even for the phone application ID.
    package=$(sed -n 's/^  "identifier": "\([^"]*\)",*$/\1/p' "$mobile/tauri.conf.json")
    [ -n "$package" ] || { echo "no identifier in $mobile/tauri.conf.json" >&2; exit 1; }
    phone_sync() {
        echo "== the phone APK's Gradle sync: cargo check in $mobile --features phone --target $sync_target" >&2
        (cd "$mobile" && TAURI_ANDROID_PROJECT_PATH="$root/$gradle_dir" TAURI_ANDROID_PACKAGE_UNESCAPED="$package" \
            CARGO_TARGET_DIR="$root/target" cargo check -p moqui-mobile --lib --features phone --target "$sync_target")
    }
    synced() { grep -qF "':tauri-plugin-sim-dialer'" "$settings" 2>/dev/null && grep -qF "':tauri-plugin-sim-sms'" "$settings"; }
    gradle_saved=$(mktemp -d)
    for file in "${gradle_files[@]}"; do
        [ ! -f "$gradle_dir/$file" ] || cp "$gradle_dir/$file" "$gradle_saved/${file//\//_}"
    done
    trap restore_gradle EXIT
    trap 'exit 1' INT TERM HUP
    phone_sync
    if ! synced; then
        # the app's build script ran before without the project's path, and cargo keeps that run: once more with its
        # build.rs marked changed (cargo clean -p refuses a target/ without CACHEDIR.TAG)
        touch "$mobile/build.rs"
        phone_sync
    fi
    synced || { echo "the Gradle sync did not include the plugins' libraries in $settings" >&2; exit 1; }
    echo "== gradle :tauri-plugin-sim-dialer:testDebugUnitTest :tauri-plugin-sim-sms:compileDebugKotlin" >&2
    (cd "$gradle_dir" && ./gradlew --console=plain :tauri-plugin-sim-dialer:testDebugUnitTest \
        :tauri-plugin-sim-sms:compileDebugKotlin)
fi
