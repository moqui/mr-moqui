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

//! The share target (plans/archive/Autofill-Tools.md §3.12, AT7): text, links, images and files any app shares to MR Moqui, in
//! every build (MainActivity's `SEND` and `SEND_MULTIPLE` filters; the build's own link hosts still open as links,
//! `links.rs`). MainActivity copies a share's files to the app's cache (another app's `content:` address only, within
//! the counts and sizes of `ShareRules.kt`); the share is kept here and the shell is told
//! (`moqui.sim.told("shared", {id, text, subject, files})`), whose Share to dialog offers Knowledge, a task, a chat room,
//! a mail and Files. A share is told again at each load of the shell for [`KEEP_MS`], so one that came before the shell
//! was ready reaches it; the shell takes each id once.
//!
//! The files never go to the page: the shell asks (`share_send`) and they are sent from here with the account's key,
//! to the user's Files (`FileServices.capture#File`, its Shared folder, as `multipart/form-data`) or as the images of
//! today's note in Knowledge (`capture#WikiPage` `images`). The copies are deleted once sent, when the person cancels,
//! and past [`FILES_KEEP_MS`] (MainActivity also sweeps copies an hour old a process left behind).

// The share target is Android's; it is tested on the desktop.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use moqui_client::app::Client;
use moqui_client::proxy::Request;
use serde_json::{json, Value};

/// The longest text taken, in characters.
pub(crate) const TEXT_MAX: usize = 20_000;
/// The most shares kept.
pub(crate) const KEPT_MAX: usize = 4;
/// How long a share is told again at each shell load.
pub(crate) const KEEP_MS: i64 = 120_000;
/// How long a share's files wait for the person's pick in Share to, then their copies go.
pub(crate) const FILES_KEEP_MS: i64 = 30 * 60_000;
/// The most files of one share (`ShareRules.FILES_MAX`).
pub(crate) const FILES_MAX: usize = 10;
/// The largest file, in bytes: what `FileServices.capture#File` takes (`ShareRules.FILE_MAX`).
pub(crate) const FILE_MAX: u64 = 20 * 1024 * 1024;
/// The images a note takes as its files (`capture#WikiPage`): their types, each at most this size, at most this many,
/// and this much in all, which the request's JSON body carries as base64 within the server's `max-body` (10 MiB).
pub(crate) const NOTE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];
pub(crate) const NOTE_IMAGE_MAX: u64 = 2 * 1024 * 1024;
pub(crate) const NOTE_IMAGES_MAX: usize = 20;
pub(crate) const NOTE_ALL_MAX: u64 = 7 * 1024 * 1024;
/// The types `capture#File` keeps of a shared file (its `SHARED` list, by their first bytes): Share to offers Files
/// only for these, and sends no other.
pub(crate) const FILE_TYPES: [&str; 18] = [
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/heic",
    "image/heif",
    "application/pdf",
    "text/plain",
    "text/csv",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    "application/vnd.oasis.opendocument.text",
    "application/vnd.oasis.opendocument.spreadsheet",
    "application/vnd.oasis.opendocument.presentation",
    "application/msword",
    "application/vnd.ms-excel",
    "application/vnd.ms-powerpoint",
];

/// Whether Files keeps a shared file of `content_type`.
pub(crate) fn files_keep(content_type: &str) -> bool {
    FILE_TYPES.contains(&content_type)
}
/// How long one file's upload may take.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(300);
/// The longest file name kept, in characters.
const NAME_MAX: usize = 120;

/// A file of a share: its copy in the app's cache, its name and type as the sending app gave them, and its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SharedFile {
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    pub(crate) content_type: String,
    pub(crate) size: u64,
}

/// A share kept: its id, the time it came, its text and subject, and its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shared {
    pub(crate) id: u64,
    pub(crate) at: i64,
    pub(crate) text: String,
    pub(crate) subject: String,
    pub(crate) files: Vec<SharedFile>,
}

/// The shares kept, and the next id.
#[derive(Default)]
pub(crate) struct Kept {
    next: u64,
    shares: VecDeque<Shared>,
}

static KEPT: Mutex<Kept> = Mutex::new(Kept {
    next: 0,
    shares: VecDeque::new(),
});

/// The copies of `files` deleted.
fn remove(files: &[SharedFile]) {
    for file in files {
        if let Err(err) = std::fs::remove_file(&file.path) {
            if err.kind() != std::io::ErrorKind::NotFound {
                log::warn!("Share: a shared file's copy was not deleted: {err}");
            }
        }
    }
}

