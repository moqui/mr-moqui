# A2: framework services and script facades in the logic

Part A2 of the big easy wins review. Read only; nothing was changed, built or run as a server. Clones read:
mr-moqui 06ad9f0, mr-mantle b6b6cef, mr-boss 18d6274, mr-marble 0e36c00, mr-pass 0ae3502.
Scripts: `/home/user/scripts/A2/fw_services.py`, `jobs.py`, `topics.py`, `topics_distinct.py` (each `python3 -I`, usage in its header).

## 1. Summary

- Seven easy wins, fewer than the brief's 10 to 20: most facades in scope are well used, or the gap belongs to another
  part or is larger than a week (sections 5 and 6).
- A2-01: the Files panel on every BOSS record opens only images, while Commons Files previews PDFs, sheets, text and
  media through one framework service. A2-02: the import wizard refuses Excel; a Rust sheet reader has no caller.
- A2-03, A2-04: the daily digest is built and running but no topic turns it on, and 30 Mantle topics offer no email
  for want of one seed attribute. Seed changes only; A2-03 is borderline a "default" and is flagged as such.
- A2-05: `ImageServices.convert#Image` has no caller; product images go out at full size. A2-06, A2-07: small joins.
- Locks, counters and operation receipts are built; adopting them is Data-Model-Review M6, M8, F7, F8, not easy.
- Usage-scan section 4 counts are leads only: it shows no app caller for `VaultServices`, yet BOSS calls it over REST.

## 2. Wins

