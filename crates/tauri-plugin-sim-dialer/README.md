# tauri-plugin-sim-dialer

The default phone app: carrier calls on the app's own screen, the line per call, one call log and the screening of
the Blocked list, in the phone APK only (`crates/moqui-mobile`'s `sim-dialer` feature, which `phone` turns on). The
design is [Comms-Messaging2 §3](../../plans/archive/Comms-Messaging2.md#3-the-default-phone-app-sim-dialer).

- **Rust** (`src/`): the `SimHost` the app implements (moqui-mobile's `src/sim.rs`); the entry points of the shell's
  `sim_dial`, `sim_call_log`, `sim_lines` and `sim_role_request` (moqui-mobile's `src/commands.rs`); the pure rules:
  the line and its default (`line.rs`), the merged call log (`log.rs`), the screening's look (`screen.rs`); and JNI
  both ways (`src/android.rs`). The Blocked list's copy and its rules are moqui-mobile's (`src/screening.rs`).
- **Android** (`android/`, package `org.moqui.simdialer`): the in-call service and its native call screen, the
  screening service, the `DIAL` keypad, placing calls (`SimCalls.kt`, emergency numbers first), the role and the
  screening's 6-hour refresh. A library merged into the APK only with the feature, so the default APK has no call or
  phone permission or component. Its classes that Rust names are kept by `android/consumer-rules.pro`.

A member of moqui-mobile's workspace (its committed `Cargo.lock`), not the repository's. Test it there:

```sh
cd crates/moqui-mobile && cargo test -p tauri-plugin-sim-dialer
./moq test-clients mobile          # with moqui-mobile's tests, also with --features phone
```

The Kotlin and the manifest are checked statically by `cargo test -p moqui-client --test android_settings`; the JVM
tests of `SimCallRules` (`android/src/test`) run where a JDK 17 is. Build the phone APK with
`./moq android build --phone` ([Build-Test](../../docs/Build-Test.md#android-app)).