/// A file name as a share keeps it: no folder, no control character, no `#` (a read stops there), at most
/// [`NAME_MAX`] characters; `file` when nothing is left.
pub(crate) fn clean_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = base
        .chars()
        .filter(|ch| !ch.is_control())
        .map(|ch| if ch == '#' || ch == '"' { '_' } else { ch })
        .collect();
    let clean = clean.trim().trim_start_matches('.').trim();
    let mut kept: String = clean.chars().take(NAME_MAX).collect();
    if kept.is_empty() {
        kept = "file".to_string();
    }
    kept
}

/// A media type as a share keeps it: `type/subtype` in lower case, of letters, digits and `.+-`; else
/// `application/octet-stream`.
pub(crate) fn clean_type(content_type: &str) -> String {
    let media = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let part = |text: &str| {
        !text.is_empty() && text.len() <= 100 && text.chars().all(|ch| ch.is_ascii_alphanumeric() || ".+-".contains(ch))
    };
    match media.split_once('/') {
        Some((kind, sub)) if part(kind) && part(sub) => media,
        _ => "application/octet-stream".to_string(),
    }
}

/// The files MainActivity copied, from its JSON `[{path, name, contentType}]`: each an absolute path in the app's
/// share folder (`.../share/<file>`) that is a file; its size the file's own, one past [`FILE_MAX`] dropped, and at most
/// [`FILES_MAX`]. A copy not taken is deleted.
pub(crate) fn files_of(json: &str) -> Vec<SharedFile> {
    let list = serde_json::from_str::<Value>(json)
        .ok()
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let mut files = Vec::new();
    for entry in list {
        let Some(path) = entry["path"].as_str().map(PathBuf::from) else {
            continue;
        };
        let in_share_folder = path.is_absolute()
            && path
                .parent()
                .and_then(|parent| parent.file_name())
                .is_some_and(|folder| folder == "share");
        if !in_share_folder {
            log::warn!("Share: a file not in the share folder is not taken");
            continue;
        }
        let size = match std::fs::metadata(&path) {
            Ok(meta) if meta.is_file() => meta.len(),
            _ => continue,
        };
        let file = SharedFile {
            path,
            name: clean_name(entry["name"].as_str().unwrap_or("")),
            content_type: clean_type(entry["contentType"].as_str().unwrap_or("")),
            size,
        };
        if size == 0 || size > FILE_MAX || files.len() >= FILES_MAX {
            remove(std::slice::from_ref(&file));
            continue;
        }
        files.push(file);
    }
    files
}

impl Kept {
    /// A share that came at `at`: kept, unless it has no text and no file; its text and subject clipped, control
    /// characters but new lines and tabs dropped; the oldest goes past [`KEPT_MAX`], its files' copies deleted.
    pub(crate) fn add(&mut self, text: &str, subject: &str, files: Vec<SharedFile>, at: i64) -> Option<Shared> {
        let clean = |text: &str, max: usize| -> String {
            text.chars()
                .filter(|ch| !ch.is_control() || *ch == '\n' || *ch == '\t')
                .take(max)
                .collect::<String>()
                .trim()
                .to_string()
        };
        let text = clean(text, TEXT_MAX);
        if text.is_empty() && files.is_empty() {
            return None;
        }
        self.next += 1;
        let shared = Shared {
            id: self.next,
            at,
            text,
            subject: clean(subject, 300),
            files,
        };
        self.shares.push_back(shared.clone());
        while self.shares.len() > KEPT_MAX {
            if let Some(old) = self.shares.pop_front() {
                remove(&old.files);
            }
        }
        Some(shared)
    }

    /// The shares still to tell at `now`, oldest first. A text's share goes after [`KEEP_MS`]; one with files is kept
    /// for the person's pick until [`FILES_KEEP_MS`], then its copies are deleted.
    pub(crate) fn fresh(&mut self, now: i64) -> Vec<Shared> {
        let mut gone = Vec::new();
        self.shares.retain(|shared| {
            let keep = if shared.files.is_empty() {
                KEEP_MS
            } else {
                FILES_KEEP_MS
            };
            let kept = now - shared.at < keep;
            if !kept {
                gone.extend(shared.files.iter().cloned());
            }
            kept
        });
        remove(&gone);
        self.shares
            .iter()
            .filter(|shared| now - shared.at < KEEP_MS)
            .cloned()
            .collect()
    }

    /// The share `id`, still kept at `now`.
    pub(crate) fn get(&mut self, id: u64, now: i64) -> Option<Shared> {
        self.fresh(now);
        self.shares.iter().find(|shared| shared.id == id).cloned()
    }

    /// The share `id` taken out; its copies deleted, but for those in `keep` (files that were not sent), which stay
    /// as the share's.
    pub(crate) fn done(&mut self, id: u64, keep: &[SharedFile]) {
        let Some(at) = self.shares.iter().position(|shared| shared.id == id) else {
            return;
        };
        let shared = &mut self.shares[at];
        let (left, sent): (Vec<SharedFile>, Vec<SharedFile>) =
            shared.files.drain(..).partition(|file| keep.contains(file));
        remove(&sent);
        if left.is_empty() {
            self.shares.remove(at);
        } else {
            shared.files = left;
        }
    }
}

