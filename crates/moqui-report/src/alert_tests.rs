/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
//! Alert state, validation and contact rules, kept in `alert::tests`.
use super::*;
#[test]
fn timers_and_unknown_health() {
    let mut i = Instance::default();
    assert!(i.evaluate(Observation::Breaching, 100, 20, 30));
    assert_eq!(i.state, State::Pending);
    i.evaluate(Observation::Breaching, 119, 20, 30);
    assert_eq!(i.state, State::Pending);
    i.evaluate(Observation::Breaching, 120, 20, 30);
    assert_eq!(i.state, State::Firing);
    i.evaluate(Observation::NoData, 130, 20, 30);
    assert_eq!(i.state, State::NoData);
    i.evaluate(Observation::Healthy, 140, 20, 30);
    assert_eq!(i.state, State::Recovering);
    i.evaluate(Observation::Healthy, 169, 20, 30);
    assert_eq!(i.state, State::Recovering);
    i.evaluate(Observation::Healthy, 170, 20, 30);
    assert_eq!(i.state, State::Normal);
}
#[test]
fn error_is_not_normal_and_stale_samples_do_not_change_state() {
    let mut i = Instance::default();
    i.evaluate(Observation::Error, 100, 0, 0);
    i.evaluate(Observation::Healthy, 99, 0, 0);
    assert_eq!(i.state, State::Error);
    assert!(matches!(
        Condition::Above(1.0).observe(Some(f64::NAN)),
        Observation::NoData
    ));
}
#[test]
fn alert_instances_keep_only_approved_record_dimensions() {
    let result = json!({"frames":[{"fields":[{"name":"total","type":"number","values":[9]},{"name":"productId","type":"string","values":["P100"]},{"name":"body","type":"string","values":["private invoice text"]}]}]});
    let instances = series(
        &result,
        &json!({"field":"total"}),
        &BTreeSet::from(["productId".into()]),
    )
    .unwrap();
    let (labels, value) = instances.values().next().unwrap();
    assert_eq!(labels["productId"], "P100");
    assert!(labels.get("body").is_none());
    assert!(!labels.to_string().contains("private invoice text"));
    assert_eq!(*value, Some(9.0));
}
#[test]
fn conditions_need_a_known_type_and_ordered_bounds() {
    for good in [
        json!({}),
        json!({"condition":{"type":"above","threshold":10,"recoveryThreshold":7}}),
        json!({"condition":{"type":"below"}}),
        json!({"condition":{"type":"within","min":1,"max":1}}),
        json!({"condition":{"type":"outside","min":-5,"max":5},"pruneAfterMissing":3}),
    ] {
        assert!(validate_condition(&good).is_ok(), "{good}");
    }
    for bad in [
        json!({"condition":{"type":"abvoe","threshold":10}}),
        json!({"condition":{"type":"above","threshold":"ten"}}),
        json!({"condition":{"type":"within","min":5,"max":1}}),
        json!({"condition":{"type":"outside","min":1}}),
        json!({"condition":5}),
        json!({"condition":{"type":"above"},"pruneAfterMissing":0}),
    ] {
        assert!(validate_condition(&bad).is_err(), "{bad}");
    }
}
#[test]
fn document_queries_cannot_be_alert_sources() {
    let ec = moqui_core::context::ExecutionContextFactory::test_context();
    assert!(approved_labels(
        &ec,
        &json!({"query":{"queries":[{"mode":"documents","datasetId":"otel_logs"}]}})
    )
    .is_err());
}
#[test]
fn shared_contacts_use_property_names_and_never_literal_credentials() {
    let mut legacy = json!({"contactPoints":[{"type":"webhook","url":"https://example.test/alerts","headers":{"Authorization":"Bearer private-fixture-token"}}]});
    assert!(validate_contacts(&legacy).is_err());
    redact_contact_credentials(&mut legacy);
    assert!(!legacy.to_string().contains("private-fixture-token"));
    assert!(validate_contacts(&json!({"contactPoints":[{"type":"webhook","urlProperty":"MONITOR_WEBHOOK_ALERT_URL","headerProperties":{"Authorization":"MONITOR_WEBHOOK_ALERT_AUTH"}}]})).is_ok());
    assert!(validate_contacts(
        &json!({"contactPoints":[{"type":"webhook","url":"https://user:password@example.test/alerts"}]})
    )
    .is_err());
}
/// SEC-TLS-238: a webhook that sends credential headers goes over https, by its own URL or a property's; one that sends none
/// may use plain http.
#[test]
fn a_webhook_with_headers_goes_over_https() {
    let headers = json!({"Authorization":"MONITOR_WEBHOOK_SPEC_AUTH"});
    let save =
        |contact: Json| validate_contacts(&json!({"contactPoints":[contact]})).map_err(|error| error.to_string());
    let https = "https://example.test/alerts";
    let plain = "http://example.test/alerts";
    assert_eq!(
        save(json!({"type":"webhook","url":https,"headerProperties":headers})),
        Ok(())
    );
    assert_eq!(save(json!({"type":"webhook","url":plain})), Ok(()));
    assert_eq!(
        save(json!({"type":"webhook","url":plain,"headerProperties":{}})),
        Ok(())
    );
    let refused = save(json!({"type":"webhook","url":plain,"headerProperties":headers})).unwrap_err();
    assert!(refused.contains("needs an https URL"), "{refused}");

    let property = "monitor.webhook.spec.url";
    let by_property = json!({"type":"webhook","urlProperty":property,"headerProperties":headers});
    moqui_lib::env::set_property(property, https);
    assert_eq!(webhook_url(&by_property).unwrap(), https);
    moqui_lib::env::set_property(property, plain);
    assert!(webhook_url(&by_property)
        .unwrap_err()
        .to_string()
        .contains("needs an https URL"));
    assert_eq!(
        webhook_url(&json!({"type":"webhook","urlProperty":property})).unwrap(),
        plain
    );
}
#[test]
fn shared_items_validate_like_rule_items() {
    for (kind, good) in [
        ("contactPoint", json!({"type":"notification","topic":"ReportAlert"})),
        (
            "contactPoint",
            json!({"type":"webhook","urlProperty":"MONITOR_WEBHOOK_OPS_URL"}),
        ),
        (
            "silence",
            json!({"from":"2026-10-26T00:00:00Z","thru":"2026-10-27T00:00:00Z","matchers":{"team":"ops"}}),
        ),
        ("silence", json!({"from":"now","thru":"now+2h"})),
        ("muteTiming", json!({"weekdays":[5,6],"start":"18:00","end":"24:00"})),
        ("muteTiming", json!({"start":"22:00","end":"06:00"})),
    ] {
        assert!(validate_shared(kind, &good).is_ok(), "{kind} {good}");
    }
    for (kind, bad) in [
        ("contactPoint", json!({"type":"pager"})),
        (
            "contactPoint",
            json!({"type":"webhook","url":"https://example.test/a","headers":{"Authorization":"x"}}),
        ),
        ("contactPoint", json!("ops")),
        (
            "silence",
            json!({"from":"2026-10-27T00:00:00Z","thru":"2026-10-26T00:00:00Z"}),
        ),
        ("silence", json!({"from":"2026-10-26T00:00:00Z"})),
        ("silence", json!({"from":"now","thru":"now+1h","matchers":["team"]})),
        ("muteTiming", json!({"weekdays":[]})),
        ("muteTiming", json!({"weekdays":[7]})),
        ("muteTiming", json!({"start":"24:00"})),
        ("muteTiming", json!({"end":"24:01"})),
        ("muteTiming", json!({"start":"9:00"})),
    ] {
        assert!(validate_shared(kind, &bad).is_err(), "{kind} {bad}");
    }
}
#[test]
fn shared_contact_points_hide_credentials_from_other_viewers() {
    let mut body = json!({"type":"webhook","url":"https://example.test/a","headers":{"Authorization":"Bearer fixture"},"headerProperties":{"Authorization":"MONITOR_WEBHOOK_A"}});
    redact_definition_credentials(&json!("contactPoint"), &mut body);
    assert!(!body.to_string().contains("Bearer fixture"));
    assert_eq!(body["credentialHeadersOmitted"], true);
    assert_eq!(body["headerProperties"]["Authorization"], "MONITOR_WEBHOOK_A");
}
#[test]
fn shared_items_join_the_rule_body_for_muting() {
    let monday_noon = "2026-10-26T12:00:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_millisecond();
    let labels = json!({"team":"ops"});
    let mut body = json!({});
    assert!(!muted(&body, &labels, monday_noon));
    body["silences"] = json!([{"from":"2026-10-26T11:00:00Z","thru":"2026-10-26T13:00:00Z","matchers":{"team":"ops"}}]);
    assert!(muted(&body, &labels, monday_noon));
    assert!(!muted(&body, &json!({"team":"sales"}), monday_noon));
}

