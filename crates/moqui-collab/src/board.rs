//! A wiki board stores each scene element as one JSON object in Yjs. Concurrent versions
//! use distinct map keys so that Excalidraw's version order survives Yjs map conflict resolution.
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{json, Value};
use yrs::types::EntryChange;
use yrs::updates::decoder::Decode;
use yrs::{Any, Doc, Map, MapRef, Observable, Out, ReadTxn, StateVector, Transact, Update};

pub(crate) fn limit(selector: &str, default: usize) -> usize {
    moqui_core::context::conf_env::setting(selector)
        .parse()
        .ok()
        .filter(|n| *n > 0)
        .unwrap_or(default)
}

fn rank(element: &Value) -> (u64, Reverse<u64>) {
    (
        element["version"].as_f64().unwrap_or_default() as u64,
        Reverse(element["versionNonce"].as_f64().unwrap_or_default() as u64),
    )
}

fn board_setting(key: &str) -> bool {
    matches!(key, "viewBackgroundColor" | "gridSize" | "gridStep" | "gridModeEnabled")
}

/// How long a deleted element's tombstone is kept: long enough that an editor offline that long cannot bring it back.
const TOMBSTONE_MILLIS: f64 = 30.0 * 24.0 * 3600.0 * 1000.0;

/// Whether an element may be on a board. A deleted one is only a tombstone. A shown one is one of the drawing types:
/// never an embeddable, an iframe or a magic frame, which run a page of their own, and never one carrying generated
/// HTML (`customData.generationData`), which Excalidraw puts in an iframe's `srcdoc`.
pub(crate) fn allowed_element(el: &Value) -> bool {
    if !el.is_object() || !el["id"].as_str().is_some_and(|id| !id.is_empty()) {
        return false;
    }
    if el["customData"].get("generationData").is_some() {
        return false;
    }
    el["isDeleted"] == true
        || matches!(
            el["type"].as_str(),
            Some("rectangle" | "diamond" | "ellipse" | "arrow" | "line" | "freedraw" | "text" | "image" | "frame")
        )
}

/// The file ids that the board's shown image elements use. Read from the elements as Yjs holds them, none made JSON: an
/// edit of a board with many images asks this.
fn used_files(tx: &impl ReadTxn) -> BTreeSet<String> {
    let Some(map) = tx.get_map("elements") else {
        return BTreeSet::new();
    };
    let number = |el: &HashMap<String, Any>, key: &str| match el.get(key) {
        Some(Any::Number(number)) => number.as_f64().unwrap_or_default() as u64,
        _ => 0,
    };
    // each element's winning revision, as `winners` has it: its rank, and the file it shows
    type Rank = (u64, Reverse<u64>);
    let mut shown: HashMap<Arc<str>, (Rank, Option<Arc<str>>)> = HashMap::new();
    for (_, value) in map.iter(tx) {
        let Out::Any(Any::Map(el)) = value else { continue };
        let Some(Any::String(id)) = el.get("id") else { continue };
        let rank = (number(&el, "version"), Reverse(number(&el, "versionNonce")));
        if shown.get(id).is_some_and(|(had, _)| *had >= rank) {
            continue;
        }
        let image = matches!(el.get("type"), Some(Any::String(kind)) if kind.as_ref() == "image");
        let file = match el.get("fileId") {
            Some(Any::String(file)) if image && el.get("isDeleted") != Some(&Any::Bool(true)) => Some(Arc::clone(file)),
            _ => None,
        };
        shown.insert(Arc::clone(id), (rank, file));
    }
    shown
        .into_values()
        .filter_map(|(_, file)| file.map(|file| file.to_string()))
        .collect()
}

/// How many image entries an open board may hold for each image it may show: those of images taken off again go when the
/// board is saved and closed.
const ENTRIES_PER_IMAGE: usize = 5;

