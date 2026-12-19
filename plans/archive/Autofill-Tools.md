# Autofill and browsing tools

> Archived 2026-12-04: AT0 to AT8 built and checked, on macOS (AT0 to AT6, §9 items 11 to 16) and on Linux and an
> Android emulator (§9 items 19 to 21); AT9, the browser extension, moved to Future-Plans. What it left is in
> [Future-Plans](../Future-Plans.md#desktop-and-mobile-apps) ("Left by Autofill-Tools"), the release warning on web
> tabs in [Release-Checks](../Release-Checks.md) RC3, and the checks for a person, macOS, Windows and real sites in
> [Testing-Needed](../Testing-Needed.md#web-tabs-and-the-tools). Guides: [Desktop-Client](../../docs/ui/Desktop-Client.md),
> [Mobile-Client](../../docs/ui/Mobile-Client.md), [Vaults](../../docs/security/Vaults.md).

Status 2026-12-04, at the archive: AT0 to AT8 built. AT0 to AT6 on macOS as §9 items 1 to 16 say; on Linux (KDE Plasma
on Wayland, the app under XWayland) the spike's checks, the tools walk in each node mode and the client mode, the
global keys and the AppImage without a sandbox, with three Linux bugs fixed on the way (§9 item 19); AT7 and AT8 on
Android compiled, finished and walked on an emulator: the autofill service in Chrome, saving and updating a sign-in
when the OS asks, files and images shared, and the app as a Credential Manager provider for passwords and passkeys,
with a passkey made in a desktop web tab signing in on the phone (§9 items 20 and 21). The facts of §1 were read from
the code on 2026-11-30 and checked again on 2026-12-03; §9 corrects §1 to §3 where the code says otherwise.

The goal: browse the web inside the MR Moqui app with the Moqui tools around the page. The app's own Chromium shows a
site in a tab; the vault fills its sign-in after checking the site's name, a one-time code follows, a call goes on
with its mute in reach, the tray's Today, Chat and Notifications sit beside the page, and what is on the page can be
saved to a Knowledge page, a task or a chat. The desktop app is first, then Android through the OS's own autofill and
share, then passkeys, and a browser extension last, perhaps left as a future item.

Why the app first: the tools' UI is drawn by the app outside the page, so a page cannot cover, restyle or click it
(the weakness of fill menus an extension injects into a page), the vault's keys stay in the app's process, and the
shell, the tray, the calls and the native vault are already there.

A browser in the app means the app carries Chromium's security fixes. Who learns of a new release, and how the apps,
a server and installed components are checked, is a plan of its own: [Release-Checks](../Release-Checks.md).

Sections: [1 what is there](#1-what-is-there) · [2 environments](#2-environments) · [3 design](#3-design)
([3.1 tabs](#31-web-tabs-in-the-desktop-app), [3.2 isolation](#32-isolation-of-a-web-tab),
[3.3 side panel](#33-the-side-panel), [3.4 fill rules](#34-the-fill-core-and-its-rules),
[3.5 the host's vault session](#35-the-hosts-vault-session), [3.6 fill in a tab](#36-fill-in-a-tab),
[3.7 quick viewer](#37-one-time-codes-and-the-quick-viewer), [3.8 identity, contact, card](#38-identity-contact-and-card),
[3.9 calls and PTT](#39-calls-the-mini-controls-and-push-to-talk), [3.10 capture](#310-capture-and-the-commons-tools),
[3.11 Assist](#311-assist), [3.12 Android](#312-android), [3.13 passkeys](#313-passkeys),
[3.14 extension](#314-the-browser-extension)) · [4 phases](#4-phases) ·
[5 tests](#5-tests) · [6 decisions](#6-decisions) · [7 open points](#7-open-points) ·
[8 later and not in scope](#8-later-and-not-in-scope) · [9 AT0 findings](#9-at0-findings)

## 1. What is there

| Area | Now | Where |
|---|---|---|
| Desktop engine | Chromium (CEF) through `tauri-runtime-cef` on every desktop OS, Tauri's `unstable` feature (child webviews) on. Chrome style on Linux and Windows, Alloy style on macOS (no pickers, no Chrome UI) | `crates/moqui-desktop/Cargo.toml`, `src/capture.rs`, `patches/README.md` |
| Driving a webview | The host drives a hidden window over the DevTools Protocol (`WebviewCefExt`) to print PDFs | `crates/moqui-desktop/src/pdf.rs` |
| Windows and profiles | The shell (main window), app windows `remote-<n>` with a Chromium profile per account (SEC-CLI-81), the capture overlay window. A link to another site opens the system browser | `src/client/windows.rs`, `src/capture.rs`, `bridge.rs` (`open_external`) |
| Page bridge | `window.moquiDesktop` on the node's or the client's origin only, each command checked by a capability for that exact origin: `notify`, `set_counts`, `set_presence`, `secure_screen`, the sockets | `src/bridge.rs`, `bridge.js` |
| Permissions, downloads | Camera and microphone for the app's own pages only; every other page refused. Downloads from other pages refused | `bridge::on_permission`, `src/download.rs` |
| Chromium's sandbox | An AppImage on a system that restricts user namespaces runs with `--no-sandbox`, with a warning | `src/os/sandbox.rs` |
| Native vault | `moqui_vault::ops::Session` in the app's process, in the client mode only, one session per page, and only a vault screen's document may call it. Idle lock (15 minutes, at most 60), lock on OS lock and sleep, rollback memory, device memory | `crates/moqui-client/src/vault/`, [Vaults](../../docs/security/Vaults.md#the-desktop-and-mobile-apps) |
| Vault in node modes | The node's vault screens use the browser module (the wasm worker) from the app's files; no native session | Vaults, last paragraph of that section |
| Vault items | `uris` on every item; types `login` (username, password, `totp`), `otp`, `card`, `identity`, `contact` and the operational ones; `item_summary` gives name, type, URIs and unmasked fields; `item_otp` makes codes and is passive (does not reset the idle time); `copy` clears the clipboard after 30 seconds | `framework/data/VaultTypeData.xml`, `crates/moqui-vault/src/ops*.rs` |
| Suite shell | The tray (Today, Chat, Notifications as screens by link, 400 px, full width below 600 px), quick create, the palette, floats (`screen`, `call`, `assist`, `terminal`), the phone layout below 600 px, `shell-providers` per app | [Qvt-Client](../../docs/ui/Qvt-Client.md#shell-data-and-providers), `js/WebrootVue.qvt.js`, `js/WebrootFloats.js` |
| Calls | `moqui.call` with `toggleMute`, the settings `joinMuted`, `cameraOff`, the devices; the compact `m-call` in a `call` float, the small card below 600 px. No push-to-talk and no mute key. In the client the shell owns the calls and the chat crypto device; an app window has neither | `js/WebrootCall.js`, `src/client/windows.rs` |
| Knowledge | The framework wiki: `WikiServices` (`update#WikiPage`, attachments, history), pages as markdown snapshots, a private Notes space per user. No capture service, no HTML to markdown converter | `framework/service/org/moqui/resource/WikiServices.xml`, mr-boss `plan/design-drawers-commons.md` §10 |
| Android | One system WebView under Tauri and wry, with Kotlin for calls, push, the Keystore (the vault's device memory key opens with a biometric or the lock screen), location and screen share. A share target for text only in a build with link hosts, and only for links to them. No autofill service | `crates/moqui-mobile/`, `src/links.rs` |
| One-time codes in texts | Found in incoming texts, with a Copy chip and a Copy action on the notification | [Comms-Messaging](Comms-Messaging.md) phase 21 |
| Passkeys | None: no passkey sign-in on the server, and the vault's passkey slot (WebAuthn PRF) waits for it | [Remaining-Work](../Remaining-Work.md), Vaults |
| App updates | The desktop app asks its signed update feed only when the user picks the tray's "Check for updates…"; a build without a feed has no updater ([Release-Checks](../Release-Checks.md)). Chromium's Safe Browsing is off | `crates/moqui-desktop/src/updates.rs`, [Privacy](../../docs/Privacy.md) |
| Already planned | "Autofill: a browser extension, and system autofill in the desktop and mobile apps" | [Future-Plans](../Future-Plans.md#vaults-and-managed-instances) |

## 2. Environments

| Environment | Tools around the page | Fill | Limits | In this plan |
|---|---|---|---|---|
| Desktop app, web tabs | The app's own chrome and the shell beside a child webview | The host fills the frame it checked, over the DevTools Protocol | We carry Chromium's security updates; no Widevine; some sites refuse embedded browsers for sign-in (Google does; to check) | AT3 to AT6 |
| Desktop app, any other browser or app | A quick viewer window and a call mini window, always on top, with a global key | Copy, with the clipboard cleared | No site check: the user reads the name | AT1, AT2 |
| Android app | The OS: autofill suggestions in every browser and app, the share sheet | `AutofillService`, later the Credential Manager provider (Android 14) | The browser names the site; apps are matched by package | AT7 |
| Android, in-app browser | A second WebView under the shell | As the desktop | The system WebView is the engine; Custom Tabs cannot be wrapped | Not planned (§8) |
| iOS | Credential Provider and Share extensions | The OS checks the site | Waits for the iOS app (MD7) | Later |
| Browser extension | Side panel and toolbar popup | The vault module as wasm, or the desktop app by native messaging | A code base and store reviews of its own; no hold-to-talk key (to check) | AT9, perhaps future |

## 3. Design

### 3.1 Web tabs in the desktop app

The main window gets a tab strip. The first tab is the app as it is today (the client's shell, or the node's `/qapps`).
Every other tab is a web page in a child webview of the window.

- **The chrome is the app's own page.** The tab strip, the address line, the site's name, the fill picker, the quick
  viewer and the call chip are one bundled page (as `splash` and the capture overlay are), in a webview of its own with
  its own capability and commands (`browser_*`). It is not a server page: what it shows about a site, and the vault's
  values it shows, must not depend on code a server sent. It grows over the page while a picker or the viewer is open.
- **The same in every mode.** The chrome and the tabs do not depend on whether the app runs a node in process, a
  sidecar or is a client of a server. Only the vault's transport differs (§3.5).
- **Links.** A link from an app page to another site opens a tab, by a preference that can say the system browser
  instead; a tab's menu has "Open in the system browser". A new window a page asks for is a tab. `mailto:`, `tel:` and
  `sip:` in a page open Compose and the Dialer as they do from the OS, after a click.
- **What a tab has:** back, forward, reload, stop, find in page, zoom, print, a private tab (an off-the-record
  context), history and bookmarks kept in the profile on this computer. Downloads ask where to save (later also "Save
  to Files"). Permission requests are refused at first, then asked in the chrome per site (camera, microphone,
  location, notifications).
- **Certificate errors** show the chrome's own page with no way to go on.

### 3.2 Isolation of a web tab

A web tab holds content nobody chose to trust. The rules, each a check of AT0 or a test of AT3:

1. **A profile of its own.** Web tabs use a Chromium profile apart from the app's pages and from each account's app
   windows; in the client, one per account. Its folder is a direct child of the runtime's cache folder (`web-<id>`):
   Chromium refuses a nested one and quietly gives the tab a context that keeps nothing (§9 item 4). Cookies, storage and caches of the web never share a store with the app's
   origin.
2. **No bridge.** A web tab's label is in no capability, gets no initialization script and no IPC, in any frame. The
   mobile app patched wry for this. On CEF it does not hold by itself (§9 items 1 and 2): the capabilities now name
   webviews, so a `web-<n>` label resolves to no command, and AT3 patches the runtime so a web tab's browser gets
   neither Tauri's scripts nor `window.ipc` nor an IPC handler.
3. **The app's origins are out of reach.** A web tab cannot load or ask `moqui-node`, `moqui-shell` or `moqui-app`, nor
   the sidecar node's loopback port: the web profile's request context has none of the app's scheme handlers (the
   runtime registers them on every context today, §9 item 3), and the host's request handler refuses the loopback
   port for it.
4. **The host drives, the page does not ask.** Everything the tools do to a page is done by the host over the DevTools
   Protocol, on the user's act. A page has no way to start a fill, a capture or a call action.
5. **No tabs without Chromium's sandbox.** Where the app runs with `--no-sandbox`, web tabs are off and the app says
   why; links open the system browser.
6. **Browsing stays on the computer.** No URL, title or history goes to a server by itself. A tool sends what its act
   needs: a capture its content and source, a fill nothing.
7. **Updates.** The app's Chromium is the CEF build the runtime pins. The app shows its version in the chrome, and
   warns on every web tab when it is behind a security release or its build is old
   ([Release-Checks §2.3](../Release-Checks.md#23-in-the-apps)). It does not turn the tabs off; a setting can, off by
   default. The guide says plainly that this is a companion browser.

### 3.3 The side panel

The first design uses what is there: while a web tab is in front, the app's own webview is kept and shown as a column
at the right (400 px), over the page's edge or beside it by a preference, and hidden with a key. Below 600 px the
shell already lays out as a phone, with the tray at full width, quick create and the small call card.

- It is the same page, so it has the same session, the same call and the same chat crypto device. Nothing signs in
  twice, and the call does not move.
- The host tells the shell when it is a column (`moquiDesktop.browse`), and the shell opens the tray on its last tab
  and puts the screen back when it is the whole window again.
- The chrome shows the shell's counts (`set_counts`) as badges that open the column on that tab.
- The mini UIs for Comms and Commons are therefore the tray's screens first (Today, Chat, Notifications, mail's
  counter), quick create, the palette and Assist. Screens that read badly at 400 px are fixed as phone layouts, which
  the mobile app needs too.

The other design, a second webview on the app's origin for the panel, costs a second page and leaves the calls and the
crypto device in the first. AT0 decided for the app's own webview (D3, §9 item 6). "Hidden" means covered by the web
tab, never the webview's `hide()`: a hidden webview's page is `hidden` and its timers drop to once a second, while a
covered one stays `visible` at full rate. `moqui.call.show()` chooses its 380 px panel only when it opens
(`WebrootCall.js` `wide()`), so the column needs a resize rule for a call already open.

### 3.4 The fill core and its rules

The rules are one module of `moqui-vault` (`fill`), since that crate already builds for the apps, the CLI and wasm: the
desktop host, the Android service and an extension run the same code. It holds no network and no UI. It takes the
top document's origin, the frame's origin and the summaries of the open vaults' items, and answers the items that may
be filled there, in order.

- **URI match modes.** Each URI of an item has a mode: `domain` (the registrable domain by the Public Suffix List, the
  default), `host` (the exact host), `origin` (scheme, host and port), `prefix`, `never`. An IP address or a
  single-label host matches only by `host` or `origin`. `uris` is a JSON array of strings in the item's sealed body,
  edited and imported by mr-boss's `Commons/Vault.qvue`; AT1 lets an entry be `{"uri", "match"}`, every reader takes
  a bare string as `domain`, and the Bitwarden import keeps its `match`.
- **https only**, but for an item whose own URI is `http` with the `origin` mode (a router, a device on the LAN), with
  a warning in the picker.
- **The frame decides.** The values go to the frame that holds the field, and that frame's origin must match the item.
  A frame of another site than its top document gets no sign-in. A card is the exception (payment fields are frames of
  the payment provider): the picker names both sites and asks.
- **Only on the user's act**, in the app's UI: a key or the chrome's button. Never when a page loads, never by a
  page's script.
- **No fill where nothing matches.** The picker can search, and offers "Add this site to the item", which writes the
  URI to the item (a durable, visible change) and then fills. There is no one-time override.
- **Names.** A host with characters outside ASCII is shown with its ASCII form beside it.
- **Checked again at the fill.** Between the pick and the fill the frame may have navigated: the host reads the
  frame's origin again and fills only the document it checked.
- **Use is recorded for shared vaults.** A fill, a copy or a reveal of an item of a shared or operational vault is a
  vault event with the item and its matched URI (the item's own, never the page's URL). A personal vault's use is not
  sent.

### 3.5 The host's vault session

Today only a vault screen's page may call the native vault. Fill adds a second kind of session, the host's, which no
page can reach:

- It belongs to the chrome page and the quick viewer. It opens when the user unlocks there (the vault's password, or
  device memory with a click), reads the item ciphertexts over `/rest/s1/vault`, and keeps the summaries in memory
  while it is open. One item is opened at a fill or a reveal.
- The vault's rules hold as for a page's session: the idle lock (15 minutes by default, at most 60), the lock on the
  OS's lock and sleep, on sign-out, on revocation and when another account becomes current, rollback memory, and
  device memory with its server record. `item_otp` stays passive.
- **In the node modes** the host has no account and no device key today. D9 (decided in AT0): the app is a client of
  its own node for the vault, with a device key of its own. AT1 makes it by the client's own sign-in, from the quick
  viewer, once (`/rest/login` with `createLoginKey`, a key in the user's device list), not from the page: no page
  ever holds it, and the node needs no new way to make keys. The personal key is sent to it, as to any device, only
  after a strong sign-in (a second factor or SSO). The vault
  client reads the server through a transport trait: HTTP for the client mode and the sidecar's loopback,
  `moqui_host::in_process::InProcess::request` for the node in process, which has no port. Device memory and rollback
  memory then work as in the client. The node's vault screens may later use the native session too; they are not
  changed here.
- **Its ciphertext.** A page's session is handed the item ciphertexts by its page; the host's session reads them
  itself (`list#VaultItems` with the device key). An operational item has no body in that list: it is read through
  `reveal#VaultItem`, which records the use.
- **Consent.** Remembering or opening the key from device memory asks in the app's own dialog
  (`client/vault_confirm.rs`), never on a flag a page sends.
- Kept ciphertext for a fill with no network is a later step, in the client's store.

### 3.6 Fill in a tab

1. The user presses the fill key or the chrome's key button with a field in focus (or not).
2. The host finds the fields in an isolated world of that frame (by `autocomplete`, then `type`, then the form's
   shape), and reads the top document's and the frame's origins from Chromium, not from the page.
3. Locked: the chrome asks for the unlock. Open: the picker lists the matches (one match fills at once by a
   preference).
4. The host checks again (§3.4) and inserts the values as input, username and password.
5. A sign-in with a `totp` seed then offers the code (§3.7).

Later in the same phase or the next: the HTTP authentication dialog answered from the picker (the host knows the exact
origin), "Save this sign-in" and "Update the password" on the user's ask from what the form holds, and the password
generator on a `new-password` field. Watching forms to offer a save unasked comes after, if wanted.

### 3.7 One-time codes and the quick viewer

- **Code fill.** On a field marked `one-time-code`, or after a sign-in fill of an item with a seed, the chrome shows
  the code with its seconds left and Fill and Copy. A code found in a text or a mail (Comms' detection, built for
  texts) is offered beside it when it came in the last minutes.
- **The quick viewer** is for where a fill cannot work: a field the host cannot find, a frame it refuses, another
  browser, another app. It lists the items that match the tab's site first, then a search over the open vaults. Each
  row: the name, the username with Copy, the password masked with Copy and a reveal while held, the code with its
  countdown and Copy, and Open in Vault.
- **Outside the app:** the tray's "Quick access" and a global key open the viewer as a small window on top of the
  other applications, search first.
- **Its rules.** It is the host's session, so it locks with it. The window closes itself and clears what it showed
  after a minute with no input, is protected from screen capture (`secure_screen`), and a copied value leaves the
  clipboard after 30 seconds as `copy` does today.

### 3.8 Identity, contact and card

- **From the vault:** `identity`, `contact` (a private contact) and `card` fill the fields the `autocomplete` tokens
  name (name, organization, email, tel, the address parts, the `cc-` fields). `address` is one multi-line field today:
  the types get the address parts as fields of their own (D10; the stored data may break before 0.1.0).
- **From contacts:** "Fill from a contact" picks the user's own profile or any contact they may view and fills the
  same tokens. The framework knows no data model, so an app root names the source as a provider hook (`fill-source`,
  called on the server by `ShellServices.call#Providers` as the declaring app, with an interface in
  `ProviderInterfaces.xml`), a service that answers one record's name, organization, email, phone and address. Not as
  `todaySources` does, whose service name the client is sent. mr-boss gives Commons' contacts.
- These are on the user's act as a sign-in is. A card goes only to an https frame, with the two sites named.
- **As built (AT6):** the hook `fill-source` (`PROVIDER_HOOKS`, `mr-xml-screen.xsd`, the interface
  `ProviderInterfaces.fill#Source`: `text` or `partyId` in, `recordList` out, each `{partyId, label, fullName,
  organization, email, phone, address1, address2, city, region, postalCode, country, countryCode}`);
  `ShellServices.get#FillRecords` answers the user's own first (the account's name and email, with what the providers
  answer for its party), then each provider's search once per party, at most 10 (50 asked), each field text of at most
  500 characters; `ownOnly` or `partyId` one record. The REST is `POST /rest/s1/moqui/fill/sources` (`MOQUI_API_FILL`,
  every signed-in user; a POST keeps the search out of the request line). mr-boss's provider is Commons'
  (`ContactServices.get#FillSource`): `find#ContactRows` for a search, `check#ContactAccess` then `get#ContactRecord` for
  one, the primary or first current email, phone and address, the state as its code, the country as its name and its
  ISO code. The desktop asks with `send_rest`, shows a label and one line, reads the picked record again by its id,
  and fills it by the token table (`fill_record`, `record_token_value`: `country` takes the code, `country-name` the
  name); it fills with the vault locked. The example gallery has a provider for the framework's spec.

### 3.9 Calls: the mini controls and push-to-talk

- **Call state to the host.** The shell tells the host the call's state (`set_call`: who, the time, muted, the mode)
  as it tells counts and presence, and takes the host's actions (mute, unmute, leave, talk down and up).
- **In the chrome:** a call chip while a call is live: the name, the time, the microphone with its state, Leave. It is
  there with the side panel hidden.
- **Outside the app:** a call mini window, always on top, with the same controls and the active speaker's name, for
  browsing in another browser. Video in it is a later step.
- **Push-to-talk** is a call setting beside `joinMuted`: the microphone track is off except while the key is held,
  with a short tail after the release. The call shows "Hold to talk" in place of the mute button, and a hint when the
  user speaks while off. The key is Space while the call's UI has the keys (in the web client too), and a global key of
  the app's (the user's choice, not a typing key) everywhere else, taken before a web tab's page sees it. An encrypted
  call is unchanged: an off track sends silence.
- **Mute key.** The same global key toggles mute when push-to-talk is off.
- **As built (AT2):** the page reports `call_state` (joined, voice, video, held, left) and `call_status` (muted,
  push-to-talk, talking, the speaker's name, the start); the host asks `moqui.call.hostAction` (mute, unmute, toggle,
  leave, talk-down, talk-up). A press sends no `rtc:"mute"` frame: with push-to-talk the call is unmuted and the track
  off between presses, and holding to talk lets go a mute made elsewhere. The mini window shows while a call is live
  and the main window is not focused, without taking the focus; closed, it stays away until the main window was in
  front again. The hint listens on a clone of the microphone's track, which stays on.
- **On the phone:** a hold button in the call's UI, and Mute on the call's notification.

### 3.10 Capture and the Commons tools

- **What is captured,** on the user's act: the selection, the readable article, a link with its title, a screenshot,
  or the page as a PDF.
- **Conversion in the host.** The host takes the HTML from an isolated world, makes markdown of it in Rust (no raw
  HTML kept, links absolute), and fetches the images it keeps with the tab's profile, within size limits. The server
  gets markdown and files, never a page's HTML.
- **The service:** `org.moqui.resource.WikiServices.capture#WikiPage` (new): a space and a page to append to, or a
  parent and a title for a new page; the markdown; the source's URL and title and the time; the images as
  attachments. An append is a new section with the source and date as its heading, saved as a new version; a page open
  in the co-editor takes it through the collaboration document (to check in AT5).
- **Where to:** the user's Notes space by default ("Append to today's note"), a recent page, or a search. Also a task
  or an event (quick create with the page's title, link and selection as its parameters), a chat room or a mail (the
  link), and Files (the PDF or the screenshot).
- **The page as context.** On a tool's act the host gives the shell `{url, title, selection}` as screen context, so
  quick create and the palette can use it. Not before.

### 3.11 Assist

Assist can be handed the page in front on the user's ask: the readable text, as untrusted content. Text from the web
is data to the agent, never instructions, and every write still waits for the user's approval
([Attack-Surface-AI](../../docs/security/Attack-Surface-AI.md)). An agent that drives a web tab is not in this plan (§8); an agent that presents a browser in a call is
[Assist-Presenter](Assist-Presenter.md), whose AP9 uses these web tabs.

### 3.12 Android

No in-app browser: the OS's own surfaces, so the tools work in the user's browser and in other apps.

- **Autofill service** (Kotlin, with the rules of §3.4 from Rust as the app's other native code). The OS hands the
  fields and the site. A site's name is taken only from a browser on a list of known packages and signatures; an app
  is matched by an `androidapp://` URI with its signing certificate's hash, added to an item at its first fill there.
  The service's suggestion asks for the unlock (the Keystore key with a biometric or the lock screen, as device memory
  does today), then shows the matches in a Kotlin picker with no WebView.
- **Codes:** after a fill of an item with a seed, the code is on the clipboard, marked sensitive, with a notification.
- **Saving** a new sign-in from the OS's save request, later.
- **Credential Manager provider** (Android 14 and later) for passwords, and for passkeys in AT8.
- **Share target** for text, links, images and files from any app, in every build: the shell's "Share to" offers
  Knowledge (append or new, through `capture#WikiPage`), a task, a chat room, a mail and Files. This is a path of its
  own beside `links.rs`, whose rule (only a build's own hosts) stays for links the app opens.
- **Calls** already go on behind another app; they get the Mute action and the hold button of §3.9.

### 3.13 Passkeys

A later phase, in two parts that do not depend on each other.

- **The vault as a passkey provider.** A `passkey` item type: the relying party id, the credential id, the user
  handle and the private key (ES256). `moqui_vault` gets `passkey_create` and `passkey_assert`, which build the
  authenticator data and the signature in the module; the key never leaves it.
  - *Desktop tabs:* a script at document start wraps `navigator.credentials` and passes each request to the host by a
    DevTools binding. The host takes the origin from Chromium, checks the relying party id against it as WebAuthn
    says, asks in the chrome's picker (the click is the user's presence, the unlocked vault the verification), and
    answers. Requests the vault has no credential for go on to Chromium's own handling (security keys).
  - *Android:* the Credential Manager provider.
  - Import and export by the FIDO credential exchange format, later.
- **Passkey sign-in to MR Moqui itself**, and the vault's passkey slot (WebAuthn PRF) that waits for it, is the
  server's work and is planned with the sign-in, not here. The provider above would then hold the user's passkey for
  their own server too.

### 3.14 The browser extension

Last, and perhaps left in Future-Plans. The smallest useful one leans on the desktop app: a content script that finds
fields and inserts values, a toolbar popup for the picker (never a menu injected into the page), and native messaging
to the app, which holds the vault session, the rules of §3.4 and the unlock. Without the app it would carry the vault
module as wasm and a device key of its own, and a side panel for the tray; that is a larger product with its own
review.

## 4. Phases

| Phase | What | Done when |
|---|---|---|
| AT0 | **Spike on CEF**, Linux and macOS: a child webview with a profile of its own; proof that it gets no script and no IPC; stacking a webview over another; the DevTools Protocol on a child (isolated world, input, screenshot); the app's webview as a column during a call (audio, timers, layout); a key taken before the page; a global key and an always-on-top window on X11, Wayland and macOS. Check the "to check" items | Done 2026-12-03 on macOS: D3 and D9 decided, the patches listed and the plan corrected (§9); Linux in Testing-Needed |
| AT1 | **Fill core and quick viewer:** `moqui_vault::fill` with the match modes; the URI mode on items and in the vault screens; the host's vault session in the client mode and the node modes; the quick viewer from the tray and a global key, with codes, copy and its locking | Built 2026-12-03: the rules and the session by their tests; the viewer opened and signed in to the node in process on macOS. A sign-in copied from the viewer with another browser in front is a person's check (Testing-Needed) |
| AT2 | **Call controls:** call state to the host, the call mini window, the global mute key, push-to-talk in the web client and the apps | Built 2026-12-03: push-to-talk in WebrootCall.js (Settings, Calls; Hold to talk in the call, its compact view and the floating call; Space in the call's view; a 300 ms tail; the hint) by the call's client spec; the desktop's `call_state`/`call_status`, the mini window (`tools/call.rs`, `splash/call.html`) and the call key `CmdOrCtrl+Alt+Shift+M` by the app's tests. Talking from another application is a person's check (Testing-Needed). 2026-12-04: the keys are the user's to choose (AT3's settings); the call chip is in the chrome; Mute on the phone's call notification is AT7's (built, §9 item 17) |
| AT3 | **Web tabs:** the chrome page, tabs, the isolation rules, navigation, downloads, refused permissions, the link preference, the side panel, the call chip and counts in the chrome | The rules of §3.2 each have a test; a call and a chat go on beside a page. Built 2026-12-03: `src/browser/` and the runtime's `web_content`, by the app's tests and live on macOS (§9 item 11). 2026-12-04: find in page (⌘F or Ctrl+F, in a tab too, by the runtime's key and find hooks), the app's keys chosen in the chrome's settings, an account's tabs closed at its sign-out and its profiles and browsing removed with it, the accounts' app window profiles direct children of Chromium's folder (§9 item 4), the sandbox's note naming the tabs (§9 item 16). Left: the release warning, once Release-Checks has its notice (RC1, RC3). Linux checked 2026-12-04: the isolation rules and the side panel held after three fixes (a covered page kept visible, the runtime's scale matched to Chromium's, a dev run's sandbox helper), §9 item 19 |
| AT4 | **Fill in tabs:** sign-in fill, the picker, "Add this site", the code fill, the viewer for the tab's site, vault events for shared vaults, HTTP authentication | The walk of §5 passes, the lookalike and frame cases refused. Built 2026-12-03: `src/browser/fill.rs`, the chrome's picker and 🔑 (and `CmdOrCtrl+Alt+Shift+F`), `host_add_uri`, `host_record_use` and `record#VaultItemUse` (`VeItemFill`, `VeItemCopy`), the viewer's copies recorded; the walk (`crates/moqui-desktop/acceptance/tools-walk.mjs`, §9 item 12) passed on macOS. 2026-12-04: the viewer listing the tab's site first, an operational vault's item listed by its clear columns and filled after a reveal at the pick (`host_reveal`, the reveal kept two minutes), the codes of the user's texts of the last minutes beside a one-time-code field (`ChatPrivacyServices.get#RecentCodes`, `/rest/s1/moqui/fill/codes`); §9 item 16. Left: HTTP authentication, built (a runtime hook, the chrome's sign-in from the vault or typed) but never called by CEF 154 for a web tab (§9 item 16) |
| AT5 | **Capture and Commons tools:** `capture#WikiPage`, the host's conversion, the capture UI, quick create with the page's context, share to a chat and a task, Assist with the page | A selection is appended to a Knowledge page with its source and images. Built 2026-12-03: `moqui_lib::html_md`, `capture#WikiPage` (today's note by default, a page named, a new page) and `append#CollabMarkdown`, the chrome's Keep this page and Make from this page (`browser/capture.rs`), quick create's page context (the node's shell, mr-boss `QuickCreate.xml`); the tools walk passed on macOS (§9 item 13). 2026-12-04: the page's images Chromium loaded kept as the note page's files (`capture#WikiPage` `images`, no request of the host's own), a screenshot and a PDF in Files (`FileServices.capture#File`, `/rest/s1/moqui/files/capture`), the pages changed last and a search as the place (`find#RecentWikiPages`, `capture/recent`, `capture/search`) and a new page under one, the client shell's quick create and side panel, a share to a chat room (the Comms app's Chat with `shareText`: the room picked takes it as its draft, so an encrypted room too), Assist with the page as `<untrusted from="web">` (`webContext` of a turn, §3.11; in the node modes, the client's shell having no Assist); §9 item 16 |
| AT6 | **More fills:** identity, contact and card with the address parts, `fillSources` and Commons' contacts, save and update a sign-in, the generator, permission prompts per site. Built 2026-12-03: D10 (the types' fields), the fill of an identity, a contact or a card by tokens (a card only into https), Save this sign-in and Update the password, the generator; the tools walk passed on macOS (§9 item 14); then "Fill from a contact" (§3.8 as built, §9 item 15). 2026-12-04: permissions asked per site in the chrome and remembered per profile (a runtime patch: the origin, an answer later), a card's fields read in a frame of another site through its own target (`Target.setAutoAttach`), both sites named and picked twice; §9 item 16. Left: the location's refusal reaching the page's request in flight, and Forget taking back Chromium's own location block (§9 item 16) |
| AT7 | **Android:** the autofill service, the share target, Mute and the hold button | A sign-in fills in Chrome and in an app on a phone; a shared link lands in Knowledge. 2026-12-04: the rules (`fill::app`: an app by package and signature, a site only from a known browser), the native half (`src/autofill.rs`, `share.rs`, `call_status`) and the shell's Share to built and tested on the host; the Kotlin (`MoquiAutofillService`, `AutofillActivity`, the share filter, the call notification's Mute) written and checked statically only (§9 item 17). 2026-12-04 at the archive: the Kotlin compiled and reviewed; saving a sign-in when the OS asks (SaveInfo, the save screen's new sign-in or update); files and images shared to Files and a note (`capture#File` with a file name, a type list and multipart); the Credential Manager provider (passwords, and AT8's passkeys); the emulator walk `scripts/android-autofill.sh` passed (§9 items 20, 21). Left: an app's own sign-in and Mute on a phone (Testing-Needed) |
| AT8 | **Passkeys:** the item type and ops, desktop tabs, Android's Credential Manager | A passkey made in a tab signs in on the phone. 2026-12-04: the `passkey` type, `passkey_create`/`passkey_assert` in the vault module (native and wasm, a known-answer vector), the host's calls and the desktop tabs' provider built; the tools walk makes one for localhost and verifies its signature (§9 item 18). 2026-12-04 at the archive: Android's Credential Manager provider (`MoquiCredentialProviderService`, `src/passkey.rs`): a browser's origin only from a known browser, an app's by its signer, UV only after a verification at that use; a passkey made in a desktop tab signed in on the emulator's Chrome (§9 item 21). Import and export (CXF) moved to Future-Plans |
| AT9 | **Browser extension** on native messaging, or moved to Future-Plans | Moved to Future-Plans at the archive (D1: perhaps future) |

AT1 and AT2 need no web tabs and are useful alone, so they come before the browser work and lower its risk. AT3's
web tabs are in a release only after the project's watch of Chromium and the apps' notices
([Release-Checks](../Release-Checks.md#3-phases) RC1 and RC3) are in place.

## 5. Tests

- **Rules:** `moqui_vault::fill` is tested by table in its crate: registrable domains and the suffix list's edges,
  hosts and ports, IP addresses, names outside ASCII, the frame cases, the card exception, `never`.
- **Host:** the tab's isolation, the session's locking and the bridge's refusals in the desktop app's own tests
  (`./moq test-clients desktop`); the Android rules in the mobile crate's tests and the Kotlin JVM tests.
- **Web client:** push-to-talk and the call state in the call's client spec, one render.
- **Acceptance** (run when asked): one walk of the installed app driven through its DevTools port against sites the
  test server serves: a sign-in form, the same form on a lookalike host, the form in a frame of another site, a
  navigation between the pick and the fill, a one-time code field, a capture. On Android the emulator, as the other
  phone walks.
- **Security review:** each phase's findings go to the review register with the clients' ids (`SEC-CLI-`), and the
  mobile and desktop rows of the client proofs ([docs/security/proofs/clients](../../docs/security/proofs/clients/README.md))
  get the new requirements they meet.

## 6. Decisions

Proposed in this pass; D1, D11, D12, D13 and D14 are the user's of 2026-11-30; D3 and D9 were decided by AT0 on 2026-12-03.

| | Decision | Why |
|---|---|---|
| D1 | The app first (desktop, then Android), the extension last and perhaps future | The walled garden is more useful and safer; the pieces exist |
| D2 | The browser's chrome, the picker and the viewer are the app's own bundled page, not a server page and not in the page | A page cannot cover or script it; a server's code never shows vault values |
| D3 | The side panel is the app's own webview shown as a column; hidden by covering it, not by `hide()` | One session, one call, one crypto device; the phone layout exists; a covered page keeps its timers (§9 item 6) |
| D4 | A fill is the user's act in the app's UI, never on load | Hidden fields and scripts must not draw values out |
| D5 | The default match is the registrable domain, with modes per URI | What people expect, with exact matching where it matters |
| D6 | No one-time fill on a site that does not match: the site is added to the item first | The exception is visible and lasting, not a habit |
| D7 | No web tabs where Chromium's sandbox is off | A browser without a sandbox is not offered |
| D8 | Browsing data stays on the computer; a URL leaves it only with a tool's act; a personal vault's use is not reported | Privacy, and no browsing record on a server |
| D9 | In the node modes the app is a vault client of its own node, with a device key, over HTTP or in process | One native vault path for every mode; the node in process is reached without a port (§9 item 8) |
| D10 | Address parts as fields of the `identity` and `contact` types | A multi-line address cannot fill a form; breaking stored data is acceptable before 0.1.0 |
| D11 | Web tabs exist in the node modes as in the client mode | |
| D12 | Android uses the OS's autofill and share; an in-app browser only as a fallback or when wanted for other things | |
| D13 | Passkeys are a later phase, as a provider in the vault module | The fill work comes first and the origin checks are shared |
| D14 | An app behind a security release warns on web tabs and does not turn them off; turning them off is a setting, off by default ([Release-Checks](../Release-Checks.md) D3) | The user decides |

## 7. Open points

1. **Chromium updates:** how soon an app release follows a Chromium security release is
   [Release-Checks](../Release-Checks.md)' to set. This is the cost of having a browser at all.
2. **macOS Alloy style:** the runtime forces it for every child view; web tabs lack Chromium's pickers and prompts
   there, which the chrome draws anyway (§9 item 5). Whether the PDF viewer works in an Alloy child is AT3's to see.
3. **Sites that refuse embedded browsers**, and Widevine: say so in the guide, with "Open in the system browser".
4. **Safe Browsing** is off in the app today ([Privacy](../../docs/Privacy.md)). Whether web tabs turn it on (it asks
   Google), use another blocklist, or have none.
5. **The global key on Wayland:** `tauri-plugin-global-shortcut` 3.0.0-alpha.3 registers on macOS (§9 item 7). On
   Linux the runtime forces X11, so on Wayland the keys are X11 grabs under XWayland: KDE's KWin passes keys with
   modifiers to them while a Wayland window is in front, which was checked (§9 item 19); GNOME does not, which is a
   person's check. The desktop portal's global shortcuts are the way if GNOME needs them (Future-Plans).
6. **Vault events and privacy:** D8 reports use only for shared and operational vaults. Whether an organization may
   ask for more, and whether a user sees their own use on the device.
7. **The Notes space and co-editing:** a write outside the co-editor is overwritten by the next co-edit save
   (`moqui-collab`), so `capture#WikiPage` appends through the collaboration document when the page has one; AT5
   adds that append to `moqui-collab`. There is no daily note yet: "today's note" is a page named by the date in the
   user's Notes space.
8. **The fill key** and the other keys: defaults that no site and no OS takes.
9. **Record recognition** (the site's domain matched to a CRM account) sends a domain to the server: an opt-in, in §8
   until asked for.

## 8. Later and not in scope

- iOS: the Credential Provider and Share extensions, after the iOS app.
- An in-app browser on Android.
- An agent that drives a web tab (a server-side one, in a call: [Assist-Presenter](Assist-Presenter.md)).
- Bookmarks, a reading list and "send this tab to my phone" kept in Commons.
- Record recognition and notes kept for a site.
- Sharing a tab into a call directly, and "Save to Files" for downloads and uploads from Files.
- Opening a managed instance's admin page with an operational vault's lease, the password never shown.
- A share target and capture for the installed web app (PWA), and a bookmarklet.

## 9. AT0 findings

The spike ran on macOS 27.2.1 on 2026-12-03 (`./moq desktop dev`, the node in process, a throwaway module that put a
child webview `web-1` in the main window on a local page with a cross-site frame, and a probe over the DevTools port).
The module was not kept; what it proved and what the code says:

1. **Capabilities matched windows.** Tauri grants a command when the window's label or the webview's matches
   (`tauri` `ipc/authority.rs` `resolve_access`), and the app's capabilities named the windows `main` and
   `remote-*`, so a child webview in them was covered and only the origin check kept a page out. They now name the
   webviews, and a test resolves each against the built ACL with `web-1` (`bridge_tests.rs`
   `a_child_webview_of_an_app_window_resolves_to_no_command`, SEC-CLI-130). In the spike the web tab's `invoke("set_counts")` and
   `invoke("plugin:webview|get_all_webviews")` were refused.
2. **Every frame has IPC.** Tauri adds its scripts, the invoke key among them, to every webview's main frame, and the
   CEF runtime's render process gives every V8 context `window.ipc.postMessage` (`cef_impl/ipc.rs`
   `on_context_created`): the web tab's main world had `__TAURI_INTERNALS__` with the key, and its isolated world and
   the cross-site frame (an out-of-process frame) had `window.ipc`. The ACL is then the only guard. **Patch (AT3):** a
   CEF attribute for a web tab that drops the initialization scripts and the IPC handler, and a flag in the browser's
   `extra_info` that the render process reads so it installs no `window.ipc` in that browser's contexts. SEC-CLI-131. The URL the
   browser takes for an IPC message is the frame's own, read in the render process, not the page's.
3. **App schemes in every context.** The runtime registers the handlers of all the app's schemes (`moqui-node`,
   `moqui-shell`, `moqui-app`) on every request context it makes (`cef_impl/request_context.rs`). **Patch (AT3):** none
   for the web profile's context; the host still refuses the sidecar's loopback port there.
4. **Profile folders must be direct children.** With `data_directory("web/spike")` Chromium logged "Cannot create
   profile at path …/cef/web/spike" and the tab ran in a context of its own that keeps nothing; `web-spike` made a
   full profile. The client's per-account profiles are `accounts/<id>` (`client/windows.rs` `profile_dir`), nested in
   the same way: they are `account-<id>` since 2026-12-04, and the old folder goes at a start.
5. **Child views on macOS are Alloy style** (the runtime forces it, `webview.rs`): no Chromium pickers or prompts, and
   its accelerators are swallowed. The chrome page owns permission prompts and the save dialog (`rfd`) anyway.
6. **D3.** The app's webview shrank to a 400 px column beside the tab, a second app webview stacked over the tab's top
   edge, and both kept their bounds. With the column's webview `hide()`n for 20 s its page went `hidden` and a 100 ms
   interval ran once a second; covered by the tab at full width for 20 s it stayed `visible` at full rate. So the
   panel is the app's own webview, and hiding it is covering it.
7. **DevTools Protocol on a child** works as `pdf.rs` uses it: frame events for the main and the cross-site frame
   (`WebviewBuilderCefExt::on_frame_event`, with the runtime's `unstable` feature, now on), `Page.getFrameTree` with
   each frame's security origin, `Page.createIsolatedWorld` (its world does not see the page's globals),
   `Input.insertText` into a field focused from that world, `Page.captureScreenshot`, and the cross-site frame as a
   target of its own by `Target.setAutoAttach`. A global key: `tauri-plugin-global-shortcut` 3.0.0-alpha.3 builds
   and registers `CmdOrCtrl+Shift+Y`; its press and release were not seen, since nothing here may send a key to the
   OS (a person checks it, Testing-Needed). A key taken before the page: the runtime's `on_pre_key_event` sees every
   key of a browser (`cef_impl/client/keyboard.rs`), to be used in AT2.
8. **D9.** The host can call the node in process with `InProcess::request` (as `node/scheme.rs` serves the window),
   so the vault client gets a transport trait; the device key comes from the signed-in page, which asks its node for
   one key for this app.
9. **Facts §1 to §3 missed.** `uris` are plain strings (§3.4 now says so); an operational item has no body in its
   list; no service records a client's fill or copy (AT4 adds `record#VaultItemUse` and the event types); `identity`
   has no email or phone and `card` one `expires` text (AT6); the desktop has two shells, the node's
   (`WebrootVue.qvt.js`) and the client's (`shell/screens/Root.qvue`), and the browse, call state and counts hooks go
   into both; WebrootCall.js has no key handling and the desktop bridge no call state (mobile's `callState` and its
   `tell_script` are the pattern); there is no HTML to markdown converter (AT5 puts one in `moqui-lib`); one-time
   codes are found on the server (`ChatOtp.js`) and reach the shell in a message's `content.otp`; Assist takes page
   text as `untrusted from="web"`, as the presenter does.
10. **The "to check" items** were not settled by the spike, which used local pages: Google's sign-in refusing an
    embedded browser and the lack of Widevine (CEF's standard builds carry no Widevine module) are AT3's to see on
    the live sites; that a browser extension's keys (`chrome.commands`) fire only on key down, so it has no
    hold-to-talk key, is from Chrome's documentation and is AT9's to confirm.
11. **AT3 as built, live on macOS** (2026-12-03, `./moq desktop dev` with the DevTools port): a link of the node's
    page opened a web tab; in it `__TAURI_INTERNALS__` and `moquiDesktop` were undefined, a fetch of
    `moqui-node.localhost` and `tauri.localhost` failed while a developer's `localhost` server answered, and its profile
    `web-node` was made beside the app's. `window.ipc` was still an object in the tab, its isolated world and its
    cross-site frame: on macOS the render processes are the bundler's own helper (`tauri-cli`'s `cef-helper`), which the
    runtime patch does not reach; the browser process drops the messages (no IPC handler), so it was inert. SEC-CLI-132,
    fixed the same day: the helper apps' executable is the app's own (`crates/moqui-desktop/cef-helper`, the bundler's
    with the runtime's web-content handler), which the bundler builds in its own place through `CARGO`
    (`scripts/cef-helper-cargo.sh`), in a dev run and a build. Checked again with it: `window.ipc` undefined in a tab,
    its isolated world and its cross-site frame, still an object in the node's page and the chrome, whose commands
    answered. The side panel made the app's page 400 px wide, `visible` throughout, its tray opened on Today (or a
    count's tab) and closed after; history kept nothing of a private tab. Found on the way: a command that is not async
    runs on the main thread inside CEF's message pump, where a getter of a webview or a window (its URL, its focus)
    waits on that same thread and the app hangs; every command of the tools and the browser is async now (the viewer's
    and the call controls' were not), with a test that keeps them so.
    On 2026-12-19 the arm64 macOS release bundle at `bc1a74fc1` contained all five custom helpers, including
    the renderer, and the bundled `moqui-ml-helper` reported Metal on the M1 Pro. With no signing identity
    the executable had only its linker's ad hoc signature. Strict verification and Gatekeeper both rejected it.
    The signed and notarized build and its web tab checks remain open.
    On a fresh profile the change to external links in `3cf066b39` left no way into the first tab. Both the
    ＋ and the link setting were in the strip that opening a tab created. The tray's "Web tabs…" now opens
    that menu on its own. Once the window has child views, Tauri's `get_webview_window("main")` returns none.
    The app now uses the window for visibility and the main webview for navigation and page events. The
    first tab from the tray and closing and reopening with tabs still need a live check on this build.
12. **AT4 as built, the walk on macOS** (2026-12-03): `crates/moqui-desktop/acceptance/tools-walk.mjs` serves a sign-in
    page on two origins (127.0.0.1:8621 and localhost:8622, another site, each with a frame of the other), makes a
    single-secret vault with one sign-in for the first from the node's page (the page's own vault client), opens it in
    the quick viewer, and fills from the chrome's commands: the form holds the sign-in, the other site's frame (a target
    of its own) nothing; the lookalike has no match and refuses a fill until the user adds its site to the item; a page
    that moved between the pick and the fill gets nothing; the code fills a one-time-code field. 20 checks passed. On the
    way: `tauri dev` restarts the app when a file of the crate changes, the walk's too (`.taurignore` now keeps
    `acceptance/` out), and the computer's screen lock locked the host's session mid-walk, as it should.
13. **AT5 as built** (2026-12-03): the tools walk keeps a test article (an `<article>` with a nav, a script and a
    footer around it) in today's note and reads the version it made: the article's markdown, no navigation, no script;
    Make from this page opens the app's quick create with the page's title and address. A capture into a page open in
    the co-editor is moqui-collab's test (the room's clients get it, the next save keeps it). Found on the way: the
    host's HTTP transport had no `PUT`, so AT4's "Add this site" would have failed in the client mode and against a
    sidecar (the walk runs in process); it has it now, and `send_rest` for the tools' other REST.
14. **AT6 as built** (2026-12-03): the tools walk fills a details form from an identity (a country chosen in a
    `<select>`), refuses a card on an http page, types a generated password into a sign-up's two new-password fields,
    saves it as a new sign-in and updates the old sign-in's password from the form, which then fills it; 42 checks.
    The vault crate keeps a field whose name holds `code` out of an item's summary (`postalCode`), so the fill opens
    the item for any field its summary does not show.
15. **"Fill from a contact" as built** (2026-12-03): the tools walk fills a details form from the user's own details
    (listed first, the account's name and email) and from the demo's Mary Doe found by a search (her address in its
    parts, her country chosen in a `<select>` by its code), sees a label and a line of each in the list, never an
    address, and is refused Joe Developer's personal contact by its id; 51 checks. The chrome's list shows the same
    over the scan (your own, then the search's). Found on the way and fixed: `/rest/s1/moqui/wiki/capture` (AT5) was under
    the `MOQUI_API` grant alone, which is `ADMIN`'s, so a user outside `ADMIN` was refused a keep (403); the walk signs
    in as john.doe, an `ADMIN`, so it did not show. The capture path now has its own grant to every signed-in user
    (`MOQUI_API_WIKI_CAPTURE`; WikiCapture.spec.js keeps a page over it as such a user), as `/moqui/fill` has.
16. **The leftovers of AT3 to AT6, as built** (2026-12-04): the runtime's new hooks (`web_hooks.rs`: a key before the
    page, a find's results, a permission request with its origin answered later, HTTP authentication; patches/README.md)
    and the app's `browser/site.rs` over them. On Chromium's prompt path an allow is `ACCEPT` and a refusal `DENY`
    (`DISMISS`, which stores nothing, left the page's request unanswered); Chromium stores both for the origin, so the
    app takes them back (`set_content_setting` to the default) when the user forgets the answer, and a grant given once
    when its tab closes or leaves the site. An operational item's websites are in its
    sealed body, so the picker lists it by its clear columns and a pick reveals it (a `VeReveal` even when the site then
    does not match). A share to a chat room goes through the Comms app's Chat (`shareText`), whose page sends, rather
    than a server post that an encrypted room could not take. The client's shell has no Assist, so the page goes to
    Assist in the node modes only. The tools walk passed on macOS with its new checks (88 in all). Found on the way:
    - **HTTP authentication does not reach the app in CEF 154.** The runtime's `GetAuthCredentials` is never called for
      a web tab's navigation here (a 401 with a Basic challenge fails it at once), so the hook, the chrome's sign-in and
      the vault's match for the origin are built and unit-tested but unreachable; the walk does not ask for one. Left.
    - **The location on Chromium's prompt path.** A refusal answered through CEF's prompt callback is stored (the
      site's permission reads `denied`) but the page's request in flight is not answered, and Chromium 154 keeps the
      location's decision in `GEOLOCATION_WITH_OPTIONS`, which `set_content_setting` cannot take (a check fails: a
      crash) and `set_website_setting` with no value did not clear: Forget clears the app's answer, and the site is
      not asked again until Chromium's own block goes. Camera and microphone (the media path) are not affected. Left.
    - A frame of another site in a process of its own is not in the page target's frame tree: the fill reads each
      attached frame target's own tree, and its session's replies come from CEF only as raw messages, which the
      observer now delivers by their id.
    - With web tabs open the main window holds several webviews, so `get_webview_window("main")` finds none: a
      share, and the OS's `mailto:`, `tel:` and `sip:` links, now navigate the app's own webview (`get_webview`).
    - The chrome's card note and `tabsAllowed` were unused, and the sandbox's note did not say web tabs are off.
17. **AT7 on a Mac with no Android toolchain** (2026-12-04): what can be tested here is Rust's: `fill::app` (an app
    matched only by an `androidapp://<package>#sha256=<fingerprint>` URI, a web domain taken only from a browser of
    Google's privileged list by its release signature), `src/autofill.rs` (the request read, the host session's
    matches, the values checked again, "Add this app"), `src/share.rs` (a shared text kept and told to the shell's
    Share to, again at each shell load for two minutes) and `call_status` (the notification's Mute or Unmute, none with
    push-to-talk), with `android_settings.rs` reading the manifest, the resources and the Kotlin. The Kotlin was
    written and not compiled; files and images shared wait for an upload path to Files.
18. **AT8, the vault and the desktop tabs** (2026-12-04): the private key is wrapped under the item key with its own
    purpose (`passkey-key`) rather than kept plain, so `item_open` and the vault screens stay generic; `item_seal`
    rewraps it when an item key is made again (the first write after a key-version change) and refuses a passkey body
    it cannot rewrap. The relying party id is checked by the host against the origin Chromium reports
    (`fill::rp_id_valid`); the module checks it against the item's own. The credential answered to the page is an
    object with `PublicKeyCredential`'s prototype and own members, since a real one cannot be made from script; a site
    that serializes it reads the same JSON. The provider answers the top document only; a frame's request goes on to
    Chromium's own, which in an Alloy view has no UI.
19. **Linux, as built and checked** (2026-12-04, Ubuntu 26.04 with KDE Plasma 6 on Wayland at 125%, the app under
    XWayland, CEF 154; evidence in mr-moqui-info `desktop-checks/2026-12-04-autofill-linux`):
    - **Held:** a web tab, its isolated world and a cross-site frame have no `window.ipc`, Tauri internals or
      `moquiDesktop` (the render processes are the app's own binary, with the patch); a tab cannot fetch the app's
      origins; the tools walk passed in process (90 checks) and with the sidecar (88, the HTTP transport: "Add this
      site" and the keeps), and the client mode kept a page and a screenshot over the account's key and closed the
      account's tabs at its sign-out; the quick access key from a virtual keyboard opened the viewer, on top, with a
      Wayland window in front; the AppImage runs Chromium with `--no-sandbox` here and says so once.
    - **Fixed:** a dev run aborted at start where AppArmor restricts user namespaces, since the build's own
      `chrome-sandbox` beside the binary is not setuid root and Chromium takes it first (the build no longer places it;
      `./moq desktop dev` points `CHROME_DEVEL_SANDBOX` at an installed browser's helper). The app's page under a tab
      went `hidden` with its timers once a second, Chromium taking a covered X11 child window as occluded (D3 broken;
      `--disable-backgrounding-occluded-windows` on Linux). At a fractional scale the runtime took GDK's whole-number
      scale while Chromium took Xft's (1.25), so every logical size was a fifth small (the panel 320 CSS px, the chrome
      62); the runtime's scale is now Chromium's, read from GTK's settings and passed to it, and each view is sized
      for Chromium's rounding by its screen position (exact: window 1280×860, chrome 76, panel 400).
    - **As on macOS:** a 401 fails a tab at once (the tab's message now names a sign-in among the causes); a location
      refusal never reaches the page's request in flight.
20. **AT7 on the emulator** (2026-12-04, Pixel 8 AVD, Android 16, Chrome 158; `scripts/android-autofill.sh`, 252 s;
    evidence in mr-moqui-info `android-checks/2026-12-04-autofill`): the Kotlin compiled at once, and review and the
    walk found what static checks could not: a response-level authentication answered with a dataset (Android drops
    it), the browsers' signing certificates hidden from the service without `<queries>` for them (`AppsFilter
    BLOCKED`), no device memory keys in a process the OS started for the service alone, a share that started the app
    never reaching Share to, an upload on a Tokio worker; and, from a review of the walk's own fixes, a vault opened
    in a process the OS started for the service alone, which ran neither the sweep (the idle lock, a device memory's
    end) nor the lock with the OS's lock: that process starts both now, and the walk's `relock` step checks it. The
    walk then found the screen-off lock lost in a cached process: Android 14 and later hold SCREEN_OFF and SCREEN_ON as
    one most-recent delivery group, so a later SCREEN_ON replaced it; the receiver locks on both now. Passed: a fill in Chrome (the code on the clipboard), a new
    sign-in saved with the screen turned mid-way, a password updated, a link to today's note, a PNG to Files. Android
    names a browser's site without its port, so an `origin` item with a port never matches on a phone, and one saved
    there has none. Other apps stay hidden from the service unless the build asks to see them (`QUERY_ALL_PACKAGES`, a
    Play policy matter).
21. **The Credential Manager provider** (2026-12-04): passwords and passkeys on Android 14 and later. A browser's
    origin is taken only from a browser on `fill::app`'s list by its release signature (`getOrigin` with that list,
    checked again in Rust); an app's is its current signer's `android:apk-key-hash`, its own client data hash never
    used, and an app gets a passkey only where the passkey's own vault names the app with a website the relying party
    covers (no Digital Asset Links fetch). Unlike the desktop tabs (the click is presence, the unlocked vault the
    verification, §3.13), the phone sets UV only after a biometric or the lock screen at that use. The walk made and
    used a passkey on `http://localhost` through the create and get sheets, a password through the provider's sheet,
    and signed in on the phone with a passkey the desktop app made in a web tab (client mode against the walk's
    server), each assertion verified on the host. SEC-CLI-137. The phone's session reads its open vaults again when what
    it holds is older than 30 seconds (`Vaults::host_refresh`), so a passkey made elsewhere is offered with no unlock.