#[test]
fn notification_titles_distinguish_mixed_and_unknown_health() {
    for (states, title, tone) in [
        (json!(["Pending"]), "Pending — Latency", "warning"),
        (json!(["Recovering"]), "Recovering — Latency", "warning"),
        (json!(["NoData"]), "No data — Latency", "warning"),
        (json!(["Error"]), "Error — Latency", "danger"),
        (
            json!(["Normal", "Firing", "Firing"]),
            "Firing, Normal — Latency",
            "danger",
        ),
        (json!(["Normal", "NoData"]), "No data, Normal — Latency", "warning"),
        // by severity, not by name
        (
            json!(["Recovering", "Pending", "Error", "NoData"]),
            "Error, No data, Pending, Recovering — Latency",
            "danger",
        ),
        (
            json!(["Normal", "Recovering"]),
            "Recovering, Normal — Latency",
            "warning",
        ),
        (json!(["Normal", null]), "Normal, Unknown — Latency", "warning"),
        (json!(["Normal", "FutureState"]), "Normal, Unknown — Latency", "warning"),
    ] {
        let events: Vec<Json> = states
            .as_array()
            .unwrap()
            .iter()
            .map(|state| json!({"state":state}))
            .collect();
        let payload = json!({"title":"Latency","events":events});
        assert_eq!(
            notification_presentation(&payload),
            (title.to_string(), tone),
            "{states}"
        );
    }
    // The shared sender's recovery-action notifications have no alert events and retain their existing presentation.
    let recovery = json!({"title":"Approval needed: incident","incidentId":"incident-1","status":"IstaOpen"});
    assert_eq!(
        notification_presentation(&recovery),
        ("Approval needed: incident".into(), "warning")
    );
    assert_eq!(
        notification_presentation(&json!({"title":"Empty","events":[]})),
        ("Empty".into(), "warning")
    );
}

