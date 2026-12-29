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

//! `__moquiTestHost`, the calls the preludes make into the harness, as a class of the engine-neutral host table
//! (`moqui_core::script::host`), so each script engine's binder installs the same methods
//! ([`moqui_core::script::install_spec_global`]):
//!
//! ```text
//! __moquiTestHost.parallel(n, source, argsJson, transaction, timeoutSeconds) -> '{"results": [...], "errors": [...]}'
//! __moquiTestHost.uploadedFile(fileName, text, contentType?, binary?) -> an uploaded file (binary: each character
//!                                                                     a byte, 0 to 255)
//! __moquiTestHost.setProperty(name, value | null) -> the property as it was, or null
//! __moquiTestHost.setWithheld(json | null) -> what the session's user had turned off for agents, or null
//! __moquiTestHost.setSignedInAgo(millis?)
//! __moquiTestHost.closedFilters(begin) -> null; at the end '[{"entityName", "message"}, ...]'
//! __moquiTestHost.agentTools(path) -> '{"location", "title", "skill", "tools": [...]}'
//! __moquiTestHost.agentTool(path, name, argsJson, preview) -> the tool's answer as JSON
//! __moquiTestHost.call(name, argsJson) -> the client host's answer (moqui test-client)
//! __moquiTestHost.settle(promise) -> {status: "fulfilled" | "rejected", value}
//! ```

use std::sync::Arc;
use std::time::Duration;

use moqui_core::context::ExecutionContext;
use moqui_core::host_method;
use moqui_core::script::host::{Call, HostClass, HostError, Ret};

pub(super) static TEST_HOST: HostClass = HostClass {
    name: "host:MoquiTestHost",
    methods: &[
        // its threads run their own engines; this thread only waits
        host_method!(
            "__moquiTestHost",
            "parallel",
            [Int, Text, Text, Bool, Number],
            None,
            leaf,
            parallel
        ),
        host_method!(
            "__moquiTestHost",
            "uploadedFile",
            [Text, Text, OptNullableText, OptBool],
            None,
            leaf,
            uploaded_file
        ),
        host_method!(
            "__moquiTestHost",
            "setProperty",
            [Text, OptNullableText],
            None,
            leaf,
            set_property
        ),
        host_method!(
            "__moquiTestHost",
            "setConf",
            [Text, OptNullableText],
            None,
            leaf,
            set_conf
        ),
        host_method!(
            "__moquiTestHost",
            "setWithheld",
            [OptNullableText],
            None,
            leaf,
            set_withheld
        ),
        host_method!("__moquiTestHost", "closedFilters", [Bool], None, leaf, closed_filters),
        host_method!(
            "__moquiTestHost",
            "setSignedInAgo",
            [OptNumber],
            None,
            leaf,
            set_signed_in_ago
        ),
        host_method!(
            "__moquiTestHost",
            "operatorCall",
            [Text, Text, OptNumber],
            None,
            operator_call
        ),
        host_method!(
            "__moquiTestHost",
            "sandboxBody",
            [Text, Texts],
            None,
            leaf,
            sandbox_body
        ),
        // a tool's scripts run in the thread's script runtime, not the spec's
        host_method!("__moquiTestHost", "agentTools", [Text], None, agent_tools),
        host_method!(
            "__moquiTestHost",
            "agentTool",
            [Text, Text, Text, Text],
            None,
            agent_tool
        ),
        // a client host's call may reach anything
        host_method!("__moquiTestHost", "call", [Text, Text], None, call),
    ],
    getters: &[],
    hidden: &[host_method!("__moquiTestHost", "runJob", [], None, leaf, run_job)],
    shim_js: Some(SETTLE_JS),
    shim_members: &["settle"],
};

/// `settle(promise)`: run the engine's jobs until the promise fulfills or rejects; `{ status, value }`. A promise still
/// pending when no job is left, or after 10,000 jobs, throws. The engines run no job unless asked
/// (`assert.rejects` calls this).
const SETTLE_JS: &str = r#"(function (proto, hidden) {
    Object.defineProperty(proto, "settle", {
        value: function settle(promise) {
            if (!(promise instanceof Promise)) throw new Error("settle: not a promise");
            let settled = null;
            promise.then(
                (value) => { settled = { status: "fulfilled", value }; },
                (value) => { settled = { status: "rejected", value }; }
            );
            for (let jobs = 0; settled === null; jobs++) {
                if (jobs === 10000 || !hidden.runJob()) throw new Error("settle: the promise is still pending");
            }
            return settled;
        },
        writable: true, enumerable: false, configurable: true
    });
})"#;