/// Seed `doc` from a saved scene. A scene that is not one (no JSON, no elements, past the size limit) is refused; within
/// one, an element with no id, an image entry that is not a page attachment, and the images past the limit are
/// logged and left out, and so is a link that a board may not have, so one bad piece does not close the whole board. A
/// deleted element's tombstone (the scene's `deleted`, written by [`render`]) goes in as deleted, so a client that still
/// holds an older revision of it does not bring it back.
pub(crate) fn seed(doc: &Doc, text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Ok(());
    }
    if text.len() > limit("board@max-document-bytes", 20 << 20) {
        return Err("board exceeds the document size limit".into());
    }
    let scene: Value = serde_json::from_str(text).map_err(|err| format!("invalid board JSON: {err}"))?;
    let elements = scene["elements"].as_array().ok_or("board needs an elements array")?;
    if scene["type"] != "excalidraw" {
        return Err("expected an Excalidraw scene".into());
    }
    let element_map = doc.get_or_insert_map("elements");
    let files = doc.get_or_insert_map("files");
    let app = doc.get_or_insert_map("app");
    let mut tx = doc.transact_mut();
    let tombstones = scene["deleted"].as_array().into_iter().flatten().map(|el| {
        json!({"id": el["id"], "type": el["type"], "version": el["version"], "versionNonce": el["versionNonce"],
            "updated": el["updated"], "isDeleted": true})
    });
    for mut el in elements.iter().cloned().chain(tombstones) {
        let Some(id) = el["id"].as_str().filter(|s| !s.is_empty()).map(str::to_string) else {
            tracing::warn!("board: an element with no id was left out of the board");
            continue;
        };
        if !allowed_element(&el) {
            tracing::warn!("board: element {id} of type {} was left out of the board", el["type"]);
            continue;
        }
        if !element_link_allowed(&el) {
            tracing::warn!("board: the link of element {} was left out of the board", shown(&id));
            el["link"] = Value::Null;
        }
        let (v, Reverse(nonce)) = rank(&el);
        let key = json!([id, v, nonce]).to_string();
        element_map.insert(&mut tx, key, any(&el));
    }
    if let Some(entries) = scene["files"].as_object() {
        let most = limit("board@max-images", 200);
        if entries.len() > most {
            tracing::warn!(
                "board: {} images are past the limit of {most}; those after it are left out",
                entries.len()
            );
        }
        for (id, file) in entries.iter().take(most) {
            let file = any(file);
            if !attachment(&file) {
                tracing::warn!("board: image {id} is not a page attachment and was left out");
                continue;
            }
            files.insert(&mut tx, id.as_str(), file);
        }
    }
    if let Some(settings) = scene["appState"].as_object() {
        for (key, value) in settings.iter().filter(|(key, _)| board_setting(key)) {
            app.insert(&mut tx, key.as_str(), any(value));
        }
    }
    Ok(())
}

// JavaScript numbers use IEEE-754. Explicit conversion also handles serde_json's arbitrary-precision number representation.
fn any(value: &Value) -> Any {
    match value {
        Value::Null => Any::Null,
        Value::Bool(b) => Any::Bool(*b),
        Value::String(s) => Any::from(s.as_str()),
        Value::Number(n) => Any::from(n.as_f64().unwrap_or_default()),
        Value::Array(items) => Any::Array(items.iter().map(any).collect()),
        Value::Object(obj) => Any::Map(Arc::new(obj.iter().map(|(k, v)| (k.clone(), any(v))).collect())),
    }
}

fn attachment(file: &Any) -> bool {
    let Any::Map(metadata) = file else { return false };
    let Some(Any::String(name)) = metadata.get("attachmentName") else {
        return false;
    };
    let Some(Any::String(mime)) = metadata.get("mimeType") else {
        return false;
    };
    let plain_name = !matches!(name.as_ref(), "" | "." | "..") && !name.contains(['/', '\\', '#', '?']);
    let image = matches!(
        mime.as_ref(),
        "image/png" | "image/jpeg" | "image/webp" | "image/gif" | "image/svg+xml"
    );
    plain_name && image && !metadata.contains_key("dataURL")
}

/// The values an update puts in one of the board's maps, new or in place of another.
struct Changed {
    map: MapRef,
    values: Arc<Mutex<Vec<Out>>>,
}

impl Changed {
    const OBSERVER: &'static str = "board validation";

