# Legacy document readers

> Archived 2026-12-21. DR7 concluded with conversion guidance for DOC, PPT, XLS and MSG. See the
> [service reference](../../docs/dev/JS-Framework-Services.md#documentservices) for supported formats and
> [Future Plans](../Future-Plans.md#assist-document-reading) for the conditions for revisiting direct reads.

**2026-12-21 · DR7 decision for [Document Reading](Document-Reading.md#implementation-plan).** Defer
direct DOC, PPT, XLS and MSG reads. Preserve the original file and suggest exporting a copy. No converter,
runtime dependency or exception to the workbook guard is part of this decision.

## Evidence and decision by format

| Input | Existing facilities and conversion sample | Decision |
| --- | --- | --- |
| DOC | A 9,216-byte Word 97 document with two paragraphs, generated from RTF, retained “Pricing” and “Unit price 11.50” in DOCX. Conversion took 1.88 s and peaked at 247 MiB. | Offer DOCX or PDF. Verify text boxes, tables, tracked edits, notes and embedded objects before considering a converter. |
| PPT | A 124,928-byte PowerPoint 97 file with one text box, generated from a flat ODP, retained “Pricing 11.50” on slide one in PPTX. Conversion took 1.59 s and peaked at 251 MiB. | Offer PPTX or PDF. A larger comparison needs slide order, hidden slides, notes, charts and drawing text. |
| XLS | The 6,656-byte [Calc fixture](../../crates/moqui-calc/src/testdata/formulas.xls) converted to XLSX in 1.60 s at 189 MiB. The output preserved the first sheet's amounts 120.5 and 80, formula `SUM(B2:B3)` and saved result 200.5. | Offer XLSX or ODS. Keep the [XLS refusal](../../crates/moqui-core/src/service/spreadsheet_guard.rs) and [regression](../../crates/moqui-calc/src/book_tests.rs). The current calamine path materializes a whole BIFF workbook and can expand shared strings before a row or output cap takes effect. |
| MSG | The mail reader consumes RFC messages and MBOX. The existing CFB library reads compound storage but supplies no mapping for MAPI properties, rich text, recipients or nested attachments. No MSG fixture or applicable converter in this checkout. No timing or fidelity evidence. | Offer EML. Revisit with a bounded MAPI reader and fixtures covering Unicode, encoded rich text, named properties and nested mail. |

## How these figures were obtained

One invocation per format on macOS with LibreOffice 7.2.4.1, headless, with an isolated profile in
`target/doc-reading/legacy`. The DOC and PPT inputs were created with the same installation. For each conversion
use `/usr/bin/time -l` on `soffice -env:UserInstallation=file:///absolute/path/to/profile --headless --norestore --convert-to <type> <input>`.
Check the resulting ZIP parts for the text, slide and cell values above. Memory is the process maximum resident
set size, rounded to MiB. These are single observations on small, trusted files. The profile was already initialized.
They give no upper bound on runtime or memory and no evidence for arbitrary documents or other platforms.

## What shipping would require

The current Rust dependencies calamine 0.39 and cfb 0.16 use MIT licenses. The converter's installed LICENSE
lists MPL 2.0 and third-party notices. No copy ships with the server. Bundling would require reviewing the exact
build, notices, source distribution requirements and support for each package and OS. A private profile alone
provides no filesystem or network isolation. A service would need a separate restricted process, no network,
macros or external updates, immutable input, disposable output, enforced memory, CPU, size and time limits,
cancellation and cleanup. Conversion can recalculate values, so any derived file must be labeled and checked
independently before using it as evidence. Prefer a deterministic bounded reader when available.