fn run_job(call: &mut Call<'_>) -> Result<Ret, HostError> {
    Ok(call.ops.run_pending_job()?.into())
}

/// `parallel(n, source, argsJson, transaction, timeoutSeconds)`: the function source on `n` threads, each with its own
/// execution context and engine; `{results, errors}` as JSON.
fn parallel(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let count = u32::try_from(call.int(0).unwrap_or(0)).unwrap_or(0);
    let source = call.text(1).unwrap_or_default().to_string();
    let args = call.text(2).unwrap_or_default().to_string();
    let transaction = call.bool(3).unwrap_or(false);
    let timeout_seconds = call.number(4).unwrap_or(0.0);
    let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| HostError::message("parallel needs an execution context"))?;
    let timeout = Duration::from_secs_f64(timeout_seconds.max(1.0));
    Ok(super::run::run_parallel(&factory, count, &source, &args, transaction, timeout).into())
}

/// `uploadedFile(fileName, text, contentType)` of the prelude: an uploaded file holding the text.
fn uploaded_file(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let file_name = call.text(0).unwrap_or_default();
    let text = call.text(1).unwrap_or_default();
    let content_type = call.text(2).unwrap_or("text/plain");
    // a picture or another binary file: each character's code a byte (a code over 255 is an error)
    if call.bool(3).unwrap_or(false) {
        let bytes = text
            .chars()
            .map(|c| u8::try_from(u32::from(c)))
            .collect::<Result<Vec<u8>, _>>()
            .map_err(|_| HostError::message("A binary uploadedFile has characters 0 to 255 only".to_string()))?;
        return Ok(moqui_core::script::host::bytes_upload(
            "contentFile",
            file_name,
            content_type,
            bytes,
        ));
    }
    Ok(moqui_core::script::host::text_upload(
        "contentFile",
        file_name,
        content_type,
        text,
    ))
}

/// `setProperty(name, value)`: a process property (`null` clears it); the property as it was, from the process table
/// only, or `null`. Under `setProperty` and `withProperty` (server.js), which keep what to put back when the spec ends
/// (`__moquiTest.restoreProperties`, in cleanupSpec and in [`super::run::run_spec`]'s finish).
fn set_property(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let name = call.text(0).unwrap_or_default().to_string();
    let before = moqui_lib::env::get_property(&name);
    match call.text(1) {
        Some(value) => moqui_lib::env::set_property(&name, value.to_string()),
        None => moqui_lib::env::clear_property(&name),
    }
    Ok(before.into())
}

/// `setSignedInAgo(millis)`: the session's user signed in as by their password that long ago (none: never), as
/// `require#RecentAuth` asks. Under `signedInAgo` (server.js).
fn set_signed_in_ago(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let user_id = moqui_core::user::current_user_id()
        .map_err(|err| HostError::message(err.message()))?
        .unwrap_or_default();
    if user_id.is_empty() {
        return Err(HostError::message("signedInAgo: nobody is signed in"));
    }
    // truncation: an age in milliseconds, far below i64
    #[allow(clippy::cast_possible_truncation)]
    let stamp = call
        .number(0)
        .map(|ago| format!("{} {user_id}", moqui_core::user::now_millis() - ago as i64));
    moqui_core::user::set_session_attribute(moqui_core::user::LAST_AUTH, stamp.as_deref());
    Ok(Ret::Undefined)
}

/// `setWithheld(json)`: narrow the session's user as a drawer or terminal run of an agent is, by `{permissions,
/// artifactGroups, tools}` they turned off for agents (`null` lifts it); what narrowed them before in the same form, or
/// `null`. Under `withWithheld` (server.js), which puts it back.
fn set_withheld(call: &mut Call<'_>) -> Result<Ret, HostError> {
    use moqui_core::user::withhold::{self, Withheld};
    let ids = |json: &serde_json::Value, name: &str| match json.get(name) {
        None => Ok(std::collections::BTreeSet::new()),
        Some(list) => serde_json::from_value(list.clone())
            .map_err(|err| HostError::message(format!("withWithheld {name}: {err}"))),
    };
    let withheld = match call.text(0) {
        None => None,
        Some(text) => {
            let json: serde_json::Value =
                serde_json::from_str(text).map_err(|err| HostError::message(format!("withWithheld: {err}")))?;
            Some(Arc::new(Withheld {
                permissions: ids(&json, "permissions")?,
                artifact_groups: ids(&json, "artifactGroups")?,
                tools: ids(&json, "tools")?,
            }))
        }
    };
    let before = withhold::withheld().map(|held| {
        serde_json::json!({
            "permissions": held.permissions,
            "artifactGroups": held.artifact_groups,
            "tools": held.tools,
        })
        .to_string()
    });
    if withheld.is_none() {
        // a spec whose fn ended as another user has nobody narrowed after it either
        moqui_core::user::session::forget_narrowed_callers();
    }
    withhold::set_withheld(withheld);
    Ok(before.into())
}