/// SEC-TLS-106: a notification contact is asked again at each send, as the rule's owner: a topic outside the alert
/// topics or an owner who is not a user stops it; the owner's own notification goes. (Another user named and a group
/// are asked of the owner's grants, which this facade's empty authorization tables do not refuse.)
#[test]
fn a_contact_is_asked_again_at_each_send_as_the_rules_owner() {
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    let ctx = moqui_core::context::ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    {
        let _authz = ctx.disable_authz();
        let mut account = facade.make_value("moqui.security.UserAccount").unwrap();
        account.set("userId", Value::string("ALERT_OWNER"));
        account.set("username", Value::string("alert.owner"));
        account.set("disabled", Value::string("N"));
        account.create(&facade).unwrap();
        for (topic, flag) in [("ReportAlert", "Y"), ("AppAlert", "Y"), ("VoiceAlert", "N")] {
            let mut row = facade.make_value("moqui.security.user.NotificationTopic").unwrap();
            row.set("topic", Value::string(topic));
            row.set("reportAlertTopic", Value::string(flag));
            row.create(&facade).unwrap();
        }
    }
    let refusal = |contact: Json| contact_refusal_as(&ctx, "ALERT_OWNER", &contact);
    // a topic is an alert topic by its registration, an app's as the framework's
    assert_eq!(
        refusal(json!({"type": "notification", "topic": "AppAlert", "userId": "ALERT_OWNER"})),
        None
    );
    assert!(
        refusal(json!({"type": "notification", "topic": "NoSuchTopic", "userId": "ALERT_OWNER"}))
            .is_some_and(|why| why.contains("ALERT_TOPIC_UNAVAILABLE"))
    );
    assert_eq!(refusal(json!({"type": "notification", "userId": "ALERT_OWNER"})), None);
    assert!(
        refusal(json!({"type": "notification", "topic": "VoiceAlert", "userId": "ALERT_OWNER"}))
            .is_some_and(|why| why.contains("ALERT_TOPIC_UNAVAILABLE"))
    );
    assert!(contact_refusal_as(&ctx, "NO_SUCH_OWNER", &json!({"type": "notification"})).is_some());
    assert_eq!(
        refusal(json!({"type": "webhook", "url": "https://example.test/hook"})),
        None
    );
}

