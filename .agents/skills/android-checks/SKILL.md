---
name: android-checks
description: Run the Android checks of plans/Testing-Needed.md on the emulator or a phone over adb, one item at a time; report each bug as an issue, fix it in a PR, and keep before and after evidence. Use before driving an Android device for a check.
---

# Android checks

For an agent that drives an Android phone or the emulator over adb. One item at a time: run the check, report each
bug, trace it to its root cause, fix it, keep before and after evidence. Read [AGENTS.md](../../../AGENTS.md), the
[building skill](../building/SKILL.md) and the [testing skill](../testing/SKILL.md) first.

## Disclaimer

Put this line at the top of every bug report, at the end of every commit message, and at the top of every PR text:

> Made by GPT Terra, an automated agent. A human must review it before it is merged or trusted.

Do not ask before you act. For each bug, open a GitHub issue (`gh issue create`). For each fix, branch from `master`,
commit, push and open a PR (`gh pr create`) that links the issue. For each hand-off to Sol, open an issue. Do not mark
a check passed that a human step did not reach.

## Who does what

| Owner | Rows |
| --- | --- |
| Terra | Setup and smoke; 177; 147 (not the XMPP opt-in); 91; 207; 210; 109; 211; 143 with a PIN |
| Sol | 143 fingerprint; 147 XMPP opt-in; 92; 208; 209; any step Terra stops at |

Terra does every step it can reach. At a step it cannot reach, Terra stops and hands it to Sol. The hand-off names the
row, the step, and the evidence directory.

## Setup

1. Source the toolchain: `. scripts/android-env.sh || exit 1` (`ANDROID_ENV_NO_NDK=1` for the emulator only).
2. Start a device: `./moq android emulator`, or plug in a phone with USB debugging on.
3. Set `ANDROID_SERIAL` when `adb devices` lists more than one device.
4. Build the APK: `./moq android build --target x86_64 --apk` (emulator) or `--target aarch64 --apk` (phone).
5. Build the server: `./moq build --debug` (the walks start it themselves).
6. Install `websocket-client` for python3 (the walks and the frame check need it).
7. Run `scripts/android-smoke.sh`. Fix a smoke failure first; every other check depends on it.

The existing helpers, all in `scripts/`:

| Helper | Use |
| --- | --- |
| `android-env.sh` | SDK, NDK, JDK paths |
| `android-smoke.sh` | Install, start, frame check, refused notification tap, restart |
| `check-android.sh` | Clippy for both Android targets; run after a Rust change |
| `android-location-share.sh` (+ `.py`) | Live location walk: server half, sign-in, share, notification, Stop |
| `android-maps-offline.sh` (+ `.py`) | Offline package walk: download, cut network, browse, save, flush |
| `android-frames.py` | DevTools socket checks: IPC in the page, none in a foreign frame |

Drive the WebView through its DevTools socket (`adb forward tcp:<port> localabstract:<socket>`, as
`android-smoke.sh` does). Drive Android's own UI with `uiautomator`, as `android-location-share.py` does.

## Items

Row numbers are the lines of [plans/Testing-Needed.md](../../../plans/Testing-Needed.md) on 2026-11-28. Find the
row by its text if the lines moved. Code paths: Kotlin is under
`crates/moqui-mobile/gen/android/app/src/main/java/org/moqui/mobile/`, Rust under `crates/moqui-mobile/src/`.