| ID | Win | Built (evidence) | Missing where (evidence) | The work | Effort | Value | Plan |
|---|---|---|---|---|---|---|---|
| A2-01 | Previews in the Files panel of every record: thumbnails, a PDF's first page, spreadsheet rows, text, audio and video | `org.moqui.resource.FileServices.get#Preview` (mr-moqui/runtime/components/base/framework/service/org/moqui/resource/FileServices.xml:2640-2730: image 2687, PDF 2703, sheet 2716). Used by mr-boss/screen/Commons/Files.xml:115 (`preview`), :129 (`play`), :152 (`thumb`) and Files.qvue:348-362, 464-484 | mr-boss/screen/Shared/RecordFiles.xml:31-138 has no preview or thumb transition; RecordFiles.qvue:297-300 opens an image as the full file, a PDF in a new tab, and downloads everything else. The files are in the records drive and carry `drivePath` (mr-boss/service/ironstone/shared/RecordFilesServices.xml:246-270) | Add `preview` and `thumb` transitions to RecordFiles.xml that call get#Preview with the records drive id and the file's drive path; reuse the preview markup of Files.qvue in RecordFiles.qvue | M | H | partly planned |
| A2-02 | Upload an Excel or OpenDocument sheet in the import wizard | `org.moqui.resource.SpreadsheetServices.read#Spreadsheet` (mr-moqui/.../resource/SpreadsheetServices.xml:21-39; takes `contentBytes`, answers `headerList`, `rowList`). No caller in any component (usage-scan.json `frameworkServices`) | mr-moqui/.../admin/DataTransferBatch.js:225-262 refuses a file that is not UTF-8 text ("save it as CSV (UTF-8)", about line 243); mr-boss/screen/Shared/DataImport.xml:171-174 titles the field "UTF-8 CSV file" | In `stage`, when the upload is xlsx, xls or ods, call read#Spreadsheet and hand its header and rows to the code that today follows `lib.parseDelimited`; widen the field title | S | H | partly planned |
| A2-03 | Approval requests reach the approver by a morning email without each user opting in | Digest job `send_NotificationDigests_daily` runs hourly, not paused (mr-moqui/.../framework/data/MoquiSetupData.xml:177-178); `send#NotificationDigests` picks topics with `digestDefault=Y` (mr-moqui/.../ui/NotificationServices.xml:334-376); per-user setting in mr-boss/screen/Commons/Settings/Notifications.xml:17-42 | `digestDefault` is set on 0 of 160 distinct seeded topics, and `emailNotifications=Y` on 2 (topics.py, topics_distinct.py); 29 Mantle topics carry `approveServiceName` (e.g. mr-mantle/data/15-seed-initial/Purchasing.xml:50, Accounting.xml:70), all in app only by default | Seed `digestDefault="Y"` on the approval topics (seed rows only). A default: the owner decides which topics | S | H | unplanned |
| A2-04 | Email can be chosen for 30 Mantle business topics that offer none today | Generic template `NOTIFICATION` (MoquiSetupData.xml:34), named by 89 topic rows; core sends only when a template is named (mr-moqui/crates/moqui-core/src/notify/message.rs:960-966) | 30 Mantle topics name no `emailTemplateId`, e.g. BillApproval, BillHoldRelease, PaymentRunApproval (mr-mantle/data/15-seed-initial/Accounting.xml:56-65), ProductionShortage (Operations.xml:91), WarehouseShortPick; the settings page then shows no Email box (`hasEmail`, mr-boss/service/ironstone/commons/CommonsServices.xml:478; Notifications.xml:73) | Add `emailTemplateId="NOTIFICATION"` to those seed rows | S | M | unplanned |
| A2-05 | Product images sized for where they show: shop cards, BOSS document cards, a thumbnail in the Products list | `org.moqui.impl.ImageServices.convert#Image` (mr-moqui/.../impl/ImageServices.xml:17-55: large, medium, small, thumbnail) has no caller anywhere; `ec.resource.makeThumbnail` is used by mr-mantle/service/mantle/forum/Forum.js:2787 and party/ContactDavServices.xml:637 | mr-mantle/service/mantle/product/ShopCatalog.js:335-362 serves the staff upload as is under every size type (mr-pass/screen/Shop.xml:55-64 streams it); mr-boss/service/ironstone/products/Documents.js:103 uses the full download as `previewUrl`, shown at height 100 (mr-boss/screen/Shared/Documents.xml:211); no image in mr-boss/screen/Products lists | A `width` on get#ProductImage and on the Documents download that answers `makeThumbnail` of the stored file (cached); then the list column | M | M | partly planned |
| A2-06 | Download all files of a record as one zip | `FileServices.download#Zip` (FileServices.xml:2491-2503; path or pathList of a drive); used by mr-boss/screen/Commons/Files.xml:178-186 (`downloadZip`) | RecordFiles.xml:31-138 has a single-file `download` only; the record's folder path is already known (RecordFilesServices.xml:246-270 `recordFolderPath`) | One `downloadZip` transition in RecordFiles.xml and a button in RecordFiles.qvue | S | M | unplanned |
| A2-07 | Find by meaning inside a long Knowledge page | `moqui.find.attach` (mr-moqui/runtime/components/base/webroot/screen/webroot/js/MoquiFind.js), `/find/rank` (webroot/find.xml:1-25), `SearchServices.rank#Texts`; falls back to word find with no embedder (mr-moqui/docs/ui/Semantic-Find.md) | Attached by no screen in any component (grep `MoquiFind`, `moqui.find.attach` over all five repositories: only its own file, find.xml and SearchServices.xml). A host exists: mr-boss/screen/Commons/Knowledge.qvue | Load the script and call `moqui.find.attach({root})` on the reader's article element. Overlaps A1 (shell and widgets) | S | L | unplanned |

Plan evidence:

