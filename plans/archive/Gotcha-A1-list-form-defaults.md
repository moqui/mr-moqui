# A1. Screen defaults for lists, forms and inputs

Read at mr-moqui 8f4ff59, mr-boss 10e5445, mr-marble 89e9ce2, mr-pass 0ae3502 (Mantle has no screens). Counts come from
XML-parse scripts in /home/user/scripts/A1/ (fl.py, pg.py, dd.py, lbl.py, al.py) over every `screen` folder of mr-moqui
`runtime`, BOSS, Marble and PASS; they are counts, not one-by-one reviews. Paths are repo-relative to /home/user/src.

## 1. Summary

- Three list defaults can be inferred and should stop being written: `skip-form` is exactly "the list has no
  `transition`" (2,338 of 2,338 skip-form lists have none, the TUI already infers it), `header-dialog` is true on 220 of 243
  lists with find widgets, and `field@align="right"` is on 94% of list displays with a currency or number format.
- `paginate` does not do what its name says. The Rust form-list never cuts a list into pages; the attribute only hides the
  page bar when the list has page keys. About 1,260 of the 1,763 `paginate="false"` lists have no page keys anywhere, so it
  changes nothing there; where keys exist it hides the bar in the browser but not in the TUI. Main lists on growing tables
  (all invoices, all timesheets) are loaded whole.
- `drop-down@allow-empty` does three jobs (empty option, required check, silently pick the first option); 61% of drop-downs
  turn it off, and its default is the opposite of `date-period@allow-empty`.
- `dynamic-options` defaults (`server-search="false"`, `min-length="1"`) are the opposite of the house rule written on 84%.
- Two schema defaults are not what the renderers do: `text-line@size` says 30 but unset means full width (406 screens write
  size="30" believing it is the default), and `text-find` options show though most lists cannot honour them.
- Sort arrows (`show-order-by`) on service lists that take no `orderByField` do nothing: 16 candidate lists, 2 verified.

## 2. Findings

