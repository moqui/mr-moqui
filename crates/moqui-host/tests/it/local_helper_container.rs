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

//! This server's local helper in a container (docs/ai/Built-In-Models.md, "The local helper in a container"), opt-in:
//! on a real Docker socket (`MOQUI_CI_DOCKER_SOCKET`), with an ML helper image (`MOQUI_ML_HELPER_IMAGE`) and a model
//! store that holds `qwen3-1.7b-q8_0` and `qwen3-embedding-0.6b` (`MOQUI_LOCAL_MODELS`). It switches to the container
//! and back twice as the Built-in page does, with a chat reply from each side and an embedding from the server's own
//! helper. `MOQUI_ML_HELPER_GPU` grants a GPU (`render:129:992`). It makes and removes the instance `local-container`.

#![cfg(all(
    unix,
    feature = "embedded-postgres",
    feature = "axum",
    feature = "ml",
    feature = "vault",
    feature = "instances"
))]

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityFacade;
use moqui_lib::json::{from_json, to_json};
use moqui_lib::object::{to_plain_string, Value};
use moqui_llm::conf::ReasoningLevel;
use moqui_llm::provider::{call, CallOptions, Message, ModelRequest};
use moqui_llm::usage::CallSource;
use moqui_vault::ops::Session;
use moqui_vault::rng::OsRng;
use serde_json::{json, Value as Json};

use crate::common::{basic, exchange, http_request, start_with_files};

const DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.llm.LlmModel modelId="box-chat" llmEndpointId="local" providerModel="qwen3-1.7b-q8_0" contextWindow="8192"/>
    <moqui.llm.LlmModel modelId="box-embed" llmEndpointId="local" providerModel="qwen3-embedding-0.6b"/>
    <moqui.llm.LlmLocalModel localModelId="qwen3-1.7b-q8_0" contextLength="8192"/>
    <moqui.security.UserGroup userGroupId="BOX_OWNERS" description="Those who call the services with no page"/>
    <moqui.security.ArtifactGroup artifactGroupId="BOX_PAGES" description="What the System screens reach"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="BOX_PAGES" artifactTypeEnumId="AT_SERVICE" nameIsPattern="Y"
        inheritAuthz="Y" artifactName="org\.moqui\.(agent\.MlHelperServices|dev\.InstanceServices)\..*"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="BOX_PAGES" userGroupId="BOX_OWNERS" artifactGroupId="BOX_PAGES"
        authzTypeEnumId="AUTHZT_ALWAYS" authzActionEnumId="AUTHZA_ALL"/>
    <moqui.security.UserAccount userId="box-owner" username="box-owner" userFullName="box-owner"/>
    <moqui.security.UserGroupMember userGroupId="ADMIN" userId="box-owner" fromDate="2020-01-01 00:00:00"/>
    <moqui.security.UserGroupMember userGroupId="BOX_OWNERS" userId="box-owner" fromDate="2020-01-01 00:00:00"/>
    <moqui.security.UserAccount userId="box-second" username="box-second" userFullName="box-second"/>
    <moqui.security.UserGroupMember userGroupId="ADMIN" userId="box-second" fromDate="2020-01-01 00:00:00"/>
    <moqui.security.UserGroupPermission userGroupId="ADMIN" userPermissionId="VAULT_ADMIN" fromDate="2020-01-01 00:00:00"/>
    <moqui.security.UserGroupPermission userGroupId="ADMIN" userPermissionId="INSTANCE_ADMIN" fromDate="2020-01-01 00:00:00"/>
    <moqui.security.UserGroupPermission userGroupId="ADMIN" userPermissionId="ML_MODEL_ADMIN" fromDate="2020-01-01 00:00:00"/>
</entity-facade-xml>"#;

fn sys<T>(work: impl FnOnce() -> T) -> T {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    work()
}

fn create(facade: &EntityFacade, entity: &str, fields: Json) {
    sys(|| {
        let mut row = facade.make_value(entity).unwrap();
        for (name, value) in fields.as_object().unwrap() {
            row.set(name, from_json(value));
        }
        row.create_or_update(facade).unwrap();
    });
}

fn service(name: &str, parameters: Json) -> Result<Json, String> {
    let Value::Map(parameters) = from_json(&parameters) else {
        panic!("parameters are a map")
    };
    let parameters: BTreeMap<String, Value> = parameters.into_iter().collect();
    let answer = moqui_core::service::sync(name, &parameters);
    let errors = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors().join("\n");
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default();
    match answer {
        Err(error) => Err(format!("{error} {errors}")),
        Ok(_) if !errors.is_empty() => Err(errors),
        Ok(out) => Ok(to_json(&Value::Map(out.into_iter().collect()))),
    }
}