- A2-01: mr-boss/plan/design-drawers-commons.md:509 describes RecordFiles as "list, upload, preview, share, link an
  existing file", and style-guide.md:968 records it as built; neither says which file kinds preview. Grepped
  mr-boss/plan/*.md for `preview` and `thumbnail` near `RecordFiles`.
- A2-02: mr-boss/plan/design-admin.md:1483 ("Import template, preview/error rows and result manifest | CSV/XLSX where
  available"). No plan names `read#Spreadsheet` as the reader (grepped mr-boss/plan and mr-moqui/plans for
  `read#Spreadsheet`, `SpreadsheetServices`: usage lists only).
- A2-03: `digestDefault` appears in plans only as a field (mr-boss/plan/design-crosscut.md:3589,
  impl-drawers-commons.md:308); Admin has a topic defaults screen (design-admin.md:937). Not in the gotcha or redundancy
  reviews (grepped /mnt/project-files/gotcha-review and redundancy-review for `digestDefault`, `emailNotifications`).
- A2-04: same greps; nothing on topics without a template.
- A2-05: mr-boss/plan/design-products.md:247 (Products list "thumbnail") and :1036 ("XML list with image thumbnails").
  Grepped mr-pass/plan and mr-boss/plan design-commerce and design-products for `resize`, `srcset`, `convert#Image`:
  nothing.
- A2-06: grepped mr-boss/plan/*.md for `zip` and `download all` with `record`: only drive export lines.
- A2-07: mentioned only in lists of docs (mr-boss/plan/ui-review-shared-gallery.md:254,
  mr-moqui/plans/proposals/Redundancy-A-tool-layer.md:126, :223).

## 3. Details

**A2-01 Record file previews (M, H).** Someone looking at an order, a bill or an employee sees its attached files as a
list; clicking a PDF leaves the page and clicking a spreadsheet downloads it. In Commons Files the same file shows a
thumbnail and opens in a side preview. Both screens read the same storage: a record's files are in the records drive
(`driveKindEnumId` RdkRecords) and get#RecordFiles already answers `recordsDriveId`, `recordFolderPath` and each file's
`drivePath`. get#Preview checks the caller's level on the drive and, on a records drive, the record folder rule
(FileServices.xml:25, :49), so the panel's own access rule should hold; that it does for a user below the manage level
was not run, only read. The work is two transitions and the preview block of Files.qvue. S if only thumbnails and the
PDF first page are taken; M with sheet rows, text and media playback.

**A2-02 Excel in the import wizard (S, H).** The wizard serves every registered import: 11 Mantle targets (time and
attendance, marketing audience, channel orders, bank statements, opening items, equipment, catalog, employees, payroll
exchange, staff invitations, opportunities; e.g. mr-mantle/data/15-seed-initial/People.xml:121, Accounting.xml:216,
Sales.xml:231) and 2 BOSS ones (BossSetupData13SettingsAndOperations.xml:215, :219). Each one starts from a file that
most users hold as .xlsx. The refusal is a single branch in `stage`; the reader is Rust (calamine), takes bytes and a
sheet name or index, and answers header and rows. Open point to settle in the work: values arrive typed from a sheet
(dates, numbers) where the delimited path has text, so the step that maps columns must format them the way the CSV path
expects. `calculate#Spreadsheet` and `load#SpreadsheetEntity` in the same file also have no caller; I found no place
that plainly needs them.

**A2-03 Digest on approval topics (S, H).** What exists: the hourly job, the hour setting
(`NOTIFICATION_DIGEST_HOUR`, NotificationServices.xml:407-448), the digest email, the per-topic "Daily digest" box. What
a new installation does: nothing, because the job's candidate set is the topics with `digestDefault=Y`
(NotificationServices.xml:358) plus users who ticked the box, and no seed sets the first. An approver who is not in
BOSS that day learns of a purchase or payroll approval only when they next sign in. This is a default, so it sits at
the edge of this review's scope; it is here because the gotcha review did not cover it and because every piece is
built. The decision (which topics, digest or immediate email) is the owner's.

**A2-04 Email option on the remaining topics (S, M).** The seed comment at Accounting.xml:54-55 explains why these have
no approve service (a bill is approved on the bill); nothing says email is left out on purpose. Without the template
the core returns before sending (message.rs:960-966) and BOSS hides the Email box, so a user cannot opt in. The
count: 160 distinct topics over all repositories, 66 without a template, of which 30 are Mantle's (26 also amended by
BOSS seed rows with a link), 5 BOSS's own and 31 the framework's. A2-03 and A2-04 are one small seed pass.

**A2-05 Sized product images (M, M).** The shop asks for a size type (`PcntImageSmall` to `PcntImageOriginal`) and gets
whichever file staff uploaded under that type; nothing makes the smaller ones, so a catalog page loads originals unless
staff resized by hand. In BOSS the Documents cards load the whole file to show it 100 pixels high, and the Products
list has no picture although its design plans one. The framework has two ways to make sizes; the simpler join is
`ec.resource.makeThumbnail` on read with a width, as Forum.js and the contact card do. Shop cache headers and where
the derived file is kept were not checked. If C2 (Mantle product services) reports the same, keep one.

## 4. Inventory

Counts are uses outside specs, from usage-scan.md section 5 for `ec.*` members and my own greps for services
(fw = framework and tools; ma = Mantle; bo = BOSS; mb = Marble; pa = PASS).

| Tool | Used | Not used, and what that means |
|---|---|---|
| `ec.search` search, index, DataDocument feeds | Mantle universal search (mr-mantle/service/mantle/search/UniversalSearchServices.xml:17-260), BOSS Commons/Search.xml:21-153, palette types and sources in 9 app roots | Complete for the palette; see section 6 |
| `ec.search.rankTexts`, `/find/rank`, MoquiFind.js | fw 1 | No page attaches it: A2-07 |
| `SearchServices.embed#PendingDocuments` | no caller | An embedding worker exists in core (crates/moqui-core/src/search/mod.rs); whether it replaces the service: not checked |
| `ec.resource.extractText` | fw 4, ma 1 (humanres/ExpenseReceipts.js:61) | Drive files are indexed with their text (FileServices.xml:2871-2880) |
| `FileServices.get#Preview`, `makeThumbnail`, `makePdfPreview`, `readSheetPreview` | fw 1 each; BOSS Commons/Files; makeThumbnail ma 3 | Record files panel: A2-01. Product images: A2-05 |
| `ImageServices.convert#Image` | none | A2-05 |
| `MediaServices` (variant, thumbnail, peaks, probe, transcode) | inside FileServices and call recording; BOSS Files `play` | No direct app caller; recordings are part D |
| `FileServices.download#Zip`, `export#Drive`, `ec.resource.writeZip` | fw 6, ma 1, bo 1; Commons/Files | Record files panel: A2-06 |
| `SpreadsheetServices` read, calculate, load | none | A2-02 |
| `DataTransferServices` import, `TransferTarget` | 14 import targets; BOSS Shared/DataImport mounted in Admin, People, Maintenance, Sales, Products | Export wizard is the framework's screen mounted in BOSS Admin (mr-boss/screen/Admin/Data.xml:42-43): used |
| `ec.entity.createBulk` (Fast bulk import) | ma 1 (marketing/MarketingSends.js:1038) | Import run path not compared with it: not checked |
| `ec.resource.readSqlite` | none | No SQLite source in any app; nothing to join |
| Barcodes: `barcodeSvg`, `code128Svg`, GS1 parse and check | fw 1, ma 8, bo 7, pa 1; mb 21; GS1 in mantle product/Packaging.js:190, Identifiers.js:159, Labels.js:104 | Used where labels exist |
| `xslFoTransform` (PDF) | fw 1, ma 23, bo 8 | Used |
| Versions: `getLastChange`, `makeChangeSet`, `restoreVersion`, `textDiff`, `getChangeLog` | getLastChange fw 40, ma 2, bo 7; makeChangeSet fw 19, bo 3; textDiff ma 2; getChangeLog fw only | Record files and Documents have versions (RecordFiles.xml `versions`, `restoreVersion`) |
| `protectContent` | ma 4 | BOSS reaches it through Mantle |
| Themes (`ec.resource.theme`) | fw 1, ma 8, pa 8 | BOSS uses the shell's theme (A1) |
| `ec.cache.getCache` | fw 41, ma 10, mb 4, pa 3, bo 0 | BOSS services read through Mantle; no hand-made cache seen in BOSS (spot check only) |
| `ec.l10n` format, localize, parse, currency | all components (localize bo 2552, ma 549, mb 805, pa 1472) | Used |
| `ec.user` preferences, `getPeriodRange` | getPreference fw 11, ma 29, bo 39, mb 58; getPeriodRange tools 8, ma 13, bo 15, mb 5 | Used |
| `ec.vault`, `VaultServices` | BOSS Commons/Vault.xml:15-29 over REST `/rest/s1/vault` | `ec.vault.leased` for operational secrets: no app use, section 5 |
| `ec.makeNotificationMessage`, topics | 160 distinct topics; BOSS amends 91 with `linkTemplate` | Digest and email defaults: A2-03, A2-04. `pushNotifications` is never seeded, which is right: the core default is push on for the Notifications inbox (message.rs:1065-1074) |
| `ec.service.rest()` (RestClient) | fw 7, ma 8 | Used by gateways; BOSS and Marble declare no web script (only mr-mantle/MoquiConf.xml:114, mr-pass/MoquiConf.xml:31-40) |
| `ec.service.job`, `special`, `async` | job fw 11, ma 1; special fw 34, ma 10; async fw 9, ma 4, bo 3 | Used |
| Seeded jobs | 71 Mantle and app rows (jobs.py) | Paused ones are deliberate: section 6 |
| Keyed retry: `ClientSyncServices.claim#ClientRequest` | fw 7, bo 2 | Section 5 |
| `ec.factory.getTool` | ICalendar 18, VCard 4, test tools | Used |
| `EdiHandler` | ma 2 | Used where EDI is |
| `SftpClient` global | none | Mantle uses `org.moqui.sftp.SftpMessageServices`; no hand-made SFTP found |
| `ExpressionServices` | ma 1 (payroll) | Pricing and commission formulas are C1 and C2's to judge |
| SystemMessage services | ma: consume 7, receive 4, store received 3, queue 1 | Used |
| EntitySync | fw only | No app need found |
| PrintServices | mantle/facility/Printing.js (36 refs), ShipmentServices, LabelServices; BOSS Warehouse printers | Used |
| WikiServices, `index#WikiSpacePages` | Mantle, BOSS Knowledge, mb 1 | Used |
| TrashServices, `list#Trash` | BOSS Commons/Files | Whether a removed record file can be restored from the panel: not checked |
| `org.moqui.ui`: StatusServices, UnitServices, HomeServices | get#StatusColors bo 6; UnitServices bo 5 | `get#RecentRecords`, `get#SavedFindPins` have no caller: A1's |
| `org.moqui.admin.AuditServices.find#Changes` | BOSS Admin/Audit.xml:33 (framework screen mounted), Mantle owner source (party/IdentityServices.xml:748); record history in Chatter (mr-boss/service/ironstone/shared/ChatterServices.xml:686, :878) | Used |
| Sync `/dav` | Calendars, Tasks, 6 projected calendars, address books and a Sales "My accounts" book | Section 5 for more projections |
| Mail in: `EmailRuleAction` | 7 actions seeded, each with its `create#...FromEmail` service | Section 5 for bills |
| Mail out: `send#EmailTemplate` | fw 20, ma 49, bo 0 | BOSS sends through Mantle |
| NamedLock, BucketCounter, OperationReceipt | Lock read in mr-boss/service/ironstone/comms/InboxServices.xml:75; BucketCounter fw only; OperationReceipt.js in 5 Mantle files and 1 BOSS file | Section 5 |

## 5. Bigger, not easy

- Operation receipts: `operationKey` is handled in 204 Mantle and 178 BOSS service files, while the framework's
  OperationReceipt.js is used by six. Data-Model-Review M6 and F7; a refactor, not a join.
- Counters and locks: `CounterServices.adjust#BucketCounter` is called only by the framework (call/Sms.js,
  maps/MapGeocoders.js, public/Account.js). Mantle's rate and attempt checks moving to it is Data-Model-Review M8 and F8.
- Keyed retry for every offline or repeated client action in BOSS (claim#ClientRequest is used by 2 files).
- More projected calendars over `/dav` (project plan dates, the production schedule, deliveries, case due dates): the
  mechanism is one seed row and one owner service each, as in mr-mantle/data/15-seed-initial/People.xml:207 and
  Maintenance.xml:132, but each owner service is new logic. Part C1 or C2.
- Supplier bills by email: no `EmailRuleAction` makes a bill; Accounting's planned bill intake
  (mr-boss/plan/design-accounting.md:686-694) owns it. Part C1 or C2.
- Operational vault leases (`ec.vault.leased`) for gateway and carrier credentials that Mantle keeps in its own
  encrypted fields.
- Excel output from the data export wizard: it writes delimited text only (mr-moqui/.../admin/DataTransferExports.js:276-281).
  The framework writes xlsx as a screen render mode and in the Tools data grid (mr-moqui/docs/dev/JS-Core-API.md:1081,
  crates/moqui-tools/src/grid.rs:53), but I found no service or `ec.resource` writer a script can call, so the joining
  piece is unbuilt. Lists' own xlsx export is A1's.
- Recent records and saved find pins on a home page (`HomeServices`, no caller): part A1.
- Scheduled screen emails (`send#ScreenRenderEmail`, framework only): part D.
- Call recording peaks and playback variants: part D.

## 6. Checked and left alone

- Paused jobs. `generate_MaintenanceWorkOrders` (mr-mantle/data/15-seed-initial/Operations.xml:19) waits for setup and is
  resumed in Admin's Jobs; `send_SalesInvoicePastDueEmails` is paused on purpose because dunning is the only sender
  (mr-boss/plan/design-crosscut.md:174, design-accounting.md:228, :3215); `finish_PendingLabelRequests`,
  `poll_PaymentGatewayDetails` and `retry_PayTraceEnhancedData` wait for a configured gateway;
  `check_AllPartyDuplicates` is paused but BOSS runs it on demand (mr-boss/screen/Commons/Contacts/Duplicates.xml:35).
  jobs.py found no Mantle batch service that lacks a job.
- Universal search does not hold opportunities and quotes (they are in index `mantle_sales`, not `mantle`). Sales,
  Purchasing, Maintenance and People give the palette their own `<palette-source>` (mr-boss/screen/Sales.xml:125,
  Purchasing.xml:54), and Purchasing.xml:57 states the missing order palette type is deliberate. A1 may look at the
  Commons/Search page itself.
- Sync collections and mail intake actions: built as mr-boss/plan/design-crosscut.md:551-570 planned them.
- Printing: used through Mantle; no screen sends to a printer by hand.
- Vault: used over REST; the scan's zero is an artifact.
- Audit log on records: Chatter shows a record's changes; Admin mounts the framework's list.
- Mantle's KioskAttempt is an evidence log, not a counter (Data-Model-Review M8).
- Notification settings page: built, with in app, email and digest per topic.
- Web scripts in BOSS and Marble: none declared and none needed that I could find.
- `ec.resource.readSqlite`, the `SftpClient` global, EntitySync: no app does the same job by hand.

## 7. Not checked

- Whether get#Preview admits a user below the manage level for a record folder they may read (read in the service
  header, not exercised).
- Whether files added from a record's panel are found by Commons search with their text (index#DriveFiles is general;
  the upload path of RecordFiles was not traced to it).
- Typed cell values from read#Spreadsheet against each import target's column parsing.
- Cache headers and storage for derived product images; Marble's and PASS's own image handling beyond the shop.
- The import run path against Fast bulk import (`createBulk`); statement import speed.
- Whether a topic with no template is skipped by the digest as well as by the immediate email.
- `embed#PendingDocuments` against the core's embedding worker.
- Mail templates out per document (which Mantle documents have no email template): parts C1 and C2.
- mr-home, mr-three and mr-l10n were not read for this part.
- `ec.llm`, `ec.ml`, agents and MCP (part B); reports, datasets, alerts, calls, chat, SMS and maps (part D).
