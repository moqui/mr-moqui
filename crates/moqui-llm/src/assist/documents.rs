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

//! A document selection of the drawer or a chat turn (plans/archive/Document-Reading.md, DR1–DR3). A D reference
//! stores only a version and source keys. A read checks the user, conversation and kind before going back
//! to the source under the current grants. The input of a queued turn carries the selection until it is sent.

use moqui_core::document::{self, Source};
use moqui_core::entity::{fence, EntityFacade};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::{files, Answer, Caller, DrawerError, Params};
use crate::run::{context::RunRef, now_millis, quietly, stamp};
use crate::text_of;
use crate::tools::documents::{allowed, Access};

const ARTIFACT: &str = "moqui.agent.AgentArtifact";
const PART: &str = "moqui.agent.AgentArtifactPart";

/// Chat sources are minted only by the chat runtime. A web parameter may never nominate a room,
/// server location or provider service. The provider checks the meaning and ownership of every ID.
fn selection(source: &Json) -> bool {
    let allowed: &[&str] = match source["kind"].as_str() {
        Some("drive") => &["driveId", "path", "versionName"],
        Some("mail") => &["store", "attachmentId"],
        Some("wiki") => &["wikiPageId", "versionName", "attachment"],
        Some("git") => &["repositoryId", "path", "revision"],
        Some("record") => &["providerId", "recordId", "recordContentId"],
        Some("transcript") => &["callSessionId", "callRecordingId", "fileTranscriptId"],
        Some("statement") => &["driveId", "path", "paymentMethodId", "formatEnumId"],
        Some("board") => &["wikiPageId"],
        Some("media") => &["mediaItemId"],
        Some("sheet") => &["documentId", "roomId"],
        Some("dev") => &["rootId", "path"],
        _ => return false,
    };
    let has = |key: &str| source.get(key).is_some();
    let required = match source["kind"].as_str() {
        Some("transcript" | "sheet") => allowed.iter().filter(|k| has(k)).count() == 1,
        Some("drive" | "git") => has(allowed[0]) && has("path"),
        Some("wiki") => has("wikiPageId"),
        _ => allowed.iter().all(|k| has(k)),
    };
    required
        && source.as_object().is_some_and(|map| {
            map.iter().all(|(k, v)| {
                (k == "kind" || allowed.contains(&k.as_str()))
                    && v.as_str()
                        .is_some_and(|s| !s.is_empty() && s.len() <= 2048 && !s.contains(char::is_control))
            })
        })
}

/// Allocate the reference now but create it in the transaction of its user message. No orphan on
/// rejected, repeated or canceled turns. The caller has checked that the user may read this version.
pub(crate) fn link(facade: &EntityFacade, user_id: &str, source: &Json, version: &str) -> Result<Json, Error> {
    let id = quietly(|| -> Result<String, Error> {
        let mut row = facade.make_value(ARTIFACT)?;
        row.set_sequenced_id_primary(facade)?;
        text_of(&row, "agentArtifactId").ok_or_else(|| Error::new("no document id"))
    })?;
    Ok(json!({"ref":format!("D{id}"),"document":source["kind"],
        "selection":{"userId":user_id,"source":source,"version":version}}))
}