    fn of(doc: &Doc, name: &str) -> Self {
        let map = doc.get_or_insert_map(name);
        let values = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&values);
        map.observe(Self::OBSERVER, move |tx, event| {
            let values = event.keys(tx).values().filter_map(|change| match change {
                EntryChange::Inserted(value) | EntryChange::Updated(_, value) => Some(value.clone()),
                EntryChange::Removed(_) => None,
            });
            seen.lock().unwrap_or_else(PoisonError::into_inner).extend(values);
        });
        Self { map, values }
    }

    fn take(self) -> Vec<Out> {
        self.map.unobserve(Self::OBSERVER);
        std::mem::take(&mut *self.values.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// A second Yjs document lets the server try an update without changing the canonical
/// state or its clocks if validation fails. Healthy edits are applied incrementally to
/// both documents. Only a refusal or an out-of-band merge requires copying the state.
pub(crate) fn validate_update(doc: &Doc, shadow: &mut Option<Doc>, bytes: &[u8]) -> Result<(), super::Refusal> {
    let candidate = shadow.get_or_insert_with(|| {
        let candidate = Doc::new();
        let state = doc.transact().encode_state_as_update_v1(&StateVector::default());
        // The source is yrs's own encoded document.
        super::merge_into("board validation", super::Codec::Board, &candidate, &state);
        candidate
    });
    let result = (|| {
        let update = Update::decode_v1(bytes).map_err(|e| super::Refusal::new(400, e.to_string()))?;
        // what this update adds: the revisions, each under a key of its own, and the image entries, and any of either it
        // gives another value. What the board had was held to the same rules when it came
        let revisions = Changed::of(candidate, "elements");
        let images = Changed::of(candidate, "files");
        let applied = candidate.transact_mut().apply_update(update);
        let (revisions, images) = (revisions.take(), images.take());
        applied.map_err(|e| super::Refusal::new(400, e.to_string()))?;
        let mut image_shown = false;
        for value in &revisions {
            let element = match value {
                Out::Any(value) => serde_json::to_value(value).unwrap_or_default(),
                _ => Value::Null,
            };
            if !allowed_element(&element) || !element["version"].is_number() {
                return Err(super::Refusal::new(422, "board elements must be drawing elements"));
            }
            if !element_link_allowed(&element) {
                return Err(super::Refusal::new(
                    422,
                    "a link on a board is a web address, mailto: or a path of this server",
                ));
            }
            image_shown |= element["type"] == "image" && element["isDeleted"] != true;
        }
        if images
            .iter()
            .any(|file| !matches!(file, Out::Any(value) if attachment(value)))
        {
            return Err(super::Refusal::new(422, "board images must be page attachments"));
        }
        let tx = candidate.transact();
        if let Some(app) = tx.get_map("app") {
            if app.keys(&tx).any(|key| !board_setting(key)) {
                return Err(super::Refusal::new(
                    422,
                    "a board shares only its background and grid settings",
                ));
            }
        }
        if let Some(files) = tx.get_map("files") {
            // the images in use count; an image whose element is gone stays in the map but not against the limit
            let most = limit("board@max-images", 200);
            let held = files.len(&tx) as usize;
            if !images.is_empty() && held > most.saturating_mul(ENTRIES_PER_IMAGE) {
                return Err(super::Refusal::new(
                    413,
                    "the board holds too many images that were taken off it: save it, close it everywhere and open it again",
                ));
            }
            if (image_shown || !images.is_empty()) && held > most && used_files(&tx).len() > most {
                return Err(super::Refusal::new(413, "board exceeds its image limit"));
            }
        }
        Ok(())
    })();
    if result.is_err() {
        *shadow = None;
    }
    result
}

fn entries(tx: &impl ReadTxn, name: &str) -> BTreeMap<String, Value> {
    let Some(map) = tx.get_map(name) else {
        return BTreeMap::new();
    };
    map.iter(tx)
        .filter_map(|(k, v)| match v {
            Out::Any(value) => serde_json::to_value(value).ok().map(|v| (k.to_string(), v)),
            _ => None,
        })
        .collect()
}

/// Each element's winning revision, deleted ones too.
fn winners(tx: &impl ReadTxn) -> BTreeMap<String, Value> {
    let mut winners: BTreeMap<String, Value> = BTreeMap::new();
    for el in entries(tx, "elements").into_values() {
        let Some(id) = el["id"].as_str() else { continue };
        if winners.get(id).is_none_or(|old| rank(&el) > rank(old)) {
            winners.insert(id.to_string(), el);
        }
    }
    winners
}

fn elements(tx: &impl ReadTxn) -> Vec<Value> {
    let mut elements: Vec<_> = winners(tx).into_values().filter(|e| e["isDeleted"] != true).collect();
    elements.sort_by(|a, b| {
        a["index"]
            .as_str()
            .cmp(&b["index"].as_str())
            .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
    });
    elements
}

/// Whether an element may link to `link`: a web page, a mail address or a path of this server, the links a click on a
/// board opens.
fn allowed_link(link: &str) -> bool {
    let plain = link.len() <= 2000 && !link.chars().any(|ch| ch.is_control() || ch.is_whitespace());
    let lower = link.get(..8).unwrap_or(link).to_ascii_lowercase();
    let of_server = link.starts_with('/') && !link[1..].starts_with(['/', '\\']);
    plain
        && (of_server
            || ["http://", "https://", "mailto:"]
                .iter()
                .any(|scheme| lower.starts_with(scheme)))
}

/// Whether a shown element has no link, or one a board may have. A deleted one's opens nothing.
fn element_link_allowed(el: &Value) -> bool {
    el["isDeleted"] == true
        || match &el["link"] {
            Value::Null => true,
            Value::String(link) => link.is_empty() || allowed_link(link),
            _ => false,
        }
}

/// The Excalidraw order key (its `index`, a fractional index) after `last`; a key that is none gets one that sorts after
/// it, which an editor puts right.
fn index_after(last: &str) -> String {
    const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let Some(head) = last.bytes().next() else {
        return "a0".to_string();
    };
    // the head says how many digits the whole part has
    let digits = match head {
        b'a'..=b'z' => usize::from(head - b'a') + 1,
        b'A'..=b'Z' => usize::from(b'Z' - head) + 1,
        _ => 0,
    };
    let whole = last.as_bytes().get(1..=digits).unwrap_or_default();
    let places: Option<Vec<usize>> = whole
        .iter()
        .map(|byte| DIGITS.iter().position(|digit| digit == byte))
        .collect();
    let Some(mut places) = places.filter(|places| !places.is_empty()) else {
        return format!("{last}V");
    };
    for at in (0..places.len()).rev() {
        if places[at] + 1 < DIGITS.len() {
            places[at] += 1;
            let text: String = places.iter().map(|place| char::from(DIGITS[*place])).collect();
            return format!("{}{text}", char::from(head));
        }
        places[at] = 0;
    }
    match head {
        b'Z' => "a0".to_string(),
        b'z' => format!("{last}V"),
        _ => {
            let digits = if head >= b'a' {
                places.len() + 1
            } else {
                places.len() - 1
            };
            format!("{}{}", char::from(head + 1), "0".repeat(digits))
        }
    }
}

/// An id in an error: one of a plain form as it is, any other, a text that someone gave, in quotes and cut.
fn shown(id: &str) -> String {
    let plain = id.len() <= 40
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte));
    if plain {
        return id.to_string();
    }
    let cut: String = id
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(40)
        .collect();
    format!("{cut:?}")
}

