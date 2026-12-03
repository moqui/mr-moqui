# tauri-plugin-sim-sms

The phone's SIM texts: the mobile app as Android's default SMS app, in the phone APK only (`crates/moqui-mobile`'s
`sim-sms` feature, which `phone` turns on). The design is [Comms-Messaging2 §2](../../plans/Comms-Messaging2.md#2-the-phones-sim-texts-sim-sms);
the server's side and the calls between them are [docs/interfaces/SIM.md](../../docs/interfaces/SIM.md).

- **Rust** (`src/`): the `SimHost` the app implements (moqui-mobile's `src/sim.rs`) and the entry points of the shell's
  `sim_*` commands (`entry.rs`); the MMS PDU codec (`pdu/`); the room keys, as the server's (`keys.rs`); the state file
  (`state.rs`); the texts for the server, live and imported, fed to the outbox a few at a time (`queue.rs`,
  `import.rs`); the server's deliveries sent once (`send.rs`); and JNI to and from the Kotlin (`phone.rs`,
  `android.rs`).
- **Android** (`android/`, package `org.moqui.simsms`): a library merged into the APK only with the feature, so the
  default APK has no SMS permission or component: the role's receivers, service and compose activity, the provider
  (Android's Telephony store), `SmsManager`, the notifications, the role's RCS warning and the take's worker. Its
  classes that Rust names are kept by `android/consumer-rules.pro`.

A member of moqui-mobile's workspace (its committed `Cargo.lock`), not the repository's. Test it there:

```sh
cd crates/moqui-mobile && cargo test -p tauri-plugin-sim-sms
./moq test-clients mobile          # with moqui-mobile's tests, also with --features phone
```

The Kotlin and the manifest are checked statically by `cargo test -p moqui-client --test android_settings`; build
the phone APK with `./moq android build --phone` ([Build-Test](../../docs/Build-Test.md#android-app)).
