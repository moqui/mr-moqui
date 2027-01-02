# Database, data and ETL

The Tools app (`/apps/tools`) administers the databases of the entity groups and, outside production, external ones.
Its sections are Data (the data grid, record forms, views, load, export, snapshots), SQL, Schema, ETL and Database. The
design is [plans/archive/Tools-Database.md](../../plans/archive/Tools-Database.md); this guide says what was built.

The code:

- `crates/moqui-tools/src/`, the server side:
  - `capabilities.rs`, `catalog.rs`, `activity.rs`, `tables.rs`, `settings.rs`: what each database allows, and its
    catalog queries per dialect;
  - `schema.rs`, `jobs.rs`: the comparison, plans and jobs;
  - `sql.rs`, `sql_service.rs`: SQL runs, tokens, cancel, explain, history;
  - `grid.rs`, `grid_service.rs`, `files.rs`: the data grid and its file source;
  - `etl/`: mappings, runs and checks;
  - `ext.rs`: external databases;
  - `audit.rs`: the audit rows.
- Lower layers:
  - the schema comparison: `EntityDbMeta::compare` in `crates/moqui-entity/src/entity/meta.rs`, its catalog SQL in
    `crates/moqui-db/src/sql/`;
  - statement stats: `crates/moqui-entity/src/entity/exec.rs`;
  - batches and transactions of a load: `EtlLoader` in `crates/moqui-entity/src/entity/etl.rs`;
  - the extract-transform-load core: `crates/moqui-lib/src/etl.rs`.
- Services:
  - `runtime/components/base/framework/service/org/moqui/dev/DatabaseServices.xml`;
  - `EtlServices.xml`, beside it.
- Entities: `runtime/components/base/framework/entity/DatabaseEntities.xml` (packages `moqui.database` and
  `moqui.etl`).
- Screens: `runtime/components/base/tools/screen/Tools/` (Data, `Sql.xml`, Schema, `Etl.xml` and `Etl/`, Database),
  listed in the [tools README](../../runtime/components/base/tools/README.md).

## The database selector

