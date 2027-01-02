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

//! A refusal in the answer of a page's transition: the words for the person, the code in `reasonCodes`
//! (`crate::web::refusal_codes`). A REST answer and an agent's render keep the code in the text.

use std::path::PathBuf;

use serde_json::json;

use super::forms::{cookies, with_cookies};
use super::{request, World};
use crate::screen::{make_render, serve_at, RenderOrigin};
use crate::web::WebResponse;

struct Site {
    dir: PathBuf,
    page: String,
    rest: String,
}

const TRANSITIONS: &str = r#"
    <transition name="refuse" require-session-token="false">
        <actions><script><![CDATA[
            ec.message.addError('Error: STATUS_FLOW_MISSING: Choose a flow')
            ec.message.addError('USD: there is no rate')
            ec.message.addError('LINE_OPEN: Close line 1\nLINE_OPEN: Close line 2')
            ec.message.addValidationError('Edit', 'title', 'save#Thing', 'VALUE_INVALID[title]: Write a title')
            ec.message.addMessage('HELD_STOCK: The lot is held', 'danger')
            ec.message.addMessage('RUN_7: moved', 'warning')
        ]]></script></actions>
        <default-response url="."/><error-response url="."/>
    </transition>
    <transition name="own" require-session-token="false">
        <actions><script>ec.web.sendJsonResponse({errors: 'Error: ROOM_GONE: Open it again',
            messageInfos: [{type: 'danger', message: 'ROOM_GONE: Open it again'}, {type: 'success', message: 'RUN_7: moved'}]})</script></actions>
        <default-response type="none"/>
    </transition>
    <transition name="again" require-session-token="false">
        <actions><script><![CDATA[
            ec.message.addError('Error: Give a reason\nTake one of the two away')
            ec.message.addError('Error: Error: Give a reason\nTake one of the two away')
        ]]></script></actions>
        <default-response url="."/><error-response url="."/>
    </transition>
    <transition name="none" require-session-token="false">
        <actions><script>ec.message.addError('Write a title')</script></actions>
        <default-response type="none"/>
    </transition>
    <transition name="ofFields" require-session-token="false">
        <actions><script><![CDATA[
            ec.message.addError('Error: VALUE_INVALID[title]: Write a title\nVALUE_INVALID[note]: Write a note\nORDER_CLOSED: The order is closed')
        ]]></script></actions>
        <default-response url="."/><error-response url="."/>
    </transition>
    <transition name="said" require-session-token="false">
        <actions><script>ec.message.addMessage('Marked as read', 'success')</script></actions>
        <default-response type="none"/>
    </transition>
    <transition name="accepted" require-session-token="false">
        <actions><script>ec.message.addMessage('Marked as read', 'success'); ec.web.response.setStatus(202)</script></actions>
        <default-response type="none"/>
    </transition>
    <transition name="empty" require-session-token="false">
        <actions><script>ec.message.addMessage('Marked as read', 'success'); ec.web.response.setStatus(204)</script></actions>
        <default-response type="none"/>
    </transition>
    <transition name="quiet" require-session-token="false">
        <actions><script>1</script></actions>
        <default-response type="none"/>
    </transition>
    <transition name="wrote" require-session-token="false">
        <actions><script>ec.message.addMessage('Marked as read'); ec.web.sendTextResponse('3 rows')</script></actions>
        <default-response type="none"/>
    </transition>
    <transition name="thrown" require-session-token="false">
        <actions><script>const error = new Error('ORDER_CLOSED: The order is closed'); error.moquiErrorKind = 'Conflict'; throw error</script></actions>
        <default-response url="."/>
    </transition>
    <transition name="passed" require-session-token="false">
        <service-call name="place#Order"/>
        <default-response url="."/><error-response url="."/>
    </transition>
    <transition name="thrownOn" require-session-token="false">
        <actions><script><![CDATA[
            ec.service.sync().name('place#Order').call()
            if (ec.message.hasError()) throw new Error(ec.message.errorsString)
        ]]></script></actions>
        <default-response url="."/>
    </transition>
    <transition name="faultOn" require-session-token="false">
        <actions><script><![CDATA[
            ec.service.sync().name('break#Order').call()
            if (ec.message.hasError()) throw new Error(ec.message.errorsString)
        ]]></script></actions>
        <default-response url="."/>
    </transition>
    <transition name="confirmed" require-session-token="false">
        <actions><script><![CDATA[
            try { UserSecurityChecks.assertRecentAuth() } catch (refused) { ec.message.addError(refused.message) }
            if (ec.message.hasError()) throw new Error(ec.message.errorsString)
        ]]></script></actions>
        <default-response url="."/>
    </transition>"#;

