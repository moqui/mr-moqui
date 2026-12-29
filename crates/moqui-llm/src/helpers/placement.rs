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

use super::*;
use crate::provider::{Message, ModelRequest};

/// A diagnostic must never silently succeed on a different machine.
pub(super) fn try_chat(f: &EntityFacade, id: &str, name: &str, prompt: Option<String>) -> Result<Json, Error> {
    let llm = ExecutionContext::with_current(|ec| crate::facade(ec.factory()))
        .ok_or_else(|| Error::new("No server context"))?;
    let registry = llm.registry(f);
    // the local helper in a container answers the model of the local endpoint that names this one
    let contained = registry
        .contained
        .iter()
        .find(|(mid, member)| {
            member.endpoint.helper_id.as_deref() == Some(id)
                && registry.models.get(*mid).is_some_and(|model| model.conf.name == name)
        })
        .map(|(mid, _)| mid.clone());
    let mut target = registry
        .resolve_model(
            &contained.unwrap_or_else(|| model_id(name)),
            crate::conf::ReasoningLevel::None,
        )
        .map_err(|_| Error::new("Enable the helper and configure the model before trying it"))?;
    target.endpoint = target
        .endpoint
        .members
        .into_iter()
        .find(|m| m.endpoint.helper_id.as_deref() == Some(id))
        .ok_or_else(|| Error::new("This helper is not enabled for this model"))?
        .endpoint;
    let prompt = prompt.unwrap_or_else(|| "Reply with the single word ok".to_string());
    if prompt.len() > 4096 {
        return Err(Error::new("Keep the prompt under 4096 bytes"));
    }
    let request = ModelRequest {
        history: vec![Message::user(prompt)],
        max_output: Some(if moqui_ml_api::chat::replays_reasoning(name) {
            4096
        } else {
            512
        }),
        ..ModelRequest::default()
    };
    let mut options = crate::services::admin_options(&llm, f, crate::usage::CallSource::Test);
    let start = std::time::Instant::now();
    let reply = crate::provider::call(&target, &request, &mut options);
    if reply.finish.error().is_some() || reply.text.trim().is_empty() {
        return Err(Error::new(format!(
            "No final answer from {name} on {id} ({}). Check Calls and the helper log.",
            reply.finish.as_str()
        )));
    }
    Ok(json!(format!(
        "{name} on {id} • {} ms • {}",
        start.elapsed().as_millis(),
        reply.text.trim()
    )))
}

fn gib(value: Option<u64>) -> String {
    value.map_or_else(
        || "unknown".to_string(),
        |n| format!("{:.2} GiB", n as f64 / 1073741824.0),
    )
}
pub(super) fn explanation(report: &Json) -> String {
    let mut detail = Vec::new();
    let need = &report["need"];
    let bytes = need["weights_bytes"]
        .as_u64()
        .zip(need["working_bytes"].as_u64())
        .map(|(a, b)| a.saturating_add(b));
    detail.push(format!(
        "{} on {} • {} estimated • {} free",
        report["fit"].as_str().unwrap_or("unknown fit"),
        report["device"].as_str().unwrap_or("CPU"),
        gib(bytes),
        gib(report["free"].as_u64())
    ));
    if let Some(note) = report["note"].as_str() {
        detail.push(note.into());
    }
    if let Some(reason) = report["plan"]["refused"].as_str() {
        detail.push(reason.into());
    }
    #[cfg(feature = "ml")]
    if let Ok(plan) = serde_json::from_value::<moqui_ml_proto::types::PlanReport>(report["plan"].clone()) {
        detail.extend(crate::local::admin::plan_lines(&plan));
    }
    detail.join(" • ")
}

fn catalog(helper: &EntityValue) -> Vec<Json> {
    text_of(helper, "catalogJson")
        .and_then(|s| serde_json::from_str::<Json>(&s).ok())
        .and_then(|v| v["models"].as_array().cloned())
        .unwrap_or_default()
}

fn context_length(chosen: &Json, body: &Json) -> Result<Option<u64>, Error> {
    let tokens = [
        &body["contextLength"],
        &chosen["own"]["contextLength"],
        &chosen["own"]["settings"]["max_tokens"],
        &chosen["defaults"]["max_tokens"],
    ]
    .into_iter()
    .find_map(Json::as_u64);
    if tokens == Some(0) || (chosen["mode"] == "chat" && tokens.is_none()) {
        return Err(Error::new("Specify a positive context length to compare chat models"));
    }
    Ok(tokens)
}

