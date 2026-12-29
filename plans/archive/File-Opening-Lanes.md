# File opening: the lane designs

Working notes behind [File-Opening](File-Opening.md), from reading the code on 2026-12-28; nothing here was run. Where
the two differ, File-Opening decides: it settled the interfaces after these were written.

## A. Converter

SHAPE. One internal Rust service converts a file to Markdown plus image bytes. It writes nothing, so Knowledge, Notes, Files, mail attachments and later chat share it. No host member is added: SpreadsheetServices already takes contentBytes/location and read_document already returns image bytes from Rust, so JS reference, d.ts and typegen golden stay unchanged. No new crate.

PATH TO MARKDOWN: readers emit small HTML, then html_md writes Markdown. EPUB and HTML arrive as HTML anyway, so html_md must become sound for foreign documents whatever we choose; a second writer would repeat its escaping, tables, lists and size limit. The HTML stays in memory inside the parser process. Its vocabulary: h1-h6, p, br, strong, em, s, code, a, img, ul/ol start/li, blockquote, pre, table/tr/th/td with colspan/rowspan, hr. The editor (moqui-collab markdown.rs) accepts exactly these: it has no footnote node, makes an image a block, and allows images in cells.

PROCESS. New apart work "document-markdown" beside "document". Head frame: title, format, markdown or chapters, warnings, image names, types and sizes. Then one frame per image, in order. away.rs shares its failure mapping and CODES between both works. All formats go to the process except MD and TXT. Permit, stop signal and deadline are reused.

html_md. Keep convert() and its present output for desktop capture. Add convert_with(html, Options) with a resolver closure for link and image addresses. Rework the inner model:
- runs of text with marks: neighbours with the same marks merged, edge spaces moved outside, punctuation moved out where ** would not close. Word splits words into runs, giving `**Hel****lo**` today;
- one stack of quotes and list items for the line prefix; indent is the parent marker's width (3 for "1. "), used also for later paragraphs, tables and code in an item;
- s/del/strike as ~~;
- code text not backslash-escaped;
- escapes for a line starting "- ", "+ ", "=" or "1. ", for ~~ and for &name;;
- blocks inside a cell joined by <br> (import only; the editor writes the same), no stray heading or list marks;
- colspan padded, rowspan as empty cells, nested table flattened into its cell;
- hidden elements dropped (import only);
- header/footer/aside kept (import only), nav and forms always dropped.
HTML files use the article only when there is exactly one article or main.

KEPT AND DROPPED
- DOCX. Kept: headings by style name ("heading N", localized ids too), outlineLvl and basedOn; Title; bold, italic, strike; lists via numbering.xml (numId, ilvl, start, continued counts, style numbering); links by r:id and HYPERLINK fields; pictures; tables; foot- and endnotes as [n] with a list at the end; text boxes after their paragraph; insertions; equation text. Dropped: generated table of contents, headers/footers, comments, deletions, hidden text, charts, OLE, EMF/WMF, colours, underline. "1.1" and "(a)" numbering becomes 1., 2. and warns.
- ODT. The same through text:h, text:list with list styles, automatic styles, text:note, draw:image, covered and repeated cells (repeats capped).
- PPTX/ODP. "## title" or "Slide N"; body placeholders as nested bullets, other boxes as paragraphs; tables, pictures. Hidden slides dropped; speaker notes only with includeNotes, as a quote.
- EPUB. Spine order, titles from nav or NCX, package images including <svg><image>. Links between chapters keep only their text.
- RTF. Marks, \outlinelevel, listtext lists, tables, HYPERLINK, PNG/JPEG pictures, footnotes.
- HTML. data: images extracted, http images left as links, relative images dropped and counted.
- MD passes through; front matter becomes a yaml fence and its title is used. TXT is escaped with line breaks kept.

IMAGES. The resolver reads each part once and types it by its bytes. PNG, JPEG, GIF and WebP go as they are. BMP and TIFF go through model_image::render, whose PNG or JPEG is at most 2576 px. The Markdown points at _attachments/<name>, as capture#WikiPage does, and the list fits save#CaptureImages. An SVG file is dropped, since it can carry script. Limits: 200 images, 10 MiB each, 32 MiB in all; one past them loses that image and leaves its alt text.

CUT. Refuse, never partial: a page silently missing its end is lost data. Refused with "limit": input over document-reader@max-bytes (16 MiB), 64 MiB expanded, 1,000 members, 1 MiB of Markdown per page, 4 MiB in all. One bad chapter, slide or image is a warning and the rest continues. With chapters:true an EPUB gives a page per spine item; other formats split at the highest heading level used twice, through markdown::sections.

REPORTING. warnings are {code, count}. noteList has the same as localized sentences for the dialog, and message a localized refusal, so no caller keeps a table.

READER FIXES (all confirmed in code)
1. EPUB: any DOCTYPE makes a chapter "malformed", so ordinary chapters give no text. Accept one without an internal subset in EPUB XML, NCX and OPF included; keep the refusal for Office parts. Look names such as &nbsp; up in html5ever::data::NAMED_ENTITIES, not quick-xml's escape-html feature, which would change every XML parse.
2. EPUB: <s> adds a space (the rule meant for text:s); and any META-INF/encryption.xml refuses the book, though it is also written for obfuscated fonts. Refuse only for other algorithms.
3. RTF: \lquote, \rquote, \ldblquote, \rdblquote and \bullet vanish; header, footer and footnote groups run into the body. One tokenizer serves the text reader and the converter.
4. DOCX/PPTX: w:tab inside w:tabs (and a:tabLst) pushes tabs; skip those containers.
5. ODT: text:s ignores text:c.
6. "encrypted" is missing from CODES, so a protected file reads as "malformed" when read apart. Also answer it for an OLE file named docx/xlsx/pptx that holds EncryptedPackage.

CACHE. Add document::TEXT_VERSION to the key files_extract_text builds for office_text names. That one line covers the preview (document-v2-preview-4000), both text-v3-100000 keys and other callers, and does not extract PDFs and workbooks again. Search changes for a file when its drive is next indexed.

### Interfaces

