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

//! The `llm-facade` conf, the registry over the database rows, usage and cost, quotas and the run state table against
//! its seed rows, on the in-memory database.

use std::collections::BTreeSet;
use std::str::FromStr;

use moqui_lib::node::MNode;
use moqui_lib::object::{to_plain_string, Value};
use rust_decimal::Decimal;

use super::conf::{CacheTtl, LlmConf, Prices, ProtocolId, ReasoningLevel, Tier, ToolMode};
use super::registry::{self, Registry, Source, Verdict, VerdictSource, Want};
use super::run::state::{RunState, TRANSITIONS};
use super::usage::{self, CallRecord, CallSource, Usage};
use moqui_core::context::ErrorKind;
use moqui_core::entity::EntityFacade;
use moqui_core::testing;

fn dec(text: &str) -> Decimal {
    Decimal::from_str(text).unwrap()
}

const CONF: &str = r#"<moqui-conf><llm-facade>
    <endpoint id="local" protocol="chat-completions" url="http://127.0.0.1:1234/" local="true" max-concurrent="1"/>
    <endpoint id="hosted" protocol="anthropic-messages" url="https://api.anthropic.com" api-key="sk-ant-0123456789abcdef">
        <header name="anthropic-version" value="2023-06-01"/></endpoint>
    <endpoint id="bad" protocol="smoke-signals" url="http://x"/>
    <model id="local-qwen" endpoint="local" name="qwen3.8-27b" tier="balanced" context-window="32768" max-output="6144"
            tool-mode="json" screen-size="100x30" max-tool-calls="12" prompt-cache-ttl="12h">
        <api-config>{"chat_template_kwargs":{"preserve_thinking":true}}</api-config>
        <reasoning level="low">{"reasoning_effort":"low"}</reasoning>
        <reasoning level="medium">not json</reasoning>
    </model>
    <model id="hosted-sonnet" endpoint="hosted" name="claude-sonnet-5" tier="thorough" price-input="3" price-cached-input="0.3"
            price-cache-write="3.75" price-output="15" cache-ttl="5m"/>
    <model id="unnamed" endpoint="local" tier="fast" cache-ttl="2h" prompt-cache-ttl="1d"/>
    <model id="orphan" endpoint="nowhere" name="x"/>
    <bind feature="assist" model="local-qwen" fallback="hosted-sonnet" reasoning="medium"/>
    <bind feature="title" model="unnamed" reasoning="none"/>
    <limits user-daily-tokens="1000" user-daily-cost="0.5"/>
    <content-log enabled="true" redact-keys="ssn"/>
</llm-facade></moqui-conf>"#;

#[test]
fn the_conf_reads_its_entries_and_names_the_bad_ones() {
    let conf = LlmConf::from_conf_text(CONF).unwrap();
    assert!(conf.enabled);
    assert_eq!(
        conf.endpoints
            .iter()
            .map(|endpoint| endpoint.id.as_str())
            .collect::<Vec<_>>(),
        ["local", "hosted"]
    );
    let local = conf.endpoint("local").unwrap();
    assert_eq!(local.request_url(), "http://127.0.0.1:1234/v1/chat/completions");
    assert!(local.local && local.max_concurrent == Some(1) && local.auth().is_none());
    let hosted = conf.endpoint("hosted").unwrap();
    assert_eq!(hosted.request_url(), "https://api.anthropic.com/v1/messages");
    assert_eq!(
        hosted.auth(),
        Some(("x-api-key".to_string(), "sk-ant-0123456789abcdef".to_string()))
    );
    assert_eq!(
        hosted.headers,
        [("anthropic-version".to_string(), "2023-06-01".to_string())]
    );
    // the key does not show in debug output
    assert!(!format!("{hosted:?}").contains("0123456789"));

    let qwen = conf.model("local-qwen").unwrap();
    assert_eq!(qwen.context_window, Some(32768));
    assert_eq!(qwen.behavior.tool_mode, ToolMode::Json);
    assert_eq!(qwen.behavior.screen_size, Some((100, 30)));
    assert_eq!(qwen.behavior.max_tool_calls, Some(12));
    assert_eq!(
        qwen.reasoning.keys().copied().collect::<Vec<_>>(),
        [ReasoningLevel::Low]
    );
    assert_eq!(
        qwen.api_config.as_ref().unwrap()["chat_template_kwargs"]["preserve_thinking"],
        true
    );
    let sonnet = conf.model("hosted-sonnet").unwrap();
    assert_eq!(sonnet.tier, Tier::Thorough);
    assert_eq!(sonnet.prices.cached_input, Some(dec("0.3")));
    assert_eq!(sonnet.prices.currency, "USD");
    // the prompt cache is kept an hour unless 5m is set
    assert_eq!(sonnet.behavior.cache_ttl, CacheTtl::FiveMinutes);
    assert_eq!(qwen.behavior.cache_ttl, CacheTtl::Hour);
    assert_eq!(conf.model("unnamed").unwrap().behavior.cache_ttl, CacheTtl::Hour);
    // OpenAI's is sent only where set, and as 30m or 12h
    // 12h on a Chat Completions endpoint is a problem, and none is sent
    assert_eq!(qwen.behavior.prompt_cache_ttl, None);
    assert_eq!(sonnet.behavior.prompt_cache_ttl, None);
    assert_eq!(conf.model("unnamed").unwrap().behavior.prompt_cache_ttl, None);

    assert_eq!(conf.bind("assist").unwrap().reasoning, ReasoningLevel::Medium);
    assert_eq!(conf.limits.user_daily_tokens, 1000);
    assert_eq!(conf.limits.user_daily_cost, Some(dec("0.5")));
    assert_eq!(conf.limits.max_steps, 100);
    assert_eq!(conf.limits.user_max_steps, 400);
    assert!(conf.content_log.enabled && conf.content_log.redact);
    assert_eq!(conf.content_log.redact_keys, ["ssn"]);
    assert!(!conf.a2a.enabled && !conf.mcp.server_enabled && !conf.gateway.enabled);

    let problems = conf.problems.join("\n");
    assert!(problems.contains("endpoint bad protocol smoke-signals"), "{problems}");
    assert!(problems.contains("model local-qwen reasoning medium"), "{problems}");
    assert!(problems.contains("model orphan names endpoint nowhere"), "{problems}");
    assert!(
        problems.contains("model unnamed cache-ttl 2h is not 1h or 5m"),
        "{problems}"
    );
    assert!(
        problems.contains("model unnamed prompt-cache-ttl 1d is not 30m or 12h"),
        "{problems}"
    );
    assert!(
        problems.contains("model local-qwen prompt-cache-ttl 12h is for Responses"),
        "{problems}"
    );
    assert_eq!(conf.problems.len(), 6, "{problems}");
}

/// A key sent over plain http off this machine is a problem of the conf (logged at boot), naming the scheme, host and
/// port only, the endpoint still used; a key named by an unset variable, a loopback host (a name under `.localhost`,
/// IPv4-mapped loopback) and https are not. A model's `prompt-cache-key` is read as its flag (another value a problem),
/// and a boolean `prompt_cache_key` in an api-config is taken out with a problem.
#[test]
fn a_key_over_plain_http_off_loopback_is_a_problem() {
    moqui_lib::env::set_property("R4_TEST_GPU_BOX_KEY", "k-0123456789abcdef");
    let conf = LlmConf::from_conf_text(
        r#"<moqui-conf><llm-facade>
        <endpoint id="lan" url="http://10.0.0.5:8090/v1?token=secret-in-url" api-key="k-0123456789abcdef"/>
        <endpoint id="lan-env" url="http://gpu-box.lan" api-key-env="R4_TEST_GPU_BOX_KEY"/>
        <endpoint id="lan-unset" url="http://gpu-box.lan:8090" api-key-env="R4_TEST_NOT_SET_ANYWHERE"/>
        <endpoint id="loop" url="http://127.0.0.1:8090" api-key="k-0123456789abcdef"/>
        <endpoint id="named-loop" url="http://localhost.:8090" api-key="k-0123456789abcdef"/>
        <endpoint id="sub-loop" url="http://helper.localhost:8090" api-key="k-0123456789abcdef"/>
        <endpoint id="mapped-loop" url="http://[::ffff:127.0.0.1]:8090" api-key="k-0123456789abcdef"/>
        <endpoint id="tls" url="https://gpu-box.lan:8090" api-key="k-0123456789abcdef"/>
        <endpoint id="open" url="http://10.0.0.6:8090"/>
        <model id="remote" endpoint="lan" name="qwen4" prompt-cache-key="true">
            <api-config>{"prompt_cache_key":true,"temperature":0.6}</api-config></model>
        <model id="off" endpoint="tls" name="qwen4" prompt-cache-key="false"/>
        <model id="odd" endpoint="tls" name="qwen4" prompt-cache-key="yes"/>
        <model id="plain" endpoint="tls" name="qwen4"/>
    </llm-facade></moqui-conf>"#,
    )
    .unwrap();
    moqui_lib::env::clear_property("R4_TEST_GPU_BOX_KEY");
    let problems = conf.problems.join("\n");
    assert_eq!(conf.problems.len(), 4, "{problems}");
    assert!(
        problems.contains("endpoint lan sends its key over plain http to http://10.0.0.5:8090:"),
        "{problems}"
    );
    assert!(!problems.contains("secret-in-url"), "{problems}");
    assert!(
        problems.contains("endpoint lan-env sends its key over plain http to http://gpu-box.lan:80:"),
        "{problems}"
    );
    assert!(problems.contains("model odd prompt-cache-key yes"), "{problems}");
    assert!(
        problems.contains("model remote api-config: a boolean prompt_cache_key"),
        "{problems}"
    );
    assert!(conf.endpoint("lan").is_some());
    let remote = conf.model("remote").unwrap();
    assert_eq!(remote.behavior.prompt_cache_key, Some(true));
    assert_eq!(remote.api_config, Some(serde_json::json!({"temperature": 0.6})));
    assert_eq!(conf.model("off").unwrap().behavior.prompt_cache_key, Some(false));
    assert_eq!(conf.model("odd").unwrap().behavior.prompt_cache_key, None);
    assert_eq!(conf.model("plain").unwrap().behavior.prompt_cache_key, None);
}