/// `closedFilters(begin)`: with `true` the entity filters that fail closed are kept from now on; with `false` the answer is
/// those kept, as JSON. Under `closedFilters` (server.js).
fn closed_filters(call: &mut Call<'_>) -> Result<Ret, HostError> {
    if call.bool(0).unwrap_or(false) {
        moqui_core::user::begin_closed_filters();
        return Ok(None::<String>.into());
    }
    let closed: Vec<serde_json::Value> = moqui_core::user::end_closed_filters()
        .into_iter()
        .map(|closed| serde_json::json!({"entityName": closed.entity_name, "message": closed.message}))
        .collect();
    Ok(serde_json::Value::from(closed).to_string().into())
}

/// `setConf(selector, value)`: the running conf's attribute at the selector, over the conf files, as its environment
/// name would set it (`null` puts back what the files and the environment give); what that name held before as a
/// process property, or `null`. Under `setConf` and `withConf` (server.js), which keep what to put back when the spec
/// ends, as for properties (plans/archive/Conf-Paths.md §4).
fn set_conf(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let selector = call.text(0).unwrap_or_default().to_string();
    let value = call.text(1).map(str::to_string);
    let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| HostError::message("setConf needs an execution context"))?;
    factory
        .set_conf_value(&selector, value.as_deref(), false)
        .map(Ret::from)
        .map_err(|err| HostError::message(err.message()))
}

/// `operatorCall(name, parameters, uid)` of the prelude: a service as a `moqui operator` command runs it
/// ([`moqui_core::service::call_as_operator`]), its parameters and results as JSON. A script outside the test runner has
/// no such call.
fn operator_call(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let failed = |err: &dyn std::fmt::Display| HostError::message(err.to_string());
    let factory = entered_factory("operatorCall")?;
    let given: serde_json::Value = serde_json::from_str(call.text(1).unwrap_or("{}")).map_err(|err| failed(&err))?;
    let parameters = given
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, value)| (name.clone(), moqui_lib::json::from_json(value)))
        .collect();
    let uid = u32::try_from(call.int(2).unwrap_or(0)).unwrap_or(0);
    let out = moqui_core::service::call_as_operator(&factory, uid, call.text(0).unwrap_or_default(), &parameters)
        .map_err(|err| failed(&err.message()))?;
    let out = moqui_lib::object::Value::Map(out.into_iter().collect());
    Ok(moqui_lib::json::to_json(&out).to_string().into())
}

/// `agentTools(path)`: what the screen at `path` (from the webroot, its query the page's parameters) offers agents, for the
/// current user.
fn agent_tools(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let path = call.text(0).unwrap_or_default();
    let factory = entered_factory("agentTools")?;
    let offered = moqui_core::screen::agent_tools::screen_tools(
        &factory,
        moqui_core::screen::ROOT_SCREEN,
        path,
        &std::collections::BTreeMap::new(),
    )
    .map_err(|err| HostError::message(err.message()))?;
    let tools: Vec<serde_json::Value> = offered
        .tools
        .iter()
        .map(|tool| {
            serde_json::json!({
                "name": tool.name,
                "title": tool.title,
                "description": tool.description,
                "authzAction": tool.authz_action,
                "readOnly": tool.read_only,
                "document": tool.document,
                "hasPreview": tool.has_preview,
                "hasTakeBack": tool.has_take_back,
                "inputSchema": moqui_lib::json::to_json(&tool.input_schema),
            })
        })
        .collect();
    let skill = offered
        .skill
        .as_ref()
        .map(|skill| serde_json::json!({"text": skill.text, "skill": skill.skill}));
    Ok(serde_json::json!({
        "location": offered.location,
        "title": offered.title,
        "skill": skill,
        "tools": tools,
        "size": offered.size(),
    })
    .to_string()
    .into())
}