/// A service that refuses, one that throws its refusal on, and one with a fault.
const SERVICES: &str = r#"<services>
    <service verb="check" noun="Budget" authenticate="false" transaction="ignore"><actions><script><![CDATA[
        ec.message.addValidationError('Edit', 'amount', 'check#Budget', 'VALUE_INVALID[amount]: Write a lower amount')
        const refused = new Error('BUDGET_EXCEEDED: The order is over the budget')
        refused.moquiErrorKind = 'Conflict'
        throw refused
    ]]></script></actions></service>
    <service verb="place" noun="Order" authenticate="false" transaction="ignore"><actions><script><![CDATA[
        ec.service.sync().name('check#Budget').call()
        if (ec.message.hasError()) throw new Error(ec.message.errorsString)
    ]]></script></actions></service>
    <service verb="break" noun="Order" authenticate="false" transaction="ignore"><actions><script>null.x</script></actions></service>
</services>"#;

/// The services of [`SERVICES`], known to `world`.
fn with_services(site: &Site, world: &World) {
    let services = site.dir.join("OrderServices.xml");
    std::fs::write(&services, SERVICES).unwrap();
    let context = world.factory.new_context();
    let _entered = context.enter();
    let failures = crate::service::lint(std::slice::from_ref(&services)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
}

impl Site {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("moqui-screen-refusals-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("webroot")).unwrap();
        let write = |name: &str| {
            let file = dir.join(name);
            let screen = format!(
                r#"<screen require-authentication="false">{TRANSITIONS}
    <widgets><label text="Shown: ${{ec.web.getPageMessages().map(one => one.message).join(' ')}}"/></widgets>
</screen>"#
            );
            std::fs::write(&file, screen).unwrap();
            file.to_string_lossy().into_owned()
        };
        Self {
            page: write("Page.xml"),
            rest: write("webroot/rest.xml"),
            dir: dir.clone(),
        }
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn posted(world: &World, root: &str, path: &str, accept: &str) -> WebResponse {
    let mut post = request("POST", path);
    post.set_header("accept", accept);
    serve_at(&world.factory, post, root)
}

fn json_of(answer: &WebResponse) -> serde_json::Value {
    let text = answer.body_text();
    serde_json::from_str(&text).unwrap_or_else(|err| panic!("{err}: {text}"))
}

#[test]
fn a_pages_transition_tells_a_refusal_in_words_with_its_codes_beside_them() {
    let site = Site::new("json");
    let world = World::open("");
    let post = |path: &str| posted(&world, &site.page, path, "application/json");

    let answer = post("/refuse");
    assert_eq!(answer.status, 400);
    let refused = json_of(&answer);
    assert_eq!(
        refused["errors"],
        "Choose a flow\nUSD: there is no rate\nClose line 1\nClose line 2\nWrite a title(for field Title on form Edit of service Save Thing"
    );
    assert_eq!(refused["validationErrors"][0]["message"], "Write a title");
    assert_eq!(refused["messageInfos"][0]["message"], "The lot is held");
    assert_eq!(refused["messageInfos"][1]["message"], "RUN_7: moved");
    assert_eq!(refused["messages"], "The lot is held\nRUN_7: moved");
    assert_eq!(
        refused["reasonCodes"],
        json!(["HELD_STOCK", "STATUS_FLOW_MISSING", "LINE_OPEN", "VALUE_INVALID"])
    );

    // the errors a page's script writes itself, with none held
    let answer = post("/own");
    assert_eq!(answer.status, 200);
    let own = json_of(&answer);
    assert_eq!(own["errors"], "Open it again");
    assert_eq!(own["messageInfos"][0]["message"], "Open it again");
    assert_eq!(own["messageInfos"][1]["message"], "RUN_7: moved");
    assert_eq!(own["reasonCodes"], json!(["ROOM_GONE"]));

    let answer = post("/thrown");
    assert_eq!(answer.status, 409);
    let thrown = json_of(&answer);
    assert_eq!(thrown["errors"], "The order is closed");
    assert_eq!(thrown["reasonCodes"], json!(["ORDER_CLOSED"]));

    // a refusal a script threw, and the one it called too
    assert_eq!(
        json_of(&post("/again"))["errors"],
        "Give a reason\nTake one of the two away"
    );

    // no code, no field for one
    let plain = json_of(&post("/none"));
    assert_eq!(plain, json!({"errorCode": 400, "errors": "Write a title"}));
}

/// The form that has the field shows its refusal there; the text has every line, for the other clients.
#[test]
fn a_refusal_whose_code_names_a_field_is_told_with_the_field() {
    let site = Site::new("fields");
    let world = World::open("");
    let refused = json_of(&posted(&world, &site.page, "/ofFields", "application/json"));
    assert_eq!(refused["errors"], "Write a title\nWrite a note\nThe order is closed");
    assert_eq!(
        refused["fieldRefusals"],
        json!([{"field": "title", "message": "Write a title"}, {"field": "note", "message": "Write a note"}])
    );
    assert_eq!(refused["reasonCodes"], json!(["VALUE_INVALID", "ORDER_CLOSED"]));
    // a validation error has its field already, also in the text a service threw on
    for path in ["/refuse", "/own", "/again"] {
        let refused = json_of(&posted(&world, &site.page, path, "application/json"));
        assert!(refused.get("fieldRefusals").is_none(), "{path}: {refused}");
    }
}

/// A background form shows what the transition it posts to has to say; with nothing to say the answer is empty.
#[test]
fn a_transition_with_no_response_answers_its_messages_to_a_json_request() {
    let site = Site::new("said");
    let world = World::open("");
    let said = posted(&world, &site.page, "/said", "application/json");
    assert_eq!(said.status, 200);
    assert_eq!(
        json_of(&said),
        json!({"messageInfos": [{"message": "Marked as read", "type": "success"}], "messages": "Marked as read"})
    );
    // with the status the actions set, and no body where that has none
    let accepted = posted(&world, &site.page, "/accepted", "application/json");
    assert_eq!((accepted.status, json_of(&accepted)), (202, json_of(&said)));
    let empty = posted(&world, &site.page, "/empty", "application/json");
    assert_eq!((empty.status, empty.body_text().as_str()), (204, ""));
    for (path, accept, body) in [
        ("/said", "text/html", ""),
        ("/quiet", "application/json", ""),
        ("/wrote", "application/json", "3 rows"),
    ] {
        let answer = posted(&world, &site.page, path, accept);
        assert_eq!(
            (answer.status, answer.body_text().as_str()),
            (200, body),
            "{path} {accept}"
        );
    }
}

/// The plain html client goes on to the next page, which shows what the transition left.
#[test]
fn the_page_after_a_refused_form_shows_the_words() {
    let site = Site::new("flash");
    let world = World::open("");
    let mut jar = Vec::new();
    let answer = posted(&world, &site.page, "/refuse", "text/html");
    assert_eq!(answer.status, 302, "{}", answer.body_text());
    cookies(&answer, &mut jar);
    let page = serve_at(&world.factory, with_cookies(request("GET", "/"), &jar), &site.page).body_text();
    for text in [
        "Choose a flow",
        "USD: there is no rate",
        "Close line 2",
        "Write a title",
        "The lot is held",
        "RUN_7: moved",
    ] {
        assert!(page.contains(text), "{text}: {page}");
    }
    for code in ["STATUS_FLOW_MISSING", "LINE_OPEN", "VALUE_INVALID", "HELD_STOCK"] {
        assert!(!page.contains(code), "{code}: {page}");
    }

    let mut jar = Vec::new();
    cookies(&posted(&world, &site.page, "/again", "text/html"), &mut jar);
    let page = serve_at(&world.factory, with_cookies(request("GET", "/"), &jar), &site.page).body_text();
    assert!(page.contains("Give a reason") && !page.contains("Error: "), "{page}");
    assert_eq!(page.matches("Take one of the two away").count(), 1, "{page}");
}

#[test]
fn a_rest_answer_and_an_agents_render_keep_the_code_in_the_text() {
    let site = Site::new("kept");
    let world = World::open("");
    let agent = RenderOrigin::Agent {
        agent_id: "assist".to_string(),
        run_id: None,
    };
    let rendered = make_render(&world.factory)
        .root_screen(site.page.clone())
        .screen_path("/refuse")
        .method("POST")
        .header("Accept", "application/json")
        .origin(agent)
        .render()
        .unwrap();
    let rest = posted(&world, &site.rest, "/refuse", "application/json").body_text();
    for text in [rendered.body_text(), rest] {
        let answer: serde_json::Value = serde_json::from_str(&text).unwrap();
        let errors = answer["errors"].as_str().unwrap_or_default();
        assert!(
            errors.starts_with("Error: STATUS_FLOW_MISSING: Choose a flow\n"),
            "{text}"
        );
        assert!(answer.get("reasonCodes").is_none(), "{text}");
    }
}

/// The refusal of a service that the one calling it threw on is told once, at its field too, by the client and on the page
/// that a form without one goes to.
#[test]
fn a_refusal_passed_up_through_two_services_is_told_once() {
    let site = Site::new("passed");
    let world = World::open("");
    with_services(&site, &world);
    let answer = posted(&world, &site.page, "/passed", "application/json");
    let refused = json_of(&answer);
    assert_eq!(
        refused["errors"],
        "The order is over the budget\nWrite a lower amount(for field Amount on form Edit of service Check Budget"
    );
    assert_eq!(refused["validationErrors"][0]["message"], "Write a lower amount");

    let mut jar = Vec::new();
    let answer = posted(&world, &site.page, "/passed", "text/html");
    assert_eq!(answer.status, 302, "{}", answer.body_text());
    cookies(&answer, &mut jar);
    let page = serve_at(&world.factory, with_cookies(request("GET", "/"), &jar), &site.page).body_text();
    for text in ["The order is over the budget", "Write a lower amount"] {
        assert_eq!(page.matches(text).count(), 1, "{text}: {page}");
    }
}

/// A transition's script that throws a refusal on answers as one that leaves it: the request was refused. A fault stays one.
#[test]
fn a_refusal_that_a_transition_throws_on_has_a_refusals_status() {
    let site = Site::new("thrown-on");
    let world = World::open("");
    with_services(&site, &world);
    for (path, status) in [("/passed", 400), ("/thrownOn", 400), ("/faultOn", 500)] {
        let answer = posted(&world, &site.page, path, "application/json");
        assert_eq!(answer.status, status, "{path}: {}", answer.body_text());
    }
    let refused = json_of(&posted(&world, &site.page, "/thrownOn", "application/json"));
    let errors = refused["errors"].as_str().unwrap_or_default();
    assert_eq!(errors.matches("The order is over the budget").count(), 1, "{refused}");
}

/// The page's form asks who the user is and sends again by the header of the answer.
#[test]
fn an_answer_that_asks_for_a_recent_sign_in_says_so_in_its_header() {
    let site = Site::new("confirmed");
    let world = World::open("");
    for accept in ["application/json", "text/html"] {
        let answer = posted(&world, &site.page, "/confirmed", accept);
        assert_eq!(answer.status, 400, "{accept}: {}", answer.body_text());
        assert_eq!(answer.header("X-Moqui-Reauth"), Some("required"), "{accept}");
    }
}
