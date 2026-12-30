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

//! The browser protocol at /ws. Keep the native transport separate.
//! Read the same user-scoped snapshots and dispatch through the same command registry.

use std::{collections::BTreeMap, path::Path};

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use serde_json::{json, Value};

use crate::{
    environment,
    support::{iso, json_of, millis_of, now_millis, text_of},
    ws::{Env, MAX_FRAME, MAX_STREAMS},
};

/// The public descriptor withholds the host name, platform and patch version.
///
/// # Errors
/// The shared environment ID could not be read or created.
pub fn descriptor(facade: &EntityFacade, runtime: &Path, full: bool) -> Result<Value, Error> {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        v @ ("linux" | "windows") => v,
        _ => "unknown",
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => "other",
    };
    Ok(
        json!({"environmentId":environment::environment_id(facade,runtime)?,"label":environment::label(facade,full),
        "platform":{"os":if full {os}else{"unknown"},"arch":if full{arch}else{"other"}},
        "serverVersion":environment::server_version(false),"orchestrationProtocolVersion":2,
        "capabilities":{"repositoryIdentity":false}}),
    )
}

fn auth(https: bool) -> Value {
    json!({"policy":"remote-reachable","bootstrapMethods":[],"sessionMethods":["browser-session-cookie"],
        "sessionCookieName":moqui_core::user::session_cookie_name(https)})
}

#[must_use]
pub fn session_state(https: bool, signed_in: bool) -> Value {
    if signed_in {
        json!({"authenticated":true,"auth":auth(https),"sessionMethod":"browser-session-cookie",
            "scopes":["orchestration:read","orchestration:operate"],"permissions":["orchestration:read","orchestration:operate"]})
    } else {
        json!({"authenticated":false,"auth":auth(https)})
    }
}

