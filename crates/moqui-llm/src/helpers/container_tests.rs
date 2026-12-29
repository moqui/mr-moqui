use super::*;
use crate::conf::{EndpointConf, ModelConf, ProtocolId};
use crate::helpers::pair_tests::{manager, Scratch};
use crate::registry::{Endpoint, Model, Registry, Source, Want};

const URL: &str = "https://127.0.0.1:8490";

fn on_local(registry: &mut Registry) {
    let mut endpoint = EndpointConf::new("local", ProtocolId::Local, "");
    endpoint.local = true;
    registry.endpoints.insert(
        "local".into(),
        Endpoint {
            conf: endpoint,
            source: Source::Conf,
        },
    );
    for (id, name) in [
        ("chat", "tiny-chat"),
        ("embed", "tiny-embed"),
        ("elsewhere", "other-chat"),
    ] {
        let mut conf = ModelConf::new(id, "local", name);
        conf.reasoning
            .insert(ReasoningLevel::High, json!({"enable_thinking": true}));
        registry.models.insert(
            id.into(),
            Model {
                conf,
                source: Source::Conf,
            },
        );
    }
}

fn helper(f: &EntityFacade, state: &str, disabled: &str) -> EntityValue {
    let status = json!({"version": VERSION, "paired": true, "maxConcurrent": 2, "models": [
        {"id": "tiny-chat", "mode": "chat", "vision": true}, {"id": "tiny-embed", "mode": "embed"}]});
    let mut row = f.make_value(HELPER).unwrap();
    for (name, value) in [
        ("helperId", ID),
        ("baseUrl", URL),
        ("state", state),
        ("isLocal", "Y"),
        ("localRole", "Y"),
        ("disabled", disabled),
        ("tlsCertificate", "certificate"),
        ("statusJson", &status.to_string()),
    ] {
        row.set(name, Value::string(value));
    }
    row
}

#[test]
fn a_ready_container_answers_the_local_chat_models_and_the_servers_helper_the_rest() {
    let f = moqui_core::testing::open();
    let dir = std::env::temp_dir().join(format!("moqui-contained-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let dir = Scratch(dir);
    let ctx = manager(&f, &dir.0);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    secrets::put_named(&key_name(ID, URL, "inference"), "an-inference-key-of-the-helper").unwrap();
    let endpoint_of = |state: &str, disabled: &str, model: &str| {
        let mut registry = Registry::default();
        on_local(&mut registry);
        pool::populate(&mut registry, &[helper(&f, state, disabled)], &[]);
        assert!(registry.pools.is_empty());
        let want = Want {
            model: Some(model),
            local_only: true,
            ..Want::default()
        };
        registry.resolve(&want).unwrap()
    };
    let chat = endpoint_of("ready", "N", "chat");
    assert_eq!(chat.endpoint.id, "helper-local-container");
    assert_eq!(chat.endpoint.members.len(), 1);
    assert_eq!(chat.model.behavior.vision, Some(true));
    assert_eq!(
        chat.model.reasoning[&ReasoningLevel::High],
        json!({"reasoning_effort": "high"})
    );
    for (state, disabled, model) in [
        ("ready", "N", "embed"),
        ("ready", "N", "elsewhere"),
        ("offline", "N", "chat"),
        ("ready", "Y", "chat"),
    ] {
        let target = endpoint_of(state, disabled, model);
        assert_eq!(target.endpoint.id, "local", "{model} {state}");
        assert!(target.endpoint.members.is_empty());
        assert_eq!(
            target.model.reasoning[&ReasoningLevel::High],
            json!({"enable_thinking": true})
        );
    }
}
