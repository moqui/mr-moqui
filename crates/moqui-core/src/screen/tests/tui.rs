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

//! The `tui` render mode writes one JSON document: an envelope around a root array, and each section is an array.

use std::collections::BTreeMap;

use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use crate::context::ExecutionContextFactory;
use crate::screen::{make_render, RenderOutput};

fn render(label: &str, xml: &str, parameters: BTreeMap<String, Value>) -> RenderOutput {
    let path = std::env::temp_dir().join(format!("moqui-tui-{}-{label}.xml", std::process::id()));
    std::fs::write(&path, xml).unwrap();
    let context = ExecutionContextFactory::test_context();
    let output = make_render(context.factory())
        .root_screen(path.to_string_lossy().into_owned())
        .render_mode("tui")
        .parameters(parameters)
        .render()
        .unwrap_or_else(|err| panic!("{label}: {err}"));
    let _ = std::fs::remove_file(&path);
    output
}

fn document(output: &RenderOutput) -> Json {
    let text = output.body_text();
    serde_json::from_str(&text).unwrap_or_else(|err| panic!("{err}: {text}"))
}

#[test]
fn render_modes_choose_the_last_typed_match_before_fallbacks_and_keep_tui_conversion() {
    let output = render(
        "mode-selection",
        r#"<screen require-authentication="false"><actions><script><![CDATA[
            rows = [{id: 'P&1', name: 'A "quoted" <&> 東京'}, {id: 'P2', name: 'Second'}]
        ]]></script></actions><widgets>
        <render-mode>
            <text type="tui">{"t":"text","text":"first typed"}</text>
            <text type="csv, tui">{"t":"text","text":"last typed"}</text>
            <text>unused fallback</text><text type="any">last unused fallback</text>
        </render-mode>
        <render-mode><text>first fallback</text><text type="any">last fallback</text>
            <text type="qvt">unmatched</text></render-mode>
        <form-list name="Modes" list="rows" skip-form="true" paginate="false">
            <field name="name"><default-field><render-mode>
                <text type="qvt">browser name only</text>
                <text type="tui"><![CDATA[${JSON.stringify([{t:'text', text:name}, {t:'text', text:'Tail ' + id}])}]]></text>
            </render-mode></default-field></field>
            <field name="contact"><default-field><render-mode>
                <text type="tui">{"t":"text","text":"unused cell match"}</text>
                <text type="csv, tui"><![CDATA[${JSON.stringify([
                    {t:'link', id:'', text:name, url:'/contact?partyId=' + encodeURIComponent(id)},
                    {t:'link', id:'repeated', text:'More ' + name, url:'/more?partyId=' + encodeURIComponent(id)}
                ])}]]></text>
            </render-mode></default-field></field>
            <field name="literal"><default-field><render-mode>
                <text type="tui" template="false"><![CDATA[{"t":"text","text":"Literal ${name}"}]]></text>
            </render-mode></default-field></field>
            <field name="browser"><default-field><render-mode>
                <text type="qvt">browser cell only</text>
            </render-mode></default-field></field>
            <field name="nested"><default-field><container style="row no-wrap items-center">
                <render-mode><text type="qvt">browser icon only</text><text type="tui" template="false">[]</text></render-mode>
                <container><link url="/files" url-type="plain" text="${name}" parameter-map="{id:id}"
                        target-window="${id === 'P&amp;1' ? '_blank' : '_self'}"/>
                    <label text="Type ${id}"/></container>
            </container></default-field></field>
            <field name="actions"><conditional-field condition="id === 'P&amp;1'"><container style="row items-center">
                <link url="/approve" url-type="plain" text="Approve ${name}" link-type="hidden-form-link" parameter-map="{id:id}"/>
            </container></conditional-field><default-field><label text="Read only"/></default-field></field>
            <field name="offered"><default-field><section name="RowOffer" condition="id === 'P&amp;1'">
                <actions><script>rowActionLabel = 'Stop ' + id</script></actions>
                <widgets><link url="/stop" url-type="plain" text="${rowActionLabel}" link-type="hidden-form-link" parameter-map="{id:id}"/></widgets>
                <fail-widgets><link url="/offer" url-type="plain" text="${rowActionLabel == null ? 'Offer ' + id : 'LEAK: ' + rowActionLabel}"
                        link-type="hidden-form-link" parameter-map="{id:id}"/></fail-widgets>
            </section></default-field></field>
            <field name="failed"><default-field><section name="RowFailure" condition="id === 'P&amp;1'">
                <actions><script>throw new Error('bounded row failure')</script></actions>
                <widgets><label text="Unreachable"/></widgets><fail-widgets><label text="No failure ${id}"/></fail-widgets>
            </section></default-field></field>
            <field name="after"><default-field><label text="After ${id}"/></default-field></field>
        </form-list>
        </widgets></screen>"#,
        BTreeMap::new(),
    );
    let doc = document(&output);
    let text = doc.to_string();
    assert!(
        nodes(&doc)
            .into_iter()
            .any(|node| node.get("t") == Some(&json!("text")) && node.get("text") == Some(&json!("last typed"))),
        "{doc}"
    );
    assert!(
        nodes(&doc)
            .into_iter()
            .any(|node| node.get("t") == Some(&json!("html")) && json!(node).to_string().contains("last fallback")),
        "{doc}"
    );
    for absent in [
        "first typed",
        "unused fallback",
        "first fallback",
        "unmatched",
        "unused cell match",
        "browser name only",
        "browser cell only",
        "browser icon only",
    ] {
        assert!(!text.contains(absent), "{absent}: {doc}");
    }
    let model = client_model(&output.body_text());
    let list = client_nodes(&model)
        .into_iter()
        .find_map(|node| match node {
            moqui_tui::Node::FormList { list } if list.name == "Modes" => Some(list),
            _ => None,
        })
        .unwrap();
    assert_eq!(list.rows.len(), 2);
    let index = moqui_tui::Index::of([&model]);
    assert_eq!(index.links.len(), 9);
    let mut link_ids = std::collections::BTreeSet::new();
    for (row, name, url, tail) in [
        (
            &list.rows[0],
            "A \"quoted\" <&> 東京",
            "/contact?partyId=P%261",
            "Tail P&1",
        ),
        (&list.rows[1], "Second", "/contact?partyId=P2", "Tail P2"),
    ] {
        assert_eq!(row.cells[0].text(), name);
        assert_eq!(row.cells[0].parts()[1].text(), tail);
        assert_eq!(row.cells[1].text(), name);
        assert_eq!(row.cells[1].link_url(), Some(url));
        let links = row.cells[1].parts();
        assert_eq!(links.len(), 2);
        assert_eq!(links[1].link_url(), Some(url.replace("/contact?", "/more?").as_str()));
        for cell in links {
            for node in cell.nodes() {
                assert!(!node.id().is_empty());
                assert!(link_ids.insert(node.id()));
                assert_eq!(index.links[node.id()].url, cell.link_url().unwrap());
            }
        }
        assert_eq!(row.cells[2].text(), "Literal ${name}");
        assert_eq!(row.cells[3].text(), "");
        assert_eq!(row.cells[4].text(), name);
        assert_eq!(row.cells[4].parts().len(), 2);
        assert_eq!(row.cells[4].parts()[1].text(), tail.replace("Tail ", "Type "));
        assert!(row.cells[4].link_url().unwrap().starts_with("/files?id="));
        assert_eq!(index.links[row.cells[4].nodes()[0].id()].browser, name != "Second");
        let offered = row.cells[6].nodes()[0];
        let offered = &index.links[offered.id()];
        assert!(offered.posts());
        if name == "Second" {
            assert_eq!(row.cells[6].text(), "Offer P2");
            assert_eq!(offered.url, "/offer?id=P2");
            assert_eq!(row.cells[7].text(), "No failure P2");
        } else {
            assert_eq!(row.cells[6].text(), "Stop P&1");
            assert_eq!(offered.url, "/stop?id=P%261");
            assert!(row.cells[7].nodes().into_iter().any(|node| matches!(node,
                moqui_tui::Node::Error { text, .. } if text.contains("bounded row failure"))));
        }
        assert_eq!(
            row.cells[8].text(),
            if name == "Second" { "After P2" } else { "After P&1" }
        );
        if name == "Second" {
            assert_eq!(row.cells[5].text(), "Read only");
            assert!(row.cells[5].nodes().is_empty());
        } else {
            let action = row.cells[5].nodes()[0];
            assert_eq!(row.cells[5].text(), format!("Approve {name}"));
            assert!(
                index.links[action.id()].posts(),
                "a grouped conditional row action remains a POST"
            );
        }
    }
    assert_eq!(link_ids.len(), 4);
}

fn objects<'a>(value: &'a Json, found: &mut Vec<&'a serde_json::Map<String, Json>>) {
    match value {
        Json::Array(items) => {
            for item in items {
                objects(item, found);
            }
        }
        Json::Object(map) => {
            found.push(map);
            for item in map.values() {
                objects(item, found);
            }
        }
        Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => {}
    }
}

fn nodes(doc: &Json) -> Vec<&serde_json::Map<String, Json>> {
    let mut found = Vec::new();
    objects(doc, &mut found);
    found
}

fn section<'a>(doc: &'a Json, name: &str) -> &'a serde_json::Map<String, Json> {
    nodes(doc)
        .into_iter()
        .find(|node| {
            node.get("t").and_then(Json::as_str) == Some("section")
                && node.get("name").and_then(Json::as_str) == Some(name)
        })
        .unwrap_or_else(|| panic!("no section {name} in {doc}"))
}

