# Group 4: the major consolidations, re-checked 2026-12-16 at mr-moqui 7d210c1a9

Components: mr-mantle 7fb38761, mr-boss de6f9674, mr-marble 06a33f02, mr-pass 6f8b905. Read-only: nothing was built or run in the
repository. Short paths: `fw/` = `runtime/components/base/framework/`, `m/` = `addon/mr-mantle/service/mantle/`,
`b/` = `addon/mr-boss/`, `comms/` = `base/basic-comms/`; component paths are under `runtime/components/`.

Counts are from my own scans (regular expressions over `.js`, `.xml`, `.qvue`, `.fancy`, leaving out `test/`, `libs/`, `target/`),
in [scan/](scan/): `scan.py` (helper definitions by name), `eq.mjs` (runs each extracted one-line helper in Node over 25 inputs and
groups them by what they answer), `chips.py`, `colors.py`. My names match local functions inside services too, so counts are higher
than the review's, which counted fewer forms.

## Which consolidations pay

| Consolidation | Pays? | Why |
|---|---|---|
| Status chip element (C2-1) with the export fix | **Yes, first** | 62 chips in 59 exporting lists leave Status empty in CSV today. One element fixes exports, print, the terminal's color and 670 copies |
| CSV and text fall back to the field's value (NEW-1) | **Yes, now** | A few lines in two macro files fix most of the empty export columns without touching a screen |
| `StatusItem.statusColor` seeds (C2-2) | **Yes, with the chip** | 22 statuses have two or more colors today. Needs one owner pass over a color table |
| One framework script library (A1) | **Yes: the module** | Small, inert, stops new copies. Gives A2's refusals and the edge cases one home |
| Replacing the ~1,700 copies by script | **Yes, once, when no large branch is open** | Safe only where the copy is proved equal. It removes lines, not bugs |
| Replacing copies by hand, or changing callers to a new meaning | **No** | Each copy agrees with its own callers. The risk is real and no user sees a gain |
| Moving 352 inline scripts into modules (B1-11, B2-13) | **No, as a project** | 20,900 lines moved for no behavior change. Do it when a service is reworked |
| List, card and banner elements (C2-3, C2-9) | **Mostly no** | The framework has the card and the banner. Lists are spliced in about 8 screens |
| PASS on framework widgets (C2-13) | **No before 0.1.0** | Escaping is sound today; a public UI rewrite is the larger risk. Share one escaper instead |
| Drop `postgresql_embedded` (A5) | **Yes, but after 0.1.0** | Worth 22 packages and a second Postgres client; it is every install's start path |
| A3, A7, A8, A9, A10, A11 | **No as projects** | Internal tidiness. Take the two or three cheap pieces named below |
| A14 | **Yes** | Five comment lines |

# Part 1: the script helper library

## What the recount shows

1,740 server-side definitions of 25 common helpers in 597 files: Mantle 1,054, framework 315, BOSS 280, Marble 35, tools 30,
basic-comms 17. By file: 454 service modules, 64 service XML files, 46 screens, 33 templates.

| Name | Files / definitions | What the copies answer (from `eq.mjs`) |
|---|---|---|
| `text` | 288 / 295 | **134 answer `""` for null, 92 answer null**, 14 do not trim, 3 keep `""` but pass null, about 27 format a *quantity* |
| `blank` | 240 / 242 | 218 identical; 13 do not trim (a space is not blank); 5 are other functions under the name |
| `dec` | 67 / 68 | **46 throw on `""`, 21 answer 0**, 1 also takes spaces |
| `number` | 62 / 66 | 20 answer 0 for null and `""`; 16 answer null; 4 answer null for null but 0 for `""`; the rest are other functions |
| `toMillis`, `ms`, `millis` | 117 / 218 | Same for epoch text and null. Differ on bad text (NaN or null), a Date (4 and more drop its millis), null as 0 (`m/party/ConsentServices.xml:237`) or as the largest integer (`m/work/ProjectServices.xml:2195`) |
| `yes`, `flag`, `truthy` | 133 / 135 | **100 identical**: `true`, `"true"`, `"Y"`. Others add `on`, `1`, `yes`; 8 or so are three-state or answer `"Y"`/`"N"` |
| `likeText` | 51 / 51 | **All identical** |
| `enumText` | 111 / 116 | 86 identical; about 8 answer null for null |
| `statusText` | 84 / 88 | 42 identical; 7 call `workStatusText`, several call `StatusLabels` on purpose |
| `dayText` | 52 / 67 | Four meanings: `yyyy-MM-dd` in the user's zone (about 18), `d MMM yyyy` (about 21), a UTC day number as text (11), a calendar DATE (about 7) |
| `nowMs` 119, `one` 77, `find` 104, `isInternal` 37, `quantityText` 40, `L` 296 / 535 | | |

Two corrections to how the review puts it:

- **The drift is not a bug today.** "The same dozen helpers are written with drift that changes results" is true of the names, not
  of any screen: each copy is local and its callers were written against it. The drift matters only when copies are merged.
- **The zone difference is not reachable through declared parameters.** All 36 places where a service with a local
  `toMillis`/`ms` passes it an in-parameter by name declare that parameter `Timestamp`, so it arrives as epoch text (JS-Globals,
  Dates and times). `Date.parse` is reached only for untyped text.

## The library

