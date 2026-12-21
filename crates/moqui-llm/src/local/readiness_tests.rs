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

//! The readiness checks of the features bound to local models, with no engine in the test process.

use super::*;
use crate::conf::LlmConf;

fn registry(binds: &str) -> Registry {
    let conf = LlmConf::from_conf_text(&format!(
        r#"<llm-facade default-model="default">
            <endpoint id="default" protocol="chat-completions" url="https://api.openai.com"/>
            <model id="default" endpoint="default" name=""/>
            <endpoint id="local" protocol="local" local="true"/>
            <endpoint id="remote" protocol="fake" url="http://x"/>
            <model id="fake-embed" endpoint="local" name="fake:embed"/>
            <model id="real" endpoint="local" name="qwen3-embedding-0.6b"/>
            <model id="real-tts" endpoint="local" name="qwen3-tts-0.6b-customvoice"/>
            <model id="chat" endpoint="remote" name="chat-1"/>
            {binds}
        </llm-facade>"#
    ))
    .unwrap();
    Registry::from_conf(&conf)
}

#[test]
fn a_feature_bound_to_a_local_model_that_cannot_answer_needs_attention() {
    let checks = checks(&registry(
        r#"<bind feature="embed" model="real"/><bind feature="transcribe" model="fake-embed"/>
           <bind feature="title" model="chat"/>"#,
    ));
    assert_eq!(
        checks.len(),
        1,
        "the fake and the remote model are left out: {checks:?}"
    );
    let check = &checks[0];
    assert_eq!(check.key, "llm.localModels.embed");
    assert_eq!((check.state, check.reason), ("warning", Some("NOT_BUILT_IN")));
    assert!(
        check.message.contains("Feature embed is bound to qwen3-embedding-0.6b"),
        "{}",
        check.message
    );
}

/// Text to speech's binding is checked as any other (plans/archive/Machine-Learning.md §2.6, "Not bound, or not
/// downloaded").
#[test]
fn a_speak_binding_to_a_built_in_model_that_cannot_answer_needs_attention() {
    let checks = checks(&registry(r#"<bind feature="speak" model="real-tts"/>"#));
    assert_eq!(checks.len(), 1, "{checks:?}");
    assert_eq!(checks[0].key, "llm.localModels.speak");
    assert_eq!(checks[0].state, "warning");
    assert!(
        checks[0]
            .message
            .contains("Feature speak is bound to qwen3-tts-0.6b-customvoice"),
        "{}",
        checks[0].message
    );
}

#[test]
fn with_no_feature_on_a_local_model_one_check_is_ready() {
    let mut models = registry(r#"<bind feature="title" model="chat"/><bind feature="assist" reasoning="low"/>"#);
    assert_eq!(models.bindings["assist"].conf.model, "default");
    let report = checks(&models);
    assert_eq!(report.len(), 1);
    assert_eq!((report[0].key.as_str(), report[0].state), (PROVIDER, "ready"));
    models.bindings.get_mut("assist").unwrap().source = Source::Both;
    assert_eq!(checks(&models)[0].reason, Some("UNRESOLVED_BINDING"));
}

#[cfg(feature = "ml")]
#[test]
fn an_engine_that_is_off_or_failed_is_named_rather_than_a_missing_catalog_entry() {
    super::super::engine::set_inactive("the built-in engine is off (ml@enabled false)");
    let checks = checks(&registry(r#"<bind feature="embed" model="real"/>"#));
    assert_eq!((checks[0].state, checks[0].reason), ("warning", Some("NOT_BUILT_IN")));
    assert!(checks[0].message.contains("ml@enabled false"), "{}", checks[0].message);
}

#[test]
fn the_readiness_service_refuses_a_caller_without_the_permission_and_an_unknown_provider() {
    let facade = moqui_core::testing::open();
    let parameters = |key: &str| BTreeMap::from([("providerKey".to_string(), Value::string(key))]);
    let refused = check_local_model_readiness(&parameters(PROVIDER), &facade).unwrap_err();
    assert!(refused.message().starts_with("PERMISSION_DENIED"), "{refused}");
    let unknown = check_local_model_readiness(&parameters("llm.other"), &facade).unwrap_err();
    assert!(unknown.message().contains("Unknown"), "{unknown}");
}

#[test]
fn an_unresolved_binding_and_overstated_context_need_attention() {
    let checks = checks(&registry(r#"<bind feature="assist" model="deleted"/>"#));
    assert_eq!(checks[0].reason, Some("UNRESOLVED_BINDING"));
    assert!(checks[0].message.contains("deleted"));
    assert_eq!(checks[0].fix_route, "llmModels");
    assert!(context_problem(Some(65536), Some(8192)).is_some());
    assert!(context_problem(Some(8192), Some(65536)).is_none());
}
