# moqui-html.js

The client of the `html` render mode, with `../css/moqui-html.css`. It has no dependencies and no build step: the
file is plain ES2020 and is served as it is. About 8 KB gzipped. `ScreenHtml.js` (`framework/template/screen/`)
writes the markup; this file binds the data attributes below. A page without JavaScript still works: forms post,
links follow, and a select shows its current option.

Tests: the regression suite is `moqui test-client webroot --offline` (`test/client/*.spec.js`: `moqui-html.spec.js` for
the pure functions, the others for dialogs, keys, downloads and the saved-find popup). A full screen is also in the
Gate 3 Chromium smoke (`crates/moqui-host/tests/gate3_browser.rs`), an acceptance test that `./moq accept-all` runs
([the two suites](../../../../../../../docs/Build-Test.md#the-two-suites)).

## Attributes

| Element | Attribute | What the client does |
|---|---|---|
| `button`, `a` | `data-dialog="id"` | `showModal()` of the `dialog` with that id |
| `dialog` | `data-open` | opens when the page loads |
| `dialog` | `data-load="url"` | loads its `.body` from the URL when opened, empties it when closed |
| any | `data-close` | closes the dialog around it |
| `div` | `data-load="url"` | loads the URL into the element when the page loads. `moqui.load(el)` loads it again |
| `a` | `data-load-into="id"` | loads the link into the element instead of following it |
| `nav.tabs` | `data-dynamic="id"` | links with `data-load-url` load into the element and mark their tab active |
| `nav` | `data-tab-hash` | Login tabs: the `.tab-panel` sections follow the URL hash |
| any | `data-move-to="id"` | moves the element into `#id` (a `ul` gets a `li` around it): popup menus and crumbs go to the navbar |
| `button`, `a` | `data-confirm="text"` | `confirm()` before the click does anything |
| `select` | `data-saved-finds` | navigates to the selected option's `data-url` |
| `button` | `data-clear="formId"` | clears the form's fields |
| `button` | `data-theme-toggle`, `data-pref-url` | switches dark and light, and posts `OUTER_STYLE` |
| `button` | `data-nav-toggle` | opens the navbar on a narrow screen |
| `a` | `data-history-back` | `history.back()` |
| `.alert` | `button[data-dismiss]` | removes the message |
| `form` | `data-bg`, `data-reload`, `data-msg`, `data-hide` | background submit; then reload the container with that id (`_screen`: the page), toast a message, close the dialog with that id |
| `form`, `a` | `data-recent-auth` | the user confirms who they are (`WebrootReAuth.js`, loaded then) before the form is sent or the link followed, for a transition that needs a recent sign-in |
| `form` | `data-focus="name"` | focuses the first field whose name starts with it |
| `form` | `data-gopage="n"` | the page number box is 1-based and posts a 0-based `pageIndex` |
| `input[type=datetime-local]` | | the `T` becomes a space in the posted value (`yyyy-MM-dd HH:mm`) |
| `input[type=number]` | | where the page's language has a decimal comma, `1.234` is posted as `1.2340`, which the server does not read as 1,234 |
| `input[type=date\|datetime-local\|time]`, `input[data-format]` | `data-step` | date keys: `t` today or now, `y` `m` `d` `w` a year, month, day, week later, `h` `i` `s` an hour, `data-step` (or `step`) minutes, a second later, Shift earlier; a text field with a numeric `data-format` also ArrowUp and ArrowDown for a day. A native input keeps its own arrows |
| `select` | `class="submit-on-close"` | submits its form when its Tom Select menu closes, or a plain select changes |
| `select` | `data-ts="select\|remote\|ac"` | Tom Select, loaded on first use; it opens on a click or typing, not on focus, and dynamic options keep the transition's order. `data-combo` allows new values, `data-orderby="inputId"` writes the order-by text there. A quick ENTER or TAB waits for the options of what was typed; TAB takes the highlighted option and moves on |
| `select`, `input`, `span` | `data-url`, `data-params`, `data-depends`, `data-optional` | transition URL, fixed parameters (JSON), `[[fieldId, parameter], ...]` read when the options load or the field changes |
| `.field` | `data-visible-when`, `data-require-when` | `moqui-form-when.js`, a file of its own the macros add to the page: JSON `{form, field, operator, values}`; the box shows, or its inputs are required, while the form's field meets the operator (`equals`, `not-equals`, `empty`, `not-empty`). A hidden box's inputs are not required. It has no inline code, so a page under CSP `script-src 'self'` loads it as it is ([Db-Forms](../../../../../../../docs/ui/Db-Forms.md)) |
| any | `data-highlight-file`, `data-highlight` | `moqui-highlight.js`, a file of its own a page adds: the text of each `[data-code]` element inside is highlighted with `../libs/highlightjs`, loaded on first use with its light and dark styles, by the file name's language (`moqui.code.languageOf` of `MoquiLib.js`, which it loads when the page has not); `data-highlight="file"` highlights the lines together (a comment over several lines keeps its color), `"lines"` each alone and leaves a line that holds marks. Over 512 KB, or a language the bundle has not, it stays plain. No inline code, so it runs under CSP `script-src 'self'` (Smithy's file, blame and diff pages) |
| `select` | `data-search`, `data-min`, `data-delay`, `data-label`, `data-value`, `data-empty`, `data-use-actual` | search as you type, minimum length, delay, label and value field names, empty first option, the typed text is the value |
| `input`, `textarea` | `data-default` | `default-transition`: fills the value from the transition, a text area only when it is empty or has the text given before |
| `span.scan-input` | `data-scan-url`, `data-params`, `data-depends`, `data-allowed`, `data-scan-id-field`, `data-no-submit`, `data-confirm-scan` | the `scan-input` field: Enter or a scanner's quick Tab in its `input[data-scan]` posts the text to the screen's `scanResolve`; one match fills the hidden id, type and scan id inputs and submits the form (or shows Confirm), several are buttons in its `.scan-result`, none is named there ([Qvt-Client](../../../../../../../docs/ui/Qvt-Client.md#scan-input)) |
| `span[data-dynamic="fieldId"]` | `data-hidden` | display with `dynamic-transition`: sets `fieldId_display` and the hidden input |
| `.tree` | `data-url`, `data-params` | fetches nodes (POST, `treeNodeId`, `treeNodeName`), draws a nested list, opens children on click |
| `.editable` | `data-url`, `data-params`, `data-name`, `data-widget`, `data-load-url`, `data-load-params`, `data-options`, `data-value`, `data-empty` | click to edit, save by POST; `data-widget` `select` (the options, or those `data-load-url` answers), `date` and `date-time` (a date input) |
| `.status-bar` | `form.status-form` | the `status-bar` element: the stage chips (`data-state`, `data-color`) and a form per transition; nothing to bind beyond `data-confirm` |
| `ul` | `data-sortable-tree="inputId"` | form-list column picker with SortableJS; the hierarchy goes to the input as JSON |
| any | `data-btn`, `data-size`, `data-type`, `data-align`, `data-wide`, `data-submit` | style only |
| `meta[name=moquiSessionToken]` | | the CSRF token, sent as the `X-CSRF-Token` header and `moquiSessionToken` parameter on every request |
| `meta[name=moqui-outside]` | `data-host`, `data-opens` | for a [guarded account](../../../../../../../docs/ai/Guarded-Accounts.md#links-to-other-sites) alone: a link to a site other than this one and `data-host` is asked about in its `content`, with the whole address, and opened, or without `data-opens` `true` the address is given as text |
| `meta[name=moqui-comma]` | | what the user is told of a comma refused in a number input, in their language |
| `meta[name=moqui-notify]` | | the path of the notification WebSocket. Nothing connects when it is absent |

`window.moqui` has `bind(element)` (call it after you insert html), `notify(text, type)`, `load(element, url)`,
`request(url, fetchOptions)` and `post(url, params)`.

# The qvt client

The client of the `qvt` render mode and of the `/qapps` shell: Vue 3.5 (the build with the template compiler) and
Quasar 2.35 from `../libs`, with no build step and no other library. The `html` mode pages load `moqui-html.js`
instead; the two never share a page (both define `window.moqui`). The full reference is
[docs/ui/Qvt-Client.md](../../../../../../../docs/ui/Qvt-Client.md).

| File | What |
|---|---|
| `MoquiLib.js` | the `moqui` object: type checks, URLs, `request` (fetch with the session token), `loadScript`, `parseVue`, `NotificationClient`, `LruMap`, `saveBlob` |
| `MoquiL10n.js` | `moqui.l10n`: number, currency and date formatting, a copy of `moqui-lib`'s `format.rs` and `datefmt.rs` |
| `WebrootVue.qvt.js` | the `m-*` components and the `/qapps` application |
| `WebrootPublic.qvt.js` | the public shell of the anonymous token routes (`/s/<token>`), and island mode (`shell: "island"`): screens mounted at named elements of a server-rendered page; on the runtime build of Vue a `.qvue` loads compiled by the server (`?_qvt=bundle`, [Qvt-Client](../../../../../../../docs/ui/Qvt-Client.md#loading-a-screen)) |
| `WebrootChat.js` | `moqui.chat`: the chat store and presence, and the account menu's status components |
| `WebrootCalc.js` | `moqui.calc`: the sheet view of a CalcGrid document (`moqui.calc.sheet`, a Tabulator table with a placeholder row for each sheet row, drawn from the cells the server answers a viewport at a time, with sheet tabs and the document's charts, the editing toolbar and formula bar, and in a saved document's room the others' places and edits over the notification socket), loaded by Tools › Data › Grid for its Calc mode and by Dashboards › CalcGrid; its pure helpers are tested by `test/client/WebrootCalc.spec.js` ([IronCalc-DB](../../../../../../../plans/archive/IronCalc-DB.md)) |
| `WebrootMap.js` | `moqui.map`: `m-map-view`, the map of the `map-view` element on the vendored OpenLayers bundle (`libs/openlayers`), loaded with it by `m-map` of `WebrootVue.qvt.js` when the first map mounts, and its raster and projection part (the build's raster entry: COG layers, registered projections) only for a map that needs it; its configuration shape is documented at its top and in [Qvt-Client](../../../../../../../docs/ui/Qvt-Client.md); its pure helpers (configuration, the URL and style checks, the fonts, escaping, coordinates) are tested by `test/client/pages/WebrootMap.page.js` (run by `test/client/WebrootMap.spec.js`) ([Maps](../../../../../../../plans/archive/Maps.md)) |
| `WebrootExt.js` | `moqui.ext`: the declared actions and panels of a screen (`/extItems`), and `m-ext-actions` and `m-ext-panel`, which a `.qvue` screen puts in its menus and panes ([Qvt-Client](../../../../../../../docs/ui/Qvt-Client.md#declared-actions-and-panels)); `moqui.files` and `m-file-openers`: the screens that open or import a file ([Qvt-Client](../../../../../../../docs/ui/Qvt-Client.md#openers-of-a-file)) |
| `WebrootEmoji.js` | `moqui.emoji` and `m-emoji-picker`: the searchable emoji picker with groups and the user's recent emoji, over `../libs/emoji/emoji.json` ([Qvt-Client](../../../../../../../docs/ui/Qvt-Client.md#emoji-picker)) |
| `WebrootPush.js` | `moqui.push`: registers the service worker `/sw.js`, the account menu's Notifications on this device (`m-push-item`), and the Web Push subscription kept to the signed-in user ([Qvt-Client](../../../../../../../docs/ui/Qvt-Client.md#install-and-web-push)) |
| `WebrootCrypto.js` | `moqui.crypto`: this browser's crypto device (matrix-sdk-crypto's OlmMachine, loaded only when needed), its keys and Olm-encrypted to-device messages ([Chat keys](../../../../../../../docs/interfaces/Chat-Keys.md)) |
| `WebrootReAuth.js` | `moqui.reauth`: the recent sign-in check of sensitive actions, asking for the password and the second factor (or a fresh SSO sign-in) in a dialog ([Recent sign-in](../../../../../../../docs/security/Recent-Auth.md)) |
| `WebrootTerminal.js` | `moqui.terminal`: the browser terminal's sessions, their xterm.js instances and sockets, the views that show them (`m-terminal-view`, `m-terminal-node`), the header button, the key bar and the floating terminals ([Terminal](../../../../../../../docs/ui/Terminal.md)) |
| `WebrootLayouts.js` | Saved layouts in Arrange windows, with account storage and tool restoration ([Qvt-Client](../../../../../../../docs/ui/Qvt-Client.md#named-layouts)) |
| `WebrootUploads.js` | `moqui.uploads`: files sent in parts that go on under any page and after a reload, and their card `m-upload-tracker` ([Qvt-Client](../../../../../../../docs/ui/Qvt-Client.md#uploads)) |
| `WebrootBookReader.js` | `moqui.bookReader`: `m-book-reader`, an e-book or a PDF to read, with `../css/WebrootBookReader.css`, loaded when the first is drawn ([Qvt-Client](../../../../../../../docs/ui/Qvt-Client.md#book-reader)) |
| `WebrootBookFrame.js`, `WebrootBookBounds.js`, `WebrootBookPage.js` | The scripts of the frames a book is shown in, never of a page of the application: the one that makes the frames, and the one that shows a page of the book ([Books](../../../../../../../docs/interfaces/Books.md#the-frames)) |
| `WebrootPdfReader.js`, `WebrootPdfPage.js` | A PDF in `m-book-reader`: its engine, loaded with the first one, and the script of the frame in which the vendored pdf.js parses and draws it ([Books](../../../../../../../docs/interfaces/Books.md#pdf)) |
| `WebrootMediaViews.js` | `moqui.mediaViews`: `m-media-grid` and `m-media-viewer`, photos and covers in any number and one at full size, with `../css/WebrootMediaViews.css`, loaded when the first is drawn; the loading of pictures a few at a time, and again when the server is busy ([Qvt-Client](../../../../../../../docs/ui/Qvt-Client.md#media-grid-and-viewer)) |
| `WebrootMediaProgress.js` | `moqui.mediaProgress` and `m-media-ask`: where a person is in a video or a book, sent in order, kept while there is no connection, and the question between two devices ([A place that is kept](../../../../../../../docs/ui/Qvt-Client.md#a-place-that-is-kept)) |
| `WebrootMediaMarks.js` | `moqui.mediaMarks`: a person's bookmarks, highlights and notes in a book or an audiobook, sent, kept until the server has them, and told apart from what another device did ([Marks and notes](../../../../../../../docs/ui/Qvt-Client.md#marks-and-notes)) |
| `WebrootPageQueue.js` | `moqui.pageQueue`: what a person did in a page and waits for a network, kept, sent once and in order, and the rows of `m-queued` ([Changes that wait](../../../../../../../docs/ui/Qvt-Client.md#changes-that-wait)) |
| `WebrootMediaPlayer.js` | `moqui.media`: the player of the shell, its queue, one that is set aside, `m-media-bar`, `m-media-queue`, `m-media-chapters` and `m-media-left`, with `../css/WebrootMediaPlayer.css`, loaded when something is first played or a queue was kept over a reload ([Qvt-Client](../../../../../../../docs/ui/Qvt-Client.md#the-player)) |
| `WebrootFloats.js` | `moqui.floats`: the floating windows over the shell (`m-float-layer`, `m-float`) with reserved space and snap targets for Assist, the drawer, its tabs and a terminal ([Qvt-Client](../../../../../../../docs/ui/Qvt-Client.md#floats)) |
| `WebrootWatch.js` | `moqui.watch`: tells the user when a record the page shows was changed elsewhere, and applies the change around what they typed ([Qvt-Client](../../../../../../../docs/ui/Qvt-Client.md#changes-made-elsewhere)) |
| `WebrootTogether.js` | `moqui.together`: a form filled in by several people together, its values over the notification socket ([Entity-Watch](../../../../../../../docs/logic/Entity-Watch.md#editing-a-form-together)) |
| `WebrootVoice.js` | `moqui.voice`: hearing and speaking to who is near in a place of the notification socket, loaded by the page that draws the place ([Qvt-Client](../../../../../../../docs/ui/Qvt-Client.md#talking-in-a-place)) |
| `WebrootAssist.js` | `moqui.assist`: the Assist drawer, its store, transport and follow ([Assist](../../../../../../../docs/ai/Assist.md)) |
| `WebrootAssistPage.js`, `WebrootAssistAct.js`, `WebrootAssistCover.js`, `WebrootAssistPicture.js` | `moqui.assist.page`: the user's page for Assist, read and pointed at, worked where that writes nothing, and pictured ([Assist, The user's page](../../../../../../../docs/ai/Assist.md#the-users-page)) |
| `MoquiFind.js` | `moqui.find`: the semantic find of a page an app turns on with `moqui.find.attach` (Ctrl+F by meaning, ranked by `/find/rank`); it needs no other file and works on any page ([Semantic find](../../../../../../../docs/ui/Semantic-Find.md)) |
| `../css/WebrootVue.qvt.css` | the styles of the shell, the div tables and the widgets |

An app around the page (the desktop app, `crates/moqui-desktop/src/bridge.js`) may define `window.moquiDesktop` with
`notify({title, body, link, tag})`, `setCounts(counts)`, `setPresence(status)`, `openExternal(url)` and
`saveFile({name, blob})`, each optional. Where it has one, the client calls it instead of a Web Notification, a new
window or a download link, gives it the shell's counts and the user's presence, and does not start Web Push.

As a client of a remote server, the desktop app also gives `socket`, `storageScope`, `outbox`, `drafts`, `deviceName` and,
in app windows, `openInShell`; the scripts keep what must outlive a page behind `moqui.hostOutbox()`, `moqui.drafts` and
`moqui.scopedKey`, read `moqui.connection` from the host's `X-Moqui-Offline` answers, leave the chat crypto device to
the shell in app windows (`elsewhere`), and the bundled shell runs on the runtime build of Vue
(`moqui.bundledComponent`). `WebrootCall.render.js` is the precompiled renders of `WebrootCall.js`'s components, loaded
after it (`UPDATE_GOLDEN=1 cargo test -p moqui-core --lib call_components_are_precompiled`). All of this is
[Qvt-Client, In the desktop app](../../../../../../../docs/ui/Qvt-Client.md#in-the-desktop-app).

Tests: `moqui test-client webroot --offline` runs the page specs under `test/client/`, in the regression suite; what
needs a real browser is the Gate 3 Chromium smoke (`crates/moqui-host/tests/gate3_browser.rs`), in the acceptance suite.

Sections of the reference: Page shell and settings · Loading a screen · The components the macros write · Shell data
and providers · Uploads · Media grid and viewer · The player · Floats · Preferences (and a screen's handheld density) · Appearance · Record panels, rich text, avatars and record
cards · List views: board, calendar and tree · Scan input · Layout panels: split, wizard and stack · Chat store and presence · Emoji picker · Notification listeners · Talking in a place ·
In the desktop app · Collaborative editing · Mail sign-in popup · Server-static screens · The tui screen model · Not here.
