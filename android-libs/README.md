# Shared Android libraries

Source that an Android app made from this repository's shell, or beside it, can compile in: the shipped app
(`crates/moqui-mobile`) uses none of it yet.

- `moqui-report`: an anonymous issue report with its own screen (`IssueReport.java`); an app gives its route and action in its
  manifest, or in `IssueReport.configure`, and the public key of its own issue service (below).
- `moqui-telemetry`: attempt events for a page (`js/telemetry.js`) and for Kotlin (`AttemptEmitter.kt`), off by default.
- `moqui-voice-models`: the download, check and removal of speech models (`ModelStore.java`, `ModelJob.java`).

## The reporter's key

`moqui-report` has no key of its own. An app gives its issue service's EC public key (X.509, in base64), by which the reporter
knows the service's address for its own, in its manifest:

```xml
<meta-data android:name="org.moqui.mobile.REPORT_PUBLIC_KEY" android:value="MFkwEwYH..."/>
```

or as `publicKey` of `IssueReport.Config`. A `Config` with no key leaves the one the manifest gave. With none at all, or one that is no such key, the reporter sends nothing: the log says so
for the developer (tag `IssueReport`), and the form says "This app is not set up to send reports."

## Tests

`android-libs/run-tests.sh` runs their tests on this machine, with no device or Gradle: it needs Node, a JDK, an SDK's
`android.jar`, and `KOTLIN_JARS`, a directory with the Kotlin compiler's jars (a Gradle distribution's `lib` has them) and
`org.json:json`.
