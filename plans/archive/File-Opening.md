# Open and import the files Assist can read

Archived 2026-12-28, built; approved the same day. What was built, and what differs from the design, is in [Built](#built); the last full
run in [The full run](#the-full-run). What is left is in [Future-Plans](../Future-Plans.md#files-opened-and-imported), the checks nobody
has made in [Testing-Needed](../Testing-Needed.md#files-opened-and-imported). What each lane found in the code, with its kept and dropped
lists, is in [File-Opening-Lanes](File-Opening-Lanes.md). The table's "Today" is the state before this work.

## Context

The Document Reading work ([Document-Reading](Document-Reading.md), DR0–DR7) lets Assist read about 40 file types. People
did not get the matching ways to open them. Most editors and importers exist but take only a fresh upload. Files has one
text dialog, and nothing turns a document into a Knowledge page. This plan covers every readable type that an existing
editor or importer can hold, converting where needed. All findings are from reading code; nothing has been run yet.

### Where each type stands today

| Group | Types | Today | This plan |
| --- | --- | --- | --- |
| **No editor** | DOCX, ODT, RTF, EPUB, PPTX, ODP | 4,000 characters of plain text in Files | Convert to a Markdown page in Knowledge or Notes |
| | PDF | View only | Pages onto a board as pictures (no PDF editing) |
| | ZIP, TAR, GZ, SQLite, EML/MBOX as files | Nothing in Files | Read-only viewers in the Files preview |
| | DOC, PPT, XLS, MSG | Refused by design | Stay refused, with advice on what to save as |
| **Editor exists, no way in** | Source, config and data text (SQL, PY, RS, TOML, JSONL, TSV, ICS, VCF, EDI, JS, SVG…) | Files neither edits nor, for most, previews them | Edit in Files with the code editor |
| | CSV | Preview, no Edit in Files | `Edit as text` and `Open in CalcGrid` |
| | XLSX, XLSM, XLSB, ODS | CalcGrid takes uploads only; XLSM missing from its picker | `Open in CalcGrid`, `Save to Files` |
| | HTML, MD, TXT | Edit as text; no page import | Also `Make a page` |
| | PNG, JPEG, GIF, WebP | Markup only in Chat; boards by paste or drop | `Mark up` in Files, `Add to a board` |
| | HEIC, TIFF, BMP | Thumbnail only | `Save as PNG`, `Add to a board` |
| | `.excalidraw`, Mermaid | Boards export but cannot import | `Add to a board` |
| **Importer is upload-only** | ICS, VCF, EML/MBOX | Calendar, Contacts, mail account settings | The same forms take a file already on the server |
| **Works from Files already** | GeoJSON, GPX, KML and other map files | Only from inside Maps | Also offered on the file itself |

### Decisions

- A CalcGrid author may open a workbook alone. `Save to Files` makes an `.xlsx` copy; for an `.xlsx` original it also
  offers a new version, with a loss warning and a stale-write check.
- All internal BOSS users get CalcGrid for their own files, through a profile that offers no database data.
- Actions appear on Files rows and preview, mail attachments and Knowledge attachments, plus `From a file` in the
  Knowledge and Notes new-page flow. Record files and chat can take the same menu later.
- Test budgets rise only by this work's measured share in the final run, with a dated note in each `test/budget`.

**One change from the answer given:** `CALC_GRID_AUTHOR` applies across every profile, so granting it to all users would
make Sales managers and readers authors over sales data, which the seed data deliberately prevents. Instead `may_author`
(`crates/moqui-calc/src/profile.rs:349`) also accepts *update on the profile's own artifact*. Only the new `files`
profile is granted that. Existing profile grants are view-only, so nobody else gains anything.

## Design

**Naming a file.** Targets open with one parameter, `fileSource`: JSON `{kind:'drive',driveId,path}`,
`{kind:'mail',store,attachmentId}` or `{kind:'wiki',wikiPageId,attachment}`. Opening one writes nothing. Each target
resolves it again as the user through `fileFor(source)` in `DocumentSources.js`, which returns a location, never bytes.
- `fileFor` keeps the per-source access checks and drops the Assist-only `eligible()` rule.
- For an agent, in its run or over `agent-apps`, it applies all of `open()`'s rules. Otherwise an agent could use these screens
  to reach a records drive or a hidden chat room's page.

**The menu.** A `<file-opener name label icon screen extensions dialog condition-service>` entry in the existing
`<shell-providers>` (`crates/moqui-core/src/screen/shell.rs`, reusing `ShellLink` and `try_link`). App roots declare
their targets and links are permission-checked. `m-file-openers` and `moqui.files` in `WebrootExt.js` show them through the
existing `moqui.ext.run`. The host closes its own dialog first, so no dialog opens another.

**Conversion.** A new internal Rust service, `DocumentServices.convert#Document`, gives Markdown and picture streams. It
runs in the existing separate parser process with its limits, and needs no new crate and no converter program. Readers
emit small HTML, and `moqui_lib::html_md` (today used only by the desktop capture) writes the Markdown.
- Kept: headings, bold, italic, strike, links, lists, tables, footnotes, pictures.
- Reported to the user when dropped: comments, headers and footers, charts, hidden slides and similar.
- A document past a limit is refused, never cut.

**Page import.** `WikiServices.import#WikiPage` and one screen, `Commons/PageImport`. The default space is My notes, and
the form says who can read the chosen space. Pictures become page attachments. The original is kept as an attachment
by default, except for MD and TXT. An EPUB can become one page or a page per chapter.

**Text rule.** `isEditableTextFilename`, from one Rust extension list, decides what Files can edit. One `FileKinds.js`
replaces five differing copies of the file-type rule. `content_type_for_name` and `isTextFilename` stay as they are,
because search, serving and nine Mantle services depend on them.

## Steps

Each step lands alone with its docs, HEMP outline, LocalizedMessage rows (es and zh in mr-l10n) and attack-surface text.

**Shared base, on master, in order**
1. **File kinds and text editing** (mr-moqui, mr-boss): `moqui-lib/src/resource.rs`, `FileKinds.js`, `FileServices.xml`,
   `DriveServices.xml`, `FilePickerServices.xml`, `Files.qvue`, `m-text-area` `file-name`. Code editor for everything but
   MD, TXT and LOG; CRLF kept; SVG preview; advice for DOC, PPT, XLS and MSG.
2. **`fileFor`** (`DocumentSources.js`). `open()` and its answers do not change.
3. **The shared menu** (`shell.rs`, XSD, `WebrootExt.js`; hosts `Files.qvue`, `Mail.qvue`, `Knowledge.qvue`). Nothing
   shows until a target adds its entry.
4. **`FileServices`**: `upload#Resource` gains `expectedDigest` and answers a conflict as `save#Text` does;
   `convert#ImageFile`.

**Lanes, in worktrees, with one agent building Rust at a time**

| Lane | Steps |
| --- | --- |
| **A. Reader and converter** (`crates/moqui-core/src/document`, `html_md.rs`) | A1 reader defects: EPUB chapters with a DOCTYPE give no text, RTF smart quotes vanish, stray DOCX tabs, protected files called malformed; `TEXT_VERSION` in the text cache key. A2 `preview#Document` for archives, EML/MBOX and SQLite. A3 `html_md` for documents. A4 converter for HTML, MD, TXT and EPUB. A5 DOCX. A6 ODT, PPTX, ODP. A7 RTF |
| **B. Files screens** | B1 `Mark up` (`m-image-markup`) and `Save as PNG`. B2 viewers in Files and record files, and a terminal file view with edit (after A2) |
| **C. Knowledge and Notes** | C1 the co-editor shows `_attachments/` pictures, which appear broken there today. C2 `import#WikiPage`, `PageImport`, `From a file` (after A4). C3 EPUB chapters |
| **D. CalcGrid** (`crates/moqui-calc`, `CalcGrid.*`) | D1 a workbook alone for an author, per-profile authoring, pickers with XLSM and without XLS. D2 CSV/TSV to a workbook, keeping leading zeros, long ids and dates as text. D3 open by `fileSource`, `Save to Files`. D4 the `files` profile: seed grant to `BOSS_USERS` with its capability-registry rows, a Commons mount fixed to it, sorted last so it never becomes a Sales user's default. In Commons only `Save to Files` is offered |
| **E. Hand-offs and boards** | E1 Calendar, Contacts, mail import. E2 Maps. E3 pictures, `.excalidraw` and Mermaid onto a board, done by the board page after the user presses Add. E4 chosen PDF pages onto a board, at most 20 (`makePdfPreview` page argument) |

**Prove early, as the design rests on them:** a file upload inside the shell's dialog that then changes screen (C2); a
32 MB workbook within the 64 MiB script heap (D3); Excalidraw `addFiles` followed by `updateScene` triggering the normal
upload (E3); a profile that offers nothing opening, saving to Files and reopening (D4).

## Left out

Editing office files in place (WOPI remains the later route), PDF annotation or form filling, extracting archive members,
SQL on SQLite files, bank and EDI files into their importers, `New > Spreadsheet` in Files, a CalcGrid document that
remembers its drive file, and openers in record files, chat and hosted Git.

## Verification

- **Each step, focused only:** `cargo test` for the crate modules touched (`moqui-lib` resource and html_md; `moqui-core`
  document, screen shell and malware; `moqui-calc`; typegen golden; bundled screens golden) and
  `./moq test <component> --spec <touched spec>`. Existing specs are extended rather than new ones added: `Files`,
  `DocumentSources`, `DriveShares`, `WikiCapture`, `CalcGrid`, `InsightsCalcGrid`, and the ICS, VCF and overlay specs.
  Run `moqui check --hemp` on each changed component. The one acceptance spec changed, `DocumentSourceAccess`, runs alone.
- **Access, for every target:** another person's drive file, mail attachment or restricted page attachment gives the same
  answer as a missing one. A link alone changes nothing. An agent run cannot reach a records drive or hidden room. A Sales
  reader is still no author under the sales profile. A project client gets no CalcGrid.
- **By hand, once:**
  - Real files from Word, LibreOffice and Google Docs, from Files, mail and a page; an EPUB in chapters.
  - An `.xlsx` with a pivot table saved both ways, then opened in Excel or LibreOffice.
  - `.ics`, `.vcf`, `.mbox` and `.gpx` from mail.
  - A picture, an `.excalidraw`, a `.mmd` and three PDF pages on a board two people have open.
  - The same rows in the terminal, and the dialogs at phone width.
- **At the end, one agent:** `cargo lint`, `cargo lint-min`, `./moq test-framework`, `./moq test-apps`. Then set the
  budgets by the measured share and report the figures.

## Interfaces

Exact, and shared by the lanes. Change one here before changing it in code.

- PARAMETER fileSource, JSON text with string values only: {kind:'drive',driveId,path,versionName?} | {kind:'mail',store,attachmentId} | {kind:'wiki',wikiPageId,attachment}. A target opened with it writes nothing; it only prefills. Everything saved is a post. Each target resolves the source again as the user.
- component://framework/service/org/moqui/resource/DocumentSources.js: ({open, fileFor, findFiles, mailAttachments}). fileFor(source: Map|JSON text, {maxBytes = document-reader@max-bytes, infoOnly = false} = {}) -> {fileName, contentType, size, location, versionName, driveId?, path?, canWrite?} | {reasonCode: 'unavailable'|'limit', message}. message is localized, and missing and forbidden files read the same. infoOnly gives no location. Called with authorization on. In an agent run (ec.llm.inAgentRun()) it applies open()'s rules. open() is unchanged.
- component://framework/service/org/moqui/resource/FileKinds.js: ({kindOf, adviceFor}). kindOf(name, isDirectory) -> {fileType, icon, isEditableText}. adviceFor(name) -> localized text for doc, ppt, xls and msg, else null. Beside it FileOpeners.js: openersFor(fileSource, fileName) -> [{name, label, icon, url, sequence}] for terminal screens, over sri.getShellProviders('fileOpeners'), with fileSource in the url.
- Rust moqui_lib::resource: pub const TEXT_EXTENSIONS: &[&str]; pub fn is_editable_text_name(filename: &str) -> bool (a text content type, or a listed extension). Host member ec.resource.isEditableTextFilename(filename): boolean. content_type_for_name and isTextFilename are unchanged.
- Rows of FileServices.list#Folder and find#Resources, DriveServices.find#FileRows and the item of get#ItemDetail gain isEditableText. get#ResourceInfo isText follows isEditableTextFilename. Removed: ironstone.commons.DriveServices.get#FileType and org.moqui.comms.FilePickerServices.get#FileType.
- DriveServices.get#ItemText: + out crlf Boolean. DriveServices.create#TextFile: + in crlf Boolean. m-text-area: + prop fileName (file-name), used by editor-type code.
- shell-providers element <file-opener name label icon screen extensions="xlsx,csv" dialog="true|false" condition-service sequence/>. The screen-extend key is name. The condition service has offer#QuickCreate's contract (in kind = name, out offer). In the shell data: providers.fileOpeners [{name, label, icon, url, extensions, dialog, sequence}], and a new PROVIDER_KINDS entry fileOpeners.
- WebrootExt.js: moqui.files.openers(source, fileName) -> openers, one per name, the current app's where it takes the file, else another app's, by sequence. moqui.files.opener(name) -> opener|null, for a screen opened with no file only, as it does not look at the extension. moqui.files.open(opener, source, params) uses moqui.ext.run. Component m-file-openers: props source, name, as ('items'|'button'); emits open before it opens, so the host closes its own dialog first; renders nothing with no opener.
- file-opener names: calcgrid (xlsx xlsm xlsb ods csv tsv; page; Commons/CalcGrid under the `files` profile, Insights/CalcGrid and Dashboards/CalcGrid), page `Make a page` (docx odt rtf epub pptx odp html htm md markdown txt; dialog; Commons/PageImport), calendar (ics; page; Commons/Settings/Calendars), contacts (vcf vcard csv; page; Commons/Contacts/Import/Source?fresh=Y), mail (eml mbox; dialog; Comms or BasicComms/Settings/MailAccounts/Import), map (geojson topojson esrijson gpx kml gml wkt wkb; page; maps/Browse), board (png jpg jpeg webp gif heic heif tif tiff bmp pdf excalidraw mmd mermaid; page; Comms or BasicComms/Boards/Board).
- org.moqui.resource.DocumentServices.convert#Document (Rust, allow-remote=false, view, read-only, transaction=ignore). In: fileName*, contentType, location (the caller checked access) or content (uploaded file, stream or bytes), split Boolean=false (EPUB only). Out: title, format, sectionList [{title, markdown, filenameList}] (one item unless split), imageList [{filename, contentType, size, content: stream}], noteList [localized text], reasonCode, message. Markdown names a picture ![alt](_attachments/<filename>); filename is [a-z0-9._-] and unique in the answer. Call it with no transaction in place.
- convert#Document reasonCode: busy, timeout, canceled, limit, malformed, encrypted, unsupportedFormat, featureOff, unavailable. Limits: input document-reader@max-bytes, 64 MiB expanded, 1,000 members, 1 MiB of Markdown a page, 200 pictures, 10 MiB each, 32 MiB together. Text past a limit is refused; a picture past one leaves its alt text and is counted in noteList.
- org.moqui.resource.DocumentServices.preview#Document (Rust, allow-remote=false, read-only, transaction=ignore). In: location*, fileName*, table, maxRows=100, maxChars=50000. Out: kind (text|spreadsheet|archive), text, rows, sheetNames, sheetName, truncated, reasonCode. FileServices.get#Preview: kind also archive (rows [name, size]); + out reasonCode, advice. A busy answer is never kept.
- Rust moqui_lib::html_md::convert_with(html: &str, options: Options<'_>) -> Option<Converted>, with Options {pick, most, document: bool, resolve: &dyn Fn(&str, Target) -> Option<String>} and Target {Link, Image}. convert() keeps its signature. moqui_core::document::TEXT_VERSION: u32 is part of the extractText key for office_text names.
- org.moqui.resource.WikiServices.import#WikiPage (allow-remote=false, transaction=ignore). In: fileSource | file FileItem, wikiSpaceId (default the user's notes space), parentPath, pageName, split Boolean, keepOriginal Boolean. Out: wikiSpaceId, wikiPageId, pagePath, pageCount, imagesKept, warningList, failedPaths. Internal: keep#ImportedPage (one transaction a page) and save#PageFiles {wikiPageId, fileList [{filename, content}], versionNote} -> {filesKept, failedList}, in place of save#CaptureImages.
- WikiPageName.js: + cleanName(text, maxChars=80, maxBytes=200), freePageName(wikiSpaceId, parentPath, name). MalwareServices.scan#File content also takes a stream.
- Screen component://mr-boss/screen/Commons/PageImport.xml: parameters fileSource (none: a file field), wikiSpaceId, parentPath; transition importPage (post, begin-transaction=false). m-rich-text: + prop imageSource: Function(src) => display URL or null, used by an image node view and never written to the document.
- org.moqui.resource.FileServices.upload#Resource: + in expectedDigest (one file, conflictPolicy replace; the right is asked at the file, so an edit share on that file alone is enough); + out conflict, gone, currentDigest, with save#Text's meaning; uploadedList is empty on a conflict, and the new digest is not answered (take it with ec.resource.digest). The same content counts as saved when it is given as bytes, not as a stream. FileServices.convert#ImageFile {driveId, path} -> {newPath, name, size} (PNG beside the original, keepBoth; allow-remote=false, transaction=ignore, so call it from a transition with begin-transaction=false; a picture a PNG cannot hold is refused).
- org.moqui.calc.CalcServices.open#CalcDocument: workbookBytes alone is allowed under a profile to an author under it (`may_author`, below); + out asValues Boolean, leftOut List, lost List. New condition service org.moqui.calc.CalcServices.offer#FileOpener {kind} -> {offer}.
- CalcGrid.xml transitions: calcOpenFile (post: fileSource, profileId) -> open's answer + {file: {name, digest, asValues, leftOut, lost, canReplace, folder}}. calcSaveFile (post: roomId, profileId, fileSource, mode copy|replace, name, expectedDigest) -> {name, path, driveId, fileSource, digest} | {conflict, gone, currentDigest}. A copy goes beside the original, or to My files where the user may not write there or the source is no drive.
- Rust moqui_calc::book::workbook_model(bytes, name) -> Result<Opened, Error>; struct Opened {model, left_out, lost, as_values}. moqui_calc::delimited::{is_delimited, model}, called inside workbook_model_here so it runs in the parse process.
- Boards/Board: parameter fileSource; transition boardFile (get, read-only, begin-transaction=false: fileSource, page) -> {name, mimeType, base64, width, height, pages} | {name, text}. WebrootWhiteboard.js: addPictures(list, title) and addScene(scene) on the editor. ec.resource.makePdfPreview(source, target, maxSize, page = 1).
- store#Overlay and transition addOverlay: + fileSource. mr-boss save#ImportSource and saveSource: + fileSource beside contactFile. Calendars importIcs: + fileSource, passed on as fileText. MailAccounts/Import: parameter fileSource, transition importFile(fileSource, emailFolderId).
- `moqui_calc::profile::may_author(profile: Option<&str>)`: update on `org.moqui.calc.document`, or on the artifact of the
  profile the call is made under. `get#CalcProfiles` answers `canAuthor` for each profile too. A profile that offers
  nothing comes last in `held_ids`.

## Settled points

Where the lanes disagreed or the code refuted a design.

- **all.** Each lane named its own file source: driveId/path keys (calc), `source` (hand-offs), sourceKind plus keys (knowledge), `fileSource` (menu). There are also three proposed readers: open#FileSource, read#UserDocument and fileFor. `source` is already used on CalcGrid (entity source), and wikiPageId, path and driveId already mean something on the target screens.
  **Settled:** One screen parameter, fileSource (JSON text), and one function, DocumentSources.js fileFor(source). No new service: every caller is server script, and a service would need its own artifact grant and tests for nothing.
- **all.** ACCESS HOLE missed by every lane. fileFor drops eligible(), the bar on records and mirror drives and the agent-hidden-room rule. Its targets are ordinary XML screens, which an agent can use through its general `screen` tool. An Assist run could therefore copy a hidden room's attachment, or a records-drive file, into a note and read it there.
  **Settled:** fileFor asks ec.llm.inAgentRun() when the llm feature is on (the member exists; SelfAudit.js and CardEntries.js use it). In an agent run it applies the same rules as open(). Assert this in DocumentSources.spec.js.
- **menu-source, calc, convert, knowledge.** File bytes cross scripts. Host bytes become a new array buffer in the script (oxide/convert.rs:234) and the runtime's heap cap is 64 MiB. 32 MB passed from the reader to a service, to CalcGrid.js and on to Rust is copied at each hop. 32 to 48 MB of images as byte arrays has the same fault. I did not measure whether array buffers count toward the cap.
  **Settled:** fileFor returns a location, never bytes, so the 8 MiB window loop is not needed. Rust services open the location themselves, as import#EmailMessages does. convert#Document returns each image as a StreamBytes object, which putContent already accepts (files.rs content_bytes) and which passes through scripts as a stream. scan#File gets one match arm for it. CalcGrid.js reads the bytes once, as its upload() does today.
- **hand-offs, menu-source.** Internal messages of BOSS (store internal) give contentBytes and no location (mr-boss InboxServices.xml:582), so a design by location alone fails for them.
  **Settled:** fileFor writes those bytes to runtime://tmp/drive-source/<random>/<name>. clean#DriveTempFiles already sweeps runtime://tmp/drive-* folders. With infoOnly nothing is written.
- **convert vs knowledge.** The converter interfaces conflict: a Rust service returning bytes with _attachments/<name> links and a refusal past the limit, against a new host member ec.resource.documentMarkdown with import-image:N references and text cut at a paragraph.
  **Settled:** The service wins: no host member, reference, d.ts or golden. Images are streams, links are _attachments/<name>, and a document past a limit is refused, never cut. Warnings come back only as localized noteList.
- **hand-offs (boards).** Placing images and PDF pages on the server needs a new screen, two services, save#BoardImages, pictures(), addPictures, a Rust change to edit#CollabBoard and an attachment-before-broadcast order. The board editor already does the hard part: `changed` uploads any new file (upload(), through uploadImage and upload#WikiPageAttachment with its access, type and size checks) and puts it in the shared files map only after the upload answers.
  **Settled:** The board page does it. Boards/Board takes fileSource, shows a banner `Add <name> to this board`, and changes nothing until Add is pressed. One read-only transition boardFile gives the picture (HEIC, TIFF, BMP and oversized ones as a PNG), one PDF page as PNG, or the text of a .mmd or .excalidraw file. The existing My boards list, shown when there is no wikiPageId, is the chooser. There is no change to moqui-collab, no 20-page request, and a reload repeats nothing.
- **hand-offs (boards).** .excalidraw was limited to a new board because of id clashes. parseScene also refuses files with dataURL, so it cannot be saved as it is.
  **Settled:** The client rewrites ids (id, containerId, frameId, groupIds, boundElements, startBinding, endBinding, fileId), filters with board.allowed, clears links the board does not allow, and hands dataURL pictures to addFiles so the normal upload path takes them. It then works for new and existing boards. validate_update on the server stays the gate.
- **calc.** Origin in the room, find_file rejoin, get/set#CalcOrigin and body.origin are a large addition for a hint. body.origin would also show a drive path to everyone who reads a shared document.
  **Settled:** The page keeps {fileSource, digest, asValues, leftOut, lost} from the open answer and posts fileSource and digest again on save. The server resolves and checks the drive each time, so a false value can only harm the sender's own file. A browser reload is covered by a beforeunload guard. A document saved in CalcGrid and reopened later saves its copy to My files.
- **calc.** fileScreen() in CalcGrid.js would be a second way to decide who sees the menu item.
  **Settled:** The file-opener's condition-service does it: one small service over get#CalcProfiles that answers offer = canAuthor or tools. The target checks again.
- **calc.** The claim that the relaxed rule needs only one refusal removed is right (service.rs:943-956): blank already runs with no data sheet for an author, and workbookLocation stays refused under a profile. But CalcGrid.spec.js:872 asserts today's refusal and the security text states it.
  **Settled:** Change the code, that assertion, CalcServices.xml, Database.md and Attack-Surface-Tools.md in one commit.
- **calc.** The loss list would scan sheet XML for validation, protection and page setup. This adds to a security guard and still cannot be complete.
  **Settled:** Detect by part name only (vbaProject.bin, pivotTables, comments, tables, externalLinks, ctrlProps) and add the engine's drawing notes, which open_xlsx_checked discards today. The replace text always says that print settings, data validation and protection may be lost too.
- **menu-source.** Is a new shell provider kind a framework where a list will do? A JavaScript list would put BOSS paths in webroot with no permission check. ext-action resolves relative to one screen, and Knowledge.xml is mounted in five places.
  **Settled:** Keep file-opener, but as the existing ShellLink with two more fields (extensions, dialog). Drop `sources` and `permission`: no entry needs them, and links are permission-checked by try_link. offered() takes the service and name, so quick-create and file-opener share it.
- **menu-source, knowledge, hand-offs.** Three ways were proposed to open a target in a dialog: the shell's create dialog, a new $root.openScreenDialog, and m-dynamic-dialog, whose redirect behaviour is unproven.
  **Settled:** moqui.ext.run in WebrootExt.js already opens a declared screen as a page or in the shell's quick-create dialog. In that dialog m-form follows screenUrl and closes it (WebrootVue.qvt.js:4180-4188). Reuse it, passing the link through shellLoadPath because provider links are /qapps. No change to WebrootVue.
- **knowledge.** The design has two import forms: PageImport for stored files, plus m-file fields and importPage/importNote transitions in Knowledge.xml and Notes.xml.
  **Settled:** One form. PageImport without fileSource shows a file field and takes wikiSpaceId and parentPath. Knowledge's New page dialog and Notes get a `From a file` action that closes their own dialog and opens PageImport. It is shown only when the file-opener `page` is offered. After an import from a project's Docs tab the page opens in Commons Knowledge; accept that.
- **knowledge.** keep#ImportedPage would find out from createdRecord=false that it wrote over a page made meanwhile. By then update#WikiPage has written the text, and on a space kept as files a rollback may not undo that.
  **Settled:** Check the record and the file as create#Page does, and also pass a baseVersionName that cannot match. update#WikiPage then refuses before it writes any text to a page that exists. An error still rolls back the new page's rows.
- **menu-source.** Could isTextFilename simply be widened, to save a new host member? No: nine Mantle services choose their content root by it (RecordContent.js:173, InvoiceServices.xml:3955 and others), so their files would be stored elsewhere.
  **Settled:** Keep the new member isEditableTextFilename and its Rust list. It is the only new host member of the round.
- **menu-source, calc, hand-offs.** FileServices.xml, Files.qvue, WebrootVue.qvt.js and Commons.xml are edited by several lanes.
  **Settled:** The steps give each file one owner at a time: FileServices.xml in steps 1, 4 and A2; Files.qvue in 1, 3 and lane B; WebrootVue.qvt.js in 1 and C1. App roots get one entry line with the step that builds the target.
- **hand-offs (viewers).** A new host function readDocumentPreview was proposed.
  **Settled:** Make it a Rust service in DocumentServices.xml, preview#Document (allow-remote=false), called by get#Preview with authorization off after its own drive check, as get#Preview already calls MediaServices. The gate must be get#DriveAccess, never the Assist sources.
- **hand-offs (viewers).** Confirmed: list_zip opens through open(), which charges every declared size and refuses more than 1,000 entries even for info. SQLite rows are sorted maps, so column order is lost.
  **Settled:** For info alone list the first 1,000 entries with a warning and do not charge declared sizes. A read of a member keeps all limits. The SQLite outline names the selected table's columns in order.
- **convert.** Confirmed in the code: a DOCTYPE in an EPUB chapter is refused as malformed, any encryption.xml refuses the book, relationships() drops external targets, and `encrypted` is missing from CODES in away.rs, so a protected file reads as malformed.
  **Settled:** Fix these first (step A1), with TEXT_VERSION in the extractText key. The step is useful alone.
- **hand-offs (maps).** store#Overlay writes an upload before the overlay row. A mail file handled the same way could be left behind after a refusal.
  **Settled:** For a mail or wiki source convert from the location first. Only a file that draws is then copied to Maps/overlays with upload#Resource and handled as a drive pick.

## Removed and deferred

- Removed: open#FileSource and read#UserDocument as services, windowed byte reads, the asLocation option. fileFor in the script module covers all of it.
- Removed: the host members documentMarkdown and readDocumentPreview; both are services.
- Removed: `sources` and `permission` on file-opener.
- Removed: $root.openScreenDialog; moqui.ext.run already opens a screen in the shell dialog.
- Removed: importPage in Knowledge.xml, importNote in Notes.xml, get#PageImportOptions, and a second import form. Also separate `Knowledge page` and `Note` entries: one `Make a page` with a choice of space.
- Removed: Boards/AddFile, add#BoardFile, find#BoardChoices, save#BoardImages, fileMap in edit#CollabBoard, WikiBoardDraw.pictures and WikiBoardTools.addPictures.
- Removed: origin in the CalcGrid room and in the saved document, find_file, get/set#CalcOrigin, get#CalcFileOptions, fileScreen(), and the change to the recent sign-in rule at export.
- Removed: scanning sheet XML for lost features. Part names and a fixed sentence are enough.
- Removed: warning codes in the converter's answer beside the localized notes, the includeNotes option, and splitting other formats than EPUB at their headings.
- Deferred: New > Spreadsheet in Files. It creates a file rather than opens one, and is cheap once D3 is there.
- Deferred: a CalcGrid document that remembers its drive file after it is saved and reopened. It would show the path to all its readers.
- Deferred: OFX, BAI2, NACHA and X12 from a file. Outside the agreed round; EDI files open as text meanwhile.
- Deferred: json, csv and zip as map files (ambiguous by name), SVG to a board from the menu, opening or extracting archive members, SQL on SQLite files, inline pictures in the EML view.
- Deferred: decimal commas and dates in CSV; such cells stay text, which loses nothing.
- Deferred: openers in record files and chat. m-file-openers is ready for record files once fileFor knows that kind; files of encrypted rooms can only be read in the browser.

## Step detail

D4 (the `files` profile and the Commons mount) is in [Steps](#steps) and [Interfaces](#interfaces).

### Built

Wave 1 (2026-12-28): steps 1, 2, 3, 4, A1 and A3, each reviewed and fixed. What later steps build on:

- **Openers.** A target declares `<file-opener>` in its app root ([Qvt-Client, Openers of a file](../../docs/ui/Qvt-Client.md)), and its
  screen calls `fileFor`. In the terminal every opener is a link to its page, so a target with `dialog="true"` must work as a page too.
  The first step that declares a target adds it to a committed spec of `KnowledgeTui`, `MessageDetail` or `Mail.qvue`, which only had a
  check by hand. `openersFor` has cost 2 to 3 s in a debug build for the first terminal page with attachments (`PagesTui`): time it in the full run.
- **fileFor** asks access in transactions of its own, so rows the caller has not committed are not seen. An `agent-apps` session over
  SSH follows Assist's rules too (the owner, 2026-12-28), told by `ec.screen.isAgentRender()`: with no `AgentUse` it opens no file. A worker is not told, so call `fileFor` in the screen's own request, never in async work or a job.
- **Text.** `create#TextFile` `crlf` decides only new and changed lines; an unchanged line keeps its end. `RecordFiles` shows neither
  the advice nor an SVG from its text yet (B2), and `get#Preview` answers kind none for an SVG.
- **html_md.** With `document`, `resolve` that gives nothing keeps a picture's alt text and a link's words. Hidden elements, nav, forms and
  `<svg>` are dropped, so an EPUB's `<svg><image>` is turned into `<img>` first. `Pick::Article` takes the first article: the rule
  "only when there is exactly one" is the caller's. Readers may write `<ol start>`, `<li value>`, `<s>`, `colspan`, `rowspan`, `<pre>` and a
  list right in a list. Bold and italic that overlap within a word may lose the italic.
- **Reader text.** Raise `document::TEXT_VERSION` whenever the text of an Office, EPUB or RTF reader changes again.
- **Screens** (C1, B1, E1, E2, 2026-12-28; only `Inbox` has no committed check of an opener, as it would take its spec over 15 s):
  `moqui.markdown.attachmentName(src)` is the browser's one rule for `_attachments/<name>`. `Files.xml` `convertImage`. `Notes` has the
  transition `attachment` and a file list; `NotesTui` lists no files yet, and the snippet in the Notes list shows a picture's address as text
  (both for C2). `MapOverlays.js` exports `maxBytes()`, and `store#Overlay` and Browse's `addOverlay` answer `bounds`.
  `mantle.work.CalendarServices.import#Calendar` takes `fileLocation`, internal. A track over the antimeridian opens on the whole world.
- **CalcGrid** (D1 to D4, 2026-12-28). `Access::may_change` is the rule for an author under one profile alone: a document whose data the
  profile offers, or one over no data that is their own. A decimal of any length in a CSV is a number; a leading zero or more than 15 digits
  before the point keep a column as text. A policy field `calcDocuments` false (Commons) refuses documents, shares and panels. A 32 MB workbook
  fits a script's heap when one array is held at a time. Unsaved sheets are kept by a request marked `X-Moqui-Watch-Check`, which does not keep
  the sign-in, and for 20 minutes after the page is left. Still open: the same content saved again is told as a
  conflict, as the workbook holds its time; the terminal saves copies only.
- **Boards** (E3, E4, 2026-12-28). The page does it: `Boards/Board` with the transitions `boardFile` (get; `info` answers the name and kind
  alone), `imageRoom` (get) and `removeImages` (post, never a picture the board shows). `m-whiteboard` has `takes()`, `addPictures()`,
  `addScene()` and `openMermaid()`, which answers whether the diagram was inserted; pictures are uploaded before anything is placed.
  `sceneCost` in `WebrootWhiteboard.js` counts what a drawing costs to draw: a new element type, or an Excalidraw update that changes its
  canvas margins or labelled arrows, has to be counted there. PDF pages stay at 20 an add: about 0.4 s a page of text and 1.5 s of a scan in a
  debug build. Older faults left as they are: a board of over about 5,000 shapes cannot be saved as a version (the script heap), and a
  downloaded `.excalidraw` does not hold its pictures, so adding it to another board leaves them out and counts them.
- **Converter** (A4 to A7, 2026-12-28), `document/convert.rs` and `formats/markup/`. `format` is html, md, txt, epub, docx, odt, pptx, odp or
  rtf, and there is also a limit of 8 MiB of Markdown for all sections. tel links are kept; a picture on a website keeps its address and is
  counted in a note; `noteList` has up to 20 finished sentences. Markdown files pass through with their raw HTML, so the import runs
  `StringUtilities.cleanMarkdown` on them. The title may be a program's default from the file's properties, so the user can change it. The
  first section of a split book may be `Opening pages`. A new note needs a const in `markup/mod.rs` and a row in `NOTES`. Colors, underline,
  super- and subscript are dropped without a note, automatic numbers such as 1.1 with one. `document::TEXT_VERSION` is 3: a drive indexed before
  keeps the old text of its RTF, EPUB and Office files until it is indexed again.
- **Viewers on the server** (A2, 2026-12-28). `get#Preview` answers kind archive with rows [name, size in bytes], and `reasonCode` with kind none;
  empty when there is no more to say. Only limit, malformed, encrypted and unsupportedFormat are kept in the cache. `sheetName` picks a SQLite
  table. A message or mailbox may have 50,000 characters of text, kept for each language, with `truncated`; other texts have 4,000.
- **CalcGrid follow-ups** (2026-12-28). The room of a file that Assist's rules refuse is marked (`keptFromAgents`) and `open_room` refuses it to an
  agent; saving it as a document ends the mark. `check#AssistFile` (`fileFor` with `assistRules`) decides whether a page's `fileSource` is told to
  Assist, for every opener whose parameter is named `fileSource`; a database from before needs the new row of `AgentTypeData.xml`, and until then
  each is left out. A workbook uploaded from the user's computer is not marked. A document its reader may not change is read only, with the reason.
- **Texts** (2026-12-28). CalcGrid's page, its sheet (`WebrootCalc.js`) and its terminal page are in the viewer's language, with es and zh rows for
  the lanes so far. The engine's errors that hold a value, and the terminal's own Rust strings, stay English. A short word whose row has
  another sense takes a key with `##` (mr-l10n, `docs/Voice.md`). Outside this work: `t('In')` in basic-comms `Settings/Rules.qvue` reads Entrada.
- **Viewers in Files, record files and the terminal** (B2, 2026-12-28). Files and record files show archives, and say why there is no preview, with
  `Try again` where that can help; the words are made once (`ironstone/shared/FilePreviews.js`). Documents and workbooks give a reason too; pictures,
  PDF files and recordings do not yet. A document's kept preview has no `TEXT_VERSION` in its key: raise `document-v1` in `FileServices.xml` when a
  reader changes. In a terminal, `FilesTui` shows one file (`service/ironstone/commons/TerminalFile.js`) and edits a text of up to 64 KiB and 5,000
  lines, not one with characters a terminal drops. `agent-apps` reads there what `fileFor` allows and never edits; an Assist run is shown no
  content. The terminal's code editor keeps its cursor and undo log over a save.
- **Page import** (C2, C3, 2026-12-28), `WikiServices.import#WikiPage` (`WikiImport.js`) and `Commons/PageImport`, with no host member. The space and the
  parent page are asked before the file. A name that is taken gets a number. In My notes it is always one page and no parent. At most 200
  chapters, and 64 MiB of pictures for a book; a file opened by `fileSource` is at most 16 MiB. Pictures are scanned 8 MiB at a time, as the scan
  gives changed ones back as bytes. Markdown and plain text of up to 4 MiB take none of the document reader's places, as a script cannot wait.
  200 chapters took 10 s in a debug build. The title field `In` became `Space`, for its translation.
- **What a page may hold** (2026-12-28). In a space with `allowAnyHtml` nothing cleans a page when it is shown, so `clean_markdown` alone keeps the
  viewers of imported, captured and transcribed text safe. It now also covers tags left open at the end, tags over the lines of a quote and
  what a browser decodes; its time is about linear. Marble's wiki pages and the Gallery editor show a page by `v-html`: under `v-pre` a `</div>`
  of the page made the rest a Vue template. A page there that a board's link would make unsafe shows its `[[...]]` as written. Left:
  release notes to a project's docs space are kept as staff write them, and `cleanHtml` is slow on a very long text of `&` with no tag.
- **Seen, not of this work.** Two saves of one file at the same moment take the same version number (`dbresource.rs`, `write_bytes`), and the second is
  refused by the primary key with the database's own message, not told as a conflict. No text is lost.
- **By hand, still open:** real files of Word, PowerPoint, Google Docs, WordPad and TextEdit (none was on the machine; only LibreOffice's were
  read by eye), a real e-book, an EML and an MBOX of other programs, a real SQLite file.
- **Left as is.** The Files editor closes without asking when Escape or a click beside it leaves changed text, as other dialogs do.

### The full run

2026-12-28, once, on mr-moqui `d7142b1c3`, mr-boss `da92fea66`, mr-mantle `e02b075c0`, mr-marble `7d1e935d`, mr-l10n `a758691` and the
heads of the others: `cargo lint`, `cargo lint-min` and `scripts/check-packages.sh` passed. `./moq test-framework` (3 failures) and
`./moq test-apps` (3) did not:

- Two were of this work and are fixed: the crypto inventory lacked its files, and words of the es and zh catalogs had no row in the other.
- Four passed alone, twice each. Two asked for more than their own rows and are fixed: mr-mantle `EventRegistrations` and `OrderReleasesDaily`.
  Two are left, their cause not known: mr-three `Hud` ("a record that is shut to the person since") and `moqui-mail`
  `an_smtp_server_that_never_ends_a_reply_is_closed_at_the_deadline_or_the_byte_limit`, which waits 5 s at most.

After it only those fixes were made, `FilesLayout` was split in two (it took 12.5 s), and each was checked by its own specs.

Budgets, by this work's share alone: framework server 64 to 66 (its share 1.3 s of 70.0 s measured), basic-comms server 13 to 14 (0.6 of 13.8),
tools server 24 to 25 (0.2 of 24.9). mr-boss (3.9 s server, 5.0 s client), mr-mantle (0.4 s) and webroot (1.0 s client) had room. Over
their budgets for other reasons, and left so: framework server (70.0 of 66), client (11.0 of 8) and proofs (16.2 of 15), dev-aide server (34.6 of 30).

### 1. One rule for file kinds (first, alone) (mr-moqui, mr-boss)

Files: `crates/moqui-lib/src/resource.rs`, `crates/moqui-core/src/script/host/tools.rs`, `crates/moqui-core/src/script/host/files.rs`, `crates/moqui-core/src/script/preview.rs`, `crates/moqui-core/src/document/readers.rs`, `crates/moqui-devkit/src/typegen/moqui-host.d.ts`, `runtime/components/base/framework/service/org/moqui/resource/FileKinds.js`, `runtime/components/base/framework/service/org/moqui/resource/FileServices.xml`, `runtime/components/base/basic-comms/service/org/moqui/comms/FilePickerServices.xml`, `runtime/components/addon/mr-boss/service/ironstone/commons/DriveServices.xml`, `runtime/components/addon/mr-boss/screen/Commons/Files.xml`, `runtime/components/addon/mr-boss/screen/Commons/Files.qvue`, `runtime/components/base/webroot/screen/webroot/js/WebrootVue.qvt.js`, `docs/dev/JS-Core-API.md`

TEXT_EXTENSIONS and isEditableTextFilename; FileKinds.js in place of the five copies; isEditableText on rows; canEditText by that flag. m-text-area gets file-name and loads the code editor when the type changes. Files' editor uses code for everything but md, txt and log. CSV, TSV and SVG say `Edit as text`; CRLF is kept; eml and mbox are left out. New text types and SVG (as a data: image) get a preview; text with a NUL gets none. doc, ppt, xls and msg show the advice. Regenerate the precompiled render. 

Check: cargo test -p moqui-lib resource; cargo test -p moqui-core for document and extractText; typegen golden; ./moq test mr-boss --spec Files (assertions added: csv flag, CRLF kept); the made-up rows of FilesLayout and FollowedScreens client specs get the flag, and those two are run

### 2. fileFor (may run beside step 1) (mr-moqui)

Files: `runtime/components/base/framework/service/org/moqui/resource/DocumentSources.js`, `runtime/components/base/framework/test/DocumentSources.spec.js`, `docs/security/Attack-Surface-Files.md`

Split the drive, mail and wiki readers from the Assist rules. open() keeps every rule and answer it has. fileFor returns a location, copies byte-only internal attachments to runtime://tmp/drive-source, and applies open()'s rules in an agent run. 

Check: DocumentSources.spec: the present cases unchanged; a user without AgentUse gets the drive file while open() refuses; extra keys, '..', '#', .trash and other kinds refused; an agent run refused for a records drive. One case added to acceptance DocumentSourceAccess and run alone

### 3. The shared menu (after 1 and 2, alone) (mr-moqui, mr-boss)

Files: `crates/moqui-core/src/screen/shell.rs`, `crates/moqui-core/src/screen/tests/shell.rs`, `crates/moqui-core/src/screen/definition_tests.rs`, `runtime/components/base/framework/xsd/mr-xml-screen.xsd`, `runtime/components/base/webroot/screen/webroot/js/WebrootExt.js`, `runtime/components/addon/mr-boss/screen/Commons/Files.qvue`, `runtime/components/addon/mr-boss/screen/Commons/Knowledge.qvue`, `runtime/components/base/basic-comms/screen/BasicComms/Inbox/Mail.qvue`, `crates/moqui-desktop/shell/js/bundled-screens.js`, `docs/ui/Qvt-Client.md`

file-opener on ShellLink, moqui.files and m-file-openers over moqui.ext.run. Add them to the Files row menu and preview toolbar (which closes the preview first), and to mail and Knowledge attachments. No entry is declared yet, so nothing shows. Later steps add only one entry line to an app root. 

Check: cargo test -p moqui-core screen::tests::shell and definition_tests (link permission, a condition that is false or fails, replace by name); WebrootVue.qvt.page.js: filter by extension, one per name; bundled_screens_are_precompiled

### 4. Two FileServices additions (beside 3, after 1) (mr-moqui)

Files: `runtime/components/base/framework/service/org/moqui/resource/FileServices.xml`, `runtime/components/base/framework/test/DriveShares.spec.js`

upload#Resource expectedDigest with conflict, gone and currentDigest. convert#ImageFile over convert#Image and upload#Resource with keepBoth. 

Check: one present feature of DriveShares.spec extended: a stale digest writes nothing, a matching one replaces

### A1. Reader defects (lane A, Rust; after 1) (mr-moqui)

Files: `crates/moqui-core/src/document/formats/office.rs`, `crates/moqui-core/src/document/formats/rtf.rs`, `crates/moqui-core/src/document/formats/tests.rs`, `crates/moqui-core/src/document/away.rs`, `crates/moqui-core/src/document/readers.rs`, `crates/moqui-core/src/document/mod.rs`, `crates/moqui-core/src/script/host/files.rs`

EPUB DOCTYPE without an internal subset, named entities, <s>, font-only encryption; RTF quotes and header/footer/footnote groups; tab stops; ODT space count; `encrypted` as a code and for a wrapped Office file; TEXT_VERSION in the text key. 

Check: cargo test -p moqui-core document, and the extractText key test

### A2. Viewers on the server (lane A, after A1 and 4) (mr-moqui)

Files: `crates/moqui-core/src/document/service.rs`, `crates/moqui-core/src/document/mod.rs`, `crates/moqui-core/src/document/formats/archive.rs`, `crates/moqui-core/src/script/host/sqlite.rs`, `runtime/components/base/framework/service/org/moqui/resource/DocumentServices.xml`, `runtime/components/base/framework/service/org/moqui/resource/FileServices.xml`

preview#Document for ZIP/TAR/GZ listings, EML, MBOX subjects and SQLite tables, in the parser process; the info-only ZIP listing; column order; the branches of get#Preview with reasonCode. 

Check: Rust tests: a ZIP past 64 MB declared and one past 1,000 entries are listed; a member read is still refused; EML with HTML only; columns in table order; blobs omitted

### A3. html_md for documents (lane A) (mr-moqui)

Files: `crates/moqui-lib/src/html_md.rs`, `crates/moqui-lib/src/html_md_tests.rs`, `crates/moqui-collab/src/markdown.rs (test only)`

Merged runs, one prefix stack for quotes and lists, strike, code not escaped, cells and spans, line-start escapes; then Options and convert_with. 

Check: html_md_tests with today's expectations unchanged; one moqui-collab test that the editor's document keeps the sample's lists, tables, marks and images

### A4. convert#Document for HTML, MD, TXT and EPUB (lane A) (mr-moqui)

Files: `crates/moqui-core/src/document/convert.rs`, `crates/moqui-core/src/document/convert_tests.rs`, `crates/moqui-core/src/document/formats/markup/mod.rs`, `crates/moqui-core/src/document/formats/markup/epub.rs`, `crates/moqui-core/src/document/service.rs`, `crates/moqui-core/src/apart/mod.rs`, `crates/moqui-core/src/resource/malware/services.rs`, `runtime/components/base/framework/service/org/moqui/resource/DocumentServices.xml`, `docs/dev/JS-Framework-Services.md`

The whole contract with limits, picture set, notes and refusals, and the split of an EPUB by chapter. scan#File takes a stream. Lane C can build from here. 

Check: convert_tests; read apart equals read here, pictures included; an over-limit page is refused; scan#File of a stream; one case in DocumentReading.spec

### A5. DOCX; A6. ODT, PPTX and ODP; A7. RTF (lane A, a commit each) (mr-moqui)

Files: `crates/moqui-core/src/document/formats/markup/docx.rs`, `crates/moqui-core/src/document/formats/markup/odf.rs`, `crates/moqui-core/src/document/formats/markup/pptx.rs`, `crates/moqui-core/src/document/formats/markup/rtf.rs`, `crates/moqui-core/src/document/formats/office.rs`, `crates/moqui-core/src/document/formats/rtf.rs`

Styles, numbering, links, notes, tables and pictures as the converter lane lists them. Each format joins the `page` opener's extensions when it lands. Speaker notes are left out and counted, as Assist does. 

Check: one compact fixture test a format, built in code; by hand a few files from Word, LibreOffice and Google Docs

### B1. Pictures in Files (lane B, after 3 and 4) (mr-boss)

Files: `runtime/components/addon/mr-boss/screen/Commons/Files.qvue`, `runtime/components/addon/mr-boss/screen/Commons/Files.xml`

`Mark up` with m-image-markup after the preview closes, saved through the present upload transition as a copy. `Save as PNG` for HEIC, HEIF, TIFF and BMP. 

Check: Files.spec: convertImage of a small BMP; markup by hand on a desktop and a phone width

### B2. Viewers in Files and record files, and the terminal (lane B, after A2) (mr-boss)

Files: `runtime/components/addon/mr-boss/screen/Commons/Files.qvue`, `runtime/components/addon/mr-boss/screen/Commons/Files.xml`, `runtime/components/addon/mr-boss/screen/Commons/FilesTui.xml`, `runtime/components/addon/mr-boss/screen/Shared/RecordFiles.qvue`, `runtime/components/addon/mr-boss/screen/Shared/RecordFiles.xml`, `runtime/components/addon/mr-boss/service/ironstone/shared/RecordFilesServices.xml`

The archive list, and the reason shown where there is no preview. FilesTui gets a file view with text or first rows, advice, openers, Download and an Edit form that keeps typed text on a conflict. 

Check: FilesTui rendered once in tui in a present spec, with a save; no qvt render added

### C1. Pictures in the co-editor (lane C, after 3; needs nothing else) (mr-moqui, mr-boss)

Files: `runtime/components/base/webroot/screen/webroot/js/WebrootVue.qvt.js`, `runtime/components/addon/mr-boss/screen/Commons/Knowledge.qvue`, `runtime/components/addon/mr-boss/screen/Commons/Notes.xml`, `runtime/components/addon/mr-boss/screen/Commons/Notes.qvue`

imageSource and the node view. Notes gets an attachment transition and a file list with m-file-openers. This also fixes pages captured from the web. 

Check: WebrootVue.qvt.coedit.page.js: the address shown is resolved while the document, its HTML and a copied slice keep _attachments/x.png

### C2. Import as a page (lane C, after A4) (mr-moqui, mr-boss)

Files: `runtime/components/base/framework/service/org/moqui/resource/WikiServices.xml`, `runtime/components/base/framework/service/org/moqui/resource/WikiImport.js`, `runtime/components/base/framework/service/org/moqui/resource/WikiPageName.js`, `runtime/components/addon/mr-boss/service/ironstone/commons/KnowledgeServices.xml`, `runtime/components/addon/mr-boss/screen/Commons/PageImport.xml`, `runtime/components/addon/mr-boss/screen/Commons.xml`, `runtime/components/addon/mr-boss/screen/Commons/Knowledge.qvue`, `runtime/components/addon/mr-boss/screen/Commons/Notes.qvue`, `runtime/components/addon/mr-boss/screen/Commons/KnowledgeTui.xml`

cleanName and freePageName (create#Note uses cleanName), save#PageFiles, import#WikiPage and keep#ImportedPage. The right to add pages is checked before any parsing; conversion and scan run outside a transaction. PageImport is in qvt and tui, default My notes, and says who can read the chosen space. `From a file` in New page and in Notes; the `page` opener entry. 

Check: WikiCapture.spec, one feature: an .md with a data: picture becomes a numbered page with its file; a second gets (2); a user who may not add pages is refused before the file is read. The present capture features pass. PageImport rendered once in tui in PagesTui.spec

### C3. A book as a page for each chapter (lane C, last) (mr-moqui, mr-boss)

Files: `runtime/components/base/framework/service/org/moqui/resource/WikiImport.js`, `runtime/components/base/framework/service/org/moqui/resource/WikiServices.xml`, `runtime/components/addon/mr-boss/screen/Commons/PageImport.xml`

A parent page with links and at most 200 chapter pages in sequenceNum order, a transaction each. A failed chapter is logged and named. Notes always get one page. 

Check: one small EPUB in the same WikiCapture feature; a real book by hand, timed

### D1. A workbook alone, and what a file loses (lane D, Rust; may start any time) (mr-moqui, mr-boss)

Files: `crates/moqui-calc/src/service.rs`, `crates/moqui-calc/src/book.rs`, `crates/moqui-calc/src/upload.rs`, `crates/moqui-core/src/workbook.rs`, `crates/moqui-core/src/service/spreadsheet_guard.rs`, `runtime/components/base/framework/service/org/moqui/calc/CalcServices.xml`, `runtime/components/base/tools/screen/Dashboards/CalcGrid.qvue`, `runtime/components/base/tools/screen/Tools/Data/Grid.qvue`, `runtime/components/base/tools/screen/Tools/Etl/Mapping.qvue`, `runtime/components/base/tools/test/CalcGrid.spec.js`, `docs/tools/Database.md`, `docs/security/Attack-Surface-Tools.md`

Drop the refusal for an author. Opened with asValues, leftOut and lost, through the parse process. Pickers and texts without .xls and with .xlsm. The security text goes in the same commit. 

Check: cargo test -p moqui-calc; the `alone` assertion of CalcGrid.spec changed: an author opens, saves and reopens; a reader who does not author is refused

### D2. CSV and TSV (lane D) (mr-moqui)

Files: `crates/moqui-calc/src/delimited.rs`, `crates/moqui-calc/src/delimited_tests.rs`, `crates/moqui-calc/src/book.rs`, `crates/moqui-calc/src/lib.rs`, `crates/moqui-calc/Cargo.toml`

Character set, delimiter, only plain numbers typed, text kept for leading zeros and long ids, refusal past the cell limit. It runs in the parse process. 

Check: delimited_tests only

### D3. Open from a file, Save to Files (lane D, after 2, 3, 4 and D1) (mr-moqui, mr-boss)

Files: `runtime/components/base/tools/template/CalcGrid.js`, `runtime/components/base/tools/screen/Dashboards/CalcGrid.xml`, `runtime/components/base/tools/screen/Dashboards/CalcGrid.qvue`, `runtime/components/base/framework/service/org/moqui/calc/CalcServices.xml`, `crates/moqui-tui/src/components/calc.rs`, `runtime/components/base/tools/screen/Dashboards.xml`, `runtime/components/addon/mr-boss/screen/Insights.xml`

calcOpenFile and calcSaveFile. One dialog: a copy, or a new version for an .xlsx read whole on a versioned drive, with what may be lost, a line when database rows go into the file, and the conflict banner in the same dialog. A beforeunload guard. In the terminal, opening a file and `Save to Files` last in the menu. offer#FileOpener and the calcgrid entries. 

Check: InsightsCalcGrid.spec, one feature: open by fileSource, copy, replace, conflict after another write; another person's file not found. calc_tests: the earlier menu items keep their places

### E1. Calendar, contacts and mail (lane E, after 3) (mr-moqui, mr-boss)

Files: `runtime/components/addon/mr-boss/screen/Commons/Settings/Calendars.xml`, `runtime/components/addon/mr-boss/screen/Commons/Contacts/Import/Source.xml`, `runtime/components/addon/mr-boss/service/ironstone/commons/ContactServices.xml`, `runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/Import.xml`, `runtime/components/base/basic-comms/screen/BasicComms.xml`, `runtime/components/addon/mr-boss/screen/Comms.xml`, `runtime/components/addon/mr-boss/screen/Commons.xml`

The present forms take fileSource. The calendar form is shown on the page when it is given. The mail form lists folders of accounts the user may send from, default Archive, and calls import#EmailMessages with authorization on, since its access check is skipped otherwise. Three entries. 

Check: a drive source case in the present ICS and VCF specs; MailAccounts/Import rendered once in each mode

### E2. Maps (lane E) (mr-moqui)

Files: `runtime/components/base/tools/screen/Maps.xml`, `runtime/components/base/tools/screen/Maps/Browse.xml`, `runtime/components/base/tools/screen/Maps/Browse.qvue`, `runtime/components/base/framework/service/org/moqui/maps/MapOverlays.js`, `runtime/components/base/framework/service/org/moqui/maps/MapServices.xml`, `docs/tools/Maps.md`

Browse with fileSource opens Add overlay with the file chosen. A mail or page file is converted first and only then copied to Maps/overlays. The terminal says that overlays are added in the browser. 

Check: one case in the present overlay spec

### E3. Boards: pictures, .excalidraw and Mermaid (lane E) (mr-moqui, mr-boss)

Files: `runtime/components/base/basic-comms/screen/BasicComms/Boards/Board.xml`, `runtime/components/base/basic-comms/screen/BasicComms/Boards/Board.qvue`, `runtime/components/base/basic-comms/screen/BasicComms/Boards/Board.tui.json`, `runtime/components/base/webroot/screen/webroot/js/WebrootWhiteboard.js`, `runtime/components/addon/mr-boss/screen/Comms.xml`

boardFile, the banner, the My boards list as chooser (with boards the user changed lately added), addPictures, addScene, and a .mmd text in the present Mermaid dialog. Nothing changes before Add. What was left out is counted. The terminal says the file is added in the browser. 

Check: WebrootWhiteboard.spec: addScene twice gives different ids, drops embeds and script links and uploads pictures; by hand with two browsers on one board

### E4. PDF pages to a board (lane E, after A1 because of files.rs) (mr-moqui)

Files: `crates/moqui-core/src/script/host/files.rs`, `crates/moqui-devkit/src/typegen/moqui-host.d.ts`, `docs/dev/JS-Core-API.md`, `runtime/components/base/basic-comms/screen/BasicComms/Boards/Board.qvue`, `runtime/components/base/basic-comms/screen/BasicComms/Boards/Board.xml`

The page argument of makePdfPreview over PdfRenderer::pages. The page field takes `1-3, 5`, at most 20 pages, asked one at a time with progress, inside a frame. 

Check: the present three-page case of moqui-host tests/it/pdf.rs extended; typegen golden

### How to run the lanes (all)

Steps 1 to 4 on master first (2 beside 1, 4 beside 3). Then lanes A to E in worktrees; their files do not overlap, except the one-line entries in Commons.xml, and DocumentServices.xml, which lane A alone owns. Only one agent builds Rust at a time: A1, A2 and A4 go first, then D1, D2 and E4 take turns with A5 to A7. D3 also has a small Rust part, the terminal menu. Order across lanes: C2 after A4, B2 after A2, D3 after D1. HEMP outlines, docs, attack-surface text, LocalizedMessage rows and es/zh in mr-l10n go with the step they belong to. 

Check: focused tests for each commit; each lane merges master before it is reviewed; one full run at the end by one agent
