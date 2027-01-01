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

//! A film as a document: frames of it, each a picture with its time, and what is said in it where that is in writing. The source
//! service reads it (`DocumentSourceServices.read#Film`), as the media helper alone decodes one; a part of it is chosen with
//! `timeMs`, and `limit` is how many frames. A model that hears is given the sound of a part too, where what is said is not in writing
//! or it asks for it (`view` `sound`).

use std::collections::BTreeMap;
use std::time::Duration;

use moqui_lib::json::{from_json, to_json};
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::{page, request_range, setting, Document, Instant, PdfStop, Permit, Result, ResultPage};

/// The frames of an answer when no count is asked, and at most: each costs a model a thousand tokens or so.
const FRAMES: u64 = 8;
const MOST_FRAMES: u64 = 16;
/// What is said is told in pieces of so many characters, each with its times.
const PIECE: usize = 500;
/// The longest part whose sound is given at once (`MediaServices.get#SoundPart`).
const SOUND_MOST_MS: u64 = 300_000;

/// A film that the caller may read: its size, and the keys it is opened by again.
#[derive(Clone, Debug, Default)]
pub struct Film {
    pub(super) bytes: usize,
    pub(super) source: Json,
}

type Told = BTreeMap<String, Value>;

pub(super) fn read(film: &Film, version: &str, request: &Json, stop: PdfStop) -> Result<ResultPage> {
    let _slot = Permit::take()?;
    let mut doc = opened(film, request, stop)?;
    let frames =
        if doc.info || doc.query.is_some() || matches!(doc.view.as_str(), "transcript" | "sound") || !doc.vision {
            0
        } else {
            request["limit"].as_u64().unwrap_or(FRAMES).clamp(1, MOST_FRAMES)
        };
    let mut asked = BTreeMap::from([
        ("source".to_string(), from_json(&film.source)),
        ("count".to_string(), from_json(&json!(frames))),
    ]);
    if doc.hearing && !doc.info && doc.query.is_none() {
        match doc.view.as_str() {
            "sound" => drop(asked.insert("sound".to_string(), Value::string("always"))),
            "auto" => drop(asked.insert("sound".to_string(), Value::string("wordless"))),
            _ => {}
        }
    }
    if let Some(part) = doc.range["timeMs"].as_array() {
        asked.insert("startMs".to_string(), from_json(&part[0]));
        asked.insert("endMs".to_string(), from_json(&part[1]));
    }
    let _authz = crate::context::ExecutionContext::with_current(crate::context::ExecutionContext::require_authz);
    let told = crate::screen::agent_tools::within_agent("assist", || {
        crate::service::call::sync_checked(
            "org.moqui.resource.DocumentSourceServices.read#Film",
            &asked,
            &Default::default(),
        )
    })
    .map_err(|_| "unavailable")?;
    lay(&mut doc, told)?;
    doc.check()?;
    // the count is of frames here, and not of the parts of a page
    let mut request = request.clone();
    if doc.query.is_none() {
        request.as_object_mut().map(|map| map.remove("limit"));
    }
    page::finish(&mut doc, &request, version)
}

fn opened(film: &Film, request: &Json, stop: PdfStop) -> Result<Document> {
    let op = request["op"].as_str().unwrap_or("read");
    let range = request_range(request)?;
    if range
        .as_object()
        .is_some_and(|keys| keys.keys().any(|key| key != "timeMs"))
        || !request["childRange"].is_null()
    {
        return Err("invalidRange");
    }
    let query = match op {
        "search" => Some(
            request["query"]
                .as_str()
                .filter(|text| !text.trim().is_empty() && text.len() <= 1024)
                .ok_or("invalidQuery")?
                .to_owned(),
        ),
        "info" | "read" => None,
        _ => return Err("invalidRange"),
    };
    let doc = Document {
        stop: Some(stop),
        deadline: Some(Instant::now() + Duration::from_secs(setting("timeout-seconds", 30).min(300) as u64)),
        info: op == "info",
        size_bytes: film.bytes,
        format: "video".to_string(),
        query,
        range,
        case_sensitive: request["caseSensitive"] == true,
        view: request["view"].as_str().unwrap_or("auto").into(),
        vision: request["vision"] != false,
        hearing: request["hearing"] == true,
        ..Document::default()
    };
    if !matches!(doc.view.as_str(), "auto" | "image" | "transcript" | "sound") {
        return Err("invalidView");
    }
    if doc.view == "sound" && !doc.hearing && !doc.info {
        return Err("needsHearing");
    }
    if doc.view == "image" && !doc.vision && !doc.info {
        return Err("needsVision");
    }
    Ok(doc)
}