**Where:** `component://framework/service/org/moqui/ScriptLib.js`, beside `OperationReceipt.js` and `BucketCounter.js`, which are
loaded the same way from every layer. It imports nothing and keeps no state, so it is an inert module: evaluated once for a request
or job and kept (`crates/moqui-core/src/script/parse.rs:178`, `oxide/resource.rs:189`). `EntityLib.js` loads ProductAccess,
TimeZones and OperationReceipt, so it is the wrong thing for a chat service to load.

**Not bare globals.** A global hides a context value of the same name (JS-Globals, "A global wins over a context name"), so a
global `text`, `number` or `flag` would break every service with a parameter of that name.

| Script | How it reaches the library |
|---|---|
| Service module | `const {blank, text} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")` at the top. Destructuring keeps the module inert (tested in `crates/moqui-core/src/script/mod.rs:79`) |
| Inline service `<script>` | The same line first in the script. It must not take a name the service has as a parameter (`text` often is): use `lib.text` or an alias there |
| Screen actions and transitions | The same line; `ec.resource.script` of a `component://` location is allowed there (JS-Screen-Scripts:256) |
| `.html.fancy` template | `<#assign lib = ec.resource.script("...")>` |
| `.qvue`, webroot JS | It cannot: this is browser code. Its twin is a few functions on `moqui` (C2-8, A12) |

**Functions, one meaning each:**

| Function | Meaning | Note |
|---|---|---|
| `blank(v)` | null, undefined, or only white space | 218 copies already |
| `text(v)` | Trimmed text, **`""` for null** | The larger group; safe to join, compare and measure |
| `textOrNull(v)` | Trimmed text, **null when blank** | What the 92 others mean; for a field to write or a parameter to leave out |
| `dec(v)` | A decimal, **0 for null and `""`**; other text throws | A superset: only `""` changes, from a 500 to 0. Not for checking input: `EntityLib.amount` does that |
| `toNumber` (global, exists) | null for null and `""` | Use `toNumber(v)` and `toNumber(v) ?? 0` in place of `number`. It throws on other text, where `Number()` gives NaN |
| `toMillis(v)` | Epoch millis as a number; null for null, `""` and what is not a time | Epoch text, numbers and Dates in JavaScript (no host call); other text through `ec.user.timestampMillis`, so in the session's zone |
| `nowMillis()` | `toMillis(ec.user.nowTimestamp)` | Keeps the effective time. Never `Date.now()` |
| `dayKey(v)` | `yyyy-MM-dd` in the session's zone | To compare and key; the name `moqui.l10n.dayKey` has in the browser |
| `dayText(v)` | A day to read, `d MMM yyyy`, `""` for null | Timestamps only |
| `calendarDateText(v)` | A `date` field's own day (UTC), `yyyy-MM-dd` | Moves from EntityLib |
| `dayNumber(key)` | Day count of a `yyyy-MM-dd` | 10 copies in Mantle, 1 in BOSS, 4 in the browser |
| `yes(v)` | `true`, `"true"`, `"Y"` | Exactly the 100 copies. Do **not** widen it to `basicConvert`'s rule: 1 would become true. A form's `on` is a local `checked(v)` |
| `likeText(v)` | `%v%` with `\`, `%` and `_` escaped | All 51 copies |
| `unique(list)` | Distinct values without null and `""` | |
| `find`, `one`, `oneWith`, `rows`, `rowsIn`, `map`, `pick` | Entity reads **without artifact authorization** | The header must say the caller checks first |
| `active`, `rowInEffect` | `EntityLib`'s, moved | A `date` that is given but unreadable must throw: with `toMillis` answering null, it would count as in effect |
| `enumText(id)`, `statusText(id)` | The description, else the id, `""` for null | |
| `denied`, `reasonCode`, `check`, `errorsError`, `call`, `probe`, `json` | `EntityLib`'s, moved | Fixes A2's three unmarked copies |
| `refused(code, reason, extra)` | `{applied: false, reasonCode, reason, ...}` | 13 copies have this shape |
| `page`, `pageList` | `EntityLib`'s, with `options.pageSize` for the default | Defaults stay: 20 EntityLib, 25 ProductsLib, 50 ConfigurationLib |
| `quantityText(v)`, `bytesText(v)` | `#,##0.###`, `""` for null; B, KiB, MiB... | |

Staying in Mantle's `EntityLib`: `money`, `amount`, `dateText`, `bookDay`, `dayStartOf`, `todayOf`, `internalOrganizationOf`,
`display`, `partyNames`, `personCall`, the posting operations, and `isInternalParty`, which **should be exported** (it is cached and
still private, `m/ledger/EntityLib.js:188`, against 37 local copies).

**Keep `const L = text => ec.l10n.localize(text)` local.** `module_is_inert` accepts a table of `L("Draft")` labels only when `L` is
declared in the same file (`parse.rs`, `localizers`). An imported `L` makes such a module non-inert, so it is evaluated again on
every load. The 535 `L` copies are not redundancy to remove.

## Order of adoption

1. **Land the library** with one regression spec, a table of inputs per function, and the list above in JS-Globals; Practices-App-Dev
   §4 names it.
2. **Re-export.** `EntityLib`, `ConfigurationLib` and BOSS's `ProductsLib` take their functions from it. Their importers (361 Mantle
   and 95 BOSS service files for EntityLib) do not change. `EntityLibRefusals.spec.js` covers the refusals.
