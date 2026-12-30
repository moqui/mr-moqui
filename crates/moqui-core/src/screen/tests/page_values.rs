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

//! A link or a form in a row posts the row's values and the page keeps its own over the answer `url="."`
//! (`screen/page_values.rs`), in each render mode that builds them.

use std::collections::BTreeMap;
use std::path::PathBuf;

use moqui_lib::object::Value;
use serde_json::Value as Json;

use super::forms::form_post;
use super::{basic, request, World};
use crate::screen::page_values::PARAMETER;
use crate::screen::serve_at;
use crate::web::WebResponse;

/// A list of payments that a payment's own page has: `paymentId` is the page's record, `statusId` a limit of the list, and
/// each row has both of its own.
const PAYMENT: &str = r#"<screen>
    <parameter name="paymentId"/>
    <parameter name="statusId"/>
    <transition name="unapply"><actions><script>ec.message.addMessage('unapplied ' + paymentId + ' ' + statusId)</script></actions><default-response url="."/></transition>
    <transition name="named"><actions><set field="done" value="Y"/></actions>
        <default-response url="."><parameter name="paymentId"/></default-response></transition>
    <transition name="post"><actions><set field="statusId" value="Posted"/></actions><default-response url="."/></transition>
    <transition name="forget"><actions><set field="statusId" from="null"/></actions><default-response url="."/></transition>
    <transition name="leave"><actions><set field="done" value="Y"/></actions><default-response url="../Payment"/></transition>
    <transition name="told"><actions><script>
        ec.web.sendJsonResponse({names: Object.keys(ec.web.parameters).sort(), context: ec.context.get('moquiPageValues') || null, paymentId: paymentId})
    </script></actions><default-response type="none"/></transition>
    <transition name="look" read-only="true"><actions><set field="done" value="Y"/></actions><default-response url="."/></transition>
    <actions><script>rows = [{key: 'A', paymentId: 'P2', statusId: 'Open'}, {key: 'B', paymentId: 'P1', statusId: null}]</script></actions>
    <widgets>
        <link url="unapply" text="Page"><parameter name="statusId" value="Page"/></link>
        <form-list name="Rows" list="rows" skip-form="true">
            <field name="key"><default-field><display/></default-field></field>
            <field name="act"><default-field>
                <link url="unapply" text="Row ${key}"/>
                <link url="unapply" text="Names ${key}" parameter-map="{statusId: statusId, other: 'x'}"><parameter name="paymentId"/></link>
                <link url="look" text="Look ${key}"/>
                <link url="../Other/open" text="Other ${key}" parameter-map="{statusId: statusId}"/>
            </default-field></field>
        </form-list>
        <section-iterate name="Cards" list="rows" entry="card"><actions><set field="paymentId" from="card.paymentId"/></actions><widgets>
            <link url="unapply" text="Card ${card.key}"/>
            <link url="unapply" text="Says ${card.key}"><parameter name="statusId" from="card.statusId"/></link>
            <link url="unapply?statusId=${card.key}" text="Asks ${card.key}"/>
        </widgets></section-iterate>
    </widgets>
</screen>"#;