/// What was read of the film as the parts of the document, in the order of their times.
fn lay(doc: &mut Document, mut told: Told) -> Result<()> {
    let frames = told.remove("frameList");
    let sounds = told.remove("soundList");
    let told = to_json(&Value::Map(told.into_iter().collect()));
    match told["reasonCode"].as_str().unwrap_or_default() {
        "" => {}
        "busy" => return Err("busy"),
        "timeout" => return Err("timeout"),
        "changed" => return Err("changed"),
        "featureOff" => return Err("featureOff"),
        "malformed" => return Err("malformed"),
        "invalidRange" => return Err("invalidRange"),
        "unsupportedFormat" => return Err("unsupportedFormat"),
        _ => return Err("unavailable"),
    }
    let words = told["wordsKind"].as_str().unwrap_or_default();
    let has_words = matches!(words, "transcript" | "subtitles");
    if told["hasVideo"] == true {
        doc.views.push("image");
    }
    if has_words {
        doc.views.push("transcript");
    }
    if doc.hearing && told["hasAudio"] == true {
        doc.views.push("sound");
    }
    // pictures alone are asked for: a model has to know that something is said, or it tells that nothing is
    let is_mute = doc.view == "image" && !doc.info && doc.query.is_none();
    if is_mute && has_words {
        doc.warn("Something is said in this part or elsewhere in the film: read it with view auto or transcript.");
    }
    let from = doc.range["timeMs"][0].as_u64().unwrap_or(0);
    let to = doc.range["timeMs"][1].as_u64().unwrap_or(u64::MAX);
    let is_long = to
        .min(told["durationMs"].as_u64().unwrap_or(u64::MAX))
        .saturating_sub(from)
        > SOUND_MOST_MS;
    let is_heard = doc.hearing && told["hasAudio"] == true && !doc.info && doc.query.is_none();
    let has_sound = matches!(&sounds, Some(Value::List(pieces)) if !pieces.is_empty());
    if is_heard && doc.view == "auto" && !has_words && is_long {
        doc.warn(
            "What is said is not in writing. Hear it before you answer about it: read again now with view sound and a range.timeMs of at most 5 minutes.",
        );
    } else if words == "preparing" && !has_sound {
        doc.warn("The film's subtitles are not taken out of it yet. Ask again in a minute for what is said.");
    } else if !has_words && !has_sound && told["hasAudio"] == true && doc.view != "image" {
        doc.warn("What is said is not in writing: the film has no subtitles, and the user made no transcript with Transcribe.");
    }
    if doc.info {
        let mut about = json!({"lengthMs":told["durationMs"],"width":told["width"],"height":told["height"],
            "sound":told["hasAudio"],"words":if has_words { words } else { "none" }});
        if let Some(title) = told["title"].as_str() {
            about["title"] = json!(title);
        }
        doc.outline.push(about);
        for chapter in told["chapterList"].as_array().into_iter().flatten().take(128) {
            doc.outline
                .push(json!({"timeMs":[chapter["startMs"], chapter["endMs"]],"title":chapter["title"]}));
        }
        return Ok(());
    }
    let mut looks = Vec::new();
    if let Some(Value::List(frames)) = frames {
        for frame in frames {
            let Value::Map(mut frame) = frame else { continue };
            let at = frame.get("atMs").map(to_json).and_then(|at| at.as_u64()).unwrap_or(0);
            if let Some(Value::Bytes(bytes)) = frame.swap_remove("content") {
                // the frame shown as the part begins may be from before it
                looks.push((at.max(from), bytes));
            }
        }
    }
    let mut heard = Vec::new();
    if let Some(Value::List(pieces)) = sounds {
        for piece in pieces {
            let Value::Map(mut piece) = piece else { continue };
            let ms = |name: &str| piece.get(name).map(to_json).and_then(|at| at.as_u64()).unwrap_or(0);
            let times = [ms("startMs"), ms("endMs")];
            if let Some(Value::Bytes(bytes)) = piece.swap_remove("content") {
                heard.push((times, bytes));
            }
        }
    }
    if doc.view == "sound" && heard.is_empty() {
        return Err(if told["hasAudio"] == true && is_long {
            "limit"
        } else {
            "invalidView"
        });
    }
    let said = if is_mute || doc.view == "sound" {
        &Json::Null
    } else {
        &told["lineList"]
    };
    let mut lines = pieces(said, if doc.query.is_some() { 0 } else { PIECE })
        .into_iter()
        .peekable();
    if looks.is_empty() && heard.is_empty() && lines.peek().is_none() && doc.query.is_none() {
        return Err(match words {
            "preparing" => "busy",
            _ if doc.view == "transcript" => "needsTranscript",
            // not known without the media helper, else a film of sound alone
            _ if is_mute && told["hasVideo"].is_null() => "featureOff",
            _ if is_mute && told["hasVideo"] == false => "invalidView",
            _ if !doc.vision && told["hasVideo"] == true => "needsVision",
            _ if has_words => "invalidRange",
            _ => "needsTranscript",
        });
    }
    let count = looks.len();
    let mut heard = heard.into_iter().peekable();
    for (at, bytes) in looks {
        while let Some((times, sound)) = heard.next_if(|(times, _)| times[0] <= at) {
            hear(doc, times, sound);
        }
        while let Some((times, text)) = lines.next_if(|(times, _)| times[0] < at) {
            doc.text(json!({"timeMs":times}), &text);
        }
        doc.push(json!({"timeMs":[at, at + 1]}), "image", json!(doc.images.len()));
        doc.images.push((format!("At {}", clock(at)), bytes));
    }
    for (times, sound) in heard {
        hear(doc, times, sound);
    }
    for (times, text) in lines {
        doc.text(json!({"timeMs":times}), &text);
    }
    if count > 0 {
        doc.warn("The pictures are single moments. For what happens between them, read a part of the film with range.timeMs.");
    }
    Ok(())
}