3. **Replace proved-equal copies by script, under the local name the file uses.** For each one-line definition, run the local
   function and the library's over the input table; only when every answer is the same, delete the definition and import, by alias
   when the name differs: `const {textOrNull: text} = lib`. **No caller changes meaning, so no caller needs reading.** This is how the
   92 null-answering `text` copies and the 134 others both leave safely. One commit a repository, then its test-apps run.
4. **List what did not match and read those by hand**, changing only where there is a reason: 13 `blank` that do not trim, 46 `dec`
   that throw on `""`, the quantity `text`s (rename to `quantityText`), `toMillis` answering 0 or the largest integer, and the `find`
   copies that **keep** authorization (`m/product/Variants.js:5`, `ProductPolicy.js:2`, `m/forum/ForumCore.js:28`,
   `DeliveryWorker.js:17`, `Tracking.js:4`, `Bootstrap.js:4`, `fw/service/org/moqui/public/Account.js:17`). Swapping those for the
   library's `find` would silently turn authorization off.
5. **A lint with a shrinking baseline** that refuses a new top-level definition of a library name in a service module. Without it the
   copies come back.

Precedent: mr-mantle f4153ccd replaced about 70 copies of the in-effect test with `EntityLib.active`, 82 files, 136 lines added and
153 removed. That is the true yield: one shared meaning, hardly any fewer lines.

## A1. Helpers copied in framework JavaScript

**STANDS. Size S for the library, M for the scripted pass.** Framework today: `find` 59 files, `one` 41, `blank` 33, `text` 26, `ms`
25, `nowMs` 22, `rows` 21, `yes` 15. `fw/service/org/moqui/admin/ConfigurationLib.js:7-22` and `m/ledger/EntityLib.js:6-25` open with
the same functions.
**Failure:** none, cleanup. A2 (three `denied` without the mark, `admin/Readiness.js:39`, `chat/MeshRadio.js:172`,
`maps/MapProviders.js:1138`) is the one behavior bug and should not wait for this.
**Fix:** as above. The review's advice against script globals is right, for a stronger reason than it gives (context names).

## A6. Time and truth helpers beside documented globals

**PARTLY, size S.** The copies are there (`admin/AccessHistory.js:29`, `IdentityNewDevice.js:26`, `ConfigurationProtocols.js:54`,
`OperationJobs.js:69`). Two parts are overstated: every time copy agrees on epoch text, which is what typed values are; and the `yes`
copies that differ read different inputs (a protocol setting, a form).
Replacing `yes` with `basicConvert(v, "Boolean")`, as it proposes, is **not** equivalent: `y` in any case and any non-zero number
become true, and null stays null (`crates/moqui-lib/src/object.rs:583`).
**Failure:** none found. **Fix:** library `toMillis` and `yes`; leave `ConfigurationProtocols.yes` and `OperationJobs.yes`.

## A12. The browser's localize guard

**STANDS, size S.** The guard `moqui.l10n && moqui.l10n.localize ? ...` is in 76 files (BOSS 21, basic-comms 19, webroot 15, PASS 8,
dev-aide 6, tools 5, example 2); 42 are the identical `t`, e.g. `base/webroot/screen/webroot/js/WebrootTerminal.js:41`.
`MoquiL10n.js:12-18` still has no such call.
**Failure:** none, cleanup. **Fix:** add `moqui.t(text, values)` to `MoquiLib.js`, not `MoquiL10n.js`: the guard exists for pages that
load without MoquiL10n, so a function inside it would need the same guard. Replace the 42 by script; leave PASS islands that may run
without MoquiLib.
**Risk:** the pages precompiled into the client apps (Chat, Mail, Call) must be generated again, and a test page that stubs `moqui`
needs the function.

## A13. Refusal shape and hand paging

**PARTLY, size S.** 13 `refused` definitions have the `{applied: false, reasonCode, reason}` shape (9 and 4 identical,
`admin/Access.js:74`, `maps/MapSources.js:645`). The other 30 called `refused` are different functions, so the name is not one helper.
Paging is three shapes with three defaults. `CollectionUtilities.paginateParameters` is not a substitute: it has no upper limit on
`pageSize`, which `EntityLib.page` and `ConfigurationLib.page` cap at 100.
**Failure:** none. **Fix:** `refused`, `page` and `pageList` in the library, with the defaults kept.

## B1-2. Enumeration and status descriptions

**PARTLY; the harm it states is WRONG.** The copies are there: `enumText` 111 files, `statusText` 84. But they are neither uncached
nor unlocalized:

- `Enumeration` and `StatusItem` are `cache="true"` (`fw/entity/BasicEntities.xml:44`, `:408`), and a find with no `useCache` takes the
  entity's own setting (`crates/moqui-entity/src/entity/cache.rs:144-147`, `None => self.cache`; JS-Core-API:583).
- `description` is `enable-localization="true"` (`BasicEntities.xml:50`, `:413`), so reading the field gives the locale's text
  (`crates/moqui-entity/src/entity/value.rs:382`).

**Failure:** none. What remains is the repetition and 8 copies that answer null. **Fix:** `enumText` and `statusText` in the library,
in the scripted pass. Do not fold `StatusLabels.statusLabel` into `statusText`: it has an app's own words on purpose.

## B1-3. Local copies in Mantle's core