/// The same with forms: the page's own, one in each row of a list, in a dialog of the row and in a card.
const FORMS: &str = r#"<screen>
    <parameter name="paymentId"/>
    <parameter name="statusId"/>
    <parameter name="text"/>
    <transition name="store"><actions><set field="done" value="Y"/></actions><default-response url="."/></transition>
    <transition name="preview"><actions><set field="done" value="Y"/></actions>
        <default-response url="."><parameter name="statusId"/></default-response></transition>
    <transition name="clear"><actions><set field="text" from="null"/></actions><default-response url="."/></transition>
    <transition name="refuse"><actions><script>ec.message.addError('No')</script></actions><default-response url="."/></transition>
    <actions><script>rows = [{key: 'A', paymentId: 'P2', statusId: 'Open'}, {key: 'B', paymentId: 'P1', statusId: null}]
        record = {statusId: 'Kept'}</script></actions>
    <widgets>
        <form-single name="Own" transition="store" map="record">
            <field name="statusId"><default-field><text-line/></default-field></field>
            <field name="act"><default-field><link url="store" text="Try" link-type="hidden-form-link" parameter-map="{text: 'typed'}"/></default-field></field>
            <field name="go"><default-field><submit/></default-field></field>
        </form-single>
        <form-list name="Lines" list="rows" transition="store">
            <field name="paymentId"><default-field><hidden/></default-field></field>
            <field name="statusId"><header-field><text-find/></header-field><default-field><text-line/></default-field></field>
            <field name="more"><default-field><container-dialog id="More_${key}" button-text="More"><form-single name="More_${key}" transition="store">
                <field name="text"><default-field><text-line/></default-field></field>
                <field name="go"><default-field><submit/></default-field></field></form-single></container-dialog></default-field></field>
        </form-list>
        <section-iterate name="Cards" list="rows" entry="card"><widgets>
            <form-single name="Card_${card.key}" transition="store" map="card">
                <field name="note"><default-field><text-line/></default-field></field>
                <field name="go"><default-field><submit/></default-field></field></form-single>
        </widgets></section-iterate>
    </widgets>
</screen>"#;

/// A list that a saved find opens: `statusId` is declared, `note` is a field of the find alone.
const FOUND: &str = r#"<screen>
    <parameter name="statusId"/>
    <transition name="take"><actions><set field="done" value="Y"/></actions><default-response url="."/></transition>
    <transition name="post"><actions><set field="statusId" value="Posted"/></actions><default-response url="."/></transition>
    <transition name="clear"><actions><set field="done" value="Y"/></actions>
        <default-response url="."><parameter name="formListFindId" value="_clear"/></default-response></transition>
    <transition name="leave"><actions><set field="done" value="Y"/></actions><default-response url="../Payment"/></transition>
    <actions><script>rows = [{key: 'A', statusId: 'Open'}]</script></actions>
    <widgets>
        <label text="status:${statusId ?: ''} note:${note ?: ''} order:${orderByField ?: ''}."/>
        <form-list name="Rows" list="rows" transition="take" saved-finds="true">
            <field name="key"><header-field show-order-by="true"/><default-field><display/></default-field></field>
            <field name="statusId"><header-field><text-find/></header-field><default-field><text-line/></default-field></field>
            <field name="act"><default-field><link url="take" text="Take ${key}"/><link url="leave" text="Leave ${key}"/></default-field></field>
        </form-list>
        <section-iterate name="Bare" list="rows" entry="card"><widgets>
            <link url="take" text="Bare ${card.key}"/>
        </widgets></section-iterate>
    </widgets>
</screen>"#;

type Fields = BTreeMap<String, String>;

struct Site {
    dir: PathBuf,
    root: String,
    world: World,
}