/// `agentTool(path, name, argsJson, optionsJson)`: the answer of a tool of the screen at `path`, run as the current user as an
/// agent's call of it is once it may run; its refusal or error is thrown. With `preview` in the options, what its preview
/// says; with `untold`, the names of the values given that the preview does not tell whole, as the card of the call says; with `takeBack`, the answer of its take-back with that inverse; with `inverse`, `{value, inverse, messages}`.
fn agent_tool(call: &mut Call<'_>) -> Result<Ret, HostError> {
    use moqui_core::screen::agent_tools::{self, ToolCall};
    use moqui_core::screen::agent_words::Words;
    let factory = entered_factory("agentTool")?;
    let parse = |text: &str| -> Result<std::collections::BTreeMap<String, moqui_lib::object::Value>, HostError> {
        let json: serde_json::Value =
            serde_json::from_str(text).map_err(|err| HostError::message(format!("agentTool parameters: {err}")))?;
        match moqui_lib::json::from_json(&json) {
            moqui_lib::object::Value::Map(map) => Ok(map.into_iter().collect()),
            moqui_lib::object::Value::Null => Ok(std::collections::BTreeMap::new()),
            _ => Err(HostError::message("agentTool parameters are an object")),
        }
    };
    let arguments = parse(call.text(2).unwrap_or("null"))?;
    let tool = ToolCall {
        root: moqui_core::screen::ROOT_SCREEN,
        path: call.text(0).unwrap_or_default(),
        tool: call.text(1).unwrap_or_default(),
        page: &std::collections::BTreeMap::new(),
        arguments: &arguments,
        screen_values: None,
        origin: moqui_core::screen::RenderOrigin::Agent {
            agent_id: "test".to_string(),
            run_id: None,
        },
    };
    let options: serde_json::Value = serde_json::from_str(call.text(3).unwrap_or("null"))
        .map_err(|err| HostError::message(format!("agentTool options: {err}")))?;
    let previewed = || agent_tools::preview(&factory, &tool).map_err(|err| HostError::message(err.message()));
    if options["untold"] == true {
        let checked = agent_tools::check(&factory, &tool).map_err(|err| HostError::message(err.message()))?;
        let words = previewed()?.and_then(|answer| Words::of(&answer.value));
        let untold = words.map(|words| {
            let given = checked.arguments.iter().filter(|(name, _)| {
                arguments.contains_key(*name)
                    && checked
                        .document
                        .as_ref()
                        .is_none_or(|document| document.field != **name)
            });
            let untold = given.filter(|(name, value)| !words.tell(name, &moqui_lib::json::to_json(value)));
            untold.map(|(name, _)| name.clone()).collect::<Vec<String>>()
        });
        return Ok(serde_json::json!(untold).to_string().into());
    }
    let answer = if options["preview"] == true {
        previewed()?.map(|mut answer| {
            if let Some(words) = Words::of(&answer.value) {
                answer.value = moqui_lib::object::Value::String(words.text);
            }
            answer
        })
    } else if let Some(inverse) = options.get("takeBack").filter(|inverse| !inverse.is_null()) {
        let answer = agent_tools::take_back(&factory, &tool, &moqui_lib::json::from_json(inverse));
        Some(answer.map_err(|err| HostError::message(err.message()))?)
    } else {
        Some(agent_tools::run(&factory, &tool).map_err(|err| HostError::message(err.message()))?)
    };
    let to_json = moqui_lib::json::to_json;
    Ok(answer
        .map_or(serde_json::Value::Null, |answer| match &answer.inverse {
            inverse if options["inverse"] == true => serde_json::json!({
                "value": to_json(&answer.value),
                "inverse": inverse.as_ref().map(to_json),
                "messages": answer.messages,
            }),
            _ => to_json(&answer.value),
        })
        .to_string()
        .into())
}

fn entered_factory(name: &str) -> Result<Arc<moqui_core::context::ExecutionContextFactory>, HostError> {
    ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| HostError::message(format!("{name} needs an execution context")))
}

/// `sandboxBody(source, names)`: the source as the body of `runInContext`'s function on an engine without `with`
/// ([`super::sandbox`]); one that does not parse throws the parser's message (server.js throws it as a `SyntaxError`).
fn sandbox_body(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let names = call.texts(1).unwrap_or_default();
    super::sandbox::sandbox_body(call.text(0).unwrap_or_default(), names)
        .map(Ret::from)
        .map_err(HostError::Message)
}

/// `call(name, argsJson)`: the call of the client host set on this thread, its error thrown as the script's.
fn call(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let name = call.text(0).unwrap_or_default();
    let args = call.text(1).unwrap_or_default();
    let Some(host) = super::run::current_host() else {
        return Err(HostError::message(format!(
            "{name}: a client test host is not running (moqui test-client)"
        )));
    };
    host.call(name, args).map(Ret::from).map_err(HostError::Message)
}