**STANDS, size M, scripted.** Mantle today: `text` 212 files, `blank` 156, `nowMs` 93, `dec` 53, `isInternal` 27. 373 of the 630
modules that define one of these already load EntityLib, or a module that re-exports it.
**Failure:** none, cleanup. **Fix:** steps 2 to 4; export `isInternalParty`. `Variants.js:5` and `ProductPolicy.js:2` still keep
authorization where their neighbors turn it off; that needs an answer (which is meant?), not a merge.

## B1-11. Party's inline scripts

**STANDS as a count, not worth doing as a project.** 133 scripts over 10 lines, 8,082 lines, 33 of them over 60
(`CommunicationServices.xml` 43 / 3,673, `ConsentServices.xml` 16 / 1,206, `ContactBookServices.xml` 25 / 1,116).
**The reason given is WRONG:** "inline scripts cannot share helpers". They can: an inline script loads a module with
`ec.resource.script`, and many in Mantle do. The library needs no move.
**Failure:** none. **Fix:** none now. When a service is reworked, its CRUD part becomes XML Actions and a long body a module function.

## B1-16. Day text

**PARTLY, size S.** Local `d MMM yyyy` formatters are in about 21 files (`b/service/ironstone/purchasing/Orders.js:26`,
`m/party/SalesAgreements.js:59`, `m/order/SalesQuotes.js:63`).
The stated failure, a DATE shown as the day before in the Americas, **was not found**: I checked 41 calls that pass a date-like field
to such a formatter, and the 12 Mantle fields typed `date` (`InvoiceDueSchedule.dueDate`, `TimePeriod`, `FacilityCertification`,
`EmploymentLeave`, `WorkEffortAllocation` and others) are not the entities those modules read. Agreement and invoice dates are
`date-time`. I matched by field name and checked a sample, not all 41.
**Fix:** `dayText`, `dayKey` and `calendarDateText` as separate names, so the wrong one is visible in review.

## B2-13. Work's inline scripts and `toMillis`

**PARTLY.** 219 scripts over 10 lines, 12,794 lines, 61 over 60. `toMillis` is defined 135 times in 43 files in all, 14 of them
Mantle's. The zone difference is real in the code and not reachable through typed parameters (above).
**Failure:** none found. **Fix:** replace `toMillis` in the scripted pass, size S. Do not move the scripts.

## B2-16. Copies across Mantle's other packages

**STANDS, size M, in the same pass.** Owners as it proposes. On `likeText` it is right that Smithy's `likeOf` differs
(`m/smithy/Smithy.js:109` puts `_`, any one character, for each special one, so a search for `a%b` also finds `axb`). Harmless; use
`likeText`. The larger gap is the other way: 109 `like` conditions in `base` and `addon` build `%${text}%` with **no** escaping
(`b/service/ironstone/commons/CalendarServices.xml:978`, `comms/service/org/moqui/comms/ComposeServices.xml:298`), so a search for
`50%` or `a_b` matches too much. Low harm; fix as files are touched.

## C1-10. BOSS and Marble copies

**STANDS, size M, scripted.** BOSS: `blank` 41 files, `statusText` 26, `enumText` 25, `quantityText` 22, `text` 22, `dayText` 21,
`likeText` 18, `number` 17. `b/service/ironstone/products/ProductsLib.js:6-37` rebuilds EntityLib's `find`, `one`, `rows`, `map` and
`ms`; `warehouse/Policies.js:107` names `blank` what is `text`.
**Failure:** none found. Summing warehouse quantities as JavaScript numbers can show float noise, which `#,##0.###` hides.
**Fix:** `ProductsLib` re-exports the library and keeps `forCall`, `ids` and `blankToNull`. No second "BOSS library".

## C2-8. Client helpers

**STANDS, size S.** `t`: see A12. `dayNum`: 4 `.qvue` in two forms that agree on valid days (`Projects/WorkItems/Timeline.qvue:453`,
`Resources/TeamPlanner.qvue:262`, `Commons/Calendar.qvue:527`, `Calendar/Schedules.qvue:171`), and 7 server copies in
`ProjectReportServices.xml` and `ResourceServices.xml`. Byte sizes: about 13, in three unit styles (KiB, KB, Math.round):
`base/tools/screen/System/Home.xml:45`, `Tools/Home.xml:77`, `tools/SystemHomeServices.xml:75`, `fw/.../admin/Backups.js:208`,
`maps/MapPackages.js:98`, `maps/MapSources.js:118`, `b/.../projects/CodeServices.xml:410`, `comms/.../Chat.qvue:455`.
**Failure:** the same file can read 1.2 MB on one page and 1.1 MiB on another; minor.
**Fix:** `moqui.days` (from `moqui.listViews.dayOf` and `dayKey`), `moqui.formatBytes`, and `bytesText` in the library, one unit style.

# Part 2: screen widgets

## What the framework has

In `fw/xsd/mr-xml-screen.xsd`: `status-bar` (1613), `nav-card` (1812), `number-card` (1733), `dashboard` (1720), `container-box` with a
`type` color and no-header boxes (1129), `container-panel`, `container-split`, `button-menu`, `recent-records`, `saved-find-pins`. In
`mr-xml-form.xsd`: `form-list` with `views="list,board,calendar"` and `skip-header`, `label`, `display`, `display-entity`, `link`.
**Missing:** a status chip, and a list item outside a form-list. **Not missing:** a card (`nav-card`), a banner (`container-box type=`).