| ID | Kind | What | Evidence | Proposal | Size | Risk |
|---|---|---|---|---|---|---|
| A1-1 | bad default (inferable) | `form-list@skip-form` defaults false; set true on 2,338 of 2,652 lists (89%). Every one of them has no `transition`; no list has skip-form with a transition. 28 lists have neither, and get a row `<m-form>` per row and hidden copies of their displayed values for nothing | Schema mr-moqui/runtime/components/base/framework/xsd/mr-xml-form.xsd:490; row form per row ScreenQvt.js:2022-2028, :2042; hidden copies `alsoHidden = ... && !st.skipForm` ScreenQvt.js:976, :1011; TUI already infers `hasForm = !!attr(node,"transition") && skip-form !== "true"` ScreenTui.js:1288; lint mirrors the attribute crates/moqui-devkit/src/screen_lint.rs:817-822; 28 examples e.g. runtime/components/base/tools/screen/Tools/Schema/Entity.xml (FieldList, RelatedEntities) | Row forms only when the list has a `transition` (or `multi`), in qvt, html and qvt-static as in the TUI; keep `skip-form="true"` as an override, stop writing it; lint the redundant attribute | S | Low: a list with no transition has nothing to post. Check the 28 for widgets that read the row's `formProps` |
| A1-2 | hidden behavior | `paginate` only shows or hides the page bar, and only when the list has `{list}Count`; the Rust form-list never pages a list itself. 1,263 of 1,763 `paginate="false"` lists have no `{list}Count`/`PageMaxIndex` anywhere in the stack (the attribute changes nothing); where a service does page, `paginate="false"` hides the bar in qvt and html, but the TUI ignores the attribute and still pages | `isPaginated` ScreenQvt.js:1535-1541, ScreenHtml.js:1209-1210; TUI reads the keys with no `paginate` check ScreenTui.js:1610-1622; `form_rows` takes the whole list crates/moqui-core/src/screen/sri/forms.rs:386-412; schema "Indicate if this form should paginate" mr-xml-form.xsd:461-463; rule "Pagination comes from the service ... a short, bounded list is paginate=false" docs/dev/Practices-App-Dev.md:533-537 | Make the default "auto" (bar when page keys exist) and drop `paginate="false"` from lists with no keys; rename or document the attribute as "show page bar"; make the TUI honour an explicit `false` or lint `false` + page keys as an error (rows past page 1 unreachable in the browser) | M | Low for the doc and lint; the rename touches 1,992 sites |
| A1-3 | default that bites | No cap or warning for an unpaged list. Main lists with filters, column picker and CSV load every row of growing tables: all invoices of all projects, all timesheets, all categories. 84 `paginate="false"` lists also carry `select-columns`, `header-dialog`, `saved-finds` or `show-csv-button`, i.e. are main lists | mr-boss/screen/Projects/Billing/Invoices.xml:56-57, :106 over find#InvoiceRows, which reads every invoice id and its rows mr-boss/service/ironstone/projects/BillingServices.xml:395-404; mr-boss/screen/Projects/Time/Timesheets.xml:47-51, :98; mr-boss/screen/Products/Categories/List.xml:45-46, :54; the renderer already counts rows forms.rs:452-462 | Dev-mode warning when a form-list renders more than N rows (conf, e.g. 500) with no page keys; page the BOSS main lists through the service (`ProductsLib.page` pattern, Practices-App-Dev.md:534) | S (warning), M (lists) | Low |
| A1-4 | hidden behavior | `{list}Count` is a reserved name: setting it turns the page bar on. 55 screen scripts set `xxxRowsCount = xxxRows.length` for their own captions, and then need `paginate="false"` to hide a bar that would be wrong | mr-boss/screen/Projects/Billing/Invoices.xml:57 and its caption :105; Products/Categories/List.xml:46; Projects/Reports/Sprints.xml:118-119; check ScreenQvt.js:1537 | Document the page keys as the renderer's (Practices "What the engine does"); show the bar only with `PageMaxIndex` too, or name captions otherwise; lint `xCount = x.length` | S | Low |
| A1-5 | bad default (inferable) | `form-list@header-dialog` defaults false; 220 of the 243 lists that have find widgets in header fields set it true; 3 set it with no header widgets (no effect) | Schema mr-xml-form.xsd:497; `cfg.headerDialog = needHeaderForm && header-dialog === "true"` ScreenQvt.js:1836, ScreenHtml.js:1476; TUI ignores it (no use in ScreenTui.js) | Default true; the 23 lists with inline header filters write `header-dialog="false"` | S | Low, visual |
| A1-6 | overload / bad default | `drop-down@allow-empty="false"` (default) means three things: no clear button, a "Please select" rule, and the first option silently chosen when there is no value, both when the page is written and in the client. 3,111 drop-downs (61%) write `true` to escape it, 556 of 595 in header fields; 496 write the default `false` out. `date-period@allow-empty` defaults to the opposite (true), and 75 write it anyway. The renderer already knows from the transition's service whether a field is required but does not use it | Schema mr-xml-form.xsd:1352 vs :1237; first option on render ScreenQvt.js:862-864; client WebrootVue.qvt.js:4282, :4401, :4426-4428; `validate(n.parent)` computed and only its classes used ScreenQvt.js:872, :877; required from the service parameter crates/moqui-core/src/service/define.rs:603-611 and the auto `validate-service` crates/moqui-core/src/screen/form.rs:1439-1453; docs/ui/TUI.md:407 | Default "auto": empty allowed in header fields, in multiple, and when the field is not required; no empty option only when the field is required (validation or `required`); when required with more than one option, do not pre-pick (make `required-manual-select` the default; 19 sites set it) | M | Medium: about 1,370 unset form-single drop-downs gain an empty option where not required; those that want the first option pre-picked write `allow-empty="false"` |
| A1-7 | bad default | `dynamic-options` defaults `server-search="false"`, `min-length="1"`; 1,703 of 2,029 write `server-search="true" min-length="0"` (1,905 server-search). The house rule says always so. Of the 115 others, many are closed lists (enums, source types) from the same transitions that also serve searches | Schema mr-xml-form.xsd:1692, :1699; client default `serverMinLength: 1` WebrootVue.qvt.js:4268, filter :4312-4325; renderer passes them :887-888 of ScreenQvt.js; rule docs/dev/Practices-App-Dev.md:552-553; one transition two ways mr-boss/screen/Warehouse/Inspection/Inspections.xml:73 (search) and :109 (closed list) | Flip both defaults; the ~115 closed-list drop-downs write `server-search="false"`. Better: let the answer decide (a transition that returns all its options with `count` <= page size is filtered in the client from then on) | S (flip), M (answer decides) | Medium: an unset dynamic-options whose transition ignores `term` would stop filtering as you type |
| A1-8 | hidden behavior / inconsistent | `text-line@size` is documented with default 30, but both renderers treat "unset" as full width and any size, 30 included, as a fixed narrow box. 406 screens write `size="30"` (and the scanner listed it as "same as default"). `text-find` unset is 30 | Schema mr-xml-form.xsd:1447; `size: at(n,"size") || null, style: at(n,"size") ? null : "width:100%;"` ScreenQvt.js:648; `data-wide` when unset ScreenHtml.js:325-327; text-find `size || "30"` ScreenQvt.js:833 | Remove `default="30"` from the schema and say "unset fills the field"; give text-find the same rule; check whether the 406 meant full width | S | Low |
| A1-9 | bad default | `text-find` shows operator, Not and ignore-case options by default, but they only act where the list's find reads `_op`/`_ic` (form-list `entity-find`, `search-form-inputs`). BOSS: 45 of 45 text-finds hide them, all on service lists; overall 255 of 355 | Schema mr-xml-form.xsd:1618; render ScreenQvt.js:828-839; BOSS filter on a service list mr-boss/screen/People/Staffing/Positions.xml:152 (service find#Positions :50) | Default `hide-options="true"`; show the options by default only when the form-list has its own `entity-find`/`search-form-inputs`; the ~87 unset in tools and Marble decide | S | Low, visual |
| A1-10 | default that bites | `header-field@show-order-by` sort arrows reload the page with `orderByField`, but the form-list does not sort rows itself; on service lists whose service takes no order the arrows do nothing. 16 sortable lists have no order source in their file (7 BOSS, 9 Marble); 2 checked | mr-boss/screen/Purchasing/Suppliers/SupplierList.xml:338 with in-map :89-93 and find#Suppliers parameters mr-boss/service/ironstone/purchasing/SupplierServices.xml:21-36 (no orderByField); Purchasing/Orders/PurchaseOrders.xml:207 with in-map :60-63; no sort in forms.rs:386-412 | Sort an unpaged in-memory list by `orderByField` in `form_rows` (bounded lists only); lint show-order-by on a service list whose call passes no `orderByField` | S | Low |
| A1-11 | missing default | `field@align="right"` is written on 1,046 of 1,116 list displays that have `currency-unit-field` or a number `format` (94%); the CSS already classes cells by value type but right-aligns only in form fields | al.py; header and cell align read the field only ScreenQvt.js:953-958, :1776-1777; CSS .td numeric classes only `nowrap` WebrootVue.qvt.css:471-472, right-align in fields only :1269 | Default right for a display with `currency-unit-field` or a number `format`, and for `text-line input-type="number"`; an explicit `align` wins | S | Low, visual |
| A1-12 | missing default | Number and date formats repeated per field: `#,##0.###` (296, the quantity rule), `#,##0.00` (183), `#,##0` (126); `date-time type="date" format="yyyy-MM-dd"` (91) writes the renderer's own default; `display format="yyyy-MM-dd"` (131, Marble 122) cuts a timestamp to its date; `date-time@type="date"` on 422 of 1,112 | Default number format has up to 12 fraction digits crates/moqui-lib/src/format.rs:372-382; only auto fields get a type format crates/moqui-core/src/screen/form.rs:1605-1611; date-time default ScreenQvt.js:754, :759; rule docs/dev/Practices-App-Dev.md:525-526; e.g. mr-boss/screen/Projects/QuickCreate.xml:141, mr-marble/screen/MyAccount/User/GitAccess.xml:62-63 | A display kind (`display@type` quantity, amount, date) or formats from the entity/service field type when the form knows it (as validation already is, form.rs:1439-1453): number-decimal quantity 3 digits, Date shown as date; `date-time@type` from the parameter's Date/Time/Timestamp type | M | Low; formats render with locale separators already |
| A1-13 | inconsistent | `text-line@input-type` is inferred for email and url from the field's validation but not for numbers, though the same validation flags numbers; 513 text-lines write `input-type="number"` | `type: at(n,"input-type") \|\| (check.email ? "email" : check.url ? "url" : "text")` ScreenQvt.js:647; `number` class from the parameter type crates/moqui-core/src/service/define.rs:614-640 | Use `number` when `check.number` (or digits) and no mask; `input-type="text"` opts out | S | Medium: browser number inputs refuse a decimal comma in some locales; test with `de` |
| A1-14 | missing default | Phone columns: 1,525 lists declare `columns type="mobile"`, nearly all two columns of the same shape (record link and name; amount or state and actions); 1,038 lists have none | Rule docs/dev/Practices-App-Dev.md:519-521; type choice ScreenQvt.js:2999-3004; mobile._uiType WebrootVue.qvt.js:1224-1226; example runtime/components/dev/example/screen/Gallery/Landing.xml:94-97 | Derive a default phone set when none is given: first field plus the first text field, then number/status fields and the row's links; explicit sets still win | L | Medium: a guessed set can hide a column a phone user needs |
| A1-15 | house style | `label@type`: the default `span` is wrong for flow text; 5,370 of about 7,900 labels outside fields write `type="p"`, while labels inside fields use span/div. Muted text is spelled at least 8 ways (`m-muted` 910, `text-caption m-muted` 526, `q-pa-md m-muted` 383, `m-muted q-pa-sm q-mb-none` 251, `text-caption m-muted q-mb-none` 227, ...) | lbl.py; `labelTag` falls back to span ScreenQvt.js:938, written :1059-1061; `.m-muted` WebrootVue.qvt.css:346 | Context default: `p` in widgets, `span` in a field; label types `hint` and `empty` (empty state) mapped by the theme, replacing the style strings | M | Low, visual (311 unset flow labels become blocks) |
| A1-16 | house style | `container-dialog@width`: 20 distinct values (733 unset, 560 290, 640 241, 520 206, 480 147, 720 114, 760 99 writing the default) | Schema mr-xml-screen.xsd:1285, :1332; passed through ScreenQvt.js:1304, :1326 | Named sizes (`sm`, `md`, `lg`) set by the theme, numbers still accepted | S | Low |
| A1-17 | inconsistent | Defaults written out on many sites, a sign the default is not known or not trusted: `drop-down allow-empty="false"` 496, `text-line size="30"` 406 (not even the default, A1-8), `container-dialog type="primary"` 339, `form-list paginate="true"` 229, `link btn-type="primary"` 212, `text-area cols="60"` 185 and `rows="3"` 182, `date-period allow-empty="true"` 75, `date-time format="yyyy-MM-dd"` with type date 91 | /mnt/project-files/gotcha-review/scan/gotcha-scan.md table (rows "(same)") | A "redundant default" warning in crates/moqui-devkit/src/screen_lint.rs; fix the two schema mismatches first (A1-6, A1-8) | S | Low |