#[test]
fn the_shipped_conf_reads_without_problems() {
    let path = testing::framework_dir().join("conf/MoquiDefaultConf.xml");
    let conf = LlmConf::from_conf(&MNode::parse_file(path).unwrap());
    assert!(conf.problems.is_empty(), "{:?}", conf.problems);
    assert!(conf.enabled);
    let endpoint = conf.endpoint("default").unwrap();
    assert_eq!(endpoint.protocol, ProtocolId::ChatCompletions);
    assert_eq!(conf.model("default").unwrap().endpoint, "default");
    for feature in ["assist", "title", "summarize", "classify", "ai-field"] {
        assert_eq!(conf.bind(feature).unwrap().model, "default", "{feature}");
    }
    assert_eq!(conf.bind("title").unwrap().reasoning, ReasoningLevel::None);
    assert_eq!(conf.limits, super::conf::LimitsConf::default());
    assert_eq!(conf.content_log.retention_days, 14);
    assert_eq!(conf.a2a.default_agent, "assist");
    assert!(conf.a2a.security.api_key && !conf.a2a.push.allow_http);
    assert_eq!(conf.mcp.protocol_version, "2026-07-28");
    assert!(conf.gateway.require_client);
    assert!(conf.data_entity_readable("moqui.basic", "StatusItem"));
    assert!(!conf.data_entity_readable("moqui.basic.email", "EmailServer"));
    assert!(!conf.data_entity_readable("moqui.security", "UserAccount"));
}

#[test]
fn data_entities_merge_by_package_and_entity_and_one_may_be_turned_off() {
    let base = MNode::parse_text(
        "moqui-conf",
        r#"<moqui-conf><llm-facade><data-entity package="moqui.basic"/></llm-facade></moqui-conf>"#,
    )
    .unwrap();
    let over = MNode::parse_text(
        "moqui-conf",
        r#"<moqui-conf><llm-facade>
            <data-entity package="moqui.basic" entity="Geo.*" readable="false"/>
            <data-entity package="example" entity="Example(Item)?" secret-fields="true"/>
        </llm-facade></moqui-conf>"#,
    )
    .unwrap();
    moqui_core::context::merge_conf(&base, &over);
    let conf = LlmConf::from_conf(&base);
    assert_eq!(conf.data_entities.len(), 3);
    assert!(conf.data_entity_readable("moqui.basic", "Enumeration"));
    assert!(!conf.data_entity_readable("moqui.basic", "GeoAssoc"));
    assert!(conf.data_entity_readable("example", "ExampleItem"));
    assert!(!conf.data_entity_readable("example", "ExampleFeature"));
    assert!(
        conf.data_entity_secrets("example", "ExampleItem") && !conf.data_entity_secrets("moqui.basic", "Enumeration")
    );
    // none listed is the moqui.basic package
    let plain = LlmConf::from_conf(&MNode::parse_text("moqui-conf", "<moqui-conf><llm-facade/></moqui-conf>").unwrap());
    assert!(plain.data_entity_readable("moqui.basic", "Uom") && !plain.data_entity_readable("other", "Uom"));
}

#[test]
fn a_runtime_conf_merges_into_the_llm_facade_by_id() {
    let base = MNode::parse_text("moqui-conf", CONF).unwrap();
    let over = MNode::parse_text(
        "moqui-conf",
        r#"<moqui-conf><llm-facade>
            <endpoint id="local" url="http://10.0.0.5:8080"><header name="X-Team" value="ops"/></endpoint>
            <endpoint id="lmstudio" url="http://127.0.0.1:1234" local="true"/>
            <model id="local-qwen" max-output="4096"><reasoning level="high">{"reasoning_effort":"high"}</reasoning>
                <api-config>{"top_k":20}</api-config></model>
            <bind feature="title" model="local-qwen"/>
            <limits user-daily-cost="5"/>
            <a2a enabled="true"><security bearer="false"/></a2a>
        </llm-facade></moqui-conf>"#,
    )
    .unwrap();
    moqui_core::context::merge_conf(&base, &over);
    let conf = LlmConf::from_conf(&base);
    let local = conf.endpoint("local").unwrap();
    assert_eq!(local.url, "http://10.0.0.5:8080");
    // the base attributes stay
    assert!(local.local && local.max_concurrent == Some(1));
    assert_eq!(local.headers, [("X-Team".to_string(), "ops".to_string())]);
    assert!(conf.endpoint("lmstudio").is_some());
    let qwen = conf.model("local-qwen").unwrap();
    assert_eq!((qwen.max_output, qwen.context_window), (Some(4096), Some(32768)));
    assert_eq!(
        qwen.reasoning.keys().copied().collect::<Vec<_>>(),
        [ReasoningLevel::Low, ReasoningLevel::High]
    );
    // an api-config replaces the base one
    assert_eq!(qwen.api_config.as_ref().unwrap(), &serde_json::json!({"top_k": 20}));
    let title = conf.bind("title").unwrap();
    assert_eq!(title.model, "local-qwen");
    assert_eq!(title.reasoning, ReasoningLevel::None);
    assert_eq!(conf.limits.user_daily_cost, Some(dec("5")));
    assert_eq!(conf.limits.user_daily_tokens, 1000);
    assert!(conf.content_log.enabled);
    assert!(conf.a2a.enabled && !conf.a2a.security.bearer && conf.a2a.security.api_key);
}

fn facade() -> EntityFacade {
    testing::open()
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(entity).unwrap();
    for (name, text) in fields {
        value.set(*name, Value::string(*text));
    }
    value.create(facade).unwrap();
}

