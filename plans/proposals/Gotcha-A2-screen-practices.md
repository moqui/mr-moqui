# A2: Common practices in screen actions, transitions and structure

Part A2 of the gotcha review (Dec 14). Read at mr-moqui 8f4ff59, mr-boss 10e5445, mr-marble 89e9ce2, mr-pass 0ae3502.
Scope: screen and template XML under mr-moqui runtime/components, mr-boss, mr-marble, mr-pass. Counts come from XML parses with
lxml (scripts in /home/user/scripts/A2/: ignore_error.py, links.py, transitions.py, screens.py, messages.py), and they include
template/*.xml, so some are a little above the scan's screen-only figures. Paths are relative to /home/user/src.

## 1. Summary

- The "optional call" (`service-call ignore-error="true" transaction="force-new"`, then `ec.message.clearErrors()`) is 982 sites,
  96% reads (get 606, find 228, check 76, preview 35). It is needed because one leftover error blanks the section and stops
  every later service call. The framework's ignore-error clears errors but not validation errors, so 465 sites clear by hand.
  It cannot tell "not yours" from "the database failed", so a real fault shows as "Not available". Errors are logged.
  There are three spellings of the same probe. A framework `optional` mode should replace all three (A2-1, A2-2).
- Transition `<actions>` run after the transition's own service-call has failed. 39 `<message type="success">` show success
  after a failed write ("Access token revoked"), and 152 others are guarded by hand (A2-3).
- Transition `read-only` does seven jobs. Forgetting it on a reading transition that an anchor link opens gives a 400: 5 links
  found, among them the Ship screen's label PDF (A2-4).
- Smaller defaults: a required `default-response` that the runtime does not need (1,753 bare `type="none"`, A2-6), a terminal
  placeholder line that forces 231 empty tui twins (A2-7), delete links without danger styling (A2-8), `return error="true"`
  with no message that refuses nothing (A2-9), and the menu-image-type and always-use-full-path restatements (A2-10, A2-11).

## 2. Findings

| ID | Kind | What | Evidence | Proposal | Size | Risk |
|---|---|---|---|---|---|---|
| A2-1 | missing default | The "load this, and carry on if it fails" call: 982 `ignore-error` service-calls in screens and templates (BOSS 878), 955 with `force-new`, 465 followed by `clearErrors()`. It is also written as pushErrors/try/finally scripts (195 `pushErrors` in screens) and as `AdminCalls.read` (63). ignore-error leaves validation errors, wipes errors from before the call, and makes a refusal and a fault look the same | mr-moqui/runtime/components/base/framework/template/XmlActions.js:411-418; crates/moqui-core/src/script/host/message.rs:124-125; crates/moqui-core/src/service/call.rs:618-639; mr-boss/screen/Commons.xml:33-35; mr-boss/screen/Shared/OrderDetail.xml:163-182; mr-moqui/docs/logic/Services.md:79-100; mr-moqui/docs/dev/JS-Framework-Services.md:534 | `<service-call optional="true" failure-field="x">`: own transaction when one is in place, push and pop errors, clear the call's errors and validation errors, put a refusal's reason in `x`, and log it at info. On a fault (`ec.message.hasFault`), log at error with the trace id and add one page warning ("Part of this page could not be loaded"). Fix ignore-error's validation gap at the same time | M | Low. It is opt-in, and sites move one by one. The validation fix changes what 465 hand clears already do |
| A2-2 | default that bites | Any error left after a screen's actions replaces the section's widgets with the raw error text. While an error stands, every later service call is skipped with only a warn log. That is why calls are made optional and errors cleared defensively (761 `clearErrors` not right after an ignore-error call) | crates/moqui-core/src/screen/sri/sections.rs:578-583; crates/moqui-core/src/service/call.rs:720-723; mr-boss/template/FindDates.js:4-5 (relies on it); mr-moqui/docs/dev/Practices-App-Dev.md:396-399 | Show the section's `fail-widgets`, or a framework "not available" block that carries the error, in place of bare text. Make the skip of later calls visible (one page warning) instead of warn-only | M | Medium. Pages that now go blank would show their fail state instead |
| A2-3 | hidden behavior | Transition `<actions>` run after the transition's single `service-call` has failed, so a `<message type="success">` reports success on failure. 39 are unguarded (mr-moqui 24, BOSS 14, Marble 1), among them the dev template that seeds new screens. 152 guard with `!ec.message.hasError()`. 1,029 of the 1,253 messages in transitions are success | crates/moqui-core/src/screen/render.rs:2427-2434; mr-boss/screen/Commons/Settings/Account.xml:41-45; mr-boss/screen/Projects/Code/GitAccess.xml:30-32; mr-moqui/runtime/components/dev/template/kinds/dev-tool/screen/@Class@.xml:20-21; mr-moqui/runtime/components/dev/dev-aide/screen/DevAide/Tasks.xml:22-27; guard: mr-boss/screen/Commons/Files/DriveSettings.xml:55 | Generate `if (!ec.message.hasError())` around a non-error `<message>` of type success (XmlActions.js:653-655), or add `transition@success-message`. Then drop the 152 guards and fix the template | S | Low. A success line beside an error is never wanted |
| A2-4 | overload | `transition@read-only` is documented as "skip the insecure-parameter check", but it also sets authz view or update, skips the write gate and the cross-site check, makes `auto` links GET anchors, and decides a dynamic load's POST. It is implied when there are no actions. A reading transition without it that is opened by an anchor gets a 400. `method="get"` does not imply it | mr-moqui/runtime/components/base/framework/xsd/mr-xml-screen.xsd:417-420; crates/moqui-core/src/screen/definition.rs:468, 472; render.rs:2045-2047, 2079, 2473, 3114; urls.rs:609, 1109-1115; tree.rs:233; broken links: mr-boss/screen/Warehouse/Shipping/Ship.xml:36 (links 476, 630); mr-boss/screen/Commerce/Merchandising/Assortment.xml:48 (link 163); mr-boss/screen/Shared/SendingProfiles.xml:57 (link 149); mr-boss/screen/Commons/Files/DriveSettings.xml:60 (link 245) | Write all seven effects into the schema doc. Make `method="get"` imply `read-only="true"`: 391 of the 393 GET transitions already say so, and the other two (Chat.xml:971, DriveSettings.xml:60) are refused with URL parameters anyway. Add a lint for an anchor link to a transition that has actions and is not read-only | S | Low for the lint and the doc. The method rule changes the authz default of the two odd GETs |
| A2-5 | overload | `link-type` sets both the HTTP method (anchor GET or hidden-form POST) and the look (text or button). `auto` already picks GET for screens, plain URLs and read-only or redirect transitions, and the text look in lists. So about 1,700 of the 2,728 `anchor` sit in lists and restate auto. The other ~1,180 use `anchor` to get the text look outside a list | crates/moqui-core/src/screen/urls.rs:1109-1115; definition.rs:468; mr-moqui/runtime/components/base/framework/template/screen/ScreenQvt.js:1114-1115, 1150; links.py | Split the look from the method: `look="text\|button\|auto"`, with the method from the target. Keep the four link-type values as aliases. Lint the anchors that restate auto | S | Low |
| A2-6 | missing default | 1,753 transitions end in a bare `<default-response type="none"/>` (1,284 of them send their own answer). The schema requires the element, but the runtime treats a missing one as none | mr-xml-screen.xsd:376-379; crates/moqui-core/src/screen/definition.rs:480-483; render.rs:2622-2633 | Make `default-response` optional (minOccurs 0) and document that none is the default. Nothing else changes | S | None |
| A2-7 | missing default | A `render-mode` with no tui text draws a terminal line "render-mode has a browser-only part · o=Open in browser", while html and qvt draw nothing. The empty `<text type="tui">[]</text>` twins (231: BOSS 129, mr-moqui 91, Marble 11) are there to silence it. 82 render-modes outside PASS still show it | mr-moqui/runtime/components/base/framework/template/screen/ScreenTui.js:1920-1923; crates/moqui-tui/src/ui/draw.rs:832-842; ScreenSupport.js:646-649; mr-boss/screen/Commons/Home.xml:195-197 | Overlaps C2-3. Add `render-mode@tui="none\|placeholder"` (or treat markup-only fragments as none), and name the screen or a `title` in the placeholder, not the element | S | Low |
| A2-8 | missing default | The practice says ends and deletes use `btn-type="danger"` and a confirmation. Of 105 links and submits to same-file transitions whose service verb is delete, 62 have a confirmation but are not danger, and 8 have neither | mr-moqui/docs/dev/Practices-App-Dev.md:498; mr-moqui/runtime/components/base/tools/screen/System/Print/Printer/PrinterList.xml:95; .../System/Settings/Themes.xml:239; mr-marble/screen/MyAccount/User/ContactInfo.xml:72, 99 | `btn-type` default `auto`: danger when the target's authz action is delete (render.rs:2443-2450 already resolves it). Lint a delete with no confirmation | S | Low. Styling only |
| A2-9 | hidden behavior | `<return error="true"/>` with no message, or with `message=""`, adds no error. It is a plain return, so a refusal refuses nothing. `return@message` is never used without `error="true"` (274 of 274) | mr-moqui/runtime/components/base/framework/template/XmlActions.js:657-664; mr-marble/screen/SimpleScreens/SimpleReport/ViewReport.xml:29 | `error="true"` with no message adds a generic refusal ("This is not available to you"). Document that a message without error is an info message | S | Low |
| A2-10 | missing default | `menu-image-type="icon"` is on 571 screens, and every one has an icon name. The 25 screens with the default (url-screen) are Marble image paths that start with "/". An icon name under the default becomes a broken image URL | mr-moqui/crates/moqui-core/src/screen/menu.rs:55-64; mr-marble/screen/SimpleScreens/Party.xml (menu-image="/ssstatic/images/Parties.png") | Infer the type: no "/" and no "." means an icon. Keep the attribute as an override | S | Low |
| A2-11 | inconsistent | `subscreens@always-use-full-path` has no schema doc, and it carries down the path once a screen on it sets it. BOSS sets it on 16 app roots and restates it on 125 screens below them | mr-xml-screen.xsd:912; crates/moqui-core/src/screen/url.rs:338, 362-365, 538-540 | Document it, including that it carries down the path. Drop the 125 restatements, or keep them as a house style the docs name | S | None |

## 3. Details

**A2-1, the optional call.** These are the kinds at the 982 sites (lxml parse of screen and template XML):

| Kind | Count | Examples |
|---|---|---|
| Record or panel context for a detail screen, read by a get# service (sets recordFound, else "Not available") | 606 | OrderDetail.xml:163-182 |
| A list read by a find# service | 228 | |
| An access check that decides what to show | 76 | check#Record, get#Access; Counts.xml:43; Customer360.xml always-actions |
| A preview of a write | about 43 | preview# (35); start#Cycle, clone#Store and generate#MaintenanceWorkOrders with preview:true, at ReviewCycles.xml:103, StoreDetail.xml:92, PlanDetail.xml:59 |
| A best-effort write, one per row of a batch transition | 8 | Counts.xml:48; WarehouseCountParts.xml:195, 275; WarehouseInspectionParts.xml:109; MaintenanceChecklistParts.xml:60; ShipmentRates.xml:54 |

By where they sit: screen actions 895, section actions 45, always-actions 26, transitions 16. There are no best-effort
notifies or sends in screens. Those, such as notify#ProductPriceChange in mr-boss/service/Pricing.secas.xml:6-11, are in SECAs
and services, which are outside this part.

What the framework does:

1. A failure inside the service is recorded in the message facade and logged at error (call.rs:901-939). The generated
   code then logs `Ignoring error running service ...` at warn and calls `ec.message.clearErrors()` (XmlActions.js:411-418).
   So failures are logged, twice for a thrown one.
2. `hasError()` reads the error list only (host/message.rs:124-125). A call whose input fails validation adds validation
   errors only and returns an empty map (call.rs:618-639; validate.rs:86-92). So ignore-error does not clear them. They go
   to the page (render.rs:1598-1632, envelope_messages) and to the next page after a redirect (save_messages, render.rs:2934).
   In a transition they pick the error-response (render.rs:2555-2562). That explains the hand-written `clearErrors()` after
   465 calls. `clearErrors` clears both lists (context/message.rs:377-381).
3. Because it clears all errors, an ignore-error call also wipes errors that a script added before it. The documented probe
   (docs/logic/Services.md:79-100) and `AdminCalls.read` (framework/service/org/moqui/admin/AdminCalls.js:25-46) use
   push and pop errors to avoid that.
4. A refusal and a fault look the same: the out-map is null. A detail screen then shows "Not available" for a database
   error just as it does for a record the user may not see. The framework doc says so (JS-Framework-Services.md:534). The
   facade already tells the two apart (`hasFault`, host/message.rs:128). A batch transition loses the reason too.
   Counts.xml:55-58 and WarehouseCountParts.xml:200-207 show a guessed reason ("check the quantity ...") and then
   "Saved N counts", even when N is 0.
5. The framework's own authorization failure is not ignored. It is rethrown (host/service.rs:540-541; docs/logic/Services.md:72-77),
   so a check meant to hide a section fails the page if artifact authz refuses the service itself.
6. `force-new` matters only when a transaction is in place. A screen render begins none by default
   (mr-xml-screen.xsd:80; render.rs:1067-1069, 3055-3063), but a transition's always-actions run in its transaction
   (render.rs:2215-2221). The 934 force-new calls in screen and section actions cost nothing, and they protect a render made
   from inside a service. The three always-actions without it (mr-boss/screen/Maintenance.xml:71, Sales.xml:74,
   Marketing.xml:73) mark the transition rollback-only on failure, but they throw right after, so they are fine.
   Marketing clears errors there and Sales and Maintenance do not, which is harmless but inconsistent.
7. Hand-written probes vary. mr-boss/screen/Warehouse/Locations/Carriers.xml:72-81 shows `String(error.message)` of a caught
   exception to the user, which `AdminCalls.reasonOf` exists to prevent (AdminCalls.js:14-23).

Proposal: `optional="true"` on service-call, documented as the way to read what a page can do without.

- It begins a new transaction only when one is in place.
- It pushes errors before the call and pops them after.
- It clears the call's errors and validation errors.
- It sets `failure-field` to the refusal's reason, using `AdminCalls.reasonOf`, so no exception text reaches the user.
- On a refusal, including the framework's authz denial, it logs at info and leaves the field.
- On a fault, it keeps the error log and adds one page-level warning per request. The user then knows that part of the page
  failed, rather than reading "Not available".
- `ignore-error` keeps its meaning, with the validation gap fixed (`hasError() || validation errors`).
- Practices-App-Dev.md:396-399 then points to `optional`, and the 465 trailing `clearErrors()` and most pushErrors probes
  can go.

This overlaps C2-11 only in that OrderDetail's per-app branches are where many of these calls sit.

**A2-2, one error blanks the section.** render_single checks for errors after the actions. If there are any, it writes them
as bare text and skips the widgets (sections.rs:578-583). A required read that fails thus turns the screen into a line of
error text, so screens make nearly every read optional and set their own "not available" state. While an error stands,
`call.rs:720-723` skips every later service call with only `warn!("errors before the service ran, so it was not run")`.
BOSS relies on this (FindDates.js:4-5). A script that adds an error and goes on silently disables the rest of the page's
service calls. Rendering the section's `fail-widgets` (or a framework block with the message) would make the common case
need no workaround. A page warning when calls were skipped would make the second case visible.

**A2-3, success after failure.** `run_transition_steps` runs the single service only when there is no error, then runs
`<actions>` unconditionally (render.rs:2427-2434). That is deliberate, so actions can handle an error (comment at
render.rs:2406-2408, Java parity). But `<message type="success">` inside those actions is then added beside the error.
Both are saved for the next page. In BOSS, Account.xml:41-45 says "Access token revoked" after a failed
`revoke#UserAccessToken`. The dev-tool kind template (dev/template/kinds/dev-tool/screen/@Class@.xml:20-21) copies the
unguarded form into every new tool screen. 152 sites guard by hand (DriveSettings.xml:55; Projects/ReleaseDetail.xml:72).
Making `XmlActions.js` skip a success-typed message while errors stand fixes all 39 and lets the guards go.

**A2-4, read-only.** `read_only = !has_actions || read-only="true"` (definition.rs:468). It then:

- sets the default authz action (472);
- exempts the transition from the https and URL-parameter refusal (render.rs:2473, which is the only effect the schema documents);
- skips the write gate (2079) and the cross-site GET check (3114);
- makes `auto` links anchors (urls.rs:609, 1109-1115);
- keeps a dynamic load a GET (tree.rs:233);
- skips the service check when the menu decides a path (urls.rs:296).

An anchor or anchor-button link is a GET with its parameters in the query. A transition with actions that is not read-only
refuses that with 400 "Cannot run screen transition with actions with URL parameters" (render.rs:2045-2047, 2486-2491).
Four transitions are reached this way:

- Ship.xml:36 `labelPdf`, which reads only ("streamed straight to the response, nothing written"), from the View buttons at 476 and 630.
- Assortment.xml:48 `reviewPublication`, which only sets a field and redirects, from line 163.
- SendingProfiles.xml:57 `checkProfile`, from line 149.
- DriveSettings.xml:60 `exportZip method="get"`, from line 245.

These are by code reading; I did not run requests. The tests may set a request up differently. The lint and the
`method="get"` rule would both catch them.

**A2-6, default-response.** `ResponseDef::none()` is used when the element is absent (definition.rs:480-483). A none
response after errors already answers with the errors (render.rs:2622-2633). The schema element has no minOccurs
(mr-xml-screen.xsd:376), so validation demands it. That forces 1,753 bare lines, 1,284 of them on transitions that send
their own JSON or file.

**A2-7, the tui placeholder.** The cause behind C2-3's empty twins: `chooseRenderModeText` finds no tui text, so the tui
macro emits `{t:"placeholder", text:"render-mode"}` (ScreenTui.js:1920-1923), drawn as "render-mode has a browser-only part"
(draw.rs:832-842). A splice such as Commons/Home.xml:195-197 (an opening `<q-btn>` tag and its closing tag around a label)
needs `[]` twice to keep two such lines out of the terminal. The html and qvt macros render nothing for a missing type
(ScreenSupport.js:646-649).

## 4. Checked and fine

- `transition@begin-transaction="false"` (232, 221 in mr-moqui): deliberate. Used for streaming answers, files, and AI calls,
  which are refused inside a transaction (framework/service/org/moqui/agent/AiTaskServices.xml:24-26), and for webroot's menu
  data (webroot.xml:28, 64, 82).
- `default-menu-include="false"` (754) and `subscreens-item menu-include="false"` (348): per-screen choices. The menu already
  drops a subscreen whose required parameter is missing (menu.rs:152-157). The hidden mounts of the Shared panels in each app
  root (16 each of Chatter and RecordFiles, e.g. Maintenance.xml:83-86) are deliberate, since each app checks its own records.
- `disable-message`: always paired with `disable-condition` (221 container-dialogs, 49 links), so no button is disabled
  without a reason.
- `entity-find cache="true"` (299 in screens): 165 are on Enumeration, StatusItem and Uom, whose entity definitions are
  already `cache="true"`, and the find default comes from the entity (mr-xml-actions.xsd:348-350; XmlActions.js:131 sets it
  only when written). They restate it harmlessly, and the rest are reference-like entities.
- `econdition or-null` and `ignore-if-empty`: mostly Marble (Java heritage). There are three ways to skip a condition
  (`ignore-if-empty` 138, `ignore="!term"` 95, search-form-inputs). That is a small inconsistency, not a gotcha.
- `container-box type="warning"` (306): house style for banners, as C2-3 recommends.
- Per-row warnings in batch transitions (Counts.xml:55-58) are the right shape. Only the lost reason is a problem (A2-1).
- `message type="success"` as such: success is the right type for a transition's result. Changing the default type
  would be odd, so A2-3 targets the failure case instead.

## 5. Covered elsewhere

- C2-3 (redundancy): qvt markup splices with empty tui twins. A2-7 adds the cause (the tui placeholder default).
- C2-1 (redundancy): hand-written status chips in per-mode text blocks. Not repeated.
- C2-11 (redundancy): shared detail screens branching on appRoot. OrderDetail.xml:163-182's per-app optional calls sit there.
- C2-14 (redundancy): PASS bypasses ec.message for notices, so A2-3 does not reach PASS.
- Data model review: no item of M1-M10, D1-D3 or K1 bears on this part.

## 6. Not checked

- No requests or tests were run. The 400 answers in A2-4 come from reading render.rs, not from a request.
- ignore-error in services and SECAs (about 30 sites, e.g. Pricing.secas.xml:6-11 at tx-commit, without force-new) is left to
  the service parts.
- Services that take `preview:true` (start#Cycle, clone#Store, generate#MaintenanceWorkOrders) to do a write's dry run are
  an overload for part B2. Not reviewed here.
- The html and tui renderers' handling of link-type (only ScreenQvt.js was read), and the terminal's GET of anchors.
- Links whose target transition is in another file (about 100) were not classified. The A2-4 and A2-8 counts are
  same-file only, so they are lower bounds.
- Whether each of the 465 trailing clearErrors follows a call that actually fails validation. The mechanism is shown, but
  not per site.
- Java Moqui's behavior for actions after a failed single service (A2-3), beyond the render.rs comment that it is parity.