## 3. Details

**A1-2, A1-3, A1-4 paginate.** The browser renderers show the page bar when `paginate !== "false"` and the context has
`{list}Count > 0` (ScreenQvt.js:1535-1541; ScreenHtml.js:1209-1210). `open_form_list` and `form_rows`
(crates/moqui-core/src/screen/sri/forms.rs:227-259, 386-412) take every item of the list; only section-iterate pages a
list in memory (sri/sections.rs:347-364, 388-401). So a list is paged only if its service or its own `entity-find` pages it,
which is what Practices-App-Dev.md:534-537 says, and the attribute name misleads. Of the 1,763 `paginate="false"` lists,
1,263 have a list name for which no `{name}Count`/`PageMaxIndex`/`AlreadyPaginated` occurs in any XML or JS file of the five
repositories (pg.py, by name, so a lower bound on "no keys"), 308 have such a name somewhere (loose: names like `lines`
repeat), 191 are expressions. The TUI builds `paging` from the keys and never reads `paginate` (ScreenTui.js:1610-1622), so a
paged service list with `paginate="false"` pages in the terminal and not in the browser. The BOSS pattern
`invoiceRowsCount = invoiceRows.length` (Invoices.xml:57, 55 such lines) uses the reserved name for a caption (:105),
which then requires `paginate="false"`. The list under it is find#InvoiceRows, which collects every invoice id the user can
bill and reads them in 1,000s (BillingServices.xml:395-404): this grows without bound and has no page. Timesheets
(Timesheets.xml:47-51, :98) and Categories (Categories/List.xml:45-46, :54) are the same shape. Of the 34 lists fed by an
`entity-find` in the same file, the 26 with no limit are child lists of one record (a transaction's entries, an invoice's
transactions, a record's audit log), bounded in practice.

**A1-6 allow-empty.** With `allow-empty` false the server picks the first option when the field has no value
(ScreenQvt.js:862-864), the client does the same on mount and after loading options (WebrootVue.qvt.js:4401, 4426-4428),
and the rule asks for a value (:4282). A find drop-down without `allow-empty="true"` therefore filters the list by its first
option at once, and an optional reference on an edit form is filled with a value the user did not pick. That is why 2,205
form-single and 556 header drop-downs write `true`. The renderer computes `validate(n.parent)` for the drop-down
(:872), which carries `required` from the transition's service parameter (define.rs:603-611, via form.rs:1439-1453), but
uses only its classes. Inference: header field, multiple or not-required means empty allowed; required means no empty
option and no silent pick when there is a real choice. What would need writing after the flip: drop-downs that rely on the
first option being pre-picked in a form whose service does not mark the parameter required (not counted).

**A1-7 dynamic-options.** Without `server-search` the client loads the options once with no term and filters them in the
browser (WebrootVue.qvt.js:4317-4325); a choices transition that returns a page of 20 then hides the 21st record from the
typed search, silently. With `server-search="true"` and the default `min-length` of 1 the drop-down opens empty until a
letter is typed. Hence the pair on 1,703 sites and the rule in Practices-App-Dev.md:552-553. The same transition serves both
(Inspections.xml:73 search, :109 closed list of source types), so a static rule cannot infer it; the answer can (the
schema already defines a paged answer with `options`, `pageSize`, `count`, mr-xml-form.xsd:1693-1696).

**A1-12 formats.** Numbers: patterns render with the locale's separators (format.rs:378-384 passes the locale), so the
per-screen patterns are about precision, not locale; the default (up to 12 fraction digits) is right for exact values and
wrong for quantities, hence 296 `#,##0.###`. Auto fields already map `currency-amount` to `#,##0.00` (form.rs:1605-1611);
hand-written fields have no such mapping. Dates: the framework default for a date is `yyyy-MM-dd` and for a timestamp
`yyyy-MM-dd HH:mm` (format.rs:439, :457; ScreenQvt.js:754) whatever the locale, so the 131 `display format="yyyy-MM-dd"`
are "show this timestamp as a date", which a `date` kind would say once. Whether the ISO default should follow the locale is
a separate choice, not checked here.

**A1-14 phone columns.** The rule (Practices-App-Dev.md:519-521) makes every list repeat a two-column set; 1,479 of the
1,525 sets have exactly two columns. Lists by width already hide low-priority columns (Practices-App-Dev.md:540-545), so a
derived phone set can follow the same priority order. Large because it touches the column logic in three renderers.

**A1-15 labels.** `labelTag` falls back to `span` (ScreenQvt.js:938); in the widget flow a span runs into the next
inline element, so authors write `p` (5,370) or `div` (428). Inside fields `span` is right (305 written, 164 unset). The
muted variants are styling of two meanings (a hint under a heading, an empty state in a card), which a theme could own.

## 4. Checked and fine

- `dynamic-options@min-length="2"` (155, Marble 125): deliberate on large tables; leave.
- `text-find@default-operator="begins"` (45): on ID columns, where begins is right; leave.
- `form-list@skip-header` (133), `show-csv-button` (250), `select-columns` (254), `saved-finds` (110): per-list choices.
  They cluster on main lists (33 lists set all of header-dialog, select-columns, show-csv-button, saved-finds and
  show-xlsx-button) but a "main list" preset would save little once A1-5 is done.
- `text-find@ignore-case`: never written; the default (true) is right.
- `depends-optional="true"` (93 of 340 `depends-on`): a minority; the default (no options until the parent has a value)
  is the safer one.
- `form-single@map="findValues"` in BOSS (93): mirrors the same context names (e.g. mr-boss/screen/Marketing/Content/
  BlogPosts.xml:56-57), which the value lookup reaches anyway (crates/moqui-core/src/screen/sri/fields.rs:52-67); harmless
  style, not a default problem.
- `paginate="false"` lists fed by an unlimited `entity-find` (26): child lists of one record, bounded in practice
  (e.g. mr-marble/screen/SimpleScreens/Accounting/Transaction/EditTransaction.xml EntryListForm).
- Number patterns are not locale-hostile: separators come from the locale (format.rs:378-384).

## 5. Covered elsewhere

- PASS `form-single skip-start="true" skip-end="true"` (95 each) around hand-written form tags: C2-13 and C2-4.
- PASS `form-single@map` expressions that restore refused values (`Object.assign({}, view.formValues[...], ec.web.parameters)`):
  C2-14.
- Hand-built page keys in libraries and screens (`*PageIndex` set by hand): A13.
- Status chips written as qvt text in list cells (much of `label@style` colour use): C2-1, C2-2.
- Hand-written qvt/tui twins around lists and cards: C2-3.

## 6. Not checked

- Whether each of the 1,263 "no page keys" lists is bounded; only Invoices, Timesheets and Categories were read.
- The 28 lists with neither `skip-form` nor `transition` one by one (A1-1 risk).
- 14 of the 16 sortable lists without an order source (A1-10); Marble ones may pass `orderByField` through `in-map="context"`.
- Rendering in the desktop and mobile clients (moqui-desktop, moqui-mobile), ScreenQvtStatic.js beyond the lines cited,
  and the html renderer for labels and dialogs.
- How many unset drop-downs sit in forms whose transition service marks the field required (A1-6 breakage size).
- Browser behaviour of `type="number"` inputs per locale (A1-13); nothing was run.
- `number-card`, `link@link-type`, `message@type` and other high-count attributes outside this part's scope.

File: /mnt/project-files/gotcha-review/parts/A1-list-form-defaults.md
