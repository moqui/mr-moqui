---
name: android-checks
description: Run the Android checks of plans/Testing-Needed.md on the emulator or a phone over adb, one item at a time; report each bug, fix it, and keep before and after evidence in mr-moqui-info. Use before driving an Android device for a check.
---

# Android checks

For an agent that drives an Android phone or the emulator over adb. One item at a time: run the check, report each
bug, trace it to its root cause, fix it, and keep before and after evidence. Read [AGENTS.md](../../../AGENTS.md), the
[building skill](../building/SKILL.md) and the [testing skill](../testing/SKILL.md) first.

## Working on your own, or with a person

What you do with a result depends on how you were asked to work:

- **With a person** (the default): AGENTS.md and the [pre-commit skill](../pre-commit/SKILL.md) apply as for any
  other change. Report what passed and failed; commit when asked; do not push, and do not open issues or PRs unless
  asked.
- **On your own**, when your own instructions say so: open a GitHub issue for each bug (`gh issue create`). For each
  fix, branch from `master`, commit, push, and open a PR that links the issue. Put a line naming yourself at the top of
  every issue and PR text, and at the end of every commit message:

  > Made by <agent name>, an automated agent. A human must review it before it is merged or trusted.

Either way, never mark a check passed if one of its human steps was not done. At a step that needs a person or
hardware you do not have, stop. Report the item, the step, what it needs, and where its evidence is.

## Setup

1. Source the toolchain: `. scripts/android-env.sh || exit 1` (`ANDROID_ENV_NO_NDK=1` for the emulator only).
2. Start a device: `./moq android emulator`, or plug in a phone with USB debugging on.
3. Set `ANDROID_SERIAL` when `adb devices` lists more than one device.
4. Build the APK: `./moq android build --target x86_64 --apk` (emulator) or `--target aarch64 --apk` (phone).
5. Build the server: `./moq build --debug` (the walks start it themselves).
6. Install `websocket-client` for python3 (the walks and the frame check need it).
7. Run `scripts/android-smoke.sh`. Fix a smoke failure first; every other check depends on it.

