#!/usr/bin/env bash
# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
# Run host-JVM and Node unit tests for shared android-libs and moqui-mobile bridge.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

android_jar="${ANDROID_JAR:-${ANDROID_HOME:-$HOME/Android/Sdk}/platforms/android-35/android.jar}"
if [ ! -f "$android_jar" ]; then
    android_jar=$(find "${ANDROID_HOME:-$HOME/Android/Sdk}/platforms" -name android.jar 2>/dev/null | sort -V | tail -n 1 || true)
fi
[ -f "$android_jar" ] || { echo "No android.jar found: set ANDROID_JAR or ANDROID_HOME" >&2; exit 2; }

if [ -n "${KOTLIN_JARS:-}" ] && [ -d "$KOTLIN_JARS" ]; then
    jars="$KOTLIN_JARS"
else
    found_compiler=$(find "${XDG_CACHE_HOME:-$HOME/.cache}" "$HOME/.gradle" -name 'kotlin-compiler-embeddable-*.jar' 2>/dev/null | head -n 1 || true)
    [ -n "$found_compiler" ] || { echo "No kotlin-compiler-embeddable jar found: set KOTLIN_JARS" >&2; exit 2; }
    jars=$(dirname "$found_compiler")
fi

compiler=$(ls "$jars"/kotlin-compiler-embeddable-*.jar | head -n 1)
stdlib=$(ls "$jars"/kotlin-stdlib-*.jar 2>/dev/null | head -n 1 || true)
# org.json:json, whose jar is named by its date; not json-smart and the like, which Gradle's cache has too
json_jar=$(ls "$jars"/json-[0-9]*.jar 2>/dev/null | head -n 1 || true)
[ -n "$json_jar" ] || json_jar=$(find "${XDG_CACHE_HOME:-$HOME/.cache}" "$HOME/.gradle" -name 'json-[0-9]*.jar' 2>/dev/null | head -n 1 || true)
for needed in "$stdlib" "$json_jar"; do
    [ -f "$needed" ] || { echo "KOTLIN_JARS needs kotlin-stdlib-*.jar and json-*.jar (org.json:json) beside the compiler" >&2; exit 2; }
done
kotlin_cp="$compiler:$stdlib"
for extra in kotlin-script-runtime kotlin-reflect kotlin-daemon-embeddable trove4j annotations kotlinx-coroutines-core-jvm; do
    match=$(ls "$jars"/${extra}-*.jar 2>/dev/null | head -n 1 || true)
    [ -n "$match" ] && kotlin_cp="$kotlin_cp:$match"
done

kotlinc_jvm() {
    java -cp "$kotlin_cp" org.jetbrains.kotlin.cli.jvm.K2JVMCompiler -no-stdlib -no-reflect -nowarn -jvm-target 11 "$@"
}

echo "=== 1. Node: moqui-mobile bridge requireSignIn ==="
node --test "$root/crates/moqui-mobile/test/bridge-signin.test.mjs"

echo "=== 2. Node: moqui-telemetry js/telemetry.js ==="
node --test "$root/android-libs/moqui-telemetry/test/telemetry.test.mjs"

echo "=== 3. Host-JVM: moqui-report (IssueReport + ReportContract) ==="
mkdir -p "$work/report"
javac -nowarn -encoding UTF-8 -d "$work/report" -cp "$json_jar:$android_jar" \
    "$root/android-libs/moqui-report/src/main/java/org/moqui/mobile/IssueReport.java" \
    "$root/android-libs/moqui-report/src/test/java/org/moqui/mobile/ReportContract.java" \
    "$root/android-libs/moqui-report/src/test/java/org/moqui/mobile/IssueReportTest.java"
java -cp "$work/report:$json_jar:$android_jar" org.moqui.mobile.IssueReportTest

echo "=== 4. Host-JVM: moqui-telemetry (AttemptEmitter.kt + AndroidKeyStoreFake) ==="
mkdir -p "$work/telemetry-java" "$work/telemetry-kt" "$work/telemetry-test"
javac -nowarn -encoding UTF-8 -d "$work/telemetry-java" \
    "$root/android-libs/moqui-telemetry/src/test/java/fake/AndroidKeyStoreFake.java"
kotlinc_jvm -module-name moqui-telemetry -cp "$stdlib" -d "$work/telemetry-kt" \
    "$root/android-libs/moqui-telemetry/src/main/kotlin/org/moqui/telemetry/AttemptEmitter.kt"
kotlinc_jvm -module-name moqui-telemetry-test -Xfriend-paths="$work/telemetry-kt" \
    -cp "$work/telemetry-kt:$work/telemetry-java:$stdlib" -d "$work/telemetry-test" \
    "$root/android-libs/moqui-telemetry/src/test/kotlin/org/moqui/telemetry/AttemptEmitterTest.kt"
java -cp "$work/telemetry-test:$work/telemetry-kt:$work/telemetry-java:$stdlib" org.moqui.telemetry.AttemptEmitterTest

echo "=== 5. Host-JVM: moqui-voice-models (ModelStore + ModelJob) ==="
mkdir -p "$work/models"
javac -nowarn -encoding UTF-8 -d "$work/models" -cp "$android_jar" \
    "$root/android-libs/moqui-voice-models/src/main/java/org/moqui/models/ModelStore.java" \
    "$root/android-libs/moqui-voice-models/src/main/java/org/moqui/models/ModelJob.java" \
    "$root/android-libs/moqui-voice-models/src/test/java/org/moqui/models/ModelStoreTest.java"
java -cp "$work/models:$android_jar" org.moqui.models.ModelStoreTest

echo "ALL SHARED MOBILE LIBS & SIGN-IN TESTS PASSED"