/// Called only on the server-built parts of a message. The persisted file chip and the prompt
/// carry neither the path nor the version hash.
pub(crate) fn bind(facade: &EntityFacade, conversation_id: &str, data: &Json) -> Result<Json, Error> {
    let Some(selection) = data.get("selection") else {
        return Ok(data.clone());
    };
    let id = data["ref"]
        .as_str()
        .and_then(|s| s.strip_prefix('D'))
        .ok_or_else(|| Error::new("invalid document id"))?;
    let mut row = facade.make_value(ARTIFACT)?;
    let now = stamp(now_millis());
    row.set("agentArtifactId", Value::string(id));
    row.set(
        "artifactKind",
        Value::string(if selection["version"] == "" {
            "document_pending"
        } else {
            "document"
        }),
    );
    row.set("artifactName", Value::string(format!("D{id}")));
    row.set("conversationId", Value::string(conversation_id));
    row.set("versionNum", Value::I64(1));
    row.set("createdDate", now.clone());
    row.set("lastUpdatedDate", now);
    if let Some(chat) = selection["source"]["chatAttachmentId"].as_str() {
        row.set("chatAttachmentId", Value::string(chat));
    }
    row.create(facade)?;
    let mut part = facade.make_value(PART)?;
    part.set("agentArtifactId", Value::string(id));
    part.set("partSeq", Value::I64(1));
    part.set("partKindEnumId", Value::string("AgpkData"));
    part.set("dataJson", Value::string(selection.to_string()));
    part.create(facade)?;
    let mut bound = json!({"ref":data["ref"],"document":data["document"]});
    if data["film"] == true {
        bound["film"] = json!(true);
    }
    Ok(bound)
}

pub(super) fn for_turn(caller: &Caller, params: &Params, parts: &mut Vec<Json>) -> Result<(), DrawerError> {
    if params.raw("documents").is_none() {
        return Ok(());
    }
    let Some(Json::Array(list)) = params.json("documents") else {
        return Err(DrawerError::invalid("documents must be a list"));
    };
    let max = crate::facade(&caller.factory).conf().assist.max_attachments;
    if parts.len() + list.len() > usize::try_from(max).unwrap_or(usize::MAX) {
        return Err(DrawerError::invalid(format!("a message carries at most {max} files")));
    }
    for source in list {
        if !selection(&source) {
            return Err(DrawerError::invalid("invalid document selection"));
        }
        if source["kind"] == "dev" {
            // Resolve after the session has a conversation and an authorized set of worktrees.
            parts.push(link(&caller.facade, &caller.user_id, &source, "")?);
            continue;
        }
        let selected = {
            let guard = fence::enter("Assist document selection".to_string());
            let result = resolve(&source, &caller.user_id, "", false);
            if guard.violations().is_empty() {
                result
            } else {
                Err(MISSING)
            }
        };
        if let Ok(file) = &selected {
            document::prepare(file);
        }
        let part = match selected {
            Ok(file) => link(&caller.facade, &caller.user_id, &source, &file.version)
                .map(|mut part| {
                    // the prompt says so, as a model may think that it sees none
                    if file.film.is_some() {
                        part["film"] = json!(true);
                    }
                    part
                })
                .map_err(|e| {
                    tracing::error!("could not reserve document reference: {e}");
                    "unavailable"
                }),
            Err(code) => Err(code),
        };
        parts.push(part.unwrap_or_else(|code| json!({"document":source["kind"],"reasonCode":code})));
    }
    Ok(())
}

fn find(facade: &EntityFacade, user: &str, conversation: &str, id: &str) -> Result<Option<Json>, Error> {
    let owned = facade
        .find(ARTIFACT)?
        .eq("agentArtifactId", Value::string(id))
        .eq("conversationId", Value::string(conversation))
        .eq("artifactKind", Value::string("document"))
        .disable_authz()
        .one()?;
    if owned.is_none() {
        return Ok(None);
    }
    let part = facade
        .find(PART)?
        .eq("agentArtifactId", Value::string(id))
        .eq("partSeq", Value::I64(1))
        .disable_authz()
        .one()?;
    Ok(part
        .and_then(|p| text_of(&p, "dataJson"))
        .and_then(|s| serde_json::from_str::<Json>(&s).ok())
        .filter(|s| s["userId"].as_str() == Some(user)))
}

const MISSING: &str = "unavailable";

