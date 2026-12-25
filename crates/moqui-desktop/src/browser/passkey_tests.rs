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

//! The passkey requests of the tabs (plans/archive/Autofill-Tools.md §3.13): read one after the other, and one ask at a
//! time for a tab.

use super::*;

fn ask(id: u64, tab: u32) -> Ask {
    Ask {
        id,
        tab,
        context: 1,
        page_id: id,
        create: false,
        origin: "https://shop.example".to_string(),
        frame: "top".to_string(),
        loader: "L1".to_string(),
        rp_id: "shop.example".to_string(),
        challenge: "abc".to_string(),
        user: None,
        allow: Vec::new(),
    }
}

#[test]
fn a_tab_s_requests_are_read_in_turn_by_one_thread_and_a_later_one_starts_it_again() {
    let reading = Mutex::default();
    assert!(queue(&reading, 1, 10, "first"), "a thread reads the tab's");
    assert!(!queue(&reading, 1, 11, "second"), "the same one");
    assert!(queue(&reading, 2, 20, "another tab's"));
    for at in 0..50 {
        assert!(!queue(&reading, 1, 12, &at.to_string()));
    }
    assert_eq!(next_request(&reading, 1), Some((10, "first".to_string())));
    assert_eq!(next_request(&reading, 1), Some((11, "second".to_string())));
    let mut rest = 0;
    while next_request(&reading, 1).is_some() {
        rest += 1;
    }
    assert_eq!(rest, REQUESTS_WAITING - 2, "what is no request is not answered");
    // one too many keeps its number, to be refused in turn
    assert!(queue(&reading, 1, 14, r#"{"id":1}"#));
    for id in 2..200 {
        assert!(!queue(&reading, 1, 14, &format!(r#"{{"id":{id},"kind":"get"}}"#)));
    }
    let all: Vec<Value> = std::iter::from_fn(|| next_request(&reading, 1))
        .map(|(_, text)| serde_json::from_str(&text).unwrap())
        .collect();
    assert_eq!(all.len(), REQUESTS_WAITING + REFUSALS_WAITING);
    let refused = |request: &Value| request[TOO_MANY] == json!(true);
    assert!(!all[..REQUESTS_WAITING].iter().any(refused));
    assert!(all[REQUESTS_WAITING..].iter().all(refused));
    assert_eq!(all[REQUESTS_WAITING]["id"], json!(REQUESTS_WAITING + 1));
    // read to the end: the page's next request starts a thread, as after an answer or a refusal
    assert!(queue(&reading, 1, 13, "again"));
    assert_eq!(next_request(&reading, 2), Some((20, "another tab's".to_string())));
}

#[test]
fn a_tab_asks_one_thing_at_a_time_its_last() {
    let mut asks = Vec::new();
    assert!(put_ask(&mut asks, ask(1, 1)).is_empty());
    assert!(put_ask(&mut asks, ask(2, 2)).is_empty());
    let before: Vec<u64> = put_ask(&mut asks, ask(3, 1)).iter().map(|ask| ask.id).collect();
    assert_eq!(before, [1]);
    let waiting: Vec<u64> = asks.iter().map(|ask| ask.id).collect();
    assert_eq!(waiting, [2, 3]);
}
