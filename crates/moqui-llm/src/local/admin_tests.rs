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

//! The Built-in page's services on a test context with the in-memory database: who may do what, a model added from
//! disk held to the store's roots, its script confirmed and pinned, Remove, Download, Bind and Try it; and Try it in each
//! mode on the fake engine.

use std::path::PathBuf;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};

use super::*;
use crate::local::fake::FakeEngine;

const ADMIN: &str = "ml.admin";
const VIEWER: &str = "ml.viewer";
const OUTSIDER: &str = "ml.outsider";

/// A temporary runtime with a store (`models/`), a model root (`roots/`) and a directory outside both (`outside/`), and
/// a test context whose conf points `ml` at them, with users holding AgentAdmin and ML_MODEL_ADMIN, AgentAdmin alone,
/// and neither.
struct Bed {
    ctx: ExecutionContext,
    facade: EntityFacade,
    dir: PathBuf,
}

impl Drop for Bed {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn bed(name: &str) -> Bed {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let dir = std::env::temp_dir().join(format!("moqui-llm-admin-{name}-{}-{nanos}", std::process::id()));
    for sub in ["models", "roots", "outside"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    let dir = dir.canonicalize().unwrap();
    let conf = format!(
        r#"<moqui-conf>
            <llm-facade>
                <endpoint id="local" protocol="local" local="true"/>
                <model id="fake-embed" endpoint="local" name="fake:embed"/>
            </llm-facade>
            <ml models-location="{models}" model-roots="{roots}" download="ask"/>
        </moqui-conf>"#,
        models = dir.join("models").display(),
        roots = dir.join("roots").display()
    );
    let ctx = ExecutionContextFactory::test_context_in(
        &conf,
        moqui_core::service::ServicePools::inline(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    ctx.factory().set_entity(facade.clone());
    Bed { ctx, facade, dir }
}

/// The users and their groups, in the entered context.
fn users(bed: &Bed) {
    row(&bed.facade, "moqui.security.UserGroup", &[("userGroupId", "ML_ADMINS")]);
    row(
        &bed.facade,
        "moqui.security.UserGroup",
        &[("userGroupId", "ML_VIEWERS")],
    );
    for (group, permission) in [
        ("ML_ADMINS", AGENT_ADMIN),
        ("ML_ADMINS", ML_MODEL_ADMIN),
        ("ML_VIEWERS", AGENT_ADMIN),
    ] {
        row(
            &bed.facade,
            "moqui.security.UserGroupPermission",
            &[
                ("userGroupId", group),
                ("userPermissionId", permission),
                ("fromDate", "0"),
            ],
        );
    }
    for (user, group) in [
        (ADMIN, Some("ML_ADMINS")),
        (VIEWER, Some("ML_VIEWERS")),
        (OUTSIDER, None),
    ] {
        row(
            &bed.facade,
            "moqui.security.UserAccount",
            &[("userId", user), ("username", user), ("userFullName", user)],
        );
        if let Some(group) = group {
            row(
                &bed.facade,
                "moqui.security.UserGroupMember",
                &[("userGroupId", group), ("userId", user), ("fromDate", "0")],
            );
        }
    }
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut value = facade.make_value(entity).unwrap();
    for (field, text) in fields {
        let typed = if *field == "fromDate" {
            Value::I64(text.parse().unwrap_or(0))
        } else {
            Value::string(*text)
        };
        value.set(*field, typed);
    }
    value.create(facade).unwrap();
}

fn login(user: &str) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    moqui_core::user::internal_login_user(user).unwrap();
}

/// Calls `service` with `parameters`; answers its out-parameters and the errors it left (cleared).
fn call(
    service: fn(&Parameters, &EntityFacade) -> Out,
    facade: &EntityFacade,
    parameters: &[(&str, &str)],
) -> (BTreeMap<String, Value>, String) {
    let parameters: Parameters = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), Value::string(*value)))
        .collect();
    let out = service(&parameters, facade).unwrap();
    let errors = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors().join("\n");
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default();
    (out, errors)
}

fn out_text(out: &BTreeMap<String, Value>, key: &str) -> String {
    out.get(key).map(to_plain_string).unwrap_or_default()
}

#[cfg(feature = "ml")]
/// A safetensors file of one f32 tensor of four values.
fn tiny_safetensors() -> Vec<u8> {
    let header = br#"{"w":{"dtype":"F32","shape":[4],"data_offsets":[0,16]}}"#;
    let mut bytes = (header.len() as u64).to_le_bytes().to_vec();
    bytes.extend_from_slice(header);
    bytes.extend_from_slice(&[0u8; 16]);
    bytes
}