pub(crate) fn open(
    facade: &EntityFacade,
    user: &str,
    conversation: &str,
    reference: &str,
    chat: Option<&RunRef>,
    dev: bool,
) -> Result<(Source, Json), &'static str> {
    let (linked, id) = match reference.as_bytes().first() {
        Some(b'D') => (true, &reference[1..]),
        Some(b'F') if chat.is_none() => (false, &reference[1..]),
        _ => return Err(MISSING),
    };
    if id.is_empty() || id.len() > 80 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return Err(MISSING);
    }
    if !linked {
        let data = quietly(|| files::sent_upload(facade, user, conversation, id))
            .map_err(|_| MISSING)?
            .ok_or(MISSING)?;
        let factory = crate::tools::apps::factory().map_err(|_| MISSING)?;
        let bytes = quietly(|| files::upload_bytes(factory.resource(), &data))?;
        let version = data["sha256"].as_str().ok_or(MISSING)?.to_owned();
        let name = data["fileName"].as_str().unwrap_or("file").to_owned();
        let mime = data["mediaType"].as_str().unwrap_or_default().to_owned();
        return Ok((
            Source {
                name,
                mime,
                bytes,
                version,
                ..Source::default()
            },
            json!({"kind":"upload","attachmentId":id}),
        ));
    }
    let link = quietly(|| find(facade, user, conversation, id))
        .map_err(|_| MISSING)?
        .ok_or(MISSING)?;
    let source = &link["source"];
    // Never perform an application or record read inside quietly().
    let file = match chat {
        Some(run) if source["kind"] == "chat" => crate::chat_pictures::resolve_document(facade, user, source, run)?,
        None if selection(source) => resolve(source, user, conversation, dev)?,
        _ => return Err(MISSING),
    };
    if link["version"].as_str() != Some(&file.version) {
        return Err("changed");
    }
    Ok((file, source.clone()))
}

/// A citation is an agent-originated read. Rebuild its grants outside the drawer
/// transition's authorization stack, keeping any restrictions on the request itself.
fn citation(caller: &Caller, id: &str, reference: &str, preview: bool) -> Result<(Source, Json), &'static str> {
    use crate::run::{self, narrow};
    use moqui_core::user::withhold;
    let facade = &caller.facade;
    let run = quietly(|| run::last_run(facade, id))
        .map_err(|_| MISSING)?
        .ok_or(MISSING)?;
    if run.acting_user() != caller.user_id
        || !matches!(
            run.surface,
            crate::prompt::Surface::Drawer | crate::prompt::Surface::Tui | crate::prompt::Surface::Job
        )
    {
        return Err(MISSING);
    }
    let username = narrow::username_of(facade, &caller.user_id).map_err(|_| MISSING)?;
    let mut withheld = narrow::for_run(&run).map_err(|_| MISSING)?;
    if let Some(current) = withhold::withheld_for_agents() {
        let joined = std::sync::Arc::make_mut(withheld.get_or_insert_with(Default::default));
        joined.permissions.extend(current.permissions.iter().cloned());
        joined.artifact_groups.extend(current.artifact_groups.iter().cloned());
        joined.tools.extend(current.tools.iter().cloned());
    }
    narrow::on_own_context(&caller.factory, &username, withheld, || {
        let guard = fence::enter("Assist document details".to_string());
        let agent = quietly(|| run::AgentDef::load(facade, &run.agent_id))
            .map_err(|_| MISSING)?
            .ok_or(MISSING)?;
        let access = Access::load(facade, id, &agent, &run.caps).map_err(|_| MISSING)?;
        if !agent.serves(run.surface)
            || !allowed(&agent, reference, run.surface)
            || !(if preview { access.read } else { access.info })
        {
            return Err(MISSING);
        }
        let result = open(facade, &caller.user_id, id, reference, None, access.dev);
        if guard.violations().is_empty() {
            result
        } else {
            Err(MISSING)
        }
    })
    .map_err(|_| MISSING)?
}

