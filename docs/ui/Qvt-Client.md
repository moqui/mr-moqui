# The qvt client

Reference for the client of the `qvt` render mode and the `/qapps` shell: the page shell, how a screen loads, the `m-*`
components the macros write, shell data, preferences, the record and list views, chat, notifications, collaborative
editing, the desktop app's seams, server-static screens and the `tui` screen model. For screen and widget authors and for work on the client
files in `runtime/components/base/webroot/screen/webroot/js/`; relative paths below (`../libs`, `../css/...`,
`test/client/...`) are from that directory. The `html` mode client, `moqui-html.js`, is in that directory's
[README](../../runtime/components/base/webroot/screen/webroot/js/README.md).

The client of the `qvt` render mode and of the `/qapps` shell: Vue 3.5 (the build with the template compiler) and Quasar 2.35 from
`../libs`. There is no build step and no other library: no jQuery, Moment, Select2, Bootstrap Notify, jQuery Validate or
`http-vue-loader`. The pages of the `html` mode load `moqui-html.js` instead, and the two never share a page (both define `window.moqui`).

| File | What |
|---|---|
| `MoquiLib.js` | the `moqui` object: type checks, `deepCopy`, field comparison, `objToSearch` / `searchToObj` / `parseHref` / `makeHref`, `request` (fetch with the session token; it hands a response's `X-CSRF-Token` to `moqui.onSessionToken` and its `X-Moqui-Preferences` to `moqui.onPreferences`), `loadScript` / `loadStylesheet` (a path of this server with the page's `?v=`, `assetVersion`, the client's: the header's and
footer's scripts and style sheets carry their content's version, `sri.assetVersion`, so a changed file is fetched at once and
an unchanged one kept; a file loaded later ships with the client and changes its URL with it), `parseVue` and `evalComponentJs` (the `qvue` and `qjs` text), `NotificationClient` (with `send`, below, Notification listeners), `LruMap`, and `t(text, values)`, the text in the viewer's language as `ec.l10n.localize` gives it (from `moqui.l10n`'s catalog, else the text itself, so a page without `MoquiL10n.js` shows it as written), each `{name}` then filled from `values` when given (`{0}` from an array): a screen's script writes `const t = (text) => moqui.t(text)`, not a guard of its own. Its page spec is `test/client/MoquiLib.spec.js`. `loadScript(src, callback, validate)` loads a script once (`moqui.scriptLoads`, one promise per src): a call while it loads waits for it; when it fails every waiter is rejected (and the callback gets the error) and the element is removed, so a later call loads it again; a `validate` that never sees its library rejects after its retries (about 20 s). |
| `MoquiL10n.js` | `moqui.l10n`: `format`, `formatCurrency`, `formatCurrencyNoSymbol` and `localize`. A copy of `crates/moqui-lib` `format.rs` and `datefmt.rs`: Java `DecimalFormat` and date pattern subset, HALF_EVEN on decimal text. `test/client/pages/MoquiL10n.page.js` runs `crates/moqui-lib/testdata/format-vectors.json`. |
| `WebrootVue.qvt.js` | the `m-*` components and the application. `moqui.qvt.components` holds the definitions. |
| `WebrootPublic.qvt.js` | the public shell of the anonymous token routes (`/s/<token>`; `docs/data/Revision-Management.md`, Token routes): on the page `webroot/PublicShell.xml` makes, with its own settings block `moqui-public-config` (`route {name, basePath, title, renderModes}`, `context`, the locale and the theme's Quasar configuration), it mounts the route's screen (loaded as `basePath.qvt`, `.qvue` or `.qjs`) with the `m-*` components of `WebrootVue.qvt.js`, which loads before it and starts nothing there. Its page and island roots are render functions, so it mounts on the runtime build of Vue too, where a `.qvue` loads as its bundle (Bundled qvue, below). The root offers the parts of `m-qapps-root` the components call; a link under the route stays on the page, any other leaves it. |
| `WebrootChat.js` | `moqui.chat`: the chat store and presence of the shell (below, Chat store and presence), and the account menu's status components, in `moqui.qvtComponents`, which `WebrootVue.qvt.js` registers. Loads before it. `test/client/pages/WebrootChat.page.js` runs the store. |
| `WebrootAssist.js` | `moqui.assist`: the Assist drawer (`m-assist-button`, `m-shell-assist` and its parts, in `moqui.qvtComponents`), its store, transport and follow; the contract with the server is `docs/ai/Assist.md`. Loads after `WebrootChat.js` and before `WebrootVue.qvt.js`; `qvt.registerLate` takes components that load after it. `test/client/pages/WebrootAssist.page.js` runs the store. |
| `WebrootVoice.js` | `moqui.voice`: hearing and speaking to who is near in a place ([Talking in a place](#talking-in-a-place)). Not a script of the shell's: the page that draws the place loads it. `test/client/pages/WebrootVoice.page.js` runs it with a made-up socket and connection. |
| `../css/WebrootVue.qvt.css` | the styles of the shell, the div tables and the widgets |

Page specs under `test/client/` (offline, `moqui test-client webroot --offline`; the regression suite) cover MoquiLib, MoquiL10n, the split and wizard, the record components, m-html-view, the form-list views, m-markdown, m-code, m-map's configuration and URL checks, its feature selection and its package mode (a package's map drawn from its files alone), the code editor, the html client's pure functions and the public shell, the suite shell (the palette, the key map, the screen context's forms and the root's shell data), and m-coedit's provider on the vendored bundle's Yjs (a fake notification client and server: the join, batching, acks, peers, read-only, errors, a join again after a reconnect, two editors converging), and the chat store (presence, typing, read markers, unread counts, a pushed event merged into a timeline, do not disturb, the status components, an agent's room cards), and Assist (the reducer, follow, safePath, commands, chips, the thread's Markdown, the shell hooks), and the Assist canvas (the library spec golden, lang-core parses, state reconciliation, and the Vue SFC frame's message validator, watchdog and submit gate), and the qvt components (every template compiles, the macros, the render goldens, loadComponent), and the server-static qvt (the script and package the server answers for `crates/moqui-core` `testdata/Static/Items` run on the real Vue runtime over a fake DOM, and `loadComponent` is checked with a stub for the request). Dev AIDE's pure parts are `runtime/components/dev/dev-aide/test/client/DevAide.spec.js`. What needs a
browser (mounting, Quasar menus and popups, dialogs, posts, the lazy libraries, static lists) is the Chromium smoke of Gate 3
(`crates/moqui-host/tests/gate3_browser.rs`), an acceptance test that `./moq accept-all` runs
([the two suites](../Build-Test.md#the-two-suites)); downloads and the notification WebSocket are not driven there yet.

## Page shell and settings

`/qapps/**` is one HTML page, `includes/WebrootVue.qvt.html.fancy`, made by the pre-actions of `qapps.xml`. The libraries load at the end
of the body in this order: `vue/vue.global.prod.js`, `quasar/quasar.umd.prod.js`, `quasar/lang/<pack>.umd.prod.js`, `MoquiLib.js`,
`MoquiL10n.js`, `WebrootChat.js`, `WebrootChatExpiry.js`, `WebrootAssist.js`, `WebrootVue.qvt.render.js`, `WebrootVue.qvt.js`. Compiling templates in the browser needs `unsafe-eval` in a content security policy; the page has no
inline script and no inline event handler, and the settings are a data block:

```html
<script type="application/json" id="moqui-config">{ ... }</script>
```

| Key | Meaning |
|---|---|
| `sessionToken` | the CSRF token. `moqui.request` sends it as `X-CSRF-Token` on writes and a form adds `moquiSessionToken`. A response header `X-CSRF-Token` replaces it, and the other tabs are told through a `BroadcastChannel`, with whose session it is, as they are when a page loads: a tab of another user has no token from then on, so the server refuses what it would write; it says so in a notice at its top edge and loads anew by itself, but with a form changed or a call on or held only by the notice's button. A token whose answer has a `redirectUrl` (Login as) is not told to the others: the page that loads tells its own. |
| `appHost`, `appRootPath` | host with port, and the context path (empty here) |
| `basePath`, `linkBasePath` | `/apps` and `/qapps`: screens are fetched under the first and the address of the page is under the second. `getLinkPath` converts. |
| `userId`, `username`, `userFullName` | the signed-in user |
| `locale`, `timeZone`, `quasarLang` | `en-US` style tag, zone name, and the key of the language pack in `Quasar.Lang` (`enUS`, `ptBR`, `zhCN`, `de`, ...) |
| `darkMode`, `leftOpen`, `leftMini`, `leftWidth`, `trayWidth` | the preferences `QUASAR_DARK` (`true`, `false` or `"auto"`, which follows the system), `QUASAR_LEFT_OPEN`, `QUASAR_LEFT_MINI` (the drawer as a rail of icons), `QUASAR_LEFT_WIDTH` and `QUASAR_TRAY_WIDTH` (the widths of the drawer and of the tray in px; `0` for the default) |
| `appearance` | what `org.moqui.ui.ShellServices.get#Appearance` builds (see Appearance): the theme's color schemes (`{id, description, light, dark, custom, version, fonts}`), the fonts (`{id, description, kind, family, stylesheet}`), the themes the user may choose (`themes`, `{id, description}`; see Themes), `screenThemeId` (the theme shown), `defaultSchemeId`, `schemeId` (the scheme shown), `policy`, the user's `THEME_*` values the policy allows, `keys`, `tokens` and the style sheets the page links (`links`) |
| `density`, `startApp` | `SHELL_DENSITY` (`comfortable` or `compact`) and `SHELL_START_APP`, the app the user may open that `/qapps` with no path opens (empty for the app list) |
| `notificationEndpoint` | the path of the notification WebSocket, from `webapp_notification_endpoint`. Empty means no socket is opened. |
| `entityWatchOffered`, `entityWatch` | whether the server watches records (`entity-watch@enabled`), and whether the user has it on (the preference `ENTITY_WATCH` is not `false`); see [Changes made elsewhere](#changes-made-elsewhere) |
| `navPlugins`, `accountPlugins` | theme values `STRT_HEADER_NAVBAR_COMP` and `STRT_HEADER_ACCOUNT_COMP`: URLs of components for the header |
| `assist` | whether Assist is on for the user (the `llm` feature built and enabled, and `AgentUse`); without it the drawer makes no request |
| `qvt` | `{build, handles}`: the Vue build this page loaded (`compiler`, or `runtime` with `moqui_conf__webapp_list__webapp__WEBROOT__qvt_static_only=true`) and the `X-Moqui-Qvt` responses it handles (`merged-fragment`, `static-template`, and `bundled-qvue`: a `.qvue` loaded compiled, below) |
| `userAccount`, `preferences` | the snapshot of the user for the `ec` of a server-static screen: `{partyId, emailAddress, userFullName}` (no password column) and the user's preferences by key |
| `labels` | text the shell needs localized |
| `quasar`, `currencies` | optional: Quasar configuration (brand, notify, loading bar), and `{USD: {symbol, fractionDigits}}` for `formatCurrency` |

The settings are built in `includes/QvtConfig.js`, which `qapps.xml` runs. `guardedAccount` is what the page itself decides for a
[guarded account](../ai/Guarded-Accounts.md#links-to-other-sites) (`allowOutsideSites`), and null for any other. `/qapps/clientConfig` answers the same as JSON
for a client that signs in by key and has no `/qapps` page (the desktop app's bundled shell,
[Mobile-Desktop](../../plans/archive/Mobile-Desktop.md#configuration-3-offline-capable-client-of-a-remote-server)): for the runtime build, with no `sessionToken` and an empty `pageTraceId`, and with `server` `{name,
moquiVersion, clientApi}` (`clientApi` is the version of what that client reads and calls: 2 added
`renewClientDevice`, 3 Compose's `clientRef`). `qvt.start(config)` takes
settings given to it in place of the data block.

The catalog of messages for `localize` is fetched from `/apps/l10nCatalog?locale=` once the page starts: `{locale, messages: {original: localized}}`
with the `default`, language and locale entries merged.

## Loading a screen

`moqui.loadComponent(urlInfo, callback, divId)` requests `<path>.qvt` (or `.qjs` / `.qvue` when the menu data lists that render mode for the
screen) with the extra path and query, and gives `callback` a component. It returns an object with `abort()`.

- `205` and `X-Redirect-To`: the shell goes to that address (a redirect of a render that is always standalone).
- `403` and `404`: `callback` gets a component that says why where the screen would be (`moqui.refusalWords`): the errors the answer has,
  without their codes, else that the user may not open the page or that there is none. The shell shows the same when the menu data of a page
  is refused. Any other failure is a notice (`moqui.handleLoadError`).
- `.qvue`: the text is a component file: `<template>`, `<script>` (`module.exports =`, `export default` or `define(...)`) and `<style>`.
- **Bundled qvue.** A page on the runtime build of Vue (no template compiler, so a policy without `unsafe-eval`: a PASS island) whose
  `qvt.handles` lists `bundled-qvue` loads a `.qvue` as `<url>?_qvt=bundle` with a script element (`moqui.loadBundledQvue`,
  `moqui.qvueBundleUrl`), not with `fetch`, `parseVue` and `new Function`; so too a screen the server answers as `qvue` for a
  `.qvt` request that named the client modes (a container's). The server answers a screen whose qvue is a
  `template="false"` text, and a `.qvue` file under a screen, with the file compiled by the vendored Vue compiler
  (`vue_check::qvue_make`, as the desktop shell's bundled screens are): `text/javascript`, an `ETag`, `X-Moqui-Qvt: bundled-qvue`,
  and the `Cache-Control` the plain request gets (a public island's stays cacheable), a script that sets
  `moqui.qvtBundled[<path>]`. The name is the one its script element gives (`data-moqui-bundle`, the path the client asked for),
  else the URL path it was loaded from without `.qvue`, its extra path and query: the route's public `basePath`, never the screen
  path the server resolved (a site route or a remote frontend maps one to the other), so the script and its `ETag` are the
  file's alone, whatever path served it. The client then makes the component with `moqui.bundledComponent(path)`, and later loads of the path make it from there with no
  request. The screen's render runs as for the plain request (its authorization and actions); its text is compiled once per text
  and kept with the definition (a file's by location), a failure too until the text changes (500, logged). A qvue the screen
  renders as a template has no bundle (404). A runtime page that does not list `bundled-qvue` (the desktop shell) still gets none
  for a `.qvue` it has not bundled, and a `.qjs` is none on the runtime build either way
  (`crates/moqui-core/src/screen/qvue_bundle.rs`; specs `WebrootPublic.runtime.spec.js` and moqui-core
  `a_qvue_asked_for_as_its_bundle_is_compiled_and_named_by_its_path`).
- `.qjs`: an object expression or `define(...)`. Without a `template` the template is the `.qvt` of the same screen. The text is run
  as a script only when it was asked for as `.qjs` or the server answered a `.qvt` request as `qjs` (`X-Moqui-Qvt`), never by what it
  begins with: a merged render may begin with what the request sent.
- `.qvt`: the response header `X-Moqui-Qvt` chooses the handler in `moqui.qvtHandlers`:
  `merged-fragment` (the default) wraps the text as the template `<div id="divId">text</div>`, and `<script>` and `<link>` in it become
  `m-script` and `m-stylesheet`; `static-template` is the script of a server-static screen (below). A handler may return a promise.
  An `application/json` answer instead names where to go: its `screenUrl` in the shell, else its `redirectUrl` when that is a
  followable link (`moqui.followableLink`: a path or an http, https, mailto or tel URL). Text of another type is never read as
  JSON here, nor by `m-form` (`moqui.isJsonAnswer`), whatever it looks like.
- A response with `Cache-Control: max-age` is kept by screen path in `moqui.componentCache` (50 entries). A merged response says
  `private, no-store` and is never kept. For a static template the cache holds the means to make a component, and each use makes its own, since
  each use fetches its own data. A `.qvue` or `.qjs` of a screen that says `server-static` for its mode is the same for everyone, and the
  server says so with `X-Moqui-Server-Static: true`; the client keeps it too, though a signed-in user's answer stays `private, no-store` for
  HTTP (a `.qjs` without its own template is not kept: its template is the screen's qvt).
- **A new query on the same path.** `m-subscreens-active` keeps a level whose path and query did not change. When only the query of the
  target changes, a cached component that sets `mqFollowsParameters: true` stays mounted, and its watch of `$root.currentParameters` applies
  the new query (Comms' Mail and Chat open a thread or a room this way, without drawing the screen again); any other is made again, a new
  instance from the cached component with no request for it, as a server-static template's new use is. A `.qvue` that follows its parameters
  sets it beside that watch.
- **The best client mode.** A URL with no extension and no `renderModes` (what `m-dynamic-container` and `m-dynamic-dialog` load: a tray tab,
  the quick-create dialog, a record panel, a screen's own container) is asked for as `.qvt` with `X-Moqui-Client-Modes: qvue,qjs`; the server
  renders the first of those the target screen names in its `render-modes` instead, and says which in `X-Moqui-Qvt` (`qvue`, `qjs`), as the
  router picks `.qvue` from the menu data. So a screen with `render-modes="qvue"` loads as qvue wherever it is loaded, and its theme value or
  provider names it without `.qvue`; a screen whose modes are `all` or name neither stays qvt; a request without the header gets the mode of its
  extension (a `.qvt` of a qvue-only screen is not found).
- **A level is its own screen.** A qvt screen writes `m-subscreens-active` for what is under it and the shell loads each level as its own request,
  so the server checks the render modes of the screen it renders: a parent whose default subscreens end at a `.qvue`-only screen (an app root
  whose default is a `.qvue` inbox) renders in qvt, its menu and container, with no `qvt` on the leaf. A request that names the leaf in qvt, or a
  `lastStandalone` render that starts at it, is checked against the leaf (not found); html renders the levels inline, so there the leaf needs html.
- **A parent's frame.** Each level is also checked as the target of its own path, while a render of the whole path enters the parents
  without their own check. So `m-subscreens-active` names the page in `X-Moqui-Page-Path` (`basePath` and the current path, percent-encoded)
  when it loads a level above the page's own. A level the user may not open alone, on the path of a page they may open (the same screens,
  the page strictly below it, the page's screens and subscreens items permitted), answers as that page's frame: its placeholders alone
  (`m-subscreens-tabs` for a tab panel or menu, `m-subscreens-active`), `merged-fragment`, `private, no-store`, with none of its actions run
  and nothing else of it written (`crates/moqui-core/src/screen/frame.rs`). The terminal client names the page the same way for its
  parent levels ([TUI](TUI.md)), and gets the level's tab bar in the frame. A user whose grants open an area below an app root and not the
  root itself (a non-inheritable grant) then opens the area's pages in the shell; the root asked for alone, as a page, or for a page they
  may not open is refused as before ([Attack-Surface](../security/Attack-Surface-Web.md#parent-frames)).
- **A screen's own path and query: `inject: ["mScreen"]`.** Each `m-dynamic-container` and `m-dynamic-dialog` provides `mScreen` for the screen
  it loaded, `{url, path, parameters, containerId}` (`path` without the query and the `.qvt`/`.qvue`/`.qjs`, `parameters` the query as an
  object; `moqui.urlScreen`), and the root provides the page's (`currentPath`, `currentParameters`), as the public shell does for its route. A
  `.qvue` screen reads its query and builds its transitions' URLs from it wherever it is (`mScreen.path + '/saveTask'`); the members are getters,
  so a template or a watch on them follows a new load. `$root.currentParameters` stays the page's. The gallery's `QuickTask.qvue` uses it.

## Page parameters

A page of an app can be of one of several things the user has, such as one organization or household of two, and two tabs on two
of them must each stay on theirs. So the page says which, and nothing of it is kept in the session. **A page parameter** is a
`<parameter>` an app root (a screen right under `/apps`) declares with no `from` or `value`:

```xml
<parameter name="placeId" required-on-write="placeIds.length > 0"/>
<always-actions><!-- the places of the user, and the one of this page: that asked for when it is theirs, else their first --></always-actions>
```

The root's always-actions settle the value and check that the user may have it; the framework only carries it
(`crates/moqui-core/src/screen/root_parameters.rs`). An app root that declares an optional one is in the shell and the app list as any
other, and one with a `required` parameter is in neither.

- **Links and forms of the server.** A link to a screen under the root has the parameter, as it has each a screen of its path declares; a null
  in its `parameter-map`, which takes any other parameter off, leaves it.
  In qvt, html and tui a single form, a list's header form, its Clear, its columns form, its row forms and its saved finds have it too,
  but for a form with a field of that name, whose value goes. Under a root that checks writes such a field may hold only the page's
  own value: for the choice of another one (the household a record moves to) give the field another name, such as `toPlaceId`. A
  template gets it with `getPageParameterMap()` of a URL.
- **Requests of the page.** Every request of `moqui.request` and `moqui.fetchHere` to this site, and of a fetch or an upload of a screen's
  own that takes `moqui.tabHeaders()`, has the header `X-Moqui-Page-Parameters` (`placeId=PLACE_B`, a query string). The server reads it only for a path under
  a root that declares the name, and only where the request does not say it itself; then it is a parameter of the request as any
  other. What a response saved in the session for the next request (`save-parameters`) never counts: that one may be another tab's.
  What the browser fetches by itself (a download link, an image) has no header: `moqui.withPageParameters(url)` puts it in the URL.
  `m-avatar` does so for its picture.
- **What the page is of.** The menu data's answer says the values the root settled on, in the same header, with a name that has
  none left blank. The first is the page's (`moqui.pageParameters`) until it loads anew, and it is put in the address when that said
  none, so a bookmark, a reload and Back open the same page. `$root.setUrl`, `m-link` and the other links of the shell add it to a URL of
  an app that declares the name. A page of an app that declares none keeps it for the way back.
- **Another value is another page.** `setUrl` with a URL that names another value, or an answer that says another (the user no longer
  has that one), opens it as a new document, so nothing drawn or half typed for one is shown or sent in the other. A notification's link is such a URL;
  one that names none opens for the value of the page it is clicked in.
- **Writes.** With `required-on-write` (`true`, or a condition read after the always-actions of the path), a transition with actions that is
  not `read-only` is refused when it is sent no value, two that differ (a form of one page sent from another), or one that the root did
  not settle on (the user no longer has that one), with a message to open the page again. Nothing of it runs; for two values not even
  the always-actions. The last holds whatever the condition says. So the root may fall back to another value for a read, as above, and
  a write is never saved under it. The address of a write never needs the parameter
  (one with a query is refused): its form or the header has it.
- **Later sends.** Chat's outbox keeps the page's values with each message, so one sent later, from another tab or by the desktop app,
  goes where it was written.
- **Scheduled finds.** A saved find sent by email keeps the page's values (`ScreenScheduled.pageParameters`): it renders for them, and
  sends nothing once the root settles on others.
- **The terminal client** learns them from the header of a screen's answer and names them in what it asks from there.

`moqui.request`'s option `pageParameters` sends other values than the page's (`{}` for none).

## The components the macros write

`ScreenQvt.js` writes only these names for widgets. A widget binds with `v-model` (`modelValue`) inside a form, and with `model-value`
outside one. The wrappers add `dense outlined stack-label hide-bottom-space` themselves (Quasar floats the label inside the outline; a group of
checkboxes or radios is a borderless `m-field` over a `q-option-group`, and a `display` with a label is a borderless read-only field), tint a field
that differs from its form's `fields-initial`, and take `fields` where they read the fields they depend on (`depends-on`). The `id` a macro gives a
field wrapper is the id of its native input (the `for` of the Quasar field), so `label for`, `focus-field` and `document.getElementById` find the
input. Raw `q-input`, `q-select`, `q-date` and `q-field` are not written by a macro; `q-btn`, `q-tooltip`, `q-badge`, `q-list`, `q-btn-dropdown`,
`q-expansion-item`, `q-checkbox` and the layout classes are.

Buttons are of three kinds, so a screen reads the same everywhere: a `submit` is `unelevated color="primary"` once a field of its form changed
(`outline` until then), and a `link` or `button-menu` with an explicit `btn-type="primary"` is the same filled primary button (the one main
action of a title row); a secondary action (a `link` outside a form-list cell, a transition link, a `button-menu`, a dialog's button, the Find
Options / Columns / Saved Finds tools of a list) is tonal, `unelevated class="m-btn-tonal"` with `text-<color>` for a `btn-type` other than
primary (`../css/WebrootVue.qvt.css`); a minor one (`reset`, `hidden-form-link`, page size, the export menu, icon buttons) is `flat`, and a
`hidden-form-link` keeps its text at the left as a text link's (`m-link-left`: Quasar centers a button's content). A link that posts
through a hidden form takes a form-single's `background-submit`, `background-reload-id`, `background-hide-id` and `background-message` (the
`m-form`'s `submit-stay`, `submit-reload-id`, `submit-hide-id` and `submit-message`; the html mode posts it in the background with any of them). A screen
link with the default link-type inside a form-list cell, and `link-type="anchor"` anywhere, is text (`m-link-text`); `anchor-button` keeps the
button in a cell. A `container-dialog` or `dynamic-dialog` button inside a form-list cell is flat and dense like the other in-cell links: the
container-dialog's button comes through the component's `button` slot (`q-btn dense flat class="m-link"`), the dynamic-dialog gets
`button-class="m-btn-flat"`; outside a cell both are the component's tonal button with the `icon` attribute as `button-icon` (default
`open_in_new`). The exports of a list (csv, xlsx, text, print) are the items of one `q-btn-dropdown`, and the page buttons are a
`q-pagination`, in a `form-list-nav-row` above the table (with the tools) and another below it. A list's Find Options with a find field and
no header-field `submit` has a primary Find submit after Clear Parameters (`m-find-submit`; html and server-static qvt too), so it can be
applied; a declared header-field submit is the only one ([Parity-Diffs](../../plans/Parity-Diffs.md)). A `button-menu` is a
`q-btn-dropdown` whose menu has the class `m-button-menu`: each item is a plain row around its own button or link, the one entry of
the action, and ArrowDown and ArrowUp (Home, End) move between those (`qvt.onButtonMenuKeydown`); Enter is the control's own. Each link,
label and dialog that a `section`, `section-iterate` or `section-include` in it writes is an item in the browser modes; the terminal's menu
lists the links and dialogs, no label.

The `icon` attribute of `link`, `submit`, `button-menu` and the dialogs is a Quasar icon name, Material Symbols outlined (`sym_o_add`, the
style guide's names) or Material Icons (`add`, `edit`), written as `<q-icon name="…" size="sm">`, or CSS classes when the value has a space or
an `fa` prefix (`fa fa-plus`), written as `<i class="… q-icon">`; the dialogs give either form to the `icon` prop of their `q-btn`. A menu
image of `menu-image-type="icon"` follows the same rule (`moqui.isIconClass`): `m-menu-icon` draws it as a `q-icon` in the drawer, the
breadcrumbs' subscreen menus and the screen history, and as an `i` with the classes for `fa fa-*`. Quasar's own icons (select arrows,
pagination, expansion items) are its `material-symbols-outlined` icon set, set when the app is created. The cells of a `field-row` are `col-xs-12 col-sm-6`
(two fields side by side from 600px, stacked below), `col-sm-4` for three fields and `col-sm-3` for four.

`.m-touch` on a link, or on a container of links, radios or checks, makes the control 48 px high on a phone and leaves it as it is on a wider screen: for a
switch or a row of choices that is used with a thumb. Two small classes of the style guide are in the same sheet: `.m-muted` for a caption (`grey-7`, and `grey-5` under `body--dark`), and `.m-tonal` on a
`q-chip` or `q-badge` for the tint of `.m-btn-tonal` (a status chip is `q-chip dense square class="m-tonal text-positive"`: the tint follows the text
color, so a `text-<color>` class picks it, not `color=`, whose `bg-*` class would cover it; primary without one). A list's row selection column is
`m-sel` (as narrow as its checkbox), and a list wider than its card scrolls inside it (`overflow-x` on `.q-table__container`).

| Component | For |
|---|---|
| `m-form` | form-single and rows of a form-list: `fields-initial`, `v-slot:default="formProps"` (`fields`, `hasFieldsChanged`, `fieldChanged`, checkbox set), submit by `fetch` (JSON answer, or a download), `submit-stay` (Background submits, below), `submit-message`, `submit-reload-id` (`_screen`: the screen the page shows, as behind a dialog), `submit-hide-id`, `focus-field`, `recent-auth` (the user confirms who they are before the form is sent, [Recent sign-in](../security/Recent-Auth.md#in-the-browser)), the `submitted` event (with the answer, the JSON or the text) after a submit whose answer has no errors, for a `.qvue` host (`<m-form @submitted="...">`), `exclude-empty-fields`, `parent-checkbox-set`, `validation-errors-initial`; the validation errors of its own fields, and the refusals that name one (`fieldRefusals`, [Services](../logic/Services.md#a-refusals-code-in-an-answer)), go in `fieldErrors`, which the field wrappers show on the Quasar field; one whose field shows none (a hidden one, a single checkbox) is notified. A `link` with `recent-auth` to a transition that posts is such a form, and one to a download is a plain anchor with `data-recent-auth`, which the browser follows once the user confirmed (`qvt.onRecentAuthClick`) |
| `m-form-link` | a form that goes to a screen: the fields become the query. Slot `fields`, `clearForm`. With a `target` other than `_self` (a link's `target-window`) the URL opens in that target, as an `m-link`'s does; a form with body parameters stays in the shell |
| `m-checkbox-set` | selected rows: `checkbox-count`, `checkbox-parameter`, `checkbox-list-mode`, `checkbox-values` |
| `m-form-list` | a list drawn by the client from rows it fetches, with sort, pages, selection (the `m-sel` column) and sub rows (see below); the page buttons are written again under a list of more than one page, after the table |
| `m-form-paginate`, `m-form-go-page`, `m-form-column-config` | page buttons, jump to a page, the column picker |
| `m-scope`, `m-static-form-list` | written by `ScreenQvtStatic.js` only: a scope over a form-single's map, and the form-list of a server-static screen (see Server-static screens) |
| `m-text-line`, `m-text-area` | text input. `m-text-line` takes `autocomplete` (`off` by default; the `password` widget writes its `autocomplete` attribute, `new-password` unless it says `current-password`, so the browser does not fill the user's sign-in password into an app password or another user's new one). `m-text-area` with `editor-type` `html` is `QEditor`, `md` is a text area with a button over it that shows a preview (`m-markdown`, with the text area's `resolve-link` and `wiki-links`; a link of this site clicked in it is emitted as `link`, as `m-markdown` does) in its place, and with `highlight` the CodeMirror editor of `js/WebrootCode.js` in Markdown, at most 70% of the window high, a text area until it loads (Mod-S in it emits `save`, which a page with a Mod+S key of its own needs to take; `focusText(atEnd)` puts the caret in either), and `rich` and `rich-light` are `m-rich-text` (with `mention-url` and `mention-parameters` from `mention-transition`, and `record-url` and `record-parameters` from `record-transition`), and `code` is the CodeMirror editor of `js/WebrootCode.js`, a text area until it loads, in the `language` given or that of `file-name`. Both take `required`, refused at the field while it is empty (a text area with `editor-type` `html`, `rich`, `rich-light` or `code`, or with `highlight`, does not: the server refuses it). Both take a `default-transition`: a text line has its answer as the value each time a field it depends on changes, a text area only while it is empty or still has the answer before, so what was typed stays |
| `m-rich-text` | the Tiptap editor (see Rich text below): the `m-*` model contract (`v-model` or `model-value`, `name`, the change tint and field errors in an `m-form`, a hidden input), `light`, `placeholder`, `rows`, `enter` (`newline`, or `submit`: Enter submits the form and emits `submit`, Shift+Enter is a line break; Ctrl+Enter always submits), `mention-url`, `mention-parameters`, `record-url`, `record-parameters`, `plain` (`v-model:plain`, the plain-text toggle), `plain-toggle`, `autofocus`, `disable`, `readonly`, `image-source` (the address an image is shown by, see Images below), `ai-opt-out` (no Assist text actions; also inside any `[data-ai-opt-out]`, [Assist, AI opt-out](../ai/Assist.md#ai-opt-out)); emits `mention` with the `{id, label}` picked |
| `m-coedit` | `m-rich-text` on a shared Yjs document (see Collaborative editing below): `doc-key` (required, `WikiPage:100023`), `placeholder`, `rows`, `light`, `readonly`, `user-name` (the page's `userFullName`), `user-color` (`#rrggbb`, else one of the user id); other attributes go to the editor. Emits `status`, `saved` and `fallback`; `html()` is the editor's HTML |
| `m-scan-input` | the `scan-input` element (see Scan input below): `resolve-url` (the screen's `scanResolve`), `resolve-parameters`, `depends-on`, `allowed-types`, `scan-id-field`, `auto-submit`, `confirm`, `placeholder`; in an `m-form` it fills `name`, `name_type`, `name_scanText` and the scan id field; emits `update:modelValue` and `resolved` (`{match, parsed, scanId, scanText}`) |
| `m-drop-down` | `options`, `options-url`, `options-parameters`, `options-method` (`get` for a transition declared `method="get"`, which the renderers pass: the parameters then go in the query; else a POST), `depends-on`, `server-search` (from `server-min-length` letters, 0 unset; its answer chooses nothing on its own, but the one row for no term), `multiple`, `allow-empty`, `combo`, `submit-on-select`, `options-load-init` |
| `m-date-time`, `m-date-period` | `QDate` and `QTime` in a popup (an emptied one is `""`, not its mask); period and from-thru. In period mode the field is the base date (`_pdate`) and the period and offset selects (`_period`, `_poffset`) are in the menu of the `event_repeat` button in its append slot, which reads the choice as the range it names ("Last Month", "Last 90 Days" for 30 Days at -3; `moqui.periodLabel`, the rules of `ec.user.getPeriodLabel`) once made, with its dates in the tooltip (`moqui.periodRange`, `period.rs` in JavaScript); each offset option reads as the range it gives with the chosen period; `allow-empty` makes both selects clearable; the `date_range` button switches to from-thru (`_from`, `_thru`) |
| `m-time-range` | the `time-range` element: a range of time as two date math texts (`now-7d`, `now/d`, `2026-11-01`, `2026-11-01 08:30`; `crates/moqui-core/src/search/time.rs`), for a report query or a telemetry search. One field named by its quick range ("Last 7 days", `moqui.timeRangeName`) or showing the two texts; its menu has the quick ranges (`moqui.timeRanges` in MoquiLib.js, the list the dashboard's time picker shows) and From and Through texts to type, each with a `QDate`, and Apply. It sets `fields[fromName]` and `fields[thruName]` (`from-name`, default `from`, and `thru-name`, default `thru`) and posts them in hidden inputs; `default-from` (`now-7d`) and `default-thru` (`now`) are the texts with no parameter. In html mode two text inputs share a `datalist` of common times; in the terminal F4 lists the quick ranges |
| `m-display` | text or a read-only field (`label-wrapper`), `display`, `value-url` |
| `m-check`, `m-radio`, `m-file`, `m-field`, `m-text-find`, `m-range-find` | the other widgets |
| `m-editable` | click to edit, or Enter or Space on it: a small editor over the text (`q-popup-edit`); the text is a button in the element `label-type` names, so a heading stays one, and in an `m-field-text` box the button is named by the box's label and the text; `url`, `url-parameters`, `parameter-name`, `widget-type` (`textarea`, `text-line`, `select`, `date`, `date-time`), `load-url`, `options` (a select's `{value, label}` list, from the `option`, `list-options` and `entity-options` of the element; else what `load-url` answers: a list, or a map of key to label with `selected`, `moqui.editableOptions`), `value` (a select's current key; by default the option whose label is the text), `placeholder` (an empty text with `display-if-empty` shows it, so there is something to click). A date edits in `QDate` (and `QTime`) as `yyyy-MM-dd` (`yyyy-MM-dd HH:mm`). With `load-url` the editor starts from the value saved now, and what the user types before that value comes stays; an answer of `{value, allowEmpty: true}` adds Clear, for a value that may be empty (a select has an empty option instead). A save posts what the editor started from as `currentValue` beside the new value, so a service can refuse to write over a change of someone else; it shows the answer's `valueText`, else the chosen option's label or what was typed, and dispatches `m-editable-saved` on the document with `{id, parameters}`, for a part of the page that shows the record's changes. An answer with a `screenUrl` shows that page, as a form's does (in a peek pane too, see Peek), for a save that changes more of the page than the text. The editor closes when the save is answered; a refused one leaves it open, or opens it again, with what was typed, and starts it from the value saved now, so a second save writes over a change that the first was refused for |
| `m-link` | a screen link: `href`, `load-id`, `confirmation`, `target`; an external `href` (another scheme or host, `moqui.isExternalLink`) is a plain anchor the browser follows. A `target` other than `_self` (`target-window="_blank"`) is the browser's too: it opens a document (a `renderMode` of `html-print`, `xsl-fo`, `csv`, `xlsx`, `text` or `xml`, or a `saveFilename`; `qvt.isDocumentUrl`) at its `/apps` address, the standalone document, and any other screen at its `/qapps` address. `/qapps` answers a GET with such a `renderMode`, or of a path that ends in a transition (a PDF or download link opened in a new tab: `/qapps/<screen>/<transition>`), with a redirect to the same path and query under `/apps` (`qapps.xml` always-actions), so a print URL a screen builds under `/qapps`, or a transition link the shell opened at its `/qapps` address, reaches the document or the transition; a screen's path stays in the shell. A link to a transition whose default response is no screen (`type="none"`, a download; `url-type="plain"`) is a plain anchor to its `/apps` address (`isScreenUrl` is false) with `data-browser-navigation`, which the browser follows. Such a path reached any other way (a toast's link, an anchor a screen writes, `setUrl`) is found by the menu data, whose last entry has `leavesScreen: true` for it: the shell keeps what it shows and gives the `/apps` address to the browser, so a download leaves the page where it was and Back returns to it. A `data-confirm` attribute on any button or link is asked first. A plain anchor in server-rendered content (a wiki page's markdown, an HTML text) to a screen under `basePath` is followed in the shell at its `getLinkPath` address too (`qvt.onScreenAnchorClick`, on the document after the components), unless it has a target, `download` or `data-browser-navigation`, goes to another origin, or a component already handled the click |
| `m-container-box`, `m-box-body`, `m-container-dialog`, `m-dialog` | boxes and dialogs. A draggable `m-dialog` (the default) moves by its header with any pointer, mouse, touch or pen (`moqui.pointer`, MoquiLib.js), kept inside the window; not from a button in the header, and not while it fills a phone's screen. `m-container-dialog` (`container-dialog`) registers with the root by its `id` while mounted (`addContainer`, taken back with `removeContainer` when unmounted), so a form's `background-hide-id` (`submit-hide-id`) and `$root.hideContainer(id)` close it; its `reload` and `load` do nothing (the content is the page's). `tooltip` (the attribute of `container-dialog`, and of `dynamic-dialog` for `m-dynamic-dialog`) is a `q-tooltip` on its button, the slot button of a list cell too, and names a button without text; `keep-open` and `keep-values`: Dialogs that stay open, below; `data-dialog-id` on what opens it (a list's row keys press it) |
| `m-dynamic-container`, `m-dynamic-dialog` | a screen loaded into a container, or a dialog, with `load`, `reload` and `hide` (a container's `stay` gives up a reload on its way; a dialog's `loadWith` loads it with other values of the parameters it has), in the screen's best client mode (Loading a screen); each provides `mScreen` (the loaded screen's `url`, `path` and `parameters`) to the screen; the container's `answer(url)` is asked with the screen that a form or an in-place edit in it was answered with, and true keeps the page where it is; its `shellRefresh()` calls the screen's own `shellRefresh()` when it has one, else reloads; the dialog's button takes `button-text`, `button-class`, `color` and `button-icon` (default `open_in_new`), as `m-container-dialog` does, and `data-dialog-id`; `keep-open` and `keep-values` as there |
| `m-tree-top`, `m-tree-item` | tree: `items` is the node list or its URL (`<screen>/actions/<tree>`, posted `treeNodeId`, `treeNodeName`, `treeOpenPath`). A node's `children` is a list when it came inline (on `open-path`), `true` to load from the URL when the node is opened, `false` for a leaf |
| `m-subscreens-tabs` (also `m-subscreens-menu`), `m-subscreens-active`, `m-subscreens-panel` | the subscreen menu and the place of the active subscreen |
| `m-subscreens-wizard` | `subscreens-panel type="wizard"`: a header-only `q-stepper` with a step per subscreen of the menu data (titles, menu order; a done step's header goes back to it), the `m-subscreens-active` below it, and Back and Next (`finish-text` on the last step); `id`, `finish-text`, `next-text`, `back-text`. It provides `mWizard` to the step's forms; while the step form posts a spinner covers the step (see Layout panels below) |
| `m-subscreens-stack` | `subscreens-panel type="stack"`: the first subscreen in menu order under the others, with a `q-breadcrumbs` back to it when another is active; no tabs |
| `m-container-split` | `container-split`: a `q-splitter` of the `side` and `main` slots; `id`, `side-width` (320), `min-main` (480), `side-position` (`left`, `right`), `select-parameter`, `back-text`, `height` (by default the viewport below the split, so each pane scrolls in itself; see Layout panels below) |
| `m-menu-nav-item`, `m-menu-subscreen-item`, `m-menu-item-content`, `m-menu-icon` | the navigation of the shell; `m-menu-icon` is a menu image of type icon (`name`, `size`) |
| `m-screen-context` | the `context` element: while mounted it registers `recordEntity`, `recordId`, `title` and `selectionForm` with the root (`setScreenContext`), again when one changes, and takes them back when unmounted; `state` is what is shown now, for Assist (see Shell data and providers) |
| `m-status-bar` | the `status-bar` element (style-guide §3.3, §5.2): `bar` (what `org.moqui.ui.StatusServices.get#StatusBar` answers: `current`, `stages` with `state` done, current or todo and `color`, `transitions` with `isNext` and `isDanger`), else `status-id`, `status-type-id`, `status-flow-id`, `stages` and `allowed-status-ids` (lists or comma text) and `read-only`, which it asks of `bar-url` (`/statusBar`, the root screen's transition) and again when one changes, as a server-static screen does; `action` (the transition), `parameters`, `parameter-name` (`statusId`), `title`, `confirm` (true), `labels` (a server-static screen's `labels`, the app's titles by status id, read by `moqui.listViews.labels` as a board's `columnLabels` are: a stage, the current status and a transition without a name of its own (`named`) take the title over the description; the server-merged macros write the titles into `bar`). A stage is a `q-chip dense square`: the current one filled in its color, a done one `m-tonal` with a check, one to come outlined; a transition is a button in an `m-form` of its own posting `action` with the new status: the next stage filled primary, the others tonal (negative for those that end badly), each asking "Label: title?" (`moqui.statusBarView`) |
| `m-number-card` | the `number-card` element: a `q-card flat bordered` with the `title` as `text-overline`, the `value` (`text-h5`; `size` `sm` is `text-h6`, `lg` `text-h4`), the `delta` with an arrow, green or red by its sign against `delta-good` (`up`, the default, or `down`; no sign is muted: `moqui.numberCardDelta`), and the `icon`; with `href` the whole card is an `m-link` (`external`: a plain anchor). The `dashboard` element around cards is no component: a `div.m-dashboard` CSS grid, columns of at least its `min-width` (`--m-dashboard-min`, 200 px), each child in a `div.m-dashboard-item` (an empty one hidden, a `section-iterate`'s rows each a cell). `sparkline` (numbers with commas, or a list) draws the value's recent history under it with `moqui.sparklinePath` (MoquiLib.js) |
| `m-nav-card` | the `nav-card` element, a navigation tile: a `q-card flat bordered` with the `icon` in a tonal `q-avatar` (36 px; `size` `lg` 48 px), the `title` as `text-subtitle1 text-weight-medium` and the `text` as `text-caption m-muted`. With `href` the title is the card's link, an `m-link` (`external`: a plain anchor), and the style sheet stretches it over the card (`m-nav-card-link`), so the whole card is one link without an anchor around the others; the default slot holds the element's child links, written as text links (`m-link-text`) in a row along the bottom that stays above the card's link and is left out when there are none. Laid out by `dashboard`, as number cards are. The gallery's `NavCards` screen shows it |
| `q-chip` (no component of its own) | the `status-chip` element: a Quasar `q-chip dense square` (`size="md"`: not dense) with `class="q-ma-none m-tonal text-COLOR"`, the status id as `data-status`, an `icon` and a `q-tooltip`; the text and color the server worked out (`status-id`: the StatusItem's description and `statusColor`, else `get#StatusColors`'s guess; a color that is no color name is `grey-7`). `look="filled"`, a record's key, is `class="q-ma-none"` in Quasar's own grey, with no color. A server-static screen binds the text as the chip's `label` and the color as a `:class` over the scope; the html mode writes `span.status-chip` with `data-color`, or `data-look="filled"` (moqui-html.css) |
| `m-page-refresh` | a screen of live readings puts one in its page (a `render-mode` text) to be read again every `seconds` through the shell's `reloadSubscreens`, while the page is in view, no dialog or menu is open and no field has the focus (`moqui.pageRefreshDue`). The System home does, when its address has `refresh` |
| `m-chatter`, `m-record-files` | the `chatter` and `record-files` elements: `record-entity`, `record-id`, `default-tab`, `hide`, `id` (of the `m-dynamic-container` the panel loads into, for `submit-reload-id`). See Record panels below |
| `m-avatar` | a `q-avatar`: `image` (a face image URL; initials when it does not load), else when `user-id` is set and `qvt.config.avatarUrl` (theme `STRT_AVATAR_URL`) contains `${userId}`, that URL with the id filled in (`moqui.avatar.imageUrl`; a 404 still leaves the initials), else the initials of `name` on a color of the name (`moqui.avatar`), else a person icon; `size` (32px), `color`, `text-color`, `square`, `rounded`, `tooltip` (the name); `presence` (`online`, `away`, `dnd`, `offline`) draws a dot, and `user-id` the dot of that user's presence from the chat store (asked for once mounted), nothing without either |
| `m-record-card` | a compact card of a record: `record-entity`, `record-id`, and `card-url` (asked once per page for each record, GET with `recordEntity` and `recordId` and `card-parameters`) or `card` (the JSON itself); `dense`. See Record cards below |
| `m-html-view` | an email or other untrusted HTML body in a frame sandboxed without scripts: `html` (or `text`, a text/plain body), `allow-remote` (a trusted sender: remote images at once), `cid-map` (`{contentId: url}` of the inline images), `collapse-quotes` (true), `images-bar` (true: the "Show images" bar), `dark` (`auto`, `on`, `off`), `title`; emits `remote-images` (how many were hidden), `show-images` (the bar's button was pressed), `loaded` (`{height, blocked}`), `compose` (a `mailto:` link was clicked: `{href, to, cc, bcc, subject, body}`, the fields it has; with no listener it opens as other links do). In XML the `html-view` element. See Email bodies below |
| `m-list-views` | the views of a form-list (`views`, `view-board`, `view-calendar`, `view-tree`, `view-lanes`) and its peek pane (`peek-url`): the list in the default slot and its board, calendar, tree or lanes over the same rows. `rows` (the page's rows: the fields the views read as plain values, with `{field}_display` text), `board`, `calendar`, `tree`, `lanes` and `peek` (the settings below), `views`, `view`, `form-location` (the key of the `LIST_VIEW_` and `LIST_PEEK_` preferences), `reload` (an m-static-form-list's fetch) and `reload-screen` (its screen's data), `info-url` (`/listViewColumns`); a card is the `card_{index}` slot, else the `card` slot with `{index, row}`; a tree row the `tree_{index}` slot, else the `tree` slot, with `{t, row}`; a step of the lanes the `lane_{index}` slot, else the `lane` slot, with `{index, row}`. A server-merged list has `shown` (the view whose rows the server wrote), `chosen` (the view the `view` parameter names), `rows-url` and `rows-form` (where the rows of another view are read). See List views below |
| `m-list-view-rows`, `m-list-view-slot` | the answer to a request for [the rows of a view](#the-rows-of-a-view): `view`, `rows`, `board`, `calendar`, `tree` and `lanes` as `m-list-views` takes them, and the same slots; it draws nothing itself. `m-list-view-slot` draws one of those slots; with `read` (the number of the answer) the cells of another answer are made anew, but not while something is open or a button of them has the focus |
| `m-list-tree` | the tree of `m-list-views` (`view-tree`): `tree` (the settings below), `items` (the page's rows as `{index, row}`), `pref-key`, `find` (the list's find without the names given), `queue` (the list's changes) and `change` (a function that takes a move for it), `peekable`, `selected` and `peek-field`; emits `select` and `focusrow` (a row), `keys` (the rows shown, in order), `level` (the level it is expanded to) and `ready` (all the rows it asked for are here). See List views below |
| `m-list-lanes` | the lanes of `m-list-views` (`view-lanes`): `lanes` (the settings below), `items`, `queue` (the list's changes), `open` (a click on a step), `peekable`, `selected` and `peek-field`; emits `focusrow` (a row). See Lanes below |
| `m-tree-lead` | the start of a tree row's first cell: `t` (`level`, `parent`, `open`, `loading`, `indent` px, `deep`, `toggle`) as the indent with the guide lines of the open branches, the level's number past the deepest indent, and the chevron (or the empty gutter of a row with no children) |
| `m-elapsed` | the time since `from` (epoch millis, as a number or text, a date and time text, or a `Date`) as `h:mm`, ticking as each minute passes; 0:00 before it, nothing without it (`moqui.elapsedText`). In XML through `render-mode` |
| `m-show-all` | in a box of class `m-show-all-box`, the button that shows what in the box has no value (class `m-empty`), or hides it again: `all` (whether it starts with all shown), `preference-key` (the user preference that keeps the choice, `all` or `some`), and the labels `more` and `fewer`. An `m-editable` that gets a value there is no longer empty. In XML through `render-mode` |
| `m-markdown` | markdown text as HTML: Marked (GitHub flavored) and DOMPurify, loaded on first use; an image, video or sound of another host is a link to it, one of this site is shown (this site is the page's own address: an absolute address under another host name of the same server is a link too; a path is shown under each); `text`, `base-path` (a relative link is resolved from it), `resolve-link` (a function `(href, {kind, text, image})` that answers a new href, `{href, missing, title, className, external}`, or nothing for the default), `heading-prefix` (`md-`: each heading's id is the prefix and its words, made unique), `strip-title` (a first h1 with this text is left out), `wiki-links` (`[[path]]` and `[[path\|text]]` are `wiki:path` links, for the resolver), `mermaid` (true: a `mermaid` fenced block is drawn as its diagram through `moqui.mermaid`, with strict security, each on its own, and one that does not parse stays as its text with a warning; a drawn diagram opens in `m-diagram-zoom`), `copyable` (an icon button in the top right corner copies the markdown text); emits `outline` (`[{id, level, text}]`), `rendered` (the element) and `link` (`{href, event, anchor, preventDefault()}`, before an application link is followed; `preventDefault()` leaves it to the host, as a wiki opens a page in place). A link to another site opens in a new tab with `noopener noreferrer` (anywhere in the client, after a question that names the host when `webapp@leave-notice` is on: `qvt.onOutsideClick`), an application path goes through `setUrl` (Ctrl or Cmd: a new tab), `#id` scrolls to the heading, or to an `<a id>` of the text, whose id gets the prefix too; the text's own HTML keeps no `class` (but a code block's language), `style` or `data-` attribute; tables are in a `q-table` container as wide as the table (at most the text, where a wider one scrolls) and tables and code blocks take their tint from the text color, so both read in dark mode. In XML the `markdown-view` element, its `copy` attribute for `copyable` (html and the text modes: the text as it is). The pure part is `moqui.markdown` (`render(marked, text, options)`, `sanitize`, `expandWikiLinks`, `slug`, `resolve`) |
| `m-code` | source code with line numbers: highlight.js (core and the languages of `build/libs/refresh.mjs` `HLJS_LANGS`: Java, Groovy, Kotlin, XML and HTML, JavaScript, TypeScript, Rust, Python, SQL, YAML, JSON, Markdown, CSS, bash, diff) loaded on first use; `text`, `language` (else from `file-name`'s extension, else plain text: never guessed), `line-numbers` (true; drawn by CSS, so a copy takes the code only), `highlight-lines` (`3,5-7`, marked, the first scrolled to). Shown plain at once and highlighted when the library has loaded; a token over several lines keeps its color on each (`moqui.code.splitLines`); a file over 512 KB stays plain; GitHub's token colors, light and dark. In XML the `code-view` element (html, print and tui: a `pre`; the text modes: the code). The pure part is `moqui.code` (`languageOf`, `parseLines`, `splitLines`, `plainLines`, `trimEnd`) |
| `m-map` | a map (plans/archive/Maps.md §3.2): `js/WebrootMap.js`, the vendored OpenLayers bundle (`libs/openlayers`, ES modules named by their hash: `moqui.map.loadOpenLayers` reads `ol-map.json` for the entries, imports the main one and sets the global `MoquiOl`; the raster and projection entry is imported only by a map with a COG layer or a registered projection) and `ol.css` loaded on first use, then its `m-map-view` drawn; until then, and when it cannot load, the places as a list. `config` (an object or its JSON), `config-url` (a transition answering the effective configuration, asked with `profileId`, `layerIds`, `adapterKey`, `recordKey` and `addressPurpose`; the map-view's own view, places and pick win over it), `height` (`360px`), `pick`. The configuration: `profile` (`profileId`, `basemaps` `[{id, label, kind, url, styleUrl, attribution, attributionUrls, minZoom, maxZoom, raster}]` with `kind` `outline` (a countries TopoJSON), `style` (a MapLibre style through ol-mapbox-style), `xyz` (raster tiles), `pmtiles` (an archive of this server, its style's vector source bound to it) or `cog` (a Cloud Optimized GeoTIFF with its `raster` bands, CRS and band settings, drawn with WebGL), `basemap`, `allowedOrigins`, `notice` `{text, href, linkText}`), `layers` (IDs asked for, or `[{id, label, kind, url, attribution, visible}]` with kind geojson, gpx, kml, topojson, xyz or pmtiles), `center` `[lon, lat]`, `zoom`, `extent` `[west, south, east, north]`, `projection` (EPSG:3857, EPSG:4326 or a code of `projections`, the registered projections `[{code, label, proj4, extent, bounds}]` it registers with proj4, never fetching one; vector tiles are drawn only in EPSG:3857), `points` `[{id, lon, lat, label, precisionEnumId, precision, source}]`, `features` (GeoJSON), `pick` and `pickForm` (the name of a form of the page whose `latitude` and `longitude` fields a choice fills: the local-map dialog's Choose location), a record's `adapter`, `recordKey` and `addressPurpose`, and from the effective configuration `layerErrors` `[{id, label, reasonCode, message}]` (each named under the map with Retry when it came from `config-url`; `id` `record` is the record's place), `featuresTruncated` and `units` (`metric` or `imperial`, the scale line's), and `locationShares` (Maps › Browse's live layer, plans/archive/Location-Sharing.md §3.3: `[{shareId, role, label, ownerName, thruDate, approximate, keepTrail, latest {latitude, longitude, accuracy, ageSeconds}, trail}]`, each with a position drawn as a marker with its label and age as canvas text, its accuracy ring and kept trail, grey and dashed after five minutes without a report, and listed as text under the map; each followed on `locationShare:<shareId>` of the shell's `notificationClient` while it is shown, its `position`, `changed`, `ended` and a viewer's `revoked` pushes applied, its topic let go when it ends or the map unmounts; a configuration whose shares alone changed changes the layer without drawing the map again; so does one whose `features` alone changed, as when a page asks for those of the area that `view-change` gave, and the view stays). Without a basemap it draws the Natural Earth outline of this server. WGS84 degrees, longitude first wherever a pair or list (text shows latitude, longitude). A scale line, the attribution (escaped; links only to http addresses), a coordinate readout, keyboard pan and zoom on the focused map, Locate me (the browser's position when pressed: never automatic, kept or sent), the places as buttons that go to them, each with Copy (its latitude, longitude), a failed layer named with Retry while the others draw, and with `pick` a click, Enter at the crosshair or a typed latitude and longitude; without `pick` a click on a feature of a record or an overlay layer selects it, and so does Enter on the focused map for the feature at its center (within 12 pixels; the crosshair shows while the map has focus), the selection announced. No request outside the page's and the profile's hosts: a `mapbox://` URL is refused, a style is loaded by m-map, checked, its attributions escaped and given the local fonts' absolute template (the page's origin and `/libs/mapfonts/...`) as its `ol:webfonts` metadata and the `webfonts` option, ol-mapbox-style's requests pass a `transformRequest` allow-list (a TileJSON handed on with its attribution escaped), KML is read with an `iconUrlFunction` answering a blank icon, a PMTiles archive must be of this server (plans/archive/Maps.md §3.2). Emits `pick` (`{lon, lat}`, also the bubbling DOM event `m-map-pick`), `select` (`{id, lon, lat, label}`, with `layerId` for a record layer's feature; an overlay layer's is `kind` `overlay` with `layerId`, `layerLabel` and `description`, its label and description plain text, tags and scripts removed, shown as text, never as markup) and `view-change` (`{center, zoom, extent}`), and `live-change` (`{shares, removed}`, the live shares as the map holds them after a change, and the share an `ended` or a viewer's `revoked` push took off; a live marker selected is a `select` of `kind` `liveShare` with its `shareId`; `m-map` passes it on with its other listeners); the `notice` slot replaces the profile's notice. **Package mode** (the apps' offline Maps screen, plans/archive/Maps-Offline.md §2.5): a configuration of `{packageBase, manifest}` (an offline package's path on the shell's origin, `/__moqui-app/maps/<packageId>/`, and its `manifest.json`) is the manifest's frozen configuration with every package-relative URL resolved under that path (one that is absolute, rooted or leaves it is dropped and its layer named as failed), no allowed origin but that path (the page's own origin outside it is refused too), the label fonts and a style's sprite the package's, its PMTiles archives read by range from it, its `outline.json` the outline, and each basemap's attribution the manifest's with its source's own notice (an archive's metadata, often HTML) as plain text: no outside request; the page's view and places still win. `showPlace({lon, lat, label})` marks and shows a place a page found. In XML the `map-view` element (html and print: the places and attribution as text; the text modes: a line a place; tui: the `map` component, the places over a braille land mask). The pure part is `moqui.map` (`normalizeConfig`, `mergeConfig`, `configParameters`, `allowedOrigins`, `urlAllowed`, `refusedStyleUrls`, `localStyle`, `attributionHtml`, `sanitizeSource`, `kmlOptions`, `webfonts`, `safeHref`, `wrapExtent`, `formatCoordinates`, `parseLatLon`, `normalizeLayerErrors`, `scaleUnits`, `fillPickForm`, `plainText`, `normalizeLiveShares`, `applyLiveMessage`, `mergeLiveShares`, `liveAgeText`, `liveStale`, `accuracyRing`, `featureDetails`, `nearestFeature`, `packageBase`, `packageUrl`, `fromManifest`, `packageStyle`, `packageFonts`, `packageSources`, `loadOpenLayers`, `needsRaster`, `loadRaster`, `normalizeRaster`, `rasterStyle`, `normalizeProjections`, `registerProjections`, `drawableIn`) |
| `m-media-grid`, `m-media-viewer`, `m-media-picture` | photos by month and day or covers in equal cells, in any number, and one at full size with the ones beside it: `js/WebrootMediaViews.js` and its style sheet, loaded on first use. See [Media grid and viewer](#media-grid-and-viewer) |
| `m-media-ask` | the question when another device was at another place in a video or a book: go there or stay. See [A place that is kept](#a-place-that-is-kept) |
| `m-queued` | around the buttons of a record: the transition one of them posts waits in the page while there is no network, and the row says so. `record`, `label`, `by`, `second`, `quiet`. See [Changes that wait](#changes-that-wait) |
| `m-queued-rest` | what waits or was refused in the `m-queued`s of a name (`by`) for records that have no row in the page. See [Changes that wait](#changes-that-wait) |
| `m-book-reader` | an e-book or a PDF to read, in pages or scrolling, with its contents, marks, notes, bookmarks and a search: `js/WebrootBookReader.js` and its style sheet, loaded on first use, and `js/WebrootPdfReader.js` with the first PDF. See [Book reader](#book-reader) |
| `m-chart`, `m-mermaid` | Chart.js 4 and Mermaid 12, loaded on first use. Mermaid 12 lays diagrams out with ELK by default and needs a browser with ES2024 (Safari 17.4 or later, current Chromium and Firefox). `m-chart` takes `config`; `m-mermaid` takes the diagram in its `text` attribute (the compiler condenses the line breaks of slot content), `height` and `config`. Both it and `m-markdown` draw through `moqui.mermaid.run(nodes, config)` (loads Mermaid, `securityLevel: "strict"` unless the config says otherwise, one call at a time). A diagram asks nothing of another host: before it is drawn a node's `img:` or a participant's `icon` of one is left out, and an `<img>` in a label is a link with its words as in `m-markdown`; pictures of this site are shown. CSS in a diagram (styles, classes, its `init` directive or front matter) names only a part of the drawing, `url(#id)`: with any other `url(...)`, `src(...)`, `image(...)`, `image-set(...)`, `cross-fade(...)` or `@import` in its text, this site's too, it is not drawn and its text stays. A drawn diagram of either opens in `m-diagram-zoom` from the button in its corner (fit) or a click on it (100% where clicked): the cloned SVG in a dialog nearly the window's size on `m-pan-zoom` (`js/WebrootCode.js`, loaded then), where the wheel zooms at the pointer, a drag pans, and buttons zoom out, to 100%, in and to fit. `m-pan-zoom` takes `wheel-zoom` (a plain wheel zooms, Shift+wheel pans) and `controls` (those buttons), as the Artifact Browser uses it |
| `m-script`, `m-stylesheet` | `<script>` and `<link>` of a screen's text |

**Background submits** (`background-submit`, the `m-form`'s `submit-stay`). Every `m-form` posts by `fetch`; what loads the page again
is an answer that names it (a transition's `url="."`, which adds `screenAgain` to the answer). With `submit-stay` such an answer, when
it has no errors, loads nothing (`staysAfter`): the values sent become the form's first values (`settle`; what was typed while the save
was on its way stays an edit), the button is on again at once, the message shows, and a dialog around the form closes. Errors, and an
answer that is another screen, are as for any form. A form with a `submit-reload-id` has that container loaded and not the page
(`_screen` loads the page). Entity Watch takes the user's own save as seen and draws nothing for it, so such a form is only for a save
that changes nothing else on the page ([Practices-App-Dev](../dev/Practices-App-Dev.md#5-screens)).

**Pages updated in place** (`moqui.inPlace`; every screen but one with `update-in-place="false"` or a server-static one). A page that
is made anew after a save whose answer is that page loses its elements, its panels' data and what was typed elsewhere on it. So a
screen answers its merged `.qvt` with the header `X-Moqui-In-Place`, and `moqui.qvtHandlers` makes a component of it that takes another template text
(`inPlace.component`): Vue then compares the two and changes what differs. Elements with an `id` are matched by it, the parts of the
record layout (`m-record-header`, `-body`, `-columns`, `-main`, `-side`, `-last`) by their class, others by their place among those
beside them: give an `id` to the container, `container-row` or `row-col` around something that must stay (chatter, an open box) when a
save adds or removes something before it.

- **When**: the answer of an `m-form`, an `m-link-form` or an `m-editable` names the page shown (`inPlace.same`): the same path, and no
  parameter with another value than the address has. A parameter that
  the answer takes away (an empty one in the response, which its `screenParameters` name) goes from the address and the page; one it does not
  name stays. A parameter that the answer adds is written into the address, and the dialogs and menus opened meanwhile stay open with what
  is typed in them (`writeParameters`: the route Quasar watches keeps its `fullPath`), as they do when a list's view or its Peek pane is
  written there; a form that posts the address (`currentLinkUrl`, as a note does for its link) posts the one of now. `_openDialog` is not compared; that dialog opens once the page is drawn. An answer that names a screen over the page which opens
  it by its default subscreens (a record's own screen, where its first tab is shown) is the page too (`inPlace.samePage`): the menu data
  names each level's `defaultSubscreen` as the user has it. Where a `conditional-default` had a part in it (`defaultConditional`) the
  answer must have the address's own parameters, as with others it may be another tab; from another tab the answer is gone to. Any other
  answer loads as before.
- **What it does** (`inPlace.answer`): the dialogs and menus the form is in close, the screen is asked for once, and its text is put in
  (`inPlace.put`, through `moqui.watch.redraws`). The form saved goes on from what the page says now, so a hidden version or operation
  key is the new one; what was typed in other forms stays. In a list it goes back by itself only into the one row that is known to be the
  same record (`moqui.watch.rowKey`), else it is offered to be copied. The row is known by the key fields of its view, or by those the list
  has (`data-key-fields`: the form-list's `key-fields`, else the key of the entity its rows are values of) with what the row posts and does not show, but for versions (`...Revision`, `...Hash`, `...Stamp`,
  `expected...`); in any other list all that the row has must be as it was, also what was empty and the versions, but not an operation key. Two
  rows that are alike are not known. A row's dialog that loads a screen is known by its address in the same way: a version in it may differ only where the list's
  key fields are all in it. Every form, one without a transition too, holds what a page loaded anew would (`moqui.watch.merge`): a field its new data lacks is not posted, nor any of a row that left a
  list that is one form, and what was typed in such a row is offered to be copied. A field that the page empties shows no error before the user
  has been in it (`moqui.watch.quiet`). What no form can take any more is offered at once, with
  what is offered already; what waits for a form that is still to come is offered after 4 s, or when the page has loaded. When a further save is answered meanwhile
  the page is asked for again. When the request fails the page stays as it was, the error shows and the form can be sent again.
- **A record more or less in the address** (a link of a container that adds a parameter, a save whose answer adds or takes away one): a form that
  is of another record by it takes nothing that was typed for the one before; that is offered to be copied. Such a form is told by a value that
  no control shows: another ID there, or one that is or was the parameter's (`moqui.watch.formsOfOthers`). A value made anew each time the page is
  drawn says nothing of the record, here, in a row and where the user is asked first: `moqui.isOneTime` knows it by the name of its field
  (`...operationKey`, `operationId`, `createFormKey`, `bulkKey`), so give such a field one of these names. A page is drawn in place then too; a
  container is made anew, as it is for a parameter taken away or named with nothing in it (`rec=`).
- **Another script**: a `<script>` (or `<m-script>`) in a screen's text runs once, as it is put in the page. When the answer has other scripts than the text shown
  (another text or `src`, one more or less, also in a closed dialog), what shows it (the level of the page or the container) is made anew, with what
  was typed put back (`inPlace.anew`). A script that is the same does not run again, though what it reads from the page may be another.
- **What an agent may do in it** is told as for the same page made anew ([Assist, Acts in the page](../ai/Assist.md#acts-in-the-page)): `inPlace.templateOf`
  and `inPlace.slotOf` answer for the components and slots made here alone, and what an act loads into a container goes with the act (`refresh`'s `load`).
- **A default tab the app does not offer**: where the last screen shown has no place for a subscreen, that screen is the page.
- **A record's parent screen** that shows something of the record over its tabs (a title, a status) is asked for at the same time as the
  page and drawn in place (`inPlace.above`). One that is only its panel of tabs, or that the client keeps (`componentCache`), is not
  asked for.
- **Opted out** (`update-in-place="false"`): the page is made anew after a save, as an address that is gone to. Which screen decides:

  | The screen that says `false` | After a save that is answered with the page |
  |---|---|
  | The page's own (a tab of a record, too) | All is made anew, the screens above it and the containers in it included |
  | One above it that shows something of its own | The same |
  | One above it that is only its panel of tabs | Drawn in place, as if it did not say so |
  | That of a `dynamic-container` in the page | The page is drawn in place; what is in that container is made anew, and what was typed there is gone |
  | A file that a `section-include` takes a section from | Not read: the screen that includes it decides |

  A container's own reload (`submit-reload-id`) goes by the container's screen alone. The terminal has one screen at a time and goes by
  that one.
- **Panels that load their own data**: a component in the page with a `shellRefresh()` method is asked to read again
  (`inPlace.panels`, at the same time as the page; mr-boss's `Chatter.qvue` and `RecordFiles.qvue` have one), and a `dynamic-container`
  loads its screen again, in place unless that screen is opted out, or the new one when the page gives it another address. A link that loads
  a screen into it (`load-id`) draws it in place when the address only has more in it than now, and makes it anew for any other; either
  way the container goes on from that address. While another screen or record is on its way to it nothing is drawn in place (`goesOn`): the
  one shown is not made that other, nor its forms.
- **Lists**: rows ticked are found by their values and those a bulk action was for are cleared; the open levels of a tree are read again;
  the Peek pane stays, and shows its record again in place. A board, a calendar and a tree draw from the page's rows when the server
  wrote that view, else its rows are asked for again, as are those of a calendar's dates and of `all-rows` (`pageDrawn` of
  `m-list-views`). A page's answer waits while a card or an event is dragged or a move is on its way (15 s at most, `inPlace.WAIT`), and is
  asked for again when that was saved meanwhile (`inPlace.saves`). It also waits while something is pressed, by pointer or
  by a key on a button, until the click was handled (2 s at most, `inPlace.PRESS`), as the browser gives the click to the element that was pressed, which may be another
  record's once the page is drawn; a click whose page was drawn meanwhile does nothing. `inPlace.pressing()` is the one place that knows of a
  press, with a drag of the browser's own; a key's lasts until it goes up, and of the clicks it gives while it is held only the first one counts.
  What nobody asked for (`moqui.watch.drawSoon`) waits while `inPlace.isBusy()`: also while the mouse goes over a row or a card
  (`inPlace.pointed`), and for half a second after it a press where another record is than before does nothing (`inPlace.aimed`, `isMissed`).
  A change in lanes or a tree that waits to be saved
  stays where it was put and goes on from the page's rows ([List views](#the-changes-of-the-lanes-and-of-a-tree)). The open card of an event follows its event.
- **The template** of each page drawn is compiled in the browser with `moqui.qvt.compile`: `Vue.compile` keeps the render function of every text it
  was given for as long as the page is open, about 0.9 MB for a text of 160 KB, and this keeps none.
- **What is given once** (a link just made, a code, a draft in a form's fields) has the class `m-shown-once` on the element with it. The page is
  always drawn as it is now, so the next answer takes it away, as a page load does. An answer that has such an element is drawn though another
  save crossed it, and then the page is asked for again. An answer the user did not ask for (that one, `moqui.inPlace.reload`, a panel's
  or a list's own reload, changes of others) offers what it takes away to be copied (`moqui.watch.offer`), also with Entity Watch off: the
  element's text and the values of its fields (`inPlace.shownOnce`), so the class is on the value and not on a label beside it.
- **A `.qvue` page** (the page's own screen) with a `shellRefresh()` method reads its data again by that, called once for a save that is
  answered with the page; the levels above it are drawn in place, and the containers in it load again. The method takes new data as after the page's own saves: an
  `m-form` that stays keeps its first values, so one with a version needs a `:key` that changes. One without the method loads as before.
- **Dialogs that stay open** stay as they are, with no dialog made again in their place.
- **What is open over a row stays with its record.** Rows are matched by their place, so a dialog, a menu or a cursor in one may have another record's
  row under it after the update. It stays only where what tells the record is the same (`moqui.watch.staysOpen`, `focusStays`): the list's key fields where they
  are known and no two rows have the same (`keysTell`: a role or a date of the key may not be named), else all that its forms send or show and the user does not type, and the address they are sent to; where they have none of that, what the row itself
  has. Else it closes, and what was typed is offered to be copied. A form in a dialog keeps the version it was opened with, so that it is refused once when somebody
  saved meanwhile. A question (`data-confirm`) and the password for `recent-auth` are answered for what the form would have sent as they were asked: when it is
  something else by then nothing is sent, and the user is told to look at the page. So give a row's dialog a hidden key, or the list its `key-fields`.
- **A component that posts by itself**, or is told of a change, calls `moqui.inPlace.reload(this)` and not `$root.reloadSubscreens()`: the
  page in place when it can be, with the dialog around the component closed, else loaded as before. Its own `shellRefresh()` must not call it.
- **A component that copies a property as it is made** shows the old value after an update. It injects `mInPlace` and watches
  `mInPlace.count`, as `m-editable` does, or watches the property. One that loads what it shows reads it again then: a tree of nodes
  (`m-tree-top`; what is open stays open), an `m-form-list`, an `m-map` (it stays where the user moved it), an `m-record-card`, whose
  card is asked for again after any save, and an `m-display` with a `value-url`, once it has asked for its value. An `m-drop-down` with an `options-url` starts again with the options the page gives it, also
  when that is none; the option of a value the user chose and did not save stays. Columns the user arranged and did not save stay. `mInPlace` is null in a container, a dialog
  or a page level that loads its own screen, unless that one is drawn in place itself.
- **Not for** a server-static screen, whose template does not have the values: its page is made anew.

**Dialogs that stay open** (`keep-open` on `container-dialog` and `dynamic-dialog`; plans/archive/MR-Upgrade-Framework.md F7), for
entering several records in a row. The macros pass `keep-open` and `keep-values` to `m-container-dialog` and `m-dynamic-dialog`,
which provide themselves as `mKeepOpen` to the forms in them. A form there (`m-form`) whose answer has no errors does not go to
the answer's `screenUrl` or `redirectUrl`, and a `submit-hide-id` naming the dialog does not close it: `moqui.keepOpen.submitted`
starts the form again (its first values, but the fields named in `keep-values` as the user left them), focuses its first field
(the `focus-field` first), shows the answer's message, and loads the screen behind again as a reload of the same URL
(`reloadTarget`, so a cached server-static screen is made again too, and `reloadSubscreens`), so its list shows the new record;
a form with a `submit-reload-id` loads only that container, one with `submit-stay` loads nothing, and the dialog stays as it is. A link's hidden form
(`m-link-form`) and a row form of a list in the dialog take no part. The screen loading again makes the dialog anew, so the
dialog leaves its id, the kept values and the screen's URL in `moqui.keepOpen.entries`, and as it goes (`beforeUnmount`,
`leaving`) what the user typed since the save; the dialog made with that id, and for the same record where it is one of several with a number, on the same screen within 30 s takes them
(`take`), opens and gives them to its forms (`keptValues` as first values, `keptTyped` as typed, read in `m-form`'s
`created`), and a dynamic dialog asks for its screen again. The form started again shows no validation (Quasar's
`resetValidation` after the emptied fields are drawn, so a required one is not marked Required). The dialog made again opens with
no opening transition (`reopened`, `m-dialog`'s `instant`: `transition-duration` 0), so it shows as it was, with no flicker, until
it is closed. Esc or the close button ends the run (the entry is dropped). Plain html ignores the attributes.

**`_openDialog`**: a dialog whose id the screen's query names (`moqui.openDialogAsked`: the `mScreen` parameters of a dynamic
dialog's or container's screen, else the page's `currentParameters`) opens as it is made, after a transition's answer or from
a link; the server-merged macros also write `open-dialog` for it, and a server-static screen, whose template holds no request
data, relies on this. A dialog opens so once for the page's URL (`moqui.openedDialogs`, until the next `setUrl`): the shell
loading the screen again in place (the menu data after the screen, a keep-open save) does not open it again after the user
closed it, and one the reload took away open opens again. The URL keeps the parameter: taking it out of `currentParameters`
made the screen load again, which closed the dialog just opened.

**The focus of a dialog** goes to its default focus, else to its first field, as its opening ends. A user who has gone to another
field by then, or to a popup of one, stays there: with reduced motion the dialog looks open before that.

**A form's `focus-field`** (`moqui.formFocus`): the field is the dialog's default focus (`.default-focus`), and the form
focuses it when drawn on a screen gone to, or by a dynamic container's or dialog's load. A reload of the same screen (the
same URL again, a keep-open dialog's save, the phone width) draws its forms anew without taking the focus for 15 s, except
the form whose submit the screen answered (the entry row:
a `form-single` posting to a transition that answers `url="."`), whose field takes the cursor again, so the next line is
typed at once. The element is the shown control of that name (a drop-down's name is on a hidden select, so its search
input). As a screen is drawn the cursor goes there without scrolling the page (`preventScroll`): a record's entry row far
down leaves the header, its status and actions, in view, and the screen's keys act from the field wherever it is; in a
dialog, or after the form's own submit, the field is scrolled to as usual. A submit the server answered with its screen again
(`screenAgain`, a transition's `url="."`, whose parameters need not be the address's) is the screen again too for the first
navigation after it (`formFocus.navigate`), so no other form takes the cursor; a copy that lands on another record at the same
path is another screen. A field a form focused itself and the cursor leaves untouched shows no error (`formFocus.quiet`: its
validation is reset as the blur comes, before Quasar's first-blur check runs); a submit, or an error already shown, ends that,
so the submit's Required stays. A form-single's text field a `focus-field` put the cursor in as a screen was drawn (not after its own submit, not in a
dialog, not a list's row or add row, where the first letter is the entry's) lets
the screen's keys act while it is empty and untouched (`formFocus.placed`; see Keys), also when it has the cursor back from a dialog or
menu (`formFocus.lend`).

**A form-list's `focus-field`** (plans/archive/MR-Upgrade-Framework.md, Round 2): the first row that takes input in the field has it,
a first or second row with a transition of its own (`transition-first-row`), else the first data row (its row form's
`focus-field`, or `name_0` of a multi form), else a last row with its transition (the add row of an entry list); a display in a
row does not count. A first, second or last row with its transition is an `m-form` of its own (`<list>_last`) whose
`refocus-field` is the list's `focus-field`, or `*` (its first field) when it has none of that name: after its own save is
answered with the screen (`formFocus.again`) the cursor goes back there, so the next line is typed at once; it takes no focus
as the page is drawn. `m-static-form-list` takes `focus-field` and `focus-rows` (the rows that draw the field, in that order)
and gives the row forms it makes the same.

**The keyboard after a save** (`moqui.focusBack`): when a form's save is answered with its screen again, or with the page that is
shown (a dialog that is a screen of its own answers `url=".."`; the address may have more parameters than the answer), or reloads a
container (`submit-reload-id`), the screen drawn again has the focus on the button that sent the form, or on the control that opened
the form's dialog (for an item of a menu, the menu's button). It is found again by its label in the nearest box around it that has an
id; when the save took it away, the focus goes to the same button now in its place, else to the control in its place, but in a row of a
list to no control of another record (below).
An add row that is the last of a list's rows (not a `last-row-field` row) has the cursor in its first field after its own save,
so the next line is typed at once: the line it added has its place and its form's id, `<list>_<n>`, and it is `<list>_<n + 1>`.
A reload in place that no form asked for, or a change made elsewhere that the page takes (Entity Watch), keeps the focus of
the page's own button or link the same way; a dialog that is open while the page under it is drawn again (that change, a keep-open dialog's save) goes back to its own button
as it closes. The page does not scroll to it. In an entry of a `section-iterate`, in a row of a list and in an entry within a row that is by
the record and not by the ID or the number, which another entry may have by then (in a `section-iterate` within another each group has the
same IDs): the focus goes with the entry, in a field and on a button, after the user's own save and after a change made elsewhere. A row is
known by the key fields of its list, else by what its forms and links send. Where the entry is gone no field and no button has the focus, as
what is typed next, or a second Enter, would be for another record: after a button of a row it is on the row that is there now, from
which the arrow keys, Enter (open) and Tab go on, and else on nothing. Enter that is still held from the button opens nothing there (`moqui.listKeys.handle`).
A form's `focus-field` or `refocus-field` goes first, and a user who has gone to another control stays there. A button is off
while its save runs: in a dialog the dialog has the focus meanwhile, so Tab stays in it, and a refused save has the focus on the
field with the error, else on the form's `focus-field`, its text selected, so the correction is typed at once (`m-form`
`focusRefused`), and on its button again when there is neither.

**A box remembers** (`moqui.boxMemory`): a `container-box` with an id opens as the user left it, by the screen that holds the
box and the box's id in `localStorage` (`moqui.boxOpen`, the latest 500), over its `initial`. The macros write the holding
screen as `m-container-box`'s `memory-key` (a short hash of the location of the screen rendering the box, `screenKey`), so a
record header's box, which the record's screen holds, is remembered across the record's subscreens; without it the key is the
page's path.

**Home pins and recent records** (plans/archive/MR-Upgrade-Framework.md, Round 2; `mr-xml-screen.xsd`): two widgets for an app's
home, which the screen's load writes as a section of links (`screen/home_widgets.rs`), so every mode draws them, the terminal
as a line of links. `<saved-find-pins screen-root="component://my-app/screen/MyApp.xml" link-base=".." under="..."/>`: the
user's saved finds whose form is in a screen under `screen-root`, by description, each a link with its `formListFindId` and
the count of rows it gives (`org.moqui.ui.HomeServices.get#SavedFindPins`). The count is the list's own `actions/<form>`
request with the find, rendered as the user from `screen-root` in a transaction of its own that is rolled back, so the
list's authorization, entity filters and always-actions apply (a refusal is a pin with no count) and a refusal never marks
the home's transaction (nor keeps its authorization failure row); the first 12 pins are counted, within 3 s; counts are kept
60 s per user, active organization and find, in bounded caches with an idle expiry (MoquiDefaultConf.xml). A find whose form
name in its location is not a plain name has no pin. `<recent-records app="my-app" screen-root="component://my-app/screen/MyApp.xml"
link-base=".."/>`: the records the user last opened in the app, newest first. The shell posts the record of the screen shown
(`screenRecord`, from its `m-screen-context`) to `/apps/recentRecord` once for each record and screen, with the screen's
path under the apps root and its parameters (a peek or tree level and any credential-like name left out); `note#RecentRecord` keeps it in
`moqui.screen.UserRecentRecord` (written again only after a minute, or when its title or screen changed; the latest 50 per
user). A record is listed only while its screen still shows it to the user: `get#RecentRecords` renders the screen at its path
under `screen-root` with its parameters as the user, in the terminal's mode and a transaction rolled back (the screen's own
authorization, its always-actions, its actions read under the user's entity filters), the leaf and then each level above it on
its own, at most 6 levels, and lists the record only when a level has its `context`; a level refused shows nothing. Each render
is fenced (`ec.screen.render`'s `fenced`: the read fence, every writing transition held, so nothing it runs writes, calls out
or sends) and may only show a screen (`screensOnly`): a stored path that reaches a transition is never rendered, and
`note#RecentRecord` refuses one the webroot resolves to a transition (`ec.screen.pathTarget`). No entity the client named is
read, so the list is no oracle of what exists; a refusal keeps no authorization failure row. A record of another organization,
one deleted, or one behind a screen the user may no longer open is left out; the answers are kept 60 s per user and record,
and one listing's checks take at most 3 s. Each user reads only their own rows.

**A record's band and action rows** (MR-Upgrade §5.4): the style names `m-record-band` (on a `label`, one line of what the
record is) and `m-action-row` (on a `container` of the record's buttons) have CSS of their own in `WebrootVue.qvt.css`: the band
a heading's weight at little more than body size, inset as a box's content; a row a wrapping line of buttons with small gaps,
rows close under each other; tighter under compact density.

`m-form-list` takes `rows` (a list, or the URL of the rows, else `<current screen>/actions/<name>`), `search`, `list-name`, `action`, `multi`,
`skip-form`, `skip-header`, `header-form`, `selection` and the buttons, and slots `rowForm` (`fields`, `rowIndex`), `row` (`fields`, `rowIndex`,
`selected`), `subRow` (`row`, `subRow`), `header` (`search`, `sortBy`, `orderBy`), `headerForm`, `nav`. The answer to a rows request is a list, or a map with the
list under the name of the form and `Count`, `PageIndex`, `PageSize`, `PageMaxIndex`, `PageRangeLow`, `PageRangeHigh` keys. The server-merged
macros write the rows themselves; this component is for the screens that fetch.

The shell is a `q-layout` with a `q-header` (menu button, the launcher, the current app's title, which in an app opens the menu of the app root's subscreens, the screen path as `q-breadcrumbs`, Search,
the `+` menu, the Today, Alerts, Chat, Call and Mail buttons, the documentation, the notify history when there is no Alerts tab, and
the account menu: see Shell data and providers), a `q-drawer` with the screen menu (`m-menu-drawer`, below; `QUASAR_LEFT_OPEN`; an overlay below 1024px), and the page.
The account menu ends with Logout and a small, centered Built on MR Moqui link showing the version.
A full-height screen marks its wrapper `m-page-fill` to remove the page's bottom padding.
`moqui.contentHeight(element, minimum)` measures from the element to the bottom of its page or floating window.
`moqui.observeContent(element, measure)` watches the header and containing frame for resizes. Disconnect the observer
when the screen unmounts. The `LoadingBar` plugin runs while the root's `loading` count is above zero. `config.quasar` (brand, notify, loadingBar) is the
JSON of the theme's `STRT_QUASAR_CONFIG` resource, merged over the defaults. Quasar's `Notify`, `LoadingBar` and `Dialog` plugins are installed in
the `/qapps` shell and in the public shell (`qvt.quasarPlugins`), so a `.qvue` screen confirms with
`this.$q.dialog({title, message, cancel: true, persistent: true}).onOk(() => ...)` rather than `window.confirm` (`data-confirm` on a button stays
the synchronous confirm).

**The documentation** button lists the help of the page: the `ScreenDocument` rows of each screen on the path, which the
menu data gives each level as its `screenDocList` (title, index, and the `path` of that level's screen), so a screen's
documents show on its subscreens too, a detail screen's on each of its tabs; a title shows once. Each opens in a dialog from
`<path>/screenDoc?docIndex=<index>`, the document of the screen that has it, rendered by its location's renderer (`.md` as
markdown). The terminal lists the same in its help (F1). How the applications write them: mr-mantle's `docs/screen/README.md`.

**The drawer** (`m-menu-drawer`) draws the rows of `moqui.drawerRows(navMenuList)`, a flat list opened along the current path only,
since the menu data has only the subscreens of the path's screens. There is no row for the apps root: each app is a header row
(its icon, or the first letter of its title), with a divider between apps. The open app's rows share one tinted panel. Its top-level
screens sit at the apps' own left edge, and each deeper screen is indented 12px more, with a guide line. The screen shown (or its
active saved find) gets a bar and a stronger tint. With `QUASAR_LEFT_MINI` the docked drawer is a 56px rail of icons with their
titles as tooltips (`moqui.drawerMiniRows`): the apps and, in the open app, its top-level screens and the open one's subscreens,
each level smaller and set in 8px with a guide line; a screen with no image has its first letter. When the screen shown is deeper,
its row at the third level is marked current. The button at the drawer's foot switches between the two. The docked drawer's right
border is dragged for its width (`moqui.drawerSizes`: 180 to 480px and at most half the window, 260 by default), kept as
`QUASAR_LEFT_WIDTH`; dragged under 140px it becomes the rail, keeping the width it had for the foot button, and dragged past
that again it opens (`moqui.drawerResize`). The border is a focusable separator: the arrow keys move it 16px a press, a press
left at 180px makes it the rail and a press right opens the rail at 180px; a double click toggles the rail.
Below the breakpoint the drawer is an overlay, never a rail, with no border to drag.

**Menu groups.** A long flat menu is grouped with `menu-group` on a `subscreens-item` (or a conf mount), by default the
`default-menu-group` of the screen it mounts. The menu data has it as each item's `group`, and the drawer writes it as a small caption
above the first row of each run of siblings that share one (`row.caption`); the terminal's drawer writes the same heading. A group
does not order the items: their menu indexes do. On an app's mount under the apps root the group is the header of its suite in the
drawer: Home (indexes 11 to 17), Business (19 to 62) and Server (96 to 99). Those apps, with what is open under them, are set in by 12px below it
(`row.inset`; not in the rail, which has no captions), and an app of no group is not. It is a text for the menu alone: what a page's shell
offers goes by the app root's `suite` ([Suites](#suites)). The header shows it beside the title of an app that says a suite. Keep an app of no group out of a suite's indexes, as the header is
written again after it. System and Monitor (tools) are grouped this way, and a home's navigation catalog
(`tools/template/HomeCatalog.js`) puts an entry with no group of its own in its menu item's.

**Menus anchored to hidden elements.** A `q-menu` (or `q-popup-proxy`) whose target is an element with `visibility: hidden` does not open in
Chrome: an anchor revealed on hover (a row's actions) is hidden with `opacity: 0` (and `pointer-events: none` until shown), not `visibility`.
No `m-*` component anchors a menu that way.
The shell gives Quasar a stand-in for `vue-router` (`$router.resolve`, `push`, `replace`, and `$route`), so `q-btn to="..."` and `q-item to="..."` navigate with `setUrl`.
`moqui.webrootVue` is the root: `setUrl(url, bodyParameters)`, `setParameters(obj)`, `reloadContainer(id)`, `loadContainer(id, url, method)` (method `post`: url is a transition that changes data, POSTed with the session token, then the container reloads),
`hideContainer(id)`, `addNotify`, `getLinkPath`, the screen context: `setScreenContext(key, value)`, `removeScreenContext(key)`,
`screenContext` and `assistReach`, and the suite shell: `shellData`, `shellCounts`, `openPalette()`, `openTray(key)`, `closeTray()`,
`openQuickCreate(item)` (below).

## Shell data and providers

The suite shell (IronStone BOSS design-drawers-commons §1, impl-drawers-commons M1) reads three things from the server beyond the menu
data of the current path. Every screen location in them is a link of the page, under `linkBasePath` (`/qapps/...`); to load one as a
component (an `m-dynamic-container` tab or an `m-dynamic-dialog`) put `basePath` in place of `linkBasePath` (`/apps/...`). A link is
there only when the user may view its screen, and a shell element whose value is null or whose list is empty is hidden (R27).

**`GET /shellData`** (the root screen's transition, read-only, 401 without a user; `crates/moqui-core/src/screen/shell.rs`), fetched
once per page load:

```
{ apps: [ { name, title, image, imageType, path,                       // an app root, as the app list shows it; path /qapps/<name>
            suite,                                                     // the suite of apps it is of, or null (Suites, below)
            menu: [ { title, path, image, imageType, depth } ],        // its menu, depth 1 and 2, each entry followed by its children
            providers: {
              quickCreate:      [ { kind, label, icon, url, requiresRecord, sequence } ],
              todaySources:     [ { service, label } ],
              paletteActions:   [ { label, icon, url, sequence } ],
              paletteTypes:     [ docType ],
              paletteSources:   [ { group, label, icon, prefix, idPattern, sequence } ],   // no service name
              notificationTopics: [ topic ],
              keymaps:          [ { scope, keys: [ { keys, label, url, action } ] } ],
              accountMenuItems: [ { label, icon, url, sequence } ],
              fileOpeners:      [ { name, label, icon, url, extensions: [ ext ], dialog, sequence } ] },
            pageParameters: [ name ],                                 // the root's page parameters, when it declares any (below)
            followsPage: true,                                        // when which kinds it offers follows their values
            recordScreens: { chatter: { url, renderModes } | null,     // the theme's record panels this app root mounts (R5)
                             recordFiles: { url, renderModes } | null } } ],
  shell: { trayToday, trayChat, trayNotifications, quickCreate, mailScreen, messagesScreen,   // links, or null
           chatterScreen, recordFilesScreen },                                     // subscreen names under the current app root, or null
  counts: { ... } | null,
  suites: { <suite>: { shell, counts } } }                                         // each suite with a shell of its own (Suites, below)
```

- `apps` are the subscreens of the apps root (`/apps`, `webroot/apps.xml`) in menu order that are in the menu, need no parameter (none is
  `required`; an optional one leaves the app in the shell) and that the user may view, each authorized as the menu data authorizes a subscreen (a grant on a screen reaches the screens below it). An app
  root that does not load, or whose providers fail, is logged by name and location and left out; the others are answered. `menu` lists
  what the drawer would to depth two, with the menu data's checks (`menu-include`, which may be an expression run per request, authorization, a required
  parameter left out); a disabled entry is left out. The menu entries are the palette's Screens group.
- `providers` are the app root's `<shell-providers>` (`mr-xml-screen.xsd`): labels localized, each list in `sequence` order (none counts as
  0), absent text as null. A quick-create kind with no `screen` opens the theme's `STRT_QUICK_CREATE` screen with `kind` added to its query;
  with neither it is left out. `parameter` children are added to a link's query. A provider whose screen the user may not view is left out,
  and one whose screen does not exist is logged and left out. `requiresRecord` kinds are offered only while `screenContext.record` is set.
  A quick-create kind with a `condition-service` is offered only when that service, called as the app root that declares the kind (its
  authorization and entity filters, a transaction of its own) with `kind`, answers `offer` true for the session's user
  (`org.moqui.ui.ShellServices.offer#QuickCreate`); false, no answer, or a service that fails or is missing leaves out that kind alone,
  and a failure is logged with the app, kind and service. It runs on each `getShellData`, and `getShellProviders` keeps its answer as
  it keeps the rest (below). Where the root also has a `context-service` and page parameters, the answer is for what the page was opened
  for: the entry says `followsPage`, and the client, which sends the values of its address with the first ask, asks again when the page has others.
  A `file-opener` may have one too, asked with its `name` as `kind`.
  `action` of a key is a client action of the shell (`palette`, `quickCreate`) for a key with no `url`.
- Another component adds to an app root's providers with a `screen-extend` of it: each child merges by its element and key (a
  quick-create by `kind`, a palette source by `group`, a key of a keymap by `keys`, a file opener and a provider hook by `name`; the XSD's
  `screen-extend` lists them). An equal key is replaced where it was, a new one is added at the end, and labels never key.
- The provider hooks (`inbox-source`, `record-link` and the others of plans/archive/Comms-Framework.md §3.3) are not in the shell data: the
  server calls them through `org.moqui.ui.ShellServices.call#Providers`, each as the app that declares it, and combines what they
  answer (`results` with each `sourceId`, `failedParts`, `unavailable`); `get#Providers` lists them. Both work outside a render (a
  service, a job), from the apps the current user may open.
- `shell` are theme values of the user's theme for `STT_INTERNAL_QUASAR`, found as a render finds a theme (the user's `UserScreenTheme`, a
  group's, the type's `enumCode`, a `DEFAULT` theme of the type) and `DEFAULT_QUASAR` when there is none. They are sent here and not in
  `moqui-config`. `STRT_TRAY_TODAY`, `STRT_TRAY_CHAT`, `STRT_TRAY_NOTIFICATIONS`, `STRT_TRAY_DIALER` (the tray's Call tab, which counts the missed calls), `STRT_QUICK_CREATE`, `STRT_MAIL_SCREEN` and
  `STRT_MESSAGES_SCREEN` (the header has one button for mail and messages: it opens the Mail screen, and the Messages screen only when no Mail
  screen is set) and `STRT_CALLS_SCREEN` (the missed calls, whose count is `calls`) are screen paths under the apps root; `STRT_CHATTER_SCREEN` and `STRT_RECORD_FILES_SCREEN` are subscreen
  names that every app root mounts (`Chatter`, `RecordFiles`), loaded as `<current app root>/<name>?recordEntity=&recordId=` so the app's
  authorization applies (R5).
- `recordScreens` are, for `chatterScreen` and `recordFilesScreen` of the theme, that subscreen of the app root (`/qapps/<app>/<name>`)
  with its `render-modes` as written (`["all"]` without the attribute), when the app root mounts it and the user may view it there;
  null otherwise, which is no error (the tools have no Chatter). A subscreen that does not load is logged and null.
- `counts` is what `org.moqui.ui.ShellServices.get#ShellCounts` answers for the user: the `counts` map of the service the theme names in
  `STRT_SHELL_COUNTS_SERVICE`, called with `userId`, with authorization disabled (the theme names it, it reads only that user's rows, and
  no app's authorization covers it), in the user's time zone and locale. The keys the shell reads, each a number or a map with a `total`:
  `today`, `chat`, `email` (external mail unread), `messages` (internal messages and the mailbox posts delivered to the Inbox),
  `notifications` (unviewed in the Notifications inbox, approvals included), `approvals` and `updates` (unviewed in the Updates inbox,
  which no header badge shows). Null when the theme names none, or the service is missing or fails (logged once per service name).

**`sri.getShellProviders(kind, everySuite)`**, for a screen that only reads the providers (the tray's Today panel reads `todaySources`, the
Notifications panel `notificationTopics`): `{apps: [{name, title, image, imageType, path, providers}]}`, the apps and providers of
`getShellData` without the menus, record screens, theme values and counts; with `kind` (`quickCreate`, `todaySources`,
`paletteActions`, `paletteTypes`, `paletteSources`, `notificationTopics`, `keymaps`, `accountMenuItems`, `fileOpeners`) each app's `providers` holds
that list alone, and another kind is an error. With `everySuite` true it has the apps of every [suite](#suites), for a choice among all of the user's
apps (the one to start in). It is kept per session (visit), user, locale and theme, and by the page parameters where an app `followsPage`, while the app root screens are
current (a screen file changed in development, an app added) for up to ten minutes, and dropped on a login or logout in the session;
no user gives no apps. `getShellData` is unchanged.

**`GET /shellSearch?text=&groups=&limit=`** (read-only, 401 without a user): the palette's provider groups.

```
{ groups: [ { group, label, icon, prefix, rows: [ { title, subtitle, icon, url } ], moreUrl } ] }
```

The server runs the `palette-source` services of the apps the user may open, and only those: a request names groups (`groups`, a comma
list of group names, to narrow the search, as the client's prefixes do), never a service. The groups are in source `sequence` order across
the apps; the same group and service registered by two apps runs once. An empty `text` runs nothing. A source with an `id-pattern` runs only
when the whole text matches it. A source that fails is logged by group and service and left out, and so is one that answers no rows.
`limit` is the rows per group, 5 by default (at most 50).

**A palette source service** takes:

| In | Type | |
|---|---|---|
| `text` | String | the search text, trimmed |
| `limit` | Integer | the rows wanted |
| `docTypes` | List | the `palette-type` document types of the apps the user may open (for `search#Universal`) |
| `idMatch` | Boolean | true for a source with an `id-pattern` (the text is an id); absent otherwise |

and answers `rows`, a List of Maps (`title`, `subtitle`, `icon`, `url`, a `/qapps` link; text or empty), of which the first `limit` are used,
and optionally `moreUrl`, the link of the full search for the text. The service runs as the user, with the user's authorization and
entity filters, so it shows only what the user may see. `example.ExampleServices.search#GalleryEnumerations` is a small one.

**The `shellCounts` topic.** `org.moqui.ui.ShellServices.publish#ShellCounts(userIdList)` sends each user a NotificationMessage on the topic
`shellCounts`, not persisted and with `showAlert` false, whose `message` is the counts map (as `counts` above). A user gets at most one every
two seconds: requests inside that window fold into one send at its end. Inside a transaction the request waits for the commit, and the
sends are made on a server thread, so the caller never waits for the counts. The EECAs and SECAs on the records the counts read call it.

**The `emailSyncProgress` topic.** While `org.moqui.mail.EmailClientServices.sync#EmailAccount` fetches mail it sends the account's owner
and members a NotificationMessage on the topic `emailSyncProgress` (not persisted, `showAlert` false), at most one a second and one when
it ends, whose `message` is `{emailAccountId, done, folderCount, foldersDone, folderName, folderPath, folderKept, folderFetched,
folderToFetch, folderPending, fetched, toFetch, pending}`, with `outcome`, `message` and `newCount` when `done`. A screen listens with
`moqui.webrootVue.notificationClient.registerListener('emailSyncProgress', fn)` and shows, for a first sync, "Syncing {folderKept +
folderFetched} of {folderKept + folderPending}". A sync with nothing to fetch sends nothing.

**`GET /shellCounts`** (read-only, 401 without a user): `{counts}`, what `get#ShellCounts` answers for the current user (null without a counts
service). The shell asks it every five minutes while the notification socket is down.

**Notifications.** A notification on the socket (topic `notifications` of the client, the wrapped message of `NotificationMessage`) has,
beside Java's keys (`topic`, `subTopic`, `sentDate`, `notificationMessageId`, `topicDescription`, `message`, `title`, `link`, `type`,
`persistOnSend`, `showAlert`, `alertNoAutoHide`), `reasonEnumId` (`NotificationReason`: `NrMention`, `NrAssignment`, `NrApproval`,
`NrDateAlert`, `NrReminder`, `NrComment`, `NrSystem`), `recordEntityName`, `recordId`, `actorUserId` (the sender unless set), `appName` and
`inboxEnumId` (the topic's `NotificationInbox`: `NinNotifications`, the default, or `NinUpdates`). A sender sets them with
`ec.makeNotificationMessage().reason('mention').record(entityName, id).actorUserId(id).appName(name)`. The screens read the current user's
notifications only through `org.moqui.ui.NotificationServices`: `get#UserNotifications` (by inbox, reason, app, topic, read state, dates,
text, approvals waiting; paged; with the unread of each inbox and the approvals waiting), `mark#NotificationsViewed` (ids, or all of an
inbox, which leaves the approvals waiting: an approval is decided, not read), and `approve#NotificationMessage` and
`refuse#NotificationMessage`, whose decision is final for the message (every recipient's row is marked viewed, so the others no longer
see it waiting; an approval that each of several users decides is a message per user), which call the services the topic names
(`approveServiceName`, `refuseServiceName`) with `recordEntityName`, `recordId`, `message` (the messageJson map) and, for a refuse,
`reason` (required when the topic has `refuseReasonRequired`). A topic whose approve service asks for a recent sign-in says it
with `approveRecentAuth`, so a page asks before it sends ([Recent-Auth](../security/Recent-Auth.md#money)). A topic with
`approveAtLink` (a page review) is approved only on the page its link opens, where its change is shown: a list has that link in place of
Approve, and `approve#NotificationMessage` refuses it ([Entity-Watch](../logic/Entity-Watch.md#a-review-of-a-page)).

**Screen context.** The `context` element (`<context record-entity record-id title selection-form state/>`) writes an `m-screen-context`; in a
server-static screen its attributes are bound over the screen's actions data. The root keeps the registrations of the mounted ones in
`screenContexts` and exposes the latest as:

```
screenContext: { path, parameters,                         // currentPath (/apps/...) and currentParameters
                 record: { entity, id, title } | null,     // with an entity and an id (also screenRecord)
                 selection: { form, ids } | null,          // the selection-form list and the values of its selected rows
                 filters: [ { form, parameters } ] | null, // the current parameters that are find fields of a list or find form
                 forms: [ { name, kind, fields, findFields?, rows? } ] }   // kind form, find or list
assistReach: ["m-canvas", "m-tray"?, "m-quick-create"?]   // ids Assist may reach: the q-page-container, the tray while open, the
                                                           // quick-create dialog while open; never the header, drawer or palette
```

`state` is for an agent: what the screen or a component of its own shows now, at most 20 short values by name. In XML it is an
expression that gives a map; a `.qvue` component writes `<m-screen-context :state="{selected: ids.length, unsaved}"></m-screen-context>`,
which with no other attribute adds to the screen's context and takes the place of none. The mounted ones are in `moqui.screenStates`,
which Assist reads when a message is sent ([The page state](../ai/Assist.md#the-page-state)).

`forms` comes from the forms mounted now (`moqui.screenForms`: each `m-form`, `m-form-link` and `m-form-list`, and the `m-checkbox-set`
of a list's selection; `moqui.screenFormsContext` gathers them): a single form by its name with its field names, a find form (`m-form-link`)
as `find`, and a list as `list`. A list is known by its `<list>_table` element: its row forms (`<list>_<n>`) fold into it (`fields`, `rows`)
and its header find form (`<list>_header`) gives `findFields`; an `m-form-list` and a multi form are lists too. `filters` are, for each list
or find form, the current URL parameters with a value that are its find fields (with their `_op`, `_not`, `_ic`, `_from`, `_thru` and period
companions). `selection.ids` are the values of the checked rows of the selection-form list (`rows` for an `m-form-list`). A dialog's
screen with a context registers after the page's and is the latest until it is unmounted.

### Suites

A server may have several suites of apps, as IronStone BOSS for a business and IronStone HOME for a household, and one person may use both.
The shell of a page is that of the suite of its app. An app root says which it is of:

```xml
<shell-providers suite="home" context-service="ironstone.home.ContextServices.enter#Provider">
    <shell-suite tray-today="Today/Panel/Today" quick-create="Today/QuickCreate" counts-service="ironstone.home.TodayServices.get#ShellCounts"/>
```

- `suite` is one name for all roots of a suite. A root that says none is of every one: its providers are offered everywhere, and its pages
  (Maps, System) keep the suite the person came from.
- `shell-suite`, on one root of the suite, is its shell: the screens of its tray and buttons and its counts service, in place of the theme's
  values, for whoever may open that root. A screen it does not name is one the suite does not have. A suite with none has the theme's shell,
  as every page has where no app says a suite. `chatterScreen` and `recordFilesScreen` stay the theme's.
- `context-service` sets what the root's providers are of (`org.moqui.ui.ShellServices.enter#ProviderContext`), since a provider does not run
  the root's `always-actions`: it is called before one, as the app, with `appName` and the [page parameters](#page-parameters) of the root that the
  request's header names, once for each app in one search or call. An answer of `available` false leaves the root's providers out.
- What a provider or a context service sets in `ec.user.context` ends with it, and so does what a render within a request or a service sets.
  A provider begins with the user context of the page, one of another suite than the page's with an empty one.

**What the server leaves out.** On a page of a suite, the apps of another are left out of `getShellData` and `getShellProviders` as a screen reads
them, of `/shellSearch`, of `/apps/recentRecords` (`get#OtherSuiteApps`), and of the providers `call#Providers` and `get#Providers` find, before what two apps register is taken once. `/shellData`
itself lists every app with its `suite`, for the client that goes from one to the other. `sms-consent` asks every suite: what the owner of a number
agreed to is the same in each. So does `call#Providers` with `everySuite` true, for what is of no suite itself, as the events a meeting is for; not for
`chat-target` and `call-target`. Where every suite is asked, what apps of two suites register under one name is asked once in each.
A notification topic that only apps of the other shell register is neither listed, counted nor marked read on a page of this one
(`get#OtherSuiteTopics`), nor set up there; one of both, or of no app, is in both. So a user whose other suite has no shell of its own finds its topics here. `/shellCounts` and the `shellCounts` push have the theme's counts as ever, and
each suite's own under `suites`. A counts service that counts by what a page is opened for (a [page parameter](#page-parameters)) finds it in a request; a push is of no
page, so there it names the counts that it cannot tell in a list `byPage`: the client keeps the ones it has, and the page asks for its own (`/shellCounts`), as it does when
it is opened for another value. A null count is one that failed or that there is none of: it is taken as it is, and nothing is asked again.

**Who may be reached** (`chat-target`, `call-target`). A page of a suite asks the providers of that suite: a colleague is reached in the business's apps
and a relative in the household's. Without a page (an XMPP client, an invite link, a job), and on a page of no suite, a person is refused only when every suite
with a provider refuses them; `refusedUserIdList` of `call#Providers` is that answer. A provider that fails, or whose app is not available, refuses
everybody in its suite. A suite with no provider of the hook does not answer for the others: their providers are asked. A provider may also
name in `allowedUserIdList` whom a [guarded account](../ai/Guarded-Accounts.md#people) reaches though they share no chat room; what its own suite, or a
provider of no suite, refuses is not in the answer of `call#Providers`.

**How a request says its suite.** By its path, where that is under an app root that names one. For the rest (`/shellSearch`, REST, Maps) the client sends
the suite of the page in the header `X-Moqui-Suite` (`moqui.request`, `moqui.tabHeaders()`; the terminal and the native clients too). The header is the
caller's word, and [chooses only among what the user has](../security/Attack-Surface-Web.md#the-suite-of-a-page).

**In the client.** `pageSuite` is the suite of the page: the current app's, else the one this tab was last in (`sessionStorage`; a new tab the browser's
last), else the user's only one. The tray, the header's buttons and `shellCounts` are those of `shellSuite` (the suite when it has its own shell); the
`+` and account menus, the go-to keys, the notification topics, the openers of a file and the palette take the providers of `suiteApps`. A tray tab open while the suite
changes shows the other suite's screen, and so does a tab in a window of its own. What was opened in the tray of the suite left stays mounted, out of sight, and the
windows of tabs the other has not are hidden (`trayScreens`, `changeTrayShell`): back there each is where it was, with what was typed in it, and is
refreshed. `moqui.call.appRoot()` is the Comms app of the suite, of those in the page's settings (`calls.appRoots`; [Links to Comms](../tools/Comms.md#links-to-comms)). The drawer and the App List list all apps. The terminal does the same as its screen changes apps, and the desktop shell is of the suite of
its Comms app. Beside the app's title the header has the name of its suite, its [menu group](#the-components-the-macros-write) in the
drawer, for who has apps of more than one (`headerSuite`: Commons · Home).

### The shell in the client

`m-qapps-root` fetches `/shellData` once when the page starts and again after a re-login, and keeps it as `shellData` (`shellCounts` holds the
latest counts). The header, left to right (IronStone style-guide §2.2, design §1.2):

- **Launcher**: the theme's logo as a button to the AppList ("All applications"); the drawer lists the apps. The title is the current app's (`currentApp`, the first path name), the theme's outside one.
- **Search** opens the palette; a label and the key hint (Ctrl K, ⌘K on a Mac) from 1024 px, the icon alone below.
- **`+`**: the `quickCreate` kinds of every app of the page's [suite](#suites), the current app's first, once per link; a `requiresRecord` kind only while there is a record
  in the screen context. A kind opens its link (as `/apps/...`) in `m-shell-quick-create`, an `m-dialog` with an `m-dynamic-container`, with
  `recordEntity`, `recordId` and `recordTitle` from the screen context. An `m-form` in it with no `submit-hide-id` closes it when the answer has
  no errors (it injects `mSubmitHide`); going to another screen closes it too. A quick-create screen answers its form with JSON (messages in
  `messageInfos`) and no `screenUrl` to stay on the page (example `Gallery/QuickNote.xml`), or with a `screenUrl` to open the new record. With
  `shownOn`, the paths of the pages that show what was made (`["/apps/Today/Home"]`), the page under the dialog is drawn again in place when it is
  one of them or below one; it is never loaded anew for that. An answer that refuses a form, as somebody else was first, may have it too
  (`ec.message.addError` and `ec.web.sendJsonResponse({shownOn: [...]})`): the page behind shows what is so now, the form in its dialog keeps what was typed and the chosen
  files and has the version of now, so it is sent again knowingly. For that the dialog has one place and `id` in the page whatever the state of the record is; one that the page no
  longer has offers what was typed in it to be copied (example mr-home's `Repairs/RepairDetail.xml`). A
  message info may carry a `link` and `linkText`: `{messageInfos: [{message, type, link, linkText}]}` notifies with a button (`linkText`, "Open"
  by default) that follows it (`moqui.openLink`: an app link through `$root.setUrl`, an external one in a new window; a script that opens an
  outside address itself does it in `moqui.askOutside(url, open)`, which asks a [guarded account](../ai/Guarded-Accounts.md#links-to-other-sites) first), so a quick create can
  offer the record it made and stay. A transition's `<message>` has no link; `moqui.notifyMessages` takes texts and maps alike.
- **Today, Alerts, a divider, Chat, Call, Mail** (`headerCounters`): each only when its theme value is set (R27). Today, Alerts
  (`m-counter-notifications`), Chat and Call (`m-counter-dialer`) open the tray on their tab; the tray's tabs have the same order, names and icons.
  - *Mail and messages* are one button (`m-counter-mail`) to `shell.mailScreen`, the unified inbox. Its badge is the sum of `email` and
    `messages`, and its tooltip and `aria-label` give each ("Mail: 3, Messages: 2"). A user who may open only one of the two screens gets that
    one's button and count: `m-counter-email` to `shell.mailScreen`, or `m-counter-messages` to `shell.messagesScreen`.
  - *Call* counts the missed calls (`calls`) when `shell.callsScreen` is set. While there are some, the Call tab starts with a Missed calls
    link to that screen. Without a Call tab the button is a link to the screen (`m-counter-calls`).
  - *Narrow windows.* Below 800 px Today, Alerts and Chat are one tray button (`m-counter-tray`, the Alerts icon) whose badge is their sum and
    that opens the tray on its last tab (its tabs switch). Below 600 px Call is there only while there are missed calls, or
    where Call is the tray's only tab, and the app title gives way to the launcher.
  - Badges are `shellCounts.today`, `notifications`, `chat`, `calls`, `email` and `messages` (a number, or a map's `total`); `updates` has no
    badge. Without an Alerts tab the notify-history menu stays. The screen history is the palette's Recent while the server lists no recent
    record.
- **Account menu**: the user's avatar with their presence dot as its button; in the menu, the status (`m-user-status-menu`, below) after the user's
  name, then the `accountMenuItems` of every app, **Reports of errors and use** while the server offers a choice (`reportsUrl`;
  [Client events](../tools/Monitoring.md#client-events)), **Account** (`m-account-site`) for an account from outside that is a customer of a public site
  (`accountUrl`: its account page there, in a new tab), Dark/Light, **Theme** (see Themes) and **Appearance…**. The Chat button has the user's own dot
  too. The right `q-drawer` slot stays free for Assist (R1).

**Tray** (`m-shell-tray`, id `m-tray`): the drawer at the right, a `q-page-sticky` at the right of the canvas, inside the
`q-page-container`, over the screen; the full width below 600 px. From 600 px its left border is dragged for its width as the left drawer's
right border is (`moqui.traySizes`: 360 to 720 px, 400 by default), kept as `QUASAR_TRAY_WIDTH` once it is
let go. It is at most two thirds of the page's space between the docked drawers (the menu's, Assist's), which `m-shell-tray` measures
(`trayRoom`), but not under 360 px for that: in a space narrower than 360 px it lies over the menu's drawer too, and where the window has not
even that beside Assist it is narrower, so that its border stays in reach. The width kept is the user's own, and comes back with the room.
The border is a focusable separator: the arrow keys move it 16 px a press. A handheld screen, and the tray undocked as a window, have no
border to drag. A tab per tray screen of the theme; each is an `m-dynamic-container` of its link (as `/apps/...`) mounted on
its first opening and then kept, so its state lasts across navigation. The root keeps the open state, the tab and each tab's scroll (also in
`sessionStorage`, for a reload). Esc and the close button close it. On the notification socket, `shellCounts` sets the badges and reloads the
open tab; `todayItems` reloads Today, a `chatRoom:` topic Chat, and `notifications` or an app's `notification-topic` Alerts. A reload keeps
the tab's content until the new one is there (`m-dynamic-container.reload`). While the socket is down the counts are fetched every five
minutes (`/shellCounts`) and the open tab reloaded. **A tab's screen that refreshes itself**: when the component the tab loaded has a
`shellRefresh()` method, the tray calls it instead of mounting the screen again (`m-dynamic-container.shellRefresh`), so what it shows stays (an
open chat room, a half-typed text or number, the focus); a `.qvue` tray screen that listens to the chat store refreshes its lists there, and
the Dialer reads its recent numbers again, and whether and from which numbers the user can call. A tab's screen loads in its
best client mode, so a `STRT_TRAY_*` value names a `.qvue` screen without the extension. **Undock this tab** (`#m-tray-undock`, in
the strip; not below 600 px nor on a handheld screen) makes the current tab a float of kind `tray` (400 by 560, its label
and count badge) and takes it out of the strip; each tab floats on its own, and the root's `trayFloating` and
`trayDockedTabs` say which. The tab's body is held in a teleport, so its screen is the same instance (a chat's draft stays)
and its scroll is put back. Dock, or dragging the float to the right edge (the tray panel's place, outlined Dock before
the drop), puts it back and opens the tray on it; Close puts it back in the strip and leaves the tray
as it was. The header's Today, Alerts, Chat and Call buttons show, raise or hide a floated tab's window in place of the
tray; with every tab floated the tray has nothing to open. A floated tab reloads as a docked one (`shellCounts`, its
topics, `reloadTrayTab`); Esc still closes the tray and never a float; its links still open in the page. Which tabs float
is kept with the float places and comes back at a load. The tray's open state stays in `sessionStorage`.

**Undock drawer** (`#m-tray-undock-group`) floats all remaining tabs together as `trayGroup`. The header buttons
raise the window containing the requested tab. Dock a separate tab to return it to the group wherever it is.
Dock the group to move it back to the right edge. When the last tab leaves, the empty group hides until a tab returns.

**Palette** (`m-shell-palette`, id `m-palette`): a `q-dialog` at the top, Ctrl+K or Cmd+K anywhere but in a rich-text editor (which keeps
Ctrl+K). Groups (`moqui.shellPalette.groups`): Recent before any text; then Screens (the
apps' menus by title), Saved finds (the current menu data's), Actions (the apps' `paletteActions`, then the + menu's kinds as "Create: <label>", which open the quick-create dialog, but
a kind whose screen a `palette-action` already names), and the `shellSearch` groups, asked
250 ms after the text stops changing, each up to five rows with a "more" row to its `moreUrl`. `>` shows the actions alone, `:` the screens
alone, and a source's prefix (`@`, `#`, `~`) only its sources' groups (`groups` of the request). The current app's switchers, its
sources with a prefix (`paletteLead`, `moqui.shellPalette.leadGroups`: Comms' Chat rooms, the gallery's `~`), come first with no
prefix, before Screens, so a few letters and Enter open one (Comms-Messaging §3); another app's keep their place. The arrow keys move,
Enter opens the selected row (the first by default), Ctrl+Enter or Cmd+Enter opens it in a new tab; Enter typed with the text, while a
lead group may still answer, asks the search at once and opens its first row when the answer comes. Each opening starts empty. The
desktop and mobile shell has the same palette ([Desktop-Client](Desktop-Client.md#bundled-screens-and-app-windows)).

**The palette's Recent** (round 3; `moqui.shellPalette.recentRows`) is the records the user last opened that they may still see, as an
app home's `recent-records` lists them (Home pins and recent records, above), so the palette and the home agree across tabs, sessions
and the terminal: `/apps/recentRecords` answers `HomeServices.get#ShellRecentRecords`, the user's records in every app under the apps
root, newest first (15), each checked with its app's root (the apps root's subscreen of that name) as the screen root, so the two
share the kept checks. A row is the record's title under its app's title, to its screen with its parameters. On a page of a [suite](#suites) the records of another suite's apps are left out before the 15 are taken. The palette never waits
for it: the shell asks as the palette opens once the answer is a minute old (`recentDue`), in the background, and shows the answer it
has; a page asks a moment after its shell data only once the palette has been opened in the browser session (`recentUsed`,
`sessionStorage`). An answer that comes while the palette is open is shown from its next opening, so no row moves under the user.
While the answer is fresh an open asks nothing, and the server's checks are kept a minute too, so no screen is rendered on each
open. A record the tab shows goes first at once (`recentNoted`), before the next ask lists it, and the record of the screen shown is
left out. With no answer yet, or an empty one, Recent is the screens of this page before the current one, those of the suite. It is asked anew
once the page is of another suite.

**Keys** (`moqui.keymap`, design §1.7): `registerScope(scope, bindings)` returns the function that takes them back; a binding is
`{keys, label, run(event), action, when(), notInEditor}`, keys like `Mod+K` (Ctrl or Cmd), `Ctrl+Shift+A`, `Esc`, `?` or the chord `g c`
(1.5 s). A screen's or `.qvue` component's scope is tried before `global`; a text input, select or editable element keeps the single keys it
types; while a dialog is open single keys wait. The shell's own: Mod+K the palette, Esc closes the top back layer, else the tray, when no
dialog or menu is open (Quasar closes those), `?` the overlay of the keys on now (a scope's name is its heading there, in the user's language), `c` the current app's first `+` kind. The apps' `keymap` providers: an empty or `global`
scope everywhere, another while its app is the current one. The `KEYMAP` user preference (`config.preferences`) changes keys:
`{"global": {"palette": "Mod+P", "g c": "g x"}}`, by scope, the binding's `action` or else its keys.

**The screen's keys** (`shortcut` on a `link`, `container-dialog`, `dynamic-dialog` or `submit`; plans/archive/MR-Upgrade-Framework.md
F2): the screen macros (`ScreenQvt.js`, `ScreenQvtStatic.js`) give the element that is pressed `data-shortcut` and
`aria-keyshortcuts`, and show the key in the button as a small `m-kbd m-shortcut`; a dialog takes it as its `shortcut`
property and puts both on its button. A key in a form-list row, or one that is not one character, is left out.
`moqui.keymap.screenBindings()` reads them from `keymap.screenDoc` (the page's document, set by the shell) at each key: the
elements in the open dialog or menu (the last `.q-dialog` or `.q-menu`), else those outside them, shown and enabled, the
first of each key, in the scope `screen` (the `?` overlay's "This screen"). A capital letter is the letter with Shift. A
letter typed alone (no Ctrl, Alt or Cmd) with Caps Lock off is matched by the character typed (`KeyboardEvent.key`), so a
key event of `B` with no Shift (an automation's) is `B`; with Caps Lock on (`getModifierState("CapsLock")`) the letter and
the Shift key decide, so Caps Lock changes no key: `g` chords, the row keys and `b` act as `g` and `b`, and Shift+b is `B`
(what Shift does with Caps Lock to the character is the system's, so the key is not read then). With Ctrl, Alt or Cmd the
Shift key counts. The terminal reads the character its terminal sends, where Caps Lock with b is `B` (TUI, Keys). A `status-bar`'s `shortcuts` (`OrderApproved:a, OrderCompleted:F`) put a key on the button of each status
it may move to (`m-status-bar`'s `shortcuts`, `moqui.statusShortcuts`), pressed as its click, with the button's confirmation, or, where a click does not ask (`confirm="false"`), with
one for the key alone (`data-shortcut-confirm`, `keymap.press`).
Precedence: a registered binding always wins (the shell's, an app's keymap, a screen's or a `.qvue` component's scope): the
screen's keys are tried only when no binding used the key or started a chord with it, so `g` stays the go-to prefix and `c`
the shell's create; the `?` overlay leaves out a screen key that a binding takes, and a chord whose first key a binding
takes alone. Like the other single keys they never act
while focus is in a text field; unlike them they act in an open dialog (on that dialog's keys). A press is a click on the
element, so a confirmation, a disabled state and the dialog's opening are the element's own. Plain html writes the key as
the element's `accesskey` (a link, a submit, a dialog's button, a status-bar's button), and does nothing else. A record
screen whose form has a `focus-field` starts with the focus in that field: while it is empty and untouched (no character
typed, no click in it, not left and come back to) the screen's keys act there too (`formFocus.placed`), so its first
character, when it is a screen key, presses the key; once the user has typed or clicked in it, it types. A dialog or menu that had the
cursor and gives it straight back does not count as leaving it, also when the page was drawn again under the dialog, so an order is held
and released by keys alone; a click or the focus anywhere else on the page does. A field the cursor
came back to after its own submit (an entry row) and a dialog's field type as always.

**Next and previous record** (`moqui.recordWalk`; plans/archive/MR-Upgrade-Framework.md F5). A click on a link in a list row (a
div table's `.tbody .tr`, without a modifier) keeps, for the tab (`sessionStorage`), the links at the same place (column
and link) in every row of the page shown that go to the same screen as the one clicked, in the list's order, with the
list's count and page (the table's `data-count`, `data-page-index` and `data-page-size`, which `ScreenQvt.js` and the
list components write). A link to the list's own screen (a filter) keeps nothing. While the screen shown is one of
those links (its path, or a subscreen of it, with the link's parameters), the header shows where it is after the
breadcrumbs (`#m-record-walk`: `5 of 212` between a previous and a next button), and `[` and `]` (the shell's
`recordPrevious` and `recordNext`, on only then) open the one before and after it on the same subscreen. Past the
first or last row of the page the list's page before or after is asked for (round 2: `recordWalk.otherPage`, the list's url
with `pageIndex` in the terminal's render, `renderMode=tui`, whose rows are JSON the shell reads without drawing the screen;
`recordWalk.fromModel` keeps each row's first link to the same screen) and its last or first record opens, the walk going on
over that page (its `list` that page's url); a page the server answers as another one, or one with no such record, is a
message. The list's url is the page's with the list's own query of an in-place sort or find over it (`m-static-form-list`
writes it on its table as `data-list-query`; `recordWalk.listOf`), so the other pages come in the order shown. When the links kept are fewer than the page's rows (a column whose rows link different screens), "n of m" counts
the links kept, not the list, and no other page is asked for; fewer than two keep nothing. A walk also starts from the peek
pane's Open full (the page's rows by their peek key, when every row has one) and from a row of a palette group the server answered (a find, as
Marble's record codes: the group's rows to the same screen, `moqui.shellPalette.walkOf`). A screen neither in the walk nor the list as it was (another screen, or the list
filtered, sorted or paged; the list's `peekId` and `treeLevel`, which it writes into its own URL, do not count) drops the walk,
and so do a sign-out (`moqui.beforeLogoutHooks`) and a session the server ended or that expired (a 401: `moqui.handleAjaxError`
and the re-login dialog). A screen needs nothing
declared. Plain html has no such keys.

**A list's row keys** (`moqui.listKeys`; plans/archive/MR-Upgrade-Framework.md F3), as the terminal has them. The rows of a form-list
(a div table's `.tbody .tr`, not its first, second, last, sub or total rows, nor a tree's) are focusable with a roving
tabindex: the macros (`ScreenQvt.js`, `ScreenQvtStatic.js`) and `m-form-list` and `m-static-form-list` write `tabindex="0"` on
the first row and `-1` on the others, a row focused by a click or Tab becomes the one Tab comes back to (the shell's `focusin`,
`listKeys.rove`), and a key moves the focus. After a list component draws its rows again (a sort, a page, a fetch) it keeps
exactly one row at `0` (`listKeys.settle`: the focused row, else the first). The div tables are grids (round 2):
`role="grid"` on the table, `rowgroup` on its head and body, `row` on each row, `columnheader` and `gridcell` on the cells, in
the macros, `m-static-form-list` and `m-form-list` (round 3: its cells are a `.qvue`'s slots, so after each draw
`listKeys.cellRoles` gives a child of a row with no role its own, a `th` or a cell of the head's row `columnheader`, else
`gridcell`; its header find form is before the grid); the row the keys act on, the one at tabindex 0, is
`aria-selected="true"` and the others `false` (`listKeys.mark`). A list with selection (`row-selection` in the macros and
`m-static-form-list`, `selection` in `m-form-list`) is `aria-multiselectable` instead: its checked rows are `aria-selected`,
bound to their check boxes, and the row the keys act on is `aria-current`, which `listKeys.mark` moves. A focused row is described by a hidden hint of its keys (`aria-describedby`, `labels.listKeysHint`). The focus ring
is a transparent outline too, so forced colors draw it. Roving tabindex rather than `aria-activedescendant`: the focus is on
the row itself, so the browser scrolls it into view, `:focus-visible` draws its ring (a line above and below its cells), a
screen reader reads the row, and Tab goes on into its links and fields; the Quasar controls in a row take the focus
themselves. While a row itself has the focus (never a field or a control in
it): Up and Down, or `k` and `j`, move to the row before and after; Home and End to the first and last; Enter opens the row
(the link in the cell of the list's `row-open-field`, which the macros mark `data-row-open`, or that cell's button when the
link posts, a hidden-form-link, its confirmation asked; else its first link to another screen, a link to this screen's path
or under it, a transition, not counting; else its first link; with none it edits; with nothing to open or edit a message says so, `labels.listNothingToOpen`, as the terminal's); `e` edits it (its first field, for a list
with a `transition`; else its edit dialog, else its edit link, an action whose dialog id or text has the word edit or update,
`EditDialog`, `Edit_3`, "Update item"; else the button of its first dialog, `data-dialog-id`); Space selects it (`row-selection`'s check box); `f` goes to the list's find (the
first find field of its head, else its Find Options dialog, `<list>_hdialog`). The keys are tried last of all
(`moqui.keymap.handle`): after every registered binding (the shell's, an app's keymap, a component's, `[` and `]`) and the
screen's own keys, so they shadow none, and they never act in a field. The `?` overlay lists them under "A list row" while the
page shows such a list, and the keys that move a row of a tree or a card of the lanes under "A row that moves" and "A card of
the lanes" while it shows one whose rows move (`data-moves`). A move fires the bubbling `m-row-current` on the row; with the peek pane open `m-list-views` shows that
row in it, and its own Up and Down from elsewhere in the list view peek the next row and focus it, so the keys after are the
row's. Plain html has no such keys.

**A framed page** (`body.m-page-framed`): a component that draws something behind the shell (a canvas at `z-index:-1`, a child
of the body) sets this class, and the page, or the Assist canvas in its place, stands in a frame over it: clear of the
window's edges by `--m-frame-top`, `--m-frame-side` and `--m-frame-bottom` (16, 48 and 16 px; none below 600 px), scrolling in
itself, below the room floats reserve. Full-height screens (`moqui.contentHeight`) and Assist measure the frame. The header,
drawers, tray and floats stay where they are.

**Back layers** (`moqui.back`): what Back closes, one layer at a time. A component pushes a function that closes a layer it
opened (a sheet, a details pane, a thread, a room opened in a list): `push(close, el)` returns the function that takes it off,
and `track(vm, isOpen, close)` (in `mounted`; the returned function in `beforeUnmount`) keeps one while `isOpen()` is true.
`pop()` closes an open dialog or menu (the Esc Quasar takes), else the top layer whose element is shown, else calls `base`,
the page root's own history (the desktop and mobile shell's), and answers whether it closed something. What is in front
goes first (`front()`: the floating window with the focus, else the open tray): while it is there only its layers close,
and with none `pop` answers false, so Esc then closes the tray. `within` keeps it to the layers inside an element (Chat's
Esc). `closing` is true while a layer closes, so a link it follows is a step back in the shell's history, and `agreed` while a dialog closes
whose typed text the user agreed to lose, so that one which asks that itself does not ask again. Esc asks
`pop({popups: false, base: false})`; the shell's Back and Android's back gesture ask `pop()`. Layers are not in the browser's
history, so the browser's Back does not close them.

**A layer with an address** (`moqui.layerAddress`): a page that shows one of its things over itself, and has its id in the
address, as Photos a photo in the viewer. Opening one adds one entry to the browser's history, and the ones that follow take
it over. Back, a phone's too, closes it over the same page, without a load, and Forward opens it again. The entry is marked in
`history.state`, so that holds after a reload. A page that was opened by such an address adds no entry, so Back leaves for where the
person came from. With a dialog or a menu above it Back closes that one alone, and asks first when something was typed there.

```js
this.address = moqui.layerAddress({ shell: this.$root, name: 'mediaItemId', params: () => ({ ...filters }), shown: () => this.shown && this.shown.id,
    close: () => { this.shown = null; }, open: (id) => this.openAsked(id), layer: '.m-media-viewer', asked })
if (asked) this.address.open(asked)
```

Call `address.sync()` when what is shown or a parameter has changed, and `address.stop()` in `beforeUnmount`. `params()` answers all
parameters of the page but the id. `close` and `open` are asked by Back and Forward; `open` returns a promise, and drops an answer for which
`address.asks(id)` is no longer true. `layer` is the selector of what shows it, where that is a dialog itself, and `asked` the id the page was opened with.

## Uploads

`moqui.uploads` (`js/WebrootUploads.js`, for a signed-in user) sends files in parts ([Uploads in parts](../data/Uploads.md)),
and `m-upload-tracker`, in the root beside the float layer, shows them on every page: a card at the bottom right, full width
on a phone, where it starts folded.

```js
const { isWhole, items } = await moqui.uploads.add({ url, params, files, target, onFile })
```

- `url` is the screen's start transition, `params` what it is sent beside the file's own `uploadId`, `uploadGroupId`, `fileName`,
  `relativePath`, `totalSize`, `contentType` and `modifiedDate`. `files` are `File` objects, or `{file, relativePath, params}`
  for those of a folder, with params of one file's own. `onFile(item)` is called for each that is there, with `item.result` (`driveId`, `path`, `name`, `outcome`
  and `more`, what the target's own service answered). The promise resolves once none is under way: done, failed or
  cancelled. A page that has gone since still has its callbacks called.
- **What is sent when.** Three files at once, each with one request at a time. A part is 1 MB at first, twice that while they go
  fast, up to the server's `partBytes`, and half after a failure. A lost connection or a busy server is tried again by itself,
  later each time and at once when the browser is online again; a refusal waits for Try again.
- **Going on.** The id of an upload is made of the user, the target (`target`, or `params` without `conflictPolicy` and
  `versionNote`), and the file's path, size and time, so the same file chosen again goes on where the server is. After a
  reload the card lists what was interrupted, as the server has it, and Choose the files again matches files by name, size and
  time. This browser keeps only that there is something, and how many files were not begun, no names.
- **Saved together.** The files of one `add` are a group ([Files sent together](../data/Uploads.md#files-sent-together)): on a drive kept
  in git each is `held` until the others are there, and Save them (`saveHeld()`) does not wait for one that is paused. What is
  whole after a reload is held too, on any drive, until the person says to save it, as it may be old by then.
- **Closing the card** gives up what failed, on the server too.
- `watch(fn)` calls `fn(item)` for each file that is there, whoever added it, and answers the function that ends it: for a
  page that lists a folder, since a file that goes on after a reload has no `onFile` any more.
- `pause(id)`, `resume(id)` and `cancel(id)`, or with no id all; `isBusy()`, while which closing the tab asks first;
  `state.items`, reactive: `name`, `size`, `received`, `state`, `message`, `result`. A sign-out stops all of it, and what
  arrived waits on the server for the same user.
- Each line's buttons say its file's name; the start, the end and each failure are announced (`role="status"`).

## Book reader

`m-book-reader` shows an EPUB, or with `format="pdf"` a [PDF](#a-pdf) (`js/WebrootBookReader.js` with `css/WebrootBookReader.css`, loaded when the first is drawn). It knows no
service: the page gives it functions, and keeps what it says. How a book is held apart from the page is in
[Books, The frames](../interfaces/Books.md#the-frames). The example component's `/qapps/gallery/Book` shows it over made books of text, of pictures, and from right to left, and a made PDF.

```html
<m-book-reader :source-key="bookId" :load-package="loadPackage" :load-member="loadMember" :search-book="searchBook"
    :position="position" :highlights="marks" :bookmarks="bookmarks" v-model:settings="settings" height="calc(100vh - var(--m-foot, 0px) - 110px)"
    @position="keepPosition" @highlight="addMark" @highlight-change="changeMark" @highlight-remove="removeMark"
    @bookmark="addBookmark" @bookmark-remove="removeBookmark" @close="leave" is-closable></m-book-reader>
```

**Height.** `height` is what the page leaves of the window; it takes `var(--m-foot, 0px)` off too, the room of what the shell has at the foot of the window (a strip, a player), or the
reader's own foot is behind that.

**Functions.** Each is to ask on the server whether the person may read the book, at every call, and to name the book by its record: no location comes from the page.

- `loadPackage()` answers what `read#BookPackage` does, or the `Response` of `fetch` with it; with a `reasonCode` its `message` is shown (`busy` is asked again).
  A `Response` of 401 to any of the three, or an error with that `status`, is said as a lost sign-in.
- `loadMember(path, {what, structureTag, signal})`, which an EPUB needs and another kind of file may not, answers a `Response` of `fetch` (429 or 503 is asked again, by its `Retry-After`; 409 says that the
  book is another by now, and it is opened anew; 422 that the page is too complicated to be shown, `reasonCode` `tooComplicated`) or `{text}` or `{bytes}` with `contentType`, or a `reasonCode` of `get#BookMember`. `what` is `page`, `style` or `part`. `bytes` (an `ArrayBuffer`, a view of one or a `Blob`) stay the page's own: they are copied.
  Give an address that answers at once (`/apps/...`, not `/qapps/...`): the app on a phone follows no redirect.
  Three are asked for at a time, those of the shown page first.
- `searchBook({query, after, limit, signal})` answers what `search#Book` does, or the `Response` with it. Without it there is no search.

**Position.** `position` is what the event of that name gave before; it is read when the book is opened (`source-key` changes, or the first time), so a page may give
back each at once. The event has `cfi`, `text` (80 characters there), `memberPath`, `structureTag`, `fraction` (of the book), `spineIndex`, `chapter`, `page` (the printed one, where the
book has a list), `screen`, `screens`, `isEnd`, `isFixed`, and `isMoved`: false at the opening and after a change of the layout, when there is nothing to save. With another `structureTag` the place is
looked for by its text, in its page and then by `searchBook`; else the reader goes to `fraction` and says that the book changed. It is saved only once the person moves.

In a book that is open the method `goTo(position)` of the component goes to such a position, as after "Go there, or stay here?" about a place read on another device. It answers a promise of `same`,
`text` or `share`, by what the place was found (`start` for one that says none), and the way back leads to where the person was. The event that follows has `isMoved`, but not after `share` or `start`:
a guess is not to be saved over the place that was looked for, until the person moves. The promise is of an empty text, and nothing is said, when the person went elsewhere before the place was there.

**A page that is too much.** One that would keep the browser at work for long ([Books, Limits](../interfaces/Books.md#limits)) is not shown: "This page of the book is too complicated to be shown", with a button to the next one.
What follows the page that is read is laid out ahead only when it is small. A chapter at which the browser stopped is not laid out by itself at the next opening: "The browser stopped at
this chapter last time", with "Show it anyway" and a button to the next one ([A net](../interfaces/Books.md#limits)).

**Marks.** `highlights` are `[{id, cfi, text, color, note}]` (`yellow`, `green`, `blue`, `pink`) and `bookmarks` `[{id, cfi, text, chapter, label}]`. Nothing is kept in the reader: `highlight`
(`cfi`, `text`, `color`, `note`, `chapter`), `highlight-change` (`id`, `color`, `note`, `was`), `highlight-remove`, `bookmark` (as a position) and `bookmark-remove` (`id`) ask the page to, and it is
drawn when the lists change. The events `highlight` and `highlight-change` have a second argument, a function `until`: a page that calls it with a promise of when its server has the mark keeps a note that was
typed open with its text until then, and where the promise is rejected it stays open and says that it is not saved (or the `message` of an error with `isRefused`). A note that is saved again has the same `key` in `highlight`, so a page that sends it as its own key of the mark makes
one of two sends. `was` is `{color, note}` as the person had the mark before them: a server that finds neither these nor the new ones has a change from another device, and is not to replace it. A page that
then keeps the new note as a mark of its own answers the promise with `{id}` of that one. `note-draft` has what is typed, with the `id` of its mark or with the `key` and the place of a new one, for a page that keeps it over a reload; `note` is null when it was left. A mark with `isUnsent` is
listed as not saved yet. With `is-read-only` there are none. A selection can be copied and searched for too. A note that is being written stays open while the window or the page changes, until it is saved or left.

**Settings** (`v-model:settings`, for a preference of the person): `flow` (`paged`, `scrolled`), `columns` (0 by the width, 1, 2), `size` (percent, 50 to 300), `family` (`book`, `serif`, `sans`), `line` (0 the book's, 1.3, 1.6,
2), `margin` (`narrow`, `normal`, `wide`), `theme` (`auto` follows the application, `light`, `sepia`, `dark`), `isHyphenated`.

**Reading.** Arrows, Page up, Page down and space turn; Home and End are of the chapter, with Ctrl of the book; C contents, B bookmark, S settings, `/` or Ctrl+F search, `+` and `-` size, F full
screen, Escape closes what is open and then goes to the tools. A swipe or a tap at the sides turns on a phone, one in the middle brings the tools. A link in the book is followed, with a way back; a note is shown below the text; an address out of the book (`http`, `https`) is shown whole, as it is opened,
and opened in a new tab only when the person says so (for a guarded account as the shell asks). Other events: `ready`, `error` (`reasonCode`, `message`), `close` (with `is-closable`). The slot `actions` (`place`, `isDark`) is in the bar.

`format` names what reads the file: `epub` or `pdf`, of `moqui.bookReader.engines`. One for another kind has the same methods, listed at the top of the script.

### A PDF

`format="pdf"` has the props, events and controls of an EPUB, but for these. How the file is held apart is in [Books, PDF](../interfaces/Books.md#pdf).

```html
<m-book-reader format="pdf" :source-key="fileId" :load-member="loadMember" :position="position" @position="keepPosition" v-model:settings="settings"></m-book-reader>
```

- **The file** comes by `loadMember("", {what: "range", range, structureTag, signal})`: `range` is the value of a `Range` header, and the answer a `Response` of 206 with `Content-Range`
  and, for a file that may change, a strong `ETag`; it may hold less than was asked for. A 200 with the whole file is taken up to 64 MB. 409, 412, or another length or `ETag` than before, says that the file is another by now.
  Give `cache: "no-store"` to `fetch`: a browser that keeps the parts asks for those of one address one after another. `loadPackage` is not needed (its `title` is used if there is one), `searchBook` neither: the text is looked through in the browser, a page at a time.
- **Position**: `pageNumber` (from 1), `x` and `y` (shares of the page, from its left and top, at the top of the window), `fraction`, `structureTag` (`pages:<how many>`), `text`, `label` and `page` (both what the file calls the page, `iv` say: no number to save), `isEnd`, `isMoved`. A saved
  `{page, top}`, as media's record has it, is read too: `page` is `pageNumber` and `top` is `y`. `goTo` takes the same.
- **Marks** have `pageNumber`, `x`, `y`, `text` and `start` and `end`, which count the characters of the page's text. Without the two a mark is found by its words nearest to `y`. A selection over two pages gives a mark for each.
- **Settings** are others than an EPUB's, so keep them apart: `flow` (`scrolled`, `paged`), `fit` (`width`, `page`, `zoom`), `zoom` (percent, 25 to 500), `columns` (0 by the width, 1, 2 with the first page alone), `theme` (`auto`, `light`, `dark`), and `paper`, how a page is shown in
  the dark: `plain` as it is, `dim`, `invert`.
- **Reading**: `+`, `-`, Ctrl with the wheel and two fingers make it larger, a double tap twice as large and back; what is wider than the window is moved by a finger, and does not turn. A page is gone to by its number or name in the contents. For a screen reader a page has its text, by
  the structure of the file where it has one. A page without text says that nothing in it can be found, marked or read aloud. A file whose owner does not allow copying has no button to copy; its text can be marked and read aloud.
- **A password** is asked for at each opening, held while the file is open, and given to nobody: no event has it. A file that is damaged, too large (1.5 GB) or locked in a way that is not known is said to be so, and one of which a page can be read shows that page.

## Media grid and viewer

`m-media-grid` shows many pictures and `m-media-viewer` one of them (`js/WebrootMediaViews.js` with `css/WebrootMediaViews.css`,
loaded when the first is drawn). Both work with functions of the page and know no service. The example component's
`/qapps/gallery/Media` shows them over up to 100,000 made-up pictures.

```html
<m-media-grid ref="grid" :groups="groups" :items="items" :source-key="filterText" v-model:selected="ids" v-model:size="size"
    @open="shown = $event" @favorite="favorite"></m-media-grid>
<m-media-viewer ref="viewer" v-model="shown" :neighbor="(item, by) => $refs.grid.neighbor(item, by)"
    @closed="(item) => $refs.grid.focusItem(item)" @favorite="favorite">
    <template #actions="{ item }">...</template><template #details="{ item }">...</template>
</m-media-viewer>
```

**An item** needs only an `id`. The others: `width` and `height` (of the upright picture), `day` (`2026-07-04`), `label` (for a screen
reader; else its title and line, or "Photo, July 4, 2026"), `title` and `line` (under a cover, and in the viewer's bar), `kind`
(`video`, or none), `duration` in seconds, `isFavorite`, `isMotion`, `placeholder` (the text of
[the store of derived pictures](../interfaces/Media-Helper.md#derived-pictures)), `pictures` (`{320: url, 960: url, 2048: url}`, by the
longest side), and for the viewer `original`, `video`, `motion` (the addresses of the file, of a video that plays, of a motion photo's
video), `download`, and `problem` (why it cannot be shown, in words).

**The grid.** `groups()` answers `[{id, count, label, year, version}]`, so that the page has its height at once: months, newest first,
whose id is `2026-07` and needs no label or year, or one group without a label. `items(group, {from, count, signal})` answers the items of
one, at most 500 at a time, when they come near the view. Functions given anew by the page are not a change; another `source-key`
(the filters as text) starts over, with nothing selected (`update:selected` with an empty list). Days of a few photos share a row, each with its day above it.

- `kind="covers"` has equal cells: `ratio` is the picture's width by its height (1; 0.667 for a book), `cover-icon` what stands where there is no picture (`album`), `fit` `cover` or `contain`, `lines` the
  height of the text below (2), and the slot `card` (`item`, `selected`, `active`) what is in it. A button of a card's own does not open the item;
  give it `tabindex="-1"`, as the keys are the grid's.
- It is as high as the rest of the page (`height` for a height of its own), and scrolls in itself, with the slot `header` above the pictures;
  `empty` is shown when there is nothing. On a phone there are three in a row, and two with large text. Two fingers, the buttons at the top,
  `+` and `-` change `size` (-2 to 2), which a page can keep as a preference.
- **Selecting.** `selected` holds the ids. A check on each, with shift for a range; on a phone a finger that stays. A range goes over months that are
  not loaded: `selecting` is emitted with true and then false while they are read. It is what lies between the two items, by their ids, or
  nothing: what is loaded is taken as the grid shows it, and anything else is read anew. When a group from
  one end to the other is not as the grid shows it (its `version`, or its count without one), or an end is gone, nothing new is selected, the grid is refreshed and the
  person is told to choose the range again, so no photo is taken that they were not shown. Groups outside the range do not matter.
- **A group's `version`** has to change with every change of its items or of their order. Without one only the count is compared, and an exchange of equal count
  (one gone, another come) goes unnoticed.
- **Keys.** The grid is one stop of the Tab key (a `listbox` whose active item is `aria-activedescendant`): the arrows by item and row, Home, End,
  Page up and Page down, Enter opens, X or space selects (with shift from the last one), shift with an arrow extends, Ctrl+A selects all, F emits
  `favorite`, Escape ends the selection. The strip of months at the edge is a stop of its own (a `slider`): arrows by month, Page up and Page down by year.
- **After a change** call `refresh({removed: ids})`: the groups are read again, and the items in view of those whose `version` or `count` changed (all,
  with no `version`). What is in view, the active item (the one after it, when it is gone) and the selection stay; `removed` leaves the selection.
  So does an item whose group is gone, or was read whole again without it (moved to another month that is loaded, it stays), and a notice says how many these are. Not known, and so still
  selected, is one of a group that is read in part, and an id the page gave itself that no group has shown: a service that acts on the ids must allow for one that is gone. `update(items)`
  puts new fields (`{id, isFavorite}`) on items that are loaded.
- `neighbor(item, by)` answers the item so many places on, or null past the ends; `focusItem(item)` goes to one and focuses it. Both know what
  the grid has read. Of another item, as one that an address names, `locate(item, groupId, at)` says first how many places into its group it is, once
  the groups are there (`loaded`). A page may write the item that is shown into its address (`moqui.layerAddress`, above): the viewer stays open when the address changes.

**Pictures** are loaded twelve at a time, those nearest to the middle of the view first (`moqui.mediaViews.pictures`). One that has scrolled away before
its turn is never asked for, and one under way is dropped. An answer of 503 or 429 is asked again after its `Retry-After`, six times at most, and four at a
time from then on for ten seconds. `m-media-picture` (`src`, `placeholder`; it fills a box of the page's own) is one such picture. Until a picture is there its placeholder is shown, never the browser's sign of a broken one.

**The viewer** is a dialog on a dark ground: `v-model` is the item shown, or null. `neighbor(item, by)` is asked for the next two, which are loaded ahead, and
the one before, so it goes on past what the grid has loaded. Escape, Back and Close end it; `closed` gives the item shown last.

- The addresses of an item (`pictures`, `original`, `video`, `motion`, `download`) are of this site, http(s), `blob:` or `data:`; any other counts as none.
- It shows the derived picture that fits the screen (960 pixels at least), and asks for `original` only when a zoom needs more, or when there is no
  other. A small one lies under it meanwhile. Zoom by the wheel, two fingers, a double click, the buttons, `+`, `-` and `0`.
- The left and right arrows go on, and move a zoomed picture; Page up and Page down always go on, as a swipe does on a phone. `I` shows the
  slot `details`, `F` emits `favorite`, `S` starts and stops the slideshow.
- The slideshow has 3 to 30 seconds for each (`v-model:seconds`), counted once the picture is there, plays a video to its end, waits while the page is hidden,
  and stops at the last one.
- What cannot be shown, or has no address, is said by its name, with `problem` or why, and Download, which is not offered where the server refused the file with its reason; what is only not ready yet, with Try again. A video
  that is being made is said to be, and plays once it is there ([A file that does not play](#a-file-that-does-not-play)).
- `stop()` ends a slideshow: call it as a menu for the item opens, or the slideshow brings another item under it. `leave()` goes on from an item that is gone (to the next, else the one before, else it closes); `refresh()` asks for the ones beside it again after
  the grid's `refresh`. The slots are `title`, `actions` and `details`, each with `item`.

## The player

`moqui.media` is one queue of music, books and videos for the page's life, which goes on while the person moves between pages and apps of
the shell, and `m-media-bar` its bar, the foot of the layout: the page and the drawers end above it. `WebrootVue.qvt.js` has the first lines of it;
`js/WebrootMediaPlayer.js` with `css/WebrootMediaPlayer.css` is loaded when something is first played. `/qapps/gallery/Player` of the example component shows it.

```js
await moqui.media.play({ items, start: "t3", source: "/apps/ironstone/Media/Music/playSource", page: "/qapps/ironstone/Media/NowPlaying" })
moqui.media.add(item, { next: true, source })          // after what plays, or without next at the end
```

- **An item** is `{id, kind, title, line, artwork, length, chapters: [{title, start}], start, speed, group, source, progress, bookmark, page}`, of which only `id` is needed. `kind` is `music`
  (the default), `book` or `video`; times are seconds; `start` is where it begins the first time. `source`, `progress`, `bookmark`, `page` and `speed` may be given once for all items.
- **A group** is several files that are one, as the parts of an audiobook: each item has `group: {id, title, index, count, offset, length}`, with its place among the parts (from 0), where in the
  whole it begins, and the length of the whole. They stand in the queue in this order, one after another; the queue shows them as one line with its parts below, and moves, mixes and removes them
  together. The bar's scale, `seek`, `skip`, the chapters and the sleep timer go over the edges of the parts. `position` is always of the item's own file, `wholePosition` of the group.
  Give each part its `length`, and its `chapters`, before anything is loaded: the time line, what is left and the list of chapters are then right from the start. A part with `chapters: []` goes on with the chapter of the part before it; where no part has
  any, each part is a chapter.
  Once a file is loaded its real length takes the place of the one given, and the parts after it move with it; no skip goes over a part whose length nobody said.
- **`source` says where the file is**, and is asked just before the file is loaded, since an address changes with the file's revision. It is a function `({id, kind})`, or
  the path of a transition (under `/apps`, not `/qapps`), which is sent `id` and `kind` by POST. The answer is the address, or `{url, title, line, artwork, length, chapters, start, speed, revision}`,
  whose values take the place of the item's, but for `start`, before which the item's own goes (`revision`: Progress, below).
  For a group `start` may name the part too, `{id, position}`: it is followed when the book is reached by itself, by its row or by `play` without a part, and not when a part of it was chosen. An address is of this site, `blob:` or `data:`. An error of 401, 408, 425, 429 or 5xx, or none at all, is one to wait for; any other says that the item
  is not there, with the server's own words from `{message}` that a function throws. Of a file that this browser does not play it is asked once more, with `isUnplayed` true beside the id: it answers the
  address of a copy that plays, or the same one when it has none. To a source of an item with a `progress` path goes `device` too, the key that its places are posted with. **Only a queue whose sources are paths is kept over a reload.**
  `source` and `progress` are asked with the [page parameters](#page-parameters) of the page that added the item, also from another page.
- **A film has versions**, and only the browser knows which it plays. In place of `url` its source answers `files: [{url, copyUrl, name, type, video: {codec, width, height, frameRate, bitRate}, sound: {codec, channels, sampleRate, bitRate}}]`, with the codecs
  as browsers name them (`avc1.640028`, `mp4a.40.2`). The largest plays that this browser has picture and sound for, without a stop as far as it can say, and that the screen can show. When there is none, or it fails, `copyUrl` is taken: a copy that the server makes, asked first with
  `&keeps=video`, `audio` or both, for what this browser plays as it is. `state.versions` (`{name, height}`), `state.version` (`{index, isCopy}`) and `setVersion(index)` are for a menu; the place stays. Whatever else a page needs to show with it, the source answers as `about`, which is `state.about` while it is the current one.
- **Where one begins.** A book or a video that comes back goes on where it was in this queue, one that was not here yet at its `start`; music always at 0. The current one, chosen again in the queue or by `play` with the same items and a `start`, just goes on. Previous goes to the start,
  but into another book to its place; a repeat and the next part of a group begin at 0, and a `position` that is given, 0 too, is where it begins. Repeat one repeats all of a group.
- **Speed** is of a book or a video, and holds for its whole group: what the person set, else what the item or its source says. Music is always at 1.
- `play` also takes `start` (an item's id or place, or a group's id for all of it), `position`, `shuffle` and `repeat`; without `items` it goes on with what is there. `resume()`, `pause()`, `toggle()`,
  `jump(index)`, `next()`, `previous()` (within three seconds of the start to the one before; by chapters in a book or a video that has them), `seek(seconds)` and `skip(by)` in the whole, `seekEntry(id, position)` in the file of an
  item, which answers false when it is not in the queue, `setSpeed(0.5 to 3)`, `setVolume(0 to 1, isMuted)`, `setRepeat("off" | "all" | "one")`, `shuffle(isOn)`, which gives the order of before back, and leaves a queue with a book or video alone, `move(from, to)`, `remove(index)`, `clear()`,
  `setSleep({minutes} | {at: "chapter"} | {at: "track"} | null)`, `sleepMore(minutes)`, `sleepAgain()`, `toChapter(number)`, a place in `state.chapters`, `timeLeft()`, which answers the seconds left of the `{whole, chapter}` at the speed of now, and `bookmark()`. All but `play`, `add`, `ready()`, `watch` and `state` are there once `await moqui.media.ready()` answered.
- **`moqui.media.state`** is reactive, for a page that marks what plays: `on` (there is a queue; until then nothing else may be there), `items`, `index`, `current` (its `id`, `kind`, `title`, `artwork` ...), `isPlaying`,
  `status` (`loading`, `preparing`, `waiting`, `signin`, `failed`, `ended` or none), `message`, `position`, `length`, `wholePosition`, `wholeLength`, `conflict`, `chapters` (of all parts of a group, `{title, start}` in the whole), `chapter`, `repeat`, `isShuffled`, `speed`, `sleep`, `slept`, `aside`, `volume`, `isMuted`. The positions change four times a second:
  read it in a component of its own. `items` is replaced, not changed.
- **One after another.** Twenty seconds before the end the next file is loaded in a second `<audio>`, which starts at the end of the first by a timer. Measured in Chrome, up to 7 ms are silent
  or up to 15 ms sound together, with WAV, MP3 and Opus alike. A page whose timers are held back, or a file whose length is not known, changes over at the `ended` event, some 10 to 50 ms.

**A queue that is set aside.** A book or a film that is played over music sets the music's queue aside, with its place, order, shuffle and repeat, and a film does so with a book. When what was played over it ends or is closed (`clear()`, the bar's button) it is there again, paused; it never begins by
itself. A film that a page shows (`showVideo`) is over there until the page gives it back. `state.aside` is `music`, `book` or empty. There is one at the most: a film over a book that was over music brings the book back, and the music is gone. Another book or film in the place of the one that plays changes nothing below; music that is
played takes the place of both, and music that is added goes to the queue that is set aside.

**The sleep timer** lets the sound fade for ten seconds, stops, and goes 30 seconds back in a book or a film. A chapter ends where the next one begins, also in another part. After it the bar offers the same timer once more (`sleepAgain`). In the last minute five more are added by the bar's button for it, by play, skip, a chapter, a place and the volume, on the page, a headset or a lock screen, and
by moving the phone, where the browser tells the page of that. A pause always pauses, whoever makes it (a button, headphones that are pulled out, another app, a call); in the last minute it adds the five minutes too. What is left of the timer waits while it is paused and passes while it plays (`sleep.held`, in seconds). A place in a book that is past the end of its file, as that says it, is not left by itself: the player pauses, says so, and tells no place until the person plays or goes elsewhere.

**A bookmark.** An item with a `bookmark` path (as `progress`) has a button for it. `bookmark()` posts `{id, kind, groupId, position, fraction, chapter, clientRef}` with what goes with a place ([A place that is kept](#a-place-that-is-kept)), also later when there is no connection; one that comes twice has the same `clientRef`.

**Progress.** `const off = moqui.media.watch(event => ...)` hears `{type, item: {id, kind, title, line, group}, details, position, length, chapter, speed, moved}`, `details` being what the source answered, `position` and `length` those of
the item's own file, and `moved` true where the person went there on purpose. `type` is `start` (it is heard, also again after a pause), `progress` (every 15 seconds), `pause` (also when another item takes its place), `seek`, `speed`, `end`, `conflict` (with `conflict`,
below), `leave` when the page is hidden or closed while it plays, and `bookmark` once the server has a bookmark of `bookmark()`, with the item and `position` that it is of.

**Progress on the server.** An item with a `progress` path (as `source`: a transition under `/apps`, kept over a reload) has it sent there by POST, with no page of its own open: at `start`, every 30 seconds while it plays, and at `pause`, `seek`, `speed`, `end` and `leave`, but nothing before the source answered.

| Sent | |
| --- | --- |
| `id`, `kind`, `groupId` | The item, and its group's id or empty |
| `event`, `position`, `length`, `speed` | As a page is told them |
| `fraction` | How far through the whole it is, 0 to 1; empty while its length is not known |
| `moved` | Whether the person moved on purpose |

[A place that is kept](#a-place-that-is-kept) says how it is sent, what goes with it and what the server answers: nothing, `{revision}`, or, when the place was not taken because another device was elsewhere since,
`{revision, conflict: {id, position, text}}`: the item and the place in its file, and the question's words. The bar, and the open queue, then ask, with **Go there** (when the item is in the queue) and **Stay here**; `state.conflict` has it and `moqui.media.settleConflict(isGoing)` answers it from a page. What
is sent after the answer has the new `revision`, and until then the old one.

**A video** is one element, `moqui.media.videoElement()`. `const giveBack = moqui.media.showVideo(box)` puts it into an element of the page, whose size it takes; `giveBack()` returns it to the bar, where it goes on as a small picture,
and `giveBack({pause: true})` stops it too. Call it when the page goes. The element has no controls of its own there. The `<track>` elements that a page adds to it are removed when another item takes its place and when it is given back.

**A page of what plays** is the `page` of an item: a press on the bar's title opens it, or without one the panel with the queue. `m-media-queue` is the queue alone, `m-media-chapters` the chapters of the whole, `m-media-left` what is left of the chapter and of the book, and `m-media-tools` its speed, bookmark and sleep timer as the bar has them, for such a page.

**When it cannot play.** It waits for the connection and the sign-in, and tries again by itself, later each time, for ten minutes; then it stops and says so. A copy that is being made is said to be ([A file that does not play](#a-file-that-does-not-play)); music that is not
ready after a minute is skipped. What is gone or cannot be played is skipped with its name after three seconds, three in a row at most; a part of a book or a video is never skipped by itself. The queue has the reason beside the item (`problem`).
A film that the server converts says so for as long as it takes, with how far it is (`Preparing a version for this device: 40%`).

**Other sounds and tabs.** It claims the sound ([One sound at a time](#one-sound-at-a-time)), so it comes back after a voice message or a ring, and after a call Go on is in the bar. Another tab of the account that is asked to play takes over; both say so.

**Over a reload** the queue comes back paused, for the same account in this browser, in the first tab that has none: `localStorage` has the ids, kinds, titles, lengths, groups, chapters of groups, speeds, paths and page parameters, and the order, of the queue and of one that is set aside, sealed as drafts are (`moqui.sealUnsent`), and beside it the current id and place; no address and no picture.
An item whose source answers 404 then is taken out, and a list whose key is gone is removed. In the desktop and phone apps, whose pages of all servers share one storage, nothing is kept.
A sign-out in any tab removes it and stops the player in all; another account that signs in here removes it too.

**Keys and the system.** Artwork, title, position and the buttons go to the browser's Media Session (a lock screen, a headset, the media keys of a keyboard) or to the phone app's `moquiDesktop.media`. The key map has the actions `mediaPlay`, `mediaNext`, `mediaPrevious` and `mediaQueue`, with no keys of
their own; the palette has them too. In the queue Alt with the up and down arrows moves an entry, and Delete takes it out.

**The room of the bar.** `moqui.footHeight` and `--m-foot` have its height in pixels, 0 without it. `moqui.contentHeight` and the floats count it; a page that takes its height from `100vh` writes `calc(100vh - var(--m-foot, 0px) - ...)`, and what is
fixed to the bottom of the window stands on `var(--m-foot, 0px)`.

## A place that is kept

`moqui.mediaProgress` sends where a person is in a video, an audiobook or a book, for the player and for a page with a reader (`js/WebrootMediaProgress.js`, loaded by `await moqui.mediaProgress.ready()`).

```js
const places = await moqui.mediaProgress.ready()
places.known("e:" + editionId, opened.revision)                       // the page read the place: its revision, or none
places.send({ key: "e:" + editionId, path: "/apps/ironstone/Media/place", params: { mediaEditionId, cfi, memberPath, text, fraction, structureTag, moved },
    onAnswer: ({ conflict, revision }) => { ... }, onRefused: (error) => { ... } })                   // conflict: nothing was taken; ask with m-media-ask
places.settle("e:" + editionId, revision)                             // the person said which: go there, or stay and send again
```

- `path` is a transition under `/apps`, asked with `parameters`, or else the [page parameters](#page-parameters) that it needs as they are when `send` is called, also after a reload. `isLeaving` sends all that waits by requests that outlive the page, `isEnd` is for the end of something, which is never replaced by a later one.
- **What goes with each post**: `device`, a key that the browser makes for the account and has until a sign-out, so that its tabs are one device; `deviceName` in the desktop and phone apps; `at`, the
  time by this browser's clock in milliseconds, each higher than the one before; `revision`, the last that was read or answered as the post was made, whatever the page reads while it waits; and `waited` when it is sent more than 10 seconds after it was made, or again.
- **The rule for the server**: when the last that it took was of this `device`, it takes a higher `at` whatever its `revision`, and ignores the same `at` again, and a lower one that `waited`, without a conflict; else it compares the revisions. A `revision` is any number, also one below zero, and goes back as it came. mr-mantle's `save#MediaProgress` does so.
- **Order**: one post is under way at a time, and of those that wait the newest of each `key`. What fails as a connection does, or has no answer in 30 seconds, is sent again after 30 seconds or once the browser is online; anything else is given up.
- **Without a connection** what waits is kept in `localStorage`, sealed as drafts are (`moqui.sealUnsent`), and sent by the next page of the account. A sign-out removes it, with the device's key, and does not ask first; so does the sign-in of another account. In the desktop and phone apps it waits in the page alone.
- **`m-media-ask`** is the question, as the player's bar has it: `text`, `can-go`, and the events `go` and `stay`, each with `{event, from}`, `from` being the control that had the focus before.

## Marks and notes

`moqui.mediaMarks` has the bookmarks, highlights and notes of a person in one book or audiobook, for every page that shows or takes some (`js/WebrootMediaMarks.js`, loaded by `await moqui.mediaMarks.ready()`). A page sends no mark with a note by itself.

```js
const marks = moqui.mediaMarks.open({ editionId, title, lists: ["highlights", "bookmarks"],           // the first has those with a color; one list alone has none
    read: (name) => this[name], write: (name, list) => { this[name] = list },                         // the page's own lists, which it draws; isUnsent: not saved yet
    placeOf: (one) => ({ cfi, chapter, ... }),                                                        // what is sent with a new one, and what it is drawn by
    send: async (action, id, fields, { signal }) => json,                                             // save, remove, putBack
    tell: (notice) => this.$q.notify(notice), mayUndo: (mark, name) => true })
const typed = await marks.restore()                                                                   // once the page has its lists
marks.type({ id, note, was })                                                                         // as the person types; note: null as they leave it
marks.change({ id, note, color, was }, (promise) => { ... })                                          // Save: the field stays open until promise is there
marks.add({ key, note, color, ...place }, (promise) => { ... })                                       // a new one, by its own key (newKey())
```

- **A draft goes only when the server has the very text.** Until then it is kept as drafts are (`moqui.drafts`, `home.book.note.`), shown as `isUnsent`, and sent again after 30 seconds, once the browser is online, and as the page is opened the next time. `restore` waits for the drafts to be read, and answers the notes that were typed and never saved.
- **What `send` has to pass on**: with every save, also of a new mark, `fields.wasList`, what the person saw and what was sent since without an answer; for a new one `fields.ref`, its own key; and in the answer `{id, note, color, isRemoved, isChangedElsewhere}`. mr-mantle's `save#MediaBookmark` has them. An answer without an `id`, or a status below 500 that no waiting helps, is a refusal: the note stays, and goes again by the person.
- **Another device**: of a mark that was changed there both are kept, and a note to one that was taken away there is a new one. `redraw()` after the page read its lists anew, `remove(id)`, and `close()` as it goes.

## Changes that wait

`moqui.pageQueue` keeps what a person did in a page until the server has it: Done on a chore, the marks of a shopping list, with no network in the cellar or the shop (`js/WebrootPageQueue.js`, loaded by `await moqui.pageQueue.ready()`, by
the first use of the functions here, and as the shell starts when something was kept). It keeps changes, not answers: a page that is loaded without a network shows nothing.

In a screen's XML it is a component around the buttons, whose links and forms stay as they are:

```xml
<render-mode><text type="qvt"><![CDATA[<m-queued record="mantle.work.WorkEffort:${workEffortId}" label="${WebUtilities.encodeHtml(name)}">]]></text></render-mode>
<link url="completeChore" text="Done"><parameter name="workEffortId"/></link>
<link url="startChore" text="Start"><parameter name="workEffortId"/></link>
<render-mode><text type="qvt"><![CDATA[</m-queued>]]></text></render-mode>
```

- What a button in it posts goes to the queue, with the transition's name as its key. With a network it goes at once and nothing is said, but "Sending" after a second. Without one the row says "Waiting for a network", with Take back. A refusal is there with its
  words, Retry and Discard. The button is off until the press has an answer or waits, and the same press again, while the first has no answer, is no second one. Dialogs and menus between the button and `m-queued` close as it is pressed.
- `record` is what the change is of, `label` the record in words, `by` the name of the page's handlers, `second` what a second one does (`replace` here), and `quiet` is for a second `m-queued` of one record, which shows nothing. A form with a file, with
  `recent-auth`, in a wizard or by GET is posted as without it, and so is one of a screen that is loaded in it.
- `<m-queued-rest by="home.chores"></m-queued-rest>` lists what waits or was refused for records of which the page has no row, with the same buttons: somebody else did it since, or it is theirs now, and a refusal would be kept with nothing to
  say so. Give the page's `m-queued`s the same `by`, put it at the top of the page that a person comes back to, and once in a page. A refusal that it lists is not told by a notice too. A script asks `moqui.pageQueue.rest(by)`.
- The answer's screen is not gone to: the page is drawn again in place (`moqui.inPlace.reload`), once for all that went at a time.

A page with a script of its own uses the functions:

```js
const off = moqui.pageQueue.register("home.lists", {                  // by a name, which what waits keeps; off() as the page goes
    join: (first, second) => values,                                 // two values in one, or nothing: the second waits as its own
    words: (values) => "3 changes to Groceries",                      // for what was joined
    answered: (change, json) => true,                                 // true: it drew the answer itself. json is null when another tab sent it: read it again
    refused: (change) => true })                                      // true: it told the person itself
const end = moqui.pageQueue.watch(record, (list) => { ... })          // the page shows this record: a refusal is told at its row, and it is drawn again after an answer
const { clientRef, refused } = await moqui.pageQueue.send({ by: "home.lists", record, key: "ops", path: "/apps/home/Shop/apply", params, second: "join", words: "1 change to Groceries" })
moqui.pageQueue.waiting(record)                                       // [{clientRef, part, key, words, values, state, error, pressedDate, isSent, mayDiscard}], state: sending, waiting, held or refused
await moqui.pageQueue.take(clientRef)                                 // true: taken back, as it was never sent
moqui.pageQueue.retry(clientRef); moqui.pageQueue.discard(clientRef, part)
```

A template that asks `waiting` is drawn again as it changes. `send` answers once the change is kept, not once it was sent; `refused` has the words for one that cannot wait.

- **What the transition gets**: the `params` (a map, or a list with maps in it, as JSON text), `clientRef` (24 letters and digits) and `pressedDate`, when the person did it, in milliseconds by their clock. It takes the `clientRef` as its operation key
  (`call#ClientRequest`), so that what comes twice is done once, and `pressedDate` only within bounds that its service checks. The [page parameters](#page-parameters) are all that the page it was made in has, or `parameters`; the server takes those that the app root of `path` declares. A change names no revision, unless the screen wants a refusal when the record changed.
- **Order**: the changes of one record go in the order they were made, whatever their keys, and one change is sent at a time, by one tab of the browser (a Web Lock; without locks, over plain http, a turn kept in `localStorage`).
- **`second`**: `add` (the default), `replace` or `join`, for one with the same `by`, `record` and `key` while the first was never sent. It is joined only with the last change of its record, and within 64 KB. In all of them a change of another `path` or other page parameters (another household) is another change. The joined one has the `clientRef` of the
  second. **One that was sent once is never changed**, as it may have arrived: the later one waits behind it.
- **Tried again** after 2, 5, 15 and then every 60 seconds: with no connection or no answer in 30 seconds, and on 408, 425, 429 and 5xx. A 5xx holds up only the changes of its own record, the others all that waits. All go at once when the browser is online or the notification socket is back.
  While the browser says that it is offline nothing is asked. On 401, and on a 403 that gives no reason, all are held until the person signed in again, here or in another tab; one that was asked before that and is answered after it is tried again.
- **Arrived**: a 2xx without errors that is a transition's: JSON, an empty body (`default-response type="none"`, a 204), or a text or file, which `ec.web` sends with a `Content-Disposition`; a redirect to a screen is JSON too. **Any other text is no answer**, as it is what the
  sign-in of a wifi says, or half an answer: it is tried again as with no connection. So the `path` is a transition's, never a screen's: a rendered screen is no answer either, and what a file has is not shown. While it is asked again nothing else is sent, so its row has Discard.
- **Refused in parts**: an answer with `refusedList`, `[{clientRef, words}]`, refuses parts of a change that has several: each is a refusal of its own in `waiting`, with `part` and the values of the whole. Retry sends the whole again as it was, with `discardedRefs` (JSON text) for the
  parts that were given up: the service leaves those out before anything else, and does not list them as refused. **Such a transition keeps no receipt for the whole**, only one for each part by the part's own `clientRef`: with `call#ClientRequest` for the outer `clientRef` a Retry
  would only be answered the first `refusedList` again.
- **Any other answer is a refusal**, which stays until Retry or Discard and holds up nothing. One that still waits has Discard too once it had a 5xx or a good status that is no answer, as that may last (`mayDiscard`); it may have arrived, which its row says.
  Retry of one that was refused for want of a recent sign-in (`X-Moqui-Reauth`) has `moqui.reauth.ensure()` ask for it first, and sends nothing when the person gives that up. Where no page shows the record (`watch`, `m-queued`) it is told by `moqui.notifyMessages`, with Open to the page it was made in.
- **Kept** in `localStorage` (`moqui.pageQueue.<userId>/<clientRef>`), sealed as drafts are (`moqui.sealUnsent`), so the next page of the account sends it, whatever app is open. At most 200, of 64 KB each; one more is refused at its row. A sign-out asks first and removes them, and another account's
  sign-in removes them. In the desktop and phone apps, and where the storage is full (also as a change that was kept is sent), a change is in the page alone, and the browser asks before that page is left.
- **Assist** presses none of it: an act in the page leaves nothing to be sent later.

## Floats

Windows over the shell that are not dialogs: not modal, several at once, moved and resized by mouse, touch, pen and keys
(`js/WebrootFloats.js`, plans/archive/Terminal-Fancy.md §10). It loads before `WebrootVue.qvt.js` in `qapps.xml` and the
desktop shell, so its components are precompiled; its tests are `test/client/WebrootFloats.spec.js`.

- **The layer** (`m-float-layer`, in the root after `q-layout`, outside `#m-canvas`): fixed over the page, the header and the
  docked drawers (z-index 2050), below the call's ring bar, an overlay drawer, dialogs, menus and notices, except while a
  kind's `overModal()` answers true (Assist floated beside a page's `m-dialog`): then the layer is over the dialogs (6001,
  with the menus above it), the other kinds' windows and the strip are hidden in place, and all is as before once it answers
  false (`moqui.floats.overKind()`, body class `m-float-over-modal`). It draws the windows
  the store lists and holds no content. At its bottom left a strip has the Arrange button (Tile, Cascade, Column at the
  right, Minimize all, and a kind's Gather) and a chip for each minimized window. The Arrange items are `moqui.keymap` actions
  `floatsTile`, `floatsCascade`, `floatsColumn` and `floatsMinimizeAll` with no keys; `KEYMAP` gives them some.
- **A window** (`m-float`, `role="dialog"`, `aria-modal="false"`, or `role="region"` for a kind with `opensItself`, which the user did not
  open; labelled by its title): a title bar with the kind's icon or
  status dot, the title, a count badge, then Minimize, Maximize, Dock and Close. The bar drags it (pointer capture, by
  `moqui.pointer`); at an edge it snaps to that half, near a corner to that quarter, with an outline before the drop; dragged
  to its kind's home it docks at the drop, with a dashed outline of the home labelled Dock before it (Assist and a tray tab:
  the right edge, in place of the right half; a terminal: the Terminal screen's tab strip); a double click maximizes and
  restores; with the bar focused the arrow keys move it and Shift with them resizes it. Eight grips resize it, down to the
  kind's minimum. A press raises it; a click on the bar gives the content the keys. Esc is the content's, never the window's.
  The windows keep below the header (`#top`) and inside the viewport when it is resized. **Dock** puts the content back and
  shows it there; **Close** puts it back and does not show it: closing a float ends nothing.
- **A kind** is what floats: `moqui.floats.register(kind, {title, icon, badge, dot, defaultSize: {w, h}, minSize: {w, h},
  place: "right" | "center", dock(shown, key, float), inReach, focus(key, bodyEl), gatherLabel, actions, home(key, float), overModal(),
  close(key, float)})`. `close` is asked on Close: answering true keeps the window, minimized, instead of ending it (a call
  goes on).
  `home` answers where the content docks, measured when a drag starts: `{rect: {x, y, w, h}, edge}` with an edge of the
  area (`left`, `right`, `top`, `bottom`: a drag to that edge, outside the corners and an open reserved area, docks in place of its snap) or none (a
  drag over the rect docks), or null for no home now. `actions`
  (a list, or a function of the key) are buttons of the kind's own on the title bar before Minimize: `{id, icon, label,
  run(key, float)}` (a terminal's Pop out and End session). `title`, `icon`,
  `badge` and `dot` are values or functions of the key, read at each render. `open(kind, key, {title, data, rect, restore})`
  answers the window's id (`kind:key`), or false; `close(id)`, `dock(id)`, `hide(id)` (still a float, drawn nowhere),
  `show(id)`, `focus(id)`, `minimize(id)`, `maximize(id)`, `toggle(kind, key)` (shows a hidden or minimized window,
  raises one under another, hides the top one), `arrange(mode, kind)`; `state.floats` is reactive (id, kind, key, title,
  data, x, y, w, h, z, minimized, maximized, hidden).
- **Content comes to the window** (D17): the owner keeps its component where it is and moves its element into the body,
  `<teleport :to="floats.target(kind, key) || 'body'" :disabled="!floats.target(kind, key)">`. `target` answers the body's
  selector only once the body is mounted, so the teleport never names an element that is not there. Content that is an
  element of its own (a terminal) takes `await floats.whenReady(kind, key)`, the body element or null. A moved element
  loses its scroll position; the owner puts it back.
- **Aligning free windows.** A free window within 16 CSS pixels of the bottom follows that edge when the
  viewport grows taller. Drag its left or right grip within 16 CSS pixels of the center line or either
  third to align the edge. The top grip can align with the start of the bottom reserved area, and the
  bottom grip with the end of the top area. Corner grips combine both adjustments. Keep dragging past
  the line to release it. Moving a window or resizing with the keyboard stays independent of these guides.
- **Reserved space.** Drag the center handle under the header or at the bottom of the window to leave room
  above or below the page. A focused handle responds to the up and down arrows. Double-click it or press
  Enter or Space to collapse or restore the area.
- **Tiling in an open area** (`stripZone`). Drag a window by its title bar and drop it with the pointer around the
  middle of the area's left or right half to give it that half, or around the area's center for the full width. Each
  landing zone is an eighth of the area's width and starts 48 pixels from its outer edge and from the page. The outline
  shows what a drop does, when the window fits. Anywhere else, out to the edge and into the corners, the window keeps
  its size and stays where it is dropped, and so does one that rests on the outer edge (within 16 pixels). The area at
  the top and the one at the bottom work alike. While an area is open, the window's left and right edges snap and dock
  beside the page only; a closed area keeps the snap to a half at its edge and to a quarter in its corners.
- **Resizing a row.** When you start dragging a handle, it picks up snapped windows and free windows
  whose facing edge is within 16 CSS pixels of the boundary. Their widths and outer edges stay put.
  Move a free window's edge farther away to leave it out of the next drag. The handle holds at the
  smallest height that fits the whole row, allowing 200 pixels per window or more if a tool needs it
  (320 for Assist), plus each window's outer gap. Drag more than 16 pixels past that stop to close
  the space and minimize the row. Double-click the handle to toggle between closed and the last open
  height. Only windows minimized by the handle return. An empty area has no 200-pixel stop.
- **Live arrangement.** Each tab or window has an account-scoped `sessionStorage` entry for its tool windows,
  their positions and visibility, the reserved areas and snap targets. Only free positions are read from
  the older shared `localStorage` entry. On reload a kind asks `wasFloated(kind, key)` and opens itself with
  `{restore: true}`.
- **Small screens**: below 600 px, and on a `density="handheld"` screen, nothing floats: `open` answers false,
  `canFloat()` is false (an owner hides its Undock button), and what floats docks, closed.
- **Assist's reach** (§10.7): `floats.reach()` is the ids of the shown bodies of a kind with `inReach`, which the root adds
  to `assistReach`. An element with `data-assist-self` is never in reach, wherever it is.
- **The kinds of this version**: `assist` (the Assist drawer's body, [Assist](../ai/Assist.md#the-drawer)), `tray` (a
  tab of the tray, above), `terminal` (below: the whole `m-terminal-view`, by `m-terminal-floats`), and since
  plans/archive/Terminal-Fancy2.md §4.8:
  - `screen`: any screen by its URL (`floats.openScreen(url, title, data)`), "Open in a window" in the screen title menu
    (`#m-app-screens`, `#m-screen-float`) and the palette. `m-float-screens`, mounted beside the layer, teleports an
    `m-float-screen` into each window: a dynamic container of its own (`m-float-screen-<n>`), so the screen loads anew
    there (the one exception to moving content, D11), and its links open in the page, as a tray tab's do. It comes back at
    a load; Dock opens it in the page. In Assist's reach.
  - Record panels: Chatter and Files (`m-chatter`, `m-record-files`) have an Open in a window button in their title bar, which
    the panel draws (`mRecordPanelFloat`, Record panels below), that floats the panel's screen with the record's name; the window provides `mRecordPanel` (kept in its `data`), so a `.qvue` panel such
    as mr-boss's `Shared/Chatter.qvue` works unchanged. The panel in the page stays.
  - `call`: the live call off its screen and its side panel (`m-call-dock`), the compact `m-call` (`float`) in the window,
    where windows float; its stage is as tall as the rest leaves it, and the call's buttons stay at its foot. Below 600 px the small card
    stays, folded to a line of buttons until it is unfolded (`state.smallFolded`), above whatever the page marks as its own foot
    (`data-page-foot`, as the chat's composer does). Close minimizes and the call goes on; Leave is on the title bar;
    Dock opens the side panel where the page is wide, else the Call screen. Never in Assist's reach. Its media are made in
    the window, and a video in it is played again after a move.

### Named layouts

Use **Arrange windows › Saved layouts…** to save, apply, rename, replace or delete an arrangement.
The button at the lower left is available even with no floating windows. **Include current screen**
also records the main screen. Leave it unchecked to keep the main screen you are using when you apply
the layout. Applying or adjusting a layout affects only this window. Save again to update the named copy.

`js/WebrootLayouts.js` projects `moqui.floats.snapshot()` to a versioned definition of the tools, positions,
drawer grouping and optional screen path. It omits drafts, terminal session IDs and active calls. On
restore it reuses open tools, offers a choice of idle terminals when needed, reports unavailable tools and
uses `applyGeometry` to fit the windows. The bundled home supplies its own navigation and account store
([Desktop client](Desktop-Client.md)).

The signed-in user's layouts are listed by `/apps/windowLayouts`. A browser fetches a definition by
`layoutId` when needed. A write to `/apps/saveWindowLayout` carries a unique `clientRef` for retries and
the previous revision for changes. Concurrent replacements create a conflict copy so both edits survive.

## The terminal store

`js/WebrootTerminal.js`, loaded for a signed-in user (no account from outside) when the server serves `/termws`, holds `moqui.terminal`
([Terminal](Terminal.md)): the user's sessions as the server lists them (`state.sessions`, `state.order`, reactive), the
options they may open, their settings, and per session, not reactive, its xterm.js instance, socket and element. A
view (`m-terminal-view`: a pane of the Terminal screen, or a floating window's body) moves the session's element into
itself when mounted and out when unmounted without disposing it, so one terminal moves between places and nothing
reconnects; past 12 live terminals the one shown longest ago is let go and replays when shown again. `open(kind,
{profileName, directory, resume})`, `close(id)`, `rename(id, title)`, `refresh()`, `float(id)`, `unfloat(id)`,
`toggleQuick()`, `showInScreen(id)`, `jumpPrompt(key, back)`, `find(key, text, back)`, `paste(key, text)`. It registers
the `terminal` float kind, the quick terminal's key (Ctrl+\`), the header's `m-terminal-button`, the terminal's
command palette actions (`moqui.shellPalette.registerActions`, rows with `run()`), and a listener of the
`TerminalAttention` topic; at a load it restores floating terminals only in a browser that has had one. Its spec is
`test/client/WebrootTerminal.spec.js`.

## Preferences

The user's preferences in the page are `config.preferences` (the keys the user has set, read through `ec.user.getPreference`),
`config.density` and `config.startApp`. **`moqui.applyPreference(key, value)`** keeps a new value there and applies at once one
the shell reads: `QUASAR_DARK` (`$q.dark`; `auto` follows the system), `QUASAR_LEFT_OPEN` (the drawer), `QUASAR_LEFT_MINI` (the drawer's rail), `QUASAR_LEFT_WIDTH` (its width), `QUASAR_TRAY_WIDTH` (the tray's width), `KEYMAP` (`moqui.keymap.setOverrides`) and
`SHELL_DENSITY` (`moqui.applyDensity`: `compact` puts `m-density-compact` on the body, whose rules in `../css/WebrootVue.qvt.css`
tighten the page, boxes, list rows, fields and menu items; anything else is the comfortable default) and the `THEME_*` keys of the
Appearance below. Another key is only kept.

**Fields as text under compact** (plans/archive/MR-Upgrade-Framework.md F1). A form-single field that only shows a value (a
`display`, a `display-entity`, an anchor `link`; the macros give its box `m-field-ro`) is its label and value as text
while compact is on (`moqui.densityState.compact`): the macros give its widgets `compact-text`, and `m-display` and
`m-field` with it draw a `dl` of one `dt`, the
label, muted, and one `dd`, the value (an id field's own value, `m-id`, in the mono font; a number right aligned in
tabular figures). A run of them in a form or a field group flows into columns of at least 22rem, three at 1440 px; a
field with an input keeps its box and a row of its own. Comfortable draws the read-only box as before. Plain html draws
every display as its label and text already.

**Fields and list rows under compact.** A field with an input is 34 px with its label and 32 px without (a list's row editor):
the label small at the top of the box and the value (a text, a date, a drop-down's chosen option) on its own line under it,
both inside the box (a single drop-down's long option cut on its line beside its search input); a labeled field of a form (not
a list header's filter) is at least 6rem wide, so a short label over a narrow input is not cut. A form-list's row is 24 px and
reads as lines of text: its cells start on the row's first line (`vertical-align: baseline`), every line 18 px, so a row whose
long name wraps grows a line at a time; a row's dense buttons (20 px, on the text's line) and its selection checkbox fit
the 24 px. How a list's text wraps, and which columns a narrow list leaves out, is in
[Lists by width](#lists-by-width).

**A screen's density wins over the preference.** `density="handheld"` on a screen (an app root or any screen; the screens below it
inherit it) is in that screen's entry of the menu data (`density`), and the root's `screenDensity` is that of the deepest screen of
the path that sets one (`moqui.screenDensity(navMenuList)`). While it is `handheld`, `moqui.setScreenDensity` puts
`m-density-handheld` on the body (48 px fields, buttons and list rows, 18 px text) and keeps `m-density-compact` off whatever the
preference says, and the shell draws no drawer, no footer and a header of the title (at every width) and the account menu alone.
Leaving the screen puts the preference back. The html mode puts `density-handheld` on its body (`sri.getScreenUrlInfo().density`)
with the same sizes in `moqui-html.css`; the text and tui modes keep the same fields in the same order.
`moqui.applyPreferences(map)` applies a map. **The server tells the page**: a response to a request that set preferences
(`ec.user.setPreference`, `set#Preference`) has the header `X-Moqui-Preferences`, the JSON map of what it set (null for a removed
key) percent-encoded as `encodeURIComponent` encodes; `moqui.request` decodes it and calls `moqui.onPreferences`, which is
`moqui.applyPreferences`. So a Preferences screen that saves through its own transition, whatever it answers, changes the page
without a reload; one that saves in the browser alone calls `moqui.applyPreference`. In the same way an answer to a request
whose `formListFindId` was not used has the header `X-Moqui-Saved-Find: not-used`, and the page says so once for the find that
its own address names (`moqui.onSavedFindNotUsed`). `SHELL_START_APP` applies to the next
`/qapps` page (`moqui.startPath`): the server sends `startApp` only for an app the user may open (`sri.getShellProviders`).

## Appearance

The account menu's **Appearance…** opens `m-appearance-dialog`. Each choice applies at once (`moqui.applyPreference`) and is saved
as the user's preference through `/apps/setPreference`; **Reset to defaults** clears the `THEME_*` keys. Browser zoom still scales
the whole page; the sizes here are for the small and large text alone. The theme decides what the user may change (the policy,
below): a locked choice has no control, and the dark mode toggle and the menu item go when nothing is left.
What draws with colors it resolved (`m-chart`, a report panel's flame graph) draws again on a change of dark mode and on
`moqui.appearanceState.revision`, which `applyAppearance` counts up when a scheme's sheet has loaded and when the accent or the
user's tokens change, so a switch between two schemes of one mode recolors it.

| Preference | Values | Applied as |
|---|---|---|
| `QUASAR_DARK` | `true`, `false`, `auto` | `$q.dark.set` |
| `THEME_COLOR_SCHEME` | a `ScreenColorScheme` id of the theme; empty for the theme's default scheme | the style sheet `/apps/colorSchemeCss?colorSchemeId=…&v=…` linked as `m-color-scheme`; none for a scheme without colors (the theme's own) |
| `THEME_FONT_BODY`, `THEME_FONT_HEADING`, `THEME_FONT_MONO` | a `ScreenFontOption` id; empty for the scheme's own font of the role | `--m-font-body`, `--m-font-heading`, `--m-font-mono` on the html element, and the font's style sheet linked as `m-font-<role>` |
| `THEME_SIZE_SMALL`, `THEME_SIZE_LARGE` | `0.9`, `1`, `1.1`, `1.25`, `1.4` | `--m-fs-small-scale` (table text, captions, chips, code) and `--m-fs-large-scale` (headings) |
| `THEME_PRIMARY_COLOR` | a CSS color (`#hex`, `rgb()`, `hsl()`, `oklch()`, ...; checked by `moqui.isCssColor`, else ignored) | `--q-primary` of light mode in the `m-accent` style, `!important`, over the scheme and the Quasar brand; of dark mode too while `THEME_PRIMARY_COLOR_DARK` is empty |
| `THEME_PRIMARY_COLOR_DARK` | a CSS color | `--q-primary` of dark mode in `m-accent`; the dark link color is mixed from it |
| `THEME_COLOR_OVERRIDES` | JSON `{"token": {"light": "value", "dark": "value"}}`, either mode may be missing | the user's own tokens over the scheme in the `m-scheme-colors` style (`moqui.schemeColorDecls`), with the rules of a scheme's sheet |
| `THEME_MOTION` | `reduce`, `full`, empty (the system's reduced motion) | the body class `m-motion-reduce` or `m-motion-full` |
| `THEME_LINE_HEIGHT` | `relaxed` | `--m-line-height` 1.75 |
| `THEME_LINKS_UNDERLINE` | `true` | the body class `m-links-underline` |
| `TUI_KEYS` | `modern`, `classic` | not in the browser: the terminal client's key scheme ([TUI](TUI.md#keys)). **Terminal keys** shows it from the shell data's `tui.keyScheme` (the user's, else the theme's `STRT_TUI_KEY_SCHEME`, else Modern); a theme's `lockedKeys` may name it. Reset to defaults leaves it |
| `THEME_RADIUS` | `square`, `round` | the body class `m-radius-square` or `m-radius-round` |
| `SHELL_DENSITY` | `comfortable`, `compact` | see Preferences |
| `ENTITY_WATCH` | `true`, `false` | whether the user is told of [changes made elsewhere](#changes-made-elsewhere); off takes effect at once, on when the page is loaded again |

**Tokens.** `../css/WebrootVue.qvt.css` starts with them. The fonts, sizes and line height are on `:root`. The colors are on the
body for light (`body:not(.body--dark)`) and dark (`body.body--dark`):
- the brand colors, Quasar's `--q-primary`, `--q-secondary`, `--q-accent`, `--q-positive`, `--q-negative`, `--q-info` and `--q-warning`
- `--m-page-bg`, `--m-panel-bg`, `--m-header-bg`, `--m-header-fg`, `--m-drawer-bg`
- `--m-text`, `--m-text-muted`, `--m-link`, and the readable text of each semantic color: `--m-positive-text`,
  `--m-negative-text`, `--m-warning-text`, `--m-info-text`, `--m-secondary-text`, `--m-accent-text`
- `--m-border`, `--m-divider`

The other borders and tints are black or white at a low alpha, so they read on any surface.

The **shape tokens** change what is not a color without reaching into the shell's markup. Unset, each is the style sheet's and
Quasar's own look, and the user's corners (`THEME_RADIUS`) win over the radii:
- `--m-header-bg-image`, `--m-header-border`, `--m-header-shadow`, `--m-page-bg-image`
- `--m-btn-radius`, `--m-btn-border`, `--m-btn-primary-bg` (a `bg-primary` button, so a gradient)
- `--m-card-radius`, `--m-card-border`, `--m-card-shadow`
- `--m-drawer-current-bg`, `--m-drawer-current-fg` (the menu's current screen), `--m-drawer-path-bg` (the open app's rows)
- `--m-selection-bg`, `--m-selection-fg` (a table's selected rows; any background, such as a gradient), `--m-field-radius`
  (outlined fields)

A scheme sets them as it sets its colors (a `ScreenColorSchemeColor` per mode); the value may be any CSS value the color check
lets through, such as a gradient or a shadow.

**Color schemes** are `ScreenColorScheme` rows of a theme, with a `ScreenColorSchemeColor` for each mode (`SCM_LIGHT`, `SCM_DARK`)
and token name without its prefix (`primary`, `page-bg`, ...).
- The `colorSchemeCss` transition of `apps.xml` (`get#ColorSchemeCss`) writes them under the same selectors as the defaults.
  - A brand color is `!important`, over the brand the Quasar config writes on the body.
  - In dark mode, `panel-bg` and `page-bg` are also `--q-dark` and `--q-dark-page`, which Quasar's dark components use.
  - A name or value with a character that could end its declaration is logged and left out.
- The scheme's `extraCss` comes after the colors, for what is not a color. An administrator writes it; nothing a user enters goes there.
- `WebrootQuasarThemeData.xml` seeds for `DEFAULT_QUASAR` Default (no colors), Slate, Forest, Warm, High Contrast, Ocean, Indigo,
  Crimson, Teal, Graphite, Rainbow (the pride flag, mostly shape tokens) and the open palettes Nord, Solarized, Dracula and Gruvbox;
  the other themes' own schemes are under Themes.
- **Contrast.** `org.moqui.ui.ShellServices.get#SchemeContrast` gives the WCAG 2 ratio of the pairs that must read, per mode: text,
  muted text, link and negative text on the panel, text on the page, the header's text on the header (4.5), a white label on the
  primary (3). A pair is checked when the scheme sets both colors as `#hex` or `rgb()`. Every seeded scheme passes
  (`webroot/test/QuasarThemes.spec.js`, with its short list of reasoned exceptions); the Themes screen shows it for a scheme.
- The fonts are `ScreenFontOption` rows: a sans, serif or mono kind, a `font-family` stack and an optional style sheet. Besides the
  Atkinson defaults, Noto Sans, Barlow and Orbitron are served from this server (`css/font-*.css` over `libs/`), Segoe UI and Book
  Serif are the system's own, and the rest load from Google Fonts only once a user chooses one.
- A scheme names its own fonts in `defaultFontBodyId`, `defaultFontHeadingId` and `defaultFontMonoId`, used for a role the user
  has chosen no font for. Set a scheme's font there, not as `--m-font-*` in its `extraCss`: there its style sheet is never linked.

**The theme's appearance.** `org.moqui.ui.ShellServices.get#Appearance` (`crates/moqui-core/src/screen/sri/appearance.rs`) builds
`config.appearance` for the page, the desktop client and the server's own checks, from three theme resources:

| Resource | Value |
|---|---|
| `STRT_DEFAULT_COLOR_SCHEME` | the scheme of a user who has chosen none; ignored unless it is a scheme of the theme |
| `STRT_APPEARANCE_POLICY` | JSON of what the user may change. `appearance: false` locks everything, and `theme: false` the choice of another theme (Themes). A group set `false` locks its preferences: `mode` (`QUASAR_DARK`), `density` (`SHELL_DENSITY`), `scheme`, `accent` (both accent colors), `colors` (`THEME_COLOR_OVERRIDES`), `fonts`, `sizes`, `motion` (motion, line height, links, corners). `mode` `light`, `dark` or `auto` forces the mode. `lockedKeys` names more keys. No policy allows everything; one that is not a JSON object is logged and locks everything |
| `STRT_APPEARANCE_SERVICE` | a service called, in sequence, with `userId`, `screenThemeId` and the `appearance` built so far, answering `appearance`: the next one gets its answer. It may add or remove schemes and fonts, set `defaultSchemeId` or change `policy`, so a component decides by station, tenant or host. Each runs in its own transaction with authorization disabled; one that fails or answers no map is logged and skipped |

After the services, the policy is normalized (its `lockedKeys` is every key it locks), the locked values are left out, `schemeId`
is the user's scheme or else the default, and `links` are the sheets of that scheme and of each role's font (the user's, else the
scheme's). `ec.user.setPreference` refuses a key the same policy locks, so `/apps/setPreference` answers 403; a locked mode or
density is the shell's default, and a forced mode is `config.darkMode`. `moqui.appearanceAllowed(key)` is the page's check, and
`moqui.applyPreference` ignores a locked key. `get#AppearancePolicy` answers the policy alone, as JSON text, for a component's own appearance form.

**At page load:**
- `includes/QvtConfig.js` (the pre-actions of `qapps.xml` and the `clientConfig` transition) fills `config.appearance` from `get#Appearance`.
- `WebrootVue.qvt.html.fancy` links the scheme's and fonts' style sheets (`appearance.links`) before the client starts.
- `moqui.applyAppearanceAll` sets the rest when the shell is created.

## Themes

The `/qapps` shell's theme is a `ScreenTheme` of type `STT_INTERNAL_QUASAR`: its style sheets, scripts, Quasar config, logo, body class,
tray screens, hook services and the rest of its theme values (`ScreenThemeResource`), its icons and its color schemes. A user's is
their `UserScreenTheme`, else a group's (`UserGroupScreenTheme`), else the type's `enumCode` (`DEFAULT_QUASAR`), else a theme of the
type with `DEFAULT` in its id (`crates/moqui-core/src/screen/sri/theme.rs`).

**A theme builds on a parent** (`ScreenTheme.parentScreenThemeId`), so a theme sets only what it changes and keeps what the apps seed
on `DEFAULT_QUASAR` (BOSS's tray screens, counts service, record and contact hooks, logo; without BOSS, basic-comms seeds the Chat
and Call tray tabs, the Mail button, the missed calls' screen and `org.moqui.comms.CommsHomeServices.get#ShellCounts` for mail, chat and
missed calls, which BOSS's rows replace by their sequence numbers):
- A resource type the theme has any row of is its own: its rows replace the parent's. So a theme's `STRT_STYLESHEET` list replaces the
  parent's style sheets (list the parent's it keeps), and one empty row hides a parent's value, such as a tray screen.
- A type it has no row of comes from the parent, and so on up (at most 8 themes; a cycle is logged once and the chain ends there).
- Its `ScreenThemeIcon` patterns are tried before the parent's, and its color schemes come before the parent's in Appearance.
  `STRT_DEFAULT_COLOR_SCHEME` may name either.
- A theme's hook services (`STRT_SHELL_COUNTS_SERVICE`, `STRT_RECORD_VISIBLE_SERVICE`, `STRT_EMAIL_CONTACT_SERVICE`, ...) apply to the
  users who have it, chosen or not. A theme a user may choose normally leaves them to its parent.

**Choosing one.** The account menu's **Theme** lists `appearance.themes`, the Quasar themes by description, with the current one
checked. It shows when there are two or more and the policy of the user's theme leaves the choice open (`policy.theme`, false for
`theme: false` or `appearance: false`; `moqui.themeChoiceAllowed()`). A pick posts `/apps/setScreenTheme`, which calls
`org.moqui.ui.ShellServices.set#UserScreenTheme`, and reloads the page, since the theme's style sheets, scripts and shell values
are read when the page is made. The service:
- refuses (403, nothing written) a theme that is not in `themes` (an appearance service may remove some) or a locked choice;
- deletes the user's `UserScreenTheme` when the pick is the theme they would get without it (a group's, the default), so a later
  change of the group's theme reaches them, and writes it otherwise;
- clears the user's `THEME_COLOR_SCHEME`, so the new theme opens in its own default scheme. The fonts, sizes and other choices stay.

**Green Screen** (`GREEN_SCREEN_QUASAR`, `WebrootQuasarThemeData.xml`) is the framework's second theme and an example for a theme in
a component. It has `DEFAULT_QUASAR` as parent and sets only:
- its style sheets: the Default's, then `css/WebrootVue.qvt.green-screen.css` (the mono font on `:root`, square corners, double rules
  for boxes, menus and dialogs with a block shadow, dashed rules and fields, `[ Label ]` buttons, inverse-video selection);
- the body class `m-theme-green-screen` and a green Quasar brand;
- its schemes Phosphor (its default: green on black, green-bar paper in light mode) and Amber.

The style sheet takes its colors only from the tokens, so a Default scheme (Slate, Forest, ...) makes it a modern terminal in that
scheme's colors. The glow, the scan lines (none under reduced motion or `prefers-contrast: more`) and the paper bands are in the
Phosphor and Amber `extraCss`.

**The other framework themes** (`WebrootQuasarThemesData.xml`) follow the same pattern: parent `DEFAULT_QUASAR`, the Default's style
sheets then `css/WebrootVue.qvt.<theme>.css` (scoped by the body class `m-theme-<theme>`, drawn from the tokens, so another scheme
recolors it), a Quasar brand, their own schemes and a default one.

| Theme | Look | Schemes |
|---|---|---|
| Corporate | a brand-gradient header with light text (`--m-corporate-header-fg`), a page wash, gradient primary buttons, the accent on the menu's current screen, all from the scheme's brand colors | none: Slate by default, any Default scheme |
| NeXT style | a late-80s workstation: blue-grey desktop, charcoal title bar, square beveled buttons, white selection with black text | NeXT Gray |
| Windows style | the grey window ground, 8px surfaces with soft depth, 4px controls, flat grey buttons with a thin border, the accent's tint on the selection; Segoe UI from the system | Windows |
| KDE style | Breeze: 3px surfaces, 2px controls, thin-bordered flat buttons, a solid blue selection with white text; Noto Sans | Breeze |
| Lab | the Moqui Labs look: near black with hot pink and cyan, a gradient underline under the header, glowing primary buttons; Orbitron headings, Barlow text | Lab |
| Paper | no shadows, hairline rules, Book Serif headings, a relaxed line height (on `:root`, so the user's choice wins) | Paper, Sepia |
| Kiosk | the handheld sizes on every page (48px controls and rows, 18px text), a wide focus ring, a solid selection | Kiosk |

Kiosk's policy is `{"density": false, "sizes": false, "fonts": false, "motion": false}`: the theme choice stays open, so a user who
picked it can leave. A station locks the rest with a child theme of its own, assigned to the station's user or group, whose
`STRT_APPEARANCE_POLICY` is for example `{"appearance": false, "theme": false, "mode": "light"}` (the data file has it as a comment).

**System › Settings › Themes** (`tools/screen/System/Settings/Themes.xml`) edits them without code: a theme picker (by default the one
the shell renders for the current user) with its parent, default scheme and locked keys; its own resources, and each type it takes
from a parent with Override, which copies the parent's rows of that type into the theme; its schemes with their fonts and extra
CSS; and one scheme's colors, a `#hex` value as a color picker, with the scheme's contrast. A change shows on the next page load.

## Number fields

A `text-line` shows a number with the user's separators, and the service that takes it reads it by the user's locale. A
`text-line` with `input-type="number"` is the browser's own number input, whose value is a plain number (`65000.5`) in every
locale: given `65,000` it shows an empty field. So for that:

- `ScreenQvt.js` and `ScreenHtml.js` write the plain number (`inputText`), with no separators and no zeros after its fraction.
  Its `format` is not used: the browser shows the number its own way, and a rounded value would be saved. A server-static
  template has the plain value from its data. `ScreenTui.js` writes the plain number too.
- Its browser checks read the plain number (`sri.getFieldValidationJsRules(sub, true)`).
- The server reads `65000.5` as that number in every locale (`moqui_lib::format::parse_decimal`), for a service parameter
  and `ec.l10n.parseNumber`. Where a dot groups digits, `1.234` is as well 1,234, as a user writes it in another field. There
  the page sends a number input's `1.234` as `1.2340` (`moqui.sendNumbers` of `MoquiLib.js`, for `m-form` and `m-form-link`;
  `sentNumber` of `moqui-html.js`; the terminal client's `sent_number`).
- A hidden value and a link parameter that is a decimal is written the same way on the server, `1.2340` where a dot groups
  digits (`l10n::sent_text`; a macro passes `sent` to `sri.getFieldValuePlainString`). So is a decimal in the data of a
  server-static screen (`package_json` in `statics.rs`), whose links and forms the browser makes: there it is text, which
  the page cannot tell from a code. A number the page has as a number is written so as it is sent (`moqui.sentNumber`).

A browser whose numbers have a decimal point drops a comma from a number input without a word, so 1,5 became 15. Where the user's numbers
have a point too, a comma typed, pasted or dropped there is refused and the user told to write a point (`moqui.losesComma` of
`MoquiLib.js`, a `beforeinput` listener of the page; `losesComma` of `moqui-html.js`). It is never read as a point. The field is then
invalid, and its form does not go, until a point is typed, what came after the comma is deleted, or the field is emptied, typed over or set:
what is typed after the comma would still make 15 of 1,5, and 1,234 is looked at once too (`holdCommas` of both). An arrow key's step does
not free it. What an input method writes cannot be refused and is held the same way. The hold is for a field the
user can see and edit: one disabled, hidden by its `visible-when` or taken out of the page sends what it has; for one in a closed box the
message names the field. Only a form is held: a `.qvue`
screen that sends a number input's value with no form (mr-pass Cart and Purchase) is told of the comma and sends what the field has.

`input-mode` (HTML's `inputmode`) gives a `text-line` a phone's number keys and leaves it a text field: `decimal` for a quantity that
a scanner may type a code into, which a number input would cut to its digits without a word.

A form's number text is read by the user's locale wherever it goes: a service parameter, an entity-auto service with no
parameters of its own (`form_number` in `service/call.rs`), and a find form. In a JSON body an entity-auto service reads a
number written as text as a program writes it (`1.234` is 1.234 in every locale). The separators of a locale are one table in
`format.rs` and `MoquiL10n.js` (`separators`), which `moqui.setNumberSeparators` takes them from.

## Days kept as times

A `date-time type="date"` on a `date-time` field shows a day and posts it, and the server keeps it as the midnight of who saved it. Which
day such a time is shown as, in every render mode (`shown_day` of `fields.rs`, `formatValue` of `WebrootVue.qvt.js`):

- A whole day of UTC is that day, for everybody.
- Any other time is the user's day where the user is east of UTC at that time, and the UTC day elsewhere.

So a form saved as it is keeps its day for a user alone anywhere, and for colleagues anywhere west of UTC (or on it), who all see the same
day. Colleagues on both sides of UTC, or in two zones east of it, can still see, and by a save move, such a day by one. Where that
matters make the field a `date`, which is the same for everybody.

## Record panels, rich text, avatars and record cards

IronStone impl-drawers-commons M3: the framework pieces Chatter and record files are built from. The framework knows no data model
behind them; BOSS supplies the screens and the transitions.

**Record panels.** `<chatter record-entity record-id default-tab hide id/>` and `<record-files record-entity record-id id/>`
(`mr-xml-screen.xsd`) are an `m-chatter` and an `m-record-files`; in a server-static screen their attributes are bound over the
actions data. Each loads, into an `m-dynamic-container`, the subscreen of the current app root (`currentAppName`, the first name of
the path) that the theme names (`shell.chatterScreen`, `shell.recordFilesScreen`) as that app's `recordScreens` entry gives it,
as its own request, so the app's authorization and entity filters apply (R5):

```
/apps/<app>/<name>[.qvue|.qjs]?recordEntity=<entity>&recordId=<id>&appRoot=<app>[&defaultTab=<tab>][&hide=<list>]
```

`.qvue` (or `.qjs`) when the screen's render modes name it, as the menu data's `renderModes` choose for a screen. A `.qvue` panel
does not see the query of its own request, so it reads the same values with `inject: ['mRecordPanel']`:
`{kind: 'chatter' | 'recordFiles', recordEntity, recordId, appRoot, defaultTab, hide, containerId}`. `defaultTab` is the
compose tab to open on (`message`, `log`, `activity`; design §15 per-app defaults) and `hide` a comma list of what to leave out
(`message`, `activity`, `followers`, `files`), both for the panel to read. `inject: ['mRecordPanelFloat']` is what opens the
panel in a window, for a button in its title bar (`m-record-panel-float`), and null where nothing floats and in that window. The element shows nothing, and says why once in the console (`console.info`),
when the theme names no screen, the page is in no app, or the app does not mount it; without an entity and an id it shows nothing.
A new record id loads the panel again (`m-dynamic-container.load`). `moqui.recordPanelUrl(shellData, appName, kind, record, basePath,
linkBasePath)` makes the URL. In html the element is a plain link to the screen when the html theme names one (`ScreenHtml.js`),
else nothing; the other modes write nothing.

**Rich text** (`m-rich-text`). Tiptap 3 (`libs/tiptap/tiptap.min.js`, the global `Tiptap`, built by `build/libs/refresh.mjs`), loaded
once for the page when the first editor mounts. The full toolbar has the paragraph style (paragraph, headings 1 to 3), bold,
italic, strike, the two lists, link and image (an address asked in a line under the toolbar, and a file button; Ctrl+K for a link), table (insert a
3 by 3 with a header row, add or delete a row or column, delete the table), code, code block,
quote, undo, redo and the plain-text toggle; `light` has bold, italic, link, list and code, for notes and chat. Markdown-style typing
(`**bold**`, `- `, `> `, `` ` ``) works in both. The value is HTML, `""` for an empty document, made only of what a service
parameter with `allow-html="safe"` keeps (`crates/moqui-core/src/service/validate.rs`, ammonia's defaults, which include tables,
plus `data-mention-id`, `data-record-entity` and `data-record-id` on a span):
`p`, `h1`-`h3`, `strong`, `em`, `s`, `u`, `code`, `pre`, `blockquote`, `ul`, `ol` (`start`), `li`, `br`, `hr`, `a` (`href`, `title`;
no `target` or `class`, and the cleaning adds `rel="noopener noreferrer"`), `img` (`src` http, https or a path, `alt`, `title`; no
`data:`), `table`, `thead`, `tbody`, `tr`, `th`, `td` (`colspan`, `rowspan`), the mention and the record link:

```html
<span data-mention-id="EX_JOHN_DOE">@John Doe</span>
<span data-record-entity="mantle.order.OrderHeader" data-record-id="100050">#SO100050</span>
```

The mention id is what the mention search answered, for the server to notify (`example.ExampleServices.clean#GalleryNote` reads them
back); the label is shown. A record link is not a mention: it carries the entity and the id, and nothing is notified for it.
**The mention search**: typing `@` asks `mention-url` (GET) with `term` (the text after the @, maybe empty) and
the `mention-parameters`, 150 ms after typing stops, and takes a JSON list of `{id, label}` (also `value` for id, `title` or
`name` for label, an optional `image` for the avatar, or the list under `options`, `optionList`, `mentions` or `rows`); the first ten
are offered, up and down arrows move, Enter or Tab or a click picks. **The record search** is the same for `#` when `record-url` is
set (light and full): a row may be `{id, label, entity}`, and `recordId` is preferred over `id`, `recordEntityName` over nothing.
**Images.** Paste and drop (light and full) and the full toolbar's File button upload the file to `POST /richTextImage`
(`contentFile`) and insert `<img src="(the url)" alt="(the file name)">`. A pasted `data:` image is uploaded the same way.
The server stores a png, gif, jpeg or webp at `dbresource://moqui/rich-text/<32 hex>.<ext>` without its metadata (a jpeg or
png is written again from its pixels, turned upright by its EXIF orientation; a webp loses its EXIF and XMP chunks; a gif is
kept as uploaded), records its uploader and size, and returns `/richTextImage/<id>` (no extension; the id is the capability).
A signed-in `GET /richTextImage/<id>` sends the file, whatever the user's rights. An svg, a file that does not decode, a file
over 8 MiB, and an image past the user's `resource-facade/rich-text-images` limits (1000 images and 200 MiB by default) are
refused; the editor then says the image was not saved and inserts nothing.
The address field stays for an `http`, `https` or path `src`. An `src` that is no address here, as the `_attachments/<name>` of a
page's own files, is shown with `:image-source`, a function `(src)` that answers the address to show it by, or null for the `src`
itself. Only what is drawn changes: the value, the shared document and a copied piece keep the `src` they have.
`moqui.markdown.attachmentName(src)` is the file's name in an `_attachments/<name>`, or null, and
`moqui.markdown.pageTarget(href, page, spaceIds)` the wiki page a link of a page's text goes to (`{wikiSpaceId, pagePath, found}`, or
null for a URL), for a `resolve-link`:

```js
imageSource(src) { const name = moqui.markdown.attachmentName(src); return name ? this.fileUrl(name) : null }
```

**The plain-text toggle** shows `moqui.richText.toPlain` in the textarea (blocks apart by a blank line, list items with `- ` or
their number, quotes with `> `, a link as its text and address, a table as `cell | cell` with a line of dashes under a header
row, a mention as `@Label`, a record link as `#Label`, an image as its alt text) and keeps the HTML in the model. While that
plain text is still `toPlain` of the HTML, turning the toggle off restores the HTML (`fromPlainKeeping`), including bold, lists,
links and images. An edit is `fromPlain`, then each mention, record link and table whose own plain text is still there is put
back, in order; a second chip with the same label takes the next copy. After an edit, bold, lists, links and images follow
`fromPlain`. `v-model:plain` stays a boolean. A mail host reads the plain string from the component's `plainValue()`; the
posted body stays the HTML.

When the library does not load, or the editor's start throws, the field is `m-text-area` with `editor-type="html"` and a
control that tries the editor again. An editor that does load starts the ones still waiting. In the html render mode (no
Tiptap), `editor-type` `rich` and `rich-light` are a `contenteditable` div of the cleaned HTML (`m-rich-text-content`,
`data-rich-text`) and a hidden input that `moqui-html.js` fills from the div on input and on submit. There is no toolbar and
no upload there. `editor-type` `html` and `md`, and a text-area with no editor type, stay a textarea. A service that saves the
field still needs `allow-html="safe"`. The pure parts are `moqui.richText` (`mentionHtml`,
`mentions`, `recordHtml`, `records`, `isEmpty`, `value`, `toPlain`, `fromPlain`, `fromPlainKeeping`, `mentionItems`, `linkHref`, `toolbar`), tested in
`WebrootVue.qvt.records.test.js`. In XML: `text-area editor-type="rich"` or `"rich-light"` with `mention-transition` and `record-transition`.

**Record cards** (`m-record-card`). The card JSON a `card-url` answers, or the `card` prop (BOSS answers it from
`mantle.GeneralServices.lookup#ById`):

```
{ title, typeLabel, icon, id, entity, url,                  // url a /qapps link; title falls back to the id, icon to sym_o_description
  status: { label, color } | "label",                        // a q-chip m-tonal text-<color> (primary without one)
  fields: [ { label, value } ] }                             // the first two with a value are shown
```

or that object under `card`. A failure or an answer that is not a map shows the entity and id (logged with `console.info`).
`moqui.recordCard.normalize` reads it.

**Email bodies** (`m-html-view`, IronStone design-drawers-commons §12 reading pane). DOMPurify (`libs/dompurify`, loaded with the
first view) cleans the HTML: the HTML profile only (no SVG or MathML), and no script, style element (the message's style blocks
are taken out first and cleaned as CSS), form or control, frame, object or embed, base, link, meta, media or template, and no
`srcset`, `poster`, `ping`, `formaction` or data- attribute of the sender. `moqui.htmlView.process` then walks the result:

- **Images.** `data:` images stay; `cid:` ones come from `cid-map`, whose URLs (this origin only, with the session) are read into
  `data:` URLs first, since the frame shows no other; a remote (`http`, `https`, or `//`, which takes the page's scheme as the
  frame would, and is dropped where that is neither) image is a placeholder of its size with its
  alt text until "Show images" (the bar, or `allow-remote` set by the host for a trusted sender), and a tracking pixel (at most
  2 by 2) is dropped; a relative or `javascript:` source is dropped. `remote-images` reports the count, CSS backgrounds included.
- **Links.** `http`, `https`, `mailto`, `tel` and anchors stay (a `//` one with the page's scheme), with `target="_blank"` and
  `rel="noopener noreferrer"` but `mailto:`, which stays in the frame: the view's click listener on the frame's document emits it
  as `compose` (`moqui.htmlView.mailto` reads it) for the host's composer (Inbox opens a new message to its address and
  subject). Any other `href` is removed (the text stays). A `target` elsewhere is removed.
- **CSS.** In style attributes and style blocks: remote `url()` only when images are allowed, no `@import`, `expression()`,
  `behavior` or `-moz-binding`, no fixed positions; backslash escapes are read first, so none hides a `url()`.
- **Reply history.** The quoted part at the end (Gmail `gmail_quote`, Apple Mail and Thunderbird `blockquote type=cite`,
  Outlook `#divRplyFwdMsg` and what follows it, Yahoo, a "-----Original Message-----" line, or a last `blockquote`) goes into a
  `<details class="m-hv-quote">` behind a "•••" summary, which opens without a script. A quote with a reply after it stays.
  A text body is escaped, its URLs and addresses made links, and its trailing `>` lines with the "On ... wrote:" line before
  them collapsed the same way.

The frame is `<iframe sandbox="allow-same-origin allow-popups allow-popups-to-escape-sandbox" referrerpolicy="no-referrer"
srcdoc="...">`: no `allow-scripts`, so nothing in the message runs even if the cleaning missed it; `allow-same-origin` only so the
host can measure the content (with no script in the frame it cannot use it); links open in a normal window. For a
[guarded account](../ai/Guarded-Accounts.md#links-to-other-sites) it is `allow-same-origin` alone, so no link opens before the page has asked. The document's
policy (`moqui.htmlView.csp`) is `default-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src data:; base-uri 'none';
form-action 'none'; frame-src 'none'`, with `data: https: http:` for images and fonts once images are allowed, and a
`<meta name="referrer" content="no-referrer">`.
The host sizes the frame to `#m-hv-root` after it loads and again when the frame's width or content changes (a
`ResizeObserver` from the host), an image loads or a quote opens: the frame is as tall as the message and the page scrolls,
not the frame. Dark mode: a plain message (no colors or backgrounds of its own) takes light text on the dark card; a designed
one stays on a light card (`m-html-view-card`). Without DOMPurify (the script blocked) the view shows the message's text. The
pure parts (`imageSource`, `linkHref`, `schemeRelative`, `mailto`, `css`, `isDesigned`, `autolink`, `textToHtml`, `quoteStart`, `quoteKind`, `collapse`,
`process`, `splitStyles`, `csp`, `srcdoc`) are tested in `WebrootVue.qvt.htmlview.test.js` over a small fake DOM; the sandbox,
the policy, Show images, the quote toggle, the height and dark mode are `gate3_browser.rs`
`the_html_view_cleans_sandboxes_and_sizes_a_message_in_chromium` on the gallery's Message screen.

In XML: `<html-view html="${message.body}" text="${message.bodyText}" allow-remote="trustedSender" cid-map="cidMap"
collapse-quotes="true" dark="auto"/>` (with `id`, `condition` and `style`). The HTML and text are attribute values, never
template text, so nothing in a message is compiled; a server-static screen binds them over its data. The html mode cleans the
HTML on the server (`StringUtilities.cleanHtml`, the safe set without styles) into a frame sandboxed without scripts that loads
no image but `data:`; the text and print modes write the text (or the HTML's text).

## Lists by width

A form-list in the browser shows the columns that fit its width, and wraps its text rather than cutting it
(plans/archive/MR-Upgrade-Framework.md, Round 3).

**Text wraps.** A list cell's text wraps: a long name takes a second line, nothing is hidden behind an ellipsis. What reads as
one token keeps its line whole, neither wrapped nor cut: an id (`m-id`, which the macros give a display of a field named
`...Id`), a date or a time (`m-date`, a display whose `format` is a date's in a server-static screen; the value classes
`Timestamp`, `Date`, `Time` in a merged one), a number or an amount (right aligned, `currency`, a number's value class), a
status word (`m-status`, which the macros give a `display-entity` of `moqui.basic.StatusItem`; a chip) and a button. In the
field's `style`: `m-wrap` lets such a field wrap after all; `m-clip` keeps a long text to one line of at most
`--m-clip-width` (24rem), cut with an ellipsis, for a free text in a dense list where a line a row matters more than the text.
A cut `m-clip` text shows whole on hover (`moqui.clippedCell` sets its title) and, on a touch screen, on a tap of it that is
not a link (`moqui.clippedTap`, `m-clip-open`); a tap again closes it. Plain html (`moqui-html.css`) keeps the same tokens on
their line and wraps the rest, `m-clip` too (it has no script to show a cut text).

**Columns by width** (`moqui.listColumns`, the `v-m-columns` directive). ScreenQvt.js writes `v-m-columns` on a list's grid
(its value `{fields, priorities}`: the field names of each column and the priorities they declare) and `m-static-form-list`
adds it to its own (from `columnPriorities` and `columnNames`, or the columns it lays out); the shell registers the directive
(`qvt.columnsDirective`). As the list narrows, the column of the largest priority number goes first, of one priority the
rightmost first, until the rest fit; as it widens they come back, a column only with 24 px more room than it needs (so a page
scroll bar that comes and goes with the rows' height does not flip it; other rows or another text choose the columns as for a
list just drawn, without it). A column the list is filtered by (a find parameter of
one of its fields, its `_from`, `_thru`, `_period` or `_pdate`, in the page's address or the list's in-place query) is never
left out. A column's priority:

| Priority | Column |
|---|---|
| declared | `priority` on a form-list `field` (mr-xml-form.xsd): 1 is kept longest; a column of several fields takes the smallest of theirs; the first column too |
| 1 | the first column (the record link), never left out |
| 2 | a column whose data rows hold a link, a button, an input, a number or an amount, a status or a chip; and the first column of text that wraps (a name) |
| 3 | a column no wider than 10rem on one line: an id, a code, a date, a short name |
| 4 | a text up to 20rem on one line |
| 5 | a longer text |

What a column holds is read from its data rows, not the first, second or last (add) rows nor the total row. A column needs its
width on one line; one whose text wraps needs half that, at least 10rem and at least its narrowest (its longest word, its
title), so a long name takes a second line before a column goes. A text area that grows with its text (`autogrow`) is measured
by its `cols`, not by its words. The widths are measured once for the rows drawn (each column on
one line, then each at its narrowest: the classes `m-cols-natural` and `m-cols-least` on the grid for the measure, read as
layout widths, `offsetWidth`, so a dialog's opening scale does not change them), and again when the rows or their text change
or the density does; a resize only plans again, and a fit that leaves the room, the rows and the columns left out as they were
writes nothing. Every list waiting is measured together in the next frame, with each layout written for all of them before it
is read, and the scroll places around the lists are put back after it. The columns left out are `m-col-off` in every row of as
many cells as the head (not a sub-row); the selection column's width is kept out of the room.

The room is read while the grid is as wide as it could be (`m-cols-probe`): its `q-table__container`'s inner width, which a
box with a max-width (a dialog's card) then gives, and no more than the inner width of the box that keeps its width as columns
are left out: the container, or the box above the highest one whose width follows its content (an inline or table box, a
float, a `col-auto`), as for a list in a panel's table cell. Both are observed (a ResizeObserver).

The columns are those the list draws: the user's choice (`select-columns`, a saved find's columns) is applied by the server
before, so width leaves out only of what the user chose, and a column the user did not choose never comes back by width. While
any column is left out the header row ends in a `+n` control (`m-cols-more`, kept the last cell of the head): its title names
the columns left out, and a click shows them all, the list then scrolling sideways in its box, until a click on it (now `−n`)
fits them again; when it goes while it has the focus, the focus goes to the head row. The values of every row are then side by
side, which a row's tooltip or expansion would not give, and the control works by keyboard and on a touch screen; the record
itself (its row's link, or peek beside the list) shows every value too. A list without a header row is not fitted.
`m-form-list` (a `.qvue`'s list) is fitted by the defaults: its cells are the `.qvue`'s slots, which declare no priority and
name no fields, so no filter keeps a column of it; a slot's cell is a column only with the class `td` (`th` in the header), as
a div table needs.

The terminal does not read `priority`: it lays out a list's columns in order and scrolls a wide one sideways with its first
column kept (Shift+Right, [TUI](TUI.md)), so every column stays in reach in the order of the titles; leaving some out by
priority would make Shift+Right's order differ from the screen's. Plain html shows every column, its table scrolling.

## List views: board, calendar, tree and lanes

style-guide §3.6, §3.7 and §8.2: `<form-list views="board,list,calendar">` with a `view-board` and a `view-calendar` (mr-xml-form.xsd)
is an `m-list-views` around the list. The views show the rows of the list's page (a calendar with `range-find` asks for the rows of its dates, below), so a filter of Find Options or the
head, a sort, a saved find, another page or page size change what each shows; the list's nav row (and a head with find fields) stays
above the board and calendar, its rows are hidden. The switch (`q-btn-toggle`, list, board and calendar icons) is above the list; the view
is the URL's `view` parameter, else the one chosen for the form in this tab, else the user's `LIST_VIEW_{screen path}#{form}` preference
(set through `$root.setPreference` on a switch), else the first of `views`; a view the list does not have counts as none. A
`{form id}_view` parameter comes before `view`, for one of the lists of a page. After a move on a board or calendar or an in-place edit
in them, back to the list the screen is loaded again (`reloadContainer` of the screen's container, else `reloadSubscreens`; an m-static-form-list fetches its
rows), so the list has what changed.
A board or tree without `transition` does not move; the macros leave it out when the view has no `transition`, when the user may not
use it, or when the view's `move-condition` (mr-xml-form.xsd) is false for the render (a server-static template binds `transition` to
the condition over the scope). The same way a form-list's `row-selection` `condition` that is false leaves out the selection: the
server-merged macros write no m-checkbox-set, checkbox column or actions, and a server-static template binds `selection-id-field`
of m-static-form-list to the condition, so the component draws no selection.

| `board` | |
|---|---|
| `groupField`, `titleField`, `sumField`, `sumFormat` | the column of a row, its card's title for the default card, and the sum in each column's head (`#,##0.##`) |
| `columns`, `flow` | the known columns in order (`{value, label, color}`) and where a status may go (`{statusId: [toStatusId]}`); the server-merged macros write them from `org.moqui.ui.StatusServices.get#ListViewColumns` (every status of the type in sequence order, with the status color map's colors, then the other values with the description of the status or enumeration they are), a server-static list asks the root screen's `listViewColumns` transition for them with the values its rows have |
| `columnOrder`, `statusTypeId`, `statusFlowId` | the columns given (each shown even with no card; a value of a row outside them is a column after them, labelled as the server sent it, a status by its description), the status type when the rows may not have every status, and the status flow of the drag hints (`status-flow-id`, Default when not given, `_NA_` for rows of several flows, which outlines every column; the transition still checks the record's own flow) |
| `columnLabels` | `column-labels` (mr-xml-form.xsd), the app's own titles by column value (Manufacturing's Draft for WeInPlanning): a column it names takes that title over its description, an empty column too, and a value it leaves out or gives an empty title keeps the description. The server-merged macros write the titles into `columns` and send the map for a column they did not list (a row of `all-rows`); a server-static template binds it to the expression over the scope (an expression that fails gives no titles), and `moqui.listViews.labels` reads an object, a Map, `value:title` text or a list of such texts or `[value, title]` pairs, each title an own property. A Group by choice of another field drops it |
| `transition`, `parameters`, `keyFields`, `parameterName` | a card dropped in another column posts `transition` with `parameters` (the transition's and the list's `hidden-parameters`), the row's key fields and the new value as `parameterName` (else `groupField`); a refusal (errors in the answer, or a failed request) puts it back and shows the message. While a card is dragged the columns its status may go to (`flow`) are outlined and the others dimmed |

The cards move with SortableJS (`libs/sortablejs`, loaded when the board is first shown) in its fallback mode, so a mouse, a pen and a
touch (after a short press) drag the same way and the page keeps its vertical scroll; within a column the order is the list's. A click on a
card follows the first link of its title (the title field's cell, as the list writes it), unless it was on a control of the card (a link, a button, a field, an in-place edit `m-editable`, a clickable chip, anything with a button-like role or `data-card-control`: `moqui.listViews.onControl`). Columns scroll
sideways, 82% of the width each on a phone.

| `calendar` | |
|---|---|
| `startField`, `endField`, `allDayField`, `titleField`, `colorField`, `colors`, `resourceField`, `resources` | an event from a row: a time stamp (epoch millis, as the server sends one) in the user's time zone, a date (`yyyy-MM-dd`) as a whole day, `Y` in the all-day field as whole days (a time stamp end at midnight is the day after the last); no end is an hour. `colors` is `color-map` (and the status colors of a status field), else a brand color by the value's hash (`moqui.listViews.colorOf`). `resources` (`{value, label}`) adds to the rows' |
| `modes` | `month`, `week`, `day`, `list` (agenda), the first shown first; on a phone day and list. The mode and day are kept for the form in this tab |
| `transition`, `parameters`, `keyFields` | a drag moves an event (15 minutes in the week and day grid, by days in the month and the all-day row), its lower edge resizes it; the transition is posted with the key fields, the new start and end (epoch millis, or a date for a date-only value; a date-only end is the last day) and, in the day mode with a resource field, the new resource. A refusal puts it back |
| `createTransition`, `createParameters`, `createScreen` | a click or drag on empty time (a day in the month) opens the quick create: `createScreen` in the dialog with the start and end (`yyyy-MM-dd HH:mm`, the user's zone) and resource as parameters, else a form posting `createTransition` with the title, start, end, all day and resource |
| `rangeFind`, `rangeUrl`, `listName` | `range-find="true"`: the calendar shows the rows of the dates it shows, not the list's page, so a calendar list needs no large page size. As its dates change (and when the list changes) it asks `rangeUrl`, the screen's form request (`{screen}/actions/{form}`), for the list's find with the range added and no paging (`moqui.listViews.rangeFinds`: with an end field, what overlaps the dates, `{start}_thru` and `{end}_from`, and what starts in them, for an event with no end; a day wider on each side; epoch millis; `pageNoLimit=true`), with the screen's other parameters (the list's filters), and takes the rows of `listName` from each answer, each once (`rangeItems`: a row on the list's page keeps its `card_{index}` slot, another shows the `card` slot or its title). The last answer asked for wins; until it comes, or when it fails, the page's rows show. The list and the board keep the list's page |

A click on an event opens its card (the same `card_{index}` slot) in a menu by it. The day mode with a resource field has a column for
each resource. Times are wall clock in the user's zone (`moqui.listViews.wall` and `millis` over `Intl.DateTimeFormat`), as UTC day
numbers and minutes, so the browser's own zone never counts. The pure part is `moqui.listViews` (`views`, `boardColumns`, `events`,
`layoutDay`, `monthWeeks`, `moveParams`, `parseTime`, `timeOut`, `onControl`, `visibleDays`, `rangeFinds`, `rangeItems`, `boardFor`,
`findParams`, `answerRows`).

### The rows of a view

The server-merged macros write the list and the rows of the view the page opens with (the `view` parameter, else the preference,
else the first): the `card_{index}` slots of a board or a calendar, the `tree_{index}` slots of a tree, or the `lane_{index}` slots of the lanes. When the user picks
another view for the first time, `m-list-views` asks the screen's address again with the parameters it has now and
`moquiListRows={form id}.{view}` (posted when they are longer than an address may be), and the answer (`merged-fragment`, `private,
no-store`) is that view's `m-list-view-rows` alone. The page's print, html, terminal and server-static renders have no such request.
[Entity Watch](../logic/Entity-Watch.md) watches such rows apart from the page. Told of a change to them, the client offers it as for
a list, and rows that do not show now are read again when their view is picked.

- **The switch.** The view before stays in use until the rows are here (`aria-busy`, and the page's loading bar). Picking another
  view meanwhile, or pressing the one shown, drops the request. When it fails, the view stays and the reason is shown. A view shown
  for this tab that differs from the one the server wrote (`sessionStorage`) is asked for once the page has loaded.
- **Which rows.** A view draws the rows of its own answer, values and cells, so a record added since the page shows in it. They are
  kept for the page: a second switch asks nothing. A move or an in-place edit in a view makes the rows of the others old, and each
  is read again when it is picked next; back to the list the screen is loaded again. A request for rows waits for a change still
  being saved, and a view that shows when a change made in another is saved is read again then.
- **Selected rows.** A row-selection belongs to the list. While another view shows, a chip says how many rows are selected in the
  list: a click on it goes back to the list, its remove button clears the selection. A selection that ends because the list is read
  again is told.
- **Focus, announcement and address.** The focus stays on the switch, and a `role="status"` element says the view's name once it
  shows. A page whose address or screen names a view has the one picked put in its address in place (`replaceState`), so a reload, a
  copied address and the way back show it, and Back does not step through views. On a page with more than one list with views the
  pick goes in `{form id}_view`, so the others stay as they are. A screen's own parameter named `view` whose value is not one of the
  list's views is left as it is.
- **What the screen does.** The request is a render of the screen (`crates/moqui-core/src/screen/list_rows.rs`): the same login,
  authorization, entity filters, screen actions and find. It only reads. It runs in the firm write fence, so a screen whose actions
  write is refused with that error when a view is picked, where the write would else happen twice: put such a write in a transition.
  It is not put on the screen history, and messages saved for the next page stay for it. The fence is about records: a session
  attribute that a screen action sets or removes is set or removed by this request too, as when the page is loaded again. The lists
  before the one asked for do not run their finds, and the render ends when the rows are written.

**Group by and all rows.** A `view-board` with `group-fields` has `groups` (`{field, label, columns, flow}`, the default field first):
a Group by menu in the bar while the board shows, the choice kept for the form in this tab (`moqui.listViews.boardFor` is the board as
grouped by a field: its columns and flow, a status field's, else the rows' values; a server-static board asks `listViewColumns` for a
status field's). A move posts the field's name as `groupField` and the new value under the field's name (`parameterName` for the
default field). With `all-rows="true"` the board has `allRows`, `rowsUrl` (the screen's form request), `listName` and `maxRows`: while
it shows (and when the list changes) it asks for the list's find with `pageNoLimit=true` and shows its first `maxRows` (500) rows, each
once (`rangeItems`, as range-find); the list and the calendar keep the page. The rows are cut in the browser, since a `pageSize` in the
request would be kept as the user's page size (`screen.user.page.size`).

**Tree** (style-guide §3.15, `view-tree`; `m-list-tree`). The tree's settings:

| `tree` | |
|---|---|
| `parentField`, `keyFields`, `childCountField` | a row's parent (its key, the first key field's value) and number of children (none: no chevron; without the field a row has a chevron until it has been opened and has none) |
| `columns`, `rollups` | the list's columns (`{fields, label, align}`) less the roll-up fields, and the roll-ups (`{name, label}`): columns at the right, a leaf's muted, numbers as `#,##0.##` and other text as it is, the totals row the sum of the top-level rows |
| `childrenUrl`, `childrenParameters`, `listName` | a level: a GET with the list's find (`find`, without the parent field and its operators), the parent's key as `parentField` and `pageNoLimit=true`; 200 rows of a level show, then a Show 200 more row, and a level that fails in an error row with Retry, one coming in a skeleton row |
| `ancestorUrl` | the parents of the known rows that are not known, asked with `ids` (a comma list) and again for those the answer names; shown muted, with no slot |
| `maxLevel` | `view-tree max-level`: the deepest level a row may be moved to, with the rows known under it. A move past it is none: Tab does nothing, a drop into a row that would put it there goes before or after that row by its halves, and one after an open parent goes after it. With 1 the list is flat, its rows only change places, and Tab goes on through the page |
| `confirmMove` | with XML `view-tree confirm-move="true"`, qvt confirms each drag/keyboard move with the row and old/new parent labels before posting; omitted/false preserves existing behavior. HTML stays read only; terminal apps use an explicit Move form. |
| `transition`, `parameters` | a move posts the key fields, `parameters`, `parentField` (the new parent, empty at the top) and `previousSiblingId` (empty for the first). It shows at once, with the new parent open, and is one of [the list's changes](#the-changes-of-the-lanes-and-of-a-tree). A drag starts from a row's own area (not a control): its upper quarter over a row is before it, the lower after it (an open parent's first child), the middle into it as the last child, a closed row held 600 ms opens; Alt+Up and Alt+Down move among the siblings, and once a row is clicked or reached with the arrow keys Tab indents under the sibling above and Shift+Tab outdents after the parent, until Escape. For one who came to the row with Tab, Tab goes on through the page. A row moved with a key keeps the focus, also when the page loads |

For a multi-parent graph, put a stable path/edge occurrence field first in `key-fields`, followed by the record and original dated-edge key fields; `parent-field` then holds the parent occurrence ID. All key fields reach a move, so the server can change one edge while preserving other parents.

The rows known are the page's (each with its `tree_{index}` slot, the list's cells), the levels fetched and the ancestors, placed by
their parents (`moqui.listTree.childrenOf`; a row whose parent is not known at the top) and drawn depth first (`visible`). The rows open
are the branches that hold a known row, but for what the user opened or closed, which is kept for the tab by the row's key
(`{LIST_VIEW_ key}_tree`, `{key: true or false}`), so a row that the list has not shown before is not a closed one. A row kept open whose
children are not known is asked for when the list loads; no other is asked for by itself. Expand, in the row of the view switch, to level 1, 2, 3 or
all (`openTo`) opens the rows above it, asking for their levels as they come (all stops past 500 rows); the level is in the URL as
`treeLevel`. The indent is 20 px a level to the sixth, then the row shows its level (12 px to the fourth on a phone: `indent`). The keys
are the treegrid's on the focused row (not in a control): Up, Down, Home, End, Right (open, or to the first child), Left (close, or to
the parent), Enter (the row's first link). The rest of the pure part is `moqui.listTree` (`keyOf`, `placed`, `missing`, `within`,
`move`, `drop`, `place`, and for its changes `above`, `changed` and `posts`).

**Lanes** (`view-lanes`; `m-list-lanes`): the rows as steps, a line each in the list's order, in a column for each lane, with an arrow
from a step to each one it leads to. The lanes' settings:

| `lanes` | |
|---|---|
| `laneField`, `laneOrder`, `laneLabels`, `columns` | a step's lane, and the lanes as a board's columns (`boardColumns`): the ones named in order, an empty one too, then those the rows have; without `laneOrder` a lane keeps its place, and stays when its last step leaves it, until the page is opened anew; without `laneField` one lane with no title. `m-list-views` asks `infoUrl` for the `columns` of a status lane, or of the ones named, when there are none (a server-static list) |
| `titleField`, `keyFields`, `dividerField` | the step's name in menus, dialogs and what is announced, its key (the first key field's value; a row without one is no step), and the field that makes a row a line across the lanes with its text |
| `numberField` | `view-lanes number-field`: the field with a step's own number (5, 5a). It is written before the step's title, and menus, dialogs, a phone and the terminal name the step by it; a step with no value has none. Without it a card has no number and the steps are counted where they are named. The place that is announced (3 of 8) is always the count |
| `nextField`, `previousField` | the steps a row leads to, or comes after: a comma list, a list of keys, or a list of `{id, label, style}` (`style` `dotted`, else solid). One arrow for a pair, only between steps shown |
| `transition`, `parameters`, `parameterName` | a move posts `parameters`, the key fields, the lane as `parameterName` (else `laneField`; not without a `laneField`) and `previousSiblingId`, the key of the row it comes after (empty for the first) |
| `linkTransition`, `linkParameters`, `linkParameterName`, `linkLabelName` | an arrow added, removed or renamed posts `linkParameters`, the key fields of the step it starts from, the key of the other as `linkParameterName` (`nextId`), `linkAction` (`add`, `remove`, `update`) and its label as `linkLabelName`, when that is given |
| `linkScreen`, `linkScreenParameters` | the screen of an arrow, in the dialog: loaded with `linkScreenParameters`, the key fields of the step the arrow starts from, the key of the other as `linkParameterName` and `linkAction` `update`. Without a `linkTransition` a new arrow opens it too, with `add` |
| `createTransition`, `createScreen`, `createParameters`, `createTitle` | the Add a step dialog, `createTitle` its text and its buttons' when given ("Add a status"): a form that posts the title as `titleField`, the lane, `previousSiblingId` and `createParameters`, or that screen loaded with the lane, `previousSiblingId` and `createParameters` |

The steps scroll both ways in a box of their own under the lanes' titles, which stay in view; a lane is 176 to 320 px wide. The arrows
are one SVG layer under the cards (`aria-hidden`, since a step's label says where it leads). A line has one step, so an arrow leaves
the side of its step on a line that is free of cards, turns over the lane it goes to and enters the step there from above; one that goes
back up enters from below and is in the primary color. When a step of that lane is in between it goes down (or up) in the gutter beside
the lane instead. The arrows into one step on one way share the last part, each such part has a track of its own in its gutter, and a
gutter is as wide as its tracks need. Pointing at a step or an arrow shows its arrows strongly. The layout is pure, in
`moqui.listLanes`: `links`, `rows`, `lanes`, `arrows`, `plan` (the ways, tracks and places on each card's sides), `columns` (the widths),
`paths` (once the cards have their heights), `placeAt`, `above` and `below` (a place as the rows it is under), `step` and `beside`.

What changes a step or an arrow, each with a key and in the step's menu (its Actions button):

| | |
|---|---|
| Move | a drag, from anywhere on the card but a control of it (a touch held a quarter of a second); `M`, then the arrow keys to choose the lane and the place, Enter, or Escape; Alt with Up or Down for one place at once; Alt with Left or Right for another lane, where the step goes once when Alt is let go (a lane it only passes changes nothing; when the window loses the focus before that, it stays picked up as with `M`); Move to, Move up and Move down in the menu |
| Arrows | a drag from the handle at a step's corner to another step; `A` or Arrows in the menu, which lists them with a Remove for each and adds one; a click on an arrow removes or renames it. With `linkLabelName` a new arrow asks for its name (the cursor is in it), and the dialog has a field with a Save for the name of each. With `linkScreen` the dialog and the menu of an arrow have Edit |
| Add | Add a step above the lanes, the plus of a lane (after its last step), `N` or Add after this in the menu |

The arrow keys, Home and End go between the steps (one is in the tab order), Enter opens one, and a change is said in a `role="status"`
element, as is one that is refused. A step picked up with `M` is put back when the focus goes elsewhere. Narrower than 600 px the steps
are below each other, each with its number and lane, a mark between two when the first leads to the next and a line for each other
arrow; `M`, Alt with Left or Right, and the menu's Move to open the dialog there. A place is among the rows shown, so give such a list
`paginate="false"`.
See [The changes of the lanes and of a tree](#the-changes-of-the-lanes-and-of-a-tree) for how they are saved.

**Peek** (style-guide §3.8, form-list `peek-url`). `peek` is `{url, parameters, keyField}`. From 1280 px a Peek toggle by the view switch
(kept as the `LIST_PEEK_` preference) puts a pane at the right of the views, 55% of the width until its separator is dragged (320 px to
what leaves the views 480 px; kept for the tab): a click on a list row (`data-row`), a card or a tree row, not on a control of it, loads
`url` with the row's `keyField` and `peek=true` there (`m-dynamic-container`), Up and Down (not in a field) open the previous and next row
of the view (on a focused list row its row keys move, `j` and `k` too, and the pane follows: Keys), Escape closes it; Open full goes to the detail. The key is in the URL as `peekId` (`replaceState`, the screen not loaded
again), so a peeked row is a link; the peeked row is the list's selected row. A record screen may declare `<parameter name="peek"/>`
to draw a compact form in the pane, but no URL the server builds carries `peek` (`NEVER_CARRIED` in `screen/url.rs`): a link out of
the pane opens the full screen. A form or an in-place edit in the pane whose answer is the peeked record's own screen leaves the user
at the list: the list and the pane load again, or, with `_openDialog` in the answer, the pane alone with that dialog open. An in-place
edit in the pane whose answer names no screen has the list's rows read again. The pane loads with the parameters it has at that time,
not those it was opened with, and the element that made the change (by its `id`) has the focus again when it is drawn, unless the user
has gone elsewhere. Any other answer opens its screen.

### The changes of the lanes and of a tree

The changes of a list's lanes, and the moves in its tree, are a queue, since a transition may check what the list gave (a file's hash, a
map's version, a routing's revision, in `hidden-parameters`) and since a place depends on the change before. The rules are pure, in
`moqui.laneChanges` (`add`, `next`, `answered`, `loaded`, `waiting`, `posts`); `laneQueueOf` in `WebrootVue.qvt.js` runs them for the
`m-list-views` that shows the list:

- A change shows at once and waits. The first is posted; once it is answered the list is read again in place (`moquiListRows`; for a
  server-static list its rows, `reload`, and its screen's data, `reload-screen`), and only then the next one goes, with the parameters of
  that read and with `previousSiblingId` worked out in its rows: the nearest row the step was put under that is still there. Every change
  not yet in the list shows, in order. A tree is read with the levels that are open, and those of the rows that wait to be moved and of
  the rows they go under, closed or not; it shows the rows of before until all of them are here. When such a level does not load, a move
  whose row before is not known is given up, as it would go first.
- The moves of a tree are worked out one after another (`inTurn`), by keys and by drops alike, each from the rows as the one before it
  left them, since one may wait for the rows of the level it goes in, or for the user to confirm it. Meanwhile the other keys wait behind
  it too, so that each is for the row the user means, but not those on another row that the user has gone to since. Enter that waited
  opens its row only when the user is still there. A move is given up, and counted in the message, when that level does not load or is
  not there after 10 seconds (`LEVEL_WAIT`), when its row or the row it was to go in is gone, when a change before it was refused, and
  when the page is made anew before its place is known. The page does not load again and is not closed without the question while one
  waits.
- A row without a key of its own may have its place as its key, written with `@` first (`@b2`, the second paragraph break of a story).
  When a move changes the order of such rows, those that wait and the tree take the new keys by comparing the rows with the move and as
  they were read (`moqui.listTree.placeKeys`, `renamed`); when the two do not have as many, what waits is given up. The lanes do not do
  this: there a move that changes such a key may put the one that waits beside another row, so a list with lanes gives keys that a move
  of a step leaves as they are.
- A tree has the queue from its first move until the page has loaded after the last, so a page with a tree where nothing is moved is as any
  other. A list with the tree or the lanes as its only view is not read by itself: the page loads after each change that is saved, once the
  user pauses, and then the next one goes.
- One change of the page is on its way at a time, and a list is read before its next change when something of another was saved: two
  lists of a page may check one hash.
- The page is asked for again when nothing was changed for a second, since other parts of it may show or post what changed. It is
  drawn in place ("Pages updated in place" above): it waits only while a form is sent, something is carried or the
  user types, and the lanes or the tree stay as they are, with the focus, an open dialog and the changes that wait. So they
  do when a form of the page is saved. A change waits while the page is on its way and is then posted from the page's rows and parameters
  (`drawn`), or from the view's own once they are read, when the server wrote those of another view. A queue goes by the page's address
  and takes the new one when a save adds a parameter (`follows`).
- A page that is not drawn in place (opted out), and a list in a container, loads anew. It waits while a dialog is open or a field has the cursor, and while
  something is typed that could not be put back (outside a form, or in a row with no key); a load on its way is given up when the user
  goes into a field, types or sends a form. The view is made anew then, scrolled where it was with the focus on its step or row. The queue
  is kept apart from it, so a change made meanwhile waits for the new one and goes on there.
- What was typed in the page's forms is put in those made anew, with Entity Watch off too (`moqui.watch.keepWhile`, `WebrootWatch.js`),
  chosen files as well, and a value that was changed elsewhere meanwhile is asked about. A form is known by its name and by the
  container or dialog it is in, and the text stays at its page and record (`moqui.pageAt`): it is not put in a form of another one, nor
  in a container that was given another address. The form of a row goes by the key fields of the view (`rowKey`), since the row may have
  another number then. The same goes when a form of the page is saved and its answer shows the page again.
- A form of the page posts what it was drawn with, so one sent soon after a change, or after a refused one, may be refused by a check of
  a version. The list is read then, and the page loads again though the cursor is in that form or in its dialog, once the user pauses
  for a second: the form has the present version, what was typed and the cursor (in a rich text too), its dialog is open again, and it
  can be sent again. A dialog out of a row's menu, which goes when the menu is made anew, loads alone in its place, with the parameters
  that the list's changes post now. The list is read first since the server gives what a refused form posted to the next request of the
  session, with the old version. When the lanes or the tree are the only view, or another one shows, a small request is made in its
  place, and of a server-static screen its data is read (`readKept`). The whole page loads for a form that does not load with the list
  (`apart`): one around the list's container, or on a server-static page one in a container or a dialog with a screen of its own. This
  holds with another view of the list shown too.
- An `m-dynamic-dialog` opened while a change is on its way opens empty and asks for its screen once its address has the version from
  after it (`ahead`): one in a row with the rows, one beside the list with the page drawn in place, which is asked for at once then (10
  seconds at most). It follows what the page shows and never what another person saved unseen: a dialog that is open already keeps its
  version, and is refused when that is old. The cells of a row stay as they are, whole, while its menu or a dialog is open, as the row at
  that place may be another record's by then: a dialog opened from that menu has the version from before, and is refused once.
- A form in an open dialog of the page (`m-container-dialog`) keeps the version it was opened with (a hidden field named like a version,
  revision, stamp or hash) when the page around it is drawn, as what is stored by then may be another person's save that the user has not seen.
  The server refuses it once, what was typed stays, the user is told to look at the page, and it is sent again with the version of now. It has
  that at once after a save from the same dialog, and when the user takes the changes with **Refresh** (`moqui.watch.unseen`). So a dialog
  opened between a save of one's own and its answer is refused once too: the client cannot tell whose version came with the page.
- What is open over a row is known by the number of the row, which another record may have once the page is drawn. When what it sends of the
  record is not what it was, it is closed, and what was typed in it is offered to be copied (`moqui.watch.staysOpen`). What a dialog's forms,
  or the address of one that loads a screen, send is looked at without versions: the key fields of the list and all else that is named as
  an ID, where every key field is in it, so a status or a name may change; else all of it (`moqui.watch.tells`). A dialog with nothing of that
  goes by its row: what the row's forms send and where all its links go; so does a row's menu in which nothing posts, with where its own
  links go. Of a menu with links that post, all that they send counts, also the versions. A script's list is known by its key only with `key-fields`. A question (`confirmation`) that is agreed to is sent only when its button still sends
  what it did as the question was asked; else the user is told to look at the page.
  So it is where the user is asked for their password (`recent-auth`, or an answer that asks for a recent sign-in): the values, files, address, ticked rows and button are taken as it is pressed (`m-form` `takes`) and exactly these are
  sent, unless what the user cannot change in the form (`moqui.watch.sends` with its versions) is not what it was, or the button asked
  another question (`confirmation`: "Pay 100?"), or the form or the button is gone; a plain link is followed only where it led. So a hidden field
  must be the same each time the page is drawn: a random value or the time of now in one has every redraw refuse the form (a one-time key, `moqui.isOneTime`, may differ). The password question
  closes when its page is left (Back), and nothing is sent. An in-place edit (`m-editable`)
  saves with the address and parameters it was opened with, and closes when they are another record's. Give a row's dialog the record's key in
  its `id`.
- An entry of a `section-iterate` is in no list, so its dialog goes by what it sends, else by what it says; so does that of an entry within a row, as
  the list's key fields tell only the row. A page made anew opens a row's dialog
  again where its record is, and that of an entry not (`moqui.watch.reopens`).
- A card of a board, like a step or a row of the tree, is its record's where the key fields are known, so its cells and what is open over it
  go with it when its number is another.
- The focus goes with its record as the rows move: that of the row that the row keys act on, of a button or a link in a row, and of a field with
  its cursor, so that what is typed on goes there too. The record is known in the same way, or where no other row has the same by what lasts in it: its IDs, each value named like a key
  (a sequence, a line, a date) and where it is sent, so another item of the same order is not it. A field whose record is gone loses it, and so does a
  button when the page is drawn for a change made elsewhere (in a list the row there now has it). An entry of a `section-iterate` within a row goes by itself and not by the row. A drop-down or a calendar that is open in a row
  is closed when the row is another record's (`moqui.watch.focusStays`).
- While a form of the page is sent, the page and the next change wait for its answer. A form that was saved has the list read before the
  next change. A form whose answer names no screen keeps the version it posted, as anywhere: sent once more it is refused once, and then
  has the present one.
- A refused change is taken back with all that waited behind it, which were made on what did not happen. The answer's message shows, then
  how many changes were not saved when any waited, and the list is read again, so it shows what is stored. When nothing answered or the
  session has ended, the list is read before the next change instead.
- Another view picked while changes wait opens once they are saved, those that wait for a level in the tree too; of several the one picked
  last. Going to another page or record gives up those that wait, and says how many; what was posted is saved. The browser asks before it
  closes the page on changes that wait.
- A list that does not load gives up what waits, and says so. A page that does not load again leaves the view as it was, and the queue
  goes on.
- After a second a sign says Saving at the top right of the view, also while a move waits for a level. A change with no answer yet holds
  up the other changes of its page, not those of a page opened after it.

A server-static page is not loaded again, but for such a form. The list and the screen's data are read after each change, and its forms
take their new first values with what was typed kept; its other lists keep their rows until Entity Watch says they have changed, or they
are read for a change of their own.

The dialogs of a new step and of an arrow's screen post by themselves. One opens once all changes are saved, and the list is read again
after it unless its answer names a screen. When it is refused the list is read too, and the form gets what the list gives now (a new
version), with what was typed: it can be sent again. A link in a card that posts (a Remove) is not in the queue.

## Scan input

The `scan-input` form field (`mr-xml-form.xsd`; IronStone style-guide §8.1, Warehouse WH-SCAN) is a field for a keyboard-wedge
barcode scanner and for typed codes. Its `resolver` names a service; the client never names it. Every screen has the implicit
transition **`scanResolve`** (`crates/moqui-core/src/screen/scan.rs`, the screen's view authorization). It is a read, so it takes
any method, as a `dynamic-options` transition does: the browser clients POST, which must carry the session token, and the
terminal client searches it with a GET. It takes `scanForm` and `scanField`, finds that `scan-input` in the assembled form, and
calls its resolver with:

| In | What |
|---|---|
| `scanText` | the text scanned or typed, its trailing line ends cut (`term`, a drop-down client's search, stands for it) |
| `allowedTypes` | the field's `allowed-types` as a List, empty for any |
| `scanId` | the client's id of the scan intent |
| the `parameter` and `depends-on` names | the screen's context (facility, task) and the form fields the field names; no other request value |

**The resolver must check everything again.** The form does not protect it: it runs for any request that names the form and
field, also where a `conditional-field` or a section's condition leaves the field out of the page, and the `parameter` values it
gets are client input (the values the screen rendered, sent back by the page). A resolver checks the user's permission and the
facility, task and other context itself.

The resolver answers `matches`, a List of `{identityType, id, label, detail}`, and `parsed`, the GS1 fields of the text as
`ec.resource.parseGs1` answers them ([Barcodes](../data/Barcodes.md); `moqui_lib::barcode::Gs1Data::to_value`). The transition
answers JSON `{scanId, scanText, matches, parsed, options}`: the matches of the allowed types with an id (at most 50, a label
defaulting to the id), `parsed` from the resolver or, when it answered none and the text parses, from the framework's GS1 parse,
and the matches again as drop-down `options` (`value`, `label`). The resolver's own errors are a 400 with them; no such field is a
404. The scan inputs of one form need distinct `scan-id-field` names: assembling a form whose scans share one logs an error, and
`scanResolve` refuses it with a 400.

`m-scan-input`: Enter, or a Tab that ends a burst of keys (a scanner, under 35 ms a key on average: `qvt.scanEndsWithTab`), posts
the text. **Scan intent:** each scan gets an id (`moqui.randomId`: `crypto.randomUUID`, else a version 4 UUID from
`crypto.getRandomValues`, since `randomUUID` needs a secure origin); the same text again within 2 s of its first scan is a double
scan, the same intent with the same id (`qvt.scanIntent`), and while that intent is in flight or filled the field says Already
scanned. A new intent first clears what the last one put in the form (the id, `name_type`, `name_scanText`, the scan id and a match
waiting for Confirm), and an answer for an intent that is no longer the current one is dropped. One match fills `name` with its id,
`name_type` with its identityType, `name_scanText` with the text and the `scan-id-field` (`scanId`) with the intent's id, and
submits the form; with `auto-submit="false"` the form's own submit does, and sends as `name_scanText` what the field shows then, so
that a code which was typed and not entered is not lost: a transition reads that first. With `confirm` the match waits under the field with a
Confirm button while the focus stays in the field: Enter on the same text, or the button, confirms; other text is a new scan.
Several matches open a chooser (a click or the number keys); none is named under the field, the text selected for the next scan.
After a submit the field clears and keeps the focus, and an answer without errors for the form empties the scan's fields, so a
later submit of the form (another quantity, say) carries no scan id and is not answered as the scan's operation. The field takes
the focus on mount when nothing else has it, and the `focus-field` of its form goes before it, in a dialog too.

A transition passes the scan id on as its operation key, so a double scan or a second Confirm that does reach it answers the first;
the key is chosen by the client, so its lookup is scoped to the user. It reads the GS1 fields again from `name_scanText` rather than
trusting values the page parsed. The html mode writes a text input (`name_scanText`) with hidden id, type and scan id inputs that
`moqui-html.js` posts to the same transition with the same rules (the hidden inputs filled only when a match is taken; without
JavaScript the text posts alone); the tui mode a drop-down searching `scanResolve` with a hidden scan id made when the screen
rendered. The gallery's Handheld screen shows both forms of it.

## Layout panels: split, wizard and stack

**`m-container-split`** (style-guide §3.8). From 1024 px (`$q.screen.gt.sm`) a `q-splitter` with `unit="px"`: the side at
`side-width`, draggable from 200 px to the container's width less `min-main` (`moqui.splitLayout`, which a `ResizeObserver` on the
container feeds). A dragged width is kept in `sessionStorage` (`moqui.SPLIT_WIDTH_<id>`) at once and in the user preference
`SPLIT_WIDTH_<id>` once the dragging stops; a new page reads the session value, then the preference snapshot of the page
(`config.preferences`), then the attribute. Below 1024 px, or in a container narrower than 200 px plus `min-main`, the same
splitter is stacked by the style sheet (`m-split-stacked`), so the panes keep their content: with a `select-parameter`, a value of
that parameter in `$root.currentParameters` shows the main pane with a back button (it goes to the screen without the parameter)
and none shows the side; without one both panes show, the side first. The selection is read in the browser, so a server-static
screen uses it as it is. `data-stacked` on the element says which layout is shown. Side by side, the splitter is as high as the
`height` attribute, else the viewport below the split's top (less 16 px, at least 360 px; `moqui.splitHeight`, measured on mount,
on a resize of the window and of the container), so a long side list scrolls in its own pane and the page does not; stacked, the
page scrolls.

**`m-subscreens-wizard`** and the step protocol (style-guide §3.10). The steps are the subscreens of the wizard's screen in
the menu data (`navMenuList[pathIndex].subscreens`, the index read before its `m-subscreens-active` registers), so the current
step is the subscreen in the URL. Each `m-form` registers with the `mWizard` it injects; the **step form** is the first of them in
document order that is inside the step and not in a table, a form-list or a dialog. A step screen's form posts to its own
transition, and normally has no submit button of its own (one it has does the same as Next).

1. Next with a step form submits it (`submitForm`: the Quasar rules first; a refused validation or a failed request leaves the
   wizard where it is). A step without a form goes to the next step at once.
2. The answer of the step form goes to the wizard instead of `m-form`'s own `screenUrl` handling (`moqui.wizardAfterAnswer`):
   errors or validation errors stay (the field errors show on their fields); `redirectUrl` is followed when it is a followable
   link, and stays when it is not; a `screenPathList` that is not the current step (the transition's `default-response` named
   another screen, such as `../Review` to skip a step or the record the wizard made) is followed with `screenUrl`; otherwise, on a step before the last, the wizard goes to the next step
   with the current parameters, the step's own and the answer's `screenParameters` (`moqui.wizardStepUrl`), so a transition passes
   the draft record's id with `<default-response url="."><parameter name="importId"/></default-response>`. The last step's answer
   is followed when it names a screen and stays when it does not. A step form's answer adds no "Submit successful" toast.
3. Back, and the header of a done step, go to that step without submitting; a step shows what it saved before, so a wizard that
   can be abandoned keeps a draft (a record, or the session as the gallery's does).
4. While the step form posts (by Next, by Enter or by a submit button of its own: the form tells the wizard, `stepSubmitting`) a
   `q-inner-loading` spinner covers the step and Back and Next wait; it stays until the answer says to stay, or the screen it goes
   to (the next step, or the last step's own result) is there (`setUrl`'s completion), so a long last step (an import, a run)
   shows that it is working.

**`m-subscreens-stack`**: the first subscreen in menu order is the bottom of the stack; any other active one shows a breadcrumb
back to it. The html mode writes the wizard's steps as a numbered list of links with Back and Next links, and the stack's
breadcrumb (`moqui-html.css` `.wizard`, `.stack-crumbs`); a split is two columns (`.split`) stacked below 1024 px with
`data-selected` and a back link.

## Chat store and presence

IronStone impl-drawers-commons M10 (design-drawers-commons §1.8, §13): `WebrootChat.js` is `moqui.chat`, the page's store over the
notification socket, started by the shell root once mounted for a signed-in user. The server side is `org.moqui.chat.ChatServices`
(`framework/service/org/moqui/chat/ChatServices.xml`, which describes the rooms, the access rules and the pushes); BOSS's Chat screens use
the store for the live parts and their own transitions over those services for the rest.

**Agent cards** (plans/archive/LLM-A2A-Assist.md 4.13, docs/ai/Assist.md "Chat members, triggers and AI tasks"): a message of an agent member may
carry `event.assist`, an approval, a question or a reply of an agent's run. `chat.assistCard(event, me)` says who may act (any member
decides an approval, as the server checks; the requester answers a question and opens the run), `chat.decideCard(roomId, eventSeq,
{decision | choice})` posts the button to `/chatAssistCard`, and `<m-chat-assist-card :event :chat-room-id>` (its own name: the drawer's card is `m-assist-card`) draws it; the card changes
through the room's `update` push. `chat.typingText(roomId, userId)` is an agent's typing status.

**The pushes** are NotificationMessages that are not persisted and show no alert, routed by the socket to their users only:

```
chatRoom:<chatRoomId>  {kind: 'event', chatRoomId, eventSeq, event, roomChangeSeq}   // to the room's members: a new event, as get#Timeline lists one
                       {kind: 'typing', chatRoomId, userId, typing, statusText, tabs}   // to the other members (signal#Typing; nothing stored; statusText: an agent's "Searching…"; tabs, four digits each: only of who types in more than one browser tab)
                       {kind: 'typing', chatRoomId, userId, typing, own: true, tab}   // to the user's own tabs
                       {kind: 'read', chatRoomId, userId, lastReadEventSeq}    // a member's read marker (read receipts; none when CHAT_READ_RECEIPTS is N)
                       {kind: 'update', chatRoomId, eventSeq, threadRootEventSeq, fields, roomChangeSeq}   // a message's linkPreviews, poll or assist card changed; the same for everyone
chatUser:<userId>      {kind: 'room', action: 'joined'|'left'|'changed'|'role'|'settings', chatRoomId, changeSeq}
                       {kind: 'read', chatRoomId, lastReadEventSeq, changeSeq} | {kind: 'read', all: true, changeSeq}   // read in another tab or device
userStatus             {userId, presence, statusText, emoji, clearAtDate, inCall}   // to the user's room members; self and status to the user
```

`presence` is `online`, `away`, `dnd` or `offline` (an invisible user is offline to others). `changeSeq` on a `room` or
`read` push of `chatUser:` is that change's number in the user's changes feed, and `roomChangeSeq` on a `chatRoom:` event
or update push is the number of the message change it made in the room's feed (below). A number more than one past the
client's cursor is normal, not a sign of falling behind: not every change is pushed (a room change for the other
members, retention) and a change replaces an earlier one of the same thing with a new number. It only means "read the
feed" after the cursor.

**The changes feeds** are what a client that keeps chat offline (the desktop client's store) reads to catch up. There
are two, so a change of a room's messages costs one row however many members it has:

- **The user's**, one cursor across all rooms: `GET <comms root>/Chat/chatChanges?afterSeq=&limit=&heads=&headsSince=`
  (`ChatServices.get#UserChanges`, the current user's only), answering
  `{changes: [{changeSeq, kind, chatRoomId, eventSeq, changeDate, data}], lastSeq, more, reset, heads, headsSince}`.
- **The room's**, of its messages changed after they were sent, one cursor per room:
  `GET <comms root>/Chat/roomChanges?chatRoomId=&afterSeq=&limit=` (`get#RoomChanges`, for a user who may read the room;
  another room is not found), answering `{changes: [{changeSeq, eventSeq, changeDate, data}], lastSeq, more, reset}`, where
  `eventSeq` is the message's and `data` is `{cause: edit | reaction | redaction | pin | update, causeEventSeq, redacted,
  threadRootEventSeq}`: read the message again (`timeline?eventSeq=`), or drop it when `redacted`. The room's
  `lastChangeSeq` is in `room` (`roomView`, `room`) and in the heads.

Both are oldest first, `limit` 200 (at most 1000), `lastSeq` the cursor to keep (the last change answered, or `afterSeq`),
`more` when there are more after it. `reset` is true, with no changes and `lastSeq` the last number, when `afterSeq` is not
given (a first sync), is older than what the purge kept, or is past the last number (another database): the client reads
its rooms (or that room's held messages) again and goes on from `lastSeq`. The page that ends the user's feed has `heads`
(unless `heads=false`), the rooms the user is in as `{chatRoomId, lastEventSeq, lastMessageSeq, lastEventDate,
lastChangeSeq, lastReadEventSeq}`: new messages are in neither feed, so new activity is a head past what the client holds
(read with `timeline?afterSeq=`), and a `lastChangeSeq` past the room's cursor means reading `roomChanges`. Give the answer's
`headsSince` back next time and only the rooms with an event or a message change since then come (it overlaps by two
minutes, so a late commit is not missed; a room joined since is a `membership` change). The user's kinds and their `data`:

| `kind` | `eventSeq` | `data` | For |
|---|---|---|---|
| `membership` | the membership event (none for a direct room) | `{member, roleEnumId, action: joined \| left \| role, byUserId}` | the user's own membership as it is now: `member` false after leaving, being taken out or hiding a direct room; a join and a role change unseen are one state |
| `room` | the event, when one | `{reason}`: `members`, `renamed`, `topic`, `archived`, `unarchived`, `details` | the room's details or members changed: read it again (`room`) |
| `settings` | | `{notificationLevelEnumId, isMuted, isPinned}` | the user's settings in the room |
| `read` | | `{lastReadEventSeq}` | the user's read marker, from another tab or device (`markAllRead` gives one per room) |
| `retention` | the last event deleted | `{deletedCount}` | the room's retention deleted everything up to `eventSeq` (a range tombstone; the room's changes of those messages go with them) |

A change replaces the earlier change of the same thing (a user's kind and room; a room's message) with a new number, so
each feed holds one row per thing that changed. An agent's chat user and system users get no user changes. Changes older
than `chat@changes-keep-days` (30) are purged daily (`clean#ChatChanges`). A thread reply is a new message and is in no
feed; when a reply is deleted its `redaction` change has the reply's `eventSeq` and its `threadRootEventSeq`, and the
root's `threadReplyCount` and last reply change with it: read the root again (or the room's threads). The server side,
and why it is split this way, is in `ChatServices.xml` (`record#UserChange`, `record#RoomChange`) and `ChatEntities.xml`
(`ChatUserChange`, `ChatUserState`, `ChatRoomChange`).

The shell's own `shellCounts` topic carries the
header's Chat badge (`counts.chat`, the app's counts service adding `get#UnreadCounts`).

**The store** (`moqui.chat`; its `state` is a Vue reactive object):

| | |
|---|---|
| `state` | `me` (the user's status: `status` as chosen, `presence`, `statusText`, `emoji`, `clearAtDate`, `autoAwayMinutes`), `presence` (userId to `{presence, statusText, emoji, clearAtDate, inCall}`), `unread` (chatRoomId to `{unread, mentions}`), `typing` (chatRoomId to userId to the time it ends), `reads` (chatRoomId to userId to lastReadEventSeq), `openRooms`, `outbox` (the messages not yet answered, below), `sending` (clientRef to true while asked), `online` (the browser's), `connected` (the socket's: null until it opens) |
| `on(kind, fn)` | a listener of `event`, `update`, `typing`, `read`, `room` or `presence`, and of the store's own `outbox` (it changed), `sent` (`{clientRef, chatRoomId, threadRootEventSeq, json}`: a message of the outbox was answered) and `connection` (`{state: 'open'|'closed', reconnected}`: a screen reads what it missed); returns the function that removes it. While a screen listens to `event` or `room`, a chat push no longer reloads the tray's Chat tab (`trayReloads`); a typing, read or update signal never does |
| `openRoom(id)`, `closeRoom(id)` | a room shown now: its events do not count as unread, and the socket is told of its topic |
| `typing(id, false?)` | tell the room the user is typing, at most every 3 seconds, and once when it stops; `typingIn(id)` the users typing there, `typingNames(state, id, userIds, nameOf)` how they are said ("John · a3f2" for each tab of who types in two), `typingOwnTabs(state, id, now)` the user's own other tabs that type there |
| `presenceOf(userId)`, `statusOf(userId)` | the dot (`""` while not known) and the status; `watchUsers(ids)` asks for them, the asks of the moment in one request, each user once in five minutes |
| `myPresence()`, `quiet()` | the user's own dot (invisible is grey) and do not disturb: while it is on the page's toasts are off (`notificationClient.disableDisplay()`) and a screen plays no chat sound; the notifications are still recorded and counted |
| `setStatus({status, statusText, emoji, clearAt, clearStatus})` | `clearAt` is minutes, `today` or `week` (the end of today or of Sunday, in the browser's zone) |
| `applyEvent(list, event, me, threadRoot)` | merge a pushed event into a timeline list as `get#Timeline` answers it: a message added in its place once (a thread reply counts on its root, with its last reply, unless the list is that thread), an edit, a reaction, a redaction (of a message or a reaction) and a pin applied |
| `applyUpdate(list, payload, me)` | merge an `update` push into a timeline list: its fields replace the message's, but what is the user's own (`mine`, which the push has not: it is the same for everyone) stays as the list has it, in objects and in lists of objects matched by `id` (a poll's options) |
| `send(item)`, `flush(force)`, `retry(clientRef)`, `discard(clientRef)`, `pendingIn(roomId, threadRoot)` | the outbox, below |
| `reduce(state, jsonObj, me, now)` | the socket message on a state (pure; the store's listener) |
| `timeText`, `fullTime`, `dateTime`, `dayLabel`, `shortWhen` (millis) | a chat time as Chat, the chat panel and phone home and the desktop and mobile shell all show it: in the user's zone and language (`moqui.l10n`, read when called), by calendar day, with the year when it is not this one |
| `ROOM_ICONS`, `roomIcon(room)`, `countsOf(room)`, `isArchived(room)`, `roomSnippet(room, meUserId)`, `NARROW_PX`, `SIDE_OVERLAY_PX` | a room list's type icon (a record room's own icon first), unread and mention counts, the user's own archive, the last message's line, and the layout thresholds (640 and 900 px) |
| `live` | a room's live location ([Comms, Live location](../tools/Comms.md#live-location)): `view(json, now)` (the `liveLocation` answer as `chat-location-card`'s view: `state` live, ended, notShared or failed, `owner`, `share`, `latest`, `seenAt`), `apply(view, message, now)` (a `locationShare:<shareId>` push: `position`, `changed`, `ended`, a viewer's `revoked`), `message(jsonObj)`, `point`, `ageSeconds`, `stale` (five minutes), `ageText`, `untilText`, `native()` (the Android app's `moquiDesktop.location`), and `sender` (`makeSender(env)`): the page's one sender, held by each room view from its mount to its unmount (a few seconds' grace), which watches the browser's position while a share it started is on and posts at most one report a share's interval to `reportLiveLocation`, handling its statuses as Maps › Browse does, and tells its listeners (`on`) of each start, report and stop; it stops every share, said, at a lost sign-in (401, 403) and at a sign-out (`beforeLogoutHooks`), reads a share's audience version again on `AUDIENCE_CHANGED` (its start's `reread`), and notes "sending here" on the chip (`noteFrom`) |

**The outbox.** A screen sends a message with `moqui.chat.send({chatRoomId, url, params, text, threadRootEventSeq, hasFiles})`: `url` is
its send transition, `params` its other parameters, `text` what its pending row shows. The item is kept first in `localStorage`
(`moqui.chat.outbox.<userId>/<clientRef>`, under the account's storage scope in a desktop client, so it outlives the page and other tabs
see it through `storage` events) with a `clientRef`, then posted with it. It is sealed as a draft is (`moqui.sealUnsent`; in the clear with
its user over plain http, which has no Web Crypto), which takes a moment, so `state.outbox` is the outbox and the storage follows it; what
the storage did not take is tried again at each flush, and the browser asks before such a page is left. In the desktop client the host's
outbox keeps and sends it instead (below, In the desktop app). The server answers a clientRef it has seen with the first message
(`duplicate`), so a message is posted once however often it is tried.
`send` resolves `{sent: true, json}` when answered now, `{queued: true}` when it waits, `{failed: true, error}` when refused, and rejects when
the outbox cannot keep it (50 items, 64 KB each). A send that did not go is classified by its status (`classify`): no answer, 408, 429 and
5xx try again after `backoff` (2, 5, 15, then 60 seconds); 401, and a 403 with no reason, hold until the next flush that sends all; a 403
with the application's reason (no permission) fails; another 4xx, or an answer
with no message, fails with the server's message (the row's Retry and Delete); the server answers a refusal (a room the user is no
longer in) 400 and a fault 500 ([Services](../logic/Services.md#the-status-of-an-answer-with-errors)). `flush` sends what is due, oldest first and one at a time:
every 2 seconds, and all of it when the store starts, when the browser is back online and when the socket opens. Offline nothing is asked:
the items wait. An item with files fails after 20 hours, before `clean#PendingAttachments` removes its files. A pushed event of the user
with the item's clientRef takes it out (sent from another tab, or its answer lost). The pure parts are `outboxAdd`, `outboxRemove`,
`outboxFor`, `outboxExpired`, `classify` and `backoff`. BOSS's Chat rooms show the pending rows (Sending, Waiting, Not sent), a banner while
offline (no uploads then), and read the timeline after their last event when the socket comes back.

**Auto-away.** The store notes the user's input (keys, pointer, wheel, touch, focus, the tab coming back) and posts a heartbeat every minute
with the seconds since the last input; the server sets away after the user's `CHAT_AUTO_AWAY_MINUTES` preference (10 by default) and
offline 3 minutes after the last heartbeat (`expire#UserStatuses`, each minute, publishes those changes and clears a status at its clear-at
time). Input after an idle beat past the auto-away minutes beats at once, so the others see the user back.

**The webroot transitions** of the store, each as the current user (401 without one): `GET /userStatus` `{myStatus}`, `POST /setUserStatus`
(`status`, `statusText`, `emoji`, `clearAtDate` in epoch millis, `clearAfterMinutes`, `clearStatus`), `POST /userStatusHeartbeat`
(`idleSeconds`), `GET /userStatuses?userIds=a,b` `{statusMap}`, `POST /chatTyping` (`chatRoomId`, `typing`, `tab`) and `GET /chatUnread`
`{total, unread, mentions, roomCounts, levelMap, roomNameMap}` (`levelMap`: each room's notification level, all,
mentions or none; `roomNameMap`: each group room's name; the desktop app's notifications follow them).

**The account menu's status**: `m-user-status-menu` (a row that opens the dialog, with the current status and its message or "Set a status
message"; a clear button beside it while there is a message; then the four statuses, a check and `aria-current` on the current one) and
`m-user-status-dialog` (emoji, text up to 100 characters, clear after: don't clear, 30 minutes, 1 hour, 4 hours, today, this week),
outside the menu so it outlives it. The dialog lists the user's status presets above the fields (`moqui.chat.statusPresets`): the
preference `CHAT_STATUS_PRESETS` (a JSON list of `{emoji, text, clearAfter}`, `clearAfter` minutes, `today`, `week` or `0` for never; a
chat settings screen keeps it, BOSS's ChatSettings does) from `config.preferences`, else five defaults (`moqui.chat.defaultPresets`,
localized); a preset fills the fields and Save sets it.

**Chat preferences the server reads** (`ChatServices.xml`): `CHAT_NOTIFY_DEFAULT` (`all`, `mentions` or `none`) is the notification level a
membership starts at, in `create#Room` and `add#Member` (not in a direct room, whose messages always count); `CHAT_NOTIFY_PREVIEW` `N` leaves
the message text out of the user's `ChatMention` notifications (no `summary`, and the title is who mentioned them where);
`CHAT_READ_RECEIPTS` `N` sends no read marker of the user to the room and blanks it in the member lists others read; `CHAT_LINK_PREVIEWS`
`N` fetches no link previews of the user's messages.

**Info** (Comms-Messaging §4): `chat.messageInfo(event, memberList, {me, receipts, inThread, limit})` is what a message's
Info may say, from the event as `get#Timeline` gives it and the room's members: `sent`, `from` (the network an inbound
bridged message came from), `delivered` (per network, from the event's `delivery` destinations: only a message that
went out on a bridge has it), `readBy` (`null` in a thread, which has no read markers; `{off: true}` when the viewer's
read receipts are off; else `{people, more, count}`: the members other than the viewer, the sender and agents whose
`lastReadEventSeq` is at or after the message, which the server blanks for a member with receipts off, and who had joined
by then: a join sets the marker to the latest event). Two bridges of one network are named with their own names too. Delivery to a
member's device is never in it. `chat.messageInfoLines(info, when)` words it as `[{key, label, text}]`; a missing read
is never said to be "not read". Chat reads the message again for it (`timeline?eventSeq=`), and the terminal twin
(`ChatTui.xml`, `infoSeq`) says the same in text.

## Emoji picker

`WebrootEmoji.js` is `moqui.emoji` and `<m-emoji-picker :user-id @pick>`, loaded before `WebrootVue.qvt.js` (qapps.xml, the
desktop shell's `index.html`; its template is precompiled in `WebrootVue.qvt.render.js`). Its data is
`libs/emoji/emoji.json`, vendored by `build/libs/refresh.mjs` from `unicode-emoji-json` (MIT, its notice in `libs/NOTICES.md`;
the data's Unicode License v3 in `libs/licenses/Unicode-3.0.txt`): `{version, groups: [{slug, name, emoji: [[emoji, name]]}]}`, Emoji 15.1 and earlier, fetched once when
a picker first opens (`moqui.emoji.load()`; the desktop shell stages `libs/emoji`). The picker has a search line (every
word typed starts a word of the name; `:` and `_` count as spaces; Enter picks the first), the groups as tabs and, first
once there is one, Recent: the user's last 24 picks, kept in `localStorage` under `moqui.scopedKey('moqui.emoji.recent.' +
userId)` (`recent`, `remember`; storage that is missing or throws keeps nothing and the pick still goes on). A pick is
remembered and emitted as `pick`. From the keyboard the tabs are one Tab stop (the arrows, Home and End choose a
group; the grid is their tabpanel) and so is the grid (a roving tabindex: the arrows by cell and by row, Home, End).
`:autofocus="false"` leaves the search unfocused, as Chat does on a phone. Chat uses it for a reaction (the hover toolbar's "+", the sheet's and the right-click
menu's "+") and in the composer. The terminal has no picker. Tests: `test/client/WebrootEmoji.spec.js` (webroot, offline).

## Notification listeners

The shell root's `notificationClient` (`moqui.NotificationClient` of `MoquiLib.js`; null when no notification endpoint is
configured) is the page's one notification WebSocket. A screen listens to a topic and stops when it unmounts:

```js
mounted() {
    const client = this.$root.notificationClient;
    this.stopListening = client ? client.registerListener("emailSyncProgress", (message) => this.onProgress(message)) : null;
},
unmounted() { if (this.stopListening) this.stopListening(); },
```

| Method | |
|---|---|
| `registerListener(topic, callback)` | `callback(message, client)` for each message of the topic (`ALL`: every message); no callback is the alert display. The first listener of a topic subscribes the socket to it (and opens the socket). Returns a function that unregisters this listener |
| `unregisterListener(topic, callback)` | Removes that listener (the same function; none is the alert display): true when it was there. With the topic's last listener gone the socket sends `unsubscribe:<topic>`, and a reconnect no longer asks for it |
| `disableDisplay()`, `enableDisplay()` | Alerts off and on (do not disturb); the listeners still get every message |
| `onState(fn)` | `fn(state, client)` as the socket opens (`"open"`) and closes (`"closed"`); returns a function that removes it. The chat store sends what waited and reads what it missed on `"open"`. `isOpen()` says whether it is open now |
| `wake()` | Opens a socket that is closed or gave up, at once and with its six tries again |
| `renew()` | Another socket in place of the one there is, for a user who signed in again on the page: the listeners of `onState` hear `"closed"`, then `"open"` |
| `send(message)` | The object as a JSON text frame: true when it went now, false when it waits for the next open (the last 200 wait, and go after that open's subscribe). Without a socket it opens one. `m-coedit` sends its frames this way |

A closed socket tries again after 30 seconds, six times; the browser coming back online (the window's `online` event) reopens it at once,
with its six tries again.

A listener may unregister itself, or another, while it is called: the other listeners of that message still get it.

### People in one place

The [rooms](../tools/Comms.md#rooms) of the notification socket have no component of the shell's: the page's own module draws the
place and speaks on `moqui.webrootVue.notificationClient`, as `moqui.together` does.

```js
const client = moqui.webrootVue.notificationClient;   // null: no socket, so nobody else is seen
let no = 0, inPlace = false;
const join = () => client.send({ room: "join", place: "acme/hall", at: me.at, turn: me.turn, no: ++no, tab });   // tab: random, of this tab
const stops = [
    client.registerListener("ALL", (message) => {
        if (message.place !== "acme/hall") return;
        if (message.room === "joined" && message.no === no) { inPlace = true; takeAll(message); }
        else if (message.room === "people") takePeople(message);
        else if (message.room === "snap") moveThem(message);      // all of them, each time
        else if (message.room === "say") showWord(message);
        else if (message.room === "left") { inPlace = false; takeNobody(message.why); }
    }),
    client.onState((state) => { inPlace = false; if (state === "open") join(); })
];
if (client.isOpen()) join();
// what the service answers of the user is another: join() again without a leave, and they are there meanwhile
// ten times a second at most while the user moves, and every 20 seconds
const tell = () => { if (inPlace && client.isOpen()) client.send({ room: "at", at: me.at, turn: me.turn, gait: me.gait }); };
// as the page goes
const leave = () => { stops.forEach((stop) => stop()); if (client.isOpen()) client.send({ room: "leave" }); };
```

- **Ask `isOpen()` before each position.** `send` keeps what it cannot send, up to 200 messages, and a walk of 20 seconds would
  go out at the next open, before the join.
- `room` is the first member of what is sent: the server knows the frame by it.
- `tab` gives each tab of the user a figure of its own; without it all their pages are one. Keep it in `sessionStorage` only from `pagehide` to the
  next load, with the time and for ten seconds at most, as a tab that is made as a copy of this one takes the storage with it.
- A socket that opened again is in no place until the page joins again. After `left` with `refused`, `elsewhere` or `off` do
  not join again by yourself, and after `full` wait. A `left` that names another place than the page's is of a join that was not
  taken: the page is still in its place.
- `name` and `text` are other people's words: show them as text.

### Talking in a place

`moqui.voice` (`WebrootVoice.js`) lets the people in one place hear each other. The server says who hears whom; the page says how loud each
one is, by where it draws them. It is off until the person turns it on, and listening and the microphone are two choices. It shows nothing
and keeps nothing: the panel is the page's.

```js
// as the place is drawn, once `joined` has `voice: true`; never within a press, which would lose the browser's leave to play
await moqui.loadScript("/js/WebrootVoice.js", null, () => !!moqui.voice);
const voice = moqui.voice.open({ client });     // null: this browser cannot
const end = voice.on((state, was) => draw(state, was));
listenSwitch.onclick = async () => { const { ok, why } = await voice.listen(!voice.state.listen); };
micSwitch.onclick = async () => { const { ok, why } = await voice.speak(!(voice.state.mic || voice.state.isReturning)); };
// ten times a second while somebody's card says `speaks`: all who are to be heard, by the ids of their cards
voice.volumes({ 7: 1, 12: 0.25 });
```

| Member | What it does |
|---|---|
| `moqui.voice.open({client, now})` | The page's one; opening another closes the one before (`moqui.voice.current`). `now()` is the time in milliseconds, `performance.now` without it |
| `listen(on)` | Resolves `{ok, why}`: `ok` once voices can come. With `ok: false` the choice holds, and they come as soon as they can, unless `state.listen` is false again. Call it within a press |
| `speak(on)` | Resolves `{ok, why}`: `ok` once the server has the microphone on. Within a press: the browser is asked for the device first, and the server is told nothing if it is refused. It is the device chosen under Calls, and no other if that is missing |
| `volumes({[id]: 0..1})` | The whole of who is heard and how loud; who is not in it is silent. It is of this page alone, and the server is not told |
| `hush(micWhy)` | The person goes through a door or into another part of the place (`door`, without `micWhy`), or is not shown to the others any more (`notShown`), which the server does not know yet: the microphone goes off, and nobody is heard until the next `volumes()`, at the earliest once the server put the page into another place's sound, or a second later where it did not |
| `rest(on)` | All of it off for a while; listening comes back, the microphone does not |
| `on(listener)` | `listener(state, was)` after each change; `was` is a copy of the state before. Answers the function that ends it |
| `close()` | As the place goes from the page |

`state` is Vue reactive: `{state, why, listen, mic, micWhy, isReturning, isSilent, slots}`.

- `state` is `off`, `wait` (it comes by itself once `why` is over), `joining` or `on`. `listen` is the person's choice, which holds in
  `wait` too; `mic` is whether the microphone is on now. `slots` are the ids of those whose voices come now, at most eight, 0 for nobody.
- `isReturning`: the microphone's line was lost, and it goes on again without a press if that is back within ten seconds. `mic` is
  false and `micWhy` is `lost` meanwhile. Say so, and leave the person a way to turn it off: `speak(false)` ends it. With `lost` and
  no `isReturning` it stays off.
- `isSilent`: the browser does not let the page play yet. It is silent, and the next press anywhere on the page plays all.

| `why` | |
|---|---|
| `asked`, `none` | With `off`: the person's choice; this server has no voices |
| `notShown`, `noSound`, `crossing` | The person is not shown to the others; there is no sound where they stand; they came less than a second ago |
| `call`, `rest` | A call rings, is entered or has its lobby open, here or on another device; `rest(true)` |
| `later` | No line now: the space or the server is full, the connection was lost, or the socket is closed. It is tried again |
| `refused`, `noDevice`, `moved`, `hidden`, `lost` | Of `speak` alone: the browser gives no microphone; there is none, or it went away; the person is in another place meanwhile; the page is hidden; the line was lost for more than ten seconds |

**The microphone goes off by itself, and stays off** (`micWhy`): `door`, `elsewhere` (turned on in another tab), `lost` (the socket or the
line), `call`, `notShown` and `noSound` (as `why`: the person did not move), `rest`, `hidden` (the page), `device` (it ended, or what the voices come out of is another: a headset that is unplugged
leaves them to the loudspeaker). The device is let go, so its lamp goes out. Only a line that was lost and is back within ten seconds in
the same place's sound has the microphone on again (`isReturning`); until then the device stays open and nothing of it is sent. A
press just after a door counts for the place behind it: `noSound` there is taken for "not let in yet" for three seconds.

- **One connection** goes through all doors: nine audio lines in one offer, the first for what the page says and eight for what it hears.
  Another speaker or the microphone changes no SDP. The page sends no candidates, as the media server learns its address from its checks.
- **A slot is silent** until the server said whose voice is on it and `volumes` how loud they are. On an iPhone, which keeps an element's
  volume at 1, a gain in an `AudioContext` of its own does it, and while that does not run nothing is heard.
- **A lost path** gets new ICE credentials after 1.5 seconds, 8 seconds later another line, and then one after 5, 15 and at most each 60
  seconds. A lost socket ends the line at once; as the place is joined again the page wants to listen, not to speak.
- Of `moqui.call` only the state, `constraints` and `withDtx` are read. A page without it has voices too.
- Three things to say in the panel, as the code cannot see to them: everybody in the place's sound can be sent every voice, however far away they
  stand, as a volume is no privacy; who listens can record; and headphones keep the loudspeaker out of the microphone.

## Changes made elsewhere

`moqui.watch` (`WebrootWatch.js`) tells the user when a record the page shows was changed elsewhere, and puts the change in
without losing what they typed. What the user sees and how the server knows is in [Entity-Watch](../logic/Entity-Watch.md).
Screens drawn by the macros need nothing: each level of the screen, `m-dynamic-container`, `m-dynamic-dialog` and list of a
server-static screen is a part of the page the server knows the records of, and the conditions of its lists.

A `.qvue` that loads its own data asks to be told, in `created()`:

```js
created() {
    // what the screen loads by GET (moqui.request) from below its own path is watched
    if (moqui.watch) moqui.watch.follow(this, this.mScreen.path, ({ paths }) => {
        if (paths.some((path) => path.endsWith("/orders"))) this.loadOrders();
    }, ["orders", "orderChoices"]);
},
```

The callback runs when the user applies the changes, with the paths whose answers are others now. It loads them again and
keeps what the user is writing: the text of an open editor, a form that is filled in, what is ticked. A screen that asks
nothing is left alone, as one with live updates of its own (Chat) should be.

- The names are those of the GETs to watch, the only ones when they are given. A page told of a change asks each of them
  again by itself, to see whether the answer is another, so one that writes (Files' `detail` notes what was opened) or takes
  long must not be among them.
- The server holds the conditions of the finds that a GET makes ([Lists](../logic/Entity-Watch.md#lists)), so the screen is told of a row that
  comes into its list too, with nothing said for it. A row that the user made or changed in the same tab is not offered to them and not
  drawn by itself: show it when its save is answered. When a right of the user's ended the callback runs unasked, with the paths that are
  others now.
- Leave out of an answer what is another at each change and is not shown, as the head commit of a git drive: the page would
  offer a refresh that shows nothing new.
- A list that takes the place of another ends the watch of that one with `moqui.watch.unshown(this, ["orders"])`. A GET of
  something else than the page shows, as the folders of a Move dialog, is made with `moqui.request(url, { watch: false })`.
- A GET is known by its path without its query: of two panels that load the same path, the last load alone is watched. A
  screen that follows a path twice, in the page and in a dialog over it, is called in both places. When one of the two
  goes and they had asked for different things, the other's callback runs without a change, so that what it shows is watched
  again.
- The callback runs beside what the user is doing, so a load that fails leaves the screen as it is: say so with
  `moqui.handleAjaxError`, and take nothing away. The changes are then offered again, when there was no answer (no network, 429, 5xx).

A list that a screen reads without its user's rights is not held, so nobody is told of a row that comes into it. The server names the parts of the
page with such a list, each with the seconds after which it is looked at again (`look` in its `hold` message). Then `moqui.watch.glance` reads
the part by the clock:

- **When.** Three quarters of that time to all of it after the part was read last, whatever for, one part after the other, and only while the page is
  seen and was used in the last five minutes. One that is used again looks then. It waits while a save or a load is on its way. An answer
  that a save came between is not used. Data without any array has no list and is not looked at: the server names it too where its
  actions read a list for themselves.
- **What is told.** Only what lists have, with the chip. A list is what a table or `m-list-views` shows, the entries of a `section-iterate` where some
  came or went and nothing else is another, and the arrays of objects in an answer that is data. Any other value, and a stamp that a form
  sends, is left for the news of it. When nothing is another the page is not touched, and nothing is ever drawn unasked.
- **A list that is another each time.** A difference is looked at again after a second and told only when both answers have the same. After three
  times without that the part is not looked at by the clock until it is loaded again, so give a list an order, and mark
  what is another each time `data-volatile`.
- Such looks do not count for the waits between checks, so news are looked at as soon after ten of them as after none.

A form several people fill in together is `moqui.together` (`WebrootTogether.js`): `m-form` hands it its fields when it has
`co-edit`, the form's key, entity and record as the server's macros write them. A control that sets its own value when
another field changes asks `moqui.together.others(fields, name)` first: true when another person set that field, whose value
of this one comes too. One that clears a value its choices do not have asks the same of its own field, as `m-drop-down` does.

Who else has the record of the page's `<context>` open is shown by `moqui.watch` too, asked of `/watchPeople` as the user.
A component with a document of its own says that its user writes in it with `moqui.watch.wrote(key)`, which holds for two
minutes (`wrote(key, false)` ends it), and `moqui.watch.leftDocument(key)` when they close it; `m-coedit` does both. A page
finds who writes at a record in `moqui.watch.state.people` (`{entity, id, people: [{name, editing, ...}]}`).
Its chat opens in the tray: `moqui.chat.showRoom(chatRoomId)` shows a room there from any code of the page, for a user who has
the chat tab (`moqui.chat.canShowRoom()`).

- The class `m-volatile` (`style="m-volatile"` in screen XML), or the attribute `data-volatile`, on an element leaves it out
  when two answers are compared: a text that is another each time and says nothing changed, such as a count of what the
  server does now. "As of 7:04" and "5 min ago", the range of a report that ends now, and the values of fields no control
  shows need no mark.
- A page with an `m-page-refresh` reads itself again, so it is not told.
- `moqui.tabHeaders()` gives the header that names the tab (and those of the [page parameters](#page-parameters) and the [suite](#suites)), for a `fetch` that does not go through `moqui.request`. Without
  it a save made there is told to its own tab as one made elsewhere. Send it to the page's own server alone.
- `m-watch-layer` in the shell's root draws the chips, the question about fields both changed and, where nothing floats (a
  phone), the notice as a bar; `m-watch-notice` is the notice in its floating window.

## Declared actions and panels

A component adds actions and panels to a screen it does not own with `<ext-action>` and `<ext-panel>` in a `screen-extend`
of that screen (`mr-xml-screen.xsd`; `crates/moqui-core/src/screen/ext.rs`; plans/archive/Comms-Framework.md §3.3). Each names a
`slot` of the screen; the screen's `.qvue` decides where a slot's items show:

```html
<q-menu><q-list>
    <q-item clickable @click="reply(message)">Reply</q-item>
    <m-ext-actions slot="message-actions" :item="message" @done="reload"></m-ext-actions>
</q-list></q-menu>
<m-ext-panel slot="room-panel" :item="room"></m-ext-panel>
```

**`GET /extItems/<screen path>`** answers the screen's `{actions, panels}` for the user, and the menu data of the page's screen
carries the same lists as `extActions` and `extPanels`:

```
{ name, slot, sequence, label, icon, kind: "screen" | "transition", target: "dialog" | "page", url, confirm,
  condition: { field, op: "truthy" | "falsy" | "equals" | "not-equals", value } | null,
  parameters: [ { name, from } ] }
```

- A target the user may not view is left out, and a `transition` the screen does not have is logged and left out. An item
  with a `hook` (a provider hook it needs, such as `create-from`) is left out for a user no app answers that hook for, and
  one with a `permission` (a user permission) for a user without it, so an action most users of the screen would be refused
  is not offered to them. The target checks access again when it is called; a `condition` or `permission` only hides an
  item, it is never the authorization rule.
- `app-root="Comms,BasicComms"` names the app roots an item is for, by their names under the apps root, where several apps
  mount the same screen: under another app's mount it is left out. Without it the item shows under every mount, so an
  action that belongs to one app (its own records, a page only its users open) names its roots. It too only hides.
- Where the item's fields do not tell whether an action leads somewhere, the script of the app that adds it says so:
  `moqui.ext.offer(name, test)`, with `test(item)` true or false. It is read in a computed value, so a reactive object that is filled
  later shows the item then. An action no script speaks for goes by its `condition` alone.
- The slot `call-actions` of the Call screen is drawn wherever the call shows: in its lobby, its page, and the menu of the side
  panel, the phone's view and the window. Its item is `{callSessionId, chatRoomId, kind, status}`.
- Only the mapped fields of the item (`parameters`, `from` a field of the item) reach the target, never the whole item; a
  parameter may instead have a fixed `value` (the kind of record to make).
- A `screen` action opens in the shell's dialog (`target="page"`: as the page), with the parameters in its query; a
  `transition` action is posted with them, and `m-ext-actions` emits `done` after it. `as="buttons"` draws buttons in place of
  menu items.
- Each panel loads its screen in an `m-dynamic-container` of its own; one that fails shows the not-found state, and the others
  still render.
- The terminal client lists the page screen's `screen` actions in its drawer under Actions, their parameters taken from the
  page's own.

## Parts and words of a mounted screen

An app may show a screen of basic-comms, or of another app, under a root of its own, with less of it and in its own words. Its
root sets one map in its `always-actions`, so that the transitions of its screens have it too:

```js
mountPolicy = {hide: ["publicRooms", "mailInside"], words: {chatStart: "Message somebody, or make a room for some of you."}}
```

- `hide` names the parts it leaves out, `words` its own words, English as every text of a screen is and shown in the user's
  language. A status's word is under its `statusId`.
- A screen reads the map only through `component://framework/service/org/moqui/ui/ScreenMount.js`, never from the context:
  `state()` answers `{mounted, hide, words}`, with `hide` as `{part: true}`, so a condition is `!mount.hide.publicRooms`; `word(key, own)` is
  the mount's word or the screen's own; `named(rows, keyName, textName)` puts the words into the rows of a list.
- A `.qvue` file is the same for every mount, so the transition that gives it its data sends what it needs of the map
  (Chat's `chatData` answers `mount`). A part the map may leave out shows once that answer is there, so that it does not come and go.
- The names belong to the screen that asks for them: grep `mount.hide` and `ScreenMount.js`. basic-comms has `publicRooms` (Browse rooms,
  the choice Public of a new room and of a room's settings), `mailInside` (the automatic reply for people inside the organization),
  `mailRequests` (a request made from a message), `mailboxes` (an app's mailboxes that several people read), `mailShared` (a mail account of
  several people, though one that is shared already shows it), `mailFiling` (mail put on the records of an app's contacts),
  `callQueues` (Calls, Queues: out of the menu, and not offered by its address), `phoneForms` (the forms and keys of phone calls, and Voicemail, for who has no phone number), `callBoardId` (the board of a call link
  by its id), `outsideLinks` (the making of a link into a call or a room), and the words `chatStart`, `chatPanelStart`, `callsOff`,
  `phoneOff`, `phoneNoNumber`, `callLinksOff`, `callLinkConfirm` (a link asks for a recent sign-in, which the terminal then has a form
  for), `boardsChanged` (the boards of others that the user changed lately are listed at once) and `inviteOutside` (beside a room's
  people for who moderates it; the root has the transition `inviteOutside`, given `thing=room:<chatRoomId>`).
- The map is data, never authority. It hides and renames, and the service of a hidden part answers whoever may call it: what a
  person must not do or read is the service's to refuse. The root of an app whose screens are all its own sets the map to null, so that a
  request parameter of the name is no policy, as does a screen that an app puts under another's root; a value that is not a map leaves
  nothing out.
- A status said in a message, a history or a card is in the words too: the service answers its `statusId`, and the transition asks `word`.

`app-root` ([above](#declared-actions-and-panels)) is for what an app adds to another's screen, `mountPolicy` for what is in the screen.

## Openers of a file

A screen that opens or imports a file the user has on the server is declared in its app root's `<shell-providers>`, and is
then in the menu of every file with one of its extensions, wherever that file is shown:

```xml
<file-opener name="page" label="Make a page" icon="sym_o_article" screen="Commons/PageImport" extensions="docx,odt" dialog="true"/>
```

`name` is its key in a `screen-extend` and what it is offered once by when two apps have it. `dialog` opens it in the shell's
dialog, else it is the page. `condition-service` asks beyond the grant of its screen
([Shell data and providers](#shell-data-and-providers)). The menus are in the Files rows and preview, a mail message's files
and a page's files.

- **The screen** takes the parameter `fileSource`, the file's typed keys as JSON (`{"kind": "drive", "driveId", "path"}`,
  `{"kind": "mail", "store", "attachmentId"}`, `{"kind": "wiki", "wikiPageId", "attachment"}`), and resolves it as the user
  with `fileFor` ([JS-Framework-Services](../dev/JS-Framework-Services.md#documentservices)). A link reaches it as well as the
  menu, so the menu grants nothing: opening the screen writes nothing, and it checks its user again. It works as a dialog and
  as a page, and in the terminal.
- **`<m-file-openers :source="source" :name="file.name">`** is a button with the menu, and with `as="items"` the menu's items
  for a `q-list`. It draws nothing when no opener takes the file. Attributes such as `label` or `round` go to the button. It
  emits `open` before the screen opens, so a host in a dialog closes that one first (no dialog opens over another).
- **`moqui.files`**: `openers(source, fileName)` lists those that take the file, one for a name, the current app's first, in
  `sequence` order; `opener(name)` is one by its name whatever it takes, or null, to open with no file (for a file, find it in
  `openers`); `open(opener, source, params)` opens it, with no `fileSource` when the source is null (a screen that asks for the
  file itself).
- **A server screen** (the terminal's) lists them as links with `openersFor(fileSource, fileName)` of
  `component://framework/service/org/moqui/resource/FileOpeners.js`: `[{name, label, icon, url}]`.

## Install and Web Push

`/qapps` is an installable web app (a PWA): `Header.html.fancy` links `/manifest.webmanifest` (start `/qapps`, scope `/`,
the icons under `/images/pwa-icon-*`), and `js/WebrootPush.js` registers the service worker `/sw.js` (served uncached,
with `Service-Worker-Allowed: /`, by `screen/static_files.rs`).

**What the worker caches.** Only versioned shell assets: a URL with a `v` parameter, or under `/libs/`. Never a screen
render, a transition, `/rest`, the sockets, or any answer marked `private` or `no-store`, so a shared device keeps no
page of the last user's. Offline, the shell does not open.

**Notifications on this device.** The account menu's toggle (`m-push-item`) is the only place the page asks for the
browser's notification permission, so the browser's prompt follows a click. Turned on, it:

1. asks for permission;
2. subscribes with the server's VAPID public key (`/WebPush/status`, `get#WebPushStatus`);
3. stores the subscription for the signed-in user (`/WebPush/store`, `store#WebPushSubscription`).

From then on each **persisted** notification the user wants pushed (`pushNotifications` on `NotificationTopicUser`, else
`NotificationTopic`, else yes but for the `NinUpdates` inbox) also goes to that browser, through
`send#WebPush` on a service worker (`service/web_push.rs`: RFC 8291 encryption, RFC 8292 VAPID). The payload is the
title, link and topic, and the message id as the tag, never the message body. A click on the notification focuses an
open `/qapps` window at the link, or opens one. Socket messages (a chat event, a signal) are never pushed this way; a
chat message has its own push (Chat push, below), whose notification the service worker builds and closes.

The desktop notification a page shows for a socket message has the same tag as the push, so the browser shows one.
In the desktop app, which defines `window.moquiDesktop` (below, In the desktop app),
the client shows it as a native notification instead and does not start Web Push.

**Account switch and logout.** A browser's subscription is one user's:

- On each page load the client checks it against the server (`moqui.push.start`). A subscription the server does not
  hold for the signed-in user, and that this user did not turn on in this browser, is ended in the browser.
- Storing an endpoint another user had moves it to the new user.
- The logout link asks the server to sign out, for JSON, after asking the user when the browser keeps drafts, unsent chat
  messages or changes that wait (`moqui.unsentCount`). With no answer, or an error, it says so and nothing ends. A second click waits for the
  first one's answer.
- The server's logout deletes the subscriptions the visit stored.
- Once the server answered, the page ends the browser's push subscription and closes the push notifications it has shown (`moqui.push.endHere`), runs
  `moqui.beforeLogoutHooks`, closes the chat's crypto store and removes the drafts, unsent messages and changes that wait
  (`moqui.forgetUnsent`), each bounded at 2 seconds, and goes to the answer's address. The chat keys stay.
- `moqui.beforeLogoutHooks` is a `Set` of functions, each called once and its promise waited on, a failing one passed over:
  what a screen forgets of the user in this browser, such as Maps › Browse's list of the live location shares the tab
  sends. The session has ended by then, so a hook asks the server nothing. Among them the shell's own clears every shell
  indicator (below).
- After a session that ended without a sign-out the drafts, unsent messages and changes wait for the same user; a sign-in as another
  user removes them (`moqui.claimUnsent`). After either, a page of the user before that is still open keeps nothing
  (`moqui.keepsUnsent`; `moqui.drafts.put` answers false), and a draft opens only for the user who wrote it.

**Shell indicators** (`moqui.shellIndicators`, `WebrootVue.qvt.js`): status chips in the app bar, after its title and
before Search, on every screen and at every density. The shell keeps them, so they stay across in-app navigation while
screens come and go. A chip shows its icon and its text (its label and any note). Below 900 px it shows just the icon
and keeps the text in its `aria-label` and tooltip.

| Member | |
|---|---|
| `set(key, {label, icon, tone, title, action, place, sequence})` | Adds or replaces one. `key`: letters, digits, `_` and `-` (the chip's id is `m-indicator-<key>`). `label` (60 characters) and `title` (the tooltip's, 200) are plain text: controls and bidi overrides are dropped and markup stays text. `icon` a Material Symbols name, `tone` `primary` (the default), `positive`, `warning`, `negative` or `info`. `action`: a path of this site the shell goes to (`setUrl`), as text or `{url}`, or a function, or `{onClick}`. `place: "screen"`: no chip but a button of the icon alone, right after the screen's path (at every width), for something to do with the page as it is shown, such as leaving the 3D world behind it; its tooltip is the `title`, or the text, and the page's telemetry leaves it out. False when the key or label is missing |
| `remove(key)` | Takes it off |
| `note(key, text)` | A screen's few words after an indicator's label (40 characters), " · sending here", kept across a `set` of the same key until `note(key, null)` or `clear()` |
| `noteFrom(key, source, text)` | The note of an indicator several screens speak to (live location's chip: Maps › Browse as `maps`, Chat as `chat`): each source's words, `null` to take its own off; the note is their distinct words, the first given first, so one screen never clears another's |
| `get(key)`, `list()` | One indicator; all of them in `sequence` then key order, each with `text` |
| `clear()` | Takes every one off, and the notes: the shell's `beforeLogoutHooks` entry does it at a sign-out |

The server's indicators come from the `shell-indicator` providers of the apps the user may open and of the components'
confs (for every signed-in user) (`mr-xml-screen.xsd`, called with no parameters
through `ShellServices.get#ShellIndicators`, its `call#Providers` running each as its app by the user's own authorization
records): `GET /shellIndicators` (`webroot.xml`, 401 without a user)
answers `{indicators: [{key, label, icon, tone, title, url, refreshInSeconds, sourceId}], refreshOn: [{topicPrefix, events}]}`.
The shell asks for them with the shell data (at the page's start and after a re-login), sets each with its `url` as the
action, takes off one it set that is no longer answered, asks again after the soonest `refreshInSeconds` (relative, so neither clock need agree), when the notification socket opens again, and on a push of the
notification socket whose topic starts with a `refreshOn` `topicPrefix` and whose message's `event` is one of its `events`
(within half a second of the last such push). The framework's conf answers one for every signed-in user (`MoquiDefaultConf.xml` `screen-facade` `shell-providers`, a hook a conf may answer, run with authorization disabled, so its service reads only the caller's own rows): "Sharing location" while the user shares theirs
([Maps, Live location](../tools/Maps.md#live-location)).

A push service answering 404 or 410 disables the subscription; so do 5 failures in a row. The next page load of a user
who turned notifications on subscribes again. A user keeps at most `push/web@max-subscriptions` (10), browsers and
UnifiedPush apps together; a new one past it deletes the longest unregistered, which subscribes again when it is next used.

**Push is a hint.** The notification list and counts are the server's: a page that comes back, or gets a push while
open, reads them again. Push carries no phone ring and no background media: a call invitation reaches a closed app only
as a notification.

| Browser | Push |
|---|---|
| Chrome, Edge (desktop, Android) | Yes, through FCM, with the browser running |
| Firefox (desktop, Android) | Yes, through Mozilla's push service |
| Safari 16+ (macOS 13+) | Yes, through Apple's push service |
| Safari on iOS and iPadOS 16.4+ | Only for the web app added to the Home Screen; a Safari tab has none, and the toggle says so |
| Any browser without the Push API, or a server built without `web-push` | Desktop notifications only while a page is open |

The server keeps its key in `push/web@vapid-key` (a generated conf secret, shared by the cluster through its `runtime/.env`) and
names itself to the push services with `push/web@subject` (a `mailto:` or `https:` URL; set it in production).

**Native apps (FCM, UnifiedPush).** The mobile app is not a browser and gets no Web Push. Signed in with its device key,
it registers its Firebase Cloud Messaging token (`POST /qapps/registerClientPush` with `provider=fcm`, `token`, `appId`,
`platform`; `register#PushDevice`), stored in the same `WebPushSubscription` entity with `pushProviderEnumId` `PushFcm`
and the device key (`loginKey`), and with its push public key and auth secret (`p256dhKey`, `authSecret`: Web Push keys,
RFC 8291), which every push to it is then encrypted with. On a phone without Google Play it registers a UnifiedPush
distributor's endpoint instead (`provider=unifiedpush`, `token` the https endpoint, the keys required; `PushUnified`),
which the server posts to as it does a Web Push (with its VAPID token when it has the key). A request not signed in by
a device key is refused, so the registration ends with its device: the key's revoke (`revoke#UserDeviceKey`, or logout
with `revokeLoginKey`) deletes it, its renewal moves it to the new key, and one whose key ended otherwise is deleted at
the next push. `POST /qapps/unregisterClientPush` forgets it, and `POST /qapps/ackClientPush` with a chat push's
`ackId` (or a notification's `pushId`) says the app showed it (`ack#Push`). `POST /qapps/testClientPush` (with
`endpoint` from a browser) queues a test push to the calling device through the same path and answers its `ackIdList`
and `queuedDate`, so the app's notification check shows how long it took to arrive (`send#TestPush`; once a device in 10
seconds, else `reasonCode` `tooSoon`). `/qapps/clientConfig` says what the server offers in `server.features.nativePush`
(`providers` `fcm` and `unifiedpush`, `fcmConfigured`, `registered`, `encrypted`, `ack`).

`send#WebPush` sends to these through FCM's HTTP v1 API (`service/fcm.rs`) as a data message, which the app's own code
shows: `{kind, topic, tag}`, `kind` `notification` or `ring`. A `notification` carries no readable text through
Google: to a device that gave its keys its title, link, topic and tag are in `enc` (the RFC 8291 body, base64url), and
one that gave none gets no title or link. A UnifiedPush device gets every field of the data message, encrypted to it.
A call's ring adds `callSessionId`,
`chatRoomId`, `caller` (FCM reserves `from`), `video`, `expiresAt` and `ringSeconds` (the time left when it is sent),
with `android.priority` `HIGH` and the ring time as its `ttl`, so the app can show the incoming call with the screen
locked. Every message carries `pushId`, the registration's `subscriptionId` (which `registerClientPush` answered), so
the app knows which of its accounts it is for. When the ring is over a `ringEnded` message
(`callSessionId`, `reason`: answered or declined to that user's other devices, timedOut or ended to everyone; high
priority, a minute to live, the ring's tag) lets its ring screen stop; browsers get none. A message carries what Web
Push carries, never a message's body, and its data is cut to 3 KB. FCM answering 404, `UNREGISTERED`,
`SENDER_ID_MISMATCH` or a 400 about `message.token` disables the registration; another 400 is logged as an error and
leaves it. 429 and 5xx are tried twice more with a growing wait, never past a ring's end; after that, as with no access
token, the rest of that send is not tried and no device is counted against, so an outage disables nothing.

The server signs in to FCM as a Firebase project's service account: `push/fcm@service-account` is its JSON key file's path
or the JSON itself (a conf secret, set in the environment or `runtime/.env`, not generated), and
`push/fcm@project-id` the project (by default the key's `project_id`). An RS256 JWT is exchanged at the key's `token_uri` for
an access token, kept until five minutes before it expires. Unset, nothing goes to FCM and the log says so once.
`push/fcm@base-url` replaces `https://fcm.googleapis.com`, for a test stand-in.

A call's ring and its end are sent once the call's transaction commits, and on do not disturb (the apps and the desk
and soft phones alike) only to a user whose allowed list (Chat settings, `CHAT_DND_ALLOWED`) has the caller, or whom
the same caller (a user, or for an outside call the same number) called in the 3 minutes before
(`ChatPushServices.filter#RingUsers`; when that check fails, everyone rings, logged).

**Chat push.** A chat message reaches the devices of the members who should hear of it through the chat push worker
(`service/chat_push.rs`, `org.moqui.chat.ChatPushServices`; [Comms-Messaging](../../plans/archive/Comms-Messaging.md) §7), not
`send#WebPush`: `append#Event` writes a `ChatPushJob` in the message's transaction, and after the commit the worker
applies the room's level (All; Mentions, also for a muted room: the user's mentions, replies and thread replies;
Nothing), leaves out a user who has read it, holds the pushes of a user on do not disturb until it ends (one summary
per room then), and writes one `PushOutbox` row per device, a pending one of the same device and room taking the next
message in with a count (an edit is not another message). A missed call pushes as a message to those who missed it,
and a voicemail to the room's members (`call: missed` or `voicemail`, no snippet). Each push is encrypted to its
device for every provider; the payload is `{v, kind: message, pushId, ackId, chatRoomId, eventSeq, roomName, direct,
senderName, snippet, count, mention, encrypted, call, sentDate, title, link, tag, topic: ChatMessage}` (`pushId` the
registration, as on a ring; `ackId` the push, for `ack#Push`; `tag` `chat-<chatRoomId>`), the snippet only in a plain
room for a user whose `CHAT_NOTIFY_PREVIEW` is not N. FCM gets `{kind: chat, pushId, enc}` (a device with no keys
`{kind, pushId}`), high priority, a TTL of 4 weeks and a collapse key; Web Push and UnifiedPush the same TTL,
`Urgency: high` and a `Topic`. The key is an HMAC, keyed by the server's VAPID key, of the registration, the room and
the push's kind, so a push service can neither find a room id nor tell that two users' pushes are of one room, and a
clear never replaces a message waiting there. A push is sent as its lease locked it (another node may have merged a
message in), never to a device that now belongs to another user (moving one drops what waits for it). A read marker
moved forward (`mark#Read`, in a transaction of its own so it never fails the read) drops the room's pushes not yet
sent, lowers the count of one newer than the read, and sends `{kind: clear, chatRoomId, lastReadEventSeq, tag}` at
normal priority to the user's other devices that were sent one, but not to a device whose newer push of the room is
unread. The browser's service worker (`sw.js`) builds a chat notification's title and body from the fields, closes the
room's notifications on a clear and shows nothing, and acknowledges each chat push it shows
(`/qapps/ackClientPush`). A push not taken (FCM 429 or 5xx, no answer) waits with backoff and jitter, at most an hour, or FCM's
`Retry-After`, up to 12 tries or its TTL; FCM `UNREGISTERED` deletes the registration, a Web Push or UnifiedPush 404 or
410 disables it. A `ChatMention` notification is stored and on the socket but not pushed by `send#WebPush`, so a
mention is pushed once. Each device keeps its sent, acknowledged and failed counts, shown in System, Push Health,
which alerts only on a device that acknowledges pushes (one it has acknowledged before).

## In the desktop app

The desktop app's page bridge (`crates/moqui-desktop/src/bridge.js`) defines `window.moquiDesktop`, and the client calls
what it has, each member optional. On a node's own origin: `notify({title, body, link, tag})`, `setCounts(counts)`,
`setPresence(status)`, `openExternal(url)` and `saveFile({name, blob})`, used instead of a Web Notification, a new window
or a download link; with it the client does not start Web Push.

As a client of a remote server ([Desktop-Client](Desktop-Client.md)) the pages are on the app's own origins, which every
server and account share, and cannot open a socket to the server. The shell (`moqui-shell`) shows the bundled screens;
app windows (`moqui-app`) show the server's own `/qapps`. The bridge then also has:

| Member | What |
|---|---|
| `socket(url)` | a socket-like object the host holds for `/notws` and `/callws` (text frames), which `moqui.openSocket(url)` returns in place of a WebSocket. The node in process has it too, for `/notws`, `/callws` and `/termws`, whose binary frames it carries as an `ArrayBuffer` |
| `storageScope` | what `moqui.scopedKey(key)` puts browser storage keys of a server's data under (the chat outbox, the crypto device and store, drafts); `moqui.storageScope` set to a string is used instead. Empty on the web |
| `outbox` | the host's outbox of the window's account: `add(kind, payload, files)`, `list()` (each with its `state`, a rejection's `status` and `error`, a conflict's `current`), `kinds()` (what the server takes queued), `retry(id)`, `discard(id)`, `on(fn)` for each change; kinds `chat-send`, `chat-read`, `mail-send`, `mail-state`, and with a server at `clientApi` 4 `chat-edit`, `chat-redact`, `chat-react`, `poll-vote` and `internal-send` ([Desktop-Client](Desktop-Client.md#the-outbox-and-drafts)) |
| `drafts` | the host's drafts and their files: `get`, `list`, `put`, `remove`, `saveFile` |
| `deviceName` | the shell's name for its chat crypto device ("MR Moqui desktop on <host>"), which `WebrootCrypto.js` uses |
| `openInShell(path)` | app windows: shows a comms screen (an encrypted room, a call) in the shell, for the window's account while it is current |

App windows also set `window.__moquiCryptoInShell`.

**Storage seams.** The shared scripts keep what must outlive a page behind three seams, so the same screens run on the
web and in the client:

- `moqui.hostOutbox()` answers `moquiDesktop.outbox`, or null on the web. `moqui.chat` keeps its outbox there when there
  is one, with its own flush off (the host sends with the same rules), and moves the outbox it kept in scoped
  `localStorage` into it once, item by item, each taken off the browser's list when the host has it. Compose queues a
  mail send there, with its files, when the server cannot be reached; an internal message only where `kinds()` says
  `internalSend`. With a server at `clientApi` 4, `moqui.chat.queueChange(kind, payload)` queues a message's edit,
  redaction, reaction or poll vote there (null where `kinds()` lacks the kind), `moqui.chat.state.changes` lists those
  waiting, `changed` tells a screen one was answered, and `rooms` that the host's changes feeds changed the held
  messages of rooms
  ([Desktop-Client](Desktop-Client.md#offline-in-the-screens)).
- `moqui.drafts` (`ready`, `get`, `keys`, `files`, `put`, `remove`, `saveFile`, `fetch`) is the drafts of Chat and
  Compose: the host's where there is one, else `localStorage` under `scopedKey`, each sealed with a key of this browser
  that no script can read out (`moqui.draftSeal`), or the tab's `sessionStorage` over plain http, which has no Web
  Crypto. A draft is removed when the key at hand does not open it, never when the key is out of reach: then the next
  `ready()` tries again. A tab whose key another tab's sign-out forgot takes the new one. `ready()` resolves once they are
  read; in the client it also drops the drafts this browser kept before. `get`
  and `keys` answer nothing until then, so callers wait for it. `fetch(key)` reads one again from the host, for a draft
  the host kept itself since (a conflict's copy).
- `moqui.scopedKey(key)` keeps the rest (the crypto device pointer and store) apart per account.

**Connection.** With a host outbox, `moqui.connection.offline` (reactive; `moqui.onConnection(fn)` hears each change)
says the server is out of reach. `moqui.request` sets it from the host's answers marked `X-Moqui-Offline`:

| `X-Moqui-Offline` | Meaning |
|---|---|
| `1` | answered from the account's store (the server did not answer) |
| `unreachable` | the host's own 502: the server was not reached |

No answer at all sets it too. The server's own answer clears it, even its own 502, and so does the host's socket
opening or bringing a message. `moqui.unreachable(err)` tells such a failure from a refusal. The web never
goes offline, so the screens' offline presentation (queued and failed sends, "needs a connection", the end of kept
history) is inert there.

**Bundled screens.** The shell runs on the runtime build of Vue. `moqui.bundledComponent(name)` answers a screen it
bundled precompiled (`moqui.qvtBundled`), `loadComponent` answers one without fetching it, and on the runtime build a
`.qvue` or `.qjs` that is not bundled is none: the shell opens it in an app window. BasicComms' chat panel, Chat,
Inbox (Mail), Compose, Calls/Call and Calls/Dialer are bundled, from their own `.qvue` files
([Desktop-Client](Desktop-Client.md#bundled-screens-and-app-windows)).

**Crypto elsewhere.** The shell owns the account's chat crypto device and calls. In an app window
(`window.__moquiCryptoInShell`) `moqui.crypto.elsewhere()` is true: `ensureDevice` and each call that needs the device
refuse with `reasonCode` `elsewhere`, and an encrypted room offers Open in Chat. `moqui.callKeys.elsewhere()` follows it
and `prepare` refuses with `elsewhere`. `moqui.call` there rings silently, and its Answer, Join and Return open the call
in the shell (`openInShell`), but for a call through a screen's own transitions, which its page keeps
([Calls on a page of your own](#calls-on-a-page-of-your-own)).

**`WebrootCall.render.js`** is the render functions of `WebrootCall.js`'s components, precompiled so the shell's CSP needs
no `unsafe-eval`. It loads after `WebrootCall.js` on `/qapps`, the guest page (`PublicShell.xml`) and the shell, and a
golden test keeps it current (`UPDATE_GOLDEN=1 cargo test -p moqui-core --lib call_components_are_precompiled`).

## The browser tab

`moqui.tab` (`MoquiLib.js`) is the browser tab a page is in: `{id, label}`, 12 random hexadecimal digits and the first four of
them. It is there before a screen's script runs. The server tells the tabs of a user apart by the id: a call's legs
([Several tabs](../interfaces/WebRTC.md#several-tabs-of-one-person)), who is typing, and who is in a place
([Rooms](../tools/Comms.md#rooms)). A reload and a link keep it: the id is
in `sessionStorage` from `pagehide` on, is used by a page that loads within ten seconds, and is taken out as it does. A
copy of an open tab gets an id of its own, and without storage the id lasts as long as the page. A page with another
layout may have no `moqui.tab`; everything works without it.

Send the id only to the server and in the body of a request, never in an address: addresses are logged. Other people are
shown the label at most, and only where a user has more than one tab in the same thing. `moqui.watch.tab` is another id.

## A file that does not play

The `error` event of an `<audio>` or `<video>` says no status, so a player asks (`moqui.whyNoMedia`, `MoquiLib.js`; `m-media-viewer` does):

```js
const {reason, text} = await moqui.whyNoMedia(el, {signal, onPreparing: () => say("This is being prepared")})
```

The address is asked once more. While the answer is 503, as that of `/apps/mediaFile` is while a copy is made for its first play, `onPreparing` is told and the address asked again
after 0.3 seconds, as the copy of a song takes a moment, and then after its `Retry-After`, for ten minutes at most. An answer with the header `Media-Progress`, a fraction or `waiting`, is a film under conversion: `onPreparing` has `{fraction, isWaiting}`, and there is no such limit. Then `reason` is:

| `reason` | What a player does |
|---|---|
| `ready` | Plays it again (a few times at most): it was being made, or the connection broke; once also when the element never had its metadata (`readyState` 0), as the file may have become ready before it was asked for |
| `unreadable` | Says that this browser does not play it, with Download where there is one |
| `missing` | Says `text`, the server's words, if there are any: trying again does not help |
| `busy`, `network` | Says that it is not ready, with Try again |
| `stopped` | Nothing: `signal` was aborted |

## One sound at a time

Who starts to sound on a page claims it (`moqui.sound`, `MoquiLib.js`), and who sounded before is paused, in the user's other
tabs of this browser too. A player in markup needs only the attribute:

```html
<audio data-sound="voice" :src="url" controls></audio>
```

`data-sound` is the kind: `music`, `video`, or `voice` for a message. The element claims while it is heard (not muted), is paused by the next sound, and as
music plays on by itself after a message. One that sounds in another way claims from a script:

```js
const sound = moqui.sound.claim({kind: "music", pause: by => player.pause(), resume: () => player.play()})
sound.release()        // it ended; release(false): the person stopped it, and nothing comes back
```

| Who starts | What happens to the others |
|---|---|
| `music`, `video` | They are paused (`pause(by)`, `by` the kind that took the sound) and stay so |
| `voice`, `ring` | They are paused. One that gave `resume` hears it when the message or the ring has ended, if nothing else sounded meanwhile and the message was not stopped halfway. It waits for every one it heard of: two tabs ring for one call |
| `call` | They are paused and stay so: a player shows how to go on (`by` is `"call"`). While the call goes on in any tab, whoever claims is paused at once; an element with `data-sound` then says why |

`isHeld` of a claim is whether it is the one that sounds. Claim at each start, and release at the end only: a claim that was paused for good is over. Claimed by: calls and
their ring (`WebrootCall.js`), Chat's messages and videos, voicemail, Files' preview, `m-media-viewer` and [the player](#the-player). Not yet: a call recording's page, speech read aloud and
[talking in a place](#talking-in-a-place). The tabs hear one another on a `BroadcastChannel` of the account; the desktop app's
shell and its app windows are two origins, so each has a sound of its own. The phone app also pauses a page's media for a call by itself ([Mobile-Client](Mobile-Client.md)).

## Calls on a page of your own

`moqui.call` (`WebrootCall.js`) is the page's one call: its `state` (Vue reactive) and the functions the Comms app's call
page, the side panel, the ring bar and the call's window are drawn from. The shell's `m-call-dock` plays everyone's
audio on every `/qapps` screen. A screen that shows a call in its own way, or lets people into one without the Comms
app, uses these:

| Member | What it does |
|---|---|
| `join(callSessionId, callLegId, {through, without, listenOnly, video, stream})` | Connects this page. `through` is the base path of the transitions that every request about this call takes until it ends (`"/apps/<app>/<screen>"`; the default is the Comms app's `Calls`), so that the screen's own access applies; a path of this server only, anything else throws. The tab keeps it, so a call the user is still in after a reload is resumed and left by it. `without` names the transitions that path has not, kept with it: no window of the call offers what needs one of them ([below](#what-a-screen-of-a-call-has-not)). `listenOnly` asks for no device and shows no error for having none. `stream` is one already open (a preview's), and is the call's from then on |
| `startCall(params, options)`, `joinCall(id, options)`, `moveHere(id, options)` | Ask the server for the leg of this tab, then `join` with the same options. With `through` they open no call page, as the page that asks shows the call; nor does Resume. They take `signal`, an `AbortSignal`: given up before the server answered, the leg leaves as soon as it is there, and the page neither enters the call nor leaves the one it is in or has on hold; given up while its media connects, it leaves. The answer is then `{reasonCode: "aborted"}`. `moveHere` takes `fromLegId`, which of the user's legs to move |
| `showLobby(callSessionId)` | For a page that asks in its own way whether the user comes into that call: the bar *You are in a call* is not over it meanwhile, so the page has to offer coming in and moving the call here itself. Answers the function that ends it |
| `titleOf(view)` | What a call is called: its chat room's name, else the other people, else who called, else "Call"; never the user's own name |
| `setWindowAway(away, by)` | For a page that covers the call's small window or has it put away, in a name of its own (`by`): what the window shows is not received meanwhile |
| `state.mergedTo[callSessionId]` | The call that one this page was in was merged into; the page is in that one |
| `has(transition, callSessionId)` | Whether the screen a call goes through has that transition; of this page's call when none is named. A control on a call of your own that needs one asks this |
| `joinHereToo(id, options)` | `joinCall` for a tab beside another of the user's that is in the call: to listen, with no device asked for |
| `nameOf(legId)`, `isOwnLeg(legId)` | Who a leg is, with the tab where a person is there with two ("John Doe · a3f2", "Your tab a3f2"); whether it is the user's own in another tab. `state.remotes[legId].name` is the first, kept current |
| `legsElsewhere(view)` | The user's legs in a call on other tabs and devices, to move from |
| `addAudio()` | The microphone of one who joined to listen: the browser asks now, and the track goes into the same connection. Answers false when it was refused. The call's own microphone button does the same (`toggleMute`); `addVideo()` and `toggleVideo()` do it for the camera. Pressed again while the browser asks, it asks once |
| `setVolume(legId, 0..1)`, `volumeOf(legId)` | How loud this page hears a person, until the call ended, also after a hold or a leave: their voice and what they share. Set for one leg, it holds for the person's others once that leg is gone (they moved, or joined again); two that are there have a volume each. The user's own other tab is at 0 until it is set, and so is each that comes after it. An iPhone keeps an element's volume at 1, so there it is a WebAudio gain |
| `wish(name)` | What a part of the page shows of the people: `set({[legId]: {camera: "none", "low", "medium" or "high", screen: true or false}})` with all it shows, each time that changes, and `end()` |
| `watchRooms(chatRoomIds, {through})` | Keeps `state.roomCalls[chatRoomId]`, `{callSessionId or null, inCount}`, for the rooms whose call the user may join; a room that is missing is one they may not. A room watched through several screens is asked for through each. Answers the function that ends it |

`state.listenOnly` is true until the microphone is on, and `state.muted` with it, which the others are told. While it is,
only a press of Unmute or the talk button opens the microphone: not a talk key (Space, the desktop app's, a headset's),
Telecom's own mute state, nor Resume. Resume brings back a microphone that was on as it was, muted or not.
`state.hand` and `state.remotes[legId].hand` are the raised hands, and the `handOrder` beside each its number in the order
they went up, the lowest first and the same on every page (0 when it is down or not numbered yet).

What is received of each person is the greatest that any wish asks for, the call's own window among them while it is
open; with no wish, it is what that window shows. While a share is shown (by that window, or by a wish with `screen` for
its leg) on a poor network, it is received alone, whatever is wished for. Less is asked for once it has stayed less for
a second and a half. The media server takes one layer a person, so a camera and a screen of one leg come together:
`screen: true` is `high` for both.

In an app window of the desktop client, and a server page in the mobile app, a call with `through` is that page's own.
Without it `startCall`, `joinCall` and `moveHere` open the call's screen in the main window (`reasonCode` `elsewhere`; a
`stream` given goes off), as they do for an encrypted call, whose keys are there: that needs the Comms app. With
`listenOnly` the address has `listenOnly=true`, and its lobby opens no device: Join joins to listen, and Join with video
turned on opens the camera alone.

#### What a screen of a call has not

A screen includes of the call's transitions (`component://basic-comms/template/CallTransitions.xml`) those that are for its
people. The call's own window, its side panel and its menus make their requests through it too, so it says in `without` what
it left out, and they do not offer it: `addParticipant`, `transferCall`, `mergeCalls`, `toMeeting`, `holdCall` and
`startPresenter` (the menu of call actions, which is not there when nothing is in it), `sendDtmf` (the keypad),
`startCallAssist`, `setAssistLook` and `setAssistDirector`, `presenterPanel` and `requestPresenter`, `startCallTranscript` and
`saveTranscript`, `startCaptions`, `startRecording`, `endCall`, `removeParticipant` and `admitGuest`. It says what is shown and
guards nothing: a transition that is not there answers 404.

The rooms are asked for with GET `<through>/roomCalls?chatRoomIdList=a,b` (at most 100 in one, answered with
`roomCallList` of `{chatRoomId, callSessionId, inCount}`), again when the socket opens or the user's place in a room
changes, and kept by the push `{type: "roomCall", chatRoomId, callSessionId, inCount}` on the user's own topic.

## Collaborative editing

`m-coedit` is `m-rich-text` (its toolbar, keys, links, images, tables and image upload) with the `collab` prop: the document is
the Yjs `Y.XmlFragment` `default` (y-prosemirror's encoding, Tiptap's node names) of `Tiptap.Collaboration`, the history is Yjs's
(undo and redo of this editor's own changes; StarterKit's history and trailing paragraph are off), and the others' carets and
selections are `Tiptap.CollaborationCaret`'s (`.collaboration-carets__caret`, `__label`, `.ProseMirror-yjs-selection`). The server
seeds the document (a wiki page's markdown) and renders it back, so the editor never sets content; the pictures of the page's files
are shown by the host's `image-source`. Above the editor a presence line
shows the others' avatars (once per user, not the user here) and the sync state. The editor is disabled until the first join is
answered, and read-only when `canEdit` is false or after a 403; it stays editable offline. With `follows` its user looks on until
their first change, which `wrote` tells of: a room with only such users has its version saved and stays open. With `readOnly`
the provider writes nothing and tells no caret, whatever the user may do, and a 403 at any time is a fallback: a picture
of the document, not an editor of it.

`moqui.coedit.Provider` speaks the protocol on the shell's notification socket, `{client, docKey, doc, awareness, lib}` (`lib` is
the `Yjs` global of `libs/yjs`, or `Tiptap`, which re-exports it; the others' awareness states are cleaned as they arrive,
before an editor reads them: each `user` is a new object of `name` (the peer frame's for that awareness id), `color` and, when
it is the peer's own `#rrggbb` or `#rrggbbaa`, `colorLight` (`moqui.coedit.cleanUser`; nothing of the peer's object is copied): Yjs is its own library, loaded before Tiptap's bundle, which
reads `Y` and the awareness protocol from it, so a page has one copy of Yjs). The same provider carries a Dev AIDE file
(`DevFile:<rootId>:<path>`, a `Y.Text` bound to `m-code-editor` with y-codemirror.next; `runtime/components/dev/dev-aide`
`DevAideCoedit.js`). The client id `C` is random per editor; `D` is the doc key; updates are base64 of Yjs's binary update
(`moqui.coedit.toBase64`, `fromBase64`). Client to server, by `send`:

| Frame | When |
|---|---|
| `{collab: "join", doc: D, client: C, awareness: <ydoc.clientID>, sv: B64, follows}` | each open of the socket (after the listener on `collab:D`), with `Y.encodeStateVector`; `follows` is true for one who looks on, until their first update |
| `{collab: "update", doc, client, id: N, update}` | local updates of 50 ms merged (`Y.mergeUpdates`), and the diff after a join (`Y.encodeStateAsUpdate(doc, sv)` when over 2 bytes); `N` counts up. Nothing while not joined: the next join carries it |
| `{collab: "awareness", doc, client, update}` | `encodeAwarenessUpdate` of the local state, on a change (once per 50 ms) and as the Awareness renews it every 15 s |
| `{collab: "leave", doc, client}` | the component unmounts (after its last batch) or falls back |

Server to client, `topic: "collab:" + D`; `ack`, `error` and `joined` for another client id (another tab of the user) are ignored:

| `type` | Effect |
|---|---|
| `joined` `{client, canEdit, update, sv, peers}`, and for a Dev AIDE file `seed` (the room's seeding, new each time it is seeded) and `hash` (of the file it was seeded from) | apply `update`, send our diff against `sv`, then our awareness; `canEdit: false` is read-only; with `rejoin: false`, a `seed` other than the first join's is a fallback (410, `joined: true`) before anything is applied |
| `update` `{client, update}` | applied with the provider as the origin (not sent back), unless it is our own |
| `ack` `{client, id}` | `pending` (sent and not acknowledged) goes down; `synced` at 0 |
| `awareness` `{client, update}` | `applyAwarenessUpdate`, unless our own; only the entry of the sender's own awareness id (its peer frame's) is applied, so a peer changes or removes no one else's state, and nothing before its peer frame |
| `access` `{canEdit}` | the user's right to change the document is another now: read-only, or joined again to edit |
| `peer` `{client, userId, name, awareness, canEdit, follows, joined}` | the peers list, `name` what this user may be told; one who may edit and does not only follow has `edits` in `status`; `joined: false` removes that caret (`removeAwarenessStates`) |
| `saved` `{versionName, userId, name}` | the `saved` event (the host says a version was saved) |
| `error` `{client, code, message}` | before the join is answered: fallback; after it, 403 is read-only, another code joins again (three times without an ack between, then fallback); with `rejoin: false` the join again is answered with the room's seed, which says whether the doc may merge |

`status` is `{state, peers: [{client, userId, name, edits}], pending}`, `state` one of `loading`, `connecting`, `synced`, `saving`, `offline`,
`readonly`, `failed`. `fallback` is `{reason, code, message}`: `library` (Tiptap did not load or start), `socket` (no notification
client), `server` (an error answering the join, or a fourth in a row after it), `timeout` (no answer to a join on an open socket in
20 s). The host then shows its plain markdown field. A socket that closes drops the others' carets and is `offline`; its next open
joins again with the state vector, so the edits made meanwhile merge. Unmounting sends leave and destroys the editor, the awareness
and the Y doc.

### Whiteboards and ink

`m-whiteboard` mounts Excalidraw. A `wiki-page-id` joins that wiki page’s collaborative room. For a meeting, supply `meeting-id`, `leg-id`, `socket-client` and `user-name`; `guest-files` supplies the guest image read and upload callbacks. `stage` selects the stage layout, and `follow` identifies the presenter leg whose viewport to follow. The component emits `unfollow` when the viewer pans away.

In file mode supply `scene` (an object or JSON text) and a `save-url` that accepts a POST with the scene, note and SVG preview. `files-url` and `upload-url` locate image attachments. `preview-url` supplies the fallback image. `read-only` disables editing. `skeleton` supplies initial shapes, `libraries` supplies shape library URLs, and `link-schemes` declares application links returned to the host via `open-link`. Other events include `editors`, `saved` and `error`.

A host adds files to an editable board through its ref. `addPictures([{mimeType, base64}], title, {progress(n, of), stopped(), room(), unused(names)})` uploads the pictures, then places them right of the drawing, in a frame named `title` when it is given; it answers false when `stopped()` said so, with nothing on the board or in its document. `room()` answers what the server takes more, `{images, bytes, imageBytes}`, and is asked before the first upload; `unused(names)` gets the files uploaded for an add that was stopped or refused, for the host to remove, as they count against the board's limits until a version is saved. `addScene(scene, options)` adds an Excalidraw scene as new elements and answers what it left out (`{pages, links, pictures, others}`). `openMermaid(source)` opens the Mermaid dialog with a source and answers, once it is closed, whether the diagram was inserted. The first two throw an `Error` whose message is for the user. `moqui.whiteboard.pages("1-3, 5", most)` reads a list of pages, or answers null.

**A board's picture on another page.** `moqui.board.paint(address, canvas, {width})` draws a board once onto a canvas, as
wide as `width` and as high as the drawing needs (4,096 pixels at most), and answers `{width, height, isEmpty, title}`
(`title` is `""` for a board read by its call: the call's `meetingBoards` transition lists it in `shown`).
`address` is the board's screen, `/qapps/<comms>/Boards/Board?wikiPageId=...`; for one that a call shows, with
`&callSessionId=...&callLegId=...`, which reads it by the call. The board is drawn as it was saved, or, while the page
watches it, as it is now. `moqui.board.watch(address, listener)` follows it and answers the function that ends it:
`listener({live: true})` comes once it is there and as it changes, at most four times a second, for the page to `paint`
again; `{live: false, error}` when it cannot be read, or no longer may be, which ends the watch, and the page takes its
picture down. A watch writes nothing and shows nobody's pointer, its own user's included; those who have the board open
see who looks on. The drawing bundle (`libs/excalidraw/editor.js`, 4.9 MB, 1.6 MB compressed) is loaded for the first
of these calls and not before.

`m-ink-layer` displays normalized strokes over the shared image and captures strokes while active. `m-image-markup` takes `src`, `name` and `busy`, and emits `save` with a flattened PNG or `close`; it covers the page, so a host opens it once its own dialogs are closed. A picture that does not load says so and is not saved. Chat sends the PNG as a separate attachment, and BOSS Files keeps it beside the picture.

## CalcGrid rooms

The CalcGrid sheet (`moqui.calc.sheet`, `js/WebrootCalc.js`; [Database](../tools/Database.md#calc-mode)) reads cells
and posts edits over its screen's transitions; the notification socket only tells it when to read again and where the
others are (`crates/moqui-host/src/notws/calc.rs`). A sheet registers a listener on `calc:<roomId>` (one
not saved yet too, for what Assist does there for its person) and sends, as JSON frames with `calc`:

| Frame | When |
| --- | --- |
| `{calc: "join", room, client}` | On open, and again each time the socket opens. Refused (403) unless the socket's user has the room open, which only an open through a transition makes them |
| `{calc: "select", room, client, sheet, area: {row, column, width, height}}` | The selection settled (200 ms after it moves) |
| `{calc: "leave", room, client}` | The sheet is closed or shows another room |

It gets, on its room's topic: `joined` (`userId`, the socket's own user, whose other clients among the peers the sheet
names "You, in another tab"; `peers`: who has the document open, each `client`, `userId`, `name`, `sheet`,
`area`), `peer` (one came or went, `joined`), `select` (where one is now), and `changed` (`seq`, `userId`, `name`,
`kind`: `edit`, `undo`, `redo`, `takeBack`, `save`, `refresh` or `revert`) after this server's rooms of the document applied an edit
made on any server. A `changed` past the sheet's own edit (or a save or refresh) reads the room's state (`calcState`)
and its cells again, after a cell being typed in is set, and says who (`You edited in another tab` for its own user's,
unless one of its own edits is unanswered then; `Assist for Ana edited` for an agent's, whose `userId` is `assist:<userId>`); one with `reopen` means the room could not follow and was
dropped, and the screen opens the document again. Presence is by document, across the rooms of every scope and server
(cluster topic `calc-presence`); it carries names and places, never a value. A view that joins again on another socket
is still there when the one before closes. The frames and the cluster topic
`calc-update` carry no cell. The terminal's `calcgrid` component ([TUI](TUI.md#components)) sends and takes the same
frames: `moqui tui --server` on its own `/notws` socket (the push thread's; it joins its rooms again on each new
socket, and the component sends its place again on `joined`), and a client in the server's process (SSH, the
browser's terminal) through a sink beside the
sockets' (`notws/calc.rs` `LinkFrames`), which takes a join only into a room the link's user has open and under the same
presence caps, the sink counted as a socket, and is given the frames a socket member is while the link's user is the one
it joined as: at most 256 of the rooms' frames a second, in bursts of 256, the rest dropped (its own `joined` and
`error` and a `reopen` are always given). A frame comes to the client as a push with `frame` set, on its room's topic,
and goes to the component that joined it, never to the counters; on a socket, one is told from a notification by having
no `message`. The component then reads the room's state on a `changed`, and its cells only when the edit changed one it
holds, and polls every 15 seconds as a fallback; a link that cannot push (an agent's screens) reads with `calcCells`'s
`since`, `client` and `selection` every second and a half instead (answered with the `peers` and its own `userId`).

The sheet takes over three parts of Tabulator 6.7 (the vendored full build), pinned by `webroot/test/client/WebrootCalc.spec.js`
(plans/archive/IronCalc-DB2.md CG2): the fill handle's drop (`selectRange.fillHandle.handleMouseUp`, replaced so that it sends
the `fill` edit and selects the range reached, in place of setting the cells' data; a handle of another shape is taken
away, with a warning in the console), a cell's click taking the focus
(`selectRange.initializeFocus`, held while a reference is pointed at, so the formula bar keeps it; the sheet takes the
grid's mousedown in the capture phase and prevents its default), and a row's height (`setHeight` of its row, in a
`rowFormatter`, as the row resize does). A merged cell (the layout's `merges`, and a block's) is drawn by each of its
cells as its slice of the box: the anchor's content over the whole box, shifted by the cell's place, reaching a pixel
into the grid lines inside it; a selection meeting one takes it whole. A cell's text is a text node, never HTML.
A text left or generally aligned, not wrapped and with no conditional format's decoration runs on over the empty cells
after it in its row (`calc.runWidth`, from the widths the table was built with and those a column's resize gave since),
up to a cell with content or a merged cell: its cell's overflow is visible and the text is a span of that width at
`z-index: 1`, with the cell's underline and strikethrough (an inline block does not take them), over the cells' grid
lines, fills and others' outlines (drawn as their backgrounds), under the frozen columns, the selection's outline and a
cell being typed into. Rows are drawn again when a block of cells comes in, so a cell filled stops it. A text keeps to
its cell in a frozen column (the next frozen column, sticky and opaque, would cover it), when it is justified, filled or
distributed, and in general alignment when its first letter is of a script written right to left. A formula whose value
is the empty text does not stop a run: the engine's block leaves out a cell with no text.
Tabulator moves frozen rows into its header and gives the first the place of the first row below them, so its range
selection would take that row: a press on a frozen row's cell is the sheet's (the capture-phase mousedown, not passed
on), which selects the cell (its row's number, the row; a merged cell whole; with Shift, from the cell picked first, within
the frozen rows), draws one outline over it in the frozen rows' holder (over merged cells' slices and frozen columns) and
hides Tabulator's outline. While a frozen cell is picked the grid's keys are the sheet's, taken in the capture phase
before Tabulator's (which would act on the range it had): the arrows and Tab move within the frozen rows (Shift with an
arrow reaches from the first cell, no further than the frozen rows), and ArrowDown from the last frozen row goes to the
first row below them, which Tabulator selects and takes the keys of again; ArrowUp from that row picks the frozen cell
above. Enter opens the picked cell's editor (Enter and Tab in it step as the arrows do), Delete clears it, and Ctrl+C
copies its texts (the clipboard API, or the browser's copy event). A change of Tabulator's range gives the pick up, but
not the one Tabulator makes when a frozen cell is opened for typing (it moves its range to the row below). A Shift press
below the frozen rows reaches from Tabulator's range, not from the frozen cell picked: a range does not span the header
and the rows. A table built anew (an edit that changed the sheet's shape, such as a column's width, or another sheet)
draws the selection again in place of the default range Tabulator gives it: a frozen pick picked again, any other as
Tabulator's range, so that what is drawn is what an edit acts on. The grid element's classes are Tabulator's (`tabulator`, `tabulator-ranges`, which its CSS, `DataGrid.css` and
the selection's outline need) beside the sheet's, set by hand (`m-calc-pointing`): a Vue class binding there would set
`className` and take Tabulator's away.

## Work in a window of its own

`moqui.windowTask(task)` (`MoquiLib.js`) runs work that is finished in another window: a provider's sign-in, or a payment gateway's card
page. Call it in the click handler, so the window opens before any request and no popup blocker stops it. Its members are in the comment
above it; in short:

- `start()` answers `{id, url}` to go to, or `{id, url, fields}` for a page of this server that the window is sent to by a form's POST
  (`moqui.postForm`), as for a page that acts as it is shown.
- `heard(data, id)` reads a message of the window or the BroadcastChannel `channel`: a result, or what the window's page says of
  itself, `{seen: 'shown' | 'returned' | 'closed'}`. A message only makes the page ask: what is true comes from the server.
- `status(id, seen)` asks the server, every `statusPollMs` and at once when the window returned or closed. An answer that is not null
  ends the work, and with `closes: true` closes the window too, for a page that could go on working in it.
- A window whose page cuts it off (`Cross-Origin-Opener-Policy`) reads as closed. `onCutOff()` says so, for the page to offer its user
  a button that says the window is closed (the promise's `close()`), as nothing else can.

## Mail sign-in popup

`moqui.oauthPopup(start, status, options)` (`MoquiLib.js`; `docs/interfaces/Mail-OAuth.md`) runs a mail account's sign-in with Google or Microsoft in a
popup, a `windowTask`. Call it in the click handler, so the window opens before any request and no popup blocker stops it; `start()` is the app's request
to `EmailClientServices.start#OAuthSignIn` (a promise of `{authUrl, signInId}`), `status(signInId)` its request to `get#OAuthStatus`. The
callback page (`/emailOAuth/callback/{oauthProviderEnumId}`) posts `{type: 'moqui-email-oauth', signInId, status, errorCode, message, emailAccountId, emailAddress,
expectedAddress}` to its opener on this page's own origin and on the BroadcastChannel `moqui-email-oauth` (a provider page may cut
`window.opener`); the helper takes it only from that origin and that window (or the channel) and for its own `signInId`. While the sign-in
runs `status` is asked every `statusPollMs` (2 seconds), and at once when the window closes; the first answer that is not `pending` ends
the wait, so a message that never comes does not leave the page waiting. A window cut off from the page (Google's sets
Cross-Origin-Opener-Policy, so it reads as closed at once) is waited for `cutOffWaitMs` at most (3 minutes; `maxWaitMs` is the older name),
then the result is `cancelled` with `errorCode` `timedOut` and the window is closed. It resolves with `status` `success`, `error`
(`errorCode` as `complete#OAuthSignIn`, and `popupBlocked`, `startFailed`) or `cancelled` (`cancelled`, `closed`, `timedOut`); no token
reaches the page. The promise it returns has `cancel()`, which closes the window and resolves it `cancelled`, as an aborted `signal` does
(a promise made from it by `then` has no `cancel`). On `addressMismatch` the app asks the user, then starts again with `allowAddressChange`.
Options: `width`, `height`, `pollMs` (the check of the window), `statusPollMs`, `closedWaitMs`, `cutOffMs`, `cutOffWaitMs`, `signal` (an
AbortSignal that cancels).

## Server-static screens

`plans/archive/QvtServerStatic.md` is the plan. A screen whose `server-static` names `qvt` (or that has only subscreens placeholders) answers `<path>.qvt` with
a script and `X-Moqui-Qvt: static-template`, `Cache-Control: max-age=86400, must-revalidate, public` and an `ETag`. The script is
`(m.qvtStatic = m.qvtStatic || {})[path] = function (Vue) { ...; return function render(_ctx, _cache) { ... } }`, the Vue compiler's
`prefixIdentifiers` output of a template that holds no request data (no `with`, no `new Function`). The handler loads it with a script element
(a CSP without `unsafe-eval` allows that and not `fetch` and `new Function`), and the component it makes fetches `<path>/actions` (the
screen package, `private, no-store`) and shows the render function over it. The package holds only the names the
template reads (recorded from the compiled render function when it is built, and built for an `actions` request that
comes first), `hideNav`, and the `client-context` names of the actions that ran (a parent's always-actions included);
a form-list's rows keep what the template, `m-static-form-list` and the list views read of a row, and those of a screen
that is not server-static what its list views read ([JS-Screen-Scripts](../dev/JS-Screen-Scripts.md#server-static-screens)).

Links and forms receive their availability from each actions response, including separate values for list rows.
The server uses the same permission and transition-condition checks as a merged render. A missing target is disabled
in the template; other controls stay disabled until their request data arrives. Shared link and form components also
guard navigation and submission, including keyboard and programmatic submissions. The cached template contains no
user-specific permission decisions.

- **Scope chain.** Every free name in a template expression is `_ctx.name`. The root `_ctx` is `qvt.makeScope(package, ...)`. `m-scope` (form-single
  map, with `mqExtra_{form}` on top) and the `row` slot of `m-static-form-list` declare their own `_ctx` (`v-slot="_ctx"`), so the innermost map wins,
  as the context stack does on the server. A `section-iterate` is a `v-for` whose entry is a local. `$scope` is the scope itself, `ec` the host below.
- **`ec`.** `qvt.makeEc(config)` is a Proxy: `ec.l10n` (`localize`, `format`, `formatCurrency`, `formatCurrencyNoSymbol`), `ec.user` (`userId`, `username`,
  `locale`, `timeZone`, `userAccount`, `getPreference`) and `ec.resource.expand` / `expandNoL10n`. Any other member throws
  `ec.X is not available in a server-static qvt screen`. `expand(pattern, table)` localizes the pattern (under 256 characters) and replaces each `${expr}` with
  `table[expr]()`, the table of functions the compiled template carries for the expressions of that text, so nothing is evaluated from text.
  An expression that is not in the table throws.
- **`$mq`** (`qvt.helpers`): `str`, `dflt`, `nul`, `cur` (current value of a drop-down, check or radio), `fmt` (a value as text with a Java pattern, picking number,
  date or time from the pattern for a string; epoch millis text is a time stamp with any date pattern, and with no pattern, as `ec.l10n.format`
  on the server; of the type `date`, as a `date-time type="date"` has, the day by the rule in [Days kept as times](#days-kept-as-times)), `merge`, `url` / `qs` (path and query from a parameter map), `link` (the url a `${}` expression of a link or number-card gave:
  a relative path resolved against the screen's own path, as the server render resolves a link's url; an absolute path or an external URL as
  it is), `shown` and `holds` (`visible-when` and `require-when`, with their operator; [Db-Forms](Db-Forms.md)), `btnKind` and `btnText` (the color and classes of a link or menu button whose `btn-type` is an expression, as
  `ScreenQvt.js` writes them), `color` (the color of a submit or a dialog's button whose `type` is an expression), `cols` (the
  classes of a `row-col` whose sizes are expressions).
- **Mobile columns.** The template is the same for every request, so a form-list with `columns type="mobile"` holds a list for each column set,
  `<template v-if="_uiType === 'mobile'">` and the default under `v-else`: the client shows the one of the `_uiType` its request carries
  (`moqui.loadComponent` sends `mobile` below 600 px, and the screen package has the parameter), as the merged render picks it on the server.
  The shell's `matchMedia("(max-width: 600px)")` listener loads the screen again when the window crosses 600 px (not on a Quasar mobile
  platform, which is mobile at any width), so a resize shows the other set. A page that shows something only once (an invitation's link, a
  code) has the class `m-shown-once` on it: the page is then not loaded again until that is gone. Nor is one with what somebody typed or
  chose and did not save (`moqui.qvt.hasUnsaved`: a form with changed fields, a field of no form that is not empty, dialogs included): it
  follows the width once that is saved or cleared and the cursor is in no field.
- **An editable select's lookups.** The options of an `editable` select's `list-options` and `entity-options` are in the package by its id
  (`mqOpt_editable_{id}`; a form-single's in its `mqExtra_{form}`), and the template adds them to its `option` elements. It needs a plain id, and
  not in a form-list row (the report notes `editable-options` there).
- **`m-static-form-list`** takes `views`, `board`, `calendar`, `tree`, `lanes` and `views-location` as m-list-views does, and `card`, `tree` and `lane` slots over the row's scope, and puts
  its table in an m-list-views over the rows it fetched (its fetch is the views' reload).
- **`m-static-form-list`** fetches `<path>/actions/<name>` with the request's parameters and the page and sort it has changed (`setPageIndex`, `sortBy`,
  `orderBy`), draws `m-form-paginate` and `m-form-go-page`, the `header` slot (`sortBy`, `orderBy`, `action`, `orderByField`) and the `row` slot once for each row with
  the row on the scope of the screen (`rowIndex` is a name of it). The rows of each answer are new components (an `m-form` copies its
`fields-initial` once), so another page or order is not patched into the rows of the last one.

## The tui screen model

`plans/archive/Screen-TUI-Impl.md` is the plan and [TUI](TUI.md) the guide. The `tui` render mode (`ScreenTui.js`) is
not for this shell: it answers one JSON document per screen level for the terminal client in `crates/moqui-tui`, whose serde
types (`src/model.rs`) are the schema. It is always standalone: `<path>?renderMode=tui` renders the last level, and `<path>.tui` renders the
level at the path itself (no walk down the default subscreens), which is how the client asks for the parents above the leaf.

- **The envelope.** `{v: 1, screen: {path, pathList, pathTitles, title, renderModes, standalone}, parameters, messages: {info, errors,
  validationErrors: [{form, field, message}]}, focus, c}`, and for a session that watches the screen for changes `ago`, the words for a time ago where they are not the English ones. `pathTitles` is each name's menu title (the name itself where there is none); `parameters` are the request's, credential names stripped; `messages` the flash of
  the last transition (the terminal adds `field_refusals` to what a transition answered it, from `fieldRefusals`); `focus` the first `focus-field` outside a dialog as `form.field` (a dialog's form has its own as `focusField`); `c` the level's nodes. A client refuses a `v` it does not know.
- **Nodes** carry `t` and an `id`. Ids are stable across renders and unique in the document: an element's own id or name, else its element
  path, with `~2`, `~3` for a repeat (an iterated section, a section included twice). Structure: `section`, `container` (`row` when its style has the `row` class: the widgets of its sections flow on its line), `box` (`title`, `type`,
  `initial` open or closed for a collapsible box; a `region` named `toolbar` first in `c`), `row` and `col` (`xs` to `lg` spans), `panel`
  (`region`s `header`, `left`, `center`, `right`, `footer`, a side's `size` in px), `split` (`sideWidth`, `selectParameter`, `selected` while that
  parameter has a value, which puts `main` first when the panes stack, `region`s `side` and `main`), `dialog` (`title`, `button`, its body in `c`; `list` when it is a row action of that list), `dynamicDialog` (`url`, `button`,
  `title`) and `dynamicContainer` (`url`): the client renders the url in `tui` (a transition's redirect followed) and puts the body in `c`, its
  ids prefixed with the node's id and `/`; `dashboard`, `subscreens` (`kind` tab, popup, wizard or stack; `items` of `{title, url, active}`;
  a wizard's `finishText`; the active level in `c`), `active`. Content: `text` (`style` h1 to h6, pre...; `tone`, a color name the client draws it in, a `status-chip`'s: a
  `btn-type` color in its role, grey muted, another plain), `image` (`alt`, `url`, opened in
  the browser), `markdown` (`text`: the client draws it as `html` blocks; `live`: others may be writing it, so the container it is in is
  shown anew by itself when it changed), `html` (`blocks` of `{kind, text, depth, marker}` and `links` of
  `{text, url}`, the n-th link written `[n]` in the text; the client lists them as References to follow), `numberCard` (`title`, `value`,
  `url`), `statusBar` (`text`, `stages` `[{statusId, label, state: done | current | todo}]`, its transitions as links in `c`; the status-bar's `labels` title the stages, `text` and the links), `tree`
  (`url`, `openPath`, `parameters`: the roots are asked for with `treeNodeId=#`, a node's children with its id and `treeNodeName`, and the
  answer is `m-tree-item`'s list of `{id, text, a_attr: {urlText}, li_attr: {treeNodeName}, children: true | false | [...]}`),
  `buttonMenu` (`text`, its items as links in `c`), `placeholder` (`text`, the browser `url`), `error`. A `fragment` holds the nodes of a
  `text type="tui"`, and a `component` (`name`, `props`, `base`: the screen path the server sets) names a client component (the framework's are listed in docs/ui/TUI.md, Components). A
  client draws a `t` it does not know as a placeholder.
- **Actions.** `link`: `text`, `url` with its parameters, `kind` (the `link-type`), `method`, `confirm`, `btnType`, `icon` (a Material Symbols
  name), `badge`, `tooltip`, `disabled`, and `label`, the title of the form-single field it is the widget of. A hidden-form link posts.
- **Forms.** `form`: `name`, `kind`, `transitionUrl` (empty for a find form, which asks for the screen again with its fields), `method` (`post` to a transition; `get` when the form goes to a screen, which the client opens with the fields as parameters), `hidden`
  `[{name, value}]` (credential names left out), `submitMessage`, `backgroundSubmit` (left out when false), `backgroundReloadId`, `backgroundHideId`, `coEdit` (its key, entity and record id, when others may
  [fill it in too](../logic/Entity-Watch.md#editing-a-form-together)), its fields and layout rows in `c`.
  A form with a file field has `multipart`.
  `formList`: `columns` `[{title, orderBy, printWidth, printWidthType, align}]`, `rows` `[{id, selectId, cells, hidden}]` (a cell is text, one
  node, or an array of the parts of a column that stacks several fields), `paging` `{index, size, count, maxIndex, rangeLow, rangeHigh}`,
  `headerFields` (the find dialog), `rowSelection` `{idField, parameter, listMode}` (a row action posts the selected ids as `parameter=a,b` in
  list mode, else `parameter_N` with `_isMulti`). A list that posts has a `transitionUrl` and `hidden`, and its input cells are `field` nodes:
  each row is its own form with its row's `hidden`, or with `multi` one form of every row, its fields named `name_N` and its submit buttons in
  `buttons`. Its tools: `savedFinds` `{saveUrl, formLocation, parameters, clearUrl, finds: [{id, name, url, active, default, mine}]}`,
  `selectColumns` `{url, formLocation, parameters, shown: [[{name, title}]], hidden}` (saved as `columnsTree`), `exports` `[{kind, label,
  url}]`. A list with `views` has `views` `{kinds, chosen, key, board, calendar, tree, lanes}`: the kinds in the form's order, the one to show (a `view`
  parameter, else the `LIST_VIEW_` preference `key`, else the first), and the props of the `board`, `calendar`, `tree` and `lanes`
  components with the page's rows inline (`groups` from `get#ListViewColumns`, a row's card fields as their cell text and its first link as `_open`; a
  step's `next` as `[{id, label, style}]`).
- **Fields.** `field`: `name`, `title`, `required`, `maxlength`, `rules` (`{kind: number | integer | pattern | range, pattern, min, minEq, max,
  maxEq, message}`, from `sri.getFieldValidationRules`; a JavaScript pattern a client cannot read is the server's to check), `tooltip`,
  `visibleWhen` and `requireWhen` `{field, value, operator}`, and one widget `w` by `kind`: `textLine` (`inputType`, `mask`, `size`, `prefix`, `disabled`, and a
  `default-transition`'s `defaultUrl`, `defaultParameters` and `dependsOn`), `textArea` (`rows`, `autogrow`, `editorType`,
  `readOnly` for html and rich: never posted; `merge`: the text it came with is posted too, as the field's name and `_base`; a
  `default-transition` as `textLine`'s), `password` (no value, ever), `dropDown` (`options` `[{value, label}]`, or `optionsUrl` with
  `optionsParameters` (fixed) and `dependsOn` `{parameter: field}`, the transition answering a list or `{options: [...]}`; `multiple`, `combo`,
  `allowEmpty`, `submitOnSelect`, `showNot`, `serverSearch` with `minLength` and `dependsOptional`; an `ac-transition` text line is such a
  drop-down, as in qvt), `dateTime` (`type`, `format`, a Java pattern), `dateFind`, `datePeriod` and
  `rangeFind` (posting `name_from` and `name_thru`), `textFind` (`op`, `not`, `ic`, posting `name_op`, `name_not` and `name_ic`), `check` and
  `radio` (`options`), `file`, `display` (`text`, and `value` when also-hidden posts it; a `dynamic-transition`'s `valueUrl`,
  `valueParameters` and `dependsOn`), `hidden`, `submit` (`confirm`), `reset`, `label`, `image`, `editable` (`text`, `url`, `parameters`,
  `parameterName`, `widgetType`, `value`, `options`: Enter edits and posts the value).
- **Safety.** Every string of the document is stripped of C0 and C1 controls but tab and newline on the server, and again, with the bidi
  overrides, by the client before it draws (D9).
- **Answers to the client's calls** are the shell's: a transition with `Accept: application/json` answers `screenUrl`, `messageInfos` and
  `validationErrors` (or `sendJsonResponse`'s `messages` and `errors`), and `reasonCodes` with a refusal; a 401 asks for a login. The shell data's `tui` key carries the theme's
  `breakpoints`, `colors` and `keys` (the `STRT_TUI_*` resource types) and the user's `drawerOpen` (`TUI_DRAWER_OPEN`, posted to
  `/apps/setPreference`). The client also reads the shell data's `apps`, `providers` (`quickCreate`, `paletteActions`), the tray screens and
  `counts`; `/shellSearch`, `/shellCounts`, `/menuData` (each level's `screenDocList` and the screen's `savedFinds`) and a screen's `screenDoc` with
  `renderMode=tui` (an `html` node).

## Not here

The `m-*` components and the shell root keep string templates; the runtime build of Vue runs them from their precompiled render functions (`WebrootVue.qvt.render.js`), as long as each template's hash matches. A static
form-list does not write row selection, saved finds, the column picker, first/second/last rows, aggregation, or the csv, text and pdf buttons yet (the
compatibility report says which screens use them).