| Row | Item | Steps | Pass when | Evidence to keep | Needs a human |
| --- | --- | --- | --- | --- | --- |
| 91 | Offline maps, real network loss | Run `scripts/android-maps-offline.sh` on the phone. Then by hand: only-on-Wi-Fi download on cellular; cut Wi-Fi mid-download and resume; kill the app during a download; save a place offline with the app in the background; sign out in shared-device mode | Download waits for Wi-Fi; resumes from the cut; `PackageDownloadWorker` finishes after a kill; `FlushWorker` sends the place; packages are gone after sign-out | Walk output, `target/maps-offline/`, logcat filtered on `PackageDownloadWorker` and `FlushWorker`, `adb shell dumpsys jobscheduler` | Real Wi-Fi and cellular; turning the radio off |
| 92 | Offline maps, large real package | Build a package of a real region (hundreds of MB) from a real Protomaps extract and Overture import; download it on the phone; browse; search addresses | Download and build complete; browse has no gaps; search answers | Build and download times, `adb shell du` of the app's files, screens of browse and search | Real extract and import data; the desktop part of the row is not Android, leave it |
| 109 | Account switch clears origin (SEC-CLI-81, SEC-CLI-102) | Sign in as A; set `localStorage` and register a service worker over DevTools; switch to B; read both again. Extend the `android-frames.py` pattern: a cross-origin frame does a GET; read the headers the app scheme gets (`scheme.rs`) | B sees no `localStorage` key and no service worker of A (`PageStorage.kt`, `deleteOrigin`); the frame's GET is told apart from the main frame's | DevTools output before and after the switch, logcat, the headers logged | Two real server accounts |
| 143 | Keystore vault on a real phone | Set a screen lock and a fingerprint; choose device memory for the vault; lock the phone; open the vault; remove the fingerprint and open again | Device memory is offered only with a lock; opening asks for the fingerprint or lock screen; a removed key is reported, not a crash (`KeyVault.kt`, `keystore.rs`) | Screens of each prompt, logcat of `KeyVault` | Fingerprint and screen lock on a real phone |
| 147 | Live location on a real phone | Run `scripts/android-location-share.sh`. Then by hand: Not now; the notification's Stop; revoke location in Settings while sharing; sign out while sharing; dismiss the notification (Android 14); the XMPP opt-in | Each ends or refuses the share as the docs say (`LocationShare.kt`, `LocationStops.kt`, `location.rs`); a real XMPP client gets the position only after opt-in | Walk output, `target/location-walk/`, screens of each step, XMPP client log | A second XMPP account and client |
| 177 | Screen share acceptance walk (a test to write) | Write the walk on the emulator: consent through `adb shell appops set org.moqui.mobile PROJECT_MEDIA allow`, a browser leg sees the screen, Stop, leave, rotation, then an encrypted call | The walk passes twice in a row on the emulator | The walk's output and its last screen | None for the emulator walk |
| 207 | Screen share consent, Stop, rotation | Start a share in a group call; answer the consent dialog ("Share one app" and "entire screen"); Cancel once; Stop in the call; Stop sharing in the notification; leave; end the call; rotate during a share | Cancel shares nothing; a browser sees the screen within 2 s; each stop ends the projection and its notification; rotation keeps the share (`ScreenShare.kt`, `ScreenConsentActivity.kt`, `screen.rs`) | Screens of the dialog and notification, browser screenshot with time, logcat | Android 14+ phone; a browser leg |
| 208 | VP8 encoder | Share on a phone with a hardware VP8 encoder, then on one without; ask a keyframe and a lower bitrate from the browser | Hardware encoder picked when present; keyframe and bitrate take effect; software keeps 15 fps at 1280 px (`ScreenShare.kt`) | logcat line of the encoder picked, browser `getStats()` output | Two phones (with and without hardware VP8) |
| 209 | Share over mobile network | Share over cellular to a public media server; block UDP and share again; constrain the uplink | Share works over UDP and over ICE-TCP; bitrate goes down with the uplink (`screen.rs`) | Browser `getStats()` (candidate type, bitrate), logcat | Cellular network; a public media server |
| 210 | FLAG_SECURE in a share | Share in a call; open a room with Block screenshots | Browser sees black while the room shows (`ScreenSecurity.kt`) | Browser screenshot during the room, phone screen, logcat | A browser leg |
| 211 | Encrypted call share | Two browsers and the phone in an end-to-end encrypted call; share; a third joins; try a recording and captions; join with an older app build | Both browsers decrypt within 2 s; still decrypt after the third joins; recording and captions refused; older build refused with its message (`screen.rs`, `WebrootCallKeys.js`) | Browser screenshots with time, browser console, logcat | Two browsers; an older APK |