#[cfg(feature = "ml")]
/// A model script that embeds a text as its length in each of four places (it reads no weights).
const TINY_EMBED: &str = r"
;({
  load(weights, conf) { if (!weights.files['model.safetensors']) throw new Error('no weights'); return {}; },
  embed(model, texts) { return texts.map((t) => new Float32Array([t.length, 1, 2, 3])); },
})
";

#[cfg(feature = "ml")]
fn write(path: &std::path::Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[cfg(feature = "ml")]
/// A model of the root with its own script `run.js`, and one outside the roots reached by a link in the root.
fn models_on_disk(bed: &Bed) {
    let model = bed.dir.join("roots/tiny");
    write(&model.join("model.safetensors"), &tiny_safetensors());
    write(&model.join("config.json"), br#"{"hidden_size": 4}"#);
    write(&model.join("run.js"), TINY_EMBED.as_bytes());
    let outside = bed.dir.join("outside/elsewhere");
    write(&outside.join("model.safetensors"), &tiny_safetensors());
    write(&bed.dir.join("outside/evil.js"), TINY_EMBED.as_bytes());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, bed.dir.join("roots/linked")).unwrap();
        std::os::unix::fs::symlink(bed.dir.join("outside/evil.js"), model.join("escape.js")).unwrap();
    }
}

fn local_model(facade: &EntityFacade, id: &str) -> Option<LocalModelRow> {
    rows::read(facade, id).unwrap()
}

fn llm_model(facade: &EntityFacade, id: &str) -> Option<(String, String)> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    facade
        .find("moqui.llm.LlmModel")
        .unwrap()
        .eq("modelId", Value::string(id))
        .use_cache(false)
        .disable_authz()
        .one()
        .unwrap()
        .map(|row| {
            (
                crate::text_of(&row, "llmEndpointId").unwrap_or_default(),
                crate::text_of(&row, "providerModel").unwrap_or_default(),
            )
        })
}

#[test]
fn only_a_holder_of_ml_model_admin_changes_the_store_and_agent_admin_reads_the_page() {
    let bed = bed("perms");
    let _entered = bed.ctx.enter();
    users(&bed);
    login(OUTSIDER);
    let (_, refused) = call(get_built_in_models, &bed.facade, &[]);
    assert!(refused.contains("AgentAdmin"), "{refused}");
    let (_, refused) = call(
        try_local_model,
        &bed.facade,
        &[("localModelId", "fake:embed"), ("text", "hi")],
    );
    assert!(refused.contains("AgentAdmin"), "{refused}");

    login(VIEWER);
    for (service, parameters) in [
        (
            download_local_model as fn(&Parameters, &EntityFacade) -> Out,
            vec![("localModelId", "qwen3-embedding-0.6b")],
        ),
        (remove_local_model, vec![("localModelId", "qwen3-embedding-0.6b")]),
        (
            add_local_model,
            vec![
                ("localModelId", "tiny"),
                ("location", "/x"),
                ("mode", "embed"),
                ("scriptLocation", "run.js"),
            ],
        ),
        (
            confirm_local_model_script,
            vec![("localModelId", "tiny"), ("scriptHash", "00")],
        ),
    ] {
        let (_, refused) = call(service, &bed.facade, &parameters);
        assert!(refused.contains("ML_MODEL_ADMIN"), "{parameters:?}: {refused}");
    }
    assert!(local_model(&bed.facade, "tiny").is_none());

    // the page itself is AgentAdmin's: the catalog, and whether the reader may manage
    #[cfg(feature = "ml")]
    {
        let (page, errors) = call(get_built_in_models, &bed.facade, &[]);
        assert!(errors.is_empty(), "{errors}");
        assert_eq!(page.get("mayManage"), Some(&Value::Bool(false)));
        let catalog = match page.get("catalogList") {
            Some(Value::List(list)) => list.clone(),
            other => panic!("no catalogList: {other:?}"),
        };
        let ids: Vec<String> = catalog
            .iter()
            .filter_map(|entry| match entry {
                Value::Map(fields) => fields.get("localModelId").map(to_plain_string),
                _ => None,
            })
            .collect();
        assert!(ids.contains(&"qwen3-embedding-0.6b".to_string()), "{ids:?}");
        let fit = match &catalog[0] {
            Value::Map(fields) => fields.get("fit").map(to_plain_string).unwrap_or_default(),
            _ => String::new(),
        };
        assert!(["fits", "tight", "too-large"].contains(&fit.as_str()), "{fit}");
    }

    // Download of a model in no catalog is refused for what it is (a build without the engine says so)
    login(ADMIN);
    let (_, refused) = call(download_local_model, &bed.facade, &[("localModelId", "no-such-model")]);
    let expected = if cfg!(feature = "ml") {
        "in no model catalog"
    } else {
        "no built-in engine"
    };
    assert!(refused.contains(expected), "{refused}");
}