/// Whether a share's files can be today's note's images (`capture#WikiPage` `images`): one to [`NOTE_IMAGES_MAX`]
/// images of [`NOTE_TYPES`], each at most [`NOTE_IMAGE_MAX`], [`NOTE_ALL_MAX`] in all.
pub(crate) fn note_fits(files: &[SharedFile]) -> bool {
    !files.is_empty()
        && files.len() <= NOTE_IMAGES_MAX
        && files
            .iter()
            .all(|file| NOTE_TYPES.contains(&file.content_type.as_str()) && file.size <= NOTE_IMAGE_MAX)
        && files.iter().map(|file| file.size).sum::<u64>() <= NOTE_ALL_MAX
}

/// What the shell is told of a share: its text and subject, and of its files only their names, types and sizes (never
/// their paths); `note` when they fit today's note.
pub(crate) fn told(shared: &Shared) -> Value {
    let files: Vec<Value> = shared
        .files
        .iter()
        .map(|file| {
            json!({ "name": file.name, "contentType": file.content_type, "size": file.size,
                    "files": files_keep(&file.content_type) })
        })
        .collect();
    json!({ "id": shared.id, "text": shared.text, "subject": shared.subject, "files": files,
            "note": note_fits(&shared.files) })
}

/// `text` as markdown that reads as itself: its marks escaped.
pub(crate) fn plain_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if "\\`*_[]<>#|".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// The address a share's image has in its note's markdown until `capture#WikiPage` points it at the page's file: an
/// https URL of a reserved name (`.invalid`), never fetched.
pub(crate) fn note_image_url(id: u64, index: usize) -> String {
    format!("https://shared.invalid/{id}/{index}")
}

/// The body of `capture#WikiPage` for a share's text and images (read from their copies): the text as plain markdown,
/// each image after it, and the images as `{url, contentType, data}`.
pub(crate) fn note_body(
    shared: &Shared,
    read: &dyn Fn(&SharedFile) -> std::io::Result<Vec<u8>>,
) -> Result<Value, String> {
    use base64::Engine;
    let mut markdown = plain_markdown(&shared.text);
    let mut images = Vec::new();
    for (index, file) in shared.files.iter().enumerate() {
        let bytes = read(file).map_err(|err| format!("{} was not read: {err}", file.name))?;
        let url = note_image_url(shared.id, index);
        let alt: String = file.name.chars().filter(|ch| !"[]()\\".contains(*ch)).collect();
        if !markdown.is_empty() {
            markdown.push_str("\n\n");
        }
        markdown.push_str(&format!("![{alt}]({url})"));
        images.push(json!({ "url": url, "contentType": file.content_type,
                            "data": base64::engine::general_purpose::STANDARD.encode(&bytes) }));
    }
    let title = if shared.subject.is_empty() {
        shared.files.first().map(|file| file.name.clone()).unwrap_or_default()
    } else {
        shared.subject.clone()
    };
    Ok(json!({ "markdown": markdown, "sourceTitle": title, "images": images }))
}

/// A `multipart/form-data` body of text `fields` and one file part `file`, with `boundary`.
pub(crate) fn multipart(boundary: &str, fields: &[(&str, &str)], file: (&str, &str, &[u8])) -> Vec<u8> {
    // a value in a quoted header parameter: no quote, no line break
    let quoted = |text: &str| -> String {
        text.chars()
            .map(|ch| if ch == '"' || ch == '\r' || ch == '\n' { '_' } else { ch })
            .collect()
    };
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{value}\r\n",
                quoted(name)
            )
            .as_bytes(),
        );
    }
    let (file_name, content_type, bytes) = file;
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
            quoted(file_name),
            quoted(content_type)
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

/// A random boundary that no part's bytes hold.
fn boundary_for(bytes: &[u8]) -> String {
    loop {
        let mut random = [0_u8; 16];
        if getrandom::fill(&mut random).is_err() {
            random = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos().to_le_bytes())
                .unwrap_or_default();
        }
        let boundary = format!(
            "moqui-share-{}",
            random.iter().map(|b| format!("{b:02x}")).collect::<String>()
        );
        if !bytes
            .windows(boundary.len())
            .any(|window| window == boundary.as_bytes())
        {
            return boundary;
        }
    }
}

