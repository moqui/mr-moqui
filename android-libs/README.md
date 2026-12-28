# Shared Android libraries

Source that an Android app made from this repository's shell, or beside it, can compile in: the shipped app
(`crates/moqui-mobile`) uses none of it yet.

- `moqui-report`: an anonymous issue report with its own screen (`IssueReport.java`); an app gives its route, action and public
  key in its manifest.
- `moqui-telemetry`: attempt events for a page (`js/telemetry.js`) and for Kotlin (`AttemptEmitter.kt`), off by default.
- `moqui-voice-models`: the download, check and removal of speech models (`ModelStore.java`, `ModelJob.java`).

`android-libs/run-tests.sh` runs their tests on this machine, with no device or Gradle: it needs Node, a JDK, an SDK's
`android.jar`, and `KOTLIN_JARS`, a directory with the Kotlin compiler's jars (a Gradle distribution's `lib` has them) and
`org.json:json`.