fn hear(doc: &mut Document, times: [u64; 2], bytes: Vec<u8>) {
    doc.push(json!({"timeMs":times}), "sound", json!(doc.sounds.len()));
    doc.sounds
        .push((format!("From {} to {}", clock(times[0]), clock(times[1])), bytes));
}

/// The lines put together to pieces of about `most` characters, with the times they cover, each line after its own time. None of
/// `most` 0, for a search. A pause parts them too.
fn pieces(lines: &Json, most: usize) -> Vec<([u64; 2], String)> {
    const PAUSE_MS: u64 = 15_000;
    let mut pieces: Vec<([u64; 2], String)> = Vec::new();
    for line in lines.as_array().into_iter().flatten() {
        let (Some(start), Some(end), Some(text)) =
            (line["startMs"].as_u64(), line["endMs"].as_u64(), line["text"].as_str())
        else {
            continue;
        };
        if most == 0 {
            pieces.push(([start, end.max(start + 1)], text.to_string()));
            continue;
        }
        let text = format!("{} {text}", clock(start));
        match pieces.last_mut() {
            Some((times, said)) if said.len() + text.len() < most && start < times[1] + PAUSE_MS => {
                times[1] = times[1].max(end);
                said.push('\n');
                said.push_str(&text);
            }
            _ => pieces.push(([start, end.max(start + 1)], text)),
        }
    }
    pieces
}

/// `1:02:03`, or `2:03` within the first hour.
fn clock(ms: u64) -> String {
    let seconds = ms / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
#[path = "film_tests.rs"]
mod tests;