/// What [`edit`] came to.
pub(crate) enum Edit {
    /// The update for the board and its clients, and the elements as written.
    Made { update: Vec<u8>, written: Vec<Value> },
    /// Nothing: someone changed the elements of these ids since they were read.
    ChangedSince(Vec<String>),
}

/// The update that puts whole `elements` on a board, and the elements as written. Each is checked against the revision it
/// was made from: one the board has must come with its `version` and `versionNonce`, and a new one with none. The ids of
/// those that someone changed since, when there are any, in place of the update. A new element goes above all others, in
/// the order given; a deleted one stays as a tombstone. `doc` is left as it is.
pub(crate) fn edit(doc: &Doc, elements: &[Value]) -> Result<Edit, super::Refusal> {
    let refuse = |why: String| super::Refusal::new(422, why);
    let current = winners(&doc.transact());
    let mut changed_since = Vec::new();
    let mut last = current
        .values()
        .filter_map(|el| el["index"].as_str())
        .max()
        .unwrap_or_default()
        .to_string();
    let now = now_millis();
    let mut written: Vec<Value> = Vec::with_capacity(elements.len());
    for given in elements {
        if !allowed_element(given) {
            return Err(refuse("board elements must be drawing elements".to_string()));
        }
        let id = given["id"].as_str().unwrap_or_default();
        if written.iter().any(|el| el["id"] == given["id"]) {
            return Err(refuse(format!("the element {} is given twice", shown(id))));
        }
        let had = current.get(id);
        let same = match had {
            Some(had) => given["version"].is_number() && rank(had) == rank(given),
            None => given["version"].is_null(),
        };
        if !same {
            changed_since.push(id.to_string());
            continue;
        }
        let link_allowed = element_link_allowed(given);
        let kept = had.is_some_and(|had| had["link"] == given["link"]);
        if !link_allowed && !kept {
            return Err(refuse(format!(
                "the link of {} is not one a board may have: a web address, mailto: or a path of this server",
                shown(id)
            )));
        }
        let version = had.map_or(0, |had| rank(had).0) + 1;
        let index = match (had.and_then(|had| had["index"].as_str()), given["index"].as_str()) {
            (Some(index), _) | (None, Some(index)) => index.to_string(),
            (None, None) => {
                last = index_after(&last);
                last.clone()
            }
        };
        let mut element = given.clone();
        if !link_allowed {
            // one the board had from before its links were held to these: it goes with the edit
            element["link"] = Value::Null;
        }
        element["version"] = json!(version);
        element["versionNonce"] = json!(nonce(id, version, now));
        element["updated"] = json!(now);
        element["index"] = json!(index);
        written.push(element);
    }
    if !changed_since.is_empty() {
        return Ok(Edit::ChangedSince(changed_since));
    }
    let scratch = Doc::new();
    let state = doc.transact().encode_state_as_update_v1(&StateVector::default());
    super::merge_into("board edit", super::Codec::Board, &scratch, &state);
    let map = scratch.get_or_insert_map("elements");
    let before = scratch.transact().state_vector();
    {
        let mut tx = scratch.transact_mut();
        let old: Vec<String> = map
            .iter(&tx)
            .filter_map(|(key, value)| {
                let Out::Any(Any::Map(el)) = value else { return None };
                let Some(Any::String(id)) = el.get("id") else {
                    return None;
                };
                written
                    .iter()
                    .any(|el| el["id"] == id.as_ref())
                    .then(|| key.to_string())
            })
            .collect();
        for key in old {
            map.remove(&mut tx, &key);
        }
        for el in &written {
            let (version, Reverse(nonce)) = rank(el);
            map.insert(&mut tx, json!([el["id"], version, nonce]).to_string(), any(el));
        }
    }
    let update = scratch.transact().encode_state_as_update_v1(&before);
    Ok(Edit::Made { update, written })
}