fn vault_call(name: &str, parameters: Json) -> Json {
    service(&format!("org.moqui.security.VaultServices.{name}"), parameters).unwrap()
}

fn op(session: &mut Session, request: Json) -> Json {
    let answer: Json = serde_json::from_str(&session.call(&request.to_string(), &mut OsRng)).unwrap();
    assert_eq!(answer["ok"], json!(true), "{answer}");
    answer["result"].clone()
}

fn login(user: &str) {
    let now = moqui_core::user::now_millis();
    sys(|| moqui_core::user::login_external_user(user, Some(now)).unwrap());
}

/// An operational vault of two members with its deposit key, as their browsers make it.
fn vault(facade: &EntityFacade) {
    let mut members = Vec::new();
    let mut maker = Session::default();
    for user in ["box-owner", "box-second"] {
        let mut session = Session::default();
        let key = format!("pk-{user}");
        let made = op(
            &mut session,
            json!({"op": "personal_make", "personal_key_id": key, "user_id": user, "passphrase": "a long pass phrase"}),
        );
        login(user);
        vault_call(
            "setup#PersonalKey",
            json!({"personalKeyId": key, "public": made["public"], "passphraseWrap": made["passphrase_wrap"],
                "recoveryWrap": made["recovery_wrap"]}),
        );
        let role = if user == "box-owner" { "manage" } else { "approve" };
        members.push(json!({"user_id": user, "role": role, "key_id": key, "public": made["public"]}));
        if user == "box-owner" {
            maker = session;
        }
    }
    login("box-owner");
    let other = vault_call("get#UserPublicKey", json!({"userId": "box-second"}));
    let check = op(
        &mut maker,
        json!({"op": "key_check_make", "checked_key_id": other["personalKeyId"], "checked_user_id": other["userId"],
            "checked_public": other["public"], "fingerprint": other["fingerprint"],
            "checked_at": moqui_core::user::now_millis()}),
    );
    vault_call("store#KeyCheck", json!({"check": check}));
    let checks = vault_call("list#KeyChecks", json!({}))["keyCheckList"].clone();
    let id = "box-vault";
    let entry = op(
        &mut maker,
        json!({"op": "key_version_first", "vault_id": id, "members": members, "key_checks": checks}),
    );
    op(
        &mut maker,
        json!({"op": "vault_key_new", "vault_id": id, "key_version": 1}),
    );
    let wraps: Vec<Json> = members
        .iter()
        .map(|member| {
            op(
                &mut maker,
                json!({"op": "vault_key_wrap_member", "vault_id": id, "key_version": 1,
                    "member_user_id": member["user_id"], "member_key_id": member["key_id"],
                    "member_public": member["public"], "key_checks": checks}),
            )
        })
        .collect();
    vault_call(
        "create#Vault",
        json!({"vaultId": id, "vaultKindEnumId": "VkOperational", "lockEnumId": "VlSharedKey", "vaultName": "Box",
            "entry": entry, "memberWraps": wraps}),
    );
    let deposit = op(
        &mut maker,
        json!({"op": "deposit_key_new", "vault_id": id, "key_version": 1}),
    );
    let revision = vault_call("get#Vault", json!({"vaultId": id}))["vault"]["revision"].clone();
    vault_call(
        "set#VaultDepositKey",
        json!({"vaultId": id, "expectedRevision": revision, "deposit": deposit["deposit"],
            "depositWrappedPrivate": deposit["wrapped_private"]}),
    );
    create(
        facade,
        "moqui.server.instance.InstanceEnvironment",
        json!({"environmentId": "box", "environmentName": "This machine", "vaultId": id}),
    );
}

