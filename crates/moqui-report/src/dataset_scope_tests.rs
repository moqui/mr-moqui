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