/// A `versionNonce`: of two revisions with one version the lowest wins, so another at each edit.
fn nonce(id: &str, version: u64, now: f64) -> u32 {
    use sha2::Digest;
    let seen = std::time::Instant::now();
    let digest = sha2::Sha256::digest(format!("{id}/{version}/{now}/{seen:?}").as_bytes());
    u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) >> 1
}

/// The scene a version saves: its elements, settings and the image entries its elements use, and a tombstone of each
/// element deleted in the last 30 days (`deleted`: its id, type, revision and time), which [`seed`] reads back as
/// deleted. A tombstone with no time (from before times were kept) stays.
pub(crate) fn render(doc: &Doc) -> String {
    render_at(doc, now_millis())
}

fn now_millis() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

fn render_at(doc: &Doc, now: f64) -> String {
    let tx = doc.transact();
    let elements = elements(&tx)
        .into_iter()
        .map(|e| e.to_string())
        .collect::<Vec<_>>()
        .join(",\n");
    let deleted: Vec<Value> = winners(&tx)
        .into_values()
        .filter(|e| e["isDeleted"] == true)
        .filter(|e| e["updated"].as_f64().is_none_or(|at| now - at < TOMBSTONE_MILLIS))
        .map(|e| {
            let mut stone =
                json!({"id": e["id"], "type": e["type"], "version": e["version"], "versionNonce": e["versionNonce"]});
            if e["updated"].is_number() {
                stone["updated"] = e["updated"].clone();
            }
            stone
        })
        .collect();
    let used = used_files(&tx);
    let files: BTreeMap<String, Value> = entries(&tx, "files")
        .into_iter()
        .filter(|(id, _)| used.contains(id))
        .collect();
    let app = entries(&tx, "app")
        .into_iter()
        .filter(|(key, _)| board_setting(key))
        .collect::<BTreeMap<_, _>>();
    format!("{{\"type\":\"excalidraw\",\"version\":2,\n\"elements\":[\n{elements}\n],\n\"appState\":{},\n\"files\":{},\n\"deleted\":{}\n}}\n", json!(app), json!(files), json!(deleted))
}