#[cfg(feature = "ml")]
#[test]
fn a_model_added_from_disk_is_held_to_the_roots_and_its_script_runs_only_while_confirmed() {
    use crate::local::engine::BuiltIn;
    use crate::local::models::{MlSettings, Sources};
    use moqui_ml::session::EngineHooks;

    let bed = bed("hand");
    let _entered = bed.ctx.enter();
    users(&bed);
    models_on_disk(&bed);
    login(ADMIN);
    let add = |id: &str, location: &str, script: &str| {
        call(
            add_local_model,
            &bed.facade,
            &[
                ("localModelId", id),
                ("location", location),
                ("mode", "embed"),
                ("scriptLocation", script),
            ],
        )
    };
    let tiny = bed.dir.join("roots/tiny").display().to_string();

    // outside the roots, through a link out of them, a script linked out of the model's directory, a catalog id
    let (_, refused) = add(
        "elsewhere",
        &bed.dir.join("outside/elsewhere").display().to_string(),
        "run.js",
    );
    assert!(
        refused.contains("not inside ml@models-location or ml@model-roots"),
        "{refused}"
    );
    #[cfg(unix)]
    {
        let (_, refused) = add("linked", &bed.dir.join("roots/linked").display().to_string(), "run.js");
        assert!(
            refused.contains("not inside ml@models-location or ml@model-roots"),
            "{refused}"
        );
        let (_, refused) = add("escape", &tiny, "escape.js");
        assert!(refused.contains("not inside"), "{refused}");
    }
    let (_, refused) = add("qwen3-embedding-0.6b", &tiny, "run.js");
    assert!(refused.contains("catalog model's id"), "{refused}");
    let (_, refused) = add("Tiny Model", &tiny, "run.js");
    assert!(refused.contains("cannot name a model"), "{refused}");
    assert!(local_model(&bed.facade, "elsewhere").is_none() && local_model(&bed.facade, "linked").is_none());

    // added: its row, unconfirmed, and an LlmModel of its id on the local endpoint
    let (added, errors) = add("tiny", &tiny, "run.js");
    assert!(errors.is_empty(), "{errors}");
    let hash = out_text(&added, "scriptHash");
    assert_eq!(hash.len(), 64);
    assert_eq!(added.get("confirmed"), Some(&Value::Bool(false)));
    let stored = local_model(&bed.facade, "tiny").unwrap();
    assert_eq!(stored.mode.as_deref(), Some("embed"));
    assert!(stored.is_hand() && stored.own_script() && !stored.confirmed());
    assert_eq!(
        llm_model(&bed.facade, "tiny"),
        Some(("local".to_string(), "tiny".to_string()))
    );

    // the engine reads the rows: not confirmed, it does not run
    let facade = bed.facade.clone();
    let dir = bed.dir.clone();
    let settings = MlSettings::read(&dir, |name| match name {
        "models-location" => dir.join("models").display().to_string(),
        "model-roots" => dir.join("roots").display().to_string(),
        "threads" => "2".to_string(),
        _ => String::new(),
    });
    let engine = BuiltIn::new(
        &settings,
        Sources::new(&dir.join("fw"), &[], dir.join("tmp")),
        |_| std::sync::Arc::new(crate::local::models::HttpFetch::default()),
        Some(crate::local::remote::in_process::in_process(EngineHooks::default())),
    )
    .with_rows(std::sync::Arc::new(move |name| {
        rows::read(&facade, name).ok().flatten()
    }));
    let model = ModelConf::new("tiny", "local", "tiny");
    let within = Call::within(Duration::from_secs(20));
    let texts = ["abc".to_string()];
    let refused = engine.embed(&model, &texts, EmbedKind::Document, &within).unwrap_err();
    assert!(
        matches!(&refused, LocalError::NotBuiltIn(why) if why.contains("is not confirmed")),
        "{refused}"
    );
    // its user is not told where the file is, and the Built-in page is
    assert!(!refused.message().contains("run.js"), "{refused}");
    assert!(crate::local::engine::last_failure("tiny").unwrap().contains("run.js"));
    assert!(engine.status(&model).built_in && engine.status(&model).downloaded);

    // a hash that is not the file's is refused; the file's confirms it, and it runs
    let (_, refused) = call(
        confirm_local_model_script,
        &bed.facade,
        &[("localModelId", "tiny"), ("scriptHash", &"0".repeat(64))],
    );
    assert!(refused.contains("not the"), "{refused}");
    let (confirmed, errors) = call(
        confirm_local_model_script,
        &bed.facade,
        &[("localModelId", "tiny"), ("scriptHash", &hash)],
    );
    assert!(errors.is_empty(), "{errors}");
    assert_eq!(confirmed.get("confirmed"), Some(&Value::Bool(true)));
    let vectors = engine.embed(&model, &texts, EmbedKind::Document, &within).unwrap();
    assert_eq!(vectors, [vec![3.0, 1.0, 2.0, 3.0]]);
    let tried = try_model(
        &engine,
        &model,
        "embed",
        &TryInput {
            text: "abcd".to_string(),
            ..TryInput::default()
        },
        &within,
    )
    .unwrap();
    assert_eq!((tried.dims, tried.unit), (Some(4), "texts/s"));
    assert!(
        tried.summary.contains("4 dimensions, [4.0000, 1.0000, 2.0000, 3.0000]"),
        "{}",
        tried.summary
    );
    assert!(engine.fit_of("tiny").is_some());

    // its own idle unload: loaded now, unloaded by the reaper's tick once its idleUnloadMinutes (0) have passed
    assert!(engine.status(&model).loaded);
    let (_, errors) = call(
        store_local_model_settings,
        &bed.facade,
        &[("localModelId", "tiny"), ("idleUnloadMinutes", "0")],
    );
    assert!(errors.is_empty(), "{errors}");
    // (a model stays while the session of the call above is still being let go)
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while engine.status(&model).loaded {
        assert!(std::time::Instant::now() < until, "unloaded past its own idle time");
        engine.unload_idle_models();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // the file changes: it does not run until confirmed again
    write(
        &bed.dir.join("roots/tiny/run.js"),
        format!("{TINY_EMBED}\n// changed\n").as_bytes(),
    );
    let refused = engine.embed(&model, &texts, EmbedKind::Document, &within).unwrap_err();
    assert!(
        matches!(&refused, LocalError::NotBuiltIn(why) if why.contains("changed since it was confirmed")),
        "{refused}"
    );
    assert!(
        !refused.message().contains("run.js") && !refused.message().contains("SHA-256"),
        "{refused}"
    );

    // Remove: refused while a feature is bound to it; then its rows go and its files outside the store's own stay
    let (_, errors) = call(
        bind_local_model,
        &bed.facade,
        &[("localModelId", "tiny"), ("featureId", "embed")],
    );
    assert!(errors.is_empty(), "{errors}");
    let (_, refused) = call(remove_local_model, &bed.facade, &[("localModelId", "tiny")]);
    assert!(refused.contains("tiny is used by feature embed"), "{refused}");
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        bed.facade
            .find("moqui.llm.LlmFeatureBinding")
            .unwrap()
            .eq("featureId", Value::string("embed"))
            .disable_authz()
            .delete_all()
            .unwrap();
    }
    let (removed, errors) = call(remove_local_model, &bed.facade, &[("localModelId", "tiny")]);
    assert!(errors.is_empty(), "{errors}");
    assert!(
        out_text(&removed, "removedText").contains("left where they are"),
        "{removed:?}"
    );
    assert!(local_model(&bed.facade, "tiny").is_none() && llm_model(&bed.facade, "tiny").is_none());
    assert!(bed.dir.join("roots/tiny/model.safetensors").is_file());
}

