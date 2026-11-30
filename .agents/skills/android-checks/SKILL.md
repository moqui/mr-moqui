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
| `check-android.sh` | Clippy for both Android targets; run after a Rust change |
| `android-location-share.sh` (+ `.py`) | Live location walk: server half, sign-in, share, notification, Stop |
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
| Live location on a real phone | Run `scripts/android-location-share.sh`. Then by hand: Not now; the notification's Stop; revoke location in Settings while sharing; sign out while sharing; dismiss the notification (Android 14); the XMPP opt-in | Each ends or refuses the share as the docs say (`LocationShare.kt`, `LocationStops.kt`, `location.rs`); a real XMPP client gets the position only after opt-in | Walk output, `target/location-walk/`, screens of each step, XMPP client log | A second XMPP account and client |
| Screen share consent, Stop, rotation | Start a share in a group call; answer the consent dialog ("Share one app" and "entire screen"); Cancel once; Stop in the call; Stop sharing in the notification; leave; end the call; rotate during a share | Cancel shares nothing; a browser sees the screen within 2 s; each stop ends the projection and its notification; rotation keeps the share (`ScreenShare.kt`, `ScreenConsentActivity.kt`, `screen.rs`) | Screens of the dialog and notification, browser screenshot with time, logcat | Android 14+ phone; a browser leg |
| VP8 encoder | Share on a phone with a hardware VP8 encoder, then on one without; ask a keyframe and a lower bitrate from the browser | Hardware encoder picked when present; keyframe and bitrate take effect; software keeps 15 fps at 1280 px (`ScreenShare.kt`) | logcat line of the encoder picked, browser `getStats()` output | Two phones (with and without hardware VP8) |
| Share over mobile network | Share over cellular to a public media server; block UDP and share again; constrain the uplink | Share works over UDP and over ICE-TCP; bitrate goes down with the uplink (`screen.rs`) | Browser `getStats()` (candidate type, bitrate), logcat | Cellular network; a public media server |
| FLAG_SECURE in a share | Share in a call; open a room with Block screenshots | Browser sees black while the room shows (`ScreenSecurity.kt`) | Browser screenshot during the room, phone screen, logcat | A browser leg |
| Encrypted call share | Two browsers and the phone in an end-to-end encrypted call; share; a third joins; try a recording and captions; join with an older app build | Both browsers decrypt within 2 s; still decrypt after the third joins; recording and captions refused; older build refused with its message (`screen.rs`, `WebrootCallKeys.js`) | Browser screenshots with time, browser console, logcat | Two browsers; an older APK |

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
4. Test. Add the regression test that would have caught the bug (testing skill). Run `scripts/check-android.sh`
   after a Rust change.
5. Rebuild and install the APK. Re-run the same check, with the same steps.
6. Keep the `after` bundle. Compare it with `before`.
7. Update the item in `plans/Testing-Needed.md`: remove the row when all of it passed; keep it, with only the open
   parts, when some of it did not. Docs say what is checked, not when it last passed.
8. Run the pre-commit skill, then commit (working on your own, with the line naming yourself; push and open the PR).