impl Site {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("moqui-page-values-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Root")).unwrap();
        std::fs::write(
            dir.join("Root.xml"),
            r#"<screen require-authentication="false"><subscreens/><widgets><subscreens-active/></widgets></screen>"#,
        )
        .unwrap();
        std::fs::write(dir.join("Root/Payment.xml"), PAYMENT).unwrap();
        std::fs::write(dir.join("Root/Forms.xml"), FORMS).unwrap();
        std::fs::write(dir.join("Root/Found.xml"), FOUND.replace("?:", "||")).unwrap();
        std::fs::write(dir.join("Root/Other.xml"), PAYMENT.replace("\"unapply\"", "\"open\"")).unwrap();
        let world = World::open("");
        world.user("ann", None);
        let root = dir.join("Root.xml").to_string_lossy().into_owned();
        Self { dir, root, world }
    }

    fn make(&self, entity: &str, fields: &[(&str, &str)]) {
        let mut row = self.world.facade.make_value(entity).unwrap();
        for (name, value) in fields {
            row.set(*name, Value::string(*value));
        }
        row.create(&self.world.facade).unwrap();
    }

    /// A saved find of this user, by these fields and this order.
    fn find(&self, id: &str, username: &str, order: &str, fields: &[(&str, &str)]) {
        let find = ("formListFindId", id);
        self.make(
            "moqui.screen.form.FormListFind",
            &[find, ("formLocation", "x"), ("orderByField", order)],
        );
        self.make("moqui.screen.form.FormListFindUser", &[find, ("userId", username)]);
        for (name, value) in fields {
            self.make(
                "moqui.screen.form.FormListFindField",
                &[find, ("fieldName", name), ("fieldValue", value)],
            );
        }
    }

    fn page(&self, mode: &str, query: &[(&str, &str)]) -> String {
        self.page_at("/Payment", mode, query)
    }

    fn page_at(&self, path: &str, mode: &str, query: &[(&str, &str)]) -> String {
        let mut get = request("GET", &format!("{path}{}", if mode == "qvt" { ".qvt" } else { "" }));
        get.query = query
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect();
        if mode == "tui" {
            get.query.push(("renderMode".to_string(), "tui".to_string()));
        }
        get.set_header("authorization", basic("ann"));
        let response = serve_at(&self.world.factory, get, &self.root);
        assert_eq!(response.status, 200, "{}", response.body_text());
        response.body_text()
    }

    fn post(&self, transition: &str, body: &str, json: bool) -> WebResponse {
        self.post_at(&format!("/Payment/{transition}"), body, json)
    }

    fn post_at(&self, path: &str, body: &str, json: bool) -> WebResponse {
        let mut post = form_post(path, body);
        post.set_header("authorization", basic("ann"));
        if json {
            post.set_header("accept", "application/json");
        }
        serve_at(&self.world.factory, post, &self.root)
    }

    /// The answer of a post: its `screenParameters` and its `screenUrl`.
    fn answer(&self, transition: &str, fields: &Fields) -> (Json, String) {
        self.answer_at(&format!("/Payment/{transition}"), fields)
    }

    fn answer_at(&self, path: &str, fields: &Fields) -> (Json, String) {
        let response = self.post_at(path, &body_of(fields), true);
        assert!([200, 400].contains(&response.status), "{}", response.body_text());
        let answer: Json = serde_json::from_str(&response.body_text()).unwrap();
        let url = answer["screenUrl"].as_str().unwrap_or_default().to_string();
        (answer["screenParameters"].clone(), url)
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn body_of(fields: &Fields) -> String {
    let pairs: Vec<String> = fields
        .iter()
        .map(|(name, value)| format!("{name}={}", moqui_lib::string::url_encode(value)))
        .collect();
    pairs.join("&")
}

fn fields(pairs: &[(&str, &str)]) -> Fields {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
        .collect()
}

/// What the link with this text posts, as each client reads it from the page.
fn posted(mode: &str, page: &str, text: &str) -> Fields {
    let mut out = if mode == "tui" {
        let doc: Json = serde_json::from_str(page).unwrap();
        let link = find_link(&doc, text).unwrap_or_else(|| panic!("no link {text} in {page}"));
        assert_eq!(link["method"], "post", "{link}");
        let url = link["url"].as_str().unwrap();
        crate::web::form_pairs(url.split_once('?').map_or("", |(_, query)| query))
            .into_iter()
            .collect::<Fields>()
    } else {
        let forms = regex::Regex::new(r"(?s)<(m-form|form)\s.*?</(m-form|form)>").unwrap();
        // the button of a link in a list's row is in the row and names its form
        let button = regex::Regex::new(&format!(r#"<(q-btn|button)\s[^>]* form="([^"]*)"[^>]*>{text}<"#)).unwrap();
        let of_button = button.captures(page).map(|found| format!("id=\"{}\"", &found[2]));
        let input = regex::Regex::new(r#"<input[^>]*type="hidden"[^>]*name="([^"]*)"[^>]*value="([^"]*)""#).unwrap();
        let form = forms
            .find_iter(page)
            .map(|form| form.as_str())
            .find(|form| {
                of_button
                    .as_ref()
                    .map_or_else(|| form.contains(text), |id| form.contains(id))
            })
            .unwrap_or_else(|| panic!("no form of {text} in {page}"));
        input
            .captures_iter(form)
            .map(|found| {
                (
                    found[1].to_string(),
                    found[2].replace("&amp;", "&").replace("&#61;", "="),
                )
            })
            .collect()
    };
    out.remove("moquiSessionToken");
    out
}

fn find_link<'a>(node: &'a Json, text: &str) -> Option<&'a Json> {
    if node["t"] == "link" && node["text"] == text {
        return Some(node);
    }
    match node {
        Json::Array(items) => items.iter().find_map(|item| find_link(item, text)),
        Json::Object(map) => map.values().find_map(|item| find_link(item, text)),
        _ => None,
    }
}

#[test]
fn a_rows_link_says_what_the_page_was_opened_with_where_that_differs() {
    let site = Site::new("link");
    for mode in ["qvt", "html", "tui"] {
        let page = site.page(mode, &[("paymentId", "P1")]);
        let link = |text: &str| posted(mode, &page, text);
        // the row's values as before, the page's own record, and that the page had no status
        assert_eq!(
            link("Row A"),
            fields(&[
                ("paymentId", "P2"),
                ("statusId", "Open"),
                (PARAMETER, "paymentId=P1&statusId=")
            ]),
            "{mode}"
        );
        // the row has what the page has, so there is nothing to say
        assert_eq!(link("Row B"), fields(&[("paymentId", "P1")]), "{mode}");
        // a value that the link names is for the transition as well; a name the screen does not declare is not the page's
        assert_eq!(
            link("Names A"),
            fields(&[
                ("paymentId", "P2"),
                ("statusId", "Open"),
                ("other", "x"),
                (PARAMETER, "paymentId=P1&statusId=")
            ]),
            "{mode}"
        );
        // an entry of a section-iterate is a row; a link of the page itself is in none
        assert_eq!(
            link("Card A"),
            fields(&[("paymentId", "P2"), (PARAMETER, "paymentId=P1")]),
            "{mode}"
        );
        for (text, status) in [("Says A", "Open"), ("Asks A", "A")] {
            let said = (PARAMETER, "paymentId=P1&statusId=");
            assert_eq!(
                link(text),
                fields(&[("paymentId", "P2"), ("statusId", status), said]),
                "{mode}"
            );
        }
        // a transition of another screen answers with that one, opened for the row's record
        assert_eq!(
            link("Other A"),
            fields(&[("paymentId", "P2"), ("statusId", "Open")]),
            "{mode}"
        );
        assert_eq!(
            link("Page"),
            fields(&[("paymentId", "P1"), ("statusId", "Page")]),
            "{mode}"
        );
        // a link that opens an address has no place for it: the one to `look` is the only GET here
        let look = page
            .find("/look")
            .map(|at| &page[at..(at + 120).min(page.len())])
            .unwrap();
        assert!(!look.contains(PARAMETER), "{mode}: {look}");
        // a page opened with other values says those
        let page = site.page(mode, &[("paymentId", "P 9"), ("statusId", "Open")]);
        assert_eq!(posted(mode, &page, "Row A")[PARAMETER], "paymentId=P+9", "{mode}");
        assert_eq!(
            posted(mode, &page, "Row B")[PARAMETER],
            "paymentId=P+9&statusId=Open",
            "{mode}"
        );
    }
}

#[test]
fn the_answer_for_the_same_screen_has_the_pages_values_and_not_the_rows() {
    let site = Site::new("answer");
    let row = fields(&[
        ("paymentId", "P2"),
        ("statusId", "Open"),
        (PARAMETER, "paymentId=P1&statusId="),
    ]);
    // the transition has the row's record; the page that loads anew by the address of the answer keeps its own
    let response = site.post("unapply", &body_of(&row), true);
    let answer: Json = serde_json::from_str(&response.body_text()).unwrap();
    assert!(
        answer["messageInfos"].to_string().contains("unapplied P2 Open"),
        "{answer}"
    );
    assert_eq!(
        answer["screenParameters"],
        serde_json::json!({ "paymentId": "P1" }),
        "{answer}"
    );
    assert!(
        answer["screenUrl"].as_str().unwrap().ends_with("/Payment?paymentId=P1"),
        "{answer}"
    );
    let redirect = site.post("unapply", &body_of(&row), false);
    assert_eq!(redirect.status, 302, "{}", redirect.body_text());
    let location = redirect.header("Location").unwrap().to_string();
    assert!(location.ends_with("/Payment?paymentId=P1"), "{location}");

    // named by the response: the row's, and the other as before
    let (parameters, _) = site.answer("named", &row);
    assert_eq!(parameters, serde_json::json!({ "paymentId": "P2" }));
    // changed by the transition, or set to null
    let (parameters, _) = site.answer("post", &row);
    assert_eq!(
        parameters,
        serde_json::json!({ "paymentId": "P1", "statusId": "Posted" })
    );
    let opened = fields(&[
        ("paymentId", "P2"),
        ("statusId", "Open"),
        (PARAMETER, "paymentId=P1&statusId=Closed"),
    ]);
    let (parameters, _) = site.answer("unapply", &opened);
    assert_eq!(
        parameters,
        serde_json::json!({ "paymentId": "P1", "statusId": "Closed" })
    );
    let (parameters, _) = site.answer("forget", &opened);
    assert_eq!(parameters, serde_json::json!({ "paymentId": "P1" }));
    // a screen named by its path is opened for what the link posted
    let (parameters, _) = site.answer("leave", &row);
    assert_eq!(parameters, serde_json::json!({ "paymentId": "P2", "statusId": "Open" }));
    // nothing said, as from a link of the page itself or from another program: as before
    let (parameters, _) = site.answer("unapply", &fields(&[("paymentId", "P2")]));
    assert_eq!(parameters, serde_json::json!({ "paymentId": "P2" }));
}

#[test]
fn what_a_link_says_of_the_page_is_no_parameter_and_names_only_declared_ones() {
    let site = Site::new("reserved");
    let row = fields(&[("paymentId", "P2"), (PARAMETER, "paymentId=P1&other=x")]);
    let response = site.post("told", &body_of(&row), true);
    let told: Json = serde_json::from_str(&response.body_text()).unwrap();
    assert!(!told.to_string().contains(PARAMETER), "{told}");
    assert_eq!(told["context"], Json::Null, "{told}");
    assert_eq!(told["paymentId"], "P2", "{told}");
    // a name the screen does not declare is in no answer
    let (parameters, _) = site.answer("unapply", &row);
    assert_eq!(parameters, serde_json::json!({ "paymentId": "P1" }));
    // in an address it says nothing, and the page has no trace of it
    let page = site.page("html", &[("paymentId", "P1"), (PARAMETER, "paymentId=P7")]);
    assert!(!page.contains("P7"), "{page}");
    assert_eq!(posted("html", &page, "Row A")[PARAMETER], "paymentId=P1&statusId=");
}

/// A find too long for an address is posted: its values are not the address's, so no answer writes them there.
#[test]
fn a_value_the_page_got_in_a_body_is_not_put_into_the_address() {
    let site = Site::new("body");
    let mut asked = form_post("/Payment.qvt", "statusId=Secret&paymentId=P5");
    asked.query.push(("paymentId".to_string(), "P1".to_string()));
    asked.set_header("authorization", basic("ann"));
    let response = serve_at(&site.world.factory, asked, &site.root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    let link = posted("qvt", &response.body_text(), "Row A");
    assert_eq!(link[PARAMETER], "paymentId=P1&statusId=");
}

/// What a form of the page has as [`PARAMETER`], as each client reads it: `None` for none.
fn said(mode: &str, page: &str, form: &str) -> Option<String> {
    let unescape = |text: &str| {
        text.replace("&#61;", "=")
            .replace("&#39;", "'")
            .replace("&quot;", "\"")
            .replace("&amp;", "&")
    };
    if mode == "tui" {
        let doc: Json = serde_json::from_str(page).unwrap();
        // a list's forms have what is the same in each on the list; the name of a form is as it is written
        let name = match form.split('_').next().unwrap() {
            "More" => "More_${key}",
            "Card" => "Card_${card.key}",
            name => name,
        };
        let node = find_named(&doc, name).unwrap_or_else(|| panic!("no form {form} in {page}"));
        let hidden = node["hidden"].as_array()?;
        return hidden
            .iter()
            .find(|entry| entry["name"] == PARAMETER)
            .map(|entry| entry["value"].as_str().unwrap().to_string());
    }
    let form = form.replace("_row", "_");
    if mode == "qvt" {
        let start = regex::Regex::new(&format!(
            r#"<m-form\s[^>]*name="{form}(?:_\d+)?"[^>]*:fields-initial="([^"]*)""#
        ))
        .unwrap();
        let values = unescape(
            &start
                .captures(page)
                .unwrap_or_else(|| panic!("no form {form} in {page}"))[1],
        );
        let value = regex::Regex::new(&format!(r#"["']?{PARAMETER}["']?\s*:\s*["']([^"']*)["']"#)).unwrap();
        return value.captures(&values).map(|found| found[1].to_string());
    }
    let whole = regex::Regex::new(&format!(r#"(?s)<form\s[^>]*name="{form}(?:_\d+)?".*?</form>"#)).unwrap();
    let input = regex::Regex::new(&format!(r#"<input[^>]*name="{PARAMETER}"[^>]*value="([^"]*)""#)).unwrap();
    let form = whole.find(page).unwrap_or_else(|| panic!("no form {form} in {page}"));
    input.captures(form.as_str()).map(|found| unescape(&found[1]))
}

fn find_named<'a>(node: &'a Json, name: &str) -> Option<&'a Json> {
    match node {
        Json::Array(items) => items.iter().find_map(|item| find_named(item, name)),
        Json::Object(map) if map.contains_key("t") && node["name"] == name && map.contains_key("transitionUrl") => {
            Some(node)
        }
        Json::Object(map) => map.values().find_map(|item| find_named(item, name)),
        _ => None,
    }
}

#[test]
fn a_form_in_a_row_says_what_the_page_was_opened_with_and_the_pages_own_says_nothing() {
    let site = Site::new("form");
    for mode in ["qvt", "html", "tui"] {
        let page = site.page_at("/Forms", mode, &[("paymentId", "P1"), ("text", "a b")]);
        let of = |form: &str| said(mode, &page, form);
        // the list's rows and a dialog in a row: what they have fields for, and what the page has besides
        for row in ["Lines_row0", "Lines_row1"] {
            assert_eq!(
                of(row).as_deref(),
                Some("paymentId=P1&statusId=&text=a+b"),
                "{mode} {row}"
            );
        }
        // in the terminal such a form posts the row's values of the others too, so it says what the page has of each
        let more = if mode == "tui" {
            "paymentId=P1&statusId=&text=a+b"
        } else {
            "paymentId=P1&text=a+b"
        };
        assert_eq!(of("More_A").as_deref(), Some(more), "{mode}");
        // a card's form that has a field for none of them says what the page has, as it does not post it
        assert_eq!(of("Card_A").as_deref(), Some(more), "{mode}");
        // the page's own form has a record, but is in no row; nor is a link in it, which names what the page is opened for
        assert_eq!(of("Own"), None, "{mode}");
        let link = posted(mode, &page, "Try");
        assert_eq!(link.get("text").map(String::as_str), Some("typed"), "{mode}");
        // of the record's status, which goes along, it says that the page has none
        assert_eq!(link.get(PARAMETER).map(String::as_str), Some("statusId="), "{mode}");
        // nothing the page has, nothing the form could change
        let bare = site.page_at("/Forms", mode, &[]);
        let (card, more) = if mode == "tui" {
            (Some("paymentId=&statusId="), "paymentId=&statusId=&text=")
        } else {
            (None, "text=")
        };
        assert_eq!(said(mode, &bare, "Card_A").as_deref(), card, "{mode}");
        assert_eq!(said(mode, &bare, "More_A").as_deref(), Some(more), "{mode}");
    }
}

#[test]
fn the_answer_to_a_form_in_a_row_leaves_the_page_as_it_was_opened() {
    let site = Site::new("form-answer");
    let answer =
        |transition: &str, pairs: &[(&str, &str)]| site.answer_at(&format!("/Forms/{transition}"), &fields(pairs)).0;
    // what the user typed is the row's, also where the page has the value that the form had; what the form does not post stays
    let typed = [
        ("paymentId", "P1"),
        ("statusId", "Typed"),
        (PARAMETER, "paymentId=P1&statusId=Open&text=a+b"),
    ];
    let own = serde_json::json!({ "paymentId": "P1", "statusId": "Open", "text": "a b" });
    assert_eq!(answer("store", &typed), own);
    assert_eq!(answer("refuse", &typed), own);
    // a response that names it shows what was typed; what the transition sets to nothing is gone, posted or not
    assert_eq!(
        answer("preview", &typed),
        serde_json::json!({ "paymentId": "P1", "statusId": "Typed", "text": "a b" })
    );
    assert_eq!(
        answer("clear", &typed),
        serde_json::json!({ "paymentId": "P1", "statusId": "Open" })
    );
    // the page's own form: the page is opened for what it posts
    assert_eq!(
        answer("store", &[("statusId", "Typed")]),
        serde_json::json!({ "statusId": "Typed" })
    );
}

/// A page opened by a saved find stays opened by it after a row's action: the address keeps the find, not its values written
/// out, so that a find changed later goes on to apply (Review 4a, 1).
#[test]
fn a_page_opened_by_a_saved_find_stays_so_after_a_rows_action() {
    let site = Site::new("find");
    site.find("F1", "ann", "-key", &[("statusId", "Plan"), ("note", "n1")]);
    let answer = |transition: &str, fields: &Fields| site.answer_at(&format!("/Found/{transition}"), fields);
    let by_find = serde_json::json!({ "formListFindId": "F1" });
    for mode in ["qvt", "html", "tui"] {
        let page = site.page_at("/Found", mode, &[("formListFindId", "F1")]);
        assert!(page.contains("status:Plan note:n1 order:-key."), "{mode} {page}");
        let link = posted(mode, &page, "Take A");
        assert_eq!(link["statusId"], "Open", "{mode}");
        assert_eq!(link[PARAMETER], "statusId=&formListFindId=F1&orderByField=", "{mode}");
        let (parameters, url) = answer("take", &link);
        assert_eq!(parameters, by_find, "{mode}");
        assert!(url.ends_with("/Found?formListFindId=F1"), "{mode} {url}");
        // a browser that follows the redirect
        let response = site.post_at("/Found/take", &body_of(&link), false);
        let location = response.header("location").unwrap_or_default();
        assert!(location.ends_with("/Found?formListFindId=F1"), "{mode} {location}");
        // a row's form, which posts the order that the list has
        let form = said(mode, &page, "Rows_row0").unwrap();
        assert_eq!(form, "statusId=&formListFindId=F1&orderByField=", "{mode}");
        let typed = [
            ("statusId", "Typed"),
            ("orderByField", "-key"),
            (PARAMETER, form.as_str()),
        ];
        assert_eq!(answer("take", &fields(&typed)).0, by_find, "{mode}");
        // what the transition sets or its response names is the page's, and another screen has nothing of the find
        assert_eq!(
            answer("post", &fields(&typed)).0,
            serde_json::json!({ "formListFindId": "F1", "statusId": "Posted" }),
            "{mode}"
        );
        assert_eq!(answer("clear", &link).0["formListFindId"], "_clear", "{mode}");
        assert_eq!(answer("leave", &link).0.get("formListFindId"), None, "{mode}");
        // a value and an order of the address stay in it beside the find
        let own = [("formListFindId", "F1"), ("statusId", "Own"), ("orderByField", "key")];
        let page = site.page_at("/Found", mode, &own);
        let form = said(mode, &page, "Rows_row0").unwrap();
        assert_eq!(form, "statusId=Own&formListFindId=F1", "{mode}");
        let typed = [
            ("statusId", "Typed"),
            ("orderByField", "key"),
            (PARAMETER, form.as_str()),
        ];
        assert_eq!(
            answer("take", &fields(&typed)).0,
            serde_json::json!({ "formListFindId": "F1", "statusId": "Own", "orderByField": "key" }),
            "{mode}"
        );
    }
    let mut field = site
        .world
        .facade
        .find("moqui.screen.form.FormListFindField")
        .unwrap()
        .eq("fieldName", Value::string("statusId"))
        .one()
        .unwrap()
        .unwrap();
    field.set("fieldValue", Value::string("Later"));
    field.update(&site.world.facade).unwrap();
    let page = site.page_at("/Found", "html", &[("formListFindId", "F1")]);
    assert!(page.contains("status:Later note:n1"), "{page}");
}

/// A row's post makes no find apply that the page's address does not, nor the user's default one where the address has none.
#[test]
fn a_row_says_no_find_that_the_page_was_not_opened_by() {
    let site = Site::new("find-not");
    site.world.user("bob", None);
    site.find("F1", "ann", "", &[("note", "n1")]);
    site.find("F2", "bob", "", &[("note", "n2")]);
    site.find("F3", "ann", "key", &[("note", "n3")]);
    let of_row = |mode: &str, query: &[(&str, &str)], shown: &str| {
        let page = site.page_at("/Found", mode, query);
        assert!(page.contains(shown), "{mode} {query:?} {page}");
        let link = posted(mode, &page, "Take A");
        assert_eq!(
            said(mode, &page, "Rows_row0").as_ref(),
            link.get(PARAMETER),
            "{mode} {query:?}"
        );
        // a link that posts no declared parameter says no more than the find
        let bare = posted(mode, &page, "Bare A");
        (
            link[PARAMETER].clone(),
            bare.get(PARAMETER).cloned(),
            site.answer_at("/Found/take", &link).0,
        )
    };
    let nothing = serde_json::json!({});
    for mode in ["qvt", "html", "tui"] {
        // another's find, one that gives way to a value of the address, and none
        for (query, shown) in [
            (&[("formListFindId", "F2")][..], "note: "),
            (&[("formListFindId", "F1"), ("note", "own")][..], "note:own "),
            (&[][..], "note: "),
        ] {
            let (link, bare, answer) = of_row(mode, query, shown);
            assert_eq!((link.as_str(), bare), ("statusId=", None), "{mode} {query:?}");
            assert_eq!(answer, nothing, "{mode} {query:?}");
        }
        let (_, bare, _) = of_row(mode, &[("formListFindId", "F1")], "note:n1 ");
        assert_eq!(bare.as_deref(), Some("formListFindId=F1"), "{mode}");
    }
    let location = site.dir.join("Root/Found.xml").to_string_lossy().into_owned();
    site.make(
        "moqui.screen.form.FormListFindUserDefault",
        &[
            ("userId", "ann"),
            ("screenLocation", &location),
            ("formListFindId", "F3"),
        ],
    );
    for mode in ["qvt", "html", "tui"] {
        // the default opens the page again by itself, with its order; the address goes on to have none
        let (link, _, answer) = of_row(mode, &[], "note:n3 ");
        assert_eq!(link, "statusId=&orderByField=", "{mode}");
        assert_eq!(answer, nothing, "{mode}");
        // opened with no find in place of the default, it stays so
        let (link, _, answer) = of_row(mode, &[("formListFindId", "_clear")], "note: ");
        assert_eq!(link, "statusId=&formListFindId=_clear", "{mode}");
        assert_eq!(answer, serde_json::json!({ "formListFindId": "_clear" }), "{mode}");
    }
}
