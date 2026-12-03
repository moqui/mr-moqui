# tauri-plugin-sim-dialer

The default phone app: carrier calls on the app's own screen, the line per call, one call log and the screening of
the Blocked list, in the phone APK only (`crates/moqui-mobile`'s `sim-dialer` feature, which `phone` turns on). The
design is [Comms-Messaging2 §3](../../plans/Comms-Messaging2.md#3-the-default-phone-app-sim-dialer).

- **Rust** (`src/`): the `SimHost` the app implements (moqui-mobile's `src/sim.rs`), the entry points of the shell's
  `sim_dial`, `sim_call_log`, `sim_lines` and `sim_role_request` (moqui-mobile's `src/commands.rs`), and JNI to the
  Kotlin (`src/android.rs`). The Blocked list's copy and its rules are moqui-mobile's (`src/screening.rs`).
- **Android** (`android/`, package `org.moqui.simdialer`): a library merged into the APK only with the feature, so the
  default APK has no call or phone permission or component. Its classes that Rust names are kept by
  `android/consumer-rules.pro`.

A member of moqui-mobile's workspace (its committed `Cargo.lock`), not the repository's. Test it there:

```sh
cd crates/moqui-mobile && cargo test -p tauri-plugin-sim-dialer
./moq test-clients mobile          # with moqui-mobile's tests, also with --features phone
```

The Kotlin and the manifest are checked statically by `cargo test -p moqui-client --test android_settings`; build
the phone APK with `./moq android build --phone` ([Build-Test](../../docs/Build-Test.md#android-app)).