- **The `db` parameter.** Each Data, SQL, Schema, ETL and Database screen takes `db`:
  - `group:<groupName>` for an entity group's database;
  - `ext:<connectionId>` for an external one (see [External databases](#external-databases)).
- **Groups that share a database** appear once, named by their groups (`get#DatabaseList`).
- **The last choice** is the user preference `database.selected`. The picker is `template/DatabaseParts.xml`.
- **Where external databases are not offered:** Schema, the grid's entity sources and ETL targets list only the groups'
  databases. No entity model applies to an external one.

## The data grid

Data › Grid (`Data/Grid.xml`, `Grid.qvue`) is a Tabulator grid. Its `tui` render mode is a paged read-only list with
a record form. The grid keeps no state on the server: each call (`get#DataGridColumns`, `get#DataGridRows`, …) takes
the source spec and runs the source again.

Entity selectors and new grid layouts omit deprecated entities and non-key fields by default. Saved entity
layouts keep their named columns, filters and sort fields. The grid services still accept explicit column names.
The same access controls and secret-field exclusions apply. Deprecation leaves stored values and full backups intact.

**Sources:**

| Source | Read | Saves |
| --- | --- | --- |
| An entity | An entity find. Conditions are search-form inputs, and the order ends with the primary key so pages are stable | Yes |
| A view entity, `DbViewEntity` or `DataDocument.<id>` | The same find. A data document's expression fields are read-only columns, computed in the rows | No |
| SQL (`db`, `sql`) | One `SELECT`, `WITH`, `VALUES` or `TABLE`, wrapped as `SELECT * FROM (sql) q`, run read only and audited | Only when every column is of one table, with its entity's whole primary key and `lastUpdatedStamp`, from a statement with no join, set operation, `DISTINCT`, `GROUP BY` or subquery in its `FROM` |
| A file (`location`, `sheet`, `headerRow`, `format`, `delimiter`) | CSV, or XLSX, XLSM, XLSB or ODS. A sheet is cached per node (64 MB); a CSV is read for each call | No |

- **Opening a source.** The screen opens an entity by name, a saved view, a SQL result handed over by the SQL
  screen's "Open in grid", or a file.
- **File sources.** File uploads a CSV or spreadsheet (`upload#GridFile`), or names a location. Then it picks the
  sheet, the header row and the format (`get#GridFileInfo`), and the grid shows the file read only (the `type: "file"`
  source).
- **Load into…** (a file source only) loads the file through ETL, over the JSON transitions of `Etl.xml`:
  - it matches the file's columns to a target's fields (`match#EtlFields`) and shows the first 200 rows converted, with
    each field's error (`check#EtlSample`);
  - then Save mapping keeps it as a saved mapping, Check checks the whole file with nothing written, and Load runs it.
- **Where a file may come from.** Only the places ETL reads (see [ETL](#etl)). Uploads go to
  `dbresource://moqui/database/upload/<userId>/<uploadId>/<name>`, at most 100 MB, and `clean#GridUploads` (daily)
  removes them after seven days.

**Filters.** Each column's header has a filter. Plain text is "contains", case ignored, for a text column. Text
that begins with an operator filters by it, which is how a number or date column is filtered:

| Typed | Rows where the column |
| --- | --- |
| `=X`, `!=X` | is, or is not, X |
| `>X`, `>=X`, `<X`, `<=X` | compares so with X |
| `^X` | begins with X |
| `in:A,B,C` | is one of the list |
| `empty`, `!empty` | has no value (or an empty text), or has one |

**A record.** An entity's row has Record, which opens that record's form (Data › Record) with its related records'
links; a view's or a data document's has Related, which opens its main entity in Data › Browse.

**Pages and counts.**

- No source is counted on each load. While pages come back full, the last page is the current one plus one.
- An unfiltered entity source shows the catalog's row estimate.
- Count rows runs `count()`, or `count(*)` over the wrapped SQL.

**Editing and saving.**

- **In the grid:** cells edit in place by field type. Related-entity fields get a lookup list (`get#DataGridLookup`).
  Undo and redo, range copy and paste, and adding and deleting rows work; the changes stay marked until saved.
- **Save** (`save#DataGridChanges`) is one transaction, through each entity's `update#`, `create#` and `delete#`.
  Authorization, validation, ECAs and the audit log apply.
- **Only edited fields are sent**, and a refused row rolls back every other. The answer lists each refused row and its
  field errors, and the grid keeps the edits so they can be fixed and saved again.
- **A value is read as its field's type**, or its row is refused: a number as your language writes it or as `1234.5`
  (`1,5` is no number in English), a whole number with no fraction, a date as `2026-12-31`, a text no longer than the field
  takes. A key that is there already and two changes of one row are refused too.
- **Not saved in the grid:** views, data document definitions, encrypted fields (shown masked), key fields of an
  update and `lastUpdatedStamp`.

**Before a save.** `check#DataGridChanges` takes the same changes and writes nothing: the rows that would be refused, each
other row before and after, with the values as they will be stored, the entity rules that run with it, and the rows that
refer to one to be deleted (that there are others, for records the user may not see). Assist's
`grid_save` shows its user that ([Assist](../ai/Assist.md#sheets-and-data-grids)).

**Conflicts.**

- Each row carries `_stamp`, its `lastUpdatedStamp`.
- A save sends the stamp back. A row changed or removed since it was loaded, or no longer visible to the user, is
  refused: "changed or removed by someone else since you loaded it: reload it".

**Export** (`export#DataGrid`): the whole source (conditions, filter, sort, columns), not only the loaded pages, as
CSV or XLSX, after a sign-in in the last five minutes ([Recent sign-in](../security/Recent-Auth.md)).

- **Size:** an entity source is read through its cursor. XLSX stops at 100,000 rows, a SQL source at 200,000, and
  `truncated` says so.
- **Where it goes:** to a download, or to the user's own `runtime://tmp/grid-export/<userId>/` or
  `dbresource://moqui/database/export/<userId>/`. With `DATABASE_ADMIN` it may also go to any `dbresource://`
  location or under `runtime://export/`; never to `component://` or `file:`.

### Calc mode

The grid has two modes over the same source. Records is the grid above. Calc shows the source as the data sheet of a
workbook on the server's spreadsheet engine (IronCalc; plan [IronCalc-DB](../../plans/archive/IronCalc-DB.md)), over
`org.moqui.calc.CalcServices` (`crates/moqui-calc`). The data sheet is read only, as its rows are the database's: a strip
over it says so, with buttons to the sheet to type in and, in Data › Grid, to Records, where the rows are changed. A new
document has that sheet from the start (Sheet1, empty), and an edit tried on a data sheet offers the same two. In both
modes a key typed on a cell opens it with that key in place of its content, and a double click opens it as it is.

![Calc mode in Tools › Data › Grid: a Summary sheet of formulas over the WorkEffort data sheet, with a merged title, borders, a conditional format and data bars, and the document's chart below the sheet tabs](../images/calcgrid-calc-mode.png)

- **The data sheet** is the source with the columns shown and the sort and filters set when Calc is opened: a header
  row of the columns' names, then a row for each record, typed (numbers, dates and times by their formats, text as it
  is), read through the grid's reader as the user, with its refusals, in one pass (`grid::each_row`: an entity through
  the find's cursor, SQL as one query capped at the sheet's rows, a file as its query). It takes at most 100,000 rows
  and says so when a source has more (it asks for one more to know). Encrypted and binary columns are left out. A
  data sheet can also be a search dataset's documents, in CalcGrid and in Calc: see [CalcGrid and access
  profiles](#calcgrid-and-access-profiles).
- **A spreadsheet file** opens as a workbook from the File dialog (Open as a workbook): every sheet, and for an xlsx
  or xlsm its formulas, styles and names, calculated by the engine. An xlsb or ods opens as its values with its formulas
  typed over them, in a pass of their own, and calculated by the engine, with no styles: an xlsb's where
  calamine decodes them as the file has them (not one it cannot decode, which is passed by and the
  rest read, nor one that names another sheet, which calamine 0.38 wrote with another column, nor an area with
  relative columns, nor a mixed reference, `$A1` or `A$1`, whose `$` it put on the other part), and an ods's
  OpenFormula (`of:=SUM([.A1:.A3])`) translated to Excel's (`SUM(A1:A3)`, `COM.MICROSOFT.` dropped from a function's
  name; a reference across sheets or to another file is not); a cell whose formula is not taken keeps the file's
  value, as one the engine does not take does (a parse error, or a function or name it does not know, which would be
  `#NAME?`: an ods's `ORG.OPENOFFICE.` functions, any defined name), counted in the log. An xlsx the engine does not take opens as values. A
  sheet that cannot be read (or spans more than 2 million cells) is left out, logged and named to the opener, and the
  file is refused only when no sheet can be read; a sheet whose formulas cannot be read opens with its values. The
  sheets are written into the workbook one at a time; an xlsx or xlsb sheet is also read from the file only then,
  while an ods file is parsed whole when it opens, after a read of its `content.xml` has refused one whose repeated
  rows and cells would make more than 2 million cells or 64 MiB of text; any workbook, the engine's xlsx too, is refused first
  when an XML part does not parse or it holds more than 100,000 of a kind of style, 1,048,576 shared strings, 10,000
  sheets or 100,000 defined names or relationships, the engine's xlsx also past 2 million cells; it is checked once
  for both readers, and at most 4 books are read at once across the server (2 for one user, 1 for background text
  extraction). An xls (Excel 97-2003) is refused, to be
  saved as xlsx or ods: it too is parsed whole, and a few bytes of it can name a long string many times or span a
  sheet's whole grid (`crates/moqui-core/src/service/spreadsheet_guard.rs`).
- **A CSV or TSV file** opens the same way, as a workbook of one sheet named for the file
  (`crates/moqui-calc/src/delimited.rs`). Its text is UTF-8 or UTF-16 by its mark, else UTF-8, else Windows-1252. The
  delimiter is the one a first line `sep=;` names, a tab for a `.tsv` or `.tab`, else the one of comma, semicolon, tab
  and `|` that its first 20 records agree on. Only what is plainly a number (`-12.50`) is one, and it shows with the
  digits it has in the file; a decimal of more than 15 digits (`0.30000000000000004`) is the nearest number and shows
  short (`0.3`), as in Excel. A column with a leading zero or more than 15 digits before the point in it is text in
  every row, as ids are; dates, percents, currencies, decimal commas and a text that looks like a formula stay text
  too. Blank lines keep their rows. A file with more than 1,048,576 rows, 16,384 columns or 2 million cells, or with
  more than 32,767 characters in a cell, is refused and never cut, and so is one that is no text.
- **The view** (`js/WebrootCalc.js`) holds no data: the server answers the cells in view and a margin
  (`get#CalcCells`, at most 20,000 cells a request, with the merged cells that meet them), so a jump to a far row loads
  nothing between. Sheet tabs are below the sheet, a data sheet marked; the document's charts are below those. A cell
  is drawn with its style, its borders and its conditional formats (a fill, a font, a data bar, an icon or a rating),
  and its text as text, never as HTML; a row with a height of its own is drawn at it, and a merged cell as one box.
  A text aligned left (or not aligned) and not wrapped runs on over the empty cells to its right, up to a cell with
  content or a merged cell; a number, a date, a text aligned right, centred, justified or in a frozen column, and a
  text in a right-to-left script keep to their cell. A formula whose value is empty does not stop a run.
- **A room** is the open workbook in the server's memory. A saved document has a room for each scope of its readers:
  the people who read the same rows (the same access, and the same entity filters with the same values: `get#CalcScope`,
  `crates/moqui-calc/src/scope.rs`) share one, and the others get their own, filled as themselves. A workbook not saved
  yet (a new one, a file) is a room of the one person who opened it; saved, it becomes the document's room for their
  scope. A call finds a room only when the caller has it open, at most eight a person; a member is dropped after
  twenty minutes without a request, and a room with none. A request for a room that is gone is answered `ROOM_GONE` (in `reasonCodes`)
  and the screen opens the document again, on whichever server it reached. A saved document's room in which an edit or
  a calculation failed inside the engine is closed in the same way, with an error in the log, and opened anew from the
  document and its edits; a workbook not saved yet is loaded again from the room as it is and goes on.
- **Editing.** Sheets are added beside the data sheet and its first one (the + by the tabs; a right click renames or
  deletes one), and their cells are edited: typing on a cell or a double click opens it, the formula bar shows the selected cell's content and takes its
  new content on Enter, Delete clears the selection, and rows of cells are pasted from the clipboard. The bar shows a
  formula over a data sheet by its table's columns (`=COUNTA(Enumeration[enumId])`,
  `Enumeration[[enumId]:[description]]`, `Enumeration[[#All],[enumId]]` with the header row), though the engine keeps
  them as the cells of this room's rows (`Enumeration!$A$2:$A$15`), and an edit that types such an absolute range, of
  exactly a table's data rows (or its header and data rows) of one or more of its columns, from the bar, the terminal
  or a call, is applied and logged as the table's columns (`crates/moqui-calc/src/structured.rs`), so the log replays
  it over each room's own rows. A range the author types with relative or mixed ends (`Enumeration!A2:A15`,
  `$A2:$A15`) stays cells as typed: a fill across moves it as it moves any range, and in rooms of other scopes it reads
  the same rows, not theirs. A table reference typed or pointed in is absolute in the engine, so a fill across does
  not move it. A range of part of the rows, a single cell, or a column whose header is empty or named twice stays
  cells too. A row of the log (another's edit, a redo) is applied as it was logged. The bar completes function names
  and the data sheets' table
  names (`Enumeration[`), and while a formula is typed in the bar a click or a drag on the grid (after its `=`, an
  operator, a parenthesis, a comma or a colon) puts the reference into it, on any sheet: a data sheet's as its table's
  columns (`Enumeration[enumId]`, `Enumeration[[enumId]:[description]]`), never as its cells, since the log replays
  the formula in rooms whose data has other row counts. The fill handle at the selection's corner, dragged down, up
  or across, fills as the engine's autofill does (series, copies, formulas). A
  column's or a row's edge is dragged to its width or height. The toolbar has undo and redo (Ctrl+Z, Ctrl+Y), bold,
  italic, underline, text and fill colour, borders (all, outside, inside, one side or none, in a line and a colour),
  alignment, number formats, rows and columns (insert, delete, freeze, fill down, merge and unmerge), conditional
  formats, and Chart, which adds a chart of the cells selected (labels and one or more series, as ranges) below the
  sheet. A document has at most 100 charts and a chart 100 series; one saved with more opens with the first ones, and
  what is left out is logged with the document's id and told, as a warning, to one who may change the document, as its
  next save is without it. A range draws its first 2,000 cells, and a document's charts 200,000 in all: a chart past that
  says so in place of its drawing. The conditional formats dialog lists the sheet's rules, the one that wins first, each
  moved, changed or deleted, and adds one over the selection: a cell's value against a number, text that contains, the
  top or bottom n (or percent), a two-colour scale or a data bar, with a fill, a text colour and bold; a workbook's own
  rules of other kinds are drawn, moved and deleted. Each edit goes to the server (`edit#CalcDocument`, a list of edits
  applied in order and calculated once), which answers the cells again. A data sheet's cells, rows, columns and name are
  not edited, nor its borders and merges; its column widths, row heights and frozen panes are. It takes no conditional
  formats either: a rule's range is cells, which other scopes' rooms and a refresh with another row count would not
  follow, so a rule goes on a sheet beside it, over formulas that read it. Every calculation walks every rule's cells,
  so a rule covers at most 100,000 cells, a sheet's rules 500 and a million cells in all, a workbook's 2,000 and two
  million; a rule is at most 4 KB, with at most three thresholds for a colour scale, five for icons and nine for a
  rating, and its colours are `#RRGGBB` (as a border's are). A workbook opened with more keeps what fits, and a sheet
  at most 2,000 merged cells, and a data sheet none of a file's rules; what is left out is logged and told. An insertion
  of rows or columns inside a rule's range, which grows it, is refused past those bounds. A colour of an opened file (a
  font, a fill, a border, a rule's, a sheet tab's) that is not `#RRGGBB` or a theme's is set to none, and a theme colour
  that is not `#RRGGBB` is the default theme's (a theme name of other than letters, digits, spaces and `-_.` is Office),
  logged: it would go into the XML of an export as it is. An edit of a rule names it by its place and by what it is, so
  one made after another person's changes of the rules, or a redo, finds its rule or is refused.
- **Editing together.** Everyone who has a saved document open edits the same workbook. An edit is the next row of
  the document's edit log (`moqui.calc.CalcDocumentEdit`), written under a lock of its head row, so the edits of every
  room and server are one order; every room of the document applies them in it, each over its own data (a formula
  that names `Orders[amount]` sums the rows of the room it is in). The log holds the edits as typed and never a value.
  The others who have it open are shown by name below the sheet, with an outline in their colour where they are (one's
  own other tabs as "You, in another tab", and an edit there as "You edited in another tab"); an
  edit by one is drawn in the others' sheets at once (the notification socket tells them, `calc:` frames, see
  [Qvt-Client](../ui/Qvt-Client.md#calcgrid-rooms)). An author edits a document they read; its owner saves it.
  A save keeps the group it is shared with unless another, or none, is chosen.

  ![Dashboards › CalcGrid as John Doe sees it while Hannah Okafor has the document open: her selection outlined in her colour, her name by the sheet tabs, and her unsaved edit in G3](../images/calcgrid-together.png)
- **Undo is each person's own** (Ctrl+Z, Ctrl+Y): it takes back the person's own last edit since the document was
  saved, whoever edited after it, with what the room took of the cells before the edit (their contents as typed and
  their own styles, the widths and heights, the sheet; for a border, the ring of cells around it too, whose facing
  sides it changes; the merged cells a merge, an unmerge, a fill or a deletion of rows, columns or a sheet met; the one
  conditional format the edit touched, found by an id the room keeps for each rule, and for a deletion of rows or
  columns the rules' ranges and formulas it moved or made `#REF!`). A rule another person changed or deleted since is
  passed by, as is a step whose sheet another deleted or which is a data sheet now, or one the engine refuses (a sheet
  name another took, a place no longer there), and the rest of the undo is taken back: the person is told how many
  were, their next undo goes on, and a redo leaves out an edit its undo passed by whole. A sheet's rename, move,
  deletion or addition is taken back on that sheet, wherever others' sheets put it, and a rule an undo leaves past the
  bounds (rows put back inside a rule added since) is taken off, as a room opened anew would trim it. An added rule is taken back when no one changed it since, wherever another's rows
  moved it; a changed rule only while it is as the change left it (a formula another's rows rewrote counts as
  changed), and a rule a deletion of rows moved only while it is as the deletion left it. A refresh that changes a data
  sheet's number of rows moves the formulas the room took for undo as it moves the workbook's own, through the engine's
  displacement (`crates/moqui-calc/src/room_displace.rs`): an undo after it types back `=SUM(Orders!B2:B151)` where it
  took `=SUM(Orders!B2:B101)`, and a cell of a row the refresh took away as `#REF!`, as the workbook's own formula would
  be. A conditional format's formulas stay as taken, as the live rules do: the engine moves only the rules of the sheet
  whose rows move, and a data sheet holds none.
- **Assist's edits** ([Assist](../ai/Assist.md#sheets-and-data-grids)) are in the log as "Assist for" their person, apart from
  the person's own undo. One of them is taken back on its own (`takeBack#CalcEdit`, `room_takeback.rs`), after a save too,
  with the cells found where rows, columns and sheets moved them and what was changed since left as it is.
- **Unsaved edits are kept** in the log until the document is saved: they outlast a restart and everyone leaving, and
  the status line says how many there are. Save document makes a version of everything up to then; Discard takes
  every unsaved edit back, everyone's. A version saved outside CalcGrid (a definition restored, a git pull) begins the
  log again from it.
- **Refresh** reads the data sheets again and calculates. When a data sheet has as many rows as before, its rows are
  replaced in the open workbook and only what reads them is calculated again; with another number, the workbook is made
  again from its stored form and every formula over the data moves with the rows. **XLSX** downloads the workbook as it
  is, data and calculated values, with the document's charts as Excel charts on a sheet named Charts; a scheduled
  export holds them too.
- **A document** (Save document, Documents) is a report definition of type `calcgrid`: the data sheets' sources,
  the charts, and the workbook without its data. No row of a data sheet is stored, no value calculated from one, and
  none of the data's texts; opening reads the data again as the user who opens it. Its versions and sharing are the
  definitions' ([Monitoring](Monitoring.md#the-dashboards-app)); it is at most 8 MB.
- **Formulas over a data sheet** name its columns (`=SUM(Enumeration[sequenceNum])`): the sheet is a table named for
  it, its name with `_` for each character other than a letter or a digit, and `_` before a name the engine would read
  as other than a table's (a cell's name such as `Q1`, `FY2026` or `R1C1`, `TRUE`, one that starts with a digit or a
  letter other than A to Z: a sheet `Q1` gives `_Q1[amount]`). A data sheet whose name gives a table name an earlier
  one's took (`a b` and `a_b`) has `_2` after it (`a_b_2`), in the document's order of its data sheets. The layout
  gives each data sheet's (`table`), which the views complete and point with. An edit calculates only the formulas that read what it changed, and what reads those; inserting or deleting rows
  or columns, and a refresh with another number of rows, calculate every formula. The toolbar shows how much of the
  server's memory the open workbook takes (from a megabyte), and an author a warning with the time when the last
  calculation took longer than `calc@slow-ms` (250 ms; [Conf settings](#conf-settings)); the server then logs one line
  naming the document (or the room of one not saved) and the time. The formulas of a calculation may take `calc@max-ms`
  (2 seconds; the conditional formats are drawn after them and may take as long again; the export of a saved document has
  two minutes, and is refused when its formulas take longer): past it the formulas not done hold `#CALC!`, and the toolbar says how many were not calculated in time and which. An edit's rows of the log, and those of the others
  it follows, are applied under the log's lock and calculated once after it, so no editor waits on another's edit's
  calculation; a save still calculates the stored form under the lock. A text that a
  formula makes is at most 32,767 characters, as in Excel, and an array that does not fit in memory, or that would take
  what the calculation's formulas hold at a time past about 2 GB, a function with more
  steps than it can take, a LAMBDA that calls itself too deeply, or a formula nested more than 256 levels deep is an error
  in its cell alone. Each open workbook has that memory for itself, and a formula that another waits for shares it. What a
  dynamic array makes the workbook remember of the empty cells its formulas read comes on top, and only the time limit
  bounds it.
- **In the terminal** (`moqui tui`, over SSH, the browser's terminal): the grid's list of records has a link to Calc,
  and `?mode=calc` (or a document's `definitionId`) shows the workbook as a sheet, the `calcgrid` component
  ([TUI](../ui/TUI.md#components)): the cells that fit, the formula bar, the sheet tabs and who else has it open,
  edited with the keys of the browser's toolbar. It follows the room as the browser does, its edits and who is where
  pushed (in the server's process, and over `--server` on the notification socket), and reads it every second and a
  half where its link cannot push.
- **On a schedule.** A saved document is scheduled as its workbook, an Excel file with its data and calculated
  values, as a dashboard is scheduled (Dashboards › Reports, Scheduled reports): the run reads the saved version as
  its owner, under their current access, and a data sheet that is not available or over the row cap refuses the run.
  A recipient other than the owner is sent the owner's file only when their scope is the owner's
  ([Report delivery](Monitoring.md#report-delivery)). In CalcGrid a saved document's Schedule (to one who may schedule
  for themselves) opens the schedules screen with the document chosen: Tools' Scheduled reports, or the mount's
  (`reportLinks.schedules`; BOSS: Insights › Scheduled reports, with Insights' recipient cap). A run, Send now, a
  recipient's own report and the recipients' scope check render or read the document in a context of their own, signed
  in as the owner or the recipient, so the schedulers hold `render#CalcDocument` and `get#CalcScope` as their own grant
  (members of `CALC_GRID`; BOSS grants both to its Insights groups).

### CalcGrid and access profiles

Dashboards › CalcGrid (`Dashboards/CalcGrid.xml`, `CalcGrid.qvue`, `template/CalcGrid.js`) is the same workbook for
people who are not administrators: a list of the documents the viewer reads, one opened as a sheet, refreshed and
exported, and for an author a new document over an entity, a view or a search dataset, saved, shared with a group of
their own and deleted. Its sources are entities and views, and search datasets: no SQL, no file as a source. Another
app shows the screen under its own root ([Mounting the report screens](Monitoring.md#mounting-the-report-screens));
BOSS shows it under Insights.

The page, its sheet and the terminal's page are in the viewer's language, with the description of an access profile where
it has a translation. The engine's own errors and notes, and the terminal's menu and status line, are English.

What a person reads there is set in the authorization data, not in a document. A call is made one of two ways:

- **The Tools app's own access** (no profile): every source of the data grid, no filter, for a holder of `TOOLS_APP`.
  It is offered in the Dashboards app, not under another app's root.
- **An access profile** the caller holds (`crates/moqui-calc/src/profile.rs`), which is an artifact group:

| Part | What it is |
|---|---|
| Profile artifact | `org.moqui.calc.profile.<profileId>`, a service-type member with `inheritAuthz` Y. CalcGrid enters it before it reads a source, so every find below is authorized by the profile's grant and gets that grant's entity filters, whatever other grants the user holds |
| Offered entities | A service-type member `org.moqui.calc.entity.<entityName>` (or a pattern) for each entity and view. An offer is CalcGrid's own name, as a report dataset's artifact is: it grants nothing on the entity anywhere else. A view is read only with every member entity offered too |
| Offered datasets | A service-type member `org.moqui.calc.dataset.<datasetId>` (or a pattern) for each search dataset a data sheet may be over. It grants nothing on the dataset: the dataset is read under its own policy, as the reader (below) |
| Grant | An `ArtifactAuthz` of the group for a user group, `AUTHZT_ALWAYS` for view. One for all actions also makes its holders authors, under this profile alone (below) |
| Row scope | `ArtifactAuthzFilter` rows on that grant, naming `EntityFilterSet`s. The Entity Facade applies them on each find, through a view's aliases too; a filter that cannot be applied fails closed |

- **Refused, not read whole.** Under a grant that has a filter set, an offered entity that no filter of the sets
  applies to is refused ("Not available"). So the plain members a view needs (an order's header has no organization;
  its part has) are offered without being readable on their own.
- **A search dataset as a data sheet** (plans/archive/IronCalc-DB2.md CG5.5): the source `{type: "dataset", datasetId,
  query}` is a dataset's documents (`query`: a report query's `from`, `thru`, `query`, `queryString`, `filters` and
  `sort`; the New dialog and the Tools grid ask for the last 7, 30 or 90 days or year, 30 by default), read by calling
  `org.moqui.report.ReportServices.run#Query` as the reader (`crates/moqui-calc/src/dataset.rs`) in pages of 1,000
  through the search's cursor, up to the sheet's 100,000 rows. The dataset's own policy decides the rows: the reader's
  own grant of `org.moqui.report.dataset.<id>`, its documents' groups and its row filter ([The Dashboards
  app](Monitoring.md#the-dashboards-app)); the profile is not entered, and only says the dataset is offered
  (`org.moqui.calc.dataset.<id>`); the Tools app's own access offers every dataset its holder reads. Under a profile
  whose grant has filter sets, a dataset whose definition does not scope its rows to each reader is refused, as an
  offered entity no filter applies to is: it needs a `rowFilterService` or `contextFilters`, and a `rowFilter` alone
  (the same rows for everyone) is not enough (`get#DatasetScope` `rowFiltered`, decided from the definition whatever
  the caller). The columns are the sheet's `columns`, else the fields the dataset declares
  (`get#Dataset`), else its first page's, but `_id`, `_type` and `_timestamp`; a new document keeps the columns its
  first read found in its spec, so every later read, room and the saved document have the same ones whatever documents
  a window holds, and a window with no document is a sheet of its header. A page after the first that does not read
  ends the sheet there, its rows kept, marked as cut and the opener told. A dataset a service makes (`calcgrid`
  itself) is refused, as is an `index:` alias. Its scope is the reader's effective row filter: `get#DatasetScope`
  answers its fingerprint, so readers with other row filters have other scopes and rooms of one document (an app whose
  root denies `ReportServices.*` grants it to its CalcGrid users, as BOSS does to its Insights groups). The New
  dialog (`find#CalcEntities` `datasets`) and the Tools grid's chooser offer the datasets; in the Tools grid a
  dataset opens in Calc only. The terminal starts no document over a dataset.
- **Checked on every call**, in the engine: opening, each viewport, a refresh, an export and a save each run as the
  caller under the profile named, authorization on whatever the caller disabled, and a room is read only under the
  profile it was opened under. Naming a profile gives no right.
- **A profile's filters read the user's scope** as the applications set it: Mantle's are the organizations the user
  works in (`setup#UserOrganizationInfo`, which an app's root screen calls; the Dashboards screen, and CalcGrid itself
  when it enters a profile with no screen before it, call it where Mantle is there). With no organization the filters
  match nothing.
- **Who may do what:** `CALC_GRID` is the screen and its services. An author makes, edits and saves documents. Under
  every profile they hold that is who has `CALC_GRID_AUTHOR` (update on `org.moqui.calc.document`); under one profile
  alone, who has update on that profile's own artifact (`may_author`). No other profile's rights count, and
  `get#CalcProfiles` says `canAuthor` for each. A holder of a profile who is no author under it opens the
  documents shared with them, refreshes and exports, and sees the authors' edits as they are made. An author edits a
  document they read, with the others who have it open; it is its owner's to save and delete. An author under one
  profile alone changes only a document whose data that profile offers, or one over no data that is their own, so opening
  a shared document under another profile gives its reader no edit of it: each state of the room says `canChange`, and
  `whyReadOnly` to such an author, and the page and the terminal then show the document read only, with that reason. Whether they may save a document is the report
  engine's to say (`calcAccess` `canSave`: whether `save#Definition` is permitted to them on this screen, which its grant opens and an
  app's deny closes): where they may not, the page offers Save to Files alone.
- **A blank spreadsheet** (Blank spreadsheet, or New with no data chosen; `open#CalcDocument` `blank`) is one empty
  sheet over no data, under a profile an author's, saved and shared as any document.
- **A workbook to start from.** New takes a workbook file (Start from a workbook: xlsx, xlsm, xlsb, ods, csv or tsv,
  at most 32 MB, inflated within 64 MiB), alone or beside an entity: the workbook's sheets, formulas and styles are the new
  document's, and the entity is its data sheet, added after them and read as the author (`calcUpload`,
  `open#CalcDocument` `workbookBytes`). A formula of the workbook names the data as one typed in CalcGrid does, by the
  entity's table (`OrderPart[partTotal]`) or its sheet (`OrderPart!B:B`), though the workbook was made without it.
  Under a profile it is an author's. A workbook alone is a document over no data, as a blank one is; it may open larger
  than a document stores (8 MB), and is then exported and not saved. By its location (`workbookLocation`) a file opens
  only with the Tools app's own access. Over an entity a workbook with a sheet named as the data sheet, or a table or
  name of the data sheet's table name, is refused (rename it first), and so is a tab that differs from it only by what
  a name may hold unseen (a trailing space, a zero-width, bidirectional or other ignorable mark, an accent written
  apart); one of other letters that look alike is another name. What the import leaves out of a workbook is gone from
  the document once it is saved, and from a file written from it. `open#CalcDocument` answers what it can tell of it:
  `leftOut` (sheets that could not be read), `asValues` (values and formulas, no style) and `lost`: macros, pivot
  tables, comments, tables, links to other workbooks and form controls by the names of the file's parts, and the
  engine's notes on its drawings (a shape, a chart of a kind there is none of, a drawing past the first 10,000, charts
  past 32 MiB). Print settings, data validation, protection and links past about a million are not told. The data sheet
  holds only the rows its reader may read. Over an entity, without its data it is at most 8 MB, as a saved document is.
  A saved document's workbook is held the same way when it opens, whatever wrote its definition: what a data sheet
  holds below its header, and what is drawn over its rows or hides them (conditional formats, merged cells, comments,
  drawings, links, hidden rows, columns or sheet, a width or height too small to see or too large to see past), is
  taken off, its widths, heights and frozen panes kept; its cells are drawn in a plain style of their own, never the
  workbook's first, and its dates in the workbook's date system (a 1904 workbook from Excel for Mac shows the same
  days); a tab named like a data sheet is renamed (`Orders (renamed)`), with a warning, so the document still opens;
  and a table or name of the data sheet's elsewhere refuses it. In a room no sheet is renamed like a data sheet.
- **A file of the viewer's own.** **Open in CalcGrid** in the menus of files ([Openers of a file](../ui/Qvt-Client.md#openers-of-a-file),
  the file-opener `calcgrid` of Dashboards, Insights and Commons) opens a workbook or CSV of a drive, a mail message or a
  page as a new document over no data: `calcOpenFile` takes it as `fileSource`, resolved as the viewer
  (`DocumentSources.js` `fileFor`), under the same bounds as an upload, and writes nothing. It opens under the current
  access when the viewer authors under that, else under the first they author under (`calcAccess` `fileAccess`). The opener
  is offered to one who authors under any (`offer#FileOpener`). The sheet of a file that Assist may not open itself (one of a
  records drive, say) is refused to agents until its user saves it as a document, and the page tells Assist nothing of it
  (`keptFromAgents`; [Attack surface](../security/Attack-Surface-Tools.md#monitor-dashboards-and-calcgrid-grants)).
- **Save to Files** (`calcSaveFile`) writes any open sheet as an XLSX to a drive: a copy, beside the file it was opened from
  or in My files where the viewer may not write there, or a new version of that file. A new version is offered only for
  an XLSX read whole (nothing in `leftOut`, not `asValues`), on a drive that keeps versions, that the viewer may write;
  the dialog says what may be lost. It is saved only while the file has the digest it was opened with: otherwise the
  answer is `conflict` with `currentDigest`, or `gone`, nothing is written, and the user chooses a copy or their version
  over the change. A sheet with database rows says that the file holds the rows, for everyone who may open it. A
  workbook over 32 MB is refused (`export#CalcDocument` `maxBytes`) and can be downloaded. The terminal has Save to Files
  last in its menu, as a copy. A sheet from a file is a scratch workbook: its changes are the room's until they are saved,
  and the server drops a room after 20 minutes without a request (`room.rs` `IDLE`) or when it restarts. While it has
  changes that are not saved the page asks for it every four minutes, until twelve hours after the last change, and the
  terminal every five minutes while its screen is open. The page asks as a check
  ([Entity Watch](../logic/Entity-Watch.md)), which is no use of the sign-in: a sign-in nobody uses still ends at
  `session-config@timeout`, and the sheet 20 minutes after it. When the page is left for another screen the room stays, and
  CalcGrid opened again in the same app and tab within 20 minutes offers the sheet. The list of such sheets is in the
  tab's memory: closing or reloading the tab loses it, and only the CalcGrid page asks first.
- **Add to dashboard** puts the cells selected (or the sheet's used area) of a saved document on one of the viewer's
  own dashboards, as a table, bars, a pie or a number: a panel over the dataset `calcgrid` (below). For a document
  with charts it also offers a chart of this document: the panel names the chart by its id and is drawn as the chart
  is (a column chart as bars, a bar chart as bars across, a line, an area or a pie), its title the chart's. Read as names
  the access profile the panel reads under, one the author holds (the panel's `profileId`); left at each person's own
  access, the panel names none.
- **A shared document shows each reader their own rows.** It stores its sources and its workbook without data; each
  person who opens it gets the rows their profile and scope give, in the room of their scope: the readers of one
  organization share a room, another's has its own, and an edit in either reaches both. A reader whose profile does
  not offer a sheet's source gets that sheet as "Not available" and the rest of the document.
- **An exported XLSX** holds the rows its exporter could read, and is a file from then on.
- **A mount** names the profile with `reportPolicy.calcProfile`, or leaves the choice to the viewer among the ones
  they hold. With `reportPolicy.calcDocuments` false it keeps no documents: files open and are saved to Files, and Save
  document, sharing, the list and panels are refused.
- **The profile `files`** (`CALC_PROFILE_FILES`, `tools/data/MonitoringSecurityData.xml`) offers no entity and no dataset,
  so its holders author over their own files and read no data by it. An app grants it for all actions; BOSS does to every
  internal user and shows Commons' CalcGrid under it alone. A profile that offers nothing comes last among the ones a
  person holds (`held_ids`), so it is never what they read under when they chose none and hold another.
- **The current access.** The profile a person chooses in CalcGrid (the Data select) is kept as theirs (the user
  preference `calc.profile`, `set#CalcProfile`; `tools` for the Tools app's own access). What an application grants a
  person is so what they see in the Dashboards app too, and they switch between the profiles they hold there.
- **On a dashboard and in a report.** The shipped dataset `calcgrid` (`tools/report/calcgrid.json`, a dataset whose
  source is the service `get#CalcFrame`) answers a range of a saved document as a table: a panel query names
  `datasetId: "calcgrid"` and the parameters `definitionId` and `range` (as in a formula, `Summary!A1:D20`; the first
  row names the columns), which the dataset declares, so the panel editors offer the documents and the profiles as
  choices ([A dataset's parameters](Monitoring.md#the-dashboards-app)), and the table, chart and stat panels draw it.
  The table has the range's first 10,000 rows, without the rows and columns past the last one the sheet uses, so a range
  may name more than there is. One of more than 500,000 cells is refused.
  A column's values are the cells' own (a number stays a number), and a column of numbers in a number format also
  carries each cell's text as the format shows it (`config.texts`), which the table and stat panels show, in the
  browser and the terminal (`50%` for 0.5 in `0%`); when every number of it has one plain format (`0`, `#,##0.00`,
  `0.0%`) its `decimals` and, for a percent, the unit `percentunit` (the value times 100) format totals and
  reductions too (a gauge's meter is of the percent, out of 100; a count is of rows, in no unit). A panel's value
  mappings, and a unit or decimals the panel sets for the field, come before a row's text. A sort or filter of the
  panel keeps each row's text with its row.
  With `chart` (a chart's id) in place of `range` it answers one of the document's charts as a table: a column
  `Label` of its labels (a point past the last label is labelled by its place, from 1) and a column of numbers for each series, a row for
  each point, with the chart's type and title (`chartType`, `chartTitle`); the bar, line, area and pie panels draw
  it. Each chart has an id the server gives it when a `charts` edit arrives, kept while the views send it back with the
  list (`crates/moqui-calc/src/charts.rs`); a document saved before charts had ids gives each `chart<n>` by its place
  when it opens and keeps it at its next save, and `chart` also takes a chart's index (from 0). A chart panel follows
  the document as a range panel does (its `live` room). Both are drawn in playlists, the wall display, report
  previews and scheduled reports as any panel. A panel is read as its viewer, under the profile its parameters name
  (`profileId`) or, with none, the viewer's current access: the one they chose while they hold it, else the Tools
  app's own when they have it, else the first profile they hold. A scheduled report runs as its owner, so under its
  owner's. A viewer who holds none gets "Not available". The document's room is kept for the viewer and read again,
  its data read anew when over a minute old. A reader of the dataset holds `org.moqui.report.dataset.calcgrid` and
  `get#CalcFrame` as their own grant (both members of `CALC_GRID`; BOSS grants both to its Insights groups), and
  `check#DefinitionRead`, which CalcGrid asks of a saved document on every call.

  ![A dashboard with two panels of one CalcGrid document: its column chart, drawn as the chart is, and a range of its Summary sheet as a table](../images/calcgrid-dashboard.png)

The profiles that ship are Mantle's **`sales`** (`mr-mantle/data/10-seed/Sales.xml`, group `CALC_PROFILE_SALES`):
orders by their part (`OrderPart`, `OrderHeaderAndPart`, `OrderHeaderAndPartSummary`, `OrderItemAndPartSummary`),
returns, invoices (`Invoice`, `InvoiceSummary`), payments, parties (`Party`, `PartyDetail`), products, categories and
stores. It ships with no grant. BOSS grants it to its Sales administrators, managers and readers with
`MANTLE_USER_ORG`, `MANTLE_ACTIVE_ORG`, `MANTLE_PRIVATE_CONTACT` and `CALC_NO_PAYROLL` (below: no invoice or payment
of a person's pay; `InvoiceSummary` aliases `payrollOrigin` for it, and a find that names its fields groups by none of
it), and `CALC_GRID_AUTHOR` to the administrators alone; each reaches CalcGrid as an Insights user. Mantle's **`accounting`** (`10-seed/Accounting.xml`,
`CALC_PROFILE_ACCOUNTING`): invoices, payments, financial accounts, ledger transactions (with their entries, through
`AcctgTransAndEntry`) and time periods; beside it the filter set `CALC_NO_PAYROLL`, which keeps a payroll-origin invoice,
payment or transaction (a person's pay, `PAYROLL_VIEW`'s alone) off the sheet and refuses a view of them without the
`payrollOrigin` alias (`InvoiceSummary` has it, and is offered). BOSS grants it to the groups that read the books
(`BOSS_ACCOUNTING_ADMIN`, `_GL`, `_READ`) with `MANTLE_USER_ORG`, `MANTLE_ACTIVE_ORG` and `CALC_NO_PAYROLL`. Mantle's
**`marketing`** (`10-seed/MarketingAndCommerce.xml`, `CALC_PROFILE_MARKETING`): campaigns, contact lists and market
segments; beside it `CALC_NO_MAILBOX`, since the organization filters let every mailbox list through to the Inbox's own
rules. BOSS grants it to `BOSS_MARKETING_ADMIN`, `_ANALYST` and `_READ` with `MANTLE_USER_ORG`, `MANTLE_ACTIVE_ORG` and
`CALC_NO_MAILBOX`. The administrators of each author documents, and each reaches CalcGrid as an Insights user. Another
profile is data in the application that owns its entities: the group, its offers, and a grant with its filter sets.

Specs: `mr-mantle/test/account/CalcGridAccounting.spec.js` and `test/marketing/CalcGridMarketing.spec.js` (each
organization's own rows, no payroll invoice, no other organization's mailbox, an entity not offered),
`tools/test/CalcGridDataset.spec.js` (a dataset's sheet under a profile, two readers' row filters and rooms, a service
dataset and one not offered refused), `mr-mantle/test/order/CalcGridSales.spec.js` (the profile's rules: own organization only, an entity not
offered, one no filter applies to, no organization, an author and a viewer, a shared document, the scope a scheduled
export may go to, two organizations editing one document, an author's uploaded workbook), `tools/test/CalcGrid.spec.js`
(the Dashboards screen, the edit log, undo and discard, a scheduled export, the dataset's parameters, a chart panel, an
upload and its refusals), `mr-boss/test/Insights/InsightsCalcGrid.spec.js` (the BOSS grant and
mount), `crates/moqui-core/src/user/filter_tests.rs` (a profile frame gives its filters to the finds below),
`cargo test -p moqui-calc` (rooms of two scopes following one log, every edit taken back, borders, merges and
conditional formats among them, chart ids and frames, an uploaded workbook's formulas and refusals, a saved overlay
held at open), `webroot/test/client/WebrootCalc.spec.js` (the sheet's helpers and the Tabulator internals it takes
over), the CalcGrid acceptance walk (`tools/test/acceptance/client/CalcGrid.spec.js`: the fill handle, pointing, a
merge, a border and a rule in a browser) and the terminal's in
`crates/moqui-tui` (`components/calc_tests.rs`) and `crates/moqui-host/tests/it/monitor_tui.rs`.

**Saved views** (`moqui.database.GridView`).

- **What one holds:** the source spec and the layout (columns, widths, order, frozen columns, filters, sort).
- **Who sees it:** owned by their user, and shared or not.
- **A view of a SQL source** can be saved only by a user who may run SQL. The screen shows its SQL before running
  another user's view.

**Secrets and restricted entities.** The grid refuses, for reading and saving:

- the identity-admin, secret-config and audit entities, and any view with one of them as a member
  (`UserAccountAndGroup`, `UserGroupMemberUser`);
- `UserAccount`'s password fields, whether by name or as a view's alias that renames one. These are left out of
  columns, rows and exports, and take no sort, filter or condition.

## SQL

Tools › SQL (`Sql.xml`, `Sql.qvue`, with `SqlTui.xml` for the terminal, where the statements are the `code` component
and Ctrl+S runs them) needs `SQL_RUNNER_WEB` and authorization for all actions on the Tools app. The services check
both whatever calls them.

- **The editor:**
  - CodeMirror with the Postgres, MySQL or MariaDB dialect. Completion of tables, columns and entity names comes from
    `get#SqlCatalog`.
  - Ctrl+Enter runs the statement at the cursor or the selection; Ctrl+Shift+Enter runs the script.
  - `:name` parameters are bound as values.
- **Asked once.** Opening the page asks for a sign-in in the last five minutes ([Recent
  sign-in](../security/Recent-Auth.md#administrators-tools)) and opens the runner for the session (`open#SqlRunner`), which
  stays open while it is used, to an hour without. No run asks after that; a run in a session that never opened it is
  refused, a data grid's, a Calc sheet's or an ETL mapping's SQL too.
- **Read only by default.** `run#Sql` runs statements in a read-only transaction (`SET TRANSACTION READ ONLY`,
  `START TRANSACTION READ ONLY`), so the database refuses writes. A read-only run takes only a query, without the
  calls that reach past the tables (the server's files, other sessions, `pg_notify`, `set_config`, the functions that
  run SQL text, MySQL's `LOAD_FILE` and `INTO OUTFILE`), and on Postgres it runs as the role
  `moqui_sql_reader` where the connection may take it: the embedded cluster makes that role at its start, and an external
  server's administrator may; without it a superuser's read-only run is refused. A MySQL `/*! … */` comment is refused
  too, since MySQL runs it. A run with changes is the connection's own role: on the
  embedded cluster `moqui_app`, which owns the databases and is no superuser, so `CREATE DATABASE`, `CREATE ROLE`,
  `ALTER SYSTEM`, a server file and an extension that is not trusted are refused there.
- **Allow changes:**
  - With the switch on, Run first asks `classify#Sql`, which lists the statements that may change data.
  - The confirmation gives a one-time token (`moqui.database.SqlRunToken`) for this user, `db` and text, good for ten
    minutes on any instance; `run#Sql` spends it.
  - A script with changes is one transaction, stopping at its first failure, unless each statement runs on its own.
  - `VACUUM`, `CREATE INDEX CONCURRENTLY` and `CREATE DATABASE` run outside the transaction.
  - Transaction control (`COMMIT`, `BEGIN`, `SET TRANSACTION`, …) is refused in every mode.
  - On MySQL and MariaDB, DDL commits implicitly, and the confirmation says so.
- **Production** (`instance@purpose` production): a run with changes also needs the database's name typed.
- **Limits:** 500 rows per query (at most 100,000), with Fetch more for a read-only query. The timeout is 5 minutes
  (at most an hour).
- **Results:** each query gets a result tab. A plain query run read only can be sorted, filtered and fetched again;
  other results hold the rows they fetched. Results copy, download as XLSX (`SqlDownload.xml`), or open in the grid.
- **Cancel** (`cancel#SqlRun`): a run has a `runId`.
  - On its own instance, the connection's canceller stops it.
  - On another instance, it is found by its running audit row and stopped with `pg_cancel_backend` or `KILL QUERY`,
    once the session is checked to be the same one.
  - A user cancels their own runs; `DATABASE_ADMIN` cancels any.
- **Explain** (`explain#Sql`): `EXPLAIN (FORMAT JSON, VERBOSE, BUFFERS)` on Postgres, `EXPLAIN FORMAT=JSON` on MySQL
  and MariaDB. Explain analyze runs the statement. For one that may change data it needs the token and runs in a
  transaction that is rolled back.
- **History and saved queries:**
  - History is the user's own audit rows (`find#SqlHistory`).
  - Saved queries are `moqui.database.SavedQuery`, owned and optionally shared.
- **The audit:** every statement writes a `DatabaseAudit` row (`DbaSql`), reads and failures included, in a
  transaction of its own. So does a refused attempt with changes. See [The audit](#the-audit).
- **The read fence:** an agent's read tool still refuses non-queries (`fence::check_sql`).

## Export and snapshots

- **Export** (`Data/Export.xml`) writes entity data as XML, JSON or CSV to the browser (a download), a file or a
  directory on the server. More than one entity as CSV to the browser is a zip with a file for each. Filter is a
  JavaScript object of field values the records must have, such as `{statusId: 'X'}`.
- **Snapshots** (`Data/Snapshots.xml`) exports and imports whole snapshots as zips in `runtime/db/snapshot`. Upload
  Snapshot puts a zip there, replacing one of the same name; Download and Delete act on one. A snapshot made without the
  `ADMIN_BACKUP_DOWNLOAD` permission (a scheduled job with no user too) has no restricted entity, password or encrypted
  field and is named `<name>-partial.zip`; any other file is a full one, which only a holder downloads or deletes.

A snapshot can replace accounts, passwords, permissions and scheduled jobs. Import only a file you trust.

A snapshot loads into an instance that has its seed data and an account to sign in with. Upload, Import and Download
need `ADMIN_BACKUP_DOWNLOAD`, and a snapshot taken by a holder of it has every field. They also need a sign-in of the last
five minutes ([Recent sign-in](../security/Recent-Auth.md)): the page asks for the password first, and keeps the chosen file.
Every way to start an import by hand asks (the service, its job, Service Run), and so does a change of the import's job, its
schedule and parameters; a scheduled run does not. The import (the service
`import#EntityDataSnapshot`, which the page starts as a job) goes on past what it cannot load. The messages of its job run
begin with the totals and the entities left out, and its errors count what failed by entity; both are cut at 4,000
characters, and the results of the run have the two lists, by entity, uncut.

- **Order.** An export of every entity writes each one after those its foreign keys name. A record whose related record
  is not there yet waits for it and is written when that one is, so records that refer to one another load in any order.
  The records that wait may hold 128 MiB; past that one fails, and says to import the snapshot again.
- **Records that fail.** A record that is refused or cannot be stored is left out, with the records nested in it, and the
  others are loaded. The failure of an entity counts its records, names the first five for a reason and tells the first
  five reasons; the server log has the first 100 records of each entity. Records are written up to 500 at a time, each
  group in a transaction of its own that **Transaction Timeout** bounds, so an import that is interrupted leaves what it
  has loaded.
- **Records already here.** The snapshot's record takes the place of one with the same id, but for its created date and
  creator, which are kept as at any update, and unless it would change a field that cannot be changed once it is stored:
  that one fails. A field of type `json`, such as `customFields`, is put on the one here as in any load: the keys the
  snapshot has change, and a key only the row here has stays ([Custom Fields](../data/Custom-Fields.md#writing)). A
  history or evidence is not replaced: the audit log, sign-ins, refused uses,
  visits, secret accesses, the audit of SQL, model calls, job runs (`use="logging"`), changes of authorization, vault events
  and the others of `SNAPSHOT_KEPT_ENTITY_KEYS` (`crates/moqui-entity/src/entity/sensitive.rs`). The row here stays, and
  the snapshot's fails unless it is the same. Any instance's ids start at the same number, so the first rows of the
  snapshot's audit log usually do.
- **Left out by rule.** The records only their own services may write (external database connections, database jobs, the
  kept uses of protected files, operation receipts, code agent runs, shared locations and their trails), and the running
  state of the instance the snapshot was taken from (its sessions, locks and cluster members). Enter the connections
  again; the rest belongs to the other instance (`snapshot_left_out`, in the same file).
- **Service elements** of a data file are not run: an export writes none. Each service named fails, with how many elements
  name it.
- **Sequences** are raised to the snapshot's and never lowered.
- **Dummy Fks** makes a dummy record for a related one that is in neither the snapshot nor the database. Without it the
  record that names it is left out. No dummy is made of an account's permissions or another restricted entity.
- **Entity rules** are off unless **Disable Entity Eca** is false. With them on, a group that fails is written again in
  smaller ones, and the rules of its records run again each time, a dozen times or so for the record at fault. What a rule wrote in
  the group's transaction is undone with it; a service it called in a transaction of its own, a mail it sent or a request
  it made has then happened more than once.
- **Encrypted values** open only under the seal they were written under. A snapshot of another instance says so: its
  keyring is not loaded, nor is a record with an encrypted value, and this instance's own keys stay as they are. To move
  the whole of an instance, move its `seal.json` too ([Run-Deploy](../Run-Deploy.md#where-secrets-live)), or restore a
  backup.

## Schema

- **Entities and Entity** (`Schema/Entities.xml`, `Schema/Entity.xml`): the entity list with table sizes, and one
  entity's fields with its table's differences. Use **Include deprecated** to find retired entities and **Include
  deprecated fields** on one entity to see its retired fields. The detail also identifies runtime state and tables
  rebuilt from source.
- **Check Tables** runs the framework's table check and shows the DDL it ran.
- **Indexes and keys** (`Schema/IndexesKeys.xml`, `compare#Schema`): the model against the database. It shows:
  - missing tables;
  - missing, extra and differently typed columns;
  - missing, extra and invalid indexes;
  - missing and extra foreign keys;
  - on Postgres, foreign keys no index leads with.
- **Plans** (`plan#SchemaChanges`): a selection becomes the statements that fix it, in their online forms:
  - Postgres: `CREATE INDEX CONCURRENTLY IF NOT EXISTS`, `DROP INDEX CONCURRENTLY IF EXISTS`, and a foreign key as
    `ADD CONSTRAINT … NOT VALID` then `VALIDATE CONSTRAINT`. An invalid index is dropped and made again.
  - MySQL: `ALGORITHM=INPLACE, LOCK=NONE`.
  - The screen shows the plan. With `DATABASE_ADMIN` it is stored as a Pending job that runs as shown.
- **Download DDL** (`get#SchemaDdl`): `CREATE TABLE`, index and foreign key statements of the selected entities, in the
  database's dialect, from the builders the table check uses.
- **Load wrap** (`plan#LoadWrap`): Data › Load and Snapshots can drop the foreign keys of the loaded tables first and
  make them again after (Postgres `NOT VALID`, then `VALIDATE CONSTRAINT`).
  - The load runs on a worker as the `DatabaseLoadWrap` ServiceJob (`tools/service/moqui/tools/DatabaseLoadServices.xml`).
  - It runs as the user, through `ec.artifactExecution.runAsUser`.

**Jobs** (`moqui.database.DatabaseJob` and `DatabaseJobStatement`). A job is only a plan the server made:
`plan#SchemaChanges`, `plan#TableMaintenance` or `plan#LoadWrap`. No service takes statement text for a job.

- **Running** (`run#DatabaseJob`, on a worker):
  - Each statement runs on a connection of its own, outside a transaction, with no statement timeout. Its backend id
    and start are recorded.
  - Statements that take a strong lock wait at most the job's lock timeout (5 s by default) and are tried three more
    times. The `CONCURRENTLY` forms, `VALIDATE CONSTRAINT`, plain `VACUUM` and `ANALYZE` take none.
  - A failed statement does not stop the others, and one whose dependency failed is skipped.
  - When the job ends, its user is notified on topic `DatabaseJob`.
- **Progress** (`get#DatabaseJobStatus`, which the job's page polls) and the sessions blocking it:
  - Postgres: `pg_stat_progress_*`, and `pg_blocking_pids` joined to `pg_stat_activity`;
  - MySQL: `performance_schema` stages and `sys.innodb_lock_waits`;
  - MariaDB: the `PROCESSLIST` progress.
- **Cancel** (`cancel#DatabaseJob`) works from any cluster member: the running statement is stopped by its recorded
  backend id, or by the local canceller.
- **After a restart:** a job left Running by an instance that is gone is marked Failed. A plan never run is deleted
  after a day.
- **Permission:** running and cancelling jobs need `DATABASE_ADMIN`.

## ETL

Mappings load files, SQL results and entity data into entities or services. The services are `EtlServices.xml` and
`crates/moqui-tools/src/etl/`.

**The screens** (`Etl.xml` and `Etl/`). `Etl.xml` also holds the JSON transitions that the mapping form and the grid's
Load into… call.

- **Mappings** (`Etl/Mappings.xml`): the saved mappings, found by description or target, with copy and delete.
- **Mapping** (`Etl/Mapping.xml`, `Mapping.qvue`; read only in the terminal):
  - the source, the target and the options;
  - the source column to target field table, with each field's converted sample value and error (`check#EtlSample`, the
    first 200 rows), and a test against another file;
  - Save, Check (the whole source, nothing written), Run, Schedule, and the mapping's runs.
  - An expression field needs `GROOVY_SHELL_WEB` and a SQL source `SQL_RUNNER_WEB`. Without them those inputs are
    disabled.
- **Schedule** (on the Mapping, the `etlSchedule` transition) makes a `ServiceJob` that calls `run#EtlMapping` with
  the `mappingId`. See [Scheduling](#scheduling) below.
  - The cron expression is checked first: one that does not parse, or is never due, is refused. The answer gives the
    next run.
  - The owner's own mapping is stored again, so the schedule gets the same checks as a change of the mapping. Another
    user's mapping is scheduled only by a holder of `DATABASE_ADMIN` and `ADMIN_LOGIN_AS` whom the owner holds no
    access beyond (`ec.user.heldBeyond`). It is not stored again, since a store by another user makes the mapping theirs,
    and it runs as its owner's job.
  - The job is made paused. Its `mappingId` parameter and a `ServiceJobUser` of the mapping's owner (notified of each
    run) are added, and only then is the job unpaused, so the scheduler never sees half a job. A failure removes what
    was made.
- **Runs** (`Etl/Runs.xml`, `get#EtlRuns`): the latest runs, newest first. These are the user's own, or everyone's with
  `DATABASE_ADMIN`; with `mappingId`, one mapping's.
- **Run** (`Etl/Run.xml`, `get#EtlRun`): the status and counts as the run goes, the first errors, and the error file
  of the failed rows as a download. Rerun (`rerun#EtlRun`, from `nextStartRow`; see below) is offered only when
  `canRerun` says it would be taken.
- **Value Maps** (`Etl/ValueMaps.xml`): the value maps, each changed or deleted by its owner or a `DATABASE_ADMIN`
  holder.

- **A mapping** (`moqui.etl.EtlMapping` and its `EtlMappingField` rows, or an inline map with the same names):
  - **the source:** an entity find, SQL on a group's database, a CSV or spreadsheet, or a flat record XML file;
  - **the target:** an entity (create, store or update, with `matchFields` for a natural-key match), or a service
    called once per row;
  - **each field:** a source column (a header, or a column letter or number), a constant or default, a value map, a
    lookup, a format pattern, an expression, and `trim`, `required` and `skipIfEmpty`.
  - Repeated headers are named as the grid names them (`id`, `id_2`). Number patterns read grouping as `DecimalFormat`
    does: `#,##0` is a whole number, `#.##0,00` has a decimal comma.
- **Value maps and lookups:**
  - A value map (`EtlValueMap`, its entries matched ignoring case) turns "Active" into `ACTIVE`. A field may carry an
    inline `valueMap` instead; saving the mapping stores it as a value map of its own.
  - A lookup finds a record by one field and takes another (a product name to its `productId`), one find per distinct
    value per run, as the user.
- **Expressions** are JavaScript with `row`, `value` and `ec`. A user needs the sealed `GROOVY_SHELL_WEB` permission to
  save, check or run a mapping that has one, and the run checks again before it evaluates one.
- **Running** (`run#EtlMapping`): on the worker pool, or here with `wait`, which suspends the caller's transaction.
  - **The run is the user's own,** with authorization on, also on a worker or in a ServiceJob, whose calls are made
    with it off. The Tools app's authorization for all actions is checked again as the user and pushed as the run's
    frame (`etl::access::run_as_user`). So every write is an entity-auto or target service call that runs the entity's
    ECAs and the security rules.
  - **The `EtlRun` row** has the counts, written every 1,000 rows: `extractCount` rows read, `loadCount` rows committed,
    `errorCount` rows with an error. The first 1,000 errors are `EtlRunError` rows.
  - **The error file** is `dbresource://moqui/etl-run/<userId>/<runId>/errors.csv`. It is read through `get#EtlRun`
    with `includeErrorFile`, by the run's user or a `DATABASE_ADMIN` holder. It has a line for each error up to 32 MB;
    its last line then says how many are left out.
- **Batches and `nextStartRow`:**
  - With no batch size the run is one transaction: any error rolls it back. Every extract and transform error is
    reported, and the first database error ends the loading.
  - With a batch size, a failed batch is rolled back and listed in `failedRanges`. `stopOnError` (the default) then
    ends the run as Failed, and the batch it was in is rolled back too.
  - `lastCommittedRow` is the last row of the last batch committed before any batch failed. `startRow` is the first row
    read, so a rerun from `nextStartRow` (`lastCommittedRow + 1`) loads no committed row again and every failed one.
    A run that committed nothing has its own `startRow` as `nextStartRow`. The `EtlRun` row keeps both.
  - **`rerun#EtlRun(runId)`** runs the run's saved mapping again from its `nextStartRow`. A file source reads the run's
    `sourceLocation`: the location as that run expanded it, so `${yesterday}` is still that run's day.
    - It is for the run's user or a `DATABASE_ADMIN` holder, and the new run is the caller's, with all of
      `run#EtlMapping`'s checks.
    - It refuses a run still pending or running, a check, a run done with no errors (nothing left), an inline or
      deleted mapping, and a run of uploaded content (`contentBytes` is not kept).
    - `get#EtlRun`'s `canRerun` says whether it would take the run.
- **Check** (`check=true`, or `check#EtlSample` for the first 200 rows) extracts and transforms only and never stops
  at an error. It reports:
  - each row's errors;
  - the foreign keys with no related record;
  - for an entity target, the diff against the database (the first 1,000 rows).
  - A parent that an earlier row of the file would create is reported missing, since a check writes nothing.
- **Allowed locations.** A file is read only from:
  - the user's own `dbresource://moqui/database/upload/<userId>/`;
  - the import root `dbresource://moqui/etl/`;
  - `runtime://import/`;
  - with `DATABASE_ADMIN`, any `dbresource://` location.
  - Anything else (`component://`, `file:`, `runtime://conf`, another user's uploads) is "Not available".
  - `${date}`, `${yesterday}`, `${now}` and `${nowMillis}` in a location are replaced as text, and nothing else is
    expanded. `load#SpreadsheetEntity` reads a location from the same places.
- **What a mapping may not reach:**
  - an identity-admin, secret-config or audit entity (the `moqui.etl` entities among them), or a view over one, as the
    source, target or lookup, or as the noun of an entity-auto service target;
  - a `delete#` service as a target;
  - a `UserAccount` password field, by name or as a renamed view alias, as a target or lookup field. An entity
    source's rows leave those fields out.
  - A SQL source needs `SQL_RUNNER_WEB` and writes a `DbaSql` audit row.
- **Owners:**
  - A mapping or value map is changed, copied over or deleted only by its owner or a `DATABASE_ADMIN` holder.
  - `get#EtlRuns` and `get#EtlRun` show the user's own runs, or every run with `DATABASE_ADMIN`.
- <a id="scheduling"></a>**Scheduling:** a `ServiceJob` that calls `run#EtlMapping` with a `mappingId`. The
  Mapping screen's Schedule makes one.
  - A cron run has no user signed in (see [Attack-Surface, Jobs](../security/Attack-Surface-Tools.md#jobs)), so the run signs
    in as the mapping's `ownerUserId` and then runs as that user. All of the owner's own checks apply: the Tools app,
    `GROOVY_SHELL_WEB`, `SQL_RUNNER_WEB`, the locations and the `ext:` gate.
  - The owner must be a `ServiceJobUser` of the job, and the row is the owner's consent only when the owner made it,
    or a holder of `ADMIN_LOGIN_AS` whom the owner holds no access beyond (asked again at each run). The row's
    `addedByUserId` records who made it (the `ServiceJobUserAddedBy` EECA; an update keeps it). A row loaded as data
    has none, so its job refuses to run as the owner until the owner or such a holder adds the row again.
  - Each value map the mapping uses must be the owner's too; whoever saves a mapping or a value map owns it.
  - The run reads the mapping's own source: the job's `location` and `contentBytes` parameters are ignored.
  - The owner signs in as any login does. A missing owner, an account that is disabled or terminated, and a password
    that must change or has expired refuse the run, with a logged error. So an expired password fails the owner's
    scheduled runs until it is changed. An inline mapping is refused.
  - The sign-in lasts for the one run: the previous identity (none) comes back after it, so the next `run#EtlMapping`
    in the same job signs in as its own mapping's owner.
  - A run-now of the job runs as its caller.
  - A job's run is done on the job's own worker, as with `wait`. Its `EtlRun.jobRunId` names the `ServiceJobRun`
    (`moqui_core::service::current_job_run_id`), and its `DbaEtlRun` audit row's detail names the `jobName`.
- **`load#SpreadsheetEntity`** keeps its parameters and runs as an inline mapping in the caller's transaction, stopping
  at the first error.

## Offline snapshot import

`moqui import-snapshot` reads each frozen source table in complete unique-key order. It uses reviewed mapping sets compiled
into the binary. The command has no web endpoint or job. Ordinary Tools ETL mappings cannot select this writer.
Use a build with embedded PostgreSQL and a **separate, disposable dev or test runtime**. Seed an empty target
and stop its server and database. Keep all other writers off until the rehearsal ends. The importer starts
the embedded cluster itself, refuses an active cluster or another importer, and holds scheduled work.

The operator signs in normally and needs active `ADMIN` membership. The command runs outside a service stack.
Give the operator direct entity permissions to create mapped records and read them for replay. The writer
checks authorization and uses target encryption and database constraints. To preserve
source history it turns off entity ECA rules, audit generation and data feeds during writes; the security rules still
run, so the operator also needs `DATABASE_ADMIN` (the `ADMIN_ADV` group's) to write a template (an email template's
subject, a data document's title, a remote's URL), and a grant of a sealed permission or a membership of a privileged
group is refused unless the operator may make it: those rows fail for review. A row with an explicitly unknown source
stamp keeps it unknown. The command logs what the target said of each row it refused (to the database's first
`DETAIL`, which quotes the row's values).

The [clean import rehearsal](../../plans/archive/data-model-review/import/README.md) uses the `java-proof` set
with a disposable Java PostgreSQL source, two independent targets and a shared ID map. The smaller
`fixture` set below exercises the command with two related tables.

### Import Java grant periods

Use `--set java-grants` with a separate private journal and the same offline setup as the fixture. Load the
target groups first. The reader needs the standard `public.user_group_member`, `public.user_group_permission`
and `public.entity_audit_log` tables. Review extensions first. An extra grant column could change access and
stops preflight. The importer excludes unrelated audit rows and never creates a user or group.

Within one group and user or one group and permission, overlapping periods combine into the exact time
they cover. Endpoints are exclusive. Touching periods, gaps and immediately cancelled periods stay separate.
An exact match to an installed grant keeps its ID and stamp. A conflicting override fails its row and blocks
dependent keys while other grants proceed. Correct the disposable target and resume with the same snapshot.

The journal's `grant_source` table keeps all original end dates and stamps alongside the complete source
keys and their surviving keys. Compare the source count with written outcomes and the number of distinct
target keys with the surviving periods. The earliest start supplies the combined row's stamp. Each original
audit key still refers to its own start. When several starts match Java's millisecond audit time, the audit
row fails for review. A missing historical subject gets a stable historical ID and no live grant.

### The Java import sets

Each set below reads frozen Java tables and writes the converted rows with their period, record or book IDs. Run
each with its own private journal, in the order of the table, after the target holds what the set's rows refer to.
A row that fails, or is blocked by a failed row it depends on, keeps a reason in the journal (`outcome`); resolve
those before enabling writers. The [import fixtures](../../plans/archive/data-model-review/import/README.md) run most of
them against synthetic Java rows, with an interruption and a second clean target, as the acceptance tests of the
data model review's §9 (`import_evidence::`); [the import rehearsal](#the-import-rehearsal) runs all of them, in order,
against a frozen Java database.

The sets are one list in the code (`crates/moqui-tools/src/etl/snapshot/registry.rs`): each one's name, what it reads,
the options it takes, its mapping revision and the function that prepares it. `moqui help import-snapshot` prints it.
A journal belongs to the revision, so a journal made by another revision of a set is refused.

**Rows the target already holds.** The writer runs with the entity rules off, so a set of dated rows compares its whole
schedule before the first write, in the source and with the rows installed in the target, by what holds one period at a
time (a party and role in a facility, a store's category in a role such as its browse root, a party's classifications of
one type). A source row over an installed one fails as `overlaps-installed-period` and the others go on. An installed
booking of exclusive equipment, an installed link that would close a cycle and an installed recurrence exception count
as the source's own do, with the same reasons. The ids a set makes are left out, so a resume does not meet its own rows.
A party contact that is the same as the installed one in every field (Java and MR both install the payroll tax
authorities') is taken as that row, as a grant is. Correct the target or the source and resume. The check reads every
installed row, also one the operator may not view.

| Set | Java tables | Load first | Reasons to review |
|---|---|---|---|
| `java-sequences` | `sequence_value_item` | | `invalid-sequence` |
| `java-copy` | the 255 tables that kept their shape (the same entity, key and fields: parties, products, accounts, facilities, users, types, statuses, units and the rest; the reviewed list is `copy_tables.rs`, and [the copy](../../plans/archive/data-model-review/import/README.md#the-tables-that-kept-their-shape) says what is left out), each row under its Java key, with Java's encrypted fields opened with the source settings' `crypt` and sealed again by the target, and a time Java kept where MR keeps a calendar day (a deal's expected close) as the day it was in the source database's zone; a reference to its own table or to one copied after it filled by a second pass (`<table>_links`) | the seed | `installed-row-differs` (the target installs the key with another value, or MR's seed row differs in a value Java's site may have set: a group's `ipAllowed` or `requireAuthcFactor`, a job's `paused`, a template's addresses), `artifact-group-for-review` (an entity sync names an artifact group the target does not have), `pk-value-too-long` (a localized entity field names a record key over 63 characters, MR's `pkValue`, so its key fits a MySQL index), `field-not-in-target` (a column MR has no field for holds a value), `secret-not-sealed`, `source-key-missing`, `source-decryption`, `target-key-changed`, `target-entity-missing`; excluded `installed-seed-kept` and `seed-parent-kept` (MR's seed defines the row: types, statuses, flows, units, geography, documents, templates, themes, the seed's saved forms and finds, translations, jobs, payroll tables, groups and permissions; a detail row goes with its parent only where the journal says the parent is the seed's), `no-links`; the remarks count the passwords left out (a hash MR's login does not verify, and every reset password; a password of no type has Java's default conf's, SHA-256), the card security codes left out (PCI DSS) and the accounts that share a username's canonical form |
| `java-logins` | `user_login_history`, each row under an id made from its Java key (`passwordUsed` is never read) | `java-copy` (accounts, visits) | |
| `java-agents` | `llm_skill` a person wrote (no source file) as `AgentSkill`, `llm_lesson` as `AgentLesson` (12 [#52](../../plans/archive/Data-Model-Review.md#12-the-smaller-questions)); a file-backed skill the target has with the same body is taken as that row; a Java without the agent tools has neither table, and the set says that there is nothing to import | the seed | `skill-status-unmapped`, `skill-risk-unmapped`, `skill-name-in-target`, `installed-skill-differs`, `lesson-skill-unknown`, `lesson-status-unmapped`; excluded `skill-file-in-target`, `skill-source-file` |
| `java-grants` | `user_group_member`, `user_group_permission`, their `entity_audit_log` rows | groups, permissions | `conflicting-seed-override`, `missing-seed-override`, `seed-override-differs` |
| `java-events` | `user_password_history`, `entity_sync_history`, `system_message_error` | accounts, syncs, messages | excluded `password-hash-unverifiable` (a password hash MR's login does not verify; one of no type has Java's default conf's, SHA-256, written on the row) |
| `java-aliases` | `screen_path_alias` | | overlapping redirects (the latest start wins) |
| `java-party-facts` | `party_badge_scan`, `party_dimension` | parties, badges | |
| `java-party-points` | `party_geo_point` | parties, geo points | |
| `java-identifications` | `party_identification`, `asset_identification`, `product_identification`, `product_other_identification` (into `ProductIdentification`, `isOther` Y), each row under an id of its own ([K2](../../plans/archive/Data-Model-Review.md#k2-a-match-dimension-in-the-key)); a party's value opened with the Java key (the source settings' `crypt`) and sealed again under its new id | parties, assets, products, stores, segments | `source-key-missing`, `source-decryption`, `invalid-identification-key`, `identification-owner-missing` |
| `java-product-dimensions` | `product_dimension` (into `ProductUomDimension`, the type its `UomDimensionType`, no market segment; §12 [#43](../../plans/archive/Data-Model-Review.md#12-the-smaller-questions)), reconciled with `product_uom_dimension` | products, units, the dimension types' seed | `dimension-conflict` (Java or the target has another value or unit for the product and type), `dimension-type-unmapped`; excluded `same-as-uom-dimension`, `empty-dimension` |
| `java-classifications` | `party_classification_appl` | parties, `party_classification` | `missing-classification`, `invalid-period`, `overlapping-classifications` |
| `java-party-contacts` | `party_contact_mech` | parties, contact mechanisms | `review-contact-consent` (a solicitation grant not verified), `missing-installed-contact`, `seed-override-differs` (the installed row a first target matched is not the one here) |
| `java-contact-consent` | `party_contact_mech` (with `contact_mech`'s kinds) | `java-party-contacts` | `review-contact-consent` (a `Y`, never a grant), `missing-contact-mechanism` |
| `java-facility-links` | `facility_contact_mech`, `facility_group_member`, `facility_party` | facilities, groups, parties | overlapping schedules |
| `java-catalog-links` | `product_category_member`, `product_category_rollup`, `product_feature_group_appl`, `product_category_feat_grp_appl` | categories, products, features | overlapping periods, ancestry cycles |
| `java-store-links` | `product_store_party`, `product_store_facility`, `product_store_group_member`, `product_store_group_party`, `product_party`, `product_feature_appl`, `product_subscription_resource` | stores, store groups, products, parties | overlapping periods |
| `java-merchandising` | `product_assoc`, `product_store_category`, `product_store_product` | stores, categories, products | overlapping periods |
| `java-boms` (`--owner-as-of`) | `product_assoc`'s manufacturing BOM rows in effect at the cutoff (with `product`), each product's as one draft `ProductBom` of its owner organization and method `MAIN` with a draft line per component ([M10](../../plans/archive/Data-Model-Review.md#m10-legacy-entities-beside-new-ones-and-legacy-entities-nothing-writes), #44); the rows stay as `ProductAssoc` history | products, internal organizations, units, `java-merchandising` | `bom-owner-unknown`, `bom-exists`, `quantity-unit-missing`, `product-missing`, and a line's `component-missing`, `component-not-available`, `self-component`, `duplicate-component`, `invalid-quantity`, `invalid-scrap-factor`, `invalid-bom-row` (dates that are not instants), `assoc-not-imported` (its `ProductAssoc` failed in `java-merchandising`) (the product's action, `import#LegacyBom`, takes these) |
| `java-store-policies` | `product_store_setting`, `product_store_email` | stores, email templates | |
| `java-prices` | `product_price`, `product_price_modify`, `product_price_modify_parameter` | products, stores, parties and roles, agreements, registered services | `review-public-price` and the other [prices the rules refuse](../../plans/archive/data-model-review/import/README.md#prices), `overlapping-prices` |
| `java-asset-links` | `asset_party_assignment`, `asset_pool_party`, `asset_pool_store`, `asset_meter` | assets, parties | |
| `java-people` | People's dated tables, among them `employment_leave`, `employment_pay_history`, `employment_pay_detail`, `empl_position_class_skill`, `payroll_garnish_min_wage` | employments, geographies, payroll period types | `conflicting-wage-table`, `missing-wage-table` |
| `java-marketing` | `marketing_campaign` (its `organizationPartyId` from its `MarketingOrganization` rows, which stay as history; 12 #48), `contact_list_party`, `marketing_campaign_party`, `market_segment_party`, `contact_list_email`, `tracking_code_visit` | lists, parties, segments, templates, tracking codes | `campaign-owner-ambiguous` (two organizations' periods overlap; else the latest period's), `invalid-template-period`, `overlapping-template-bindings`, `conflicting-template-categories` |
| `java-acctg-preferences` | `party_acctg_preference` (Java's fields are all still the preference's; R42's policies hold only switches Java had not) | organizations, journals, settlement terms, payment methods | `installed-preference-differs` (the target installs the organization's with another field) |
| `java-ledger-config` | `invoice_type_trans_type`, `item_type_gl_account`, `payment_instrument_gl_account`, `payment_type_gl_account`, `tax_authority_gl_account`, `variance_reason_gl_account` | organizations, accounts, tax authorities, enumerations | `invalid-mapping-key`, `installed-mapping-differs` (the target holds a row of the organization and dimensions with other accounts) |
| `java-rates` | `uom_conversion` | units | `invalid-rate` (a factor that is lost at 12 places, has more than 16 whole digits or is not a number), `installed-rate-differs` (the target installs the conversion's id converting otherwise) |
| `java-gateways` | `payment_gateway_config` (MR's services for Authorize.Net and PayTrace), `payment_gateway_authorize_net` and `payment_gateway_pay_trace` where the source has them: the login to a `SystemMessageRemote` the configuration names (`sendUrl`, `username`, `password`), opened with the source settings' `crypt` and sealed by the target; the duplicate window and the integrator id on the options ([Accounting 7](../../plans/archive/data-model-review/Accounting.md#7-the-migration-map)) | the seeded gateway types | `source-key-missing`, `source-decryption`, `gateway_endpoint_unknown` (a host of neither the sandbox nor production), `gateway_login_missing`, `installed-config-differs` (the target installs the id as another type, or Java has a login for it; one of the same type with none is the target's own, `config-installed` for its remote and options) |
| `java-invoices` | `invoice`, `invoice_item`, `invoice_party` and each side's book | parties, master data | `no_book`, `invoice_history_conflict` |
| `java-shipments` | `shipment` (its three work efforts left to `java-shipment-work`), `shipment_item`, `shipment_contact_mech`, `shipment_party`, `shipment_route_segment`, `shipment_package`, `shipment_package_content`, `shipment_package_route_seg` (with the organization of the shipment's lines, else of its operators, as `refreshEvidence` sets it), and each label a segment holds as a `ShipmentPackageLabel` issuance of its direction (refunded where the gateway's refund status is a success; a refund pending or refused stays issued and is counted) | parties, stores, products, facilities, carriers, gateway configurations, box types | a row of a missing shipment, package or segment (`blocked`), `route_segment_unknown`; excluded `tracking_by_hand` (a tracking code with no label), `no_label` |
| `java-orders` | the order header (a base's cadence, last order and auto-invoice to `OrderRecurrence`, on the order that keeps the Java id; K5; a base split by seller fails its other orders' recurrence, `recurrence_seller_split`), parts, items and children, `order_item_billing`, `shipment_item_source`, `order_content` | parties, stores, products, facilities, invoices | a line's price held for review by `java-prices` is written empty, its Java id in the journal's `held_reference`; `order_scope_conflict`, `order_amount_conflict`, `order_amount_overflow`, `item_reference_ambiguous`, `not_order_linked` |
| `java-owners` (`--owner-as-of`) | requests, requirements, work efforts, returns, budgets, tax statements, counts, asset issuances, receipts and details, subscriptions, product reviews | everything they name, `java-orders` | `owner_unknown`, `owner_conflict`, `inventory_facility_conflict` |
| `java-work-links` | `work_effort_assoc` (recurrence exceptions to `WorkEffortRecurrenceInstance`) | work efforts | conflicting dependencies |
| `java-work-assignments` | `work_effort_party`, `work_effort_asset_assign`, `work_effort_contact_mech`, `work_effort_product` | work efforts, parties, assets | overlapping periods |
| `java-business-roles` | `request_party`, `requirement_party`, `sales_opportunity_party`, `gl_account_category_member`, `tax_authority_party` | requests, requirements, deals, accounts, tax authorities | overlapping roles |
| `java-shipment-work` | `shipment`'s `ship_work_effort_id`, `receive_work_effort_id`, `assembly_work_effort_id`, filled into the rows `java-shipments` wrote | `java-shipments`, `java-owners` | excluded `no_work_effort` |
| `java-approvals` | `order_decision` (with `order_decision_reason`), `budget_review`, as approvals ([M5](../../plans/archive/Data-Model-Review.md#m5-one-approval-model-mantleapproval-q4-r4-r14)) | parties, `java-orders`, `java-owners` | `decision-status-unmapped`, `review-result-unmapped`, `owner_unknown`, `owner_conflict` |
| `java-payments` | `payment`, `payment_application`, `payment_gateway_response` (scoped by its payment's parties), `payment_method_trans`, the settlement `acctg_trans` and entries; a payment for several sellers' orders through a gateway moves once for each successful capture, a `PaymentLeg` of each book with the capture's response and amount | accounts, methods, gateway configurations, invoices, `java-orders` | `seller_billing_unknown`, `seller_billing_conflict`, `response_payment_unknown`, `shared_capture_missing` (Java took it and has no capture), `capture_exceeds_payment`, `capture_amount_conflict` (a taken payment's captures are not all of it), `capture_currency_conflict`, `capture_amount_invalid`, `capture_posting_ambiguous` (its one posting, file or reconciliation and several captures), each failing all of the payment's captures and its own leg; excluded `moves_per_capture`, `captures_of_untaken_payment` (a voided, cancelled or declined payment), `shared_payment_not_captured`, `not_a_capture`, `outside_settlement` |
| `java-ledger` | the `acctg_trans` of no invoice, payment or application (inventory, shipment, asset, work, manual), their entries and reversals (`acctg_trans_links`), and the `payment_method_trans` matched to them; the report gives each organization's months (in the source's database zone): transactions, debits, credits | organizations, accounts, products, `java-owners`, `java-shipments`, `java-payments` | `ledger_unbalanced` (a posted transaction's debits are not its credits; an unposted one is imported as the draft it is, and counted), `ledger_organization_unknown`, `ledger_reference_unknown` (an issuance, receipt, count, shipment or work effort the source does not hold, or an asset, party, journal or product the target does not; a financial account transaction `java-copy-late` writes, and fills the reference to), `ledger_account_unknown`, `ledger_transaction_unknown`, `reversal_conflict`, `reversal_outside_set`; excluded `in_settlement` |
| `java-files` | `db_resource`, `db_resource_file`, `db_resource_file_history` | the users of the versions | a path that is not usable or is taken, `installed-file-differs`, `review-difference-version` |
| `java-content` (`--owner-as-of`, `--content-index`) | `invoice_content`, `payment_content`, `payment_method_content`, `agreement_content`, `request_content`, `facility_content`, `communication_event_content`, `asset_maintenance_content`, `party_content` | the records and users, `java-files` | each file's evidence status (`missing`, `unverified`, `mismatch`), `stored_file_not_imported`, `owner_conflict`, `slot_file_differs`, `slot_file_mismatch`, `slot_key_invalid` |
| `java-notes` | `party_note`, `order_note`, `request_note`, `work_effort_note`, `facility_note`, `marketing_campaign_note`, and the audience of existing events | accounts, parties, requests, work, orders, facilities, campaigns | each event's `audienceReviewCode` |
| `java-copy-late` (`--key-maps`) | the 33 copied tables that are detail of the records of the sets above (work effort, order, invoice, request and shipment links, messages and categories), and the references of `java-copy`'s rows to those records (`<table>_later`, filling only an empty field) in the rows `java-copy`'s journal, in the directory `--key-maps` names, says it wrote; `financial_account_trans`, whose entity is create-only, written whole here, and the references `java-invoices`, `java-owners`, `java-payments` and `java-ledger` leave empty to it (an invoice item's, a return item's, a payment's and a posting's `finAccountTransId`), a return item's refund payment and an order line billing's issuance and receipt filled (`<table>_filled`) | every set above | as `java-copy`'s; a row `java-copy` refused or holds waits for it (`blocked`), one it left out is excluded (`row-not-copied`) |
| `java-audit` (`--key-maps`) | the other `entity_audit_log` rows | every set above, whole in this target | a row of a set that is not whole or of a record that is held (`blocked`), `source-decryption`, `review-grant-entity-name` |

An order split by seller must add up to Java's grand total, so `java-orders` rounds as Java did: each line to 2
digits and each part to its currency. Its lead is the seller the live payments were made to, or the refunded ones
when none is live. `java-owners`, `java-payments` and `java-notes` read the same split.

`--owner-as-of` is the frozen source's instant (UTC epoch milliseconds) and is part of the journal; keep it on
resume. `java-boms` converts the BOM lines in effect at it. `--content-index` names the private index of the copied files; see the rehearsal's record files section.

**The audit log** comes last. `--key-maps` names the directory of the other sets' journals, which say where each record
went, and each row gets its record's new key, with the old one in `originalKeyJson`. The rows of a record that kept its
key and is in the target are not changed. A part or line of an order divided by seller takes its history to the order it
is in, and the header's stays with the order that kept the id. An old key that names no record of the target (Java
deleted it, say) or more than one (a charge two sellers share) is not given to any, in any table, since a new record can
get a deleted one's id: its rows have an id made from the old key, `JH...` for none and `JM...` for several, which no
record has. `java-sequences` also raises each sequence of the target past Java's. Run it first, with update access to
`SequenceValueItem`; `java-audit` stops when one is behind:

```sql
SELECT pk_primary_value, changed_entity_name, original_key_json, count(*) FROM entity_audit_log
WHERE pk_primary_value LIKE 'JH%' OR pk_primary_value LIKE 'JM%' GROUP BY 1, 2, 3;
```

A verification code is never copied: its rows have `_VALUE_NOT_IMPORTED_` where there was a value. An encrypted field's
copies are opened with the source's key, which the source settings must give, and sealed for their new row. Java kept the
first 4000 characters of a value, so a longer encrypted one is `_ENCRYPTED_VALUE_NOT_KEPT_:4000`. A value of a field
that is a calendar day here is its day in the source server's zone. The other values are Java's text, where a date and
time is in epoch milliseconds. The grants' rows are imported by `java-grants`. A shipment label imported as a
`ShipmentPackageLabel` has no history of its own: Java's history of the label fields stays with the package's route
segment, which kept its key.

### Run the fixture

1. On a separate PostgreSQL source, create the two fixture tables and rows below. Give a read-only account
   access to them, freeze the source and keep it available for reads. The fixture maps `kind` to
   `moqui.basic.EnumerationType` and `item` to `moqui.basic.Enumeration` by the recorded parent key.
   Both IDs must start with `Fixture` and fit 40 bytes. Use distinct item IDs across all kinds.

   ```sql
   CREATE TABLE public.snapshot_fixture_kind (kind text PRIMARY KEY, description text);
   CREATE TABLE public.snapshot_fixture_item (kind text, item text, description text, PRIMARY KEY (kind, item));
   INSERT INTO public.snapshot_fixture_kind VALUES ('FixtureDemo', 'Example');
   INSERT INTO public.snapshot_fixture_item VALUES ('FixtureDemo', 'Fixture1', 'One'), ('FixtureDemo', 'Fixture2', 'Two');
   ```

2. Set `MOQUI_RUNTIME` to the dedicated runtime and `MOQUI_SHARED_RUNTIME=off`. Run `moqui load` and provision
   a temporary administrator. This example uses username `operator` and user ID `IMPORT_OPERATOR`. Save the
   following as `fixture-access.xml` and load it with `moqui load location=/absolute/path/to/fixture-access.xml`.
   These grants are only for this disposable runtime.

   ```xml
   <entity-facade-xml type="install">
       <moqui.security.UserGroup userGroupId="ImportMapping" description="Offline mapping operator"/>
       <moqui.security.UserGroupMember userGroupMemberId="ImportOperator01" userGroupId="ImportMapping" userId="IMPORT_OPERATOR" fromDate="1265184000000"/>
       <moqui.security.ArtifactGroup artifactGroupId="SnapshotFixture" description="Offline fixture"/>
       <moqui.security.ArtifactGroupMember artifactGroupId="SnapshotFixture" artifactTypeEnumId="AT_ENTITY"
               nameIsPattern="N" inheritAuthz="N" artifactName="moqui.basic.Enumeration"/>
       <moqui.security.ArtifactGroupMember artifactGroupId="SnapshotFixture" artifactTypeEnumId="AT_ENTITY"
               nameIsPattern="N" inheritAuthz="N" artifactName="moqui.basic.EnumerationType"/>
       <moqui.security.ArtifactAuthz artifactAuthzId="SnapshotCreate" userGroupId="ImportMapping"
               artifactGroupId="SnapshotFixture" authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_CREATE"/>
       <moqui.security.ArtifactAuthz artifactAuthzId="SnapshotView" userGroupId="ImportMapping"
               artifactGroupId="SnapshotFixture" authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_VIEW"/>
   </entity-facade-xml>
   ```

3. Save the source settings privately outside both databases, with mode `0600` on Unix. Replace the example
   values with the frozen source's identity and credentials. The identity should bind to an independently
   verified dump digest. The CLI checks it against the settings and journal. It reads the live frozen database
   and does not calculate a dump digest itself. `time_zone` and `server_time_zone` are Java's
   ([the source's time zone](../../plans/archive/data-model-review/import/README.md#the-sources-time-zone)), as IANA names: the
   columns that keep no zone are read as instants in the first, the audit log's printed keys in the second, and the
   rows of an autumn's repeated hour are counted in the output.
   The optional TLS fields are `ssl_mode` and `ssl_root_cert`. The optional `password_hash_type` is the hash type of
   Java's passwords (its conf's `password@encrypt-hash-type`) when it is not Java's default `SHA-256`, written on each
   imported password; MR verifies `SHA-256`, `SHA-1` (`SHA`) and `argon2`, and another is refused by name.
   The optional `crypt` (`pass`, `salt`, `iterations`, `algorithm`) is the key of Java's encrypted fields; the import then
   needs `moqui_conf__entity_facade__crypt_read_java=true`, since a server refuses Java's formats by default.

   ```json
   {"snapshot":"fixture-001","db_type":"postgres","host":"127.0.0.1","port":5432,
    "database":"fixture","user":"snapshot_reader","password":"replace-with-source-password",
    "time_zone":"UTC","server_time_zone":"UTC"}
   ```

4. Supply the **target operator** password through a private pipe. Keep the journal in a private directory.
   Disable login history for the rehearsal so the operator's login does not add to imported history.
   For example, in Bash, run this from that directory after setting the runtime variables.

   ```bash
   export moqui_conf__user_facade__login__history_store=false
   read -rs -p 'Disposable operator password: ' operator_password
   printf '%s\n' "$operator_password" | moqui import-snapshot --set fixture \
       --source source.json --snapshot fixture-001 --operator operator --journal map.db --create
   unset operator_password
   ```

The expected result is one written kind and two written items. `--page-size` accepts 1 through 4096 and
defaults to 512. To exercise recovery, add `--interrupt-after-page 1` to the first run. This stops after
the first page of writes and before its checkpoint. Rerun without the interruption flag and **without
`--create`**. Already committed data must match for replay to succeed.

### Resume and reconcile

Keep the SQLite journal across retries. Its `etl_key_map` belongs to the snapshot and mapping revision.
Each target has separate `checkpoint` and `outcome` records. A new seeded target can reuse the same journal
to recover the assigned IDs. Each mapping's source count must match its outcomes. Only `written` and
`excluded` are final. Review exclusions, correct target dependencies and resume any `failed`, `blocked`
or interrupted rows. Do not edit the frozen source or skip over errors by creating a new journal.

### The import rehearsal

`./moq import-rehearsal` rehearses the whole import of a Java database before a cutover ([§9 step
9](../../plans/archive/Data-Model-Review.md#9-next-steps)), with `scripts/data-model/Rehearsal.py`. It reads the
source once and never writes it:

1. **Freeze.** `pg_dump -Fc` of the database the settings name (or, with `--dump`, a dump made before; with
   `--empty-schema ../moqui`, the empty Java schema of that checkout, `JavaSchema.py`). The instant taken just before the
   dump starts is the `--owner-as-of` of the sets that take one, unless the settings give one. The dump's SHA-256, with
   each `--fixture`'s text, is the snapshot's identity. TLS is libpq's: `ssl_mode` and `ssl_root_cert` (or `PGSSLMODE`,
   `PGSSLROOTCERT`), `verify-full` by default when the host is not this machine; the password goes to `pg_dump` in a
   private passfile, removed after.
2. **A private copy.** The dump is restored into a PostgreSQL cluster of the work directory on a loopback port, read
   only, with a reader account of its own. The columns' attribute options are left out (an extension of the source
   server may give its own, such as `pg_attver`, which another server refuses with the table). `--fixture FILE` runs SQL
   into the copy after the restore: the rows of a test.
3. **Two targets.** The first is a runtime of the work directory with the components (`--components`; default `base`,
   `dev` and every component of `addon`), loaded with the seed, seed-initial and install data, a synthetic operator in
   `ADMIN` with every entity's access, and each `--load` file: what a site gives the target beyond its seed and the sets
   (`java-copy` brings the parties, products, accounts and the other tables that kept their shape). The second is a copy of the first's database and seal, its `moqui` database
   made again from itself so it has an oid, and so a target id, of its own: the two start alike, stamps and all.
4. **The sets.** Every set of the registry (`registry.rs`) in its order, but `fixture` and `java-proof` (`--sets` for a
   few), each with its own journal in the key maps (`--maps`, kept between rehearsals of one snapshot), `--key-maps` for
   `java-audit` and the content index for `java-content`. On the first target each set stops after its first page
   (`--interrupt-after-page 1`) and resumes; on the second it runs straight with the same key maps. A set with rows held
   for review ends incomplete and the next one runs; an interrupted or resumed run that fails fails the rehearsal.
5. **Compare and reconcile.** Each table's rows on the two targets, every column but a blob's random storage key and
   the time the store took it, and a payment's version stamp (`java-copy-late` fills its reference to a financial account
   transaction, and an update of an optimistic-locked row always advances it), and not the operator's account: an order-independent digest of each row in constant
   memory. A sealed field (`encrypt="true"`) counts by whether it holds a value, since its ciphertext is random on each
   target, and a runtime entity's table (`runtime="true"`, cluster and session state) is left out. Each set's outcomes on both;
   one more seed load on each (compared without the stamps it gives); the projections below on the source, on the
   targets after their seed and after the import.

The work directory (`target/import-rehearsal/<time>/` or `--dir`, mode 0700) keeps the dump, both targets, every
command's log and the journals; the source copy and its settings (`source/`, `source.json`) are removed at the end,
unless `--keep`. `report.md` gives the elapsed time of the whole and of each phase, the peak database space (the source
copy, the key maps and both targets), the restart time (the resumed runs after each interruption), each set's run on
both targets with its outcomes by state, the sets that were not interrupted though a table of theirs has more than a
page, the rows held for review by reason, the comparison of the two targets, the reconciliation of the audit history,
the active grants by group (where the target has fewer than the source), the user accounts, each organization's posted
ledger (transactions, debits, credits), the invoices and payments by currency with their open amounts and each
organization's book of them, the source's extensions (its tables and columns that the stock Java schema of
`JavaSchema.py` does not have, and stock columns it lacks), and every source table's disposition by the
[inventory](../../scripts/data-model/inventory.tsv)'s rule (`dispositions.py`): its rows, `copy`, `mapped`,
`convert`, `exclude` or `review` (a retired table with rows, or a table the inventory does not know), and for each set
that reads it the outcomes of its route mapping and the rows it leaves unaccounted for. A table two sets read (the
ledger's of `java-payments` and `java-ledger`, `product_assoc` of `java-merchandising` and `java-boms`) is covered by
the one that takes it whole; the other's exclusions are its own. `result.json` holds the same. The command exits 1 when
a set's run fails or the two targets differ; rows held for review are reported, not failed. It refuses a binary that is
not of this checkout's version or is older than its last Rust change (`MOQUI_ALLOW_STALE_BINARY=1` runs it with a
warning).

The source's settings come from a private file (`--settings`, mode 0600) or the environment, never the command line.
The file is JSON or `NAME=value` lines; what it leaves out comes from the environment:

| Setting (JSON) | Environment | |
|---|---|---|
| `host`, `port`, `database`, `user`, `password` | `PGHOST`, `PGPORT`, `PGDATABASE`, `PGUSER`, `PGPASSWORD` (or `PGPASSFILE`) | the Java database, read by `pg_dump` |
| `ssl_mode`, `ssl_root_cert` | `PGSSLMODE`, `PGSSLROOTCERT` (and libpq's other `PGSSL*`, `PGSERVICE`) | TLS to it; `verify-full` when the host is not this machine |
| `time_zone`, `server_time_zone` | `JAVA_TIME_ZONE`, `JAVA_SERVER_TIME_ZONE` | required: Java's zones ([the source's time zone](../../plans/archive/data-model-review/import/README.md#the-sources-time-zone)) |
| `crypt` (`pass`, `salt`, `iterations`, `algorithm`) | `JAVA_CRYPT_PASS`, `_SALT`, `_ITERATIONS`, `_ALGORITHM` | Java's `entity_ds_crypt_pass` and its `entity-facade` element's `crypt-salt`, `crypt-iter` and `crypt-algo`, for the encrypted fields; the last three default to Java's. The rehearsal then sets `entity-facade@crypt-read-java` for its targets |
| `owner_as_of` | `JAVA_OWNER_AS_OF` | the frozen instant, UTC epoch milliseconds |
| `content_index` | `JAVA_CONTENT_INDEX` | the private index of the copied files (the import README's record files) |

```sh
./moq import-rehearsal --empty-schema ../moqui            # the whole pipeline on the empty Java schema
./moq import-rehearsal --settings ~/private/java-source.env --nobuild
./moq import-rehearsal --dump target/import-rehearsal/<time>/source.dump --settings ~/private/java-source.env \
    --maps target/import-rehearsal/<time>/maps --load ~/private/masters.xml
```

Run it on a machine that holds the data (the work directory is a full copy of the source, twice over in the targets),
and keep the work directory private. On a Java database with data, `java-copy` runs first and brings what the other
sets' rows name, so a row fails as `target-write-refused` where what it names failed there (the copy's own reasons) or
is in a table no set reads (the inventory's exclusions), and the report counts them.

## Database

- **Overview** (`Database/Overview.xml`): the server, version, uptime and size, and what the Tools screens can do on
  it and why not the rest (`get#Capabilities`, probed once and kept five minutes). For example, "needs the pg_monitor
  role" or "pg_stat_statements is not loaded".
- **Activity** (`get#DatabaseActivity`):
  - **the sessions:** state, wait event, query and transaction start, and statement. Idle in transaction over a minute
    and running over ten seconds are marked.
  - **blocking chains** as trees, and this server's own sessions by their `application_name` (the instance id).
  - **index health** (`get#IndexHealth`): unindexed foreign keys, unused, duplicate and invalid indexes, and
    wraparound ages.
  - **Cancel and End** need `DATABASE_ADMIN`. A session of this server needs `force`.
- **Queries:**
  - the entity facade's statement stats of this instance (when `query-stats` is on), with the artifact that ran each
    statement;
  - the database's own stats (`pg_stat_statements`, or `performance_schema` digests).
  - Resetting either needs `DATABASE_ADMIN`.
- **Tables** (`get#TableStats`):
  - **what's shown:** estimated rows, sizes, dead rows, the last vacuum and analyze times, and scans, from one catalog
    query. An exact count is per row.
  - **maintenance, planned as jobs:** `VACUUM (ANALYZE)`, `ANALYZE` and `REINDEX TABLE CONCURRENTLY`, and on MySQL
    `ANALYZE TABLE` and `OPTIMIZE TABLE`.
  - `VACUUM FULL` and `CLUSTER` take an exclusive lock and need it allowed.
- **Jobs**, and a job's page with its statements, progress, blockers and Cancel.
- **Settings** (`Database/Settings.xml`, `get#DatabaseSettings`):
  - **the server's settings, read only:** `pg_settings` with source and pending restart, or `SHOW VARIABLES`.
  - **on the embedded cluster,** `shared_buffers`, `work_mem`, `maintenance_work_mem` and `effective_cache_size` also
    show their conf attribute and whether the running value differs from it. A restart of the server applies a changed
    conf value.
- **Connections** (`Database/Connections.xml`): the external databases (`find#`, `store#`, `delete#`,
  `test#DatabaseConnection`); see [External databases](#external-databases).
  - It is not in the menu. Overview links to it ("External databases") only when the server offers external
    databases to the user.
  - Saving replaces a connection whole, under the password-clearing rule.
- **Speed Test:** Java's entity speed test. It runs on the Run button's POST, for at most 2,000 calls of each kind, never as the page
  opens, and shows its results once.

## External databases

A `moqui.database.DatabaseConnection` row is used as `db=ext:<connectionId>`. That works for Activity, Tables,
statement stats, capabilities, Settings, SQL and the grid's SQL source. It is never used for schema, jobs, session
cancel, table maintenance or entity sources.

- **Refused in production.** Every service that takes `ext:`, and every connection service, refuses unless the
  instance is not a production one and the user has `DATABASE_EXTERNAL`. The one error, "Not available", names
  neither cause. On production a connection row is neither read nor used, even when one was loaded.
- **Owners.** Only the owner or a `DATABASE_ADMIN` holder replaces, deletes or tests a connection; others may use it.
  The password is stored encrypted and never returned (`hasPassword`).
- **The password-clearing rule.** A store with no password keeps the stored one unless `dbType`, `host`, `port`,
  `userName`, `sslMode` or `sslRootCert` changed. Then it is cleared (`passwordCleared`) and must be entered again, so
  a changed host cannot be handed the old password.
- **TLS defaults:**
  - An empty `sslMode` is `verify-full` for a host that is not loopback, and no TLS for localhost.
  - `sslRootCert` is the path of a PEM file of the authorities to trust.
  - MySQL's mode names (`REQUIRED`, `VERIFY_CA`, `VERIFY_IDENTITY`) are taken too.
  - On Postgres `verify-ca` trusts only the `sslRootCert` file and is refused without one; use `verify-full` to trust
    the public authorities.
- **Public addresses only, by default.** A connection's host must resolve to public addresses only. To reach a database
  on this machine or the private network (a test database beside the server), set
  `tools@external-database-private-network` to `true` in the runtime conf or as
  `moqui_conf__tools__external_database_private_network`. A link-local or cloud metadata address is refused either
  way. The driver checks the addresses at each connection it opens and connects to an address it checked. One gap is
  left: MySQL under `verify-full` connects by the host name, so that the client can check the certificate against
  it, and looks the name up again. A name whose answer changes between the check and the connect is not caught there;
  closing it needs a TLS server-name option in the MySQL client fork.
- **Read only by default.** A `readOnly` connection (the default) runs every statement in a read-only transaction and
  takes no changes.
- **Pools.** One per connection, closed after ten idle minutes, through the host's conf connection factory. A pool is
  kept for the row's `revision`, which each store moves: on any cluster member a changed or deleted row is never
  served from an old pool.

## Conf settings

- **`entity-facade@query-stats`** (default `false`; `true` in `MoquiDevConf.xml`): collect the entity facade's
  statement stats per instance for Database › Queries.
  - The stats are keyed by the statement with its literals replaced, and kept per artifact.
  - At most 5,000 statements and 20 artifacts each.
  - Scripts read them with `ec.entity.getQueryStatsList()` and clear them with `ec.entity.clearQueryStats()`.
- **`datasource@pg-stat-statements`** (default `false`; `true` for `transactional` and `content` in the dev conf):
  - **the embedded cluster** preloads `pg_stat_statements` and turns on `track_io_timing` when it starts;
  - **an external Postgres** must have it in `shared_preload_libraries`, or a warning says so;
  - `CREATE EXTENSION IF NOT EXISTS` runs after start, and a role that may not create it gets a warning;
  - it is ignored on MySQL, whose digests are in `performance_schema`.
- **The embedded cluster's sizes** on the `transactional` datasource:
  - `shared-buffers` (empty keeps the code's 128MB, Postgres's own default; `conf/MoquiLoadTestConf.xml` sets 256MB);
  - `work-mem`, `maintenance-work-mem` and `effective-cache-size` (empty keeps Postgres's defaults).
  - Each is a size such as `64MB`, and applies when this process starts the cluster. Database › Settings shows the
    conf value beside the running one.
- **`tools@database-audit-days`** (property, 90): how long `DatabaseAudit` rows are kept. The `DatabaseAuditPurge` ServiceJob
  also removes expired SQL tokens.
- **`calc@slow-ms`** (default `250`): the time, in milliseconds, past which a Calc or CalcGrid calculation is slow. The
  room's state carries it (`slowMs`, beside `evaluateMs`), an author sees a warning with the time, and the server logs
  each slow calculation once, at warn, with the document and the time. Read at each calculation; a value that is not a
  positive number keeps 250. The environment sets it as `moqui_conf__calc__slow_ms`.
- **`calc@max-ms`** (default `2000`, `0` for no limit): how long the formulas of an open document, a save or a refresh
  may take. It is not the limit of a saved document's export (Reports, a scheduled report), which is two minutes: one whose
  formulas take longer is refused with the reason, and no workbook is sent. The conditional formats are drawn after them and may take as long again; the rules not come to by then are
  not drawn. A refresh's stored form and its new rows share the one limit. Past it the formulas not done yet, the one at
  work and those after it, hold `#CALC!` with the note "Not calculated in time", and so does a formula that reads one
  (IFERROR and COUNT do not make a value of it); the others keep their values, so one slow formula holds up the others
  who have the sheet open no longer than that. The room's state names them (`lateCells`, the first 20, and
  `lateCount`, with `maxMs`) and the views say so. Such a formula is calculated again when its formula is written,
  when anything its formula names changes (the cells and ranges it refers to, those its names stand for, every sheet
  for INDIRECT, OFFSET, a table or a named function), or when everything is (inserting rows, a refresh with another
  number of rows). Read at each calculation; the environment sets it as `moqui_conf__calc__max_ms`. An export holds
  nobody up and has no limit, and an agent's edit is tried apart in its own process with its own bounds, not this
  one.

```xml
<entity-facade query-stats="true">
    <datasource group-name="transactional" pg-stat-statements="true" shared-buffers="64MB" work-mem="8MB"/>
</entity-facade>
```

## Permissions

| Action | Needs |
| --- | --- |
| Open the Tools app and view activity, queries, tables, schema, settings and jobs | The Tools app's artifact authorization `TOOLS_APP` (`ADMIN`), checked by every service whatever calls it |
| Grid reads and saves, Browse, Export | The app, plus the entity's own authorization through the entity-auto services. Restricted entities and views over them are refused |
| ETL runs and checks, saving mappings, Data › Load, Snapshots | The app, authorized for all actions |
| ETL expressions | `GROOVY_SHELL_WEB` (sealed; seeded on no group) |
| Writing a DataDocument field expression (a `fieldPath` with `(`) | `DATABASE_ADMIN`, checked by `Security.eecas.xml` on every create and update; a seed load is not checked |
| SQL, the grid's SQL source, a SQL grid view, ETL from SQL | `SQL_RUNNER_WEB` (`ADMIN_ADV`) and all actions on the Tools app |
| Cancel or end a session, run DDL and maintenance jobs, reset stats, cancel another user's SQL, wider export and ETL locations, other users' runs | `DATABASE_ADMIN` (`ADMIN_ADV`) |
| External databases | `DATABASE_EXTERNAL` (`ADMIN_ADV`), and not a production instance |

`DATABASE_ADMIN` and `DATABASE_EXTERNAL` are seeded in `runtime/components/base/tools/data/ToolsSecurityData.xml`. They
are sealed permissions, beside `SQL_RUNNER_WEB` and `GROOVY_SHELL_WEB`: a `UserGroupPermission` row for one can be
written only by a caller who has it.

SQL and ETL from SQL read past the entity facade's authorization and field encryption; an encrypted column shows its
ciphertext. That is why they need `ADMIN_ADV` permissions. On the embedded cluster they run as the owner of the
databases, not as the superuser
([Roles of the embedded cluster](../security/Attack-Surface-Data.md#roles-of-the-embedded-cluster)).

The public demo replaces SQL, Data Load, Export and Snapshots, Activity, Queries, Connections and Speed Test with a
disabled screen (`runtime/components/dev/demo/MoquiConf.xml`).

## The audit

`moqui.database.DatabaseAudit` has a row for each:

- SQL statement (`DbaSql`, from the SQL screen, the grid's SQL source and ETL SQL sources);
- job (`DbaJob`), cancel (`DbaCancel`) and terminate (`DbaTerminate`);
- grid save (`DbaGridSave`: the entity and the counts, not the values);
- load (`DbaLoad`) and ETL run (`DbaEtlRun`);
- stats reset (`DbaStatsReset`).

Each row records the user, visit, instance, `db`, statement, rows, duration and error. It is written in a transaction
of its own, so it survives a rollback of what it records.

`DatabaseAudit`, `SqlRunToken`, `DatabaseConnection` and the `moqui.etl` entities are written only by their own
services. The generic tools, entity REST, request loads, ETL targets and every entity-auto service refuse them
(`AUDIT_ENTITY_KEYS`, `crates/moqui-entity/src/entity/sensitive.rs`).

## Not built

- The spreadsheet features and the other items deferred by the plan:
  - saving grid edits to an external database;
  - query stats gathered from every cluster member;
  - a load that skips failed rows.
  - Listed in [plans/Remaining-Work.md](../../plans/Remaining-Work.md).
- The MySQL and MariaDB job runner paths (lock timeouts, progress, `KILL QUERY` cancel) have not been run against a
  server ([Testing-Needed](../../plans/Testing-Needed.md#tools-git-and-the-shop)). Their host tests run on Postgres.
