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

use super::{note_refusal, Refusal};

/// SEC-TLS-17: a refused ingest key counts as a failed sign-in of its client, so a flood of made-up keys bans it as
/// wrong passwords do; no key, a busy receiver, load shedding and a rate limit do not count.
#[test]
fn a_refused_ingest_key_is_a_failed_sign_in_of_its_client() {
    let guard = crate::guard::tests::guard(
        r#"<web-protection enabled="true">
                <ban name="auth-failure" events="auth-failure" threshold="3" window-seconds="600" duration-seconds="900"/>
            </web-protection>"#,
        "",
    );
    let client: std::net::IpAddr = "203.0.113.5".parse().unwrap();
    let invalid = Refusal::new(401, "ingest key is invalid");
    for refusal in [
        Refusal::new(401, "an ingest key is required"),
        Refusal::retryable(503, "telemetry receiver is busy", 5),
        Refusal::shed(5),
        Refusal::retryable(429, "ingest key rate limit exceeded", 5),
    ] {
        let given = refusal.message != "an ingest key is required";
        for _ in 0..5 {
            note_refusal(&guard, client, given, &refusal);
        }
    }
    assert!(
        guard.admit(client).is_some(),
        "no key, a busy receiver and a rate limit are not failed sign-ins"
    );
    note_refusal(&guard, client, true, &invalid);
    note_refusal(&guard, client, true, &invalid);
    assert!(guard.admit(client).is_some());
    note_refusal(&guard, client, true, &invalid);
    assert!(guard.admit(client).is_none(), "three refused keys ban the client");
}

/// Vault-Instances §4.8: a record naming a managed instance's `service.instance.id`, on itself or its resource, is
/// taken only under that instance's own ingest key, since Monitor's incidents and its `instance` recovery adapter act
/// on that id; a manager's instance metric is never taken from a sender; any other record passes.
#[test]
fn a_managed_instance_id_is_taken_only_under_its_own_key() {
    use moqui_core::entity::document::Document;
    use moqui_lib::object::Value;
    let document = |pairs: &[(&str, &str)], resource: Option<&str>| {
        let mut document = Document::default();
        for (name, value) in pairs {
            document.insert((*name).to_string(), Value::string(*value));
        }
        if let Some(id) = resource {
            let mut map = Document::default();
            map.insert("service.instance.id".to_string(), Value::string(id));
            document.insert("resource".to_string(), Value::Map(map));
        }
        document
    };
    let managed: std::collections::HashSet<String> = ["app-1".to_string()].into();
    let records = || {
        vec![
            document(
                &[("service.instance.id", "app-1"), ("name", "http.server.duration")],
                None,
            ),
            document(&[("name", "http.server.duration")], Some("app-1")),
            document(
                &[("service.instance.id", "other-9"), ("name", "http.server.duration")],
                None,
            ),
        ]
    };
    // another key: both claims of app-1 refused, the other instance's record taken
    let mut taken = records();
    assert_eq!(
        super::refuse_claims("otel_metrics", &mut taken, &managed, "instance:app-2"),
        2
    );
    assert_eq!(taken.len(), 1);
    let mut taken = records();
    assert_eq!(
        super::refuse_claims("otel_metrics", &mut taken, &managed, "ci-runner"),
        2
    );
    // its own key: all taken
    let mut taken = records();
    assert_eq!(
        super::refuse_claims("otel_metrics", &mut taken, &managed, "instance:app-1"),
        0
    );
    // a manager's instance metric, from any sender, its own instance's key too
    let mut taken = vec![document(&[("name", "moqui.instance.sealed_seconds")], Some("app-1"))];
    assert_eq!(
        super::refuse_claims("otel_metrics", &mut taken, &managed, "instance:app-1"),
        1
    );
    // a span of that name is no metric
    let mut taken = vec![document(&[("name", "moqui.instance.sealed_seconds")], None)];
    assert_eq!(super::refuse_claims("otel_spans", &mut taken, &managed, "x"), 0);
}

/// With no exporter installed (search is not installed) the receiver answers 503 with its reason, rather than 200 for
/// records that would wait in the queue and never be stored; once one is installed it takes them.
#[test]
fn a_receiver_with_no_store_answers_503() {
    use moqui_core::entity::document::Document;
    use moqui_core::telemetry::ingest::Decoded;
    struct Kept;
    impl moqui_core::telemetry::Exporter for Kept {
        fn export(&self, _: &str, documents: Vec<Document>) -> Result<usize, moqui_lib::error::Error> {
            Ok(documents.len())
        }
    }
    let context = moqui_core::context::ExecutionContextFactory::test_context_with_conf(
        "<moqui-conf><telemetry enabled=\"true\"/></moqui-conf>",
    );
    let factory = context.factory();
    let decoded = || {
        Ok(Decoded {
            index: "otel_logs",
            documents: vec![Document::default()],
            rejected: 0,
            baselines: 0,
            message: String::new(),
        })
    };
    let refused = super::enqueue(factory, "test", false, |_| decoded()).unwrap_err();
    assert_eq!(refused.status, 503);
    assert!(
        refused.message.contains("search is not installed"),
        "{}",
        refused.message
    );
    moqui_core::telemetry::for_factory(factory).set_exporter(std::sync::Arc::new(Kept));
    assert!(super::enqueue(factory, "test", false, |_| decoded()).is_ok());
}

/// A key in the active shed set is rejected immediately before taking a concurrency permit or calling the database,
/// returning 503 with `Retry-After` and `X-Moqui-Overload: load-shed`, while other keys continue.
#[test]
fn receiver_sheds_surging_key_before_permit_and_sets_retry_after() {
    let context = moqui_core::context::ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><telemetry enabled="true">
            <receiver enabled="true" shed-mode="enforce" shed-cpu-trip="0.85" shed-cpu-release="0.65" shed-retry-after="7"/>
        </telemetry></moqui-conf>"#,
    );
    let factory = context.factory();
    let shed = super::receiver_shed(factory);
    let hash = super::token_hash("tok_surger");
    shed.remember_hint(hash, "key_surger");
    let now = std::time::Instant::now();
    for _ in 0..100 {
        shed.shedder.check(&"key_surger".to_string(), 4096);
    }
    for _ in 0..5 {
        shed.shedder.check(&"key_steady".to_string(), 256);
    }
    // Sustained high CPU trips the shedder on the biggest/surging key.
    for step in 1..=6 {
        super::tick(factory, now + std::time::Duration::from_secs(step), Some(0.95));
    }
    let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let Err(err) = runtime.block_on(super::authorize(factory, "tok_surger".to_string(), 4096, None)) else {
        panic!("surger should be shed before permit or auth");
    };
    assert_eq!(err.status, 503);
    assert_eq!(err.retry_after, Some(7));
    assert!(err.load_shed);

    let response = super::refused(err);
    assert_eq!(response.status(), axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers().get(axum::http::header::RETRY_AFTER).unwrap(), "7");
    assert_eq!(
        response.headers().get(crate::shed::OVERLOAD_HEADER).unwrap(),
        crate::shed::OVERLOAD_VALUE
    );

    let metrics = super::metrics_values(factory);
    assert!(metrics
        .iter()
        .any(|(name, value)| *name == "receiver_shed" && *value == 1));
    assert!(metrics
        .iter()
        .any(|(name, value)| *name == "receiver_shed_active_actors" && *value == 1));
}
