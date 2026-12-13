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

//! Fitting a message to the mesh (plans/archive/Chat-Mesh.md §4.3): a text within the network's limit goes whole; a
//! longer one as up to [`MAX_PARTS`] numbered parts (`1/3 `), each cut on a character boundary (the radio counts bytes
//! and would cut inside a character, CM0), at a space where one is near; beyond that the last part ends with
//! [`MORE_NOTE`] and the rest is kept for `more`. A file, a picture or a place goes as a stub (`[photo, 2.1 MB]`), and
//! a poll as its question and the count of its options, cut to fit one part (`[poll: Lunch? (3 options)]`, CM16).

use moqui_core::service::chat_bridge::DeliveryRequest;

/// A MeshCore direct message's text, in bytes (companion firmware v1.18.0, `MAX_TEXT_LEN`); the adapter reads its
/// radio's traits, which say the same for MeshCore.
pub const DIRECT_MAX: usize = moqui_mesh::meshcore::TRAITS.direct_text_max;
/// A MeshCore direct message's text from the fourth attempt on, which carries two bytes more (CM0).
pub const DIRECT_MAX_LATE: usize = moqui_mesh::meshcore::TRAITS.direct_text_max_late;
/// The most parts one message goes as.
pub const MAX_PARTS: usize = 3;
/// The end of a message cut past its parts.
pub const MORE_NOTE: &str = " … (more in the app)";
/// The bytes a part's number takes (`1/3 `).
const LABEL: usize = 4;

/// What a text goes as: its parts, and what did not fit them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fitted {
    pub parts: Vec<String>,
    pub rest: Option<String>,
}

/// The longest start of `text` within `max` bytes that ends on a character boundary.
pub fn cut(text: &str, max: usize) -> &str {
    text.get(..text.floor_char_boundary(max.min(text.len())))
        .unwrap_or_default()
}

/// The start of `text` within `max` bytes, ended at a space when one is in its last third, and what is left.
fn chunk(text: &str, max: usize) -> (&str, &str) {
    if text.len() <= max {
        return (text, "");
    }
    let head = cut(text, max);
    let at = head
        .rfind(char::is_whitespace)
        .filter(|at| *at >= max * 2 / 3 && *at > 0)
        .unwrap_or(head.len());
    let (first, rest) = text.split_at(at);
    (first.trim_end(), rest.trim_start())
}

/// `text` fitted to `max` bytes a part. See the module notes.
pub fn fit(text: &str, max: usize) -> Fitted {
    let text = text.trim();
    if text.len() <= max {
        return Fitted {
            parts: vec![text.to_string()],
            rest: None,
        };
    }
    let room = max.saturating_sub(LABEL).max(1);
    let mut chunks: Vec<&str> = Vec::new();
    let mut left = text;
    // where the last chunk began: a message cut past its parts cuts that one again
    let mut last_from = left;
    while !left.is_empty() && chunks.len() < MAX_PARTS {
        last_from = left;
        let (first, rest) = chunk(left, room);
        chunks.push(first);
        left = rest;
    }
    let mut rest = None;
    if !left.is_empty() {
        // the last part ends with the note: what it holds is cut again to leave room for it
        let (first, more) = chunk(last_from, room.saturating_sub(MORE_NOTE.len()).max(1));
        chunks.truncate(MAX_PARTS - 1);
        chunks.push(first);
        rest = Some(more.to_string()).filter(|more| !more.is_empty());
    }
    let count = chunks.len();
    let parts = chunks
        .iter()
        .enumerate()
        .map(|(at, chunk)| {
            let note = if rest.is_some() && at + 1 == count {
                MORE_NOTE
            } else {
                ""
            };
            format!("{}/{count} {chunk}{note}", at + 1)
        })
        .collect();
    Fitted { parts, rest }
}

