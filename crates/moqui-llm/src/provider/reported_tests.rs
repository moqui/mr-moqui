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

use serde_json::json;

use super::{from_lm_studio, from_props, server_root, Reported};
use crate::conf::{EndpointConf, ProtocolId};

#[test]
fn llama_cpp_props_report_the_context_a_request_gets() {
    // the shape of the server README's example
    let props = json!({"default_generation_settings": {"id": 0, "id_task": -1, "n_ctx": 8192}, "total_slots": 2});
    assert_eq!(
        from_props(&props),
        Some(Reported {
            tokens: 8192,
            running: true,
            source: "llama.cpp /props"
        })
    );
    assert_eq!(
        from_props(&json!({"n_ctx": 4096})),
        None,
        "a top-level n_ctx is not the documented place"
    );
    assert_eq!(from_props(&json!({"default_generation_settings": {"n_ctx": 0}})), None);
}

#[test]
fn lm_studio_reports_a_loaded_instance_first_and_else_the_most_the_model_takes() {
    let models = json!({"models": [
        {"key": "qwen/qwen3-8b", "max_context_length": 262144,
         "loaded_instances": [{"id": "qwen/qwen3-8b", "config": {"context_length": 4096}}]},
        {"key": "google/gemma-3-12b", "max_context_length": 131072, "loaded_instances": []}
    ]});
    assert_eq!(
        from_lm_studio(&models, "qwen/qwen3-8b"),
        Some(Reported {
            tokens: 4096,
            running: true,
            source: "LM Studio /api/v1/models"
        })
    );
    assert_eq!(
        from_lm_studio(&models, "google/gemma-3-12b"),
        Some(Reported {
            tokens: 131072,
            running: false,
            source: "LM Studio /api/v1/models"
        })
    );
    // a model the list does not name is no report, never another model's
    assert_eq!(from_lm_studio(&models, "mistral-7b"), None);
    assert_eq!(from_lm_studio(&models, ""), None);
    assert_eq!(
        from_lm_studio(&json!({"data": [{"id": "m", "max_context_length": null}]}), "m"),
        None
    );
}

#[test]
fn the_server_root_is_the_endpoint_url_without_v1() {
    let endpoint = |url: &str| EndpointConf::new("e", ProtocolId::ChatCompletions, url);
    assert_eq!(server_root(&endpoint("http://localhost:8080")), "http://localhost:8080");
    assert_eq!(
        server_root(&endpoint("http://localhost:1234/v1/")),
        "http://localhost:1234"
    );
    // another protocol's endpoint is not asked
    let anthropic = EndpointConf::new("a", ProtocolId::AnthropicMessages, "https://api.anthropic.com");
    assert_eq!(super::read(&anthropic, "claude"), None);
}

/// Answers the two fixture hosts as llama.cpp and LM Studio do, and passes any other request on.
struct Servers {
    seen: std::sync::Mutex<Vec<(String, bool)>>,
}

impl moqui_core::outbound::HttpSender for Servers {
    fn send(
        &self,
        request: moqui_core::outbound::Request,
    ) -> Result<moqui_core::outbound::Response, moqui_lib::error::Error> {
        let answer = |status: u16, body: serde_json::Value| moqui_core::outbound::Response {
            status,
            body: body.to_string(),
            bytes: Vec::new(),
            headers: vec![("content-type".to_string(), "application/json".to_string())],
        };
        let authorized = request
            .headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("authorization") && value == "Bearer sk-local");
        let response = match request.url.as_str() {
            "https://llama.reported.test/props" => answer(200, json!({"default_generation_settings": {"n_ctx": 8192}})),
            "https://lmstudio.reported.test/props" => answer(404, json!({"error": "not found"})),
            "https://lmstudio.reported.test/api/v1/models" => answer(
                200,
                json!({"models": [{"key": "qwen/qwen3-8b", "max_context_length": 262144,
                    "loaded_instances": [{"config": {"context_length": 16384}}]}]}),
            ),
            _ if request.url.contains(".reported.test/") => answer(404, json!({})),
            _ => return moqui_core::outbound::send_default(request),
        };
        self.seen.lock().unwrap().push((request.url.clone(), authorized));
        Ok(response)
    }
}

#[test]
fn each_server_is_asked_with_the_endpoints_key_and_another_answers_nothing() {
    let _turn = moqui_core::user::session::cookie_property_lock();
    let servers = std::sync::Arc::new(Servers {
        seen: std::sync::Mutex::new(Vec::new()),
    });
    moqui_core::outbound::install_http_sender(servers.clone());
    let endpoint = |url: &str| {
        let mut endpoint = EndpointConf::new("local", ProtocolId::ChatCompletions, url);
        endpoint.api_key = Some(crate::conf::Secret("sk-local".to_string()));
        endpoint
    };
    let llama = super::read(&endpoint("https://llama.reported.test/v1"), "any");
    let lm_studio = super::read(&endpoint("https://lmstudio.reported.test"), "qwen/qwen3-8b");
    let neither = super::read(&endpoint("https://hosted.reported.test"), "gpt");
    moqui_core::outbound::clear_http_sender();
    assert_eq!(
        llama,
        Some(Reported {
            tokens: 8192,
            running: true,
            source: "llama.cpp /props"
        })
    );
    assert_eq!(
        lm_studio,
        Some(Reported {
            tokens: 16384,
            running: true,
            source: "LM Studio /api/v1/models"
        })
    );
    assert_eq!(neither, None);
    let seen = servers.seen.lock().unwrap().clone();
    // llama.cpp answered the first request; LM Studio the second; the endpoint's key went with each
    assert_eq!(seen.len(), 5, "{seen:?}");
    assert!(seen.iter().all(|(_, authorized)| *authorized), "{seen:?}");
}