/// A catalog model's files location: ML_MODEL_ADMIN's to set, checked (a directory there is, outside the system's
/// trees), kept resolved and shown on the page as where its files are read from; cleared, the store again.
#[cfg(feature = "ml")]
#[test]
fn a_catalog_models_files_location_is_set_checked_shown_and_cleared() {
    let bed = bed("files-location");
    let _entered = bed.ctx.enter();
    users(&bed);
    const ID: &str = "qwen3-embedding-0.6b";
    crate::local::models::allow_test_root(&bed.dir);
    let own = bed.dir.join("outside/qwen3-embedding");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::create_dir_all(bed.dir.join("models/qwen3-reranker-0.6b")).unwrap();
    let models = bed.dir.join("models").display().to_string();
    let other = bed.dir.join("models/qwen3-reranker-0.6b").display().to_string();
    let own_text = own.display().to_string();
    login(VIEWER);
    let (_, refused) = call(
        store_local_model_files_location,
        &bed.facade,
        &[("localModelId", ID), ("filesLocation", &own_text)],
    );
    assert!(refused.contains("ML_MODEL_ADMIN"), "{refused}");
    assert!(local_model(&bed.facade, ID).is_none());

    login(ADMIN);
    // named as resolved (macOS's /etc is /private/etc)
    let etc = format!("system's {}", std::fs::canonicalize("/etc").unwrap().display());
    for (id, location, why) in [
        (ID, "relative/dir", "not an absolute path"),
        (ID, "/etc", etc.as_str()),
        (ID, "/usr", "system's /usr"),
        (ID, models.as_str(), "models location"),
        (ID, other.as_str(), "another model's"),
        (ID, "/", "whole file system"),
        ("no-such-model", own_text.as_str(), "in no model catalog"),
    ] {
        let (_, refused) = call(
            store_local_model_files_location,
            &bed.facade,
            &[("localModelId", id), ("filesLocation", location)],
        );
        assert!(refused.contains(why), "{location}: {refused}");
    }
    assert!(local_model(&bed.facade, ID).is_none(), "nothing kept from a refusal");
    let (out, errors) = call(
        store_local_model_files_location,
        &bed.facade,
        &[("localModelId", ID), ("filesLocation", &format!("{own_text}/"))],
    );
    assert!(errors.is_empty(), "{errors}");
    assert_eq!(out_text(&out, "filesLocation"), own_text, "resolved");
    assert_eq!(
        local_model(&bed.facade, ID).unwrap().files_location.as_deref(),
        Some(own_text.as_str())
    );
    let files_text = |bed: &Bed| {
        let (page, _) = call(get_built_in_models, &bed.facade, &[]);
        let Some(Value::List(catalog)) = page.get("catalogList").cloned() else {
            panic!("no catalogList");
        };
        catalog
            .iter()
            .find_map(|entry| match entry {
                Value::Map(fields) if fields.get("localModelId").map(to_plain_string).as_deref() == Some(ID) => {
                    fields.get("filesText").map(to_plain_string)
                }
                _ => None,
            })
            .unwrap_or_default()
    };
    assert_eq!(files_text(&bed), format!("{own_text} (its own location)"));
    let (out, errors) = call(
        store_local_model_files_location,
        &bed.facade,
        &[("localModelId", ID), ("filesLocation", "")],
    );
    assert!(errors.is_empty(), "{errors}");
    assert_eq!(out_text(&out, "filesLocation"), "");
    assert_eq!(local_model(&bed.facade, ID).unwrap().files_location, None);
    assert!(files_text(&bed).ends_with("(the store)"), "{}", files_text(&bed));
}

