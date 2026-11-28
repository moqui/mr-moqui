use serde_json::json;

use super::*;

/// The same policy is the same text however its parts were made: keys and a list's items in any order; another value
/// or another list is another text.
#[test]
fn a_description_is_canonical() {
    let made = json!({"filter": {"terms": {"orgId": ["B", "A"]}, "all": [{"x": 1}, {"y": 2}]}, "dataset": "orders"});
    let again = json!({"dataset": "orders", "filter": {"all": [{"y": 2}, {"x": 1}], "terms": {"orgId": ["A", "B"]}}});
    assert_eq!(canonical(&made), canonical(&again));
    let other = json!({"dataset": "orders", "filter": {"all": [{"y": 2}, {"x": 1}], "terms": {"orgId": ["A", "C"]}}});
    assert_ne!(canonical(&made), canonical(&other));
    assert_ne!(canonical(&json!({"a": [1, 2]})), canonical(&json!({"a": [[1, 2]]})));
}

/// A dataset scopes its rows to each reader by its definition, whatever the caller: a row-filter service or context
/// filters do (an administrator's every row from the service is still a scoped dataset), a row filter alone does not,
/// `match_all` or a static field, nor does nothing (CG5 review).
#[test]
fn a_dataset_scopes_its_rows_by_a_policy_of_its_reader() {
    for scoped in [
        json!({"rowFilterService": "org.moqui.report.ReportServices.get#UserGroupRowFilter"}),
        json!({"contextFilters": [{"field": "userId", "contextKey": "userId"}]}),
        json!({"rowFilter": {"match_all": {}}, "contextFilters": [{"field": "ownerId", "contextKey": "userId"}]}),
    ] {
        assert!(scopes_rows(&scoped), "{scoped}");
    }
    for unscoped in [
        json!({}),
        json!({"rowFilter": {"match_all": {}}}),
        json!({"rowFilter": {"field": {"name": "statusId", "op": "eq", "value": "Active"}}}),
        json!({"contextFilters": [], "rowFilterService": "  "}),
    ] {
        assert!(!scopes_rows(&unscoped), "{unscoped}");
    }
}