/// A size as a person reads it: `512 B`, `230 KB`, `2.1 MB`.
pub fn size_text(bytes: i64) -> String {
    const KB: i64 = 1024;
    const MB: i64 = 1024 * 1024;
    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < MB {
        format!("{} KB", (bytes + KB / 2) / KB)
    } else {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    }
}

/// A file as a stub: `[photo, 2.1 MB]`, `[file report.pdf, 230 KB]`.
pub fn stub(content_type: Option<&str>, file_name: Option<&str>, size: Option<i64>) -> String {
    let kind = content_type.unwrap_or_default().to_ascii_lowercase();
    let what = if kind.starts_with("image/") {
        "photo".to_string()
    } else if kind.starts_with("video/") {
        "video".to_string()
    } else if kind.starts_with("audio/") {
        "voice note".to_string()
    } else {
        match file_name.map(str::trim).filter(|name| !name.is_empty()) {
            Some(name) => format!("file {}", cut(name, 40)),
            None => "file".to_string(),
        }
    };
    match size.filter(|size| *size > 0) {
        Some(size) => format!("[{what}, {}]", size_text(size)),
        None => format!("[{what}]"),
    }
}

/// A poll as a stub within `max` bytes: `[poll: <question>? (<n> options)]`, its question on one line and cut, with
/// `…`, so the stub fits; with no room for any of it, `[poll (<n> options)]` (a part holds that whatever its sender).
pub fn poll_stub(question: &str, options: usize, max: usize) -> String {
    let question = question.split_whitespace().collect::<Vec<_>>().join(" ");
    let question = question.trim_end_matches('?').trim_end();
    let count = if options == 1 {
        "1 option".to_string()
    } else {
        format!("{options} options")
    };
    let head = "[poll: ";
    let tail = format!("? ({count})]");
    let room = max.saturating_sub(head.len() + tail.len());
    let asked = if question.len() <= room {
        question.to_string()
    } else {
        const MORE: &str = "…";
        let kept = cut(question, room.saturating_sub(MORE.len())).trim_end();
        if kept.is_empty() {
            return format!("[poll ({count})]");
        }
        format!("{kept}{MORE}")
    };
    if asked.is_empty() {
        return format!("[poll ({count})]");
    }
    format!("{head}{asked}{tail}")
}

/// What a message says on the mesh: its words, a place as a stub in place of its words and map link, a poll as its
/// stub in place of its question ([`poll_stub`], within `room` bytes, what one part leaves for the body), and a stub
/// for each file. `[message]` when there is nothing else. A place's coordinates go only when `coordinates` (its
/// sender lets their position go out on the mesh, CM8: [`super::positions::coordinates_allowed`]): `[location, Gate 3,
/// 45.12345,-111.45678]`; else its label alone, or `[location]`.
pub fn body_of(request: &DeliveryRequest, coordinates: bool, room: usize) -> String {
    let mut words: Vec<String> = Vec::new();
    match &request.location {
        Some(place) => {
            let label = place
                .get("label")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|label| !label.is_empty());
            let at = |key: &str| place.get(key).and_then(serde_json::Value::as_f64);
            let point = at("latitude")
                .zip(at("longitude"))
                .filter(|_| coordinates)
                .map(|(lat, lon)| format!("{lat:.5},{lon:.5}"));
            let parts: Vec<String> = label.map(str::to_string).into_iter().chain(point).collect();
            words.push(if parts.is_empty() {
                "[location]".to_string()
            } else {
                format!("[location, {}]", parts.join(", "))
            });
        }
        None => match &request.poll {
            Some(poll) => words.push(poll_stub(&poll.question, poll.options, room)),
            None => {
                if let Some(text) = request.text.as_deref().map(str::trim).filter(|text| !text.is_empty()) {
                    words.push(text.to_string());
                }
            }
        },
    }
    for file in &request.attachments {
        words.push(stub(
            file.content_type.as_deref(),
            file.file_name.as_deref(),
            file.file_size,
        ));
    }
    if words.is_empty() {
        "[message]".to_string()
    } else {
        words.join(" ")
    }
}