## C2-1. Status chips

**STANDS, and worse than the review says. Size: element M, sweep M by script.** 670 blocks in 458 files (BOSS 563, tools 96,
basic-comms 6, dev-aide 3, example 2), 53 shapes, 464 of them exactly `<q-chip dense square class="q-ma-none m-tonal
text-${}">${}</q-chip>`. 174 have no `html` text. `docs/dev/Practices-App-Dev.md:527` still prescribes the markup, so every new
screen adds more.

**Failure (the review has it only for chips with no `html` twin):** 62 chips in 59 lists with a CSV, XLSX or All button have no `csv`
text, and the `csv` mode does not read the `html` one (`fw/template/screen/ScreenSupport.js:540-548`, `:646`). The export has a Status
column with every cell empty: Campaigns, Counts, Assets, Inspections, Leads and others
(`b/screen/Marketing/Campaigns/Campaigns.xml:111-117`, button at `:90`). XLSX falls back to the field's value
(`ScreenXlsx.js`, `widgetValueExpr`), so 10 lists write a raw id (`Projects/Projects/List.xml`, `Sales/Pipeline/Opportunities.xml`).
Only 16 of the 670 have a `csv` text. Scheduled CSV reports of a saved find have the same empty column.

**Proposed element.** The text and color come from the app: in my sample the commonest pairs are `stateColor`/`stateText` (78),
`statusColor`/`statusText` (66), `stateColors[state]`/`stateText` (27). Most chips show an app's state, not a StatusItem, so an
element that takes only a status id would cover the smaller part.

```xml
<status-chip text="${statusText}" color="${statusColor}"/>          the common case
<status-chip status-id="${statusId}"/>                              text and color from StatusItem
<status-chip text="${label}" color="info" icon="sym_o_link" condition="..."/>
```

| Attribute | |
|---|---|
| `text` | The words, expanded and **not** localized (the app has done it). With `status-id` and no `text`, the StatusItem description |
| `status-id` | Reads color and text through `get#StatusColors` |
| `color` | `grey-7`, `primary`, `info`, `positive`, `warning`, `negative`, a `${}` expression; `grey-7` for anything else, checked so that it cannot break out of the class attribute |
| `icon`, `tooltip`, `size` (`sm` dense, `md`), `style`, `condition` | As on a label |

| Mode | Output |
|---|---|
| qvt | `<q-chip dense square class="q-ma-none m-tonal text-COLOR" data-status="ID" icon="..">TEXT</q-chip>`, the text encoded; nothing when empty |
| qvt static | The same with the attributes bound over the row |
| html | `<span class="status-chip text-COLOR">TEXT</span>` |
| html-print, text, csv, xml | The text alone |
| xlsx | The text as the cell's value (add it to `TEXT_WIDGETS`) |
| tui | `{t:"text", text, style:"strong", tone:COLOR}`. `tone` is a new optional field of `Text` (`crates/moqui-tui/src/model.rs:404`); `Role::of_type` already maps the names (`theme.rs:77`), `text_look` ignores color today (`ui/draw.rs:868`). An older terminal ignores the field |

It goes in the `StandaloneFields` group as `label` does, so it is allowed in a field and in a container (469 of the 668 are in a
form-list). Not an attribute of `label`: csv leaves labels out on purpose. `nav-card` is the model for the work: macros in seven
files, `ScreenSupport.allElements`, the XSD, `crates/moqui-core/src/screen/stamp.rs:53` and the Rust screen tests.

**Sweep:** script the one shape (464) and its close relatives (about 100: `data-status`, icon, trailing caption); leave the mono tag
chips (42) and composite cells. Before: 11 test files name `q-chip`. The rendered qvt is unchanged, so they should pass.
**Collides** with any open BOSS screen branch (458 files).

## C2-2. Status colors

**STANDS, size M. `StatusItem` has no Mantle colors today.** 53 of 244 framework statuses are seeded, 7 of 7 in the example, **0 of
554 in Mantle**. `get#StatusColors` exists (`fw/service/org/moqui/ui/StatusServices.xml:24`) and guesses from words when the field is
empty.

72 maps name StatusItem ids in 67 files (BOSS 55, Mantle 16, tools 1), covering 235 statuses. **22 statuses have two or more colors**
(shades of grey counted as one):

| Status | Colors now |
|---|---|
| InvoiceReceived | warning `purchasing/Bills.js:37`, `accounting/Payables.js:9`; grey-7 `accounting/Receivables.js:12` |
| InvoiceCancelled | grey-8 `Bills.js:40`; grey-6 `projects/BillingServices.xml:443`; negative `Payables.js:12`, `Receivables.js:19` |
| WeInProgress | positive `maintenance/WorkOrders.js:15`; info `warehouse/Picking.js:26`; primary elsewhere |
| ReqSubmitted, ReqReviewed, ReqInProgress, ReqCancelled, ReturnReceived, ReturnShipped, ShipPacked, ShipShipped, WeApproved, WeClosed, TmshCompleted and others | listed by `colors.py` |

