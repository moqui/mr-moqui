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

//! Project admission for the T3 browser. Only the socket adapter supplies the resolved path.

use moqui_lib::{error::Error, object::Value};
use serde_json::{json, Value as Json};

use super::{command_hash, dispatch, stamp, valid_id, Call, ChangeSpec, CommandError, CommandType, Outcome};
use crate::{
    support::{iso, text_of},
    ws::Env,
};

pub(super) const TYPES: &[CommandType] = &[CommandType {
    name: "project.register",
    handler: register,
    internal: true,
    creates_thread: false,
}];

fn register(call: &mut Call<'_>) -> Result<Outcome, CommandError> {
    let id = call
        .text("projectId")
        .filter(|id| valid_id(id))
        .ok_or_else(|| CommandError::invalid("invalid project id"))?;
    let title = call
        .text("title")
        .filter(|s| s.len() <= 200)
        .ok_or_else(|| CommandError::invalid("invalid project title"))?;
    let root = call
        .text("workspaceRoot")
        .ok_or_else(|| CommandError::invalid("missing project root"))?;
    let failed = |err: Error| CommandError::failed(&err);
    let mut project = call.facade.make_value(crate::workroot::PROJECT).map_err(failed)?;
    project.set("projectId", Value::string(&id));
    project.set("ownerUserId", Value::string(call.user_id));
    project.set("title", Value::string(&title));
    project.set("rootLocation", Value::string(&root));
    project.set("createdDate", stamp(call.now));
    project.create(call.facade).map_err(failed)?;
    let mut member = call
        .facade
        .make_value("moqui.agent.code.AgentProjectMember")
        .map_err(failed)?;
    member.set("projectId", Value::string(&id));
    member.set("userId", Value::string(call.user_id));
    member.set("roleEnumId", Value::string("AgpmOwner"));
    member.set("fromDate", stamp(call.now));
    member.create(call.facade).map_err(failed)?;
    let result = json!({"id":id,"title":title,"workspaceRoot":root,"createdAt":iso(call.now),"updatedAt":iso(call.now),
        "archivedAt":null,"deletedAt":null,"scripts":[],"defaultModelSelection":null});
    Ok(Outcome {
        changes: vec![ChangeSpec {
            change_type: "project.upserted".into(),
            project_id: Some(id),
            conversation_id: None,
            user_id: Some(call.user_id.into()),
            payload: result.clone(),
        }],
        result,
        effects: Vec::new(),
    })
}

fn managed_root(env: &Env<'_>, key: &str) -> Result<std::path::PathBuf, Error> {
    let base = env.runtime.canonicalize().map_err(|_| Error::new("missing runtime"))?;
    Ok(base.join("agent-projects").join(format!("pr-{}", &key[..36])))
}

pub(crate) fn scratch_root(env: &Env<'_>, user: &str) -> Result<std::path::PathBuf, Error> {
    managed_root(env, &command_hash(&json!([user, "projects.ensureScratch", "Scratch"])))
}

pub(crate) fn open(env: &Env<'_>, user: &str, tag: &str, input: &Json) -> Result<Json, Error> {
    let invalid = || Error::new("invalid project request");
    let managed = tag != "projects.mutate";
    let (id, title, root, request) = if managed {
        let title = if tag == "projects.ensureScratch" {
            "Scratch"
        } else {
            input["name"]
                .as_str()
                .map(str::trim)
                .filter(|v| !v.is_empty() && v.len() <= 200)
                .ok_or_else(invalid)?
        };
        let key = command_hash(&json!([user, tag, title]));
        let id = format!("pr-{}", &key[..36]);
        // No client-supplied path component. Keep projects separate from the served assets and configuration.
        let root = managed_root(env, &key)?;
        let base = root.parent().ok_or_else(invalid)?;
        for dir in [base, root.as_path()] {
            match std::fs::create_dir(dir) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(Error::new(e.to_string())),
            }
            if !dir.symlink_metadata().map_err(|_| invalid())?.is_dir() {
                return Err(invalid());
            }
        }
        // Scratch projects outlive command receipts. Never recreate a retired membership on replay.
        if let Some(row) = env
            .facade
            .find(crate::workroot::PROJECT)?
            .eq("projectId", Value::string(&id))
            .disable_authz()
            .one()?
        {
            if text_of(&row, "ownerUserId").as_deref() != Some(user)
                || text_of(&row, "rootLocation").as_deref() != root.to_str()
                || row.get("archivedDate").is_some_and(|v| !matches!(v, Value::Null))
            {
                return Err(invalid());
            }
            return Ok(if tag == "projects.ensureScratch" {
                json!({"projectId":id})
            } else {
                json!({"projectId":id,"workspaceRoot":root})
            });
        }
        (id, title, root, format!("new-{}", &key[..36]))
    } else {
        if input["type"] != "project.create"
            || !crate::support::has_permission(crate::HOST_PERMISSION)
            || input.as_object().is_none_or(|m| {
                m.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "type"
                            | "commandId"
                            | "title"
                            | "workspaceRoot"
                            | "projectId"
                            | "createWorkspaceRootIfMissing"
                            | "scripts"
                            | "trackedFolders"
                            | "defaultModelSelection"
                    )
                })
            })
            || ["scripts", "trackedFolders"]
                .iter()
                .any(|k| !input[*k].is_null() && input[*k] != json!([]))
            || !input["defaultModelSelection"].is_null()
        {
            return Err(invalid());
        }
        let root = std::path::Path::new(input["workspaceRoot"].as_str().ok_or_else(invalid)?);
        if !root.is_absolute() || !root.is_dir() {
            return Err(invalid());
        }
        let request = input["commandId"]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or_else(invalid)?;
        (
            input["projectId"].as_str().ok_or_else(invalid)?.to_owned(),
            input["title"].as_str().ok_or_else(invalid)?,
            root.canonicalize().map_err(|_| invalid())?,
            request.to_owned(),
        )
    };
    let key = command_hash(&json!([user, tag, request]));
    let command = json!({"type":"project.register","commandId":format!("reg-{}",&key[..36]),
        "projectId":id,"title":title,"workspaceRoot":root.to_str().ok_or_else(invalid)?,"request":input});
    let project = dispatch(env.facade, user, &command, true)
        .map_err(|err| Error::new(err.code))?
        .result;
    Ok(match tag {
        "projects.ensureScratch" => json!({"projectId":project["id"]}),
        "projects.createNew" => json!({"projectId":project["id"],"workspaceRoot":project["workspaceRoot"]}),
        _ => project,
    })
}
