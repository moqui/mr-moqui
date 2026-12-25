use super::*;

#[test]
fn an_ingest_key_writes_no_business_event_no_release_of_this_server_and_no_marker_of_another_instance() {
    assert!(ingest_refusal(BUSINESS, None, "moqui", None, "ci-runner").is_some());
    assert!(ingest_refusal("release", Some("moqui"), "moqui", None, "ci-runner").is_some());
    assert!(ingest_refusal("release", Some(" moqui "), "moqui", None, "ci-runner").is_some());
    // a sender's own service's release, and the local service's deploy marker, are taken
    assert!(ingest_refusal("release", Some("billing"), "moqui", None, "ci-runner").is_none());
    assert!(ingest_refusal("release", None, "moqui", None, "ci-runner").is_none());
    assert!(ingest_refusal("deploy", Some("moqui"), "moqui", None, "ci-runner").is_none());
    // a marker of a managed instance is its own key's
    let of = |instance, key| ingest_refusal("deploy", Some("moqui"), "moqui", instance, key);
    assert!(of(Some("app-1"), "instance:app-1").is_none());
    assert!(of(Some("app-1"), "instance:app-2").is_some());
    assert!(of(Some("app-1"), "ci-runner").is_some());
    assert!(of(None, "instance:app-2").is_none());
}