**Failure:** the same invoice is orange in Payables and grey in Receivables.
**Deleting the maps without seeding would be wrong:** of the 213 statuses with one color today, the word guess answers another for
109 (`OrderPlaced` primary for warning, `AstQuarantine` grey-7 for negative, `ApvApproved` primary for positive).
**Fix:** generate the seed from the 213 agreed colors, have the owner settle the 22, seed `statusColor` in Mantle's status data, then
delete maps whose rows all equal the seed. A map of derived states (`overdue`, `awaiting`) stays in its app. Some conflicts are
deliberate (a status that waits on this app but not on the other); those keep a `color` of their own at the call.
**Missing test:** one regression spec that every id in a remaining color map exists and every Mantle status in use has a color.

## C2-3. Lists, cards, banners with an empty terminal twin

**PARTLY, size S for what is worth doing.** 271 empty `tui` blocks outside the example app now (BOSS 141, basic-comms 65, tools 38,
Marble 23, webroot and dev-aide 4), but many are a close tag, a spinner or a script that the terminal does not need. They are
concentrated: `Commons/Panel/Today.xml` 25, `Commons/Home.xml` 22, `Commons/Panel/Notifications.xml` 21, mail account screens 35,
`BasicComms/Home.xml` 9.
**Failure:** in the terminal, Commons Home, Today and Notifications are loose labels; Open Today and the quick-create buttons are
missing. `b/template/ContactRecord.xml:392,397` has no tui text at all, so the personal-contact banner shows two placeholders.
**Fix:** no `list` or `list-item` element for about 8 screens. (1) The ContactRecord banner becomes `container-box type="info"` (S).
(2) Commons Home's Today strip uses `nav-card` in a `dashboard`. (3) Notifications and Today get a real tui node, or a `form-list
skip-header`. Commons matters most: it is what a household uses. Reconsider an element only if a third app needs the same list.

## C2-9. HTML strings in screen actions

**STANDS, cleanup, size M, low priority.** 76 `*Html =` assignments in BOSS screens and templates
(`Projects/Projects/ReleaseDetail.xml:148`, `MilestoneDetail.xml`, `Commons/Calendar/EventDetail.xml`). The terminal claim is
partly out of date: `Shared/WorkItemDetail.xml:1019` now has a `tabsTui` twin.
**Escaping checked:** of about 94 local escapers (80 in server code), 19 leave out the quote, and none of those is used inside an
attribute, so no injection was found (by pattern, not by proof).
**Fix:** chips inside them become `<status-chip>` in the sweep; the rest as each screen is reworked. Replace the 40 local `enc` copies
in BOSS with `WebUtilities.encodeHtml`, in the helper pass.

## C2-4. AcceptInvitation's forms

**STANDS, size S, not worth doing before 0.1.0.** `b/screen/AcceptInvitation.xml:100`, `:118`, `:139`, the reason at `:27-29`. It is
one browser-only public page with a documented workaround that works.
**Failure:** none in a browser; the page has no form in html or the terminal.

## C2-5. The drive file picker

**STANDS, size M.** Server: `b/template/FilePickerTransitions.xml` calls `ironstone.commons.DriveServices`, `comms/template/` the same
file name calls `org.moqui.comms.FilePickerServices`, and `base/tools/screen/Maps/Browse.xml:385-420` has a third copy with a format
filter. Client: `b/screen/Shared/RecordFiles.qvue:360`, `comms/.../Compose.qvue:953`, `Mail.qvue:2069`, `Maps/Browse.qvue:1094`.
BOSS's search and folder reads still run without `requireNewTransaction`.
**Failure:** none seen.
**Fix:** move `FilePickerServices` beside `FileServices` as `org.moqui.resource.FilePickerServices` (tools already depends on
basic-comms for it, the wrong direction), then one `m-drive-picker`. **Keep BOSS's `pickerFolder`:** it names a records drive's folders
by record, on purpose. After 0.1.0; the service move alone is S.

## C2-6. Sharing a location

**PARTLY: three copies stand; the behavior difference it states is WRONG. Size M, cleanup, not before 0.1.0.** The senders are
`base/webroot/screen/webroot/js/WebrootChat.js:2948-3150`, `base/tools/screen/Maps/Browse.qvue:1595-1790` and
`b/screen/Maintenance/WorkOrders/ShareLocation.qvue:226-269`. ShareLocation does ignore CLOCK_AHEAD, BEFORE_SHARE and AUDIENCE_CHANGED,
but it can never be given them:

- It posts no `observedDate` (`:257-259`), so the server uses its own time (`millis(p.observedDate) ?? now`,
  `fw/service/org/moqui/maps/LocationShares.js:907`) and the two clock refusals (`:909-910`) cannot arise.
- AUDIENCE_CHANGED is answered only for a share sent from a device key (`share.userLoginKeyId`, `:1005`); this page's browser share
  has none, and a native share is sent by the app.

**Failure:** none found. **Fix:** none now. If merged later, build it from `chat.live.makeSender`, which already takes a test env.

## C2-11. Shared screens that branch on the app

**STANDS as a count, not worth doing.** `appRoot` is on 42 lines in `SupplyPlanning.xml`, 29 in `FacilityDetail.xml`, 27 in
`WorkItemDetail.xml` (1,592 lines), 15 in `RequestDetail.xml`. Practices-App-Dev:166-168 says what they should do, and most of these
lines pass `appRoot` on rather than branch.
**Failure:** none. **Fix:** none as a project. When a new app mounts one, put its part in that app's context service. The reads under
`disableAuthz` (1 in WorkItemDetail, 3 in RequestDetail) are worth a look by the security group.

## C2-12. Dashboards in screen scripts

**PARTLY, size S.** `System/Home.xml` and `Tools/Home.xml` still repeat `L`, `number`, `bytes`; `SystemHomeServices.xml` and
`ToolsHomeServices.xml` now hold part of the figures. **Failure:** none. **Fix:** only the shared `bytesText`.

## C2-13. PASS on framework widgets

**STANDS as a description. Not recommended before 0.1.0; L, high risk.** Today: 311 `<input` lines, 156 `moquiSessionToken` uses, 29
files with a framework form, and 6 HTML escapers (`Account/Hub.js:11`, `Shop/ShopAccount.js:21`, `ShopCart.js:22`,
`ShopCheckout.js:25`, `ShopTheme.js:176`, `Smithy/Smithy.js:38`), with a seventh in `SmithyDiff.js:7`.
**Failure:** none. All seven escape the same five characters `encodeHtml` does (read each).
PASS is the public, themed, script-light face. Its markup is its design, the security proofs read it, and `form-single`'s html output
would need restyling on every page. The return is fewer lines in one repository.
**Do instead (S):** one `esc` (`WebUtilities.encodeHtml`) and one `sessionField()` in `Shared/`, with a spec that no PASS screen file
defines its own escaper. New plain forms (settings, support) start on `form-single`, as 29 files do.

# Part 3: the tool layer

| Id | Verdict | Before 0.1.0? | Size |
|---|---|---|---|
| A3 backoff | STANDS | No. Move `jitter()` only | S |
| A4 HTTP clients | PARTLY | Rspamd and MTA-STS reuse only | S |
| A5 `postgresql_embedded` | STANDS | No; first after the release | M |
| A7 `now_millis` | STANDS | No | S |
| A8 hex | STANDS | No | S |
| A9 crypto APIs | PARTLY | No, not worth it | M |
| A10 catalog SQL | PARTLY | No, not worth it | M |
| A11 Rust escaping | PARTLY | No | S |
| A14 comments | STANDS | Yes | S |

## A3. Backoff and jitter

**STANDS.** `crates/moqui-host/src/link/backoff.rs:55` is `crates/moqui-lib/src/reconnect.rs:63` word for word. Three `Backoff` types
and 8 other functions (`chat_push.rs:215`, `chat_expiry.rs:153`, `outbox.rs:59`, `mesh_admin.rs:342`, `moqui-git/src/mirror.rs:59`,
`moqui-client/src/sync/outbox.rs:210`, `moqui-llm/src/provider/classify.rs:349`, `local/engine.rs:390`).
**Failure:** none. The schedules differ on purpose, some by attempt number and some by held state, and each is about ten tested lines.
One configurable type would be longer than what it replaces. **Fix:** delete host's `jitter` and use lib's.

## A4. Hand-built HTTP clients

**PARTLY.** `smtp.rs:2280` (Rspamd) and `moqui-mail/src/mx.rs:1492` (MTA-STS) build a client and its TLS setup for each call.
`sso.rs:66-90` and `ipp.rs:98-112` are the same 15 lines, correct and already reused. CLI and app clients are a different case.
The "skips the sim guard" point I could neither confirm nor rule out: I did not trace whether work queued in a simulation (a print,
a mail) can reach these clients.
**Failure:** slower mail under load when Rspamd is on (a new client and connection each message). **Fix:** a `OnceLock` client in each of the two.

## A5. `postgresql_embedded` and sqlx

**STANDS, size M, recommended right after 0.1.0.** I rebuilt the count from today's `Cargo.lock` (978 packages): 22 are reachable only
through it, the five sqlx crates, `postgresql_archive`, `postgresql_commands`, `reqwest-middleware`, `-retry`, `-tracing`,
`retry-policies`, `whoami`, `dotenvy`, `etcetera`, `wasmtimer` and others.
The case is stronger than the review makes it: `crates/moqui-drivers/src/embedded.rs` (1,928 lines) is already mostly workarounds for
the crate. It holds the server in `ManuallyDrop` so a drop does not stop a live postmaster (`:44`, `:945`), bends the socket path
because the crate does not quote it (`:1471`), limits the password because it goes into a URL (`:894`), and runs its own `pg_ctl stop`
and `reload` (`:1446`, `:1517`). Only `new`, `setup`, `start`, `stop`, `database_exists` and `create_database` are used (`:254-299`,
`:950-987`). `plans/Debian-Packaging.md:70` asks for the same change.
**Why not now:** it is the first start of every install, on three systems, and `.github/workflows/windows.yml:46-51` runs only the
test command's and dev-aide's unit tests, not a Windows cluster start. A release candidate is the wrong time to learn about `initdb`
on a path with spaces.
**Fix:** in order: `database_exists` and `create_database` over the crate's own pgwire client to the `postgres` database; then
`initdb` (`--pwfile`, `--auth`, `--encoding`, locale as now); then `pg_ctl start -w -t`; then drop the crate. **Gate:** start, adopt a
live cluster, crash and restart, a path with spaces, on Linux, macOS and Windows. **Failure today:** none for a user.

## A7. `now_millis`

**STANDS, no value.** 45 definitions, all in `src`. Same answer everywhere. The one thing worth knowing, whether a caller meant the
effective time, is not found by merging them. Add `moqui_lib::time::now_millis` when next in that crate and let new code use it.

## A8. Hex

**STANDS, no value before a release.** About 25 functions (`hex`, `to_hex`, `sha256_hex`) beside `codec::hex_encode`
(`crates/moqui-lib/src/codec.rs:24`); `sigv4::sha256_hex` is already public (`sigv4.rs:83`) while five other crates write their own. Same output.
A fair first task for a new contributor.

## A9. Two crypto APIs

**PARTLY, not worth doing.** aws-lc-rs is used directly in about 12 non-test files (channels' providers and bridges, mail's `auth.rs`,
host's `member_key.rs`, `media/`, `ssh/cluster.rs`), RustCrypto's `sha2` in 176 files. It drops no dependency, as the review says
itself, and each rewrite touches signature checks that work. **Failure:** none.

## A10. Catalog SQL

**PARTLY, not worth doing.** "Written three times" is too strong. `moqui-db/src/sql/catalog.rs:38-92` reads whole schemas with
validity and key order for the comparison; `moqui-entity/src/entity/meta.rs:875-925` reads names only, cheaply, at each start;
`:1339-1420` probes one table; `moqui-tools/src/catalog.rs` is for screens. They answer different questions. Sharing would make startup
run the heavier query, or add a second shape to the shared module, which is the present state.
**Failure:** none. **Fix:** a comment in each naming the other.

## A11. Escaping in Rust

**PARTLY, size S.** About 20 escape functions, but several are not HTML: iCalendar, Prometheus, EDI, OpenSearch, XMPP. Of those I read,
the ones that leave out `'` or `"` write text, not attributes (`moqui-desktop/src/browser/capture.rs:97`). No wrong use found; I did
not read every caller. **Fix:** `moqui_lib::string::escape_html` with the five characters of `screen/sri/mod.rs:205`, used by new code.
The JavaScript half has more copies (94 local escapers where `WebUtilities.encodeHtml` exists) and belongs to the helper pass.