The helpers, all in `scripts/` ([Mobile-Client, Tests](../../../docs/ui/Mobile-Client.md#tests)):

| Helper | Use |
| --- | --- |
| `android-env.sh` | SDK, NDK, JDK paths |
| `android-smoke.sh` | Install, start, frame check, refused notification tap, restart |
| `check-android.sh` | Clippy for both Android targets, then the plugin crates' Kotlin by Gradle (the sim-dialer's JVM tests, the sim-sms compile; skipped without a JDK or SDK); for a Rust or plugin Kotlin change, in the [full run](../../../docs/Build-Test.md#the-full-run) |
| `android-location-share.sh` (+ `.py`) | Live location walk: server half, sign-in, share, notification, Stop |
| `android-vault.sh` (+ `.py`) | The vault's device memory walk (Mobile-Desktop-Exit-Checks V5-2, -5, -6, -7): PIN and fingerprint, the app's dialog, the BiometricPrompt by finger and PIN, the refusals, a new fingerprint, the power button, Lock, sign-out, taken off and revoked; evidence per step |
| `android-md6.sh` (+ `.py`, `android_drop_relay.py`) | The exit checks MD6 on the emulator (Mobile-Desktop-Exit-Checks MD6-3 to -7, -11, -12): two fixture servers, a relay that cuts the connection or drops the answers of POSTs, a Chromium as the other person; MD4's and MD5's checks offline (airplane mode and the relay cut, swiped away), the process killed mid-queue and WorkManager's send, two accounts, rings on a PIN-locked phone by ntfy (Answer, Decline, ended, Doze), revocation, an upgrade; evidence per step |
| `android-comms.sh` (+ `.py`, `android_walk.py`) | The Comms checks ("Comms on a phone"): phone layout, notifications by ntfy and the debug injector in each state, calls with browsers, the messaging features; `hold` keeps the server and browsers up for steps run by hand. ntfy.sh's 250 messages a day per address bound the notification steps |
| `android-phone.sh` (+ `.py`, `android_walk.py`) | The phone APK on the emulator's telephony (`adb emu sms send`, `adb emu gsm call`): the roles, SIM texts (Reply and Mark read, blocked, a code on the lock screen, `sms:` links, a call declined with a text, an uncertain send, the role lost), SIM sync with a browser as the desktop (a `simSend` push through a local ntfy server, `MOQUI_WALK_NTFY`), carrier calls (locked ring, the controls, Add call, Swap, Merge, out from the Dialer and the keypad) and the screening; `hold` keeps the server and browser up. No step dials an emergency number |
| `android-maps-offline.sh` (+ `.py`) | Offline package walk: download, cut network, browse, save, flush |
| `android-screen-share.sh` (+ `.py`, `.md`) | Native screen share walk: server, Chromium, sign-in, frames in both orientations, Stop, leave, SFrame |
| `android-frames.py` | DevTools socket checks: IPC in the page, none in a foreign frame |

`MOQUI_DEVTOOLS_PORT` (and `MOQUI_SMOKE_SERVER_PORT` for the smoke's `adb reverse`) move the scripts off ports another
run holds. Drive the WebView through its DevTools socket (`adb forward tcp:<port> localabstract:<socket>`, as
`android-smoke.sh` does). Drive Android's own UI with `uiautomator`, as `android-location-share.py` does.

## Items

Find each item in [plans/Testing-Needed.md](../../../plans/Testing-Needed.md) by its text: line numbers move, and
the row goes when all of it has passed. Code paths: Kotlin is under
`crates/moqui-mobile/gen/android/app/src/main/java/org/moqui/mobile/`, Rust under `crates/moqui-mobile/src/`.

| Item | Steps | Pass when | Evidence to keep | Needs |
| --- | --- | --- | --- | --- |
| Offline maps, real network loss | Run `scripts/android-maps-offline.sh` on the phone. Then by hand: an unmetered-only download on cellular; cut Wi-Fi mid-download and resume; kill the app during a download; save a place offline with the app in the background; sign out in shared-device mode | Download waits for an unmetered network; resumes from the cut; `PackageDownloadWorker` finishes after a kill; `FlushWorker` sends the place; packages are gone after sign-out | Walk output, `target/maps-offline/`, logcat filtered on `PackageDownloadWorker` and `FlushWorker`, `adb shell dumpsys jobscheduler` | Real Wi-Fi and cellular; turning the radio off |
| Offline maps, large real package | Build a package of a real region (hundreds of MB) from a real Protomaps extract and Overture import; download it on the phone; browse; search addresses | Download and build complete; browse has no gaps; search answers | Build and download times, `adb shell du` of the app's files, screens of browse and search | Real extract and import data; the desktop part of the row is not Android, leave it |
| Keystore vault on a real phone | Set a screen lock and a fingerprint; choose device memory for the vault; lock the phone; open the vault; remove the fingerprint and open again | Device memory is offered only with a lock; opening asks for the fingerprint or lock screen; a removed key is reported, not a crash (`KeyVault.kt`, `keystore.rs`) | Screens of each prompt, logcat of `KeyVault` | Fingerprint and screen lock on a real phone |
| Vault device memory (Mobile-Desktop-Exit-Checks V5-2, -5, -6, -7) | Run `scripts/android-vault.sh` on the emulator (it sets PIN 1111, enrolls fingerprints by `adb emu finger touch` and clears the lock at the end); record each check in the exit checks' V5 results | Each step of the walk passes: the dialog's words, the prompt by finger and PIN, the refusals and pause, the page showing the lock, Lock and sign-out forgetting, taken off and revoked (`VaultConfirm.kt`, `KeyVault.kt`, `vault.rs`, `VaultClient.js`) | The walk's run directory (a screenshot, logcat and note per step), its output | mr-boss and mr-mantle in `runtime/components/addon` |
| Android (MD6), the emulator's part (Mobile-Desktop-Exit-Checks MD6-2 to -7, -9 to -13) | Run `scripts/android-md6.sh` (`MOQUI_MD6_UPGRADE_APK` for -12). By hand: -2 (uninstall, airplane mode, open, a sign-in tried), -9 (an encrypted call from the walk's Chromium, `requireE2ee`), -10 (`svc wifi disable` and enable in that call), -13 (`am start -W` cold and warm, `dumpsys meminfo` of the app and its WebView renderer); record each in the exit checks' Results | Each step of the walk passes; the by-hand checks as MD6 says (`outbox.rs`, `flush.rs`, `offline.rs`, `FlushWorker.kt`, `CallManager.kt`, `WebrootCall.js`) | The walk's run directory, the servers' and relay's logs, the by-hand steps' bundles | ntfy installed and opened once, the internet (ntfy.sh); mr-boss and mr-mantle in `runtime/components/addon` |
| Live location on a real phone | Run `scripts/android-location-share.sh`. Then by hand: Not now; the notification's Stop; revoke location in Settings while sharing; sign out while sharing; dismiss the notification (Android 14); the XMPP opt-in | Each ends or refuses the share as the docs say (`LocationShare.kt`, `LocationStops.kt`, `location.rs`); a real XMPP client gets the position only after opt-in | Walk output, `target/location-walk/`, screens of each step, XMPP client log | A second XMPP account and client |
| Screen share consent, Stop, rotation | Start a share in a group call; answer the consent dialog ("Share one app" and "entire screen"); Cancel once; Stop in the call; Stop sharing in the notification; leave; end the call; rotate during a share | Cancel shares nothing; a browser sees the screen within 2 s; each stop ends the projection and its notification; rotation keeps the share (`ScreenShare.kt`, `ScreenConsentActivity.kt`, `screen.rs`) | Screens of the dialog and notification, browser screenshot with time, logcat | Android 14+ phone; a browser leg |
| VP8 encoder | Share on a phone with a hardware VP8 encoder, then on one without; ask a keyframe and a lower bitrate from the browser | Hardware encoder picked when present; keyframe and bitrate take effect; software keeps 15 fps at 1280 px (`ScreenShare.kt`) | logcat line of the encoder picked, browser `getStats()` output | Two phones (with and without hardware VP8) |
| Share over mobile network | Share over cellular to a public media server; block UDP and share again; constrain the uplink | Share works over UDP and over ICE-TCP; bitrate goes down with the uplink (`screen.rs`) | Browser `getStats()` (candidate type, bitrate), logcat | Cellular network; a public media server |
| FLAG_SECURE in a share | Share in a call; open a room with Block screenshots | Browser sees black while the room shows (`ScreenSecurity.kt`) | Browser screenshot during the room, phone screen, logcat | A browser leg |
| Encrypted call share | Two browsers and the phone in an end-to-end encrypted call; share; a third joins; try a recording and captions; join with an older app build | Both browsers decrypt within 2 s; still decrypt after the third joins; recording and captions refused; older build refused with its message (`screen.rs`, `WebrootCallKeys.js`) | Browser screenshots with time, browser console, logcat | Two browsers; an older APK |
| Phone APK on the emulator (Phone role, SIM texts, SIM sync, Screening and Recents) | `./moq android build --phone --target x86_64 --apk`, then `scripts/android-phone.sh` (`MOQUI_WALK_NTFY` for the push); emergency calls by reading the code only | Each step passes; what the emulator cannot do (MMS, dual SIM, a call ringing in during a call, the earpiece) stays for a phone (`SimCallActivity.kt`, `SimNotifications.kt`, `SimComposeActivity.kt`, `SimScreeningService.kt`, `sim.rs`, `Sim.js`) | The walk's run directory (a screenshot, logcat and note per step), the server's log | mr-boss and mr-mantle in `runtime/components/addon`; ntfy and a local ntfy server for the push |
| Comms: notifications | The §7.6 soak: 500 messages each with the app open, in the background, swiped away, in Doze (`adb shell dumpsys deviceidle force-idle`) and after a reboot; read one on the desktop; an hour offline; an encrypted room. Reply and Mark read from a notification. UnifiedPush with a distributor (ntfy) on a phone without Google Play; the battery check on a maker's phone | All shown, 95% within 3 s, all within 30 s; read elsewhere clears within 5 s; offline gives one per room with its count; encrypted shows room and sender only; Reply and Mark read act (`ChatNotifications.kt`, `ChatActionReceiver.kt`, `UnifiedPushes.kt`, `PushCheck.kt`, `push.rs`) | Counts and timings per case (a script's log), logcat, System › Push health | A Pixel and a Samsung; a phone without Play Services and a distributor |
| Comms: calls | Between two phones, and phone with the desktop app: voice and video calls from a room, answered from the lock screen; voice to video and back; Move to this device both ways; the same in an encrypted room | Rings within 2 s, audio within 1 s of Answer; no new call on upgrade; a move with no gap; the encrypted call decrypts on the WebView (`CallManager.kt`, `CallConnectionService.kt`, `calls.rs`) | Screens with times, both logcats, the desktop's console | Two phones; the desktop app |
| Comms: calls, audio | Voice call at the ear with the screen off; video on the speaker; Bluetooth and wired headsets taking and giving back the call, and a Bluetooth headset connected at the start; the audio button's choices | The route follows each change at once and the proximity sensor blanks the screen (`CallAudio.kt`) | Logcat of the route changes, screens of the audio menu | A Bluetooth and a wired headset |
| Comms: calls, background | Home during a video call and a voice call (minutes, screen off); back to the app; open a server page and switch account mid-call; kill the renderer mid-call | Picture-in-picture with video only; the call and microphone (and camera) go on; the screen at the ear returns; a page change ends the native call; a crash ends it cleanly (`CallService.kt`, `MainActivity.kt`) | Screens, logcat, `adb shell dumpsys telecom` | — |
| Comms: calls, second call | A second call during one; Answer; Swap; the held party hangs up; hold and mute from a car and a watch | It rings; Answer holds the first; Swap works; the held native call goes; car and watch show and control the right call (`CallConnectionService.kt`) | Screens, `dumpsys telecom`, photos of the car and watch | A third phone; a car or a watch |
| Comms: calls, network | During a call switch Wi-Fi off and back on | No drop and no user action (an ICE restart in the page's log) | WebView console, logcat, `getStats()` before and after | Cellular data |
| Comms: dialer and contacts | Turn on the calling account in Calling accounts; dial from the phone's dialer and from Contacts with MR Moqui, also with the app closed and the phone locked; two accounts that call; `*67`; an emergency number (test number or a carrier's test line, never a real emergency call); names from the phone's contacts and the permission's question | The number is filled in on the app's Dialer and placed only on Call; the pick of an account; emergency stays on the SIM; names show on phone rooms and in the search (`DialAccount.kt`, `PhoneBook.kt`, `dial.rs`) | Screens of each step, logcat, `dumpsys telecom` | A server number on a provider; a car or watch |
| Comms: new device | First sign-in on a new phone; open Chat; Set up this device by the recovery key (typed, then pasted); on a second new phone, Verify with the desktop by emoji; My devices at the phone's width, keyboard up, dark mode; start a direct chat with a person who has a device and one who has none | The crypto device is made (time it); older messages readable after each; encrypted with the first person, plain with the second (`WebrootCrypto.js`) | Screens, the module's load time, logcat | Two fresh phones (or wiped) |
| Comms: send later and reminders | Long-press Send; schedule in a plain room and close the app; schedule in an encrypted room with the app open, then closed past the time; set a reminder, with the app closed and in do not disturb | Plain arrives at its time; encrypted goes at its time, or when the app opens marked sent late; the reminder shows at its time, held during DND; its body shows and a tap opens the room at the message (`ChatNotifications.kt`, `push.rs`) | Screens with times, logcat | — |
| Comms: disappearing and view-once | Open a view-once photo and video; screenshot and recents while open and after; a message in a room with a timer as a notification; a 30-second message with the phone awake, and asleep past its time | Blank while open, normal after; no text in the notification; gone on phone and desktop together, and from the offline store after sleep (`ScreenSecurity.kt`) | Screenshots (or the blank result), the store's row count before and after | — |
| Comms: invite links | Open an invite link in the phone's browser signed out; Sign in and back; Join; Ask to join with a note; Share from the invite dialog; scan the desktop's QR with the camera; "Open in the MR Moqui app" with one and with two accounts | Each step lands on the page or room it should; the app opens the page in the right account (`join.rs`, `links.rs`) | Screens of each step, logcat | A second account |
| Comms: events | Add to calendar from an event; its reminder; import an `.ics` from the web, change the event, import again | The calendar app opens filled in (time, zone, place); the reminder at its time; the second import updates the same entry (`CalendarIntent.kt`) | Screens of the calendar entry before and after | A calendar app |
| Comms: location and stickers | First Use my current location (allow, then deny and Enter it), indoors and out; Open in maps with a label and with an address only; the sticker sheet | The permission's question once; fix and accuracy reported; `geo:` opens the maps app; the sheet fits the width (`location.rs`) | Screens, the fix's accuracy, logcat | Outdoors with GPS |
| Comms: screen security, codes, photos | In an encrypted room try a screenshot and a recording; set Everywhere and restart; with a view-once photo open. A text with a code: Copy code in the notification, the lock screen, wait past 24 h. Send a camera photo compressed and as the original; into a phone room | Blocked, then allowed after the room closes; splash, account list and recents blank; the code copied as sensitive, "A code from …" on the lock screen, removed after 24 h; compressed size with no GPS, the original whole, the phone room's photo under the MMS limit (`ScreenSecurity.kt`, `ChatNotifications.kt`) | Screens, the sent files' sizes and EXIF | A provider number for the code text |
| Comms: people across networks | Open a person with Moqui chat and SMS; the composer's network sheet; move a draft to SMS; Start | One card; the sheet lists both, best first; SMS says not encrypted; Start opens the encrypted direct room | Screens at the phone's width | A provider number |

## Evidence

Keep evidence with `.agents/skills/android-checks/evidence.sh`:

```sh
adb logcat -c
.agents/skills/android-checks/evidence.sh 2026-11-28-flag-secure before scripts/android-smoke.sh
# fix, rebuild, install
adb logcat -c
.agents/skills/android-checks/evidence.sh 2026-11-28-flag-secure after scripts/android-smoke.sh
```

It writes `target/android-checks/<run>/<label>/` with `screen.png`, `logcat.txt`, `device.txt` and `command.txt`.
It exits with the command's exit code. Add browser screenshots and other files to the same directory. Name a run by
its date and what it checks, not by a plan's line number.

### Enough evidence

A reader must be able to fix a failure, or trust a pass, from the evidence alone, without a re-run.

| For | Keep |
| --- | --- |
| Every step, pass or fail | A screenshot after the step, with the time; the exact command or tap; the app and server git SHA |
| A failure | Full `logcat.txt` from `adb logcat -c` to the failure; the stack trace or error line quoted in the report; the server log around the same time; the expected and the actual screen side by side |
| A pass | The screen or output that shows the pass criterion; the log line that proves it (for example the worker that finished, the encoder picked, the `getStats()` value) |
| A fix | The same step, `before` and `after`, with the same command; the regression test's output failing on the old code and passing on the new |
| A step left for a person | The last screen reached, the step that blocked, and what the person must supply |

### Publish the evidence

Evidence goes in [mr-moqui-info](https://github.com/moqui/mr-moqui-info) (public; a clone beside this one,
`../mr-moqui-info`), never in mr-moqui: no evidence branches here, and no evidence files in its history.

1. Read every file before it goes there. Remove secrets, tokens, real people's data and anything else that must not
   be public. A logcat or server log of a real account is checked line by line.
2. Copy the run directory to `android-checks/<run>/` in mr-moqui-info, and commit it there. Working on your own, push
   it (or open a PR there if you cannot push); with a person, leave the push to them.
3. In an issue or PR, embed each screenshot with
   `![<step>](https://github.com/moqui/mr-moqui-info/blob/master/android-checks/<run>/<label>/screen.png?raw=true)`.
   Quote the key log lines inline. Put longer logs in `<details>` blocks, and link the full file.
4. In a PR, put a pass table: item, step, result, and the link to its evidence.

mr-moqui's docs and plans do not link evidence. They say what a test checks, and an issue or PR links the run.

## Bug report

```markdown
# <Short title: what fails, where>

- Item: plans/Testing-Needed.md, "<item>"
- Device: <model>, Android <version> (API <n>), <phone or emulator>, WebView <version>
- Build: app <versionName>, git <sha>, <debug or release>, server <debug or release>
- Steps:
  1. ...
- Expected: ...
- Actual: ...
- Root cause: <file:line>, <one sentence: why it fails>
- Fix: <what changed, file:line>
- Test: <the regression test that would have caught it, or why none>
- Error: <the quoted log or stack trace line>
- Evidence before: <mr-moqui-info link>, with the screenshot embedded
- Evidence after: <mr-moqui-info link>, with the screenshot embedded
- Passed: <steps that passed, each with its evidence link>
- Still open: <steps not reached, and what they need>
```

## Fix loop

1. Reproduce. Run the same check again. Keep the `before` bundle.
2. Trace. Read logcat and the code the item names. Find the line that causes the failure, not only where it shows.
3. Fix. Change as few lines as you can. Keep the structure of the code. Follow AGENTS.md.
4. Test. Add the regression test that would have caught the bug (testing skill) and run it. The
   APK build of step 5 compiles a Rust change for Android; `scripts/check-android.sh` is for the full run.
5. Rebuild and install the APK. Re-run the same check, with the same steps.
6. Keep the `after` bundle. Compare it with `before`.
7. Update the item in `plans/Testing-Needed.md`: remove the row when all of it passed; keep it, with only the open
   parts, when some of it did not. Docs say what is checked, not when it last passed.
8. Run the pre-commit skill, then commit (working on your own, with the line naming yourself; push and open the PR).
