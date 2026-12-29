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

//! A `<text-line input-type="number"/>`: a browser's number input takes and sends a plain number (`65000.5`) in every
//! locale, and shows an empty field for one with the user's separators. What a form writes, sent back untouched, is the
//! same number to a service that takes a `BigDecimal` and to a script that reads the text.

use std::path::PathBuf;

use moqui_lib::object::{to_plain_string, Value};

use super::forms::{cookies, form_post, token_of, with_cookies};
use super::{request, World};
use crate::screen::serve_at;
use crate::web::WebRequest;

const SERVICES: &str = r##"<services>
    <service verb="save" noun="Numbers" authenticate="false">
        <in-parameters>
            <parameter name="amount" type="BigDecimal"/>
            <parameter name="rate" type="BigDecimal"><number-range min="0" max="100000"/></parameter>
            <parameter name="weight" type="BigDecimal"/>
            <parameter name="count" type="Integer"/>
            <parameter name="shown" type="BigDecimal" format="#,##0.00"/>
            <parameter name="total" type="BigDecimal"/>
        </in-parameters>
        <out-parameters><parameter name="read"/></out-parameters>
        <actions><script>read = [amount, rate, weight, count, shown, total].join(' ')</script></actions>
    </service>
</services>"##;

const SCREEN: &str = r##"<screen require-authentication="false">
    <transition name="save">
        <actions>
            <script>plain = [amount, rate, weight, count, shown].map(text => toDecimal(text).toString()).join(' ')</script>
            <service-call name="save#Numbers" in-map="context" out-map="saved"/>
            <script>ec.web.sendJsonResponse({plain: plain, read: saved.read})</script>
        </actions>
        <default-response type="none"/>
    </transition>
    <transition name="refuse">
        <actions><script>ec.message.addValidationError('Numbers', 'amount', 'save#Numbers', 'Not that much')</script></actions>
        <default-response url="."/><error-response url="."/>
    </transition>
    <actions><script>
        fieldValues = {amount: toDecimal('65000.00'), rate: toDecimal('65000.5'), weight: toDecimal('1.234'),
            shown: toDecimal('1234.567'), total: toDecimal('65000.5')}
    </script></actions>
    <widgets>
        <form-single name="Numbers" transition="save">
            <field name="amount"><default-field><text-line input-type="number"/></default-field></field>
            <field name="rate"><default-field validate-service="save#Numbers"><text-line input-type="number"/></default-field></field>
            <field name="weight"><default-field><text-line input-type="number"/></default-field></field>
            <field name="count"><default-field><text-line input-type="number" default-value="${60000 + 5000}"/></default-field></field>
            <field name="shown"><default-field><text-line input-type="number" format="#,##0.00"/></default-field></field>
            <field name="total"><default-field><text-line input-mode="tel"/></default-field></field>
        </form-single>
    </widgets>
</screen>"##;

const FIELDS: [&str; 6] = ["amount", "rate", "weight", "count", "shown", "total"];

struct Site(PathBuf);

