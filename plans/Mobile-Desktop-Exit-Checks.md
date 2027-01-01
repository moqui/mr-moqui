# Mobile-Desktop exit checks

The checks on installed apps that close MD1 to MD6 of the archived [Mobile-Desktop](archive/Mobile-Desktop.md) (§8,
"Exit evidence"), listed in [Testing-Needed](Testing-Needed.md#desktop-and-mobile-apps-for-v010). They are run by hand
on real machines, not in the test suites: several take a sleep, a second machine or minutes of waiting. Each says what
to set up, what to do, and what to record. Record the results here, under [Results](#results) (a line per check: date,
OS and version, app version, pass or what failed), file what fails as a fix in
[Remaining-Work](Remaining-Work.md#desktop-and-mobile-apps), and take the row out of Testing-Needed when its
milestone's checks all pass.

Build the bundles with `./moq desktop build` (signed and with updates when their variables are set,
[Build-Test](../docs/Build-Test.md#desktop-app)) and install them as a user would: the `.dmg` on macOS, the
Flatpak on Linux (`--bundles flatpak`; the `.deb` and the AppImage are for custom builds). A development run (`./moq
desktop`) is not an installed app: it uses the repository's runtime and never opens the DevTools protocol in a bundle.

Where a check names the app's config directory, it is `~/Library/Application Support/org.moqui.desktop` on macOS and
`~/.config/org.moqui.desktop` on Linux; the runtime is under the app data directory
(`~/Library/Application Support/org.moqui.desktop/runtime`, `~/.local/share/org.moqui.desktop/runtime`). In a Flatpak
they are `config/org.moqui.desktop` and `data/org.moqui.desktop/runtime` in `~/.var/app/org.moqui.desktop`.

The Android app (MD6) is built with `./moq android build --release` (signed with the development key, or one of your own,
[Signed-Builds](../docs/Signed-Builds.md#android)): the APKs are under
`crates/moqui-mobile/gen/android/app/build/outputs/apk/<abi or universal>/release/` and the AAB under
`.../outputs/bundle/universalRelease/`. Install the APK with `adb install`, or the AAB through a Play internal testing
track. The app's files are under `/data/data/org.moqui.mobile/`: the account's store is `client/data/<account>.db`,
readable with `adb shell run-as org.moqui.mobile` in a debug build only; the app's log is `adb logcat -s moqui-mobile
moqui-calls`.

## Setup

- A clean machine or user account for each OS: macOS (the version of MD0's matrix) and Linux (Ubuntu 26.04, GNOME).
- An edge node (`node_role=front_edge`) and an all-in-one node (`node_role=all-in-one`) reachable from the internet, each with
  a name for the local node's web access, mail (MX) and, for the call check, calls and TURN set up
  ([Edge-Node](archive/Edge-Node.md)).
- A remote server with BOSS for the client checks, with a user who has a second factor, and one identity provider for
  SSO.
- A second device (a phone or another computer) with a browser.
- For MD6: an Android phone (Android 14 or later, its Android System WebView 141 or later, with Play services), over
  adb (USB or wireless debugging), with a Bluetooth headset; and a Firebase project whose `google-services.json` is in
  the build and whose service account is the server's `fcm_service_account` (with `fcm_project_id`). Some checks also
  run on the `moqui-36` emulator, as marked.

## MD1 and MD2: the node on this computer

The node runs in process with no port by default (MD2); switch to the sidecar from the tray (the node item) for the
checks marked both, and run them in each mode.

1. **First run** (both). Install and open the app on the clean machine.
   - The splash page shows, says that the database is set up the first time, then the node's login page asks for the
     initial admin. Create it. For check 2 select "Also join Administrators - Advanced" for `LISTENER_CONTROL`.
   - The apps open, and System's home suggests an edge node under Needs attention, linked to the pairing wizard.
   - Record: the time from opening to the login page (cold start).
2. **No port** (in process). With the app running, `lsof -nP -iTCP -sTCP:LISTEN` (macOS) or `ss -ltnp` (Linux).
   - Record: no HTTP or cluster port of the app; only listeners the runtime's properties ask for (SSH, SMTP, calls).
   - Turn HTTPS on at "Services and ports…" in the tray: `https://localhost:8443/` answers on this computer alone, with the
     self-signed certificate, and the window stays on the app scheme. Change its address to `0.0.0.0`: another device reaches
     it. Restart the app: both hold. The same for SSH. Turn them off again.
3. **Pairing with an edge node** (both). Pair through the wizard with the edge node's token.
   - From the second device, open the local node's web access name on the edge node and sign in.
   - Record: the pairing succeeded, the site answers through the edge, and the edge's status page shows the link up.
4. **Pairing with an all-in-one node** (both). Unpair, then pair with the all-in-one node; as in 3.
   - Also send a mail to an address of the local node and one of the server's: each lands with its owner.
5. **Mail across a sleep** (both). With the app paired and running, put the computer to sleep for at least ten minutes.
   From elsewhere, send three numbered mails to the local node's address during the sleep.
   - The edge node's offline page shows for the local node's web access while it sleeps.
   - Wake the computer. Record: the link comes back by itself (the app's log: the wake and `/health` ready), and the
     three mails arrive in order, once each.
6. **A call with media on the edge** (both). From the second device, call a user of the local node through the edge;
   answer in the app.
   - The first call asks for the microphone (macOS asks once, for the app).
   - Record: audio both ways, an encrypted call where both ends support it (the call's lock), and that the media went
     through the edge node (its call status). On Linux, the call runs in the app's window (CEF); record it the same.
7. **Mail and call links** (both). "Make default for email and calls" in the tray; click a `mailto:` link and a `tel:`
   link in another app.
   - Record: Compose opens filled in, and the Dialer with the number, in the Comms app of the node (BOSS's Comms when
     BOSS is installed, also with the sidecar).
8. **A large download** (both). Export a large report or download an attachment over 16 MB.
   - The save dialog asks where; a notification says when it is saved. Record: the file is whole, and the app's memory
     (Activity Monitor or `ps`) did not grow by the file's size while it downloaded.
9. **PDF** (in process). Print a document to PDF (a screen's PDF button, or `/fop/...`) on a machine with no Chromium
   installed and none configured.
   - Record: the PDF opens and looks as on a server; the app's log says "PDF on the app's own Chromium (CEF)".
   - Check the bundle's `notices/chromium-credits.html` is in the app's resources.
10. **Backup and restore** (both). Back up now from the tray; change a record; Restore from that backup.
    - Record: a `-before-restore` dump is written first, the node comes back with the record as it was, and the window
      signs in again.
    - Leave the app running overnight with the nightly backup on: record that a dump is in the backups folder.
11. **An upgrade that keeps the data** (both). Install a newer build over the installed one (or take an update from
    the feed, with updates on).
    - Record: the app restarts, the window is still signed in (the node's cookie in `node-cookies`, in process), and
      the data and the pairing are as before. Then upgrade an install in sidecar mode to one in process: the same data
      directory, no new initial admin.
12. **Quit and crash** (both). Quit from the tray: no `moqui`, `postgres` or app process is left. Then end the app
    with `kill -9`, and open it again.
    - Record: the next start takes over the orphaned Postgres (its log says so) and stops it on quit.
13. **Startup and memory** (both). With the node paired and idle for five minutes, record the resident memory of the
    app, its helpers, `moqui` (sidecar) and Postgres together; then after ten minutes of use (mail, chat, a report, a
    PDF) again. Record the cold start of check 1 and a warm start (quit and open again). Compare the two modes, and
    the web client in a browser against the same node.
14. **Linux** (both). Run checks 1 to 13 on Linux, from the Flatpak. Also: the tray, the
    notifications, Start at login (the desktop may ask), the backup dialogs, and Developer tools: off, the terminal is
    not offered; turned on, the question with its command, then the terminal is this computer's shell and the Dev AIDE
    has a repository of the home folder; off again, `flatpak override --user --show org.moqui.desktop` allows neither.

## MD3: the client of a remote server

Switch to the client from the tray ("Use as a client of a server").

1. **No network.** Sign in to the remote server, then turn off the network and quit and open the app.
   - Record: the shell opens with its last apps and counts, marked offline; it says so in the bar.
   - Turn the network on: the shell reloads with the server's data once its socket opens.
2. **Sign-in with a second factor**, and **SSO** through the identity provider in the system browser.
   - Record: both end signed in; the device list (the account menu's Apps and devices, and BOSS's Account settings)
     shows this computer once for each.
3. **Revocation.** From BOSS on another device, sign this computer out (revoke its device).
   - Record: within a minute the socket closes and the shell shows the sign-in; the key is gone from the key store.
4. **Key renewal.** On a test server, set `login-key/@device-expire-hours` short (say 3 hours) and sign in; wait past
   two-thirds of it with the app running (the renewal looks every six hours and at start: quit and open the app to
   check sooner).
   - Record: the device list shows the same device with a new expiry, the app is still signed in, and its sockets
     opened again; the old key is refused ten minutes later.
5. **An older or newer server.** Against a server whose `clientConfig` has a newer `server.clientApi` than the app
   knows, the shell says to update the app.
6. **Account switching.** Add a second account on another server; switch between them.
   - Record: each shows its own apps, windows and sockets close on a switch, and a page's browser storage is the
     account's own (a chat draft in one does not show in the other).
7. **Links, downloads, PDF.** In an app window, follow a link to another site (it opens in the system browser), download
   a large attachment (as check 8 above), and open a PDF.
8. **Capability boundaries.** In an app window (a server page), from the DevTools of a development run only, check that
   `window.moquiDesktop` has only `socket` and `storageScope`, and that calling another command (`client_state`) is
   refused. In the shell, check that a server page or script cannot load on the shell's origin (it opens in an app
   window). Since MD3 an app window's `moquiDesktop` also has the members of later milestones, each with its own check:
   `outbox` and `drafts` (MD4), `vault` (V5, vault screens only), `openInShell`, and the screen share's `capture*`.
9. **Camera and microphone.** Start a call from the main window (a room's Call, the Dialer): it is granted (and the OS
   asks once); a page of another origin is never shown in the app, so there is nothing else to grant.
10. **Calls in the main window.** The main window owns the account's calls.
    - From a browser, call this user while the app is hidden to the tray, and again while it shows but another app has
      the focus. Record: a native notification each time (a click shows the call's screen in the main window), and the
      ringtone heard without first clicking in the window (CEF's `--autoplay-policy=no-user-gesture-required`).
    - Answer an end-to-end encrypted call there, from a browser on another computer. Record: audio and video both ways,
      the call's lock, and that the frames decrypt (no "frames do not decrypt" on the roster; the SFrame worker runs
      under the shell's CSP with no CSP error in the DevTools console of a development run).
    - In an app window, open that call's screen (Calls, History): it offers Open in the app's Calls and joins nothing;
      a call started there (a plain one) is joined in the main window; its ring bar does not ring aloud.
    - `tel:` link with the Dialer already shown: the second number fills it.
    - Turn the network off: a call's screen and the Dialer say they need a connection; on again, they come back.
    - Switch account or sign out in a call: it asks first, and the other people see this user leave.

## MD4: offline data and bundled Comms

In the client, against the remote server with BOSS. A personal account is one signed in with "This is my device", a
shared one with "Shared device" (the build's `<client-conf device-mode>` is `choose`). The account's store is
`client/data/<account>.db` in the app's config directory.

1. **Personal and shared sign-in.** Sign in to one account as personal and another (another user or server) as shared.
   - Record: the sign-in asked for the mode; `accounts.json` shows each account's `deviceMode`; each has its store.
   - Sign in to the personal account again choosing shared: it stays personal and the shell says why.
2. **Offline restart.** With the personal account, open a few rooms (one encrypted), a mail folder and a thread, and
   start a chat draft and a Compose draft. Turn the network off (or stop the server), quit and open the app.
   - Record: the shell opens offline; Chat shows the rooms and their messages to where they were read or mirrored, then
     the end of kept history; the encrypted room's messages decrypt; the Inbox shows the folder and the thread; both
     drafts are there.
3. **Queued sends.** Still offline: send a chat message, one with an attachment, mark a room read, send a mail with an
   attachment, and archive a thread. Quit and open the app again, still offline.
   - Record: each shows as queued (the Inbox's Outbox for the mail); the room shows read and the thread archived at once.
   - Turn the network on. Record: each is sent once (the server's room and Sent folder, and a browser of the other user,
     show one message each, the attachments once); the queued rows go.
4. **A reopened draft.** Online, save a Compose draft; go offline, reopen it from Drafts, change it and send.
   - Record: it is queued; once online the one draft is sent, not a second copy (one message in Sent, none left in
     Drafts).
5. **Discarded.** Offline, queue a chat message and a mail, and Discard each from its row; go online. Record: nothing
   is sent, and the store's files of the mail's attachment are gone.
6. **Sign-out by mode.** Sign the shared account out with an item still queued.
   - Record: the shell lists the unsent item and asks first; after it, the account's entry, its store file and its
     files are gone, and signing in again shows no kept data (an app window's browser storage of it is cleared too).
   - Sign the personal account out: its store is still there; signed in again and then offline, it reads as before.
   - Revoke the shared account's device from BOSS on another device: its data is deleted as on sign-out; revoke the
     personal one: its data is kept until the account is removed from the account menu.
7. **The outbox moved from an MD3 build.** Install an MD3 build, sign in, go offline and queue two chat messages and a
   chat draft (kept in the page's `localStorage`). Install the MD4 build over it and open it online.
   - Record: both messages are sent once and the draft is in Chat; the browser storage no longer holds them.
8. **Encrypted room offline.** Restart the app offline after reading an encrypted room. Record: its messages decrypt
   (the store key from the key store); in an app window an encrypted room offers Open in Chat, and the device list
   shows one device for this computer, "MR Moqui desktop on <host>".
9. **Mirror bounds.** On a test build set `mirror-days` short (say 2), `prefetch-rooms` 3 and `prefetch-mail` 10.
   - Record: a personal account's store holds rooms and mail back about two days and no further (older pages need the
     server); a shared account's the three latest rooms and the inbox's ten latest threads.
10. **Store cap.** On a test build set `store-max-mb` small (say 5) and read rooms and mail past it, with a queued send
    and a draft.
    - Record: the store file stays near the cap, the least recently read rooms and threads go first, and the queued
      send and the draft are kept and sent.

## MD5: reliable synchronization

In the client, against the remote server with BOSS at `clientApi` 4 (its `/qapps/clientConfig` says so), with a
personal account. A lost answer is made with a relay between the app and the server that lets a request through and
drops its answer: for example [Toxiproxy](https://github.com/Shopify/toxiproxy) with a `timeout` toxic on the
downstream, the account's server URL pointing at the relay. Where a check reads the account's store, open a copy of
`client/data/<account>.db` with `sqlite3` (its `outbox`, `sync_cursor` and `upload` tables).

1. **Lost answers.** With the relay dropping answers, send a chat message, edit and react to one of your messages, vote
   in a poll, archive a thread, and send a mail with an attachment; then let the answers through.
   - Record: each shows as waiting (the message's row, the change under its message, the Inbox's Outbox), is tried
     again, and is made once: one message, one edit, one reaction, one vote, the thread archived, one mail in Sent with
     its file once, in the server's data and in a browser of another user. The server's log shows the retries answered
     `duplicate`.
   - With IronStone's internal messages: offline, send one; it waits in the Outbox (not "needs a connection"); online,
     through a lost answer, it is sent once.
2. **Restart mid-queue.** Offline, queue a chat message, an edit, a thread's read and a mail; go online and quit the app
   while one is sending (the relay holding its answer); open it again.
   - Record: the outbox still lists what was not answered (the one that was sending waits again), and each is made
     once.
3. **Duplicate events.** Keep the shell and an app window on the same room (two sockets), and have another user send,
   edit, react to and delete messages there.
   - Record: each shows once in both windows, and once in the store's room read offline afterwards.
4. **Revocation.** Offline, queue a chat message, an edit and a mail; revoke this device from BOSS on another device; go
   online.
   - Record: the queued items say "sign in again to send it" (held), nothing is sent with the old key, the shell asks
     to sign in, and after the sign-in each is sent once. With a shared account: the sign-out's list named them, and
     they are deleted with its data.
5. **One bad item.** Queue a chat message to a room this user is then removed from (by another user), a message to
   another room, and a reaction there.
   - Record: the first says "Not sent" with the server's reason, with Retry and Discard; the other room's message and
     the reaction are made without waiting for it; Discard drops it and nothing more is sent.
6. **A draft conflict.** Save a Compose draft online; go offline, change it here and send it; meanwhile change the same
   draft in a browser and save it there. Go online.
   - Record: nothing is sent; the Inbox's Outbox says "Changed elsewhere: your version is kept as a copy"; Open the copy
     shows a new draft with this computer's text, and the browser's draft is as it was saved there. Retry instead
     sends this computer's version once (one message in Sent) and the copy goes; Discard keeps the copy, listed in the
     Outbox to open or delete.
7. **A thread state conflict.** Offline, archive a thread; meanwhile a new message arrives in it (or another device
   marks it unread). Go online.
   - Record: the thread is not archived; the Outbox says "Changed on the server" and the list shows the thread as the
     server has it; Retry archives it anyway, Discard leaves it.
8. **Resumable upload across a restart.** Offline, send a mail with a 20 MB attachment; go online and quit the app while
   it uploads (the store's `upload` row shows an offset part way); open the app again.
   - Record: the upload goes on from where the server says it is (`uploadStatus`; the server's log shows the first
     chunk after the restart at that offset, not 0), and the mail is sent once with its file once and whole.
9. **The feeds after a long offline.** On a test server set `chat_changes_keep_days` and `mail_change_keep_days` to 1.
   Read a few rooms and folders, quit the app, and for two days have other users send, edit, delete and react, add
   and remove this user from rooms, and move, read and delete mail. Open the app.
   - Record: the feeds answered `reset` and the store read again what they cover (the log says so); each room and folder
     shows the server's state (edits, deletions, a room left gone, a room joined listed), no message twice and none
     that was deleted; offline again afterwards, the same.
   - With the usual keep (30 days) and a day offline: the feeds catch up without a reset (the `sync_cursor` rows move
     on), and the rooms with nothing new are not read again.

## MD6: the Android app

On the phone, against the remote server with BOSS at `clientApi` 4, from a release build with Firebase. Where a check
says "as on desktop", run that check of MD4 or MD5 on the phone and record it the same way.

1. **Install.** Install the release APK (`adb install`) on a phone that never had the app, and once from the AAB
   through a Play internal testing track.
   - Record: the app's version (Settings, Apps: the crate's version, its code), that it opens to the shell, and the
     APK's and the installed size.
2. **The offline shell** (also the emulator). With the network off (airplane mode), open the app for the first time.
   - Record: the shell opens with the sign-in and says there is no connection; nothing crashes.
3. **Sign-in by password and by SSO.** Sign in with a password (a user with a second factor), then add an account by
   SSO through the identity provider (the system browser, back to the app through `org.moqui.mobile:/sso`).
   - Record: both end signed in; BOSS's Account settings shows this phone once for each, named "MR Moqui on <model>";
     notifications and the microphone are asked once, after the first sign-in.
4. **Offline reads, drafts and the outbox, as on desktop.** Run MD4's checks 2 (offline restart), 3 (queued sends), 4
   (a reopened draft), 5 (discarded) and 8 (an encrypted room offline), and MD5's 1 (lost answers), 5 (one bad item)
   and 6 (a draft conflict), with the phone's airplane mode for offline and swiping the app away for a restart.
   - Record: each as on desktop; where one differs, what the phone did.
5. **Process death mid-queue.** Offline, queue a chat message, a reaction and a mail with an attachment over 1 MB.
   Go online and, while they send, end the process (`adb shell am kill org.moqui.mobile` with the app in the
   background, or let Android end it under memory pressure).
   - Record: what was not answered is sent once when the app opens again (MD5 check 2). Then queue one offline,
     background the app and turn the network on without opening it: within a few minutes the background send
     (WorkManager; the log's "Outbox: a background send ran") sends it once, with the app still closed.
6. **Account switch.** With two accounts on two servers, switch between them in the shell, with a server app open.
   - Record: each shows its own apps, chat and mail; the server page closes on a switch; a chat draft in one does not
     show in the other.
7. **A ring on a locked phone** (needs Firebase). Lock the phone with a PIN and leave it a minute (the app in the
   background), then call this user from a browser.
   - Answer: record the full-screen ring over the lock screen (or the heads-up notification, where the user turned
     full-screen intents off), the time from the call to the ring, that Answer shows the app over the lock screen in the
     call with audio both ways, and that hanging up returns to the lock screen.
   - Decline: call again with the app swiped away; Decline on the ring. Record: the caller sees it declined, with the
     app not opened.
   - Ring ended: call again and cancel from the browser before answering, and once answer on another device of the
     same user. Record: the ring stops each time within a few seconds (`ringEnded`).
   - Once in Doze (the screen off, `adb shell dumpsys deviceidle force-idle`): record that the ring still comes.
8. **Bluetooth and speaker routing.** In a call answered on the phone, with a Bluetooth headset paired: answer from
   the headset's button, move the audio between the earpiece, the speaker and the headset, and turn the headset off
   mid-call.
   - Record: where the audio went each time, and that the headset's hang-up ends the call in the app too (a known gap:
     record what happens).
9. **An encrypted call on WebView 141+.** Answer an end-to-end encrypted call from a browser on a computer
   (Settings, Apps, Android System WebView: its version).
   - Record: audio (and video) both ways, the call's lock, and no "frames do not decrypt". On a WebView below 141
     (the emulator's 133), the ring screen says encrypted calls need a newer WebView and the call is refused.
10. **A network change mid-call.** In a call, move from Wi-Fi to mobile data (turn Wi-Fi off) and back.
    - Record: whether the call carries on, how long the audio dropped, or that it ended with a message.
11. **Revocation.** Offline, queue a chat message; revoke this phone from BOSS on another device; go online.
    - Record: as MD5 check 4: nothing is sent with the old key, the shell asks to sign in, and the push token is gone
      (a call to the user no longer rings this phone).
12. **An app upgrade keeping the data.** With an account signed in, data read and an item queued offline, install a
    newer build over it (`adb install -r` of a build with a higher version, or the next Play track release).
    - Record: still signed in (the Keystore-sealed key read), the store's data there, the queued item sent once, and
      rings still come (the push token kept).
13. **Startup and memory.** On the phone, with an account signed in and idle five minutes: the cold start to the shell
    (`adb shell am start -W -n org.moqui.mobile/.MainActivity`, its `TotalTime`, after `am force-stop`) and a warm one;
    the app's memory (`adb shell dumpsys meminfo org.moqui.mobile`, TOTAL PSS) at idle and after ten minutes of chat,
    mail and a call. Also an hour in the background with a ring: the battery use (Settings, Battery).
    - Record: the times and sizes, with the phone's model and Android and WebView versions.

## Results

The runs of the MD1 to MD6 checks above, a line each: the milestone and check, the date, the OS (or phone, Android and
WebView) and its version, the app version, and pass or what failed. The first ran on a Mac in a development run on
2026-12-03 (the checks an agent can drive); on 2026-12-06 an agent ran the installed bundles on KDE (two clean VM
overlays, local BOSS servers with demo data, a Firefox peer, a loopback TLS relay and SMTP receiver).

Still open on Linux after that run:

- The seal on the installed bundles again, now that the app keeps a generated passphrase in the wallet (the run checked
  the prompt it replaced): a first run with and without a wallet, the recovery shares, a wallet entry that does not
  open the seal, a backup and a restore in both node modes.
- Pairing (MD1/2-3 to 6, 13): a host name with a certificate that chains to a root the wizard bundles.
- Each package in both node modes for each check (MD1/2-14); the overnight backup (MD1/2-10); MD5-9's day-long reopens;
  the installed SSO hand-off (MD3-2); links, PDF, call notifications and media from an app window (MD3-7 to 10); two
  windows (MD5-3); GNOME.

| Check | Date | Platform | App version | Result |
|---|---|---|---|---|
| MD1/2-1 Recovery, in process | 2026-12-19 | macOS 27.2.1, M1 Pro, arm64 bundle then /Applications, disposable home, file key store | 0.1.0 at `bc1a74fc1` with the run's changes | The production database finished while the shares stayed on screen. Quit before acknowledgment kept the marker. The next launch explained the replacement and showed five new shares with none in common. Save wrote a 0600 file. Continue still needed the checkbox and then cleared the marker. The screen and file now cover a manually chosen passphrase too. |
| MD1/2-1, 2, 12 First sign-in and window, in process | 2026-12-19 | macOS as above, installed app | same | The first administrator signed in to Applications. System › Needs attention linked to EdgeNode/Pair/EdgeUrl. No TCP listener (`lsof`). An ordinary administrator saw the listeners and the permission required. Close kept the node alive, a second launch restored the same page, closing again left `closed-told` unchanged, and ⌘Q stopped the node. The temporary home prompted Chromium for a login keychain. Cancel let the app continue. Startup timings include input and that prompt. |
| MD1/2-1, 2 First run, sidecar | 2026-12-19 | macOS as above, installed app, separate disposable home | same | Both modes loaded 27,083 records. The sidecar answered ready behind the shares with only its HTTP port on 127.0.0.1. The first administrator signed in to Applications. The suggestion under System › Needs attention opened the wizard at Address and Pairing code. No connection attempted. |
| MD1/2-12 Sidecar restart | 2026-12-19 | macOS as above | same | Stopped the child with SIGTERM, then after Restart with SIGKILL. Each time the app reported the exit and Restart reopened the node on the same loopback port with the same seal and no new shares or seed data. Ready in 5.3 and 5.2 s including unlock. After SIGKILL the original Postgres PID stayed. ⌘Q stopped all three processes. A crash of the parent itself remains to test. |
| MD1/2-2 Loopback switches, sidecar | 2026-12-19 | macOS 27.2.1, M1 Pro, rebuilt arm64 bundle, disposable home | same | With ADMIN_ADV, System › Services and ports turned on HTTPS 8443 and SSH 2222. Before and after a child restart, `lsof` showed both on 127.0.0.1 only, HTTPS health was ready and SSH answered SSH-2.0. The app stayed signed in on its original loopback HTTP port. Turning both off with a reason closed both ports, persisted both false in the runtime's .env and left HTTP ready. The in-process changes and access from another device remain open. |
| MD1/2-9 Bundle | 2026-12-19 | macOS as above | same | Chromium credits present. The first DMG build hit a busy temporary volume at eject. Ejecting it again and converting the image worked. `CI=true ./moq desktop build` completed unattended including the CEF helper check. The final DMG passed `hdiutil verify` and its mounted app matched the build. PDF output remains to test. |
| MD1/2-1 First run, in process | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7: Wayland (.deb), X11 (AppImage) | 0.1.0 at `0ce83eb5c` | Fail (blocker), fixed: the node logged "gcc could not build the libxml2 shim" and never served; the build now links the shim |
| MD1/2-14 Linux sidecar lookup | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb | 0.1.0 at `0ce83eb5c` | Fail, fixed: sidecar mode looked for `moqui` beside `/usr/share/MR-Moqui/moqui-desktop`, not at `/usr/bin/moqui` where the .deb installs it |
| MD1/2-1 First administrator | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7: both packages | 0.1.0 at `0ce83eb5c` with the run's fixes | Fail, fixed: on a new database `/Login/initialAdminNeeded` answered false (the seeded `_NODE_` counted as an account) |
| MD1/2-1 Seal and seed data | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, X11, installed AppImage | 0.1.0 at `0ce83eb5c` with the run's fixes | Fail, fixed: an unsealed production node skipped framework seed files and creating the administrator failed (HTTP 500); a sealed one loaded 19,619 records, created the administrator and reached System › Edge Node › Pair, the sidecar of the .deb too |
| MD1/2-1, 14 Seal prompts | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass, with the first seal fix (a kdialog prompt, replaced since by the wallet-held passphrase): remembered and declined, a wrong passphrase, no Secret Service, the recovery shares shown, the same `seal.json` across starts; to run again (below) |
| MD1/2-2 No port | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, in process | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: no TCP listener by default; Open ports opened 127.0.0.1 with `/health` ready, and clearing it closed it |
| MD1/2-7, 9, 14 Linux integration | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, in process | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass in part: the autostart entry; mailto, tel and sip to MR-Moqui.desktop; PDF on the app's CEF. Compose, the Dialer and a PDF in a window not seen there |
| MD1/2-9 Print to PDF | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, X11, installed AppImage | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass in part: Edge Node Status as a one-page Letter PDF (15,545 bytes) from the app's CEF; viewing it in a window and comparing with a server's not done |
| MD1/2-10, 12 Backup and quit | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, in process | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass in part: Back up now wrote a sealed dump pair (6.6 MiB), the scheduled job one; Quit left no node or Postgres. The overnight backup not seen |
| MD1/2-10 Restore, sidecar | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb | 0.1.0 at `0ce83eb5c` with the run's fixes | Fail, fixed: the backup helper could not open the passphrase seal, wrote a stray `pgpass` and stopped the running postmaster. Then: backed up while serving, the before-restore dumps, the earlier value back after the restart |
| MD1/2-10 Restore, in process | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, X11, installed AppImage | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: the before-restore dumps, the sealed backup restored, ready again in 1.94 s, the later change gone |
| MD1/2-12 Force quit | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: sidecar, SIGKILL to the app stopped its Postgres and a restart opened the same database; in process, Postgres outlived the app and the restart adopted it, and Quit stopped it |
| MD1/2-3, 4 Edge and all-in-one pairing | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, X11, installed AppImage, in process | 0.1.0 at `0ce83eb5c` with the run's fixes | Blocked: the wizard refused both local roles' certificates (UnknownIssuer): it trusts its bundled roots, not the fixture CA |
| MD1/2-5, 6 and the edge terminal | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, X11, installed AppImage | 0.1.0 at `0ce83eb5c` with the run's fixes | Blocked on a paired link, as MD1/2-3 |
| Terminal 2, Developer tools | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, X11, installed AppImage; Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, sidecar | 0.1.0 at `0ce83eb5c` with the run's fixes | Fail, fixed: Developer tools on an existing node left Dev AIDE at HTTP 403 (its seed never loaded); then its 44 records loaded once and the overview answered on two starts. The terminal reattached to the same process after Quit |
| Terminal 1, a remote server | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, client | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: one password confirmation, the command line and New › Shell, vim, htop, Ctrl+C, a resize; the floating shell kept its output |
| MD3-1, MD4-2 Offline cold start | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, client | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: three rooms, the chat draft and the encrypted room after its keys loaded |
| MD3-2, MD4-1 Second factor | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, client | 0.1.0 at `0ce83eb5c` | Pass: the single-use code opened Chat with the seeded rooms; the store under `client/data` |
| MD3-3, MD4-5, MD5-4 Revocation | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, client | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: revoked, signed out within 41 s of reconnecting with one held chat kept; the peer saw none; signed in again, exactly one, the discarded one never |
| MD3-5 Newer server | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, X11, installed AppImage, client | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: "The server is newer than this app: update the app" |
| MD3-6, MD4-1, MD4-6 Two servers | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, X11, installed AppImage, client | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: a shared and a personal account on two servers, a store each, a draft each; shared sign-out warned of its draft and removed its store only |
| MD3-7 Large attachment | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, client | 0.1.0 at `0ce83eb5c` with the run's fixes | Fail (memory): the 20 MiB file saved matched, but main-process RSS rose 62,288 KiB over 507,624 KiB at the first sample |
| MD3-10 Link handlers | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, client | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: mailto filled Compose; a second tel link replaced the Dialer's number |
| MD4-2, 3, 4 Mail offline | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, client | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: the Inbox, the draft reopened in the editor, a send with a 20 MiB attachment queued in the Outbox |
| MD4-3, MD5 Queued chat | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, client | 0.1.0 at `0ce83eb5c` | Pass: no copy at the peer while disconnected, one after |
| MD4-7 Upgrade from MD3 | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland | MD3 `7eb797f80`, then 0.1.0 | Blocked in part: the rebuilt MD3 bundles showed an empty window, so no legacy data was made; the current .deb over the old showed sign-in and signed in |
| MD5-1, 2 Lost reply | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, client | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass in part: the relay dropped the answer and the peer had one copy before and after a restart; one request went, so no duplicate on the server was tried |
| MD5-5 One bad chat | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, client | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: the send to a room left failed (400, "Chat room 100001 not found") with Retry and Delete; the other room had one copy |
| MD5-6 Draft conflict | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, client | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: in conflict, Open the copy, Retry delivered the desktop's version once |
| MD5-7 Thread conflict | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, client | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: "Changed on the server", and Retry archived it |
| MD5-8 Resumed upload | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, client | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: resumed at 1,048,576; one delivery, its SHA-256 the source's |
| MD3-4 Key renewal | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb, client | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass in part: after the grace the old key was refused (401) and the new one taken (200); the device list and the socket's reopening not seen |
| MD1/2-10 nightly, MD5-9 one and two days | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb | 0.1.0 at `0ce83eb5c` with the run's fixes | Not seen: the timers were stopped before their observations |
| MD3-1 No network (the server stopped, the app quit and opened) | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `843b2563d` | Pass: the shell opened with the last apps, rooms and counts, "Offline: showing what was last seen" and "Reconnecting"; it reloaded once the server answered. The computer's own network was not turned off |
| MD3-6 Account switching (two users of one server) | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `843b2563d` | Pass in part: each account its own apps, its app windows closed on a switch, its own browser storage (another account's `localStorage` not seen). A second server not tried |
| MD3-7 Links, downloads, PDF | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `f1da37da2` | Pass: a PDF uploaded to Commons › Files opened in the app window's preview in Chromium's PDF viewer; a 20 MB file downloaded through the app's save dialog (answered by the user) to `~/Downloads`, identical to the upload (SHA-256); a link to https://example.com opened in the system browser (seen by the user), the app window left where it was. The download's notification not seen |
| MD3-8 Capability boundaries | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `843b2563d` | Pass: `client_state` refused in an app window ("not allowed on window remote-3"); on the shell's origin a server script is refused and a server page loads no document. The window's members are those listed above |
| SEC-CLI-81 Per-account profiles | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `843b2563d` | Pass: each account's windows have their own Chromium profile (`cef/accounts/<id>`), and one account's `localStorage` is not seen by the other's |
| V5-2 Locking (in part: the screen lock) | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `843b2563d` | Pass in part: at each of two real screen locks the app logged "The screen locked or the computer is going to sleep: the vault sessions are locked" (`client::screen_lock`); no vault was open, and the idle time, ⌃⌘Q, sleep and the vault reopening were not checked |
| SEC-CLI-102 A subframe's request | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `843b2563d` | Pass: a writing GET from an image in a foreign (data:) frame of an app window is refused 403 ("another site"); the same GET from the main frame passes that check |
| Comms-Messaging2 §1 row 11: another person's request to verify, in the shell | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server, the other person in a browser | 0.1.0 at `4e481915a` | Pass after a fix (`6e4057137`): at first the request never reached the shell, whose crypto store was not open; now the shell listens from its start and a wake opens the store. The ask showed with no Chat open; Not now cancelled the request on the other side; Accept made it ready and My devices showed the emoji, QR and Scan. Chat's own dialog not checked |
| MD3-2 Second factor (no SSO) | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `8bcd7e8c8` | Pass: with an authenticator factor added and verified in Account settings, the shell's sign-in asked for its code after the password and signed in; Apps and devices lists the computer once. SSO not tried (no identity provider) |
| MD3-3 Revocation | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `24ba79a1c` | Pass: signed out from BOSS's Account settings (Apps and devices) in a browser; 23 s later the app logged "The device key … no longer signs in; signing it out here", the key file was gone and the shell showed the sign-in with the account "signed out". The personal store was kept |
| MD4-1 Personal and shared sign-in | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `24ba79a1c` | Pass: the sign-in asks for the mode; `accounts.json` has each account's `deviceMode` and each its store; signing the personal account in again as shared kept it personal with "This account already has data kept for a personal device on this computer…" |
| MD4-2 Offline restart | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `24ba79a1c` | Pass (the server stopped): the shell opened offline; Chat showed the rooms, an encrypted room's own and incoming messages decrypted, then "Newer messages load when the server can be reached"; the Inbox, a thread, the chat draft and the Compose draft were there. The chat badge showed an older count (4, then 2 once online) |
| MD4-3 Queued sends | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `24ba79a1c` | Pass in part: offline a chat message, a mark-read and a thread archive showed at once and stayed queued across a restart; online each was done once (one event, its `clientRef`). A chat message's file is refused offline ("Files go up when you are back online", Remaining-Work). The mail with a file queued, but this server has no SMTP for the account, so it is retried on the 500 and was not seen sent. A queued mark-read came back as a conflict the server already matched (Remaining-Work) |
| MD4-5 Discarded | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `24ba79a1c` | Pass: a queued chat message and a queued mail with a file were each discarded after a confirmation; nothing was sent, and the mail's file left the store's files |
| MD4-6 Sign-out by mode | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `8bcd7e8c8` | Pass: the shared account signed out offline with two items queued: the shell listed them and asked; then its entry, store, key and Chromium profile were gone, and its key, "kept to revoke later", was revoked once the server answered (gone from its Apps and devices). The personal account's sign-out listed its unsent items as kept, with Also delete off: its store, files and chat store key stayed, and signed in again its queued items were there. A shared account revoked from BOSS: within 10 s "its data on this device is deleted". A revoked personal one kept its store (MD3-3) |
| MD4-8 Encrypted room offline | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `8bcd7e8c8` | Pass: after an offline restart the room's messages decrypted; in an app window the room says "Encrypted messages open in Chat" and Open in Chat shows it in the shell's Chat; My devices lists this computer once, "MR Moqui desktop on macOS" |
| MD6-2 The offline shell | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Pass after a fix (`b509e0802`): a fresh install opened in airplane mode to the sign-in, nothing crashed; a sign-in tried says "The server could not be reached: check this device's connection and the server's address" (before: the transport's "error sending request for url"). The shell says nothing of the connection before a sign-in is tried |
| MD6-3 Sign-in by password with a second factor (no SSO) | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Pass after a fix (`4823517c7`): the sign-in form with a password and a single-use code; BOSS's Apps and devices lists "MR Moqui on sdk_gphone64_x86_64" once for the install (an earlier, uninstalled install's key stays listed: an uninstall revokes nothing); notifications and the microphone asked once, right after the first sign-in (before: only at the app's next resume). SSO not tried (no identity provider) |
| MD6-4 MD4-2 Offline restart, on the phone | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Pass (airplane mode with the server cut; swiped away and opened): the offline chip; the encrypted room's messages decrypted; a plain room's messages and its chat draft; the Inbox and a thread; the Compose draft in Drafts. A swipe ended in a native crash 3 times in 8 and was told as "The app was stopped" until the fixes `6dcc91858` and `b8cf0d74a` |
| MD6-4 MD4-3 Queued sends, on the phone | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Pass after a fix (`a327b0531`): offline a chat message, a room read, a mail with a 300 KB file (the Inbox's Outbox) and a thread archived (gone from the Inbox at once), still queued after a restart; online each made once, the mail in Sent with its file once and whole. The room's read was one message short before the fix. A chat file offline is refused ("Files go up when you are back online"), as on desktop |
| MD6-4 MD4-4 A reopened draft, on the phone | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Pass after a fix (`4923fda2a`): a draft saved online reopened offline from Drafts (before: "This needs a connection to the server", also after minutes online), changed and sent; online one message in Sent, none in Drafts |
| MD6-4 MD4-5 Discarded, on the phone | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Pass: a queued chat message (its row's Delete) and a mail with a 200 KB file (the Outbox's Discard, asked first) discarded offline; online nothing sent, the file gone from the store's files |
| MD6-4 MD4-8 Encrypted room offline, on the phone | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Pass in part: decrypted offline (MD4-2 above); a server page's encrypted room says "Encrypted messages open in Chat" and Open in Chat shows it decrypted in the shell; My devices lists this install's device once, "MR Moqui on sdk_gphone64_x86_64", badged "This browser" (Remaining-Work), beside the uninstalled install's |
| MD6-4 MD5-1 Lost answers, on the phone | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Pass in part (a relay dropping the answers of POSTs): a chat message, an edit and a reaction waited ("Sending…", "Edit: waiting to send") and were tried again; through, each made once. The mail's send and the thread's archive went as the page's own requests (online, so not the outbox: no Outbox row) and were made once, the mail's file once. A poll's vote not tried (no poll); the server's log does not name the `duplicate` answers |
| MD6-4 MD5-5 One bad item, on the phone | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Fails: the other room's message and its reaction were made without waiting; the message to the room the user was taken out of stayed "retry" with "Chat room … not found" (the server answers that refusal 500, which the outbox retries), not "Not sent" with Retry and Discard, and was posted when the user was added back (Remaining-Work) |
| MD6-4 MD5-6 A draft conflict, on the phone | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Pass: online nothing was sent; the Outbox said "Changed elsewhere: your version is kept as a copy"; Open the copy had the phone's version, the browser's draft as saved there; Retry sent the phone's version once |
| MD6-5 Process death mid-queue, background send | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Pass: offline a chat message, a reaction and a mail with a 1.2 MB file; online (the POSTs' answers held) killed by `run-as kill -9` while the reaction and the mail were sending; opened again each made once, the file once. A message queued offline, the app swiped away, the network back: "Outbox: a background send ran (round 0)" and the message sent once, the app not opened |
| MD6-6 Account switch, two servers | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Pass: a second account on a second server; each its own rooms and messages; a chat draft only in its account; a server page of the second account gone at the switch (one webview: the account menu is the shell's, so the page is left for it first) |
| MD6-7 A ring on a locked phone | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157, ntfy 1.25.2 (no Firebase) | 0.1.0 debug at `c1ec4e17d` | Pass in part, after a fix (`c1ec4e17d`): PIN lock, the app in the background; a call from Chromium rang full-screen over the lock screen by ntfy.sh in 2.7 to 3.1 s; Answer showed the app over the lock screen in the call, audio received (5.5 KB/s) and sent (DTX only: the emulator runs with no audio input); the hang-up back to the lock screen in about 5 s; a second call answered on the ring screen did not join before the fix. Decline with the app swiped away: the call ended for the caller, the app not opened. The caller's cancel: the ring gone in 3.2 s. In Doze (deep IDLE): the ring in 2.8 s. Not checked: an answer on another device of the user (needs a second device; DebugRingReceiver's unsealed `ringEnded`, like its ring, is dropped by an account with push keys) |
| MD6-9 An encrypted call on WebView 157 | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Pass: an end-to-end encrypted video call from Chromium (`e2ee-sframe`), answered in the app: the call keys active, audio and video each way, the call's lock shown, no "frames do not decrypt". The first Answer asked for the camera and answered nothing; Answer again joined (Remaining-Work) |
| MD6-10 A network change mid-call (approximated) | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Pass: in the encrypted call, Wi-Fi off (the emulator's mobile data) and on again: "The network changed during a call: the page restarts ICE" each time, the call went on with no second without audio; video ran lower for about 8 s after Wi-Fi went. A real handover is a phone's |
| MD6-11 Revocation | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Pass: offline a message queued; the phone revoked from Apps and devices in a browser; online nothing sent with the old key, the account signed out and the sign-in asked, the push registration gone (the next ring went only to the new registration); signed in again, the message sent once |
| MD6-12 An upgrade keeping the data | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug, versionCode 1000 to 1001 | Pass: a debug build with `gen/android/app/tauri.properties`' versionCode raised (git-ignored; Gradle's assembleUniversalDebug without the Rust tasks) installed over it by `adb install -r` offline: still signed in, the room's 16 messages there, the queued message sent once online, the push registrations kept; a ring came by ntfy after it |
| MD6-13 Startup and memory (indicative, emulator) | 2026-12-03 | Android emulator API 36 (moqui-36, x86_64, 2.4 GB of RAM), WebView 157 | 0.1.0 debug at `c1ec4e17d` | Cold start (after `am force-stop`) 809, 721, 628 ms `TotalTime`; warm (HOT) 27, 28, 35 ms. TOTAL PSS idle 3 minutes in front: the app 178.6 MB and its WebView renderer 124.0 MB; after the walk's chat and mail and an encrypted video call: the app 197.3 MB. A debug build; battery not measured |
| Comms on a phone: phone layout | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `0487e8f5d` | Pass after a fix (`0487e8f5d`): in a room the keyboard up shrank the WebView from 840 to 527 CSS px with the composer above it; a long press opened the message sheet with the WebView's haptic, and the page's own `navigator.vibrate` vibrated only once the app declared `VIBRATE` (before: it answered true and nothing vibrated, so a swipe to reply and Send later's buzz were silent); Back closed the sheet, then the details pane, then the room, and stayed in the app, and from Chat's room list went back in the shell's history (to the apps' home, then out of the app), never to a room by itself (an earlier run's room after a Back on the list was that run's own history: the walk had set Chat again after opening a room); Attach › Camera opened the emulator's camera and returned its JPEG only once the manifest named IMAGE_CAPTURE in `<queries>` (before: the photo picker opened instead, the log saying "AppsFilter: interaction: … org.moqui.mobile … -> … com.android.camera2 … BLOCKED" and "Media capture intent could not be launched. Falling back to default file picker"); Photos and videos returned a picked JPEG through Android's photo picker. The composer's placeholder is cut at the phone's width with the keyboard up (Remaining-Work) |
| Comms on a phone: notifications | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157, ntfy 1.25.2 on ntfy.sh (no Firebase) | 0.1.0 debug at `74ee3d602` | Pass in part, after a fix (`74ee3d602`): 20 messages each (4 s apart) by UnifiedPush and 20 by DebugRingReceiver with the app open, in the background, swiped away, in Doze (deep IDLE) and after a reboot: all shown, each within 1.1 s of its send (most at the first look, 0.3 s); read on the desktop removed the phone's in 0.31 to 0.35 s; an encrypted room's showed "A3 Sealed: Pat Peer", "New message: open the app to read it", no text; Mark read in the shade read the room on the server and removed the notification; Reply in the shade sent the reply as the user's (by hand: the walk's shade expansion collapsed the newest notification, fixed in the walk). 30 messages at once ended on the 28th, and after 3 minutes offline two rooms showed an earlier message: pushes came out of order and an older one replaced the newer (now kept, `ChatNotificationsTest`). Offline: one notification per room, each without a count (Remaining-Work). The fix's re-run by ntfy was stopped by ntfy.sh's 250 messages a day per address; its order checked by the debug injector |
| Comms on a phone: notifications (the order and the bursts, later fixes) | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `f0b563430` and later | The row above's fix (`74ee3d602`) read Android's lagging list and left the burst's loss, which was Android's own rate limit ("Package enqueue rate is 6.1 … Shedding"). The later code (`77771fd82`, `99731839b`, `7d03ab69f` and this round's) posts each room's newest message at once or, after a post, 400 ms later, at most four rooms a post, and orders a room's pushes by seq only (never a message's sent date): an earlier message never replaces the shown newer one, and none at or below where the room was read (a clear's `lastReadEventSeq`, Mark read's or a reply's message, else what showed) shows again. By the debug injector, 30 pushes of one room shuffled and 30 in order over two rooms ended on each room's newest with no "Shedding" (before: the 35th and 38th of the 59th and 60th, with it). A reply from the shade then posts the room's notification again or cancels it, which stops Android's reply spinner, and a failed reply's or Mark read's notice goes with a read of the room (`41e9e8fb5`, by ChatNotificationsTest); the walk's notify steps passed again on it, six debug rooms all showing. The bursts and the offline spell by ntfy were not run again (ntfy.sh's 250 messages a day per address) |
| Comms on a phone: calls with a browser | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `f0b563430` | Pass in part, after a fix (`f0b563430`), the app in front (no ring by push: ntfy.sh's daily limit; the lock screen's ring and Answer passed by ntfy in MD6-7): a voice call from Chromium rang in 2.3 s, connected 0.5 s after Answer; the browser's camera on and off kept one Telecom call with no new ring, the phone receiving video, then none; an encrypted video call (`e2ee-sframe`) decrypted both ways; Home in a video call went to picture-in-picture with the call's video and camera going on; a voice call with the screen off kept its audio both ways (phoneCall and microphone service types); a server page opened mid-call ended the Telecom call and its service; the renderer killed (DevTools `Page.crash`) mid-call ended the app's whole process before the fix, now the activity is made again, the shell loads and the call ends here (the browser kept the phone's leg until the server's timeout); a second call from a second Chromium rang in the page, Answer held the first (Telecom ACTIVE and ON_HOLD), Swap swapped them, and the held party's hang-up ended the held call; Wi-Fi off and on kept the audio both ways. Fixed after (`dedd04923`, `0e1183595`, `00ad1f0f7`): on the full-screen call a banner (the other side's video, the call on hold) pushed the stage into a second column off the screen (x 403 of a 411 px view) and showed white text on white ("Turn on my video" with no prompt, the held call with no name); now the prompt reads "Pat Peer turned on video" on a dark tint above the stage (the held call's banner has the same rule, not seen again on the device). In the light theme the banner's buttons kept the page's light-theme colors, "Turn on my video" at 1.53:1 on the tint; with the dark theme's colors on the full-screen call it is 6.17:1 in both themes, the text 13.66:1, and the hang-up bar stays on the screen with a banner up (its bottom at 832 of 840 CSS px) |
| Comms on a phone: messaging features (in part) | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 debug at `f0b563430` | Voice note: recorded by the composer's mic (the emulator's silent microphone), sent as a 183 KB WebM of 11.3 s, played on the phone and in a browser (the player has no duration: MediaRecorder's WebM carries none). Send later: a long press on Send opened Send later and vibrated (the page's 10 ms buzz); an encrypted room's held message went 44 s after its time with the app open; a plain room's never went in 5 minutes on the walk's server (`moqui test --serve`: whether its every-minute ServiceJob runs there is not known; Remaining-Work). Photos: a 1600 by 1200 JPEG with GPS from the photo picker went compressed (644 KB to 380 KB, no GPS) and with Original whole (644 KB, its GPS). Notification check: the calling account's row `off` (no server number). View-once, events, location, invite links, screen security, a new device, people across networks and contacts sync not checked (the walk's steps for them are written; view-once's and events' did not reach their screens) |
| Comms on a phone: notifications by a local ntfy server (A3 again) | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157, ntfy 1.25.2 with a local ntfy server 2.38.3 (no Firebase) | 0.1.0 debug at `864846e52` | Pass in part, with the server pushing to a local ntfy server (`push/web@allow-loopback`, `cd1ed201b`) in place of ntfy.sh: 12 messages each by UnifiedPush and by DebugRingReceiver with the app open, in the background, swiped away and in Doze (deep IDLE): all shown, the pushes' median 0.3 s and at most 0.85 s from send to notification; after a reboot 12 of 12 by ntfy, 11 within 3 s and the first at 4.7 s (the first try lost the pushes sent before the walk gave ntfy's `adb reverse` back, fixed in the walk); a burst of 30 sent in 0.7 s ended on the 30th 0.57 s after it; read on the desktop removed the phone's notification in 0.05 to 0.06 s, three times; an encrypted room's showed the room and sender only; Reply in the shade (the group's chevron opened first, fixed in the walk) sent the reply as the user's and Mark read read the room and took the notification off; after 3 minutes offline one notification per room with its newest message and no count (Remaining-Work) |
| Comms on a phone: a ring on a locked phone by a local ntfy server, and reminders (A3 again) | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157, ntfy 1.25.2 with a local ntfy server 2.38.3 | 0.1.0 debug at `864846e52` | Pass in part: a3.peer's voice call rang over the PIN-locked phone in 3.1 s (video 2.7 s) by the local ntfy server, connected 0.6 s after Answer, voice to video and back with no new ring, and an encrypted call answered the same way. A reminder set 70 s ahead with the app swiped away was not shown in 150 s: the walk's server ran no `send#DueReminders` (Remaining-Work, with Send later's); the reminder during do not disturb was not reached |
| Phone APK: the roles (A4) | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 phone APK debug at `bbceed5fc` | Pass after a fix (`e34eb5141`): the phone APK did not build at all before it (`createLaunchEmergencyDialerIntent` is a system API). The check's Default texting app: Cancel in the app's dialog took nothing; Make default showed the RCS warning, then Android's "Set MR Moqui Phone as your default SMS app?", the app picked: the role held, and Android 16 granted the SMS, phone-state and (revoked before) notification permissions with the role, so the app asked nothing after it. Default phone app: the app's dialog ("Emergency calls always go to the carrier through Android's own emergency dialer"), Android's dialog, the role held, no permission missing. The rows read held. Android 8 and 9's dialog not tried (an API 36 image) |
| Phone APK: SIM texts on the emulator's network (A4) | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 phone APK debug at `bbceed5fc` | Pass after three fixes (`b6c96fbdb`, `db345ace0`, `bbceed5fc`): a text by `adb emu sms send` written and notified within 1 s (channel Texts, Reply and Mark read) and listed in Chat's Phone section; a text from Chat's SIM thread sent and delivered; the notification's Reply sent the reply on the SIM, but the notification stayed with the reply in it until the fix (Android 15's direct-reply lifetime extension drops the app's cancel); Mark read read the thread and took the notification off; the Blocked number's and the Blocked prefix's texts written, not notified; a code's notification secret (nothing on a PIN lock screen, a plain text's shown), no Copy code (Remaining-Work); `smsto:` (SENDTO) and `sms:` (VIEW, through Android's Open with) opened Chat's compose with the body, but in an empty new thread (the link's number not in E.164) and the second compose kept the first's text until the fix; a call declined with "I'll call you right back." sent it by RESPOND_VIA_MESSAGE; a desktop send cut off by killing the app as it was marked sending was answered uncertain ("Your phone may not have sent it"), never sent; the role given to Messages read "Another app is the texting app now", and back. The SIM's own number came back empty (`getPhoneNumber`, the role only). MMS, a group, dual SIM, a failed MMS download not on the emulator |
| Phone APK: SIM sync (A4) | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157, ntfy 1.25.2 with a local ntfy server 2.38.3 | 0.1.0 phone APK debug at `bbceed5fc` | Pass in part: Texts on the server's dialog named the account; the 4 threads became synced rooms on the desktop with every message once (28 in the largest, as on the phone); a text written on the desktop went out on the SIM 1.1 s later by a `simSend` push through the local ntfy server (push/web@allow-loopback, `cd1ed201b`), the app in the background; with the app force-stopped the room read "Waiting for your phone · last seen …" after 2 minutes, and the text went when the app opened; the import run again added nothing. Read on the desktop did not clear the SIM thread's notification on the phone (as SIM.md says; Remaining-Work). Not tried: `phoneUnreachable` after the 72-hour wait, the 15-minute job without a push |
| Phone APK: carrier calls (A4) | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 phone APK debug at `bbceed5fc` | Pass after a fix (`bbceed5fc`: the call screen was made anew each second, so TalkBack lost its place and uiautomator never found it idle): `adb emu gsm call` on a PIN-locked phone showed the ring over the lock screen by itself (Decline, Reply with a text, Answer), Answer made it ACTIVE, the caller's hang-up ended it, a second ring declined; unlocked, the ring is a heads-up whose tap opens the screen; Mute (the system's mic mute), the keypad's 5 (Telecom's DTMF), Hold and Resume (ON_HOLD, ACTIVE), End; Add call opened the app's keypad, whose Call handed the number to the shell's Dialer, whose Call placed it on SIM 1: the first held, Swap swapped, Merge made Telecom's conference, but the call screen kept one party (Remaining-Work); a call out from the shell's Dialer (Call on SIM 1 · T-Mobile) and from the app's keypad with no account signed in, each ACTIVE. Speaker not checkable (the emulator has one output, the speaker); a call ringing in during a call never reached Telecom (the emulator's network); Bluetooth, wired, dual SIM, the call bar not tried. Emergency: by reading the code only, never dialed |
| Phone APK: screening and Recents (A4) | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157 | 0.1.0 phone APK debug at `bbceed5fc` | Pass: calls from the Blocked number and from a number under the Blocked prefix refused by the app's screening (Reject, logged as blocked), another number rang; Silence unknown callers turned on from the desktop: a number in no contact and never in the call log rang silently (Telecom's SKIP_RINGING "Silent ringing requested", missed reason css_silenced), a contact rang; a number blocked on the desktop was refused after the copy's refresh (at the app's start: the front's refresh waits 10 minutes); the Dialer's Recents listed the SIM's calls by time, grouped by number, and marked the missed calls seen. Provider and Moqui calls in Recents not tried (no provider number) |
| MD3-5 Newer server | 2026-12-10 | macOS 27.2, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `7df5c96ff` | Pass: with the server's `clientApi` raised (`qapps.xml`, put back after), the bar read "The server is newer than this app: update the app"; gone again on a reload |
| MD3-6 Two servers | 2026-12-10 | macOS 27.2, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `7df5c96ff` | Pass: a personal account on https://localhost:8443 and a shared one on a second server (http://127.0.0.1:8090, framework and ClientFixtures), each its own store under `client/data` and its `deviceMode`, its own apps; switching each way showed the other server's apps and reconnected in seconds |
| MD4-4 A reopened draft | 2026-12-10 | macOS 27.2, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `7df5c96ff` | Pass in part: a draft saved online and its Compose closed online reopened offline from Drafts (Edit), was changed and sent: queued in the Outbox ("Waiting to send"); online it went once and the server refused it, "Email account John Doe has no outgoing (SMTP) server" (`email-client@capture-sends` does not stand in for the account's SMTP), so one message in Sent and none in Drafts not seen. A draft whose Compose was left while offline (the server stopped with Compose open) did not open offline: "This needs a connection to the server"; fixed since (Compose keeps the draft after each save online) |
| MD3-4 Key renewal | 2026-12-10 | macOS 27.2, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `2296f7b52` | Pass: with `login-key@device-expire-hours` 1, signed in at 09:22; at a start after two thirds of it (10:03) "Renewed the device key", still signed in, the shell's socket open on the new key; Apps and devices listed the old key as a second row of this computer during the server's grace and this computer once by 10:17. The old key's refusal not tried here (the Linux run saw 401) |
| MD3-9 Camera and microphone | 2026-12-10 | macOS 27.2, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `7df5c96ff`, then `2296f7b52` | Fail (blocker), fixed (`2296f7b52`): a video call from a room froze the app (beach ball): the permission handler asked the webview for its URL on the UI thread, a getter that waits for the loop that thread runs. After the fix the call started with the FaceTime camera and the built-in microphone live (seen over DevTools); macOS asked nothing (its grants were already given to the dev app) |
| MD3-10 Calls in the main window | 2026-12-10 | macOS 27.2, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `2296f7b52` | Pass in part: with the app shown behind another application, a voice call from Bob in Chrome rang in the main window, the ringtone heard without a click; answered there, audio both ways (a live remote track playing on each side; the feedback of one Mac's speakers and microphone heard); with the app not in front its mini window showed with Mute and Leave and the time running. The built-in browser pane as the caller sends no audio (its microphone is blocked). Not tried: a native notification when hidden to the tray, an end-to-end encrypted video call, the call's screen in an app window, a `tel:` link, the network off, switching account in a call |

## The browser terminal: the apps and the edge node

The checks that close [Terminal-Fancy](archive/Terminal-Fancy.md) P7 and P8 on real machines. The emulator, a
development run of the Desktop app and the in-process edge node of `crates/moqui-host/tests/it/edge_web.rs` have run
these paths already; these checks run them on installed apps, a real touch screen and a deployed edge node. Record the
results in [Testing-Needed](Testing-Needed.md) (a line per check), and file what fails in Remaining-Work's Browser
terminal table.

Set up a **remote dev server**: `moqui_conf__instance__purpose=dev` and `moqui_conf__terminal__remote=true` (in its
`runtime/.env`), its HTTPS listener with a certificate the devices trust, a `host-profile` for `claude` or another agent
beside the defaults, and a user in `ADMIN_ADV` (john.doe in the demo data) who has `SSH_SHELL` and `TERMINAL_HOST`. For
check 4, the same server as the local node of the edge node and the all-in-one node of [Setup](#setup), with web access
in each mode.

1. **The Desktop app as a client** (MD3's client mode, the installed bundle) of the remote dev server.
   - Open the Terminal: the command line opens; New › Shell opens a shell. The first of these asks for the password
     (and code) in an app window (`confirm#TerminalUser`'s ticket), and an attach within the ticket's time does not ask
     again.
   - Type, resize the window, run `vim` and `htop`, Ctrl+C a `sleep 100`, float the shell, go to another app, come
     back.
   - Record: each step, the ticket asked once, and nothing dropped or garbled.
2. **The Desktop app with its node in process** (MD2, the installed bundle, with the tray's Developer tools on).
   - With Developer tools off, the Terminal offers only the apps and there is no Dev AIDE. Turn it on: the app
     restarts, and the App List has Dev AIDE, which opens.
   - Open a shell: it is local, so nothing more is asked. Its program runs through the app's own executable
     (`term-exec`). Quit the app with `top` running in the shell, and open it again within a minute.
   - Record: the shell runs and resizes; after the restart the session is still listed, running (the holder,
     `moqui term-hold`, kept it), and reattaches with its output.
3. **A phone** (MD6, a real Android phone, the release build), against the remote dev server.
   - Sign in, then open the Terminal: a command line, then a shell, each after the password confirmation.
   - The key bar: Esc leaves `vi`'s insert mode, Tab completes a path, Ctrl+C stops `sleep 100`, and Ctrl and Alt with
     a letter from the keyboard.
   - The keyboard opening: the terminal shrinks to the visual viewport, and the prompt line stays in view.
   - Pinch: the session's font size follows the fingers (8 to 32), and the terminal fits again.
   - A long press selects the line under it and copies it.
   - Record: each step with the phone's model, Android and WebView versions.
4. **Through a deployed edge node**, from a browser on another network, in terminate mode and then passthrough mode.
   - Open a shell on the local node through the edge node: a remote client, so a recent sign-in is asked.
   - Run `while true; do date; sleep 1; done`. Cut the link: stop the local node's network for 20 seconds, or restart
     the edge node.
   - Record: the page shows the pause, then goes on from where it was with no line repeated or lost (resumed by its
     byte count, not replayed), and the session's audit row says through the edge node.

## V5: the vault in the apps

The checks that close [Vault-Instances](archive/Vault-Instances.md) V5 on installed apps ([Vaults](../docs/security/Vaults.md#the-desktop-and-mobile-apps)).
The plan is archived, so record the results under this section (a line per check: date, OS and version, app version,
pass or what failed), and file what fails as a fix.

Set up the remote server of [Setup](#setup) with BOSS and a user who has a personal vault key, a shared-key vault with an
item, and a second factor (the vault key is fetched only after a strong sign-in). The desktop app in its client mode
(the installed bundle, its keys in the OS key store: not a development run, which keeps them in a file), and the
Android phone of MD6 (Android 11 or later) with a screen lock and a fingerprint enrolled.

1. **The native vault, not the server's module.** In the desktop app, open Commons › Vault in an app window and open
   the vault key with the passphrase; open an item. With the DevTools protocol off (a bundle), read the app's log, and
   on the server the access log.
   - Record: the item opens; the server's log has no request for `/js/vault/VaultWorker.js` or `moqui_vault.wasm`
     from the app (the app refuses them, 403, if a page asks); the page works the same as in a browser.
2. **Locking.** With the vault open: wait the idle time (the setting, 15 minutes); then open it again and close the app
   window; then open it again and lock the screen (macOS: ⌃⌘Q); then open it again and sleep the computer for two
   minutes; then open it again and go to another screen of the app (Commons › Calendar) and back by the app's menu. On
   the phone: open it, then press the power button and unlock again.
   - Record: each time the page shows the vault locked on its next call, and an item no longer opens without the
     passphrase (or device memory). On Linux the screen lock is logind's and the screen saver's (record the desktop,
     GNOME or KDE, and Wayland or X11); on Windows the session's lock and the sleep (not yet run; built on a Windows machine,
     not cross-compiled here).
3. **Only the vault screens.** With the vault open in one app window, open another screen of the same account in a
   second window, and in its DevTools console (a development run with `MOQUI_DESKTOP_DEVTOOLS_PORT`) call
   `moquiDesktop.vault.call("status", {})`; also in the vault window after navigating to another screen.
   - Record: both are refused ("Only the vault's own screens may use the vault"), and the vault window's session is
     locked after it left.
4. **Device memory on the desktop.** Open the vault key, choose to remember it for 15 minutes. Quit the app and start it
   again; open Commons › Vault and click its open-from-this-device button. In Vault key settings (or
   `/rest/s1/vault/deviceMemories` in a browser signed in as the user) look for the device. Wait the 15 minutes, then
   open Commons › Vault again.
   - Record: after the restart the key opens with the click and no passphrase (and not without a click); the device is
     listed with its name and end time; after the time the passphrase is asked again and `vault/<account>.memory.json`
     (under the app's config directory's `client/`) and the Keychain entry `<account>.vault-memory` are gone.
5. **Device memory on the phone.** Open the vault key, choose to remember it for an hour: the phone asks for the
   fingerprint (or the PIN). Leave the app, come back, open Commons › Vault and open from the device.
   - Record: the phone asks for the fingerprint or PIN each time (not the passphrase) and the key opens; cancelling
     the prompt leaves it locked; enrolling a new fingerprint in Settings, then opening, asks the prompt as before,
     which the new finger answers: the key takes the PIN as well, so a new fingerprint does not invalidate it (only a
     biometric-only key is invalidated on enrollment).
6. **Revoked while the app is not running.** With device memory set on the desktop (or phone), quit the app; in a
   browser, revoke the device in the user's Apps and devices. Start the app and open Commons › Vault. Do it again, this
   time taking the device off the list of devices that remember the key (Vault key settings), with the device still
   signed in.
   - Record: the key does not open from memory in either case; the first signs the account out of the app; the second
     asks for the passphrase and the memory files are gone. With the key open from memory, take the device off the
     list: within five minutes the app's vault locks.
7. **Sign-out and Lock.** With device memory set, use the page's Lock (with forget), and separately sign out.
   - Record: both forget the memory (the device is off the server's list), and after signing in again the
     passphrase is asked.
8. **Rollback memory.** With the vault opened in the app (its key version and member list seen), have an
   administrator restore the vault's rows from a backup taken before the last member change (or on a test server, put
   back the older `VaultKeyVersion` rows), then open the vault in the app, also after an app restart.
   - Record: the app refuses the older chain ("an older key version than one already seen"), where a fresh browser
     would not know.

### V5 results

| Check | Date | Platform | App version | Result |
|---|---|---|---|---|
| V5-1 The native vault | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `79062f257` | Pass after a fix: John's vault key made (with a second factor), a shared-key vault and an item; reloaded, the key opened with its passphrase and the item showed. The page loaded `VaultClient.js` and never `VaultWorker.js` or `moqui_vault.wasm` (the app's own requests, read over CDP; the server keeps no access log). A dev run, so the keys were in a file, not the Keychain |
| V5-3 Only the vault screens | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `79062f257` | Pass after a fix (`79062f257`): at first the vault refused its own page, as the Vault page's own loads (the app's root, the header's components, its `.qvue`) ended its right; now the Vault page calls it and the same window on Commons › Calendar is refused ("Only the vault's own screens may use the vault") |
| V5-2 Locking (leaving and closing) | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`) against a local server | 0.1.0 at `27a780c04` | Pass after a fix (`27a780c04`): with the vault open, going to Commons › Calendar by the app's navigation and back showed it locked; at first the passphrase was then refused ("Only the vault's own screens may use the vault") until the window was loaded anew, now the page reloads itself and the passphrase opens it. Closing the app window locked it too. The idle time, ⌃⌘Q and sleep are the user's (the screen lock: the Results table above) |
| V5-7 Sign-out and Lock | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`, `MOQUI_DESKTOP_KEY_STORE=os`) against a local server | 0.1.0 at `1a27bfcf5` | Pass but for the Keychain entry: the page's Lock and the app's sign-out each forgot the memory: its file went, the server's list was empty, and signed in again the vault asked for the passphrase with no Open from this device. The Keychain entry `<account>.vault-memory` stayed: "Invalid attempt to change the owner of this item", since each dev build is another owner to the Keychain (a dev run's known limit: the entry a build made itself was removed, V5-4's end); the installed, signed bundle should be checked for it. The idle lock does not forget, as designed |
| V5-4 Device memory on the desktop | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`, `MOQUI_DESKTOP_KEY_STORE=os`) against a local server | 0.1.0 at `1a27bfcf5` | Pass: the device keys moved into the Keychain at the first such run with no prompt; Remember for 15 minutes asked in the app's own dialog (answered by the user) and the server listed "MR Moqui desktop on macOS" until its end, the Keychain held `<account>.vault-memory` and the app `vault/<account>.memory.json`; after a restart the vault stayed locked until Open from this device, which asked in the dialog again and opened the key with no passphrase. At its end (a second run, `f1da37da2`) the app logged "reached its time and is forgotten" within 25 s: the file, the Keychain entry and the server's record were gone, and the vault asked for the passphrase with no Open from this device |
| V5-6 Revoked or taken off | 2026-12-03 | macOS 27.2.1, dev run (client mode, `./moq desktop`, `MOQUI_DESKTOP_KEY_STORE=os`) against a local server | 0.1.0 at `1a27bfcf5` | Pass: taken off the list while the key was open from memory, the app locked it within two minutes ("ended on the server: its sessions lock"); taken off while the app was stopped, Open from this device answered "the server no longer has this device's memory", opened nothing and the file went; the device revoked while the app was stopped, the app signed the account out at its start and the memory went |
| V5-5 Device memory on the phone | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157; PIN and fingerprint by the emulator (`scripts/android-vault.sh`) | 0.1.0 at `a065d3ec9` (debug) | Pass after two fixes (`1f0ab905b`, `a065d3ec9`): at first every Remember failed before any prompt ("The key was not remembered: Java exception was thrown"; the app did not declare `USE_BIOMETRIC`). Now Remember for an hour asks in the app's dialog ("The vault page of "vault.droid" on localhost asked for this", 1 hour), then the BiometricPrompt, answered by the finger; the server lists the device and the app keeps its memory file. Home and back locks it, and the page shows it locked at its next call (at first it still showed the key open: `a065d3ec9`). Open from this device: dialog, Open, prompt, finger, and the key, the shared-key vault and its item open with no passphrase; again with Use PIN and the PIN. Not now is refused on the page; asked again 6 s later, refused with no dialog ("declined a moment ago"); after 30 s the dialog again, left unanswered 59 s: a no and the dialog gone; the prompt cancelled (Back: with the PIN allowed it has no Cancel button) leaves it locked, the page saying "The key was not opened from this device: the device's lock or a biometric was not confirmed" (at first "Unlock this device to open your key from it": `b73a67e64`). Remember's enabled state at the first screen read was already enabled (a read takes about a second); `VaultConfirmTest` checks it is not at first |
| V5-5 A new fingerprint | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157; PIN and fingerprint by the emulator (`scripts/android-vault.sh`) | 0.1.0 at `a065d3ec9` (debug) | Pass, as decided: after a second fingerprint was enrolled in Settings, Open from this device showed the BiometricPrompt, the new finger answered it and the key opened. The key takes the lock screen as well as a strong biometric (`KeyVault.kt`), so it is not invalidated on enrollment (only a biometric-only key is), and the owner keeps it so: whoever can enroll a finger knows the PIN, which opens it anyway. The check's text and Vaults.md say so now (it said the passphrase would be asked) |
| V5-2 Locking (the power button) | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157; PIN and fingerprint by the emulator (`scripts/android-vault.sh`) | 0.1.0 at `a065d3ec9` (debug) | Pass after a fix (`a065d3ec9`): with the vault open, the power button, then wake and the PIN: the page's next call was refused ("the personal key is locked") and the page shows the vault locked, with Open from this device; at first the page still showed it open |
| V5-7 Sign-out and Lock | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157; PIN and fingerprint by the emulator (`scripts/android-vault.sh`) | 0.1.0 at `a065d3ec9` (debug) | Pass: with device memory set, the page's Lock (with forget) emptied the server's list and removed the memory file; again with memory set, sign-out removed the file, and signed in again (a new code) the server's list was empty and the key locked: the passphrase is asked |
| V5-6 Revoked or taken off | 2026-12-03 | Android emulator API 36 (moqui-36), WebView 157; PIN and fingerprint by the emulator (`scripts/android-vault.sh`) | 0.1.0 at `a065d3ec9` (debug) | Pass: taken off the list in a browser (REST as the user) while the key was open from memory, the app's vault locked within 62 s; taken off with the app stopped, Open from this device (after the dialog) asked no prompt, opened nothing ("This device no longer remembers your key") and the file went; the device revoked with the app stopped, the app signed the account out at its start and the memory file went |
| V5-1, V5-2 Shared-key vault and locking | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, Wayland, installed .deb (client) | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: the note refused ("the vault was locked by the app") after a session lock, and again after 131 s of deep suspend |
| V5-1, V5-2 Shared-key vault and locking | 2026-12-06 | Ubuntu 26.04.1 amd64, Plasma 6.6.7, X11, installed AppImage (client) | 0.1.0 at `0ce83eb5c` with the run's fixes | Pass: refused after a session lock, and after 184 s of suspend-to-idle (deep sleep left Xorg waiting on the virtual GPU) |
