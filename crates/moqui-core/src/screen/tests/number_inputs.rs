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
            <field name="total"><default-field><text-line/></default-field></field>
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
    [
        (format!("name=\"{name}\" value=\""), '"'),
        (format!("'{name}':'"), '\''),
    ]
    .iter()
    .find_map(|(marker, end)| {
        let from = page.find(marker.as_str())? + marker.len();
        Some(page[from..from + page[from..].find(*end)?].to_string())
    })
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
