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

//! What a refused submit had comes back once, in the form of the same record and in no other (`screen/sri/refused.rs`).

use std::path::PathBuf;

use super::forms::{cookies, form_post, token_of, with_cookies};
use super::{request, World};
use crate::screen::serve_at;
use crate::web::WebResponse;

/// The prices of a product, each with a form of the same name; the product's own form; one of a record that only the address
/// names; and a row form that says nothing of its record.
const PRICES: &str = r#"<screen require-authentication="false">
    <parameter name="productId"/>
    <parameter name="version"/>
    <transition name="save"><actions><script>ec.message.addError('No')</script></actions><default-response url="."/></transition>
    <actions><script>prices = [{priceId: 'A', price: 1}, {priceId: 'B', price: 2}]
        stamp = version || 'v1'</script></actions>
    <widgets>
        <section-iterate name="Prices" list="prices" entry="row"><widgets>
            <form-single name="Change" transition="save" map="row">
                <field name="priceId"><default-field><hidden/></default-field></field>
                <field name="stamp" from="stamp"><default-field><hidden/></default-field></field>
                <field name="operationKey" from="ec.user.randomString(12)"><default-field><hidden/></default-field></field>
                <field name="price"><default-field><text-line/></default-field></field>
                <field name="go"><default-field><submit/></default-field></field></form-single>
            <form-single name="Unsaid" transition="save" map="row">
                <field name="note"><default-field><text-line/></default-field></field>
                <field name="go"><default-field><submit/></default-field></field></form-single>
        </widgets></section-iterate>
        <form-single name="Shown" transition="save">
            <field name="productId"><default-field><display/></default-field></field>
            <field name="title"><default-field><text-line/></default-field></field>
            <field name="go"><default-field><submit/></default-field></field></form-single>
        <form-single name="Secret" transition="save">
            <field name="shareToken" from="'T' + productId"><default-field><hidden/></default-field></field>
            <field name="bulkKey" from="ec.context.get('productId') + String(Math.random())"><default-field><hidden/></default-field></field>
            <field name="version" from="'its own'"><default-field><hidden/></default-field></field>
            <field name="siteName"><default-field><text-line/></default-field></field>
            <field name="go"><default-field><submit/></default-field></field></form-single>
        <form-single name="Addressed" transition="save">
            <field name="text"><default-field><text-line/></default-field></field>
            <field name="go"><default-field><submit/></default-field></field></form-single>
    </widgets>
</screen>"#;

struct Site {
    dir: PathBuf,
    root: String,
    world: World,
}

