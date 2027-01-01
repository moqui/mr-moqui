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

//! Signed, short lived continuations. Each call first reopens and checks the source.
//! A cursor carries only a part index and a character position within it.

use super::{blob_id, json, setting, Document, Json, Result, ResultPage};
use crate::script::host::{check_grant, make_grant};
// Use the same purpose-key lifecycle as queued services, with a separate label.
fn keys() -> Result<crate::seal::keyring::SigningKeys> {
    use crate::seal::keyring::SERVER_GRANT;
    const LABEL: &str = "moqui document cursor v1";
    #[cfg(test)]
    let keys = crate::seal::keyring::signing_keys(SERVER_GRANT, LABEL, || Ok(zeroize::Zeroizing::new(vec![7; 32])));
    #[cfg(not(test))]
    let keys = crate::user::purpose_keys(SERVER_GRANT, LABEL);
    keys.map_err(|_| "busy")
}

fn signature(request: &Json, version: &str, format: &str) -> String {
    let mut args = request.clone();
    if let Some(map) = args.as_object_mut() {
        map.remove("cursor");
    }
    let user = crate::user::current_user_id().ok().flatten();
    blob_id(json!([user, version, format, args]).to_string().as_bytes())
}

fn position(request: &Json, signature: &str) -> Result<(usize, usize)> {
    if request["cursor"].is_null() {
        return Ok((0, 0));
    }
    let cursor = request["cursor"].as_str().ok_or("invalidCursor")?;
    let (pos, tag) = cursor.split_once(':').ok_or("invalidCursor")?;
    if !keys()?
        .verifying()
        .any(|(_, key)| check_grant(&blob_id(key), &format!("{signature}:{pos}"), tag))
    {
        return Err("invalidCursor");
    }
    let (part, offset) = pos.split_once('.').ok_or("invalidCursor")?;
    Ok((
        part.parse().map_err(|_| "invalidCursor")?,
        offset.parse().map_err(|_| "invalidCursor")?,
    ))
}

fn continuation(signature: &str, index: usize, offset: usize) -> Result<String> {
    let pos = format!("{index}.{offset}");
    let token = make_grant(&blob_id(keys()?.signing_key()), &format!("{signature}:{pos}"), 900).ok_or("busy")?;
    Ok(format!("{pos}:{token}"))
}

/// Search the whole logical part before paging it. Unicode lowercase expansions must not turn
/// byte offsets in the folded text into offsets inside a character in the original.
fn hit(part: &Json, query: &str, sensitive: bool) -> Option<Json> {
    let body = part["text"]
        .as_str()
        .map_or_else(|| part["rows"].to_string(), str::to_owned);
    let pos = if sensitive {
        body[..body.find(query)?].chars().count()
    } else {
        let index = body.to_lowercase().find(query)?;
        let mut bytes = 0;
        body.chars()
            .take_while(|c| {
                let before = bytes;
                bytes += c.to_lowercase().map(char::len_utf8).sum::<usize>();
                before <= index
            })
            .count()
            .saturating_sub(1)
    };
    let start = pos.saturating_sub(120);
    let excerpt: String = body.chars().skip(start).take(query.chars().count() + 240).collect();
    Some(json!({"at":part["at"],"text":excerpt,"matchChar":pos+1}))
}

fn chars(value: &Json) -> usize {
    value.to_string().chars().count()
}

pub(super) fn finish(doc: &mut Document, request: &Json, version: &str) -> Result<ResultPage> {
    let signature = signature(request, version, &doc.format);
    let (start, mut offset) = position(request, &signature)?;
    let limit = if doc.query.is_some() { 20 } else { 100 };
    let limit = request["limit"].as_u64().unwrap_or(limit).clamp(1, limit) as usize;
    let cap = setting("result-chars", 12000)
        .min(12000)
        .min(request["maxChars"].as_u64().unwrap_or(12000).min(12000) as usize);
    let reference = request["ref"].as_str().unwrap_or("document");
    if doc.cut {
        doc.warn("Reading stopped at the document limit. Narrow the requested range.");
    }
    let mut result = json!({"format":doc.format,"ref":reference,"version":version,"views":doc.views,
        "coverage":{"complete":false,"scope":doc.range},"warnings":doc.warnings,"nextCursor":null});
    if doc.info {
        result["sizeBytes"] = json!(doc.size_bytes);
    }
    let mut left = cap.saturating_sub(chars(&result) + 165);
    let mut selected = Vec::new();
    let mut next = None;
    let mut images = Vec::new();
    let mut sounds = Vec::new();
    let query = doc.query.as_ref().map(|q| {
        if doc.case_sensitive {
            q.clone()
        } else {
            q.to_lowercase()
        }
    });
    let parts = if doc.info { &doc.outline } else { &doc.parts };
    for (index, original) in parts.iter().enumerate().skip(start) {
        doc.check()?;
        let mut part = match &query {
            Some(q) => match hit(original, q, doc.case_sensitive) {
                Some(hit) => hit,
                None => continue,
            },
            None => original.clone(),
        };
        if !doc.info {
            part["cite"] = json!(format!("{reference}.{}.{index}.{offset}", &signature[..12]));
        }
        if selected.len() >= limit {
            next = Some(continuation(&signature, index, 0)?);
            break;
        }
        if offset > 0 {
            let text = part["text"]
                .as_str()
                .map_or_else(|| part["rows"].to_string(), str::to_owned);
            part.as_object_mut().ok_or("malformed")?.remove("rows");
            part["text"] = json!(text.chars().skip(offset).collect::<String>());
            part["startChar"] = json!(offset + 1);
        }
        if chars(&part) + 1 > left {
            if !selected.is_empty() {
                next = Some(continuation(&signature, index, 0)?);
                break;
            }
            if doc.info {
                return Err("limit");
            }
            let text = part["text"]
                .as_str()
                .map_or_else(|| part["rows"].to_string(), str::to_owned);
            part.as_object_mut().ok_or("malformed")?.remove("rows");
            part["text"] = json!("");
            part["continued"] = json!(true);
            let room = left.saturating_sub(chars(&part) + 1);
            let mut used = 0;
            let slice: String = text
                .chars()
                .take_while(|c| {
                    used += match c {
                        '"' | '\\' | '\n' | '\r' | '\t' => 2,
                        c if c.is_control() => 6,
                        _ => 1,
                    };
                    used <= room
                })
                .collect();
            if slice.is_empty() {
                return Err("limit");
            }
            next = Some(continuation(&signature, index, offset + slice.chars().count())?);
            part["text"] = Json::from(slice);
        }
        if let Some(image) = part["image"]
            .as_u64()
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| doc.images.get(i))
        {
            images.push(image.clone());
            part["image"] = json!(images.len());
        }
        if let Some(sound) = part["sound"]
            .as_u64()
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| doc.sounds.get(i))
        {
            sounds.push(sound.clone());
            part["sound"] = json!(sounds.len());
        }
        left = left.saturating_sub(chars(&part) + 1);
        selected.push(part);
        offset = 0;
        if next.is_some() {
            break;
        }
    }
    result["coverage"]["complete"] = json!(next.is_none() && doc.warnings.is_empty());
    result["nextCursor"] = json!(next);
    result[if doc.info { "outline" } else { "parts" }] = Json::Array(selected);
    if chars(&result) > cap {
        return Err("limit");
    }
    Ok(ResultPage { result, images, sounds })
}