#[test]
fn bind_writes_the_feature_binding_and_try_keeps_the_speed() {
    let bed = bed("bind");
    let _entered = bed.ctx.enter();
    users(&bed);
    login(VIEWER);
    // the conf's model on the local endpoint that names it is the one bound
    let (bound, errors) = call(
        bind_local_model,
        &bed.facade,
        &[("localModelId", "fake:embed"), ("featureId", "embed")],
    );
    assert!(errors.is_empty(), "{errors}");
    assert_eq!(out_text(&bound, "modelId"), "fake-embed");
    // a name no model names gets an LlmModel of its id
    let (bound, errors) = call(
        bind_local_model,
        &bed.facade,
        &[("localModelId", "fake:tts"), ("featureId", "speak")],
    );
    assert!(errors.is_empty(), "{errors}");
    assert_eq!(out_text(&bound, "modelId"), "fake:tts");
    assert_eq!(
        llm_model(&bed.facade, "fake:tts"),
        Some(("local".to_string(), "fake:tts".to_string()))
    );
    let binding = |feature: &str| {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        bed.facade
            .find("moqui.llm.LlmFeatureBinding")
            .unwrap()
            .eq("featureId", Value::string(feature))
            .use_cache(false)
            .disable_authz()
            .one()
            .unwrap()
            .and_then(|row| crate::text_of(&row, "modelId"))
    };
    assert_eq!(binding("embed").as_deref(), Some("fake-embed"));
    assert_eq!(binding("speak").as_deref(), Some("fake:tts"));
    let (_, refused) = call(
        bind_local_model,
        &bed.facade,
        &[("localModelId", "fake:embed"), ("featureId", "no spaces")],
    );
    assert!(refused.contains("not a feature id"), "{refused}");
    // a name that is neither a catalog model, one added from disk, nor the fake engine's
    let (_, refused) = call(
        bind_local_model,
        &bed.facade,
        &[("localModelId", "not-a-model"), ("featureId", "embed")],
    );
    assert!(
        refused.contains("in no model catalog and was not added from disk"),
        "{refused}"
    );

    // Try it: the answer, and the speed kept per model and device
    let (tried, errors) = call(
        try_local_model,
        &bed.facade,
        &[("localModelId", "fake:embed"), ("text", "first text\nsecond text")],
    );
    assert!(errors.is_empty(), "{errors}");
    assert_eq!(out_text(&tried, "dims"), "8");
    assert!(out_text(&tried, "summary").starts_with("Embedded 2 texts"), "{tried:?}");
    let speeds = rows::speeds(&bed.facade).unwrap();
    assert_eq!(speeds.len(), 1, "{speeds:?}");
    assert_eq!(
        (
            speeds[0].id.as_str(),
            speeds[0].device.as_str(),
            speeds[0].unit.as_str()
        ),
        ("fake:embed", "fake", "texts/s")
    );
    assert!(speeds[0].rate > 0.0);

    // settings: a value that does not read refuses the change; a fake model is no model to keep settings of
    let (_, refused) = call(
        store_local_model_settings,
        &bed.facade,
        &[("localModelId", "fake:embed"), ("dtype", "f8")],
    );
    assert!(refused.contains("in no model catalog"), "{refused}");
}