pub(super) fn details(caller: &Caller, params: &Params) -> Answer {
    let id = params.required("conversationId")?;
    caller.conversation(&id)?;
    let reference = params.required("ref")?;
    let with_preview = params.flag("preview") == Some(true);
    let (file, source) = citation(caller, &id, &reference, with_preview).map_err(|code| {
        if code == "changed" {
            DrawerError::new(409, code, "This file changed. Select it again.")
        } else {
            DrawerError::not_found("document", &reference)
        }
    })?;
    let mut result =
        json!({"ref":reference,"source":source,"fileName":file.name,"version":file.version,"mediaType":file.mime});
    if with_preview {
        let at = params.json("at").unwrap_or_default();
        match preview(&file, &at) {
            Ok((text, complete)) => {
                // Revalidate on return from a potentially long parse just as for model delivery.
                let (current, _) = citation(caller, &id, &reference, true)
                    .map_err(|_| DrawerError::not_found("document", &reference))?;
                if current.version != file.version {
                    return Err(DrawerError::not_found("document", &reference));
                }
                result["preview"] = json!(text);
                result["complete"] = json!(complete);
            }
            Err(code) => result["reasonCode"] = json!(code),
        }
    }
    Ok(result)
}

fn preview(file: &Source, at: &Json) -> Result<(String, bool), &'static str> {
    let mut range = json!({});
    // A location can have several coordinates (slide and paragraph, transcript time and line).
    // Use the first applicable domain, as the reader requires.
    for key in [
        "pages",
        "slides",
        "timeMs",
        "paragraphs",
        "lines",
        "segments",
        "cells",
        "rows",
        "message",
        "section",
    ] {
        if let Some(value) = at.get(key) {
            range[key] = value.clone();
            break;
        }
    }
    if let Some(index) = at.get("sheetIndex") {
        range["sheetIndex"] = index.clone();
    }
    let mut request = json!({"vision":false,"maxChars":4000,"range":range});
    if let Some(member) = at.get("member") {
        request["childRange"] = range;
        request["range"] = json!({"member":member});
    }
    let result = file.read(&request, std::sync::Arc::new(|| false))?.result;
    let mut lines = Vec::new();
    for part in result["parts"].as_array().into_iter().flatten() {
        if let Some(text) = part["text"].as_str() {
            lines.push(text.to_string())
        } else if let Some(rows) = part.get("rows") {
            let sheet = part["at"]["sheet"]
                .as_str()
                .map_or_else(String::new, |s| format!("{s} "));
            lines.push(format!("{sheet}{rows}"));
        }
    }
    let text = lines.join("\n");
    let complete = result["coverage"]["complete"] == true && text.chars().count() <= 4000;
    Ok((text.chars().take(4000).collect(), complete))
}

fn resolve(source: &Json, user: &str, conversation: &str, dev: bool) -> Result<Source, &'static str> {
    // The Assist web transitions disable authorization for their own bookkeeping. This read
    // must pass the caller's ordinary permissions even when invoked inside one of those transitions.
    let _authz =
        moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::require_authz);
    if source["kind"] == "dev" {
        if !dev {
            return Err(MISSING);
        }
        return crate::tools::registered()
            .iter()
            .find(|tool| tool.spec().name == "source")
            .and_then(|tool| tool.workspace_document(user, conversation, source))
            .ok_or(MISSING);
    }
    document::resolve(source)
}

/// A trigger gives source keys, never a URL or a reference borrowed from some other run.
pub(crate) fn job_sources(raw: &str, max: usize) -> Result<Vec<Json>, Error> {
    let list = serde_json::from_str::<Vec<Json>>(raw)
        .ok()
        .filter(|v| v.len() <= max && v.iter().all(|s| selection(s) && s["kind"] != "dev"));
    list.ok_or_else(|| {
        crate::refused(
            moqui_core::context::ErrorKind::BadRequest,
            format!("documentsJson must be an array of at most {max} document selections"),
        )
    })
}

