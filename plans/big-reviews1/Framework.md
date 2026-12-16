# Group 3: screen, form, entity and service defaults (Gotcha review A1, A2, B1, C)

Read at mr-moqui 7d210c1a9, mr-mantle 7fb38761, mr-boss de6f9674, mr-marble 06a33f02, mr-pass 6f8b905 (2026-12-16). By reading
code and XML parse counts only: nothing was built, rendered or requested. Moqui Java compared at `../moqui` (2026-10-16).

Counts: an lxml parse of every `*.xml` with a `screen` or `template` directory in its path in `runtime/components/{base,dev}` and
the addons mr-mantle, mr-boss, mr-marble, mr-pass (2,629 files, 2,840 form-lists; mr-home has no screens, mr-three was not
read). They include templates and the framework's few test screens. The parse scripts were throwaway and are not kept.

Path shorthand: `fw/` = `runtime/components/base/framework/`, `tpl/` = `fw/template/screen/`, `core/` = `crates/moqui-core/src/`,
`boss/`, `marble/`, `mantle/` = the addon roots.

**LOCK** marks what is harder to change after 0.1.0 (a schema default, a published attribute, what a shared API answers).

## Read this first

1. **The review's main argument for A2-1 is wrong.** It says `ignore-error` leaves validation errors behind, hence 465 hand
   `clearErrors()`. A validation error is also pushed to the error list (`core/context/message.rs:315-330`, the same at the review's
   commit), so `hasError()` sees it and the generated `clearErrors()` removes both. The trailing calls are dead code.
2. **A2-1 has a worse fault the review mentions in passing: `ignore-error` erases errors from before the call,** including an
   always-actions guard's refusal. Found live in one Marble screen (NEW-1).
3. **NEW-2: error text in a qvt render is not protected from Vue interpolation**, and error text quotes request values.
4. **NEW-3: ten BOSS People lists page in the service and never show the page bar**, so rows past the first page cannot be
   reached. This is the real damage of A1-2/A1-4, which the review did not find.
5. **NEW-4: opening a view-once photo in Chat is refused with 400** after the view was spent (same cause as A2-4).
6. Several proposed "inferences" would not do what they say: A1-9 (most lists that hide the options can honor them), A1-10 (all seven
   BOSS lists are paged by their service, so sorting in the form-list would sort one page), A1-6 ("follow required" knows the answer for
   about one drop-down in five), A2-4 (one of the four links really writes).

## How to prove a default flip without rendering every screen

The same method serves A1-1, A1-5, A1-6, A1-7, A1-9, A1-11, A1-13, A2-6, A2-8, A2-10:

1. **One place decides.** Put the resolved value in a helper in `tpl/ScreenSupport.js` (for example `S.rowForms(node)`,
   `S.headerDialog(node)`, `S.allowEmpty(node, ctx)`) used by ScreenQvt, ScreenQvtStatic, ScreenHtml and ScreenTui. Where Rust reads the
   attribute too (`crates/moqui-devkit/src/screen_lint.rs:817-822`), use the same rule there.
2. **Compare old and new resolution, not renders.** A throwaway script (or `moqui lint --screens --report-defaults`) walks every form
   element in the files, computes the value under the old default and the new one, and prints each site where they differ. The sweep commit
   writes the old value explicitly on the sites that must keep it. Proof: after the sweep the list of differences is exactly the list
   intended. This is a file walk, a second or two, and renders nothing.
3. **A lint keeps it.** In `screen_lint.rs`, next to `scan_form_field_names`: (a) "redundant default" for a written value equal to the
   resolved default, (b) the specific contradictions named under each item. Warnings at first; schema problems stay warnings by house rule.
4. **One renderer unit test per default** in `core/screen/tests/` (a small fixture screen, all four modes). No app screen is rendered.

`extends` matters in step 2: a form-list that extends another inherits its attributes (21 of 2,840 do), so the script must merge them as
`core/screen/form.rs` does.

---

## A1-1 `form-list@skip-form` can be inferred — STANDS

- Today: `skip-form="true"` on 2,592 of 2,840 lists. The renderers still read only the attribute (`tpl/ScreenQvt.js:1835`, `:2023-2043`;
  `tpl/ScreenHtml.js:1473`; `tpl/ScreenQvtStatic.js:1426`, `:1500`, `:1906`); the terminal infers it (`tpl/ScreenTui.js:1288`).
- The review's "every skip-form list has no transition" now has **one exception**: `marble/template/account/BankLines.xml` `TransList` has a
  transition and `skip-form="true"`. Two more have `multi="true"` with `skip-form="true"` (`EditInvoiceItemOrders.xml`,
  `EditInvoiceItemShipments.xml`). So an explicit `true` must keep winning.
- Lists with neither (31) would lose their row form. None has an input widget directly in a row that could post: 24 have only displays
  and links; the rest have hidden fields, find widgets, or a form in a row dialog (`tools/Dashboards/ReportDelivery.xml`, `Alerts.xml`, `Schedules.xml`,
  `marble/.../ScheduledFinds.xml`), which today renders a form inside a form, so the change helps them. Read
  `EditFeature.xml ProductsForm` (two `hidden`) and the three `AccountingWorkbench.xml` lists that extend `SettlementPayment` by hand.
- Failure: none a user sees. Wasted row forms on 31 lists and 2,592 attributes written.
- Java: same default (`xml-form-3.xsd:281`), macro reads the attribute. Output for the 31 differs from Java; fine by the project rule.
- Fix: row form when `transition` is set and `skip-form != "true"`. Leave `skip-form="false"` with no transition meaning "row form"
  so an author can still ask for one. The lint reads the same rule. Stop writing the attribute; remove it in a scripted sweep.
- Size S for the code, S for the sweep (mechanical, 2,592 lines in 4 repositories: do it when no other branch is open).
  **LOCK** (schema default and doc). No decision needed.

## A1-2 `paginate` shows a bar, it does not page — STANDS

- `tpl/ScreenQvt.js:1535-1541`, `tpl/ScreenHtml.js:1209-1210`; the terminal takes the keys and never reads `paginate`
  (`tpl/ScreenTui.js:1610-1622`); `core/screen/sri/forms.rs:386-412` takes the whole list. Schema: "Indicate if this form should paginate"
  (`fw/xsd/mr-xml-form.xsd:461`).
- Recount: `false` 1,971, unset 635, `true` 233, an expression 1. Of the 1,971, 1,373 have a list name with no `Count`/`PageMaxIndex`
  anywhere in the code by name. **That test is loose in both directions**: screens build keys as `context['commitmentRows' + key]`
  (`boss/screen/Purchasing/Performance/Commitments.xml:64-65`).
- Java is the same: the form-list pages only its own `entity-find` (`ScreenForm.groovy:2089`), and the macro only shows the bar
  (`DefaultScreenMacros.qvt.ftl:678`).
- The review's proposed lint "`false` together with page keys is an error" is wrong: I found three such lists in the code and all are right
  (`Counts/CountSheet.xml:40`, `:71`, a print sheet read with `pageNoLimit`; `DueMaintenance.xml:82`, a preview of the page shown below).