/// A notification group is sent at least once: a claim (`sendingSince`, on the wall clock) is committed before the
/// send and cleared after it, with `lastSent`. A fresh claim is another evaluator sending now, so the group is not
/// sent beside it and its row is not written back; a claim older than the send bound was left by one that stopped
/// mid-send, and the group is sent again. An effective time ahead of the wall clock changes neither.
#[test]
fn a_send_claim_left_old_is_sent_again_and_a_fresh_one_is_not() {
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    let ctx = moqui_core::context::ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let mut account = facade.make_value("moqui.security.UserAccount").unwrap();
    account.set("userId", Value::string("ALERT_OWNER"));
    account.set("username", Value::string("alert.owner"));
    account.set("disabled", Value::string("N"));
    account.create(&facade).unwrap();
    let mut topic = facade.make_value("moqui.security.user.NotificationTopic").unwrap();
    topic.set("topic", Value::string(CONTACT_TOPIC));
    topic.set("reportAlertTopic", Value::string("Y"));
    topic.create(&facade).unwrap();

    let definition = json!({"id": "CLAIMED_RULE", "title": "Claimed", "ownerId": "ALERT_OWNER"});
    let body =
        json!({"contactPoints": [{"id": "c", "type": "notification", "userId": "ALERT_OWNER", "groupWaitSeconds": 0}]});
    let events = [json!({"seriesId": "s1", "state": "Firing", "labels": {}})];
    let group = moqui_lib::json::canonical_sha256(&json!({}));
    let hash = moqui_lib::json::canonical_sha256(&json!([{"seriesId": "s1", "state": "Firing"}]));
    // claims are on the wall clock; the evaluation's effective time is a day ahead of it
    let wall = moqui_core::user::now_millis();
    let now = wall + 86_400_000;
    let row = || {
        facade
            .find("moqui.report.AlertNotification")
            .unwrap()
            .eq("definitionId", Value::string("CLAIMED_RULE"))
            .one()
            .unwrap()
            .expect("the group's row")
    };
    let empty = |row: &moqui_core::entity::EntityValue, field: &str| row.get(field).is_none_or(|value| value.is_null());
    // a claim left with nothing sent yet
    let mut claimed = facade.make_value("moqui.report.AlertNotification").unwrap();
    for (field, value) in [
        ("alertNotificationId", Value::string("CLAIMED_1")),
        ("definitionId", Value::string("CLAIMED_RULE")),
        ("contactId", Value::string("c")),
        ("groupId", Value::string(&group)),
        ("stateHash", Value::string(&hash)),
        ("firstPendingDate", stamp(now - 600_000).unwrap()),
        ("leaseExpireDate", stamp(wall - 1_000 + SEND_CLAIM_MS).unwrap()),
    ] {
        claimed.set(field, value);
    }
    claimed.create(&facade).unwrap();
    // fresh on the wall clock, though a day old by the effective time: another evaluator is sending it, and its row is
    // left to that sender, so the rule's state write gets nothing of this group
    let saved = notify(&ctx, &definition, &body, &events, now, None).unwrap();
    let fresh = row();
    assert_eq!(
        millis(fresh.get("lastSentDate")),
        0,
        "a group another evaluator is sending was sent beside it"
    );
    assert_eq!(millis(fresh.get("leaseExpireDate")), wall - 1_000 + SEND_CLAIM_MS);
    assert!(
        saved.is_empty(),
        "a skipped group's row went to the state write: {saved:?}"
    );
    // a new state while it is being sent: only that state's fields go to the state write, never the claim or lastSent
    let resolved = [json!({"seriesId": "s1", "state": "Normal", "labels": {}})];
    let saved = notify(&ctx, &definition, &body, &resolved, now, None).unwrap();
    assert_eq!(saved.len(), 1);
    assert!(
        empty(&saved[0], "leaseExpireDate") && empty(&saved[0], "lastSentDate"),
        "{saved:?}"
    );

    // old on the wall clock: its evaluator stopped mid-send, so it is sent again, and the send clears the claim
    let mut abandoned = row();
    abandoned.set("leaseExpireDate", stamp(wall - 1_000).unwrap());
    abandoned.update(&facade).unwrap();
    notify(&ctx, &definition, &body, &events, now, None).unwrap();
    let sent = row();
    assert_eq!(
        millis(sent.get("lastSentDate")),
        now,
        "an abandoned claim was not sent again"
    );
    assert_eq!(sent.get("lastSentHash").and_then(Value::as_str), Some(hash.as_str()));
    assert!(empty(&sent, "leaseExpireDate"), "{sent:?}");
    assert_eq!(
        sent.get("alertNotificationId").and_then(Value::as_str),
        Some("CLAIMED_1"),
        "the group's row kept its id"
    );
}

