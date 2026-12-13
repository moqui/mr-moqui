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

//! The files Android shared into a compose (plans/archive/Comms-Messaging2.md §2, *Links*): a `SEND`'s pictures and videos,
//! which `SimComposeActivity` copied into its cache, moved here (`<state dir>/shared/<id>`, with `<id>.json` their
//! `{name, contentType, thumb}`) under random ids the `/sim` link names. The page shows each by its preview
//! (`sim_thread {shared}`) and sends it by its id (`sim_send` `files: [{shared}]`), which removes it only once the send
//! is taken. They go after a day, at the start too, and all of them are kept within [`SHARED_MAX_BYTES`]: a new share
//! makes room by removing the oldest. A file being sent is held ([`claim`]), so a second send of it (the composer shown
//! again meanwhile) is refused until the first is answered, and no share removes it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::state::Store;

/// The most files of a share (`SimComposeActivity` keeps to it too).
pub const FILES_MAX: usize = 5;
/// The most bytes the shared files keep in all: what is past it is not kept.
pub const SHARED_MAX_BYTES: u64 = 30 * 1024 * 1024;
/// How long a shared file not sent is kept, in seconds.
const SHARED_SECONDS: u64 = 86_400;
/// The longest preview kept (a `data:image/jpeg;base64,` URL of a small picture).
const THUMB_MAX: usize = 64 * 1024;

/// The shared files' directory.
fn dir(store: &Store) -> PathBuf {
    store.dir().join("shared")
}

/// Whether `id` is one of ours: 32 lowercase hex digits.
fn is_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// The shared files of a day ago removed (at the start, and before a share).
pub fn sweep(store: &Store) {
    let Ok(entries) = std::fs::read_dir(dir(store)) else {
        return;
    };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age.as_secs() > SHARED_SECONDS);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The bytes the shared files hold now.
fn held_bytes(dir: &Path) -> u64 {
    std::fs::read_dir(dir).map_or(0, |entries| {
        entries
            .flatten()
            .filter_map(|entry| entry.metadata().ok())
            .map(|meta| meta.len())
            .sum()
    })
}

/// The shared files being sent now, by id.
static IN_FLIGHT: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Hold `ids` for a send: false (nothing held) when one of them is held by another send already.
pub fn claim(ids: &[String]) -> bool {
    let mut held = IN_FLIGHT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let held = held.get_or_insert_with(HashSet::new);
    if ids.iter().any(|id| held.contains(&id.to_ascii_lowercase())) {
        return false;
    }
    held.extend(ids.iter().map(|id| id.to_ascii_lowercase()));
    true
}

/// `ids` let go once their send was answered.
pub fn release(ids: &[String]) {
    let mut held = IN_FLIGHT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(held) = held.as_mut() {
        for id in ids {
            held.remove(&id.to_ascii_lowercase());
        }
    }
}

/// Whether `id` is being sent now.
fn in_flight(id: &str) -> bool {
    IN_FLIGHT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .is_some_and(|held| held.contains(id))
}

/// Room made for `size` more bytes past `held`: the oldest shared files removed (never one of `keep`, nor one being
/// sent) until the new one fits. The bytes held after.
fn make_room(store: &Store, mut held: u64, size: u64, keep: &[String]) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir(store)) else {
        return held;
    };
    let mut files: Vec<(std::time::SystemTime, String, u64)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let meta = entry.metadata().ok()?;
            (is_id(&name) && !keep.contains(&name) && !in_flight(&name))
                .then(|| (meta.modified().unwrap_or(std::time::UNIX_EPOCH), name, meta.len()))
        })
        .collect();
    files.sort();
    for (_, id, len) in files {
        if held + size <= SHARED_MAX_BYTES {
            break;
        }
        let meta = std::fs::metadata(dir(store).join(format!("{id}.json"))).map_or(0, |meta| meta.len());
        remove(store, &id);
        log::info!("SIM texts: an older shared file was removed to make room for a new share");
        held = held.saturating_sub(len + meta);
    }
    held
}

/// A compose's payload for the link: its numbers and text as given, and its files moved into the shared files under new
/// ids (`files: [id]`).
pub fn compose_in(store: &Store, json: &Value) -> Value {
    let mut payload = json!({ "numbers": json["numbers"], "text": json["text"] });
    let ids = share_files(store, json["files"].as_array().map_or(&[][..], Vec::as_slice));
    if !ids.is_empty() {
        payload["files"] = json!(ids);
    }
    payload
}