- SERVICE org.moqui.resource.DocumentServices.convert#Document (type=rust, location moqui_core::document::convert::convert_document, authz-action=view, allow-remote=false, read-only=true, transaction=ignore). In: fileName* (String), contentType (String), contentBytes (byte[]) or location (String; the caller has checked access), chapters (Boolean, default false), includeNotes (Boolean, default false).
- SERVICE out: title (Title paragraph, else a leading first heading, else package metadata, else the file's base name), format, markdown (whole document, when chapters is false), chapterList [{title, markdown, filenameList}] (only with chapters=true), imageList [{filename, contentType, bytes}], warnings [{code, count}], noteList [localized String], reasonCode, message (localized advice, with reasonCode only). A refusal is an answer, not an error.
- reasonCode values: busy, timeout, canceled, limit, malformed, encrypted, unsupportedFormat, featureOff, unavailable. DOC/PPT/XLS/MSG give unsupportedFormat, and message names the format to export to.
- warning codes: headersFooters, comments, trackedChanges, hiddenContent, hiddenSlides, speakerNotes, drawings (charts, SmartArt, OLE, EMF/WMF, SVG), equations, imagesMissing, imagesTooMany, numberingSimplified, headingNumbers, mergedCells, internalLinks, partsUnread, codePage, charactersLost
- Image contract: Markdown has ![alt](_attachments/<filename>); filename is lower-case [a-z0-9._-], unique in the result, its extension from the bytes. imageList items go as they are to WikiServices.save#CaptureImages keptImages [{filename, bytes}] once the page exists; with chapters each page takes the images of its filenameList.
- Caller contract: call it with no transaction in place (it may take 30 s), then MalwareScan.js answers([{content, fileName}], place) over the images, then begin the transaction that writes. An image refused by the scan is replaced by its alt text.
- Accepted names: docx, odt, epub, html, htm, rtf, pptx, odp, md, markdown, txt. Rust: pub fn document::convertible(extension: &str) -> bool; menu lists in JS repeat these extensions.
- RUST moqui_lib::html_md: pub fn convert_with(html: &str, options: Options<'_>) -> Option<Converted>; pub struct Options<'a> { pub pick: Pick, pub most: usize, pub document: bool, pub resolve: &'a dyn Fn(&str, Target) -> Option<String> }; pub enum Target { Link, Image }. convert(html, &Url, Pick, most) keeps its signature and calls it.
- RUST moqui_core::document::convert (new): pub(crate) const APART: &str = "document-markdown"; pub(crate) fn convert_apart(args: &Json, file: &[u8], out: &mut Frames<'_>) -> io::Result<()>; pub(crate) fn convert(name: &str, mime: &str, bytes: &[u8], options: Options, stop: PdfStop) -> Result<Converted>; struct Converted { title, format, chapters: Vec<Chapter>, images: Vec<Image>, warnings: Vec<(&'static str, usize)> }
- RUST moqui_core::document::TEXT_VERSION: u32, part of the extractText cache key for office_text names; raise it whenever a reader's text changes. ec.resource.extractText keeps its signature.
- RUST formats/office.rs: struct Relation { id, kind, target, external: bool }; fn relations(zip, source, doc) -> Result<Vec<Relation>>; relationships() becomes a filter over it, still internal only.

### Files

- crates/moqui-lib/src/html_md.rs: runs with marks, prefix stack, strike, code, cells and spans, escapes; Options, Target and convert_with. If it passes its seam, move the table and run writer to a submodule
- crates/moqui-lib/src/html_md_tests.rs: table rows for each new rule; the present expectations stay
- crates/moqui-core/src/document/convert.rs (new): service function, dispatch, HTML/MD/TXT decoding, limits, image set, chapter split, apart side
- crates/moqui-core/src/document/convert_tests.rs (new)
- crates/moqui-core/src/document/formats/markup/{mod,docx,odf,pptx,epub,rtf}.rs (new): mod.rs has the small HTML builder (escape, open lists, notes, warning counts); each other file is one format, streaming on quick-xml
- crates/moqui-core/src/document/formats/office.rs: relations(), DOCTYPE and entity rule for EPUB, tabs and tabLst skipped, text:s count for odt/odp only, encryption.xml algorithms, block text trimmed; attrs/xml/tags/resolve/ordered visible to markup
- crates/moqui-core/src/document/formats/rtf.rs: a tokenizer the text reader and the markup reader share; quote and bullet words; header, footer and footnote destinations omitted from text
- crates/moqui-core/src/document/formats/tests.rs: the reader defects
- crates/moqui-core/src/document/away.rs: encrypted in CODES; failure mapping shared by both works
- crates/moqui-core/src/document/readers.rs: kind_of answers encrypted for an OLE file with an OOXML name holding EncryptedPackage
- crates/moqui-core/src/document/mod.rs and service.rs: module, TEXT_VERSION, convertible(), registration
- crates/moqui-core/src/apart/mod.rs: work_of knows the new work
- crates/moqui-core/src/script/host/files.rs: TEXT_VERSION in the key at files_extract_text (office_text only)
- crates/moqui-core/src/service/rust_services_tests.rs: check whether its list of locations needs the new one
- runtime/components/base/framework/service/org/moqui/resource/DocumentServices.xml: convert#Document
- runtime/components/base/framework/data/CommonL10nData.xml (or the framework's message file chosen by the l10n lane): LocalizedMessage for the notes and refusals
- docs/dev/JS-Framework-Services.md (DocumentServices: the service, kept and dropped table, limits), docs/dev/JS-Core-API.md (extractText cache line), docs/security/Attack-Surface-Files.md (the new work in the parser process, no SVG, images scanned by the caller)
- The HEMP outline that covers page import: a tag and link for convert#Document, in the lane that writes the import service

### Steps

- 1. Reader defects with TEXT_VERSION and the extractText key: EPUB DOCTYPE, entities, <s> and font obfuscation; RTF words and destinations (still in the text reader); DOCX/PPTX tab stops; ODT space count; encrypted in CODES and for OLE-wrapped OOXML. Useful alone: previews, search and Assist improve.
- 2. html_md: runs, prefix stack, strike, code, cells, spans and escapes behind the present convert(); then Options and convert_with. Desktop capture gains the fixes; its chrome rule is unchanged.
- 3. convert.rs with the service, apart work, limits, image set, warnings and texts, for HTML, MD, TXT and EPUB (least new parsing). The UI lanes can build on the full contract from here.
- 4. DOCX: relations(), styles.xml, numbering.xml, fields, notes, tables, pictures, text boxes.
- 5. ODT, then PPTX and ODP.
- 6. RTF: the shared tokenizer, then the markup reader.
- 7. Docs and the kept/dropped table; a check by hand on a few LibreOffice, Word and Google Docs exports.

### Tests

- Rust unit tests carry this lane; no client spec and no page render. Office fixtures are built in code with the package() helper of formats/tests.rs, not kept as binaries.
- html_md_tests: split bold runs join; nested list under '1. ' and '10. '; second paragraph, table and code in an item; strike; code not escaped; two paragraphs in a cell; nested table; colspan and rowspan; '1. text' and '- text' paragraphs stay text; hidden elements; header kept for a document and dropped for capture; the present cases unchanged.
- moqui-collab: a table test that seeds and renders the converter's sample Markdown and gets the same lists, tables, marks and images back, to prove the editor accepts it (html_md is reachable there through moqui-lib).
- formats/tests: EPUB chapter with DOCTYPE and &nbsp;; internal subset still refused; DOCX DTD still refused; encryption.xml with only font obfuscation reads, with another algorithm answers encrypted; RTF quotes and header/footnote groups; w:tabs gives no tabs; text:s text:c=3.
- convert_tests, one compact file per format: DOCX with a localized heading style id, a list continued after a paragraph, a numbered list in a bullet, external link, HYPERLINK field, gridSpan and vMerge, footnote, picture, deletion; ODT list, note and repeated cells; PPTX title order, hidden slide, notes on and off; EPUB titles, image path resolved from the chapter, bad chapter counted; RTF table and picture.
- Limits: Markdown past the page limit is refused with 'limit', not cut; image 201 and a WMF are counted and their alt text stays; chapter split of a DOCX.
- Read apart equals read here: extend the pattern of a_document_read_apart_is_the_one_read_here to the converter with images, and to a protected zip (today it differs: encrypted against malformed).
- files.rs: a kept text under the old key is not used after TEXT_VERSION changes; PDF and workbook keys are unchanged.
- One case added to the existing DocumentReading.spec.js: convert#Document of an RTF by contentBytes, and a .doc refused with a message. Run that spec alone.
- Focused commands only: cargo test -p moqui-lib html_md, cargo test -p moqui-core document and apart, cargo test -p moqui-collab markdown, ./moq test framework --spec DocumentReading.

### Risks

- The html_md rework also changes desktop web capture. Its present tests pin the output; the changes there are fixes only.
- Automatic numbers (contracts with 1.1 or (a), numbered headings) are simplified, so cross-references in the text may no longer match. It is reported, but a person may overlook it. Writing computed heading numbers from lvlText would be a later addition.
- GFM tables have no spans and always a header row: a merged or headerless table changes shape. A one-cell layout table becomes a one-cell table.
- <br> in a cell shows as its literal text in the co-editor, as it already does for the editor's own two-paragraph cells. The read view shows a line break.
- Images as bytes in a service answer: up to 32 MiB goes through the server and the script engine once per import. The document reader's places (2 per user, 4 in all) bound it.
- A caller that begins a transaction before converting holds a connection for up to 30 s.
- 16 MiB of input refuses picture-heavy books and decks. Raising document-reader@max-bytes does not help, as code caps it at 16 MiB.
- Imported text can hold instructions aimed at Assist. Hidden content is dropped as the readers do; visible text is ordinary page text.
- ~~strike~~ shows in BOSS (Marked) but as plain tildes where the server renders the page, since markdown.rs enables tables only. This gap already exists for pages written in the editor.
- Search documents of existing EPUB and RTF files keep the old text until their drive is indexed again.
- RTF from old programs with code pages other than 1252 still reads some letters wrongly; the existing warning is passed on as codePage.

### Unverified

- Nothing was built or run. The html_md faults are read from the code, not reproduced.
- That ordinary EPUB chapters carry a DOCTYPE is general knowledge; I did not open any of the user's own files to confirm.
- Font obfuscation algorithm names (http://www.idpf.org/2008/embedding and http://ns.adobe.com/pdf/enc#RC) are from memory; check them against a real book in step 1.
- Whether LibreOffice writes \outlinelevel in RTF paragraphs. If not, the RTF stylesheet's 'heading N' names are needed too.
- Whether the script engine has a heap cap that 32 MiB of image bytes could reach; I found a cap only for standalone runtimes.
- Whether the co-editor shows a relative _attachments/ image while editing; the read view does.
- Whether update#WikiPage or the co-editor has a practical size limit under 1 MiB for one page.
- Whether an unknown EncryptedPackage search over the raw OLE bytes is reliable for every Office version (the name is UTF-16 in the directory).
- How much of the shared image slot (image-max-concurrent) matters for a file with many TIFFs in the parser process.
- Whether rust_services_tests.rs needs the new location in its list, and which LocalizedMessage file the framework prefers for these texts.
## Shared base: menu, source and text

**(a) Resolver.** Split `DocumentSources.js` into the source readers and the Assist rules on top.
- `open(source)` keeps `eligible()`, the bar on records, mirror, remote and server-folder drives, and the agent-hidden-room rule. Assist behaviour does not change.
- New `openFile(source, options)` serves ordinary openers. It takes three kinds only: `drive`, `mail`, and `wiki` with an `attachment`. It keeps the strict per-kind key lists.
- Each kind asks the check the download already asks:
  - drive: `FileServices.get#ResourceInfo`, which calls `get#DriveAccess` and so covers records drives, shares and trash
  - mail: the BasicComms/Comms grant, then `InboxServices.run#Operation get#MessageAttachment`
  - wiki: `get#WikiPageAccess`, then `get#WikiPageAttachment`
- It is exposed as `DocumentSourceServices.open#FileSource`: signed-in user, `allow-remote="false"`, view, read only. Only a screen transition or service of a target calls it.
- The default cap is `document-reader@max-bytes` (16 MB). A caller may ask for up to 32 MB (CalcGrid's current limit), so `bytesOf` must read in 8 MiB windows in a loop.
- One refusal text covers missing and forbidden files; another covers too large.
- For a current drive file it also answers `digest` (taken before the bytes) and `canWrite`, which "Save to Files" needs for its stale-write check.

**(b) Where the list lives.** A new `file-opener` child of the existing `<shell-providers>`, beside `response-action`.
- Every app root already contributes there. Links are permission-checked, labels localized, entries merged by `screen-extend`, and the list reaches the browser in `shellData` and server screens through `sri.getShellProviders(kind)`.
- I rejected two alternatives:
  - `ext-action` belongs to one screen. Each target would be declared again in Files, Mail and Knowledge, with relative paths that break where Knowledge is mounted deeper (Projects, Marketing, Customer Service).
  - A JavaScript list would put BOSS paths in webroot, without permission checks.
- Attributes: `name`, `label`, `icon`, `screen`, `extensions`, optional `sources`, `target` (page or dialog), `permission`, `condition-service`, `sequence`.
- `condition-service` reuses the `offer#QuickCreate` contract. CalcGrid needs it because authoring is an artifact grant, not a `UserPermission`.
- The same `name` from two apps (Insights and dashboards both have CalcGrid) shows once, the current app's first.
- Declarations:
  - Insights and Dashboards: CalcGrid
  - Commons: Knowledge page, Note, Contacts, Calendar
  - Comms and BasicComms: board, mail import
  - Maps: overlay

**Reaching the target.** The target opens with one query parameter, `fileSource`: the typed source keys as JSON.
- One parameter is needed because `wikiPageId`, `path` and `drive` already mean something on target screens.
- Nothing in the link is trusted. The target's own transition calls `open#FileSource` as the user.
- **A link only prefills.** A scratch CalcGrid room may open from it, but anything saved needs a press, posted with the session token.
- Hiding an opener is display only; the target checks again.

**(c) Shared client.** `moqui.files` and `m-file-openers`, added to `WebrootExt.js`, which the desktop shell already loads.
- Files adds the openers to `rowActions` and to its preview toolbar.
- Mail and Knowledge get one "Open in" button per attachment, shown only when something applies.
- A dialog target uses the shell's existing create dialog. The Files preview closes first, so no dialog opens another.
- Record files can use it once `openFile` knows their kind. Encrypted chat files stay out, as only the browser can read them.

**(d) One file-kind rule.** `FileKinds.js` replaces the five copies, using the FileServices variant that includes xlsm, xlsb and epub.
- `fileType` keeps its meaning: it drives the search filter and what is indexed, so `.py` stays `other`.
- A separate `isEditableText` flag comes from a new host member, `ec.resource.isEditableTextFilename`: a text content type, or an extension in one Rust list, `TEXT_EXTENSIONS`.
- The Assist reader's text arm and `extractText`'s plain branch use the same list. `content_type_for_name` is untouched, and indexing is unchanged because the index filters by `fileType` first.
- List: md markdown txt log csv tsv json jsonl ndjson xml yaml yml toml ini conf properties sql html htm css js mjs ts vue qvue rs py java sh groovy gradle adoc rst ics vcf edi x12 edifact itrade geojson gpx kml mmd mermaid srt vtt diff patch.
- `eml` and `mbox` are left out: an edit breaks signatures, and they get a viewer.
- The UTF-8 and 2 MB rules stay in `get#ItemText`.

**(e) Editor.**
- Markdown keeps its preview editor, and `.txt`/`.log` keep the wrapping text area. Everything else uses `m-text-area editor-type="code"` with a new `file-name` prop.
- Load the code editor when the type changes, not only at creation, because a new file's name can change.
- CSV, TSV and SVG say "Edit as text". CSV and TSV also show "Open in CalcGrid".
- **Line ends:** browser editors drop `\r`, and ICS, VCF and EDI need CRLF. `get#ItemText` answers `crlf`, and `create#TextFile` puts it back.
- Previews cover the new text types; text holding a NUL shows no preview.
- **SVG:** the server makes no usable thumbnail (inferred), and inline serving stays refused because it could run script. Files reads it through the `text` transition and shows it as a `data:` image, which the page policy allows. In lists it shows its icon.

**(f) Refused formats.** `get#Preview` answers `advice` for doc, ppt, xls and msg, such as "Save it as DOCX or ODT to read or import it here". The preview shows it above Download, and no opener lists these extensions.

**(g) Terminal.** `FilesTui` takes `file`: preview text or first rows, advice, Download, an Edit form (text area, version note, hidden digest), and the openers as links. A conflict keeps the typed text and says who changed what is not known, only that it changed. `MessageDetail` and `KnowledgeTui` list openers under each attachment. A dialog target opens there as a page, so every target must also work standalone.

### Interfaces

- service org.moqui.resource.DocumentSourceServices.open#FileSource (allow-remote=false, read-only, authz-action=view, transaction=ignore): in fileSource (JSON text, allow-html any), maxBytes Integer (default resource-facade/document-reader@max-bytes, at most 33554432), infoOnly Boolean=false, asLocation Boolean=false (server callers only, for a large mbox); out fileName, contentType, size, contentBytes, location (only with asLocation), versionName, digest, canWrite, reasonCode (unavailable|limit). Adds a localized error on refusal.
- fileSource JSON, all values strings: {kind:'drive',driveId,path,versionName?} | {kind:'mail',store,attachmentId} | {kind:'wiki',wikiPageId,attachment}
- DocumentSources.js exports {open, openFile(source, {maxBytes, infoOnly, asLocation}), findFiles, mailAttachments}; open keeps its present contract
- URL contract of every opener target: screen parameter fileSource; works as a dialog body and as a page of its own, in qvt/qvue and tui; a GET never writes, a save is a post
- shell-providers element: <file-opener name label icon screen extensions="xlsx,xlsm" sources="drive,mail,wiki" target="page|dialog" permission condition-service sequence/>; merge key in a screen-extend is name; screen is a path under the apps root
- condition-service of a file-opener implements org.moqui.ui.ShellServices.offer#QuickCreate: in kind = the opener's name, out offer Boolean. CalcGrid lane supplies one answering canAuthor of get#CalcProfiles
- shellData.apps[].providers.fileOpeners: [{name, label, icon, url, extensions:[lowercase], sources:[], target, sequence}]; sri.getShellProviders('fileOpeners') gives the same; new PROVIDER_KINDS entry fileOpeners
- moqui.files.openers(source, fileName) -> [opener] (current app first, one per name, by sequence); moqui.files.open(opener, source) (page: shell setUrl; dialog: the shell's create dialog)
- component m-file-openers: props source Object, name String, as 'items'|'button' (default button, renders nothing with no openers); emits open(opener) before it opens, so a host closes its own dialog
- component://framework/service/org/moqui/resource/FileKinds.js: kindOf(name, isDirectory) -> {fileType, icon, isEditableText}; adviceFor(name) -> localized text or null
- component://framework/service/org/moqui/resource/FileOpeners.js: openersFor(source, fileName) for terminal screens, over sri.getShellProviders
- host member ec.resource.isEditableTextFilename(filename): boolean
- Rust moqui_lib::resource::{TEXT_EXTENSIONS: &[&str], is_editable_text_name(filename: &str) -> bool}
- rows of FileServices.list#Folder, find#Resources, DriveServices.find#FileRows and the item of get#ItemDetail gain isEditableText; get#ResourceInfo resource.isText follows isEditableTextFilename
- FileServices.get#Preview gains out advice; the Files.xml preview transition passes it
- DriveServices.get#ItemText gains out crlf Boolean; DriveServices.create#TextFile gains in crlf Boolean; transitions text and saveText pass them
- removed: ironstone.commons.DriveServices.get#FileType, org.moqui.comms.FilePickerServices.get#FileType
- m-text-area gains prop fileName (file-name), used by editor-type code

### Files

- crates/moqui-lib/src/resource.rs, resource_tests.rs: TEXT_EXTENSIONS, is_editable_text_name
- crates/moqui-core/src/script/host/tools.rs, crates/moqui-core/src/script/preview.rs: isEditableTextFilename beside isTextFilename
- crates/moqui-core/src/script/host/files.rs: extractText's plain-text branch accepts an editable text name
- crates/moqui-core/src/document/readers.rs: the text arm uses TEXT_EXTENSIONS
- crates/moqui-core/src/screen/shell.rs, screen/tests/shell.rs, screen/definition_tests.rs: file-opener struct, parse, provider_key, JSON, PROVIDER_KINDS; offered() generalized to take the service and name
- runtime/components/base/framework/xsd/mr-xml-screen.xsd: file-opener element
- crates/moqui-devkit/src/typegen/moqui-host.d.ts and the typegen golden
- runtime/components/base/framework/service/org/moqui/resource/DocumentSources.js, DocumentSourceServices.xml: openFile, open#FileSource, windowed reads
- runtime/components/base/framework/service/org/moqui/resource/FileKinds.js, FileOpeners.js: new
- runtime/components/base/framework/service/org/moqui/resource/FileServices.xml: three inline type rules replaced, isEditableText on rows, get#ResourceInfo isText, get#Preview text types, NUL check and advice
- runtime/components/base/basic-comms/service/org/moqui/comms/FilePickerServices.xml: uses FileKinds.js, get#FileType removed
- runtime/components/addon/mr-boss/service/ironstone/commons/DriveServices.xml: uses FileKinds.js, get#FileType removed, crlf, isEditableText
- runtime/components/base/webroot/screen/webroot/js/WebrootExt.js: moqui.files, m-file-openers
- runtime/components/base/webroot/screen/webroot/js/WebrootVue.qvt.js: m-text-area file-name prop and late load of the code editor
- runtime/components/base/webroot/screen/webroot/js/WebrootVue.qvt.render.js: regenerated
- runtime/components/addon/mr-boss/screen/Commons/Files.qvue, Files.xml, FilesTui.xml: openers, editor, SVG, advice, terminal file view and edit
- runtime/components/base/basic-comms/screen/BasicComms/Inbox/Mail.qvue, MessageDetail.xml: Open in per attachment
- runtime/components/addon/mr-boss/screen/Commons/Knowledge.qvue, KnowledgeTui.xml: Open in per attachment
- crates/moqui-desktop bundled-screens.js: regenerated, as Mail.qvue is in it
- app roots, each entry added by the lane that builds the target: mr-boss/screen/{Commons,Insights,Comms}.xml, basic-comms/screen/BasicComms.xml, tools/screen/{Dashboards,Maps}.xml
- docs: docs/ui/Qvt-Client.md (shell providers, m-file-openers), docs/dev/JS-Core-API.md, docs/dev/JS-Framework-Services.md, mr-boss/docs/screen/commons/Files-Drives.md, docs/security/Attack-Surface-Files.md
- hemp: mr-boss outlines FileBrowser and KnowledgePages, basic-comms outline Inbox, framework story FilesAndPages
- LocalizedMessage rows, es and zh in mr-l10n

### Steps

- 1. One file-kind rule: the Rust text list, the host member with its docs and typegen, FileKinds.js in place of the five copies, isEditableText on rows, wider text previews, advice for doc, ppt, xls and msg. Useful alone: the details pane also stops calling xlsm, xlsb and epub 'other'.
- 2. Files editor: canEditText by the flag, code editor for non-Markdown, 'Edit as text' for csv, tsv and svg, SVG preview, CRLF kept.
- 3. Resolver: openFile and open#FileSource. The Assist path keeps its answers and its specs unchanged. Target lanes can start here.
- 4. The file-opener shell provider (Rust, XSD, docs) with moqui.files and m-file-openers. No entries yet, so nothing shows.
- 5. Hosts: Files row menu and preview, Mail attachments, Knowledge attachments; regenerate the precompiled templates and the bundled screens.
- 6. Each target lane adds its file-opener entry with its target screen: CalcGrid, Knowledge page and Note, Calendar, Contacts, mail import, Maps, boards.
- 7. Terminal: FilesTui file view, edit and openers; MessageDetail and KnowledgeTui openers.
- 8. Hemp outlines and translations, each with the step it belongs to; focused tests only per commit.

### Tests

- Rust, moqui-lib resource_tests: is_editable_text_name for csv, svg, ics, tsv, sql, py, qvue, upper case; false for docx, xls, eml, png and a name with no extension; content_type_for_name still gives None for ics, sql and tsv.
- Rust, moqui-core readers: each extension in TEXT_EXTENSIONS that has no reader of its own is read as text; binary bytes under a text name are still refused.
- Rust, extractText: a .sql file gives its text, an unknown extension still gives an empty string.
- Rust, screen/tests/shell.rs: a file-opener is offered with its link, extensions and sources; one whose screen the user may not view, whose permission is lacking, or whose condition service answers false or fails is left out alone.
- Rust, definition_tests: a screen-extend replaces a file-opener by name.
- Existing framework DocumentSources.spec.js, assertions added to the first feature: open#FileSource reads the same drive file for a user without AgentUse, while open#DocumentSource still refuses; extra keys, '..', .trash and '#' paths and other kinds are refused; digest and canWrite are given.
- Acceptance DocumentSourceAccess.spec.js, one case added and run alone: another user's drive file, mail attachment and restricted page's attachment give the same answer as a missing one.
- Existing mr-boss Files.spec.js, assertions added to present features: isEditableText on the csv row, xlsx type in the detail, a CRLF text saved with its line ends.
- Existing client FilesLayout.spec.js and FollowedScreens.spec.js: their made-up rows need isEditableText: true.
- Webroot page spec WebrootVue.qvt.page.js: moqui.files.openers filters by extension and source and shows one per name.
- Goldens: typegen, call and m-* component renders, bundled_screens_are_precompiled.

### Risks

- The largest security point is the split of DocumentSources.js: an Assist-only rule lost from open() would widen what Assist reads (records drives, agent-hidden rooms). Keep those rules in open() and leave its specs unchanged.
- An ordinary opener reaches more than Assist: records drives and pages of agent-hidden rooms the user may already download from. This is intended, but a copy made from a record file into Knowledge then has the page's access. Import dialogs should name the space's audience.
- A crafted link can open a target prefilled with a file of the user's. Safe only while no target writes on GET; every target lane must keep to this.
- File ids and drive paths appear in the URL and so in access logs and browser history, as Files' own links do today.
- A condition-service runs on every shell page load; CalcGrid's must stay cheap.
- Editable extensions can name binary files (.ts video). The UTF-8 check refuses the edit, and the NUL check hides the preview.
- Extensions decide the menu, so an attachment with no extension offers nothing even when its media type is known.
- Removing the two get#FileType services breaks any outside caller; none was found in the components here.
- Mail.qvue, Files.qvue and Knowledge.qvue are touched by several lanes. Land step 5 once and let the other lanes add only file-opener entries.
- The client regression budgets for webroot (78 s) and framework (8 s) are close to full, so add assertions to existing renders, not new ones.

### Unverified

- Nothing was run: SVG thumbnails failing on the server, the data: SVG in the preview, and the code editor inside the Files dialog on a phone are from reading.
- That a CodeMirror or textarea edit drops CRLF on the whole save path; inferred from the note in get#TextDiff and how these editors join lines.
- Whether the opener's mail check answers the same when the calling screen is in Insights or Commons, not Comms. The code asks the user's own grant (isPermittedOwn), as Assist does, so it should.
- Whether getShellProviders gives usable /qapps links inside the FilesTui container; mr-three and QvtConfig.js use it on the server, and MessageDetail already links /qapps URLs in the terminal.
- The golden command that rewrites WebrootVue.qvt.render.js; I confirmed those for the bundled screens, call components and typegen only.
- The list of callers of the two get#FileType services outside runtime/components (mobile or other clones).
- Whether outside code reads get#ResourceInfo's isText expecting a content type; in the components only DriveServices and the Files details pane were found.
## D. CalcGrid

1. SOURCE. A document reaches CalcGrid by URL: `<CalcGrid>?fileKind=drive&driveId&path`, `mail&store&attachmentId`, `wiki&wikiPageId&attachment`, or `new&driveId&path=<folder>`. The page posts these to a new `calcOpenFile`, which calls `open#CalcFile`. That service reads the bytes as the user through the shared reader (an interface owned by the shared-opener lane) and calls `open#CalcDocument` with `workbookBytes`. Reason: the bytes route already exists, and `workbookLocation` reaches Tools places only, so it stays refused under a profile. No location ever comes from the browser. One screen serves both BOSS Insights and Tools' Dashboards.

2. THE RULE. In service.rs drop only the `sheet.is_none()` refusal; `may_author()` stays, with a clearer text. I checked what else might assume a data sheet:
- Scope fingerprint, save, refresh, room sharing, revert and export all work over an empty sheet list, because a blank document already does that under a profile.
- `upload::open` checks names against an empty list.
- The 8 MB stored-form limit applies to a file alone only at Save document. Save to Files has no such limit.
- Reauthentication at export applies to Tools access only. Skip it when the room has no data sheet.
- What does change is security text and one spec assertion (`alone.errors`).

3. CSV/TSV. Contrary to the brief, no reader detects a delimiter or charset today: the document reader uses a comma for csv, a tab for tsv, and lossy UTF-8. Add `crates/moqui-calc/src/delimited.rs`, called inside `workbook_model_here`, so it runs in the `calcgrid` parse process with its slot, time and memory limits.
- Route: by extension (.csv, .tsv, .tab), never for bytes starting `PK` or the OLE mark. NUL bytes that are not UTF-16 are refused.
- Charset: BOM (UTF-8/16), else UTF-8, else Windows-1252, reusing `moqui_lib::pim::line::decode_charset`.
- Delimiter: a `sep=` line; a tab for .tsv; otherwise the one of comma, semicolon, tab or pipe whose first 20 records agree best, a comma on a tie.
- Types: a cell is a number only when it is plain (`-?(0|[1-9]\d*)(\.\d+)?`, at most 15 digits), with a number format keeping its decimals (1.50 stays 1.50). A column holding any leading-zero or longer digit string stays all text. Dates, TRUE, percents, currency and decimal commas stay text. Formula-like text stays text (`WorkbookWriter::text` quotes it).
- Limits: 32 MB, 1,048,576 rows, 16,384 columns, 2 million cells. Past one it is refused, never cut, since a saved copy would silently lose rows.
- `csv` is already a workspace crate; no new one.

4. ORIGIN. The room holds `origin: Option<Json>`: {kind, driveId, path, digest, asValues, leftOut, lost}. It is a hint, never authority: each save checks the drive again.
- Digest: `digestBytes` of the bytes opened, so no race with a second read.
- Reload: opening the same file with the same digest rejoins the caller's own scratch room (a key kept in `Held`), so a browser reload or terminal redraw does not lose edits.
- Definition: `write_document` stores `body.origin`; opening reads it back.
- Moving: in a scratch room a saved copy becomes the origin, so the next save is a new version of our own file with nothing to lose. In a saved document only a replace updates the digest; one person's copy must not redirect the others.

5. SAVE TO FILES. A toolbar button for anyone who can export opens one dialog, filled by `get#CalcFileOptions`.
- Default: an .xlsx copy beside the original (`keepBoth`); My files when the origin is mail, wiki or none, or the folder is not writable. The name is editable. No folder picker this round.
- "New version of <name>" only when the origin is an .xlsx the engine read whole (not opened as values, no sheet left out), the drive is versioned and the user may write. xlsm, xlsb, ods and csv get a copy.
- Loss list, always shown before a replace: the engine's own notes on drawings (`open_xlsx_checked` discards them today) plus what the guard's existing pass over the parts sees: macros, pivot tables, cell comments, tables as objects, external links, form controls, data validation, sheet protection, page setup.
- With data sheets, the dialog says their rows go into the file for everyone who can open it.
- Stale file: `upload#Resource` gains `expectedDigest` (one file, `replace` only) and answers `conflict` as `save#Text` does. The same dialog shows a banner: Save a copy, or Save anyway with `currentDigest`.

6. UI. Pickers: CalcGrid `.xlsx,.xlsm,.xlsb,.ods,.csv,.tsv`; Tools Grid adds .xlsm/.xlsb; Grid and ETL Mapping drop .xls. New dialog's Open is enabled for a file alone. Grid's "Open as a workbook" also takes csv/tsv. Add a `beforeunload` guard for unsaved scratch edits; leaving the page keeps an edited file room until it is idle. After Save document the URL becomes `?definitionId=`.
Terminal: the same parameters open the sheet, and "Save to Files" is appended last to the component's menu (items are chosen by index), making a copy.

7. ACCESS. The shared menu asks `CalcGrid.js` `fileScreen()`: Insights/CalcGrid when the user authors, holds a profile and may open Insights; else Dashboards/CalcGrid for Tools access; else null, and the item is not offered (preview and Download remain). A typed URL gives the existing "not set up for you" text or the author refusal.
In BOSS today only the Sales, Accounting and Marketing administrators who are also Insights users qualify. If Commons users should, that is seed data (a profile offering no entity, plus CALC_GRID_AUTHOR) and a mount outside Insights: a question for the user.

8. NEW SPREADSHEET is cheap: Files > New opens `fileKind=new` with the folder, a blank sheet whose Save to Files writes there. No stub file is left behind.

### Interfaces

- URL (other lanes link to it): <CalcGrid screen>?fileKind=drive&driveId=&path= | fileKind=mail&store=&attachmentId= | fileKind=wiki&wikiPageId=&attachment= | fileKind=new&driveId=&path=<folder>
- component://tools/template/CalcGrid.js fileScreen() -> string|null: the CalcGrid URL this user may open a file in, or null (the menu item is left out)
- CalcGrid file extensions for the shared opener list: xlsx, xlsm, xlsb, ods, csv, tsv (xls is refused with advice)
- NEEDED from the shared-opener lane (proposed name): org.moqui.resource.DocumentSourceServices.read#UserDocument (allow-remote=false) {source: Map with kind drive|mail|wiki and that kind's keys, maxBytes: Long} -> {fileName, contentType, contentBytes, digest, reasonCode}; per-source access checks as in DocumentSources.js, without eligible(), records and mirror drives allowed through get#DriveAccess, 32 MB possible
- org.moqui.calc.CalcServices.open#CalcFile {source: Map, title, profileId} -> as open#CalcDocument, plus fileName (inline JS)
- org.moqui.calc.CalcServices.get#CalcFileOptions {roomId, profileId} -> {name, beside: {driveId, folder, label}|null, personal: {driveId, label}|null, replace: {name}|null, replaceReason, lost: List, hasData: Boolean} (inline JS)
- org.moqui.calc.CalcServices.save#CalcFile {roomId, profileId, mode: copy|replace, place: beside|personal, name, versionNote, expectedDigest (only for Save anyway)} -> {driveId, path, fileName, versionName, conflict, gone, currentDigest} (inline JS over export#CalcDocument and upload#Resource)
- org.moqui.calc.CalcServices.get#CalcOrigin {roomId, profileId} -> {origin: Map} and set#CalcOrigin {roomId, profileId, origin: Map} (Rust, allow-remote=false; set is an author's under a profile)
- org.moqui.calc.CalcServices.open#CalcDocument: new in-parameter origin: Map; workbookBytes alone allowed under a profile to a holder of update on org.moqui.calc.document
- org.moqui.resource.FileServices.upload#Resource: new in-parameter expectedDigest (one file, conflictPolicy replace); new out-parameters conflict: Boolean, gone: Boolean, currentDigest
- Transitions of Dashboards/CalcGrid.xml: calcOpenFile (post), calcFileOptions (get), calcSaveFile (post)
- Rust: moqui_calc::book::workbook_model(bytes, name) -> Result<Opened, Error>; struct Opened { model, left_out: Vec<String>, lost: Vec<String>, as_values: bool }
- Rust: moqui_calc::delimited::model(bytes: &[u8], name: &str) -> Result<Model<'static>, Error>; delimited::is_delimited(name: &str, bytes: &[u8]) -> bool
- Rust: moqui_calc::room::Opening.origin and Room.origin: Option<Json>; Rooms::find_file(user_id, profile_id, key) -> Option<SharedRoom>
- Rust: moqui_core::workbook::open_xlsx_checked returns (Model, Vec<String> notes); moqui_core::service::spreadsheet::CheckedBook::lost() -> &[&'static str]

### Files

- crates/moqui-calc/src/service.rs: relax the rule at 943-956 with a clearer refusal; origin on open, in write_document and in saved_base's caller; get/set#CalcOrigin; no reauthentication on export of a room with no data sheet
- crates/moqui-calc/src/delimited.rs, delimited_tests.rs: new, CSV/TSV to a workbook
- crates/moqui-calc/src/book.rs: Opened, the delimited route, lost and as_values in the process answer; header text
- crates/moqui-calc/src/upload.rs: open() passes Opened on
- crates/moqui-calc/src/room.rs: origin in Room and Opening, the file key in Held, find_file
- crates/moqui-calc/src/lib.rs, Cargo.toml: the module; csv from the workspace
- crates/moqui-core/src/workbook.rs: keep the engine's import notes
- crates/moqui-core/src/service/spreadsheet_guard.rs, spreadsheet.rs: collect lost features in check_parts, CheckedBook::lost()
- crates/moqui-tui/src/components/calc.rs, calc_tests.rs: menu item Save to Files appended last
- runtime/components/base/framework/service/org/moqui/calc/CalcServices.xml: new services, origin, corrected xls text and description
- runtime/components/base/framework/service/org/moqui/resource/FileServices.xml: upload#Resource expectedDigest, conflict, gone, currentDigest
- runtime/components/base/tools/screen/Dashboards/CalcGrid.xml: three transitions, terminal file parameters
- runtime/components/base/tools/screen/Dashboards/CalcGrid.qvue: file parameters, pickers, New with a file alone, Save to Files dialog, unload guard
- runtime/components/base/tools/template/CalcGrid.js: openFile, fileOptions, saveFile, fileScreen
- runtime/components/base/tools/screen/Tools/Data/Grid.qvue: picker .xlsm/.xlsb, no .xls; isWorkbookFile without xls, with csv/tsv
- runtime/components/base/tools/screen/Tools/Etl/Mapping.qvue: pickers without .xls (64, 163)
- runtime/components/addon/mr-boss/screen/Commons/Files.qvue: New > Spreadsheet (the row and preview items are the shared-menu lane's)
- runtime/components/addon/mr-boss/service/ironstone/commons/DriveServices.xml:104 and runtime/components/base/basic-comms/service/org/moqui/comms/FilePickerServices.xml:152: xlsm and xlsb are spreadsheets (agree with the Files lane)
- docs/tools/Database.md (59, 147-165, 305-385), docs/security/Attack-Surface-Tools.md (CALC_GRID, CALC_GRID_AUTHOR rows), docs/security/Attack-Surface-Files.md (process section: CSV opened in CalcGrid is read apart), docs/ui/TUI.md, tools README
- runtime/components/addon/mr-boss/docs/screen/insights/Insights-Overview.md, docs/screen/commons/Files-Drives.md, docs/security/Attack-Surface-Apps-BOSS.md
- runtime/components/base/tools/hemp/outline/CalcDocuments.xml, runtime/components/base/framework/hemp/process/CoEditWorkbook.xml and SaveFile.xml, and mr-boss's Files outline
- runtime/components/addon/mr-l10n/data/es and zh Tools, Framework and BOSS Commons delta files: LocalizedMessage rows for the new labels and refusals
- Tests: runtime/components/base/tools/test/CalcGrid.spec.js, runtime/components/addon/mr-boss/test/Insights/InsightsCalcGrid.spec.js, runtime/components/base/framework/test/DriveShares.spec.js

### Steps

- 1. Corrections alone: picker lists, isWorkbookFile, xls texts in CalcServices.xml and Database.md, xlsm/xlsb in the two get#FileType services.
- 2. upload#Resource expectedDigest with conflict, gone and currentDigest, and its test. Useful to any binary save-back.
- 3. Relax the profile rule for an author, change the spec's `alone` assertion, enable a file alone in the New dialog, update the security text in the same commit.
- 4. CSV/TSV reading in delimited.rs through workbook_model, with Rust tests; csv/tsv in the pickers.
- 5. Lost features: engine notes, CheckedBook::lost, Opened, carried through the parse process.
- 6. Origin in the room, find_file rejoin, body.origin, get/set#CalcOrigin, with Rust tests.
- 7. open#CalcFile, calcOpenFile, the URL parameters in the browser and terminal, fileScreen(). Needs the shared read service; until it lands, a drive-only reader over get#ResourceInfo is enough.
- 8. get#CalcFileOptions, save#CalcFile, the dialog with its conflict banner, the unload guard, the terminal menu item.
- 9. Files > New > Spreadsheet, and the entry in the shared menu (with that lane).
- 10. Remaining docs, HEMP outlines and LocalizedMessage rows not already landed with their step.

### Tests

- Rust, delimited_tests.rs: comma, semicolon, tab, pipe and sep=; UTF-8 BOM, UTF-16LE, Windows-1252; leading zeros keep the column as text; 1.50 keeps its look; 16-digit ids, dates, percents and =1+1 stay text; quoted newlines; a file past the cell limit is refused; PK bytes named .csv are refused
- Rust, book_tests.rs: a csv opens through workbook_model; an xlsx with vbaProject.bin, a pivot part, comments and dataValidations reports each as lost; an xlsx without styles reports as_values; an .xlsm-named workbook opens
- Rust, room_tests.rs: origin is kept; the same person, profile and digest rejoin the room; another person or digest does not; origin goes into and out of a definition body
- Rust, moqui-tui calc_tests.rs: the appended menu item posts calcSaveFile and the earlier indexes are unchanged
- Regression, tools CalcGrid.spec.js: extend the existing uploaded-workbook feature (no new feature): alone under a profile opens for an author, saves and reopens
- Regression, framework DriveShares.spec.js: extend one feature with a stale expectedDigest (nothing written, currentDigest answered) and a matching one
- Regression, mr-boss InsightsCalcGrid.spec.js: one short feature with a small drive file: an author opens it by driveId and path, saves a copy beside it, replaces it, then meets a conflict after another write; a profile reader who does not author is refused; a file of another person's drive is not found
- By hand, or one acceptance client spec run alone: Files row to CalcGrid, edit, Save to Files, reload keeps the edits

### Risks

- Few BOSS users qualify: a profile, CALC_GRID_AUTHOR and Insights together. Ordinary Commons users will see no CalcGrid item unless the user widens the grants.
- body.origin shows the file's drive id and path in the raw definition to everyone the document is shared with. It gives no access. If unwanted, keep origin in the room only; a reopened document then saves to My files.
- Data-sheet rows written to a shared drive become readable by its members. It is the same act as exporting and uploading, but easier; the dialog says so.
- A profile author may now hold workbooks of up to 32 MB and 2 million cells alone, up to 8 rooms each, where a document over a source was held to 8 MB stored. Room memory is reported, not limited.
- The digest check does not lock: two saves at the same instant can both pass, as save#Text documents. The first stays as an earlier version.
- The loss list is by known part and element names, so an unknown feature can be lost unnamed. The replace text must say what may be lost, not promise a full list.
- Decimal-comma files show amounts as text, so SUM ignores them. Safe, but European bank files will need a later option.
- The regression budgets are nearly full (tools server 23.4 s measured of 24), hence extended features rather than new ones there.
- upload#Resource scans for malware inside its transaction, so a slow scanner holds a connection during a save.

### Unverified

- Nothing was built or run. That a blank or data-less room refreshes, saves and reopens under a profile was read in the code, not tried
- That IronCalc itself reads an .xlsm (it goes by xl/workbook.xml, so it should) rather than falling back to values
- How the terminal re-renders a screen that opened a scratch room; the rejoin by digest is meant to make it safe either way
- Whether drive, mail and wiki reads pass under the Insights root with its entity filters; get#MessageAttachment under a user without Comms is refused by the comms() check in DocumentSources.js
- Whether an xlsx written with cells over 32,767 characters opens in Excel without repair
- Whether changing the URL to ?definitionId= after Save document remounts the page cleanly
- That charts and images of an opened file, which the engine keeps, are drawn in CalcGrid's view; they are written back either way
- The final name and shape of the shared document reader and of the shared menu, which belong to other lanes
## C. Knowledge and Notes

SHAPE. One framework service does the import. One small XML screen, Commons/PageImport, is its form for files already on the server. It renders in qvt and tui from the same source, so the terminal form comes with it and agents may reach it through their screen tool. The New page dialog and Notes only add a file field that posts to the same service. I chose the screen over a second m-transcript-save component because the shell already has a dialog that loads an XML screen and closes when its form saves (m-shell-quick-create). A component would need a precompiled template, a request function and three transitions on every host screen.

SERVICE: WikiServices.import#WikiPage
- transaction="ignore", allow-remote="false", with the logic in a new WikiImport.js.
- It lives in the framework because the wiki rules, malware scan and attachments do. mr-boss only calls it.
- Order of work:
  1. Check that the user may add pages at the target (get#WikiPageAccess, and the parent is visible), before any parsing.
  2. Get the content, from the uploaded FileItem or from the shared source opener.
  3. Convert, in the parser process.
  4. Scan the images with MalwareScan.answers. Steps 1 to 4 run outside any transaction, as capture#WikiPage does.
  5. Call keep#ImportedPage in a new transaction per page. It writes the page (update#WikiPage), then its files. If createdRecord is false it returns an error and rolls back, so two imports at once never write over each other.
- Uploaded and stored originals were already held to the rules on arrival, so only extracted images are scanned.

IMAGES AND THE HEAP
- A script runtime is capped at 64 MiB, so image bytes must not enter it. The converter returns each image as a stream host object (the existing StreamBytes) and putStream writes it.
- scan#File refuses streams today (malware/services.rs take_one). Add that one match arm.
- save#CaptureImages becomes save#PageFiles: files as {filename, content}, plus versionNote. It writes through ec.resource.makeChangeSet, so a git space gets one commit rather than one per picture. Its failure list keeps the log-and-go-on rule. capture#WikiPage calls it too.
- Import limits, constants in WikiImport.js: 200 images, 10 MB each, 48 MB together. Capture keeps its smaller limits, because its images arrive as base64 in JSON.
- PNG, JPEG, WebP and GIF only. Others, or refused ones, become their alt text and are counted in a warning.
- Files are named image-1.png and so on, which needs no encoding in a link.

ORIGINAL FILE
- An option, on by default for docx, odt, rtf, epub, pptx, odp and html, off for md and txt.
- Stored in the page's _attachments under its cleaned name.

NAMES
- Lift create#Note's cleaning into WikiPageName.js as cleanName, and have create#Note call it.
- freePageName(space, parent, name) checks both the record and the file, then numbers "(2)" onward.
- Default name: the document's title, else the file name without its extension.

HEADING
- If the Markdown starts with a level-one heading, keep it as is.
- Otherwise put "# <name>" first. Knowledge takes the title from the first heading and strips it in the read view, so no title shows twice.

EPUB
- Default is a parent page with a page per chapter. The other choice is one page.
- The parent holds the title and relative links to the chapters. sequenceNum keeps the order, because the tree sorts by it.
- Each chapter has its own transaction, as duplicate#Page does. If the parent fails, the import fails. A failed chapter is logged and named in the answer.
- At most 200 chapters. Notes always get one page, since their list is flat.

LIMITS AND WARNINGS
- Source: the document reader's 16 MB. Page text: 1 MiB, cut at a paragraph.
- Converter codes become short localized sentences, sent as warning messages after the success message: a cut document, pictures left out, hidden or tracked text left out, chapters not made.
- "busy" says to try again. DOC and PPT get the advice to save as DOCX or PPTX.

SCREEN: Commons/PageImport.xml
- Parameters: the typed source keys. Fields: Space, Under (depends on Space), Name, "One page or a page for each chapter" (EPUB only), "Keep the original file with the page".
- Default space is My notes, private, as transcripts do. For a page attachment it is that page's space, under that page, when the user may write there.
- The transition has begin-transaction="false". It adds its messages and goes to the new page (Notes for a note, else Knowledge), the KnowledgeTui.createPage pattern, which works in both modes.
- An unsupported or unavailable source shows a sentence and no form.

OPENING IT
- Factor three lines out of openQuickCreate into $root.openScreenDialog(url, title).
- Files.qvue's row menu and preview button, Mail's attachment button and Knowledge's attachment row build the URL and call it.
- The Files preview closes first, so no dialog opens another.
- The shared-menu lane owns whether the item is offered. Mail is a framework screen and must not assume Commons is there.

NEW PAGE DIALOG AND NOTES
- Knowledge: a third toggle option, "From a file", shows m-file, Under, a Name filled from the file, chapters for an epub, and keep original. It posts multipart to a new importPage transition, then opens the page in the read view so the user checks the result before editing.
- The transition is in Knowledge.xml, so Commons, project Docs, Customer Service and Marketing all get it. Commerce's PageContent has its own transitions and no New page, so it is unaffected. withProject already handles FormData.
- Notes makes a note in one click, so it gets a "From a file" icon button beside New note, with a small dialog.
- Notes today has no attachment transition and no file list. Both are needed, or an imported note's pictures and original could not be seen.

CO-EDITOR IMAGES
- They are broken today. Tiptap's Image writes the raw src, so _attachments/x.png resolves against the screen's address. This already affects captured pages.
- Fix: an optional imageSource function prop on m-rich-text. When set, the Image extension gets addNodeView, which draws an img with imageSource(src) || src.
- The node's attribute never changes, so the shared document and the Markdown keep _attachments/x.png. It must be a node view, not renderHTML, because the clipboard uses renderHTML and a paste would write the resolved URL into the page.
- m-coedit passes $attrs through and needs no change. Neither template changes, so the precompiled render file stays valid.
- Knowledge and Notes pass a resolver that maps only files the page has.

TERMINAL
- It cannot send a local file: its file widget says "upload in the browser". So FilesTui rows and KnowledgeTui's file rows get a "Make a page" link to PageImport, and both footers say the rest is in the browser.

AGENT TOOL: none.

### Interfaces

- NEW service org.moqui.resource.WikiServices.import#WikiPage (allow-remote=false, transaction=ignore) in: source Map | file FileItem, wikiSpaceId (default: the user's notes space), parentPath, pageName (default from the document), split Boolean (EPUB: a page per chapter), keepOriginal Boolean (default by format). out: wikiSpaceId, wikiPageId, pagePath, pageCount, imagesKept, warningList [text], failedPaths [path]
- NEW service org.moqui.resource.WikiServices.get#PageImportOptions (allow-remote=false, read-only) in: source Map | fileName; out: supported Boolean, message, fileName, format, pageName, canSplit, keepOriginal, wikiSpaceId, parentPath
- NEW internal service org.moqui.resource.WikiServices.keep#ImportedPage (allow-remote=false) in: wikiSpaceId, parentPath, pageName, pageText, sequenceNum, versionNote, fileList [{filename, content}]; out: wikiPageId, pagePath, versionName, filesKept. Errors when the page was already there
- RENAMED internal service save#CaptureImages -> save#PageFiles in: wikiPageId, fileList [{filename, content: bytes | stream | FileItem}], versionNote; out: filesKept, failedList. Writes one change set
- WikiPageName.js additions: cleanName(text, maxChars = 80, maxBytes = 200) -> string ('' when nothing is left); freePageName(wikiSpaceId, parentPath, name) -> name
- CONSUMED from the converter lane (name is theirs to settle): ec.resource.documentMarkdown(source, {fileName, contentType, maxChars, maxImages, maxImageBytes, maxTotalImageBytes}) -> {reasonCode} | {format, title, sections: [{title, markdown}], images: [{ref, contentType, extension, size, content: stream}], warnings: [{code, count}], cut}. source is bytes, a stream or an uploaded file. One section except for EPUB, where a spine item with no text joins the next. Markdown names an image as ![alt](import-image:N), each in a paragraph of its own. Also takes md, txt and html, with data: images turned into images and relative ones into alt text; md front matter gives the title and is removed. No raw HTML
- CONSUMED from the shared-menu or source lane: an ordinary opener in DocumentSources.js, e.g. openFile(source) -> {fileName, contentType, size, content: stream} | {reasonCode}, for kinds drive, mail, wiki (attachment), git and record. Same per-source access checks, without eligible() and without the agent-hidden-room check
- CHANGED org.moqui.resource.MalwareServices.scan#File: content also takes a stream (StreamBytes)
- NEW screen component://mr-boss/screen/Commons/PageImport.xml, parameters sourceKind (drive|mail|wiki|git|record) with that kind's keys (driveId, path | store, attachmentId | wikiPageId, attachment | repositoryId, path, revision | providerId, recordId, recordContentId). Transitions importPage (post, begin-transaction=false) and pageOptions (get)
- NEW Knowledge.xml#importPage (post, multipart attachmentFile, wikiSpaceId, parentPath, pageName, split, keepOriginal) -> {wikiPageId, pagePath, messageInfos}; NEW Notes.xml#importNote (post, multipart attachmentFile, keepOriginal) and Notes.xml#attachment (get)
- NEW shell root method $root.openScreenDialog(url, title): the quick-create dialog with any screen; openQuickCreate calls it. The shared menu's 'Import to Knowledge' action is openScreenDialog($root.linkBasePath + '/Commons/PageImport?' + moqui.objToSearch(sourceParameters), 'Import to Knowledge')
- NEW prop on m-rich-text (reached through m-coedit's $attrs): imageSource: Function (src) => display URL or null. Display only, never written to the document

### Files

- runtime/components/base/framework/service/org/moqui/resource/WikiServices.xml: import#WikiPage, get#PageImportOptions, keep#ImportedPage; save#CaptureImages generalized to save#PageFiles and its two calls in keep#WikiPageCapture
- runtime/components/base/framework/service/org/moqui/resource/WikiImport.js (new): formats, limits, image and heading rules, chapter pages, warning texts
- runtime/components/base/framework/service/org/moqui/resource/WikiPageName.js: cleanName, freePageName
- crates/moqui-core/src/resource/malware/services.rs: take_one accepts a stream as content, with a unit test
- runtime/components/base/webroot/screen/webroot/js/WebrootVue.qvt.js: imageSource prop and node view in richTextExtensions; openScreenDialog on the shell root
- runtime/components/addon/mr-boss/screen/Commons/PageImport.xml (new): the form in both render modes
- runtime/components/addon/mr-boss/screen/Commons/Knowledge.xml and Knowledge.qvue: importPage transition, 'From a file' in New page, an attachment row action, image-source on m-coedit
- runtime/components/addon/mr-boss/screen/Commons/Notes.xml and Notes.qvue: importNote and attachment transitions, the 'From a file' button and dialog, a file list, image-source on m-coedit
- runtime/components/addon/mr-boss/screen/Commons/KnowledgeTui.xml, FilesTui.xml: 'Make a page' links and the footer texts
- runtime/components/addon/mr-boss/screen/Commons/Files.qvue and runtime/components/base/basic-comms/screen/BasicComms/Inbox/Mail.qvue: the action, through the shared-menu lane
- runtime/components/addon/mr-boss/service/ironstone/commons/KnowledgeServices.xml: create#Note uses WikiPageName.cleanName
- crates/moqui-desktop/shell/js/bundled-screens.js: regenerated, because Mail.qvue is a bundled screen
- runtime/components/addon/mr-boss/hemp/outline/KnowledgePages.xml (eeryt), Notes.xml (ed2sr), FileBrowser.xml: import elements and implements links; runtime/components/base/framework/hemp/story/FilesAndPages.xml: an activity 'a user makes a page of a document'
- docs: docs/data/Revision-Management.md (Wiki pages), docs/dev/JS-Framework-Services.md, docs/ui/Qvt-Client.md (imageSource, openScreenDialog), docs/security/Attack-Surface-Files.md (images of an imported document), mr-boss docs/screen/commons (a Knowledge guide, since none exists)
- LocalizedMessage rows for the new texts, es and zh in mr-l10n
- runtime/components/base/framework/test/WikiCapture.spec.js, runtime/components/addon/mr-boss/test/Commons/Knowledge.spec.js, runtime/components/base/webroot/test/client/pages/WebrootVue.qvt.coedit.page.js: additions only

### Steps

- 1. Co-editor images: imageSource and the node view, wired in Knowledge and Notes, with Notes' attachment transition. Lands alone and fixes captured pages today.
- 2. Groundwork with no visible change: cleanName and freePageName in WikiPageName.js (create#Note uses cleanName), save#PageFiles over a change set, scan#File taking a stream.
- 3. import#WikiPage, keep#ImportedPage and get#PageImportOptions, single page, once the converter lane's documentMarkdown exists. md and txt can be the first formats if that lane lands them first.
- 4. 'From a file' in the Knowledge New page dialog and in Notes, with Notes' file list. Upload only, so it does not wait for the source opener.
- 5. $root.openScreenDialog and Commons/PageImport for files on the server, with the Knowledge attachment action and the terminal links. Needs the ordinary source opener.
- 6. The action in Files (row and preview) and on mail attachments, through the shared menu; regenerate the bundled screens copy.
- 7. EPUB as a parent page with a page per chapter.
- 8. HEMP, docs, attack-surface notes and translations land with the step each belongs to; focused tests per commit, one full run at the end of the batch.

### Tests

- Rust, malware/services.rs: scan#File with a stream as content is checked and scanned as bytes are, and a picture's stripped bytes come back
- Rust, the converter lane: the image references, sections, warnings and cut flag this service relies on, per format, from fixtures in testdata
- WikiCapture.spec.js, one feature added and no new file: an .md file with one data: image becomes a numbered page with image-1.png in _attachments, one level-one heading, and the original kept only when asked; a second import of the same name gets '(2)'; a user who may not add pages is refused before the file is read
- The existing capture features in WikiCapture.spec.js cover save#PageFiles after the rename
- Knowledge.spec.js: one assertion added where uploads are tested, posting importPage with uploadedFile('Plan.md', ...)
- PagesTui.spec.js: PageImport rendered once in tui for a drive file, with its fields and the redirect to the new page. No qvt render of it in the regression suite
- WebrootVue.qvt.coedit.page.js: an image node shows imageSource's URL while the document's src, getHTML() and a copied slice keep _attachments/x.png
- By hand, once: a DOCX with pictures from Files, from mail and from a page's attachment; an EPUB in chapters; a note with a picture opened on a phone width; a second person editing the imported page

### Risks

- Test budgets are nearly used up: framework server 63.3 of 64 s, mr-boss server 1086.8 of 1087 s by the last notes in test/budget. Even the small additions above may need the user's agreement or an older check removed.
- The import waits in the request for up to about 30 s of parsing plus the scan. The form shows its busy state. If that proves too long, the transcript job card is the pattern to move to.
- 200 chapters mean 200 page saves in one request. If a timing shows this is slow, lower the limit rather than add a job.
- documentMarkdown must hand images back as streams. If the converter lane returns byte arrays instead, 48 MB of images will exceed the 64 MiB script heap and the total must drop to about 16 MB.
- My notes as the default space keeps mail attachments private, but a user who expected a shared page must choose the space. The form says who can read it.
- Leaving Mail for the new page after an import is a change of screen. If that annoys, answer with a message and a link instead of the redirect.
- The co-editor treats every image as a block, so a picture inside a sentence moves to its own line once the page is edited.
- A document with many level-one headings keeps them all; only the first is treated as the title.
- Changing Mail.qvue makes the apps' bundled copy stale until it is regenerated.

### Unverified

- Nothing was run. The broken picture in the co-editor is read from the code, not seen in a browser.
- That array buffer bytes count toward the 64 MiB script heap cap; I assumed they do.
- That a stream inside a list of maps survives a service call from script to script unchanged. Existing comments say so for upload#Resource's fileList.
- That a node view on the image does not disturb the collaboration caret or drag and drop.
- That JSON answers with screenUrl and messages from a default-response behave in the quick-create dialog exactly as QuickCreate's own JSON answers do.
- That a page of the user's notes space opens fully from Commons/Knowledge by wikiPageId; the design sends notes to Commons/Notes instead.
- Whether Mail's terminal screen lists attachments in a way that could link to PageImport; I did not read MailTui.xml.
- Relative links from the parent page to its chapters after a move of the parent: link resolution was read, not tested.
- The converter's and the source opener's final names and shapes, which belong to other lanes.
- Whether the shell dialog exists on the detached or mobile layouts where Files and Mail can also show.
## B and E. Images, viewers, hand-offs and boards

SHAPE. Each hand-off is a normal XML screen or form that accepts `source` (JSON text) naming a file already on the server: {kind:'drive',driveId,path}, {kind:'mail',store,attachmentId} or {kind:'wiki',wikiPageId,attachment}. The shared menu only builds a URL. The browser opens it in m-dynamic-dialog after closing the preview; the terminal follows the same URL. Reason: permissions stay on the target screen and one design serves qvt and tui. Opening only names the file; bytes are read when the form is submitted, so no GET writes.

FILE SOURCE (shared with the import and CalcGrid lanes). DocumentSources.js gains fileFor(source): the drive, mail and wiki readers without eligible(), returning a location instead of bytes (MBOX can exceed 16 MB). A source that has only bytes goes to runtime://tmp/drive-source, which the hourly clean already sweeps. Call it with authorization on: import#EmailMessages skips its account check when authorization is off.

(a) HAND-OFFS
- ICS: Calendars.xml shows its import form inline, with the file named, when source is given. importIcs then passes fileText. Cheap.
- VCF/CSV: Contacts/Import/Source carries a hidden source. save#ImportSource reads it through read#ContactFileText fileLocation, which exists. Cheap. Offer CSV under the menu's Import group, not first.
- EML/MBOX: new screen MailAccounts/Import with one "Account · Folder" list over accounts the user may send from. Default is that account's Archive, as Account.xml does today. It calls import#EmailMessages with location. Cheap.
- Geo: Browse opens Add overlay with the file preselected; nothing is stored until Add overlay. A drive file already works. A mail or wiki file is converted first, then kept in Maps/overlays as an upload is. Show it only to users who may open component://tools/screen/Maps.xml, for geojson, topojson, esrijson, gpx, kml, gml, wkt and wkb. Leave out json, csv and zip, which are ambiguous.

(b) IMAGES
- Mark up: close the preview, then show m-image-markup (it is a fixed layer, not a dialog). Use the original for PNG, JPEG, WebP and GIF, and the 2048 px thumbnail for HEIC, TIFF and BMP. Save with the existing upload transition as "name (marked).png", keepBoth. No server code. A mail picture is saved to Files first.
- Save as PNG (heic, heif, tif, tiff, bmp): new FileServices.convert#ImageFile runs ImageServices.convert#Image to a temporary file, then upload#Resource keepBoth beside the original. First image only. A phone HEIC becomes a much larger PNG, so the message gives the size.

(c) BOARDS. One new screen, Boards/AddFile, asks for a new board (name, my notes by default) or an existing one, plus Pages for a PDF.
- Images and PDF pages are placed on the server, because a client-side add would repeat when the page is reloaded. edit#CollabBoard writes elements but not the board's files map, so it needs a fileMap parameter: a small Rust change in moqui-collab, with entries held to the existing attachment check. WikiBoardDraw gains pictures(), which places them in free room, in rows of five, inside a frame when there are several. Attachments commit in their own transaction before the edit is sent: an open board fetches each image once and never retries.
- PNG, JPEG, WebP and GIF up to 10 MB keep their bytes. Others, and larger ones, become PNG at 2048 px, then 1600. SVG is left out: the server cannot size it and the canvas already takes a dropped one.
- PDF: makePdfPreview gets an optional page argument, called once per page at 1600 px, at most 20 pages per add ("1-3, 5"). This is the slowest item, and it needs the PDF engine and a file within 16 MB.
- .excalidraw goes into a NEW board only. The server decodes each dataURL, scans it and attaches it under the board limits. It drops deleted elements, embeds, iframes and generated HTML, clears links a board may not hold, keeps the four shared settings, then saves the scene as snapshot#Board does. The message counts what was left out. Merging into an existing board needs id and binding rewrites; leave it out.
- .mmd/.mermaid: layout is client only. AddFile creates or picks the board, then opens it with mermaidSource. Board.qvue fetches the text and calls the editor's updateSource, so the existing Mermaid dialog opens prefilled and nothing changes until Insert diagram. Cheap and safe to reload. The terminal says the diagram is inserted in the browser.

(d) VIEWERS. Do not call DocumentServices read or info: they resolve through DocumentSourceServices, require AgentUse, run as the Assist agent, and cap answers at 12,000 characters. get#Preview has already checked the drive, so add a host function beside readSheetPreview, ec.resource.readDocumentPreview(location, options). It uses the same decoder, separate process, slots and limits, with no cursors.
- SQLite: reuse kind 'spreadsheet', with tables as tabs, a header and 100 rows. No new UI. The reader must also report column order, since its rows are sorted maps. Blobs are omitted. Cheap.
- EML: kind 'text' with From, To, Date, Subject, body and attachment names, cut at 50,000 characters. HTML-only mail is shown as text. Safe HTML with inline pictures is not cheap; importing the message gives that.
- MBOX: message count and first 200 subjects as text.
- ZIP, TAR, TGZ, GZ: new kind 'archive', rows of name and size. Today a listing is refused past 1,000 entries or 64 MB unpacked, which ordinary ZIPs exceed. For info on a ZIP, stop charging unpacked size and list the first 1,000 with a warning. TAR.GZ must be unpacked to be listed, so its limit stays. Files over 16 MB say they are too large to list.
- get#Preview returns reasonCode, so the screen can tell "too large" from "no preview". Busy answers are not cached. RecordFiles gets the same archive block.

LEFT OUT: opening or extracting archive members, SQL on SQLite, merging .excalidraw files, scenes embedded in PNG or SVG, Mermaid fences in Markdown, markup of mail pictures in place, upload from the device on the Boards page, and any DOC/PPT/XLS/MSG path.

COST: cheap are ICS, VCF, markup, PNG copy, Mermaid, SQLite, EML and maps from drives. Medium are the mail import screen, archive listing, .excalidraw and maps from mail. Largest is images and PDF pages on an existing board.

### Interfaces

- URL/form parameter `source`: JSON text of {kind:'drive',driveId,path} | {kind:'mail',store,attachmentId} | {kind:'wiki',wikiPageId,attachment}; the target screens and the shared menu all use it
- DocumentSources.js: new export fileFor(source: Map|JSON string) -> {fileName, contentType, size, location, version?} | {reasonCode:'unavailable'|'limit'}; no AgentUse check, same per-kind access checks; call with authorization on. Existing open/findFiles/mailAttachments unchanged. OWNER TO SETTLE: import and CalcGrid lanes need the same function
- org.moqui.resource.DocumentSourceServices.open#FileSource (allow-remote=false, read-only) in: source Map; out: fileName, contentType, size Long, location, version, reasonCode (service form of fileFor)
- Shared menu entries this lane supplies {key,label,extensions,target,condition}: calendar 'Add to a calendar' [ics] -> Commons/Settings/Calendars?source=; contacts 'Import contacts' [vcf,vcard,csv] -> Commons/Contacts/Import/Source?fresh=Y&source=; mail 'Import into mail' [eml,mbox] -> {comms@app-root}/Settings/MailAccounts/Import?source=; map 'Show on a map' [geojson,topojson,esrijson,gpx,kml,gml,wkt,wkb] -> /apps/maps/Browse?source= when isPermittedOwn('component://tools/screen/Maps.xml','AT_XML_SCREEN','view'); board 'Add to a board' [png,jpg,jpeg,webp,gif,heic,heif,tif,tiff,bmp,pdf,excalidraw,mmd,mermaid] -> {comms@app-root}/Boards/AddFile?source=; markup 'Mark up' (Files only, writable) client action; png 'Save as PNG' [heic,heif,tif,tiff,bmp] (Files only, writable) transition
- Calendars.xml transition importIcs: + source; ironstone.commons.ContactServices.save#ImportSource: + source (JSON text) beside contactFile
- New screen component://basic-comms/screen/BasicComms/Settings/MailAccounts/Import.xml, parameter source, transition importFile(source, emailFolderId)
- org.moqui.maps.MapServices.store#Overlay: + source Map (drive source used as driveId/path; mail or wiki file converted, then kept in Maps/overlays); transition addOverlay: + source; Browse.qvue reads currentParameters.source
- org.moqui.resource.FileServices.convert#ImageFile in: driveId, path, outputFormat default png; out: newPath, name, size. Transition convertImage (post) in BOSS Files.xml
- New screen component://basic-comms/screen/BasicComms/Boards/AddFile.xml, parameters source, wikiPageId; transition addFile (post)
- org.moqui.comms.BoardServices.add#BoardFile in: source, wikiPageId | pageName + wikiSpaceId, pages (text such as '1-3, 5'); out: wikiPageId, addedCount Integer, leftOutList List, mermaidSource Boolean
- org.moqui.comms.BoardServices.find#BoardChoices in: term; out: boardList [{wikiPageId, title}] (own notes boards and boards the user recently edited)
- org.moqui.resource.WikiServices.save#BoardImages (allow-remote=false) in: wikiPageId, imageList [{filename, contentType, bytes}]; out: savedList; same checks as upload#WikiPageAttachment, lifted into WikiBoard.js checkImage(...)
- org.moqui.resource.CollabServices.edit#CollabBoard: + fileMap Map {fileId: {attachmentName, mimeType}}; Rust: moqui_collab::edit_board(key, user_id, elements, files, meeting) and board::edit(doc, elements, files)
- WikiBoardDraw.js board(scene).pictures([{fileId, width, height, name}], title) -> same made-object as draw(); WikiBoardTools.js addPictures({wikiPageId, images, title})
- Board screen parameter mermaidSource (JSON source) and transition mermaidText (get, read-only) -> {text}
- ec.resource.makePdfPreview(source, target, maxSize, page = 1) -> {width, height, pages, contentType} | null
- ec.resource.readDocumentPreview(location, {table?, rows?, maxChars?, info?}) -> {format, outline, parts, warnings, cut} | {reasonCode}; Rust: moqui_core::document::preview(name, bytes, request: &Json) -> Result<Json, &'static str>
- FileServices.get#Preview: kind gains 'archive' (rows of [name, size]); SQLite answers kind 'spreadsheet' with sheetNames = tables; eml/mbox answer kind 'text'; truncated also set for text; + out reasonCode ('limit','malformed','featureOff','busy'). RecordFilesServices.get#RecordFilePreview and both preview transitions pass reasonCode

### Files

- runtime/components/base/framework/service/org/moqui/resource/DocumentSources.js: split eligible() from the readers, add fileFor
- runtime/components/base/framework/service/org/moqui/resource/DocumentSourceServices.xml: open#FileSource
- runtime/components/base/framework/service/org/moqui/resource/FileServices.xml: get#Preview branches (archive, eml, mbox, sqlite, reasonCode); convert#ImageFile
- crates/moqui-core/src/document/mod.rs: preview(); crates/moqui-core/src/document/formats/archive.rs: info-only ZIP listing without the unpacked-size charge, first 1,000 with a warning
- crates/moqui-core/src/script/host/sqlite.rs: column order of the selected table in the outline
- crates/moqui-core/src/script/host/files.rs: readDocumentPreview; page argument of makePdfPreview (PdfRenderer::pages for one page, size from the PNG header)
- docs/dev/JS-Core-API.md, crates/moqui-devkit/src/typegen/moqui-host.d.ts and the typegen golden: both host members
- crates/moqui-collab/src/board.rs, edit.rs, service.rs and CollabServices.xml: fileMap
- runtime/components/base/framework/service/org/moqui/resource/WikiBoardDraw.js, WikiBoardTools.js, WikiBoard.js, WikiBoardScene.js: pictures(), addPictures, checkImage, importScene (dataURL to attachments, element and link filter)
- runtime/components/base/framework/service/org/moqui/resource/WikiServices.xml: save#BoardImages; upload#WikiPageAttachment uses checkImage
- runtime/components/base/basic-comms/service/org/moqui/comms/BoardServices.xml: add#BoardFile, find#BoardChoices
- runtime/components/base/basic-comms/screen/BasicComms/Boards/AddFile.xml: new; Boards/Board.xml and Board.qvue: mermaidText and the prefilled Mermaid dialog
- runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/Import.xml: new; MailAccounts/List.xml: a link to it
- runtime/components/addon/mr-boss/screen/Commons/Settings/Calendars.xml: inline import form with source
- runtime/components/addon/mr-boss/screen/Commons/Contacts/Import/Source.xml and service/ironstone/commons/ContactServices.xml: source
- runtime/components/base/tools/screen/Maps/Browse.xml, Browse.qvue and framework/service/org/moqui/maps/MapServices.xml, MapOverlays.js: source
- runtime/components/addon/mr-boss/screen/Commons/Files.xml, Files.qvue, FilesTui.xml: archive view, reason text, markup, Save as PNG, hand-off links in the terminal list
- runtime/components/addon/mr-boss/screen/Shared/RecordFiles.xml, RecordFiles.qvue and service/ironstone/shared/RecordFilesServices.xml: archive kind and reasonCode
- Docs and design: docs/tools/Comms.md (Whiteboards, mail import), docs/tools/Maps.md (Add overlay), docs/security/Attack-Surface-Files.md, mr-boss docs/screen/commons/Files-Drives.md; HEMP outlines FileBrowser, CalendarSettings, ContactImport (mr-boss), Boards, MailAccountList (basic-comms) and the tools outline for Maps Browse; LocalizedMessage rows

### Steps

- 1. fileFor and open#FileSource in DocumentSources.js (agree the owner with the other lanes first; everything in steps 3, 4, 7, 8 and 9 rests on it)
- 2. Viewers: document::preview, the ZIP info listing, SQLite column order, ec.resource.readDocumentPreview, get#Preview branches, Files and RecordFiles display
- 3. Calendar and Contacts hand-offs (forms take source)
- 4. Mail import screen
- 5. Files markup with m-image-markup (client only; can land first)
- 6. convert#ImageFile and Save as PNG
- 7. Maps: Browse?source= for drive files, then mail and wiki files in store#Overlay
- 8. Boards/AddFile with a new board from .excalidraw, and Mermaid through the prefilled dialog
- 9. Images onto a board: fileMap in edit#CollabBoard, pictures(), save#BoardImages, find#BoardChoices
- 10. PDF pages: page argument of makePdfPreview and the Pages field
- 11. Add this lane's entries to the shared menu in Files rows and preview, mail attachments and Knowledge attachments; terminal links in FilesTui; docs, HEMP and LocalizedMessage go with each step, not at the end

### Tests

- Rust, document/formats/tests.rs: an info listing of a ZIP whose declared sizes pass 64 MB is listed; one with more than 1,000 entries gives the first 1,000 and a warning; a read that selects a member still refuses past the limits; unsafe names still refused
- Rust, document/tests.rs: preview() of an EML (headers, body, attachment names), an HTML-only EML as text, an MBOX outline, a SQLite table with columns in table order and a blob omitted; over max-bytes gives 'limit'
- Rust, moqui-collab board.rs tests: edit with fileMap adds the file and the image element in one update; an entry with dataURL or a path in its name is refused and nothing is written; the image limit holds
- Rust, moqui-host tests/it/pdf.rs: extend the existing three-page case for a single chosen page, with no new Chromium start
- Basic-comms Boards.spec.js (extend one feature): .excalidraw with one dataURL image, one iframe and a javascript: link becomes a board with one attachment and neither of the others; a user without update access to the target board is refused
- Framework or basic-comms server spec: fileFor refuses a drive path, a mail attachment and a wiki attachment the user may not read, and works for a user without AgentUse; Assist's open() still refuses that user
- mr-boss: extend existing import specs with one case each for ICS and VCF from a drive source; no new screen render beyond one of AddFile and one of MailAccounts/Import per mode
- By hand, with two browsers on one live board: images and PDF pages added from Files appear for both at once; Mermaid prefill does nothing on reload until Insert diagram

### Risks

- Authorization off would widen access: import#EmailMessages skips its account level check when authz is disabled, and other services read authzDisabled as internal. fileFor and the hand-off transitions must run with authorization on
- Board attachments must be committed before edit#CollabBoard broadcasts, or open clients get a 404 and do not ask again for that image
- If placing fails after a new board was made, an empty board is left. Convert and check everything before creating it
- PDF pages: each page reopens the PDF in Chromium, so 20 pages may be slow in a request. Measure before fixing the limit; lower it to 10 rather than add a job
- HEIC to PNG makes large files and counts against the drive's quota. JPEG would suit photos better, but PNG was the user's decision
- Changing the ZIP info limits also changes what Assist's document info answers for large ZIPs: it lists instead of refusing. Declared sizes are then only reported, never trusted for a read
- Preview shares four reading places with Assist, two per user, so a busy server shows no preview. It must not cache that answer
- EML text also reaches the drive resources of MCP clients through get#Preview, as untrusted text of a file the user may already read
- CSV matches both CalcGrid and Contacts, and .json/.zip could be maps. The shared menu needs an order, and this lane offers those only where unambiguous
- Regression budgets are full: most coverage must be Rust, with specs extended rather than added

### Unverified

- Nothing was run, built or tested; all of this is from reading code
- Whether a form in m-dynamic-dialog opened from a qvue follows its transition's redirect as wanted, and how to open one without showing its button; the shared menu lane should prove it first
- How long 20 PDF pages take through one makePdfPreview call each, and the engine's preview size limit for large pages
- Whether a WikiPage row alone tells that a page is a board; find#BoardChoices may have to look up each candidate, so cap it at about 30
- Whether ec.service convert#Image needs anything beyond its default pixel widths when only the original output is given
- How tests that pin the DocumentServices or host API surface react to the new host member, beyond the typegen golden
- Whether get#MessageAttachment for BOSS internal messages always gives a location or sometimes only bytes; fileFor covers both
- Whether the preview of SVG in Files is broken (it goes to a raster thumbnail); showing it as text is a one-line fix for the text lane
- The exact tools HEMP outline name for Maps Browse and whether mr-boss docs/screen/commons/Files-Drives.md already describes the row menu
