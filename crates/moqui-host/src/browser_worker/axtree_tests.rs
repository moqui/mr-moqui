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

use serde_json::json;

use super::{render, Kept};

fn fixture() -> serde_json::Value {
    serde_json::from_str(include_str!("testdata/axtree_form.json")).unwrap()
}

#[test]
fn a_tree_reads_as_elements_with_refs_and_text_with_containers_lifted() {
    let read = render(
        &fixture(),
        "https://moqui.example.com/qapps/orders",
        "Orders",
        12_000,
        None,
    );
    assert_eq!(
        read.text,
        "url: https://moqui.example.com/qapps/orders\ntitle: Orders\n\
         [e8] heading \"Find Orders\" level=1\n\
         [e12] textbox \"Region\" value=\"west\" focused\n\
         [e14] checkbox \"Open only\" checked\n\
         [e16] button \"Find \\\"now\\\"\" collapsed\n\
         [e19] link \"Order 1001\"\n\
         text \"Total 42 items\"\n\
         [e22] textbox \"Password\" disabled\n"
    );
    let mut refs: Vec<i64> = read.refs.into_iter().collect();
    refs.sort_unstable();
    assert_eq!(refs, [8, 12, 14, 16, 19, 22]);
}

#[test]
fn a_read_over_its_budget_is_cut_and_shows_only_the_refs_it_kept() {
    let read = render(
        &fixture(),
        "https://moqui.example.com/qapps/orders",
        "Orders",
        140,
        None,
    );
    assert!(
        read.text
            .ends_with("…cut (5 more lines; use find or scroll, then read again)\n"),
        "{}",
        read.text
    );
    assert!(read.text.contains("[e8] heading"));
    assert!(!read.text.contains("e19"));
    assert!(read.refs.contains(&8));
    assert!(!read.refs.contains(&19));
}

/// A row whose second cell is kept from agents, a field for a password, and a field whose label is kept.
#[test]
fn what_is_marked_in_the_page_is_not_in_a_read_nor_in_the_names_made_of_it() {
    // (node, its parent, its attributes), each node's id 100 more than its place
    type Node = (&'static str, i64, &'static [(&'static str, &'static str)]);
    let dom: [Node; 15] = [
        ("#document", -1, &[]),
        ("TR", 0, &[]),
        ("TD", 1, &[]),
        ("#text", 2, &[]),
        ("TD", 1, &[("data-picture-kept", "0")]),
        ("#text", 4, &[]),
        ("LABEL", 0, &[("data-picture-kept", "1")]),
        ("INPUT", 6, &[]),
        ("LABEL", 0, &[("for", "note"), ("data-picture-kept", "0")]),
        ("INPUT", 0, &[("id", "note")]),
        ("SECTION", 0, &[("aria-label", "Orders")]),
        ("B", 10, &[("data-picture-kept", "0")]),
        ("DETAILS", 0, &[]),
        ("P", 12, &[]),
        ("P", 12, &[("data-picture-kept", "0")]),
    ];
    let mut strings: Vec<String> = Vec::new();
    let mut string = |text: &str| {
        strings.push(text.to_string());
        strings.len() - 1
    };
    let names: Vec<usize> = dom.iter().map(|(name, ..)| string(name)).collect();
    let attributes: Vec<Vec<usize>> = dom
        .iter()
        .map(|(_, _, pairs)| {
            pairs
                .iter()
                .flat_map(|(name, value)| [string(name), string(value)])
                .collect()
        })
        .collect();
    let snapshot = json!({ "strings": strings, "documents": [{ "nodes": {
        "parentIndex": dom.iter().map(|(_, parent, _)| *parent).collect::<Vec<_>>(),
        "backendNodeId": (100..100 + dom.len()).collect::<Vec<_>>(), "nodeName": names, "attributes": attributes,
    } }] });
    let why = vec!["field ssn, kept from AI".to_string(), "a secret field".to_string()];
    let kept = Kept::of(&snapshot, why).unwrap();
    let node = |id: i64, role: &str, name: &str, children: &[i64]| {
        json!({ "nodeId": id.to_string(), "backendDOMNodeId": id, "role": { "value": role }, "name": { "value": name },
            "childIds": children.iter().map(ToString::to_string).collect::<Vec<_>>() })
    };
    let mut nodes = vec![
        node(100, "RootWebArea", "", &[101, 106, 108, 109, 110, 112, 900]),
        node(101, "row", "Ann 123-45", &[102, 104]),
        node(102, "cell", "Ann", &[103]),
        node(103, "StaticText", "Ann", &[]),
        node(104, "cell", "123-45", &[105]),
        node(105, "StaticText", "123-45", &[]),
        node(106, "LabelText", "", &[107]),
        node(107, "textbox", "Password", &[]),
        node(108, "LabelText", "", &[]),
        node(109, "textbox", "Of 123-45", &[901]),
        // a part of the field that no copy of the page has
        node(901, "StaticText", "123-45", &[]),
        node(110, "region", "Orders", &[111]),
        node(111, "StaticText", "123-45", &[]),
        node(112, "group", "", &[902]),
        // the browser's own part of an open panel, with what the page put in it
        node(902, "generic", "", &[113, 114]),
        node(113, "StaticText", "Total 41", &[]),
        node(114, "StaticText", "123-45", &[]),
        // it came and went while the page was read
        node(900, "StaticText", "123-45", &[]),
    ];
    for node in nodes.iter_mut().skip(1) {
        node["parentId"] = json!("100");
    }
    nodes[7]["value"] = json!({ "value": "hunter2" });
    let read = render(&json!({ "nodes": nodes }), "u", "t", 12_000, Some(&kept));
    assert_eq!(
        read.text,
        "url: u\ntitle: t\n\
         [e101] row\n  \
         [e102] cell \"Ann\"\n  \
         [kept from agents: field ssn, kept from AI]\n\
         [e107] textbox \"Password\" (a secret field)\n\
         [kept from agents: field ssn, kept from AI]\n\
         [e109] textbox\n\
         [e110] region \"Orders\"\n  \
         [kept from agents: field ssn, kept from AI]\n\
         [e112] group\n  \
         text \"Total 41\"\n  \
         [kept from agents: field ssn, kept from AI]\n\
         [kept from agents: a part of the page that changed while it was read]\n"
    );
    assert!(!read.refs.contains(&104) && read.refs.contains(&102), "{:?}", read.refs);
}