#[test]
fn try_answers_each_mode_on_the_fake_engine() {
    let within = Call::within(Duration::from_secs(20));
    let input = |text: &str| TryInput {
        text: text.to_string(),
        ..TryInput::default()
    };
    let classified = try_model(
        &FakeEngine,
        &ModelConf::new("c", "local", "fake:classify"),
        "classify",
        &TryInput {
            text: "A billing question".to_string(),
            labels: vec!["billing".to_string(), "support".to_string()],
            audio: None,
        },
        &within,
    )
    .unwrap();
    assert_eq!(classified.label.as_deref(), Some("billing"));
    assert_eq!(classified.unit, "texts/s");

    let spoken = try_model(
        &FakeEngine,
        &ModelConf::new("t", "local", "fake:tts"),
        "tts",
        &input("Hello"),
        &within,
    )
    .unwrap();
    let wav_bytes = spoken.wav.clone().unwrap();
    assert_eq!(&wav_bytes[..4], b"RIFF");
    assert!(
        spoken.audio_seconds.unwrap() > 0.2 && spoken.unit == "x real time",
        "{spoken:?}"
    );

    let heard = try_model(
        &FakeEngine,
        &ModelConf::new("s", "local", "fake:stt"),
        "stt",
        &TryInput {
            audio: Some(wav(&vec![0.0; 16_000], 16_000)),
            ..TryInput::default()
        },
        &within,
    )
    .unwrap();
    assert!(heard.transcript.unwrap().starts_with("Fake transcript"));
    assert!((heard.audio_seconds.unwrap() - 1.0).abs() < 0.01);

    let chat = try_model(
        &FakeEngine,
        &ModelConf::new("x", "local", "fake:chat"),
        "chat",
        &input("Hi"),
        &within,
    )
    .unwrap();
    assert_eq!(chat.reply.as_deref(), Some("Fake local reply to: Hi"));
    assert_eq!(chat.unit, "tokens/s");
    assert!(chat.rate > 0.0 && chat.first_token_ms.is_some(), "{chat:?}");
    assert!(
        chat.summary.contains("tokens/s") && chat.summary.ends_with("Fake local reply to: Hi"),
        "{}",
        chat.summary
    );
    let empty = try_model(
        &FakeEngine,
        &ModelConf::new("e", "local", "fake:embed"),
        "embed",
        &input(" "),
        &within,
    )
    .unwrap_err();
    assert_eq!(empty.code(), "invalid");
}

#[test]
fn a_try_file_is_named_by_a_hash_of_its_user() {
    let (dotted, underscored) = (try_file_path("a.b", "wav"), try_file_path("a_b", "wav"));
    assert_ne!(dotted, underscored);
    assert!(dotted.starts_with("tmp/ml-try/") && dotted.ends_with(".wav") && dotted.len() == "tmp/ml-try/".len() + 36);
}

