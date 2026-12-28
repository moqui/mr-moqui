/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! Bounded package directory and selected-member reads (plans/archive/Document-Reading.md).

use super::{charge, member_entry, Document, Result, EXPANDED, MEMBERS, MEMBER_BYTES, UNNAMED};
use std::borrow::Cow;
use std::collections::HashSet;
use std::io::{Cursor, Read};
use unicode_normalization::UnicodeNormalization;

pub(super) type Package<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

// Never extract into the filesystem. Refuse ambiguous names even on a case-insensitive host.
pub(super) fn safe(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 1024
        && !name.contains(['\\', ':'])
        && !name.chars().any(char::is_control)
        && name.split('/').all(|part| !matches!(part, "." | ".." | ""))
}

fn unique(names: &mut HashSet<String>, path: &str) -> Result {
    let name = path.strip_suffix('/').unwrap_or(path);
    if !safe(name) || !names.insert(name.nfc().collect::<String>().to_lowercase()) {
        return Err("malformed");
    }
    Ok(())
}

fn directory(bytes: &[u8]) -> Result<Package<'_>> {
    let archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "malformed")?;
    if archive.has_duplicate_names() || archive.offset() != 0 {
        return Err("malformed");
    }
    Ok(archive)
}

/// Check the first `count` entries, whose sizes `each` is given.
fn check_entries(archive: &Package<'_>, count: usize, mut each: impl FnMut(u64) -> Result) -> Result {
    let mut names = HashSet::new();
    for i in 0..count {
        let e = archive.by_index_data(i).map_err(|_| "malformed")?;
        if e.encrypted() {
            return Err("encrypted");
        }
        if e.is_symlink() {
            return Err("malformed");
        }
        unique(&mut names, &e.name().map_err(|_| "malformed")?)?;
        each(e.size())?;
    }
    Ok(())
}

pub(super) fn open<'a>(bytes: &'a [u8], doc: &mut Document) -> Result<Package<'a>> {
    let archive = directory(bytes)?;
    charge(doc, archive.len(), 0)?;
    check_entries(&archive, archive.len(), |size| {
        charge(doc, 0, size.try_into().map_err(|_| "limit")?)
    })?;
    Ok(archive)
}

fn warn_of_more(doc: &mut Document) {
    doc.warn(&format!("Only the first {MEMBERS} entries are listed"));
}

fn collect(input: impl Read, limit: usize, doc: &Document) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut input = input.take((limit + 1) as u64);
    let mut buf = [0; 16 * 1024];
    loop {
        doc.check()?;
        let n = input.read(&mut buf).map_err(|_| "malformed")?;
        if n == 0 {
            return Ok(out);
        }
        if out.len() + n > limit {
            return Err("limit");
        }
        out.extend_from_slice(&buf[..n]);
    }
}

pub(super) fn part(archive: &mut Package<'_>, name: &str, doc: &Document) -> Result<Vec<u8>> {
    let f = archive.by_name(name).map_err(|_| "malformed")?;
    let size = usize::try_from(f.size()).map_err(|_| "limit")?;
    if size > MEMBER_BYTES {
        return Err("limit");
    }
    let data = collect(f, size, doc)?;
    if data.len() != size {
        return Err("malformed");
    }
    Ok(data)
}