impl Site {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("moqui-number-inputs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("NumberServices.xml"), SERVICES).unwrap();
        std::fs::write(dir.join("Form.xml"), SCREEN).unwrap();
        Self(dir)
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn in_locale(mut request: WebRequest, locale: &str) -> WebRequest {
    request.set_header("accept-language", locale);
    request
}

/// The value the page gives `name`: its input's in html, its entry of the form's `fields-initial` in qvt.
fn value_of(page: &str, name: &str) -> String {
    let after = |text: &str, marker: &str, end: char| {
        let from = text.find(marker)? + marker.len();
        Some(text[from..from + text[from..].find(end)?].to_string())
    };
    page.match_indices(&format!("name=\"{name}\""))
        .find_map(|(at, _)| after(&page[at..at + page[at..].find('>')?], " value=\"", '"'))
        .or_else(|| after(page, &format!("'{name}':'"), '\''))
        .unwrap_or_else(|| panic!("no {name} in {page}"))
}

#[test]
fn a_number_input_is_written_and_read_back_as_the_same_number_in_every_locale() {
    let site = Site::new("save");
    let world = World::open("");
    {
        let context = world.factory.new_context();
        let _entered = context.enter();
        let failures = crate::service::lint(&[site.0.join("NumberServices.xml")]).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    let root = site.0.join("Form.xml").to_string_lossy().into_owned();
    for (locale, total) in [("en-US", "65,000.5"), ("de-DE", "65.000,5")] {
        for mode in ["html", "qvt"] {
            let mut get = in_locale(request("GET", "/"), locale);
            get.query.push(("renderMode".into(), mode.into()));
            let page = serve_at(&world.factory, get, &root);
            let shown = page.body_text();
            let mut jar = Vec::new();
            cookies(&page, &mut jar);
            let values = FIELDS.map(|name| value_of(&shown, name));
            // a text-line of no input type keeps the user's separators
            assert_eq!(
                values,
                ["65000", "65000.5", "1.234", "65000", "1234.567", total],
                "{locale} {mode}: {shown}"
            );
            // the keys a phone shows for it, which leave it a text field
            assert!(shown.contains(r#"inputmode="tel""#), "{mode}: {shown}");
            if mode == "qvt" {
                // the browser's checks of a number input read the plain number too
                assert!(shown.contains("Number(value) &lt; 100000"), "{shown}");
                assert!(!shown.contains("$mq.parseNumber"), "{shown}");
                continue;
            }
            // sent back as the page's script sends it (sendNumbers): 1.234 is 1.2340 where a comma is the decimal separator
            let mut body = format!("moquiSessionToken={}", token_of(&shown));
            for (name, value) in FIELDS.iter().zip(&values) {
                let zero = if *name == "weight" && locale == "de-DE" {
                    "0"
                } else {
                    ""
                };
                body.push_str(&format!("&{name}={value}{zero}"));
            }
            let post = with_cookies(in_locale(form_post("/save", &body), locale), &jar);
            let answer = serve_at(&world.factory, post, &root).body_text();
            let json: serde_json::Value = serde_json::from_str(&answer).unwrap_or_else(|_| panic!("{answer}"));
            let weight = if locale == "de-DE" { "1.2340" } else { "1.234" };
            assert_eq!(
                json["plain"],
                format!("65000 65000.5 {weight} 65000 1234.567"),
                "{locale}: {answer}"
            );
            assert_eq!(
                json["read"],
                format!("65000 65000.5 {weight} 65000 1234.567 65000.5"),
                "{locale}: {answer}"
            );
        }
    }
}

/// The terminal client gets the plain number for a number input as the browser does, and what it sends back of a hidden
/// value is what the browser sends.
#[test]
fn the_terminal_client_gets_the_same_numbers() {
    fn value<'a>(node: &'a serde_json::Value, name: &str) -> Option<&'a str> {
        if node["name"] == name && node["w"].is_object() {
            return node["w"]["value"].as_str();
        }
        match node {
            serde_json::Value::Array(items) => items.iter().find_map(|item| value(item, name)),
            serde_json::Value::Object(fields) => fields.values().find_map(|item| value(item, name)),
            _ => None,
        }
    }
    let form = Site::new("terminal");
    let form_root = form.0.join("Form.xml").to_string_lossy().into_owned();
    let (record, _) = record_site("terminal-record");
    let record_root = record.0.join("Root/Record.xml").to_string_lossy().into_owned();
    let world = World::open("");
    for (locale, total, hidden) in [("en-US", "65,000.5", "1.234"), ("de-DE", "65.000,5", "1.2340")] {
        let screen = |root: &str| -> serde_json::Value {
            let mut get = in_locale(request("GET", "/"), locale);
            get.query.push(("renderMode".into(), "tui".into()));
            let body = serve_at(&world.factory, get, root).body_text();
            serde_json::from_str(&body).unwrap_or_else(|err| panic!("{err}: {body}"))
        };
        let page = screen(&form_root);
        assert_eq!(
            FIELDS.map(|name| value(&page, name).unwrap_or("none")),
            ["65000", "65000.5", "1.234", "65000", "1234.567", total],
            "{locale}: {page}"
        );
        let page = screen(&record_root);
        assert_eq!(value(&page, "testCurrencyPrecise"), Some(hidden), "{locale}: {page}");
    }
}

/// A form that comes back with an error shows what was sent, still a number the input takes.
#[test]
fn a_number_input_shows_the_number_sent_after_a_refused_save() {
    let site = Site::new("refused");
    let world = World::open("");
    let root = site.0.join("Form.xml").to_string_lossy().into_owned();
    let mut jar = Vec::new();
    let page = serve_at(&world.factory, in_locale(request("GET", "/"), "de-DE"), &root);
    cookies(&page, &mut jar);
    let body = format!(
        "moquiFormName=Numbers&amount=72000.5&weight=2.3450&moquiSessionToken={}",
        token_of(&page.body_text())
    );
    let posted = serve_at(
        &world.factory,
        with_cookies(in_locale(form_post("/refuse", &body), "de-DE"), &jar),
        &root,
    );
    assert_eq!(posted.status, 302, "{}", posted.body_text());
    cookies(&posted, &mut jar);
    let again = with_cookies(in_locale(request("GET", "/"), "de-DE"), &jar);
    let html = serve_at(&world.factory, again, &root).body_text();
    assert_eq!(
        ["amount", "weight"].map(|name| value_of(&html, name)),
        ["72000.5", "2.345"],
        "{html}"
    );
}

const ROOT: &str = r#"<screen require-authentication="false"><widgets><subscreens-active/></widgets></screen>"#;

/// A form of a record saved by an entity-auto service, which has no parameters of its own to say what is a number.
const RECORD: &str = r##"<screen require-authentication="false"STATIC>
    <transition name="save">
        <service-call name="update#moqui.test.TestEntity"/>
        <default-response type="none"/>
    </transition>
    <actions client-context="parts"><script>fieldValues = {testId: 'N1', testNumberDecimal: toDecimal('65000'), testNumberInteger: 65000,
        testCurrencyAmount: toDecimal('2.345'), testCurrencyPrecise: toDecimal('1.234'), testNumberFloat: 7.125}
        parts = [{weight: toDecimal('1.234'), code: '1.234'}]</script></actions>
    <widgets>
        <form-single name="Record" transition="save">
            <field name="testId"><default-field><hidden/></default-field></field>
            <field name="testNumberDecimal"><default-field><text-line/></default-field></field>
            <field name="testNumberInteger"><default-field><text-line/></default-field></field>
            <field name="testCurrencyAmount"><default-field><display/></default-field></field>
            <field name="testCurrencyPrecise"><default-field><hidden/></default-field></field>
            <field name="testNumberFloat"><default-field><hidden/></default-field></field>
        </form-single>
        <link url="save" text="Link" link-type="anchor"><parameter name="weight" from="toDecimal('1.234')"/></link>
    </widgets>
</screen>"##;

const RECORD_FIELDS: [&str; 5] = [
    "testNumberDecimal",
    "testNumberInteger",
    "testCurrencyAmount",
    "testCurrencyPrecise",
    "testNumberFloat",
];

fn record_site(name: &str) -> (Site, String) {
    let site = Site::new(name);
    std::fs::create_dir_all(site.0.join("Root")).unwrap();
    std::fs::write(site.0.join("Root.xml"), ROOT).unwrap();
    std::fs::write(site.0.join("Root/Record.xml"), RECORD.replace("STATIC", "")).unwrap();
    let marked = RECORD.replace("STATIC", " server-static=\"qvt\"");
    std::fs::write(site.0.join("Root/Static.xml"), marked).unwrap();
    let root = site.0.join("Root.xml").to_string_lossy().into_owned();
    (site, root)
}

/// What a page wrote, sent back untouched, is the same record: a text-line's `65.000` is 65000 to an entity-auto service
/// too, and a hidden 1.234 is not 1,234.
#[test]
fn a_record_saved_untouched_by_an_entity_auto_service_keeps_its_numbers_in_every_locale() {
    let (site, _) = record_site("record");
    let root = site.0.join("Root/Record.xml").to_string_lossy().into_owned();
    let world = World::open("");
    let mut row = world.facade.make_value("moqui.test.TestEntity").unwrap();
    row.set("testId", Value::string("N1"));
    row.create(&world.facade).unwrap();
    let stored = || {
        let row = world
            .facade
            .find("moqui.test.TestEntity")
            .unwrap()
            .eq("testId", Value::string("N1"))
            .use_cache(false)
            .one()
            .unwrap()
            .unwrap();
        RECORD_FIELDS.map(|name| {
            row.get(name)
                .map(to_plain_string)
                .unwrap_or_default()
                .parse::<f64>()
                .unwrap_or(-1.0)
        })
    };
    let numbers = [65000.0, 65000.0, 2.345, 1.234, 7.125];
    for (locale, written) in [
        ("en-US", ["65,000", "65,000", "2.345", "1.234", "7.125"]),
        ("de-DE", ["65.000", "65.000", "2.3450", "1.2340", "7.1250"]),
        ("es-US", ["65,000", "65,000", "2.345", "1.234", "7.125"]),
    ] {
        for mode in ["qvt", "html"] {
            let mut get = in_locale(request("GET", "/"), locale);
            get.query.push(("renderMode".into(), mode.into()));
            let page = serve_at(&world.factory, get, &root);
            let shown = page.body_text();
            let values = RECORD_FIELDS.map(|name| value_of(&shown, name));
            assert_eq!(values, written, "{locale} {mode}: {shown}");
            assert!(
                shown.contains(&format!("weight={}", written[3])),
                "{locale} {mode}: {shown}"
            );
            if mode == "qvt" {
                continue;
            }
            let mut jar = Vec::new();
            cookies(&page, &mut jar);
            let mut body = format!("testId=N1&moquiSessionToken={}", token_of(&shown));
            for (name, value) in RECORD_FIELDS.iter().zip(&values) {
                body.push_str(&format!("&{name}={value}"));
            }
            let post = with_cookies(in_locale(form_post("/save", &body), locale), &jar);
            let answer = serve_at(&world.factory, post, &root);
            assert!(answer.status < 400, "{locale}: {}", answer.body_text());
            assert_eq!(stored(), numbers, "{locale}: {body}");

            // a program's JSON has a program's numbers, whoever's locale it is
            let body = r#"{"testId":"N1","testNumberDecimal":"3.125","testNumberInteger":4}"#;
            let mut post = with_cookies(in_locale(form_post("/save", body), locale), &jar);
            post.set_header("content-type", "application/json");
            post.set_header("x-csrf-token", token_of(&shown));
            let answer = serve_at(&world.factory, post, &root);
            assert!(answer.status < 400, "{locale}: {}", answer.body_text());
            assert_eq!(stored()[..2], [3.125, 4.0], "{locale}");
        }
    }
}

/// The data of a server-static screen has the texts the template cannot make of a decimal it gets as plain text.
#[test]
fn a_server_static_form_shows_and_sends_its_numbers_as_the_other_modes_do() {
    let (_site, root) = record_site("static");
    let world = World::open("");
    for (locale, expected) in [
        ("en-US", vec!["65,000", "65,000"]),
        ("de-DE", vec!["1.2340", "2.3450", "65.000", "65.000", "7.1250"]),
    ] {
        let answer = serve_at(
            &world.factory,
            in_locale(request("GET", "/Static/actions"), locale),
            &root,
        );
        let package: serde_json::Value = serde_json::from_str(&answer.body_text()).unwrap();
        let mut texts: Vec<&str> = package["mqExtra_Record"]
            .as_object()
            .unwrap_or_else(|| panic!("{package}"))
            .iter()
            .filter(|(key, _)| key.starts_with("mqPlain_"))
            .map(|(_, value)| value.as_str().unwrap())
            .collect();
        texts.sort_unstable();
        assert_eq!(texts, expected, "{locale}: {package}");
        // a link of the page is made of the data's own text, at any depth, where a code that looks like a number stays as it is
        let sent = if locale == "de-DE" { "1.2340" } else { "1.234" };
        let given = &package["fieldValues"];
        assert_eq!(given["testCurrencyPrecise"], sent, "{locale}: {package}");
        assert_eq!(given["testNumberDecimal"], "65000", "{locale}: {package}");
        assert_eq!(given["testNumberFloat"], 7.125, "{locale}: {package}");
        assert_eq!(package["parts"][0]["weight"], sent, "{locale}: {package}");
        assert_eq!(package["parts"][0]["code"], "1.234", "{locale}: {package}");
    }
}
