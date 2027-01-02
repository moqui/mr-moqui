# The desktop client

The desktop app's `client` mode: a bundled shell that is a client of a remote MR Moqui server, with no node on this
computer (configuration 3 of [Mobile-Desktop](../../plans/archive/Mobile-Desktop.md), MD3 and MD4). Each account is a server and a
user with a device key the host keeps. The shell opens with no network, keeps each account's data in a store on this
computer, answers from it offline, and sends what was queued once the server can be reached.

- **Host:** `crates/moqui-desktop/src/client/` (the Tauri host: the schemes' hooks, the windows, the OS key store
  and the conf's reading) and `shell/` ([moqui-desktop](../../crates/moqui-desktop/README.md), which has how to run
  and test it), on [moqui-client-tauri](../../crates/moqui-client-tauri/README.md) (the shell's commands, the outbox
  and drafts commands and the schemes' answer, shared with the mobile app) and
  [moqui-client](../../crates/moqui-client/README.md) (accounts, keys, sign-in, the proxy, sockets, the store, the
  conf, and the client's core: its state behind a host trait, the offline answers, the pushes, the outbox and its
  sender, the mirror, the renewal and the device modes), which has no Tauri or framework and builds for Android. The
  same client on Android is [Mobile-Client](Mobile-Client.md).
- **Pages:** the webroot's own scripts and BasicComms' `.qvue` screens; what a page sees of the host
  (`window.moquiDesktop`, `moqui.drafts`, `moqui.connection`) is in
  [Qvt-Client, In the desktop app](Qvt-Client.md#in-the-desktop-app).
- **Server:** nothing of its own but `/qapps/clientConfig` (with `server.clientApi`, 4 since MD5), the device keys
  (`createLoginKey` with `deviceName`, `renewClientDevice`, `/qapps/clientDevices`), the mobile app's FCM registration
  (`/qapps/registerClientPush`, [Qvt-Client, Native apps](Qvt-Client.md#install-and-web-push)), the SSO app
  hand-back, Compose's `clientRef` ([Comms](../tools/Comms.md)) and the sync contracts of MD5 ([below](#the-servers-sync-contracts)).

## Windows and schemes

Two origins, each an app scheme of the host:

- **The shell**, `moqui-shell` (`http://moqui-shell.localhost`), in the main window. It serves the shell's files
  (`shell/`, and the webroot's `js/`, `libs/` and `css/` named in `shell/libs.txt`; a bundle's staged copy in
  `shell-assets/`), and nothing else under its own paths (a 404, never forwarded). Its CSP has no `unsafe-eval`: only
  `wasm-unsafe-eval`, for the crypto device's module, and one worker, an encrypted call's staged SFrame transform,
  answered with its own policy (`moqui_client::assets`). It forwards the server's data to the current account's server:
  its JSON, images, media and downloads, never its pages, frames or scripts. Its query parameters are read only on a
  load the host started.
- **App windows**, `moqui-app` (`http://moqui-app.localhost`, webviews `remote-<n>`), show the server's own `/qapps`;
  the scheme forwards everything. Each is a tab, in the main window or another ([Windows and tabs](#windows-and-tabs));
  "app window" below is such a page.

Each request carries the key in the `login_key` header; the pages hold no credential and send no cookie. The host's own
502, when the server is not reached, is marked `X-Moqui-Offline: unreachable`; an answer from the store is marked
`X-Moqui-Offline: 1`. How the schemes work around Chromium's handling of their HTML is in
[Mobile-Desktop](../../plans/archive/Mobile-Desktop.md#one-transport-seam).

**Commands.** The main window's Home has the shell's commands, the page bridge's, the sockets, the outbox and the drafts; an
app window has the sockets, the outbox and the drafts of its own account, its vault, the picker of a call's screen
share, `open_in_shell`, and `client_require_sign_in` for its own account's sign-in. Tauri counts the app's
scheme pages as local, so the capabilities name the windows' own webviews (by webview label, so a child webview of a
window, a website's tab, has none of its commands). In the node modes Home is `main` and another tab `page-<n>`, which has
only what is its page's own (`src/pages.rs`): the sockets, printing, screen protection, a picture of itself, a screen
share and `open_in_shell`. Each page's navigation stays on its origin: the web opens in the system browser, a server page
from the shell in an app window.

**Sockets.** A page's `/notws`, `/callws` or the terminal's `/termws` (`moquiDesktop.socket`, which `moqui.openSocket`
uses) is held by the host with the key, and its frames are handed to the page. The terminal's are binary (in base64
between the page and the host), every one the page sends is kept, and it is not connected again by the host: the page
attaches again itself with how far it got, and the close's reason reaches it. A command line or a shell on a remote
server asks for the password in the app first ([Terminal](Terminal.md#the-desktop-and-mobile-apps-and-phones)).

**Downloads.** An attachment or a large file is saved by the host, streamed, as for the node in process; a small one is
Chromium's. Large is over 16 MiB, and over 64 MiB for what the window shows itself (a PDF in Files' preview, a picture, a film). An event stream is answered 503.

<a id="media-in-parts"></a>**Media in parts** (`moqui_client::ranges`, for the desktop's schemes, the node in process among them, and
the phone's). The runtimes take an answer whole, so no page is given more of a file at a time than the app may hold:

- `<video>` and `<audio>` ask from a place to the end (`Range: bytes=N-`). The server is asked for at most 4 MiB from
  there, with the page's `If-Range` and the account's key, and the page is given 206 with the `Content-Range` of what it has; it asks
  again from there. Over a slow connection a part ends after a second, with at least 256 KiB, so playing begins
  soon. A connection that breaks on the way gives what came. A range that the server refuses stays its 416.
- A range with an end (`bytes=N-M`, as a map asks for its tiles), or of the last bytes, comes whole, however slowly, or as an
  error when the connection breaks; at most 4 MiB of it.
- Any other answer is given whole up to 64 MiB, and over that refused in plain words (502). That is also a file that
  changed under an `If-Range`, and one of a server that gives no parts. A script that asks for a range reads the
  `Content-Range`, as it may be given less than it asked for.
- An attachment over 64 MiB is saved by the host whoever asked for it, on the phone where the page or its own fetch did ([Mobile-Client](Mobile-Client.md)).

## Accounts, keys and sign-in

- **Accounts:** `client/accounts.json` in the app's config directory. Switching closes the other account's windows and
  sockets. The pages' browser storage of a server's data is under the account (`moquiDesktop.storageScope`, MoquiLib
  `scopedKey`).
- **Sign-in:** the shell's Sign in (`shell/screens/SignIn.qvue`) has the host post the password once to the server's
  REST login with `createLoginKey` and a `deviceName`, with the second factor's code when it asks.
- **Single sign-on:** the sign-in's "Single sign-on" lists the server's identity providers; one opens the system browser
  at the server's `/sso/appLogin`, where the user signs in and lets the app in. The server hands the browser back to the
  app's own scheme, `org.moqui.desktop:/sso`, with a code the app takes with its PKCE verifier for a device key. The
  scheme is registered with the OS as the app's (beside `mailto:` and the others; on Linux by an AppImage or development
  run when it starts a sign-in; on macOS by the app's bundle, checked on the installed app only) and is not claimed by
  "Make default". A hand-back the app is not waiting for is passed over.
- <a id="a-page-that-asks-for-a-sign-in"></a>**A page that asks for a sign-in:** an app window's page may ask for its
  own account's sign-in (`moquiDesktop.requireSignIn`, as on the phone:
  [Mobile-Client](Mobile-Client.md#a-page-that-asks-for-a-sign-in)). It shows in the main window, only while the
  page's window is in front and the main window is in no call; else the page is answered `later`. Cancel goes back to
  the window, which stayed as it was; a sign-in closes the account's windows, as every sign-in does, and opens the
  page again.
- **Sign-out and revocation:** Sign out revokes the key (`/rest/logout` with `revokeLoginKey`). A 401, or `/notws`
  closing for authentication, has the host check the key and, if it no longer signs in, forget it and show the
  sign-in. What is kept then depends on the device mode (below).
- **Renewal:** at start and every six hours, a key with less than a third of its life left is renewed
  (`moqui_client::renewal`, `/qapps/renewClientDevice`), and its pages' sockets open again with the new one; the server
  ends the old key ten minutes later. One that failed is tried again each minute for those ten minutes, and so on each later look. The shell says to update the app when the server's `clientApi` is newer than it
  knows.
- **Apps and devices:** the account menu lists the account's apps and devices signed in by a key of their own
  (`/qapps/clientDevices`), each with the offline maps it downloaded and to sign out; so does My Account's Account page in BOSS.
- **Key store:** the macOS Keychain or the Secret Service (`keyring`), else a file in `client/keys/` that only the user
  can read, which the shell's account menu says. A development run uses the file unless `MOQUI_DESKTOP_KEY_STORE=os`
  (each build is a new unsigned binary the Keychain would ask about).
- **The vault's device memory:** the vault page's remember and restore (`moquiDesktop.vault.memory`, `vault_memory`)
  go on only once the person confirms in the app's own dialog (`client/vault_confirm.rs`, `rfd`; zenity on Linux,
  without which the answer is Cancel): "Remember your vault key on this computer?" with the time, or "Open your vault
  with the key this computer remembers?", naming the account; not again for 30 seconds after Cancel. Its words are the
  app's; the page sends only the action and the minutes, as
  a server page's script can call the IPC itself ([Vaults](../security/Vaults.md#the-desktop-and-mobile-apps)).

### An app too old for the server

A server may name the oldest version of the apps it takes, `client-pages@oldest-client`
([Run-Deploy](../Run-Deploy.md), empty as shipped: every version). The desktop and the mobile app follow it alike
(`moqui_client::outdated`):

- **The server refuses.** Each request and socket of an app says its version (`User-Agent: moqui-client/<version>`). An
  older one is answered 426 with the oldest version in `X-Moqui-Oldest-Client`, before any route
  (`crates/moqui-host/src/oldest_client.rs`), its sign-in included. Only `/rest/logout` is served, so a sign-out still
  revokes the key.
- **The app keeps to it too.** `/qapps/clientConfig` names the version as `server.oldestClient`. An older app sends no
  outbox, reads no feeds and no mirror, and a sign-in ends with the message to update and its new key revoked, also where
  something between the two dropped the `User-Agent`.
- **Nothing is deleted.** A refused request counts as one to a server out of reach: queued operations stay queued, and
  drafts, the offline store, the account and its key stay. They go on once the app is updated or the server takes this
  version again.
- **What the person sees.** At a start the page "Update this app", with "Check again" and "Use another account" in place of
  the shell; a shell already open stays, with a chip in its header; a sign-in shows the message. The app does not update
  itself here: the desktop's updater, where a build has one, and the store or APK do.

The version is the app's own word, so this makes people update and is no access check. Someone who changes the app, or
calls the server with the key and another `User-Agent`, is served what the key allows.

## Device modes and client-conf

Whose device this is decides how much is kept and for how long. A build sets it in its runtime conf, read by the host
without booting a node (`client/conf.rs`: `MoquiDefaultConf.xml`, each component's `MoquiConf.xml`, then the runtime
conf, merged as the framework would); the server does not read it.

```xml
<client-conf device-mode="choose" mirror-days="90" prefetch-rooms="20" prefetch-mail="100" store-max-mb="512"
    packages-max-mb="4096" start-path="" pin-host="" pin-keys=""/>
```

| Attribute | Default | What |
|---|---|---|
| `device-mode` | `choose` | `personal` (a person's own computer or phone), `shared` (a hot desk, a packing terminal, a point of sale), or `choose`, where the sign-in asks |
| `mirror-days` | 90 | how far back a personal device mirrors chat rooms and mail folders, in days |
| `prefetch-rooms` | 20 | how many of the latest rooms a shared device reads ahead (each room's latest page); 0 for none |
| `prefetch-mail` | 100 | how many of the inbox's latest threads a shared device reads ahead; 0 for none |
| `store-max-mb` | 512 | the size cap of an account's store; past it the least recently read cached data goes, never unsent items or drafts |
| `start-path` | empty | the mobile app only: the screen the shell opens after the sign-in, as the app's home (a server path such as `/apps/feed`); empty for none |
| `packages-max-mb` | 4096 | the size cap of an account's [offline map packages](#offline-map-packages), outside the store's; a download past it is refused |
| `pin-host`, `pin-keys` | empty | the server whose public key the build knows, and the keys it may have ([below](#a-pin-of-the-servers-key)); empty for no pin |

A bad value is logged and its default used (but for a pin, which then refuses the server); a runtime with no framework conf, or one that does not parse, gives the
defaults. The element is in `mr-moqui-conf.xsd`; the parsing is `moqui_client::conf`.

`start-path` is the mobile app's: one build of it opens one app as its home, and the mobile app can build a second
app this way ([moqui-mobile](../../crates/moqui-mobile/README.md#another-app)). The desktop app ignores it, and its
shell stays the home. With `start-path`, the start screen is the home. The shell shows no chat panel, no list of apps
and no ⌂ button on the server's pages. Back goes back one page, and at the start screen it leaves the app. A start
screen that is the server's page waits while the server is out of reach: the shell stays, says the app opens once the
server can be reached, and opens it when the server answers. Back on the shell then leaves the app. A start screen of Chat with
`single=true` is [one room alone](../tools/Comms.md#single-room): the shell's header and drawer are hidden, and every
Chat link the shell shows (a notification's room too) keeps the mode.

- **Kept with the account.** The mode is set when the account is created here, from the build's mode or the sign-in's
  choice (password and SSO alike). An account already personal stays personal when shared is chosen: nothing is
  trimmed, and the shell says the account already has a personal device's mirrored data. An account with none follows
  the build's mode.
- **Shared:** sign-out or a revocation deletes the account's store, its offline map packages, its chat store keys and
  its entry in `accounts.json`, and the pages clear its scoped browser storage and IndexedDB (the shell as it loads, the next app
  window once); the shell window's HTTP cache and cookies are cleared, and the account's app windows' profile is
  deleted at the next start. Before a shared sign-out the shell lists what is unsent and asks. The next sign-in creates the account
  again with whatever mode is chosen then.
- **Personal:** sign-out and revocation keep everything; removing the account deletes it.
- **Removing an account** always deletes its data, going on past a failed save (`moqui_client::modes`).

### A pin of the server's key

An app takes a server's certificate when an authority the device trusts signed it for the server's name. A build made for
one server can ask for more: that the certificate's public key is one the build knows, so that a certificate signed for
that name to someone else, by any of those authorities or one a company or an attacker added to the device, is refused.
Without a pin, as shipped, nothing changes.

```xml
<client-conf pin-host="erp.example.com" pin-keys="sha256/AbC...= sha256/XyZ...="/>
```

In the desktop build's runtime conf, or the mobile app's `client-conf.xml`. `pin-host` is the server's name, with no
`https://` and no port. `pin-keys` has the SHA-256 of each public key (SubjectPublicKeyInfo) the certificate may have, in
base64 or hex: **at least two**, the one in use and a backup whose private key is made now and kept offline. For a
certificate, and for a key:

```shell
openssl x509 -in server.crt -pubkey -noout | openssl pkey -pubin -outform der | openssl dgst -sha256 -binary | base64
openssl pkey -in backup.key -pubout -outform der | openssl dgst -sha256 -binary | base64
```

- **Before a pin, see to the renewals.** A certificate renewed with the same key goes on; one with a new key, which many
  ACME clients make at each renewal, cuts the build's apps off unless that key is among the pins. A new key goes into a
  new build first, and into the server once that build is in use ([an oldest version](#an-app-too-old-for-the-server) can
  see to that).
- **What is checked.** The key of the server's own certificate, not of an authority's, after the usual check and never in
  place of it. A pin that is not set right (one key, a key that is no SHA-256, a host that is a URL, one of the two
  attributes, a `pin...` attribute of another name) refuses the server, or every server when it names no host, and is
  logged at the start. A server of another name is taken as without a pin.
- **What it covers.** Every connection the app itself makes to that server by its name, on one TLS configuration
  (`moqui_client::pins::tls_config`): the sign-in and the exchange of a single sign-on's code, the pages' requests and
  sockets, the outbox, the mirror, the downloads, the vault, the contacts sync, the printers' documents and the phone's
  push registration. On a [local address](#reaching-the-server-on-the-lan) the server's link key is pinned instead, which
  the app learned over the name and so under this pin.
- **The web view.** What a page loads from its own server goes through the app's scheme and so through those
  connections, under the pin. What a page loads by an absolute address (another site's image or frame, or the server's
  own name written out) the web view fetches itself, without it, and so does a call's media, which has its own keys.
  Those loads carry no device key. The single sign-on's page in the system browser is the browser's to check. On the
  phone the pictures a notification or a media player names by a link are fetched by Android, also with no key.
- **When it refuses.** Nothing is sent. A sign-in says that the server's key is not one the app was built for, and to try
  another network or to ask who gave them the app for a newer one. A signed-in app goes on offline with what it keeps,
  with "Server not trusted" in its header, and its unsent work stays.

## The store and offline answers

Each account's data is in its store (`moqui_client::store`, `client/data/<account>.db`, one SQLite file, owner-only,
WAL, migrated by `user_version`), opened only while the account is listed (`moqui_client::stores`), with the cap of
`store-max-mb` (the cached reads go least recently read first, and always keep a quarter of the cap; the sizes are
running totals, the rows' kept by the connection's own triggers and the files' in memory, measured once at open).
The answers MD3 kept in `client/cache/` move into it once. It is plain SQLite: the OS's disk encryption
protects it at rest, and the keys are in the key store, not in it.

- **Kept:** the shell's `/qapps/clientConfig`, `/shellData` and `/shellCounts`, and the comms app's Chat (`chatData`,
  `rooms`, `roomView`, `room`, `timeline`), Mail (`inboxData`, `threads`, `thread`) and Compose (`composeData`) 200 JSON
  answers, keyed by path and sorted query less `_`, `moquiSessionToken` and `pageTraceId` (`moqui_client::offline`).
- **Rows:** besides the answers, the store keeps structured rows: timeline pages with the `eventSeq` ranges held whole
  per room and thread, rooms, mail folders, a folder's thread pages by cursor (BasicComms' one store, or mr-mantle's
  several) and threads.
- **Offline:** when the server cannot be reached the same transitions are answered from the store, marked
  `X-Moqui-Offline: 1`. Timeline pages, a room view, the room list, a folder's thread pages and a thread are built from
  the rows in the server's shape, so a page never asked for whole still answers and the pushes show. A page in a gap
  (never fetched) needs the server (502); `offline.gapBefore` and `gapAfter` say where the held stretch ends, and
  `hasMoreBefore`/`hasMoreAfter` stay false there.
- **Compose offline:** `composeData` answers from the store in `get#ComposeData`'s shape. The new message's answer (no
  parameters, which the mirror reads) gives the identities, signatures and preferences; with none kept, those of any
  other kept `composeData` do.
  - A reply or forward is the kept answer of the same query (not a forward's: its draft was the server's then), else
    built from the kept message: its identity, recipients, "Re:"/"Fwd:" and the quote, cleaned as the server cleans it.
    There is no Reply-To. A forward's files are left out, as only the server copies them into its draft, and
    `offline.forwardFilesMissing` says how many. A message not kept gives a new message answering it, with
    `offline.messageMissing`.
  - A draft follows its kept message: one not a draft any more (sent or deleted) needs the server. A kept draft is read
    from its row, the rest from its kept answer or the draft Compose kept here; with no message kept, the kept answer,
    else that draft.
  - Mailto-style values fill the new message. An internal reply or a mailbox post needs the server.
  - With nothing kept, Compose starts a blank email in the desktop client, with Send off until a mail account is known;
    a draft says it needs a connection. The web shows its error as before.
- **The chat store passphrase** (`/ChatKeys/storeKey`) is kept in the key store, not the store, and answered offline to
  the shell only; a revoked device's is dropped, and it goes with the account.

**Pushes.** The chat pushes on the account's `/notws` (`chatRoom:*`, `chatUser:*`) are written into the store as
`get#Timeline` shows them (`moqui_client::sync::push`): edits, reactions and redactions folded into their message,
encrypted rooms too, the same push from two sockets once. A drop marks the timelines' heads stale. With a server at
`clientApi` 4 a push's number in the changes feeds moves the store's cursor, or has the feeds read
([below](#the-clients-sync)).

**The mirror.** When the shell's `/notws` opens, `moqui_client::sync::mirror` reads ahead on a thread of its own: a
personal device all rooms and mail folders back to `mirror-days`, a shared one the `prefetch-rooms` latest rooms and the
inbox's first `prefetch-mail` threads. Both read the new message's `composeData`, so mail can be written offline. A run
is bounded, cancelled on a switch or sign-out, and stops on a 401 or when offline. After a drop, each room's latest page
is read again; with a server at `clientApi` 4 the run reads the changes feeds first, and after a drop those alone,
which read again only the rooms with something new.

## The outbox and drafts

What a page sends offline is kept in the account's store and sent by the host (`moqui_client::sync::outbox` and
`flush`; the commands in `moqui_client_tauri::outbox`), on a thread of its own for every account with a key here, so it goes
while the window is hidden.

| Operation | What |
|---|---|
| `chat-send` | a chat message (a plain `/apps` or `/qapps` Chat send path), done by its answer or its pushed echo's `clientRef` |
| `chat-read` | a mark-read, coalesced per room; the room shows read in the stored rows at once |
| `mail-send` | a compose: the draft saved, its files uploaded and the mail sent, each once by its `clientRef` (by id for a draft whose ref is another's) |
| `mail-state` | a thread's read, flag, archive, move or trash, as absolute values, in order; shown in the stored rows at once; with `seen` at `clientApi` 4 |
| `chat-edit`, `chat-redact`, `chat-react`, `poll-vote` | a message's edit, redaction, reaction or poll vote, once by its `clientRef`, the four of one message in order (`clientApi` 4) |
| `internal-send` | an internal message's send, once by its `clientRef`, where the server's `server.features.internalSendRef` says so (a `mail-send` of one becomes it); no files |
| `window-layout` | An explicit save, rename or delete of a [named layout](#saved-layouts). The server advertises `server.features.windowLayouts`. Edits to one layout are delivered in order. |
| `map-place` | a place saved on the offline Maps screen (`{clientRef, label, longitude, latitude}`), sent to Maps' `savePlace` once by its `clientRef`, all in one order, where the server's `server.features.placeRef` says so; a refusal keeps no ref, so its retry may be saved, and a 403 with the server's reason fails rather than waiting for a sign-in (plans/archive/Maps-Offline.md §2.5) |

- **WebrootChat's rules:** no answer, 408, 429 and 5xx are tried again after 2, 5, 15 and 60 seconds; 401, and a 403 with
  no reason (a proxy's refusal, not the application's), hold until a sign-in or a renewed key (a key the server no
  longer takes, revoked or expired, is a 401), and an operation held three times
  in a row fails; a 403 with the application's reason (no permission, which a sign-in does not change) fails as "Not
  sent: not allowed", and another 4xx fails with the server's message. A shared device refused for now (its address,
  its display account) is a 503 with `Retry-After`, tried again; one unknown, revoked or ended a 403 with its reason. A mail state change's threads that failed on the
  server (`fault: true`) are sent again under a new request ref, five sends in all; then they are failed, their rows
  put back, and any that conflict are shown. The server answers a refusal (a service's error, such as a room the user was taken out of) 400 and
  a fault 500 ([Services](../logic/Services.md#the-status-of-an-answer-with-errors)). Operations of one target go in order. A discarded or deleted operation is not sent.
- **Limits:** 50 waiting, 64 KB each; a chat message with files fails after 20 hours. The drafts are capped at 500 and
  16 MB of text, their files and the sends' at a quarter of `store-max-mb`. Files no operation or draft refers to are
  collected.
- **Not queued:** an internal message, unless the server takes its send once by its `clientRef` (`internal-send`):
  Compose keeps it as a draft until there is a connection. A send with an undo hold is not queued either.
- **Conflicts and rejections (`clientApi` 4):** an operation the server met changed (a thread's `seen`, a draft's
  `baseStamp`) is `conflict`, with the server's state in `current`; a mail send's own text is then kept as a copy, a
  new Compose draft (`current.copyKey`, kept as Compose keeps a draft written offline under the `clientRef`
  `current.copyRef`), and the server's draft stays. A refusal (another 4xx) is `failed` with its
  `status`, listed as `rejected`. Neither holds up another operation; Retry of a conflict sends the user's change
  anyway (no `seen` or `baseStamp`, new references), Discard drops it. `outbox.kinds()` says what the server takes.
- **Moved from the browser:** WebrootChat uses the host's outbox when there is one (its own flush off) and moves the
  outbox it kept in scoped `localStorage` into it item by item, each taken off the browser's list once the host has it
  (one refused for now stays to try again). Chat's and Compose's drafts move the same way, the newer copy kept.
- **Compose offline:** a draft is kept here when the server cannot be reached (an email draft by its message), files are
  queued with it, and the send is queued. `composeData` answers a draft's `clientRef`, so a draft reopened offline is
  sent by the ref the server keeps.

The pages reach these through `moquiDesktop.outbox` and `moquiDesktop.drafts`, for the calling window's account
([Qvt-Client](Qvt-Client.md#in-the-desktop-app)); the shell's `outbox.unsent()` lists what a shared sign-out would delete.

## Offline map packages

A map region the user downloads to read with no network (plans/archive/Maps-Offline.md §2.4; what a package holds, how the
server builds it, the offline screen and the limits are [Maps, Offline packages](../tools/Maps.md#offline-packages)),
kept by `moqui_client::packages`, the commands in `moqui_client_tauri::packages`, read by the shell's bundled offline
Maps screen.

- **Where:** `client/data/<account>.packages/<packageId>/<revision>/`, beside the store, owner-only as it is (folders
  0700, files 0600), outside `store-max-mb`, within `packages-max-mb` for the account's packages; a download starts
  only when the disk has room for the rest of the file, its unpacked copy and 64 MB more (`statvfs`, or
  `GetDiskFreeSpaceExW` on Windows; skipped, logged, where neither answers), and the cap counts what the account's other
  downloads under way still have to fetch. A personal account keeps them across sign-outs; a shared one's go at its
  sign-out or revocation, and removing an account deletes them (`Packages::forget`, with the store), no empty folder
  named after the server left behind. A package id or member path that Windows keeps for a device (CON, NUL, COM1 and
  the rest, with any extension) is refused on every system; an account id is refused one only on Windows, and only for
  a new store or download there, never when its data is forgotten.
- **The download** is a task of the host (a thread of its own), with the account's key as the outbox's requests: the
  server's `packageList` for the revision's tag and size, the zip by ranges of 4 MiB with `If-Range` the tag into
  `<revision>.zip.part`, resumed from its length by the next try; the whole file's SHA-256 against the tag; each member
  the manifest lists unpacked with its size and SHA-256 checked (a stored zip read by its central directory: a member
  outside the manifest, a missing, compressed, encrypted or symlink one, a path outside the folder or one member past
  2 GiB refuses the package); then the revision's folder put in place by rename and the earlier one removed. A failed
  check keeps the revision the device had; a 409 reads the list again and offers the new revision (`stale`). One run
  at a time holds a package: a download asked while a cancelled or other revision's run is still stopping is refused
  for a moment. A cancel with no run under way (a failed or paused download, or one of before the app started) removes
  its part at once.
- **The page reads it** at `/__moqui-app/maps/<packageId>/<path>` on the shell's origin, from the shell's own webview
  only (every webview has the schemes, so a server page could otherwise embed it as an image or a font; a request whose
  `Origin` or `Sec-Fetch-Site` names another origin is refused too), never forwarded and never on the app windows'
  origin (every account's server pages share it and run the server's code): the current account's
  installed revision, HEAD, GET and one `Range` as a 206 slice read from the file (at most 16 MiB; the body is whole,
  as the runtimes take it, so a file past 16 MiB is not answered whole: 413, ask by range), the member's SHA-256 its
  `ETag`, `Cache-Control: no-store` (the URL names no account), a path the manifest does not list 404, no 304.
- **Commands** (the shell's, with its nonce, `moquiDesktop.packages`): `list` (`packages_list`: the server's list, null
  offline, and the device's), `download(packageId, revision)` (`packages_download`), `cancel` (`packages_cancel`, its
  part goes), `remove` (`packages_delete`) and `status` (`packages_status`: each installed package's id, name, revision,
  size, region and zooms, and a download's `state`: `queued`, `downloading` with `done` and `total`, `checking`,
  `installed`, `failed` with `code` and `retry`, `cancelled` or `stale` with the new `revision`), and
  `addresses(packageId, text, {country, near, limit})` (`packages_addresses`: the package's Overture addresses matched
  by the server's address matching, `moqui_lib::geo::address`, in the host). Never a path.
- **The offline screen** (`Shell/MapsOffline`, plans/archive/Maps-Offline.md §2.5): the drawer's Maps opens Maps' Browse in an
  app window when the server answers and this screen when it does not (the shell's `isOffline`, from
  `moqui.connection`), Offline maps opens it always. It lists, downloads, updates, cancels and deletes the packages;
  opens one with `m-map` in package mode (its manifest's configuration, every request under the package's path), says
  it is offline and when the package was built, shows its sources as text, searches its places, postal codes, Overture
  places and addresses, and saves a place as a `map-place` outbox item. What it reads of a package's files is kept in
  memory for the account and revision only: the URL carries no account, so after a switch the same URL is another
  account's.

## Speech on this computer

Dictation and reading aloud with no server ([Machine-Learning](../../plans/archive/Machine-Learning.md) §2.10, M9): the
built-in engine (`moqui_client::speech`, on moqui-ml with its script engine) runs the framework's speech models in the
app's process, with no node started. The desktop app's default build has it (its `speech` feature,
moqui-client-tauri's); the node modes run the same engine in the ML helper the node starts, `moqui-ml-helper` beside
the app's executable and the sidecar ([Built-In-Models, The helper process](../ai/Built-In-Models.md#the-helper-process)):
`./moq desktop build` puts the CPU helper in the bundle, and `./moq desktop dev` builds it beside the dev app
(`target/debug`, or `target/release` with `--release`) unless `MOQ_ML_HELPER=0`.

- **Scripts** are the framework's model scripts and their catalog (`runtime/components/base/framework/ml`), staged with
  the shell's files as `shell-assets/ml/` (`./moq desktop build`), so they are the app's version; a development run reads
  the repository's. Only the catalog's speech models (`stt`, `tts`) whose script is the framework's are offered:
  Qwen3-ASR and Qwen3-TTS, which run at `q8_0` on candle's CPU as the catalog sets them (on macOS Accelerate and Metal,
  which `auto` picks).
- **Models** are kept in the node's own store, so a model downloaded in either mode serves the other: `models/` (the
  default `ml@models-location`) in the runtime a node's mode runs on, which for the bundled runtime is
  `runtime/models/` in the app's data directory (under `~/.local/share/org.moqui.desktop` on Linux,
  `~/Library/Application Support/org.moqui.desktop` on macOS, `%APPDATA%\org.moqui.desktop` on Windows), for
  `MOQUI_RUNTIME` that runtime's `models/`, and in a development run the repository's `runtime/models/`. A node whose
  conf moves `ml@models-location` elsewhere keeps its own models there, which the client mode does not read. Both modes
  fetch through the same store, whose lock on a model's directory keeps two downloads of one model from writing the same
  files, in `hf download`'s layout. A model is downloaded only when the person asks, in the account menu's **Speech on
  this computer**, after a dialog with its size, its licence and whom it credits (and its publisher's notice); the
  download is resumed, each file checked by size and SHA-256 against the catalog, https only, over the client's TLS, and
  a server that sends nothing for a minute ends it (a later Download resumes). Never a script. Remove deletes it, but
  not while a dictation or reading by it runs; its directory is moved aside first, so a file Windows will not delete
  yet (one still mapped) is deleted at the app's next start rather than leaving a half model.
- **The engine** starts at the first call, two session threads (one model of each kind), a model kept loaded for 10
  minutes after its last use; the app's quit stops a download (kept for a resume) and shuts the engine down.
- **Commands** (the shell's alone, with its nonce, `moquiDesktop.speech`; `moqui_client_tauri::speech`):
  `speech_models` (`list`, `download`, `cancel`, `remove`: `{built, models}`, each model's id, mode, name, size,
  state, licence, attribution and voices, never a path), `speech_transcribe` (16-bit 16 kHz mono samples in base64, at
  most 5 minutes, and a language: `{text, language, model, audioMs, millis}`), `speech_speak` (a text of at most 2,000
  characters and a voice of the model's: a 24 kHz WAV in base64) and `speech_speak_stream` (the same, each piece of
  audio, 16-bit 24 kHz samples in base64, sent on a Tauri channel as the model makes it, so the first words play in
  about 0.2 s; `moquiDesktop.speech.speakStream`, stopped by `speech_speak_stop` with the page's id). A build without
  the feature answers `built: false`. A model the catalog says keeps up only on some devices (`keeps_up_on`: Qwen3-TTS
  on the CPU on a Mac, at `q8_0`) runs on the CPU where `auto` would pick a GPU it does not keep up on, as a family
  binding on a server does.
- **`moqui.speech`** (`js/WebrootSpeech.js`, loaded by the shell) picks for each call, in order: this computer's model
  when one of the kind is downloaded; the server's speech, through its gateway's `/llm/v1/audio/transcriptions` and
  `/llm/v1/audio/speech` with the aliases `transcribe` and `speak`, when the client config says the gateway is on
  and takes the account's key (`server.features.speech.gateway`: the user has `LlmGatewayUse`, and with the gateway's
  `require-client`, on by default, an `LlmApiClient` with the gateway scope names the key; [Gateway](../ai/Gateway.md))
  and it has not refused this session (the host adds the account's key as the
  bearer for those two paths only, `moqui_client::proxy::GATEWAY_SPEECH`); and the browser's speech API only where the
  server's `llm-facade/assist@browser-dictation` allows it (`server.features.speech.browserDictation`, off by default:
  the audio may go to the vendor). A recording is decoded and resampled in the page to 16 kHz (a WAV for the server); one
  with no sound (every sample 0: a microphone not allowed or muted) or nothing over -40 dBFS is not sent, and says so,
  since a model given silence makes words up. A
  dictation stops at `moqui.speech.maxDictationMs` (just under the device's 5 minutes; a voice note keeps its 10); a
  long text is read a sentence or so at a time, the next made while one plays.
- **Where it is used:** Chat's composer has Dictate (its text goes into the composer, never sent by itself) and a
  message's menu Read aloud, where the page has `moqui.speech`; the Assist drawer's dictation takes this device's model
  first where the page has one (asked again as the drawer opens and at each Dictate, so a model downloaded meanwhile
  serves it), and each of Assist's answers has Read aloud (its Markdown read as sentences, without code). In a
  browser, with none of these, Assist's answers are read through the drawer's `speak` call, streamed
  ([Assist](../ai/Assist.md), `POST speak`): `moqui.speech`'s `assist` way, after the gateway and before the browser's
  own.
- **Assist in the shell:** the main window has the Assist drawer as the web's shell has it (its button, Mod+J, its
  canvas over the page), its calls through the account's proxy; the app scheme carries no event stream, so a run's
  events come by its catch-up, each second. There it dictates and reads aloud with this computer's models, and
  **listens for its name**: the composer's ear (shown where this computer transcribes) listens on the microphone, its
  turns cut by level as a call's (`moqui.speech.hear`: -50 dB, a second's pause, at least 300 ms of speech, 300 ms
  before it, 15 s at most), each transcribed here and dropped unless it begins with the user's name for Assist
  (`moqui.speech.addressed`, the server's `name::addressed` rules). The request after the name is sent as a turn and
  its answer read aloud; the name alone opens the drawer for the next words; after a reading a follow-up needs no name
  for 8 s. The name shows as heard before the turn ends: the turn so far is transcribed at 1 s and 2 s (once it has
  300 ms of speech), and one that begins with the name says "Heard “Pip”: go on"; the request is still taken from the
  whole turn. Nothing is heard while something is read aloud and for 0.4 s after (with the browser's echo cancellation),
  and while it listens the composer says so and the header's button has an ear. Off by default, and off again at a
  reload. Not in a browser: there every turn would go to the server to be heard.

## The server's sync contracts

What `clientApi` 4 adds on the server for a client that keeps data offline (MD5 stage 2; the client's use of them is
stage 3 of the plan). Each answers only the user's own data, and each is a JSON transition of the BasicComms screens.

**The mail change cursor.** `Inbox/Mail/mailChanges?afterSeq=&limit=` (through `InboxServices.run#Operation`,
`EmailClientServices.get#MailChanges`) answers `{changes, lastSeq, more, reset, uncoveredStores}`, or
`{unsupported: true}` when an app's inbox source answers the Inbox without a cursor (the client then reads its folders
each time). An answer that is not `unsupported` covers every store of the Inbox but those `uncoveredStores` names
(IronStone: `internal`, whose messages have no change log): the client reads those stores' threads again each time.

**What an app adds.** `/qapps/clientConfig`'s `server.features` has what each inbox source's `features` operation
answers (`ProviderInterfaces.inbox#Source`; none for BasicComms alone): `internalSendRef` (an internal message's send is
made once by its `clientRef`, so a client may queue it) and `mailChangesUncovered` (the stores the mail cursor does not
cover, as `uncoveredStores`). IronStone answers both.

- Each change is one thread, the newest change of it: `{changeSeq, kind, threadId, emailAccountId, emailMessageId,
  emailFolderId, changeDate, removedMessageIds, deleted, messages}`. `messages` are the thread's messages as they are when
  read (`{emailMessageId, threadId, emailAccountId, emailFolderId, statusId, isRead, isFlagged, isAnswered, archived,
  archivedDate, snoozedThruDate, messageDate, subject, fromName, fromAddress, snippet, hasAttachment, labelIds}`), so the
  client replaces what it holds of the thread; `removedMessageIds` are the tombstones (deleted, out of the account, or in
  another thread now), and `deleted` is true when nothing of the thread is left. `kind` (`new`, `state`, `move`,
  `delete`) is a hint.
- `more` says to read again from `lastSeq` at once. `reset` true, with no changes, says to read the folders again and
  go on from `lastSeq`: no `afterSeq`, the user's first read (which starts the log), a cursor older than the log kept
  (`client-sync@mail-change-keep-days`, 30), past the last change, or after the user's accounts changed (a member added or removed).
- Rules on `EmailMessage` and `EmailMessageLabel` (`framework/entity/Email.eecas.xml`) note every change, wherever it
  comes from (sync arrivals, flag scans, moves and expunges, delivery, sends, drafts, the Inbox's actions), for each
  user of the account who has a cursor (`EmailUserState`); a user with none keeps no log. The changes are numbered at
  the user's next read under the lock of that row, so the numbers follow the order they committed, one row per thread.
  A note never fails the write it comes from (it logs and leaves no error).
- A sequence never starts again: a reset (accounts changed) uses up a number, so even a caught-up cursor answers
  `reset`; a cursor not read for `client-sync@mail-change-keep-days` goes dormant (its log removed, nothing noted) and its next read
  answers `reset` and goes on from its last number. For ten minutes after a cursor starts or resets, each read also
  notes the threads of messages changed since then, for a writer whose transaction began before. A page ends before a
  thread that would take it past about 20000 messages (`more`), so no thread is cut.

**A request once by its `clientRef`** (`^[A-Za-z0-9_.:-]{1,64}$`, the user's own per request kind).
A client `OperationReceipt` keeps the answer for `client-sync@request-keep-days` (30 by default). The first request
and its result commit together. A retry returns that result with `duplicate: true`, even with different parameters.
Use a new reference for each new request. After cleanup removes an expired receipt, reusing its reference
runs the request again.

This covers Chat's `edit`, `redact`, `react`, `votePoll` and `markRead` (`ClientSyncServices.call#ClientRequest`)
and the Inbox's `state` and `viewAction` (`run#Operation`, including an app's inbox source). An app's own
mutation uses `claim#ClientRequest` and `store#ClientRequest`.

**Conflicts.**

- Compose's `saveDraft` and `send` take `baseStamp`, the `draftStamp` of the copy the client edited (answered by
  `composeData` and each save; the time of the draft's last content save, which attachments alone, the sync and flags do
  not move). When the server's draft was saved since, nothing is saved or sent: `{conflict: true, compose}` with the
  server's draft, and the client keeps its own as a copy (a new draft with a new `clientRef`). A save sent again after
  a lost answer is not a conflict with itself: the draft holds what it brings, or its `saveRef` (the client's reference
  of that one save) was the draft's last. Stamps compare in milliseconds, or in seconds on a database that keeps no more.
- Each target of the Inbox's `state` takes `seen`, the state the client saw for the fields its action changes
  (`isRead`, `isFlagged`, `archived`, `snoozedThruDate`, `emailFolderId`, `labelIds`, and `latestMessageId`, the newest
  message the client saw, so a read or archive does not take a message that came since; for a thread: every message
  read, any flagged, every one archived, the latest snooze, one message in the folder; a flag's on the message it flags,
  labels only those the action adds or removes). When the server's differs, the target
  is left and is in `failedList` with `reason: "conflict"` and `current`, the state now; the server's change wins.

**Files in chunks.** Compose's and Chat's `uploadChunk` (multipart: `uploadId`, the client's own name of the upload;
`offset`; `total`, at most 25 MB; `fileName`; `contentType`; the bytes as the part `chunk`) answer
`{uploadId, received, total, accepted, complete}`. A chunk is taken only at the offset of the bytes held: one sent again,
or past a gap, answers `accepted: false` with `received`, where to go on. `uploadStatus?uploadId=` answers
`{found, received, total, complete}` after a restart (`found: false`: start again). The chunk that ends at `total` joins
the file; then Compose's `upload` and Chat's `upload` take it by `uploadId` in place of the file. An upload is its user's
only, and goes `client-sync@upload-expire-hours` (24) after its last chunk. A chunk but the last is at least
`client-sync@upload-min-chunk-bytes` (256 KB); a user has at most `client-sync@upload-max-count` (20) unfinished uploads of
`client-sync@upload-max-mb` (100) MB in all.

The jobs `clean_MailChanges_daily`, `clean_ClientRequests_daily` and `clean_ClientUploads_hourly` clean them up, each user
or upload on its own.

## The client's sync

With a server at `clientApi` 4 (`moqui_client::login::ServerSync`, from the kept client config) the client uses those
contracts (MD5 stage 3); at 3 it keeps MD4's behavior. The store's step 2 keeps each feed's cursor (`sync_cursor`: the
user's chat feed and its `headsSince`, each room's message changes, the mail feed or `unsupported`), each chunked
upload's progress (`upload`), and an operation's refusal `status` and conflict `current`.

**The feeds** (`moqui_client::sync::feeds`) run when a page's `/notws` opens (in the mirror's run, or a run of their
own), when a push's `changeSeq` or `roomChangeSeq` is past the next number, names a change the push does not carry
whole (a room joined), or does not fold (chat only, then), and in the mirror; a push that is the next number and
carries its change moves the cursor itself. A first read (no cursor) only takes the cursor; a `reset` of a cursor drops
what its feed covers, with the new cursor in one unit, and the mirror reads it again (after the run under way, if
one is). The mirror and the feeds of an account run one at a time, so an older page never lands over a newer change.

What a change leaves to read (the room list, a room, a room's latest page, a thread), and a change that does not
fold, is kept in the store as a pending read before the cursor moves past it, and read at the start and end of each
run until it answers (five tries), so a stop or a failed read loses nothing.

- **The user's chat feed:** a room left (`member` false) is forgotten with its cursor and answers; a new room or a room
  changed reads the room list (and the room); settings go on the room's row; a read marker clears the counts when it
  reaches the last message (else the list is read for them); retention deletes the events up to `eventSeq`, the ranges
  below them and the room's cached timeline answers. The heads (all of them after a drop, else those since
  `headsSince`) restore a stale head whose stretch reaches the room's newest event, or read that room's latest page.
- **Room feeds:** for each room held whose `lastChangeSeq` is past its cursor: a redaction folded as the push folds it,
  another change's message read again (`timeline` by `eventSeq`, a thread reply's root too, an event gone removed),
  in order, the room's cursor stopping at the first change not done; past 50 messages, or on a reset, the room's held
  events go and its latest page is read. A room with nothing held only takes its cursor.
- **Disappearing messages** (plans/archive/Comms-Messaging.md §18.3 phase 16): each held event keeps its `expireDate`
  (`chat_event.expire_ms`). The store deletes what is due, by the server's clock (learned from its answers' and feed's
  `serverNow`), at each feed run, at each chat push, and before any offline chat answer, which never gives an expired
  event; a kept page that holds one is written again without it. A room's `expired` push and its feed's marker (a change
  with no `eventSeq`, `{cause: 'expired', before}`) delete what they name, with the room's kept timeline, room view and
  room answers and the kept room lists (built from the rows again offline). A view-once message opened by anyone loses
  what could open it on the disk, and its room's feed reads it again. Of a room with a message timer the store keeps the
  room list and the room's fields without the first words of its last message, and the list offline says Disappearing
  message there. The store runs with `secure_delete`, so a deleted
  row's bytes do not stay in the file.
- **The store's schema before 0.1.0:** there are no migrations; a change raises `SCHEMA_REV` (`PRAGMA application_id`).
  A store of an earlier revision is made again when it opens: its outbox, drafts and chunked uploads are copied across
  by the columns both have, the old file and its WAL go, and the rest (rooms, events, answers, the feeds' cursors) is read
  again from the server. It is logged; if a copy fails, the old file stays beside the new one as `<account>.db.old`. A
  store of a later revision (a newer client's) is not opened.
- **The mail feed:** each change makes the thread match: `deleted` removes it everywhere, `removedMessageIds` and the
  messages no longer in it go, the kept messages and the thread's rows take its state (read, flags, archived,
  folder, label, newest message), a row of a folder none of its messages is in leaves it, and a thread with a message
  not kept is read again. A folder that lists messages has each message's row changed; a thread new to a list the
  store keeps (the inbox, its folder) gets a row there. The stores it does not cover have their kept threads read
  again, 50 a run, going round them.

**The outbox** at 4: every operation goes with its `clientRef` (`duplicate` is done); `mail-state` sends `seen` (the
server's state as the stored thread showed it before the changes still queued, but for a field one of those makes,
and the newest message of the page's row), and keeps the rows it changed, which a conflict or a refusal puts back
(the server's state stands) with the threads read again; `mail-send` sends `baseStamp` and `saveRef`, and the send the
stamp its save left; a retry of its conflict removes the kept copy, so the text is not sent twice. A file over 256 KB
goes by `uploadChunk` in 1 MB chunks, its progress kept, and after a restart or a retry goes on from what
`uploadStatus` says, then `upload` takes it by `uploadId`.

## Bundled screens and app windows

`shell/bundled-screens.txt` lists the screens bundled with the app: the shell's own Root, SignIn and MapsOffline (the
offline Maps screen, [above](#offline-map-packages)), and BasicComms'
chat panel, Chat, Inbox (Mail), Compose, Calls/Call, Calls/Dialer and Settings/Devices (My devices), from their `.qvue`
files, the web's own source.
They are precompiled into `shell/js/bundled-screens.js` with WebrootCall.js's components in `WebrootCall.render.js`,
and the libraries they load (tiptap, the crypto library, OpenLayers' main part: a line `<lib> <part>` stages only the
files the library's `parts.json` lists for the part) are in `libs.txt`; a golden test checks both
(`UPDATE_GOLDEN=1 cargo test -p moqui-core --lib bundled_screens_are_precompiled`, `call_components_are_precompiled`).

- **In the shell:** Root routes those screens with its own history under the account's comms app (`calls.appRoot` of the
  client config). Its Back closes what a screen opened first (a dialog, a sheet, a pane or thread, a room opened in the
  home's list, the drawer over a narrow window: `moqui.back`, [Qvt-Client](Qvt-Client.md)), then goes back in that
  history; a link followed as a layer closes by Back (a thread's) is a step back, not a new entry. A link to them from the
  OS or a notification (`mailto:`, `tel:`, `sip:`, a chat or ring notification) is kept by the host until the shell takes it, across a sign-in or a load (`client/windows.rs` `open_page`);
  a sign-in keeps it only when the account that was current when it came signs in again, and another account's drops
  it.
- **The header's counts** (`countItems` of `Root.qvue`, the same in the mobile app): Chat, mail and Notifications, each a
  button to its screen with a badge from `shellCounts`, live. Mail and messages have one button where the theme has both
  screens (`STRT_MAIL_SCREEN`, `STRT_MESSAGES_SCREEN`): the mail icon, to the mail screen (the unified inbox), its badge the two
  counts added up, its tooltip and accessible label each of them (Mail: 3, Messages: 2). With only one of the two screens it is
  that one's button, name and count; with neither, Mail to the comms app's Inbox.
- **The palette:** the header's Search and Mod+K (Ctrl+K, ⌘K on a Mac) open the web's palette (`m-shell-palette`,
  [Qvt-Client](Qvt-Client.md#the-shell-in-the-client)) over the server's `shellSearch`, with the apps' screens and actions
  (which open in app windows), and Recent and Saved finds: the server's screens opened in app windows, newest first (at
  most 25, kept per account), titled and with their saved finds from their menu data (`/qapps/menuData`). The comms app is the current one here, so its Chat rooms come
  first with no `#` (Comms-Messaging §3): two letters and Enter open a room, and a person with no direct chat gets a
  message, the chat made when it is sent. Ctrl+Enter opens the row in an app window (the root's `openNewTab`); offline,
  the palette says once that searching needs the server and still finds screens and actions.
- **People across networks** ([Comms](../tools/Comms.md#people-across-networks)): the bundled Chat has the composer's
  network button (a menu above the composer) and the person card in the People tab, as on the web; offline neither
  shows, and the rooms work as before.
  Root listens for the keys of `moqui.keymap` as the web's root does, so Chat's own keys work in the shell too; the
  `KEYMAP` preference is not read here yet.
- **In app windows:** every other screen, the server's own `/qapps`: Calls' History, Voicemail and Recordings; Settings,
  Settings/Calls too (its device choices are per-origin `localStorage`, so the app window's; the call lobby's pickers set
  the shell's); Home and the notifications; MessageDetail; the quick creates; an attachment opened to view; anything not
  bundled.
- **An app that extends them** (BOSS, at `/qapps/Comms`): the shell keeps its `screen-extend` transitions, its
  `ext-action` items (`m-ext-actions`, `/extItems`) and its shell providers; its own screens open in app windows.
- **Versions:** the bundled screens are the app build's. A server with newer screens shows them only in app windows
  until the app is updated.
- **In the shell, not on the web:** mail's remote images are not offered (the shell's CSP); Chat's "Copy link" copies a
  shell address.

## Saved layouts

Open **Arrange windows → Saved layouts…** in a desktop home or application window to save its
[tools and positions](Qvt-Client.md#named-layouts). Check **Include current screen** to save the page as well.
Each window keeps its own current arrangement. The top and bottom handles let you reserve space for tools.
In the home window, **Float Chat** moves the existing Chat panel out of the page. You can now open Inbox
without losing that conversation. A configured start screen replaces the home panel.

The bundled home can show its local screens while offline. For other screens it offers to open an application
window while connected. Applying a layout lists tools it could not open. Apply it again when those tools
are available. Sync never moves an open window.

The desktop reads `/apps/windowLayouts?includeDefinitions=true` into the account store. **Pending** means that
a change is in the [outbox](#the-outbox-and-drafts), available after a restart. **Synced** means the server has
acknowledged it. If a save fails, the dialog shows its reason and **Retry**. Check pending work before signing
out of a shared device, which removes the account store.

Each queued save has a unique `clientRef` and names the revision it started from. Retrying a lost reply uses
the same reference. If two devices edited the same layout, the server keeps the existing version and creates
a **conflict copy** for the later save. Later queued edits follow that copy. A stale rename or delete is refused.

## Shipment printers

Open **Desktop printers…** in an application window's account menu. Select Main and Label printers, verify
each with a test page and enable automatic printing only for the intended workstation. Enable ZPL II only
on a compatible raw queue. The bundled home and websites in tabs have no printer access.

Choose a usual destination for label purchases. A different selection on one purchase leaves the default
unchanged. A queue receipt confirms submission. If the outcome is uncertain, check the printer before using
the shipment's reprint action. See [direct shipment printing](../../crates/moqui-desktop/README.md#direct-shipment-printing)
for formats, media and driver setup.

## Chat crypto

The shell owns the account's chat crypto device, named for the computer ("MR Moqui desktop on <host>",
`moquiDesktop.deviceName`). Its store passphrase is kept in the key store so cached ciphertext decrypts offline. An app
window makes and opens no device (`window.__moquiCryptoInShell`): `moqui.crypto.ensureDevice` and each call that needs
the device refuse with `elsewhere`, and an encrypted room there offers Open in Chat, which shows it in the shell for the
window's account while that account is current (`open_in_shell`).

A browser device of the same user is a device of its own; the shell's is made new, with no migration from a store of
an app window or a browser, when Chat opens. Its older room keys come from the key backup, or from another device it is
verified with: an encrypted room says Set up this device until then ([Chat keys](../interfaces/Chat-Keys.md#a-new-device)).
My devices (BasicComms `Settings/Devices`) is bundled in the shell and opened there from its account menu ("My devices
(encryption)") and from a link to it (`SHELL_SCREENS` in `client/windows.rs`, Root's route): the shell's device backs up,
verifies and is set up there.

## Windows and tabs

Every window has a strip of tabs at its top, in all three modes, for MR Moqui's own pages. The first tab of the main
window, **MR Moqui**, is Home: it has the calls and their ring, the notifications, the tray's counts, the chat crypto
device and, in the client, the shell. It never closes; closing the main window hides it to the tray.

| To | Do |
|---|---|
| Open a window | Ctrl+N (⌘N), or New window in the tray |
| Open a tab | ＋, Ctrl+T (⌘T), or New tab in the tray. It is mid-grey until its page draws, so it does not flash white in dark mode; a website's tab starts white, as websites expect |
| Open a link in a tab beside this one | Ctrl+click (⌘ click), a middle click, or a link that asks for a new window; one that asks for a size (the terminal's Pop out) gets a window |
| Change tabs | Ctrl+Tab or Ctrl+PgDn for the next (to the right), Ctrl+Shift+Tab or Ctrl+PgUp for the one before, Ctrl+1 to Ctrl+8 (⌘1 to ⌘8) for a tab by its place, Home counted, Ctrl+9 (⌘9) for the last. Ctrl+Shift+1 to Ctrl+Shift+9 do the same, in a terminal too; a page that uses one keeps it (an editor's lists). On the Terminal UI screen Ctrl+PgUp and Ctrl+PgDn change [its own tabs](Terminal.md#keys) |
| Move a tab along the strip | Drag it: a line shows where it lands, and Escape or letting go away from the strip leaves it. Ctrl+Shift+PgUp and Ctrl+Shift+PgDn move the tab in front one place left or right, unless the page uses them, as the Terminal UI screen does for its own tabs; Home stays first |
| Move a tab to a window of its own | ⧉ on the tab; its page does not load again |
| Close a tab | × or a middle click on it, Ctrl+W (⌘W); on Home Ctrl+W does nothing, and ⌘W hides the window |

- A page gets these keys first: in a terminal, Ctrl+W, Ctrl+N and Ctrl+T go to the shell in it.
- A window closes with its last tab. A tab or a window with unsaved work asks first, as in a browser.
- A call shows in every window and rings once, in Home. Answered in another tab, it opens in Home.
- "Seen" is Home in front in a window with the keyboard: behind another tab, a message or a call notifies.
- A node that restarts loads its pages again in their tabs. Signing out, or changing the account, closes the account's
  tabs in every window at once, with no question. Tabs and windows are not opened again when the app starts.

Each tab is a page of its own, with its own connection and memory; the strip is one more small page per window.

## Websites in tabs

MR Moqui's tabs do not need this, and it is off until you turn it on: **Websites in tabs…** in the tray (the menu bar
icon on macOS), or ⋯ at the end of the strip, then "Open websites in tabs". Then 🌐 in the strip opens a website in a tab
of any window, with an address line over it, and ⋯ has the address for a new or private tab, the bookmarks, the history
and the site permissions. Turned off, the websites' tabs close and MR Moqui's stay. Whoever used the app's web tabs before
this setting was there still has them.

A link from the app to another site opens in the system browser. A second setting, "Open the app's links to websites there
too", opens them in a tab instead; it is off by default, and the warning beside it says why: the
tabs' Chromium is the one the app was built with and can fall behind Chromium's security releases, so the built-in
browser is for your MR Moqui servers and sites you trust, and your regular browser for the public internet. The strip
is the app's own. Over a website it has the address line (an address, never a search), back, forward,
reload, a bookmark and, in the main window, ◧ to show the app beside the page as a column, the counts of the app (each opens the column on its
tray tab; mail and messages are one count where the app has both, which opens the inbox; in a window under 880 px, with
no room for the column, a count brings the app in front) and the call you are in, with its microphone and Leave. When
the column closes, the app goes back to the screen a count took it from. The menu has a new or private tab (one that
keeps nothing after it closes), the bookmarks, the history with its search and Clear, the page's Open in the system
browser, Print and zoom, the settings, and the Chromium version. A site asks for nothing it gets: the camera,
microphone, location and notifications are refused and the strip says what was asked; a certificate that does not
validate stops the page. A new window opens as a tab when you did something in the page for it. A mail address or phone
number you follow in a page asks first, naming the site and whom it writes to or calls; Open shows the app's Compose or
Dialer filled in, and you send or call there. In the app's own node it opens through the page you are on, so a call goes
on. Downloads ask where to save. Neither the pages of a tab nor its downloads are checked against a list of harmful
sites (Safe Browsing), as your regular browser may check them. What you browse stays on this computer (`browser/` in the
app's config folder, the tabs' own Chromium profile `web-<id>`).

A tab is the web, kept apart from the app: a profile of its own (per client account, or the node's), none of the app's
scripts or IPC (a patched runtime, `patches/README.md`), none of the app's addresses (its `*.localhost` names, and on
this computer every TCP port the node in process listens on, or a sidecar's web address; the app does not know a
sidecar's other listeners or the port of the node's database), and its label in no capability ([Autofill-Tools
§3.2](../../plans/archive/Autofill-Tools.md#32-isolation-of-a-web-tab), `src/browser/`). Where Chromium runs without its
sandbox (Windows and some Linux AppImages), or the user has not turned them on, no website opens in a tab and links open
in the system browser.

### Filling a sign-in

🔑 in the strip, or `Ctrl+Alt+Shift+F` (`⌘⌥⇧F`), fills a sign-in into the page: the strip opens over the window with the
sign-ins of your vault for the page's site (the frame that holds the form, never a frame of another site, nor one the
site keeps in a sandbox because others wrote it), and one fills the username and password. An http site is marked not
secure. When nothing is for the site, the list offers your sign-ins to add the site to: a change you see in the vault,
then it fills; there is no fill for a site an item does not name. A locked vault opens in Quick access. After a sign-in
with a code, 🔢 Code fills the one-time code. In a vault you share, a fill or a copy is in the vault's events; in one
only you hold, it is not sent.

On a form of your details or a card the same 🔑 offers your identities and private contacts, or your cards: each field
the form names (name, email, phone, the address's parts, the card's name, number, expiry and code) takes the item's
value, a country or month in a list chosen. It fills only the fields you can see: one that is transparent, cut off, off
the page or under something else gets nothing. The list names what the form asks for before you pick, and says when the
page is http. A card fills only an https page. "From a contact…" fills the same form from your own details or a contact
the server's apps let you see (in IronStone, Commons' contacts), with the vault locked too: the app asks the server
(`/rest/s1/moqui/fill/sources`, the `fill-source` hook), lists each by its name and a line of its email, phone and city,
and reads the one you pick again before it fills; its country goes to a `country` field as its code and to a
`country-name` field as its name. On a form with a password, Save this sign-in keeps it as a new sign-in in a vault you
choose, or updates the password of the sign-in that matches the site; on a sign-up, Generate a password types a new
20-character one into its password fields first.

### Keeping a page

⋯, Keep this page, keeps the selection, the page's article or its link in today's note (a page named by the date in
your notes space) or a page you name as `SPACE/path`: as markdown the app makes from the page (`moqui_lib::html_md`, no
HTML of the page, links absolute, the article without the site's navigation), under a heading with the page's title,
its address and the time (`capture#WikiPage`). A page open in the editor gets it in its next save. Make from this page
opens quick create in the app with the page: a task or event named by its title, its address and the text you selected
in its notes. In the app's own node, the first keep asks you to sign in once in Quick access. An account from outside the organization
(a customer, a visitor, a project's client) cannot keep pages or files on the server: the box says so, and what you
selected stays on the page.

## Quick access

The tray's **Quick access…**, or `Ctrl+Alt+Shift+V` (`⌘⌥⇧V` on a Mac) with any application in front, opens a small
window over the others for a sign-in in another browser or app: unlock your vault (its key's passphrase, this computer's
memory of it, or a vault's own password), search by name, site or username, and copy the username, the password or the
one-time code. A copied value is marked as a secret, which clipboard managers and the system's clipboard history are to
leave out, and leaves the clipboard after 30 seconds; a clipboard manager that ignores the mark may keep it; a password
shows only while you hold Show; the window is left out of screen shares and closes after a minute with no input. With
the app's own node, the first use asks you to sign in to the node once, which adds the app to your devices. Websites in
Commons › Vault say how they match a site: its site with any subdomain (the default), this host only, this exact address
and port, pages that start with it, or never.

## Calls

The shell owns the account's calls, so each call has one owner of its media. The exception is a call that a server page
shows itself through its own transitions, which is its app window's
([Qvt-Client](Qvt-Client.md#calls-on-a-page-of-your-own)).

- It rings: a native notification whenever the main window is not focused or is hidden (the host tells the page,
  `bridge::tell_focus`), with sound and no gesture first (CEF's `--autoplay-policy=no-user-gesture-required`).
- It shows a call (the ring bar, the LiveCall window, Calls/Call) from a room, the Dialer, a notification or a
  `tel:`/`sip:` link; a second number fills the Dialer already shown. The camera and microphone are granted as to the
  app windows, and an encrypted call's keys go over the shell's crypto device, its SFrame worker the one the CSP allows.
- An app window rings silently. Its Answer, Join and Return open the call in the shell (`open_in_shell`), and it never
  ends the shell's call. A plain call started there is created there, for no tab, and joined in the shell with that
  leg; an encrypted room's call opens the room in the shell (`moqui.callKeys.prepare` refuses with `elsewhere`).
- Offline, a call's screen and the Dialer say they need a connection, and read again when it is back. Switching account
  or signing out in a call asks first and leaves it.
- A call started or answered in the shell shows in the side panel at the right of the screen it is on (a window 1024 px
  wide or more; narrower, the call's screen takes the window), with Open full size for Calls/Call. Picture in picture is
  a Document Picture-in-Picture window where the shell's Chromium gives one (not checked in the shell yet), else the
  small LiveCall window, and Move to this device takes a
  call from the phone or a browser into the shell, and back from there (plans/archive/Comms-Messaging.md §8.3 items 2, 4 and 6;
  [WebRTC, The call's flow](../interfaces/WebRTC.md#the-calls-flow)).

### Call controls

While you are in a call and the app's window is not in front, a small window stays on top of the other applications
with the call's name, its time, who is speaking, the microphone (Mute or Unmute, or Hold to talk with push-to-talk)
and Leave; clicking the name brings the call's window back. It goes when the app's window is in front again; closed,
it stays away until you have been back in the app. `Ctrl+Alt+Shift+M` (`⌘⌥⇧M` on a Mac), with any application in
front, mutes and unmutes the call, or with push-to-talk talks while you hold it. The call reports its state to the
app (`call_state`, `call_status`); the window and the key only ask the call's page to do what its own buttons do
(`src/tools/call.rs`, [Autofill-Tools §3.9](../../plans/archive/Autofill-Tools.md#39-calls-the-mini-controls-and-push-to-talk)).

### Screen share

A call's Share the screen works in the node's window, the shell and an app window (`src/capture.rs`); the page is
the same as in a browser ([Comms, Boards and the stage](../tools/Comms.md)).

- **Linux and Windows** are CEF's Chrome style: `getDisplayMedia` shows Chromium's own picker (screens, windows and,
  in the node's window, the tab). The app's permission handler leaves the request to it for the app's own pages and
  refuses it to any other (`bridge::on_permission`, `capture::answer`). On Wayland the picker is the desktop portal's
  (PipeWire).
- **macOS** is always Alloy style (tauri-runtime-cef gives a native parent no other), which has no picker and refuses
  desktop capture. The page shows the app's list instead (`moquiDesktop.captureSources`: the displays, and the other
  applications' windows on screen, by CoreGraphics), and asks for the one picked by its desktop media id
  (`getUserMedia` with `chromeMediaSource: "desktop"`, `screen:<display>:0` or `window:<window>:0`). `captureChoose`
  takes the pick; the patched runtime (`patches/tauri-runtime-cef`) grants the next desktop-only request of that window
  within 15 seconds, once. The first share asks for the screen-recording permission (System Settings, Privacy &
  Security); there is no Info.plist key or entitlement for it outside the sandbox.
- **The overlay.** While a window or screen (not the call's own tab) is shared, a transparent, click-through window
  above the others covers it and draws the call's ink (`capture_overlay`, `capture_ink`, `splash/overlay.html`), so the
  strokes are in the picture the others see and in a recording. It needs the place: the macOS picker knows the source's
  bounds; on Windows and X11, whose picker says only that a screen is shared, it covers the monitor when there is one.
  On Wayland, which gives an app window no place and no keep-above, there is no overlay, and the strokes show on the
  presenter's small view of the share.
- A window kept out of screen capture (`secureScreen`, a view-once photo open) is black in a share, as the OS keeps it.

**A picture of the page for Assist.** Assist sees the page in the app's window as it is, with unsaved input and open dialogs
([Assist, Pictures taken in the user's browser](../ai/Assist.md#pictures-taken-in-the-users-browser)).
`moquiDesktop.capturePage(clip)` (`bridge::capture_page`) gives the page that asks a PNG of its own webview, whole or a part, by
the DevTools protocol, with no prompt. It has no way to name another page, window or screen. The page is covered first as in
the server's pictures (`js/WebrootAssistCover.js`). While any reason holds the window's screen protection there is no picture. Share this tab with Assist uses it
too, with no picker, and the user sees the picture before it is attached.

The live checks for each OS are in [Testing-Needed](../../plans/Testing-Needed.md#desktop-and-mobile-apps).

## Live location

A live location share started in Maps (plans/archive/Location-Sharing.md §3.4, [Maps, Live location](../tools/Maps.md#live-location))
is sent from the desktop as from a browser: Browse's own `watchPosition` while its window is open, and nothing once it
closes (the share stays on and goes stale; the desktop has no background sender and no `moquiDesktop.location`). Its
requests carry the account's device key, so a share started here is bound to this computer, and Send from here takes
one over from another device. Its reports carry the share's audience version the page read; on a change (409
`AUDIENCE_CHANGED`) the page reads the shares again and goes on with the new version, shown in its banner: it is
read again, not confirmed as the phone's own dialog confirms it. A server's page gets `Permissions-Policy`
`geolocation=(self)` (`moqui_client_tauri::scheme::PAGE_PERMISSIONS_POLICY`), which lets Browse, the window's own
document, ask and keeps a frame of another origin from it. The permission is left to CEF (`bridge::on_permission` answers the camera, the
microphone and screen capture only): Chrome style (Linux, Windows) asks the person with Chromium's prompt; macOS's Alloy
style takes it. Whether a position comes is Chromium's location providers' and is not yet tried on a built app: Linux's
network provider wants a Google API key CEF builds lack, and macOS wants a location entitlement and purpose text the app
does not declare ([proofs](../security/proofs/clients/README.md), MASVS-PRIVACY-1); with none, Browse says the browser
gave no location and the share goes stale.

## Reaching the server on the LAN

The commonest outage is the provider down with the local network up (plans/archive/Chat-Mesh.md §4.8). The app then
reaches its server on a local address, with everything working as online; the browser and the PWA have no part, as a
page cannot pin a key.

- **What the account learns.** The client config (`/qapps/clientConfig`, `server.features.lan`, given only to a
  request signed in by a device key) gives the pins of the keys the server presents on a local address (SHA-256 of the
  SubjectPublicKeyInfo of its `edge@link-key`, one for each member of a cluster) and its local addresses (`client-lan@addresses`, then its interfaces'
  own when that is set or DNS-SD is on). The app takes them at sign-in and at each answer of the client config over the
  public name, which WebPKI checks; an account added before this was built learns them at its next online sync. Over a
  local address only the addresses are taken, never a pin. The account keeps exactly the pins of the last list
  (`lan.pins`; the nodes behind a load balancer may each answer with their own key), and each is good for 30 days
  after the server last named it: an app that did not reach the public name for longer uses that name alone until it
  answers again. From a server that names its own pin and no list the pin is added to those still good. New pins leave
  the remembered addresses alone. An account with no good pin never uses a local
  address. Each account in `accounts.json` keeps `pins` with `pinDates`, `localAddresses` (entered by the user, for a
  routed network with no multicast; `Client::set_local_addresses`), `serverLocal` (announced), `meshLocal` (said by the
  server's radio since then; only addresses of the private, link-local and unique local ranges are tried) and
  `rememberedLocal` (those that answered with a pinned key, the last first), all absent in a file of an earlier app. A
  client config with no `lan` at all, or with an empty list, changes no pin; the server answers an app `lan: {}` when
  its path is off, and the pins are dropped. Giving the
  addresses to device keys alone keeps them out of the browsers' and other clients' answers, but it is not access
  control: anyone with a password can sign in an app and get a device key, and the pin is a public key's digest.
- **Ending a key.** After a copy of a server's `edge@link-key` may have got out, replace the key
  ([Run-Deploy](../Run-Deploy.md#settings-and-the-environment)) and restart the server, each node with a key of its own
  that is concerned. The next client config each app gets over the public name lists the new pin and no longer the old
  one, which ends the old key for it: an app left open asks for it once a day, and within a minute after its connection
  comes back after a break. An app that does not come online ends the key by itself 30 days after its last one. In a cluster, a member's
  key stays listed for a while after the member went (ten of the cluster's liveness windows after it was last heard), so
  the old key of a member that was replaced goes from the list, and from the apps, only after that.
  For a single lost device sign the device out instead: its own key is what the server takes.
- **The order.** A request and a socket go to the configured address first. On a failure to connect (no answer, a
  name that does not resolve, a TLS failure; not an HTTP error) the app scans the local addresses: the remembered ones,
  then those entered, then those announced, probed a quarter second apart (the earlier win when several answer), and
  last the first eight that a 1.5-second DNS-SD browse for `_moqui._tcp` finds with a pinned fingerprint. A probe is a
  TLS handshake by IP with the ALPN `moqui-lan/1` beside `http/1.1`, 3 seconds to connect, the key checked against the
  pins; one scan runs for a server at a time, and the requests that fail meanwhile wait for its result. The request
  then goes to the address found, keeping the server's configured name in its `Host` header. A key that does not match
  is refused as an unreachable address and never remembered. After a scan found nothing the local addresses wait 15
  seconds from that scan, whatever requests come meanwhile, before they are scanned again.
- **Staying and going back.** The address that answered is used from then on and remembered. While on it the app
  checks the configured address every minute on a thread of its own (a TLS handshake the OS trust store takes, within
  3 seconds, so a captive portal does not count), and the next request goes back to it once it answers.
- **On the server.** The same HTTPS listener presents the link key for `moqui-lan/1` and its own certificate to
  everyone else; the connection is a direct one, so its guard, sign-in throttle and rate limits are the server's own,
  with no edge node in front. `client-lan@enabled` turns the path off, and `client-lan@discovery` the DNS-SD
  responder, which is off by default in production and on a dev instance kept on its own machine
  ([Run-Deploy](../Run-Deploy.md#settings-and-the-environment)).
- **Shown.** An answer over the LAN carries `X-Moqui-Path: lan` from the host; `moqui.connection.lan` follows it, and
  the shell shows "On the local network" beside where it shows offline.
- **Entered by the user.** The account menu's Local network addresses (`moquiDesktop.lan`, the command `client_lan`)
  shows the addresses entered for the current account, one a line (`host:port` or `host`), beside those its server
  announced and those that answered before, and warns that none is used until the account has a pin. Saving them keeps
  them in `accounts.json` and ends the wait after a scan that found nothing, so the next request tries them. They are
  for a routed network that DNS-SD does not cross: another building, a site link, a community network.
- **Told by the mesh** (CM15). An account whose radio is linked is sent the server's local addresses over the mesh
  when they change (`Here: <host:port>, ...`, [Chat-Mesh](../interfaces/Chat-Mesh.md#an-apps-radio)); the app keeps
  them as the announced addresses of the accounts of that server with a pin (`Routes::heard_by_mesh`), and the next
  request scans them at once, without the 15 seconds' wait. The pin is checked on use as always.
- **Not covered.** Sign-in, the key's renewal, the vault's server calls and the phone's contacts sync go over the
  configured address only.

## The mesh radio

An account may have a mesh radio of its own, a path to its server when neither the internet nor the local network
reaches it (plans/archive/Chat-Mesh.md §4.7, CM9; the server's side is
[Chat-Mesh, An app's radio](../interfaces/Chat-Mesh.md#an-apps-radio)). The code is `moqui_client::mesh` (feature `mesh`
of moqui-client, in the desktop's default build; without it `mesh_off.rs` answers that there is no radio) and the
shell's account menu, Mesh radio.

- **The radio.** A MeshCore companion on a USB port (its serial path) or on the local network (a Wi-Fi companion's host
  and port, 5000), kept with the account in `accounts.json` (`radio: {kind, path, host, port, poll, pollSeconds}`). The
  app opens it while it runs, on a thread of its own, and opens it again after a loss (moqui-mesh's connection). It
  does not fetch the radio's waiting messages by itself: the thread does when the radio says some wait, and every 30
  seconds while "Check the radio for messages while the app runs" is on (the default, plan §4.7's polling); off, a
  message whose "waiting" push was lost waits until the next one. A Wi-Fi radio has no password: its host must be a
  loopback or private address or a local name (`.local`, `.lan`, `.home.arpa`, `.internal`, one with no dot), checked
  when it is saved and, resolved, at each connect (only its local addresses are tried), and the dialog says anyone on
  that network can use it. A radio is open only while its account is signed in here: signing out closes it and forgets
  the command key, and tells the user to unlink the radio in Settings › Chat › Mesh if they no longer use it.
- **Linking** (Link this radio, while the server can be reached over IP): the client config's `server.features.mesh`
  (the server's radios, the user's addresses and follows, the direct rooms' people with radios; a device key's request
  only) is read; unless the radio's key is the user's already, a link code (`/qapps/meshLinkCode`) goes from the radio to
  the server's radio as `link <code>`, after an advert so the server's radio has ours as a contact. The code goes over
  the mesh, not IP, on purpose: a radio's public key is in every advert it sends, so a key given over IP proves
  nothing, and linking that way would let anyone claim another person's radio (its messages posted as them, its owner
  locked out of linking it). Linking so needs the server's radio in range once. Then a command key
  (`/qapps/meshCommandKey`, `create#CommandKey`), kept in the key store (`<account>.mesh-command`) with its counter set
  back; it needs a sign-in with a second factor in the last hour, so without one the radio is linked with no key and
  the dialog says server commands from it need one. Last, the server's radio and the direct rooms' people are kept as
  favourite contacts of the radio (a direct message from a key that is not a contact cannot be read).
- **Sending.** A chat send the outbox could not send over IP (no answer from the configured address or the LAN) goes
  by the radio when the account's radio is connected and linked: text only, to the server's radio as the app's line
  `<room>~<ref> <text>` (the room's tag among the radio's follows, else `#<chatRoomId>`, which the server then follows;
  `<ref>` the first 10 hex digits of the SHA-256 of the operation's `clientRef`). The operation stays in the outbox,
  with how it went in its payload's `mesh` (`sent` once the server's radio acknowledged it, `acked` with the event's
  sequence once the server answered `~<ref> <eventSeq> <tag>`, `refused` with the server's reason); when IP returns it
  is sent as always and the server answers it as the message the line posted (`send#Message` finds the `mesh.<ref>`
  form of its `clientRef`), so it is one message. One that went by mesh holds up none of its room's later sends, which
  go by mesh too. A try that was not acknowledged is noted on the operation (`meshTry`: its tries, the first try's
  timestamp, which every later try sends again so the server and another app take it as one message, and when the next
  may go) and waits 30 seconds, then 2, 10 and 30 minutes, whatever the IP retries do; a background run leaves the
  mesh to the next run when less than 20 seconds of it are left. If the server's answer comes when the radio's
  acknowledgement did not, the operation is noted `acked` all the same. Not by mesh, with the reason as the operation's
  error: a message with files, a reply in a thread or to a message, mentions or formatting (only plain text goes), an
  end-to-end encrypted room's (not carried on the mesh), and a text past the line's limit.
- **Commands.** A send to the node's room (the follow tagged 0) is a command to the server: with a command key it ends
  with ` ~<counter>.<mac>` (plan §4.6), the counter kept in the account's store and rising.
- **Two apps and no server** (decided 2026-12-01). With no acknowledgement from the server's radio, a direct room's
  message goes to the other person's radio (their keys come in the client config's `peers`, only for a person who
  allowed radio-to-radio messages in Settings › Chat › Mesh), as `~<ref> <text>`: its
  operation is `peer` ("Sent by mesh to Bob, filed when the server can be reached"), and the other app keeps it as a
  message of the room "by mesh, not filed yet". When IP returns each files it (`/qapps/meshFile`,
  `file#DirectMessages`): the sender's operation is done once filed, the receiver's copy goes once filed; the server
  keeps one message, by its sender's key and the reference (or the sender timestamp and text). The sender's filing
  is posted as the sender, verified; the receiver's is posted as the receiver, "Bob reports Ann's mesh message: …",
  so no record says Ann wrote it on Bob's word, and is withdrawn when Ann's own filing comes. The room shows the mark
  (`content.mesh`): "By mesh, sent <time> by its sender's clock", and for a report that it is not confirmed.
- **Receiving.** What the server's radio sends the radio (a followed room's `<tag> <sender>: <text>`, the node's `0
  <answer>`) is kept in the store as a message of its room (`mesh_message`, source `server`), shown after the room's
  messages "By mesh" with its time (`moquiDesktop.outbox.mesh()`, WebrootChat `meshIn`), and replaced by its event at
  the next sync: an event written whose text holds the line's, or a read of the room's latest page from the server.
- **The composer** shows the mesh's limit while it is the path (offline, the radio connected and linked): the bytes of
  the message's text against 160 less its room and reference (147 to a tagged room; 24 less again in the node's
  room, for the command MAC), and in an encrypted room that it is not carried on the mesh.
- **Status.** The shell's header shows "By mesh" beside Offline while the radio is linked and connected, its tooltip
  the radio's battery and when the server's radio was last heard; "On the local network" stays the LAN's. The Mesh
  radio dialog shows the same, the radio's name and key, and whether it is linked and has a command key. It also says
  when a message to the radio was left out, and what to do: the radio did not give its contacts (`contactsError`), or
  two of them could have sent it (`sharedPrefixMs`). The phone's shell shows the same dialog.
- **Which path is down** (plan §4.8, CM15; `mesh::path_down`, the status's `down`). While neither the configured
  address nor a local one answers and the radio is linked and connected: the network, when the server's radio was
  heard in the last 10 minutes (the server is up and the network to it is down), else the server (no network reaches
  it and its radio has not been heard lately). The Offline chip's tooltip, the By mesh tooltip and the Mesh radio
  dialog say which.
- **Its position** (plan §4.11, CM16): Send my position as this radio's advert (off by default; the dialog says everyone
  on the mesh who hears the radio sees it) with a latitude and longitude entered, kept in the setting (`positionOut`,
  `latitudeE6`, `longitudeE6`, millionths of a degree). The radio's thread sets it on the radio with a flood advert once
  connected, and again only after a move of about 110 m and five minutes (`mesh::position`); while it is off, only a
  position this app set is cleared: the app keeps the position it last set (in the account's store, across a restart),
  and while the radio's advert still carries it the position is cleared and a flood advert says so, tried again each
  minute; a position another app set is left alone, and clearing cannot erase the copies other radios already keep of an
  earlier advert.
- **The radio's key** (plan §4.12): Keep its key on this computer exports the radio's private key into the key store
  (`<account>.mesh-radio`), offered and not forced, with what it means; Give this radio the kept key puts it into a
  replacement radio, so it keeps the address, once the user confirms it by the radio's name. A key goes only over USB
  or to a radio on this computer (TCP to a loopback address), as the server keeps its own radios' keys (CM8): anyone on
  a Wi-Fi radio's network could read it. Removing the account forgets both keys.
- **Not covered.** Bluetooth (the desktop has none, plan §7); a radio's own settings (region, name); the stock app's
  lines beside the app's (a person may still type lines to the server's radio from another app).

## Offline in the screens

From `moqui.connection`, inert on the web: offline is the host's own unreachable answer
(`X-Moqui-Offline: unreachable`) or no answer at all. The screens show queued, sending and failed messages and mail with
Retry and Discard, the Inbox's Outbox, the end of kept history, "needs a connection" on what only the server can do, a
shared device's hint of what is kept, and the sign-out's list of what is unsent.

**What the server did not take (MD5).** With a server at `clientApi` 4 the screens follow what the host's outbox takes
(`outbox.kinds()`), and show its conflict and refused states where they show what waits, each with Retry and Discard:

- **Chat:** a message's edit, deletion, reaction and poll vote go through the outbox when `kinds()` has them
  (`moqui.chat.queueChange`), offline too, so they no longer need a connection. Each shows under its message
  (`.m-chat-change`) as waiting, sending, held ("sign in again to send it") or not made with the server's reason, and
  the message shows the change when its answer (the host's `sent`, which names the room and message and which the page
  hears as `changed`) or its push brings it. A reaction shows at once, as before; toggled back while it still waits,
  it is dropped from the outbox (an encrypted room's too, which has no reaction event to take back yet), and a
  refused one discarded has its message read again from the store. A vote shows at once and the next one counts
  from it (several choices add up); a vote taken back, with no option, is asked of the server, and refused while a
  vote still waits. A chat send refused shows its error, as in MD4.
- **The changes feeds:** when a run changed the held messages of rooms (one read again or redacted, a room's events
  dropped) or a chat cursor's reset dropped them, the host tells the pages (`{kind: "rooms", rooms, reset}`, which
  `moqui.chat` hands on as `rooms`), and a room shown among them reads its messages again (up to 200), but those with
  a change of the page still waiting. A reconnect alone reads only what came after the last message shown.
- **Mail:** the Inbox's Outbox lists a thread change the server met changed ("Changed on the server: the thread shows
  its state there", with the server's reason) or refused ("Not made"), apart from the changes still waiting, which it
  counts; the list and the open thread are read again when one arrives, so the rows show the server's state. Retry
  sends the change anyway, but asks first when the same thread was changed again here since (a later change waiting,
  or one this page made), as the older one would land after it and undo it; Discard leaves the thread as the server
  has it. An internal message waiting is listed with the mail.
- **Compose:** a send whose draft changed elsewhere says "Changed elsewhere: your version is kept as a copy" in the
  Outbox, with Open the copy: Compose opened with `copyRef` reads the copy the host kept
  (`ironstone.compose.email.<copyRef>`, `moqui.drafts.fetch`), says it is the user's version kept as a copy, and saves
  it on the server as a new draft by that `clientRef`; the server's draft stays. Retry sends the user's version and the
  host deletes the copy; Discard keeps it, listed in the Outbox (Open, Delete) until it is opened or deleted (the
  list is read when the Inbox opens and when the sends in conflict change). A `copyRef` opens only such a copy: a
  `clientRef`, kept with its conflict and not yet on the server; anything else opens nothing and changes nothing, and a
  copy once on the server (kept here only for its files) is a draft, no longer a copy. A
  queued send of a server draft carries `baseStamp`, the `draftStamp` Compose last saw, so the conflict is found. An
  internal message offline waits in the outbox when `kinds().internalSend` is true, else it is kept as a draft as in MD4.

## The release check

The app compares its version with the latest `v*` tag of the release repository (`moqui_client::release_check`,
[Release-Checks §2.3](../../plans/Release-Checks.md#23-in-the-apps)): once a day while it runs and at a start after a
day away, unless the tray's "Check for updates daily" is off, and whenever the tray's "Check for updates…" is chosen. It
is git's own `ls-refs` request for `refs/tags/v`, carrying nothing of the user ([Privacy](../Privacy.md)). A newer
release is notified once, and the tray item becomes "MR Moqui <version> is available…", which opens the release's page;
with an update feed, the feed is asked next and the item installs the update (`src/updates.rs`): the AppImage and the
macOS app. An app installed from a Flatpak, a `.deb` or an `.rpm` opens the release page instead, whatever feed it was built with, and
you install the new package with Flatpak or the system's own tools. As a client, the account menu's Updates
(`moquiDesktop.release`, the command `client_release`) shows the app's version, the latest release and the last check,
with the daily switch, Check now and the release page. A build of another's names its own repository with
`MOQUI_RELEASE_REPO` at build time, or turns the check off with an empty value, as in an app with an id of
its own that names none.

## Notifications

The desktop app gets the chat over the account's `/notws` while it runs, so its notifications are the page's, not
pushes ([plans/archive/Comms-Messaging.md §7.5](../../plans/archive/Comms-Messaging.md)). A phone's are its pushes (rule 7): its page
leaves them alone (`pushDelivers`) and only tells the host which room shows (`roomShown`).

- **Which messages trigger a notification.** The desktop follows the room's All, Mentions or None setting from
  `/chatUnread` (`levelMap`) and listens for the user's room settings changes. A newly joined room uses
  `CHAT_NOTIFY_DEFAULT` until the desktop refreshes its counts. Mentions includes a direct mention, a reply to the
  user's message, and a reply in a thread the user started or participated in. The room socket marks a qualifying
  reply for its recipient. A muted room follows Mentions. Missed calls and voicemail notify at either All or Mentions.
  Do not disturb and an open room in a visible window (`windowSeen`) suppress the alert. For an encrypted room or a
  user with previews off (`CHAT_NOTIFY_PREVIEW`), the notification omits the message text. A group notification uses
  the room name from `roomNameMap` as its title and puts the sender before any preview.
- **One per room of an account.** `notify` takes a `tag` (`chat-<room>`); the host makes the notification's id of it and
  the current account, so a room's next message replaces it (the earlier one is closed first where the platform can:
  Linux and the BSDs), another account's room of the same id is another, and a read of the room, here or on another
  device, removes it (`notifyClear`, on a node's pages too). Its `link` opens the room at the message.
- **Missed messages.** At the start, when the socket comes back and when do not disturb ends (after the user's own
  status is read), the rooms whose unread count went up since the app last showed them get one notification each ("3
  new messages", the room's name the title), at most five, else one summary. What was shown, live or so, is kept per
  account (its storage scope) and user in local storage, so a restart does not show it again.
- **The notification check** (account menu, "Notifications on this device"): whether notifications are allowed and
  that the socket brings messages; "Send a test notification" shows one from the app itself (`push_test`) and the time
  it took. A phone's check is the server's full push path ([Mobile-Client](Mobile-Client.md#chat-notifications)).

## Known gaps

- Device-dependent features refuse with `elsewhere` in app windows (My devices' actions, the key backup, verification);
  the shell's bundled My devices has them.
- The pages' queue of scoped storage to clear is in memory, so a page that closes before it runs leaves it to the next
  one.
- Send later (Send's arrow or a right click; plans/archive/Comms-Messaging.md phase 15) needs a connection: a scheduled message
  is not an outbox operation. An encrypted room's scheduled message, which the device holds, goes only while a Chat
  window of the account is open, and when one next opens if none was (sent late).
- Invite links, join requests and text members (plans/archive/Comms-Messaging.md phases 17 and 18; `js/WebrootChatJoin.js`,
  loaded by the shell's `index.html`) need a connection: their dialogs read the server, and nothing of them is kept.
- A reply or forward built offline quotes with English labels and English day and month names, not in the user's
  language as the server does (its date is in the user's time zone, the kept client config's). The kept client config
  has the user's `locale` and `labels` but not the quote's labels nor the date's names: the server would publish them
  (webroot's `QvtConfig.js` or `get#ComposeData`) for `offline.rs` `quote_of` to use.
- MD5: a queued message change is not shown in the stored rows until its push or the feed brings it (the screen
  shows it as waiting). Compose's saves while online send no `baseStamp`, so a draft edited online in two places is
  the last save's; only a queued send carries it. A chat message's files are uploaded by the page before it is queued,
  not in chunks by the host ([Mobile-Desktop §6](../../plans/archive/Mobile-Desktop.md#6-offline-behavior-and-data-ownership)).

## Tests

All of these are framework tests in the regression suite ([the two suites](../Build-Test.md#the-two-suites)): run those of
what you touched while working on the client and before a commit.

- `cargo test -p moqui-client --lib mesh`: the mesh radio on fake radios (moqui-mesh's fake mesh, the server's radio
  played by the test): a send with no IP by mesh and one event once IP returns, what is not carried and the limit, a
  followed room's lines kept and replaced at the sync, two apps with no server filed once, polling, the command MAC and
  its counter, linking by a code from the radio with and without a command key, the radio's key kept and given back.
  The acceptance test `cargo test -p moqui-host --test it mesh_outbox -- --ignored` (in `cargo test-slow`) runs the outbox over a fake radio
  against a real server.
- `cargo test -p moqui-client`: accounts, keys, sign-in, proxy, sockets, the store, the conf and the map packages
  (`packages::tests`: ranges, resume, checksums, the manifest's bounds, the wipe, the caps, a 409; `packages::addresses`:
  a package's addresses matched as the server matches them), a saved place's outbox item (`sync::flush`), a library
  staged by its part (`assets`);
  `scripts/check-android.sh` for the Android build.
- `cd crates/moqui-desktop && cargo test`: the schemes, offline answers, pushes, the
  mirror, modes, the outbox and flusher, windows.
- `cargo test -p moqui-client --lib speech` (its tests turn the `speech` feature on, so `./moq test-clients client` runs
  them): speech on the device with fake model scripts on the real engine (the catalog's speech models offered,
  dictation, reading aloud in a voice, a download checked, cancelled and removed, not while in use, the shutdown), the
  download's redirects and idle timeout against a local TLS server, and the gateway's bearer (`proxy::tests`); with
  `-- --ignored --nocapture` and the real models in `runtime/models`, one dictation and one read-aloud timed. `./moq test-clients tauri` runs the commands'
  tests with and without the feature. `moqui test-client webroot --spec WebrootSpeech`: `moqui.speech`'s order of
  choice, a server refusal passed by, the recording sent to the device and to the gateway, and a long text read in
  pieces, and a silent recording kept from the model.
- `moqui test-client webroot --offline`: MoquiLib's drafts and connection, WebrootChat's host outbox and import, its
  notification rules and missed rooms; m-map's package mode (`WebrootMap`) and the offline Maps screen with the shell's
  Maps entry (`ShellMapsOffline`).
- `moqui test-client basic-comms --offline`: MD5's states in the shell (`ShellSync`: a lost answer then a retry, a
  duplicate push, a reconnect after a feed reset, a thread change's and a send's conflict with the copy opened, a
  refusal with Retry and Discard, a revoked key mid-queue) and the notification check's rows, fix and test time.
- `moqui test basic-comms`: Compose by `clientRef` (`BasicCommsComposeRef`); the mail change cursor, requests once by
  `clientRef`, conflicts, chunked uploads and their clean-up (`BasicCommsSync`); `cargo test -p moqui-mail`: a sync's
  arrivals, flag scan and expunges on the change cursor.
- The checks on installed apps are in [Mobile-Desktop-Exit-Checks](../../plans/Mobile-Desktop-Exit-Checks.md).
