# Part C2: UI layer (screen technique) and PASS

Checkout: /home/claude/moqui/mr-moqui at 0295f52. Paths are relative to `runtime/components/` unless they start with `docs/`,
`crates/` or `plans/`. Counts come from scripts in /home/claude/scripts (`c2_*.py`) over the screens, templates and `.qvue`
files of mr-boss, mr-marble, mr-pass, tools, basic-comms, webroot and dev-aide; each count says what it matched.

## 1. Summary

- **Status chips are the biggest copy in the UI layer.** 657 `render-mode` chip blocks in 453 files write the same
  `<q-chip … m-tonal text-${color}>` by hand. Each one has 2 to 4 per-mode twins, and 162 have no `html` twin, so the status
  drops out of html, csv and print output. Behind them are 66 hand-written status-to-color maps keyed by StatusItem ids
  (BOSS 49, Mantle 17), although the framework has `StatusItem.statusColor` and `get#StatusColors`. Some of the maps
  disagree with each other. One `display`-level chip widget, with Mantle seeding the colors, removes both copies (C2-1, C2-2).
- **Hand-built Quasar markup with empty terminal twins** (201 blocks in 40 files, mostly Commons Home, the Today and
  Notifications panels, ContactRecord and basic-comms' mail account screens) splices `<q-list>`, `<q-item>`, `<q-card>`,
  `<q-banner>` and `<q-btn @click>` around widgets. In the terminal, the grouping, icons and actions are lost (C2-3).
- **Client components built more than once:** the drive file picker (4 clients, 3 server sides) (C2-5), the location-share
  sender (3 copies; BOSS's copy handles fewer server statuses) (C2-6), upload with progress (3 copies) and 20+ raw
  `fetch` calls that skip `moqui.request`'s token, offline and preview handling (C2-7). Small client helpers are copied
  too: `t`, day arithmetic and byte sizes (C2-8).
- **Two invoice prints:** Projects builds its own invoice HTML, while Mantle's `get#InvoiceOutput` renders the same invoice
  for Accounting and for the PDF that Projects itself emails. A client can therefore get a printed page that differs from
  the PDF (C2-10).
- **PASS computes nothing that Mantle or BOSS already computes.** Its cart, checkout, billing and support pages go through
  the Facade to Mantle. What PASS duplicates is rendering technique: about 960 lines of HTML built by string
  concatenation in screen JS, 210 hand-written inputs, 7 own HTML escapers, and its own messages across redirects
  (about 20 session keys). This runs beside 29 PASS screens that already use the framework's html-mode forms (C2-13, C2-14).
- **Fine:** chatter, record files, whiteboards and code editors reuse framework pieces. No screen in scope builds its own
  date picker. The `.qvue` and `*Tui.xml` twins share their transitions and services.

## 2. Findings

| ID | Kind | What | Evidence | Proposal | Size | Risk or behavior difference |
|---|---|---|---|---|---|---|
| C2-1 | copy | Status chip written by hand in each list cell: 657 qvt chip blocks (BOSS 558, tools 93, basic-comms 3, dev-aide 3) in 453 files, 50 shapes | addon/mr-boss/screen/Warehouse/Transfers/Move.xml:259-267; addon/mr-boss/screen/Projects/Home.xml:405; addon/mr-boss/screen/Projects/Projects/ReleaseDetail.xml:296; docs/dev/Practices-App-Dev.md:519 (prescribes it) | Add a framework chip: `display` with a color attribute (`color="${statusColor}"`) or a `status` element taking the status id (colors from `get#StatusColors`). It renders q-chip in qvt, a toned text node in tui, and plain text in html, csv, text and print. Then change the practice text | L (mechanical) | 162 chips have no html twin, so html, csv and print show nothing. The tui twin drops the color because the tui Text node has no tone |
| C2-2 | bypass | 66 status-to-color maps keyed by StatusItem ids (BOSS 49, Mantle 17) beside `StatusItem.statusColor` and `get#StatusColors` (11 callers, all BOSS Projects and Commons); Mantle seeds no `statusColor` | addon/mr-boss/service/ironstone/accounting/Receivables.js:11-23; addon/mr-boss/service/ironstone/purchasing/Bills.js:35-41; addon/mr-boss/service/ironstone/accounting/Payables.js:7-16; addon/mr-boss/service/ironstone/warehouse/Picking.js:23-37; base/framework/entity/BasicEntities.xml:414-418; base/framework/service/org/moqui/ui/StatusServices.xml:24-60 | Seed `statusColor` on Mantle's StatusItems, delete the maps, and read colors through `get#StatusColors` (or through the C2-1 widget) | M | The copies disagree: InvoiceReceived is grey-7 in Receivables and warning in Bills and Payables; InvoiceCancelled is negative in Receivables and Payables and grey-8 in Bills; WeInProgress is info in Picking and primary from `get#StatusColors` |
| C2-3 | bypass | Lists, cards, banners and buttons spliced from qvt markup around widgets, with empty `tui` twins: 201 empty-twin blocks in 40 files | addon/mr-boss/screen/Commons/Home.xml:172-211, 195-197, 306-318; addon/mr-boss/screen/Commons/Panel/Notifications.xml:184-246; addon/mr-boss/template/ContactRecord.xml:391-398; base/basic-comms/screen/BasicComms/Home.xml:57-133; addon/mr-boss/screen/Projects/Home.xml:503-506 | Use what exists: `nav-card` in a `dashboard` (card grid), `container-box type=` (banner), `link link-type="hidden-form-link"` (row open), `form-list skip-header` (lists). Add `list`/`list-item` (icon, title link, caption, side actions), an `icon` attribute on `label`, and a quick-create `link` (`quick-create="kind"`) | M | The terminal shows loose labels without grouping or icons, and has no Open Today, no quick-create buttons and no Caught up row. 57 `sri.getRenderMode()` branches in BOSS patch single rows instead |
| C2-4 | bypass (framework gap) | AcceptInvitation writes three forms as `<m-form>` markup because a `form-single` transition URL is built from the screen tree root under a token route | addon/mr-boss/screen/AcceptInvitation.xml:27-29 (the reason), 100, 118-123, 137-139 | Let `form-single` post to a plain URL (`transition-url` with url-type plain), then use form-single | S | The forms are absent in tui and html. On this browser-only public page that matters little, but the gap forces markup forms elsewhere too |
| C2-5 | duplicate | Drive file picker: 4 client copies and 3 server copies | Client: addon/mr-boss/screen/Shared/RecordFiles.qvue:158-182, 344-365; base/basic-comms/screen/BasicComms/Inbox/Compose.qvue:935-955; base/basic-comms/screen/BasicComms/Inbox/Mail.qvue:2060-2069; base/tools/screen/Maps/Browse.qvue:1037-1051. Server: addon/mr-boss/template/FilePickerTransitions.xml; base/basic-comms/template/FilePickerTransitions.xml; base/tools/screen/Maps/Browse.xml:385-413 | Add one `m-drive-picker` client component, move `FilePickerServices` and its transitions template into the framework beside `FileServices`, and delete BOSS's template | M | BOSS's server side answers no `hasDrive` or `canWrite`, takes recent files from `DriveServices.find#FileRows`, and runs without `requireNewTransaction`. tools (base) calls basic-comms services |
| C2-6 | duplicate | Location-share sender (watchPosition, then `report#Position` on an interval, then handling of statuses) written 3 times | base/webroot/screen/webroot/js/WebrootChat.js:2942-3010 (`chat.live.makeSender`); base/tools/screen/Maps/Browse.qvue:1531-1760; addon/mr-boss/screen/Maintenance/WorkOrders/ShareLocation.qvue:226-269 | Expose one framework sender (`moqui.location.sender`, built from `makeSender`, which already takes a test env) and use it in Browse and ShareLocation | M | ShareLocation handles only 429, 410, 404 and OTHER_DEVICE (lines 267-268). It ignores CLOCK_AHEAD and BEFORE_SHARE, so a device whose clock is ahead keeps sending refused positions, and it ignores AUDIENCE_CHANGED |
| C2-7 | bypass | Raw `fetch` or XHR where `moqui.request` would do: PASS islands 13, BOSS 5, webroot modules that re-add CSRF and token refresh 5, tools 1 | addon/mr-pass/screen/Shop/Cart.qvue:107, 138; Shop/Purchase.qvue:82-115; Forum/Compose.qvue:472, 622; Forum/Topics/TopicDetail.qvue:252, 294, 388; addon/mr-boss/screen/RequestIntake.qvue:149; PublicShare.qvue:288; Commons/Files.qvue:1828; Maintenance/WorkOrders/ShareLocation.qvue:138; base/webroot/screen/webroot/js/WebrootTerminal.js:243-249; WebrootCrypto.js:138-143; MoquiFind.js:184-186; WebrootVue.qvt.js:3266; base/tools/screen/Tools/Sql.qvue:484 | Add `onUploadProgress` (an XHR path) and `responseType: 'blob'` to `moqui.request` (MoquiLib.js:596), then replace the copies. `keepalive` is already supported (MoquiLib.js:611-613) | M | The copies skip `noteAnswer` (offline mark), the page trace header and the preview and aide headers. PASS reads the token from three places (a JSON `formToken`, a non-standard `moquiSessionToken` response header, `moqui.sessionToken`) although MoquiLib is loaded on those pages. WebrootVue.qvt.js:3266 reads `$root.moquiSessionToken`, not `moqui.sessionToken` |
| C2-8 | copy | Client helpers copied into `.qvue` files: the `t` localize wrapper (42 files); wall-clock day arithmetic (4 BOSS files, 2 variants of `dayNum`); a byte-size formatter (about 13) | addon/mr-boss/screen/Commons/Calendar.qvue:526-530; Commons/Calendar/Schedules.qvue:170-174; Projects/WorkItems/Timeline.qvue:452-456; Projects/Resources/TeamPlanner.qvue:261-264; Commons/Files.qvue:1988; base/basic-comms/screen/BasicComms/Chat.qvue:455; base/tools/screen/Tools/Home.xml:77 | `moqui.t`, `moqui.days` (from `moqui.listViews`, WebrootVue.qvt.js:7514), `moqui.l10n.formatBytes` and `ec.l10n.formatBytes` | S | `dayNum` uses `Date.UTC` in Calendar and `Date.parse` in Timeline. They give the same result for valid input, and are not checked for bad input |
| C2-9 | wrong layer | Quasar HTML built as strings in screen actions and fed to qvt texts that hold only `${xxxHtml}`: 91 `*Html =` assignments in BOSS, 66 such qvt texts | addon/mr-boss/screen/Projects/Projects/ReleaseDetail.xml:147, 204; MilestoneDetail.xml:173, 217, 251; Commons/Calendar/EventDetail.xml:360, 437, 457; Shared/WorkItemDetail.xml:1019 | Use widgets: `field-row` of `display` (fact rows), the C2-1 chip, `subscreens-menu` (tabs) | M | The escaping is manual (`WebUtilities.encodeHtml` in each string). The tui twin gets an `html` node, which the terminal shows as text |
| C2-10 | duplicate | Invoice print built twice: Projects' own `get#InvoicePrint` HTML string, and Mantle's `get#InvoiceOutput` (with a `projectBilling` mode) used by Accounting and by `send#Invoice` | addon/mr-boss/service/ironstone/projects/BillingServices.xml:738-792, 721-726; addon/mr-boss/screen/Projects/Billing/InvoicePrint.xml:26-37; addon/mr-boss/template/AccountingDocuments.xml:293-306; addon/mr-mantle/service/mantle/account/InvoiceServices.xml:4181-4191, 4395 | Print the Projects invoice through `get#InvoiceOutput`: add its time-detail section to Mantle's template, or to a template that `TemplateInvoicePrint` names, and delete `get#InvoicePrint` | M | The printed page from Projects (with time detail) differs from the PDF that the same Projects screen emails (Mantle's template, `projectBilling: true`) |
| C2-11 | wrong layer | Shared detail screens build per-app context in large screen scripts that branch on `appRoot`, with entity finds under `disableAuthz` | addon/mr-boss/screen/Shared/WorkItemDetail.xml:449-711 (24 appRoot tests, 13 service calls, e.g. RequestWorkEffort at 473); Shared/RequestDetail.xml:337-620 (13 tests; RequestItem and CaseProfile at 483, 502); Shared/SupplyPlanning.xml:47-110 (31); Shared/FacilityDetail.xml (25) | Per docs/dev/Practices-App-Dev.md:166, one `get#<Record>Context(appRoot)` service per record kind, or the app's shared-context service, returns the sections and tabs. Reads under disableAuthz move into that service | M | Behavior unchanged. Today a new mounting app edits the shared screen |
| C2-12 | copy | Dashboards computed in screen scripts, with helpers copied between them; 119 screen scripts over 40 lines (BOSS 47, tools 45, comms 9, marble 8, dev-aide 5, webroot 4, PASS 1) | base/tools/screen/System/Home.xml:40-384 and base/tools/screen/Tools/Home.xml:73-257 (same `L`, `number`, `DASH`, `bytes` at 41-48 and 74-80); base/tools/screen/System/EdgeNode/Status.xml:80-274 | Move each dashboard's figures into a framework service (as `get#StatusBar` does) and keep the screen to widgets | S | None |
| C2-13 | bypass | PASS renders HTML by hand beside framework html-mode screens: about 960 lines of string concatenation in 15 screen JS modules, 210 hand-written `<input>`, 46 manual `moquiSessionToken` fields, 7 own HTML escapers, and the cart totals block written twice | addon/mr-pass/screen/Shop/ShopCart.js:22, 408-440; Shop/ShopCheckout.js:25, 478-505; Shop/ShopAccount.js:21; Shop/ShopTheme.js:176; Smithy/Smithy.js:38; Smithy/SmithyDiff.js:7; Account/Hub.js:11; Support/NewCustomerCase.html.fancy; compare Forum/Settings/Policies.xml:31 (form-single) and Shared/View.js:1999 (`WebUtilities.encodeHtml`) | Plain forms and lists (Support, Supplier, Sales, Marketing, Account, Smithy forms) become `form-single` and `form-list` in html mode, as 29 PASS screens already are. Remaining markup moves into `.html.fancy` (escapes at render). Keep the theme engine for the storefront. Delete the escapers in favor of `encodeHtml` | L | Security depends on each escaper copy (mr-pass docs/ASVS-Matrix.md:29-30 lists them). The cart and checkout totals differ on purpose or by drift: "Shipping cost" and "Estimated total" vs "Delivery charge" and "Total" |
| C2-14 | bypass | PASS carries notices, errors and refused form values across redirects in about 20 per-app session keys with 9 `take*` helpers; the framework's `ec.web.savedMessages`, `savedErrors` and `errorParameters` are not used anywhere in PASS | addon/mr-pass/screen/Support/Support.js:16-53; Sales/Sales.js:15; Marketing/Marketing.js:22; Shop/ShopCart.js:77; Shop/ShopCheckout.js:125; Shop/ShopAccount.js:55; Smithy/Smithy.js:84; docs/dev/JS-Screen-Scripts.md:162-164 | Answer posts with transition responses and `ec.message`, so the framework saves and shows them. At least, one flash helper in Shared/Portal.js | M | PASS redirects with `ec.web.response.sendRedirect` (Support.js:53), so the framework's save does not run. The keys and their life differ per app |

## 3. Details

**C2-1 and C2-2, status chips and colors.** The practice (Practices-App-Dev.md:519) prescribes the chip as a qvt text and a
`tui` text, and BOSS follows it 558 times. The most common shape, `<q-chip dense square class="q-ma-none m-tonal
text-${}">${}</q-chip>`, appears 462 times. Writing the chip by hand has three effects:

- 446 chips also carry an `html` twin, and 162 carry none. Under the render-mode rule (docs/dev/JS-Templates-Macros.md:360-362), a
  mode without a text writes nothing, so those statuses are blank in the html app, csv exports and prints.
- The tui twin is `{t:"text", style:"strong"}`. The tui `Text` node has only `style`
  (crates/moqui-tui/src/model.rs:404-410), and `text_look` maps no color (crates/moqui-tui/src/ui/draw.rs:863-875), so the
  terminal shows every status in the same color. Yet `Role::of_type` already maps the same color names
  (crates/moqui-tui/src/theme.rs:77-87).
- The color comes from per-module maps. The framework documents `StatusItem.statusColor` for this purpose
  (BasicEntities.xml:414-418) and guesses a color from the status words when it is empty (StatusServices.xml:37-50). No
  Mantle seed sets it; only framework data does (53 rows).

Proposal: one chip widget that renders in every mode and takes either a color or a status id. Mantle seeds `statusColor` for
its statuses, and the BOSS and Mantle maps go. The Mantle maps (Recruiting.js:57, Offers.js:51, ReturnPolicies.js:1442 and
others) are also presentation computed in the logic layer.

**C2-3, markup splices.** Commons Home's setup list (Home.xml:172-191) opens `<q-list>`, `<q-item>` and
`<q-item-section avatar>` with an icon, then a label wrapped in `<m-link>`, a caption, and two `hidden-form-link` buttons.
Each splice has `<text type="tui">[]</text>`. The Today strip (Home.xml:204-217) is a card grid of icon, title link, time
and source, which is a `nav-card` (xsd mr-xml-screen.xsd:1811-1850) plus a second caption line and an icon tone. Five
quick-create buttons (Home.xml:306-318) call `$root.openQuickCreate` and do nothing in the terminal. Projects Home
(503-506) gives a terminal link for only the first of its two buttons. ContactRecord shows one banner as a `q-banner` with
no tui text at all (391-398), and the next banner in the same file as `container-box type="warning"`. basic-comms' mail
account screens use the same list splices (Settings/MailAccounts/Account.xml 11 blocks, Add/Test.xml 10, Add/Connect.xml 8).

| Pattern | Blocks (open) | Where | Widget |
|---|---|---|---|
| List item: icon, title, caption, side actions | 27 open + 69 closing splices | BOSS 19, comms 8 | add `list-item`; or `form-list skip-header` |
| Card grid | 4 | BOSS | `nav-card` in `dashboard` (add a caption and tone) |
| Banner with icon | 7 | BOSS 2, tools 1, comms 4 | `container-box type=` (add a banner style) |
| Button with click handler | 15 | BOSS 11, comms 4 | `link` with a quick-create or tray target (add) |
| Icon beside text | 21 (13 empty) | BOSS | `icon` on `label` (add) |
| Badge count | 6 | BOSS | `label` with style; tui twins exist |
| Avatar | 13 | BOSS | no XSD element (`m-avatar` exists); add one |

**C2-5, file picker.** Each client copy keeps its own `picker` state (drives, crumbs, rows, chosen) and dialog markup,
for example RecordFiles.qvue:158-182 and 344-365. All four call the same three transitions by name, so one component with a
transition base would serve them. On the server, mr-boss/template/FilePickerTransitions.xml and
basic-comms/template/FilePickerTransitions.xml have the same 46 lines and the same three transitions. The BOSS template
calls `ironstone.commons.DriveServices` and the basic-comms template calls `org.moqui.comms.FilePickerServices`.
Maps/Browse.xml writes a third copy inline. Since `FileServices` is the framework's, the picker services belong beside it.

**C2-6, location sender.** `chat.live.makeSender` (WebrootChat.js:2942-2960) documents the full status set and takes an env for
tests. Browse.qvue:1704-1760 handles the same statuses again. ShareLocation.qvue:260-269 handles a subset. Sharing one
sender fixes ShareLocation's missing CLOCK_AHEAD, BEFORE_SHARE and AUDIENCE_CHANGED handling.

**C2-7, requests.** `moqui.request` (MoquiLib.js:594-646) adds the CSRF header, the page trace, the preview and aide
headers, records offline answers and takes a refreshed token. The copies listed do each of these only partly:

- The three BOSS uploads use XHR only to get upload progress (RequestIntake.qvue:152, PublicShare.qvue:292,
  Files.qvue:1832). Only Files reads back the refreshed token, and RequestIntake sends no CSRF header.
- ShareLocation.qvue:138 needs only `keepalive`, which `moqui.request` already supports.
- The PASS islands run on pages that load MoquiLib (mr-pass screen/Shared/Compose.html.fancy).

Justified raw fetches, left alone: streams (WebrootAssist.js:2344), Range reads (WebrootMap.js:526), cross-origin tiles
and WFS (WebrootMap.js:1343-1416), the service worker (sw.js), integrity-checked vault code (vault/VaultClient.js:72), a
guest call's credential post (WebrootCall.js:4824), and the no-Vue polling script of the PASS checkout page
(ShopCheckout.js:889).

**C2-9, HTML strings in actions.** For example, ReleaseDetail.xml:147 builds a `factsHtml` row of `<div class="row">` with chips
and spans, and the widget at 204 writes it whole. MilestoneDetail.xml:217 later edits that HTML with a regex to add a chip.
These are field rows and chips that widgets express. Services that return content HTML (mail quotes in
ComposeServices.xml:199-311, chatter bodies) are not counted here.

**C2-10, invoice print.** Accounting's InvoicePrint includes `DocumentPrint` (AccountingDocuments.xml:293-306), which calls
`mantle.account.InvoiceServices.get#InvoiceOutput`. That service already knows a `projectBilling` mode
(InvoiceServices.xml:4182-4186) and is what `send#Invoice` freezes as the PDF (4395). Projects calls `send#Invoice` with
`projectBilling:true` (BillingServices.xml:721-726) but prints with its own `get#InvoicePrint` (738-792), which escapes by
hand and adds time detail. The two documents for the same invoice differ. The other Projects prints (EstimatePrint.xml:33,
StatusReport.xml:33, SprintReport, TimesheetPrint) also build print HTML in scripts. Each is the only print of its record,
so they are noted, not counted as duplicates.

**C2-11, shared screens.** WorkItemDetail.xml's actions set `projects`, `mfgTask`, `mntTask`, `csTask`, `pplTask` and
`salTask` from `appRoot` (lines 450-497). Each branch then calls that app's context services and reads entities with
`disableAuthz`. RequestDetail.xml:337-620 does the same for Projects, Manufacturing, Maintenance, Commerce, People and
Sales. The practice is for the mounting app's context to add tabs and filters through its shared-context service
(Practices-App-Dev.md:166-168). Today the knowledge of every mounting app lives in the shared screen.

**C2-13, PASS rendering.** The Shop cart page is `Cart.html.fancy`, whose body is `${raw(shopPage.cartHtml)}`. That HTML is
built in ShopCart.js by concatenation (for example 408-440 for the totals), with its own `escapeText` (22-34).
ShopCheckout.js writes the same totals list again (478-505) with its own `esc` (25-34). By line count of HTML string
pieces: ShopAccount.js 154, ShopCheckout.js 150, SmithyReview.js 83, SmithyPipelines.js 80, ShopCart.js 69,
ShopSubscriptions.js 68. The same component already uses html-mode `form-single` (Forum/Settings/Policies.xml:31, 29
screens with form widgets), which writes the CSRF field and escapes values itself. Also, Shared/View.js defines 99 `form()`
descriptors that the screens then match with `view.forms.some(...)` conditions (Policies.xml:26), a second form model.
The storefront's theme engine (`.html.fancy-locked`, design-shop.md:1220) is a deliberate separate renderer and is not
counted.

**C2-14, PASS flash.** Each app module keeps `pass<App>Notice`, `pass<App>Error` and sometimes `pass<App>Form` in the session,
reads them once with its own `take()` (Support.js:16-36), and redirects by hand (Support.js:53, 63, 76). The framework
already saves `ec.message` and the refused parameters across a transition's redirect (JS-Screen-Scripts.md:162-164). The
Support form refill (`passSupportForm`, Support.js:25-32) is what `errorParameters` gives.

## 4. Checked and not redundant

- **PASS cart, checkout, billing and support compute in Mantle.** Cart operations map to
  `mantle.order.ShopCartServices` (mr-pass service/pass/Schema.js:1324-1362), checkout to Mantle operations (ShopCheckout.js
  calls only `getCheckout`, `selectDelivery`, `submitCheckout` and similar), invoices to `mantle.account.PortalServices`
  (Schema.js:963-975), and support to Facade operations (Support/*.xml). The invoice balance comes from the same Mantle
  `lib.totals` in the portal (mr-mantle service/mantle/account/Portal.js:65) and in BOSS Receivables (Receivables.js:87).
  The only arithmetic in PASS is a sign test on the discount for a label (ShopCart.js:415, ShopCheckout.js:483).
- **Chatter:** the framework `<chatter>` loads the app's Shared/Chatter screen. Marble mounts BOSS's through
  `transition-include` (addon/mr-boss/screen/marble/Chatter.xml). Record files follow the same pattern (marble/RecordFiles.xml).
- **Whiteboards:** dev-aide Boards/Board.qvue and basic-comms Boards/Board.qvue both use `m-whiteboard`.
- **Code editors:** System/Conf/Edit.qvue, Tools/Sql.qvue and PASS Smithy/Islands/Editor.qvue use `m-code`.
  (Commerce/Website/TemplateEditor.qvue uses `m-text-area` for template text; `m-code` would add highlighting, which is
  minor.)
- **Date pickers:** no `q-date` in any screen in scope; date fields use `m-date-time`.
- **Calendars and boards:** BOSS Commons/Calendar.qvue is a full calendar app (rail, drag, recurrence, zones), which §6
  allows beyond `view-calendar`. Gallery Calendar.qvue and Board.qvue are the documented patterns. Only the day helpers are
  copied (C2-8).
- **`.qvue` and `*Tui.xml` twins** (48 `*Tui.xml`, 39 `.tui.json`): sanctioned by Practices-App-Dev §6. MyTime and its twin
  call the same transitions and services (Projects/Time/MyTime.xml:30-106).
- **PASS Forum:** 33 screens share Shared/Page.html.fancy and Shared/View.js. That is reuse.
- **Marble beside BOSS:** two complete UIs over Mantle by product decision (mr-marble README).
- **Status bar:** `status-bar` already reads `get#StatusColors` (StatusServices.xml:112). Only the chips bypass it.

## 5. Covered by the data model review

- Record files and drive storage (DbResource or RecordContent behind Files and RecordFiles): M1.
- Chatter notes stored as communication events: M2.
- Record links that chatter and calendar cards render: M3.
- Status flows behind the status bars (not their colors): M9.
- Location-share tokens and shares as framework shares: M8.

## 6. Not checked

- The 750 BOSS qvt blocks were classified by script by their tags. Only the files cited were read.
- Search boxes, maps beyond the location sender, and emoji and sticker pickers across `.qvue` files.
- The logic of the large tui twins (dev-aide WorkspaceTui.xml, EditTui.xml; basic-comms ChatTui.xml) against their
  `.qvue`: whether each recomputes what the browser computes.
- Whether WebrootSpeech.js:168 (POST without a CSRF header) and RequestIntake.qvue:149 need CSRF on their routes.
- Marble's 1480 screen `entity-find`s: Simple Screens' classic style. Whether they should go through Mantle services is a
  logic-layer question (Part C1).
- mr-pass `theme/` and the storefront theme engine. PASS's Smithy forge pages beyond the escapers and HTML-string counts.