// Expose an allowlist of public model descriptors from provider checks. Credentials,
// launch settings, host paths, account labels and raw diagnostics stay on the server.
fn providers(facade: &EntityFacade, user: &str) -> Result<Vec<Value>, Error> {
    let mut providers = Vec::new();
    if crate::native::available(facade, user) {
        providers.push(json!({"instanceId":"native","driver":"native","displayName":"Moqui Assist",
            "enabled":true,"installed":true,"version":null,"status":"ready","auth":{"status":"unknown"},
            "checkedAt":iso(now_millis()),"models":[{"slug":crate::native::AGENT,"name":"Assist","isCustom":false,"capabilities":null}],
            "slashCommands":[],"skills":[]}));
    }
    for row in facade
        .find(crate::run::PROVIDER)?
        .order_by("sequenceNum", false)
        .disable_authz()
        .list()?
        .iter()
    {
        let Some(id) = text_of(row, "providerInstanceId") else {
            continue;
        };
        if id == "native"
            || !id.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            || id.len() > 64
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            continue;
        }
        let driver = match text_of(row, "driverEnumId").as_deref() {
            Some("AghdClaude") => "claudeAgent",
            Some("AghdCodex") => "codex",
            Some("AghdGrok") => "grok",
            Some("AghdAcpLocal") => "acp",
            Some("AghdAcpRegistry") => "acpRegistry",
            _ => continue,
        };
        let Some(checked) = millis_of(row, "lastCheckDate") else {
            continue;
        };
        let check = json_of(row, "statusJson");
        let capabilities = json_of(row, "capabilitiesJson");
        let enabled = text_of(row, "enabled").as_deref() != Some("N");
        let installed = check["installed"] == true;
        let status = if !enabled {
            "disabled"
        } else if !installed || text_of(row, "lastError").is_some() {
            "error"
        } else if check["status"] == "ready" {
            "ready"
        } else {
            "warning"
        };
        let models: Vec<Value> = check["models"]
            .as_array()
            .or_else(|| capabilities["models"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|model| {
                let slug = model["slug"].as_str().or_else(|| model.as_str())?.trim();
                if slug.is_empty() {
                    return None;
                }
                let name = model["name"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(slug);
                Some(json!({"slug":slug,"name":name,"isCustom":model["isCustom"]==true,"capabilities":null}))
            })
            .collect();
        providers.push(json!({"instanceId":id,"driver":driver,"displayName":text_of(row,"displayName").unwrap_or_else(||id.clone()),
            "enabled":enabled,"installed":installed,"version":text_of(row,"versionText"),"status":status,"auth":{"status":"unknown"},
            "checkedAt":iso(checked),"models":models,"slashCommands":[],"skills":[]}));
    }
    Ok(providers)
}

fn config(env: &Env<'_>, user: &str, https: bool) -> Result<Value, Error> {
    Ok(
        json!({"environment":descriptor(env.facade,env.runtime,true)?,"auth":auth(https),
        "cwd":"/","scratchWorkspaceRoot":crate::command::project::scratch_root(env,user)?,"keybindingsConfigPath":"/keybindings","keybindings":[],"issues":[],"providers":providers(env.facade,user)?,"availableEditors":[],
        "observability":{"logsDirectoryPath":"/logs","localTracingEnabled":false,"otlpTracesEnabled":false,"otlpMetricsEnabled":false},
        "settings":{"defaultRuntimeMode":"approval-required"},"shellResumeCompletionMarker":true}),
    )
}

fn thread_shell(mut row: Value) -> Value {
    let parent = row["parentThreadId"].clone();
    let root = if parent.is_null() {
        row["id"].clone()
    } else {
        parent.clone()
    };
    let relation = if parent.is_null() {
        Value::Null
    } else {
        json!("subagent")
    };
    if row["modelSelection"]["model"].as_str().is_none_or(str::is_empty) {
        row["modelSelection"]["model"] = json!("default");
    }
    if row["projectId"].is_null() {
        row["projectId"] = json!("moqui-unassigned");
    }
    row["providerInstanceId"] = row["modelSelection"]["instanceId"].clone();
    row["activeRunId"] = row["latestRunId"].clone();
    row["status"] = json!(if row["activeRunId"].is_null() {
        "idle"
    } else {
        "running"
    });
    row["lineage"] = json!({"parentThreadId":parent,"relationshipToParent":relation,"rootThreadId":root});
    row["createdBy"] = json!("user");
    row["creationSource"] = json!("web");
    row["hasActionableProposedPlan"] = json!(false);
    row["itemCount"] = row["lastMessageSeq"].clone();
    row["visibleItemCount"] = row["lastMessageSeq"].clone();
    row["pinOrderKey"] = row["pinnedOrderKey"].clone();
    for key in [
        "worktreePath",
        "activeProviderThreadId",
        "forkedFrom",
        "pendingRuntimeRequest",
        "latestVisibleMessage",
        "latestUserMessageAt",
        "settledOverride",
        "deletedAt",
    ] {
        row[key] = Value::Null;
    }
    row
}

/// A fresh shell and cursor from the same database as the native socket.
///
/// # Errors
/// The shell or the user's projects could not be read.
pub fn snapshot(facade: &EntityFacade, user: &str) -> Result<Value, Error> {
    let mut native = crate::shell::snapshot(facade, user)?;
    let mut threads = Vec::new();
    let mut archived = Vec::new();
    let mut projects = Vec::new();
    let now = now_millis();
    let mut accessible = BTreeMap::new();
    let actor = moqui_lib::object::Value::string(user);
    for project in facade
        .find(crate::workroot::PROJECT)?
        .eq("ownerUserId", actor.clone())
        .disable_authz()
        .list()?
        .into_values()
    {
        if let Some(id) = text_of(&project, "projectId") {
            accessible.insert(id, project);
        }
    }
    let membership = facade
        .find("moqui.agent.code.AgentProjectMember")?
        .eq("userId", actor)
        .disable_authz()
        .list()?;
    let ids: Vec<_> = membership
        .iter()
        .filter(|row| {
            millis_of(row, "fromDate").is_none_or(|from| from <= now)
                && millis_of(row, "thruDate").is_none_or(|thru| thru > now)
                && matches!(
                    text_of(row, "roleEnumId").as_deref(),
                    Some("AgpmOwner" | "AgpmMember" | "AgpmViewer")
                )
        })
        .filter_map(|row| text_of(row, "projectId"))
        .collect();
    for batch in ids.chunks(500) {
        let condition = moqui_db::sql::Condition::is_in(
            "projectId",
            batch.iter().map(moqui_lib::object::Value::string).collect(),
        );
        for project in facade
            .find(crate::workroot::PROJECT)?
            .condition(condition)
            .disable_authz()
            .list()?
            .into_values()
        {
            if let Some(id) = text_of(&project, "projectId") {
                accessible.insert(id, project);
            }
        }
    }
    for project in accessible.values() {
        let Some(id) = text_of(project, "projectId") else {
            continue;
        };
        let created = millis_of(project, "createdDate").unwrap_or_default();
        projects.push(json!({"id":id,"title":text_of(project,"title").unwrap_or_else(||id.clone()),
            "workspaceRoot":text_of(project,"rootLocation").unwrap_or_else(||format!("moqui://project/{id}")),
            "defaultModelSelection":null,"scripts":[],"createdAt":iso(created),"updatedAt":iso(millis_of(project,"lastUsedDate").unwrap_or(created)),
            "deletedAt":null,"archivedAt":millis_of(project,"archivedDate").map(iso)}));
    }
    if let Some(rows) = native["threads"].as_array_mut() {
        let mut latest = BTreeMap::new();
        let mut active = BTreeMap::new();
        for batch in rows.chunks(500) {
            let ids = batch
                .iter()
                .filter_map(|v| v["id"].as_str())
                .map(moqui_lib::object::Value::string)
                .collect();
            for run in facade
                .find(crate::run::RUN)?
                .condition(moqui_db::sql::Condition::is_in("conversationId", ids))
                .eq("userId", moqui_lib::object::Value::string(user))
                .condition(moqui_db::sql::Condition::is_null("parentRunId"))
                .select_field("agentRunId")
                .select_field("conversationId")
                .select_field("statusId")
                .select_field("errorCode")
                .select_field("runOrdinal")
                .order_by("runOrdinal", false)
                .disable_authz()
                .list()?
                .into_values()
            {
                let Some(thread_id) = text_of(&run, "conversationId") else {
                    continue;
                };
                if crate::run::is_active(&text_of(&run, "statusId").unwrap_or_default()) {
                    active.insert(thread_id.clone(), run.clone());
                }
                latest.insert(thread_id, run);
            }
        }
        for row in rows.drain(..) {
            let is_archived = row["status"] == "archived";
            let mut thread = thread_shell(row);
            let id = thread["id"].as_str().unwrap_or_default().to_owned();
            let latest = latest.get(&id);
            let active = active.get(&id);
            if let Some(run) = active.or(latest) {
                let state = text_of(run, "statusId").unwrap_or_default();
                thread["latestRunId"] = json!(latest.and_then(|row| text_of(row, "agentRunId")));
                thread["activeRunId"] = json!(active.and_then(|row| text_of(row, "agentRunId")));
                thread["status"] = json!(match state.as_str() {
                    crate::run::SUBMITTED => "starting",
                    crate::run::PREPARED => "preparing",
                    crate::run::LIMITED | "AgrRejected" => "failed",
                    other => crate::thread::run_status(other),
                });
                if let Some(code) = text_of(run, "errorCode") {
                    thread["lastError"] = json!(code);
                }
            }
            if !projects.iter().any(|p| p["id"] == thread["projectId"]) {
                projects.push(json!({"id":thread["projectId"],"title":"Conversations","workspaceRoot":format!("moqui://project/{}",thread["projectId"].as_str().unwrap_or_default()),
                    "defaultModelSelection":null,"scripts":[],"deletedAt":null,"createdAt":thread["createdAt"],"updatedAt":thread["updatedAt"]}));
            }
            if is_archived {
                archived.push(thread);
            } else {
                threads.push(thread);
            }
        }
    }
    Ok(
        json!({"schemaVersion":1,"snapshotSequence":native["sequence"],"threads":threads,"archivedThreads":archived,"projects":projects}),
    )
}

enum Feed {
    Config,
    Lifecycle,
    Shell(bool),
    Thread(String, bool),
}
struct Subscription {
    id: Value,
    feed: Feed,
    cursor: crate::change::Cursor,
    outstanding: bool,
}
pub(crate) struct Connection {
    https: bool,
    streams: BTreeMap<String, Subscription>,
}

fn rejected(id: &Value, tag: &str, input: &Value, reason: &str) -> String {
    let error = match tag {
        "projects.mutate" => json!({"_tag":"ProjectMutationError","commandId":input["commandId"],"message":reason}),
        "projects.ensureScratch" | "projects.createNew" => {
            json!({"_tag":"OrchestrationDispatchCommandError","message":reason})
        }
        "orchestration.dispatchCommand" => {
            json!({"_tag":"OrchestrationV2DispatchCommandError","commandId":input["commandId"],"commandType":input["type"],"message":reason})
        }
        "orchestration.launchThread" => {
            json!({"_tag":"OrchestrationV2ThreadLaunchError","commandId":input["commandId"],"projectId":input["projectId"],"message":reason})
        }
        "orchestration.getThreadProjection" | "orchestration.subscribeThread" => {
            json!({"_tag":"OrchestrationV2GetThreadProjectionError","threadId":input["threadId"],"message":reason})
        }
        "orchestration.getTurnDiff" => json!({"_tag":"OrchestrationGetTurnDiffError","message":reason}),
        "orchestration.getFullThreadDiff" => json!({"_tag":"OrchestrationGetFullThreadDiffError","message":reason}),
        _ => return failure(id, reason),
    };
    json!({"_tag":"Exit","requestId":id,"exit":{"_tag":"Failure","cause":[{"_tag":"Fail","error":error}]}}).to_string()
}

fn success(id: &Value, value: &Value) -> String {
    json!({"_tag":"Exit","requestId":id,"exit":{"_tag":"Success","value":value}}).to_string()
}

fn failure(id: &Value, reason: &str) -> String {
    json!({"_tag":"Exit","requestId":id,"exit":{"_tag":"Failure","cause":[{"_tag":"Die","defect":{"name":"Error","message":reason}}]}}).to_string()
}

impl Subscription {
    fn chunk(&mut self, env: &Env<'_>, user: &str, https: bool) -> Result<String, Error> {
        let values = match &self.feed {
            Feed::Config => json!([{"version":1,"type":"snapshot","config":config(env,user,https)?}]),
            Feed::Lifecycle => {
                let descriptor = descriptor(env.facade, env.runtime, true)?;
                json!([{"version":1,"sequence":0,"type":"welcome","payload":{"environment":descriptor,"cwd":"/","projectName":"Moqui"}},
                    {"version":1,"sequence":1,"type":"ready","payload":{"environment":descriptor,"at":jiff::Timestamp::now().to_string()}}])
            }
            Feed::Shell(marker) => {
                let shell = snapshot(env.facade, user)?;
                let sequence = shell["snapshotSequence"].as_i64().unwrap_or_default();
                if self.cursor.top() == 0 {
                    self.cursor = crate::change::Cursor::after(sequence);
                }
                let mut events = vec![json!({"kind":"snapshot","snapshot":shell})];
                if *marker {
                    events.push(json!({"kind":"synchronized","throughSequence":sequence}));
                }
                Value::Array(events)
            }
            Feed::Thread(id, marker) => {
                let (seq, projection) = projection(env, user, id)?;
                if self.cursor.top() == 0 {
                    self.cursor = crate::change::Cursor::after(seq);
                }
                let mut events = vec![json!({"kind":"snapshot","snapshotSequence":seq,"projection":projection})];
                if *marker {
                    events.push(json!({"kind":"synchronized"}));
                }
                Value::Array(events)
            }
        };
        self.outstanding = true;
        let frame = json!({"_tag":"Chunk","requestId":self.id,"values":values}).to_string();
        if frame.len() > MAX_FRAME {
            return Err(Error::new("snapshot too large"));
        }
        Ok(frame)
    }
}

impl Connection {
    pub(crate) fn new(https: bool) -> Self {
        Self {
            https,
            streams: BTreeMap::new(),
        }
    }
    pub(crate) fn count(&self) -> usize {
        self.streams.len()
    }
    pub(crate) fn receive(&mut self, env: &Env<'_>, user: &str, text: &str) -> Vec<String> {
        let Ok(input) = serde_json::from_str::<Value>(text) else {
            return Vec::new();
        };
        match input["_tag"].as_str() {
            Some("Ping") => return vec![json!({"_tag":"Pong"}).to_string()],
            Some("Interrupt") => {
                let id = &input["requestId"];
                self.streams.remove(&id.to_string());
                return vec![
                    json!({"_tag":"Exit","requestId":id,"exit":{"_tag":"Failure","cause":[{"_tag":"Interrupt"}]}})
                        .to_string(),
                ];
            }
            Some("Ack") => {
                if let Some(stream) = self.streams.get_mut(&input["requestId"].to_string()) {
                    stream.outstanding = false;
                    return self.wake(env, user);
                }
                return Vec::new();
            }
            Some("Request") => {}
            _ => return Vec::new(),
        }
        let id = &input["id"];
        if !(id.is_u64() || id.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 128)) {
            return Vec::new();
        }
        let key = id.to_string();
        if self.streams.contains_key(&key) {
            return vec![failure(id, "duplicate request ID")];
        }
        let params = &input["payload"];
        let thread_id = params["threadId"].as_str().unwrap_or_default();
        let tag = input["tag"].as_str().unwrap_or_default();
        let feed = match tag {
            "subscribeServerConfig" => Feed::Config,
            "subscribeServerLifecycle" => Feed::Lifecycle,
            "orchestration.subscribeShell" => Feed::Shell(params["requestCompletionMarker"] == true),
            "orchestration.subscribeThread" if !thread_id.is_empty() => {
                Feed::Thread(thread_id.to_string(), params["requestCompletionMarker"] == true)
            }
            _ => {
                let result = match tag {
                    "server.getConfig" => config(env, user, self.https),
                    "projects.ensureScratch" | "projects.createNew" | "projects.mutate" => {
                        crate::command::project::open(env, user, tag, params)
                    }
                    "orchestration.getThreadProjection" => projection(env, user, thread_id).map(|(_, value)| value),
                    "orchestration.launchThread" => launch(env, user, params),
                    "orchestration.getTurnDiff" | "orchestration.getFullThreadDiff" => {
                        diff(env, user, params, tag == "orchestration.getFullThreadDiff")
                    }
                    "orchestration.getArchivedShellSnapshot" => snapshot(env.facade, user).map(|shell| {
                        json!({
                            "schemaVersion": 1,
                            "snapshotSequence": shell["snapshotSequence"],
                            "projects": shell["projects"],
                            "threads": shell["archivedThreads"]
                        })
                    }),
                    "orchestration.getThreadTitles" | "orchestration.getThreadLinkMetadata" => {
                        snapshot(env.facade, user)
                            .map(|shell| thread_metadata(&shell, params, tag == "orchestration.getThreadTitles"))
                    }
                    "orchestration.getTurnItem" => projection(env, user, thread_id).map(|(_, projection)| {
                        let item = projection["turnItems"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .find(|item| item["id"] == params["itemId"]);
                        json!({"item": item})
                    }),
                    "orchestration.dispatchCommand" => dispatch(env, user, params.get("command").unwrap_or(params))
                        .map_err(|err| Error::new(err.code))
                        .and_then(|receipt| {
                            let seq = match receipt.sequence {
                                Some(seq) => seq,
                                None => crate::change::latest(env.facade)?,
                            };
                            Ok(json!({"sequence":seq}))
                        }),
                    _ => return vec![failure(id, "unsupported RPC method")],
                };
                return vec![result.map_or_else(
                    |_| rejected(id, tag, params, "request refused or unavailable"),
                    |value| success(id, &value),
                )];
            }
        };
        if self.streams.len() >= MAX_STREAMS {
            return vec![failure(id, "stream limit")];
        }
        let mut stream = Subscription {
            id: id.clone(),
            feed,
            cursor: crate::change::Cursor::after(0),
            outstanding: false,
        };
        match stream.chunk(env, user, self.https) {
            Ok(frame) => {
                self.streams.insert(key, stream);
                vec![frame]
            }
            Err(_) => vec![rejected(id, tag, params, "snapshot unavailable")],
        }
    }

    pub(crate) fn wake(&mut self, env: &Env<'_>, user: &str) -> Vec<String> {
        let mut frames = Vec::new();
        if !self
            .streams
            .values()
            .any(|s| !s.outstanding && matches!(s.feed, Feed::Shell(_) | Feed::Thread(..)))
        {
            return frames;
        }
        self.streams.retain(|_, stream| {
            if stream.outstanding || !matches!(stream.feed, Feed::Shell(_) | Feed::Thread(..)) {
                return true;
            }
            // Read user-scoped changes through the native cursor. A different user's changes
            // do not trigger a snapshot. The cursor also re-reads commits that arrived out of order.
            let changed = match stream.cursor.read(env.facade, user) {
                Ok((changes, full)) => {
                    full || changes.iter().any(|change| match &stream.feed {
                        Feed::Thread(id, _) => change.conversation_id.as_ref().is_none_or(|target| target == id),
                        _ => true,
                    })
                }
                Err(_) => {
                    frames.push(failure(&stream.id, "change feed unavailable"));
                    return false;
                }
            };
            if !changed {
                return true;
            }
            match stream.chunk(env, user, self.https) {
                Ok(frame) => {
                    frames.push(frame);
                    true
                }
                Err(_) => {
                    frames.push(failure(&stream.id, "snapshot unavailable"));
                    false
                }
            }
        });
        frames
    }
}

/// Restrict metadata to threads already visible in this user's shell.
fn thread_metadata(shell: &Value, params: &Value, titles_only: bool) -> Value {
    let ids: std::collections::BTreeSet<_> = params["threadIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut result = serde_json::Map::new();
    for thread in [&shell["threads"], &shell["archivedThreads"]]
        .into_iter()
        .filter_map(Value::as_array)
        .flatten()
    {
        let Some(id) = thread["id"].as_str().filter(|id| ids.contains(*id)) else {
            continue;
        };
        let value = if titles_only {
            thread["title"].clone()
        } else {
            json!({"title": thread["title"], "projectId": thread["projectId"]})
        };
        result.insert(id.to_string(), value);
    }
    Value::Object(result)
}

fn diff(env: &Env<'_>, user: &str, input: &Value, full: bool) -> Result<Value, Error> {
    let id = input["threadId"].as_str().ok_or_else(|| Error::new("missing thread"))?;
    let thread = crate::workroot::owned_thread(env.facade, user, id)?
        .filter(|row| text_of(row, "surfaceEnumId").as_deref() == Some(crate::shell::SURFACE))
        .ok_or_else(|| Error::new("unknown thread"))?;
    if input["ignoreWhitespace"] == true
        || text_of(&thread, "workRootId").is_none() && text_of(&thread, "projectId").is_none()
    {
        return Err(Error::new("diff unavailable"));
    }
    let from = if full {
        0
    } else {
        input["fromTurnCount"]
            .as_i64()
            .ok_or_else(|| Error::new("missing start"))?
    };
    let to = input["toTurnCount"].as_i64().ok_or_else(|| Error::new("missing end"))?;
    let mut answer =
        crate::workroot::turn_diff(env.facade, user, id, from, to)?.map_err(|_| Error::new("diff unavailable"))?;
    if answer["truncated"] == true {
        answer["diff"] = json!(format!(
            "{}\n\n[truncated]",
            answer["diff"].as_str().unwrap_or_default()
        ));
    }
    Ok(answer)
}

// Long command IDs get a stable storage key. The full ID remains in the command hash,
// so two different IDs or payloads cannot replay one another's receipt.
fn dispatch(
    env: &Env<'_>,
    user: &str,
    params: &Value,
) -> Result<crate::command::Receipt, crate::command::CommandError> {
    let mut command = params.clone();
    if let Some(id) = params["commandId"]
        .as_str()
        .filter(|id| id.len() > crate::command::COMMAND_ID_MAX)
    {
        let key = crate::command::command_hash(&json!([user, id]));
        command["commandId"] = json!(format!("rpc-{}", &key[..36]));
        command["wireCommandId"] = json!(id);
    }
    crate::command::dispatch(env.facade, user, &command, false)
}

fn launch(env: &Env<'_>, user: &str, params: &Value) -> Result<Value, Error> {
    if !params.is_object() {
        return Err(Error::new("invalid launch"));
    }
    let mut command = params.clone();
    command["type"] = json!("thread.launch");
    let receipt = dispatch(env, user, &command).map_err(|err| Error::new(err.code))?;
    let id = receipt.result["threadId"]
        .as_str()
        .ok_or_else(|| Error::new("missing thread"))?;
    let (seq, projection) = projection(env, user, id)?;
    Ok(
        json!({"threadId":id,"projection":projection,"resumed":receipt.result["resumed"],"sequence":receipt.sequence.unwrap_or(seq)}),
    )
}

/// The HTTP detail snapshot and the socket share the same user check and data.
///
/// # Errors
/// The thread does not belong to this user, was deleted or could not be read.
pub fn detail(env: &Env<'_>, user: &str, id: &str, transcript: bool) -> Result<Value, Error> {
    let (seq, projection) = projection(env, user, id)?;
    if transcript {
        return Ok(
            json!({"threadId":id,"title":projection["thread"]["title"],"updatedAt":projection["updatedAt"],"items":projection["visibleTurnItems"]}),
        );
    }
    let latest = projection["turnItems"]
        .as_array()
        .and_then(|items| items.last())
        .and_then(|item| item["ordinal"].as_u64());
    Ok(
        json!({"snapshotSequence":seq,"projection":projection,"historyCursor":null,"hasMoreHistory":false,"latestLocalTurnOrdinal":latest}),
    )
}

fn projection(env: &Env<'_>, user: &str, id: &str) -> Result<(i64, Value), Error> {
    let native = crate::thread::snapshot(env.facade, user, id)?
        .filter(|v| v["thread"]["id"] == id)
        .ok_or_else(|| Error::new("unknown thread"))?;
    let thread = thread_shell(native["thread"].clone());
    let mut messages = Vec::new();
    let mut items = Vec::new();
    let mut visible = Vec::new();
    for message in native["messages"].as_array().into_iter().flatten() {
        let role = message["role"].as_str().unwrap_or_default();
        if !matches!(role, "assistant" | "user" | "system") {
            continue;
        }
        let text: String = message["parts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|part| part["kind"] == "text")
            .filter_map(|part| part["text"].as_str())
            .collect();
        let created = message["createdAt"].as_str().or(thread["createdAt"].as_str());
        let mid = message["clientMessageId"].as_str().or(message["messageId"].as_str());
        messages.push(json!({"id":mid,"threadId":id,"runId":message["runId"],"nodeId":null,
            "role":role,"createdBy":if role=="user"{"user"}else{"agent"},"creationSource":"web","text":text,"attachments":[],"streaming":false,"createdAt":created,"updatedAt":created}));
        if role == "system" {
            continue;
        }
        let mut item = json!({"id":mid,"threadId":id,"runId":message["runId"],"nodeId":null,
            "providerThreadId":null,"providerTurnId":null,"nativeItemRef":null,"parentItemId":null,"ordinal":items.len()+1,
            "status":"completed","title":null,"startedAt":created,"completedAt":created,"updatedAt":created,
            "type":format!("{role}_message"),"messageId":mid,"text":text,"attachments":[]});
        if role == "user" {
            item["createdBy"] = json!("user");
            item["creationSource"] = json!("web");
            item["inputIntent"] = json!("turn_start");
        } else {
            item["streaming"] = json!(false);
        }
        if message["rolledBack"] != true {
            visible.push(json!({"position":visible.len(),"visibility":"local","sourceThreadId":id,"sourceItemId":mid,"item":item}));
        }
        items.push(item);
    }
    let mut runs = Vec::new();
    for run in native["runs"].as_array().into_iter().flatten() {
        let Some(message) = messages
            .iter()
            .find(|m| m["runId"] == run["runId"] && m["role"] == "user")
        else {
            continue;
        };
        let status = match run["status"].as_str() {
            _ if run["submitted"] == true => "starting",
            Some("limited") => "failed",
            Some("prepared") => "preparing",
            Some(s) => s,
            None => return Err(Error::new("missing run status")),
        };
        runs.push(json!({"id":run["runId"],"threadId":id,"ordinal":run["ordinal"].as_u64().filter(|n|*n>0).unwrap_or(runs.len() as u64+1),
            "providerInstanceId":thread["providerInstanceId"],"modelSelection":thread["modelSelection"],"providerThreadId":null,
            "userMessageId":message["id"],"rootNodeId":null,"activeAttemptId":null,"status":status,
            "requestedAt":run["createdAt"].as_str().or(message["createdAt"].as_str()),"startedAt":run["startedAt"],
            "completedAt":run["endedAt"],"checkpointId":run["checkpoint"]["checkpointId"],"contextHandoffId":null}));
    }
    let mut requests = Vec::new();
    for approval in native["approvals"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["hasRequest"] == true)
    {
        let Some(run) = native["runs"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["runId"] == approval["runId"])
        else {
            continue;
        };
        let session = if let Some(harness) = run["harnessThreadId"].as_str() {
            env.facade
                .find(crate::run::HARNESS_THREAD)?
                .eq("conversationId", moqui_lib::object::Value::string(id))
                .eq("harnessThreadId", moqui_lib::object::Value::string(harness))
                .disable_authz()
                .one()?
                .and_then(|r| text_of(&r, "harnessSessionId"))
        } else {
            None
        };
        let live = session.filter(|_| {
            approval["notResumable"] != true && approval["status"] == "pending" && run["status"] == "waiting"
        });
        let capability = live.map_or_else(
            || json!({"type":"not_resumable","reason":"The provider session cannot accept this request."}),
            |session| json!({"type":"live","providerSessionId":session,"supportsFeedback":true}),
        );
        let status = match approval["status"].as_str() {
            Some("pending") => "pending",
            Some("closed") => "expired",
            _ => "resolved",
        };
        let request = &approval["approvalId"];
        requests.push(json!({"id":request,"nodeId":run["runId"],"providerTurnId":null,"nativeRequestRef":null,"kind":"permission",
            "status":status,"responseCapability":capability,"createdAt":approval["createdAt"],"resolvedAt":approval["resolvedAt"]}));
        let key = format!("approval-{}", request.as_str().unwrap_or_default());
        let prompt = format!(
            "{} {}",
            approval["target"].as_str().unwrap_or("Tool"),
            approval["input"]
        );
        let item = json!({"id":key,"threadId":id,"runId":run["runId"],"nodeId":run["runId"],"providerThreadId":null,"providerTurnId":null,
            "nativeItemRef":null,"parentItemId":null,"ordinal":items.len()+1,"status":if status=="pending"{"waiting"}else{"completed"},
            "title":approval["target"],"startedAt":approval["createdAt"],"completedAt":approval["resolvedAt"],"updatedAt":approval["resolvedAt"].as_str().or(approval["createdAt"].as_str()),
            "type":"approval_request","requestId":request,"requestKind":"permission","prompt":prompt});
        visible.push(
            json!({"position":visible.len(),"visibility":"local","sourceThreadId":id,"sourceItemId":key,"item":item}),
        );
        items.push(item);
    }
    let projection = json!({"thread":thread,"runs":runs,"attempts":[],"nodes":[],"subagents":[],"providerSessions":[],"providerThreads":[],
        "providerTurns":[],"runtimeRequests":requests,"messages":messages,"plans":[],"turnItems":items,"checkpointScopes":[],"checkpoints":[],
        "contextHandoffs":[],"contextTransfers":[],"visibleTurnItems":visible,"updatedAt":thread["updatedAt"]});
    Ok((native["sequence"].as_i64().unwrap_or_default(), projection))
}

#[cfg(test)]
#[path = "t3_tests.rs"]
mod tests;