#[test]
fn an_alert_rule_lease_outlives_evaluation_time_and_fences_a_stale_worker() {
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    let ctx = moqui_core::context::ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let id = "LEASE_RULE";
    let mut row = facade.make_value(LOCK).unwrap();
    row.set("definitionId", Value::string(id));
    row.create(&facade).unwrap();
    let read = || {
        facade
            .find(LOCK)
            .unwrap()
            .eq("definitionId", Value::string(id))
            .one()
            .unwrap()
            .unwrap()
    };
    let now = moqui_core::cluster::db_now(&facade);
    let later = now + 86_400_000;
    let first = claim(&ctx, &facade, id, now, 1).unwrap().unwrap();
    assert!(claim(&ctx, &facade, id, later, 1).unwrap().is_none());
    let mut row = read();
    assert!(matches!(row.get("leaseExpireDate"), Some(Value::Timestamp(_))));
    assert!(millis(row.get("leaseExpireDate")) > now);
    row.set("leaseExpireDate", stamp(now - 1_000).unwrap());
    row.update(&facade).unwrap();
    let second = claim(&ctx, &facade, id, later, 1).unwrap().unwrap();
    assert!(finish(&ctx, &facade, id, &first, now, None).is_err());
    assert_eq!(claim_token(&read()), Some(second.as_str()));
    finish(&ctx, &facade, id, &second, later, Some(&Outcome::default())).unwrap();
    let row = read();
    assert_eq!(millis(row.get("lastEvaluatedDate")), later);
    assert!(claim_token(&row).is_none());
    assert_eq!(millis(row.get("leaseExpireDate")), 0);
}