/// A schedule is created by the admin, a workspace selection before its run is known. Pin those
/// versions in the run itself, under the effective grants, after login and outside a transaction.
pub(crate) fn prepare(facade: &EntityFacade, user: &str, conversation: &str, dev: bool) -> Result<(), Error> {
    let pending = quietly(|| {
        facade
            .find(ARTIFACT)?
            .eq("conversationId", Value::string(conversation))
            .eq("artifactKind", Value::string("document_pending"))
            .disable_authz()
            .list()
    })?;
    for item in pending.values() {
        let Some(id) = text_of(item, "agentArtifactId") else {
            continue;
        };
        let Some(mut part) = quietly(|| {
            facade
                .find(PART)?
                .eq("agentArtifactId", Value::string(&id))
                .eq("partSeq", Value::I64(1))
                .disable_authz()
                .one()
        })?
        else {
            continue;
        };
        let Some(mut data) = text_of(&part, "dataJson").and_then(|s| serde_json::from_str::<Json>(&s).ok()) else {
            continue;
        };
        if data["userId"] != user || !selection(&data["source"]) {
            continue;
        }
        let version = {
            let guard = fence::enter("Assist scheduled document".to_string());
            resolve(&data["source"], user, conversation, dev)
                .ok()
                .filter(|_| guard.violations().is_empty())
                .map(|f| f.version)
        };
        let stored = quietly(|| {
            crate::run::in_tx(facade, || -> Result<(), Error> {
                let state = if version.is_some() {
                    "document"
                } else {
                    "document_unavailable"
                };
                if facade
                    .find(ARTIFACT)?
                    .eq("agentArtifactId", Value::string(&id))
                    .eq("artifactKind", Value::string("document_pending"))
                    .disable_authz()
                    .update_all([("artifactKind".to_string(), Value::string(state))])?
                    == 1
                {
                    data["version"] = json!(version);
                    part.set("dataJson", Value::string(data.to_string()));
                    part.update(facade)?;
                }
                Ok(())
            })
        });
        if let Err(error) = stored {
            tracing::error!("document {id} could not be pinned: {error}");
        }
    }
    Ok(())
}

/// The manager may hand off only documents it can still read. Run this before preparing
/// a worktree or lifting the read fence. The worker rechecks in its own context on use.
pub(crate) fn may_transfer(facade: &EntityFacade, ctx: &crate::run::TurnContext<'_>, refs: &[Json]) -> bool {
    let Some(run) = ctx.run else { return false };
    let Some(max) = crate::tools::apps::factory()
        .ok()
        .and_then(|f| usize::try_from(crate::facade(&f).conf().assist.max_attachments).ok())
    else {
        return false;
    };
    if refs.len() > max || !crate::tools::documents::linked(ctx.agent, ctx.surface) {
        return false;
    }
    let Ok(access) = Access::load(facade, &run.conversation_id, ctx.agent, ctx.caps) else {
        return false;
    };
    let guard = fence::enter("Assist document handoff".to_string());
    access.read
        && refs.iter().all(|reference| {
            reference.as_str().is_some_and(|name| {
                name.starts_with('D')
                    && open(facade, &ctx.user.user_id, &run.conversation_id, name, None, access.dev).is_ok()
            })
        })
        && guard.violations().is_empty()
}

