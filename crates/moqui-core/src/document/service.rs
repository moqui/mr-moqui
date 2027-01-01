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

//! Service boundary. Only installed source providers may resolve a key into a snapshot.
use super::{blob_id, max_bytes, read, Arc, Json};
use crate::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::json::{from_json, to_json};
use moqui_lib::object::{to_plain_string, Value};
use std::collections::BTreeMap;

type Map = BTreeMap<String, Value>;
/// A snapshot whose authorization lasts only for this read.
#[derive(Default)]
pub struct Source {
    pub name: String,
    pub mime: String,
    pub version: String,
    pub bytes: Vec<u8>,
    /// It is a film, with no `bytes` here: its frames and words are read of the source.
    pub film: Option<super::film::Film>,
}

impl Source {
    /// Read it as [`super::read`] does, or as a film.
    ///
    /// # Errors
    /// A public reason code, never the content or where it is.
    pub fn read(&self, request: &Json, stop: crate::screen::PdfStop) -> super::Result<super::ResultPage> {
        match &self.film {
            Some(film) => super::film::read(film, &self.version, request, stop),
            None => read(&self.name, &self.mime, &self.bytes, request, stop),
        }
    }
}

/// Whether Assist may open the file that a page of the current user was opened with (its `fileSource` parameter, typed keys
/// as JSON), by the rules of `DocumentSources.js` `fileFor` for an agent. No when that cannot be told, which is logged and
/// leaves no error in the caller's messages: one there would keep the turn's other services from running.
pub fn assist_may_open(file_source: &str) -> bool {
    let _authz = crate::context::ExecutionContext::with_current(crate::context::ExecutionContext::require_authz);
    let input = BTreeMap::from([("fileSource".into(), Value::string(file_source))]);
    let asked = crate::screen::agent_tools::within_agent("assist", || {
        crate::service::call::sync_apart(
            "org.moqui.resource.DocumentSourceServices.check#AssistFile",
            input,
            &Default::default(),
        )
    });
    match asked {
        Ok(out) => matches!(out.get("mayOpen"), Some(Value::Bool(true))),
        Err(error) => {
            // without the keys, which name the file
            tracing::error!("whether Assist may open the file of a page could not be told: {error}");
            false
        }
    }
}

/// Make a film ready to be read ([`super::film`]), as its user sends it to an agent; nothing for any other document. The
/// caller is under no read fence: this writes to the media helper's cache.
pub fn prepare(source: &Source) {
    let Some(film) = &source.film else { return };
    let _authz = crate::context::ExecutionContext::with_current(crate::context::ExecutionContext::require_authz);
    let input = BTreeMap::from([("source".into(), from_json(&film.source))]);
    let asked = crate::screen::agent_tools::within_agent("assist", || {
        crate::service::call::sync_apart(
            "org.moqui.resource.DocumentSourceServices.prepare#Film",
            input,
            &Default::default(),
        )
    });
    if let Err(error) = asked {
        tracing::warn!("a film sent to an agent was not made ready: {error}");
    }
}

/// Dispatch through the source service under the current caller's grants.
///
/// # Errors
/// Missing and invisible documents share one response.
pub fn resolve(source: &Json) -> super::Result<Source> {
    let _authz = crate::context::ExecutionContext::with_current(crate::context::ExecutionContext::require_authz);
    let input = BTreeMap::from([("source".into(), from_json(source))]);
    let mut out = crate::screen::agent_tools::within_agent("assist", || {
        crate::service::call::sync_checked(
            "org.moqui.resource.DocumentSourceServices.open#DocumentSource",
            &input,
            &Default::default(),
        )
    })
    .map_err(|_| "unavailable")?;
    let field = |k: &str| out.get(k).map(to_plain_string).unwrap_or_default();
    match field("reasonCode").as_str() {
        "" => {}
        "limit" | "tooLarge" => return Err("limit"),
        "changed" => return Err("changed"),
        "needsTranscript" => return Err("needsTranscript"),
        "featureOff" => return Err("featureOff"),
        _ => return Err("unavailable"),
    }
    let name = field("fileName");
    let mime = field("contentType");
    let revision = field("version");
    if let Ok(size) = field("filmBytes").parse::<usize>() {
        return Ok(Source {
            name,
            mime,
            version: blob_id(format!("film:{revision}").as_bytes()),
            bytes: Vec::new(),
            film: Some(super::film::Film {
                bytes: size,
                source: source.clone(),
            }),
        });
    }
    let bytes = match out.remove("contentBytes") {
        Some(Value::Bytes(data)) => data,
        _ => match out.remove("text") {
            Some(Value::String(text)) => text.into_bytes(),
            _ => return Err("unavailable"),
        },
    };
    if bytes.len() > max_bytes() {
        return Err("limit");
    }
    let version = if revision.is_empty() {
        blob_id(&bytes)
    } else {
        blob_id(format!("{revision}:{}", blob_id(&bytes)).as_bytes())
    };
    Ok(Source {
        name,
        mime,
        version,
        bytes,
        film: None,
    })
}

pub(crate) fn register(map: &mut BTreeMap<&'static str, crate::extension::RustServiceFn>) -> Result<(), String> {
    crate::rust_service!(map, info)?;
    crate::rust_service!(map, read_document)?;
    crate::rust_service!(map, search)?;
    super::convert::register(map)?;
    super::preview::register(map)
}

fn info(params: &Map, _: &EntityFacade) -> Result<Map, Error> {
    Ok(call(params, "info"))
}
fn read_document(params: &Map, _: &EntityFacade) -> Result<Map, Error> {
    Ok(call(params, "read"))
}
fn search(params: &Map, _: &EntityFacade) -> Result<Map, Error> {
    Ok(call(params, "search"))
}

fn call(params: &Map, op: &str) -> Map {
    let refused = |code: &str| Map::from([("reasonCode".into(), Value::string(code))]);
    let value = |key: &str| params.get(key).map(to_json).unwrap_or_default();
    let source = value("source");
    let mut request = serde_json::json!({"op":op,"scope":source});
    for key in [
        "range",
        "childRange",
        "query",
        "caseSensitive",
        "limit",
        "view",
        "cursor",
        "maxChars",
    ] {
        if let Some(v) = params.get(key).filter(|v| !matches!(v, Value::Null)) {
            request[key] = to_json(v);
        }
    }
    let file = match resolve(&source) {
        Ok(s) => s,
        Err(e) => return refused(e),
    };
    if value("version").as_str().is_some_and(|v| v != file.version) {
        return refused("changed");
    }
    request["revision"] = Json::from(file.version.clone());
    match file.read(&request, Arc::new(|| false)) {
        Err(e) => refused(e),
        Ok(mut page) => {
            match resolve(&source) {
                Ok(f) if f.version == file.version => {}
                Ok(_) => return refused("changed"),
                Err(code) => return refused(code),
            }
            page.result["version"] = Json::String(file.version);
            Map::from([
                ("result".into(), from_json(&page.result)),
                (
                    "images".into(),
                    Value::List(page.images.into_iter().map(|(_, bytes)| Value::Bytes(bytes)).collect()),
                ),
            ])
        }
    }
}
