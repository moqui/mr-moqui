# Privacy in the MR Moqui apps

What the MR Moqui desktop and mobile apps keep, and what they send where. The apps are clients of an MR Moqui server
that you, or your organization, choose and sign in to: what that server keeps and does is its operator's, under their
own policy. The apps send nothing about you to the project that makes them; the one request they make of the project's
side is the release check below, which carries nothing of you. The Android app has no crash or use reporting unless who
built it gave it a key for that ([Reports of crashes and use](#reports-of-crashes-and-use)).

## Both apps

- **Your server.** Everything you do in the apps goes to the server of the account you use, over TLS (HTTPS), and
  nowhere else of the apps' own choosing: the pages you open, the messages, mail, files and calls you make, and the
  name of this device in your device list.
- **On this device.** Each account's list entry, and its device key (the credential that signs the app in, in place of
  your password), sealed by the system's key store. A store of each account's mail, chat, drafts and outbox, for use
  with no network, in the app's own files. Signing out of a shared account removes its store; a personal account keeps
  its store until you remove the account, or sign out and choose to delete it.
- **Offline maps.** A map region you download (an offline map package, built on your server from what your account
  could see then: the basemap tiles, your places, the overlays you could read, and the region's postal codes, Overture
  places and addresses) is kept in the app's own files, readable only by the app, until you delete it in the app; a
  newer build of it replaces it. It stays on the device after the server revokes your access to what is in it. Your
  server records which device downloaded which build of it, and your device list shows it under that device. Browsing
  and searching it sends nothing; a place you save while offline waits on the device and goes to your server when it can
  be reached. A shared account's packages go when it signs out; a personal account's stay until you delete them or
  remove the account.
- **The device's name.** The app names this device in your device list and as your chat encryption device, which the
  people who share a room or a call with you see: on the phone its model, on the desktop "MR Moqui desktop on" its
  operating system. You can rename it.
- **Calls.** A call's audio and video go to your server and the other people in the call, only while it lasts.
  When a host lets Assist look at shared screens, and someone in the call asks it about yours, your app takes one
  picture of what you share then and sends it to your server, which gives it to the AI model your organization uses.
  The app tells you each time, and you can turn it off for what you share, which holds for the rest of the call. The
  picture, and the note of whose screen it was, who asked and when, are kept with the conversation of the person who
  asked: for 365 days after its last message, unless your organization sets another time.
  The members of a chat room see that a call goes on in it and who is in it, before they join it.
- **Voice notes and dictation.** A voice note you record goes to your server with its message. What you dictate is
  turned into text on this device where you downloaded a model for it; otherwise its sound is sent to your server for
  that, or, only where your server's operator turned the browser's own dictation on (it is off by default), to the
  browser's maker.
- **A mesh radio of your own**, if you add one: when your server cannot be reached over the network, the text of a chat
  message you send goes by the radio to your server's radio, or to the other person's radio in a chat of two. The radios
  encrypt those messages between them, and other radios may pass them on. A radio's identity (its public key) is in
  what it broadcasts, and your server keeps whose radio it is once you link it. With "Send my position as this radio's
  advert" on (off until you turn it on), the radio broadcasts a position that every radio in reach can read, pass on and
  keep: on the phone your live location while you share it, on the desktop the position you entered.
- **Location.** But for that advert, only when you share a place in a chat (the place you choose, sent to your server
  as a message), and while a live share you started is on (in Maps, in a chat room, or on a record such as a work
  order's Share my location with the customer): its position, at most every few seconds (every minute for an
  approximate one, rounded on the server to about 1 km), sent to your server for that share, which shows it only to
  the people you chose for it (people, a group's members as they were when you chose the group, a chat room's members,
  XMPP contacts, a guest link) until its end, and only what it received after each of them was added. A browser, or
  the desktop app, sends it while the page that sends it is open; closing the page stops sending, and the share shows
  its last position, with its age, until its end or until you stop it. The mobile app sends it from the phone while
  the share lasts, also with the app in the background, after you say Send in its own dialog (whom with, until when),
  and then only with its notification showing ("Sharing your location with ... until ...", with Stop; dismissed, it
  comes back, and with the app's notifications turned off the share stops). It stops at the share's end, when you stop
  it (the notification, Maps, another device taking it over: the notification's Stop also tells your server, again
  until it hears or the share's end has passed), and when you sign out (the app tells your server while it still can;
  with no network your server stops the share when it hears of the sign-out, and otherwise at its end). Taking the
  location permission away ends the app's process: nothing more is sent, and the app stops the share on your server the
  next time Android runs it, at once or within about 15 minutes, longer while the phone sleeps or has no network; until
  then its audience sees how old the last position is. For an approximate share the app asks only for
  approximate location; if you allowed precise location, the Android service rounds an approximate fix to about 1 km
  and a minute before queuing it. Your phone keeps only the latest unsent point unless you choose a trail. With a
  trail it can queue up to 100,000 points for up to seven days. The queue is encrypted on disk. Stop, sign-out and
  expiry clear it. Reports may include the phone's battery percentage. A share is sent from one device at a time, and
  your server knows which (the device's key, as in your device list). The whole of it, for your server's operator, is
  [Maps, Live location](tools/Maps.md#live-location).
- **Live location on the server.** While your share lasts (including a renewable share you chose to keep on until stopped), your server
  keeps only its latest position, read by no one once the share ends and deleted then (when you stop it) or up to an
  hour later (when its time runs out), and a trail only when you choose one for that share, for at most 30 days after it
  ends (`location@trail-max-days`) or until you delete it. No one else on the server reads your shares: not an
  administrator, a household's organizer or a group's owner. The server's operator is not kept out, though: an
  administrator who signs in as you, a holder of the Tools SQL runner, a holder of the permission to run server scripts
  (`GROOVY_SHELL_WEB`), any server script (which can read the location tables), the database's own tools and its backups
  can see what the server holds, and its audit history keeps who you shared with and until when, never where you were.
- **Places where people see each other.** Where an app of your server has a place that you and others can be in at once, and
  you are shown there, your browser or app sends where in it you stand, while that page is open, and the others there see it with
  your name and what the app shows of you. It is a spot in the app's place, not where you are in the world. While you are not shown
  you see nobody else there either, unless the app says otherwise. Your server passes it on and keeps none of it.
  Where such a place lets people talk, your voice goes to your server and from there to the others in the same part of it, only while
  you have the microphone on. **Anybody there can hear you, however far away they stand**: distance only turns a voice down
  on the listener's side. Your server records nothing and keeps nothing of who talked or when, but it cannot keep a listener from
  recording. A relay (TURN) server elsewhere, where your server's operator chose one, may note your network address and the times.
- **Photos and videos.** Only those you take or pick to send, sent to your server; a photo or video taken in the app
  is kept in the app's cache, not in your gallery, and cleared at its next start.
- **The release check.** Once a day while the app runs, and at a start after a day away, the app asks the project's
  code repository for its release tags, to tell you when a release newer than this app is out:
  - **The request:** an HTTPS `POST` to `https://github.com/moqui/mr-moqui.git/git-upload-pack` (a build of another's
    names its own repository there, which Updates shows), the request git itself makes to list tags (protocol v2
    `ls-refs` for `refs/tags/v`), with the user agent `moqui-release-check`. It carries no cookie, no account, no
    server name, no device name, no version of the app and no id of this installation; the repository's host (GitHub)
    sees this device's network address, as any web server sees a visitor's.
  - **The answer:** the tags' names, compared here with this app's version. A newer release is said once in a
    notification (on the desktop, the tray's "MR Moqui <version> is available…" opens its page; on the phone, the account
    menu's Updates does). Nothing is downloaded or installed.
  - **Kept:** when it last asked, the latest release it found and the one it told you of, in the app's config folder.
    The app's log has a line for each check that fails.
  - **Turning it off:** the switch in the account menu's Updates (on the desktop also the tray's "Check for updates
    daily"). "Check now" there, or the tray's "Check for updates…", asks once whatever the switch says.
- **Logs.** The apps log what they do on this device (the phone's system log, the desktop's log files); a failed
  request's line names its server, not the address.

## The mobile app (Android)

- **Permissions**, each with a reason: the microphone and notifications at the first start after you sign in (to ring
  and answer a call on a locked phone), the camera when you first take a photo or a video, your contacts when you
  first search them in the dialer (read on the phone to find and name people, and not sent), and your location when
  you first share a place or before your first live location share (with the reason: it is sent to the people you
  choose until the time you choose, with a notification while it is). Adding a Bluetooth mesh radio asks for nearby
  devices, to find and connect to the radio and never for where you are; before Android 12 the system asks for precise
  location for that search instead. From Android 17 the app asks to use your local network the first time it needs it
  (nearby devices, in Android's words): when you sign in to a server that is on it, add a Wi-Fi mesh radio, or your
  server's internet name cannot be reached and the app looks for the server there. It connects to nothing else on your
  network. On Android 12 to 14 the notification check may ask for the phone numbers
  permission, only to see whether the app's calling account is on: it reads no number. After you start sharing,
  Android may ask you to allow location all the time and to exempt the app from battery optimization. Background
  location lets a confirmed share resume after a restart with its notification. Without it, open the app to resume
  after a phone restart. Calls use Android's own calling support; the app may ask to run unrestricted in the
  background so an incoming call rings.
- **The contacts sync**, off until you turn it on, on a server with contact books: it asks to read and write your
  contacts, puts the contacts of your server's books on the phone under your MR Moqui account, and sends what you, or
  an app you let write contacts, add, change or delete under that account back to your server. Your other contacts stay
  on the phone. Turning it off, or signing out, takes that account's contacts off the phone.
- **Push.** A build with Firebase (a custom build: the project's own have none) gets a token from Google's Firebase
  Cloud Messaging once an account is signed in, and sends it to your server; with a UnifiedPush distributor app (such as
  ntfy), that app gets an endpoint for each account under a random name. Either way the messages are sealed to the
  account's own keys on this phone, so neither Google nor the distributor can read them.
- **The picture of a sender from outside** (a message from another system, such as an XMPP or fediverse contact) is
  fetched for its notification from the address the message names, so that host sees the phone's network address; it gets
  no cookie and nothing about you. It is kept for a day, and goes when you sign the account out.
- **Android's WebView** shows the server's pages. It sends Google no usage metrics of this app. Its Safe Browsing
  check, which Android keeps on, compares the addresses the pages load against a list on the phone that Google updates.
- **No backup.** The app's data is not in Android's cloud backup. A phone with no screen lock lets whoever holds it
  open your accounts in the app, which tells you so, and a shared-device sign-in needs one. The passphrases of your
  chats' offline store open only while the phone is unlocked.

### Reports of crashes and use

An Android app built with a key for it can report its crashes, the times it stopped answering and its slow frames, and at the
highest level the repeated or unanswered taps on its own (native) buttons, each named by the button's identifier in the app. A
build with no such key reports nothing. Your server's operator sets the level (off, crashes, errors, or use too), and you can
lower yours or turn it off under Reports of errors and use in the account menu where they let you; the app takes a change up when it next comes to the front.
If you turned it off, it then also asks for the reports of the last 7 days to be deleted. A report has the
app's version, Android's major version, the time, the technical trace of the fault and a random number that only serves to
delete it. It has no name or account, nothing you
typed, no text of a screen and not the phone's model. It goes to your server, or to a receiver whoever built the app chose,
which keep it for a time their operator sets. The app keeps no copy of what was not sent once reporting is off.

The pages your server shows in the app are your server's own: whether they report their errors and how they are used to it is your
server's setting, as in any browser. The same choice holds for them, and off deletes there what they
sent before under your account. Groups of like errors and totals, which do not say who, stay.

## The desktop app

- **The node.** Run as a node, the app is itself an MR Moqui server, for your own use: all its data is in the app's
  data folder on this computer. Each night it backs the whole database up, encrypted with a backup key kept in the
  system's key store, to a folder (by default `MR-Moqui Backups` in your Documents, which your own backup or a cloud
  service may copy); it tells you so the first time, and the tray's Backups menu chooses the folder, turns the nightly
  backup off, and saves the backup key to a file, which restoring on another computer needs. Backups taken before the
  key are not encrypted.
- **As a client** of a server, it keeps what both apps keep (above), its device keys in the system's key store (the
  macOS Keychain, the Windows Credential Manager, the Secret Service on Linux) or, where there is none, in a file only
  you can read.
- **Chromium**, which shows the pages, reaches Google for two things: its component updater, which keeps the
  certificate revocation and Certificate Transparency lists current, and a spelling dictionary the first time a
  language is checked. Its Safe Browsing is off, so neither websites in the app's tabs nor their downloads are checked against
  its lists.
- **Updates**, where a build has an update feed (the project's builds have none): when the release check finds a
  newer release, the app asks that feed for its update, and installs only one signed by the key of whoever made the build, after you
  choose "Install update …". An app installed from a Flatpak, a `.deb` or an `.rpm` asks no feed: its item opens the release page.

## Removing your data

Signing out revokes the device key on your server, or as soon as the server can be reached. Removing an account from
the app, or signing out with "Also delete the mail, chat and drafts kept for it", deletes its store, its offline map
packages and its keys on this device. Uninstalling the app removes the rest of its data on this device,
but not the desktop node's backups in a folder of yours. What your server keeps, ask its operator.