## A14. Stale comments

**STANDS, size S.** `Cargo.toml:449`, `:452`, `:453`, `:455`, `:461` name `crates/moqui-host/src/db`, `crates/moqui-host/build.rs` and
`db/embedded.rs`; none exists. They are `crates/moqui-drivers/src/`, `crates/moqui-drivers/build.rs` and
`crates/moqui-drivers/src/embedded.rs`. Also `crates/moqui-llm/src/approval/preview.rs:24` and
`crates/moqui-host/tests/it/pg_external.rs:19`.

# New

- **NEW-1. A `render-mode` field with no `csv` text exports an empty cell.** 82 fields in exporting lists: 62 status chips and 12
  others in BOSS, 8 in tools. Interim fix, S: in `fw/template/screen/ScreenCsv.js` and `ScreenText.js`, a `render-mode` in a field with
  no matching text writes `sri.getFieldValueString(field)`, as `ScreenXlsx.js` does. About 45 of the 62 chip fields are named for their
  text (`statusText`, `stateText`) and are then right; 17 show an id or code until the chip element lands. Add a case to the framework's
  csv render test. `docs/dev/JS-Templates-Macros.md` should say it.
- **NEW-2. XLSX writes a raw status id** in 10 lists, where CSV writes nothing (under C2-1).
- **NEW-3. 109 `like` conditions take the user's text unescaped** (under B2-16). Low.

