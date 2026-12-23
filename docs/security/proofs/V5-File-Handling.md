# V5 File Handling

The framework's status for each OWASP ASVS 5.0.0 requirement of chapter V5 at levels 1 to 3. The topic is in our words;
the requirement's own text is in [ASVS 5.0.0](https://github.com/OWASP/ASVS/tree/v5.0.0/5.0/en). How to read this
table, and what a status claims, is in the [index](README.md).

## V5.1 File Handling Documentation

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-5.1.1 | 2 | Documented upload types, sizes and safe serving | Application | none; the framework's own uploads: sizes in Attack-Surface-Files and -Web, any type, served by the inert-type and sandbox rule (map) | PASS: mr-pass V5FileHandling "v5.0.0-5.1.1: a forum upload of an undocumented type or an empty one is refused" |

## V5.2 File Upload and Content

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-5.2.1 | 1 | Upload size bounded to what server handles | Framework | a multipart text field stops at 1 MiB and a file past 256 KiB is written to disk as it arrives (`web/multipart.rs`; SEC-RTE-82 fixed); limits: `webapp-list/webapp[webroot]/web-protection/requests@max-upload`, `@max-body`, `@max-spool`, DAV `max-file`; as shipped a signed-in upload may be 2 GiB, which a deployment sets to what its disk holds | V5FileHandling "v5.0.0-5.2.1: a form's text field past its limit is refused with 413, one within it is read" |
| v5.0.0-5.2.2 | 1 | Upload extension and content match expected type | Application | `web/multipart.rs` `is_executable` under `webapp-list/webapp[webroot]@upload-executable-allow` false; image services decode by bytes; no extension-to-content check | - |
| v5.0.0-5.2.3 | 2 | Archive size and entry limits before expanding | Framework | counted before anything is unpacked: a zip data file and the zips in it, 1,000,000 entries and 64 GiB by its directory, and an entry larger than it says is refused (`load_feed/zip.rs` `ZipRoom`; SEC-DAT-91 fixed); a script's tar, read through once first, 1,000,000 entries and 4 GiB or the caller's limits (`script/host/archive.rs` `resource_extract_archive`); a spreadsheet, 10,000 parts and its byte limit (`service/spreadsheet.rs` `check_expanded_size`); an office or other zipped document (`document/formats/archive.rs` `open`); a CI archive, read through once first (`moqui-git/src/ci/runner/archive.rs` `check_limits`), and a single gzip stream, which has no size to read, the same way (`resource_gunzip`) | `a_zip_past_its_entries_or_bytes_is_refused_before_a_row_is_loaded` (`load_feed/tests.rs`), `resource_digests_archives_and_line_windows` (`script/runtime/framework_gaps_tests.rs`), `an_archive_unpacks_within_its_limits_and_only_files_directories_and_inner_links` (`moqui-git/src/ci/runner/tests.rs`), `a_zip_bomb_and_a_repeated_shared_string_are_refused_at_every_entry_point` (`service/spreadsheet.rs`); PASS: mr-pass SourceRules "v5.0.0-5.2.3: PASS unpacks no archive a visitor sends, only an operator's import" |
| v5.0.0-5.2.4 | 3 | Each user has a storage and file-count limit | Gap | met: rich-text images have both (conf rich-text-images max-per-user, max-bytes-per-user), chat has daily bytes, mailboxes a quota, share links a file and byte limit; not met: a drive's quotaBytes (FileServices.xml upload#Resource) is empty by default; no file count for a user | to write: black-box |
| v5.0.0-5.2.5 | 3 | Uploaded archives holding symlinks are refused | Gap | met: every unpacker skips or refuses links (script/host/archive.rs, load_feed/zip.rs, moqui-git ci/runner/archive.rs); not met: an archive with links can be uploaded and stored (drive, DAV, record files) | to write: black-box |
| v5.0.0-5.2.6 | 3 | Uploaded images over a pixel limit are refused | Gap | met wherever an image is decoded (service/images.rs limited_reader: 64 megapixels, 30,000 a side); not met: an image stored as a file is not measured, only its thumbnail is refused | images_tests.rs an_image_of_too_many_pixels_is_refused_from_its_header; images_heic_tests.rs an_image_past_the_limits_is_refused_before_its_decode |

## V5.3 File Storage

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-5.3.1 | 1 | Stored uploads never run as server code | Framework | a `.fancy` file is not written, moved, copied or uploaded under a wiki space without `DATABASE_ADMIN`, and a script page runs only from its space's own database place (`WikiServices.xml`, `Wiki.eecas.xml`; SEC-SCR-81 fixed); a screen's templated text renders only a component's own file (`screen/sri/sections.rs` `template_location_allowed`); a write at a location holding `#` is refused (`context/resource.rs` `refuse_cut_write`; SEC-PFS-82 fixed) | `WikiPageTypes` (framework spec) "with DATABASE_ADMIN a script page is written, and a user without it may not change or move it", "script pages run only from a space's own place in the database ..."; `resource/tests.rs` `a_write_at_a_location_with_a_hash_is_refused` (in-process) |
| v5.0.0-5.3.2 | 1 | File paths built from trusted data, not names | Framework | each feature that takes a name checks it: drives and share links (`resource/DrivePaths.js` `pathWithin`), DAV, SFTP and elFinder paths, an upload's name cut to its last part (`web/multipart.rs` `base_name`), a snapshot's name (`isSafeSinglePathSegment`), `print#ResourceDocument` (only `dbresource://` and `content://`; SEC-RTE-83 fixed); behind them the resource facade refuses a `..` in a `runtime://`, `component://` or `classpath://` location, but for one at the start of a `runtime://` one (the repository that holds the runtime), read or written (`context/locate.rs` `join`), and an `http` location goes under the outbound guard (1.3.6); a `file:` location is a whole path, which only code, conf and administrators give | `a_name_that_climbs_out_of_its_folder_is_refused` (`crates/moqui-core/src/context/resource/tests.rs`), `a_target_outside_the_volume_is_an_error_and_a_name_stays_inside_it` (`moqui-dav/src/elfinder/tests.rs`), framework spec `DrivePaths` |
| v5.0.0-5.3.3 | 3 | Unpacking ignores paths the user put in the archive | Framework | script/host/archive.rs safe_path refuses absolute and parent paths; the zip loader refuses such names and writes nothing; client and CI unpackers use plain paths | framework_gaps_tests.rs resource_digests_archives_and_line_windows (check that it covers a parent path, else to write: in-process) |

## V5.4 File Download

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-5.4.1 | 2 | Download name set by server in Content-Disposition | Framework | `web/mod.rs` `attachment_disposition`, `send_resource_response` (the given name or the location's last segment) | V5FileHandling "v5.0.0-5.4.2: a quote in a requested file name stays inside one Content-Disposition"; PASS: mr-pass V5FileHandling "v5.0.0-5.4.1: a download's file name is the server's, whatever the request names" |
| v5.0.0-5.4.2 | 2 | Served file names encoded against header injection | Framework | `web/mod.rs` `attachment_disposition`: `"`, `\`, `;` and controls replaced, `filename*=utf-8''` percent-encoded; mail attachments not read | V5FileHandling "v5.0.0-5.4.2: a quote in a requested file name stays inside one Content-Disposition"; PASS: mr-pass V5FileHandling "v5.0.0-5.4.2: a file's uploaded name cannot add a header or a parameter to its download" |
| v5.0.0-5.4.3 | 2 | Untrusted files scanned for malware | Gap | no scan hook for drives, DAV, SFTP or `upload#PublicShare` (map) | - |
