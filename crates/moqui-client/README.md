# moqui-client

The client of a remote MR Moqui server, for the desktop app's client mode and the mobile app (configuration 3 of
[Mobile-Desktop](../../plans/archive/Mobile-Desktop.md), MD3 and MD4; how the desktop app uses it is
[docs/ui/Desktop-Client.md](../../docs/ui/Desktop-Client.md)). It has no Tauri, no framework and no async API (reqwest's blocking
client, so callers run on a plain thread), and builds for Android as well as the desktops. TLS is checked against the
OS trust store; on Android that needs the app to bundle `rustls-platform-verifier`'s Android component (its Maven
artifact) and call `rustls_platform_verifier::android::init_with_env` before the first request (as
[moqui-mobile](../moqui-mobile/README.md) does).

Each installed client is a device with its own login key. The host keeps the key and adds it to every request as the
`login_key` header; the page never holds it.

- `account`: the servers and users signed in on this device (`accounts.json` in a directory the host gives), the
  current one, and each one's device mode (personal or shared, set when it is added and never lowered). Plain
  `http://` only to this machine.
- `keys`: where the keys are kept. `KeyStore` is filled by the host with the OS key store; `FileKeyStore`, a 0600 file,
  is the fallback where there is none.
- `login`: password sign-in (REST `login` with `createLoginKey=true` and `deviceName`) and the second factor's code,
  through `moqui_lib::remote_login`, which `moqui tui --server` shares, on this crate's client and TLS policy;
  sign-out that revokes the key (`/rest/logout` with `revokeLoginKey=true`), the server's `/qapps/clientConfig` and
  the `clientApi` this client knows (`CLIENT_API`, 4) and what a server supports of the sync (`ServerSync`: its
  `clientApi` and `server.features`), and the key's renewal: its life from the device list
  (`key_period`), renewed when less than a third is left (`renew_due`, `/qapps/renewClientDevice`).
- `location`: a live location share sent from this device (plans/archive/Location-Sharing.md §3.4, the Android app's
  foreground service). Batches go to `/qapps/reportClientLocations` in order and the server acknowledges through a
  timestamp. For servers without batch support, a `Reporter` sends a single pending point to
  `/qapps/reportClientLocation` with the device key, waiting out a 429, passing over a stale point, sending with the
  server's time when the device's clock is off, and stopping at a 410, 404, another device's takeover or a sign-out;
  `post_form` posts a report or a stop within 15 seconds (`POST_TIMEOUT`), not the proxy's ten minutes.
- `proxy`: a page's request forwarded to the same path on the server with the key. Only plain request headers pass;
  cookies are dropped from the answer and a redirect to the server is pointed back at the app scheme.