#[cfg(feature = "ml")]
#[test]
fn remove_takes_only_files_no_other_model_uses_and_nothing_still_referred_to() {
    let bed = bed("remove");
    let _entered = bed.ctx.enter();
    users(&bed);
    login(ADMIN);
    let script = "component://framework/ml/qwen3_embed.js";
    let model_at = |dir: &str| {
        let path = bed.dir.join(dir);
        write(&path.join("model.safetensors"), &tiny_safetensors());
        path.display().to_string()
    };
    let add = |id: &str, location: &str| {
        let (_, errors) = call(
            add_local_model,
            &bed.facade,
            &[
                ("localModelId", id),
                ("location", location),
                ("mode", "embed"),
                ("scriptLocation", script),
            ],
        );
        assert!(errors.is_empty(), "{id}: {errors}");
    };
    let remove = |id: &str| call(remove_local_model, &bed.facade, &[("localModelId", id)]);

    // a weight file linked in from elsewhere is not a weight file of the model
    #[cfg(unix)]
    {
        write(&bed.dir.join("outside/w.safetensors"), &tiny_safetensors());
        std::fs::create_dir_all(bed.dir.join("roots/linkedw")).unwrap();
        std::os::unix::fs::symlink(
            bed.dir.join("outside/w.safetensors"),
            bed.dir.join("roots/linkedw/model.safetensors"),
        )
        .unwrap();
        let (_, refused) = call(
            add_local_model,
            &bed.facade,
            &[
                ("localModelId", "linkedw"),
                ("location", &bed.dir.join("roots/linkedw").display().to_string()),
                ("mode", "embed"),
                ("scriptLocation", script),
            ],
        );
        assert!(refused.contains("no safetensors or GGUF file here"), "{refused}");
    }

    // a directory of the store's own goes with the model, with its model's capability rows
    let own = model_at("models/own");
    add("own", &own);
    row(
        &bed.facade,
        "moqui.llm.LlmModelCapability",
        &[("modelId", "own"), ("capability", "tools"), ("verdict", "no")],
    );
    let (removed, errors) = remove("own");
    assert!(errors.is_empty(), "{errors}");
    assert!(
        out_text(&removed, "removedText").contains("and its files"),
        "{removed:?}"
    );
    assert!(!bed.dir.join("models/own").exists());
    assert!(llm_model(&bed.facade, "own").is_none());
    let capabilities = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        bed.facade
            .find("moqui.llm.LlmModelCapability")
            .unwrap()
            .eq("modelId", Value::string("own"))
            .disable_authz()
            .count()
            .unwrap()
    };
    assert_eq!(capabilities, 0);

    // a directory two models use is not taken by either's removal
    let shared = model_at("models/shared");
    add("share-a", &shared);
    add("share-b", &shared);
    let (_, refused) = remove("share-a");
    assert!(
        refused.contains("share-b added from disk is in the directory of share-a"),
        "{refused}"
    );
    assert!(local_model(&bed.facade, "share-a").is_some() && bed.dir.join("models/shared").is_dir());

    // a catalog model's directory: the catalog model cannot be removed from under it, and its own removal leaves it
    let catalog_dir = model_at("models/qwen3-embedding-0.6b");
    add("on-catalog", &catalog_dir);
    let (_, refused) = remove("qwen3-embedding-0.6b");
    assert!(
        refused.contains("on-catalog added from disk is in the directory of qwen3-embedding-0.6b"),
        "{refused}"
    );
    let (removed, errors) = remove("on-catalog");
    assert!(errors.is_empty(), "{errors}");
    assert!(
        out_text(&removed, "removedText").contains("left where they are"),
        "{removed:?}"
    );
    assert!(bed.dir.join("models/qwen3-embedding-0.6b/model.safetensors").is_file());

    // a model a binding falls back to, or a gateway alias calls, stays
    add("ref-a", &model_at("roots/ref-a"));
    add("ref-b", &model_at("roots/ref-b"));
    row(
        &bed.facade,
        "moqui.llm.LlmFeatureBinding",
        &[
            ("featureId", "classify"),
            ("modelId", "fake-embed"),
            ("fallbackModelId", "ref-a"),
        ],
    );
    row(
        &bed.facade,
        "moqui.llm.LlmModelAlias",
        &[("alias", "my-alias"), ("modelId", "ref-b")],
    );
    let (_, refused) = remove("ref-a");
    assert!(refused.contains("feature classify (as its fallback)"), "{refused}");
    let (_, refused) = remove("ref-b");
    assert!(refused.contains("gateway alias my-alias"), "{refused}");
    assert!(local_model(&bed.facade, "ref-a").is_some() && local_model(&bed.facade, "ref-b").is_some());

    // a catalog variant's files go, saying what still uses it: a binding of its family opens another variant
    write(&bed.dir.join("models/qwen3-asr-0.6b/config.json"), b"{}");
    row(
        &bed.facade,
        "moqui.llm.LlmModel",
        &[
            ("modelId", "stt-family"),
            ("llmEndpointId", "local"),
            ("providerModel", "qwen3-asr"),
        ],
    );
    row(
        &bed.facade,
        "moqui.llm.LlmFeatureBinding",
        &[("featureId", "transcribe"), ("modelId", "stt-family")],
    );
    let (removed, errors) = remove("qwen3-asr-0.6b");
    assert!(errors.is_empty(), "{errors}");
    let text = out_text(&removed, "removedText");
    assert!(
        text.contains("feature transcribe uses its family qwen3-asr, which opens another of its variants"),
        "{text}"
    );
    assert!(!bed.dir.join("models/qwen3-asr-0.6b").exists());
}