# Owner decisions

1. **The 22 conflicting status colors.** Recommended: one table from the agreed 213, and for the 22 the waiting meaning wins
   (`InvoiceReceived` warning, `ReqSubmitted` warning), ended statuses negative when cancelled and grey when closed.
2. **`text` is `""` for null, with `textOrNull` beside it.** Recommended: yes.
3. **When to run the scripted passes** (about 450 service modules; 458 screen files). Recommended: the chip sweep before 0.1.0, since
   exports need it; the helper pass only if no large branch is open, else right after.
4. **`postgresql_embedded`:** recommended right after 0.1.0, with a Windows cluster start in CI first.
5. **PASS:** recommended to keep its own markup by decision, and record that in its design, so that reviews stop raising it.
6. **`Variants.js` and `ProductPolicy.js`:** are their reads meant to keep artifact authorization? Recommended: no, as their neighbors,
   after checking that each caller checks first.

# Suggested order

1. A14, NEW-1, ContactRecord's banner. Each S and independent.
2. `status-chip` and the tui `tone`, the color seed, then the scripted chip sweep and the changed practice text.
3. `ScriptLib.js`, its re-exports (A2 fixed with it) and the lint.
4. The scripted helper pass, one repository a commit.
5. After 0.1.0: A5, the one drive picker, the one location sender.

# Not checked

- Nothing was rendered: the empty CSV cell is read from `ScreenSupport.js` and `ScreenCsv.js`, not seen in a file.
- Multi-line helpers: `eq.mjs` could not run 38 of 135 `toMillis` and a few others; I read their text for the main variants only.
- Which `text` callers test for null. The alias method makes this unnecessary; a change of meaning would need it.
- The 22 color conflicts one by one for intent, and color maps keyed by derived states.
- PASS's CSRF fields and session notices (C2-14 is not in this group), the precompiled client pages, A4 in a simulation.
- B1-16's 41 calls were matched by field name; a sample was traced to its entity.