/// A POST of the current account to the server's `path`, through the client's proxy with the account's key: the
/// answer's JSON, or the server's reason.
fn post(core: &Client, path: &str, content_type: &str, body: Vec<u8>) -> Result<Value, String> {
    let (account, key) = core.current().ok_or("Sign in to a server in the app first")?;
    let key = key.ok_or("This account has no key on this phone: sign in again")?;
    let request = Request {
        method: "POST".to_string(),
        path: path.to_string(),
        headers: vec![
            ("Accept".to_string(), "application/json".to_string()),
            ("Content-Type".to_string(), content_type.to_string()),
            ("X-Requested-With".to_string(), "XMLHttpRequest".to_string()),
        ],
        body,
    };
    let upstream = core
        .proxy()
        .send_within(
            &account.server,
            Some(&key),
            moqui_client_tauri::SHELL_ORIGIN,
            request,
            Some(UPLOAD_TIMEOUT),
        )
        .map_err(|err| err.to_string())?;
    let status = upstream.status;
    let bytes = upstream.body().map_err(|err| err.to_string())?;
    let answer = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
    if status >= 400 {
        let reason = answer["errors"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("HTTP {status}"));
        return Err(reason);
    }
    Ok(answer)
}

/// The share `id` sent where the person picked in Share to (`share_send`): `files`, each file to the user's Files
/// (`capture#File`, its Shared folder); `note`, the text and images to today's note in Knowledge; `drop`, nothing sent.
/// The copies sent (or dropped) are deleted; a file that failed stays for another try while the share is kept.
pub(crate) fn send(core: &Client, id: u64, to: &str) -> Result<Value, String> {
    let shared = moqui_lib::sync::lock(&KEPT)
        .get(id, now())
        .ok_or("That share is gone: share it again")?;
    match to {
        "drop" => {
            moqui_lib::sync::lock(&KEPT).done(id, &[]);
            Ok(json!({ "dropped": true }))
        }
        "note" => {
            if !note_fits(&shared.files) {
                return Err("These files do not fit a note: keep them in Files".to_string());
            }
            let body = note_body(&shared, &|file| std::fs::read(&file.path))?;
            let answer = post(
                core,
                "/rest/s1/moqui/wiki/capture",
                "application/json",
                body.to_string().into_bytes(),
            )?;
            moqui_lib::sync::lock(&KEPT).done(id, &[]);
            Ok(json!({ "wikiPageId": answer["wikiPageId"], "imagesKept": answer["imagesKept"] }))
        }
        "files" => {
            let mut kept = Vec::new();
            let mut failed = Vec::new();
            let mut skipped = Vec::new();
            let mut left = Vec::new();
            for file in &shared.files {
                // a type Files does not keep is not sent; its copy goes with the share's
                if !files_keep(&file.content_type) {
                    skipped.push(json!(file.name));
                    continue;
                }
                let sent = std::fs::read(&file.path)
                    .map_err(|err| format!("not read: {err}"))
                    .and_then(|bytes| {
                        let boundary = boundary_for(&bytes);
                        let body = multipart(
                            &boundary,
                            &[("contentType", &file.content_type), ("fileName", &file.name)],
                            (&file.name, &file.content_type, &bytes),
                        );
                        post(
                            core,
                            "/rest/s1/moqui/files/capture",
                            &format!("multipart/form-data; boundary={boundary}"),
                            body,
                        )
                    });
                match sent {
                    Ok(answer) => kept.push(answer["path"].clone()),
                    Err(err) => {
                        failed.push(json!({ "name": file.name, "error": err }));
                        left.push(file.clone());
                    }
                }
            }
            moqui_lib::sync::lock(&KEPT).done(id, &left);
            // a failed file stays for a Retry (the same call again) until FILES_KEEP_MS, or a drop
            Ok(json!({ "kept": kept, "failed": failed, "skipped": skipped }))
        }
        other => Err(format!("Not a place to share to: {other}")),
    }
}

fn now() -> i64 {
    moqui_client::vault::now_ms()
}

/// What another app shared (`Native.shared`): kept, and the shell told.
pub(crate) fn received(text: &str, subject: &str, files: Vec<SharedFile>) {
    let Some(shared) = moqui_lib::sync::lock(&KEPT).add(text, subject, files, now()) else {
        return;
    };
    tell(&shared);
}

/// The shell loaded: the shares still fresh are told again.
pub(crate) fn shell_loaded() {
    let fresh = moqui_lib::sync::lock(&KEPT).fresh(now());
    for shared in &fresh {
        tell(shared);
    }
}

fn tell(shared: &Shared) {
    match (crate::sim::tell_script("shared", &told(shared)), crate::native::host()) {
        (Some(script), Some(host)) => host.tell_call(&script),
        _ => log::debug!("Share: the shell is not shown yet; told when it loads"),
    }
}

#[cfg(test)]
#[path = "share_tests.rs"]
mod tests;