/// A model's device is any name `ml@device` takes, with its ordinal.
#[test]
fn a_models_device_is_any_name_ml_device_takes() {
    for device in [
        "cpu", "metal", "metal:1", "cuda", "cuda:1", "vulkan", "vulkan:1", "auto",
    ] {
        assert!(valid_device(device), "{device}");
    }
    for device in ["", "opencl", "vulkan:x", "cuda:-1", "rocm:0", "burn-cpu"] {
        assert!(!valid_device(device), "{device}");
    }
}

/// The Built-in page says what a loaded model holds on each GPU, and what it moved to RAM, for which model and at what
/// cost; before a reply since, that it costs.
#[cfg(feature = "ml")]
#[test]
fn the_page_says_what_a_model_holds_and_moved() {
    use super::engine_side::{aside_text, held_text, sessions_on};
    use moqui_ml_meta::device::DeviceKind;
    use moqui_ml_proto::types::{Aside, GpuHeld, LoadedModel};
    let gib = 1u64 << 30;
    let on = |device: &str, bytes: u64| GpuHeld {
        device: device.to_string(),
        bytes,
        ..GpuHeld::default()
    };
    let mut model = LoadedModel {
        id: "qwen4".to_string(),
        mode: moqui_ml_meta::catalog::Mode::Chat,
        busy: 0,
        idle: 1,
        bytes: 17 * gib,
        gpus: vec![on("cuda:0", 14 * gib), on("cuda:1", 2 * gib)],
        aside: None,
    };
    assert_eq!(held_text(&model), "17.0 GiB: 14.0 GiB on cuda:0, 2.0 GiB on cuda:1");
    model.gpus.remove(0);
    let (auto, cuda) = (DeviceKind::Auto, DeviceKind::Cuda(0));
    assert_eq!(
        sessions_on(cuda, auto, Some(&model)),
        "cuda:1",
        "the one it took, not the one it was tried on"
    );
    assert_eq!(sessions_on(cuda, auto, None), "a GPU");
    assert_eq!(sessions_on(cuda, cuda, None), "cuda:0");
    assert_eq!(sessions_on(DeviceKind::Cpu, auto, Some(&model)), "cpu");
    model.gpus.clear();
    assert_eq!(held_text(&model), "17.0 GiB");
    let mut aside = Aside {
        layers: 12,
        of: 40,
        rate: Some(56),
        rate_before: Some(126),
        model: Some("qwen3-tts-0.6b".to_string()),
    };
    assert_eq!(
        aside_text(&aside),
        "The experts of 12 of its 40 layers are in RAM to make room for qwen3-tts-0.6b: 56 tokens a second, 126 before"
    );
    (aside.model, aside.rate) = (None, None);
    assert_eq!(
        aside_text(&aside),
        "The experts of 12 of its 40 layers are in RAM for want of room on its GPU: its replies are slower for it"
    );
}

#[test]
fn nemochonk_try_hides_reasoning_even_when_truncated() {
    assert_eq!(nemochonk_answer("[THINK]private[/THINK]42"), "42");
    assert!(!nemochonk_answer("[THINK]private").contains("private"));
}

#[test]
fn glimmer_try_hides_reasoning_and_only_shows_the_final_channel() {
    let response = " to=self<|message|>private<|eom|><|start|>assistant to=user<|message|>42<|eot|>";
    assert_eq!(glimmer_answer(response), "42");
    assert!(!glimmer_answer(" to=self<|message|>private").contains("private"));
}

#[test]
fn only_compatible_bindings_and_comfortable_fits_are_suggested() {
    assert!(mode_problem("speak", "chat", true).is_some());
    assert!(mode_problem("transcribe-live", "stt", false).is_none());
    assert!(mode_problem("custom", "embed", false).is_none());
    // a chat model that holds conversations too
    assert!(mode_problem("live", "chat", false).is_some());
    assert!(mode_problem("live", "chat", true).is_none() && mode_problem("live", "live", true).is_none());
    let note = comparison_note(&[("heavy", 3, true), ("medium", 2, true), ("small", 1, false)]);
    assert!(note.contains("choose medium"), "{note}");
}
