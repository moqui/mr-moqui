# Reading documents with Assist

> Archived 2026-12-21. DR0–DR7 are complete. See [Assist](../../docs/ai/Assist.md#reading-documents) and the
> [service reference](../../docs/dev/JS-Framework-Services.md#documentservices) for current behavior,
> [Future Plans](../Future-Plans.md#assist-document-reading) for deferred formats and
> [Testing Needed](../Testing-Needed.md#agents-assist-a2a-mcp-and-the-gateway) for live checks.

**2026-12-21 · Design and implementation plan.** See the [service contract](../../docs/dev/JS-Framework-Services.md#documentservices),
[Assist controls](../../docs/ai/Assist.md#reading-documents) and [DR7 decision](Document-Legacy-Review.md).
The sections below describe the design targets. The linked references describe the implemented subset.

A buyer opens an email and asks, “Do the prices on this invoice agree with our price list in Files?” The buyer picks
the attachment and the workbook. Assist finds the invoice lines on page 2, reads the matching rows of the Prices sheet,
and answers “The vendor charged $12.50 for A17. The agreed price is $11.50.” Each amount links to its evidence.
The buyer can do this without downloading either file, copying it to another store or importing the invoice.

**Build that comparison first.** It exercises two sources, a PDF, a spreadsheet, permissions and follow-up reads.
Adding a DOCX reader should then make a contract readable from every eligible source in one change.

## What exists

| Path today | What to keep |
| --- | --- |
| [Drawer uploads](../../crates/moqui-llm/src/assist/files.rs) and [defaults](../../crates/moqui-llm/src/conf.rs) | Five files of 10 MiB each by default. Conversation-owned `F…` references. `data artifact=F12` reads lines or searches text. The upload MIME list and the ability to interpret bytes are separate checks. |
| [PDF and image reads](../../crates/moqui-llm/src/assist/pictures.rs) | Chromium and PDF.js supply text by page, up to 200 pages per read. Up to five scans or specifically requested pages go as pictures. The model needs vision for pictures. Preserve `F12:3-5`, image fitting, cancellation and the messages about missing pages. |
| [AI tasks](../../crates/moqui-llm/src/task_file.rs) | `run#Extract` and `ec.llm.extract` accept text, or an image or PDF from Files, an upload or supplied bytes. Keep their 20 MB file, five-page and 60,000-character PDF limits and schema-only answers. Mantle's `read#Bill` is a consumer. |
| [Files](../../runtime/components/base/framework/service/org/moqui/resource/FileServices.xml) and [resource helpers](../../crates/moqui-core/src/script/host/files.rs) | A text preview is 4,000 characters, a workbook preview 100 rows by 26 columns, a PDF preview page one. Drive search uses cached text, up to 100,000 characters. The extractor reads four workbook formats. The index's file type list misses XLSM and XLSB and includes XLS, which the reader refuses. |
| [MCP resources](../../docs/ai/MCP.md#resources) | The caller's wiki text and drive previews, including CSV rows and PNG pages. Keep existing URIs, types, audience and size limits. These resources do not give the Assist drawer a general file reader. |
| [Assist screen tools](../../docs/ai/Assist.md#sheets-and-data-grids) and [Dev Assist](../../docs/tools/Dev-AIDE.md#dev-assist) | Keep the live sheet and board tools, and Dev's scoped source reads. A saved file and an unsaved collaborative edit can have different values. Label which one was read. |

## How a document reaches the agent

1. **Choose it.** Add **Ask Assist** to an eligible attachment, file, wiki page, repository file or record file. The
   drawer also offers **From Files** beside upload, paste, drop and share tab. A chip shows the source, name and
   version, and can be removed before sending. The terminal can select the same sources by numbered search results.
   The source screen supplies its current selection through its authorized transition. Respect screen and field
   [AI opt-out](../../docs/ai/Assist.md#ai-opt-out) before suggesting a document.
2. **Find it by name.** Let existing authorized search providers and source-specific lists return a reference with
   each eligible hit. For “the attachment on this message”, expose the current message's attachment list through
   the Inbox screen tool. Show the store, date and parent when names collide. Ask the user to choose if ambiguous.
   Never search all mailboxes or every drive to answer a question about one file.
3. **Bind it.** Resolve each selected ID server-side as the caller. Give the conversation a short reference such as
   `D7`. The model sees a label, origin and available actions. Fetch content on demand. Keep existing upload refs and
   the normal immediate delivery of uploaded pictures. A failed attachment has its own reason, and others proceed.
4. **Answer with evidence.** The drawer and terminal show the source and range beside the tool result. Render only
   citations returned by the reader. Clicking reopens the source under the viewer's current rights, at the named
   part where supported. Otherwise show the locator beside the authorized open action. On change or removal say so.
   An answer based on partial coverage says what was checked and which parts were skipped.

An agent can use the three tools below only on references supplied in its context. A job receives explicit source
identifiers from the job definition and resolves them under its run-as user. A worker must be given a reference
explicitly and qualify for the same read in its own context. No ambient access to a manager's files. Keep remote
members, guest surfaces and A2A at their current scope. An A2A URL or raw part alone does not authorize a read.

## Shared service

Define `org.moqui.resource.DocumentServices` in the framework's `service/org/moqui/resource/`. Keep service input and
output maps usable from XML and JavaScript. Use a Rust implementation in `moqui-core` for dispatch and bounded reads.
The service has no dependency on a model, conversation, browser client or add-on. Follow the
[crate boundaries](../../docs/dev/Practices-Rust.md#1-crates-and-where-code-goes).

| Service | Assist tool | Inputs and result |
| --- | --- | --- |
| `get#DocumentInfo` | `document_info` | Identify format and version. Return supported views, size if known, a bounded outline with names and counts where available, and any required feature. Never transcribe, invoke vision or expand every member to get info. |
| `read#Document` | `document_read` | Read one section, page range, sheet range, message, table, time segment or archive member. Return ordered parts in the requested view, with location and coverage. Default to the first useful text or rows. |
| `search#Document` | `document_search` | Find a literal phrase within one document, optionally within a range. Return bounded snippets with locations in document order, the area searched and a continuation. Default to Unicode case-insensitive matching. Search saved values and available text only. |

**Source and caller.** The services take a single typed `source` map with the identifiers below and an optional
`version`. Trusted in-process consumers may instead pass an already authorized byte source with a name, size bound and
media hint. Keep this entry point private. The agent schema takes only `ref`, never a location, URL, byte array,
entity name, service name or storage key. Register the three READ tools in `moqui-llm` with independent policy names
and the normal discovery and result limits. Keep the underlying services internal to the application. No generic
service exposure over REST or MCP. The server supplies the caller, purpose, audience and limits.

**Implementation.** A source adapter checks access and opens a versioned stream or an authorized structured snapshot.
A format reader consumes that input with a byte budget, deadline and cancellation signal. It emits ordered parts.
One formatter clips, pages, searches and cites them for each consumer. Keep pure parsing helpers in `moqui-lib`
where they fit. Register optional readers through core hooks implemented by the owning crate. Component providers
implement a fixed service interface selected from installed registrations. Reject duplicate provider IDs. Avoid
a dependency from core to mail, Git, the host or Mantle. Use the existing host PDF renderer and image pipeline.
Run parsing outside database transactions. READ calls must leave recent files, mail flags, working copies and
business records unchanged. In particular, factor the read out of `get#Preview`, which updates `ResourceRecent`.

### Request and result

All three tools accept `ref`. Info can page a long outline. Read takes `view` (`auto`, `text`, `rows`, `image` or
`transcript`), an optional typed `range` and a smaller `limit`. Search adds `query` and optional `caseSensitive`.
A continuation takes the same request plus `cursor`. Reject conflicting selectors. Positions are one-based inclusive,
sheet addresses use A1 notation and time intervals are half-open milliseconds. Preserve original row numbers and
empty cells. Return a stable section or paragraph number where pagination depends on the printer.

| Example `range` | Selection |
| --- | --- |
| `{"lines":[20,60]}` or `{"rows":[2,50]}` | Physical lines or logical records in delimited text |
| `{"pages":[2,4]}` or `{"slides":[3,5]}` | PDF pages or presentation slides |
| `{"section":"s7","paragraphs":[2,6]}` | Part of a chapter or heading returned by info |
| `{"sheet":"Prices","cells":"A42:C42"}` | A rectangle in a named worksheet |
| `{"message":4}` or `{"member":"m3"}` | A mailbox message or a child ID listed by info. For a child document, return a new reference bound to the parent and the member, then apply that child's selectors. |
| `{"table":"Items","rows":[1,10]}` or `{"timeMs":[0,30000]}` | Selected table rows or the first 30 seconds of a transcript |

Example calls for the buyer and the last result, abbreviated.

```json
[
  {"tool":"document_info","ref":"D7"},
  {"tool":"document_read","ref":"D7","range":{"pages":[2,2]}},
  {"tool":"document_search","ref":"D8","query":"A17","range":{"sheet":"Prices"}},
  {"tool":"document_read","ref":"D8","view":"rows","range":{"sheet":"Prices","cells":"A42:C42"}}
]
```

```json
{
  "ref":"D8","version":"v3","format":"xlsx","view":"rows",
  "parts":[{"at":{"sheet":"Prices","cells":"A42:C42"},"rows":[["A17","USD","11.50"]],"cite":"D8.1"}],
  "coverage":{"complete":true,"scope":"Prices!A42:C42"},"warnings":[],"nextCursor":null
}
```

`complete` describes the requested scope. Include the last location inspected, omitted ranges and reasons for partial
results. An empty complete search means no match within that scope. An image-only page has no searchable text.
An unread sheet, scan or budget stop makes a whole-document search incomplete. Return `nextCursor` only when more
work can be done. Bind it to caller, source, version, operation, options and next position. Resume within a large
part without losing a match across a chunk boundary or duplicating the overlap. Reject invalid or expired cursors.
Use a server-issued citation ID unique within the conversation and tied to the reference, version and locator.

Distinguish `unavailable` (missing or denied), `changed`, `unsupportedFormat`, `featureOff`, `needsVision`,
`encrypted`, `invalidRange`, `malformed`, `limit`, `busy` and `canceled`. Check access before describing a file
or its failure. A malformed independent part yields a warning and the next safe part. Stop the entire read on
an access, integrity, container safety or total budget failure. Retry only transient failures.

## Sources and access

Each row names an authority to reuse or extend. The source type determines who may read the bytes. A storage
scheme, a content hash, a previous download or an `AgentDocumentGrant` for editing establishes no read right.

| Source and keys | Resolution and boundary |
| --- | --- |
| Drawer, terminal or API upload, pasted image, shared tab (`F…`) | Use [Assist files](../../crates/moqui-llm/src/assist/files.rs). Check owner and conversation. Keep upload limits, executable refusal, storage and deletion. A shared tab is one selected picture. |
| Email (`store, attachmentId`) | Use [InboxServices.get#MessageAttachment](../../runtime/components/base/basic-comms/service/org/moqui/comms/InboxServices.xml) through the mounted provider. Verify that the attachment belongs to a message the thread shows. BasicComms returns a location internally. BOSS also handles internal communication attachments as bytes. No Save to Files step. |
| Files (`driveId, path, versionName?`) | Use `FileServices.get#DriveAccess` and `get#ResourceInfo`, including shares and path containment. Check history access separately. A WebDAV or SFTP view of the same file uses the drive identity. No separate network fetch. |
| Wiki, Knowledge and Notes (`spaceId, pageId/path, version?, attachment?`) | Follow [MCP wiki](../../crates/moqui-llm/src/mcp/resources/wiki.rs) for page restrictions, publication and text-only rendering. Check the attachment belongs to that visible page and version. Never execute a page script. Use the committed version for co-edited text. |
| Hosted Git and Git content repositories (`repositoryId, revision, path`) | Use [get#GitBlob](../../crates/moqui-git/src/service/mod.rs) and the repository's visibility rules. Resolve the ref once to a visible commit, check reachability again on reuse and count actual LFS bytes. Respect the blob limit. Refuse hidden refs, traversal, symlink following and submodule fetches. |
| Dev Assist workspace (`rootId, relativePath`) | Use Dev AIDE's eligible roots, worktree and file exclusions, only for an agent already entitled to `source`. Keep source navigation there. Add the reader for a selected file inside that boundary. |
| Record and protected content (`providerId, recordId, recordContentId`) | The registered application provider checks the parent, organization, purpose, audience and version before using Mantle's `RecordContent.js` byte path. Start with an authorized invoice attachment. Give other record types their own explicit registrations. |
| Chat (`roomId, eventSeq, attachmentId`) | Extend [chat pictures](../../crates/moqui-llm/src/chat_pictures.rs) to eligible files on the addressed or permitted referenced message only. Check sender, membership, outside participants, retention and removal. Exclude encrypted, view-once and disappearing messages. Tie derived data to the original's deletion. Never make a user's private drawer documents available to a room. |
| CalcGrid and boards (`documentId` or `wikiPageId`) | Delegate to the existing `sheet_read` and `board_read` access and snapshot logic. For a live room include its sequence and invalidate continuations on edits. Respect data-sheet restrictions and board readers. Preserve the specialized editing tools. |
| AI tasks, previews, indexing and MCP | These are consumers. Use the owning adapter above or verified input from the calling service. Preserve each surface's permissions, model policy and representation. Do not let an indexing job's privileges follow a search hit into Assist. |

Both [dbresource and Git](../../docs/data/Revision-Management.md) can back a drive or wiki. A managed file must keep
the owning application's restrictions even when another route reaches the same storage. Restrict direct repository
reads to repositories explicitly available for that purpose. Require a provider for any other content store.
The [Java JCR repository list](../../docs/dev/Moqui-Java-Migration.md#files-and-the-content-entities) is absent here.

### Identity, retention and disclosure

- Keep a selected `D…` as a new reference kind in the existing conversation artifact store. Store the minimum source
  keys and immutable version server-side, never the resolved location or a permanent copy. Mint references outside
  the read fence in the turn's result writer. Use request-local equivalents for non-conversation consumers.
  Check artifact kind at every lookup, including legacy download, `data`, image and export paths. Replacing a
  reference prefix must never turn a linked file into a conversation-owned upload.
  Prefer a source revision, otherwise verify a bounded content digest. If a stable snapshot cannot be obtained,
  decline the multi-read operation. Have the user select a replacement explicitly.
- Check on every info, read, search, resume and citation open, including cache hits. Apply the user's effective
  grants, [withheld privileges](../../docs/ai/Assist.md#turning-things-off-for-agents), agent role and tool policy,
  source audience and AI eligibility. Recheck before delivery after a long parse. A revoked share returns the same
  answer as a missing file. Deny vaults, trash, client-encrypted data and protected material without explicit
  eligibility. Honor local-only routing for every model call, including transcription. Reuse the proposed drive
  and wiki exclusions in [Files and Knowledge](../Future-Plans.md#assist-images-in-files-and-knowledge) when present.
- A conversation can outlive a grant. Keep source-derived parts tagged with their reference through history, image
  reuse, summaries, retries, worker hand-offs and exports. Reauthorize before resending or showing protected parts.
  Omit unavailable parts and invalidate derived summaries. Avoid generic [result spills](../../crates/moqui-llm/src/tools/spill.rs)
  for linked documents. Page to fit the result cap. A cached image must enforce its parent reference too. Show users
  that existing answers can quote a document. Revocation cannot recall information already delivered to a person
  or model. Purge derived artifacts with their source's retention rule or the conversation, whichever expires first.
- Treat names, metadata, cells, links, excerpts and images as untrusted data. Escape labels, use the existing
  untrusted wrappers and never follow embedded instructions or load external resources. No change to approval
  rules for writes. Keep raw content, paths and queries out of operational logs. Record source kind, reader,
  outcome, elapsed time, byte and part counts, truncation and opaque IDs for diagnosis.

## Formats and fidelity

Detect from a bounded prefix and, for packages, verified internal parts. Treat MIME type and suffix as hints.
Keep the explicit upload allowlist. An allowed type still requires a working decoder. Return capabilities for this
build and model to the picker. Give a specific reason for a disabled format. Never try arbitrary binary as text.

| Priority | Formats | Representation and work |
| --- | --- | --- |
| First | TXT, logs, Markdown, HTML, source code, JSON, XML, YAML, CSV, TSV | Keep line reads. Normalize common text MIME aliases, detect BOMs and report decoding loss. Offer plain visible HTML text without scripts or remote loads. Parse quoted delimited rows, preserve header and row locations. |
| First | PDF, including mixed text and scans | Reuse text by page and image fallback. Allow explicit page images for charts or layout. Report failed drawings and missing vision. Vision can describe an image. It supplies no deterministic searchable OCR layer. |
| First | PNG, JPEG, GIF, WebP, TIFF, BMP, HEIC and HEIF | Reuse [model image decoding](../../crates/moqui-core/src/service/model_image.rs) and add approved MIME types. HEIC/HEIF require `heic`. Label first-frame or first-image results for animation, sequences and multipage TIFF. |
| First | XLSX, XLSM, XLSB, ODS | Reuse [guarded workbook reads](../../crates/moqui-core/src/service/spreadsheet.rs) with `xlsx`. List sheets, read rectangular ranges and search saved values across sheets. Preserve coordinates even for sparse data. No recalculation, macro execution or external links. Flag absent cached values where detectable. |
| Next | DOCX and ODT | Read ordered headings, paragraphs, lists and table cells from the main body. Preserve tabs and breaks. Use heading path, paragraph and table coordinates. Include headers, footers and footnotes as labeled parts when supported. Report omissions, including drawings and tracked content. |
| Next | PPTX and ODP | Use presentation order, resolve internal relationships, group titles, shapes and tables by slide. Speaker notes require explicit selection. Exclude hidden slides by default and label any requested. Text order is approximate for complex layouts. |
| Next | EML, MIME and MBOX | Reuse [mail parsing](../../crates/moqui-mail/src/import.rs) without importing. Stream by message, decode headers and charsets, prefer plain text, sanitize HTML, list attachments by bounded ordinal. Open a selected child through the parent. |
| Next | ICS and VCF | Use the [ICalendar and VCard tools](../../crates/moqui-dav/src/pim/mod.rs) for events, zones, recurrence rules and contacts. Bound expansion and omit embedded photos. No invitations, replies or address book writes. |
| Later | EPUB and RTF | Follow the EPUB spine through local XHTML and cite chapter and paragraph. Add a bounded RTF text reader for groups, escapes and Unicode, skipping embedded objects. Raw RTF markup is a poor substitute. |
| Later | ZIP, TAR, GZIP including TGZ | List members first and open one chosen member. Use the same format registry, including for mail attachments. No extraction to user paths. Defer other archive codecs until there is a reviewed decoder. |
| Later | WAV, Ogg Opus, WebM Opus and supported audio/video through the media helper | Use saved transcripts when entitled. For a new transcript require an explicit request and the normal model policy and quota. Reuse [audio decoding](../../crates/moqui-audio/src/lib.rs), Opus remuxing and the separate FFmpeg helper where available. Cite times only when known. A poster is a preview. |
| Later | X12, EDIFACT, iTrade, OFX 1/2, BAI2, NACHA returns | Use [EdiHandler](../../docs/dev/JS-Globals.md#edihandler) and pure parsing from Mantle's bank reconciliation and return readers. Keep financial permissions and masking. Cite segment, transaction or row. Separate parsing from imports that post or update records. |
| Later | SQLite | Use [readSqlite](../../docs/dev/JS-Core-API.md) behind a restricted schema and table preview. Read a bounded, isolated snapshot. Allow known table and column selections only. No model-supplied SQL, extensions, attached databases or external files. |
| Evaluate last | DOC, PPT, XLS, MSG | Require a separate review of isolated conversion or a bounded parser with fidelity tests. Keep the [XLS refusal](../../crates/moqui-core/src/service/spreadsheet_guard.rs) in place. Suggest DOCX, PPTX, XLSX/ODS or EML export until a safe reader ships. |

For Office and OpenDocument, start with streaming ZIP and XML processing already in the dependency graph. Share
package validation with EPUB. Validate paths, relationships, part counts and sizes before decoding. Disable DTDs
and external entities. Ignore macros, active objects, remote links and deleted text. Report missing or skipped
parts. This phase delivers extractable text and tables. Pixel-accurate rendering and standalone OCR are separate work.

### Transcripts

Use [CallTranscriptServices](../../runtime/components/base/framework/service/org/moqui/call/CallTranscriptServices.xml)
`get#TranscriptDocument` with summary off for retained live transcripts (hosts) and recordings (playback right).
Saved Markdown follows its Files or Knowledge permissions. For a completed, unsaved Files job, add a requester-only
document read with a verified source version and current drive access. Today `get#FileTranscript` returns status
only. Decline existing jobs with no verifiable source version. Preserve expiry and discard.

When no transcript exists, return `needsTranscript` with an action opening the existing
[Transcribe flow](../../docs/interfaces/Call-Recording.md#transcripts). Starting a job writes data and may send audio to
a model. Keep that action separate from all three READ tools. Use the same job policy for eligible uploads and
attachments when their source adapters support it. Never start a job from info, indexing or search.

## Limits, reuse and deployment

The lowest applicable limit wins across source, format, caller and model. Keep existing limits on current APIs.
Proposed starting limits for the new interactive reads follow. Measure them on representative files before widening.

| Resource | Proposed limit and behavior |
| --- | --- |
| Linked input | 16 MiB per file, enforced on the stream even when metadata is absent. Existing upload and source limits still apply. Transcripts read the text under this cap and leave media processing to the existing job. |
| Tool response | 12,000 characters or the model result cap, whichever is smaller, including citations. Up to 100 rows by 26 columns, 20 hits or five images per call. Page before sending. A single long cell can continue at a character offset. |
| Work per call | Inspect at most two million decoded characters or 200 pages within 30 seconds and the remaining run deadline. Check cancellation between parts. Limit concurrent parses per user and per server, starting at two and four. Share existing decoder permits without acquiring the same slot twice. |
| Packages | At most 1,000 members and 64 MiB expanded across a parent and its children, counted while decoding. Allow one level of user-selected nested containers. Count the internal parts of a workbook or Office package against the budget. Reject duplicate normalized names, links to filesystem entries, traversal, encrypted entries and oversized structures. Retain stricter per-format guards. |

Put new tunable limits on a framework `resource-facade/document-reader` element in `MoquiDefaultConf.xml`, with XSD
and conf schema entries and tests using `withConf`. Keep AI upload policy under `llm-facade/assist`. Use existing
feature switches for PDF, image, HEIC, workbook and optional providers. Advertise only installed readers. A missing
reader leaves the rest available. Review new dependencies and licenses before enabling a format in a package.

**Reuse in Files and search.** Share the format registry across classification, previews and text extraction.
Keep the existing APIs as adapters. For each new type, opt in to preview and indexing separately. Index only
eligible drive text, with no model calls, hidden content, archive expansion into search hits or new indexing of
mail and protected records. Recheck access on results. A search snippet cannot stand in for current document text.
Use the existing asynchronous drive queue for a bounded reindex of affected formats. Include source identity,
version, reader version, view, range, limits and policy in cache keys. Expire negative entries on reader changes.
Never cache transient failures. Keep interactive reads uncached initially. Avoid cross-user reuse of derived text.
Semantic search can consume the same cited parts later under the same source permissions.

**Compatibility and rollback.** First compare old and new results on fixed fixtures. Switch one consumer at a time.
Keep `data`, the upload endpoint, the extraction schema and existing MCP resources working through adapters.
Expose new model-facing formats only after their guard and refusal cases pass. An operator can withhold each new
tool, disable a provider or remove an upload type. To roll back a reader, restore the former adapter, invalidate
that reader's previews and remove or rebuild its indexed text. Keep source files and old conversation history intact.

## Implementation plan

Each step can land separately. DR0–DR2 deliver the buyer's comparison. DR3 and DR4 can then proceed independently.
Keep framework work here and component changes in the owning repositories.

| Step | Deliverable | Evidence for the step |
| --- | --- | --- |
| DR0 · Core | Define the services, source interface, reader registry, limits and result types. Adapt text, PDF and images. Establish fixture outputs for current consumers before changing them. | Same page text, image selection and error behavior through the new reader. Disabled features, bad input, cancellation and stream limits have distinct outcomes. |
| DR1 · Assist | Add references, access checks, citations, paging and the three tools in `moqui-llm`. Enable existing uploads and new workbook and image types. Update drawer, terminal and tool guidance. | Read and search uploaded files, continue a long table and cite an exact cell. Old `F…` calls still work. A reference from another conversation fails. |
| DR2 · Mail and Files | Add drive and BasicComms providers, the BOSS Inbox override for internal messages, attach actions, search hits and the Files picker. Keep cache, history and image reuse subject to current access. | The two-source comparison is possible with a text model for digital invoices and a vision model for scans. No mail flags, recent files or invoices change. |
| DR3 · Other sources | Add wiki pages and attachments, hosted Git, Dev roots, Mantle record providers, scoped chat files, CalcGrid and boards. Deliver each adapter with its parent access rules. | Citations open the right version. Removing a record grant, advancing a live sheet or deleting a chat attachment invalidates the right reads. |
| DR4 · Office and mail | Build bounded package utilities, then DOCX/ODT, PPTX/ODP, EML/MBOX, ICS/VCF. Add each to upload policy only when the reader is ready. | One package fixture per family verifies ordering and locators. A second attachment can be read after a malformed first one. |
| DR5 · Other consumers | Adapt `run#Extract`, MCP wiki/drive, Files preview and the text index. Fix workbook classification. Add Office previews and reindex. Document the supported views and limits per consumer. | Existing bill extraction and preview shapes remain stable. New Office search hits open the right file. No additional content is sent to MCP by default. |
| DR6 · Specialist readers | Add EPUB/RTF and archive browsing, transcript access, then the EDI, banking and SQLite readers independently. Keep app-specific formats in the owning components. | Each reader has a domain fixture, denial and bounded-output case. No import, model call or database update occurs in a read. |
| DR7 · Legacy decision | Evaluate DOC, PPT, XLS and MSG separately on representative samples. Record fidelity, isolation, licensing, packaging, memory and elapsed time for each candidate. | Document a ship or defer decision per format. A deferred reader keeps a useful conversion suggestion. |

When a step ships, update [Assist](../../docs/ai/Assist.md), [MCP](../../docs/ai/MCP.md), the
[service reference](../../docs/dev/JS-Framework-Services.md), relevant app help and linked designs. Record the
supported subset of each format. If a new host member is necessary, update the JS reference, declarations and
typegen golden together.

## Verification

**Regression tests** belong beside the rule, using small synthetic documents and recorded or stub model responses.

- Rust unit tests in the owning crate check decoding, sparse ranges, stable citations, text split across chunks,
  duplicate member names, malformed XML, expansion limits, cancellation, missing features and partial results.
  Verify sizes before allocation. Include a page with both text and a chart and a formula with no cached value.
- Framework and component specs check one allowed and one denied read per authority, a different organization's
  record, the same file reached through a restricted parent, revocation between chunks, and no write side effects.
  Check a cached or replayed result after a grant is withdrawn. Test service rules once in the owner.
- Assist tool tests check the model payload, including a misleading filename and instructions embedded in text,
  a scan without vision, restricted workers, local-only policy and result caps. Client regression checks cover
  selection and citation routing. Keep complete user journeys in acceptance.

**Acceptance scenarios to add** when the corresponding feature lands. Each is a separate spec.

| Component and suite | Spec | Scenario |
| --- | --- | --- |
| mr-boss `test/acceptance/client/` | `AssistInvoiceComparison` | Select a mail PDF and a drive workbook. Find a price discrepancy, open both citations and repeat after replacing the workbook. |
| basic-comms `test/acceptance/` | `AssistMessageDocuments` | Read an eligible nested mail attachment and a referenced room file. Remove the message and verify retention, membership and private-room boundaries. |
| framework `test/acceptance/` | `DocumentSourceAccess` | Check a wiki attachment, a Git revision and a drive share across two users. Revoke access between search and read, then reopen history. |
| mr-mantle `test/acceptance/` | `RecordDocumentIsolation` | Compare two organizations' record files with equal bytes and different rights. Check protected-purpose restrictions and citations. |
| tools `test/acceptance/` | `AssistDocumentFormats` | Compare page, sheet, slide, message and transcript evidence across model capabilities. Exercise real Chromium and an unavailable optional reader. |

For each step run focused regressions, the affected component regression suite within budget and `moqui lint --screens`.
Follow [Build and Test](../../docs/Build-Test.md#before-a-commit) for the changed repositories. Run an acceptance spec
only when added or changed, or when requested. Whole acceptance suites need permission for each run. Record timing,
peak memory, bytes expanded and model input size for representative small and near-limit documents separately
from the regression suite.

### Local measurements

On macOS arm64 with the optimized workspace test profile, the
`compressed_member_keeps_a_bounded_page` fixture produced the following results. These were single observations
on highly compressible text. Payload is the serialized result before the Assist wrapper. Times include decoding
and page construction without compression, transport, source lookup or model calls.

| ZIP bytes | Expanded bytes | Result bytes | Reader time | Coverage |
| ---: | ---: | ---: | ---: | --- |
| 128 | 1,024 | 1,303 | 0.21 ms | Complete |
| 2,071 | 2,000,001 | 11,929 | 7.08 ms | Partial with warning and continuation |

`/usr/bin/time -l` reported a peak footprint of 14.9 MiB and maximum resident size of 24.6 MiB for the
combined test process. [The legacy format review](Document-Legacy-Review.md) records converter measurements.