- Fix: schema and `Practices-App-Dev.md:533` text ("show the page bar when the list has page keys; the service or the entity-find
  pages"); the terminal honors an explicit `false`; make `paginate` expandable (B1-1). Keep the name (Java's). Then drop
  `paginate="false"` where no key exists, only as a side effect of other edits.
- Size S. **LOCK** for the documented meaning of the attribute and of the reserved key names.

## A1-3 main lists that load a growing table — PARTLY

What remains, after reading the services behind the BOSS and Marble main lists (the 115 lists with `paginate="false"` and any of
select-columns, header-dialog, saved-finds, csv or xlsx; plus the unset ones with no keys):

| List | What the service does | Verdict |
|---|---|---|
| BOSS Projects > Billing > Invoices (`Invoices.xml:56-57`, `:106`) | every visible project's time entries (limit 50,000), links (20,000), then every invoice by id in 1,000s, no limit on the answer (`boss/service/ironstone/projects/BillingServices.xml:89-100`, `:397-404`) | unbounded, the worst one |
| BOSS Products > Features (`Features/List.xml:24`, `:29`) | reads the whole `ProductFeature` table and filters in script (`Taxonomy.js:336-385`) | unbounded |
| BOSS Products > Feature groups | the same, and for each group a find of its features with an access check for each (`Taxonomy.js:373-383`) | unbounded, N x M queries |
| BOSS Products > Categories (`Categories/List.xml:45-54`) | whole category graph; a tree, which loads children by transition but also builds the rows | grows with the catalog; a tree, so a page does not fit. Cap and search |
| BOSS Projects > Unbilled (`Unbilled.xml:54`, `:143`) | unbilled work only | bounded by how fast it is billed; leave |
| BOSS Projects > **Timesheets** (`Timesheets.xml:47-51`, `:98`) | **review wrong**: reads at most 1,000 and answers `rows.slice(0, limit || 200)` (`mantle/service/mantle/work/TimesheetServices.xml:1107`, `:1156`, `:1240`) | silently cut at 200; the title then says "All · 200" |
| BOSS Projects > Allocations | cut at 500 (`ResourceServices.xml:869`, `:915`) | silently cut |
| BOSS Projects > Rates | cut at 5,000 (`BillingServices.xml:865`) | silently cut, far off |
| BOSS Moderation > Queue | 50 (`ModerationServices.xml:72`), titled "Waiting · 50" | silently cut |
| BOSS Accounting reports (ledger, partner ledger, aging, reconciliation, posted) | explicit limits, reported as incomplete (`FinanceReports.js:182`, `:555`, `:974`; `Aging.js:129`; `LedgerReportServices.xml:1102`) | right; the pattern to copy |
| Marble main lists (FindTask, FindJournal, FindGlAccount, FindFinancialAccount, FindFeature, FindMessage, BulkPaymentCheck, FindExpenseInvoice) | `entity-find` with `search-form-inputs`, which pages (`XmlActions.js:540`), except BulkPaymentCheck, limited by status and method | fine |
| Marble ArAgingSummary | two aggregate views over every open invoice, no limit (`ArAgingSummary.xml:36`, `:68`) | bounded by open invoices; a report |

- So the failure is not mostly "slow": on four BOSS lists it is **a list that is cut with nothing saying so**.
- Fix: (a) page Invoices, Features, Feature groups and Timesheets in the service (`ProductsLib.page`, or a find with limit/offset;
  Features and Groups should put the text filter in the find). (b) Allocations, Rates and Queue: return `capped` and show "Showing the first
  N", as `DueMaintenance.xml:63` and the accounting reports do. (c) The framework warning: in `form_rows`
  (`core/screen/sri/forms.rs:386`) log once per form and process a warning when more than N rows (a conf attribute of `screen-facade`,
  default 500) are rendered with no `{list}Count`/`PageMaxIndex` in the context. Not for csv/xlsx, `pageNoLimit` or streamed lists.
- A row cap in the form-list itself (the review's summary) is **not** recommended: it makes a fifth silent cut.
- Specs: none of these has a spec with more rows than a page. One spec per changed service with page size 2.
- Size S (warning), M (the four services), S (three captions). No dependency. Owner: none.

## A1-4 `{list}Count` is a reserved name — STANDS, and NEW-3 is its other half

- `boss/screen/Projects/Billing/Invoices.xml:57` and its caption `:105`; 45 lines in screens set `xCount` from a `.length`
  (grep `Count"? from="\w+\.length|Count = \w+\.length`), 22 of them for the list's own name.
- Fix: document the keys as the renderer's; show the bar when `PageMaxIndex` is present too (a `Count` alone is a caption). Check the
  `entity-find` path sets both: it does, all six (`core/screen/sri/sections.rs:400-410`, `paginate_parameters`). 92 + 13 + 1 lists have only a
  `Count` by name, so print the sites whose bar would go before changing the condition.
- The lint that pays: **page keys set for a name no form-list on the screen uses** (`payslipsPageMaxIndex` with
  `list="slipRows"`), see NEW-3.
- Java shows the bar for a `Count` alone. Deviation, fine.
- Size S. **LOCK** (what turns the bar on).

## A1-5 `header-dialog` default — STANDS

- Lists with find widgets in header fields: 222 `true`, 22 unset, 2 `false`. With none: 3 `true` (no effect), 2,591 unset.
  `tpl/ScreenQvt.js:1836`, `tpl/ScreenHtml.js:1476`, `tpl/ScreenQvtStatic.js:1456`, `:2239`; the terminal ignores it.
- A screen relying on today's default: the 22, whose find fields would move from the header row to a dialog. The sweep writes `false` on them.
- The default matters only when there are header widgets, so lists without one do not change (`needHeaderForm && ...`).
  ScreenQvtStatic does not go through `needHeaderForm`: guard it there or the static lists get an empty dialog button.
- Java: default false. Size S, cosmetic, 222 attributes. **LOCK** (schema default).

## A1-6 `drop-down@allow-empty` — PARTLY (the fault stands, the proposed inference mostly cannot work)

- The fault stands: with no `allow-empty` the first option is chosen on the server (`tpl/ScreenQvt.js:862-864`) and in the client
  (`runtime/components/base/webroot/screen/webroot/js/WebrootVue.qvt.js:4431`, `:4456-4458`). Counts: 5,514 drop-downs, 3,353 `true`,
  1,611 unset, 539 `false`.
- **Worse than the review says, for server-search drop-downs:** they come with no options, so nothing is picked until the user *opens* one;
  then `setNewOptions` calls `checkCurrentValue`, which takes the first row of the answer (`WebrootVue.qvt.js:4398-4432`). Opening and closing
  a picker, or typing two letters and leaving, sets a record nobody chose. 503 single server-search drop-downs are unset or `false`
  (BOSS 357, Marble 130, framework 16). Java's client does the same (`WebrootVue.qvt.js:1749-1773` there).
- **"Follow required" does not know the answer.** The renderer's `required` comes from the transition's single `service-call`
  (`core/screen/form.rs:1439-1453`, `core/service/define.rs:603-611`). Joined in the files, the form-single drop-downs that are unset or
  `false` are: 1,159 on a transition with no single service call (BOSS's `<actions>` transitions), 422 whose transition posts to the screen
  or is in another file, and of those with a service found only 131 required, 189 declared and not required, 79 not declared.
- Recommended, in this order:
  1. **Never take a remote first option silently** (S): in `checkCurrentValue`, when the options came from a server search, do not
     auto-pick unless there is exactly one and no term was typed; leave the field empty with the "Please select an option" rule that already
     exists (`:4312`). Same rule in the terminal client (docs/ui/TUI.md:407). `allow-empty="false"` sites then ask the user; a form whose
     service has the parameter required already refuses.
  2. **Find fields** (S): default `true` in a `header-field` (535 of 550 single ones write `true`; 12 unset and 3 `false` keep the old value written)
     and for `allow-multiple="true"` (already behaves so in the client).
  3. Leave the default for fixed option lists in forms (a currency, a type with a natural first value): flipping it changes about 1,450
     unset form-single drop-downs, most of which cannot be classified from the files.
- What changes for a screen relying on today: step 1 only, 503 pickers start empty. Specs that fill forms by parameters are not affected;
  client specs that rely on a pre-picked record are (run `test/client/` of BOSS once after it).
- Also ScreenQvtStatic reads `allow-empty`, `allow-multiple` raw, no `${}` (`tpl/ScreenQvtStatic.js:828-829`): see B1-1.
- Size S + S; the full flip would be L and is not recommended. **LOCK** for step 2.
- Owner: accept step 1 as a difference from Java? I recommend yes.

## A1-7 `dynamic-options` defaults — STANDS

- 2,288 sites: `true`/`0` 1,943 (85%), `true`/`2` 160, `true`/`1` 47, unset/unset 89, unset/`0` 23, `false` 22, `true`/unset 4.
  Schema `mr-xml-form.xsd:1692`, `:1699`; client default 1 at `WebrootVue.qvt.js:4298`.
- Relying on today's default: 112 sites with `server-search` unset; they filter in the browser. After a flip a transition that ignores `term` would stop
  narrowing as the user types. The four `true`/unset sites (Marble) would populate on open.
- Fix: flip both; the sweep writes `server-search="false"` on the 112. Keep `min-length` as documented on the 207 that write 1 or 2.
  The renderers must then pass `false`/`0` explicitly, because the component's own default is 1 and `serverMinLength` 0 must arrive as a
  number: `":server-min-length": at(dyn, "min-length") || null` (`tpl/ScreenQvt.js:888`) becomes the resolved value.
- "Let the answer decide" (the review's better idea) is not needed for this and is M; skip.
- Java: `false`/1. Size S. Depends on nothing, but do it in the same pass as A1-6 step 1 (both touch the same component). **LOCK**.

## A1-8 `text-line@size` documented as 30 — STANDS

- `mr-xml-form.xsd:1447` default 30; unset is full width (`tpl/ScreenQvt.js:648`, `tpl/ScreenHtml.js:325-327`, `tpl/ScreenQvtStatic.js:583-584`).
  420 sites write 30 (framework 228, BOSS 118, Marble 74). text-find unset is 30 (`ScreenQvt.js:833`).
- Failure: a narrow box on 420 fields where the author may have thought it was the default. Cosmetic.
- Fix: remove the schema default and say "unset fills the field". Do not change text-find (a find field in a header row should be narrow) and
  do not sweep the 420: whether narrow was meant cannot be told from the file. Size S (doc). **LOCK** (tools read schema defaults).

## A1-9 `text-find` options shown by default — PARTLY (flip is fine, the inference is wrong)

- 362 text-finds: 262 `hide-options="true"`, 14 `ignore-case`, 86 unset.
- The review's rule, "show them only where the list can honor them", would turn the options **on** for 211 fields that hide them today: 126
  Marble and 85 framework fields hide the options on lists fed by an `entity-find` with `search-form-inputs`, where they do work. Only
  51 hidden ones sit on service lists (BOSS 45).
- Unset ones that cannot work: 4 (`AiOptOut.xml:21` a test screen, `System/Visit/VisitDetail.xml:166`, `:168`, `:183`).
- Fix: flip the default to `true`, write `false` on the 82 unset entity-find fields, or leave it. Gain: 262 attributes less, 82 more.
- Size S, cosmetic, lowest value in A1. Java default `false`. **LOCK** if done. I would drop it.

## A1-10 sort arrows that do nothing — PARTLY (stands for 7 BOSS lists; the proposed fix is wrong)

- The seven: `boss/screen/CustomerService/Cases/Cases.xml:217`, `CustomerService/Returns/Returns.xml:133`,
  `Purchasing/Orders/PurchaseOrders.xml:207`, `Purchasing/Requests/PurchaseRequests.xml:152`, `Purchasing/Sourcing/QuoteRequests.xml:127`,
  `Purchasing/Sourcing/Quotes.xml:158`, `Purchasing/Suppliers/SupplierList.xml:338`. No `orderByField` in the file or the in-map
  (`SupplierList.xml:89-94`). Marble: 2 left by the same test (`FindParty.xml`, `BudgetReport.xml`), both `in-map="context"`, so the service may take it.
- **All seven are paged by their service.** Sorting in `form_rows` would fix none, or would order the 20 rows shown, which is worse than a dead arrow.
- Failure: the user clicks "Supplier ↑", the page reloads in the same order.
- Fix: pass `orderByField` and have each find take it against a short list of allowed fields, or remove `show-order-by` from the one column
  each has. Recommend removing it on Cases, Returns and Quotes unless asked, and supporting it on Suppliers and Purchase orders. Lint:
  `show-order-by` on a list whose screen never mentions `orderByField` and whose list is not an entity-find.
- Size S. No schema change.

## A1-11 right-align numbers — STANDS

- List displays with `currency-unit-field` or a number `format`: 1,186 `align="right"`, 93 unset (93%). `tpl/ScreenQvt.js:953-958`,
  `:1776-1777`, `:2780-2788`.
- **Correction:** for `text-line input-type="number"` in a list cell the practice is the opposite: 59 unset, 3 right. Leave inputs out.
- Relying on today: the 93 (a number in a text column, or a bare `format`). Sweep: print the 93, write `align="left"` where meant.
- One rule for both the head and the cell; the terminal gets it from the same helper. Java: left. Size S, cosmetic. **LOCK** (default).

## A1-12 formats repeated per field — STANDS (cleanup)

- `#,##0.###` 370, `#,##0.00` 180, `yyyy-MM-dd` on a display 133, `#,##0` 129, `#,##0.##` 78, `date-time type="date" format="yyyy-MM-dd"` 92.
  Default number format has 12 decimals (`crates/moqui-lib/src/format.rs:372-382`); auto fields get a type's format
  (`core/screen/form.rs:1605-1611`); date default `tpl/ScreenQvt.js:754`.
- Fix: a `display@format` that also takes a name (`quantity`, `amount`, `count`, `date`) mapped in one table in `crates/moqui-lib/src/format.rs`.
  No new attribute. Infer nothing from the service type: BOSS lists are built by scripts and carry no type.
- Size M with a sweep, S without. Additive, so it can come after the release. Low value now.

## A1-13 `input-type` number — STANDS, not recommended now

- 524 write `number`, 152 `text`. `tpl/ScreenQvt.js:647`, `tpl/ScreenHtml.js:306`, `tpl/ScreenQvtStatic.js:583`. The html renderer already gives a
  validated number `inputmode="decimal"` and `pattern` (`ScreenHtml.js:328`), which is the better default: a phone shows digits, the comma of
  a `de` user is accepted, and the mouse wheel does not change the value.
- Fix: give the qvt renderers the same `inputmode` instead of inferring `type="number"`. Size S, no schema change.

## A1-14 derive phone columns — STANDS, postpone

- 1,700 `columns type="mobile"` of 2,840 lists; type chosen at `tpl/ScreenQvt.js:3001-3004`. The explicit sets are what makes phone lists readable, and
  a guessed set can hide the needed column. Additive, can come after the release. Size L. Recommend: only a lint ("no phone columns on a main list").

## A1-15 `label@type` and muted styles — STANDS (cleanup)

- `p` 6,039, `span` 727, unset 495, `div` 857; 124 different style strings contain `m-muted` on 3,675 labels, the top five on 3,133.
  `labelTag` falls back to span (`tpl/ScreenQvt.js:938`, `ScreenQvtStatic.js:991`).
- The context default (`p` in widgets) changes 495 labels at most. The two label kinds (`hint`, `empty`) are additive. Size M. Cosmetic.
  The default is **LOCK**; the kinds are not. I would do the kinds in a theme pass and leave the default.

## A1-16 dialog widths — STANDS (cleanup)

- 26 distinct widths; unset 852, 560 347, 640 268, 520 249, 480 170, 720 130, 760 128 (the default). `mr-xml-screen.xsd:1285`. Named sizes are
  additive. Size S. Any time.

## A1-17 defaults written out — STANDS

- `drop-down allow-empty="false"` 539, `paginate="true"` 233, `container-dialog type="primary"` 362, `link btn-type="primary"` 238 (often meant, not
  redundant: unset is the auto tone), `date-period allow-empty="true"` 75, date format 92. The lint belongs with the helpers of "How to
  prove". Size S, after A1-1, A1-5 and A1-7.

---

## A2-1 the optional call — PARTLY: the need stands, the reason given is wrong, and one fault is worse

**Counts.** 983 `service-call ignore-error="true"` in screens and templates (get 606, find 229, check 76, preview 35); 966 with
`force-new`, 2 `force-cache`, 15 with no transaction attribute; 461 followed at once by a script that clears errors. Places: screen actions 895, section actions 45,
always-actions 26, transition actions 16, row-actions 1. `pushErrors` in screens and templates: framework 46, BOSS 62, Marble 36, PASS 3 (147).

**Wrong in the review.** "ignore-error leaves validation errors": `add_validation_error` pushes the text to `errors` as well
(`core/context/message.rs:315-330`; `docs/dev/JS-Service-Scripts.md:186` says so). `validate::clean` uses it
(`core/service/validate.rs:93-97`). `clear_errors` empties both lists (`message.rs:377-381`). So there is no validation gap to fix and the 461
following clears do nothing. They can be deleted by a script (a `<script>` whose only statement is `ec.message.clearErrors()` directly after an
ignore-error call) at any time.

**Right.** A refusal and a fault look the same: `XmlActions.js:411-418`. "Not available" is shown for a database error.

**Worse than said: it wipes what was there before.** If an error already stands, the call does not run
(`core/service/call.rs:579-582`), and the generated code then logs "Ignoring error running service" and clears **the earlier error**. The next calls
run and the widgets render. See NEW-1. Java's template has the same code (`XmlActions.groovy.ftl:64-68`).

### Design: `optional="true"` on `service-call`

Schema (`fw/xsd/mr-xml-actions.xsd:127`, beside `ignore-error`):

- `optional` boolean, default false: "A read the page can do without. It runs in a transaction of its own; when it refuses or fails,
  its errors are taken back and the actions go on."
- `failure-field` string: the name set to null when the call worked, else to the map below.
- Refused when the actions load (as `async="distribute"` is): `optional` with `ignore-error`, with `async="true"`, or with a `transaction`
  other than `force-new`/`force-cache`; `failure-field` without `optional`.

Generated code (`XmlActions.js` `serviceCallXml`): one more flag bit on `ec.service.callXml`, `XML_OPTIONAL = 64`
(`core/script/host/service.rs:473-479`), not generated push/pop text, so a script and the XML share one implementation. The same thing for
scripts: `ec.service.sync()....optional()` returning `{out, failure}`, which then replaces `AdminCalls.read` (about 34 calls in screens) and most push/pop probes.

What the host does, in order:

1. **Errors already stand:** the call does not run, the out-map is not set, the earlier errors **stay**, `failure` is
   `{kind: 'skipped'}`. No clear. This keeps "a service does not run while the request has an error", which guards and
   `FindDates.js` rely on.
2. **Transaction:** always `require_new_transaction`. With none in place that is a plain begin, with one it suspends it. It costs a second
   connection only inside a transaction (a transition, or a render from a service) and does not see the caller's uncommitted rows, as the probe
   section of `docs/logic/Services.md:79-105` says. A service declared `transaction="ignore"` gets ignore-suspend (`call.rs:71-87`).
3. Take `error_mark()`; run.
4. **Worked** (no error since the mark): results to the out-map, `failure` null.
5. **Errors since the mark:** `class_since(mark)`, then `take_errors_since(mark)` (removes the errors and their validation errors, keeps earlier
   ones). The out-map gets **nothing**, not the partial results `ignore-error` gives today.
6. **The framework's own authorization denial** (`err.denied()`, which passes `ignore-error` on purpose, `host/service.rs:540`): caught here, kind
   `unauthorized`. The call ran nothing and rolled back its own transaction, so nothing is granted by going on; `AdminCalls.read` does this already.

`failure` = `{kind, code, reason}`:

| kind | When | Log | reason | Page |
|---|---|---|---|---|
| `refusal` | refusals only, validation included | debug/info, one line | the service's words, its `CODE: ` prefix moved to `code`, at most 300 characters | nothing added |
| `unauthorized`, `authenticationRequired` | a denial or a refusal of that kind | info | "This is not available to you" | nothing added |
| `fault` | any fault among them | stays at error, with the error id | "This part of the page could not be loaded" | one `warning` message per request, not per call |
| `skipped` | errors stood before | none | null | nothing added |

**The classification needs one thing first.** `failure_kind` takes a plain `throw new Error('RECORD_UNAVAILABLE: ...')` for a *fault*
(`call.rs:960-981`), unless it carries `moquiRefusal`. About 185 throws in the services have a coded text and only some 20 places mark it. With
`optional` as written each "not yours" would be logged as a fault and put a warning on the page. So: a thrown error whose own
text starts with a code with an underscore and a colon is a refusal. Recommend doing it for `optional` only, with the rule moved from
`AdminCalls.js:14-23` (`reasonOf`) to Rust; doing it in `failure_kind` changes web answers from 500 to 400 and is a separate decision.

**What the section shows.** The call leaves no errors, so the section renders as usual. The author shows
`failure?.kind === 'fault' ? failure.reason : 'Not available'`; for the common detail screen add one shared
`template/` section ("Not available" with the reason and the link back) rather than a framework widget.

**`ignore-error`:** keep it, with the earlier-errors fault fixed: clear only what the call added
(`const mark = ec.message.errorCount()` before, take since after, or a flag bit in the host). Nothing can depend on the old behavior except by
accident; run `fw/test` and `core/service/inline_tests.rs`.

**Migration.** Opt-in. Order: the framework change; the 461 dead clears; the 895 screen-action `get`/`find`/`check` sites by script
(`ignore-error="true" transaction="force-new"` to `optional="true"`), after printing those that read a partial out-map (a call to a service that can
add an error and still set results: `preview#` and `validate#`, about 40, stay). The 16 transition sites are best-effort writes: keep `ignore-error`
and give them the reason (`Counts.xml:53`, `WarehouseCountParts.xml:199`, `WarehouseInspectionParts.xml:111`).

- Specs: new cases in `core/service/inline_tests.rs` (each row of the table, an earlier error kept, validation, a denial) and
  `core/screen/tests/always_errors.rs`. Existing: `inline_tests.rs`, `fw/test` message specs.
- Size M for the framework, S for the dead clears, M for the sweep. Collides with Redundancy A (probe helpers).
  **LOCK**: the attribute is additive and could come later, but the `ignore-error` fix changes behavior and belongs before 0.1.0.
- Owner: (1) the names `optional` and `failure-field`; (2) coded throws as refusals for `optional` only (recommended) or everywhere.

## A2-2 one error blanks the section — STANDS

- `core/screen/sri/sections.rs:578-583` writes the errors as bare text (`write_errors`, `:588-597`); later calls are skipped with
  `warn` (`core/service/call.rs:579-582`, and `:720-723` for a pre-service rule). Java is the same (`ScreenSection.groovy:151-156`).
- 1,287 `clearErrors(` in screens and templates (BOSS 783, framework 444, Marble 46, PASS 14). 75 BOSS screens use `FindDates.reportInvalid`, most as the last of their actions, so a
  mistyped date in a filter replaces the whole screen, the date field included, with the line "Invoiced: '2026-13-01' is not a valid date".
  The user has to go back.
- Fix, two steps:
  1. (S) `write_errors` writes a block, not bare text: in qvt/html a `container-box` of type warning holding the messages (encoded, NEW-2),
     in tui an `error` node as now. Same place, same condition, no change to which widgets run.
  2. (M) **Only validation errors stand** (every error also in `validation_errors`, none from a guard): render the widgets and show the messages
     at their fields, as a failed post does. A find form then keeps its fields. The services after the error did not run, so the lists are empty;
     `FindDates` already counts on that.
- **Not recommended: the review's "show the section's `fail-widgets`".** They mean "the condition is false" (StoreNotFound, "Please select a
  report"), were written without error text, and would turn a fault into "Not available" again, which A2-1 is there to end. It would also
  render author markup after a guard refused.
- Step 2 must not apply when an always-actions or pre-actions error stands (NEW-1's captured refusal).
- Safe without a sweep: step 1 changes only output that today is bare text. Tests: `core/screen/tests/always_errors.rs`, one per mode; client
  text expectations of error lines: `grep -rn "is not a valid" */test`.
- Size S + M. Not schema. **LOCK** in spirit (what an author may rely on).

## A2-3 success after a failed write — STANDS

- `core/screen/render.rs:2427-2434`: `service_actions` is guarded, `actions` is not (Java the same, `ScreenDefinition.groovy:1000-1007`).
- Recount over transitions with a single `service-call` and a `<message type="success">` in `<actions>`: 152 guarded by `hasError`, **39 not** (34
  bare, 5 under some other condition). Same number as the review. By file: dev-aide Settings 11, Repositories 4, Tasks 4, Analysis 2, Customizations 1,
  `System/Conf/Changes.xml:36`, the template `dev/template/kinds/dev-tool/screen/@Class@.xml:21`; BOSS `Commons/Settings/Account.xml:43`, `:67`,
  `:73`, `:82`, `Projects/Code/GitAccess.xml:32`, `:37`, `:42`, `Commons/Notifications.xml:66-81` (4), `Settings/Notifications.xml:25`, `:31`,
  `Settings/Preferences.xml:70`; Marble `PriceChange.xml:28`. Six more are unguarded with no single call.
- Failure: "Access token revoked" beside the error, on a token that still works.
- Fix: in `messageCall` (`XmlActions.js:226-231`), for a type that is `success` or holds `${`, generate
  `if (!ec.message.hasError()) ...` (for `${...}` test the expanded type). It serves `<message>` and `<return type="success">`. Keep it to XML: a
  script's `addMessage(text, 'success')` stays as written.
- Who relies on today: nobody found. In services too a success message with an error standing is never wanted; the generated code is the same.
- Also fix the template and delete the 152 guards at leisure. Tests: one case in `core/script/host/tests.rs` or the XmlActions spec, one transition case
  in `core/screen/tests/`.
- Size S. On the security plan as G:A2-3 (`plans/Security-Review2.md:365`): do it once. Not schema.

## A2-4 transition `read-only` — PARTLY (stands; the proposed cure is right for GET, wrong for one link)

- `core/screen/definition.rs:468-474`, `render.rs:2079`, `:2467-2492`, `:3105-3122`, `urls.rs:605`, `:1109-1116`, `tree.rs:228-235`; schema
  `mr-xml-screen.xsd:417-420`. Also new since the review: `core/screen/reads.rs:191` uses it for what Assist may open, an eighth job.
- GET transitions with actions: 392 `read-only`, 2 not (`basic-comms/screen/BasicComms/Chat.xml:971` `viewOnceFile`, `boss/.../DriveSettings.xml:60` `exportZip`).
- The five anchor links still there: `Ship.xml:479`, `:633` to `labelPdf` (:36); `Assortment.xml:165` to `reviewPublication` (:48);
  `SendingProfiles.xml:149` to `checkProfile` (:57); `DriveSettings.xml:246` to `exportZip` (:60). All pass parameters, so each is answered
  400 "Cannot run screen transition with actions with URL parameters" (`render.rs:2486-2491`).
- **`checkProfile` writes**: `check#SendingProfile` with `refresh:true` keeps the check as the profile's last
  (`mantle/service/mantle/party/MessageServices.xml:517-521`). It must become a POST (`link-type="hidden-form-link"`), not `read-only`.
  `exportZip` writes a temporary file on the server; its own comment calls that a write (DC-UI-041). A GET started by another site could then
  fill the disk, so make that link a POST too, or accept it as read-only with the tarpit. `labelPdf` and `reviewPublication` are reads.
- Why no test saw it: the specs call these by `ec.screen.makeTest()`, which renders with `enforce_request_checks: false`
  (`render.rs:306`, `boss/test/Commons/Files.spec.js:377`).
- Fix: `method="get"` implies `read-only` in `definition.rs:468` (changes exactly the two above, so settle `exportZip` first); write the jobs in the
  schema doc; a lint for an anchor or anchor-button link to a transition of the same file with actions and not read-only; a lint for a `read-only`
  transition whose single service has a verb that writes (create, update, store, delete, send), which answers the security plan's G:A2-4.
- Java: `method="get"` implies nothing. Size S. **LOCK** (`method="get"` meaning; `authz-action` becomes `view` for such a transition).

## A2-5 `link-type` sets method and look — STANDS (leave it)

- `anchor` 1,698 in lists and 1,184 outside, `anchor-button` 649, unset 1,383, `hidden-form-link` 500, `hidden-form` 413. `urls.rs:1109-1116`,
  `tpl/ScreenQvt.js:1114`, `:1150`.
- In a list an `anchor` to a screen restates auto; to a transition that is not read-only it does not (auto would post). So the lint must look at
  the target, not at the list. A new `look` attribute is additive and adds a second way to say the same. Recommend the lint only (S), no new
  attribute. Not locked.

## A2-6 `default-response` required by the schema — STANDS

- 1,758 bare `type="none"`; none of 6,272 transitions omits it. Runtime: `definition.rs:480-483`. Schema `mr-xml-screen.xsd:376`.
- Fix: `minOccurs="0"` and one line of doc. An error still answers with its errors (`render.rs:2622-2633`). Size S. Loosening, so not locked.
- A caution: a transition that forgot its response would no longer be reported. Lint: no response, and neither `sendJson`, `sendText`, `sendBytes`, `sendResource`,
  `sendRedirect` nor `web-send-json-response` in its actions.

## A2-7 the terminal's placeholder for browser-only markup — STANDS

- `tpl/ScreenTui.js:1920-1923`, `crates/moqui-tui/src/ui/draw.rs:836-846`. Empty `[]` twins: 231 (BOSS 129, framework 91, Marble 11). Render-modes
  with no tui text outside PASS: 88.
- Fix: `render-mode@tui="none"`, default the placeholder, and a placeholder text that names the enclosing box title or the screen. Do not guess
  "markup-only": a hidden browser-only panel is what the placeholder is for. Additive. Size S, sweep S (scripted: a tui text that is only `[]`).

## A2-8 delete links not danger — STANDS (recount lower)

- Same-file targets whose service verb is `delete`: 102 links and submits; 59 confirmed and not danger, 8 neither (the review: 62 and 8).
  The 8: `System/Print/Printer/PrinterList.xml:95`, `System/Settings/Themes.xml:240`, Marble `Request|Project|Task/EditWikiPages.xml`
  (:74, :79, :73), `MyAccount/User/ContactInfo.xml:74`, `:101`, `:128`.
- Failure: one click deletes a printer, a theme color or a contact with no question.
- Fix: the 8 by hand (S), now. The automatic tone: resolve in the one link helper when `btn-type` is unset and the transition's authz action
  (`render.rs:2443-2450`) is `delete`. Text links in lists get red text, which BOSS's row "Remove" links may not want: restrict it to buttons.
  Not locked: visual.

## A2-9 `return error="true"` with no message — PARTLY (no leak found)

- `XmlActions.js:657-664`. Three sites: Marble `ViewReport.xml:29`, and BOSS `Purchasing/Bills/MatchExceptions.xml:77` and
  `Accounting/Payables/LegacyMatches.xml:44`.
- **ViewReport's open question, answered:** after the empty return the widgets render, but the report list is in a nested section with
  `condition="ddugList?.length > 0"` and its fail-widgets say "You are not in a group allowed to see Report ..." (`ViewReport.xml:46-60`). No rows show. What shows is
  the "Download JSON" dialog, whose transition has no group check: NEW-5.
- The two BOSS sites add the real error just before (`reportInvalid`), so "always add a generic refusal" would add a second line there.
- Fix: with `error="true"` and no message, add "This is not available to you" **only when no error stands**. Java adds nothing. ViewReport then shows the generic line
  in place of its better one: give it a message instead. Schema doc. Lint optional. Size S. **LOCK**, mildly.

## A2-10 `menu-image-type` — STANDS

- `icon` with an icon name 571, unset with a path 25, no other mix. `core/screen/menu.rs:55-64`, schema `mr-xml-screen.xsd:65`.
- Fix: unset and no `/` and no `.` in the value is `icon`. Nothing relies on an image path without both. Java: `url-screen`. An icon given as CSS classes
  ("fa fa-home") also has neither, good. Size S. Not a break; the sweep of 571 is optional.

---

## B1-1 expressions decided by each renderer — STANDS

- Static-typed attributes that hold `${}` today: `container-dialog type` **31**, `container-box type` 16, `link btn-type` 16, `submit type` 3, `link url-type` 2,
  `dynamic-dialog type` 1. The review had 32.
- The terminal writes `btn-type` and `container-box type` raw (`tpl/ScreenTui.js:434`, `:1852`); an unknown name is no tone
  (`crates/moqui-tui/src/theme.rs:77-87`). The failure: 32 warnings and primary buttons look plain in the terminal. Mild.
- `paginate="${!outageTab}"` (`boss/template/MaintenanceDowntimeParts.xml:128`) is compared raw in three renderers: never off.
- **Also ScreenQvtStatic reads `allow-empty` and `allow-multiple` raw** (`:828-829`) where ScreenQvt expands (`ScreenQvt.js:849-850`): the 11 drop-downs with
  an expression lose it on a server-static screen. Whether one of them is on such a screen was not checked.
- The check that should have caught it skips any value with `${` (`crates/moqui-devkit/src/check.rs:283-286`, `refs::is_literal`).
- Fix: now (S): `S.expandNoL10nExpr` for the two terminal attributes and the two static-renderer flags; `paginate` through one helper. Then (M): type these attributes
  `color-context-expandable` and `boolean-expandable` in the schema, add `S.attrText`/`S.attrFlag` in ScreenSupport.js for all four, and a
  `schema.static-expression` warning in `check.rs` for `${` in an attribute whose type is a plain enumeration or `boolean` (the digest already has `open_values`).
- Tests: one fixture screen with all of them in `core/screen/tests/`. Size S + M. **LOCK** for the schema types (tightening later breaks files).

## B1-3 `makeCondition` — STANDS

- `core/script/host/conditions.rs:408-415`: any join operator other than `or` is AND. 73 `and` and 163 `or` literals in the code, none else (grep of 2,252
  calls). Java has the same default (`EntityConditionFactoryImpl.groovy:144`). Ends in `, true)` 214, `, false, true)` 61, `, true, true)` 2.
- Failure today: none found; a typo (`'OR '`) would widen nothing but narrow a find silently.
- Fix: an unknown non-empty operator is an error in `join`, also for the third and fourth arguments. Leave the booleans; a lint for the fifth toward `.ignoreCase()`
  is optional. Size S. **LOCK** (an error where there was none).

## B1-4 `setFields(map, true, null, null)` — PARTLY (count overstated)

- 612 lines today (579 at the review's commit), not 940: the review's pattern also took other calls that end in `true, null, null`. In
  components outside tests 328 (framework 297, Mantle 19, BOSS 12); the rest are tests and crates. `setAll(` is used on 89.
- None, cleanup. Generated code at `XmlActions.js:625`. Size S. Do it only when a file is open anyway.

## B1-5 keywords in `service-call` — STANDS

- `XmlActions.js:316-318`, `:378-394`, `:400-410`. In files: `in-map="context"` 423, `"true"` 140 (screens only); `async="true"` 3 in screens.
- Failure: `out-map` on an async call is dropped and the next line reads null. Fix: refuse it when the actions load, as `async="distribute"` is. The rest is Java's; document. Size S. **LOCK** (load error).

## B1-6 time units in the conf — STANDS

- Of 107 time-like attributes, 16 give no unit in name or doc: `webapp@websocket-timeout` (ms by its value), `web-protection ban@duration`, LLM `endpoint@connect-timeout`,
  `push@timeout`, `a2a@blocking-wait`, `mcp@call-timeout`, `mcp@approval-wait`, `gateway@timeout`, `email-client@idle-max`, `registrar@min-expires`, `max-expires`,
  `default-expires`, `nat-expires`, `dev-aide@git-network-timeout`, `edge-limits@unverified-waiting` (may be a count), `transaction-facade@use-statement-timeout` (a boolean, fine).
  Lines in `mr-moqui-conf.xsd`: 804, 1037, 1738, 1948, 1964, 1991, 1998, 2048, 2265, 3003-3006, 4066.
- **Before 0.1.0 rename instead of aliasing**: the conf names are not published yet and aliases live for ever. Rename the two that clash with a same-named one in another unit (`endpoint@timeout`
  ms against `session-config@timeout` minutes) only if Java conf files are not read; both are Java's names, so I would document those two and rename only
  MR's own. Size S. **LOCK**, the strongest in this group. Owner: rename MR-only names now? I recommend yes.

## B1-7 conf switches and "empty" — STANDS

- `mr-moqui-conf.xsd:856` (empty turns it off), `:2354` (dev/true/false, empty is off and logged), `mr-common-types.xsd:48` (`endpoint-enabled`), `:2346` (offer/always/off).
- Fix: use the existing `endpoint-enabled` union, renamed `switch`, for the dev-gated ones; one sentence on empty for each. Size S. **LOCK** where a word changes (`off` to `false`).

## B1-8 `setup` taken as read-only — PARTLY (stands; smaller than said)

- `core/screen/statics/report.rs:388-394`, `mr-service-definition.xsd` read-only doc. Eight `setup#` services: PersonalKey, AcmeName, GitLfs, UserAuthcFactorTotp and
  ProjectDocs write; UserOrganizationInfo, ClientProjectInfo and BOSS StoreScope only fill the user context.
- It is a report for the author of a server-static screen, not a runtime gate. In the files only the three reading ones are called from `always-actions` or
  `pre-actions`. So no user sees anything.
- The newer check of what Assist may open has the list right: `get`, `find`, `search`, no `setup` (`core/screen/reads.rs:341`).
- Fix: one function for both (`service::define::reads_only(name)`), verbs get, find, search; mark the three `read-only="true"` in the same change, else every BOSS app root
  is reported. `search` is new for the static report: check `search#` services for writes first. Size S. Not schema, but the XSD sentence changes.

## B1-9 the attribute name `type` — STANDS (doc only)

Read: the declarations at the review's lines are still there (`mr-xml-form.xsd:836`, `:241`, `mr-xml-screen.xsd:1147`, `:1910`). No change proposed beyond docs and new names. None, cleanup. Drop from the plan.

## B1-10 union signatures — STANDS (cleanup)

- `fw/service/org/moqui/ui/UnitServices.xml`: get#UnitContext (:3), store#Unit (:42), store#UnitConversion (:81), preview#UnitConversion (:120). `ConstitutionServices.xml:104-136`: its
  operations are named in the description, with what some need. None seen by a user; a tool list for an agent shows 17 parameters for a read.
- Fix: UnitServices its own parameters, S. Constitution: leave.

---

## C-1 `like` on a `text-fts` field becomes a full-text search — STANDS

- `crates/moqui-db/src/sql/condition.rs:825-888`, called from `compare` at `:695-701`, also under ignore-case. Java's `FtsSql` the same.
- Code confirms each loss the review tested: words under 3 letters are dropped (`fts_words`, `:1009-1016`), `_` and `%` are stripped, the rest goes to
  `plainto_tsquery('english', ...)` **and** a `LIKE` per word.
- Worse for script authors: the same `like` is a substring on sqlite (`fts-style="none"`) and on a view alias (`:831`), and stemmed words on Postgres and MySQL.
- Fix: `like` is SQL LIKE. The rewrite goes, with no attribute to bring it back: the only caller is C-2, and a setting nobody turns on is one more path to keep. The full-text
  operator stays `matches` (C-9). Delete `fts_like`, `fts_prefix_only`, `fts_has_han`, `fts_words` and their tests.
- For the Java import: nothing changes in stored data. Add a row to `plans/Parity-Diffs.md`.
- Size S. **LOCK** (what `like` answers).

## C-2 the Assist drawer's search — STANDS

- `crates/moqui-llm/src/assist/read.rs:408-414`: `title` LIKE or `searchText` LIKE, the second rewritten. "or" finds, "ord" does not, "order" does. Softer than said: the title still matches by
  substring, and an untitled conversation's title is its first line (`assist/write.rs:228`).
- Also today "invoice march" is one phrase for the title. Fix: after C-1, one condition per word, each `title` or `searchText`, escaped. Size S. A spec in moqui-llm's
  assist tests with "ord", "the" and "1234".

## C-3 `AgentSkill.body` is `text-fts` and nothing queries it — STANDS

- `fw/entity/AgentEntities.xml:647`; no find on `body` in `crates/moqui-llm` or the services. Cost: a generated column and an index on a small table. Fix: `text-very-long`. `searchText` (`:196`)
  too once C-1 and C-2 are done; then `text-fts` has no user but the test entity. Size S. **LOCK** (a column type; on a live database the `_tsv` column is left behind).

## C-5 the internal inbox LIKEs bodies — STANDS, low

- Mail: the search facade first (`EmailClientServices.xml:1710-1718`), LIKE when it is not there (`:1731`). Internal messages: always LIKE on `subject` and `body`
  (`mantle/service/mantle/party/CommunicationServices.xml:825-830`), though `MantleCommunicationEvent` indexes them (`15-seed-initial/Documents.xml:98`).
- Failure: one box, two ways: "invoices" finds the mail that says "invoice" and not the internal message. And a scan of all bodies as they grow.
- Fix: ask the facade for ids (as mail does at `:1661`) when it is available, keep LIKE as the fallback and for `-word`. The scope conditions stay in the find. Size M. Not locked.

## C-7 LIKE escaping — STANDS

- 109 places escape by the same replace of `[\\%_]`, in 107 files, each its own copy (`likeText`, `like`, or inline). About 220 lines build `%term%` with no escape (grep
  `'%' +`, `` `%${ ``, outside tests), among them `EmailClientServices.xml:1566`, `CommunicationServices.xml:704`, `ContactBookServices.xml:685`, and text-find's `contains` and `begins`
  (`crates/moqui-entity/src/entity/search_form.rs:363-364`).
- Failure: a search for "50%" or "A_1" finds too much. Not injection.
- `ESCAPE` is never written (no hit in condition.rs). Postgres and MySQL take the backslash by default; **sqlite does not**, so every escaped search for `_` or `%` there finds nothing.
- Fix: operators `contains`, `begins` in `condition.rs` (and `not-contains`), which escape and write `ESCAPE` for the dialect, and `ec.entity.conditionFactory.makeContains(fields, text)`: every word, ignore case, any
  of the fields. text-find uses them. Then Redundancy C1-10/B2-16 replace the 109 copies. Do it with C-1. `operator-entity` in `mr-common-types.xsd:103` gets the names.
- A Java name to mind: `contains` is already a `text-find` operator with this meaning, good.
- Size M, sweep L. **LOCK** only for text-find's behavior.

## C-8 docs promise databases the code does not do — STANDS

- `mr-moqui-conf.xsd:3747-3764`: h2-native, mssql-contains, oracle-text, and "A missing index falls back to SQL LIKE". Code: those styles fall to LIKE in `fts_like`, are an error in `matches`
  (`condition.rs:913`), and a missing `_tsv` column fails the find (`:831-832`). The conf still sets `mssql-contains` and `oracle-text` (`MoquiDefaultConf.xml:2251`, `:2377`); moqui-drivers has postgres, mysql and the embedded one.
- Fix: keep the two values that work plus none; say that the column must exist. Size S. **LOCK** (an enumeration).

## C-9 the name `matches` — PARTLY

- `matches` in a find is **full text** (`condition.rs:225`, `:890-918`) and no component uses it. `matches` is a regular expression in the `compare` operators (`mr-common-types.xsd:101`), in a
  parameter's validation (`mr-service-definition.xsd:396`) and in mail rules (`EmailClientServices.xml:4880`). The script API does not take it at all: `comparison` answers "unknown condition operator matches"
  (`conditions.rs:68-100`), so it is reachable from Rust only.
- Fix: rename the Rust condition `full_text`/`FullText` and expose nothing until someone needs it: the search facade is the full-text API. This also removes the review's "usable from XML, JS, REST and text-find", which
  would add a second search API. Size S.

## C-10 trigram index for leading-% LIKE — STANDS, postpone

- No index support in the entity schema; `pg_trgm` is used only by the facade's fuzzy match (`core/search/postgres/compile.rs:584`). Additive: an index attribute later. Needs `CREATE EXTENSION` rights and a measured
  table. Not in this plan.

## C-11 note search with no limit — STANDS

- `mantle/service/mantle/party/PartyNoteSearch.js:37-60`: every note whose body has the term, then an access check each, then every party id joined into a query string as `partyId:"..." OR ...` (`:55-58`).
- Failure: a common word ("call") on a large instance reads every note and sends a query with thousands of ids; the search is slow or fails, and the party list with it.
- Fix: a limit (500 newest notes, 200 parties) and a flag so the list can say it, and skip terms under 3 letters. The order must be newest first. Spec: `mantle/test/search/MantleSearch.spec.js` has the note cases; add one over the limit with the limit passed in.
- Size S. Not locked.

---

## NEW items

### NEW-1 `ignore-error` and a bare `clearErrors()` erase a guard's refusal (security, S to fix in the framework)

- Screens refuse a hidden record in `always-actions` with `<return error="true">`. The render relies on the error still standing when the widgets are due
  (`core/screen/sri/sections.rs:578`). Nothing stops the screen's own `<actions>` from running (`:548-565`) or from clearing it.
- Live by reading: Marble `Project.xml:35` refuses a project the user may not see "on any screen or transition under here". `Project/EditRepositories.xml:49-50` runs
  `try { ...get#GitCloneUrls... } finally { ec.message.clearErrors() }` for each linked repository. With one link or more the refusal is gone and the screen shows the hidden project's
  repositories, branches, heads and linked refs, and the list of all repositories. Rendered within its parents the parent stops first; asked for **by itself** (`lastStandalone`, as the
  qvt client does between tabs) only the parents' always-actions run.
- Latent: Marble `Customer/EditCustomer.xml:33` with the ignore-error call at `:189` (saved today by a second check that the person is a customer); `System/Llm/Models/BuiltInModel.xml:56` (first call, shows nothing).
  The same in a transition: an ignore-error call in `<actions>` is skipped, then clears the guard's error, and the next calls run.
- Fix in the framework, not in the screens: after the always-actions and pre-actions of the path (`render.rs:1285-1350`, `:2262-2272`), when an error stands, keep it as the request's refusal: a render writes it and runs no
  `<actions>`; a transition runs neither its service-call nor its `<actions>` and takes its error-response. The rule "actions always run so they can handle an error" is about the transition's own service call.
  `send_refusal_if_errors` is the same answer for data requests. Also the `ignore-error` fix of A2-1.
- Risk: a screen whose always-actions leave an error and whose actions clear it on purpose. Ten screens add an error in always-actions (script `s16.py`); none of their children does this on purpose.
- Spec: `core/screen/tests/always_errors.rs` has the fixtures; add an `ignore-error` call and a `clearErrors()` to the guarded screen's actions. Then one Marble case in
  `test/RecordScreenScope.spec.js`.

### NEW-2 error text in a qvt render is compiled by Vue (security, S)

- `write_errors` writes `encode_html(errors)` (`core/screen/sri/sections.rs:588-597`); `encode_html` (`core/screen/sri/mod.rs:205-218`) does not touch `{`. The sibling for render failures does, for exactly this reason
  (`:91`). A merged qvt response is a Vue template (`WebrootVue.qvt.js:1103-1121`), and the default policy allows `unsafe-eval` (`MoquiDefaultConf.xml:840`).
- Error text quotes the request: "Value entered ({0}) could not be converted to a {1}" (`core/service/validate.rs:242`, `:711`, `:740`), and
  `title + ": '" + text + "' is not a valid date"` (`boss/template/FindDates.js:64`), put in the errors by 75 BOSS screens.
- So a link such as `.../BlogPosts?postedDate_from={{...}}` would run its expression in the signed-in user's page. By reading, not tried.
- Fix: in `write_errors` use the Vue branch of `write_failure` (one shared function). Check the other writers of `encode_html` in a qvt render (`:617` writes a title only). Test beside
  `core/screen/tests/qvt.rs:717` `request_text_that_looks_like_an_interpolation_is_not_one`.
- Do first. Independent of everything else.

### NEW-3 BOSS People: lists that stop at the first page (behavior, S)

- The service answers page keys named for its own out list, the screen copies the rows to another name and the keys under the first name, so `isPaginated` never finds them and no bar is drawn, in the browser or the terminal:
  `Payroll/Payslips.xml:38-44` (`payslips*` keys, `list="slipRows"` at :116), `PayRuns.xml:48`, `PayAdjustments.xml:115`, `PayAssignments.xml:133`, `PayComponents.xml:55`, `PayGroups.xml:88`, `PayStructures.xml:48`,
  `PayRunDetail.xml:147` (two lists), `Staffing/PayGrades.xml:69`, `Time/HoursForPay.xml:81`. All write `paginate="true"`.
- Failure: payroll sees one page of payslips and no sign of more. A pay run's population over one page cannot be paged.
- Admin's lists (Users, Invitations, LifecycleOperations, Organizations, 50 rows) have the same shape but say "Showing 50 of N; narrow the search". Devices, Connections and Imports were not followed to the end.
- Fix: name the rows as the service does (`payslips`, with the extra fields mapped in), or name the keys for the list. Lint as in A1-4. Spec: one per screen family with page size 1 that looks for the next page's link; none exists.

### NEW-4 Chat: a view-once photo cannot be opened in the browser (behavior, S)

- `basic-comms/screen/BasicComms/Chat.xml:971` `viewOnceFile` is `method="get"` with actions and no `read-only`; `Chat.qvue:4552` fetches it with `?chatAttachmentId=`. `insecure_transition` answers 400 (`render.rs:2467-2492`).
  The client then says "This view-once photo is no longer here" (`Chat.qvue:4564`), after `openViewOnce` has recorded the view, so it is lost.
- The spec covers the services only (`fw/test/ChatViewOnce.spec.js`); I found no client spec that opens one. By reading; one request settles it. Desktop and mobile embed a precompiled copy of the same screen.
- Fix: `read-only="true"` now; A2-4 makes it automatic. Add a client spec.

### NEW-5 Marble's report screens export any data document (security, to judge)

- `ViewReport.xml:20` and `QuickViewReport.xml` include `DocumentExport.json` (`tools/screen/Tools/Data/Export.xml:132-156`), which takes `dataDocumentId` and asks no group; the screens ask `DataDocumentUserGroup` only for showing the list.
  Tools' own use is documented as having no check beyond the screen (`docs/security/Attack-Surface-Tools.md:117`), but there the screen is an administrator's. QuickViewReport is granted in `marble/data/ZmeMarbleErpSetupData.xml:34`.
- `authz-action="update"` on the transition narrows it to users with update on the screen. Not checked: who has that, and whether entity authorization inside the export stops it. Java has the same.
- Fix: in the included transition, refuse a document no group of the user reads, unless the user is in Tools. Belongs with the security plan.

---

## Harder to change after 0.1.0

1. Conf names and units (B1-6), switch words (B1-7), `fts-style` values (C-8).
2. What `like` answers on `text-fts`, and the column types (C-1, C-3).
3. Schema defaults: `skip-form` (A1-1), `header-dialog` (A1-5), `server-search`/`min-length` (A1-7), `allow-empty` in header fields (A1-6 step 2), `size` (A1-8), `align` (A1-11).
4. Behavior of guards and errors: NEW-1, `ignore-error` clearing only its own, `method="get"` read-only (A2-4), errors where there were none (B1-3, B1-5), expandable types (B1-1).
5. Can wait, additive: `optional` itself (A2-1), `render-mode@tui` (A2-7), format names (A1-12), dialog sizes (A1-16), `default-response` optional (A2-6), trigram (C-10), phone columns (A1-14).

## Suggested order

NEW-2, NEW-1, NEW-4 and A2-3 (each S) first; NEW-3 and the A2-4 links; then A1-1 + A1-5 + A1-7 + A1-6 step 1 as one pass over the four renderers with the resolver script; C-1, C-2, C-3, C-8, C-9 as one; A2-1 and A2-2; the conf
names (B1-6, B1-7) before the release whatever else slips.

## Not checked

- Nothing was run: NEW-1 to NEW-5 and the 400 answers of A2-4 are from reading.
- `row-actions`, forms built by `extends` across components, and templates with expressions as transition names in the counts; the link and transition joins are same-file only.
- `in-map="context"` services behind Marble FindParty and BudgetReport for `orderByField`.
- Whether any of the 11 expression `allow-empty` drop-downs is on a server-static screen.
- The html renderer's client script for drop-downs, desktop and mobile clients beyond the shared component.
- The 305 form-lists whose `list` is an expression, for growth. Of BOSS's main lists I read the services named in A1-3, not all 105. SurveyResponses, CostHistory, SupplierPrices and the marketing reports were not followed.
- sqlite's LIKE escape: from SQL's rules and the missing `ESCAPE`, not tried. C-1's losses on Postgres are the review's test plus the code.
- B1-7 and B1-10: spot checks, not every field or service.
