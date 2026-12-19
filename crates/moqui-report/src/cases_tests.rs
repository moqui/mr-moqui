use super::*;

const MINUTE: i64 = 60_000;

fn change(id: &str, from: &str, to: &str, at: i64, user: &str) -> Change {
    Change {
        id: id.into(),
        from: from.into(),
        to: to.into(),
        at,
        user: user.into(),
    }
}

/// An order's flow: Open → Approved → Completed, and Approved → Open back.
fn transitions() -> BTreeSet<(String, String)> {
    [("Open", "Approved"), ("Approved", "Completed"), ("Approved", "Open")]
        .into_iter()
        .map(|(from, to)| (from.to_string(), to.to_string()))
        .collect()
}

#[test]
fn each_change_has_its_wait_loop_flow_and_role() {
    // given out of order: created, approved, sent back, approved again, then Open → Completed, which the flow lacks
    let history = vec![
        change("103", "Approved", "Open", 30 * MINUTE, "carol"),
        change("101", "", "Open", 0, "alice"),
        change("104", "Open", "Approved", 50 * MINUTE, "bob"),
        change("102", "Open", "Approved", 10 * MINUTE, "bob"),
        change("105", "Approved", "Completed", 80 * MINUTE, ""),
        change("106", "Completed", "Open", 90 * MINUTE, "alice"),
        change("107", "Open", "Completed", 95 * MINUTE, "alice"),
    ];
    let role = |user: &str| match user {
        "alice" => "SALES".to_string(),
        "bob" => "MANAGERS".to_string(),
        _ => String::new(),
    };
    let events = case_events(&history, &transitions(), &role);
    let by_id = |id: &str| events.iter().find(|event| event.id == id).unwrap().clone();
    assert_eq!(
        events.iter().map(|event| event.id.as_str()).collect::<Vec<_>>(),
        ["101", "102", "103", "104", "105", "106", "107"]
    );
    let created = by_id("101");
    assert_eq!(
        (created.activity.as_str(), created.start, created.wait_ms),
        ("→Open", None, None)
    );
    assert!(created.allowed && !created.looped, "{created:?}");
    let approved = by_id("102");
    assert_eq!(approved.activity, "Open→Approved");
    assert_eq!((approved.start, approved.wait_ms), (Some(0), Some(10 * MINUTE)));
    assert!(approved.allowed && !approved.looped, "{approved:?}");
    assert_eq!(approved.actor_role, "MANAGERS");
    // sent back to Open: allowed, and a loop (the case was Open before)
    let back = by_id("103");
    assert!(back.allowed && back.looped, "{back:?}");
    assert_eq!(back.wait_ms, Some(20 * MINUTE));
    assert_eq!(back.actor_role, "", "a user with no group has no role");
    assert!(by_id("104").looped, "approved again");
    let completed = by_id("105");
    assert!(completed.allowed && !completed.looped, "{completed:?}");
    assert_eq!(completed.actor_role, "", "a change with no user has no role");
    // Completed → Open is in no flow, and neither is Open → Completed
    let reopened = by_id("106");
    assert!(!reopened.allowed && reopened.looped, "{reopened:?}");
    let illegal = by_id("107");
    assert!(!illegal.allowed && illegal.looped, "{illegal:?}");
    assert_eq!(illegal.wait_ms, Some(5 * MINUTE));
    // the actor's role, never the user
    assert!(events
        .iter()
        .all(|event| !["alice", "bob", "carol"].contains(&event.actor_role.as_str())));
}

#[test]
fn the_dataset_reads_only_its_entities_and_only_when_on() {
    let conf = |enabled: &str| {
        format!(
            r#"<moqui-conf><telemetry><cases enabled="{enabled}"><case entity="mantle.order.OrderHeader" key="orderId"/>
            <case entity="mantle.account.invoice.Invoice" key="invoiceId"/></cases></telemetry></moqui-conf>"#
        )
    };
    assert_eq!(case_entities(&conf("false")), None);
    assert_eq!(case_entities("<moqui-conf><telemetry/></moqui-conf>"), None);
    assert_eq!(
        case_entities(&conf("true")),
        Some(
            ["mantle.account.invoice.Invoice", "mantle.order.OrderHeader"]
                .into_iter()
                .map(String::from)
                .collect()
        )
    );
}