impl Site {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("moqui-refused-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Root")).unwrap();
        std::fs::write(
            dir.join("Root.xml"),
            r#"<screen require-authentication="false"><subscreens/><widgets><subscreens-active/></widgets></screen>"#,
        )
        .unwrap();
        std::fs::write(dir.join("Root/Prices.xml"), PRICES).unwrap();
        let root = dir.join("Root.xml").to_string_lossy().into_owned();
        Self {
            dir,
            root,
            world: World::open(""),
        }
    }

    fn get(&self, query: &str, jar: &[(String, String)]) -> WebResponse {
        let mut get = request("GET", "/Prices");
        get.query = query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let page = serve_at(&self.world.factory, with_cookies(get, jar), &self.root);
        assert_eq!(page.status, 200, "{}", page.body_text());
        page
    }

    /// The page with the query `next` opened right after `body` was posted from the page of product P1 and refused: the values of the
    /// inputs `field`, in the page's order.
    fn after(&self, body: &str, accept: &str, next: &str, field: &str) -> Vec<String> {
        let mut jar = Vec::new();
        let page = self.get("productId=P1", &jar);
        cookies(&page, &mut jar);
        let token = token_of(&page.body_text());
        let mut post = form_post("/Prices/save", &format!("{body}&moquiSessionToken={token}"));
        post.set_header("accept", accept);
        let refused = serve_at(&self.world.factory, with_cookies(post, &jar), &self.root);
        assert!(matches!(refused.status, 302 | 400), "{}", refused.body_text());
        cookies(&refused, &mut jar);
        let shown = |jar: &[(String, String)]| inputs(&self.get(next, jar).body_text(), field);
        let first = shown(&jar);
        // once: the page loaded again has its own
        let own = shown(&jar);
        assert!(!own.iter().any(|value| value == "99"), "{own:?}");
        first
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn inputs(html: &str, name: &str) -> Vec<String> {
    let tag = regex::Regex::new("<input[^>]*>").unwrap();
    let value = regex::Regex::new("\\bvalue=\"([^\"]*)\"").unwrap();
    tag.find_iter(html)
        .filter(|input| input.as_str().contains(&format!(" name=\"{name}\"")))
        .map(|input| {
            value
                .captures(input.as_str())
                .map_or_else(String::new, |found| found[1].to_string())
        })
        .collect()
}

const HTML: &str = "text/html";
const JSON: &str = "application/json";

/// A page of the same screen after a price of row A was refused: only row A has what was typed, and each row its own key.
/// The one-time key of the form is another on each page and does not hinder it.
#[test]
fn a_refused_row_form_gives_its_values_to_no_other_row() {
    let site = Site::new("rows");
    let body = "moquiFormName=Change&priceId=A&stamp=v1&operationKey=old&price=99";
    for accept in [HTML, JSON] {
        let prices = site.after(body, accept, "productId=P1", "price");
        assert_eq!(prices, ["99", "2"], "{accept}");
        let keys = site.after(body, accept, "productId=P1", "priceId");
        assert_eq!(keys, ["A", "B"], "{accept}");
        let operation = site.after(body, accept, "productId=P1", "operationKey");
        assert!(!operation.iter().any(|key| key == "old"), "{operation:?}");
    }
}

/// A record that was changed meanwhile shows as it is now, with its version of now: the values typed over the old one do
/// not go with the new version, which would be a change that nobody saw.
#[test]
fn a_refused_form_does_not_come_back_over_a_newer_version() {
    let site = Site::new("version");
    let body = "moquiFormName=Change&priceId=A&stamp=v1&price=99";
    let next = "productId=P1&version=v2";
    assert_eq!(site.after(body, HTML, next, "price"), ["1", "2"]);
    assert_eq!(site.after(body, HTML, next, "stamp"), ["v2", "v2"]);
}

/// The page or the dialog of another record that is opened next has nothing of the refused one, whether the form shows its
/// key or only the address has it.
#[test]
fn a_refused_form_gives_its_values_to_no_other_record() {
    let site = Site::new("record");
    for (form, field) in [("Shown", "title"), ("Addressed", "text")] {
        let body = format!("moquiFormName={form}&productId=P1&{field}=99");
        for accept in [HTML, JSON] {
            let same = site.after(&body, accept, "productId=P1", field);
            assert_eq!(same, ["99"], "{form} {accept}");
            let other = site.after(&body, accept, "productId=P2", field);
            assert_eq!(other, [""], "{form} {accept}");
        }
    }
}

/// A form in a row that sends nothing of its record cannot be told from that of the next row.
#[test]
fn a_row_form_that_does_not_say_its_record_gets_nothing_back() {
    let site = Site::new("unsaid");
    let notes = site.after(
        "moquiFormName=Unsaid&productId=P1&note=99",
        HTML,
        "productId=P1",
        "note",
    );
    assert_eq!(notes, ["", ""]);
}

/// What the session never keeps of a submit, a value named like a secret, does not make the form one of another record, nor
/// does a one-time key, nor a field that has the name of a page's parameter and a value of its own.
#[test]
fn a_form_with_a_secret_or_a_name_of_the_address_gets_its_values_back() {
    let site = Site::new("secret");
    let body = "moquiFormName=Secret&shareToken=TP1&bulkKey=old&version=its+own&siteName=99";
    let next = "productId=P1&version=v1";
    assert_eq!(site.after(body, HTML, next, "siteName"), ["99"]);
    assert_eq!(site.after(body, HTML, next, "shareToken"), ["TP1"]);
    let changed = body.replace("its+own", "another");
    assert_eq!(site.after(&changed, HTML, next, "siteName"), [""]);
}