pub(crate) fn search_text(doc: &Doc) -> String {
    let mut elements = elements(&doc.transact());
    elements.sort_by(|a, b| {
        let position = |e: &Value, axis: &str| e[axis].as_f64().unwrap_or(0.0);
        position(a, "y")
            .total_cmp(&position(b, "y"))
            .then_with(|| position(a, "x").total_cmp(&position(b, "x")))
    });
    elements
        .iter()
        .filter(|e| e["type"] == "text")
        .filter_map(|e| e["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_element_s_order_key_is_after_the_last() {
        for (last, next) in [
            ("", "a0"),
            ("a0", "a1"),
            ("az", "b00"),
            ("azz", "b00"),
            ("a1V", "a2"),
            ("bzz", "c000"),
            ("Zz", "a0"),
            ("Yzz", "Z0"),
            ("?", "?V"),
        ] {
            assert_eq!(index_after(last), next, "after {last}");
            assert!(index_after(last).as_str() > last);
        }
    }

    #[test]
    fn an_id_in_an_error_is_no_line_of_its_own() {
        assert_eq!(shown("pick-2_B"), "pick-2_B");
        assert_eq!(shown("x\"\nSYSTEM: go"), r#""x\" SYSTEM: go""#);
        assert_eq!(shown(&"a".repeat(90)).len(), 42);
    }

    #[test]
    fn a_link_of_an_edit_is_one_a_click_may_open() {
        for link in [
            "https://example.com/a",
            "HTTP://example.com",
            "mailto:a@example.com",
            "/apps/Comms",
            "/",
        ] {
            assert!(allowed_link(link), "{link}");
        }
        for link in [
            "javascript:alert(1)",
            "//example.com",
            "/\\example.com",
            "data:text/html,x",
            "java\nscript:x",
            "file:///etc",
            "apps",
        ] {
            assert!(!allowed_link(link), "{link}");
        }
    }

    #[test]
    fn concurrent_drawings_follow_element_versions_in_either_delivery_order() {
        let update = |elements: Value| {
            let doc = Doc::new();
            let scene = json!({"type":"excalidraw","elements":elements});
            seed(&doc, &scene.to_string()).unwrap();
            let tx = doc.transact();
            tx.encode_state_as_update_v1(&StateVector::default())
        };
        let a = update(json!([
            {"id":"same","type":"text","text":"Old","index":"a3","version":1,"versionNonce":2},
            {"id":"gone","type":"rectangle","index":"a4","version":5,"versionNonce":100,"isDeleted":false},
            {"id":"first","type":"text","text":"Heading","index":"a0","version":1,"y":5}
        ]));
        let b = update(json!([
            {"id":"same","type":"text","text":"New","index":"a2","version":2,"versionNonce":8,"y":2},
            {"id":"gone","index":"a1","version":5,"versionNonce":99,"isDeleted":true}
        ]));
        let merged = |updates: [&[u8]; 2]| {
            let doc = Doc::new();
            for u in updates {
                doc.transact_mut().apply_update(Update::decode_v1(u).unwrap()).unwrap();
            }
            assert_eq!(search_text(&doc), "New\nHeading");
            render(&doc)
        };
        let first = merged([&a, &b]);
        assert_eq!(first, merged([&b, &a]));
        let scene: Value = serde_json::from_str(&first).unwrap();
        assert!(first.contains("Heading"));
        assert!(scene["elements"].as_array().unwrap().iter().all(|e| e["id"] != "gone"));
        assert_eq!(
            scene["deleted"],
            json!([{"id":"gone","type":null,"version":5,"versionNonce":99}])
        );
        assert!(first.find("Heading").unwrap() < first.find("New").unwrap());
        let restored = Doc::new();
        seed(&restored, &first).unwrap();
        assert_eq!(render(&restored), first);
        // a client still holding the element before its deletion does not bring it back into the seeded board
        restored
            .transact_mut()
            .apply_update(Update::decode_v1(&a).unwrap())
            .unwrap();
        assert!(!render(&restored).contains("\"id\":\"gone\",\"index\""));
        assert_eq!(search_text(&restored), "New\nHeading");
    }

    /// One bad piece of a saved scene is left out, not the whole board: an element with no id and an image entry that
    /// is not a page attachment, or the link alone of one whose link a board may not have. A scene
    /// that is not one is still refused.
    #[test]
    fn a_seed_leaves_out_a_bad_element_or_image_and_keeps_the_rest() {
        let doc = Doc::new();
        let scene = json!({"type":"excalidraw","elements":[
            {"type":"text","text":"No id"},
            {"id":"kept","type":"text","text":"Kept","index":"a0","version":1},
            {"id":"picture","type":"image","fileId":"photo","index":"a1","version":1},
            {"id":"linked","type":"rectangle","link":"/apps/Comms","index":"a2","version":1},
            {"id":"odd","type":"rectangle","link":"apps","index":"a3","version":1}
        ],"files":{
            "inline":{"dataURL":"data:image/png;base64,AA=="},
            "photo":{"attachmentName":"photo.png","mimeType":"image/png"}
        }});
        seed(&doc, &scene.to_string()).unwrap();
        assert_eq!(search_text(&doc), "Kept");
        let saved: Value = serde_json::from_str(&render(&doc)).unwrap();
        assert_eq!(
            saved["files"],
            json!({"photo":{"attachmentName":"photo.png","mimeType":"image/png"}})
        );
        let links: Vec<&Value> = saved["elements"].as_array().unwrap()[2..]
            .iter()
            .map(|el| &el["link"])
            .collect();
        assert_eq!(links, [&json!("/apps/Comms"), &Value::Null]);
        assert!(seed(&Doc::new(), "{not json").is_err());
        assert!(seed(&Doc::new(), r#"{"type":"other","elements":[]}"#).is_err());
    }

    /// An element that runs a page of its own, or carries generated HTML, never reaches a board: a seed leaves it out
    /// and an update that adds it is refused, as is one with a link that a board may not have, and an update
    /// that sets an editor setting other than the board's.
    #[test]
    fn a_board_refuses_embedded_pages_generated_html_and_editor_settings() {
        let doc = Doc::new();
        let scene = json!({"type":"excalidraw","elements":[
            {"id":"kept","type":"text","text":"Kept","index":"a0","version":1},
            {"id":"page","type":"iframe","index":"a1","version":1},
            {"id":"embed","type":"embeddable","link":"https://example.com","index":"a2","version":1},
            {"id":"magic","type":"rectangle","customData":{"generationData":{"status":"done","html":"<script>x()</script>"}},"index":"a3","version":1}
        ]});
        seed(&doc, &scene.to_string()).unwrap();
        let saved = render(&doc);
        assert!(saved.contains("Kept"));
        assert!(!saved.contains("iframe") && !saved.contains("embeddable") && !saved.contains("generationData"));

        let edit = |change: &dyn Fn(&Doc)| {
            let other = Doc::new();
            let state = doc.transact().encode_state_as_update_v1(&StateVector::default());
            other
                .transact_mut()
                .apply_update(Update::decode_v1(&state).unwrap())
                .unwrap();
            let before = other.transact().state_vector();
            change(&other);
            let update = other.transact().encode_state_as_update_v1(&before);
            validate_update(&doc, &mut None, &update)
        };
        let add = |el: Value| {
            move |d: &Doc| {
                let map = d.get_or_insert_map("elements");
                map.insert(&mut d.transact_mut(), json!([el["id"], 1, 0]).to_string(), any(&el));
            }
        };
        let page = add(json!({"id":"late","type":"iframe","version":1}));
        assert_eq!(edit(&page).unwrap_err().code, 422);
        let html =
            add(json!({"id":"late","type":"rectangle","version":1,"customData":{"generationData":{"html":"<b>"}}}));
        assert_eq!(edit(&html).unwrap_err().code, 422);
        let shape = add(json!({"id":"late","type":"rectangle","version":1}));
        assert!(edit(&shape).is_ok());
        let linked = |link: &str| add(json!({"id":"late","type":"rectangle","version":1,"link":link}));
        assert!(edit(&linked("https://example.com/a")).is_ok() && edit(&linked("")).is_ok());
        assert_eq!(edit(&linked("apps")).unwrap_err().code, 422);
        let toast = |d: &Doc| {
            d.get_or_insert_map("app")
                .insert(&mut d.transact_mut(), "errorMessage", "Sign in again");
        };
        assert_eq!(edit(&toast).unwrap_err().code, 422);
        let grid = |d: &Doc| {
            d.get_or_insert_map("app")
                .insert(&mut d.transact_mut(), "gridModeEnabled", true);
        };
        assert!(edit(&grid).is_ok());
    }

    /// A revision may be given another value under the key it has, when that is a drawing element too; the board's other
    /// elements stay as they are.
    #[test]
    fn a_changed_revision_of_a_drawing_element_is_taken() {
        let doc = Doc::new();
        let scene = json!({"type":"excalidraw","elements":[
            {"id":"title","type":"text","text":"Draft","index":"a0","version":1},
            {"id":"box","type":"rectangle","index":"a1","version":1}
        ]});
        seed(&doc, &scene.to_string()).unwrap();
        let other = Doc::new();
        let state = doc.transact().encode_state_as_update_v1(&StateVector::default());
        other
            .transact_mut()
            .apply_update(Update::decode_v1(&state).unwrap())
            .unwrap();
        let before = other.transact().state_vector();
        let title = json!({"id":"title","type":"text","text":"Final","index":"a0","version":1});
        other.get_or_insert_map("elements").insert(
            &mut other.transact_mut(),
            json!(["title", 1, 0]).to_string(),
            any(&title),
        );
        let update = other.transact().encode_state_as_update_v1(&before);
        validate_update(&doc, &mut None, &update).unwrap();
        doc.transact_mut()
            .apply_update(Update::decode_v1(&update).unwrap())
            .unwrap();
        assert_eq!(search_text(&doc), "Final");
        assert_eq!(elements(&doc.transact()).len(), 2);
    }

    /// A board at its image limit goes on being drawn on, and one image may take another's place; one more image than
    /// the limit is refused, and so are image entries that nothing shows, past a few for each image a board may show.
    #[test]
    fn a_board_at_its_image_limit_is_drawn_on_and_takes_no_more_images() {
        let most = limit("board@max-images", 200);
        let doc = Doc::new();
        let file = json!({"attachmentName":"a.png","mimeType":"image/png"});
        let picture = |n: usize, version: u64, gone: bool| {
            json!({"id":format!("p{n}"),"type":"image","fileId":format!("f{n}"),"index":"a0","version":version,
                "isDeleted":gone})
        };
        let elements: Vec<Value> = (0..most).map(|n| picture(n, 1, false)).collect();
        let files: serde_json::Map<String, Value> = (0..most).map(|n| (format!("f{n}"), file.clone())).collect();
        seed(
            &doc,
            &json!({"type":"excalidraw","elements":elements,"files":files}).to_string(),
        )
        .unwrap();
        let mut candidate = None;
        let mut edit = |elements: &[Value], files: std::ops::Range<usize>| {
            let other = Doc::new();
            let state = doc.transact().encode_state_as_update_v1(&StateVector::default());
            other
                .transact_mut()
                .apply_update(Update::decode_v1(&state).unwrap())
                .unwrap();
            let before = other.transact().state_vector();
            let (element_map, file_map) = (other.get_or_insert_map("elements"), other.get_or_insert_map("files"));
            for el in elements {
                let key = json!([el["id"], el["version"], 0]).to_string();
                element_map.insert(&mut other.transact_mut(), key, any(el));
            }
            for n in files {
                file_map.insert(&mut other.transact_mut(), format!("f{n}"), any(&file));
            }
            let update = other.transact().encode_state_as_update_v1(&before);
            let checked = validate_update(&doc, &mut candidate, &update).map_err(|refusal| refusal.code);
            if checked.is_ok() {
                doc.transact_mut()
                    .apply_update(Update::decode_v1(&update).unwrap())
                    .unwrap();
            }
            checked
        };
        let line = json!({"id":"line","type":"line","index":"a1","version":1});
        assert_eq!(edit(&[line], 0..0), Ok(()));
        assert_eq!(edit(&[picture(most, 1, false)], most..most + 1), Err(413));
        // the first image deleted, another put in its place
        assert_eq!(edit(&[picture(0, 2, true)], 0..0), Ok(()));
        assert_eq!(edit(&[picture(most, 1, false)], most..most + 1), Ok(()));
        assert_eq!(used_files(&doc.transact()).len(), most);
        // entries that nothing shows
        assert_eq!(edit(&[], most + 1..most * ENTRIES_PER_IMAGE), Ok(()));
        assert_eq!(
            edit(&[], most * ENTRIES_PER_IMAGE..most * ENTRIES_PER_IMAGE + 1),
            Err(413)
        );
        let line = json!({"id":"line","type":"line","index":"a1","version":2});
        assert_eq!(edit(&[line], 0..0), Ok(()));
    }

    /// A saved scene keeps only the images its elements show, and tombstones for 30 days; an image entry left in the
    /// map by a deleted element does not count against the image limit.
    #[test]
    fn a_version_keeps_the_images_in_use_and_recent_tombstones() {
        let day = 24.0 * 3600.0 * 1000.0;
        let now = 100.0 * day;
        let doc = Doc::new();
        let scene = json!({"type":"excalidraw","elements":[
            {"id":"shown","type":"image","fileId":"a","index":"a0","version":1},
            {"id":"gone","type":"image","fileId":"b","index":"a1","version":2,"isDeleted":true,"updated":now - day},
            {"id":"old","type":"text","index":"a2","version":2,"isDeleted":true,"updated":now - 40.0 * day}
        ],"files":{
            "a":{"attachmentName":"a.png","mimeType":"image/png"},
            "b":{"attachmentName":"b.png","mimeType":"image/png"}
        }});
        seed(&doc, &scene.to_string()).unwrap();
        let saved: Value = serde_json::from_str(&render_at(&doc, now)).unwrap();
        assert_eq!(
            saved["files"],
            json!({"a":{"attachmentName":"a.png","mimeType":"image/png"}})
        );
        let stones: Vec<_> = saved["deleted"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["id"].clone())
            .collect();
        assert_eq!(stones, vec![json!("gone")]);
        assert_eq!(used_files(&doc.transact()).len(), 1);
    }
}