- `lan`: the server reached on a local address when its name cannot be reached (plans/archive/Chat-Mesh.md §4.8): the
  pin and local addresses learned from the client config over the name, then remembered, entered, announced and
  DNS-SD-found addresses tried in turn with the ALPN `moqui-lan/1` and the key pinned (moqui-lib's `tls_pin`), the
  configured name kept in `Host`, the configured address checked again every minute, and the path (`internet`,
  `lan`, `offline`) for the shell ([Desktop-Client](../../docs/ui/Desktop-Client.md#reaching-the-server-on-the-lan)).
- `mesh` (feature `mesh`, off by default; the desktop app's default build and the Android app turn it on, the desktop
  with `mesh-serial` for its serial link): the account's own mesh radio, a path to its server when IP cannot reach it
  (plans/archive/Chat-Mesh.md §4.7): the radio on serial or TCP, or on a host app's own links (`HostRadios`: the Android
  app's USB and Bluetooth, CM10, open only while the app is in front unless kept in the background), with its thread
  (`radio`, polling on a timer), linking by a code sent from the radio and the command key (`link`), the outbox's chat
  send by mesh with the `clientRef`'s short form, to the other person's radio in a direct room with no server, and the
  command MAC (`send`, `line`), all through moqui-mesh's network trait with a driver per network opening the radio
  (`driver`: MeshCore built in, CM13), the server's lines and the peers' messages kept in the store, the radio's key
  kept in the key store, and the status ([Desktop-Client](../../docs/ui/Desktop-Client.md#the-mesh-radio)). `mesh_off.rs`
  without it.
- `socket`: `/notws`, `/callws` and the terminal's `/termws` held by the host for a page, connecting again after a
  drop with jittered waits; `/termws` carries binary frames, keeps every frame the page sent, and is never connected
  again by the host (its page attaches again with how far it got)
  (`moqui_lib::reconnect`), but not after a close for authentication.
- `cache`: the shell's settings, apps and counts as MD3 kept them in files, moved once into the account's store.
- `store`: an account's data for offline use, one SQLite file per account (`data/<account>.db`, owner-only, WAL,
  migrated by `user_version`): cached answers by path and sorted query; chat rooms and events, with the seq ranges
  held whole so an offline page stops at a gap; mail folders, threads and messages, replaced when re-read; the outbox
  of operations by `clientRef` (claimed atomically, ordered per target, recovered after a crash; a refusal's status and
  a conflict's server state kept); drafts; and their files beside it (`data/<account>.files/`); the cursors of the
  server's changes feeds and the progress of chunked uploads (MD5); what came by the mesh radio and the radio's
  counter (CM9). Past its size cap the least recently read cached
  reads go; never the outbox, drafts, files, folders or cursors. Synchronous, one connection: the host shares a `Store`
  in a `Mutex`.
  `store::forget` removes an account's. A disappearing chat event keeps its due time (`expire_ms`) and goes when it
  comes (`expire_chat_events`, by the server's clock as its answers give it); deleted rows are overwritten
  (`secure_delete`). No migrations before 0.1.0: the schema's revision is `SCHEMA_REV` in `PRAGMA application_id`, and
  a store of an earlier one is made again when it opens, its outbox, drafts and chunked uploads copied across (logged;
  the old file is kept as `.old` if a copy failed), the rest read again from the server.
- `conf`: `ClientConf`, the client's settings from the `<client-conf>` element of the Moqui XML conf, which the host
  hands over: `device-mode` (choose, personal, shared), `mirror-days`, `prefetch-rooms`, `prefetch-mail`,
  `store-max-mb` and `packages-max-mb`; a bad value is logged and its default used.
- `sso`: sign-in through the server's identity providers in the system browser (RFC 8252): a PKCE verifier and state,
  the server's `/sso/appLogin`, the hand-back's state checked, and the code taken with the verifier for a device key.

The client's core, what the desktop app's client mode and the mobile app run
([Desktop-Client](../../docs/ui/Desktop-Client.md)):

- `app`: `Client`, the state while the app runs as a client (the accounts, `keys::Keys`, the stores, the conf read
  once through the host, the comms app of each account, the mirror, the outbox's sender, the proxy and the pages'
  sockets), held by the host in an `Arc`; and `ClientHost`, what the host does for it: which account a page shows,
  whether a page is the shell, telling an account's pages of an outbox change, handing a page its socket's events,
  and checking a key the server answered 401 to. `keys::Keys` keeps the keys in memory over the host's `KeyStore`,
  with each account's chat store passphrases. `Client::shutdown` ends its threads and closes the pages' sockets (which
  hold it weakly), so a host that makes a new `Client` lets the old one and its stores go.
- `bridge`: the pages' sockets by id and page (`Sockets`, any `PageSocket`), `/notws` and `/callws` opened on the
  account's server (`open_remote`), and a client's `/notws` frames kept in the store, the heads marked stale on a drop,
  the mirror started and the outbox woken when the shell's opens.
- `stores`: each account's store, opened when first used and only while the account is kept; `offline`: the comms
  transitions' answers and rows kept, and answered when the server cannot be reached. The named layout
  list is also kept per account. On servers advertising `features.windowLayouts`, `sync::layout` applies
  each acknowledged `window-layout` change to the list as it leaves the outbox. Unsent changes remain
  visible through the outbox across restarts.
- `sync`: `push` (the chat pushes folded into the store, a gap in their numbers noted), `outbox` (the operations and
  drafts, their checks and limits), `flush` (the outbox sent from a thread of its own, with WebrootChat's retry rules,
  conflicts and chunked uploads), `mirror` (the current account's chat and mail read ahead) and `feeds` (the server's
  chat and mail changes feeds folded into the store, with a server at `clientApi` 4). Disappearing messages go by the
  `expired` push, the room feed's expiry marker and a sweep of what is due at each push, feed run and offline answer.
- `vault`: the vault crate's `ops::Session` run natively for the pages, one per page (plans/archive/Vault-Instances.md V5):
  idle and host locking, the app's rollback memory of each vault and item (`vault/<account>.seen.json`), and device
  memory, the open personal key wrapped for a time under a key of two halves, the device's in the host's key store
  (`vault::memory::MemoryKeys`) and the server record's, given only while the record is live
  ([Vaults](../../docs/security/Vaults.md#the-desktop-and-mobile-apps)).
- `packages`: the offline map packages ([plans/archive/Maps-Offline.md](../../plans/archive/Maps-Offline.md) §2.4), in
  `data/<account>.packages/<packageId>/<revision>/` (owner-only, outside the store's cap, within `packages-max-mb`):
  the server's list (`/apps/maps/Offline/packageList`), a download by ranges of 4 MiB with `If-Range` the package's
  tag into a part file resumed from its length, the whole file's SHA-256, the members unpacked with bounds (a stored
  zip read by its central directory: only what the manifest lists, each of its size and SHA-256, no path outside, no
  symlink, none past 2 GiB), the revision swapped in by rename; and the shell's `/__moqui-app/maps/<packageId>/<path>`
  answered from the files, one range as a 206 slice. `forget` goes with the store's.
- `speech` (feature `speech`, off by default; the desktop app turns it on, the Android app with its own `speech`
  feature): dictation and reading aloud on the device
  ([Machine-Learning](../../plans/archive/Machine-Learning.md) §2.10, M9): moqui-ml's engine with no node running the framework's
  speech models (`DeviceSpeech`: the catalog's `stt` and `tts` entries whose script is the framework's, from the `ml/`
  the app carries), the models in a directory the host gives (the desktop's: its node's own store, `runtime/models`), downloaded only when asked
  (`HttpFetch` over this crate's client, https only, resumed and hash-checked by the store), the engine made at the
  first call and shut down with the app ([Desktop-Client](../../docs/ui/Desktop-Client.md#speech-on-this-computer)).
  A download failed on the network goes on by range a few times. On the phone (`DeviceSpeech::phone`,
  `phone_config`): the CPU alone, one model at a time within 60% of the phone's memory, only while the app is in front
  (`set_foreground`: in the background the engine shuts down and the allocator's free memory goes back), and a
  download the person keeps to unmetered networks waits while the host's `Network` says the network is metered
  ([Mobile-Client](../../docs/ui/Mobile-Client.md#speech-on-this-device)). The proxy adds the account's key as the bearer of the gateway's two speech paths from the shell
  (`proxy::GATEWAY_SPEECH`).
- `modes` (what each device mode keeps), `renewal` (each key renewed on a thread before it runs out) and `assets` (the
  shell's own files and their CSP: on disk for the desktop, or embedded in the mobile app, `Assets::embedded`).

The threads are plain threads with blocking requests. The patterns follow `moqui tui --server`
(`crates/moqui-host/src/tui_remote.rs`).

## Test

```sh
cargo test -p moqui-client
cargo test -p moqui-client --lib speech    # speech on the device, fake model scripts on the engine (tests turn it on)
cargo test -p moqui-client --lib speech -- --ignored --nocapture   # timed, with runtime/models
./moq test-clients         # this crate's tests, then the Tauri glue's and the two apps' (outside the workspace)
scripts/check-android.sh   # clippy on this crate and moqui-mobile for both Android targets (an NDK, ~/Android/Sdk)
                           # (ANDROID_NDK_HOME, an SDK's, or brew install --cask android-ndk)
```

`tests/android_settings.rs` reads the mobile app's Android settings (`crates/moqui-mobile/gen/android`) that this
crate's TLS on the phone relies on, so the workspace's `cargo test` checks them on every push.
