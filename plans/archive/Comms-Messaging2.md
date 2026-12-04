# Comms Messaging 2

> Archived 2026-12-04: built. MG1 to MG12 (Dec 2 to 3) built §1's follow-ups and §2 to §5. Then the close-out
> (Dec 4), after a check of these designs against the code, built what they named that was not there yet: for the SIM
> texts, Import again, the last sign-out's role notice, the other APK's notice, the account and a typed number for the
> sync, dual SIM, blocked threads under Spam, the Blocked list refreshed after a block, the 15-minute line, the person
> card's SIM way, contact photos as room avatars, pictures from a phone-only thread, an MMS fetched by hand with the
> mobile-data hold, the read clear up to the server's read date, and Copy code; for the phone app, the conference after
> Merge and the long 1 for voicemail; the owner's own iMessage edits and unsends; a deleted book share waking the
> phones; and a phone's company and title over CardDAV. Also built: `check-android.sh` compiles the plugins' Kotlin,
> and a chat Reply's notification goes on Android 15. Each batch had a fresh review until its findings were minor. What
> is left is in [Future-Plans, Comms](../Future-Plans.md#comms) ("Left by Comms-Messaging2": a local user's photo on
> pushes, a contact's department, Core-Telecom, visual voicemail, BlueBubbles' socket.io and iMessage's other limits).
> The checks on a phone, with a Mac and with live providers are in
> [Testing-Needed](../Testing-Needed.md#comms-on-a-phone). The guides are [SIM](../../docs/interfaces/SIM.md),
> [iMessage](../../docs/interfaces/iMessage.md), [Sync](../../docs/interfaces/Sync.md),
> [RCS](../../docs/interfaces/RCS.md) and [Mobile-Client](../../docs/ui/Mobile-Client.md). The status lines below are
> as of the MG batches.

Status 2026-12-03: built (MG1 to MG12, Dec 2 to 3), each batch reviewed and its findings fixed; §1's follow-ups but row 6 (moved to Future-Plans), §2 to §5 designed here and built. Its desktop shell parts ran on a Mac on 2026-12-03 (the palette's Recent and saved finds, the verification dialog and the call bar, each after a fix; [Mobile-Desktop-Exit-Checks](../Mobile-Desktop-Exit-Checks.md#results)). Not yet tried on a phone, with iMessage or with live providers: the Android code is checked statically only (no NDK or JDK 17 on the build machine), and every phone, Mac and provider check is in [Testing-Needed](../Testing-Needed.md#comms-on-a-phone). §1's Status lists what each phase built. The questions it asked are decided (§7, 2026-11-30). The first plan, [Comms-Messaging](Comms-Messaging.md), is
archived with its phases 0 to 22 built (2026-11-16 to 18): the phone layout, notifications, E2EE labels and E2EE by
default, calls, reactions and details, the user's own number, business RCS and its rich features, block and spam,
GroupMe, scheduled send, disappearing messages, invite links, text members of a room, events, stickers and location,
screen security, and people across networks. Its design stays the reference for all of these, and its §19.1 holds
the decisions made; the guides are [Comms](../../docs/tools/Comms.md), [Mobile-Client](../../docs/ui/Mobile-Client.md),
[Chat-Bridges](../../docs/interfaces/Chat-Bridges.md), [SMS](../../docs/interfaces/SMS.md), [RCS](../../docs/interfaces/RCS.md)
and [GroupMe](../../docs/interfaces/GroupMe.md).

This plan carries what that plan left: the small follow-ups its phases named (§1), and the four pieces of its §17 that
are next: the phone's SIM texts (§2), the default phone app (§3), the Android contacts sync (§4) and the iMessage
adapter (§5). Each of §2 to §5 needs a design before it is built. The checks on a real phone and with live providers
are in [Testing-Needed](../Testing-Needed.md#comms-on-a-phone); the rest of §17 (the Signal adapter, history imports,
encrypted polls and events, GIF search, personal RCS, the "Left out" lists) is in [Future-Plans](../Future-Plans.md#comms).

Contents: [1 follow-ups](#1-follow-ups) · [2 SIM texts](#2-the-phones-sim-texts-sim-sms) ·
[3 default phone app](#3-the-default-phone-app-sim-dialer) · [4 contacts sync](#4-android-contacts-sync) ·
[5 iMessage](#5-imessage-adapter) · [6 order](#6-order) · [7 decisions](#7-decisions)

## 1. Follow-ups

What the built phases left, from their status entries in the archived plan, checked against the code on
2026-11-29. Size: small is under about 150 lines in one or two files with no new design; medium is more files or a
client and server part.

### Features

| Item | Size | Where | Source |
|---|---|---|---|
| RCS: several numbers on one RCS bridge, with per-person routing and the opt-out across them (today one number per bridge) | medium | `moqui-channels` `sms.rs`, `providers/{twilio,sinch}/rcs.rs`, `Voice.js` | phase 10 |
| RCS only, per room and per message: a stored room field and a composer option (today only bridge-wide, `smsFallback` false) | medium | `ChatEntities.xml`, `Chat.qvue`, `Sms.js` | phase 10 "Left out" |
| RCS: our read receipts out, with a setting of their own | small | `chat_bridge_provider.rs`, the RCS modules, Settings › Chat | phase 13 |
| RCS: rich messages (chips, cards) in direct sends and from the terminal | medium | `ChatRich.js`, `ChatTui.xml` | phase 13 |
| Android: a reminder's notification shows its body and opens the message, not only the app (the APK shows the title only) | small | `ChatNotifications.kt`, `push.rs` | phase 15 |
| A message scheduled in an encrypted room sent by the phone app in the background (today only when the app is open) | medium | `moqui-mobile` `push.rs`, `WebrootChat.js` | phase 15 |
| A chat push carries the sender's avatar | small | `chat_push.rs`, `ChatNotifications.kt` | phase 2 |
| Moving a call on the direct (peer-to-peer) path goes through the media server first, with a short gap: move it on the direct path | medium | `WebrootCall.js`, `Calls.js` | phase 4 |
| The desktop and mobile shell's palette has no Recent or Saved finds (the web palette has them; the shell keeps no titles) | small | `crates/moqui-desktop/shell/screens/Root.qvue` | phase 8 |
| Threads: a message with no reply is not a thread; the mail line on a person's chats reads only the latest 300 matching messages of 180 days | small | `find#ChatThreads`, `mailLines` in `WebrootChat.js` | phase 8 |
| A verification request from another person while no encrypted room is open shows only on My devices: show it in the shell | small | `WebrootCrypto.js`, `Devices.qvue` | phase 3 |
| The phone's calling account: its on or off is not read (Telecom asks `READ_PHONE_NUMBERS`), so the check says "on" only once a number came through it | small | `DialAccount.kt`, `PushCheck.kt` | phase 9 |

### Tests

| Item | Where | Source |
|---|---|---|
| The SDK forwarding room keys to a verified device that has no key backup | `basic-comms/test/client/CryptoFlow.spec.js` | phase 12 |
| A GroupMe direct conversation's person (`ext:`) has no server spec of its own | `basic-comms/test/BasicCommsPeople.spec.js` | phase 22 |
| Browser walks of what has none: Send later, its bar and list, Remind me and Activity's reminders (not added to `ShellSync`: the basic-comms client suite was at 11.4 s of 12 s); the invite dialogs and the join page; Add by phone number; the spam rail's chip, banner and menus. They go in acceptance (§7) | `basic-comms/test/acceptance/client/` | phases 11, 15, 17, 18 |

### Status

Built 2026-12-02 (Android parts read and checked statically only; their phone checks are in
[Testing-Needed](../Testing-Needed.md#comms-on-a-phone)):
- **MG1**, row 1: several numbers on one RCS bridge; a person's RCS messages go to the room on the number they last
  texted with (no stored home number: the newest pair room wins, else the home number); a STOP, START or HELP to any
  number of the bridge is written for all of them. Row 3: our read receipts out for Sinch (`read_message_event`), behind
  the per-user Read receipts to RCS (off by default) and a bridge's `readReceipts`; Twilio documents none
  ([RCS](../../docs/interfaces/RCS.md)).
- **MG2**, row 5: a reminder shows its body and opens the room at the message. Row 7: a push carries `senderUserId` and
  an outside sender's https avatar link; the phone draws initials and fetches an outside avatar. A local user's picture
  waits for the server to keep one (mr-boss keeps one now; the push's part is in Future-Plans). Row 12: the calling account's on or off read where Telecom allows it (Android 8 to
  11 and 15 on; 12 to 14 with `READ_PHONE_NUMBERS`, asked from the check after a reason), the new `disabled` row.
- **MG3**, row 8: Move to this device stays on the direct path (a second peer connection, the media server only when it
  fails within 8 s). Row 9: the shell palette's Recent and Saved finds. Row 10: the mail line asks per person; a
  message with no reply stays no thread, since Reply in thread stores nothing until the first reply. Row 11: another
  person's request to verify shows in Chat in any room and in the shell where no screen shows it. T2 built, with the fix
  it found (a GroupMe person's best way).
- **MG4**, row 2: RCS only per room (`ChatRoom.rcsOnly`, `set#RoomRcsOnly`) and per message (`content.rcsOnly`,
  Send's menu), over the bridge's `smsFallback`; a failed RCS only send is `rcsOnlyFailed`. Row 4: `rich` on
  `send#BridgeDirect` and `send#SmsMessage` (no pictures: the media endpoint serves only a delivery's files), and the
  terminal's Card or buttons form.
- **MG6**: T1 in acceptance (`EncryptedChatFlow`); the walks `ChatInvites`, `ChatPhoneNumbers`, `ChatSpam` and
  `ChatSendLater`.
- **MG7a** (§4, the framework and Rust part): vCard in `moqui_lib::pim` with PHOTO; the `carddav` app password bound to
  a device key (refused once its key ends), its two `/qapps` transitions and the clientConfig flag; the push kind
  `contactsChanged` with `loginKeyList`, a ring's `callerNumber` and a chat push's `senderAddress`, sealed;
  `moqui_client::carddav`. No grant of `create#UserAppPassword` to every user: the transition checks the recent sign-in.
- **MG8** (§5): the iMessage adapter `bluebubbles` (feature `imessage`, Maximal only), `CoreQuery` webhooks,
  `reply_to_remote_id`, `adapterMap`, Settings › Chat and System › Chat Bridges; not yet tried with a Mac.
- **MG11** (§2, the server part): `CbtSim`, `SimServices` and the five `/qapps` calls, the `sim` adapter (Wait, the
  phone's push), `simSend`, the phone's clear, backfill and `sentDate`. Added to the design: the item field `members` (a
  group's first text) and `ChatRoomBridge.metadataJson`; the server marks an item backfill when its `originDate` is more
  than 10 minutes old; Delete rooms removes the texts by retention within a day.
- **MG7b, MG7c** (§4, mr-mantle and the phone): PHOTO in Mantle's cards (`store#CardPhoto`, the served `card.png`), the
  real-time feed MantleContactDav and its `contactsChanged` pushes; the Android account, sync adapter and caller names;
  an edit during a sync kept. A framework fix found on the way: a DataFeed's ids of a timestamp-keyed record match its
  document's `_id`.
- **S0, M3, D** (§2, §3): the phone APK's scaffolding (`--phone`, the plugin crates, `SimHost`, the `sim_*` commands,
  the outbox kinds), the SIM threads in Chat, and the default phone app (`sim-dialer`). MG11's review fixes: simIn
  answers per item under one set of rules (SIM.md, In), an import dates its rooms only up to itself and adds nothing
  unread, `store#RoomBridge` refuses personal bridges, "not connected" after about 2 minutes.
- Row 6 moved to [Future-Plans](../Future-Plans.md#comms) with its design. T1 goes to acceptance (the client budget), not
  `CryptoFlow`.

## 2. The phone's SIM texts (`sim-sms`)

The app becomes Android's default SMS app for the phone's own SIM, as an optional build. From the archived plan's §10,
§13.4 and §15.

**Decided** (archived §10, §19.1):
- A cargo feature `sim-sms` in `moqui-mobile` turns on an optional crate `tauri-plugin-sim-sms`, whose Android library
  is merged only with the feature, so the default APK asks for no SMS permission. Release builds make the default APK
  and one "phone" APK with `sim-sms` and `sim-dialer` (§3), a direct download only, not on Google Play (§7).
- The plugin has what the default SMS role needs: an `SMS_DELIVER` receiver, a `WAP_PUSH_DELIVER` receiver for MMS, the
  `RESPOND_VIA_MESSAGE` service, and the `sms:`, `smsto:`, `mms:` and `mmsto:` links.
- SIM texts stay on the phone by default. A per-user switch, off by default, syncs SIM threads to the server as rooms,
  so they show on the desktop and the web; the switch says synced texts are stored on the server. Both are in the
  first version.
- Taking the role: before Android's role dialog the app says that RCS chats on this SIM fall back to SMS and MMS while
  MR Moqui is the default SMS app, and come back if Google Messages is made the default again; the user chooses (§7).
- MMS through Android's own `SmsManager.sendMultimediaMessage` and `downloadMultimediaMessage`, which do the carrier
  and APN part; the plugin encodes and decodes the MMS PDUs itself, with no outside library (§7).
- The SIM and a Google Messages for Web bridge (if one is ever built, [Future-Plans](../Future-Plans.md#comms)) never
  serve the same number.

**Design** (MG9, checked against the code, the Tauri crates in the cargo registry and Android's reference, 2026-12-02;
revised after a review the same day).

*The phone APK*, shared with §3.
- Two crates, `crates/tauri-plugin-sim-sms` and `crates/tauri-plugin-sim-dialer`, each a Tauri plugin crate as
  `tauri-plugin-notification` is: `links = "tauri-plugin-sim-sms"` (the name; `tauri_plugin::Builder` refuses a crate
  without it, tauri-plugin 3.0.0-alpha.4 `build/mod.rs:161-162`), `tauri` (`=3.0.0-alpha.6`) as a direct dependency (the
  builder reads `DEP_TAURI_ANDROID_LIBRARY_PATH`, `build/mobile.rs:122-126`), `tauri-plugin` as a build dependency, and
  a `build.rs` of `tauri_plugin::Builder::new(&[]).android_path("android").try_build()`. For an Android target that
  copies tauri's Android API into `android/.tauri` (the crate's `.gitignore` has `android/.tauri` and `android/build`)
  and prints the crate's `android_library_path` (`build/mobile.rs:119-137`), and moqui-mobile's tauri-build writes each
  `DEP_<NAME>_ANDROID_LIBRARY_PATH` into the gitignored `gen/android/tauri.settings.gradle` and
  `app/tauri.build.gradle.kts` as a Gradle project the app depends on (tauri-build 3.0.0-alpha.4 `mobile.rs:146-200`).
  An optional dependency that is off runs no build script, so its library, manifest and permissions are not in the APK.
  The Tauri CLI's first build of a target runs cargo with the features (tauri-cli 3.0.0-alpha.6
  `mobile/android/build.rs:158-168, 213-216`), so the includes exist before Gradle reads them.
- moqui-mobile `Cargo.toml` (its own workspace, `:74-75`): the two as optional path dependencies, and
  `[features] sim-sms = ["dep:tauri-plugin-sim-sms"]`, `sim-dialer = ["dep:tauri-plugin-sim-dialer"]`,
  `phone = ["sim-sms", "sim-dialer"]`. The crates are members of moqui-mobile's workspace (`members` there, `workspace =
  "../moqui-mobile"` in their `[package]`), so they share its committed `Cargo.lock` (resolved for every feature: a phone
  build changes no lock) and test with `cargo test -p tauri-plugin-sim-sms` in `crates/moqui-mobile`. With
  `package.workspace` set, the root workspace needs no exclude; `crates/README.md` lists them with the apps.
- No Tauri commands of their own. The shell's `sim_*` commands are moqui-mobile's (`commands.rs`, `lib.rs`
  `generate_handler` :105-179, `build.rs` `COMMANDS`, `capabilities/main.json`), registered in every build, so the ACL
  never names a permission a build lacks. Without the feature each answers `{unavailable: true}`; with it, it calls the
  crate. Each checks the shell page first, as `contact_names` does (`commands.rs:674-698`). The whole list, made by
  the scaffolding so no later agent edits those four files: `sim_state`, `sim_role_request` (`sms` or `dialer`),
  `sim_sync_set`, `sim_import`, `sim_lines`, `sim_threads`, `sim_thread`, `sim_send`, `sim_read`, `sim_delete` (§2), and
  `sim_dial`, `sim_call_log` (§3).
- Rust to Kotlin is direct JNI, as the app's: each crate has its own `android.rs` with `with_context` and `app_class`
  (moqui-mobile `android.rs:926-937`), which load `org.moqui.simsms.*` and `org.moqui.simdialer.*` through the app's
  class loader (a library's classes are in the app's dex). Kotlin to Rust: `Java_org_moqui_simsms_SimSmsNative_*` and
  `Java_org_moqui_simdialer_SimDialerNative_*` exports in the crates, in the same `libmoqui_mobile.so` since moqui-mobile
  calls each crate's `init`. The packages are outside `org.moqui.mobile` so the keep-rule scan can name each by its own
  prefix (its export parser takes the first `_` part after `Java_org_moqui_mobile_` as the class,
  `android_settings.rs:707-717`).
- A library cannot depend on `:app`, so the crates' Kotlin names no `org.moqui.mobile` class: a receiver that started
  the process loads the library through `org.moqui.mobile.Native.ensure` (`Native.kt:106-117`) by reflection, and
  opens the app by class name. The app's Kotlin names no plugin class either (it would not compile without the
  feature); what passes between them goes through Rust.
- Each crate defines a host trait, `SimHost`, that moqui-mobile implements: the data directory; queue an outbox
  operation for an account (`native.rs` `queue_op` :676), which may answer that the outbox is full; count an account's
  waiting operations of a kind; post through `ProxyPoster` (:294); tell the page (`tell_page` :191); keep a link's
  payload under a nonce (as `make_dial_link` :114); and the screening copy (`screening(number)`: blocked, and whether
  unknown callers are silenced; `refresh_screening()`), kept in moqui-mobile (`src/screening.rs`, §3) so a build with
  one crate has it. `Native.init` (`native.rs:1112`) installs it, so a cold start has it before the first call. The
  scaffolding writes every method, with the bodies the later agents fill.
- Pushes: as §4 routes `contactsChanged`, `Push.onMessage` (`Push.kt:91-122`) opens a sealed `simSend` with
  `Native.openPush` and hands it to `Push.onOpened`, where a UnifiedPush message also arrives
  (`UnifiedPushService.kt:103`); `onOpened` gives it to a new `Native.pluginPush(dataDir, account, kind, json)`, which
  hands it to the crate of that kind (dropped in a build without it).
- Links: each crate has a translucent trampoline activity for the intents its role needs (`SimComposeActivity`,
  `SimDialActivity`, below). It keeps the intent's numbers and text with Rust under a nonce and starts `MainActivity`
  by class name with `org.moqui.mobile:/sim?nonce=` or the existing `/dial?nonce=` (`dial.rs`), which `lib.rs` routes
  (`RunEvent::Opened` :447). So `MainActivity` and the app's manifest gain nothing, and a link sent to the exported
  activity alone opens nothing.
- `./moq android dev|build --phone` (`scripts/moq/desktop.sh` `task_android` :191-281) passes `--features phone` to
  `cargo tauri android`, and sets `MOQUI_ANDROID_APP_ID` (`org.moqui.phone`) and `MOQUI_ANDROID_APP_LABEL` ("MR Moqui
  Phone") unless they are set (the "Another app" variables, `build.gradle.kts:31-36`), and passes the default build's
  id as `MOQUI_ANDROID_DEFAULT_APP_ID`. Decided (2026-12-02): its own id, so it installs beside a Play copy of the
  default APK (whose signing key is Google's). Its first start, when the other app is installed, says to remove it so
  notifications do not come twice; `build.gradle.kts` puts the default id in a manifest placeholder for the sim-sms
  crate's `<queries><package>` (Android 11 hides other packages without it). A release makes both: `build --release`,
  then `build --release --phone`.
- FCM: `google-services.json` must also have a client for the phone APK's package (one file holds several; the
  google-services plugin fails a build whose `applicationId` has none), which the operator adds in the Firebase
  project; README "Another app" says so. Without FCM, `simSend` comes by UnifiedPush where the phone has a distributor;
  with neither, the phone takes at start, when it comes to the front and every 15 minutes (a WorkManager job of the
  crate while the sync is on), and the room's line says "Your phone checks every 15 minutes".
- Checks: `scripts/check-android.sh` adds a clippy run of moqui-mobile with `--features phone` and of the two crates;
  `./moq test-clients mobile` (`scripts/moq/test.sh` `CLIENT_CRATES`) runs the crates' tests and moqui-mobile's with
  `--features phone`.
- What runs here: the Rust of both crates (host tests), the server and its specs, and `android_settings`. The Kotlin,
  the manifests and Gradle are checked statically only; the phone checks are in Testing-Needed.

*Taking the role.*
- The shell's phone check (`crates/moqui-desktop/shell/screens/Root.qvue`, `pushRows` :242) gets, in the phone APK only
  (`sim_state`: `{sms: {built, held, syncAccount}, dialer: {built, held}}`), the rows "Default texting app" and "Texts
  on the server" (and §3's "Default phone app"; the scaffolding adds all three). Decided (2026-12-02): the role is
  offered only while an account is signed in, and there is no SIM-only Chat with none (texts still arrive, notify and
  take a reply).
- Make default: the warning first, in a dialog of the app's (`ObscuredTouches`, as `DialAccount.fix` does): "While MR
  Moqui is your texting app, RCS chats on this SIM fall back to SMS and MMS. They come back if you make Google Messages
  the default again." Continue or Cancel; then `RoleManager.createRequestRoleIntent(ROLE_SMS)` (Android 10+), or
  `Telephony.Sms.Intents.ACTION_CHANGE_DEFAULT` with the package below it (minSdk 26). Android grants the role's SMS
  permissions with it; the check asks for any it did not.
- Losing the role (another app made default): the row says so, the receivers do nothing, and the synced bridge waits.
  At the last sign-out the app shows "MR Moqui is still your texting app" with Change, which opens Android's default
  apps settings: no app can give a role back by itself.

*The Android parts* (`android/src/main`, package `org.moqui.simsms`).
- The manifest (merged only with the feature): `SEND_SMS`, `RECEIVE_SMS`, `READ_SMS`, `RECEIVE_MMS`, `RECEIVE_WAP_PUSH`,
  `READ_PHONE_STATE` (the SIMs, `getActiveSubscriptionInfoList`); `SmsDeliverReceiver` (`SMS_DELIVER`, permission
  `BROADCAST_SMS`), `MmsDeliverReceiver` (`WAP_PUSH_DELIVER`, mime `application/vnd.wap.mms-message`, permission
  `BROADCAST_WAP_PUSH`), `SimRespondService` (`RESPOND_VIA_MESSAGE` with `sms`, `smsto`, `mms`, `mmsto`, permission
  `SEND_RESPOND_VIA_MESSAGE`), `SimComposeActivity` (`SENDTO` with those schemes; `SEND` and `SEND_MULTIPLE` by MIME
  type: `text/plain`, `image/*`, `video/*`); `SimSentReceiver` (not exported: the sent and delivered intents); a
  `FileProvider` `${applicationId}.simsms` for the MMS files the phone process reads and writes.
- The store is Android's Telephony provider. As the default SMS app the app writes every message: a received SMS into
  `Sms.Inbox` (its parts joined), a sent one into `Sms.Sent` (then its status from the sent intent), an MMS into
  `Mms` with its `addr` rows and its parts (`content://mms/part`, which keeps the bytes). The app keeps no copy; its
  views read the provider. Read and seen are set there when a thread is opened.
- A received text: the receiver writes it, then notifies (a MessagingStyle notification of its own channel "Texts",
  the sender's name and photo from `ContactsContract.PhoneLookup`), with Reply (RemoteInput, sent on the same SIM) and
  Mark read. A number on the Blocked list (the screening copy, `SimHost.screening`) is written but not notified, and
  its thread is shown under Spam and blocked.
- Sending: the SIM's `SmsManager` (`createForSubscriptionId` from Android 12; `getSmsManagerForSubscriptionId`,
  deprecated at 31, below) `sendMultipartTextMessage` with a sent and a delivery
  intent per part; an MMS (pictures, more than one recipient, or a text over the carrier's
  `MMS_CONFIG_SMS_TO_MMS_TEXT_THRESHOLD`) through `sendMultimediaMessage`. The SIM: the thread's last used, else
  Android's default SMS subscription; a dual-SIM phone shows the SIM on each message and in the composer.
- A received MMS: `MmsDeliverReceiver` hands the push's PDU (the intent's `data` byte-array extra, with its
  `subscription` extra; not `getData()`) to Rust, which decodes it and answers its type. An m-delivery-ind (134) or an
  m-read-orig-ind (136) is a receipt of a sent MMS (delivered, read), matched by its Message-ID. An
  m-notification-ind (130): Kotlin writes it as a pending message and calls `downloadMultimediaMessage` with its
  `Content-Location` and a file of the FileProvider; the result's m-retrieve-conf is decoded in Rust (its
  `X-Mms-Retrieve-Status` not OK leaves the message failed to download, with Retry) and written to the provider, then
  the file is deleted. Then, as AOSP's Messaging does, an m-notifyresp-ind (Retrieved) through
  `sendMultimediaMessage`, or an m-acknowledge-ind for one fetched later by hand; a carrier whose config says no
  (`SmsManager.getCarrierConfigValues`) gets none. Download is automatic on mobile data unless the user turns it off.
- Pictures are scaled in Kotlin (`Bitmap`, JPEG) to fit the carrier's `MMS_CONFIG_MAX_MESSAGE_SIZE` less the headers;
  another file over it is refused with `mediaTooLarge` (so a synced send goes as its words alone, `FILE_REFUSALS`,
  `chat_bridge.rs:278`).
- The SIMs' own numbers: `SubscriptionManager.getPhoneNumber(subId)` from Android 13, `TelephonyManager`
  (`createForSubscriptionId`) `getLine1Number` below. Android's reference names `READ_PHONE_NUMBERS`, but Telephony's
  phone-number check also takes `READ_SMS` (`TelephonyPermissions.checkReadPhoneNumber`), which the default SMS app
  holds; so the app's `READ_PHONE_NUMBERS` stays as it is (Android 12 to 14, asked only by the calling account check,
  `android_settings.rs:1568`). Checked on a phone (Testing-Needed). A SIM that reports none: the number the user types
  once when the sync is turned on. A group leaves the SIM's own number out; without one, it shows among the people.
- Numbers are made E.164 on the phone with `PhoneNumberUtils.formatNumberToE164` and the SIM's country
  (`SubscriptionInfo.getCountryIso`). A sender that is no number there (a short code, 72345; an alphanumeric sender,
  AMAZON) keeps its own text, lower case, as `x:<text>`.

*MMS PDUs*, `crates/tauri-plugin-sim-sms/src/pdu/`, written from OMA-MMS-ENC 1.2 and WAP-230 (WSP), no outside
crate; pure Rust, host-tested:
- `wsp.rs`: uintvar (at most 5 bytes), short and long integers, value-length, text and quoted strings,
  encoded-string-value (its charset: UTF-8, US-ASCII, ISO-8859-1, UTF-16; others read as Latin-1), the well-known
  content types and parameters (charset, type, start, name, filename), and the date.
- `headers.rs`: the MMS headers by their codes, in the order the spec wants (`X-Mms-Message-Type`, `Transaction-Id` and
  `MMS-Version` first, `Content-Type` last); an unknown header is skipped by its value's shape. Addresses as
  `+15551234567/TYPE=PLMN`, From as the insert-address token.
- `multipart.rs`: the multipart body (count, then each part's headers and data), with `Content-ID`,
  `Content-Location` and `Content-Disposition` (its `filename`), and part headers in text form (a token name and a
  text value) as well as by code; at most 20 parts and one level of nesting.
- `mod.rs`: `encode` of m-send-req (128: To, Cc, Subject, Date, Delivery-Report, Expiry, and a `multipart/related` body
  whose start is a SMIL part laid out from the parts: the text, then each picture), m-notifyresp-ind (131) and
  m-acknowledge-ind (133); `decode` of m-send-conf (129: Response-Status and Message-ID), m-notification-ind (130),
  m-retrieve-conf (132: `X-Mms-Retrieve-Status`; also a `multipart/mixed` body, and a message with no SMIL),
  m-delivery-ind (134: Message-ID, To, Status) and m-read-orig-ind (136: Message-ID, Read-Status). The parts kept:
  `text/plain` (its charset), `image/jpeg`, `png`, `gif`, `webp`, `video/3gpp` and `mp4`, `audio/amr` and `mp4`,
  `text/x-vcard`; others are kept as files with their type. A group is several To (and Cc) addresses.
- Limits: a PDU over 2 MB, a part over the PDU, a length past the end and nesting past one level are errors, never
  a panic. A header that does not parse is an error when the PDU needs it (the message type, `Transaction-Id`, a
  notification's `Content-Location`); another one is left, with the headers after it.

*The synced SIM thread.*
- Bridge type `CbtSim` (description "SIM texts", `optionValue` SIM, `enumCode` sim, `sequenceNum` 16, after MG8's
  `CbtIMessage` 15; the seeds end at `CbtMeshCore` 14, `ChatEntities.xml:731`); adapter `sim`.
- One `ChatBridge` per phone install of a user, found by two new plain fields (configJson is encrypted and cannot be
  queried): `deviceInstallId`, a random 128-bit id the crate makes once and keeps in its state file (it lasts across
  sign-outs and key renewals; an uninstall or cleared data makes a new one), unique with `ownerUserId` for `CbtSim`;
  and `deviceLoginKey`, the hash of the device key that last posted (`ec.user.loginKeyId`, `JS-Core-API.md:137`), which
  every post from the phone sets, so a renewal (`move_device_key`, `login.rs:1638`) or a sign-out and sign-in needs no
  hook: the next post writes the new key, and the bridge and its rooms stay. `configJson`: `{phoneName, lines: [{subId,
  number, carrier, countryIso}], importDone}`.
- The key is checked live on use, as §4 checks its app password's: a post is taken only from the bridge's owner with a
  device key (`ec.user.loginKeyKind` `device`) and the bridge's `deviceInstallId`; the adapter pushes only to a
  `deviceLoginKey` whose UserLoginKey row is there and not past its `thruDate`, and else waits with "Your phone is
  signed out of this account".
- Turning it on (the "Texts on the server" row, in an account the user picks when several are signed in): the switch
  says "Your texts and pictures on this phone's SIM will be stored on the server, so they show on your other devices."
  Then `/qapps/simBridge` (POST, a device key only, with the install id, the phone's name and the lines;
  `SimServices.store#SimBridge`: the user's bridge of that install made, or enabled again) and the import starts. The
  phone also posts it at each start, as a check-in. Off: the bridge is disabled, and the user chooses to keep the synced
  rooms or delete them. Allowed by `chat@sim-sync` (new, true). It and `chat@sim-send-wait-hours` (new, 72) go on the
  `<chat>` element beside `groupme-self-service` (`MoquiDefaultConf.xml:133`), in its comment (:98) and in the XSD;
  the client config says `features.simSync` (`qapps.xml:42-96`).
- Rooms: one a SIM thread, made by a new `org.moqui.chat.SimServices.ensure#Room` (new `SimServices.xml` and `Sim.js`,
  as `Sms.js` `ensurePairRoom` :159): a `CrtExternal` room the owner owns, so the shell names it from the phone's
  contacts as it does an SMS pair room. `externalRoomId`: the other number in E.164 for a thread of one, `x:<text>` for
  a sender that is no number, `g:` and the first 32 hex digits of the SHA-256 of the sorted keys for a group, its keys
  in `externalRoomName` and the mapping's metadata. A room is made by the first message of a thread; ingest refuses an
  unmapped room (`noMapping`, `ChatBridgeServices.xml:418`).
- People: `ChatPeople.js` makes a `tel:` key only from an `ours/theirs` id (:208-210), so a SIM room gets a branch of
  its own: network `sim` with a bare E.164 id is `tel:` (no `fromNumber`); an `x:` or `g:` room is no person, as a
  group SMS room is not.
- In (a text on the phone reaches the server): new outbox kind `sim-in` (`moqui-client/src/sync/outbox.rs`, beside
  `mail-send`, whose files it shares; target the room's key, so a room's go in order), posted by the sender and
  `FlushWorker` to `/qapps/simIn` through the proxy with the device key. Each operation stays within the outbox's
  limits (`outbox.rs:65-76`): at most 48 KiB of JSON, 20 files and 50 items. An item is `{type message,
  externalRoomId, externalEventId, externalUserId, text, originDate, subId, ownerEcho, files: [index]}`:
  `externalEventId` `s:<_id>:<date>` (an SMS) or `m:<_id>:<date>` (an MMS) of the provider's row, so an id the provider
  reuses after a delete is another message; `externalUserId` the sender's key; a message the user sent on the phone is
  `ownerEcho`. Ingest takes at most 10 files a message (`ChatBridgeServices.xml:56`, :406), so an MMS with more (the
  PDU code keeps up to 20) is two items, the second `m:<_id>:<date>:2` with the rest of the files and no text.
- The crate's own queue: what waits to go (live texts and the import) is kept in the crate's state file, and the
  crate gives the outbox at most 5 `sim-in` operations of the account at a time, counting them by `SimHost`; more go as
  those are sent. So the outbox's 50 operations (:826, "The outbox is full") always have room for the user's chat sends,
  and a full outbox only leaves a text in the crate's queue.
- `/qapps/simIn` (POST; refused unless the request is the bridge's owner's device key with the bridge's install id,
  as above): `SimServices.receive#SimItems` reads only the item fields above (any other is refused), checks each key
  (E.164, `x:`, `g:`), stores the uploaded files as the bridge's inbound media and sets each item's `media` itself to a
  `sim:upload/<id>` URL that the adapter's `fetch_media` reads, once, from the server's own store, never a URL from
  the phone. It ensures the rooms and calls `ingest#Event` with `transportVerified` under the bridge's webhook mark, as
  `XmppFederation.js` `ingestMarked` does (:434-446; `chat_bridge_web.rs:94`). So `ownerEcho` is honored (it needs both,
  `ChatBridgeServices.xml:90-111`) and a repeat is dropped by ChatEventExternal's unique key (`ChatEntities.xml:826`).
  Every post from the phone sets the bridge `CbsConnected` with `lastStatusDate` and its `deviceLoginKey`.
- Dates: `ingest#Event` takes an item's `backfill` (with `transportVerified` only), and `send#Message`
  (`ChatServices.xml:2560`) gets a new `sentDate` parameter (honored only with `sourceChatBridgeId`): a SIM item's
  message keeps its `originDate` as `ChatEvent.sentDate` (`ChatEntities.xml:232`), and a backfilled one notifies nobody.
  iMessage's backfill (§5) can use the same.
- Out (a text from the desktop goes through the phone): the adapter (`crates/moqui-channels/src/sim.rs`, no feature,
  in `adapters()` `lib.rs:75-95`) has no network, and `keeps_status` true, so a start does not mark the bridge
  connected (`chat_bridge.rs:1258-1263`). Its `deliver` reads the delivery's row through `facade()`, as the mesh
  adapter does (`mesh/mod.rs:563-577`): older than `chat@sim-send-wait-hours` it is `Failed` `phoneUnreachable` ("Your
  phone did not send it"), which the user may retry; else it answers `Wait` ("Waiting for your phone", 10 minutes),
  which counts no attempt (`chat_bridge.rs:1665-1682`).
- The push, at most once a bridge in 5 minutes on a node (a deliver within that answers `Wait` with no push), and only
  to a live `deviceLoginKey`: `send#WebPush` with `kind` simSend and §4's `loginKeyList`; FCM data `{kind, pushId,
  chatBridgeId}` sealed to the device's keys, high priority, 10 minutes to live, one collapse key a bridge. FCM may
  lower the priority of a high-priority push that shows nothing, so the push only starts the crate's expedited
  WorkManager job (`setExpedited`), which does the take; a start, the front and the 15-minute job (when there is no
  push service) take as well.
- Status: the adapter writes it itself. A `Wait` for a delivery older than 2 minutes sets the bridge `CbsNotConnected`
  with "Waiting for your phone" (through `facade()`, only when it is connected, so once); the phone's next post sets it
  back. The room's bridge line then reads "Waiting for your phone · last seen 10:42" (`lastStatusDate`), and each
  pending message "Waiting for your phone" (the delivery's `lastErrorText`).
- The take: `/qapps/simOutbox` (POST; it, `simFile` and `simSent` are refused, as `simIn` is, for any other key or
  install) answers the bridge's pending deliveries `[{chatBridgeDeliveryId, externalRoomId, numbers, subId, text, files:
  [{index, contentType, size}]}]`; a file comes from `/qapps/simFile` (the delivery's file,
  `chat_bridge_web::delivery_file`, `chat_bridge_web.rs:482`). Sent once:
  - One take at a time: the push, a start and the front all ask the crate's one taker (a lock in its Rust); one asked
    while it runs makes it go round once more.
  - Before `sendMultipartTextMessage` or `sendMultimediaMessage`, the delivery id is written to the state file as
    sending; a take skips an id there. An id still sending at the next start, with no sent intent heard, is answered
    `uncertain`, never sent again.
  - The provider row the phone writes for it is kept with the id, and those rows never go back as `sim-in` (live or
    import); the server's ChatEventExternal row (below) drops one that would.
- The answers go by the outbox kind `sim-sent` to `/qapps/simSent` `{chatBridgeDeliveryId, status (sent, failed,
  uncertain or delivered), externalEventId, errorCode}`. `SimServices.finish#SimSend`: sent sets the delivery
  `CdsAccepted` with `remoteEventId` the `externalEventId` (a pending one, or one failed as `phoneUnreachable`, which
  the late send corrects) and writes its ChatEventExternal (`CeoOutbound`); failed is `CdsFailed` `simFailed` with
  Android's result code; uncertain is `CdsUncertain`; delivered is `note#DeliveryReceipt` (`ChatBridgeServices.xml:884`).
  Capabilities: no edit, delete or reaction; `idempotent` true (the phone keeps the ids); `NoneByNetwork`; `group_max`
  20 (the phone checks the carrier's `MMS_CONFIG_RECIPIENT_LIMIT`).
- A text written on the phone in a synced room goes out on the SIM at once and reaches the server as the owner's
  (`ownerEcho`), never round the server.
- The phone's notifications: `chat_push.rs` leaves the bridge's phone (its `deviceLoginKey`) out of the message pushes
  of its own `CbtSim` rooms, since it notified from the SIM already. `queue#ReadClear` sends a clear only to a device
  that was sent the message push (`chat_push.rs:36-38`), so it gets an exception: a read in a `CbtSim` room also sends
  the bridge's phone a clear, which the crate takes to cancel its notification and mark the thread read.
- Labels: `ChatPeople.js:70` `NETWORKS` gets `CbtSim: 'sim'`; `WebrootChat.js` `NETWORK_ICONS.sim` (`sym_o_sim_card`),
  the name "SIM", and the room's E2EE label is NoneByNetwork's.

*The import*, once, when the sync is turned on (and again from the row, "Import again").
- Kotlin reads the provider a page at a time (threads by their last message, each thread's messages oldest first) and
  hands the rows to Rust, which puts them in the crate's queue, a thread whole before the next; the queue feeds the
  outbox as above. The ids are the live ones, so a second run, or a message the live path posted first, is a duplicate
  the server drops.
- A live text to a thread the import has not reached is left to the import, which reads it from the provider; one to
  a thread it has reached goes after it in the queue. A stopped import resumes from its cursor (the thread and the
  date) in the state file.
- Pictures of the last 90 days go with their messages; an older MMS goes as its text and "[Picture]" (the outbox's
  files have a quarter of the store, `outbox.rs:80`). `importDone` is set when the last thread is posted.

*SIM threads and server rooms together.*
- With the sync off, Chat on the phone lists the phone's SIM threads among the rooms, by their last message: the page
  asks the host (`sim_threads`, `sim_thread` a page of a thread's messages, `sim_send`, `sim_read`, `sim_delete`) and
  opens a thread as a room whose id is `sim:<threadId>`, whose messages come from the host (`WebrootChat.js`,
  `Chat.qvue`). They never leave the phone; the desktop and the web show none.
- With the sync on, the bridge's rooms are the threads, and the page leaves out a SIM thread whose key a synced room
  has (one the import has not reached shows from the phone until it has).
- A SIM thread and an SMS room on the user's number at the provider stay two rows, as two numbers of the user's; both
  are named from the phone's contacts. Phase 22's person card lists both ways: a synced SIM pair room is a `room` way
  with network `sim` (the best-way order, `ChatPeople.js:430-437`, gets `sim` beside `sms`: the room they last wrote in
  wins, as now); unsynced, the phone's card adds "Text from this phone's SIM" from the host. The desktop's card shows
  the synced room only.
- The SIM never serves a number a Google Messages for Web bridge serves: when that bridge is built, its `store#Bridge`
  branch (`ChatBridgeServices.xml:1297`) refuses a number on a `CbtSim` bridge's `lines`, and the other way.

*Tests.*
- `cargo test -p tauri-plugin-sim-sms` (in `crates/moqui-mobile`): the PDUs (an m-send-req of a text, a picture and a
  group, its SMIL, read back by the decoder; m-notification-ind, m-retrieve-conf with `multipart/related` and
  `multipart/mixed`, a Retrieve-Status not OK, text-form part headers and `Content-Disposition`, UTF-8 and UTF-16 text,
  m-send-conf, m-delivery-ind, m-read-orig-ind, from fixed bytes; m-notifyresp-ind and m-acknowledge-ind; truncated,
  oversized, a bad uintvar, an unknown header, too deep, never a panic); the room keys (E.164, `x:`, `g:`); a provider
  row to a `sim-in` item, an MMS of 15 files as two items, an operation never over 48 KiB or 20 files; the queue's
  feed of at most 5 and its order; the import's cursor; a sending id never sent twice, and `uncertain` after a restart;
  the ids sent for the server never posted back.
- `cargo test -p moqui-channels sim`: Wait, one push a bridge in 5 minutes, none to a dead key; `CbsNotConnected` after
  2 minutes; `phoneUnreachable` past the wait.
- `cargo test -p moqui-client outbox`: `sim-in` and `sim-sent` checked and posted with their files, within the limits.
- A new `basic-comms/test/BasicCommsSim.spec.js`: `simBridge` (a device key only; the same install after a new key is
  the same bridge; `chat@sim-sync` false refuses); `simIn` (another install or a password session refused; an unknown
  item field and a media URL refused; a pair room is a `tel:` person, an `x:` room none; a group room; `ownerEcho` stored
  as the owner's; `sentDate` from `originDate`; the same import twice adds nothing); `simOutbox` and `simSent`
  (accepted, failed, uncertain, delivered; a `phoneUnreachable` corrected); the phone left out of its rooms' message
  pushes and sent their clear. On a fixture push transport.
- `cargo test -p moqui-client --test android_settings`: the default APK's manifests (`app/src/*`) declare no SMS, MMS,
  call log, call or phone-state permission and no role component; the crate's manifest declares each role component
  with its system permission and `exported` true; the role is asked only after the RCS warning; the keep rules (§3's
  tests).

**Done when:** with the role given, a text and an MMS each way on the SIM, a group MMS, a notification and a reply from
it; with the sync on, the same thread on the desktop, and a text sent there goes out through the phone.

Size: large. Files, by the agent that owns them (*Build order*, §3):
- The scaffolding, first: `crates/tauri-plugin-sim-sms` and `crates/tauri-plugin-sim-dialer` (their `Cargo.toml`,
  `build.rs`, `.gitignore`, `src/lib.rs` with the `SimHost` trait and `android.rs`, `android/` with `build.gradle.kts`,
  `consumer-rules.pro` and an empty manifest); moqui-mobile `Cargo.toml`, `lib.rs`, `build.rs`, `commands.rs` (every
  `sim_*` command), `native.rs` (the `SimHost` implementation with every method, `pluginPush`, the `/sim` link),
  `bridge.js`, `capabilities/main.json`; `Push.kt`; `crates/README.md`; `scripts/moq/desktop.sh`,
  `scripts/moq/test.sh`, `scripts/check-android.sh`, `scripts/moq-test.sh`; `build.gradle.kts` (the default id
  placeholder); `moqui-client` `outbox.rs` and `flush.rs` (the two kinds); `android_settings.rs` (the plugin scan and
  the rules on the default APK); the shell's `Root.qvue` (all three rows);
  [crates/moqui-mobile/README.md](../../crates/moqui-mobile/README.md).
- The texts on the phone: the crate's `src/pdu/`, `keys.rs`, `queue.rs`, `import.rs`, `send.rs`, and its Kotlin
  (`SimSms.kt`, `SimSmsNative.kt`, the receivers, `SimRespondService.kt`, `SimComposeActivity.kt`, `SimSentReceiver.kt`,
  `SimProvider.kt`, `SimNotifications.kt`, `SimRole.kt`, `SimTakeWorker.kt`), its manifest and `consumer-rules.pro`.
- The texts' server: `ChatEntities.xml` (the seed row, `ChatBridge.deviceInstallId` and `deviceLoginKey`), new
  `SimServices.xml` and `Sim.js`, `ChatBridgeServices.xml` (`backfill`), `ChatServices.xml` (`sentDate`), `qapps.xml`
  (`simBridge`, `simIn`, `simOutbox`, `simFile`, `simSent`, the feature), `moqui-channels` `sim.rs` and `lib.rs`,
  `chat_push.rs` (the phone left out, its clear), `fcm.rs` and `web_push.rs` (`simSend`), `MoquiDefaultConf.xml` and
  the XSD; `BasicCommsSim.spec.js`; a new `docs/interfaces/SIM.md`.
- The texts' pages: `ChatPeople.js` (the `sim` branch, `NETWORKS`, the best way), `WebrootChat.js`, `Chat.qvue`.

**Decided** (2026-12-02, with the review): the phone APK's own id; the role only with an account signed in, and no
SIM-only Chat. Nothing is open.

## 3. The default phone app (`sim-dialer`)

The app becomes Android's default phone app (`ROLE_DIALER`) and handles every call on the phone: the SIM's carrier
calls, the user's number on the SIP provider and Moqui calls. From the archived plan's §14.7.

**Built already:** the Dialer screen and `place#PhoneCall`; the ring screen over the lock screen for Moqui calls; the
self-managed Telecom calls; a managed `tel` calling account that hands a dialed number to the app (phase 9); server
voicemail; the Blocked list (phase 11).

**New:**
- An `InCallService`: carrier calls on a call screen of the app's, with hold, mute, speaker, Bluetooth, merge and swap
  through Telecom.
- The line per call: the SIM, the provider's number (`place#PhoneCall`) or a Moqui call to a user; the default by
  contact, then the last used.
- One call log: the SIM's (Android `CallLog`), the provider number's and Moqui calls (the server's call history),
  merged and by person.
- A `CallScreeningService` that blocks the numbers on the user's Blocked list and, as an option, silences unknown
  callers.
- Emergency numbers always on the SIM and the carrier, never through the server, never delayed.

**Build:** a cargo feature `sim-dialer` with its Android parts in an optional plugin crate, like `sim-sms` (§2, the
phone APK). The default APK has no `CALL_PHONE`, `READ_CALL_LOG` or `READ_PHONE_STATE`; Google Play allows the call log
only for the default phone app, so it is in this build only. `sim-sms` and `sim-dialer` ship as one "phone" APK, a
direct download (§7).

**Design** (MG9, checked against the code and Android's reference, 2026-12-02; revised after a review the same day).

*Which Telecom path each part uses.*
- Carrier calls: the crate's `SimInCallService` (`android.telecom.InCallService`), which Telecom binds for the default
  dialer, with `IN_CALL_SERVICE_UI` true and `BIND_INCALL_SERVICE`, exported (Android's reference warns a service not
  exported may not bind). `IN_CALL_SERVICE_RINGING` false: Telecom rings, so do-not-disturb, a contact's ringtone and
  the screening's silence hold with nothing of ours. It gets managed calls only: no `INCLUDE_SELF_MANAGED_CALLS`, so
  the app's own Moqui and provider calls never show twice.
- Placing on the SIM: `TelecomManager.placeCall(tel:, {EXTRA_PHONE_ACCOUNT_HANDLE: the SIM's})`, with `CALL_PHONE`;
  the SIMs' handles from `getCallCapablePhoneAccounts`. Android's reference asks the default dialer to place every call
  this way, emergency calls too.
- Provider-number calls and Moqui calls stay as built: self-managed (`CallManager`, account `moqui-calls`,
  `CallConnectionService`), on the shell's call screen, with `CallAudio.kt`'s routes. A carrier call answered during
  one is Telecom's own hold of it, which already reaches the page (`moqui.call.hostHold`,
  [Mobile-Client, During a call](../../docs/ui/Mobile-Client.md#during-a-call-phase-4)).
- The managed `tel` account (`DialAccount.kt`, `CAPABILITY_CALL_PROVIDER`) stays: another app's call or Contacts' "call
  with" still reach the app's Dialer through it.
- The deprecation: `PhoneAccount.CAPABILITY_SELF_MANAGED` is deprecated at API 37, not 36 (Android's reference,
  2026-12-02), for the transactional `TelecomManager.addCall` (API 34, `CallControl`) that Core-Telecom's
  `CallsManager` wraps; it still works, and the app's `targetSdk` is 37 (`build.gradle.kts`). Nothing here needs the
  move: the `InCallService` is the managed side, and `CAPABILITY_CALL_PROVIDER` is not deprecated. Moving
  `CallManager` to `CallsManager` (API 34 on, the `ConnectionService` below) stays its own later phase: decided
  (2026-12-02), not in this batch, since it still works and the move rewrites `CallManager`, `CallConnectionService`
  and the hold with nothing a user sees.

*The call screen.* Decided (2026-12-02): a native screen of the crate's, not the shell's call screen (the plan's first
sketch), since it must work with no account, no network and a locked phone.
- A native `SimCallActivity` in the crate (Kotlin views, no WebView), shown over the lock screen (`showWhenLocked` and
  `turnScreenOn` from Android 8.1, API 27; the window flags `FLAG_SHOW_WHEN_LOCKED` and `FLAG_TURN_SCREEN_ON` on 8.0):
  the ring (Answer, Decline, and Reply with a text: `Call.reject(true, text)`, which Telecom sends through the default
  SMS app's `RESPOND_VIA_MESSAGE` service, §2's when it holds that role) and the call (mute, keypad and DTMF, speaker
  and Bluetooth, hold, add call, merge, swap, end), laid out as the shell's call screen. It works with no account signed
  in, no network and no server, which a phone's own calls need.
- The ring, as Android's reference wants: on `onCallAdded` a call notification of the crate's channel
  (`NotificationCompat.CallStyle`, since the platform's `CallStyle` is API 31; androidx core 1.13.1 is in the app's
  Gradle build) with a full-screen intent to `SimCallActivity` (heads-up while the phone is in use), Answer and
  Decline.
- Controls: `Call.answer`, `reject`, `disconnect`, `hold`, `unhold`, `playDtmfTone`, `conference` (or
  `mergeConference` where the call has `CAPABILITY_MERGE_CONFERENCE`), `swapConference`; the screen shows only what
  the call's capabilities allow (`SimCallRules.kt`, pure, as `CallRules.kt`). Mute is `InCallService.setMuted`. Routes:
  from Android 14, `onAvailableCallEndpointsChanged` and `requestCallEndpointChange`; below, `onCallAudioStateChanged`,
  `setAudioRoute` and `requestBluetoothAudio`, all deprecated at API 34 (`SimAudio.kt`, as `CallAudio.kt:30` splits).
  Add call opens the Dialer.
- The shell hears a carrier call through Rust (`tell_page("simCall", …)`): its call bar shows "On a call · 2:31",
  which opens `SimCallActivity`.

*The Dialer and the line.*
- `SimDialActivity` (the role's `DIAL` filters, with and without `tel:`): with an account signed in, it opens the
  shell's Dialer (`Dialer.qvue`, bundled in the shell, `crates/moqui-desktop/shell/bundled-screens.txt`) with the
  number through the `/dial?nonce=` link; with none, its own keypad, the SIMs and the phone's recent calls.
- The lines the Dialer offers in the phone APK: each SIM (`sim_lines`: carrier name and slot), each of the user's
  numbers (`get#DialerData` `callerIdList`, `CallHandlingServices.xml:420`), and a Moqui call when the person picked
  is a user (`search#Dialable`); never a Moqui call for a typed number (chat never links a number to a user).
- The default: the line of the latest call with that person in the merged log (in or out), else the line of the
  user's latest call, else the first SIM. Kept nowhere: worked out from the log (`line.rs`, pure).
- Call: in the phone APK every Call goes to the host first (`sim_dial(number, line)`). It answers `placed` (on a SIM,
  or an emergency number) or `goOn`, and only then the page places a provider or Moqui call as now.

*Emergency numbers.*
- `SimCalls.place` checks first, before the line: `TelephonyManager.isEmergencyNumber` (API 29), else
  `PhoneNumberUtils.isEmergencyNumber` (deprecated at 29, there on 26 to 28). An emergency number goes to
  `placeCall` at once with no account handle, whatever line was picked. It never reaches the server, the page's
  `place#PhoneCall` or a wait. The no-account keypad does the same, asking on the main thread, never queued behind the
  library's loading. Rust hands every number to `place` whatever the line (one that does not parse is no SIM; a SIM
  line's subscription goes only with a dial number), so nothing refuses before the check.
- When Android does not place it (the phone APK installed but the role not held, so no `CALL_PHONE`; no Telecom; any
  failure), the phone's own dialer opens with the number, which needs no permission: `ACTION_DIAL` `tel:` to the
  default dialer when another app holds the role, else the system's dialer (Android 10+), else any dialer that is not
  this app (`TelecomManager.createLaunchEmergencyDialerIntent` is a system API, which an app cannot call). `sim_dial` answers `{state: dialer, emergency: true}` and the Dialer says the phone's own emergency
  dialer opened.
- The callback: for 30 minutes after an emergency call (noted when placed, handed to the emergency dialer, or added to
  the in-call service) and whenever Telecom says emergency callback mode or the network's emergency word, the screening
  lets every call ring before anything else (no Blocked prefix, no Silence unknown callers; `screen.rs` and
  `SimScreeningService`), and a ring is answer-only on the call screen and its notification.
- Which screen shows it is Android's choice: its reference says the preloaded dialer is used for an emergency call,
  while Telecom also binds the default dialer's `InCallService` for one, with the system dialer as its fallback. So
  `SimCallActivity` handles an emergency call in full whenever it gets one (`Call.Details`
  `PROPERTY_EMERGENCY_CALLBACK_MODE` and the handle's emergency check): every control shown, the screen kept on, no
  Decline of an emergency callback, no overlay tap dropped on its screen (the overlay defence is below Android 12 only,
  and never for an emergency call), and no step that needs the network or the app's library. Checked on a phone with a
  test number where the carrier has one (Testing-Needed).
- A static rule holds it: in `SimCalls.kt` the emergency check is the first statement of each function that places a
  call, and no other Kotlin of the crate calls `placeCall`.

*One call log.*
- On the phone only: Android's `CallLog.Calls` (number, date, duration, type with missed, rejected and blocked, the
  SIM's account, `READ_CALL_LOG`) and the server's `find#Calls` (`CallServices.xml:286`, `Calls.js` `history` :2314),
  which gains `otherNumberList`, the phone legs' numbers (`CallLeg.phoneNumber`, `CallEntities.xml:180`), so a provider
  call meets the same number's SIM calls, and `beforeDate` (only rows whose `logDate` is earlier; it pages by
  `pageIndex` today, :294-295, which cannot meet the phone's log by time). The phone's log is never sent to the server;
  the desktop's History keeps the server's calls.
- The Dialer's Recents, a page at a time by time: the page fetches `find#Calls` with `beforeDate` and `pageSize` the
  page's `before` and `limit`, and hands it to `sim_call_log(serverCalls, before, limit)`, which reads the `CallLog`
  rows before the same time and merges them in Rust (`log.rs`, pure): newest first, at most `limit`, and the next
  `before` the oldest kept (the rows of either side past it come again in the next page). A person's key is `tel:`
  E.164 or `user:`; calls in a row of one person are grouped ("(3)"), each with its line (SIM 1, a number, Moqui).
  Names from the phone's contacts (the page's `contact_names`, `commands.rs:674`), else the server's. Missed calls of
  both are marked seen when Recents opens (`CallLog.Calls.NEW`, `WRITE_CALL_LOG`; `mark#MissedSeen`).
- A History screen in the phone APK is not changed: `History.xml` is the server's (not in the shell).

*Screening and the Blocked list.*
- `SimScreeningService` (`CallScreeningService`, `BIND_SCREENING_SERVICE`), bound for the default dialer. It must
  answer within 5 seconds, so it reads a copy on the phone, never the server: a number on the user's Blocked list
  (`CallerList` `CltBlocked` and its entries, `VoiceEntities.xml:484-511`; an E.164 number or a prefix ending in `*`)
  is refused (`setDisallowCall`, `setRejectCall`, `setSkipNotification`; kept in the log as blocked).
- The copy is moqui-mobile's (`src/screening.rs`, behind `SimHost.screening`), so §2's texts have it in a build without
  this crate: a new `qapps.xml` transition `phoneScreening` (device key) answers `get#CallHandling`'s `blockedList`
  (`CallHandlingServices.xml:100-120`) and `silenceUnknown`, kept per account in the app's data directory; every
  signed-in account's list applies. Fetched at start, when the app comes to the front, right after a block or unblock
  made on the phone, and every 6 hours by a WorkManager job that each crate schedules under one unique name (keep the
  existing), so with both crates one runs. A block made on the desktop holds within hours, or at once when the phone
  is next opened.
- Silence unknown callers: a new `CallHandlingSetting.silenceUnknown` (`VoiceEntities.xml:558`), off by default, set in
  Settings › Calls beside the spam filter, "On the phone app: calls from numbers not in your contacts ring silently";
  `setSilenceCall(true)` for a number in no contact (`PhoneLookup`) and not in the log of the last 90 days.
- The rules are Rust (in `src/screening.rs`, pure: E.164 forms, the prefixes, the silence), reached through the
  crate's JNI and `SimHost` from the service.
  Android's own blocked numbers (`BlockedNumberContract`) are left alone: it has no prefixes, and Telecom applies it
  before screening anyway.

*Taking the role.* The phone check's row "Default phone app": a dialog of the app's first ("MR Moqui answers and
places every call on this phone, the SIM's too. Emergency calls always go to the carrier through Android's own
emergency dialer."), then `RoleManager.createRequestRoleIntent(ROLE_DIALER)`, or
`TelecomManager.ACTION_CHANGE_DEFAULT_DIALER` with the package below Android 10. Android grants the role's permissions
with it; the row asks for any not granted (`CALL_PHONE`, `READ_CALL_LOG`, `READ_PHONE_STATE`). The service is never
disabled at run time (Android takes the role away from an app that does). Left out: the carrier's visual voicemail;
the keypad's long 1 calls the SIM's voicemail number (`TelephonyManager.getVoiceMailNumber`).

*The Android parts* (`android/src/main`, package `org.moqui.simdialer`): the manifest (`CALL_PHONE`,
`READ_PHONE_STATE`, `READ_CALL_LOG`, `WRITE_CALL_LOG`; `SimInCallService`, `SimScreeningService`, `SimDialActivity`,
`SimCallActivity` with `showWhenLocked` and `turnScreenOn`), `SimCalls.kt`, `SimCallActivity.kt`, `SimAudio.kt`,
`SimCallRules.kt`, `SimScreeningService.kt`, `SimDialActivity.kt`, `SimRole.kt`, `SimDialerNative.kt`,
`ScreeningWorker.kt`, `res/`, `consumer-rules.pro`; JVM tests of `SimCallRules` in `android/src/test` (run where a JDK
17 is, not here). Rust: `src/lib.rs`, `android.rs`, `line.rs`, `log.rs`, `tests.rs`; moqui-mobile's `src/screening.rs`
and its tests.

*Tests.*
- `cargo test -p tauri-plugin-sim-dialer`: the line's default (the person's latest, the user's latest, the first SIM;
  a typed number never Moqui); the merge (both sources, grouping, a provider call and a SIM call of one number as one
  person, paging by `before` with rows of one side past the other's oldest held for the next page).
- `cargo test --features phone screening` in moqui-mobile: E.164 forms, a prefix, silence for an unknown number, a
  known one rings, the copy kept per account.
- `basic-comms/test/BasicCommsCalls.spec.js`: `find#Calls` has `otherNumberList` for a phone call and honors
  `beforeDate`; `phoneScreening` (a device key only; the Blocked list and `silenceUnknown`).
- `cargo test -p moqui-client --test android_settings`: no `CALL_PHONE`, `READ_CALL_LOG`, `WRITE_CALL_LOG`,
  `ANSWER_PHONE_CALLS` or `READ_PHONE_STATE` in the default APK's manifests; the crate's services with their system
  permissions; the emergency rule above; the role asked only after its dialog; no Kotlin of `app/src` names
  `org.moqui.simsms` or `org.moqui.simdialer`; and the keep rule (:767) also scans the two crates' Rust and their
  `android/src` Kotlin, reading each crate's `consumer-rules.pro` with `proguard-rules.pro` (a class the crates' Rust
  names is kept by its crate's rules, which are merged only with it).

**Done when:** with the role given, a carrier call in and out, a call in and out on the provider's number, and a Moqui
call all use the app's screens and appear in one call log; an emergency number goes to the carrier at once.

Size: large. Files: the crate's Rust and Kotlin above; in moqui-mobile only `src/screening.rs` (the commands, the
`SimHost` methods and the phone check's row are the scaffolding's, §2); `Dialer.qvue` (the lines, Call through the
host, Recents), the shell's call bar for a carrier call; `Calls.js` and `CallServices.xml` (`otherNumberList`,
`beforeDate`), `VoiceEntities.xml`, `CallHandlingServices.xml` and `CallHandling.js` (`silenceUnknown`), Settings ›
Calls, `qapps.xml` (`phoneScreening`).

*Build order* (§2 and §3), five agents:
1. **S0, the scaffolding, alone and first** (§2's first file list): both crates as skeletons; every `sim_*` command and
   every `SimHost` method registered in moqui-mobile (`commands.rs`, `lib.rs`, `build.rs`, `capabilities/main.json`,
   `native.rs`), answering `unavailable` or empty until filled, so no later agent edits those files; `Push.kt`; the
   three rows of `Root.qvue`; the two outbox kinds; the moq, check and test scripts; the `android_settings` plugin scan
   and the default-APK rules. The checks pass with the crates empty.
2. Then in parallel, each in its own files: **M1** the texts on the phone (the sim-sms crate); **M2** the texts' server
   (entities, `SimServices`, `Sim.js`, the adapter, `chat_push.rs`, the push kind, the conf, the `sim*` transitions,
   `BasicCommsSim.spec.js`, `docs/interfaces/SIM.md`); **M3** the texts' pages (`ChatPeople.js`, `WebrootChat.js` and
   `Chat.qvue`, M3's only); **D** the dialer (the sim-dialer crate, moqui-mobile's `src/screening.rs`, `Dialer.qvue` and
   the call bar, `find#Calls`, `silenceUnknown`, `phoneScreening`, `BasicCommsCalls.spec.js`).
3. Shared as separate hunks: `qapps.xml` (M2's `sim*` transitions, D's `phoneScreening`) and `android_settings.rs`
   (S0's scan and rules, then M1's and D's own tests). `crates/moqui-desktop/shell/js/bundled-screens.js` is
   regenerated by the orchestrator at each merge (Chat.qvue, Dialer.qvue).

**Decided** (2026-12-02, with the review): carrier calls on the crate's native screen; no move to Core-Telecom in this
batch. Nothing is open.
## 4. Android contacts sync

An Android sync adapter: an Android account "MR Moqui" that syncs the server's CardDAV contact books into Android's
contact store, both ways, so the phone app, the keyboard and the car see them. From the archived plan's §14.8.

**Built already:** the server's CardDAV books, with mr-mantle (`ContactDavServices`, [Sync](../../docs/interfaces/Sync.md)):
personal books read and write, shared books read only; app passwords; reading the phone's own contacts for names on
phone rooms and the new-chat search (phase 9, `PhoneBook.kt`, never sent to the server); people across networks with
the app's contacts through a hook (phase 22). An outside CardDAV app (DAVx5 with an app password) syncs the books
today.

**Decided** (§7): the sync adapter in the default APK, `READ_CONTACTS` and `WRITE_CONTACTS` asked at first use with a
reason; the account made per signed-in MR Moqui account, with an app password the app makes for it (nothing typed;
listed among the user's app passwords and revoked there on its own); shared books read only on the phone; it needs
mr-mantle, and the app does not offer it on a server without. PHOTO is added to mr-mantle's vCard, both ways (with the
user, 2026-12-02). Caller names and photos for calls and texts come from the synced contacts.

**Design** (MG5, checked against the code 2026-12-02).

*The server's flag.* `/qapps/clientConfig` (`runtime/components/base/webroot/screen/webroot/qapps.xml:42-96`) adds
`server.features.contacts = {addressBooksUrl}` when `org.moqui.resource.DavServices.get#SyncAddresses`
(`crates/moqui-dav/src/service.rs:86-180`) answers `enabled` and an `addressBooksUrl`. That is null without
`dav-server@contact-services`, which only mr-mantle sets (its `MoquiConf.xml:53`), so a server without mr-mantle has no
flag and the app offers nothing. `ServerSync` (`crates/moqui-client/src/login.rs:153-207`) reads it as
`contacts_url: Option<String>`.

*The app password.*
- Two transitions in `qapps.xml` beside `meshCommandKey` (:134-151), each 403 unless `ec.user.loginKeyKind` is
  `device`:
  - `contactsAppPassword` (POST, optional `replaceAppPasswordId`): `org.moqui.sso.RecentAuthServices.check#RecentAuth`
    first; not recent answers 200 `{reasonCode: 'reauthRequired'}`, the shape `meshCommandKey` uses so the app reads
    it. Else it revokes `replaceAppPasswordId` when given (`revoke#UserAppPassword` needs no recent sign-in,
    `crates/moqui-core/src/service/user_keys.rs:596-618`), then calls `create#UserAppPassword` with `name` the device
    key's `deviceName` and " · Phone contacts" (localized), `scope` carddav (below) and `forThisDevice` true. It calls it without
    `disableAuthz()`, as mr-boss's `createAppPassword` does (`screen/Commons/Settings/Sync.xml:25-29`), since
    `require_recent_auth` passes any caller that disabled authorization (`recent_auth.rs:64-80`). Answers
    `{appPasswordId, password, username, addressBooksUrl}`.
  - `revokeContactsAppPassword` (POST, `appPasswordId`): `revoke#UserAppPassword`.
- A new field `UserAppPassword.deviceLoginKey` (`SecurityEntities.xml:482-509`): the hash of the device key that made
  it. `create#UserAppPassword` (`user_keys.rs:407-448`) gains `forThisDevice` (Boolean), which sets it from the
  request's device key (`web_push::request_device_key`, `web_push.rs:370`) and is refused without one.
- The password lives only as long as its key. `check_app_password` (`login.rs:1305`) refuses a password whose
  `deviceLoginKey` names a UserLoginKey row that is missing or past its `thruDate`, the test `request_device_key`
  makes. That covers every way a key ends: Identity.js `endCredential` (:469-475) and `revoke#AllAccess` (:695-706)
  end keys without the push hooks, and an expired key is deleted only at the next `make_key` (`login.rs:1781-1793`).
  Tidying beside it: `revoke#UserDeviceKey` (`user_keys.rs:710-737`) and logout with `revokeLoginKey`
  (`user::revoke_login_key`, `login.rs:1568-1592`) set `revokedDate` on the key's passwords where they call
  `web_push::forget_device_key`, and the key's renewal moves `deviceLoginKey` beside `move_device_key` (`login.rs:1638`).
  So a phone signed out anywhere stops syncing.
- A new scope `carddav` (`APP_PASSWORD_SCOPES`, `login.rs:39`; the entity's scope note; mr-boss Sync.xml's scope text
  "Contacts"): a `dav` password opens CalDAV and the WebDAV files too, which the phone needs not. `scope_allows`
  (`login.rs:43-48`) takes a `carddav` row only where `carddav` is asked, and a `dav` row there too; the DAV server
  asks `carddav` for a request under `/dav/addressbooks/<user>/` and `dav` for the rest (`crates/moqui-dav/src/dav/mod.rs:262`
  and `:376`, by the request's path).
- It is listed with the user's other app passwords (mr-boss Sync.xml, "Contacts") and revoked there
  on its own; the next sync then gets 401 and the phone's check row says to turn the sync on again.
- The five minutes: `create#UserAppPassword` needs a sign-in in the last five minutes (`user_keys.rs:427`). A device
  key's request restores a re-authentication made in an earlier request it signed (`login.rs:1186-1200`,
  `restore_key_stamps`), so the app runs `moqui.reauth.ensure()` (`WebrootReAuth.js`, as
  `basic-comms/screen/BasicComms/Settings/Devices.qvue:146-150` does) before it asks for the password. The shell loads
  `WebrootReAuth.js` for this (`crates/moqui-desktop/shell/index.html`, beside `WebrootCrypto.js`); a shell page's
  `fetch` already goes through the host with the device key (`crates/moqui-mobile/src/scheme.rs`). A new device key
  carries no `lastAuthDate` (`login.rs:1749-1776`), and that stays so (decided 2026-12-02): the offer right after
  sign-in asks for the password once more.

*The Android account and authenticator.*
- Account type `@string/account_type`: `${applicationId}.account`, a `resValue` in `build.gradle.kts`, so a debug and a
  release build installed together keep apart. Label MR Moqui. One Android account per MR Moqui account that turned the
  sync on, named `username@host`, with the MR Moqui account id in its user data (`accountId`).
- `ContactsAuthenticator` (`AbstractAccountAuthenticator`, `res/xml/authenticator.xml`): `addAccount` answers an intent
  that opens the app, so no account is made from Android's settings; `getAuthToken` is refused. The app password is kept
  in the app's key store as `<account>.carddav` (`crates/moqui-client/src/keys.rs`, as `<account>.chat-store` is),
  JSON `{appPasswordId, password, username, addressBooksUrl}`, never in AccountManager.
- Made only when the user turns the sync on. Removed (`removeAccountExplicitly`, which takes its raw contacts and groups
  with it) when the user turns it off and at the app's sign-out of that account.
- Turning it on: the shell's phone check (`crates/moqui-desktop/shell/screens/Root.qvue`, `pushRows` :505) gets a row
  "Contacts on this phone" (its state from `contacts_sync_state`: off, on with the last sync, or an error), and the
  first start after a sign-in to a server with the flag shows a one-time offer. Both run the same steps:
  1. `moqui.reauth.ensure()`.
  2. `host().contactsSyncOn()`, the command `contacts_sync_enable`: `unavailable` without `contacts_url`; asks
     `READ_CONTACTS` and `WRITE_CONTACTS` with the app's reason first (`ContactsSync.ask`, the pattern of `PhoneBook`'s
     `askOnce`, `PhoneBook.kt:100-128`), and a refusal answers `permissionDenied` with nothing made; posts
     `contactsAppPassword` through `ProxyPoster` (`crates/moqui-mobile/src/native.rs:293-322`) with the kept password's
     id as `replaceAppPasswordId`; `reauthRequired` goes back to the page, which runs `moqui.reauth.confirm()` and tries
     once more; keeps the password; `ContactsSync.addAccount` makes the account, `setSyncAutomatically`,
     `addPeriodicSync` and a first expedited sync.
  3. Off (`contacts_sync_disable`): `revokeContactsAppPassword`, the key-store entry deleted, the account removed.
     Sign-out does the last two; the server ends the password with the key.

*The sync adapter.*
- Kotlin `ContactsSyncAdapter` (`AbstractThreadedSyncAdapter`) in `ContactsSyncService`; `res/xml/syncadapter.xml`:
  `contentAuthority` com.android.contacts, `accountType` `@string/account_type`, `supportsUploading`, `userVisible`
  and `isAlwaysSyncable` true, `allowParallelSyncs` false. The sync service declares no `android.provider.CONTACTS_STRUCTURE`
  metadata (no `contacts.xml`): Android then takes the account as its fallback type, which is writable and offered for
  new contacts. A `ContactsAccountType` with no `EditSchema` would make it read only in AOSP Contacts.
- The CardDAV client and the vCard mapping are Rust, tested on the host; Kotlin only reads and writes
  `ContactsContract`. One sync:
  1. Kotlin reads the account's state as JSON: its groups (`Groups`: `SOURCE_ID` the book's href, `SYNC1` its ctag,
     `GROUP_IS_READ_ONLY`) and raw contacts (`_ID`, `VERSION`, `SOURCE_ID` the card's href, `SYNC1` its etag, `SYNC2`
     its book's href, `SYNC3` the card photo's id, `SYNC4` the hash of the photo as Android stored it, `DIRTY`,
     `DELETED`), with the data rows of the dirty ones only.
  2. `Native.contactsSync(dataDir, account, localJson)` (JNI in a new `crates/moqui-mobile/src/contacts.rs`) does the
     network part and answers a plan as JSON: books to add, change or remove, cards to write, raw contacts to delete,
     uploads to mark clean, and the stats.
  3. Kotlin applies it in `applyBatch` batches of at most 100 operations on `CALLER_IS_SYNCADAPTER` URIs (its writes
     leave `DIRTY` alone). An uploaded card is marked clean only where `VERSION` is still the one read, so an edit made
     during the sync goes next time. Photos last, through `RawContacts.DisplayPhoto`.
- The Rust side, `crates/moqui-client/src/carddav/` (beside `sync/`; reqwest blocking with Basic auth on the crate's
  client, `http.rs:29`; https only, http only to a loopback host for the tests):
  - `mod.rs`, the requests: PROPFIND Depth 1 of the home (`displayname`, `getctag`, `resourcetype`,
    `current-user-privilege-set`, where no `write` is a read-only book), PROPFIND Depth 1 of a book (`getetag`),
    `addressbook-multiget` of at most 100 hrefs, PUT with `If-Match` or `If-None-Match: *`, DELETE with `If-Match`. The
    multistatus is read with `moqui_lib::node` by local names.
  - `plan.rs`, the algorithm, pure (the server's answers in, the plan out), so its tests need no server. Uploads first,
    each card on its own (one that fails is logged and the rest go on): a dirty raw contact in a writable book is PUT
    with `If-Match` its etag; a new one (no `SOURCE_ID`) is PUT at `<book href><uuid>.vcf` with `If-None-Match: *`, in
    its book or else the default book; a deleted one is DELETEd with `If-Match`. A 2xx puts the new etag (the PUT's
    `ETag`, `crates/moqui-dav/src/dav/pim.rs:636`) and href in the plan's clean list. A 412 or 404: the server wins, the
    card is fetched again (a deleted one comes back) and counted as a conflict. A 403 (the book went read only) is
    handled as a read-only edit below. Then each book: its ctag unchanged and nothing uploaded to it is skipped; else
    its etags are listed, an href new or with another etag is fetched (multiget), and a local href the server no longer
    lists is deleted on the phone, edited or not. A new collection is a new group; a gone one takes its group and raw
    contacts.
  - Read-only books: a book with no write privilege is a group with `GROUP_IS_READ_ONLY`, and its raw contacts have
    `RAW_CONTACT_IS_READ_ONLY`, so Android's editor offers no edit. A raw contact of one that is still dirty or deleted
    (an app that ignores the flag) is fetched again and written over, so the server's card is back after the sync.
  - The default book, for a contact made on the phone: the first writable book the home lists. mr-mantle's
    `get#DavCollections` (`service/mantle/party/ContactDavServices.xml:149-179`) lists the book
    `ensure#UserDefaultContactBook` answers (its `contactBookId`, :157) first.
  - `rows.rs`: a card's flat map (as `vcard::parse` gives it, below) to Android's data rows and back: StructuredName,
    Nickname, Phone (the labels Mobile, Home, Work, Fax, Home Fax, Main, Pager and Other to Phone's types, any other
    `TYPE_CUSTOM` with its label, `* ` to `IS_PRIMARY`), Email, StructuredPostal, Website, Organization (name, title,
    department), Note, Event (the birthday), GroupMembership (the book's group) and Photo. A card's other properties
    are not kept on the phone: `put#DavObject` (`ContactDavServices.xml:231-334`) replaces only the names, the
    birthday, the notes and the emails, phones, addresses and websites, so what the phone does not model stays on the
    server.
- The conflict rule: the server wins. Android has nowhere to show a conflict, and the server's card is what the user's
  other devices see; a lost phone edit is in the sync's stats and the log.

*A server change within a minute, and the periodic sync.* A change is pushed to the phones that sync the book.
- mr-mantle: two DataDocuments in `data/15-seed-initial/`, in one real-time DataFeed `MantleContactDav`
  (`DTFDTP_RT_PUSH`, as `MantleInventoryData`, `InventoryAndWorkDocuments.xml:151-158`):
  - `MantleContactCard`, rooted at ContactBookParty (PK `contactBookId`, `partyId`, `fromDate`): its own fields
    (`thruDate`, `davUid`, `davName`, `isFavorite`) and through `party:` the person's and organization's names,
    `comments`, `disabled`, the contact mechanisms with their telecom numbers and postal addresses, and the `contents`
    of type PcntFaceImage (`PartyEntities.xml:826`). Rooted at the membership, a write to a party in no book maps to no
    document and costs only the feed's lookup; a Party-rooted document would fire on every party and contact mechanism
    write of the system.
  - `MantleContactBookShare`, rooted at ContactBookShare (`contactBookId`, `userId`, `userGroupId`, `thruDate`).
  - `feedReceiveServiceName` a new `mantle.party.ContactDavServices.push#ContactChanges` (called after commit with
    `documentList`, `crates/moqui-core/src/search/feed.rs:594-604`); `feedDeleteServiceName` a new `push#ContactDeletes`
    (with `dataDocumentId` and `documentId`, the record's primary key), so the search's `delete#DataDocument`
    (feed.rs:39-40) never sees these documents. A membership ended is an update (`thruDate`), so its document still
    assembles; one deleted (`delete#Contact`) reaches `push#ContactDeletes`, which takes the book from the key's first
    part, `contactBookId`. A deleted share likewise.
  - Both find the books (the document's `contactBookId`), their users (a personal book's `ownerUserId`; a shared book's
    current ContactBookShare `userId`s and the current members of its `userGroupId`s; for a share document the share's
    user or group, whose book list changed), keep those with a current `carddav` app password whose `deviceLoginKey` is
    a live key, and call `send#WebPush` with `kind` contactsChanged, `userIdList` those users (it stays required,
    `NotificationServices.xml:542`) and `loginKeyList` those keys. A projected address book is not followed (it is
    computed per request, `ContactDavServices.xml:13-17`); the periodic sync brings its changes.
- Framework: `send#WebPush` (`NotificationServices.xml:525-561`, `web_push.rs:822-860`) takes `kind` contactsChanged
  and `loginKeyList` (only the registrations of those device keys). `fcm.rs`'s `Kind` (:272-280) gains
  `ContactsChanged`: data `kind` contactsChanged and `pushId`, sealed to the device's keys as a notification is, normal
  priority, an hour to live, one collapse key per device. No Web Push to a browser.
- The app: an FCM push other than a ring goes to `ChatNotifications.onPush`, which drops a kind it does not know
  (`Push.kt:96-98`, `ChatNotifications.kt:85-88`), and a UnifiedPush message goes to `Push.onOpened`
  (`UnifiedPushService.kt:103`). So both places take contactsChanged first:
  - `Push.onMessage`, before the hand-off to ChatNotifications: with `enc`, `Native.openPush` on the opener's thread (as
    a sealed ring is opened), then `Push.onOpened`; with none (an FCM registration without push keys),
    `ContactsSync.requestSyncAll` for every account with the sync on.
  - `Push.onOpened`, before ChatNotifications: `ContactsSync.requestSync(account)` with `SYNC_EXTRAS_EXPEDITED`.
  Android merges an account's requests.
- Periodic: `addPeriodicSync` every hour when a push service reaches the app (the check's `registered`), else every
  15 minutes (Android's least); and a sync when the app comes to the front and the last one is over 15 minutes old.
- "Within a minute" holds while the phone is awake: FCM's normal priority may hold a push in Doze until the next
  maintenance window.

*PHOTO.*
- The vCard code moves: `crates/moqui-dav/src/pim/vcard.rs` and `line.rs` go to `moqui-lib` as `moqui_lib::pim`, with no
  feature (they need only indexmap, jiff and tracing, already its dependencies), so the phone's client reads and
  writes cards with the server's code; moqui-dav's VCard and ICalendar tools (`pim/mod.rs`) use them from there.
- `parse` reads PHOTO into `photo` (the base64 with its white space out), `photo.type` (image/jpeg, image/png,
  image/gif or image/webp), `photo.id` (the `X-MOQUI-ID` parameter), or `photo.uri` for a URI value (`VALUE=uri` in
  3.0, any URI but `data:` in 4.0); from 2.1 `PHOTO;JPEG;ENCODING=BASE64`, 3.0 `ENCODING=b;TYPE=` and 4.0 `data:` URIs.
  A PHOTO of over 1 MB of text is left out and the rest of the card read (a card over 1 MB is refused anyway,
  `pim.rs:43`).
- `write` writes a contact map's `photo` (`{data, mediaType, id}`, or the flat keys) as
  `PHOTO;ENCODING=b;TYPE=PNG;X-MOQUI-ID=<id>:<base64>` in 3.0 and `PHOTO;X-MOQUI-ID=<id>:data:image/png;base64,<base64>`
  in 4.0, folded at 75 octets; a `photo.uri` alone as `PHOTO;VALUE=uri:<uri>` (3.0) or `PHOTO:<uri>` (4.0).
- Where mr-mantle keeps it: the party's newest PartyContent of type `PcntFaceImage` (`PartyEntities.xml:1169-1196`), the
  photo mr-boss's contact screens already upload and show (mr-boss `service/ironstone/commons/ContactServices.xml`,
  `upload#ContactAvatar` :971-996, `get#ContactAvatar` :1028-1040).
- Out: `export#Contacts` (`ContactImportServices.xml:472`) takes `withPhoto` (false by default, so the file exports stay
  as they are) and `get#DavObjects` (`ContactDavServices.xml:181-229`) sets it. A contact map then has `photo`: the
  face image's `card.png` when its folder has one, else the original when it is a JPEG, PNG or GIF of at most 512 KB,
  else none; its `id` is the PartyContent's id. A read never writes: `card.png` (256 pixels,
  `ec.resource.makeThumbnail`, `docs/dev/JS-Core-API.md:370`) is made when the photo is stored, by `store#CardPhoto`,
  mr-boss's `upload#ContactAvatar` (:971-996) and the user's own photo upload (mr-boss `CommonsServices.xml:656`); none
  where the build reads no images (`imageAvailable` false). A large photo stored before this is served only once it is
  uploaded again.
- In: `put#DavObject` takes the photo from the VCard tool's parse it already makes (`ContactDavServices.xml:263`),
  after the card's other fields.
  - Base64 whose bytes are those of the party's served `card.png` or of its original (`ec.resource.digest`): kept, with
    no new row and no etag change. DAVx5 and Apple's Contacts send the photo back with every edit.
  - Other base64 of a JPEG, PNG, GIF or WebP (by its first bytes) of at most 512 KB: a new
    `mantle.party.ContactDavServices.store#CardPhoto` (partyId, the bytes, the type) makes a PcntFaceImage row with the
    file `photo.<ext>` in the party's content folder (`mantle@content-large-root`, the path `save#PartyContentFile`
    makes, `PartyServices.xml:1544-1568`; written by `putBytes` of `base64Decode`) and its `card.png`, and removes the
    party's older face images and their folders. Larger, or another type: the photo stays as it was, and a warning is
    logged.
  - A URI: `urn:moqui:mantle.party.PartyContent:<id>` of the party's own face image keeps it; any other URI keeps it too
    and is never fetched.
  - No PHOTO: the face images go (a card is the whole contact, as DAVx5 and Apple's Contacts send it).
- The etag: `get#ContactObjectTags` (`ContactDavServices.xml:29-99`) adds each party's PcntFaceImage rows (id,
  `contentDate`, `lastUpdatedStamp`), so a new photo changes the card's etag and the book's ctag.
- mr-boss's `remove#ContactAvatar` (:997-1027) also deletes the folder's `card.png`.
- On the phone: a card's photo is written to the raw contact's display photo; Android's stored thumbnail
  (`Photo.PHOTO`) is read back and its SHA-256 kept in `SYNC4`, the card's `photo.id` in `SYNC3`. A dirty contact is
  sent with: `PHOTO;VALUE=uri:urn:moqui:mantle.party.PartyContent:<SYNC3>` when its thumbnail's hash is still `SYNC4`
  (not changed on the phone; the server keeps its original, never Android's recompressed copy); the display photo's
  bytes when it changed (at most 512 KB, else the thumbnail's); no PHOTO when it has none and `SYNC4` is set.

*Caller names and photos.*
- SIM calls and texts: Android's own phone and messages apps read the synced contacts; nothing to build.
- `PhoneBook.names` (`PhoneBook.kt:83-98`) already looks numbers up with `PhoneLookup` over every account, so synced
  contacts name phone rooms (`contact_names`, `WebrootChat.js` nameRooms) with no change. New `PhoneBook.lookup(number)`:
  `{name, photoUri}` (`DISPLAY_NAME`, `PHOTO_THUMBNAIL_URI`), never asking for the permission.
- The provider's number: the ring push (`CallServices.xml:35`) carries a new `callerNumber` (a phone leg's caller,
  E.164): a new `send#WebPush` in-parameter `callerNumber` beside `fromName` (`NotificationServices.xml:551`), a field
  of `fcm.rs`'s `Ring`, and only in the sealed part (`enc`); a ring to a device without push keys goes by the unsealed
  path (`Push.kt:100`) without it, and shows the push's name. `CallManager.onPush` and `IncomingCallActivity` take the name and photo from
  `PhoneBook.lookup` when there is a contact (the Telecom connection's `setCallerDisplayName`, the notification's
  Person icon), else the push's name.
- Texts from an outside number (an SMS or RCS room): the chat push (`chat_push.rs:743-775`) carries a new
  `senderAddress` (an outside sender's E.164 number, where it fits, as `senderAvatarUrl` does; in the sealed payload
  only, so a device without push keys gets none); `ChatNotifications`
  uses `PhoneBook.lookup` for the Person's name and icon (`Avatars.kt` draws initials when there is none).
- A new command `contact_photos(numbers)`, beside `contact_names` (`commands.rs:671-698`): at most 50 numbers,
  `{number: data URL}` of the thumbnails, never asking; the room list's avatars of phone rooms.
- A Moqui user's calls and texts keep the server's name and avatar (MG2): a synced card has no link to a user.

*Tests.*
- `cargo test -p moqui-lib pim`: PHOTO read in 2.1, 3.0 and 4.0, a URI, `X-MOQUI-ID`, the 1 MB cap; written in 3.0 and
  4.0, folded. `cargo test -p moqui-dav` after the move.
- `cargo test -p moqui-client carddav`: the plan's cases (new, changed and gone on the server; a phone edit, add and
  delete; a 412 the server wins; a read-only edit and delete put back; an unchanged ctag skipped; the photo kept,
  changed and removed), the rows both ways, and the client against a fake CardDAV server on loopback (PROPFIND,
  multiget, PUT, DELETE, a 412).
- `cargo test -p moqui-core user_keys` and `login` (`forThisDevice`; the `carddav` scope; refused once its key is
  ended by any path or expired; revoked with its key, moved with its renewal) and web_push's
  tests (`loginKeyList`; contactsChanged goes by FCM and UnifiedPush only).
- Specs: `basic-comms/test/BasicCommsSync.spec.js`'s client config feature (:201) checks `contacts`; a framework spec for
  the two transitions (403 without a device key, `reauthRequired`, made with `deviceLoginKey`); mr-mantle
  `test/work/Dav.spec.js` (PHOTO in and out, the URI keeps it, the served bytes sent back keep it, no PHOTO removes
  it, the etag changes) and one feature in `test/party/ContactBooks.spec.js` (a change to a book's contact calls
  `send#WebPush` for its sync devices only, on a fixture transport). Both small: mr-mantle's `test/budget` is near its
  cap, and a raise needs the user. The DAV server's `carddav` scope in `crates/moqui-dav/src/dav/tests.rs`.
- `cargo test -p moqui-client --test android_settings`, new rules: the authenticator and sync services are declared with
  `@string/account_type`, and `syncadapter.xml` uploads to com.android.contacts; `WRITE_CONTACTS` is asked only by
  `ContactsSync` after its reason dialog; `contacts_sync_enable` refuses an account without the server's flag; the
  existing keep rule (:767) finds `ContactsSync`, which `contacts.rs` names.
- The phone checks are the done-when, in Testing-Needed.

**Done when:** a contact made or changed in Android's Contacts under the MR Moqui account shows on the server; one
changed on the server shows on the phone within a minute; a call and a text from it show its name and photo.

Size: large. Files:
- Framework: `qapps.xml`; `SecurityEntities.xml`, `UserServices.xml`, `user_keys.rs`, `login.rs` (the scope, the key
  check), moqui-dav's `dav/mod.rs` (the scope by path);
  `NotificationServices.xml`, `web_push.rs`, `fcm.rs`; `CallServices.xml`, `chat_push.rs`; `crates/moqui-lib/src/pim/`
  (moved, with PHOTO) and moqui-dav's `pim/mod.rs`; [Sync](../../docs/interfaces/Sync.md).
- mr-mantle: `ContactDavServices.xml`, `ContactImportServices.xml`, the documents and feed in `data/15-seed-initial/`.
  mr-boss: `ContactServices.xml`, `CommonsServices.xml`, `screen/Commons/Settings/Sync.xml` (the scope's text).
- Client: `crates/moqui-client/src/carddav/` (`mod.rs`, `plan.rs`, `rows.rs`, `tests.rs`), `login.rs`;
  `crates/moqui-mobile/src/contacts.rs`, `android.rs`, `commands.rs`, `lib.rs` (`generate_handler`), `build.rs`
  (`COMMANDS`), `capabilities/main.json`, `bridge.js`; the shell's `Root.qvue` and `index.html`;
  [Mobile-Client](../../docs/ui/Mobile-Client.md).
- Android (`gen/android/app`): `ContactsSync.kt`, `ContactsSyncAdapter.kt`, `ContactsSyncService.kt`,
  `ContactsAuthenticator.kt`, `ContactsAuthenticatorService.kt`; `res/xml/authenticator.xml`, `syncadapter.xml`;
  `AndroidManifest.xml` (`WRITE_CONTACTS`, `READ_SYNC_SETTINGS`, `WRITE_SYNC_SETTINGS`,
  `READ_SYNC_STATS`, the two services); `build.gradle.kts`; `Push.kt`, `PhoneBook.kt`, `CallManager.kt`,
  `IncomingCallActivity.kt`, `ChatNotifications.kt`, `PushCheck.kt`; `proguard-rules.pro`
  (`-keep class org.moqui.mobile.ContactsSync { *; }`).

## 5. iMessage adapter

Apple has no API. A Mac that stays on, signed in to the user's Apple ID, runs BlueBubbles Server; the adapter talks to
its REST API and takes its webhooks. From the archived plan's §13.3.

**Decided** (§7):
- Messages, attachments, read state and group chats on BlueBubbles' basic API. Tapbacks, edits, unsend and typing need
  its Private API, which needs System Integrity Protection turned off on the Mac; they are on when the Mac reports
  the Private API. Tapbacks map to reactions.
- BlueBubbles' address is a bridge setting, so the Mac is wherever the operator has it; a System screen shows its health.
- **Risks.** Apple can block an Apple ID for unusual volume; the Mac and the server both read every message.
- **Without a Mac** iPhone users get SMS and MMS from the user's number, as today.
- **History.** BlueBubbles' backfill in pages of 1,000 when the bridge is made.

**Design** (MG5, checked against the code and BlueBubbles Server's source at v1.9.12, 2026-12-02).

*BlueBubbles' API*, as the adapter uses it (docs.bluebubbles.app is thin; its source,
`packages/server/src/server/api/http/api/v1/`, is the reference). The adapter needs server 1.9.10 or later: it maps
macOS 26's chat guids, checks the password in constant time, and has webhooks over REST.
- Every call carries the server's password as the query parameter `password`; there is no header and no token. So
  https only, except on a LAN (below), and a URL with it is never logged.
- `GET /api/v1/server/info`: `server_version`, `os_version`, `private_api`, `helper_connected`, `detected_imessage`,
  `proxy_service`. The Private API is usable when both `private_api` and `helper_connected` are true.
- Send: `POST /api/v1/message/text` `{chatGuid, tempGuid, message, method}`; `method` apple-script, or private-api
  (with `selectedMessageGuid` for a reply). It waits until the message is in the Mac's database (up to 60 s) and answers
  the Message with its `guid`. A file: `POST /api/v1/message/attachment`, multipart `{chatGuid, tempGuid, name,
  attachment}`, one file a message. A direct chat with no conversation yet: the apple-script path sends to
  `iMessage;-;<address>` all the same.
- Read: `GET /api/v1/message/:guid?with=chats,attachment`; `POST /api/v1/message/query` `{after (epoch ms), sort ASC,
  limit (at most 1,000), with}`; `GET /api/v1/attachment/:guid/download` (HEIC converted unless `original=true`).
- Private API: `POST /api/v1/message/react` `{chatGuid, selectedMessageGuid, reaction}`, `reaction` one of love,
  like, dislike, laugh, emphasize and question, or one of them with `-` to take it back (no emoji); `POST
  /api/v1/message/:guid/edit` `{editedMessage, backwardsCompatibilityMessage, partIndex}` and `.../unsend`
  `{partIndex}`, macOS 13 or later; `POST` and `DELETE /api/v1/chat/:guid/typing`; `POST /api/v1/chat/:guid/read`.
- Webhooks (1.9.9 on): `POST /api/v1/webhook` `{url, events}`, `GET`, `DELETE /api/v1/webhook/:id`; posting a URL that
  is there already changes nothing. A delivery is JSON `{type, data}`, unsigned, never retried, with a 15 s timeout. A
  webhook made over the API reaches a private address only when the Mac's "Allow API webhooks to reach local network
  addresses" is on.
- A tapback comes as a new-message whose `associatedMessageType` is love to question (adds) or `-love` to `-question`
  (removals), or a number for an iOS 18 emoji tapback (2006 and 3006, its emoji only in the text: "Reacted 😀 to …"),
  with `associatedMessageGuid` `p:<part>/<guid>` its target. An updated-message has no `chats`.
- A chat's `style` is 43 for a group and 45 for a direct chat; guids like `iMessage;-;+15551234567` and
  `iMessage;+;chat123456`, with the prefix `any` on macOS 26, and `SMS;`/`RCS;` for texts through the paired iPhone.

*How events arrive: webhooks, with a catch-up.* The bridge registers its own webhook on the Mac and takes it through
the trait's webhook methods (`crates/moqui-core/src/service/chat_bridge.rs:400-450`); a catch-up through
`message/query` every `syncMinutes` takes what a webhook lost, since none is retried. A webhook only names an event:
the adapter fetches the message by its guid on its own signed-in connection (`GET message/:guid`) and ingests what the
Mac answers, never the webhook's body. So a forged webhook can at most make the adapter look, and the secret in the
webhook's URL keeps strangers from that too.
- The webhook's address is the bridge's `webhookUrl` when set, else `channels@public-url` and the bridge's path, as
  `webhook_public_url` takes them (`chat_bridge_web.rs:375-383`). With `channels@webhooks-enabled` false or no address
  (both are the defaults, `MoquiDefaultConf.xml:157`), the bridge registers no webhook, deletes the ones it made
  before, and runs on the catch-up alone; its health line says "No webhook: new messages come every N minutes". The
  Mac must reach that address, which it does wherever the server is public.
- Behind an edge node (plans/archive/Edge-Node.md §5.4) the edge holds no `configJson`, so it cannot check the secret.
  A new `WebhookVerification::CoreQuery { parameter: &'static str }` (`chat_bridge.rs:153-166`, beside `Core`): the edge
  node checks only that the query parameter is there, with the size bound and the rate cap, and queues the request with
  its URL, where it checks `Core`'s header (`chat_bridge_edge.rs:384-415`, `:576-600`); the local node's
  `verify_webhook` compares it. The adapter answers `CoreQuery { parameter: "secret" }`.

*The adapter*, `crates/moqui-channels/src/bluebubbles/`: `mod.rs` (`Config` and the trait), `api.rs` (the REST calls),
`events.rs` (a Mac message to ingest items), `sync.rs` (the coordinator: health, webhook registration and catch-up
under a lease, `lease.rs`), `tests.rs`. Adapter name `bluebubbles`, bridge type `CbtIMessage`.
- Settings, in `configJson` (encrypted, `ChatEntities.xml:688`), with `Config::of`, `check`, `scrub` and `fingerprint`
  as GroupMe's (`groupme/mod.rs:167-290`): `serverUrl` (required; https, or http only to a private or loopback address
  with `lanHttp` true, which only an administrator sets), `password` (required, write-only as GroupMe's token),
  `ownerUserId` (required: the local user whose Apple ID it is), `webhookSecret` (made by `check#Bridge`, 32 random
  bytes, base64url), `webhookUrl` (optional), `syncMinutes` (5), `backfillDays` (30), `maxRooms` (200),
  `sendsPerMinute` (20), `maxInboundMediaBytes` (50 MiB), `readReceipts` (false), and for a test's fake
  `allowInternalAddresses` (never on production, as `groupme/mod.rs:174`). `scrub` takes the password out of any text
  logged or kept as an error.
- The client: moqui-lib's `RestClient` (`crates/moqui-lib/src/http.rs:221`), which has one address guard
  (`http.rs:382-415`): with `lanHttp`, `deny_link_local_addresses(true)` (the Mac's private address passes, the cloud
  metadata addresses do not); otherwise `deny_internal_addresses(true)`. Always `redirects(0)` (the password is in the
  URL) and a 90 s timeout (a send waits for the Mac's database).
- Rooms: a new `IMessageServices.ensure#Room` (a new `IMessage.js`, as `GroupMe.js` `ensureRoom` :76): a private room
  the owner owns. `externalRoomId` `dm:<address>` for a direct chat (style 45, `;-;`), `g:<chat identifier>` for a
  group (`;+;chat…`), so it holds across macOS 26's `any` prefix; the full guid last seen is the mapping's
  `externalThreadId` (`ChatEntities.xml:750`), which a send uses. Its name is the group's `displayName`, else the
  others' addresses; at most `maxRooms`. An `SMS;` or `RCS;` chat, or a message whose handle's `service` is SMS, is
  left: the user's texts stay on their SMS bridge.
- People: a handle's `address` (an E.164 number, or an email in lower case) is the `externalUserId`; BlueBubbles gives no
  contact names, so the name is the address until phase 22's people across networks match the number.

*In* (`events.rs`). Each message is fetched by guid and ingested under the bridge's transport mark, as GroupMe's is (the
adapter's own TLS connection, signed in with the password, is the check), through `ingest#Event`
(`ChatBridgeServices.xml:50-140`). The transaction and event ids are the change's own, so a repeat is dropped and a
later change is not:
- A message: transaction `bb:<guid>`, one item with `externalEventId` `<guid>`: its text, `threadOriginatorGuid` as the
  reply's target, its attachments as `media` with URLs `<serverUrl>/api/v1/attachment/<guid>/download` (no password:
  `process#InboundItem` takes only `^https?://`, `ChatBridgeServices.xml:407`, which an http LAN `serverUrl` also
  passes). `fetch_media` takes only a URL that starts with that prefix and ends in a guid, adds the password, and uses
  the bridge's client.
- Our own messages (`isFromMe`): `GET message/:guid` carries no `tempGuid`, and the webhook usually comes before the send
  returns. So an `isFromMe` message whose guid is not yet a delivery's remote id (`ChatBridgeDelivery.remoteEventId`)
  is held: the webhook leaves it, and the catch-up decides it once it is 3 minutes old (the cursor stops before a
  younger one). Then a known guid is our echo, left; an unknown one was sent on the iPhone or the Mac, and is
  `ownerEcho`.
- An edit (`dateEdited`): transaction `bb:<guid>:e:<dateEdited>`, an `edit` item with `externalEventId`
  `<guid>:e:<dateEdited>` and `relatesToExternalEventId` `<guid>`. An unsend (`dateRetracted`): `bb:<guid>:u`, a
  `redaction` item `<guid>:u`.
- `dateDelivered` and `dateRead` of our message: `note#DeliveryReceipt` delivered and read (`ChatBridgeServices.xml:884`),
  which a repeat does not change. message-send-error: `note#DeliveryReceipt` failed. group-name-change: `ensure#Room`
  with the new name.
- A tapback: a new `IMessageServices.receive#Tapback` (in `IMessage.js`, the pattern of `GroupMe.js` `receiveLikes`
  :173), deduped by the tapback message's own guid (ChatEventExternal `externalEventId` `<tapback guid>`). Its target is
  the guid in `associatedMessageGuid`; the reactor is the tapback's sender handle (in a group, whoever tapped). An add
  is that person's reaction with the key; a removal redacts their latest reaction of that key on the target. The
  owner's own tapback (`isFromMe`, from their iPhone or ours echoed): left when the owner already has that key on the
  target here (our send), else the owner's reaction (`ownerEcho`), and a removal takes the owner's.
- typing-indicator and chat-read-status-changed are left: the bridge layer has no inbound typing, and the Mac's own read
  is the owner's.
- Tapback keys: love ❤️, like 👍, dislike 👎, laugh 😂, emphasize ‼️, question ❓. An emoji tapback's key is the emoji
  after "Reacted " in its text, and it is left when there is none. Out, those six keys (variation selectors and skin
  tones ignored); any other is `reactionNotCarried`.
- What the catch-up cannot bring: `message/query` filters by a message's creation time, so a lost webhook of an edit,
  an unsend or a receipt is found again only by an hourly recheck of the last 24 hours' messages (one more query of at
  most 1,000, applying what differs; the ids above make it idempotent). One for an older message is lost; the docs say
  so.

*Out* (`deliver`): only the owner's events (`notBridgeOwner`, as GroupMe's).
- A message: its text (`message/text`, `tempGuid` `mq-<idempotency key>`), then each file (`message/attachment`, its
  bytes from `chat_bridge_web::delivery_file`, `chat_bridge_web.rs:482`). The text's guid, else the first file's, is the
  remote id. A direct room with no chat on the Mac yet: the guid `iMessage;-;<address>`.
- A reply, with the Private API usable: `private-api` and `selectedMessageGuid`. `DeliveryRequest` has no reply target
  today (`request_of` sets `target_remote_id` only for an edit, a reaction and a redaction, `chat_bridge.rs:1734-1752`):
  a new framework field `reply_to_remote_id`, which `request_of` fills from the event's `replyToEventSeq` through
  `remote_id_of` as it does a target. Without the Private API a reply goes as a plain message.
- A reaction: `message/react`; its remote id is `tb:<target guid>:<reaction>` (love…question), since the Mac's answer
  names no tapback of ours. Its removal (a redaction whose `target_remote_id` is that id) sends `-<reaction>` on the
  target guid.
- Edit and delete (unsend): the Private API calls; `bridgeUnsupported` when it is not usable. iMessage refuses an unsend
  after 2 minutes and an edit after 15: `Failed` `networkRefused` with the Mac's error.
- Not idempotent (a `tempGuid` is refused only while it is queued): a timeout is `Uncertain`, a 5xx `Retry`, a 4xx
  `Failed`.
- `typing` (`chat_bridge.rs:466`): `POST chat/:guid/typing`, and a `DELETE` 10 s after the last (one timer thread of the
  adapter); `send#BridgeTyping` calls at most once in 15 s a room (`ChatBridgeServices.xml:1045-1060`). `read`
  (`chat_bridge.rs:477`): `POST chat/:guid/read` when `readReceipts` is true; it marks the chat read on the Mac, and
  Apple sends the user's read receipt where their Apple ID sends them.

*Capabilities, start, health and the catch-up.*
- Capabilities (`chat_bridge.rs:372`, synchronous), from a per-bridge cache of the last `/server/info`: `reaction` with
  the Private API usable, `edit` and `delete` with it on macOS 13 or later; `encryption` BridgeDecrypted
  (`chat_bridge.rs:179`: end to end between Apple devices, decrypted on the Mac); `idempotent` false; `group_max` 32;
  `media_max_bytes` 100 MB; `sends_per_minute` from the settings. The cache: `start` reads `/server/info` once on each
  node; the lease holder reads it every `syncMinutes`; a Private API call the Mac refuses marks it off at once; a node
  whose copy is over 10 minutes old reads it again in the background when asked, never inside `capabilities`.
- `start` runs on every node of a cluster, so it only reads `/server/info` and joins the coordinator; below 1.9.10 the
  bridge is not connected, with "BlueBubbles Server 1.9.10 or later is needed". `keeps_status` true: the lease holder
  writes the status.
- The coordinator (`sync.rs`): one a node claims the leases of every `bluebubbles` bridge (`lease.rs`, the pattern of
  `groupme/push.rs`'s `Coordinator`), and for each it holds:
  1. When it takes the lease, and when the address or secret changed: registers the webhook. It deletes the Mac's
     webhooks whose URL has this bridge's webhook path, then makes the address above with `?secret=<webhookSecret>`
     for new-message, updated-message, message-send-error and group-name-change; or, with no address, only deletes.
  2. Every `syncMinutes`: `/server/info`, giving the status (Connected, or Not connected with the error) and a new
     `ChatBridge.healthJson` `{serverVersion, osVersion, privateApi, helperConnected, imessageAddress, proxyService,
     webhook (on, or off and why), checkedDate}`.
  3. The catch-up: `message/query` after a new `ChatBridge.syncCursor` (the Mac's message time up to which every
     message was taken), ascending, pages of 1,000 with `chat`, `chat.participants` and `attachment`, at most 10 pages
     a round. The cursor moves past a message only when it and every one before it on the page was taken or left on
     purpose (GroupMe's rule, `groupme/events.rs:14-20`), so a held message of ours stops it; a repeat is dropped by
     its ids. Hourly, the 24-hour recheck above.
- The webhook: `verify_webhook` compares `secret` in constant time (else 401); `webhook_event_id`
  `bb:<type>:<guid>:<dateEdited>:<dateRetracted>:<dateDelivered>:<dateRead>` (the times empty when absent), so an edit,
  a delivery and a read of one message stay apart in an edge node's queue; `webhook` and `apply_webhook` fetch and
  ingest within 10 s and answer 200, leaving a failure to the catch-up.
- Backfill: a new bridge's cursor starts `backfillDays` ago, so its first catch-ups are the backfill, in pages of 1,000.

*The seed, the labels and the screens.*
- `CbtIMessage` (description iMessage, `enumCode` imessage, `sequenceNum` 15) after `CbtMeshCore`
  (`ChatEntities.xml:731`); the rooms' `network` and `networkName` come from it (`ChatServices.xml:1222-1225`).
  `ChatPeople.js:70` `NETWORKS` gets `CbtIMessage: 'imessage'`. `WebrootChat.js` gets `NETWORK_ICONS.imessage`
  (`sym_o_chat_bubble`) and the name iMessage (:1605-1607), and `e2eeLabel` (:1853-1900) a BridgeDecrypted branch beside
  NoneByNetwork's: "Not end-to-end encrypted here. {network} is end to end between its own devices, but the bridge and
  this server read the messages they pass on."
- The check of the Mac: a Rust service `org.moqui.chat.IMessageServices.check#Server` (`serverUrl`, `password`,
  `lanHttp`: `/server/info` on the client above; out `ok`, `serverVersion`, `osVersion`, `privateApi`, `reason`),
  defined in `IMessageServices.xml` and registered by moqui-channels' `register_services` (`lib.rs`) under the feature.
- Whether the build has the adapter: `ChatServices.get#BridgeCapabilities` (`chat_bridge.rs:826-850`) gains
  `adapterNameList` and answers `adapterMap` (name to whether this build has it).
- `store#Bridge` (`ChatBridgeServices.xml:1240-1338`): a `CbtIMessage` bridge calls a new
  `IMessageServices.check#Bridge`, as GroupMe's is called (:1305): adapter `bluebubbles`; `serverUrl` https, or http to
  a private address only with `lanHttp` (store#Bridge is ChatBridgeAdmin's); one bridge an owner; it makes
  `webhookSecret`; and `check#Server`, refusing with the Mac's answer.
- Settings › Chat for a user, as GroupMe's (`GroupMe.js:236-314`, `Chat.xml:100-111` and the section :360-382):
  `IMessageServices.get#MyIMessage` (`available` from `adapterMap`, `enabled` from `chat@imessage-self-service`, the
  bridge's status and health, never the password), `connect#MyIMessage` (`serverUrl`, `password`: makes or updates the
  user's bridge, owner the user, after `check#Server`; `lanHttp` always false, so a private address is refused with
  "Ask an administrator to add a Mac on this server's network"; `notAvailable` without the adapter; `selfServiceOff`)
  and `disconnect#MyIMessage` (disabled, the password forgotten, the rooms keep their history), with transitions
  `connectIMessage` and `disconnectIMessage`. `chat@imessage-self-service` is new, true by default, beside
  `groupme-self-service` in `MoquiDefaultConf.xml` and `mr-moqui-conf.xsd:2514`. The section shows when `available`
  and `enabled`, or when the user has a bridge; a bridge in a build without the adapter shows "This server's build has
  no iMessage adapter: the bridge is kept and does not sync", with Disconnect only. It shows the Mac's health line and
  the risk ("The Mac and this server read every message. Apple may block an Apple ID that sends unusually many.").
- System › Chat Bridges (`basic-comms/screen/System/ChatBridges.xml:120-136`): a health line for a bridge with
  `healthJson` ("BlueBubbles 1.9.12 on macOS 15.5 · Private API on · iMessage as jane@icloud.com · checked 10:42", and
  the webhook's state), in the warning colour when the Private API is off ("tapbacks, edits, unsend and typing need
  it"), when there is no webhook, or when the check is three rounds old. `find#Bridges` (:1129) returns `healthJson`.

*Build.* moqui-channels already has features (`mesh`, the default, and `jmp-client`); it gets `imessage = []`, off by
default (it needs no crate beyond its own). moqui-host: `imessage = ["channels", "moqui-channels/imessage"]`, beside
`channels` (`crates/moqui-host/Cargo.toml:115`), in `maximal` only (not Enterprise or Lite) until the live check
passes; moqui: `imessage = ["moqui-host/imessage"]` (`crates/moqui/Cargo.toml:30`). `adapters()`
(`crates/moqui-channels/src/lib.rs:76-95`) and `register_services` add it under `#[cfg(feature = "imessage")]`.
`scripts/check-packages.sh` gets `run -p moqui-channels --no-default-features --features imessage --all-targets "$@"`
after its moqui-channels line (:60).

*Tests.*
- `bluebubbles/tests.rs`, against a fake BlueBubbles on loopback (`groupme/tests.rs`'s `Fake`: `server/info`,
  `message/text`, `message/attachment`, `message/:guid`, `message/query`, `attachment/:guid/download`, `react`, `edit`,
  `unsend`, `typing`, `read`, `webhook`): a text and a photo each way; a reply each way; a tapback each way and its
  removal, in a group by another person and by the owner on the iPhone; an emoji tapback in; an edit twice and an
  unsend, each once; a delivery then a read; the Private API off (no reaction, edit or delete) and macOS 12 (no edit or
  delete); our send's echo left when the webhook comes before the send returns, and the owner's own message from the
  iPhone taken as `ownerEcho`; a webhook with a wrong secret refused, and one naming a guid the Mac does not know
  ingests nothing; no webhook registered without `channels@public-url`, and the old one deleted; the webhook registered
  only by the lease holder; the catch-up after a lost webhook, and its cursor held at a failed message; the 24-hour
  recheck; backfill paging; the address guard with and without `lanHttp`; the password never in a logged error.
  `cargo test -p moqui-channels --features imessage bluebubbles`.
- moqui-core: `CoreQuery` in the edge queue's tests (`chat_bridge_edge.rs`), `reply_to_remote_id` in `request_of`'s,
  `adapterMap` in `get#BridgeCapabilities`'.
- Specs: `basic-comms/test/BasicCommsBridges.spec.js` (`check#Bridge`: http to a public host refused; the seed row and
  the labels; `connect#MyIMessage` refuses a private address, and answers `notAvailable` without the adapter) and
  `receive#Tapback`. The new `check-packages.sh` line for this crate.

*Docs.* A new `docs/interfaces/iMessage.md` with GroupMe.md's headings: Connect (BlueBubbles Server 1.9.10 or later on a
Mac that stays on and signed in; its password; a public https address through Cloudflare, ngrok, zrok or a reverse
proxy, or a LAN address an administrator adds; the webhook needs `channels@webhooks-enabled` and
`channels@public-url`, else the catch-up alone; the Private API and System Integrity Protection); Which chats (iMessage
chats, not SMS or RCS through the iPhone; `backfillDays`; `maxRooms`); How it works (webhooks and the catch-up, rooms and
people, tapbacks, edits, unsend, typing, read); Status and limits (the health line, Apple's limits, the Mac and the
server read everything, no inbound typing, a lost update of a message older than a day); Not confirmed (an emoji
tapback's text, macOS 26); Tests. Its row in `docs/README.md`.

**Done when:** a text, a photo and a tapback each way with a real iPhone, in a direct chat and a group, and the room
shows the iMessage label.

Size: large. Files: `crates/moqui-channels` (`src/bluebubbles/`, `lib.rs`, `Cargo.toml`), `moqui-host` and `moqui`
`Cargo.toml`, `scripts/check-packages.sh`; moqui-core `chat_bridge.rs` (`CoreQuery`, `reply_to_remote_id`,
`adapterMap`) and `chat_bridge_edge.rs` (`CoreQuery`); `ChatEntities.xml` (the seed row, `ChatBridge.healthJson` and
`syncCursor`), `ChatBridgeServices.xml`, `ChatServices.xml` (`get#BridgeCapabilities`' parameter), new
`IMessageServices.xml` and `IMessage.js`, `ChatPeople.js`, `WebrootChat.js`, `MoquiDefaultConf.xml` and the XSD;
Settings › Chat, System › Chat Bridges; `docs/interfaces/iMessage.md`.

Not built (decided 2026-12-02): BlueBubbles' socket.io API, for a server the Mac cannot reach; there the catch-up alone
serves, every `syncMinutes`.

## 6. Order

The follow-ups (§1) as they come up, many of them from the phone checks in Testing-Needed. Then, decided 2026-11-30:
1. Contacts sync (§4): the default APK, no new permission class, useful on every phone.
2. The default phone app (§3) and the SIM texts (§2), one "phone" APK.
3. The iMessage adapter (§5).

Each of §2 to §5 starts with its design, written into this plan and checked against the code, then the build.

## 7. Decisions

The questions this plan asked, from the archived plan's §19.3 and §19.4 and from writing it, answered 2026-11-30.

| Question | Decided |
|---|---|
| Are `sim-sms` and `sim-dialer` in the next batch, though they serve only a phone that keeps its SIM line? | Yes, both: many users keep their carrier SIM, and these make the app their one messaging and phone app |
| The default SMS role turns off Google Messages' RCS on that SIM (archived §19.4 Q8) | The app warns before the role dialog (RCS chats fall back to SMS and MMS, and return with Google Messages as the default), and the user chooses |
| MMS on the SIM | Android's `SmsManager` MMS calls for the carrier part, and the plugin's own PDU code; no outside library |
| How the phone builds ship | One "phone" APK with both features beside the default APK, a direct download only (F-Droid later); not on Google Play |
| The contacts sync's credential for CardDAV | An app password the app makes when the account is added, listed and revocable among the user's app passwords |
| The contacts sync on a server without mr-mantle | It needs mr-mantle; without it the account is not offered. Nothing new in the framework |
| The Signal adapter (an unofficial client; plaintext on the server) | Not in this batch: moved to [Future-Plans](../Future-Plans.md#comms) |
| Where a bridge's sidecar runs, and who runs it | The operator's choice: its address is a bridge setting (the same server or another machine), the operator runs it as a service, and a System screen shows its health |
| A GPL-3 sidecar (`signal-cli`) | MR Moqui does not bundle it; the operator installs it, as the docs say; recorded in License-Review when the adapter is built. Not a blocker |
| iMessage: BlueBubbles' Private API (System Integrity Protection off) | The basic API, with the Private API's tapbacks, edits, unsend and typing turned on when the Mac reports it |
| The browser walks of §1 | Acceptance; the basic-comms regression budget stays |
| The live-provider checks | For v0.1.0, with the checks on a phone ([Testing-Needed](../Testing-Needed.md#comms-with-live-providers)) |