#[test]
fn an_empty_section_a_failed_section_and_a_section_iterate_are_one_document() {
    let output = render(
        "sections",
        r#"<screen require-authentication="false" default-menu-title="Enums##Sections"><actions><script>
            ec.message.addMessage("saved ok")
            ec.message.addMessage("watch this", "danger")
        </script></actions><widgets>
            <label text="before"/>
            <section name="Empty"><widgets/></section>
            <section-iterate name="Vacant" list="[]" entry="row"><widgets><label text="nope"/></widgets></section-iterate>
            <section-iterate name="None" list="['a','b']" entry="row"><widgets/></section-iterate>
            <section-iterate name="Each" list="['a','b','c']" entry="row"><widgets><label text="${row}"/></widgets></section-iterate>
            <section name="Broken"><widgets><label text="inside-broken"/>
                <render-mode><text type="tui"><![CDATA[${(() => { throw new Error('boom { brace }') })()}]]></text></render-mode>
            </widgets></section>
            <section name="Checked"><actions><script>
                ec.message.addError("plain problem")
                ec.message.addValidationError("EditForm", "name", "", "Name is required")
            </script></actions><widgets><label text="inside-checked"/></widgets></section>
            <label text="after"/>
        </widgets></screen>"#,
        BTreeMap::new(),
    );
    assert_eq!(output.status, 200);
    assert!(
        output.content_type().unwrap_or("").starts_with("application/json"),
        "{}",
        output.content_type().unwrap_or("")
    );
    let doc = document(&output);
    assert_eq!(doc["v"], json!(1));
    assert_eq!(doc["screen"]["path"], json!("/"));
    assert_eq!(doc["screen"]["pathList"], json!([]));
    // localized, so a `##` key shows its words
    assert_eq!(doc["screen"]["title"], json!("Enums"));
    assert_eq!(doc["screen"]["standalone"], json!(0));
    assert_eq!(doc["focus"], json!(""));
    assert_eq!(doc["messages"]["info"], json!(["saved ok"]));
    assert_eq!(doc["messages"]["errors"], json!(["watch this", "plain problem"]));
    assert_eq!(
        doc["messages"]["validationErrors"],
        json!([{"form": "EditForm", "field": "name", "message": "Name is required"}])
    );
    let body = output.body_text();
    assert!(!body.contains("inside-broken"), "{body}");
    assert!(!body.contains("inside-checked"), "{body}");
    assert!(body.contains("before") && body.contains("after"), "{body}");
    assert!(section(&doc, "Empty")["c"].as_array().unwrap().is_empty(), "{doc}");
    assert!(section(&doc, "Vacant")["c"].as_array().unwrap().is_empty(), "{doc}");
    assert!(section(&doc, "None")["c"].as_array().unwrap().is_empty(), "{doc}");
    let each = section(&doc, "Each")["c"].as_array().unwrap();
    assert_eq!(
        each.iter()
            .map(|node| node["text"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["a", "b", "c"]
    );
    assert!(!body.contains("]["), "{body}");
    let broken = section(&doc, "Broken")["c"].as_array().unwrap();
    assert_eq!(broken[0]["t"], json!("error"));
    assert!(broken[0]["text"].as_str().unwrap().contains("boom"), "{broken:?}");
    assert!(broken[0]["text"].as_str().unwrap().contains("brace"), "{broken:?}");
    let checked = section(&doc, "Checked")["c"].as_array().unwrap();
    assert_eq!(checked[0]["t"], json!("error"));
    assert!(
        checked[0]["text"].as_str().unwrap().contains("Name is required"),
        "{checked:?}"
    );
    let model = moqui_tui::ScreenModel::from_json(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    assert_eq!(model.v, 1);
    assert_eq!(model.screen.title, "Enums");
    assert_eq!(model.messages.info, ["saved ok"]);
    assert_eq!(model.messages.validation_errors[0].message, "Name is required");
}

#[test]
fn a_password_a_credential_parameter_and_a_control_sequence_are_left_out() {
    let mut parameters = BTreeMap::new();
    parameters.insert("password".to_string(), Value::string("s3cret-value"));
    parameters.insert("keep".to_string(), Value::string("kept-visible"));
    parameters.insert("moquiSessionToken".to_string(), Value::string("token-value"));
    let output = render(
        "secret",
        r#"<screen require-authentication="false" default-menu-title="Secret"><actions><script>
            bad = "pre\u001b]52;\u0080post"
        </script></actions><widgets>
            <label text="${bad}"/>
            <form-single name="F"><field name="pw"><default-field><password default-value="s3cret-value"/></default-field></field></form-single>
        </widgets></screen>"#,
        parameters,
    );
    let body = output.body_text();
    assert!(!body.contains("s3cret-value"), "{body}");
    assert!(!body.contains("token-value"), "{body}");
    assert!(!body.as_bytes().contains(&0x1b), "{body}");
    let doc = document(&output);
    assert_eq!(doc["parameters"]["keep"], json!("kept-visible"));
    assert!(doc["parameters"].get("password").is_none(), "{doc}");
    assert!(doc["parameters"].get("moquiSessionToken").is_none(), "{doc}");
    let text = nodes(&doc)
        .into_iter()
        .find(|node| node.get("t").and_then(Json::as_str) == Some("text"))
        .unwrap();
    assert_eq!(text["text"], json!("pre]52;post"));
    let field = nodes(&doc)
        .into_iter()
        .find(|node| node.get("t").and_then(Json::as_str) == Some("field"))
        .unwrap();
    assert_eq!(field["w"]["kind"], json!("password"));
    assert!(field["w"].get("value").is_none(), "{field:?}");
    let model = moqui_tui::ScreenModel::from_json(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    assert_eq!(model.parameters.get("keep").map(String::as_str), Some("kept-visible"));
    assert!(!model.parameters.contains_key("password"));
}

/// Tab and line feed stay, as do characters past U+009F (one outside the BMP too), a backslash before a `b` and a quote;
/// the other C0 controls, DEL and C1 go.
#[test]
fn only_control_characters_but_tab_and_line_feed_are_dropped() {
    let output = render(
        "controls",
        r#"<screen require-authentication="false" default-menu-title="Controls"><actions><script>
            mixed = "a\tb\nc\rd\u0000e\u007ff\u009fg h😀i\\bj\u0022k"
        </script></actions><widgets>
            <label text="${mixed}"/>
        </widgets></screen>"#,
        BTreeMap::new(),
    );
    let doc = document(&output);
    let text = nodes(&doc)
        .into_iter()
        .find(|node| node.get("t").and_then(Json::as_str) == Some("text"))
        .unwrap();
    assert_eq!(text["text"], json!("a\tb\ncdefg\u{a0}h\u{1f600}i\\bj\"k"));
}

#[test]
fn a_dialog_a_dependent_drop_down_a_list_and_a_tui_text_are_one_document() {
    let output = render(
        "edit",
        r#"<screen require-authentication="false" default-menu-title="Edit"><actions><script>
            rows = [{id:'r1', title:'One'}]
        </script></actions><widgets>
            <container-dialog id="New" button-text="New" title="Create">
                <label text="inside"/>
                <form-single name="NewForm" transition="create" focus-field="name" background-hide-id="New" submit-message="Saved">
                    <field name="name"><default-field title="Name"><text-line/></default-field></field>
                    <field name="pw"><default-field><password default-value="s3cret-value"/></default-field></field>
                </form-single>
            </container-dialog>
            <form-single name="Find" focus-field="countryGeoId">
                <field name="countryGeoId"><default-field title="Country">
                    <drop-down><option key="US" text="United States"/></drop-down>
                </default-field></field>
                <field name="stateGeoId"><default-field title="State">
                    <drop-down><dynamic-options transition="getGeoCountryStates" value-field="geoId" label-field="geoName">
                        <depends-on field="countryGeoId"/>
                    </dynamic-options></drop-down>
                </default-field></field>
            </form-single>
            <form-list name="Rows" list="rows" id-field="id">
                <field name="id"><default-field><display/></default-field></field>
                <field name="title">
                    <header-field title="Title"><text-find/></header-field>
                    <default-field><link url="/open" text="Open" link-type="anchor" url-type="plain"/></default-field>
                </field>
            </form-list>
            <text type="tui"><![CDATA[[{"t":"text","text":"from-tui"}]]]></text>
            <text type="tui">this is not json</text>
            <render-mode><text type="qvt">only qvt</text></render-mode>
        </widgets></screen>"#,
        BTreeMap::new(),
    );
    let body = output.body_text();
    assert!(!body.contains("s3cret-value"), "{body}");
    assert!(!body.contains("is not written yet"), "{body}");
    let doc = document(&output);
    // the page's own focus-field: the dialog's is its form's, for when it opens
    assert_eq!(doc["focus"], json!("Find.countryGeoId"));
    let dialog = nodes(&doc)
        .into_iter()
        .find(|node| node.get("t").and_then(Json::as_str) == Some("dialog"))
        .unwrap();
    assert_eq!(dialog["button"], json!("New"));
    assert_eq!(dialog["title"], json!("Create"));
    assert!(dialog["c"].to_string().contains("inside"), "{dialog:?}");
    assert_eq!(dialog["c"][1]["focusField"], json!("name"), "{dialog:?}");
    let country = nodes(&doc)
        .into_iter()
        .find(|node| node.get("name").and_then(Json::as_str) == Some("countryGeoId"))
        .unwrap();
    assert_eq!(country["w"]["options"][0]["label"], json!("United States"));
    let state = nodes(&doc)
        .into_iter()
        .find(|node| node.get("name").and_then(Json::as_str) == Some("stateGeoId"))
        .unwrap();
    assert_eq!(state["w"]["dependsOn"], json!({"countryGeoId": "countryGeoId"}));
    // only the field names the client reads the options by: no fixed parameter
    assert_eq!(
        state["w"]["optionsParameters"],
        json!({"_valueField": "geoId", "_labelField": "geoName"}),
        "{state:?}"
    );
    assert!(state["w"]["options"].as_array().unwrap().is_empty(), "{state:?}");
    assert!(state["w"].get("optionsUrl").is_some(), "{state:?}");
    let list = nodes(&doc)
        .into_iter()
        .find(|node| node.get("t").and_then(Json::as_str) == Some("formList"))
        .unwrap();
    assert_eq!(list["rows"][0]["cells"][0], json!("r1"));
    assert_eq!(list["rows"][0]["cells"][1]["t"], json!("link"));
    assert!(
        list["rows"][0]["cells"][1]["url"].as_str().unwrap().contains("/open"),
        "{list:?}"
    );
    assert_eq!(list["headerFields"][0]["w"]["kind"], json!("textFind"));
    assert_eq!(list["paging"]["count"], json!(1));
    let texts: Vec<&str> = nodes(&doc)
        .iter()
        .filter_map(|node| node.get("text").and_then(Json::as_str))
        .collect();
    assert!(texts.contains(&"from-tui"), "{texts:?}");
    assert!(
        texts
            .iter()
            .any(|text| text.contains("is not JSON") && text.contains("inline")),
        "{texts:?}"
    );
    assert!(nodes(&doc).iter().any(|node| {
        node.get("t").and_then(Json::as_str) == Some("placeholder")
            && node
                .get("url")
                .and_then(Json::as_str)
                .is_some_and(|url| !url.is_empty())
    }));
    moqui_tui::ScreenModel::from_json(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
}

fn ids(doc: &Json) -> Vec<String> {
    nodes(doc)
        .into_iter()
        .filter(|node| node.contains_key("t"))
        .filter_map(|node| node.get("id").and_then(Json::as_str).map(str::to_string))
        .collect()
}

fn first_of<'a>(doc: &'a Json, t: &str) -> &'a serde_json::Map<String, Json> {
    nodes(doc)
        .into_iter()
        .find(|node| node.get("t").and_then(Json::as_str) == Some(t))
        .unwrap_or_else(|| panic!("no {t} in {doc}"))
}

#[test]
fn links_keep_their_parameters_and_options_send_fixed_and_dependent_ones() {
    let output = render(
        "params",
        r#"<screen require-authentication="false"><actions><script>
            rows = [{enumId:'E1'}, {enumId:'E2'}]
            assignee = 'EX_JOHN_DOE'
            assigneeName = 'John Doe'
        </script></actions><widgets>
            <link url="/apps/Detail" url-type="plain" text="Open"><parameter name="enumId" value="E0"/></link>
            <link url="/apps/Views" url-type="plain" text="Board" parameter-map="{view:'board'}"/>
            <form-list name="Rows" list="rows" id-field="enumId">
                <field name="enumId"><default-field>
                    <link url="/apps/Detail" url-type="plain" text="${enumId}"><parameter name="enumId"/></link>
                </default-field></field>
            </form-list>
            <form-single name="Geo">
                <field name="country"><default-field><text-line/></default-field></field>
                <field name="assignee"><default-field title="Assignee"><drop-down current-description="${assigneeName}">
                    <dynamic-options transition="/apps/people" server-search="true" min-length="1"/>
                </drop-down></default-field></field>
                <field name="state"><default-field><drop-down>
                    <dynamic-options transition="/apps/states" value-field="geoId" label-field="geoName"
                            parameter-map="{geoTypeEnumId:'GEOT_STATE'}">
                        <depends-on field="country" parameter="countryGeoId"/>
                    </dynamic-options>
                </drop-down></default-field></field>
            </form-single>
        </widgets></screen>"#,
        BTreeMap::new(),
    );
    let doc = document(&output);
    let urls: Vec<&str> = nodes(&doc)
        .into_iter()
        .filter(|node| node.get("t").and_then(Json::as_str) == Some("link"))
        .filter_map(|node| node.get("url").and_then(Json::as_str))
        .collect();
    assert!(
        urls.iter().any(|url| url.ends_with("/apps/Detail?enumId=E0")),
        "{urls:?}"
    );
    assert!(
        urls.iter().any(|url| url.ends_with("/apps/Views?view=board")),
        "{urls:?}"
    );
    assert!(
        urls.iter().any(|url| url.ends_with("/apps/Detail?enumId=E2")),
        "{urls:?}"
    );
    let list = first_of(&doc, "formList");
    assert_eq!(list["rows"][0]["id"], json!("E1"));
    assert_eq!(list["rows"][1]["id"], json!("E2"));
    let state = nodes(&doc)
        .into_iter()
        .find(|node| node.get("name").and_then(Json::as_str) == Some("state"))
        .unwrap();
    assert_eq!(state["w"]["dependsOn"], json!({"countryGeoId": "country"}));
    // _valueField and _labelField are the dynamic-options value-field and label-field, read by the client and not sent
    assert_eq!(
        state["w"]["optionsParameters"],
        json!({"geoTypeEnumId": "GEOT_STATE", "_valueField": "geoId", "_labelField": "geoName"})
    );
    assert!(!state["w"]["optionsUrl"].as_str().unwrap().contains('?'), "{state:?}");
    let assignee = nodes(&doc)
        .into_iter()
        .find(|node| node.get("name").and_then(Json::as_str) == Some("assignee"))
        .unwrap();
    assert_eq!(assignee["w"]["value"], json!("EX_JOHN_DOE"));
    assert_eq!(
        assignee["w"]["options"],
        json!([{ "value": "EX_JOHN_DOE", "label": "John Doe" }])
    );
    let model = moqui_tui::ScreenModel::from_json(&output.body_text()).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(model.v, 1);
}

#[test]
fn texts_from_a_location_and_single_node_fragments_are_checked_before_they_are_written() {
    let dir = std::env::temp_dir().join(format!("moqui-tui-texts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tui = dir.join("Part.tui.json");
    std::fs::write(&tui, r#"{"t":"text","text":"from-file"}"#).unwrap();
    let plain = dir.join("Plain.tui.json");
    std::fs::write(&plain, r#"[{"t":"text","text":"plain ${not expanded}"}]"#).unwrap();
    let html = dir.join("Part.html");
    std::fs::write(&html, "<p>any-from-file</p>").unwrap();
    let xml = format!(
        r#"<screen require-authentication="false"><widgets>
            <render-mode><text type="tui" location="{}"/></render-mode>
            <render-mode><text type="tui" location="{}" template="false"/></render-mode>
            <render-mode><text location="{}"/></render-mode>
            <render-mode><text type="tui"><![CDATA[{{"t":"text","text":"single"}}]]></text></render-mode>
            <render-mode><text type="tui"><![CDATA[[1, 2]]]></text></render-mode>
        </widgets></screen>"#,
        tui.display(),
        plain.display(),
        html.display()
    );
    let output = render("texts", &xml, BTreeMap::new());
    let _ = std::fs::remove_dir_all(&dir);
    let doc = document(&output);
    let texts: Vec<&str> = nodes(&doc)
        .iter()
        .filter_map(|node| node.get("text").and_then(Json::as_str))
        .collect();
    assert!(texts.contains(&"from-file"), "{texts:?}");
    assert!(texts.contains(&"plain ${not expanded}"), "{texts:?}");
    assert!(texts.iter().any(|text| text.contains("any-from-file")), "{texts:?}");
    assert!(texts.contains(&"single"), "{texts:?}");
    assert!(
        texts
            .iter()
            .any(|text| text.contains("is not a node or an array of nodes")),
        "{texts:?}"
    );
    assert!(!texts.iter().any(|text| text.contains("is not JSON")), "{texts:?}");
    moqui_tui::ScreenModel::from_json(&output.body_text()).unwrap_or_else(|err| panic!("{err}"));
}

#[test]
fn node_ids_are_unique_across_sections_includes_and_iterations() {
    let dir = std::env::temp_dir().join(format!("moqui-tui-ids-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let empty = dir.join("Empty.xml");
    std::fs::write(&empty, r#"<screen require-authentication="false"><widgets/></screen>"#).unwrap();
    let other = dir.join("Other.xml");
    std::fs::write(
        &other,
        r#"<screen require-authentication="false"><widgets>
            <section name="First"><widgets><label text="two"/></widgets></section>
        </widgets></screen>"#,
    )
    .unwrap();
    let xml = format!(
        r#"<screen require-authentication="false"><widgets>
            <section name="First"><widgets><label text="one"/></widgets></section>
            <section-include name="First" location="{}"/>
            <section-iterate name="Each" list="['a','b','c']" entry="row"><widgets>
                <label text="${{row}}"/>
                <container-box><box-header title="Box ${{row}}"/><box-body><label text="in"/></box-body></container-box>
            </widgets></section-iterate>
            <include-screen location="{}"/>
            <subscreens-panel id="Pop" type="popup"/>
            <form-list name="Cols" list="[{{a:1}}]" select-columns="true">
                <field name="a"><default-field><display/></default-field></field>
            </form-list>
        </widgets></screen>"#,
        other.display(),
        empty.display()
    );
    let output = render("ids", &xml, BTreeMap::new());
    let _ = std::fs::remove_dir_all(&dir);
    let body = output.body_text();
    let doc = document(&output);
    let found = ids(&doc);
    let mut seen = std::collections::HashSet::new();
    for id in &found {
        assert!(seen.insert(id), "{id} repeated in {found:?}");
    }
    assert!(found.iter().any(|id| id.ends_with("~2")), "{found:?}");
    let include = nodes(&doc)
        .into_iter()
        .find(|node| node.get("name").and_then(Json::as_str) == Some("include"))
        .unwrap_or_else(|| panic!("{doc}"));
    assert_eq!(include["c"], json!([]), "{doc}");
    // A popup panel draws no tabs but still holds the active level, as qvt's m-subscreens-active.
    let popup = first_of(&doc, "subscreens");
    assert_eq!(popup["kind"], json!("popup"));
    assert!(popup["c"].is_array(), "{popup:?}");
    assert!(
        nodes(&doc)
            .iter()
            .any(|node| node.get("t").and_then(Json::as_str) == Some("formList")),
        "{doc}"
    );
    moqui_tui::ScreenModel::from_json(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
}

#[test]
fn every_phase_two_widget_and_region_is_a_node_the_client_reads() {
    let mut parameters = BTreeMap::new();
    parameters.insert("descr_op".to_string(), Value::string("begins"));
    parameters.insert("descr_not".to_string(), Value::string("Y"));
    parameters.insert("amount_from".to_string(), Value::string("5"));
    parameters.insert("flag".to_string(), Value::string("N"));
    parameters.insert("period_period".to_string(), Value::string("30D"));
    parameters.insert("period_poffset".to_string(), Value::string("-3"));
    parameters.insert(
        "body".to_string(),
        Value::string("<p>Hello <b>world</b></p><p>Two&nbsp;lines</p>"),
    );
    let output = render(
        "widgets",
        r#"<screen require-authentication="false"><widgets>
            <container-box><box-header title="Order"/><box-toolbar><label text="tool"/></box-toolbar>
                <box-body><label text="body" type="h3"/></box-body></container-box>
            <container-panel><panel-left size="200"><label text="side"/></panel-left><panel-center><label text="mid"/></panel-center></container-panel>
            <container-split side-width="240"><split-side><label text="list"/></split-side><split-main><label text="record"/></split-main></container-split>
            <form-single name="All" transition="save">
                <field name="note"><default-field tooltip="A note"><text-area rows="4" editor-type="md"/></default-field></field>
                <field name="body"><default-field><text-area editor-type="html"/></default-field></field>
                <field name="descr"><default-field><text-find/></default-field></field>
                <field name="when"><default-field><date-find type="date"/></default-field></field>
                <field name="period"><default-field><date-period/></default-field></field>
                <field name="window"><default-field><time-range default-from="now-24h"/></default-field></field>
                <field name="amount"><default-field><range-find/></default-field></field>
                <field name="upload"><default-field><file multiple="true"/></default-field></field>
                <field name="shown"><default-field><display text="Shown"/></default-field></field>
                <field name="caption"><default-field><label text="Caption" type="h4"/></default-field></field>
                <field name="code"><default-field><text-line input-type="number" mask="999" size="6"/></default-field></field>
                <field name="types"><default-field><drop-down allow-multiple="true" allow-empty="true" show-not="true">
                    <option key="A" text="Alpha"/></drop-down></default-field></field>
                <field name="flag"><default-field><check><option key="Y" text="Yes"/></check></default-field></field>
                <field name="extra"><default-field>
                    <visible-when field="flag" value="Y"/><text-line/></default-field></field>
                <field name="go"><default-field><submit confirmation="Sure?"/></default-field></field>
            </form-single>
            <link url="/apps/x" url-type="plain" text="Do" btn-type="danger" icon="delete" badge="3" link-type="anchor-button"/>
        </widgets></screen>"#,
        parameters,
    );
    let body = output.body_text();
    let doc = document(&output);
    let field = |name: &str| {
        nodes(&doc)
            .into_iter()
            .find(|node| node.get("t").and_then(Json::as_str) == Some("field") && node["name"] == json!(name))
            .unwrap_or_else(|| panic!("no field {name} in {doc}"))
    };
    assert_eq!(field("note")["w"]["kind"], json!("textArea"));
    assert_eq!(field("note")["w"]["rows"], json!(4));
    assert_eq!(field("note")["tooltip"], json!("A note"));
    assert_eq!(field("body")["w"]["readOnly"], json!(true));
    // rich text is shown as its text, a block a line, not as its tags
    assert_eq!(field("body")["w"]["value"], json!("Hello world\nTwo lines"), "{doc}");
    assert_eq!(field("descr")["w"]["op"], json!("begins"));
    assert_eq!(field("descr")["w"]["not"], json!(true));
    assert_eq!(field("when")["w"]["kind"], json!("dateFind"));
    assert_eq!(field("period")["w"]["kind"], json!("datePeriod"));
    // the period choices name their ranges; the field's own choice is among them, and the empty one is a range of dates
    let choices = field("period")["w"]["choices"].as_array().cloned().unwrap_or_default();
    let label_of = |value: &str| {
        choices
            .iter()
            .find(|choice| choice["value"] == json!(value))
            .map(|choice| choice["label"].clone())
    };
    assert_eq!(label_of(""), Some(json!("Range")), "{choices:?}");
    assert_eq!(label_of("30d:-1"), Some(json!("Last 30 Days")), "{choices:?}");
    assert_eq!(label_of("30d:-3"), Some(json!("Last 90 Days")), "{choices:?}");
    assert_eq!(label_of("month:-1"), Some(json!("Last Month")), "{choices:?}");
    assert_eq!(field("period")["w"]["period"], json!("30d"));
    // a time range: its two texts, as asked for or defaulted, and the quick ranges by name
    assert_eq!(field("window")["w"]["kind"], json!("timeRange"));
    assert_eq!(
        [&field("window")["w"]["from"], &field("window")["w"]["thru"]],
        [&json!("now-24h"), &json!("now")]
    );
    let quick = field("window")["w"]["choices"].as_array().cloned().unwrap_or_default();
    assert!(
        quick.contains(&json!({"value": "now-7d|now", "label": "Last 7 days"})),
        "{quick:?}"
    );
    assert_eq!(field("amount")["w"]["from"], json!("5"));
    assert_eq!(field("upload")["w"]["multiple"], json!(true));
    assert_eq!(field("shown")["w"]["text"], json!("Shown"));
    assert_eq!(field("caption")["w"]["style"], json!("h4"));
    assert_eq!(field("code")["w"]["inputType"], json!("number"));
    assert_eq!(field("types")["w"]["multiple"], json!(true));
    assert_eq!(field("types")["w"]["allowEmpty"], json!(true));
    assert_eq!(field("flag")["w"]["value"], json!("N"));
    assert_eq!(field("flag")["w"]["options"], json!([{"value":"Y","label":"Yes"}]));
    assert_eq!(field("extra")["visibleWhen"], json!({"field": "flag", "value": "Y"}));
    assert_eq!(field("go")["w"]["confirm"], json!("Sure?"));
    let regions: Vec<&str> = nodes(&doc)
        .into_iter()
        .filter(|node| node.get("t").and_then(Json::as_str) == Some("region"))
        .filter_map(|node| node["name"].as_str())
        .collect();
    assert_eq!(regions, ["toolbar", "left", "center", "side", "main"]);
    let left = nodes(&doc)
        .into_iter()
        .find(|node| node.get("name") == Some(&json!("left")))
        .unwrap();
    assert_eq!(left["size"], json!(200));
    assert_eq!(first_of(&doc, "split")["sideWidth"], json!(240));
    let link = first_of(&doc, "link");
    assert_eq!(link["btnType"], json!("danger"));
    assert_eq!(link["icon"], json!("delete"));
    assert_eq!(link["badge"], json!("3"));
    assert!(
        nodes(&doc)
            .iter()
            .any(|node| node.get("t") == Some(&json!("text")) && node.get("style") == Some(&json!("h3"))),
        "{doc}"
    );
    assert!(!body.contains("\"placeholder\""), "{body}");
    let model = moqui_tui::ScreenModel::from_json(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    let mut kinds = Vec::new();
    moqui_tui::walk(&model.c, &mut |node| {
        if let moqui_tui::Node::Field { w, .. } = node {
            kinds.push(format!("{w:?}").split([' ', '{']).next().unwrap_or("").to_string());
        }
    });
    assert!(kinds.contains(&"DatePeriod".to_string()), "{kinds:?}");
    assert!(kinds.contains(&"TimeRange".to_string()), "{kinds:?}");
}

/// The document read as the client reads it: no node or widget is one the client does not know (from_json makes those
/// placeholders, and an unknown widget a display of `[kind]`).
fn client_model(body: &str) -> moqui_tui::ScreenModel {
    let model = moqui_tui::ScreenModel::from_json(body).unwrap_or_else(|err| panic!("{err}: {body}"));
    moqui_tui::walk(&model.c, &mut |node| match node {
        moqui_tui::Node::Placeholder { text, .. } => panic!("placeholder {text} in {body}"),
        moqui_tui::Node::Field {
            w: moqui_tui::Widget::Display { text, .. },
            ..
        } => assert!(
            !(text.starts_with('[') && text.ends_with(']')),
            "unknown widget {text} in {body}"
        ),
        _ => {}
    });
    model
}

/// Every node of the client model, list cells, header fields and buttons included.
fn client_nodes(model: &moqui_tui::ScreenModel) -> Vec<moqui_tui::Node> {
    let mut found = Vec::new();
    moqui_tui::walk(&model.c, &mut |node| found.push(node.clone()));
    found
}

fn field_named<'a>(doc: &'a Json, name: &str) -> &'a serde_json::Map<String, Json> {
    nodes(doc)
        .into_iter()
        .find(|node| node.get("t").and_then(Json::as_str) == Some("field") && node["name"] == json!(name))
        .unwrap_or_else(|| panic!("no field {name} in {doc}"))
}

fn list_named<'a>(doc: &'a Json, name: &str) -> &'a serde_json::Map<String, Json> {
    nodes(doc)
        .into_iter()
        .find(|node| node.get("t").and_then(Json::as_str) == Some("formList") && node["name"] == json!(name))
        .unwrap_or_else(|| panic!("no list {name} in {doc}"))
}

fn hidden_map(value: &Json) -> BTreeMap<String, String> {
    value
        .as_array()
        .unwrap_or_else(|| panic!("no hidden list: {value}"))
        .iter()
        .map(|pair| {
            (
                pair["name"].as_str().unwrap().to_string(),
                pair["value"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// An autocomplete text-line is a server-search drop-down; a default-transition, a dynamic display and dynamic options carry
/// their URL, fixed parameters and depends-on; an editable is a click-to-edit field; a file field makes the form multipart.
#[test]
fn autocomplete_default_and_dynamic_values_and_editables_carry_their_transitions() {
    let output = render(
        "dynamics",
        r#"<screen require-authentication="false">
            <transition name="save"><default-response type="none"/></transition>
            <transition name="searchParties"><default-response type="none"/></transition>
            <transition name="getCity"><default-response type="none"/></transition>
            <transition name="getTotal"><default-response type="none"/></transition>
            <transition name="states"><default-response type="none"/></transition>
            <transition name="saveNote"><default-response type="none"/></transition>
            <transition name="dlg"><default-response type="none"/></transition>
            <actions><script>
            fv = {partyId: 'P1', city: '', total: '12', note: 'hello'}
        </script></actions><widgets>
            <form-single name="Edit" map="fv" transition="save">
                <field name="orgId"><default-field><text-line/></default-field></field>
                <field name="partyId"><default-field title="Party">
                    <text-line ac-transition="searchParties" ac-min-length="2" ac-use-actual="true" depends-optional="true"
                            ac-initial-text="Party ${partyId}" parameter-map="{roleTypeId:'Customer', blank:''}">
                        <depends-on field="orgId" parameter="ownerPartyId"/></text-line>
                </default-field></field>
                <field name="city"><default-field>
                    <text-line prefix="${'@'}" disabled="true" default-transition="getCity"><depends-on field="orgId"/></text-line>
                </default-field></field>
                <field name="about"><default-field>
                    <text-area default-transition="getCity" parameter-map="{kind:'about'}"><depends-on field="orgId"/></text-area>
                </default-field></field>
                <field name="total"><default-field>
                    <display dynamic-transition="getTotal" parameter-map="{currency:'USD'}"><depends-on field="orgId"/></display>
                </default-field></field>
                <field name="state"><default-field><drop-down>
                    <dynamic-options transition="states" depends-optional="true" min-length="3" server-search="true">
                        <depends-on field="orgId"/></dynamic-options>
                </drop-down></default-field></field>
                <field name="note"><default-field>
                    <editable text="${note}" transition="saveNote" parameter-name="noteText" widget-type="select" value="raw"
                            parameter-map="{partyId: fv.partyId}"><option key="a" text="A"/></editable>
                </default-field></field>
                <field name="blank"><default-field><editable text="" transition="saveNote"/></default-field></field>
                <field name="shown"><default-field><editable text="" transition="saveNote" display-if-empty="true"/></default-field></field>
                <field name="upload"><default-field><file/></default-field></field>
            </form-single>
            <form-single name="Plain"><field name="a"><default-field><text-line/></default-field></field>
                <field name="page"><default-field><text-area editor-type="md" merge="true"/></default-field></field></form-single>
            <markdown-view text="Now" live="true"/>
            <markdown-view text="Then"/>
            <dynamic-dialog id="Dd" button-text="Open" transition="dlg"/>
            <dynamic-dialog id="Dt" button-text="Open" title="Edit It" transition="dlg"/>
            <dynamic-dialog id="Di" button-text="" icon="sym_o_edit" tooltip="Edit the entry" transition="dlg"/>
        </widgets></screen>"#,
        BTreeMap::new(),
    );
    let body = output.body_text();
    let doc = document(&output);
    let party = &field_named(&doc, "partyId")["w"];
    assert_eq!(party["kind"], json!("dropDown"), "{party}");
    assert_eq!(party["serverSearch"], json!(true));
    assert_eq!(party["allowEmpty"], json!(true));
    assert_eq!(party["combo"], json!(true));
    assert_eq!(party["minLength"], json!(2));
    assert_eq!(party["dependsOptional"], json!(true));
    assert_eq!(party["options"], json!([{"value": "P1", "label": "Party P1"}]));
    assert_eq!(party["dependsOn"], json!({"ownerPartyId": "orgId"}));
    assert_eq!(party["optionsParameters"], json!({"roleTypeId": "Customer"}));
    let url = party["optionsUrl"].as_str().unwrap();
    assert!(url.ends_with("searchParties") && !url.contains('?'), "{party}");
    let city = &field_named(&doc, "city")["w"];
    assert_eq!(city["kind"], json!("textLine"));
    assert!(city["defaultUrl"].as_str().unwrap().ends_with("getCity"), "{city}");
    assert_eq!(city["dependsOn"], json!({"orgId": "orgId"}));
    assert!(city.get("defaultParameters").is_none(), "{city}");
    assert_eq!(city["prefix"], json!("@"));
    assert_eq!(city["disabled"], json!(true));
    let about = &field_named(&doc, "about")["w"];
    assert_eq!(about["kind"], json!("textArea"));
    assert!(about["defaultUrl"].as_str().unwrap().ends_with("getCity"), "{about}");
    assert_eq!(about["dependsOn"], json!({"orgId": "orgId"}));
    assert_eq!(about["defaultParameters"], json!({"kind": "about"}));
    assert!(about.get("merge").is_none(), "{about}");
    assert_eq!(field_named(&doc, "page")["w"]["merge"], json!(true));
    let texts: Vec<_> = doc["c"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["t"] == "markdown")
        .collect();
    assert_eq!((&texts[0]["live"], texts[1].get("live")), (&json!(true), None));
    let total = &field_named(&doc, "total")["w"];
    assert_eq!(total["kind"], json!("display"));
    assert_eq!(total["text"], json!("12"));
    assert!(total["valueUrl"].as_str().unwrap().ends_with("getTotal"), "{total}");
    assert_eq!(total["valueParameters"], json!({"currency": "USD"}));
    assert_eq!(total["dependsOn"], json!({"orgId": "orgId"}));
    let state = &field_named(&doc, "state")["w"];
    assert_eq!(state["dependsOptional"], json!(true));
    assert_eq!(state["minLength"], json!(3));
    assert_eq!(state["serverSearch"], json!(true));
    let note = &field_named(&doc, "note")["w"];
    assert_eq!(note["kind"], json!("editable"));
    assert_eq!(note["text"], json!("hello"));
    assert!(note["url"].as_str().unwrap().ends_with("saveNote"), "{note}");
    assert_eq!(note["parameters"], json!({"partyId": "P1"}));
    assert_eq!(note["parameterName"], json!("noteText"));
    assert_eq!(note["widgetType"], json!("select"));
    assert_eq!(note["value"], json!("raw"));
    assert_eq!(note["options"], json!([{"value": "a", "label": "A"}]));
    assert!(
        !nodes(&doc).iter().any(|node| node.get("name") == Some(&json!("blank"))),
        "an empty editable is not written: {doc}"
    );
    let shown = &field_named(&doc, "shown")["w"];
    assert_eq!(shown["parameterName"], json!("value"));
    assert_eq!(shown["widgetType"], json!("textarea"));
    assert!(shown.get("value").is_none(), "{shown}");
    let forms: Vec<_> = nodes(&doc)
        .into_iter()
        .filter(|node| node.get("t").and_then(Json::as_str) == Some("form"))
        .collect();
    assert_eq!(forms[0]["multipart"], json!(true));
    assert!(forms[1].get("multipart").is_none(), "{doc}");
    let dialogs: Vec<_> = nodes(&doc)
        .into_iter()
        .filter(|node| node.get("t").and_then(Json::as_str) == Some("dynamicDialog"))
        .collect();
    assert_eq!(dialogs[0]["title"], json!("Open"));
    assert_eq!(dialogs[1]["title"], json!("Edit It"));
    // an icon is no name in a terminal: its tooltip is
    assert_eq!(dialogs[2]["button"], json!("Edit the entry"));
    let model = client_model(&body);
    let kinds: Vec<String> = client_nodes(&model)
        .iter()
        .filter_map(|node| match node {
            moqui_tui::Node::Field { name, w, .. } => Some(format!(
                "{name}:{}",
                format!("{w:?}").split([' ', '{']).next().unwrap_or("")
            )),
            _ => None,
        })
        .collect();
    for expected in [
        "partyId:DropDown",
        "city:TextLine",
        "total:Display",
        "note:Editable",
        "shown:Editable",
    ] {
        assert!(kinds.contains(&expected.to_string()), "{expected} in {kinds:?}");
    }
    assert!(model
        .c
        .iter()
        .any(|node| matches!(node, moqui_tui::Node::Form { multipart: true, .. })));
}

const ROWS: &str = "rows = [{id:'a1', name:'Alpha', qty:2, note:'n1'}, {id:'b2', name:'Beta', qty:3, note:''}]";

/// A list with a transition is a form: a multi list is one form of every row (fields `name_N`, `_isMulti`, the buttons once)
/// and any other a form per row (each row its hidden values, and its buttons in its cells). A list without one is text.
#[test]
fn a_list_with_a_transition_is_a_multi_form_or_a_form_per_row() {
    let output = render(
        "row-forms",
        &format!(
            r#"<screen require-authentication="false">
            <transition name="saveRows"><default-response type="none"/></transition>
            <transition name="saveRow"><default-response type="none"/></transition>
            <transition name="saveNote"><default-response type="none"/></transition>
            <actions><script>{ROWS}</script></actions><widgets>
            <form-list name="Multi" list="rows" transition="saveRows" multi="true" id-field="id">
                <hidden-parameters><parameter name="orderId" value="O1"/></hidden-parameters>
                <field name="id"><default-field><hidden/></default-field></field>
                <field name="name"><default-field><text-line/></default-field></field>
                <field name="qty"><default-field><display/></default-field></field>
                <field name="note"><default-field><editable text="${{note}}" transition="saveNote" parameter-map="{{id: id}}"/></default-field></field>
                <field name="submitButton"><default-field title="Save All"><submit/></default-field></field>
            </form-list>
            <form-list name="Each" list="rows" transition="saveRow">
                <field name="id"><default-field><hidden/></default-field></field>
                <field name="name"><default-field><text-line/></default-field></field>
                <field name="go"><default-field title="Go"><submit/></default-field></field>
            </form-list>
            <form-list name="Shown" list="rows">
                <field name="name"><default-field><text-line/></default-field></field>
                <field name="go"><default-field title="Go"><submit/></default-field></field>
            </form-list>
        </widgets></screen>"#
        ),
        BTreeMap::new(),
    );
    let body = output.body_text();
    let doc = document(&output);
    let multi = list_named(&doc, "Multi");
    assert!(
        multi["transitionUrl"].as_str().unwrap().ends_with("saveRows"),
        "{multi:?}"
    );
    assert_eq!(multi["multi"], json!(true));
    let hidden = hidden_map(&multi["hidden"]);
    assert_eq!(hidden.get("orderId").map(String::as_str), Some("O1"), "{hidden:?}");
    assert_eq!(hidden.get("moquiFormName").map(String::as_str), Some("Multi"));
    assert_eq!(hidden.get("_isMulti").map(String::as_str), Some("true"));
    assert_eq!(hidden.get("pageIndex").map(String::as_str), Some("0"));
    let row = &multi["rows"][0];
    assert_eq!(row["id"], json!("a1"));
    let name = &row["cells"][0];
    assert_eq!(name["t"], json!("field"), "{row}");
    assert_eq!(name["name"], json!("name_0"));
    assert_eq!(name["id"], json!("Multi.name.a1"));
    assert_eq!(name["w"]["value"], json!("Alpha"));
    assert_eq!(multi["rows"][1]["cells"][0]["name"], json!("name_1"));
    assert_eq!(row["cells"][1], json!("2"));
    assert_eq!(row["cells"][2]["w"]["kind"], json!("editable"));
    assert_eq!(row["cells"][2]["w"]["parameters"], json!({"id": "a1"}));
    assert_eq!(row["cells"][3], json!(""), "the buttons are the list's: {row}");
    assert_eq!(multi["rows"][1]["cells"][2], json!(""), "an empty editable: {multi:?}");
    let row_hidden = hidden_map(&row["hidden"]);
    assert_eq!(row_hidden.get("id_0").map(String::as_str), Some("a1"), "{row_hidden:?}");
    assert_eq!(row_hidden.get("qty_0").map(String::as_str), Some("2"));
    let buttons = multi["buttons"].as_array().unwrap();
    assert_eq!(buttons.len(), 1, "{buttons:?}");
    assert_eq!(buttons[0]["w"]["kind"], json!("submit"));
    assert_eq!(buttons[0]["name"], json!("submitButton"));

    let each = list_named(&doc, "Each");
    assert!(each["transitionUrl"].as_str().unwrap().ends_with("saveRow"), "{each:?}");
    assert!(each.get("multi").is_none() && each.get("buttons").is_none(), "{each:?}");
    let hidden = hidden_map(&each["hidden"]);
    assert_eq!(hidden.get("moquiFormName").map(String::as_str), Some("Each"));
    assert!(!hidden.contains_key("_isMulti"), "{hidden:?}");
    let row = &each["rows"][1];
    assert_eq!(row["cells"][0]["name"], json!("name"));
    assert_eq!(row["cells"][0]["id"], json!("Each.name.1"));
    assert_eq!(row["cells"][1]["w"]["kind"], json!("submit"));
    assert_eq!(row["cells"][1]["w"]["text"], json!("Go"));
    assert_eq!(hidden_map(&row["hidden"]).get("id").map(String::as_str), Some("b2"));

    let shown = list_named(&doc, "Shown");
    assert!(
        shown.get("transitionUrl").is_none() && shown.get("hidden").is_none(),
        "{shown:?}"
    );
    assert_eq!(shown["rows"][0]["cells"], json!(["Alpha", "Go"]));
    assert!(shown["rows"][0].get("hidden").is_none(), "{shown:?}");

    let model = client_model(&body);
    let lists: Vec<moqui_tui::FormList> = model
        .c
        .iter()
        .filter_map(|node| match node {
            moqui_tui::Node::FormList { list } => Some(list.clone()),
            _ => None,
        })
        .collect();
    assert!(lists[0].multi && lists[0].buttons.len() == 1);
    assert_eq!(lists[0].rows[0].hidden.len(), 2);
    assert!(matches!(
        lists[0].rows[0].cells[0].nodes()[0],
        moqui_tui::Node::Field {
            w: moqui_tui::Widget::TextLine { .. },
            ..
        }
    ));
    assert!(matches!(
        lists[1].rows[0].cells[1].nodes()[0],
        moqui_tui::Node::Field {
            w: moqui_tui::Widget::Submit { .. },
            ..
        }
    ));
}

/// A column of several fields stacks their parts; a widget with no text of its own gives its value or nothing, never its
/// element's name; typed columns follow the request's `_uiType`.
#[test]
fn stacked_columns_are_parts_and_no_cell_is_an_element_name() {
    let xml = format!(
        r#"<screen require-authentication="false"><actions><script>{ROWS}</script></actions><widgets>
            <form-list name="Stack" list="rows">
                <field name="name"><default-field><display/></default-field></field>
                <field name="qty"><default-field><display/></default-field></field>
                <field name="when"><default-field><date-find/></default-field></field>
                <field name="lbl"><default-field><label text="Lbl ${{name}}"/></default-field></field>
                <field name="pic"><default-field><image url="/x.png" alt="Pic"/></default-field></field>
                <field name="up"><default-field><file/></default-field></field>
                <field name="range"><default-field><range-find/></default-field></field>
                <field name="look"><default-field><lookup/></default-field></field>
                <form-list-column><field-ref name="name"/><field-ref name="qty"/></form-list-column>
                <form-list-column><field-ref name="when"/><field-ref name="lbl"/></form-list-column>
                <form-list-column><field-ref name="pic"/><field-ref name="up"/></form-list-column>
                <form-list-column><field-ref name="range"/><field-ref name="look"/></form-list-column>
            </form-list>
            <form-list name="Typed" list="rows">
                <field name="name"><default-field><display/></default-field></field>
                <field name="qty"><default-field><display/></default-field></field>
                <columns><column><field-ref name="name"/></column><column><field-ref name="qty"/></column></columns>
                <columns type="mobile"><column><field-ref name="name"/><field-ref name="qty"/></column></columns>
            </form-list>
        </widgets></screen>"#
    );
    let output = render("stacked", &xml, BTreeMap::new());
    let body = output.body_text();
    let doc = document(&output);
    let list = list_named(&doc, "Stack");
    assert_eq!(list["columns"][0]["title"], json!("Name / Qty"));
    // the names of the fields a column shows, in the order of its cell's parts (the keys of a canvas read's rows)
    assert_eq!(list["columns"][0]["fields"], json!(["name", "qty"]));
    assert_eq!(
        list["rows"][0]["cells"],
        json!([["Alpha", "2"], "Lbl Alpha", "Pic", ""])
    );
    for name in ["date-find", "label", "image", "file", "range-find", "lookup"] {
        assert!(!body.contains(&format!("\"{name}\"")), "{name} in {body}");
    }
    let typed = list_named(&doc, "Typed");
    assert_eq!(typed["columns"].as_array().unwrap().len(), 2, "{typed:?}");
    assert_eq!(typed["rows"][0]["cells"], json!(["Alpha", "2"]));
    let model = client_model(&body);
    let stack = model
        .c
        .iter()
        .find_map(|node| match node {
            moqui_tui::Node::FormList { list } => Some(list.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(stack.rows[0].cells[0].parts().len(), 2);

    let mut mobile = BTreeMap::new();
    mobile.insert("_uiType".to_string(), Value::string("mobile"));
    let output = render("stacked-mobile", &xml, mobile);
    let doc = document(&output);
    let typed = list_named(&doc, "Typed");
    assert_eq!(
        typed["columns"],
        json!([{"title": "Name / Qty", "fields": ["name", "qty"]}]),
        "{typed:?}"
    );
    assert_eq!(typed["rows"][1]["cells"], json!([["Beta", "3"]]));
    client_model(&output.body_text());
}

/// A container-dialog in a list cell (an Edit per row) is a dialog node of the row, its form filled from the row; a
/// section in such a dialog is its nodes, with its condition and the row's values (Contacts' contact info and Commerce's
/// review decisions); a screen included in one cannot be captured and is an error node, with the rest of the document
/// whole.
#[test]
fn a_container_dialog_in_a_list_cell_is_a_dialog_of_its_row() {
    let xml = format!(
        r#"<screen require-authentication="false"><transition name="update"><default-response url="."/></transition>
        <actions><script>{ROWS}</script></actions><widgets>
            <form-list name="Rows" list="rows" skip-form="true">
                <field name="name"><default-field><display/></default-field></field>
                <field name="edit"><default-field title="">
                    <container-dialog id="EditDialog" button-text="Edit" title="Edit ${{name}}">
                        <form-single name="EditRow" transition="update">
                            <field name="name"><default-field><display/></default-field></field>
                            <field name="qty"><default-field><text-line/></default-field></field>
                            <field name="save"><default-field><submit/></default-field></field>
                        </form-single>
                    </container-dialog>
                </default-field></field>
            </form-list>
            <section name="After"><widgets><label text="after the list"/></widgets></section>
        </widgets></screen>"#
    );
    let output = render("row-dialog", &xml, BTreeMap::new());
    let body = output.body_text();
    let doc = document(&output);
    let list = list_named(&doc, "Rows");
    let rows = list["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{list:?}");
    let dialog = |row: usize| {
        rows[row]["cells"]
            .as_array()
            .unwrap()
            .iter()
            .find(|cell| cell["t"] == json!("dialog"))
            .unwrap_or_else(|| panic!("no dialog in row {row}: {}", rows[row]))
            .clone()
    };
    let (first, second) = (dialog(0), dialog(1));
    assert_eq!(first["title"], json!("Edit Alpha"));
    assert_eq!(second["title"], json!("Edit Beta"));
    assert_ne!(first["id"], second["id"]);
    let qty = |dialog: &Json| {
        nodes(dialog)
            .into_iter()
            .find(|node| node.get("name").and_then(Json::as_str) == Some("qty"))
            .map(|node| node["w"]["value"].clone())
    };
    assert_eq!(qty(&first), Some(json!("2")), "{first}");
    assert_eq!(qty(&second), Some(json!("3")), "{second}");
    assert!(body.contains("after the list"), "{body}");
    client_model(&body);

    let sectioned = xml.replace(
        r#"<form-single name="EditRow""#,
        r#"<section name="Inner" condition="name == 'Beta'"><widgets><label text="inner ${name}"/></widgets>
            <fail-widgets><label text="not for ${name}"/></fail-widgets></section><form-single name="EditRow""#,
    );
    let output = render("row-dialog-section", &sectioned, BTreeMap::new());
    let body = output.body_text();
    let doc = document(&output);
    let list = list_named(&doc, "Rows");
    let rows = list["rows"].as_array().unwrap();
    let dialog = |row: usize| {
        rows[row]["cells"]
            .as_array()
            .unwrap()
            .iter()
            .find(|cell| cell["t"] == json!("dialog"))
            .unwrap_or_else(|| panic!("no dialog in row {row}: {}", rows[row]))
            .to_string()
    };
    assert!(
        dialog(0).contains("not for Alpha") && !dialog(0).contains("inner"),
        "{}",
        dialog(0)
    );
    assert!(
        dialog(1).contains("inner Beta") && !dialog(1).contains("not for"),
        "{}",
        dialog(1)
    );
    assert!(dialog(1).contains("\"qty\""), "{}", dialog(1));
    assert!(!body.contains("\"error\""), "{body}");
    assert!(body.contains("after the list"), "{body}");
    client_model(&body);

    let nested = xml.replace(
        r#"<form-single name="EditRow""#,
        r#"<include-screen location="component://none/screen/None.xml"/><form-single name="EditRow""#,
    );
    let output = render("row-dialog-nested", &nested, BTreeMap::new());
    let body = output.body_text();
    let doc = document(&output);
    assert!(body.contains("after the list"), "{body}");
    assert!(
        nodes(&doc)
            .iter()
            .any(|node| node.get("t").and_then(Json::as_str) == Some("error")),
        "{body}"
    );
}

/// A row-selection action with a dialog is a dialog after the list, naming the list, with the action's form; one with no
/// dialog is its form after the list, naming the list (it was left out, so the terminal had no way to it).
#[test]
fn a_row_selection_action_is_a_dialog_of_its_list() {
    let output = render(
        "row-actions",
        &format!(
            r#"<screen require-authentication="false"><actions><script>{ROWS}</script></actions><widgets>
            <form-list name="Sel" list="rows">
                <row-selection id-field="id" parameter="ids">
                    <action condition="true"><dialog button-text="Bulk Edit" title="Edit Selected"/>
                        <form-single name="BulkForm" transition="bulk">
                            <field name="status"><default-field><text-line/></default-field></field>
                            <field name="go"><default-field><submit/></default-field></field>
                        </form-single>
                    </action>
                    <action><dialog button-text="Close"/>
                        <form-single name="CloseForm" transition="close"><field name="go"><default-field><submit/></default-field></field></form-single>
                    </action>
                    <action condition="false"><dialog button-text="Hidden"/>
                        <form-single name="HiddenForm" transition="hidden"><field name="go"><default-field><submit/></default-field></field></form-single>
                    </action>
                    <action condition="noSuchAction.call()"><dialog button-text="Broken"/>
                        <form-single name="BrokenForm" transition="broken"><field name="go"><default-field><submit/></default-field></field></form-single>
                    </action>
                    <action><form-single name="TagForm" transition="tag">
                        <field name="tag"><default-field><text-line default-value="reviewed"/></default-field></field>
                        <field name="go"><default-field title="Tag selected"><submit/></default-field></field>
                    </form-single></action>
                    <action condition="false"><form-single name="UntagForm" transition="untag"><field name="go"><default-field><submit/></default-field></field></form-single></action>
                </row-selection>
                <field name="name"><default-field><display/></default-field></field>
            </form-list>
        </widgets></screen>"#
        ),
        BTreeMap::new(),
    );
    let body = output.body_text();
    assert!(!body.contains("HiddenForm") && !body.contains("BrokenForm"), "{body}");
    let doc = document(&output);
    let list = list_named(&doc, "Sel");
    assert_eq!(list["rows"][0]["selectId"], json!("a1"));
    assert_eq!(list["rowSelection"]["parameter"], json!("ids"));
    let dialogs: Vec<_> = nodes(&doc)
        .into_iter()
        .filter(|node| node.get("t").and_then(Json::as_str) == Some("dialog"))
        .collect();
    assert_eq!(dialogs.len(), 2, "{doc}");
    assert_eq!(dialogs[0]["list"], list["id"]);
    assert_eq!(dialogs[0]["title"], json!("Edit Selected"));
    assert_eq!(dialogs[0]["button"], json!("Bulk Edit"));
    assert_eq!(dialogs[0]["c"][0]["t"], json!("form"));
    assert_eq!(dialogs[0]["c"][0]["name"], json!("BulkForm"));
    assert_eq!(dialogs[0]["c"][0]["c"][0]["name"], json!("status"));
    assert_eq!(dialogs[1]["title"], json!("Close"));
    let forms: Vec<_> = nodes(&doc)
        .into_iter()
        .filter(|node| node.get("t").and_then(Json::as_str) == Some("form") && node.get("list").is_some())
        .collect();
    assert_eq!(forms.len(), 1, "{doc}");
    assert_eq!(forms[0]["name"], json!("TagForm"));
    assert_eq!(forms[0]["list"], list["id"]);
    assert!(!body.contains("UntagForm"), "{body}");
    let model = client_model(&body);
    assert!(model.c.iter().any(|node| matches!(
        node,
        moqui_tui::Node::Dialog { list, .. } if list == "Sel"
    )));
}

/// A row-selection whose condition is false, or fails to evaluate, is left out: no rowSelection, no selectId on a row and no
/// action dialogs, as a list without one; a board whose move-condition is false has no move URL.
#[test]
fn a_row_selection_condition_and_a_board_move_condition_turn_them_off() {
    let list_xml = |name: &str, condition: &str| {
        format!(
            r#"<form-list name="{name}" list="rows" views="list,board">
                <row-selection id-field="id" parameter="ids" condition="{condition}">
                    <action><dialog button-text="Bulk {name}"/>
                        <form-single name="Bulk{name}" transition="bulk"><field name="go"><default-field><submit/></default-field></field></form-single>
                    </action>
                </row-selection>
                <view-board group-field="name" transition="move" move-condition="{condition}"/>
                <field name="name"><default-field><display/></default-field></field>
            </form-list>"#
        )
    };
    let output = render(
        "row-selection-condition",
        &format!(
            r#"<screen require-authentication="false"><transition name="move"><default-response type="none"/></transition>
            <actions><script>{ROWS}; canBulk = true</script></actions><widgets>{}{}{}</widgets></screen>"#,
            list_xml("On", "canBulk"),
            list_xml("Off", "!canBulk"),
            list_xml("Bad", "noSuchThing.call()")
        ),
        BTreeMap::new(),
    );
    let body = output.body_text();
    let doc = document(&output);
    let on = list_named(&doc, "On");
    assert_eq!(on["rowSelection"]["parameter"], json!("ids"), "{body}");
    assert_eq!(on["rows"][0]["selectId"], json!("a1"), "{body}");
    assert!(
        on["views"]["board"]["move"]
            .as_str()
            .is_some_and(|url| url.ends_with("/move")),
        "{body}"
    );
    for name in ["Off", "Bad"] {
        let off = list_named(&doc, name);
        assert!(off.get("rowSelection").is_none(), "{body}");
        assert!(off["rows"][0].get("selectId").is_none(), "{body}");
        assert_eq!(off["views"]["board"]["move"], json!(""), "{body}");
    }
    let dialogs: Vec<_> = nodes(&doc)
        .into_iter()
        .filter(|node| node.get("t").and_then(Json::as_str) == Some("dialog"))
        .collect();
    assert_eq!(dialogs.len(), 1, "{doc}");
    assert_eq!(dialogs[0]["button"], json!("Bulk On"));
    let model = client_model(&body);
    let selecting: Vec<_> = client_nodes(&model)
        .into_iter()
        .filter_map(|node| match node {
            moqui_tui::Node::FormList { list } => Some((list.id.clone(), list.row_selection.is_some())),
            _ => None,
        })
        .collect();
    assert_eq!(selecting.iter().filter(|(_, on)| *on).count(), 1, "{selecting:?}");
}

/// A board's column-labels titles the columns it names over their descriptions, an empty column of column-order too, from a
/// `${}` map, value:title pairs or a `${}` list of pairs; a column it leaves out, or gives an empty title, keeps its
/// description, a value that names an Object member (constructor) is no title, and an expression that fails leaves every
/// column its description.
#[test]
fn a_boards_column_labels_title_its_columns() {
    let context = super::qvt::status_context();
    let _entered = context.enter();
    let body = make_render(context.factory())
        .root_screen(qvt_render_dir().join("views-status.xml").to_string_lossy().into_owned())
        .screen_path("")
        .render_mode("tui")
        .render()
        .unwrap_or_else(|err| panic!("views-status: {err}"))
        .body_text();
    let doc: Json = serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    let titles = |name: &str| -> Vec<(String, String)> {
        list_named(&doc, name)["views"]["board"]["groups"]
            .as_array()
            .unwrap_or_else(|| panic!("no board groups of {name} in {body}"))
            .iter()
            .map(|group| {
                let text = |key: &str| group[key].as_str().unwrap_or("").to_string();
                (text("value"), text("label"))
            })
            .collect()
    };
    let title = |value: &str, label: &str| (value.to_string(), label.to_string());
    let labelled = titles("Labelled");
    for expected in [
        title("EsNotStarted", "Draft"),
        title("EsRunning", "Released"),
        title("EsComplete", "Complete"),
        title("ZZ_UNKNOWN", "ZZ_UNKNOWN"),
    ] {
        assert!(labelled.contains(&expected), "{expected:?} in {labelled:?}");
    }
    let paired = titles("Paired");
    for expected in [
        title("EsRunning", "Going"),
        title("EsComplete", "Complete"),
        title("ZZ_UNKNOWN", "Unknown"),
    ] {
        assert!(paired.contains(&expected), "{expected:?} in {paired:?}");
    }
    let members = titles("Members");
    for expected in [
        title("constructor", "constructor"),
        title("toString", "Text"),
        title("EsRunning", "Going"),
    ] {
        assert!(members.contains(&expected), "{expected:?} in {members:?}");
    }
    assert!(titles("Failed").contains(&title("EsRunning", "Running")), "{body}");
    client_model(&body);
}

/// The exports of a list are URLs of the screen in the export's mode (with the current parameters, which
/// `a_list_gives_the_users_saved_finds` shows), and Show All is the screen without a page limit; the column choice lists
/// the fields that have no column.
#[test]
fn a_list_gives_its_exports_and_columns() {
    let output = render(
        "exports",
        &format!(
            r#"<screen require-authentication="false"><actions><script>{ROWS}</script></actions><widgets>
            <form-list name="Exp" list="rows" show-csv-button="true" show-xlsx-button="true" show-text-button="true"
                    show-pdf-button="true" show-all-button="true" select-columns="true">
                <field name="name"><header-field title="Name"/><default-field><display/></default-field></field>
                <field name="qty"><default-field><display/></default-field></field>
                <field name="extra"><default-field title="More"><display/></default-field></field>
                <field name="hid"><default-field><hidden/></default-field></field>
                <form-list-column><field-ref name="name"/></form-list-column>
                <form-list-column><field-ref name="qty"/></form-list-column>
            </form-list>
            <form-list name="Bare" list="rows"><field name="name"><default-field><display/></default-field></field></form-list>
        </widgets></screen>"#
        ),
        BTreeMap::new(),
    );
    let body = output.body_text();
    let doc = document(&output);
    let list = list_named(&doc, "Exp");
    let exports = list["exports"].as_array().unwrap();
    let kinds: Vec<&str> = exports.iter().map(|item| item["kind"].as_str().unwrap()).collect();
    for kind in ["csv", "text", "pdf", "all"] {
        assert!(kinds.contains(&kind), "{kind} in {exports:?}");
    }
    // the spreadsheet export is an Office Open XML file, named so (PUR-UI-005)
    let xlsx = exports.iter().find(|item| item["kind"] == json!("xlsx"));
    assert_eq!(
        xlsx.map(|item| item["label"].clone()),
        Some(json!("XLSX")),
        "{exports:?}"
    );
    let url = |kind: &str| {
        exports
            .iter()
            .find(|item| item["kind"] == json!(kind))
            .and_then(|item| item["url"].as_str())
            .unwrap()
            .to_string()
    };
    for part in [
        "renderMode=csv",
        "pageNoLimit=true",
        "lastStandalone=true",
        "saveFilename=Exp.csv",
    ] {
        assert!(url("csv").contains(part), "{part} in {}", url("csv"));
    }
    assert!(url("csv").starts_with('/'), "{}", url("csv"));
    for part in ["renderMode=text", "lineCharacters=132", "saveFilename=Exp.txt"] {
        assert!(url("text").contains(part), "{part} in {}", url("text"));
    }
    // Print is the page as a PDF under /fop, Java's MoquiFopServlet, with every row
    assert!(url("pdf").starts_with("/fop/"), "{}", url("pdf"));
    assert!(
        url("pdf").contains("pageNoLimit=true") && !url("pdf").contains("renderMode"),
        "{}",
        url("pdf")
    );
    assert!(url("all").contains("pageNoLimit=true"), "{}", url("all"));
    let all = exports.iter().find(|item| item["kind"] == json!("all")).unwrap();
    assert_eq!(all["label"], json!("Show All"));
    let columns = &list["selectColumns"];
    assert!(
        columns["url"].as_str().unwrap().ends_with("formSelectColumns"),
        "{columns}"
    );
    assert_eq!(columns["formLocation"], json!("Exp"));
    assert_eq!(
        columns["shown"],
        json!([[{"name": "name", "title": "Name"}], [{"name": "qty", "title": "Qty"}]])
    );
    assert_eq!(columns["hidden"], json!([{"name": "extra", "title": "More"}]));
    assert_eq!(columns["parameters"], json!({}));
    let bare = list_named(&doc, "Bare");
    for key in ["exports", "selectColumns", "savedFinds"] {
        assert!(bare.get(key).is_none(), "{key} in {bare:?}");
    }
    // a list whose columns the user may choose is in a fragment of its own
    let model = client_model(&body);
    let exp = client_nodes(&model)
        .into_iter()
        .find_map(|node| match node {
            moqui_tui::Node::FormList { list } if list.name == "Exp" => Some(list),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{:?}", model.c));
    assert_eq!(exp.select_columns.unwrap().hidden.len(), 1);
    assert!(exp.exports.len() >= 4);
}

/// A list's column chooser offers no field its hide condition hides, as the list shows no column for it (477f9e89; a
/// money column for a user without financial read), in each mode's own chooser: ScreenHtml's dialog, ScreenQvt's tree
/// and ScreenTui's `selectColumns`. A column titled "" is offered by its field's name, not as a blank (round 2 terminal
/// fixes).
#[test]
fn a_column_chooser_leaves_out_a_field_its_hide_hides() {
    let xml = format!(
        r#"<screen require-authentication="false"><actions><script>{ROWS}</script></actions><widgets>
            <form-list name="Cols" list="rows" select-columns="true">
                <field name="name"><header-field title="Name"/><default-field><display/></default-field></field>
                <field name="extra"><default-field title="Offered field"><display/></default-field></field>
                <field name="rate" hide="1 == 1"><default-field title="Hidden rate"><display/></default-field></field>
                <field name="unitCost"><default-field title=""><display/></default-field></field>
                <form-list-column><field-ref name="name"/><field-ref name="rate"/></form-list-column>
            </form-list>
        </widgets></screen>"#
    );
    for mode in ["html", "qvt"] {
        let body = render_in("column-chooser", mode, &xml).body_text();
        assert!(body.contains("Offered field"), "{mode}: {body}");
        assert!(!body.contains("Hidden rate"), "{mode}: {body}");
    }
    let doc = document(&render_in("column-chooser", "tui", &xml));
    // nor does the header of a column it shares with others say its title
    assert_eq!(list_named(&doc, "Cols")["columns"][0]["title"], "Name", "{doc}");
    let columns = &list_named(&doc, "Cols")["selectColumns"];
    assert_eq!(
        columns["hidden"],
        json!([{"name": "extra", "title": "Offered field"}, {"name": "unitCost", "title": "Unit Cost"}]),
        "{columns}"
    );
}

/// A row's button-menu (a More of row actions) gives the row its items, each with its own condition, as the row's links
/// are; it was dropped, and Pause, Resume and End with it (ACC-UI-036).
#[test]
fn a_button_menu_in_a_list_cell_gives_the_row_its_items() {
    let xml = format!(
        r#"<screen require-authentication="false"><transition name="update"><default-response url="."/></transition>
        <actions><script>{ROWS}</script></actions><widgets>
            <form-list name="Rows" list="rows" skip-form="true">
                <field name="name"><default-field><display/></default-field></field>
                <field name="actions"><default-field title="">
                    <link url="update" text="Run now" link-type="hidden-form"/>
                    <button-menu text="More">
                        <link url="update" text="Pause row" link-type="hidden-form"/>
                        <link url="update" text="End row" link-type="hidden-form" condition="false"/>
                    </button-menu>
                    <button-menu text="Hidden menu" condition="false">
                        <link url="update" text="Never shown" link-type="hidden-form"/>
                    </button-menu>
                </default-field></field>
            </form-list>
        </widgets></screen>"#
    );
    let output = render("row-menu", &xml, BTreeMap::new());
    let doc = document(&output);
    let list = list_named(&doc, "Rows");
    let row = list["rows"][0].to_string();
    assert!(row.contains("Run now"), "{row}");
    assert!(row.contains("Pause row"), "{row}");
    assert!(!row.contains("End row"), "{row}");
    assert!(!row.contains("Never shown"), "{row}");
}

/// A single form's field whose hide expression holds is not drawn in the terminal, as in qvt: it was drawn and took
/// input the transition never read (ACC-UI-023, Insights' report options showing From and Through to a report without
/// them).
#[test]
fn a_form_field_its_hide_expression_hides_is_not_drawn() {
    let xml = r#"<screen require-authentication="false"><actions><script>shown = {fromDate: false}</script></actions><widgets>
            <form-single name="Opts" transition=".">
                <field name="period"><default-field title="Period"><text-line/></default-field></field>
                <field name="fromDate" hide="!shown.fromDate"><default-field title="From"><text-line/></default-field></field>
                <field name="thruDate" hide="!shown.thruDate"><default-field title="Through"><text-line/></default-field></field>
            </form-single>
        </widgets></screen>"#;
    for mode in ["qvt", "tui"] {
        let body = render_in("form-hide", mode, xml).body_text();
        assert!(body.contains("Period"), "{mode}: {body}");
        assert!(!body.contains("\"From\"") && !body.contains(">From<"), "{mode}: {body}");
        assert!(!body.contains("Through"), "{mode}: {body}");
    }
}

/// A user's saved finds of a list: each with the URL that applies it, the user's own marked, the current find's parameters
/// and the URL that clears it.
#[test]
fn a_list_gives_the_users_saved_finds() {
    let dir = std::env::temp_dir().join(format!("moqui-tui-finds-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root")).unwrap();
    std::fs::write(
        dir.join("Root.xml"),
        r#"<screen require-authentication="false"><subscreens default-item="Find"/><widgets><subscreens-active/></widgets></screen>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("Root/Find.xml"),
        r#"<screen require-authentication="false">
            <parameter name="a"/>
            <actions><script>rows = [{a: 'A1'}]</script></actions>
            <widgets><form-list name="Rows" list="rows" saved-finds="true" select-columns="true" show-csv-button="true">
                <field name="a"><header-field title="Col A"><text-find/></header-field><default-field><display/></default-field></field>
            </form-list></widgets>
        </screen>"#,
    )
    .unwrap();
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = super::World::open("");
    world.user("ada", None);
    let mut post = super::request("POST", "/Find/formSaveFind");
    post.set_header("authorization", super::basic("ada"));
    post.set_header("content-type", "application/x-www-form-urlencoded");
    post.body = b"formLocation=Rows&a=foo&_findDescription=Mine".to_vec();
    let saved = crate::screen::serve_at(&world.factory, post, &root);
    assert_eq!(saved.status, 302, "{}", saved.body_text());
    let mut get = super::request("GET", "/Find");
    get.set_header("authorization", super::basic("ada"));
    for (name, value) in [("renderMode", "tui"), ("a", "foo"), ("pageIndex", "0")] {
        get.query.push((name.to_string(), value.to_string()));
    }
    let response = crate::screen::serve_at(&world.factory, get, &root);
    let _ = std::fs::remove_dir_all(&dir);
    let body = response.body_text();
    assert_eq!(response.status, 200, "{body}");
    let doc: Json = serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    let list = list_named(&doc, "Rows");
    let finds = &list["savedFinds"];
    assert!(
        finds["saveUrl"].as_str().unwrap().ends_with("/Find/formSaveFind"),
        "{finds}"
    );
    assert!(finds["formLocation"].as_str().unwrap().contains("Rows"), "{finds}");
    // the find's parameters: not the page, the render mode or the find itself
    assert_eq!(finds["parameters"], json!({"a": "foo"}), "{finds}");
    assert_eq!(list["selectColumns"]["parameters"], json!({"a": "foo"}), "{list:?}");
    assert!(
        finds["clearUrl"]
            .as_str()
            .unwrap()
            .ends_with("/Find?formListFindId=_clear"),
        "{finds}"
    );
    let csv = list["exports"][0]["url"].as_str().unwrap();
    assert!(csv.contains("a=foo") && csv.contains("renderMode=csv"), "{csv}");
    let find = &finds["finds"][0];
    assert_eq!(find["name"], json!("Mine"), "{finds}");
    assert_eq!(find["mine"], json!(true));
    assert_eq!(find["active"], json!(false));
    assert_eq!(find["default"], json!(false));
    let id = find["id"].as_str().unwrap();
    assert!(
        find["url"]
            .as_str()
            .unwrap()
            .ends_with(&format!("/Find?formListFindId={id}")),
        "{find}"
    );
    let model = client_model(&body);
    let list = client_nodes(&model)
        .into_iter()
        .find_map(|node| match node {
            moqui_tui::Node::FormList { list } => Some(list),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{:?}", model.c));
    assert_eq!(list.saved_finds.unwrap().finds[0].name, "Mine");
    assert!(list.select_columns.is_some());
}

/// A tree is the URL its items load from; a button-menu holds its items; a component of a tui text gets the screen's path
/// as its base unless it names one, and a component with no name makes the text an error node.
#[test]
fn trees_button_menus_and_components() {
    let output = render(
        "structures",
        r#"<screen require-authentication="false"><transition name="treeItems"><default-response type="none"/></transition><widgets>
            <tree name="Cats" root-node-name="n" open-path="${'a/b'}"/>
            <tree name="Dogs" root-node-name="n" transition="treeItems" parameter-map="{kind:'dog'}"/>
            <button-menu text="More"><link url="/a" url-type="plain" text="A"/><link url="/b" url-type="plain" text="B"/></button-menu>
            <render-mode><text type="tui"><![CDATA[{"t":"component","name":"chart","props":{"type":"bar","series":[1,2]}}]]></text></render-mode>
            <render-mode><text type="tui"><![CDATA[{"t":"box","id":"wrap","c":[{"t":"component","name":"board","base":"/elsewhere"}]}]]></text></render-mode>
            <render-mode><text type="tui"><![CDATA[[{"t":"box","id":"b","c":[{"t":"component","props":{}}]}]]]></text></render-mode>
        </widgets></screen>"#,
        BTreeMap::new(),
    );
    let body = output.body_text();
    let doc = document(&output);
    let trees: Vec<_> = nodes(&doc)
        .into_iter()
        .filter(|node| node.get("t").and_then(Json::as_str) == Some("tree"))
        .collect();
    assert_eq!(trees[0]["id"], json!("Cats"));
    assert!(
        trees[0]["url"].as_str().unwrap().ends_with("/actions/Cats"),
        "{trees:?}"
    );
    assert_eq!(trees[0]["openPath"], json!("a/b"));
    assert!(trees[1]["url"].as_str().unwrap().ends_with("treeItems"), "{trees:?}");
    assert_eq!(trees[1]["parameters"], json!({"kind": "dog"}));
    let menu = first_of(&doc, "buttonMenu");
    assert_eq!(menu["text"], json!("More"));
    let items: Vec<&str> = menu["c"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["text"].as_str().unwrap())
        .collect();
    assert_eq!(items, ["A", "B"]);
    let components: Vec<_> = nodes(&doc)
        .into_iter()
        .filter(|node| node.get("t").and_then(Json::as_str) == Some("component"))
        .collect();
    assert_eq!(components.len(), 2, "{doc}");
    assert_eq!(components[0]["base"], json!("/"));
    assert_eq!(components[0]["props"], json!({"type": "bar", "series": [1, 2]}));
    assert_eq!(components[1]["base"], json!("/elsewhere"));
    let errors: Vec<&str> = nodes(&doc)
        .into_iter()
        .filter(|node| node.get("t").and_then(Json::as_str) == Some("error"))
        .filter_map(|node| node["text"].as_str())
        .collect();
    assert!(
        errors.len() == 1 && errors[0].contains("has a component with no name"),
        "{errors:?}"
    );
    let model = client_model(&body);
    let found = client_nodes(&model);
    assert_eq!(
        found
            .iter()
            .filter(|node| matches!(node, moqui_tui::Node::Tree { .. }))
            .count(),
        2
    );
    assert!(found.iter().any(|node| matches!(
        node,
        moqui_tui::Node::ButtonMenu { c, .. } if c.len() == 2
    )));
    assert!(found.iter().any(|node| matches!(
        node,
        moqui_tui::Node::Component { name, base, .. } if name == "chart" && base == "/"
    )));
}

fn qvt_render_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/script/testdata/screen/qvt/render")
}

/// A `nav-card` is a container of a link (the title, to the card's link), the text and its child links, a cell of the
/// dashboard; a card with no link has its title as a text, and a card or a child link whose condition is false is left out.
#[test]
fn a_nav_card_is_a_container_of_its_link_its_text_and_its_child_links() {
    let context = ExecutionContextFactory::test_context();
    let body = make_render(context.factory())
        .root_screen(qvt_render_dir().join("Dashboard.xml").to_string_lossy().into_owned())
        .screen_path("")
        .render_mode("tui")
        .render()
        .unwrap_or_else(|err| panic!("{err}"))
        .body_text();
    let doc: Json = serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    let featured = nodes(&doc)
        .into_iter()
        .find(|node| node.get("t") == Some(&json!("dashboard")) && node["id"] == json!("Featured"))
        .unwrap_or_else(|| panic!("{body}"));
    let cards = featured["c"].as_array().unwrap();
    assert_eq!(cards.len(), 3, "{body}");
    let parts = |card: &Json| -> Vec<(String, String, String)> {
        card["c"]
            .as_array()
            .unwrap()
            .iter()
            .map(|node| {
                let text = |key: &str| node.get(key).and_then(Json::as_str).unwrap_or("").to_string();
                (text("t"), text("text"), text("url"))
            })
            .collect()
    };
    let part = |t: &str, text: &str, url: &str| (t.to_string(), text.to_string(), url.to_string());
    assert_eq!(cards[0]["t"], json!("container"));
    assert_eq!(
        parts(&cards[0]),
        [
            part("link", "Orders", "/Orders"),
            part("text", "Find {{x}} & open orders", ""),
            part("link", "Open ones", "/Orders?statusId=Open"),
            part("link", "Help", "https://example.com/help"),
        ]
    );
    assert_eq!(parts(&cards[1]), [part("link", "Late", "https://example.com/late")]);
    assert_eq!(
        parts(&cards[2]),
        [part("text", "Counted", ""), part("text", "42 open", "")]
    );
    assert!(!body.contains("Hidden"), "{body}");
    // the client reads every node
    client_model(&body);
}

/// A `status-chip` (Big-Reviews1 5.1) is a strong text whose tone is its color, among the widgets and in a list's cells; a
/// color that is no color name is grey-7, a filled one (a record's key) has no tone, and a chip with no text or a false
/// condition is left out.
#[test]
fn a_status_chip_is_a_strong_text_in_its_tone() {
    let context = ExecutionContextFactory::test_context();
    let body = make_render(context.factory())
        .root_screen(qvt_render_dir().join("StatusChips.xml").to_string_lossy().into_owned())
        .screen_path("")
        .render_mode("tui")
        .render()
        .unwrap_or_else(|err| panic!("{err}"))
        .body_text();
    let doc: Json = serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    let texts: Vec<(String, String, String)> = nodes(&doc)
        .into_iter()
        .filter(|node| node.get("t") == Some(&json!("text")) && node.contains_key("tone"))
        .map(|node| {
            let text = |key: &str| node.get(key).and_then(Json::as_str).unwrap_or("").to_string();
            (text("text"), text("style"), text("tone"))
        })
        .collect();
    let part = |text: &str, tone: &str| (text.to_string(), "strong".to_string(), tone.to_string());
    assert_eq!(
        texts,
        [
            part("Released", "primary"),
            part("Overdue", "negative"),
            part("Approved", "positive"),
            part("On {{hold}} & <b>", "grey-7"),
        ],
        "{body}"
    );
    let key = nodes(&doc)
        .into_iter()
        .find(|node| node.get("id") == Some(&json!("RecordKey")))
        .unwrap_or_else(|| panic!("{body}"));
    assert_eq!(key.get("text"), Some(&json!("RK-100")), "{body}");
    assert_eq!(key.get("style"), Some(&json!("strong")), "{body}");
    assert!(!key.contains_key("tone"), "{body}");
    assert!(!body.contains("Hidden chip") && !body.contains("onclick"), "{body}");
    let model = client_model(&body);
    assert!(client_nodes(&model).iter().any(|node| matches!(
        node,
        moqui_tui::Node::Text { text, tone, .. } if text == "Released" && tone == "primary"
    )));
}

/// A `number-card` carries its `link` as the card's url, resolved as a screen link is (a path below this screen with
/// its query, another address as it is); a card with no link has an empty url. The macro once read a `url` attribute
/// the element does not have, so no card was a link in the terminal.
#[test]
fn a_number_card_carries_its_link() {
    let context = ExecutionContextFactory::test_context();
    let body = make_render(context.factory())
        .root_screen(qvt_render_dir().join("Dashboard.xml").to_string_lossy().into_owned())
        .screen_path("")
        .render_mode("tui")
        .render()
        .unwrap_or_else(|err| panic!("{err}"))
        .body_text();
    let doc: Json = serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    let cards: Vec<(String, String)> = nodes(&doc)
        .into_iter()
        .filter(|node| node.get("t") == Some(&json!("numberCard")))
        .map(|node| {
            let text = |key: &str| node.get(key).and_then(Json::as_str).unwrap_or("").to_string();
            (text("title"), text("url"))
        })
        .collect();
    let card = |title: &str, url: &str| (title.to_string(), url.to_string());
    assert_eq!(
        cards,
        [
            card("Open orders", "/Orders?statusId=Open"),
            card("Late shipments", "https://example.com/late"),
            card("Revenue {{x}} & more", ""),
            card("Plain", ""),
            card("Held orders", "/Orders?statusId=Held"),
        ],
        "{body}"
    );
    client_model(&body);
}

/// A parent level asked for alone, as the terminal asks for each level, holds an empty active node: the level under it is
/// the client's next request, so a parent with no default item is not an error (Tools' ServiceJob, Security).
#[test]
fn a_parent_level_alone_has_an_empty_active_node() {
    let dir = std::env::temp_dir().join(format!("moqui-tui-parent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/Parent")).unwrap();
    std::fs::write(
        dir.join("Root.xml"),
        r#"<screen require-authentication="false"><widgets><subscreens-active/></widgets></screen>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("Root/Parent.xml"),
        r#"<screen require-authentication="false"><widgets><label text="Above"/><subscreens-active/></widgets></screen>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("Root/Parent/Child.xml"),
        r#"<screen require-authentication="false"><widgets><label text="Leaf"/></widgets></screen>"#,
    )
    .unwrap();
    let context = ExecutionContextFactory::test_context();
    let render_at = |path: &str| {
        make_render(context.factory())
            .root_screen(dir.join("Root.xml").to_string_lossy().into_owned())
            .screen_path(path)
            .render_mode("tui")
            .render()
            .unwrap_or_else(|err| panic!("{path}: {err}"))
            .body_text()
    };
    let parent = render_at("Parent.tui");
    let child = render_at("Parent/Child");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!parent.contains("Tried to render subscreen"), "{parent}");
    let doc: Json = serde_json::from_str(&parent).unwrap_or_else(|err| panic!("{err}: {parent}"));
    assert_eq!(first_of(&doc, "active")["c"], json!([]), "{parent}");
    assert!(parent.contains("Above"), "{parent}");
    assert!(child.contains("Leaf") && !child.contains("Above"), "{child}");
}

/// A menu paired with a separate active widget keeps the nearest tabs without duplicating its content.
#[test]
fn a_separate_subscreen_menu_keeps_nested_navigation_and_renders_content_once() {
    let dir = std::env::temp_dir().join(format!("moqui-tui-paired-menu-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Root.xml"),
        format!(
            r#"<screen require-authentication="false"><subscreens>
            <subscreens-item name="Stock" location="{}" menu-index="1"/>
            <subscreens-item name="Other" location="{}" menu-index="2"/>
        </subscreens><widgets><subscreens-panel id="Outer" type="tab"/></widgets></screen>"#,
            dir.join("Stock.xml").display(),
            dir.join("Other.xml").display()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("Stock.xml"),
        format!(
            r#"<screen require-authentication="false"><subscreens>
            <subscreens-item name="Summary" location="{}" menu-index="1"/>
            <subscreens-item name="Projection" location="{}" menu-index="2"/>
            <subscreens-item name="Policy" location="{}" menu-index="3"/>
        </subscreens><widgets><subscreens-menu id="InventoryTabs" type="tab"/>
            <subscreens-active/></widgets></screen>"#,
            dir.join("Summary.xml").display(),
            dir.join("Projection.xml").display(),
            dir.join("Policy.xml").display()
        ),
    )
    .unwrap();
    for name in ["Other", "Summary", "Projection", "Policy"] {
        std::fs::write(
            dir.join(format!("{name}.xml")),
            format!(
                r#"<screen require-authentication="false"><widgets><label text="Content {name}"/></widgets></screen>"#
            ),
        )
        .unwrap();
    }
    let context = ExecutionContextFactory::test_context();
    let output = make_render(context.factory())
        .root_screen(dir.join("Root.xml").to_string_lossy().into_owned())
        .screen_path("Stock/Projection")
        .render_mode("tui")
        .parameters(BTreeMap::from([("lastStandalone".to_string(), Value::I64(3))]))
        .render()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let doc = document(&output);
    let menu = nodes(&doc)
        .into_iter()
        .find(|node| node.get("id") == Some(&json!("InventoryTabs")))
        .unwrap_or_else(|| panic!("nested menu missing: {doc}"));
    assert_eq!(menu["t"], json!("subscreens"));
    assert_eq!(menu["kind"], json!("tab"));
    let items = menu["items"].as_array().unwrap();
    let titles: Vec<_> = items.iter().map(|item| item["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Summary", "Projection", "Policy"]);
    assert_eq!(items[1]["active"], json!(true));
    assert!(items[2]["url"].as_str().unwrap().contains("/Stock/Policy"));
    assert_eq!(menu["c"], json!([]), "the separate active widget owns the content");
    assert_eq!(output.body_text().matches("Content Projection").count(), 1);
    client_model(&output.body_text());
}

/// A form-single field whose widget is a link carries the field's title, so the client draws it as the field's label
/// (MaintenanceRequestParts' "Equipment or facility"); the label that stands in for the link when it is not shown is
/// not a second, empty line; a link in a field with no title stays a plain link.
#[test]
fn a_form_fields_link_carries_the_fields_title() {
    let output = render(
        "field-link-title",
        r#"<screen require-authentication="false"><actions><set field="fault" from="({targetId:'L3', targetName:'Lathe 3'})"/></actions>
            <widgets><form-single name="Facts" map="fault">
                <field name="targetName"><default-field title="Equipment or facility">
                    <link url="/asset" url-type="plain" text="${fault.targetName}" link-type="anchor" condition="fault.targetId"/>
                    <label text="None named yet" condition="!fault.targetId"/>
                </default-field></field>
                <field name="other"><default-field><link url="/other" url-type="plain" text="Other"/></default-field></field>
                <field name="note"><default-field title="Note"><label text="Hidden note" condition="false"/></default-field></field>
            </form-single></widgets>
        </screen>"#,
        BTreeMap::new(),
    );
    let doc = document(&output);
    let all = nodes(&doc);
    let link = all
        .iter()
        .find(|node| node.get("text") == Some(&json!("Lathe 3")))
        .unwrap_or_else(|| panic!("{doc}"));
    assert_eq!(link["t"], json!("link"));
    assert_eq!(link["label"], json!("Equipment or facility"), "{doc}");
    let other = all
        .iter()
        .find(|node| node.get("text") == Some(&json!("Other")))
        .unwrap_or_else(|| panic!("{doc}"));
    assert!(other.get("label").is_none(), "{doc}");
    let titles: Vec<&Json> = all
        .iter()
        .filter(|node| node.get("t") == Some(&json!("field")))
        .map(|node| &node["title"])
        .collect();
    // the target's label is left out beside its link; a label alone in its field keeps the field's line
    assert_eq!(titles, [&json!("Note")], "{doc}");
    client_model(&output.body_text());
}

/// The envelope gives each level's menu title beside its name, for the breadcrumb: the parent's item menu-title, else the
/// screen's default-menu-title (expanded), else the pretty name of its file.
#[test]
fn the_envelope_gives_each_levels_menu_title() {
    let dir = std::env::temp_dir().join(format!("moqui-tui-path-titles-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Root.xml"),
        format!(
            r#"<screen require-authentication="false"><subscreens>
            <subscreens-item name="BillsOfMaterials" location="{}"/>
        </subscreens><widgets><subscreens-active/></widgets></screen>"#,
            dir.join("BillsOfMaterials.xml").display()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("BillsOfMaterials.xml"),
        format!(
            r#"<screen require-authentication="false" default-menu-title="Bills of ${{'Materials'}}"><subscreens>
            <subscreens-item name="FindBom" location="{}" menu-title="Find BOM"/>
        </subscreens><widgets><subscreens-active/></widgets></screen>"#,
            dir.join("FindBom.xml").display()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("FindBom.xml"),
        r#"<screen require-authentication="false" allow-extra-path="true"><widgets><label text="Content"/>
            <label text="extra ${sri.getScreenUrlInfo().extraPathNameList.join('|')}"/>
            <label text="url ${sri.getCurrentScreenUrl().path}"/></widgets></screen>"#,
    )
    .unwrap();
    let context = ExecutionContextFactory::test_context();
    let render = |path: &str| {
        make_render(context.factory())
            .root_screen(dir.join("Root.xml").to_string_lossy().into_owned())
            .screen_path(path)
            .render_mode("tui")
            .render()
            .unwrap()
    };
    let output = render("BillsOfMaterials/FindBom");
    // an extra path's name (a wiki page) is its name decoded, a `+` kept as written and an encoded `/` inside its name;
    // a link built back from the names encodes each once
    let extra = render("BillsOfMaterials/FindBom/Getting%20started+more/a%2Fb/100%25");
    let _ = std::fs::remove_dir_all(&dir);
    let doc = document(&output);
    assert_eq!(
        doc["screen"]["pathList"],
        json!(["BillsOfMaterials", "FindBom"]),
        "{doc}"
    );
    assert_eq!(
        doc["screen"]["pathTitles"],
        json!(["Bills of Materials", "Find BOM"]),
        "{doc}"
    );
    let model = client_model(&output.body_text());
    assert_eq!(model.screen.path_titles, ["Bills of Materials", "Find BOM"]);
    let extra = document(&extra);
    assert_eq!(
        extra["screen"]["pathTitles"],
        json!(["Bills of Materials", "Find BOM", "Getting started+more", "a/b", "100%"]),
        "{extra}"
    );
    let text = extra.to_string();
    assert!(text.contains("extra Getting started+more|a/b|100%"), "{extra}");
    assert!(
        text.contains("url /BillsOfMaterials/FindBom/Getting%20started+more/a%2Fb/100%25"),
        "{extra}"
    );
}

/// A wizard or stack panel is a subscreens node like the tabs: the steps, the active one, a wizard's finish text, and the
/// active level inside.
#[test]
fn wizard_and_stack_panels_are_subscreens_nodes() {
    // The terminal asks for each level on its own (`.tui` on its last name stops the walk down the default subscreens).
    let dir = std::env::temp_dir().join(format!("moqui-tui-panels-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Root.xml"),
        format!(
            r#"<screen require-authentication="false"><subscreens>
                <subscreens-item name="Wiz" location="{}"/><subscreens-item name="Stk" location="{}"/>
            </subscreens><widgets><subscreens-active/></widgets></screen>"#,
            qvt_render_dir().join("Wizard.xml").display(),
            qvt_render_dir().join("Stack.xml").display()
        ),
    )
    .unwrap();
    let context = ExecutionContextFactory::test_context();
    let render_at = |path: &str| {
        make_render(context.factory())
            .root_screen(dir.join("Root.xml").to_string_lossy().into_owned())
            .screen_path(path)
            .render_mode("tui")
            .render()
            .unwrap_or_else(|err| panic!("{path}: {err}"))
            .body_text()
    };
    let body = render_at("Wiz.tui");
    let doc: Json = serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    let wizard = first_of(&doc, "subscreens");
    assert_eq!(wizard["kind"], json!("wizard"));
    assert_eq!(wizard["id"], json!("ImportWizard"));
    assert_eq!(wizard["finishText"], json!("Import"));
    let titles: Vec<&str> = wizard["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Source", "Mapping", "Review"]);
    assert!(
        wizard["items"][1]["url"].as_str().unwrap().ends_with("/Wiz/Mapping"),
        "{wizard:?}"
    );
    assert!(wizard["c"].is_array(), "{wizard:?}");
    assert!(!body.contains("-step\""), "{body}");
    let model = client_model(&body);
    assert!(client_nodes(&model).iter().any(|node| matches!(
        node,
        moqui_tui::Node::Subscreen { kind, finish_text, .. } if kind == "wizard" && finish_text == "Import"
    )));
    let body = render_at("Stk.tui");
    let _ = std::fs::remove_dir_all(&dir);
    let doc: Json = serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    let stack = first_of(&doc, "subscreens");
    assert_eq!(stack["kind"], json!("stack"));
    assert_eq!(stack["id"], json!("Pages"));
    assert_eq!(stack["items"].as_array().unwrap().len(), 2, "{stack:?}");
    assert!(stack.get("finishText").is_none(), "{stack:?}");
    client_model(&body);
}

/// A status-bar is the stages of the status's flow and a link per transition that posts the new status, as qvt's
/// m-status-bar: the next stage primary, an error danger, each confirming unless confirm="false"; read-only has no links;
/// no status, no stages.
#[test]
fn a_status_bar_has_its_stages_and_a_link_per_transition() {
    let context = super::qvt::status_context();
    let _entered = context.enter();
    let body = make_render(context.factory())
        .root_screen(qvt_render_dir().join("status.xml").to_string_lossy().into_owned())
        .screen_path("")
        .render_mode("tui")
        .render()
        .unwrap_or_else(|err| panic!("status: {err}"))
        .body_text();
    let doc: Json = serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    let bar = |id: &str| {
        nodes(&doc)
            .into_iter()
            .find(|node| node.get("t").and_then(Json::as_str) == Some("statusBar") && node["id"] == json!(id))
            .unwrap_or_else(|| panic!("no bar {id} in {doc}"))
    };
    let stages = |bar: &serde_json::Map<String, Json>| -> Vec<String> {
        bar["stages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|stage| {
                format!(
                    "{}:{}",
                    stage["statusId"].as_str().unwrap(),
                    stage["state"].as_str().unwrap()
                )
            })
            .collect()
    };
    let sync = bar("SyncStatus");
    assert_eq!(sync["text"], json!("Running"));
    assert_eq!(
        stages(sync),
        ["EsNotStarted:done", "EsRunning:current", "EsComplete:todo"]
    );
    let links = sync["c"].as_array().unwrap();
    let shape: Vec<String> = links
        .iter()
        .map(|link| format!("{}:{}", link["id"].as_str().unwrap(), link["btnType"].as_str().unwrap()))
        .collect();
    assert_eq!(
        shape,
        [
            "SyncStatus.EsComplete:primary",
            "SyncStatus.EsNotStarted:",
            "SyncStatus.EsOtherError:danger"
        ]
    );
    let first = &links[0];
    assert_eq!(first["text"], json!("Complete"));
    assert_eq!(first["method"], json!("post"));
    assert_eq!(first["kind"], json!("hidden-form-link"));
    assert_eq!(first["confirm"], json!("Complete: Sync S1?"));
    let url = first["url"].as_str().unwrap();
    for part in ["setStatus", "entitySyncId=S1", "statusId=EsComplete"] {
        assert!(url.contains(part), "{part} in {url}");
    }
    // the bar's shortcuts give each link its key by the status it moves to, which the terminal presses as a link's
    let keys: Vec<&str> = links
        .iter()
        .map(|link| link["shortcut"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(keys, ["p", "?", "Q"]);
    let read_only = bar("ReadOnly");
    assert_eq!(stages(read_only).len(), 3);
    assert!(read_only["c"].as_array().unwrap().is_empty(), "{read_only:?}");
    let staged = bar("Staged");
    assert!(staged["c"][0].get("shortcut").is_none(), "{staged:?}");
    assert_eq!(staged["c"][0]["id"], json!("Staged.EsRunning"));
    assert!(staged["c"][0].get("confirm").is_none(), "{staged:?}");
    let allowed = bar("Allowed");
    assert_eq!(allowed["c"].as_array().unwrap().len(), 1);
    assert!(
        allowed["c"][0]["url"]
            .as_str()
            .unwrap()
            .contains("toStatusId=EsComplete"),
        "{allowed:?}"
    );
    let none = bar("None");
    assert_eq!(none["text"], json!(""));
    assert!(none["stages"].as_array().unwrap().is_empty(), "{none:?}");
    let model = client_model(&body);
    assert!(client_nodes(&model).iter().any(|node| matches!(
        node,
        moqui_tui::Node::StatusBar { stages, c, .. } if stages.len() == 3 && c.len() == 3
    )));
    // the terminal's index takes the keys the clients do not keep (? is help, so it never acts)
    let index = moqui_tui::Index::of([&model]);
    let keyed: Vec<(char, &str)> = index
        .shortcuts
        .iter()
        .map(|key| (key.key, key.label.as_str()))
        .collect();
    assert!(
        keyed.contains(&('p', "Complete")) && keyed.contains(&('Q', "Error")),
        "{keyed:?}"
    );
}

/// A status-bar's labels title its stages, its text and the link of a transition without a name of its own (its confirmation
/// too) by status id, from pairs or an expression; a status not named and a named transition keep their words, a status that
/// names an Object member takes no inherited title, and an expression that fails leaves every stage its description.
#[test]
fn a_status_bars_labels_title_its_stages() {
    let context = super::qvt::status_context();
    let _entered = context.enter();
    let body = make_render(context.factory())
        .root_screen(
            qvt_render_dir()
                .join("status-labels.xml")
                .to_string_lossy()
                .into_owned(),
        )
        .screen_path("")
        .render_mode("tui")
        .render()
        .unwrap_or_else(|err| panic!("status-labels: {err}"))
        .body_text();
    let doc: Json = serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    let bar = |id: &str| {
        nodes(&doc)
            .into_iter()
            .find(|node| node.get("t").and_then(Json::as_str) == Some("statusBar") && node["id"] == json!(id))
            .unwrap_or_else(|| panic!("no bar {id} in {doc}"))
    };
    let labels = |bar: &serde_json::Map<String, Json>| -> Vec<String> {
        bar["stages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|stage| {
                format!(
                    "{}:{}",
                    stage["statusId"].as_str().unwrap(),
                    stage["label"].as_str().unwrap()
                )
            })
            .collect()
    };
    let paired = bar("Paired");
    assert_eq!(paired["text"], json!("Going"));
    assert_eq!(
        labels(paired),
        ["EsNotStarted:Not Started", "EsRunning:Going", "EsComplete:Done"]
    );
    let links: Vec<String> = paired["c"]
        .as_array()
        .unwrap()
        .iter()
        .map(|link| {
            format!(
                "{}|{}",
                link["text"].as_str().unwrap(),
                link["confirm"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(links, ["Done|Done: Sync S1?", "Reset|Reset: Sync S1?"]);
    assert_eq!(bar("Mapped")["text"], json!("Released"));
    assert!(
        labels(bar("Mapped")).contains(&"EsComplete:Complete".to_string()),
        "{body}"
    );
    assert!(
        labels(bar("Listed")).contains(&"EsComplete:Finished".to_string()),
        "{body}"
    );
    assert_eq!(bar("Listed")["text"], json!("Under way"));
    assert_eq!(bar("Failed")["text"], json!("Running"));
    assert_eq!(
        labels(bar("Failed")),
        ["EsNotStarted:Not Started", "EsRunning:Running", "EsComplete:Complete"]
    );
    assert_eq!(bar("Member")["text"], json!("toString"));
    assert_eq!(bar("Builder")["text"], json!("Builder"));
    client_model(&body);
}

/// The screenDoc transition answers a terminal (renderMode=tui) with the document as an html node: blocks and links.
#[test]
fn a_screen_document_for_the_terminal_is_an_html_node() {
    let dir = std::env::temp_dir().join(format!("moqui-tui-doc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Doc.xml"),
        r#"<screen require-authentication="false"><widgets><label text="body"/></widgets></screen>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("Help.html"),
        r#"<h1>Help</h1><p>Read <a href="/apps/more">more</a> here.</p>"#,
    )
    .unwrap();
    let root = dir.join("Doc.xml").to_string_lossy().into_owned();
    let world = super::World::open("");
    let mut row = world.facade.make_value("moqui.screen.ScreenDocument").unwrap();
    row.set("screenLocation", Value::string(root.clone()));
    row.set("docIndex", Value::I64(1));
    row.set("docTitle", Value::string("Help"));
    row.set(
        "docLocation",
        Value::string(dir.join("Help.html").to_string_lossy().into_owned()),
    );
    row.create(&world.facade).unwrap();
    let ask = |query: &[(&str, &str)]| {
        let mut get = super::request("GET", "/screenDoc");
        for (name, value) in query {
            get.query.push(((*name).to_string(), (*value).to_string()));
        }
        crate::screen::serve_at(&world.factory, get, &root)
    };
    let response = ask(&[("docIndex", "1"), ("renderMode", "tui")]);
    let body = response.body_text();
    assert_eq!(response.status, 200, "{body}");
    assert!(
        response
            .header("content-type")
            .unwrap_or("")
            .starts_with("application/json"),
        "{:?}",
        response.headers
    );
    let node: Json = serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    assert_eq!(node["t"], json!("html"));
    assert_eq!(node["id"], json!("screenDoc"));
    assert_eq!(node["blocks"][0], json!({"kind": "h1", "text": "Help"}));
    assert!(node["blocks"][1]["text"].as_str().unwrap().contains("more"), "{node}");
    assert_eq!(node["links"][0]["url"], json!("/apps/more"));
    let parsed: moqui_tui::Node = serde_json::from_value(node).unwrap();
    assert!(matches!(parsed, moqui_tui::Node::Html { ref links, .. } if links.len() == 1));
    let html = ask(&[("docIndex", "1")]);
    assert!(html.header("content-type").unwrap_or("").starts_with("text/html"));
    assert!(html.body_text().contains("<h1>Help</h1>"), "{}", html.body_text());
    let missing = ask(&[("docIndex", "9"), ("renderMode", "tui")]);
    assert_eq!(missing.status, 404, "{}", missing.body_text());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A link to a transition, asked for as a `tui` level (Tools' Run Job), answers its redirect as JSON with the messages
/// the transition left: the terminal's next request has no session to keep them in for the screen it goes to.
#[test]
fn a_transition_asked_for_in_tui_answers_its_redirect_as_json() {
    let dir = std::env::temp_dir().join(format!("moqui-tui-redirect-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Root.xml"),
        r#"<screen require-authentication="false">
            <transition name="runIt"><actions><script>ec.message.addMessage("Ran it")</script></actions>
                <default-response url="."><parameter name="thing" value="one"/></default-response></transition>
            <widgets><label text="Root"/></widgets></screen>"#,
    )
    .unwrap();
    let context = ExecutionContextFactory::test_context();
    let output = make_render(context.factory())
        .root_screen(dir.join("Root.xml").to_string_lossy().into_owned())
        .screen_path("runIt")
        .render_mode("tui")
        .render()
        .unwrap_or_else(|err| panic!("{err}"));
    let _ = std::fs::remove_dir_all(&dir);
    let body = output.body_text();
    assert!(!(300..400).contains(&output.status), "{} {body}", output.status);
    let doc: Json = serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    assert!(
        doc["screenUrl"].as_str().is_some_and(|url| url.contains("thing=one")),
        "{body}"
    );
    assert!(body.contains("Ran it"), "{body}");
    // url="." is the screen again, which the browser tells from another screen or record by this, not by the address
    assert_eq!(doc["screenAgain"], json!(true), "{body}");
}

/// Only a `url="."` answer says `screenAgain`: one to another screen path (a copy landing on its new record) does not.
#[test]
fn only_a_dot_url_answer_is_the_screen_again() {
    let dir = std::env::temp_dir().join(format!("moqui-tui-again-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root")).unwrap();
    std::fs::write(
        dir.join("Root.xml"),
        r#"<screen require-authentication="false"><subscreens default-item="Detail"/>
            <widgets><subscreens-active/></widgets></screen>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("Root/Detail.xml"),
        r#"<screen require-authentication="false">
            <transition name="copyIt"><default-response url="../Detail"><parameter name="orderId" value="B"/></default-response></transition>
            <widgets><label text="Detail"/></widgets></screen>"#,
    )
    .unwrap();
    let context = ExecutionContextFactory::test_context();
    let output = make_render(context.factory())
        .root_screen(dir.join("Root.xml").to_string_lossy().into_owned())
        .screen_path("Detail/copyIt")
        .render_mode("tui")
        .render()
        .unwrap_or_else(|err| panic!("{err}"));
    let _ = std::fs::remove_dir_all(&dir);
    let body = output.body_text();
    let doc: Json = serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    assert!(
        doc["screenUrl"].as_str().is_some_and(|url| url.contains("orderId=B")),
        "{body}"
    );
    assert!(doc.get("screenAgain").is_none(), "{body}");
}

#[test]
fn list_views_open_the_first_navigation_link_instead_of_a_leading_row_action() {
    let output = render(
        "view-navigation-link",
        r#"<screen require-authentication="false">
            <transition name="write"><actions><set field="ran" from="true"/></actions><default-response type="none"/></transition>
            <transition name="disabled"><condition><expression>false</expression></condition><default-response type="none"/></transition>
            <actions><set field="rows" from="[{id:'R1', name:'Task one', details:true, date:'2026-10-27'}, {id:'R2', name:'Task two', details:false, date:'2026-10-28'}]"/></actions>
            <widgets><form-list name="Tasks" list="rows" skip-form="true" paginate="false" views="list,board,calendar">
                <view-board key-fields="id" title-field="name" group-field="name"/>
                <view-calendar key-fields="id" title-field="name" start-field="date"/>
                <field name="done"><default-field>
                    <link url="/done" url-type="plain" link-type="hidden-form-link" text="Done"/>
                    <link url="/hidden" url-type="plain" link-type="hidden-form" text="Hidden"/>
                    <link url="write" link-type="anchor" text="Write"/>
                    <link url="write" text="Post"/>
                    <link url="disabled" text="Disabled"/>
                    <link url="" url-type="plain" text="Empty"/>
                </default-field></field>
                <field name="name"><conditional-field condition="details">
                    <link url="." text="Here"><parameter name="id"/></link>
                    <link url="/detail" url-type="plain" text="${name}"><parameter name="id"/></link>
                    <link url="/related" url-type="plain" text="Related"/>
                </conditional-field><default-field><display/></default-field></field>
            </form-list></widgets>
        </screen>"#,
        BTreeMap::new(),
    );
    let doc = document(&output);
    let list = list_named(&doc, "Tasks");
    let here = nodes(&doc)
        .into_iter()
        .find(|node| node.get("text") == Some(&json!("Here")))
        .unwrap_or_else(|| panic!("the link back: {doc}"));
    assert!(
        here["url"].as_str().is_some_and(|url| url.starts_with("/?id=R1")),
        "{doc}"
    );
    for view in ["board", "calendar"] {
        let rows = &list["views"][view][if view == "calendar" { "events" } else { "rows" }];
        // the link back to this screen comes first, but a card opens the one to another screen
        assert_eq!(rows[0]["_open"], json!("/detail?id=R1"), "{doc}");
        assert_eq!(rows[1]["_open"], json!(""), "{doc}");
    }
    let model = client_model(&output.body_text());
    let row_list = client_nodes(&model)
        .into_iter()
        .find_map(|node| match node {
            moqui_tui::Node::FormList { list } if list.name == "Tasks" => Some(list),
            _ => None,
        })
        .expect("Tasks list");
    assert_eq!(moqui_tui::row_link(&row_list.rows[0]), Some("/detail?id=R1"));
    assert_eq!(moqui_tui::row_link(&row_list.rows[1]), None);
}

/// A list with a `view-tree` (style-guide §3.15) has the tree among its views: the page's rows with their key, parent, label, the
/// other columns' text and the roll-ups, and the titles of each; the client swaps the list for the `tree` component when that
/// view is chosen. A board of `group-fields` only groups by the first.
#[test]
fn a_tree_view_is_the_rows_with_their_parents_and_a_board_groups_by_the_first_group_field() {
    let xml = r#"<screen require-authentication="false">
        <transition name="moveNode"><default-response type="none"/></transition>
        <actions>
            <set field="nodeList" from="[{nodeId: 'N2', parentId: 'N1', label: 'Sign-in', owner: 'Bo', totalPoints: 8},
                {nodeId: 'N1', parentId: null, label: 'Portal', owner: 'Ada', totalPoints: 10}]"/>
        </actions>
        <widgets>
            <form-list name="Outline" list="nodeList" views="tree,list,board" paginate="false" skip-form="true">
                <view-tree parent-field="parentId" rollup-fields="totalPoints" transition="moveNode"/>
                <view-board group-fields="owner,label"/>
                <field name="nodeId"><default-field><hidden/></default-field></field>
                <field name="label"><default-field title="Item"><display/></default-field></field>
                <field name="owner"><default-field title="Owner"><display/></default-field></field>
                <field name="totalPoints"><default-field title="Total points"><display/></default-field></field>
            </form-list>
        </widgets>
    </screen>"#;
    let output = render("tree-view", xml, BTreeMap::new());
    let body = output.body_text();
    let doc = document(&output);
    let list = list_named(&doc, "Outline");
    let views = &list["views"];
    assert_eq!(views["kinds"], json!(["tree", "list", "board"]), "{body}");
    assert_eq!(views["chosen"], json!("tree"), "{body}");
    let tree = &views["tree"];
    assert_eq!(tree["columns"], json!(["Item", "Owner"]), "{body}");
    assert_eq!(tree["rollups"], json!(["Total points"]), "{body}");
    let first = &tree["rows"][0];
    assert_eq!(
        [
            &first["key"],
            &first["parent"],
            &first["label"],
            &first["tc"],
            &first["tr"]
        ],
        [
            &json!("N2"),
            &json!("N1"),
            &json!("Sign-in"),
            &json!(["Bo"]),
            &json!(["8"])
        ],
        "{body}"
    );
    assert_eq!(tree["rows"][1]["parent"], json!(""), "{body}");
    assert_eq!(views["board"]["rows"][0]["group"], json!("Bo"), "{body}");
    // the client reads it, and the tree component draws the outline
    let model = client_model(&body);
    let found = client_nodes(&model).into_iter().find_map(|node| match node {
        moqui_tui::Node::FormList { list } if list.id.ends_with("Outline") => list.views.map(|views| views.tree),
        _ => None,
    });
    let props = found.expect("the list's tree");
    let lines: Vec<String> = moqui_tui::find_component("tree")
        .expect("the tree component")
        .lines(&props, &moqui_tui::ComponentState::default(), 60, false)
        .iter()
        .map(moqui_tui::line_text)
        .collect();
    assert!(
        lines[1].starts_with("- Portal") && lines[2].starts_with("    Sign-in"),
        "{lines:?}"
    );
}

/// A list with a `view-lanes` has its steps in order among its views, each with its lane, its cells' text and where it leads (an
/// arrow of `previous-field` too), and what a move posts; the `lanes` component draws them.
#[test]
fn a_lanes_view_is_the_steps_in_order_with_their_lane_and_arrows() {
    let xml = r#"<screen require-authentication="false">
        <transition name="move"><default-response type="none"/></transition>
        <actions>
            <set field="stepList" from="[{stepId: 'S1', actor: 'Buyer', name: 'Asks', no: '4a', next: [{id: 'S2', label: 'Or', style: 'dotted'}]},
                {stepId: 'S2', actor: 'Seller', name: 'Offers', owner: 'Bo'}, {stepId: 'S3', actor: 'Buyer', name: 'Orders', before: 'S2'}]"/>
        </actions>
        <widgets>
            <form-list name="Steps" list="stepList" views="lanes,list" paginate="false" skip-form="true">
                <hidden-parameters><parameter name="storyId" value="ST"/></hidden-parameters>
                <view-lanes lane-field="actor" lane-order="Buyer,Seller,Bank" parameter-name="toActor" card-title-field="name" number-field="no" card-fields="owner,remove" next-field="next"
                    previous-field="before" key-fields="stepId" transition="move"/>
                <field name="name"><default-field title="Step"><display/></default-field></field>
                <field name="owner"><default-field title="Owner"><display/></default-field></field>
                <field name="remove"><default-field title=""><link url="move" text="Take out" confirmation="Take it out?"/></default-field></field>
            </form-list>
        </widgets>
    </screen>"#;
    let output = render("lanes-view", xml, BTreeMap::new());
    let body = output.body_text();
    let doc = document(&output);
    let lanes = &list_named(&doc, "Steps")["views"]["lanes"];
    let values: Vec<_> = lanes["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|lane| &lane["value"])
        .collect();
    assert_eq!(values, ["Buyer", "Seller", "Bank"], "{body}");
    assert_eq!(
        lanes["rows"][0]["next"],
        json!([{"id": "S2", "label": "Or", "style": "dotted"}]),
        "{body}"
    );
    assert_eq!(lanes["rows"][1]["next"][0]["id"], json!("S3"), "{body}");
    assert_eq!(
        [
            &lanes["moveLane"],
            &lanes["moveAfter"],
            &lanes["moveFields"]["storyId"],
            &lanes["rows"][0]["keys"]["stepId"]
        ],
        [
            &json!("toActor"),
            &json!("previousSiblingId"),
            &json!("ST"),
            &json!("S1")
        ],
        "{body}"
    );
    let model = client_model(&body);
    let found = client_nodes(&model).into_iter().find_map(|node| match node {
        moqui_tui::Node::FormList { list } if list.id.ends_with("Steps") => list.views.map(|views| views.lanes),
        _ => None,
    });
    let text: Vec<String> = moqui_tui::find_component("lanes")
        .expect("the lanes component")
        .lines(
            &found.expect("the list's lanes"),
            &moqui_tui::ComponentState::default(),
            70,
            false,
        )
        .iter()
        .map(moqui_tui::line_text)
        .collect();
    let text = text.join("\n");
    for expected in [" 4a  Buyer   Asks", "Offers", "Bo", "Orders"] {
        assert!(text.contains(expected), "{expected} in {text}");
    }
    assert!(
        !text.contains("Take out"),
        "what removes a step is in the list view: {text}"
    );
}

fn render_in(label: &str, mode: &str, xml: &str) -> RenderOutput {
    let path = std::env::temp_dir().join(format!("moqui-tui-{}-{label}-{mode}.xml", std::process::id()));
    std::fs::write(&path, xml).unwrap();
    let context = ExecutionContextFactory::test_context();
    let output = make_render(context.factory())
        .root_screen(path.to_string_lossy().into_owned())
        .render_mode(mode)
        .render()
        .unwrap_or_else(|err| panic!("{label} {mode}: {err}"));
    let _ = std::fs::remove_file(&path);
    output
}

/// The `m-form`s of a qvt render by id, with the `name` of each widget inside, in order: the submit buttons and the
/// form's own name left out.
fn qvt_forms(body: &str) -> BTreeMap<String, Vec<String>> {
    let attribute = |tag: &str, name: &str| {
        let key = format!(" {name}=\"");
        tag.find(&key).map(|at| {
            let rest = &tag[at + key.len()..];
            rest[..rest.find('"').unwrap_or(rest.len())].to_string()
        })
    };
    let mut forms = BTreeMap::new();
    let mut rest = body;
    while let Some(at) = rest.find("<m-form") {
        rest = &rest[at..];
        let open_end = rest.find('>').unwrap();
        let open = &rest[..open_end];
        if !open[7..].starts_with([' ', '>']) {
            rest = &rest[7..];
            continue;
        }
        let close = rest.find("</m-form>").unwrap_or(rest.len());
        let inner = &rest[open_end..close];
        let mut names = Vec::new();
        for tag in inner.split('<').skip(1) {
            let tag = &tag[..tag.find('>').unwrap_or(tag.len())];
            if tag.starts_with("q-btn") || tag.starts_with('/') {
                continue;
            }
            if let Some(name) = attribute(&format!(" {tag}"), "name") {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        if let Some(id) = attribute(open, "id") {
            forms.insert(id, names);
        }
        rest = &rest[open_end..];
    }
    forms
}

/// What the browser names a tui form by (`domId`) and the fields it posts are the qvt render's: a form in each entry
/// of a section-iterate, a multi form-list (fields `name_N`) and a form per row (`<list>_<row>`), with `writes` where
/// the transition is not read-only (plans/archive/LLM-A2A-Assist.md 4.7). The golden is the list below, which both renders
/// must give.
#[test]
fn form_dom_ids_and_field_names_match_the_qvt_render() {
    let xml = format!(
        r#"<screen require-authentication="false">
        <transition name="saveThing"><actions><set field="saved" value="y"/></actions><default-response type="none"/></transition>
        <transition name="peek" read-only="true"><actions><set field="seen" value="y"/></actions><default-response type="none"/></transition>
        <transition name="saveRows"><actions><set field="saved" value="y"/></actions><default-response type="none"/></transition>
        <transition name="saveRow"><actions><set field="saved" value="y"/></actions><default-response type="none"/></transition>
        <actions><script>{ROWS}</script></actions><widgets>
        <form-single name="EditThing" transition="saveThing">
            <field name="description"><default-field><text-line/></default-field></field>
            <field name="statusId"><default-field><drop-down><option key="A"/><option key="B"/></drop-down></default-field></field>
            <field name="submitButton"><default-field title="Save"><submit/></default-field></field>
        </form-single>
        <section-iterate name="Entries" list="['x','y']" entry="entry"><widgets>
            <form-single name="EntryNote" transition="peek">
                <field name="note"><default-field><text-line/></default-field></field>
            </form-single>
        </widgets></section-iterate>
        <form-list name="Multi" list="rows" transition="saveRows" multi="true">
            <field name="id"><default-field><hidden/></default-field></field>
            <field name="name"><default-field><text-line/></default-field></field>
            <field name="submitButton"><default-field title="Save All"><submit/></default-field></field>
        </form-list>
        <form-list name="Each" list="rows" transition="saveRow">
            <field name="id"><default-field><hidden/></default-field></field>
            <field name="name"><default-field><text-line/></default-field></field>
            <field name="go"><default-field title="Go"><submit/></default-field></field>
        </form-list>
    </widgets></screen>"#
    );
    let golden: BTreeMap<String, (Vec<String>, bool)> = [
        ("EditThing", vec!["description", "statusId"], true),
        ("EntryNote_0", vec!["note"], false),
        ("EntryNote_1", vec!["note"], false),
        ("Multi", vec!["name_0", "name_1"], true),
        ("Each_0", vec!["name"], true),
        ("Each_1", vec!["name"], true),
    ]
    .into_iter()
    .map(|(id, names, writes)| {
        (
            id.to_string(),
            (names.into_iter().map(str::to_string).collect(), writes),
        )
    })
    .collect();

    let tui = render_in("dom-ids", "tui", &xml);
    let model = client_model(&tui.body_text());
    let index = moqui_tui::Index::of([&model]);
    let tui_forms: BTreeMap<String, (Vec<String>, bool)> = index
        .forms
        .values()
        .filter(|form| !form.dom_id.is_empty())
        .map(|form| {
            let names = form
                .fields
                .iter()
                .filter_map(|id| index.fields.get(id))
                .flat_map(moqui_tui::parameter_keys)
                .map(|(name, _)| name)
                .collect();
            (form.dom_id.clone(), (names, form.writes))
        })
        .collect();
    assert_eq!(tui_forms, golden, "{}", tui.body_text());

    let qvt = render_in("dom-ids", "qvt", &xml);
    let body = qvt.body_text();
    assert_eq!(qvt.status, 200, "{body}");
    let qvt_forms = qvt_forms(&body);
    let qvt_golden: BTreeMap<String, Vec<String>> = golden
        .iter()
        .map(|(id, (names, _))| (id.clone(), names.clone()))
        .collect();
    assert_eq!(qvt_forms, qvt_golden, "{body}");
    // qvt marks the read-only transition's form, the agent's writes are the others
    for (id, (_, writes)) in &golden {
        let open = &body[body
            .find(&format!("<m-form name=\"{id}\""))
            .unwrap_or_else(|| panic!("{id}: {body}"))..];
        let open = &open[..open.find('>').unwrap()];
        assert_eq!(open.contains("read-only"), id.starts_with("EntryNote"), "{open}");
        let _ = writes;
    }

    // a link to a transition that writes says so; one to a read-only transition or a screen does not
    let links = render_in(
        "writes-links",
        "tui",
        r#"<screen require-authentication="false">
        <transition name="deleteIt"><actions><set field="gone" value="y"/></actions><default-response type="none"/></transition>
        <transition name="peek" read-only="true"><actions><set field="seen" value="y"/></actions><default-response type="none"/></transition>
        <widgets>
            <link url="deleteIt" text="Delete"/>
            <link url="peek" text="Peek"/>
            <link url="." text="Here" url-type="screen"/>
        </widgets></screen>"#,
    );
    let doc = document(&links);
    let writes: Vec<(String, bool)> = nodes(&doc)
        .into_iter()
        .filter(|node| node.get("t").and_then(Json::as_str) == Some("link"))
        .map(|node| {
            (
                node["text"].as_str().unwrap_or_default().to_string(),
                node.get("writes") == Some(&json!(true)),
            )
        })
        .collect();
    assert_eq!(
        writes,
        [
            ("Delete".to_string(), true),
            ("Peek".to_string(), false),
            ("Here".to_string(), false)
        ],
        "{doc}"
    );
}

/// A drop-down's `no-current-selected-key` given as an expression (a widget template's `${noCurrentSelectedKey ||
/// ''}`) is expanded: its value, or nothing, never the expression's text.
#[test]
fn a_no_current_selected_key_expression_is_expanded() {
    for (actions, expected) in [("", ""), (r#"<set field="dflt" value="B"/>"#, "B")] {
        let output = render(
            "no-current-key",
            &format!(
                r#"<screen require-authentication="false"><actions>{actions}</actions><widgets>
                <form-single name="Pick" transition="pick">
                    <field name="kind"><default-field><drop-down allow-empty="true" no-current-selected-key="${{dflt || ''}}">
                        <option key="A" text="Alpha"/><option key="B" text="Beta"/></drop-down></default-field></field>
                </form-single>
            </widgets></screen>"#
            ),
            BTreeMap::new(),
        );
        let body = output.body_text();
        assert!(!body.contains("dflt"), "{body}");
        let doc = document(&output);
        let field = nodes(&doc)
            .into_iter()
            .find(|node| node.get("name").and_then(Json::as_str) == Some("kind"))
            .unwrap_or_else(|| panic!("{doc}"));
        assert_eq!(field["w"]["value"], json!(expected), "{field:?}");
    }
}

/// A list column titled "" has no header, as in qvt (a column of Remove links), whether the default-field or only a
/// conditional-field says so. A cell text of several lines is one part, the array of its lines (a score per scorer),
/// which the client draws a line each, as a stacked column, and a cell is at most four lines. Epoch millis text, as a
/// time stamp reaches a script's row, shows in a display's date format, and an input keeps it, to post it as it was.
#[test]
fn an_empty_column_title_the_lines_of_a_cell_and_millis_under_a_date_format() {
    let xml = r#"<screen require-authentication="false">
        <actions><script>
            rows = [{name: 'Alpha', scores: 'one: 1\n\ntwo: 0', notes: 'a\nb\nc\nd\ne', started: '1709647629000'}]
            startedAt = '1709647629000'
        </script></actions>
        <widgets><form-list name="Rows" list="rows" skip-form="true">
            <field name="name"><default-field><display/></default-field></field>
            <field name="scores"><default-field title=""><display/></default-field></field>
            <field name="flag"><conditional-field condition="true" title=""><display text="x"/></conditional-field></field>
            <field name="started"><default-field><display format="yyyy-MM-dd"/></default-field></field>
            <field name="notes"><default-field><display/></default-field></field>
            <form-list-column><field-ref name="name"/></form-list-column>
            <form-list-column><field-ref name="scores"/></form-list-column>
            <form-list-column><field-ref name="flag"/></form-list-column>
            <form-list-column><field-ref name="started"/></form-list-column>
            <form-list-column><field-ref name="name"/><field-ref name="notes"/></form-list-column>
        </form-list>
        <form-single name="Edit">
            <field name="startedAt"><default-field><text-line format="yyyy-MM-dd"/></default-field></field>
        </form-single></widgets></screen>"#;
    let output = render("cell-lines", xml, BTreeMap::new());
    let doc = document(&output);
    let list = list_named(&doc, "Rows");
    let titles: Vec<&Json> = list["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|column| &column["title"])
        .collect();
    assert_eq!(
        titles,
        [
            &json!("Name"),
            &json!(""),
            &json!(""),
            &json!("Started"),
            &json!("Name / Notes")
        ],
        "{list:?}"
    );
    // the stacked column: the name, then the notes' lines as one part, cut to the cell's four lines
    assert_eq!(
        list["rows"][0]["cells"],
        json!([
            "Alpha",
            ["one: 1", "two: 0"],
            "x",
            "2024-03-05",
            ["Alpha", ["a", "b", "c d e"]]
        ]),
        "{list:?}"
    );
    let edit = field_named(&doc, "startedAt");
    assert_eq!(edit["w"]["value"], json!("1709647629000"), "{edit:?}");
    client_model(&output.body_text());
}

/// An agent's render (design-people PE-21): an `ai-opt-out` field of a list's row form (an input and a value it posts
/// hidden) and of a board card shows the placeholder, a section in a cell is the placeholder, and the document is one
/// the terminal client the screen tool draws with reads; the person's render of the same screen shows the text.
#[test]
fn an_agents_render_leaves_out_the_text_of_ai_opt_out_fields_of_row_forms_and_views() {
    let xml = r#"<screen require-authentication="false" default-menu-title="Cases">
        <transition name="save"><default-response type="none"/></transition>
        <actions><script>rows = [{caseId: 'C1', title: 'Visible title', reason: 'Secret reason', ref: 'Secret ref', status: 'Open'}]</script></actions>
        <widgets><form-list name="Cases" list="rows" transition="save" multi="true" id-field="caseId" views="list,board">
            <view-board group-field="status" card-title-field="title" card-fields="reason"/>
            <field name="caseId"><default-field><hidden/></default-field></field>
            <field name="title"><default-field><display/></default-field></field>
            <field name="reason" ai-opt-out="true"><default-field><text-line/></default-field></field>
            <field name="ref" ai-opt-out="true"><default-field><display also-hidden="true"/></default-field></field>
            <field name="note"><default-field><section name="Note" ai-opt-out="true"><widgets><label text="Secret note"/></widgets></section></default-field></field>
            <field name="status"><default-field><display/></default-field></field>
            <field name="submitButton"><default-field title="Save"><submit/></default-field></field>
        </form-list></widgets></screen>"#;
    let path = std::env::temp_dir().join(format!("moqui-tui-{}-ai-opt-out.xml", std::process::id()));
    std::fs::write(&path, xml).unwrap();
    let context = ExecutionContextFactory::test_context();
    let render = |origin: crate::screen::RenderOrigin| {
        make_render(context.factory())
            .root_screen(path.to_string_lossy().into_owned())
            .render_mode("tui")
            .origin(origin)
            .render()
            .unwrap_or_else(|err| panic!("{err}"))
            .body_text()
    };
    let person = render(crate::screen::RenderOrigin::Internal);
    let agent = render(crate::screen::RenderOrigin::Agent {
        agent_id: "assist".to_string(),
        run_id: None,
    });
    let _ = std::fs::remove_file(&path);
    for secret in ["Secret reason", "Secret ref", "Secret note"] {
        assert!(person.contains(secret), "{secret}: {person}");
        assert!(!agent.contains(secret), "{secret}: {agent}");
    }
    assert!(agent.contains("Visible title"), "{agent}");
    let doc: Json = serde_json::from_str(&agent).unwrap();
    let list = list_named(&doc, "Cases");
    assert_eq!(list["aiOff"], json!(["reason", "ref"]));
    let row = &list["rows"][0];
    // the row form posts its key, never the opted-out value it holds hidden
    assert_eq!(
        hidden_map(&row["hidden"]).get("caseId_0").map(String::as_str),
        Some("C1")
    );
    assert!(!hidden_map(&row["hidden"]).contains_key("ref_0"), "{row}");
    assert!(row["cells"].to_string().contains("Not shared with AI"), "{row}");
    assert_eq!(list["views"]["board"]["rows"][0]["f0"], json!("Not shared with AI"));
    client_model(&agent);
}

/// SEC-AI-94: in an agent's render a form-list found or sorted by one of its `ai-opt-out` fields (from the path's query,
/// whatever tool or canvas asked) shows no rows, so the rows a find keeps tell nothing of the field; the person's render
/// of the same request shows them.
#[test]
fn an_agents_find_by_an_ai_opt_out_field_shows_no_rows() {
    let xml = r#"<screen require-authentication="false">
        <actions><script>rows = [{caseId: 'C1', title: 'Visible title', reason: 'Secret reason'}]</script></actions>
        <widgets><form-list name="Cases" list="rows" skip-form="true">
            <field name="title"><default-field><display/></default-field></field>
            <field name="reason" ai-opt-out="true"><default-field><display/></default-field></field>
        </form-list></widgets></screen>"#;
    let path = std::env::temp_dir().join(format!("moqui-tui-{}-ai-opt-out-find.xml", std::process::id()));
    std::fs::write(&path, xml).unwrap();
    let context = ExecutionContextFactory::test_context();
    let render = |origin: crate::screen::RenderOrigin, parameters: &[(&str, &str)]| {
        let output = make_render(context.factory())
            .root_screen(path.to_string_lossy().into_owned())
            .render_mode("tui")
            .parameters(
                parameters
                    .iter()
                    .map(|(name, value)| ((*name).to_string(), Value::string(*value)))
                    .collect(),
            )
            .origin(origin)
            .render()
            .unwrap_or_else(|err| panic!("{err}"))
            .body_text();
        let doc: Json = serde_json::from_str(&output).unwrap();
        list_named(&doc, "Cases")["rows"].as_array().map_or(0, Vec::len)
    };
    let agent = || crate::screen::RenderOrigin::Agent {
        agent_id: "assist".to_string(),
        run_id: None,
    };
    let found = [("reason", "Secret"), ("reason_op", "begins")];
    assert_eq!(render(crate::screen::RenderOrigin::Internal, &found), 1);
    assert_eq!(render(agent(), &found), 0);
    assert_eq!(render(agent(), &[("orderByField", "-reason")]), 0);
    assert_eq!(render(agent(), &[("title", "Visible")]), 1);
    let _ = std::fs::remove_file(&path);
}

/// A form-list's `row-open-field` marks its field's links `open`, so the client opens the row by that link before the
/// row's first link to another screen (Monitor Logs' Surrounding entries, not the user's account); a board card opens
/// it too.
#[test]
fn a_row_open_field_marks_the_link_that_opens_the_row() {
    let output = render(
        "row-open-field",
        r#"<screen require-authentication="false"><actions><script><![CDATA[
            rows = [{id: 'L1', userId: 'john', stage: 'a'}, {id: 'L2', userId: '', stage: 'b'}]
        ]]></script></actions><widgets>
            <form-list name="Logs" list="rows" id-field="id" skip-form="true" row-open-field="context" views="list,board">
                <view-board group-field="stage" key-fields="id" card-title-field="id"/>
                <field name="userId"><default-field title="User">
                    <link condition="userId" url="/apps/user" text="${userId}" link-type="anchor" url-type="plain"/></default-field></field>
                <field name="context"><default-field title="Context">
                    <link url="/apps/context" text="Surrounding entries" link-type="anchor" url-type="plain" parameter-map="{id:id}"/></default-field></field>
            </form-list>
        </widgets></screen>"#,
        BTreeMap::new(),
    );
    let doc = document(&output);
    let list = nodes(&doc)
        .into_iter()
        .find(|node| node.get("t").and_then(Json::as_str) == Some("formList"))
        .unwrap_or_else(|| panic!("no list in {doc}"));
    let user = &list["rows"][0]["cells"][0];
    let context = &list["rows"][0]["cells"][1];
    assert_eq!(user["text"], json!("john"), "{doc}");
    assert!(user.get("open").is_none(), "{doc}");
    assert_eq!(context["open"], json!(true), "{doc}");
    let model = client_model(&output.body_text());
    let mut rows = Vec::new();
    moqui_tui::walk(&model.c, &mut |node| {
        if let moqui_tui::Node::FormList { list } = node {
            rows.extend(list.rows.clone());
        }
    });
    let (_, url) = moqui_tui::row_link_target(&rows[0], "/somewhere").expect("a link opens the row");
    assert!(url.starts_with("/apps/context"), "{url}");
    // a board card opens the same link
    assert!(output.body_text().contains(r#""_open":"/apps/context"#), "{doc}");
}

/// A column of submit buttons has no title, as qvt's header leaves it blank; `align="right"` right-aligns a column as a
/// number column is, and an explicit `left` keeps a number column left; a form-single field whose title is `""` has no
/// title, not its field name.
#[test]
fn submit_columns_are_untitled_align_is_read_and_an_empty_title_is_none() {
    let xml = r##"<screen require-authentication="false">
        <transition name="save"><default-response type="none"/></transition>
        <actions><script>rows = [{name: 'Alpha', amount: '12.50', count: 3}]</script></actions>
        <widgets><form-list name="Rows" list="rows" transition="save">
            <field name="name"><default-field><display/></default-field></field>
            <field name="amount" align="right"><default-field><display/></default-field></field>
            <field name="count" align="left"><default-field><display format="#,##0"/></default-field></field>
            <field name="submitButton"><default-field title="Update"><submit/></default-field></field>
        </form-list>
        <form-single name="Note">
            <field name="note"><default-field title=""><display text="Shipped by the framework"/></default-field></field>
        </form-single></widgets></screen>"##;
    let output = render("submit-align-title", xml, BTreeMap::new());
    let doc = document(&output);
    let list = list_named(&doc, "Rows");
    let columns = list["columns"].as_array().unwrap();
    let titles: Vec<&Json> = columns.iter().map(|column| &column["title"]).collect();
    assert_eq!(
        titles,
        [&json!("Name"), &json!("Amount"), &json!("Count"), &json!("")],
        "{list:?}"
    );
    let aligns: Vec<&Json> = columns.iter().map(|column| &column["align"]).collect();
    assert_eq!(
        aligns,
        [&Json::Null, &json!("right"), &Json::Null, &Json::Null],
        "{list:?}"
    );
    let note = field_named(&doc, "note");
    assert_eq!(note["title"], json!(""), "{note:?}");
    client_model(&output.body_text());
}

/// F7 (plans/archive/MR-Upgrade-Framework.md): `keep-open` and `keep-values` reach the terminal on a container dialog and a dynamic
/// dialog, and the index knows the dialogs that stay open with the fields they keep.
#[test]
fn a_keep_open_dialog_reaches_the_terminal_with_the_fields_it_keeps() {
    let context = ExecutionContextFactory::test_context();
    let body = make_render(context.factory())
        .root_screen(qvt_render_dir().join("entry.xml").to_string_lossy().into_owned())
        .screen_path("")
        .render_mode("tui")
        .render()
        .unwrap_or_else(|err| panic!("{err}"))
        .body_text();
    let model = client_model(&body);
    let index = moqui_tui::Index::of([&model]);
    let kept: Vec<(String, Vec<String>)> = index.keep_open.into_iter().collect();
    assert_eq!(
        kept,
        [
            (
                "AddLineDialog".to_string(),
                vec!["partyId".to_string(), "fromDate".to_string()]
            ),
            ("QuickAdd".to_string(), Vec::new()),
        ],
        "{body}"
    );
}

/// A form-list's add row and its `focus-field` (plans/archive/MR-Upgrade-Framework.md, Round 2): a last row with a transition of its
/// own is a form after the list, its fields on one row under their column titles, its hidden values posted; the screen's
/// focus is the add row's field when only it takes input in the focus-field (Lines), and the form comes back to that field,
/// or to the field the list names, after its own save (`focusField`).
#[test]
fn a_list_add_row_is_a_form_after_the_list_and_takes_the_focus_field() {
    let context = ExecutionContextFactory::test_context();
    let body = make_render(context.factory())
        .root_screen(qvt_render_dir().join("entry-list.xml").to_string_lossy().into_owned())
        .screen_path("")
        .render_mode("tui")
        .render()
        .unwrap_or_else(|err| panic!("{err}"))
        .body_text();
    let doc: serde_json::Value = serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    assert_eq!(doc["focus"], json!("Lines.productId.last"), "{body}");
    // the box's memory: the screen that holds it (a hash of its location), as the browser's memory-key
    let notes = doc["c"]
        .as_array()
        .and_then(|nodes| nodes.iter().find(|node| node["t"] == json!("box")))
        .unwrap_or_else(|| panic!("{body}"));
    assert!(
        notes["memory"]
            .as_str()
            .is_some_and(|key| key.starts_with('s') && key.len() > 2),
        "{body}"
    );
    let forms: Vec<&serde_json::Value> = doc["c"]
        .as_array()
        .map(|nodes| nodes.iter().filter(|node| node["t"] == json!("form")).collect())
        .unwrap_or_default();
    let names: Vec<&str> = forms.iter().filter_map(|form| form["name"].as_str()).collect();
    assert_eq!(names, ["Lines_last", "Counts_last"], "{body}");
    assert_eq!(forms[0]["focusField"], json!("productId"), "{body}");
    assert_eq!(forms[1]["focusField"], json!("quantity"), "{body}");
    assert!(
        forms[1]["transitionUrl"]
            .as_str()
            .is_some_and(|url| url.ends_with("/addLine")),
        "{body}"
    );
    assert!(
        forms[1]["hidden"]
            .as_array()
            .is_some_and(|hidden| hidden.contains(&json!({"name": "lineId", "value": "NEW"}))),
        "{body}"
    );
    let row = &forms[0]["c"][0];
    assert_eq!(row["t"], json!("row"), "{body}");
    let titles: Vec<&str> = row["c"]
        .as_array()
        .map(|fields| fields.iter().filter_map(|field| field["title"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(titles, ["Product", "Qty", "Add"], "{body}");
    let model = client_model(&body);
    let index = moqui_tui::Index::of([&model]);
    let form = index.forms.get("Counts.last").unwrap_or_else(|| panic!("{body}"));
    assert_eq!(form.focus_field, "Counts.quantity.last", "{body}");
}

/// Round 2 (plans/archive/MR-Upgrade-Framework.md): a `context` element reaches the terminal as its record (entity, id, the title
/// expanded) for quick create and as its state (text, numbers and booleans) for Assist; one whose id comes to nothing sends
/// nothing, and none draws.
#[test]
fn a_screen_context_reaches_the_terminal_as_its_record_and_its_state() {
    let context = ExecutionContextFactory::test_context();
    let body = make_render(context.factory())
        .root_screen(qvt_render_dir().join("shell.xml").to_string_lossy().into_owned())
        .screen_path("")
        .render_mode("tui")
        .render()
        .unwrap_or_else(|err| panic!("{err}"))
        .body_text();
    let doc: Json = serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    let records: Vec<&Json> = doc["c"]
        .as_array()
        .map(|nodes| nodes.iter().filter(|node| node["t"] == json!("context")).collect())
        .unwrap_or_default();
    assert_eq!(records.len(), 2, "{body}");
    assert_eq!(
        records[1]["state"],
        json!({"unsaved": "2", "order": "SO10023"}),
        "{body}"
    );
    assert_eq!(records[0]["state"], Json::Null, "{body}");
    assert_eq!(records[0]["entity"], json!("moqui.test.Order"), "{body}");
    assert_eq!(records[0]["record"], json!("SO10023"), "{body}");
    assert_eq!(records[0]["title"], json!("Order {{x}} & more"), "{body}");
    let model = client_model(&body);
    assert!(
        model
            .c
            .iter()
            .any(|node| matches!(node, moqui_tui::Node::Context { record, .. } if record == "SO10023")),
        "{body}"
    );
}

/// F2: the `shortcut` of a link, a container-dialog, a dynamic-dialog and a submit reaches the terminal's model, and its
/// index keeps each key with its scope: the screen's, the dialog's submit, the button menu's item; a key that is not one
/// character is dropped, and a list row's is not a key of the screen.
#[test]
fn a_shortcut_reaches_the_terminal_with_its_scope() {
    let context = ExecutionContextFactory::test_context();
    let body = make_render(context.factory())
        .root_screen(qvt_render_dir().join("keys.xml").to_string_lossy().into_owned())
        .screen_path("")
        .render_mode("tui")
        .render()
        .unwrap_or_else(|err| panic!("{err}"))
        .body_text();
    let model = client_model(&body);
    assert!(
        !body.contains("ctrl+s") && !body.contains(r#""shortcut":"x""#),
        "{body}"
    );
    let index = moqui_tui::Index::of([&model]);
    let keys: Vec<(char, String, moqui_tui::Scope, bool)> = index
        .shortcuts
        .iter()
        .map(|key| (key.key, key.label.clone(), key.scope.clone(), key.menu.is_some()))
        .collect();
    let main = moqui_tui::Scope::Main;
    let dialog = keys
        .iter()
        .find(|key| key.0 == 'w')
        .map(|key| key.2.clone())
        .unwrap_or_else(|| panic!("{keys:?}"));
    assert!(matches!(dialog, moqui_tui::Scope::Dialog(_)), "{keys:?}");
    assert_eq!(
        keys,
        [
            ('h', "Hold".to_string(), main.clone(), false),
            ('R', "Release".to_string(), main.clone(), false),
            ('d', "Edit".to_string(), main.clone(), false),
            ('w', "Save".to_string(), dialog, false),
            ('l', "Look".to_string(), main.clone(), false),
            ('y', "Clone".to_string(), main, true),
        ]
    );
}

/// The terminal pass (plans/archive/MR-Upgrade-Framework.md, Fixes from the record passes): a `display text=" "` between a list
/// cell's links adds no line of its own (the cell is its two links on one line); a `field-row-big`'s title is drawn as
/// its row's label, for fields with no titles of their own, and only when a field of the row shows.
#[test]
fn a_blank_cell_text_adds_no_line_and_a_big_rows_title_is_its_label() {
    let context = ExecutionContextFactory::test_context();
    let body = make_render(context.factory())
        .root_screen(qvt_render_dir().join("tui-rows.xml").to_string_lossy().into_owned())
        .screen_path("")
        .render_mode("tui")
        .render()
        .unwrap_or_else(|err| panic!("{err}"))
        .body_text();
    let doc: Json = serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"));
    let list = nodes(&doc)
        .into_iter()
        .find(|node| node.get("t").and_then(Json::as_str) == Some("formList"))
        .unwrap();
    let cell = &list["rows"][0]["cells"][0];
    let parts = cell.as_array().unwrap_or_else(|| panic!("{cell}"));
    assert_eq!(parts.len(), 2, "two links and no blank line: {cell}");
    assert!(parts.iter().all(|part| part["t"] == json!("link")), "{cell}");
    let row = nodes(&doc)
        .into_iter()
        .find(|node| node.get("t").and_then(Json::as_str) == Some("row"))
        .unwrap_or_else(|| panic!("no row in {doc}"));
    assert_eq!(row["c"][0]["t"], json!("text"), "{row:?}");
    assert_eq!(row["c"][0]["text"], json!("Card:"), "{row:?}");
    // a row whose fields are all ignored or hidden has no title (round 2 terminal fixes), and keeps its hidden value
    assert!(!body.contains("Phone:"), "{body}");
    let rows: Vec<_> = nodes(&doc)
        .into_iter()
        .filter(|node| node.get("t").and_then(Json::as_str) == Some("row"))
        .collect();
    assert_eq!(rows.len(), 2, "{body}");
    assert_eq!(rows[1]["c"][0]["name"], json!("contactNumber"), "{body}");
    client_model(&body);
}

/// Round 2 terminal fixes (plans/archive/MR-Upgrade-Framework.md): a list field whose conditional-field has no title is titled as
/// its column is, by its default-field ("Type"), not by its name ("Item Type Enum ID"), so the row editor labels it so;
/// and a drop-down's `required-manual-select` reaches the client, which then leaves a choice of several to the user.
#[test]
fn a_rows_field_is_titled_as_its_column_and_a_manual_select_is_marked() {
    let output = render(
        "row-titles",
        &format!(
            r#"<screen require-authentication="false">
            <transition name="saveRow"><default-response type="none"/></transition>
            <actions><script>{ROWS}</script></actions><widgets>
            <form-list name="Items" list="rows" transition="saveRow">
                <field name="id"><default-field><hidden/></default-field></field>
                <field name="itemTypeEnumId">
                    <header-field><drop-down allow-empty="true"><option key="A" text="A"/></drop-down></header-field>
                    <conditional-field condition="true"><drop-down><option key="A" text="A"/></drop-down></conditional-field>
                    <default-field title="Type"><display/></default-field>
                </field>
                <field name="go"><default-field title="Go"><submit/></default-field></field>
            </form-list>
            <form-single name="Pick" transition="saveRow">
                <field name="kind"><default-field><drop-down required-manual-select="true">
                    <option key="A" text="A"/><option key="B" text="B"/></drop-down></default-field></field>
            </form-single>
        </widgets></screen>"#
        ),
        BTreeMap::new(),
    );
    let doc = document(&output);
    let items = list_named(&doc, "Items");
    assert_eq!(items["columns"][0]["title"], json!("Type"), "{items:?}");
    let cell = &items["rows"][0]["cells"][0];
    assert_eq!(cell["t"], json!("field"), "{cell}");
    assert_eq!(cell["title"], json!("Type"), "{cell}");
    let kind = field_named(&doc, "kind");
    assert_eq!(kind["w"]["requiredManualSelect"], json!(true), "{kind:?}");
}

/// Round 2 terminal fixes, after review: qvt's render gives a drop-down with no value its first option only as the
/// browser's m-drop-down does when mounted: a `required-manual-select` of more than one option is left for the user.
#[test]
fn a_qvt_manual_select_of_several_options_is_left_empty() {
    let xml = format!(
        r#"<screen require-authentication="false"><actions><script>{ROWS}</script></actions><widgets>
            <form-list name="Picks" list="rows" skip-form="true">
                <field name="several"><default-field><drop-down required-manual-select="true">
                    <option key="SevA" text="Several A"/><option key="SevB" text="Several B"/></drop-down></default-field></field>
                <field name="single"><default-field><drop-down required-manual-select="true">
                    <option key="OneA" text="One A"/></drop-down></default-field></field>
                <field name="plain"><default-field><drop-down>
                    <option key="PlainA" text="Plain A"/><option key="PlainB" text="Plain B"/></drop-down></default-field></field>
            </form-list>
        </widgets></screen>"#
    );
    let body = render_in("manual-select", "qvt", &xml).body_text();
    assert!(!body.contains(r#"model-value="SevA""#), "{body}");
    assert!(body.contains(r#"model-value="OneA""#), "{body}");
    assert!(body.contains(r#"model-value="PlainA""#), "{body}");
}