// Include prefill and queueing in the end-to-end output rate, just like the Calls screen.
fn latest_test(f: &EntityFacade, id: &str, name: &str) -> Result<Option<String>, Error> {
    let tests = f
        .find("moqui.llm.LlmCall")?
        .eq("helperId", Value::string(id))
        .eq("modelId", Value::string(model_id(name)))
        .eq("source", Value::string("test"))
        .eq("finishReason", Value::string("stop"))
        .order_by("startDate", true)
        .limit(1)
        .list()?;
    Ok(tests.values().first().and_then(|record| {
        let tokens = crate::int_of(record, "outputTokens")?;
        let ms = crate::int_of(record, "durationMs")?;
        (ms > 0 && tokens > 0)
            .then(|| format!("{:.1} output tokens/s on last test", tokens as f64 * 1000.0 / ms as f64))
    }))
}

/// Compare saved settings at a common context length. Paths, device and settings may be private
/// to one machine. Never forward them to another, or ask one helper to supply a peer address.
pub(super) fn compare(f: &EntityFacade, selected: &EntityValue, body: &Json) -> Result<Json, Error> {
    let chosen = catalog(selected)
        .into_iter()
        .find(|v| v["id"] == body["model"])
        .ok_or_else(|| Error::new("Refresh this helper's catalog first"))?;
    let group = &chosen["comparisonGroup"];
    let context = context_length(&chosen, body)?;
    let mut details = context
        .map(|n| format!("Comparing at {n} tokens"))
        .into_iter()
        .collect::<Vec<_>>();
    let mut choices = Vec::new();
    for h in f.find(HELPER)?.order_by("helperId", false).list()?.values() {
        if crate::flag_of(h, "disabled") == Some(true) || text_of(h, "state").as_deref() != Some("ready") {
            continue;
        }
        let Some(id) = text_of(h, "helperId") else { continue };
        let Some(url) = text_of(h, "baseUrl") else { continue };
        if text_of(h, "environmentId").is_some_and(|env| check_group(f, &env).is_err()) {
            continue;
        }
        if let Some(app) = text_of(h, "appInstanceId") {
            if check_environment(f, &app, &url).is_err() {
                continue;
            }
        }
        let Some(key) = secrets::named(&key_name(&id, &url, "admin")) else {
            continue;
        };
        let sample = text_of(h, "statusJson")
            .and_then(|s| serde_json::from_str::<Json>(&s).ok())
            .unwrap_or_default();
        let busy = sample["inFlight"].as_u64().unwrap_or_default();
        let cap = sample["maxConcurrent"].as_u64().unwrap_or(1).max(1);
        for entry in catalog(h) {
            if entry["id"] != body["model"]
                && (group.as_str().is_none_or(str::is_empty) || &entry["comparisonGroup"] != group)
            {
                continue;
            }
            let Some(name) = entry["id"].as_str().filter(|s| crate::local::valid_name(s)) else {
                continue;
            };
            let mut query = json!({"model":name});
            if let Some(n) = context {
                query["contextLength"] = json!(n);
            }
            let label = format!("{name} on {id}");
            match request(&url, text_of(h, "tlsCertificate").as_deref(), &key, "place", &query) {
                Ok(report) => {
                    let speed = latest_test(f, &id, name)
                        .unwrap_or_else(|error| {
                            tracing::warn!("Cannot read the last test of {label}: {error}");
                            None
                        })
                        .unwrap_or_else(|| "speed unmeasured".to_string());
                    details.push(format!(
                        "{label} • {} download • {busy}/{cap} active • {speed} • {}",
                        gib(entry["bytes"].as_u64()),
                        explanation(&report)
                    ));
                    let needed = report["need"]["weights_bytes"]
                        .as_u64()
                        .unwrap_or_default()
                        .saturating_add(report["need"]["working_bytes"].as_u64().unwrap_or_default());
                    let spare = report["free"].as_u64().unwrap_or_default().saturating_sub(needed);
                    choices.push((
                        label,
                        entry["bytes"].as_u64().unwrap_or(u64::MAX),
                        report["fit"] == "fits" && report["plan"]["refused"].is_null(),
                        (busy >= cap, busy.saturating_mul(1000) / cap, std::cmp::Reverse(spare)),
                    ));
                }
                Err(err) => details.push(format!("{label} • {err}")),
            }
        }
    }
    choices.sort_by_key(|c| c.3);
    let candidates: Vec<_> = choices
        .iter()
        .map(|(name, size, ok, _)| (name.as_str(), *size, *ok))
        .collect();
    details.insert(0, crate::local::admin::comparison_note(&candidates));
    Ok(json!(details.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn variants_share_the_selected_context_or_an_explicit_override() {
        let mut chat = json!({"mode":"chat","defaults":{"max_tokens":8192}});
        assert_eq!(context_length(&chat, &Json::Null).unwrap(), Some(8192));
        chat["own"] = json!({"contextLength":2048});
        assert_eq!(context_length(&chat, &Json::Null).unwrap(), Some(2048));
        assert_eq!(
            context_length(&chat, &json!({"contextLength":4096})).unwrap(),
            Some(4096)
        );
        assert!(context_length(&chat, &json!({"contextLength":0})).is_err());
        assert!(context_length(&json!({"mode":"chat"}), &Json::Null).is_err());
    }
}
