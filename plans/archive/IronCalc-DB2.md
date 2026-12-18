# IronCalc DB 2: finishing CalcGrid for the first release

**Archived Nov 28, 2026.** Built: CG1 to CG7 (CG6 in `2d4d9fab3`). What is left, and what waits on IronCalc upstream,
is in [Future-Plans](../Future-Plans.md#ironcalc-and-calcgrid). Item texts below are as planned on Nov 27; each batch's
Built note says what was built and what differed.

It follows [IronCalc-DB](IronCalc-DB.md), built Nov 13, 2026 (Phases 0
to 4) and archived the same day as this plan was written. The IronCalc fork was merged with upstream on 2026-11-27
(`a0e66946`, [Working with upstream](IronCalc-DB.md#working-with-upstream)). This plan takes the items that
plan left open and that the user chose to finish on Nov 27, 2026. What waits on IronCalc upstream, the larger engine
changes, the WASM engine in the browser and the three items moved out at review are in
[Future-Plans](../Future-Plans.md#ironcalc-and-calcgrid). The guides are [Calc mode](../../docs/tools/Database.md#calc-mode),
[CalcGrid and access profiles](../../docs/tools/Database.md#calcgrid-and-access-profiles) and
[CalcGrid rooms](../../docs/ui/Qvt-Client.md#calcgrid-rooms).

**After, Dec 18, 2026.** The fork merged upstream again (132 commits: autofilters, the range union and intersection
operators, AGGREGATE, the parser's error results, a formula that does not parse kept with its locale, and fixes; the fork's
merge commit says what was dropped, kept and adapted). Upstream's TEXTJOIN limit replaced ours; the nesting depth was moved
onto upstream's parser; SUM, COUNT and the walks a row at a time stayed ours; the stored form is version 4, version 3 still
read. Two of upstream's needed a fix: GAMMA of a huge number never ended, and an autofilter's change did not mark the
sheet for our evaluation of the changes. Then the engine got a time limit (`Model::set_evaluation_time_limit`), which
CalcGrid sets from `calc@max-ms` (2 seconds): past it the formulas not done hold `#CALC!`, "not calculated in time", the
others keep their values, and the views say which ([Calc mode](../../docs/tools/Database.md#calc-mode)). The data_sheet
example measured the same before and after, within its noise.

Paths: `calc/` is `crates/moqui-calc/src/`, `tui/` is `crates/moqui-tui/src/`, `report/` is `crates/moqui-report/src/`,
`js/` is `runtime/components/base/webroot/screen/webroot/js/`, `tools/` is `runtime/components/base/tools/`,
`IronCalc/` is the fork's checkout beside mr-moqui. Sizes: S under a day, M one to three days, L more.

## 1. What changed from the archived plan

Read against the code on Nov 27, 2026:

- **No Tabulator ESM build is needed.** The vendored `tabulator.min.js` (6.7.0, copied by
  `webroot/build/libs/refresh.mjs`) is the full UMD build with all modules registered; `Tabulator.moduleBindings`
  reaches them once a table is built. It has a fill handle (`selectableRangeFill`).
- **Conditional formatting results and borders are already drawn**: `get_cells_block` returns each cell's extended
  style. Row heights were not drawn (`fill::layout` sent widths only), nor data bars, icons or merges (CG2.3, CG2.5
  and CG2.6 added them).
- **The edits are mostly there**: `height`, `fill` in every direction, and the engine's border, conditional formatting
  and merge calls (`IronCalc/base/src/user_model/{border,conditional_formatting,merged_cells}.rs`).
- **The evaluation that holds everyone up** is the one inside the edit log's row lock (`calc/together.rs`), not the
  room's own: CG1.3 moved it out (built).

## 2. Batches

| Batch | What | Size |
|---|---|---|
| CG1 | Small wiring and fixes | S each |
| CG2 | Editing in the browser | S to L |
| CG3 | The terminal | M, one L |
| CG4 | Dashboards | M |
| CG5 | Data, sources and undo | S to L |
| CG6 | Docs and screenshots | S |
| CG7 | The formula bar, range panels and small view items (added Nov 28) | S to M |

The large items are CG2.6 merged cells, CG3.4 the push to the terminal and CG5.5 a search dataset as a data sheet.

### 2.1 CG1: small wiring and fixes

**Built 2026-11-28** (merge `098a01d10`, mr-boss `8bf15f01`). What differed from the plan:
- **Insights needed more grants than the dataset.** The Insights root's deny on `ReportServices.*` also refused
  `check#DefinitionRead`, which every CalcGrid call on a saved document makes, so a saved document answered
  `ROOM_GONE` under Insights before this; it is granted to `BOSS_INS_REPORT_READ`. A schedule is checked and run in a
  fresh context with no screen grant inherited, so `get#CalcScope` (the recipients' scope, checked already when the
  schedule is stored) and `render#CalcDocument` are granted to the scheduling groups (`BOSS_INS_CALC_SCHEDULE`). An app
  that shows CalcGrid without granting `CALC_GRID` grants these, `get#CalcFrame` and the `calcgrid` dataset itself.
- **CG1.3:** an edit's `changed` areas now also cover the log rows it followed (a followed structural row reads
  everything again); a save still evaluates the stored form under the lock.
- **CG1.4:** `calc` is a new top-level conf element, `<calc slow-ms="250"/>`; the state field is `slowMs`.
- **CG1.5:** a sheet that cannot be read (or is past the cell cap, now checked for xls and ods too) is left out,
  logged and named to the opener; the workbook is refused only when no sheet could be read. xlsx and xlsb sheets are
  read one at a time; calamine parses an xls or ods book whole when it opens.
- **CG1.6:** the grants are in mr-boss `BossSetupSalesData.xml`, where those groups are defined; a sales manager or
  reader reaches CalcGrid only as an Insights user.

1. **BOSS Insights users read the `calcgrid` dataset.** A new artifact group in mr-boss
   `data/BossSetupData09DatasetAccess.xml` with both `org.moqui.report.dataset.calcgrid` and
   `org.moqui.calc.CalcServices.get#CalcFrame`: each is an own-grant check (`report/lib.rs` `authorize_own`, the
   dataset's service), which Insights' root screen grant does not pass. ALLOW view to the Insights groups, as the
   other dataset grants are. `calcgrid` cannot be a business dataset (`report/business.rs` refuses a `serviceName`),
   and `get#CalcFrame` checks the profile and the share for each caller, so a plain grant is safe. A feature in
   mr-boss `test/Insights/InsightsCalcGrid.spec.js`: the Sales administrator reads a panel over it, which also shows
   the `BOSS_INS_REPORT_ENGINE` deny does not block it.
2. **Schedule from the document.** A `schedules` link key in `tools/template/ReportMount.js` `toolsLinks` and in
   mr-boss `service/ironstone/insights/Insights.js` `reportLinks`; `canSchedule` from `CalcGrid.js` `access()`
   (`list#Schedules` and `store#Schedule` offered, as `ReportDelivery.js` checks); a Schedule button in
   `CalcGrid.qvue` for a saved document, to `Schedules?definitionId=`, which preselects it. A link and not a dialog in
   CalcGrid, so that Insights' recipient cap (added by its ScheduledReports area) applies.
3. **No evaluation inside the edit log's row lock.** `together::edit` evaluates in `follow()` while `log::locked`
   holds the head row, and again after it; `save` does the same. Every editor on every server waits behind that
   evaluation. Apply the rows with evaluation paused inside the lock, and evaluate once after it.
4. **A slow-calculation warning.** The 250 ms in `Grid.qvue` and `Dashboards/CalcGrid.qvue` becomes the conf setting
   `calc@slow-ms` (MoquiDefaultConf.xml, its XSD attribute and conf schema entry), sent in the room's state. Over it,
   an author sees a warning with the time, and the server logs one line naming the document and the time. The
   terminal's part is in CG3.
5. **The calamine fallback.** Check, and fix, a sheet whose first used column is not A opening shifted left
   (`calc/service.rs` `workbook_model`, now `calc/book.rs`, places values at `column + 1` without the range's start); read the file once,
   not once per sheet. A test with a sheet that starts at C3.
6. **`sales` for the other sales roles.** Read grants of the profile to `BOSS_SALES_MANAGER` and `BOSS_SALES_READ`
   beside `BOSS_SALES_ADMIN` (mr-boss `BossSetupData01GroupsAndLaunchers.xml`; built in `BossSetupSalesData.xml`). Authoring stays with
   `CALC_GRID_AUTHOR`.

### 2.2 CG2: editing in the browser

**Built 2026-11-28** (merge `48391e721`). What differed from the plan, and what it records:
- **Found and fixed on the way:** cell texts were drawn as HTML (Tabulator's formatter returned a string); a fill left
  blank cells in other views (the engine's change list leaves out autofilled cells); an undo copied neighbours'
  borders into a cell.
- **Conditional formats** are refused on data sheets (a rule's range is cells, which the log replays in rooms with
  other row counts). Bounded: 500 rules and a million rule cells a sheet, 2,000 and two million a workbook, a rule's
  JSON 4 KB, thresholds 3 (colour scale), 5 (icon set), 9 (rating); every colour `#RRGGBB`, server side, and a file's
  colours (fonts, fills, borders, rules, the theme's slots and name) cleaned on open, since the fork's export writes
  them unescaped. A cell-value rule compares numbers only (the engine's CellIs).
- **Rule undo** names rules by ids that live in each room (a room opened after a save numbers afresh, and every room
  applies the same edits to the same rules); a client edit names a rule by its place and an `expect`. An undo step
  whose rule, sheet or target someone else changed since passes by, counted and told ("N changes were changed by
  others since and not undone"); the rest of the undo applies and the person's undo stack moves on; a redo leaves out
  what its undo passed by. Undo steps are held to the rule bounds, and a rule past them after an undo is taken off.
  Sheet undo steps find their sheet by its id.
- **Merged cells:** at most 2,000 a sheet, all in the layout; refused on data sheets.
- **Open:** pointing from the in-cell editor; a data sheet's row heights are kept by row number (they apply to other
  rows in other scopes and after a refresh); each rule undo adds dxfs the engine never removes; a merged box's text is
  bottom-aligned and drawn only once its anchor row is loaded.

In `js/WebrootCalc.js` and `calc/room.rs`, both screens.

1. **The fill handle by dragging (S).** `selectableRangeFill: true`; in `tableBuilt` the table's
   `selectRange.fillHandle.handleMouseUp` is replaced by one that sends the `fill` edit (`toRow` or `toColumn`, from
   `extendAlongAxis`), as `fillDown()` does. It uses Tabulator 6.7.0's internals, so a client spec pins it.
2. **Clicking references into a formula (M).** While the formula bar's text starts with `=` and the caret follows an
   operator, `(`, `,` or `:`, a click or drag on the grid inserts the reference at the caret
   (`calc.rangeName`): a capture-phase `mousedown` keeps the bar's focus, `selectRange.initializeFocus` is overridden
   for each table, the cell being edited is pinned so `readContent` does not overwrite the text, and another sheet's
   tab can be chosen. **A reference into a data sheet is inserted as `Table[column]`** (`calc.tableName`): the log
   replays the text as typed in rooms of other scopes, whose data has other row counts. The formula bar was built; the
   in-cell editor is open (Future-Plans).
3. **Row heights (S to M).** `fill::layout` sends each sheet's custom heights; the view sets them on its rows;
   `resizableRows` with `rowResized` sends the `height` edit, as `columnResized` sends `width`.
4. **Borders (S to M).** A `border` edit over an area through `UserModel::set_area_with_border` (`BorderArea`: all,
   outer, inner, top, bottom, left, right, none; style and colour). Its undo takes the area and a one-cell ring around
   it, since the neighbours' borders change too. A toolbar menu.
5. **Conditional formatting (M).** Edits to add, change, delete and reorder rules (`add_conditional_formatting` and
   the others), each with its undo; a rules dialog for the selection (a cell's value, text that contains, top and
   bottom, a colour scale); data bars and icons drawn from the extended style.
6. **Merged cells (L).** `get#CalcCells` and the layout carry the merges that meet the area. A merge across columns:
   the anchor cell overflows and the covered cells are blank. Down rows: each covered row draws its own slice of the
   box, since Tabulator renders rows as they scroll into view. `merge` and `unmerge` edits; a merge's undo is an
   unmerge and what it emptied; a row deletion's undo puts merges back.

### 2.3 CG3: the terminal

**Built 2026-11-28** (merge `1849dde87`; CG3.2, merged cells, merge `6d5ae2889`). What it records:
- **Merged cells:** a box is drawn as one span with its anchor's text on its first row on screen; the cursor lands on
  the anchor and steps past the box; a selection takes in every box it meets; Merge and Unmerge are in the menu for an
  author on a sheet that is not a data sheet; a cell being typed into is fixed when typing starts, so another's merge
  over it refuses the edit rather than overwriting the anchor. Open: the cursor does not keep its column through a box;
  box text is top-aligned where the browser bottom-aligns it.
- **Colours:** a sheet's text colour is drawn where it reaches 3:1 against what is behind it (WCAG 2, on the colours at
  the terminal's depth), else the theme's text colour, else black or white; a fill under 1.1:1 against the background
  is not drawn; monochrome draws none; the cursor, selection and others' places keep the theme's roles.
- **Push:** `Component::topics` and `push`, `Act::Frame`; the remote link replays its joins on a new socket; the
  in-process link's frames go through a sink beside the socket's with the same checks and caps, at most 256 of the
  rooms' frames a second (its own `joined`, `error` and `reopen` always pass). While joined the sheet polls every 15 s
  as a fallback (which also keeps its presence); without frames every 1.5 s as before.
- **Open:** the sheet names the others but does not outline their selections; a range panel in the terminal does not
  `watch` its room.

In `tui/components/calc.rs` unless named.

1. **A sheet's colours (M).** `Span` and `Look` take an optional foreground and background colour and italic
   (`tui/components/mod.rs`, `tui/ui/paint.rs`), brought to the terminal's colours by `theme::sgr_color`, with a
   contrast rule against the theme's background. `cells()` keeps the font colour and the fill.
2. **Merged cells (M, after CG2.6).** The anchor's text spans the merged columns, the covered cells are blank, and the
   cursor moves to the anchor.
3. **Editing a chart (M).** A chart target in the editing menu: add from the selection, change its type, title and
   series, remove; sent as the `charts` edit, as the browser does.
4. **A push to the terminal (L).** A component says which topics it wants (`calc:<room>`) and is given their frames;
   the session routes a push by topic (`tui/session/structure.rs`, `tui/session/shell.rs` `on_push`). The link sends `join`, `select`
   and `leave`: the remote link through a channel into its push loop (`moqui-host/src/tui_remote.rs`), joining again
   after it reconnects; the in-process link through a sink beside the socket's for a member of the room
   (`moqui-host/src/notws/calc.rs`). The 1.5 s poll stays for links that cannot push.
5. **The calculation time (S, from CG1.4).** The sheet's status line shows the time of the last evaluation, and a
   warning past `calc@slow-ms`.

### 2.4 CG4: dashboards

**Built 2026-11-28**, but CG4.3 (the styled range panel), deferred to Future-Plans (merge `829f77d67`, mr-boss `ef19386b`, mr-mantle `6582835a`). What it
records:
- **Parameters:** a dataset body declares `parameters` (up to 16 of name, label, kind, optional, choices); a choices
  service is called as the viewer under their own grant, once per listing for each service and its parameters, and a
  saved dataset may name only a shipped dataset's choices (service and parameters). In BOSS, `get#CalcProfiles` is
  granted to the Insights groups for the profile field.
- **Charts** have ids, given before an edit is logged (`chart<n>` for documents saved before); a chart panel follows
  the document live and is cleared when its share is taken away; a bar panel can run across (`horizontal`).
- **A saved overlay is checked at every open**, whatever wrote the definition (save#Definition, import, git sync,
  REST): a data sheet keeps only its header, widths, heights (bounded both ways) and frozen panes; a lookalike tab is
  renamed aside (within 31 characters), never refused; a table, defined name or named function of a data sheet's
  table name elsewhere refuses the document. Data cells are written in a plain style of their own, number formats a
  workbook redefines are dropped, and dates go in the workbook's date system.
- **An upload** under a profile is an author's, over a source the profile offers; `upload::prepare` re-types
  formulas whose table references the file could not resolve.
- **Open:** `crates/moqui-calc/src/service.rs` is about 1,700 lines (and `room.rs` about 1,960); homoglyphs from other scripts are not taken for
  lookalikes (harmless: such a sheet is never taken for the data sheet).

1. **A dataset's parameters in the panel editor (M).** A dataset's body declares its `parameters`; `calcgrid.json`
   names the document (from `list#Definitions` of type calcgrid), the range and the profile (from `get#CalcProfiles`).
   `list#Datasets` and `get#Dataset` return them; `m-report-definition-editor` (`js/WebrootReport.js`) and the
   terminal's editor show a field for each. Add to dashboard writes `profileId` when one is chosen.
2. **A document's chart as a panel (M).** Each chart in the body gets a stable `id`. `get#CalcFrame` takes `chart` and
   answers the chart as a frame (its labels and a column for each series, from `Room::charts`) with its type and title,
   which the bar, line, area and pie panels draw; a bar chart across (`indexAxis: "y"`) is an option there.
3. **A range as a styled panel:** deferred at review to [Future-Plans](../Future-Plans.md#ironcalc-and-calcgrid).
4. **A workbook uploaded under a profile (M).** A `calcUpload` transition in `Dashboards/CalcGrid.xml` and
   `workbookBytes` on `open#CalcDocument`, which takes a workbook together with a `source`: the workbook is the
   overlay and the offered entity the data sheet (`fill::fill` adds a sheet the workbook lacks). An author only; the
   32 MB file and 64 MiB inflated limits; a sheet or table named as a data sheet is refused; the 8 MB overlay limit
   on save. A file field in the New dialog. Changes `docs/security/Attack-Surface-Tools.md` (a workbook is refused
   under a profile today) and the guide.

### 2.5 CG5: data, sources and undo

**Built 2026-11-28** (merge `aabcbd9dc`, mr-mantle `5e7d94a6`, mr-boss `c42185cb`). What differed from the plan, and
what it records:
- **The cursor read:** open and refresh at 100,000 rows of an entity went from about 8.6 s to 0.36 s, over SQL from
  1.5 s to 0.13 s (embedded Postgres, the release build). A source of exactly 100,000 rows is no longer marked cut.
- **Undo after a refresh:** cell formulas taken for undo follow the data's new row count; conditional-format and chart
  ranges that name a data sheet's cells do not follow a refresh (nor do the live ones: the engine moves rules only on
  the sheet whose rows move).
- **Formulas from files:** calamine 0.38 decodes some xls and xlsb formulas wrongly (a 3D reference's column shifted;
  `$A1` and `A$1` swapped), so a formula naming another sheet, or with a mixed reference, keeps the file's value; so
  does one with a function or name the engine does not know. An xls formula that returned text reads as 0.
- **Profiles:** `accounting` (Invoice, InvoiceSummary, Payment, FinancialAccount, AcctgTrans, AcctgTransAndEntry,
  AcctgTransEntry only as a member of that view,
  TimePeriod) and `marketing` (campaigns, contact lists, segments), with new filter sets `CALC_NO_PAYROLL` and
  `CALC_NO_MAILBOX`. **The shipped `sales` profile read payroll-origin invoices and payments** (net pay): its grants
  now carry `CALC_NO_PAYROLL`, and InvoiceSummary has a `payrollOrigin` alias. These readers reach CalcGrid only as
  Insights users.
- **A dataset as a data sheet** is read as the reader under the dataset's own policy (not the profile's entity
  filters), in pages of 1,000, up to 100,000 rows, its columns kept in the document; a profile offers datasets as
  `org.moqui.calc.dataset.<id>`, and under a profile whose grant has filter sets a dataset must scope its rows (a
  `rowFilterService` or `contextFilters`). `get#DatasetScope` puts the reader's documents and row filter in the scope
  fingerprint; an app that denies `ReportServices.*` grants it too. A query with no `from`/`thru` reads the last 7
  days.
- **Open:**
  - A CalcGrid read of a function view with no columns chosen selects every alias, so InvoiceSummary groups by
    `invoiceDate` (one row per invoice time) and by `payrollOrigin`. Null and `'N'` would be two rows, though no code
    writes `'N'`. A COALESCE alias makes the entity filter fail closed (it matches plain aliases only).
  - The terminal has no dataset source.

1. **Data sheets read through a cursor (S to M).** `grid::each_row` in `crates/moqui-tools/src/grid.rs`: an entity
   through the find's iterator, as `grid::export` reads it, and SQL as one capped query. `read_sheet` uses it and
   stops at 100,001 rows. Open and refresh at 100,000 rows measured before and after.
2. **Undo after a refresh moved the data (M).** When a refresh changes a data sheet's row count, `Room::refresh`
   rewrites the formulas it took for undo through the engine's displacement (`to_string_displaced` with
   `DisplaceData::Row`), so an undo restores ranges over the data as it is now.
3. **Formulas from xls, xlsb and ods (M).** A pass of their own through calamine's `worksheet_formula`, written into
   the model as `=` and the text; ods's OpenFormula (`of:=SUM([.A1:.A3])`) translated; an xls formula taken only where
   calamine decodes it, else its value. A test file for each format. No styles.
4. **More access profiles (S each).** `accounting` (Invoice, Payment, FinancialAccount, AcctgTrans, TimePeriod, for
   the `BOSS_ACCOUNTING_*` groups) and `marketing` (campaigns, contact lists, segments), in mr-mantle `data/10-seed`
   as `Sales.xml` defines `sales`, granted in mr-boss; every offered entity has an organization filter
   (`OrganizationFilters.xml`). A spec each, as `CalcGridSales.spec.js`. Not now: purchasing (`sales`'s `OrderPart`
   filter already reads the organization's purchase orders), warehouse (`Asset` has no organization filter), projects
   (no filters yet), people (a privacy review first).
5. **A search dataset query as a data sheet (L).** A `{type: "dataset", datasetId, query}` source, read by calling
   `run#Query` by name as the reader, under the dataset's own policy; a service dataset is refused. A profile offers
   `org.moqui.calc.dataset.<id>`. The scope fingerprint (`calc/scope.rs`) takes the reader's effective dataset row
   filter, from a new report service that answers it, or two organizations' readers would share a room.

### 2.6 CG6: docs and screenshots

The guides change with each batch. Screenshots for the guide are taken by hand (a `page.screenshot` in a run on demo
data, never a kept spec) and saved to `docs/images/`: Calc mode, CalcGrid with two people editing, a chart panel.

**Built 2026-11-28** (`2d4d9fab3`): `docs/images/calcgrid-calc-mode.png`, `calcgrid-together.png` and
`calcgrid-dashboard.png` in `docs/tools/Database.md`, and the guides read again against CG1 to CG5. It found what CG7
then fixed.

### 2.7 CG7: the formula bar, range panels and small view items

Added Nov 28, 2026 from what CG6's pass found. **Built 2026-11-28** (merges `932372ca8` and `395d25684`).

1. **Table references kept in formulas.** The engine resolves `Orders[amount]` to `Orders!$J$2:$J$1001` when it
   parses and keeps no original text, so the formula bar showed fixed ranges and an edit of one logged rows that read
   wrong in other scopes. `calc/structured.rs` names a **fully absolute** range over exactly a data sheet table's data
   rows (or its header and data rows) by the table again (`T[c]`, `T[[a]:[b]]`, `T[[#All],[c]]`), checked by the
   engine's lexer reading it back; a relative or mixed range stays as cells and shifts on a fill across, as the user
   chose. `Room::cell_content` answers that form, and only fresh edits are named (`Room::with_table_references`, not
   past an add, move, rename or delete of a sheet in the same edit); logged rows and redos apply as logged.
   `fill::table_name` puts `_` before a name the lexer would not read as a table's (`_Q1`, `_TRUE`, `_2026`, where a
   leading digit gave `T2026` before), and `fill::table_names` gives `_2`, `_3` to names that collide, in document order;
   the layout's `table` is what the browser and the terminal use.
2. **Number formats in range panels.** `Room::frame` keeps raw values and adds `config.texts` (each row's formatted
   text), and `config.decimals` with the unit `percentunit` for one plain format per column; the browser's
   `report.cellText` and the terminal's `formatted_at` use them after a panel's value mappings and its own unit or
   decimals; `frame.rs` reorders texts and units with the rows, and a count carries no unit.
3. **"1 annotation"**, singular.
4. **The own selection outlined, and frozen-row picks.** A Vue class binding on the grid replaced Tabulator's own
   classes when pointing started, losing the outline. A press on a frozen row's cell picks that cell (Tabulator had
   selected the row below): one outline over it, and while it is picked the keys act on it (arrows and Tab within the
   frozen rows and across into the body, Enter, Delete, Ctrl+C); a rebuilt table draws the selection again.
5. **Text running into empty cells.** Left or general, unwrapped text runs on to the next cell with content or a merge,
   keeping its decoration; frozen columns, justified, right-to-left, numeric, right and centred texts keep to their cell.
6. **"You, in another tab".** `joined` and the polled presence carry the member's own `userId`; one's own other tabs
   show as "You, in another tab" (and "You edited in another tab") in the browser, and by name in the terminal's status
   line.

**Open:** a formula whose value is empty text does not stop a run-on text (the engine's cell block leaves such cells
out, a fork change); a Shift press below the frozen rows extends from Tabulator's range, not the picked cell; the
terminal shows no "X edited" notice; a sheet with frozen columns gets Tabulator's console warning about frozen columns
with range selection; a range written as cells before CG7 can show as a table reference in a room where it happens to
match the data rows; a panel's own unit or decimals do not show in the browser where the server sets one.

## 3. Tests

| Batch | Tests |
|---|---|
| CG1 | `InsightsCalcGrid.spec.js` (the dataset), `tools/test/CalcGrid.spec.js` (schedule link, warning state), `cargo test -p moqui-calc` (the lock, the C3 sheet) |
| CG2 | `cargo test -p moqui-calc` (border, rules and merge edits and their undo), `WebrootCalc.spec.js` (fill handle, pointing), the CalcGrid acceptance walk where it changes |
| CG3 | `cargo test -p moqui-tui` (`calc_tests.rs`), `moqui-host` `notws::calc` and `monitor_tui` |
| CG4 | `cargo test -p moqui-report`, `tools/test/CalcGrid.spec.js` (chart frame, upload under a profile) |
| CG5 | `cargo test -p moqui-calc`, `-p moqui-tools` and `-p moqui-core` (formulas from files), `CalcGridSales.spec.js`, `CalcGridAccounting.spec.js`, `CalcGridMarketing.spec.js`, `tools/test/CalcGridDataset.spec.js` |
| CG7 | `structured_tests.rs`, `room_tests.rs`, `together_tests.rs`, `frame.rs` and `report/gap_tests.rs` tests, `WebrootCalc.spec.js` and `WebrootReport.spec.js`, `notws::calc`, `tools/test/CalcGrid.spec.js` |

Focused tests before each batch's commits; `./moq test-framework` and `./moq test-apps` once when the batches are in.

## 4. Documents to change

`docs/tools/Database.md` (Calc mode, CalcGrid and access profiles), `docs/ui/Qvt-Client.md#calcgrid-rooms`,
`docs/ui/TUI.md#components`, `docs/tools/Monitoring.md` (the dataset's parameters, chart panels),
`docs/security/Attack-Surface-Tools.md` (the upload), and this plan's status as each batch lands. CG7 changed
`docs/tools/Database.md`, `docs/ui/Qvt-Client.md` and `docs/ui/TUI.md`.