#[test]
#[ignore = "acceptance: Docker, an ML helper image and two Qwen3 models"]
fn the_local_helper_moves_into_a_container_and_back() {
    let [Ok(socket), Ok(image), Ok(models)] =
        ["MOQUI_CI_DOCKER_SOCKET", "MOQUI_ML_HELPER_IMAGE", "MOQUI_LOCAL_MODELS"].map(std::env::var)
    else {
        panic!("set MOQUI_CI_DOCKER_SOCKET, MOQUI_ML_HELPER_IMAGE and MOQUI_LOCAL_MODELS");
    };
    if !crate::common::own_process() {
        return;
    }
    let own = moqui_llm::local::remote::built_helper().expect("build moqui-ml-helper");
    for (name, value) in [
        ("moqui_conf__ml__helper", own.to_str().unwrap()),
        ("moqui_conf__ml__models_location", &models),
        ("moqui_conf__ml__device", "cpu"),
        (
            "moqui_conf__vault__lease_key",
            "dGVzdC1sZWFzZS1rZXktc2VlZC0zMi1ieXRlcy0hISE=",
        ),
    ] {
        std::env::set_var(name, value);
    }
    let gate = start_with_files(
        "local-container",
        Some(DATA),
        // a helper's keys are kept only in a seal that outlasts the process, which a dev runtime has
        &[("moqui_conf__instance__purpose", "dev")],
        &[],
    );
    let factory = Arc::clone(gate.server.factory());
    let context = factory.new_context();
    let _entered = context.enter();
    let facade = factory.entity().unwrap();
    vault(&facade);
    create(
        &facade,
        "moqui.server.instance.InstanceHost",
        json!({"instanceHostId": "LocalDocker", "hostProtocol": "unix", "hostAddress": socket, "adminPort": null}),
    );
    create(
        &facade,
        "moqui.server.instance.InstanceImage",
        json!({"instanceImageId": "BoxHelper", "instanceKindId": "ml-helper", "imageName": image}),
    );

    let llm = moqui_llm::facade(&factory);
    let chat = |endpoint: &str| {
        let target = llm
            .registry(&facade)
            .resolve_model("box-chat", ReasoningLevel::None)
            .unwrap();
        assert_eq!(target.endpoint.id, endpoint);
        let request = ModelRequest {
            history: vec![Message::user("What is the capital of France? One word.")],
            max_output: Some(64),
            ..ModelRequest::default()
        };
        let started = std::time::Instant::now();
        let reply = call(&target, &request, &mut CallOptions::new(CallSource::Test));
        assert!(reply.text.contains("Paris"), "{endpoint}: {reply:?}");
        eprintln!("{endpoint}: {:?} in {} ms", reply.text, started.elapsed().as_millis());
    };
    let state = || service("org.moqui.agent.MlHelperServices.get#LocalHelper", json!({})).unwrap();
    // System's Built-in page, as an administrator with no other grant than its app's
    let address = gate.server.address();
    let john = basic("john.doe", "moqui");
    let switch = |fields: &[(&str, &str)], said: &str| {
        let started = std::time::Instant::now();
        let body: Vec<String> = fields.iter().map(|(name, value)| format!("{name}={value}")).collect();
        let headers = [
            ("Authorization", john.as_str()),
            ("Content-Type", "application/x-www-form-urlencoded"),
        ];
        let path = "/apps/system/Llm/Models/BuiltIn/switchHelper.html";
        let (status, _, page) = exchange(address, &http_request("POST", path, &headers, &body.join("&")));
        assert!(status < 400, "{status}: {}", page.chars().take(600).collect::<String>());
        assert_eq!(state()["container"], json!(said == "Y"), "{}", state());
        eprintln!("switched {said} in {} ms", started.elapsed().as_millis());
    };

    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        chat("local");
        assert_eq!(state()["made"], json!(false));
        let gpu = std::env::var("MOQUI_ML_HELPER_GPU").unwrap_or_default();
        let made = [
            ("container", "Y"),
            ("instanceImageId", "BoxHelper"),
            ("environmentId", "box"),
            ("hostPort", "18490"),
            ("helperGpu", gpu.as_str()),
        ];
        switch(&made, "Y");
        assert_eq!(state()["answers"], json!(true), "{}", state());
        chat("helper-local-container");
        // the server's own helper let the chat model go, and still embeds
        let engine = moqui_llm::local::engine::active().unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            // a status is used for a while before the helper is asked again
            let loaded: Vec<String> = engine.engine().loaded().into_iter().map(|model| model.id).collect();
            if !loaded.iter().any(|id| id == "qwen3-1.7b-q8_0") {
                break;
            }
            assert!(std::time::Instant::now() < until, "still loaded: {loaded:?}");
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        let embedder = llm
            .registry(&facade)
            .resolve_model("box-embed", ReasoningLevel::None)
            .unwrap();
        assert_eq!(embedder.endpoint.id, "local");
        let vectors = llm
            .embed(&facade, &embedder, &["open orders".to_string()], None)
            .unwrap();
        assert_eq!(vectors[0].len(), 1024);
        // no pool model is made for what the local endpoint's models name
        let pooled = sys(|| {
            facade
                .find("moqui.llm.LlmModelServer")
                .unwrap()
                .eq("helperId", Value::string("local-container"))
                .count()
                .unwrap()
        });
        assert_eq!(pooled, 0);
        switch(&[("container", "N")], "N");
        assert_eq!(state()["container"], json!(false));
        chat("local");
        switch(&[("container", "Y")], "Y");
        chat("helper-local-container");
        switch(&[("container", "N")], "N");
    }));
    let removed = service(
        "org.moqui.dev.InstanceServices.remove#AppInstance",
        json!({"appInstanceId": "local-container", "removeVolumes": true}),
    );
    if let Err(failed) = ran {
        eprintln!("removed: {removed:?}");
        std::panic::resume_unwind(failed);
    }
    eprintln!("{}", to_plain_string(&from_json(&removed.unwrap()["report"])));
}