pub(super) fn list_zip(bytes: &[u8], selected: Option<&str>, doc: &mut Document) -> Result {
    // a list alone unpacks nothing, so what the entries say they take does not count, and it ends where a read is refused
    let is_list = doc.info && selected.is_none();
    let mut archive = if is_list { directory(bytes)? } else { open(bytes, doc)? };
    // A renamed Office file or EPUB retains its reader's restrictions on internal parts
    // (tracked changes, speaker notes and embedded objects).
    for entry in archive.file_names() {
        let name = entry.map_err(|_| "malformed")?.to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "[content_types].xml"
                | "_rels/.rels"
                | "word/document.xml"
                | "ppt/presentation.xml"
                | "xl/workbook.xml"
                | "xl/workbook.bin"
                | "meta-inf/manifest.xml"
                | "meta-inf/container.xml"
                | "content.xml"
        ) {
            return Err("unsupportedFormat");
        }
    }
    let count = archive.len().min(MEMBERS);
    if is_list {
        check_entries(&archive, count, |_| doc.check())?;
        if archive.len() > count {
            warn_of_more(doc);
        }
    }
    for i in 0..count {
        let e = archive.by_index_data(i).map_err(|_| "malformed")?;
        if e.is_dir() {
            continue;
        }
        let name = e.name().map_err(|_| "malformed")?.into_owned();
        if member_entry(doc, selected, i + 1, &name, Some(e.size() as usize)) {
            doc.member = Some((name.clone(), part(&mut archive, &name, doc)?));
            break;
        }
    }
    Ok(())
}

pub(super) fn compressed(ext: &str, bytes: &[u8], selected: Option<&str>, doc: &mut Document) -> Result {
    let expanded;
    let data = if ext == "tar" {
        bytes
    } else {
        let gz = flate2::read::MultiGzDecoder::new(bytes);
        let name = gz
            .header()
            .and_then(|h| h.filename())
            .and_then(|v| std::str::from_utf8(v).ok())
            .unwrap_or(UNNAMED)
            .to_owned();
        if !safe(&name) {
            return Err("malformed");
        }
        expanded = collect(gz, EXPANDED.saturating_sub(doc.expanded), doc)?;
        if ext == "gz" && !name.to_ascii_lowercase().ends_with(".tar") && expanded.get(257..262) != Some(b"ustar") {
            charge(doc, 1, expanded.len())?;
            if member_entry(doc, selected, 1, &name, Some(expanded.len())) {
                if expanded.len() > MEMBER_BYTES {
                    return Err("limit");
                }
                doc.member = Some((name, expanded));
            }
            return Ok(());
        }
        &expanded
    };
    // Count the whole stream, including padding and headers. Raw entries avoid following PAX,
    // GNU long names and sparse file metadata before applying our own limits. A list alone has the
    // long names, as most programs write them, and goes by what it does not list.
    let is_list = doc.info && selected.is_none();
    charge(doc, 0, data.len())?;
    let mut archive = tar::Archive::new(data);
    let mut names = HashSet::new();
    for (i, entry) in archive.entries().map_err(|_| "malformed")?.raw(!is_list).enumerate() {
        let file = entry.map_err(|_| "malformed")?;
        if is_list && i >= MEMBERS {
            warn_of_more(doc);
            break;
        }
        charge(doc, 1, 0)?;
        let kind = file.header().entry_type();
        if kind.is_pax_global_extensions() && is_list {
            continue;
        }
        let path = file.path_bytes();
        let raw = match std::str::from_utf8(&path) {
            Ok(raw) => Cow::Borrowed(raw),
            Err(_) if is_list => String::from_utf8_lossy(&path),
            Err(_) => return Err("malformed"),
        };
        if kind.is_dir() && raw == "./" {
            continue;
        }
        let name = raw.strip_prefix("./").unwrap_or(&raw).to_owned();
        unique(&mut names, &name)?;
        if kind.is_dir() {
            continue;
        }
        if !kind.is_file() {
            if is_list {
                doc.warn("Links and special files are not listed");
                continue;
            }
            return Err("unsupportedFormat");
        }
        let size = usize::try_from(file.size()).map_err(|_| "limit")?;
        if size > data.len() {
            return Err("malformed");
        }
        if member_entry(doc, selected, i + 1, &name, Some(size)) {
            if size > MEMBER_BYTES {
                return Err("limit");
            }
            let content = collect(file, size, doc)?;
            if content.len() != size {
                return Err("malformed");
            }
            doc.member = Some((name, content));
        }
    }
    if names.is_empty() {
        return Err("malformed");
    }
    Ok(())
}
