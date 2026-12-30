# Static files of the webroot component

Everything in this directory is served by the path walk as a file under the `webroot` screen (`/css/moqui-html.css`,
`/js/moqui-html.js`, `/images/...`, `/favicon.ico`, `/libs/...`). The rules are in `screen/static_files.rs`: no hidden
files, no `..`, no screen or template sources (`.xml`, `.ftl`, `.fancy`, `.groovy`, `.properties`, `.sql`), nothing that a link
leads out of this directory, a media type by extension, a weak `ETag` and 304, `Cache-Control` of a year for `*.min.*` and for
a request with a `v` parameter and an hour with revalidation for the rest. The host compresses text with gzip.

The binary carries a stub of this component, the files that `/rest`, `/Login`, `/status`, the error pages and the html
`/apps` need with the html render mode's style sheet, scripts and libraries (no fonts, icons, `/qapps` or web client
libraries), listed in [crates/moqui-embedded/webroot-files.txt](../../../../../../crates/moqui-embedded/webroot-files.txt):
it logs each one that differs at startup and writes them into a skeleton runtime
([Built-in runtime files](../../../../../../docs/Run-Deploy.md#built-in-runtime-files)); a binary built with `--embed
production` carries the whole component instead. When one of those pages, or
the html render mode, comes to use another file, add the file to that list.

## Moqui files

| Path | What |
|---|---|
| `css/moqui-html.css` | style sheet of the `html` mode (light and dark, responsive, print) |
| `js/moqui-html.js` | client of the `html` mode; `js/README.md` lists the data attributes |
| `js/login-water.js` | the `/Login` page's water background: a WebGL canvas behind the sign-in card; the form still posts with the script off |
| `js/*.js` (`MoquiLib.js`, `WebrootVue.qvt.js` and the rest) | client of the `qvt` mode and the `/qapps` shell (Vue 3.5, Quasar 2.35); `js/README.md` lists the files, [docs/ui/Qvt-Client.md](../../../../../../docs/ui/Qvt-Client.md) is the reference |
| `css/WebrootVue.qvt.css` | style sheet of the `qvt` shell and widgets: only what Quasar 2.35 has no prop for (tonal buttons, the div-table rules, the container-box accents, print) |
| `css/WebrootBookReader.css` | the book reader, loaded with `js/WebrootBookReader.js` |
| `css/WebrootMediaViews.css` | the grid of photos and covers and the viewer, loaded with `js/WebrootMediaViews.js` |
| `css/WebrootMediaPlayer.css` | the player's bar and queue, loaded with `js/WebrootMediaPlayer.js` |
| `css/WebrootVue.qvt.green-screen.css` | the Green Screen theme's look over that sheet (mono font, square corners, ASCII-style borders), from the tokens so any color scheme recolors it ([Qvt-Client](../../../../../../docs/ui/Qvt-Client.md#themes)) |
| `css/WebrootVue.qvt.{corporate,next-style,windows-style,kde-style,lab,paper,kiosk}.css` | the looks of the other framework themes (`WebrootQuasarThemesData.xml`), each scoped by its body class and drawn from the tokens ([Qvt-Client](../../../../../../docs/ui/Qvt-Client.md#themes)) |
| `css/font-barlow.css`, `css/font-orbitron.css`, `css/font-noto-sans.css` | the `@font-face` sheets of the Barlow, Orbitron and Noto Sans font options (`WebrootQuasarThemeData.xml`), over the fonts in `libs/`, linked only while a user or a scheme uses one |
| `images/`, `MoquiLogo100.png`, `favicon.ico` | logo and icon |
| `manifest.webmanifest`, `images/pwa-icon-*` | the `/qapps` web app's manifest and icons (the Moqui logo drawn at 192 and 512, a maskable 512 and an SVG) |
| `sw.js` | the PWA's service worker: caches only versioned shell assets, shows Web Push notifications; served uncached with `Service-Worker-Allowed: /` ([Qvt-Client](../../../../../../docs/ui/Qvt-Client.md#install-and-web-push)) |
| `WebPush.xml` | not a file but the `/WebPush` transitions: status, store and delete of the browser's push subscription |
| `ChatKeys.xml` | not a file but the `/ChatKeys` transitions: the browser's crypto device, its keys and to-device messages ([Chat keys](../../../../../../docs/interfaces/Chat-Keys.md)) |
| `Device.xml` | not a file but the `/Device` page: a shared device's browser enters its registration code there, with nobody signed in ([Shared devices](../../../../../../docs/security/Shared-Devices.md)) |
| `find.xml` | not a file but the `/find/rank` transition: ranks a page's sentences against a query for `js/MoquiFind.js` ([Semantic find](../../../../../../docs/ui/Semantic-Find.md)) |
| `ReAuth.xml` | not a file but the `/ReAuth` transitions: the recent sign-in check and the re-authentication of sensitive actions (`js/WebrootReAuth.js`, [Recent sign-in](../../../../../../docs/security/Recent-Auth.md)) |

The editable classic Moqui mark is [images/pwa-icon.svg](images/pwa-icon.svg). From the repository root run
`python3 scripts/export-logo.py` with the project's Tauri CLI and Python Pillow (12.1.1 for these exports) to regenerate the web assets,
desktop PNG/ICO/ICNS and Android launcher resources. Ordinary icons use transparency, including the web push
badge and Android notification silhouette. The maskable web and Apple touch exports use a navy background so
launchers can crop the tile around the mark.

## Built browser libraries (`libs/`)

`./moq build-js` installs the locked npm projects and verifies the generated assets. `libs/MANIFEST.json` records file
hashes, licenses and package integrity. `libs/NOTICES.md` contains the notices. Update dependencies with
`./moq update-js <package> <version>`, review the manifest, notices and license review, then run `./moq verify-js`.

| Library | Version | Paths under `/libs/` | Loaded by |
|---|---|---|---|
| Font Awesome | 4.7.0 | `fontawesome/css/font-awesome.min.css`, `fontawesome/fonts/fontawesome-webfont.{woff2,woff,ttf,eot,svg}` | `html` mode theme (every page); `qvt` shell |
| Tom Select | 2.6.2 | `tom-select/tom-select.complete.min.js`, `tom-select/tom-select.css` | `html` mode, lazy, `footer_scripts` |
| SortableJS | 1.15.7 | `sortablejs/Sortable.min.js` | `html` mode column picker, lazy |
| Tabulator | 6.7.0 | `tabulator/tabulator.min.js`, `tabulator/tabulator.min.css`, global `Tabulator`; themed by `css/DataGrid.css` | Lazy, the data grid of Tools › Data (plans/archive/Tools-Database.md §9) |
| Vue (full, with the template compiler) | 3.5.46 | `vue/vue.global.prod.js`, global `Vue` | `qvt` pages with server-merged output or a merged fragment (needs `unsafe-eval`) |
| Vue (runtime only) | 3.5.46 | `vue/vue.runtime.global.prod.js`, global `Vue` | `qvt` pages whose output is entirely server-static (render functions compiled on the server, no `unsafe-eval`) |
| `@vue/compiler-dom` Node build, one bundle for QuickJS | 3.5.46 | `vue/compiler-dom.cjs.js`, global `VueCompilerDOM`, `VERSION` beside it | Server only (read by the host, never linked from a page) |
| Quasar | 2.35.5 | `quasar/quasar.umd.prod.js`, `quasar/quasar.prod.css`, `quasar/lang/{en-US,de,es,fr,it,pt-BR,ja,zh-CN,ru,nl}.umd.prod.js`, `quasar/icon-set/material-symbols-outlined.umd.prod.js`, global `Quasar` | `qvt` pages. The language pack is chosen from the user locale; the icon set is Quasar's own icons as Material Symbols. |
| Material Icons | 1.13.14 | `material-icons/material-icons.css` and `.woff2`, `.woff` beside it | `qvt` pages (icon names without a prefix: `menu`, `add`) |
| Material Symbols Outlined | 0.49.0 (npm `@material-symbols/font-400`) | `material-symbols/outlined.css`, `material-symbols/material-symbols-outlined.woff2` (weight 400, 0.5 MB) | `qvt` pages (the `sym_o_*` names and Quasar's icon set) |
| Atkinson Hyperlegible Next and Mono | 5.3.0 (npm `@fontsource-variable/atkinson-hyperlegible-{next,mono}`) | `atkinson-{next,mono}/atkinson-hyperlegible-{next,mono}-{latin,latin-ext}-wght-{normal,italic}.woff2` (variable, 170 KB in all) | `qvt` pages: the default text and code fonts, `@font-face` in `css/WebrootVue.qvt.css` |
| Orbitron | 5.3.0 (npm `@fontsource-variable/orbitron`) | `orbitron/orbitron-latin-wght-normal.woff2` (variable, 12 KB) | the ORBITRON font option (the Lab theme's headings), `css/font-orbitron.css` |
| Barlow | 5.3.0 (npm `@fontsource/barlow`) | `barlow/barlow-{latin,latin-ext}-{400,500,600,700}-normal.woff2`, `barlow-{latin,latin-ext}-400-italic.woff2` (200 KB in all) | the BARLOW font option (the Lab theme's text), `css/font-barlow.css` |
| Chart.js | 4.5.1 | `chartjs/chart.umd.min.js`, global `Chart` | Lazy, Assist and chart widgets; the Marble ledger charts |
| Mermaid | 12.3.0 | `mermaid/mermaid.min.js`, global `mermaid` | Lazy, Assist. `mermaid.init` no longer exists in 11, call `mermaid.run`. |
| Marked | 18.1.1 | `marked/marked.umd.min.js`, global `marked` | Assist panel, markdown textarea |
| DOMPurify | 3.5.1 | `dompurify/purify.min.js`, global `DOMPurify` | Assist panel |
| highlight.js | 11.12.0 | `highlightjs/highlight.min.js` (core and 15 languages), `highlightjs/styles/github-dark.min.css`, `highlightjs/styles/github.min.css`, global `hljs` | Assist panel |
| Tiptap, with ProseMirror and Yjs (one esbuild bundle; `refresh.mjs` lists the packages and the exports) | 3.35.0 | `tiptap/tiptap.min.js` (587 KB, 187 KB gzipped), global `Tiptap` | Lazy, once a page's first `m-rich-text` or `m-coedit` mounts |
| OpenLayers, with ol-mapbox-style, ol-pmtiles and pmtiles, and in a lazy part geotiff.js and proj4 (one esbuild ES module build split into chunks; `refresh.mjs` lists the packages, the exports and the reviewed hosts) | 10.11.0, 13.9.0, 2.0.2, 4.5.0; geotiff 3.1.0-beta.0, proj4 2.22.0 | `openlayers/ol-map-<hash>.min.js` and its chunks (711 KB, 207 KB gzipped), `openlayers/ol-raster-<hash>.min.js` and its chunks (256 KB, 84 KB gzipped), `openlayers/ol-tiff-decoder-<hash>.min.js` (a module worker) and the decoder chunks, every file named by its hash; `openlayers/ol-map.json` names the entries; `openlayers/ol.css`; m-map sets the global `MoquiOl` | Lazy, `m-map` (`js/WebrootMap.js`, `moqui.map.loadOpenLayers`) reads `ol-map.json` (revalidated) and imports the main entry when the first map mounts, and the raster entry only for a COG layer or a registered projection (plans/archive/Maps.md §3.2, P4c) |
| Noto Sans, the map label fonts | 5.3.0 (npm `@fontsource/noto-sans`) | `mapfonts/noto-sans/{400,400-italic,500,700}.css` and `mapfonts/noto-sans/files/*.woff2` (every subset, 0.7 MB), in the Fontsource layout | `m-map`, as ol-mapbox-style's webfonts template `/libs/mapfonts/{font-family}/{fontweight}{-fontstyle}.css`: only the faces and subsets a map draws |
| Protomaps basemap styles and sprites (the styles generated from `@protomaps/basemaps` at build time; the sprites of protomaps/basemaps-assets, committed under `build/libs/assets/protomaps-sprites-v4`) | 5.7.2 | `protomaps/light.json`, `protomaps/dark.json`, `protomaps/sprites/v4/{light,dark}{,@2x}.{json,png}` | `m-map`, for a registered PMTiles archive of the local Protomaps profile (`LOCAL_PROTOMAPS`; docs/tools/Maps.md Archives) |
| xterm.js, with `@xterm/addon-fit` | 6.0.0, 0.11.0 | `xterm/xterm.js`, `xterm/xterm.css`, `xterm/addon-fit.js`, globals `Terminal` and `FitAddon` | Lazy, the Terminal screen (`apps/Terminal.qvue`, the browser terminal on `/termws`) |
| matrix-sdk-crypto-wasm | 19.0.1 | `matrix-sdk-crypto/index.mjs`, `pkg/matrix_sdk_crypto_wasm_bg.js` and `.wasm` (7.8 MB; its crates in `licenses/matrix-sdk-crypto-wasm-19.0.1-crates.txt`) | `js/WebrootCrypto.js`, by a dynamic import only when a crypto device is needed ([Chat keys](../../../../../../docs/interfaces/Chat-Keys.md)) |

The `html` mode theme (`WebrootThemeData.xml`) links Font Awesome, the style sheet and `moqui-html.js`. A widget that needs Tom Select or
SortableJS adds its paths to `footer_scripts` and `footer_stylesheets`, which `Footer.html.fancy` writes. A fragment that
a page loads later has no footer, so the client loads the library itself the first time it needs it.

The `/qapps` shell loads `vue/vue.global.prod.js` (the compiler build, because server-merged `qvt` is compiled in the browser), `quasar/quasar.umd.prod.js`, the
language pack that matches the user locale, the Material Symbols icon set, `MoquiLib.js`, `MoquiL10n.js` and `WebrootVue.qvt.js`, in that order, with the Font
Awesome, Material Symbols, Material Icons, Quasar and `WebrootVue.qvt.css` style sheets of the `DEFAULT_QUASAR` theme (`data/WebrootQuasarThemeData.xml`; the
icon fonts come before Quasar, whose icon rules set their size). Chart.js, Mermaid, Marked, DOMPurify and Tiptap
are loaded by the component that needs them, from the paths in the table.

A screen marked `server-static` for `qvt` is sent as a script (`X-Moqui-Qvt: static-template`) that registers a compiled render function in
`moqui.qvtStatic[path]`, and the client loads it with a script element, so the page needs no `unsafe-eval` for it. The runtime build of Vue
is for a page whose every qvt response is of that kind, but the `m-*` components and the shell root still have string templates that only the
compiler build compiles, so `moqui_conf__webapp_list__webapp__WEBROOT__qvt_static_only=true` (which loads `vue.runtime.global.prod.js` and says `build: "runtime"` in the settings) waits
for those templates to be precompiled. `/qapps` loads the compiler build by default.

Not vendored: jQuery, Bootstrap, Moment, CKEditor, SimpleMDE, Select2, Selectivity, jsTree, http-vue-loader, RSVP, Vue 2, Quasar 1.