/// Each file (`{path, name, contentType, thumb}`, at most [`FILES_MAX`]) moved into the shared files: their ids. The
/// oldest shared files make room for it; one that does not move, or still does not fit (larger than the whole), is left
/// out (logged; the Kotlin removes its copies).
fn share_files(store: &Store, files: &[Value]) -> Vec<String> {
    sweep(store);
    let dir = dir(store);
    let mut held = held_bytes(&dir);
    let mut ids = Vec::new();
    for file in files.iter().take(FILES_MAX) {
        let Some(path) = file["path"].as_str().filter(|path| !path.is_empty()) else {
            continue;
        };
        let size = std::fs::metadata(path).map_or(0, |meta| meta.len());
        if held + size > SHARED_MAX_BYTES {
            held = make_room(store, held, size, &ids);
        }
        if held + size > SHARED_MAX_BYTES {
            log::warn!("SIM texts: a shared file was not kept: it is larger than the shared files may hold");
            continue;
        }
        let mut bytes = [0u8; 16];
        if getrandom::fill(&mut bytes).is_err() {
            continue;
        }
        let id: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let thumb = file["thumb"]
            .as_str()
            .filter(|thumb| thumb.len() <= THUMB_MAX && thumb.starts_with("data:image/jpeg;base64,"));
        let meta = json!({ "name": file["name"].as_str().unwrap_or("file").chars().take(100).collect::<String>(),
            "contentType": file["contentType"].as_str().unwrap_or("application/octet-stream"), "thumb": thumb });
        let moved = std::fs::create_dir_all(&dir)
            .and_then(|()| {
                std::fs::rename(path, dir.join(&id))
                    .or_else(|_| std::fs::copy(path, dir.join(&id)).and_then(|_| std::fs::remove_file(path)))
            })
            .and_then(|()| std::fs::write(dir.join(format!("{id}.json")), meta.to_string()));
        match moved {
            Ok(()) => {
                held += size;
                ids.push(id);
            }
            Err(err) => {
                log::warn!("SIM texts: a shared file was not kept: {err}");
                remove(store, &id);
            }
        }
    }
    ids
}

/// A shared file's `{name, contentType, thumb}`; none for an id that is not one.
fn meta_of(store: &Store, id: &str) -> Option<Value> {
    let id = id.to_ascii_lowercase();
    if !is_id(&id) {
        return None;
    }
    let path = dir(store).join(&id);
    if !path.exists() {
        return None;
    }
    Some(
        std::fs::read(dir(store).join(format!("{id}.json")))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or(Value::Null),
    )
}

/// A shared file by its id, read and left (it goes once its send is taken, [`remove`]): `(content type, name, bytes)`;
/// none for an id that is not one.
pub fn read(store: &Store, id: &str) -> Option<(String, String, Vec<u8>)> {
    let meta = meta_of(store, id)?;
    let bytes = std::fs::read(dir(store).join(id.to_ascii_lowercase())).ok()?;
    Some((
        meta["contentType"]
            .as_str()
            .unwrap_or("application/octet-stream")
            .to_string(),
        meta["name"].as_str().unwrap_or("file").to_string(),
        bytes,
    ))
}

/// A shared file removed (sent, or its link refused).
pub fn remove(store: &Store, id: &str) {
    let id = id.to_ascii_lowercase();
    if !is_id(&id) {
        return;
    }
    let _ = std::fs::remove_file(dir(store).join(&id));
    let _ = std::fs::remove_file(dir(store).join(format!("{id}.json")));
}

/// The previews of shared files for the composer (`sim_thread {shared: [id]}`): `[{id, name, contentType, thumb}]`,
/// `thumb` a picture's small JPEG as a data URL, or null (a video); an id that is gone is left out.
pub fn previews(store: &Store, ids: &[Value]) -> Vec<Value> {
    ids.iter()
        .take(FILES_MAX)
        .filter_map(Value::as_str)
        .filter_map(|id| {
            let meta = meta_of(store, id)?;
            Some(
                json!({ "id": id.to_ascii_lowercase(), "name": meta["name"], "contentType": meta["contentType"],
                "thumb": meta["thumb"] }),
            )
        })
        .collect()
}