/// Explicit handoff creates fresh refs, scoped to the worker's conversation. The worker never sees
/// its manager's keys and must qualify for the same version under its own role and policy.
pub(crate) fn transfer(
    facade: &EntityFacade,
    user: &str,
    conversation: &str,
    refs: &[Json],
) -> Result<Vec<Json>, Error> {
    let mut parts = Vec::new();
    for reference in refs {
        let denied = || Error::new("document unavailable");
        let id = reference
            .as_str()
            .and_then(|s| s.strip_prefix('D'))
            .ok_or_else(denied)?;
        let item = quietly(|| find(facade, user, conversation, id))?.ok_or_else(denied)?;
        if !selection(&item["source"]) {
            return Err(denied());
        }
        parts.push(link(
            facade,
            user,
            &item["source"],
            item["version"].as_str().ok_or_else(denied)?,
        )?);
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_previews_apply_location_and_emit_only_plain_strings() {
        let file = Source {
            name: "a.txt".into(),
            mime: "text/plain".into(),
            bytes: b"other\nfirst\nlast".to_vec(),
            version: "v".into(),
            ..Source::default()
        };
        assert_eq!(
            preview(&file, &json!({"lines":[2,3]})).unwrap(),
            ("first\nlast".into(), true)
        );
        assert_eq!(preview(&file, &json!({"lines":[0,2]})), Err("invalidRange"));
    }

    #[test]
    fn document_sources_never_accept_locations_remote_services_or_chat_in_jobs() {
        let source = json!({"kind":"drive","driveId":"prices","path":"prices.csv"});
        assert!(selection(&source));
        assert!(job_sources(&json!([source]).to_string(), 1).is_ok());
        for source in [
            json!({"kind":"drive","driveId":"prices","path":"prices.csv","location":"file:///other"}),
            json!({"kind":"mail","attachmentId":"1","store":"email","userId":"someone"}),
            json!({"kind":"chat","roomId":"1","eventSeq":"5","chatAttachmentId":"2"}),
            json!({"kind":"sheet","documentId":3}),
            json!({"kind":"git","repositoryId":"r","path":"a\nb"}),
            json!({"kind":"service","name":"service"}),
            json!({"kind":"dev","rootId":"r","path":"a"}),
        ] {
            assert!(job_sources(&json!([source]).to_string(), 1).is_err(), "{source}");
        }
        assert!(job_sources(&json!([source, source]).to_string(), 1).is_err());
    }

    #[test]
    fn document_refs_are_bound_to_actor_kind_and_conversation_and_handed_off_explicitly() {
        let context = moqui_core::context::ExecutionContextFactory::test_context_in(
            "<moqui-conf/>",
            moqui_core::service::ServicePools::idle(),
            moqui_core::context::framework_dir(),
        );
        let facade = moqui_core::testing::open();
        facade.assume_db_tables();
        context.factory().set_entity(facade.clone());
        let source = json!({"kind":"drive","driveId":"prices","path":"untrusted-file.csv"});
        let file = link(&facade, "owner", &source, "v1").unwrap();
        let chip = quietly(|| bind(&facade, "manager", &file)).unwrap();
        assert!(!chip.to_string().contains("untrusted-file"));
        let id = chip["ref"].as_str().unwrap().strip_prefix('D').unwrap();
        assert!(files::load(&facade, id).unwrap().is_none());
        for (user, conversation) in [("other", "manager"), ("owner", "child")] {
            assert!(find(&facade, user, conversation, id).unwrap().is_none());
            assert!(transfer(&facade, user, conversation, &[chip["ref"].clone()]).is_err());
        }
        assert!(transfer(&facade, "owner", "manager", &[json!(format!("F{id}"))]).is_err());
        let assigned = transfer(&facade, "owner", "manager", &[chip["ref"].clone()]).unwrap();
        let worker = quietly(|| bind(&facade, "child", &assigned[0])).unwrap();
        let child = worker["ref"].as_str().unwrap().strip_prefix('D').unwrap();
        assert_ne!(id, child);
        assert!(find(&facade, "owner", "manager", child).unwrap().is_none());
        let data = find(&facade, "owner", "child", child).unwrap().unwrap();
        assert_eq!(data["version"], "v1");
        assert_eq!(data["source"], source);
        let scheduled = link(&facade, "owner", &source, "").unwrap();
        let pending = quietly(|| bind(&facade, "job", &scheduled)).unwrap();
        let id = pending["ref"].as_str().unwrap().strip_prefix('D').unwrap();
        assert!(find(&facade, "owner", "job", id).unwrap().is_none());
    }
}