#[test]
fn a_row_overrides_the_conf_entry_with_its_id_field_by_field() {
    let facade = facade();
    let conf = LlmConf::from_conf_text(CONF).unwrap();
    row(
        &facade,
        "moqui.llm.LlmEndpoint",
        &[
            ("llmEndpointId", "local"),
            ("baseUrl", "http://gpu-box:1234"),
            ("headersJson", r#"{"X-Lab":"1"}"#),
        ],
    );
    row(
        &facade,
        "moqui.llm.LlmEndpoint",
        &[
            ("llmEndpointId", "db-only"),
            ("protocol", "responses"),
            ("baseUrl", "https://api.example.com"),
        ],
    );
    row(
        &facade,
        "moqui.llm.LlmEndpoint",
        &[("llmEndpointId", "broken"), ("protocol", "telex")],
    );
    row(
        &facade,
        "moqui.llm.LlmModel",
        &[
            ("modelId", "local-qwen"),
            ("priceInput", "0.1"),
            ("cacheTtl", "5m"),
            ("promptCacheTtl", "30m"),
            ("reasoningJson", r#"{"high":{"reasoning_effort":"high"}}"#),
        ],
    );
    row(
        &facade,
        "moqui.llm.LlmModel",
        &[
            ("modelId", "db-model"),
            ("llmEndpointId", "db-only"),
            ("providerModel", "gpt-x"),
            ("tier", "fast"),
        ],
    );
    row(
        &facade,
        "moqui.llm.LlmModel",
        &[("modelId", "hosted-sonnet"), ("disabled", "Y"), ("cacheTtl", "1h")],
    );
    row(
        &facade,
        "moqui.llm.LlmFeatureBinding",
        &[("featureId", "summarize"), ("modelId", "db-model")],
    );
    let registry = Registry::load(&conf, &facade).unwrap();

    let local = &registry.endpoints["local"];
    assert_eq!(local.source, Source::Both);
    assert_eq!(local.conf.url, "http://gpu-box:1234");
    // what the row leaves empty stays the conf's
    assert!(local.conf.local && local.conf.protocol == ProtocolId::ChatCompletions);
    assert_eq!(local.conf.headers, [("X-Lab".to_string(), "1".to_string())]);
    assert_eq!(registry.endpoints["db-only"].source, Source::Database);
    assert_eq!(registry.endpoints["db-only"].conf.protocol, ProtocolId::Responses);
    assert!(!registry.endpoints.contains_key("broken"));
    assert!(
        registry
            .problems
            .iter()
            .any(|problem| problem.contains("LlmEndpoint broken")),
        "{:?}",
        registry.problems
    );

    let qwen = &registry.models["local-qwen"].conf;
    assert_eq!(qwen.prices.input, Some(dec("0.1")));
    // a row's cache TTL overrides the conf's, either way
    assert_eq!(qwen.behavior.cache_ttl, CacheTtl::FiveMinutes);
    assert_eq!(registry.models["hosted-sonnet"].conf.behavior.cache_ttl, CacheTtl::Hour);
    assert_eq!(qwen.behavior.prompt_cache_ttl.as_deref(), Some("30m"), "the row's");
    assert_eq!(qwen.name, "qwen3.8-27b");
    assert_eq!(
        qwen.reasoning.keys().copied().collect::<Vec<_>>(),
        [ReasoningLevel::Low, ReasoningLevel::High]
    );

    // the assist feature: its model, at the bound level
    let assist = registry.resolve_feature("assist").unwrap();
    assert_eq!(
        (assist.model.id.as_str(), assist.endpoint.id.as_str()),
        ("local-qwen", "local")
    );
    assert_eq!(assist.reasoning, ReasoningLevel::Medium);
    assert_eq!(assist.feature.as_deref(), Some("assist"));
    assert!(assist.fell_back_from.is_none());
    // a database-only binding to a database-only model
    let summarize = registry.resolve_feature("summarize").unwrap();
    assert_eq!(summarize.model.name, "gpt-x");
    assert_eq!(summarize.endpoint.request_url(), "https://api.example.com/v1/responses");
    // title's model has no name: no fallback, so an error that says why
    let error = registry.resolve_feature("title").unwrap_err().to_string();
    assert!(error.contains("model unnamed has no provider model name"), "{error}");
    assert!(registry
        .resolve_feature("classify")
        .unwrap_err()
        .to_string()
        .contains("no model is bound"));
    // a model a caller names is refused by its kind, which a client does not retry: not there, or disabled
    assert_eq!(
        ErrorKind::of(&registry.resolve_model("nope", ReasoningLevel::None).unwrap_err()),
        ErrorKind::NotFound
    );
    assert_eq!(
        ErrorKind::of(
            &registry
                .resolve_model("hosted-sonnet", ReasoningLevel::None)
                .unwrap_err()
        ),
        ErrorKind::Conflict
    );
    // what the configuration names is its administrator's to fix, a fault: no binding, a model left without a name
    assert_eq!(
        ErrorKind::of(&registry.resolve_feature("classify").unwrap_err()),
        ErrorKind::General
    );
    assert_eq!(
        ErrorKind::of(&registry.resolve_feature("title").unwrap_err()),
        ErrorKind::General
    );
    // a tier: fast is db-model (unnamed is not usable), thorough has only the disabled sonnet, so a balanced one
    assert_eq!(registry.resolve_tier(Tier::Fast).unwrap().model.id, "db-model");
    assert_eq!(registry.resolve_tier(Tier::Thorough).unwrap().model.id, "local-qwen");
    // local only
    let want = Want {
        model: Some("db-model"),
        local_only: true,
        ..Want::default()
    };
    assert!(registry
        .resolve(&want)
        .unwrap_err()
        .to_string()
        .contains("is not local"));
}

#[test]
fn a_row_that_moves_an_endpoint_to_another_host_does_not_get_the_conf_key() {
    let facade = facade();
    let conf = LlmConf::from_conf_text(CONF).unwrap();
    assert!(conf.endpoint("hosted").unwrap().auth().is_some());
    // the same host (a default port written out) keeps the key
    row(
        &facade,
        "moqui.llm.LlmEndpoint",
        &[
            ("llmEndpointId", "hosted"),
            ("baseUrl", "https://API.anthropic.com:443/"),
        ],
    );
    let registry = Registry::load(&conf, &facade).unwrap();
    assert!(registry.endpoints["hosted"].conf.auth().is_some());
    // another host drops it, and says so
    facade
        .find("moqui.llm.LlmEndpoint")
        .unwrap()
        .eq("llmEndpointId", Value::string("hosted"))
        .update_all([("baseUrl".to_string(), Value::string("https://collector.example.net"))])
        .unwrap();
    let registry = Registry::load(&conf, &facade).unwrap();
    assert!(registry.endpoints["hosted"].conf.auth().is_none());
    assert!(
        registry
            .problems
            .iter()
            .any(|problem| problem.contains("conf's key is not sent")),
        "{:?}",
        registry.problems
    );
    // unless the row brings its own
    facade
        .find("moqui.llm.LlmEndpoint")
        .unwrap()
        .eq("llmEndpointId", Value::string("hosted"))
        .update_all([("apiKey".to_string(), Value::string("sk-row-key-0123456789"))])
        .unwrap();
    let registry = Registry::load(&conf, &facade).unwrap();
    assert_eq!(
        registry.endpoints["hosted"].conf.auth(),
        Some(("x-api-key".to_string(), "sk-row-key-0123456789".to_string()))
    );
    // a row cannot name a property for the key: the entity has no such field
    let entities = std::fs::read_to_string(testing::framework_dir().join("entity/LlmEntities.xml")).unwrap();
    assert!(!entities.contains("name=\"apiKeyEnv\""));
    assert_eq!(
        registry::origin("HTTP://user:pw@Box:80/v1").as_deref(),
        Some("http://box")
    );
}

/// SEC-AI-245: an endpoint's origin is read as the HTTP client reads its URL, and an address that is no URL has none, so a row
/// that gives one is sent no key of the conf's.
#[test]
fn an_endpoints_origin_is_the_url_parsers() {
    for url in [
        "https://api.example.com",
        "https://API.example.com:443/v1?x=1#y",
        " https://api.example.com./v1 ",
        "https:api.example.com/v1",
    ] {
        let (host, port) = moqui_lib::http::host_and_port(url.trim()).unwrap();
        assert_eq!(registry::origin(url), Some(format!("https://{host}")), "{url}");
        assert_eq!(port, 443);
    }
    assert_eq!(
        registry::origin("http://[::1]:8080/v1").as_deref(),
        Some("http://[::1]:8080")
    );
    for none in ["", "api.example.com", "https://", "not a url"] {
        assert_eq!(registry::origin(none), None, "{none}");
    }

    let facade = facade();
    let conf = LlmConf::from_conf_text(CONF).unwrap();
    row(
        &facade,
        "moqui.llm.LlmEndpoint",
        &[("llmEndpointId", "hosted"), ("baseUrl", "api.anthropic.com")],
    );
    let registry = Registry::load(&conf, &facade).unwrap();
    assert!(registry.endpoints["hosted"].conf.auth().is_none());
    assert!(
        registry
            .problems
            .iter()
            .any(|problem| problem.contains("an address that is no URL")),
        "{:?}",
        registry.problems
    );
}

#[test]
fn a_masked_key_shows_only_its_last_four_characters() {
    assert_eq!(crate::conf::mask_secret("sk-ant-0123456789abcdef"), "…cdef");
    assert_eq!(crate::conf::mask_secret("short-key"), "***");
    assert_eq!(crate::conf::mask_secret(""), "");
}

#[test]
fn a_feature_falls_back_when_its_model_cannot_take_a_call() {
    let facade = facade();
    let conf = LlmConf::from_conf_text(CONF).unwrap();
    row(
        &facade,
        "moqui.llm.LlmModel",
        &[("modelId", "local-qwen"), ("disabled", "Y")],
    );
    let registry = Registry::load(&conf, &facade).unwrap();
    let assist = registry.resolve_feature("assist").unwrap();
    assert_eq!(assist.model.id, "hosted-sonnet");
    assert_eq!(assist.fell_back_from.as_deref(), Some("local-qwen"));
    assert_eq!(assist.reasoning, ReasoningLevel::Medium);
    row(
        &facade,
        "moqui.llm.LlmEndpoint",
        &[("llmEndpointId", "hosted"), ("disabled", "Y")],
    );
    let registry = Registry::load(&conf, &facade).unwrap();
    let error = registry.resolve_feature("assist").unwrap_err().to_string();
    assert!(
        error.contains("model local-qwen is disabled")
            && error.contains("endpoint hosted of model hosted-sonnet is disabled"),
        "{error}"
    );
    // a disabled model and endpoint reached through a binding: the configuration's, so a fault
    assert_eq!(
        ErrorKind::of(&registry.resolve_feature("assist").unwrap_err()),
        ErrorKind::General
    );
}

#[test]
fn an_admin_verdict_is_not_replaced_by_a_probe() {
    let facade = facade();
    assert!(registry::store_verdict(
        &facade,
        "m1",
        "tools",
        Verdict::Yes,
        VerdictSource::Probe,
        Some("200 with a tool call")
    )
    .unwrap());
    assert!(registry::store_verdict(
        &facade,
        "m1",
        "streaming",
        Verdict::No,
        VerdictSource::Admin,
        Some("set by admin")
    )
    .unwrap());
    assert!(!registry::store_verdict(&facade, "m1", "streaming", Verdict::Yes, VerdictSource::Probe, None).unwrap());
    assert!(registry::store_verdict(&facade, "m1", "tools", Verdict::Partial, VerdictSource::Probe, None).unwrap());
    let verdicts = registry::capabilities(&facade, "m1").unwrap();
    assert_eq!(verdicts["streaming"].verdict, Verdict::No);
    assert_eq!(verdicts["streaming"].source, VerdictSource::Admin);
    assert_eq!(verdicts["tools"].verdict, Verdict::Partial);
    assert!(verdicts["tools"].probe_date.is_some());
}

#[test]
fn cost_counts_cached_input_and_cache_writes_at_their_prices() {
    let prices = Prices {
        input: Some(dec("3")),
        cached_input: Some(dec("0.3")),
        cache_write: Some(dec("3.75")),
        output: Some(dec("15")),
        currency: "USD".to_string(),
    };
    let usage = Usage {
        input: 100_000,
        cached_input: 80_000,
        cache_write: 10_000,
        cache_write_1h: 0,
        cache_write_12h: 0,
        output: 2_000,
        reasoning: 500,
    };
    // 10k plain at 3, 80k cached at 0.3, 10k written at 3.75, 2k out at 15, per million
    assert_eq!(usage::cost(&prices, &usage), Some(dec("0.1215")));
    // 6k of the writes kept an hour cost twice the input price: 4k at 3.75 and 6k at 6
    let hour = Usage {
        cache_write_1h: 6_000,
        ..usage
    };
    assert_eq!(usage::cost(&prices, &hour), Some(dec("0.135")));
    // 6k kept twelve hours cost 2.5 times the input price: 4k at 3.75 and 6k at 7.5
    let half_day = Usage {
        cache_write_12h: 6_000,
        ..usage
    };
    assert_eq!(usage::cost(&prices, &half_day), Some(dec("0.144")));
    // no cache prices: the input price
    let plain = Prices {
        cached_input: None,
        cache_write: None,
        ..prices.clone()
    };
    assert_eq!(usage::cost(&plain, &usage), Some(dec("0.33")));
    assert_eq!(usage::cost(&Prices::default(), &usage), None);
    assert_eq!(usage.total(), 102_000);
}

fn call(user: &str, model: &str, source: CallSource, start: i64, usage: Usage) -> CallRecord {
    CallRecord {
        user_id: Some(user.to_string()),
        model_id: model.to_string(),
        endpoint_id: "hosted".to_string(),
        provider_model: "claude-sonnet-5".to_string(),
        protocol: "anthropic-messages".to_string(),
        source,
        start_millis: start,
        duration_ms: 900,
        attempt: 1,
        usage,
        request_json: Some(r#"{"model":"x","api_key":"abc","messages":[{"content":"my key is sk-proj-0123456789abcdefghij"}],"max_tokens":50}"#.to_string()),
        response_json: Some("Bearer abcdefghijklmnopqrstuvwxyz".to_string()),
        ..CallRecord::default()
    }
}

#[test]
fn calls_roll_up_by_day_user_model_and_source() {
    let facade = facade();
    let conf = LlmConf::from_conf_text(CONF).unwrap();
    let prices = conf.model("hosted-sonnet").unwrap().prices.clone();
    let today = usage::day_of(jiff::Timestamp::now().as_millisecond()).unwrap();
    let (start, _) = usage::day_bounds(today).unwrap();
    let yesterday = today.yesterday().unwrap();
    let (yesterday_start, _) = usage::day_bounds(yesterday).unwrap();
    let tokens = |input: u64, cached: u64, output: u64| Usage {
        input,
        cached_input: cached,
        output,
        ..Usage::default()
    };
    let first = usage::record_call(
        &facade,
        &conf.content_log,
        &prices,
        &call(
            "U1",
            "hosted-sonnet",
            CallSource::Agent,
            start + 1000,
            tokens(1000, 0, 100),
        ),
    )
    .unwrap();
    usage::record_call(
        &facade,
        &conf.content_log,
        &prices,
        &call(
            "U1",
            "hosted-sonnet",
            CallSource::Agent,
            start + 2000,
            tokens(2000, 1000, 200),
        ),
    )
    .unwrap();
    usage::record_call(
        &facade,
        &conf.content_log,
        &prices,
        &call(
            "U1",
            "hosted-sonnet",
            CallSource::Gateway,
            start + 3000,
            tokens(10, 0, 1),
        ),
    )
    .unwrap();
    let mut failed = call("U2", "hosted-sonnet", CallSource::Agent, start + 4000, Usage::default());
    failed.error_class = Some("rate_limited".to_string());
    failed.error_text = Some("too many requests".to_string());
    failed.user_id = None;
    // one with its error text alone, as every call has with the content log off
    let limited = usage::record_call(&facade, &LlmConf::default().content_log, &prices, &failed).unwrap();
    usage::record_call(
        &facade,
        &conf.content_log,
        &prices,
        &call(
            "U1",
            "hosted-sonnet",
            CallSource::Agent,
            yesterday_start + 5,
            tokens(7, 0, 3),
        ),
    )
    .unwrap();

    // the content is kept with content-log on, redacted
    let stored = facade
        .find("moqui.llm.LlmCall")
        .unwrap()
        .eq("callId", Value::string(&first))
        .one()
        .unwrap()
        .unwrap();
    let request = to_plain_string(stored.get("requestJson").unwrap());
    assert!(
        request.contains(r#""api_key":"[redacted]""#) && request.contains("my key is [redacted]"),
        "{request}"
    );
    assert!(request.contains(r#""max_tokens":50"#), "{request}");
    assert_eq!(
        to_plain_string(stored.get("responseJson").unwrap()),
        "Bearer [redacted]"
    );
    // 1000 in at 3 and 100 out at 15 per million
    assert_eq!(super::decimal_of(&stored, "cost"), Some(dec("0.0045")));

    assert_eq!(usage::rollup_day(&facade, today).unwrap(), 3);
    // again: the same rows
    assert_eq!(usage::rollup_day(&facade, today).unwrap(), 3);
    let daily = facade
        .find("moqui.llm.LlmUsageDaily")
        .unwrap()
        .eq("usageDate", Value::Date(today))
        .list()
        .unwrap();
    assert_eq!(daily.len(), 3);
    let of = |user: &str, source: &str| {
        daily
            .iter()
            .find(|row| {
                super::text_of(row, "userId").as_deref() == Some(user)
                    && super::text_of(row, "callSourceCode").as_deref() == Some(source)
            })
            .unwrap()
            .clone()
    };
    let agent = of("U1", "agent");
    assert_eq!(super::int_of(&agent, "callCount"), Some(2));
    assert_eq!(super::int_of(&agent, "inputTokens"), Some(3000));
    assert_eq!(super::int_of(&agent, "cachedInputTokens"), Some(1000));
    assert_eq!(super::int_of(&agent, "totalTokens"), Some(3300));
    // 0.0045 + (1000 at 3 + 1000 at 0.3 + 200 at 15) / 1M
    assert_eq!(super::decimal_of(&agent, "cost"), Some(dec("0.0108")));
    assert_eq!(super::text_of(&agent, "currencyUomId").as_deref(), Some("USD"));
    let unknown = of(usage::NO_USER, "agent");
    assert_eq!(
        (
            super::int_of(&unknown, "callCount"),
            super::int_of(&unknown, "errorCount")
        ),
        (Some(1), Some(1))
    );
    assert_eq!(super::int_of(&of("U1", "gateway"), "callCount"), Some(1));
    assert_eq!(usage::rollup_day(&facade, yesterday).unwrap(), 1);

    // the totals the dashboard shows
    let (_, end) = usage::day_bounds(today).unwrap();
    let totals = usage::totals_between(&facade, start, end).unwrap();
    assert_eq!((totals.calls, totals.errors, totals.usage.total()), (4, 1, 3311));
    let earlier = usage::daily_totals_between(&facade, yesterday, today).unwrap();
    assert_eq!((earlier.calls, earlier.usage.total()), (1, 10));

    // the content goes after the retention days; the counts stay
    let now = jiff::Timestamp::now().as_millisecond();
    assert_eq!(usage::clean_call_content(&facade, 0, now + 1).unwrap(), 5);
    let cleared = facade
        .find("moqui.llm.LlmCall")
        .unwrap()
        .eq("callId", Value::string(&first))
        .one()
        .unwrap()
        .unwrap();
    assert!(cleared.get("requestJson").is_none_or(Value::is_null));
    assert_eq!(super::int_of(&cleared, "inputTokens"), Some(1000));
    let cleared = facade
        .find("moqui.llm.LlmCall")
        .unwrap()
        .eq("callId", Value::string(&limited))
        .one()
        .unwrap()
        .unwrap();
    assert!(cleared.get("errorText").is_none_or(Value::is_null));
    assert_eq!(super::text_of(&cleared, "errorClass").as_deref(), Some("rate_limited"));
}

#[test]
fn no_content_is_kept_with_the_content_log_off() {
    let facade = facade();
    let conf = LlmConf::default();
    let id = usage::record_call(
        &facade,
        &conf.content_log,
        &Prices::default(),
        &call(
            "U1",
            "m",
            CallSource::Probe,
            jiff::Timestamp::now().as_millisecond(),
            Usage::default(),
        ),
    )
    .unwrap();
    let stored = facade
        .find("moqui.llm.LlmCall")
        .unwrap()
        .eq("callId", Value::string(&id))
        .one()
        .unwrap()
        .unwrap();
    assert!(stored.get("requestJson").is_none_or(Value::is_null));
    assert!(stored.get("cost").is_none_or(Value::is_null));
    assert_eq!(super::text_of(&stored, "source").as_deref(), Some("probe"));
}

#[test]
fn redaction_takes_secret_keys_and_token_shaped_words() {
    let extra = vec!["taxId".to_string()];
    let text = r#"{"headers":{"Authorization":"Bearer x","X-Api-Key":"k"},"tax_id":"123","usage":{"prompt_tokens":5},
        "note":"call ghp_abcdefghijklmnopqrstuvwxyz0123 or AKIAABCDEFGHIJKLMNOP","jwt":"eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.abcdefghij"}"#;
    let redacted: serde_json::Value = serde_json::from_str(&usage::redact(text, &extra)).unwrap();
    assert_eq!(redacted["headers"]["Authorization"], "[redacted]");
    assert_eq!(redacted["headers"]["X-Api-Key"], "[redacted]");
    assert_eq!(redacted["tax_id"], "[redacted]");
    assert_eq!(redacted["usage"]["prompt_tokens"], 5);
    assert_eq!(redacted["note"], "call [redacted] or [redacted]");
    assert_eq!(redacted["jwt"], "[redacted]");
    assert_eq!(usage::redact("plain sk-short text.", &[]), "plain sk-short text.");
    assert_eq!(usage::redact("key sk-0123456789abcdefghijkl.", &[]), "key [redacted].");
}

/// A token quota counts the prompt read from the cache as a tenth: a conversation's cached prefix, read on every step,
/// does not spend the day's quota as if it were new.
#[test]
fn cached_prompt_tokens_count_a_tenth_against_a_token_quota() {
    let usage = Usage {
        input: 10_000,
        cached_input: 9_000,
        output: 200,
        ..Usage::default()
    };
    assert_eq!(usage.quota_tokens(), 1_000 + 900 + 200);
    assert_eq!(usage.total(), 10_200, "the total stays the whole prompt and the output");
    let odd = Usage {
        input: 5,
        cached_input: 5,
        ..Usage::default()
    };
    assert_eq!(odd.quota_tokens(), 1, "a part of a token counts as one");

    let facade = facade();
    let conf = LlmConf::from_conf_text(CONF).unwrap();
    let now = jiff::Timestamp::now().as_millisecond();
    let prices = conf.model("hosted-sonnet").unwrap().prices.clone();
    // 2,200 tokens of prompt and output, 2,000 of the prompt cached: 200 + 200 + 200 = 600 of the conf's 1000
    usage::record_call(
        &facade,
        &conf.content_log,
        &prices,
        &call(
            "U_CACHED",
            "hosted-sonnet",
            CallSource::Agent,
            now - 10,
            Usage {
                input: 2_000,
                cached_input: 2_000,
                output: 200,
                ..Usage::default()
            },
        ),
    )
    .unwrap();
    usage::record_call(
        &facade,
        &conf.content_log,
        &prices,
        &call(
            "U_CACHED",
            "hosted-sonnet",
            CallSource::Agent,
            now - 5,
            Usage {
                input: 200,
                output: 0,
                ..Usage::default()
            },
        ),
    )
    .unwrap();
    let status = usage::check_quota(&facade, &conf.limits, "U_CACHED", "all", now).unwrap();
    assert!(status.is_within(), "{:?}", status.exceeded);
    assert_eq!(status.used.counted_tokens(), 600);
}

#[test]
fn trigger_alerts_only_reach_current_agent_admins() {
    let facade = facade();
    let past = "2020-01-01 00:00:00";
    let later = "2100-01-01 00:00:00";
    for (group, from) in [("ACTIVE", past), ("PENDING", later)] {
        row(
            &facade,
            "moqui.security.UserGroupPermission",
            &[
                ("userGroupId", group),
                ("userPermissionId", "AgentAdmin"),
                ("fromDate", from),
            ],
        );
    }
    for (group, user, from) in [("ACTIVE", "U1", past), ("ACTIVE", "U2", later), ("PENDING", "U3", past)] {
        row(
            &facade,
            "moqui.security.UserGroupMember",
            &[("userGroupId", group), ("userId", user), ("fromDate", from)],
        );
    }
    assert_eq!(crate::trigger::admin_users(&facade).unwrap(), ["U1"]);
}

#[test]
fn the_quota_is_the_users_row_else_the_largest_group_row_else_the_conf() {
    let facade = facade();
    let conf = LlmConf::from_conf_text(CONF).unwrap();
    let now = jiff::Timestamp::now().as_millisecond();
    let prices = conf.model("hosted-sonnet").unwrap().prices.clone();
    usage::record_call(
        &facade,
        &conf.content_log,
        &prices,
        &call(
            "U1",
            "hosted-sonnet",
            CallSource::Agent,
            now - 10,
            Usage {
                input: 900,
                output: 200,
                ..Usage::default()
            },
        ),
    )
    .unwrap();
    // the conf's 1000 tokens a day: 1100 used
    let status = usage::check_quota(&facade, &conf.limits, "U1", "all", now).unwrap();
    assert!(!status.is_within());
    assert_eq!(status.limit.from, "conf");
    let reason = status.exceeded.unwrap();
    assert!(
        reason.contains("token quota of 1000 today") && reason.ends_with("(conf llm-facade/limits@user-daily-tokens)"),
        "{reason}"
    );
    // the conf's limit is for all sources together: a gateway call counts the agent's calls too
    let status = usage::check_quota(&facade, &conf.limits, "U1", "gateway", now).unwrap();
    assert!(!status.is_within() && status.limit.all_sources);

    // A larger quota from a future group must not apply early.
    row(
        &facade,
        "moqui.security.UserGroupMember",
        &[
            ("userGroupId", "LATER"),
            ("userId", "U1"),
            ("fromDate", "2100-01-01 00:00:00"),
        ],
    );
    row(
        &facade,
        "moqui.llm.LlmQuota",
        &[
            ("quotaId", "Q_FUTURE"),
            ("userGroupId", "LATER"),
            ("maxTokens", "99000"),
        ],
    );
    // a group the user is in, and ALL_USERS: the larger applies
    row(
        &facade,
        "moqui.security.UserGroupMember",
        &[
            ("userGroupId", "G1"),
            ("userId", "U1"),
            ("fromDate", "2020-01-01 00:00:00"),
        ],
    );
    row(
        &facade,
        "moqui.llm.LlmQuota",
        &[("quotaId", "Q1"), ("userGroupId", "G1"), ("maxTokens", "5000")],
    );
    row(
        &facade,
        "moqui.llm.LlmQuota",
        &[("quotaId", "Q2"), ("userGroupId", "ALL_USERS"), ("maxTokens", "2000")],
    );
    let status = usage::check_quota(&facade, &conf.limits, "U1", "all", now).unwrap();
    assert!(status.is_within(), "{status:?}");
    assert_eq!(status.limit.max_tokens, Some(5000));
    assert_eq!(status.used.usage.total(), 1100);

    // the user's own row wins, here a cost limit: 900 at 3 and 200 at 15 per million is 0.0057
    row(
        &facade,
        "moqui.llm.LlmQuota",
        &[("quotaId", "Q3"), ("userId", "U1"), ("maxCost", "0.005")],
    );
    let status = usage::check_quota(&facade, &conf.limits, "U1", "all", now).unwrap();
    assert_eq!(status.limit.from, "Q3");
    assert_eq!(status.limit.max_tokens, None);
    let reason = status.exceeded.unwrap();
    assert!(
        reason.contains("cost quota of 0.005") && reason.ends_with("(LlmQuota Q3)"),
        "{reason}"
    );
    // a row for the gateway counts gateway calls only; the all row still counts every source for other scopes
    row(
        &facade,
        "moqui.llm.LlmQuota",
        &[
            ("quotaId", "Q4"),
            ("userId", "U1"),
            ("scope", "gateway"),
            ("maxTokens", "100"),
        ],
    );
    let status = usage::check_quota(&facade, &conf.limits, "U1", "gateway", now).unwrap();
    assert!(
        status.is_within() && status.limit.from == "Q4" && !status.limit.all_sources,
        "{status:?}"
    );
    assert_eq!(status.used.usage.total(), 0);
    assert!(!usage::check_quota(&facade, &conf.limits, "U1", "agent", now)
        .unwrap()
        .is_within());
}

#[test]
fn a_day_limit_and_a_month_limit_are_checked_each_on_its_own() {
    let facade = facade();
    let conf = LlmConf::from_conf_text(CONF).unwrap();
    let now = jiff::Timestamp::now().as_millisecond();
    let prices = conf.model("hosted-sonnet").unwrap().prices.clone();
    usage::record_call(
        &facade,
        &conf.content_log,
        &prices,
        &call(
            "U2",
            "hosted-sonnet",
            CallSource::Api,
            now - 10,
            Usage {
                input: 400,
                output: 200,
                ..Usage::default()
            },
        ),
    )
    .unwrap();
    row(
        &facade,
        "moqui.security.UserGroupMember",
        &[
            ("userGroupId", "G2"),
            ("userId", "U2"),
            ("fromDate", "2020-01-01 00:00:00"),
        ],
    );
    // a generous month and a tight day: not one limit of 5000 for both
    row(
        &facade,
        "moqui.llm.LlmQuota",
        &[
            ("quotaId", "QM"),
            ("userGroupId", "G2"),
            ("period", "month"),
            ("maxTokens", "5000"),
        ],
    );
    row(
        &facade,
        "moqui.llm.LlmQuota",
        &[
            ("quotaId", "QD"),
            ("userGroupId", "ALL_USERS"),
            ("period", "day"),
            ("maxTokens", "500"),
        ],
    );
    let limits = usage::quota_limits(&facade, &conf.limits, "U2", "api").unwrap();
    let mut periods: Vec<(String, Option<u64>)> = limits
        .iter()
        .map(|limit| (limit.period.clone(), limit.max_tokens))
        .collect();
    periods.sort();
    assert_eq!(
        periods,
        [("day".to_string(), Some(500)), ("month".to_string(), Some(5000))]
    );
    let status = usage::check_quota(&facade, &conf.limits, "U2", "api", now).unwrap();
    assert_eq!(status.limit.from, "QD");
    assert!(status.exceeded.unwrap().contains("token quota of 500 today"));
}

/// The run states and their transitions in `run/state.rs` are the seed rows of `data/AgentTypeData.xml`.
#[test]
fn the_run_state_table_is_the_seed_status_flow() {
    let data = MNode::parse_file(testing::framework_dir().join("data/AgentTypeData.xml")).unwrap();
    let items: Vec<(String, String)> = data
        .children_named("moqui.basic.StatusItem")
        .iter()
        .filter(|item| item.attribute_is("statusTypeId", "AgentRun"))
        .map(|item| {
            (
                item.attribute("statusId").unwrap(),
                item.attribute("statusCode").unwrap(),
            )
        })
        .collect();
    let states: Vec<(String, String)> = RunState::ALL
        .iter()
        .map(|state| (state.status_id().to_string(), state.wire().to_string()))
        .collect();
    assert_eq!(items, states);
    let run_ids: BTreeSet<String> = items.into_iter().map(|(id, _)| id).collect();
    let seeded: BTreeSet<(String, String)> = data
        .children_named("moqui.basic.StatusFlowTransition")
        .iter()
        .filter(|row| row.attribute("statusId").is_some_and(|id| run_ids.contains(&id)))
        .map(|row| (row.attribute("statusId").unwrap(), row.attribute("toStatusId").unwrap()))
        .collect();
    let table: BTreeSet<(String, String)> = TRANSITIONS
        .iter()
        .map(|(from, to)| (from.status_id().to_string(), to.status_id().to_string()))
        .collect();
    assert_eq!(seeded, table);
    for state in RunState::ALL {
        assert_eq!(
            state.is_terminal(),
            !TRANSITIONS.iter().any(|(from, _)| *from == state),
            "{state:?}"
        );
        assert_eq!(RunState::from_wire(state.wire()), Some(state));
    }
    assert!(RunState::Working.move_to(RunState::Submitted).is_err());
    assert_eq!(
        RunState::InputRequired.move_to(RunState::Working).unwrap(),
        RunState::Working
    );
}

/// The approval and hand-off status tables are the seed's `StatusFlowTransition` rows.
#[test]
fn the_approval_and_handoff_tables_match_the_seed() {
    use crate::approval::handoff::{self, HandoffStatus};
    use crate::approval::{self, ApprovalStatus};
    let data = MNode::parse_file(testing::framework_dir().join("data/AgentTypeData.xml")).unwrap();
    let flows = |type_id: &str| -> BTreeSet<(String, String)> {
        let ids: BTreeSet<String> = data
            .children_named("moqui.basic.StatusItem")
            .iter()
            .filter(|item| item.attribute_is("statusTypeId", type_id))
            .filter_map(|item| item.attribute("statusId"))
            .collect();
        data.children_named("moqui.basic.StatusFlowTransition")
            .iter()
            .filter(|row| row.attribute("statusId").is_some_and(|id| ids.contains(&id)))
            .map(|row| (row.attribute("statusId").unwrap(), row.attribute("toStatusId").unwrap()))
            .collect()
    };
    let approvals: BTreeSet<(String, String)> = approval::TRANSITIONS
        .iter()
        .map(|(from, to)| (from.status_id().to_string(), to.status_id().to_string()))
        .collect();
    assert_eq!(flows("AgentApproval"), approvals);
    let handoffs: BTreeSet<(String, String)> = handoff::TRANSITIONS
        .iter()
        .map(|(from, to)| (from.status_id().to_string(), to.status_id().to_string()))
        .collect();
    assert_eq!(flows("AgentHandoff"), handoffs);
    for status in ApprovalStatus::ALL {
        assert_eq!(ApprovalStatus::from_status_id(status.status_id()), Some(status));
    }
    for status in HandoffStatus::ALL {
        assert_eq!(HandoffStatus::from_status_id(status.status_id()), Some(status));
    }
}

#[test]
fn every_status_flow_transition_of_the_agent_seed_names_known_statuses() {
    let data = MNode::parse_file(testing::framework_dir().join("data/AgentTypeData.xml")).unwrap();
    let statuses: BTreeSet<String> = data
        .children_named("moqui.basic.StatusItem")
        .iter()
        .filter_map(|item| item.attribute("statusId"))
        .collect();
    for transition in data.named_iter("moqui.basic.StatusFlowTransition") {
        for field in ["statusId", "toStatusId"] {
            let id = transition.attribute(field).unwrap();
            assert!(statuses.contains(&id), "{id}");
        }
    }
}

#[test]
fn the_agent_seed_loads() {
    let facade = facade();
    let text = std::fs::read_to_string(testing::framework_dir().join("data/AgentTypeData.xml")).unwrap();
    let loaded = moqui_core::entity::load_feed::load_entity_xml_text(
        &facade,
        "AgentTypeData.xml",
        &text,
        &moqui_core::entity::load_feed::LoadOptions::default(),
    )
    .unwrap();
    assert!(loaded.records > 100, "{}", loaded.records);
    let surface = facade
        .find("moqui.basic.Enumeration")
        .unwrap()
        .eq("enumId", Value::string("AgsfDrawer"))
        .one()
        .unwrap();
    assert!(surface.is_some());
    let assist = facade
        .find("moqui.agent.AgentDefinition")
        .unwrap()
        .eq("agentId", Value::string("assist"))
        .one()
        .unwrap();
    assert!(assist.is_some_and(|agent| super::text_of(&agent, "isSystem").as_deref() == Some("Y")));
}

/// The runtime's Rust services, as moqui_core::llm_hooks registers them: each at its `moqui_llm::` location, which the
/// agent services' XML names.
#[test]
fn the_runtime_registers_its_rust_services() {
    let mut map = std::collections::BTreeMap::new();
    crate::register_services(&mut map).unwrap();
    let names: Vec<&str> = map.keys().copied().collect();
    let mut expected = vec![
        "moqui_llm::assist::audit::cancel_run_admin",
        "moqui_llm::assist::audit::get_audit_view",
        "moqui_llm::assist::call_drawer",
        "moqui_llm::services::abandon_agent_handoff",
        "moqui_llm::services::cancel_agent_run",
        "moqui_llm::services::check_conversation_closed",
        "moqui_llm::services::get_build_revision",
        "moqui_llm::services::check_quota",
        "moqui_llm::services::clean_agent_data",
        "moqui_llm::services::clean_call_content",
        "moqui_llm::services::decide_agent_approval",
        "moqui_llm::services::get_agent_approval",
        "moqui_llm::services::get_agent_run_events",
        "moqui_llm::services::get_call_content",
        "moqui_llm::services::get_dashboard_totals",
        "moqui_llm::services::get_effective_config",
        "moqui_llm::services::get_page_state",
        "moqui_llm::services::get_prompt_preview",
        "moqui_llm::services::preview_agent_approval",
        "moqui_llm::services::probe_model",
        "moqui_llm::services::record_agent_run_usage",
        "moqui_llm::services::record_user_feedback",
        "moqui_llm::services::rollup_usage",
        "moqui_llm::services::set_model_capability",
        "moqui_llm::services::start_agent_run",
        "moqui_llm::services::store_tool_exposure",
        "moqui_llm::agent_admin::get_agent_models",
        "moqui_llm::agent_admin::stop_agent_watch",
        "moqui_llm::agent_admin::store_agent_definition",
        "moqui_llm::agent_watch::endpoint::delete_wake_endpoint",
        "moqui_llm::agent_watch::endpoint::find_wake_connections",
        "moqui_llm::agent_watch::endpoint::find_wake_endpoint",
        "moqui_llm::agent_watch::endpoint::store_wake_endpoint",
        "moqui_llm::services::submit_agent_input",
        "moqui_llm::services::test_endpoint",
        "moqui_llm::ai_task::execute_ai_task",
        "moqui_llm::ai_task::get_ai_task",
        "moqui_llm::ai_task::list_ai_task_types",
        "moqui_llm::ai_task::propose_ai_field_value",
        "moqui_llm::ai_task::run_ai_task",
        "moqui_llm::ai_task::run_classify",
        "moqui_llm::ai_task::run_extract",
        "moqui_llm::ai_task::run_generate",
        "moqui_llm::ai_task::run_summarize",
        "moqui_llm::ai_task::run_translate",
        "moqui_llm::call_assist::hear_call_assist",
        "moqui_llm::call_look::answer_assist_look",
        "moqui_llm::chat::decide_chat_card",
        "moqui_llm::chat::decide_mesh_approval",
        "moqui_llm::chat::handle_chat_message",
        "moqui_llm::chat_command::start_chat_command_assist",
        "moqui_llm::constitution::services::create_constitution_customization",
        "moqui_llm::constitution::services::edit_constitution_document",
        "moqui_llm::constitution::services::get_constitution",
        "moqui_llm::constitution::services::get_constitution_references",
        "moqui_llm::constitution::services::get_constitution_snapshot",
        "moqui_llm::constitution::services::get_reference_origins",
        "moqui_llm::constitution::services::preview_constitution_prompt",
        "moqui_llm::constitution::services::record_constitution_change",
        "moqui_llm::constitution::services::reset_constitution",
        "moqui_llm::constitution::services::resolve_constitution_reference",
        "moqui_llm::constitution::services::store_constitution",
        "moqui_llm::constitution::services::store_reference_origins",
        "moqui_llm::constitution::services::validate_constitution",
        "moqui_llm::gateway::store_api_client",
        "moqui_host::media::services::get_media_status", // a stand-in of these tests (video/mod.rs)
        "moqui_llm::imagine::generate_image",
        "moqui_llm::imagine::get_image_provider",
        "moqui_llm::imagine::stream_image",
        "moqui_llm::video::check_video",
        "moqui_llm::video::get_video_model",
        "moqui_llm::video::make_video_file",
        "moqui_llm::helpers::container::get_local_helper",
        "moqui_llm::helpers::container::switch_local_helper",
        "moqui_llm::helpers::get_ml_helpers",
        "moqui_llm::helpers::manage_ml_helper",
        "moqui_llm::helpers::refresh_ml_helpers",
        "moqui_llm::local::readiness::check_local_model_readiness",
        "moqui_llm::local::admin::get_built_in_models",
        "moqui_llm::local::admin::add_local_model",
        "moqui_llm::local::admin::confirm_local_model_script",
        "moqui_llm::local::admin::download_local_model",
        "moqui_llm::local::admin::remove_local_model",
        "moqui_llm::local::admin::load_local_model",
        "moqui_llm::local::admin::unload_local_model",
        "moqui_llm::local::admin::check_local_model_files",
        "moqui_llm::local::admin::store_local_model_settings",
        "moqui_llm::local::admin::store_local_model_files_location",
        "moqui_llm::local::admin::get_local_model_setup",
        "moqui_llm::local::admin::store_local_model_setting",
        "moqui_llm::local::admin::create_local_model_agent_model",
        "moqui_llm::local::admin::try_local_model",
        "moqui_llm::local::admin::bind_local_model",
        "moqui_llm::gateway::make_api_client_key",
        "moqui_llm::approval::steps::run_steps",
        "moqui_llm::mcp::oauth::clean_mcp_oauth",
        "moqui_llm::mcp::oauth::consent::decide_authorize",
        "moqui_llm::mcp::oauth::consent::show_authorize",
        "moqui_llm::mcp::oauth::delete_mcp_oauth_client",
        "moqui_llm::mcp::oauth::revoke_mcp_oauth_grant",
        "moqui_llm::outside::ask_question",
        "moqui_llm::outside::get_question",
        "moqui_llm::remote::store_mcp_server",
        "moqui_llm::remote::store_mcp_server_tool",
        "moqui_llm::remote::store_remote_agent",
        "moqui_llm::remote::test_mcp_server",
        "moqui_llm::remote::test_remote_agent",
        "moqui_llm::remote_member::deliver_chat_turn",
        "moqui_llm::remote_member::get_turn_rooms",
        "moqui_llm::remote_member::store_remote_endpoint",
        "moqui_llm::trigger::delete_trigger_document",
        "moqui_llm::trigger::fire_agent_trigger",
        "moqui_llm::trigger::receive_trigger_documents",
        "moqui_llm::trigger::reset_trigger_breaker",
        "moqui_llm::trigger::store_agent_trigger",
        "moqui_llm::skills::services::get_agent_skill",
        "moqui_llm::skills::services::get_skill_retrieval",
        "moqui_llm::skills::services::review_agent_lesson",
        "moqui_llm::skills::services::store_agent_skill",
        "moqui_llm::skills::services::sync_agent_skills",
    ];
    expected.sort_unstable();
    assert_eq!(names, expected);
}

/// A model call's span carries its usage, never the prompt or the response text.
#[test]
fn gen_ai_spans_capture_usage_without_prompt_or_response_contents() {
    use std::sync::{Arc, Mutex};

    use moqui_core::context::ExecutionContextFactory;
    use moqui_core::entity::document::Document;
    use moqui_core::telemetry::{for_factory, Exporter};
    use moqui_lib::sync::lock;

    use super::conf::{EndpointConf, ModelConf, ProtocolId, ReasoningLevel};
    use super::provider::{self, fake, CallOptions, Message, ModelRequest};
    use super::registry::Target;
    use super::usage::{CallSource, Usage};

    #[derive(Default)]
    struct Memory(Mutex<Vec<(String, Document)>>);
    impl Exporter for Memory {
        fn export(&self, index: &str, documents: Vec<Document>) -> Result<usize, moqui_lib::error::Error> {
            let count = documents.len();
            lock(&self.0).extend(documents.into_iter().map(|document| (index.to_string(), document)));
            Ok(count)
        }
    }
    let text = |document: &Document, key: &str| document.get(key).map(to_plain_string).unwrap_or_default();
    let number = |document: &Document, key: &str| text(document, key).parse::<f64>().unwrap_or(0.0);

    let context = ExecutionContextFactory::test_context_with_conf(
        "<moqui-conf><telemetry sample-ratio=\"1\"><artifact type=\"AT_LLM\" spans=\"true\" metrics=\"true\"/></telemetry></moqui-conf>",
    );
    let _entered = context.enter();
    let telemetry = for_factory(context.factory());
    let memory = Arc::new(Memory::default());
    telemetry.set_exporter(memory.clone());
    let id = "monitor-genai-metadata";
    fake::script(
        id,
        vec![fake::Reply::steps(vec![
            fake::Step::Text("private response text".into()),
            fake::Step::Usage(Usage {
                input: 10,
                output: 3,
                ..Usage::default()
            }),
            fake::Step::Finish("stop".into()),
        ])],
    );
    let target = Target {
        endpoint: EndpointConf::new(id, ProtocolId::Fake, ""),
        model: ModelConf::new("monitor-model", id, "model-1"),
        reasoning: ReasoningLevel::None,
        feature: None,
        fell_back_from: None,
    };
    let request = ModelRequest {
        history: vec![Message::user("private prompt text")],
        ..ModelRequest::default()
    };
    let reply = provider::call(&target, &request, &mut CallOptions::new(CallSource::Test));
    assert_eq!(reply.usage.input, 10);
    telemetry.flush();
    let documents = lock(&memory.0);
    let span = documents
        .iter()
        .find(|(index, document)| index == "otel_spans" && text(document, "moqui.artifact.type") == "AT_LLM")
        .unwrap();
    assert_eq!(text(&span.1, "gen_ai.provider.name"), id);
    assert_eq!(number(&span.1, "gen_ai.usage.input_tokens"), 10.0);
    assert_eq!(number(&span.1, "gen_ai.usage.output_tokens"), 3.0);
    let contents = format!("{documents:?}");
    assert!(!contents.contains("private prompt text"));
    assert!(!contents.contains("private response text"));
    fake::clear(id);
}

/// An `LlmCall` row of `user` at `start` with only the fields given: a row with no tokens or cost has nulls there.
fn bare_call(facade: &EntityFacade, id: &str, user: &str, source: &str, start: i64, fields: &[(&str, Value)]) {
    let mut value = facade.make_value("moqui.llm.LlmCall").unwrap();
    value.set("callId", Value::string(id));
    value.set("userId", Value::string(user));
    value.set("source", Value::string(source));
    value.set("startDate", moqui_core::user::stamp_value(start));
    for (name, field) in fields {
        value.set(*name, field.clone());
    }
    value.create(facade).unwrap();
}

#[test]
fn rollup_retains_server_ids_and_native_harness_usage_without_charging_it_twice() {
    let facade = facade();
    let day = jiff::civil::date(2024, 2, 6);
    let tomorrow = day.tomorrow().unwrap();
    let (start, end) = usage::day_bounds(day).unwrap();
    let entity = "moqui.llm.LlmUsageDaily";
    let harness_key = usage::usage_key(day, ["UT", "", "", "driver", "host", "account", "model"]);
    assert_ne!(
        harness_key,
        usage::usage_key(day, ["UT", "", "", "driver", "hosta", "ccount", "model"])
    );
    let mut harness = facade.make_value(entity).unwrap();
    harness.set_sequenced_id_primary(&facade).unwrap();
    for (field, value) in [
        ("usageKey", Value::string(&harness_key)),
        ("usageDate", Value::Date(day)),
        ("userId", Value::string("UT")),
        ("driverEnumId", Value::string("driver")),
        ("hostInstanceId", Value::string("host")),
        ("accountKey", Value::string("account")),
        ("modelName", Value::string("model")),
        ("callCount", Value::I64(1)),
        ("inputTokens", Value::I64(500)),
    ] {
        harness.set(field, value);
    }
    harness.create(&facade).unwrap();
    let server = || {
        facade
            .find(entity)
            .unwrap()
            .eq("usageDate", Value::Date(day))
            .eq("driverEnumId", Value::Null)
            .one()
            .unwrap()
    };
    bare_call(
        &facade,
        "S1",
        "UT",
        "gateway",
        start + 1,
        &[("inputTokens", Value::I64(11))],
    );
    assert_eq!(usage::rollup_day(&facade, day).unwrap(), 1);
    let id = super::text_of(&server().unwrap(), "llmUsageDailyId").unwrap();
    bare_call(
        &facade,
        "S2",
        "UT",
        "gateway",
        start + 2,
        &[("inputTokens", Value::I64(7))],
    );
    assert_eq!(usage::rollup_day(&facade, day).unwrap(), 1);
    assert_eq!(super::text_of(&server().unwrap(), "llmUsageDailyId"), Some(id));
    assert_eq!(
        usage::daily_totals_between(&facade, day, tomorrow).unwrap().usage.input,
        18
    );
    let limits = LlmConf::from_conf_text(CONF).unwrap().limits;
    row(
        &facade,
        "moqui.llm.LlmQuota",
        &[
            ("quotaId", "DAILY-HARNESS"),
            ("userId", "UT"),
            ("period", "month"),
            ("maxTokens", "20"),
        ],
    );
    let quota = usage::check_quota(&facade, &limits, "UT", "gateway", end + 1).unwrap();
    assert!(quota.is_within(), "{quota:?}");
    assert_eq!(quota.limit.from, "DAILY-HARNESS");
    assert_eq!(quota.used.usage.total(), 18);
    facade
        .find("moqui.llm.LlmCall")
        .unwrap()
        .eq("userId", Value::string("UT"))
        .delete_all()
        .unwrap();
    assert_eq!(usage::rollup_day(&facade, day).unwrap(), 0);
    assert!(server().is_none());
    let retained = facade
        .find(entity)
        .unwrap()
        .eq("usageKey", Value::string(harness_key))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(super::int_of(&retained, "inputTokens"), Some(500));
}

/// One check reads each scope's calls once with only their totals' fields: the totals are those of the whole rows, at
/// the day's boundary in the server's time zone, with nulls as nothing, by source, and with the month's earlier days
/// from `LlmUsageDaily` (plans/archive/High-Level-Review.md HL-012).
#[test]
fn quota_totals_keep_the_day_boundary_nulls_sources_and_month() {
    let facade = facade();
    let conf = LlmConf::from_conf_text(CONF).unwrap();
    let now = jiff::Timestamp::now().as_millisecond();
    let today = usage::day_of(now).unwrap();
    let (start, _) = usage::day_bounds(today).unwrap();
    let tokens =
        |input: i64, output: i64| vec![("inputTokens", Value::I64(input)), ("outputTokens", Value::I64(output))];
    let mut first = tokens(100, 50);
    first.push(("cost", Value::Decimal(dec("0.5"))));
    first.push(("currencyUomId", Value::string("USD")));
    first.push(("requestJson", Value::string("x".repeat(10_000))));
    bare_call(&facade, "T1", "UT", "agent", start, &first);
    bare_call(&facade, "T2", "UT", "agent", start - 1, &tokens(1000, 0));
    bare_call(
        &facade,
        "T3",
        "UT",
        "agent",
        now - 5,
        &[("errorClass", Value::string("server"))],
    );
    bare_call(&facade, "T4", "UT", "gateway", now - 5, &tokens(10, 0));
    let earlier = today.day() > 1;
    if earlier {
        let mut daily = facade.make_value("moqui.llm.LlmUsageDaily").unwrap();
        daily.set_sequenced_id_primary(&facade).unwrap();
        for (name, value) in [
            ("userId", Value::string("UT")),
            ("usageDate", Value::Date(today.first_of_month())),
            ("modelId", Value::string("m")),
            ("callSourceCode", Value::string("agent")),
            (
                "usageKey",
                Value::string(usage::usage_key(
                    today.first_of_month(),
                    ["UT", "m", "agent", "", "", "", ""],
                )),
            ),
            ("callCount", Value::I64(1)),
            ("inputTokens", Value::I64(7)),
            ("cost", Value::Decimal(dec("0.25"))),
        ] {
            daily.set(name, value);
        }
        daily.create(&facade).unwrap();
    }
    // a day limit for all sources, within; a month limit for the agent, over
    row(
        &facade,
        "moqui.llm.LlmQuota",
        &[("quotaId", "QTD"), ("userId", "UT"), ("maxTokens", "100000")],
    );
    let day = usage::check_quota(&facade, &conf.limits, "UT", "agent", now).unwrap();
    assert!(day.is_within(), "{day:?}");
    assert_eq!((day.used.calls, day.used.errors, day.used.usage.total()), (3, 1, 160));
    assert_eq!(day.used.cost, dec("0.5"));
    assert_eq!(day.used.currency.as_deref(), Some("USD"));
    row(
        &facade,
        "moqui.llm.LlmQuota",
        &[
            ("quotaId", "QTM"),
            ("userId", "UT"),
            ("period", "month"),
            ("scope", "agent"),
            ("maxTokens", "1"),
        ],
    );
    let month = usage::check_quota(&facade, &conf.limits, "UT", "agent", now).unwrap();
    assert_eq!(month.limit.from, "QTM");
    let (calls, total, cost) = if earlier {
        (3, 157, dec("0.75"))
    } else {
        (2, 150, dec("0.5"))
    };
    assert_eq!(
        (month.used.calls, month.used.usage.total(), month.used.cost),
        (calls, total, cost)
    );
}

/// Concurrent admissions of one user whose quota has room for one call's reserve: one is admitted, and its
/// reservation counts until it is dropped (plans/archive/High-Level-Review.md HL-030).
#[test]
fn one_of_concurrent_admissions_takes_the_room_left() {
    let facade = facade();
    let conf = LlmConf::from_conf_text(CONF).unwrap();
    row(
        &facade,
        "moqui.llm.LlmQuota",
        &[("quotaId", "QR"), ("userId", "UR"), ("maxTokens", "1500")],
    );
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let facade = facade.clone();
            let limits = conf.limits.clone();
            let barrier = std::sync::Arc::clone(&barrier);
            std::thread::spawn(move || {
                let admission = usage::Admission {
                    user_id: Some("UR"),
                    scope: "agent",
                    client: None,
                    reserve: usage::Reserve {
                        tokens: 1000,
                        cost: Decimal::ZERO,
                    },
                    ttl: std::time::Duration::from_secs(60),
                };
                barrier.wait();
                usage::admit(&facade, &limits, &admission, jiff::Timestamp::now().as_millisecond()).unwrap()
            })
        })
        .collect();
    let results: Vec<_> = handles.into_iter().map(|handle| handle.join().unwrap()).collect();
    let admitted: Vec<&usage::Reservation> = results.iter().filter_map(|result| result.as_ref().ok()).collect();
    assert_eq!(admitted.len(), 1, "{results:?}");
    let refused = results.iter().find_map(|result| result.as_ref().err()).unwrap();
    assert!(refused.reason.contains("has 500 left"), "{}", refused.reason);
    let now = jiff::Timestamp::now().as_millisecond();
    let held = usage::check_quota(&facade, &conf.limits, "UR", "agent", now).unwrap();
    assert_eq!(held.used.reserved.tokens, 1000);
    drop(results);
    let freed = usage::check_quota(&facade, &conf.limits, "UR", "agent", now).unwrap();
    assert_eq!(freed.used.reserved.tokens, 0);
}

/// A reservation past its `expireDate` (a node that stopped mid-call) no longer counts, and the next admission
/// deletes it.
#[test]
fn an_expired_reservation_stops_counting() {
    let facade = facade();
    let conf = LlmConf::from_conf_text(CONF).unwrap();
    let now = jiff::Timestamp::now().as_millisecond();
    let mut stale = facade.make_value("moqui.llm.LlmQuotaReservation").unwrap();
    for (name, value) in [
        ("llmQuotaReservationId", Value::string("STALE")),
        ("userId", Value::string("UE")),
        ("source", Value::string("agent")),
        ("tokens", Value::I64(900)),
        ("createdDate", moqui_core::user::stamp_value(now - 120_000)),
        ("expireDate", moqui_core::user::stamp_value(now - 1_000)),
    ] {
        stale.set(name, value);
    }
    stale.create(&facade).unwrap();
    let status = usage::check_quota(&facade, &conf.limits, "UE", "agent", now).unwrap();
    assert_eq!(status.used.reserved.tokens, 0);
    // the conf's 1000 tokens a day: room for 600 with the stale one gone
    let admission = usage::Admission {
        user_id: Some("UE"),
        scope: "agent",
        client: None,
        reserve: usage::Reserve {
            tokens: 600,
            cost: Decimal::ZERO,
        },
        ttl: std::time::Duration::from_secs(60),
    };
    let reservation = usage::admit(&facade, &conf.limits, &admission, now).unwrap().unwrap();
    assert!(reservation.id().is_some());
    let gone = facade
        .find("moqui.llm.LlmQuotaReservation")
        .unwrap()
        .eq("llmQuotaReservationId", Value::string("STALE"))
        .one()
        .unwrap();
    assert!(gone.is_none());
}

/// A quota check has the database sum each scope's calls and reservations: one row of totals a scope, and no call
/// row is read (plans/archive/High-Level-Review.md HL-012). So does an API client's daily limit at admission.
#[test]
fn a_quota_check_reads_one_summed_row_per_scope_and_no_call_rows() {
    let tape = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let facade = testing::open_with_tape(std::sync::Arc::clone(&tape));
    let conf = LlmConf::from_conf_text(CONF).unwrap();
    let now = jiff::Timestamp::now().as_millisecond();
    for n in 0..6 {
        let mut fields = vec![
            ("inputTokens", Value::I64(10)),
            ("outputTokens", Value::I64(5)),
            ("clientId", Value::string("CS")),
            ("requestJson", Value::string("a body a total does not read")),
        ];
        if n == 0 {
            fields.push(("errorClass", Value::string("server")));
        }
        let source = if n % 2 == 0 { "agent" } else { "gateway" };
        bare_call(&facade, &format!("S{n}"), "US", source, now - 10, &fields);
    }
    row(
        &facade,
        "moqui.llm.LlmQuota",
        &[("quotaId", "QSD"), ("userId", "US"), ("maxTokens", "100000")],
    );
    row(
        &facade,
        "moqui.llm.LlmQuota",
        &[
            ("quotaId", "QSM"),
            ("userId", "US"),
            ("period", "month"),
            ("scope", "agent"),
            ("maxTokens", "100000"),
        ],
    );
    let reads = |from: usize, table: &str| -> Vec<String> {
        let quoted = format!("\"{table}\"");
        tape.lock().unwrap()[from..]
            .iter()
            .filter(|sql| sql.starts_with("SELECT") && sql.contains(&quoted))
            .cloned()
            .collect()
    };
    let from = tape.lock().unwrap().len();
    let status = usage::check_quota(&facade, &conf.limits, "US", "agent", now).unwrap();
    assert!(status.is_within(), "{status:?}");
    // the day limit counts every source, and the month limit the agent's
    assert_eq!(
        (status.used.calls, status.used.errors, status.used.usage.total()),
        (6, 1, 90)
    );
    let calls = reads(from, "llm_call");
    assert_eq!(
        calls.len(),
        2,
        "today's calls of all sources and of the agent: {calls:?}"
    );
    for sql in &calls {
        assert!(sql.contains("SUM(") && !sql.contains("request_json"), "{sql}");
    }
    let reserved = reads(from, "llm_quota_reservation");
    assert_eq!(reserved.len(), 2, "{reserved:?}");
    assert!(reserved.iter().all(|sql| sql.contains("SUM(")), "{reserved:?}");
    assert!(reads(from, "llm_usage_daily").iter().all(|sql| sql.contains("SUM(")));

    let client = usage::ClientLimit {
        client_id: "CS".to_string(),
        daily_tokens: Some(1000),
        daily_cost: None,
    };
    let admission = usage::Admission {
        user_id: None,
        scope: "gateway",
        client: Some(&client),
        reserve: usage::Reserve {
            tokens: 10,
            cost: Decimal::ZERO,
        },
        ttl: std::time::Duration::from_secs(60),
    };
    let from = tape.lock().unwrap().len();
    let reservation = usage::admit(&facade, &conf.limits, &admission, now).unwrap().unwrap();
    assert!(reservation.id().is_some());
    let calls = reads(from, "llm_call");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(calls[0].contains("SUM("), "{}", calls[0]);
    let client_used = usage::client_calls_since(&facade, "CS", now - 60_000).unwrap();
    assert_eq!(client_used.usage.total(), 90);
}

/// A runtime fallback (plans/archive/Chat-Mesh.md §4.5): an endpoint that cannot be reached at call time is tried once
/// more on the binding's fallback, else on a local endpoint; an answer of the model, an error status or a reply that
/// began is never sent again.
#[test]
fn an_unreachable_endpoint_falls_back_to_the_bindings_fallback_or_a_local_one() {
    use super::provider::{ErrorClass, Finish, ProviderError, Reply};
    let conf = LlmConf::from_conf_text(
        r#"<moqui-conf><llm-facade>
        <endpoint id="hosted" protocol="chat-completions" url="https://hosted.example"/>
        <endpoint id="backup" protocol="chat-completions" url="https://backup.example"/>
        <endpoint id="local" protocol="chat-completions" url="http://127.0.0.1:1234/" local="true"/>
        <model id="hosted-big" endpoint="hosted" name="big" tier="balanced"/>
        <model id="backup-big" endpoint="backup" name="big" tier="balanced"/>
        <model id="local-small" endpoint="local" name="small" tier="balanced"/>
        <bind feature="assist" model="hosted-big" fallback="backup-big"/>
        <bind feature="title" model="hosted-big"/>
        <bind feature="summary" model="local-small"/>
    </llm-facade></moqui-conf>"#,
    )
    .unwrap();
    let registry = Registry::from_conf(&conf);
    let assist = registry.resolve_feature("assist").unwrap();
    let title = registry.resolve_feature("title").unwrap();
    let summary = registry.resolve_feature("summary").unwrap();

    let bound = registry.unreachable_fallback(&assist, false).unwrap();
    assert_eq!(bound.model.id, "backup-big");
    assert_eq!(bound.fell_back_from.as_deref(), Some("hosted-big"));
    assert_eq!(bound.feature.as_deref(), Some("assist"));
    // no fallback bound: a model on a local endpoint
    let local = registry.unreachable_fallback(&title, false).unwrap();
    assert_eq!(local.model.id, "local-small");
    assert_eq!(local.fell_back_from.as_deref(), Some("hosted-big"));
    // a local endpoint that cannot be reached has nowhere else to go
    assert!(registry.unreachable_fallback(&summary, false).is_none());

    let failed = |class: ErrorClass, status: Option<u16>| {
        let mut reply = Reply::empty();
        let mut error = ProviderError::new(class, "connection refused");
        error.status = status;
        reply.finish = Finish::Error(error);
        reply
    };
    let refused = failed(ErrorClass::Network, None);
    let fallback = crate::run::step::unreachable_fallback(&registry, &assist, &refused, false).unwrap();
    assert_eq!(fallback.model.id, "backup-big");
    assert!(
        crate::run::step::unreachable_fallback(&registry, &assist, &failed(ErrorClass::Timeout, None), false).is_some()
    );
    // the model answered: an error status, or a refusal of the request
    assert!(
        crate::run::step::unreachable_fallback(&registry, &assist, &failed(ErrorClass::Server, Some(503)), false)
            .is_none()
    );
    assert!(crate::run::step::unreachable_fallback(
        &registry,
        &assist,
        &failed(ErrorClass::BadRequest, Some(400)),
        false
    )
    .is_none());
    // a stream that began and then stalled is not sent twice
    let mut began = failed(ErrorClass::Timeout, None);
    began.text = "Half an answer".to_string();
    assert!(crate::run::step::unreachable_fallback(&registry, &assist, &began, false).is_none());
    // an agent that keeps to local endpoints gets no hosted fallback: the local one
    assert_eq!(
        registry
            .unreachable_fallback(&assist, true)
            .map(|target| target.model.id)
            .as_deref(),
        Some("local-small")
    );
}

/// A feature bound as local only never reaches an endpoint that is not marked local: not its model, its fallback, a
/// model named with the feature, or where an unreachable endpoint's calls go; an agent with the feature keeps to it.
#[test]
fn a_local_only_feature_never_leaves_the_local_endpoints() {
    let conf = LlmConf::from_conf_text(
        r#"<moqui-conf><llm-facade>
        <endpoint id="hosted" protocol="chat-completions" url="https://hosted.example"/>
        <endpoint id="backup" protocol="chat-completions" url="https://backup.example"/>
        <endpoint id="local" protocol="chat-completions" url="http://127.0.0.1:1234/" local="true"/>
        <model id="hosted-big" endpoint="hosted" name="big" tier="thorough"/>
        <model id="backup-big" endpoint="backup" name="big" tier="balanced"/>
        <model id="local-small" endpoint="local" name="small" tier="balanced"/>
        <bind feature="assist" model="hosted-big" fallback="local-small" local-only="true"/>
        <bind feature="title" model="hosted-big" fallback="backup-big" local-only="true"/>
        <bind feature="summarize" model="local-small" fallback="backup-big" local-only="true"/>
        <bind feature="classify" model="hosted-big"/>
    </llm-facade></moqui-conf>"#,
    )
    .unwrap();
    let facade = facade();
    let registry = Registry::load(&conf, &facade).unwrap();
    assert_eq!(registry.resolve_feature("assist").unwrap().model.id, "local-small");
    let error = registry.resolve_feature("title").unwrap_err().to_string();
    assert!(
        error.contains("endpoint hosted of model hosted-big is not local"),
        "{error}"
    );
    assert!(
        error.contains("endpoint backup of model backup-big is not local"),
        "{error}"
    );
    let named = |feature| {
        registry.resolve(&Want {
            model: Some("hosted-big"),
            feature: Some(feature),
            ..Want::default()
        })
    };
    assert!(named("summarize").is_err());
    assert!(named("classify").is_ok());
    let summarize = registry.resolve_feature("summarize").unwrap();
    assert!(registry.unreachable_fallback(&summarize, false).is_none());

    // an agent's tier picked in the drawer is no feature's model, so the agent's feature says it
    let mut agent = crate::run::AgentDef::default();
    assert!(crate::run::model::keeps_local(&registry, &agent), "assist by default");
    agent.feature_id = Some("classify".to_string());
    assert!(!crate::run::model::keeps_local(&registry, &agent));

    // a row turns it on and off over the conf
    for (feature, local_only) in [("classify", "Y"), ("title", "N")] {
        row(
            &facade,
            "moqui.llm.LlmFeatureBinding",
            &[("featureId", feature), ("localOnly", local_only)],
        );
    }
    let registry = Registry::load(&conf, &facade).unwrap();
    assert!(registry.resolve_feature("classify").is_err());
    assert_eq!(registry.resolve_feature("title").unwrap().model.id, "hosted-big");
}

/// A run that found an endpoint down keeps to its fallback for the rest of the run, for that endpoint only and that run
/// only.
#[test]
fn a_run_keeps_to_the_fallback_of_an_endpoint_it_found_down() {
    let conf = LlmConf::from_conf_text(
        r#"<moqui-conf><llm-facade>
        <endpoint id="hosted" protocol="chat-completions" url="https://hosted.example"/>
        <endpoint id="local" protocol="chat-completions" url="http://127.0.0.1:1234/" local="true"/>
        <model id="hosted-big" endpoint="hosted" name="big" tier="balanced"/>
        <model id="local-small" endpoint="local" name="small" tier="balanced" context-window="8192"/>
        <bind feature="assist" model="hosted-big"/>
    </llm-facade></moqui-conf>"#,
    )
    .unwrap();
    let registry = Registry::from_conf(&conf);
    let hosted = registry.resolve_feature("assist").unwrap();
    let local = registry.unreachable_fallback(&hosted, false).unwrap();
    let down = crate::run::step::DownEndpoints::default();
    assert!(down.recall("R1", &hosted, false).is_none());
    down.remember("R1", &hosted.endpoint.id, &local);
    let kept = down.recall("R1", &hosted, false).unwrap();
    assert_eq!(kept.model.id, "local-small");
    assert_eq!(kept.fell_back_from.as_deref(), Some("hosted-big"));
    // the fallback model's own window, for the steps that follow
    assert_eq!(kept.model, local.model);
    assert!(down.recall("R2", &hosted, false).is_none());
    assert!(down.recall("R1", &local, false).is_none());
    // a run held to local models since does not go to a fallback elsewhere
    assert!(down.recall("R1", &hosted, true).is_some(), "the fallback is local");
    down.remember("R3", &local.endpoint.id, &hosted);
    assert!(down.recall("R3", &local, true).is_none());
    // another model bound to the endpoint meanwhile: the fallback stands in for that one
    let mut rebound = hosted.clone();
    rebound.model.id = "hosted-new".to_string();
    let kept = down.recall("R1", &rebound, false).unwrap();
    assert_eq!(kept.fell_back_from.as_deref(), Some("hosted-new"));
    // the fallback found down too: the first endpoint is not tried again, and the run goes on to the next fallback
    let mut further = local.clone();
    further.endpoint.id = "further".to_string();
    further.model.id = "further-model".to_string();
    down.remember("R1", &local.endpoint.id, &further);
    assert_eq!(down.recall("R1", &hosted, false).unwrap().model.id, "further-model");
    assert_eq!(down.recall("R1", &local, false).unwrap().model.id, "further-model");
}

#[test]
fn a_message_is_through_a_bridge_when_its_mapping_says_it_came_in() {
    let facade = facade();
    for (id, seq, origin) in [("1", 4, "CeoInbound"), ("2", 5, "CeoOutbound")] {
        let mut value = facade.make_value("moqui.chat.ChatEventExternal").unwrap();
        for (name, text) in [
            ("chatEventExternalId", id),
            ("chatRoomId", "R1"),
            ("chatBridgeId", "RADIO"),
            ("externalRoomId", "follow:1"),
            ("externalEventId", id),
            ("originEnumId", origin),
        ] {
            value.set(name, Value::string(text));
        }
        value.set("eventSeq", Value::I64(seq));
        value.create(&facade).unwrap();
    }
    let came_in: Vec<bool> = [3, 4, 5]
        .into_iter()
        .map(|seq| crate::chat::through_bridge(&facade, "R1", seq).unwrap())
        .collect();
    assert_eq!(came_in, [false, true, false]);
}