When a human step is needed and no human is at hand, stop at that step. Report what passed and what is still open.

## Evidence

Keep evidence with `.agents/skills/android-checks/evidence.sh`:

```sh
adb logcat -c
.agents/skills/android-checks/evidence.sh 2026-11-28-row210 before scripts/android-smoke.sh
# fix, rebuild, install
adb logcat -c
.agents/skills/android-checks/evidence.sh 2026-11-28-row210 after scripts/android-smoke.sh
```

It writes `target/android-checks/<run>/<label>/` with `screen.png`, `logcat.txt`, `device.txt` and `command.txt`.
It exits with the command's exit code. Add browser screenshots and other files to the same directory.

### Enough evidence

A reader must be able to fix a failure, or trust a pass, from the evidence alone, without a re-run.

| For | Keep |
| --- | --- |
| Every step, pass or fail | A screenshot after the step, with the time; the exact command or tap; the app and server git SHA |
| A failure | Full `logcat.txt` from `adb logcat -c` to the failure; the stack trace or error line quoted in the report; the server log around the same time; the expected and the actual screen side by side |
| A pass | The screen or output that shows the pass criterion; the log line that proves it (for example the worker that finished, the encoder picked, the `getStats()` value) |
| A fix | The same step, `before` and `after`, with the same command; the regression test's output failing on the old code and passing on the new |
| A hand-off to Sol | The last screen reached, the step that blocked, and what Sol must supply |

### Publish the evidence

`target/` is not committed, and `gh` cannot attach files. So:

1. Push the run directory to an evidence branch: `evidence/<run>`, holding only `android-checks/<run>/`. Never merge it.
2. In the issue or PR, embed each screenshot with
   `![<step>](https://github.com/moqui/mr-moqui/blob/evidence/<run>/android-checks/<run>/<label>/screen.png?raw=true)`.
3. Quote the key log lines inline. Put longer logs in `<details>` blocks, and link the full file on the branch.
4. Put a pass table in the PR text: row, step, result, and the link to its evidence.

## Bug report

```markdown
> Made by GPT Terra, an automated agent. A human must review it before it is merged or trusted.

# <Short title: what fails, where>

- Row: plans/Testing-Needed.md line <n>, "<item>"
- Device: <model>, Android <version> (API <n>), <phone or emulator>
- Build: app <versionName>, git <sha>, <debug or release>, server <debug or release>
- Steps:
  1. ...
- Expected: ...
- Actual: ...
- Root cause: <file:line>, <one sentence: why it fails>
- Fix: <what changed, file:line>
- Test: <the regression test that would have caught it, or why none>
- Error: <the quoted log or stack trace line>
- Evidence before: <evidence branch link>, with the screenshot embedded
- Evidence after: <evidence branch link>, with the screenshot embedded
- Passed: <steps that passed, each with its evidence link>
- Still open: <steps not reached, and the human they need>
```

## Fix loop

1. Reproduce. Run the same check again. Keep the `before` bundle.
2. Trace. Read logcat and the code the row names. Find the line that causes the failure, not only where it shows.
3. Fix. Change as few lines as you can. Keep the structure of the code. Follow AGENTS.md.
4. Test. Add the regression test that would have caught the bug (testing skill). Run `scripts/check-android.sh`
   after a Rust change.
5. Rebuild and install the APK. Re-run the same check, with the same steps.
6. Keep the `after` bundle. Compare it with `before`.
7. Update the row in `plans/Testing-Needed.md`. Write the run, its date and the platform in the plan or guide the row
   links. Remove the row when all of it passed. Keep the row, with only the open parts, when some of it did not.
8. Commit with the disclaimer at the end of the message, push, and open the PR.
