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

//! A form posted to a transition through the serve path: the session token, the redirect, the messages and
//! typed values that the next html page shows once, a multipart upload, and the error pages.

use std::path::PathBuf;

use super::{request, World};
use crate::screen::serve_at;
use crate::web::{WebRequest, WebResponse};

struct Site {
    dir: PathBuf,
    root: String,
}

impl Site {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("moqui-forms-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // a templated text is a file of the screen's own directory here (sections.rs template_location_allowed)
        let messages = dir.join("Messages.html.fancy");
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../runtime/components/base/webroot/screen/includes/Messages.html.fancy"),
            &messages,
        )
        .unwrap();
        let screen = r#"<screen require-authentication="false">
    <transition name="save">
        <actions><script><![CDATA[
            if (!title || title == 'bad') ec.message.addError('Title is not valid')
            else ec.message.addMessage('Saved ' + title)
        ]]></script></actions>
        <default-response url="."/>
        <error-response url="."/>
    </transition>
    <transition name="upload">
        <actions><script><![CDATA[
            const doc = ec.web.multiPartParameters.doc
            ec.web.sendJsonResponse({title: title, name: doc.name, type: doc.contentType, size: doc.size,
                text: doc.getString(), count: ec.web.multiPartParameters._fileUploadList.length})
        ]]></script></actions>
        <default-response type="none"/>
    </transition>
    <transition name="check">
        <actions><script><![CDATA[
            ec.message.addMessage('Check this', 'warning')
            ec.message.addValidationError('Edit', 'title', 'save#Thing', 'Title needs a letter')
        ]]></script></actions>
        <default-response url="."/>
        <error-response url="."/>
    </transition>
    <transition name="need">
        <actions><script>ec.message.addValidationError(null, 'facilityId', 'need#Facility', 'Field cannot be empty')</script></actions>
        <default-response url="."/>
        <error-response url="."/>
    </transition>
    <transition name="refuse">
        <actions><script><![CDATA[
            ec.message.addError('VALUE_INVALID[title]: Write a title')
            ec.message.addError('VALUE_INVALID[facilityId]: Choose a facility')
            ec.message.addError('ORDER_CLOSED: The order is closed')
        ]]></script></actions>
        <default-response url="."/>
        <error-response url="."/>
    </transition>
    <transition name="ajax" require-session-token="false">
        <actions><script>ec.web.sendJsonResponse({ok: true})</script></actions>
        <default-response type="none"/>
    </transition>
    <widgets>
        <render-mode><text type="html" location="MESSAGES"/></render-mode>
        <form-single name="Edit" transition="save">
            <field name="title"><default-field><text-line/></default-field></field>
            <field name="go"><default-field><submit/></default-field></field>
        </form-single>
    </widgets>
</screen>"#
            .replace("MESSAGES", &messages.display().to_string());
        std::fs::write(dir.join("Form.xml"), screen).unwrap();
        let root = dir.join("Form.xml").to_string_lossy().into_owned();
        Self { dir, root }
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The cookies a response sets, as a `Cookie` header value.
pub(super) fn cookies(response: &WebResponse, jar: &mut Vec<(String, String)>) {
    for (name, value) in &response.headers {
        if name.eq_ignore_ascii_case("set-cookie") {
            let pair = value.split(';').next().unwrap_or("");
            if let Some((key, val)) = pair.split_once('=') {
                jar.retain(|(existing, _)| existing != key);
                jar.push((key.to_string(), val.to_string()));
            }
        }
    }
}

pub(super) fn with_cookies(mut request: WebRequest, jar: &[(String, String)]) -> WebRequest {
    if !jar.is_empty() {
        let header: Vec<String> = jar.iter().map(|(key, val)| format!("{key}={val}")).collect();
        request.set_header("cookie", header.join("; "));
    }
    request
}

pub(super) fn token_of(html: &str) -> String {
    let marker = "name=\"moquiSessionToken\" value=\"";
    let start = html.find(marker).unwrap_or_else(|| panic!("no token in {html}")) + marker.len();
    html[start..start + html[start..].find('"').unwrap()].to_string()
}

pub(super) fn form_post(path: &str, body: &str) -> WebRequest {
    let mut post = request("POST", path);
    post.set_header("content-type", "application/x-www-form-urlencoded");
    post.body = body.as_bytes().to_vec();
    post
}

#[test]
fn a_validation_error_shows_by_its_field_and_a_message_keeps_its_type_after_the_redirect() {
    let site = Site::new("validation");
    let world = World::open("");
    let mut jar = Vec::new();
    let page = serve_at(&world.factory, request("GET", "/"), &site.root);
    cookies(&page, &mut jar);
    let token = token_of(&page.body_text());
    let posted = serve_at(
        &world.factory,
        with_cookies(
            form_post(
                "/check",
                &format!("title=x&moquiFormName=Edit&moquiSessionToken={token}"),
            ),
            &jar,
        ),
        &site.root,
    );
    assert_eq!(posted.status, 302, "{}", posted.body_text());
    cookies(&posted, &mut jar);
    let html = serve_at(&world.factory, with_cookies(request("GET", "/"), &jar), &site.root).body_text();
    assert!(html.contains("data-type=\"warning\""), "{html}");
    assert!(html.contains("Check this"), "{html}");
    // The field's own error is under the field. The header's line for it names its field and form, so the html
    // client drops it for an error a form shows by its field; its plain text is not also an error line.
    assert!(
        html.contains("<div class=\"field-error\" role=\"alert\">Title needs a letter</div>"),
        "{html}"
    );
    assert_eq!(html.matches("data-type=\"danger\"").count(), 1, "{html}");
    assert!(
        html.contains("data-type=\"danger\" data-field=\"title\" data-form=\"Edit\""),
        "{html}"
    );
    assert!(html.contains("Title needs a letter (for field Title)</div>"), "{html}");
}

/// A service's refusal that names a field (`CODE[field]: words`) is at the field of the next page, where the page has it, and
/// at the top where it does not; the line at the top of one shown by its field is dropped by the html client.
#[test]
fn a_refusal_that_names_a_field_shows_by_its_field_after_the_redirect() {
    let site = Site::new("refused-field");
    let world = World::open("");
    let mut jar = Vec::new();
    let page = serve_at(&world.factory, request("GET", "/"), &site.root);
    cookies(&page, &mut jar);
    let token = token_of(&page.body_text());
    let posted = serve_at(
        &world.factory,
        with_cookies(form_post("/refuse", &format!("moquiSessionToken={token}")), &jar),
        &site.root,
    );
    assert_eq!(posted.status, 302, "{}", posted.body_text());
    cookies(&posted, &mut jar);
    let html = serve_at(&world.factory, with_cookies(request("GET", "/"), &jar), &site.root).body_text();
    for expected in [
        "<div class=\"field-error\" role=\"alert\">Write a title</div>",
        "data-type=\"danger\" data-field=\"title\"",
        "Choose a facility (for field Facility ID)</div>",
        "The order is closed</div>",
    ] {
        assert_eq!(html.matches(expected).count(), 1, "{expected}: {html}");
    }
    assert_eq!(html.matches("data-type=\"danger\"").count(), 3, "{html}");
    assert!(!html.contains("VALUE_INVALID"), "{html}");
}

/// A validation error for a field that is not on the page, such as a required service parameter the form does not
/// have, is a line at the top of the next page with the field it is for, once.
#[test]
fn a_validation_error_for_a_field_not_on_the_page_shows_at_the_top() {
    let site = Site::new("validation-other");
    let world = World::open("");
    let mut jar = Vec::new();
    let page = serve_at(&world.factory, request("GET", "/"), &site.root);
    cookies(&page, &mut jar);
    let token = token_of(&page.body_text());
    let posted = serve_at(
        &world.factory,
        with_cookies(form_post("/need", &format!("moquiSessionToken={token}")), &jar),
        &site.root,
    );
    assert_eq!(posted.status, 302, "{}", posted.body_text());
    cookies(&posted, &mut jar);
    let html = serve_at(&world.factory, with_cookies(request("GET", "/"), &jar), &site.root).body_text();
    assert!(
        html.contains("Field cannot be empty (for field Facility ID)</div>"),
        "{html}"
    );
    assert_eq!(html.matches("data-type=\"danger\"").count(), 1, "{html}");
    assert!(!html.contains("class=\"field-error\""), "{html}");
}

#[test]
fn a_saved_validation_error_reaches_the_qvt_m_form_of_its_form() {
    let site = Site::new("validation-qvt");
    let world = World::open("");
    let mut jar = Vec::new();
    let page = serve_at(&world.factory, request("GET", "/"), &site.root);
    cookies(&page, &mut jar);
    let token = token_of(&page.body_text());
    let posted = serve_at(
        &world.factory,
        with_cookies(
            form_post(
                "/check",
                &format!("title=x&moquiFormName=Edit&moquiSessionToken={token}"),
            ),
            &jar,
        ),
        &site.root,
    );
    assert_eq!(posted.status, 302, "{}", posted.body_text());
    cookies(&posted, &mut jar);
    let mut get = request("GET", "/");
    get.query.push(("renderMode".into(), "qvt".into()));
    let qvt = serve_at(&world.factory, with_cookies(get, &jar), &site.root).body_text();
    assert!(qvt.contains(":validation-errors-initial="), "{qvt}");
    assert!(qvt.contains("Title needs a letter"), "{qvt}");
    assert!(qvt.contains("fieldPretty"), "{qvt}");
}

#[test]
fn a_posted_form_redirects_and_the_next_page_shows_its_messages_and_values_once() {
    let site = Site::new("flash");
    let world = World::open("");
    let mut jar = Vec::new();

    let page = serve_at(&world.factory, request("GET", "/"), &site.root);
    assert_eq!(page.status, 200, "{}", page.body_text());
    cookies(&page, &mut jar);
    let html = page.body_text();
    assert!(
        html.contains("<form name=\"Edit\" id=\"Edit\" method=\"post\" action=\"/save\">"),
        "{html}"
    );
    let token = token_of(&html);
    assert!(!html.contains("class=\"alert\""), "{html}");

    // without the token the transition is refused
    let refused = serve_at(
        &world.factory,
        with_cookies(form_post("/save", "title=bad&moquiFormName=Edit"), &jar),
        &site.root,
    );
    assert_eq!(refused.status, 401, "{}", refused.body_text());

    // a bad value: redirect back to the form
    let bad = serve_at(
        &world.factory,
        with_cookies(
            form_post(
                "/save",
                &format!("title=bad&moquiFormName=Edit&moquiSessionToken={token}"),
            ),
            &jar,
        ),
        &site.root,
    );
    assert_eq!(bad.status, 302, "{}", bad.body_text());
    assert_eq!(bad.header("Location"), Some("/"));
    cookies(&bad, &mut jar);

    let again = serve_at(&world.factory, with_cookies(request("GET", "/"), &jar), &site.root);
    let html = again.body_text();
    assert!(
        html.contains("<div class=\"alert\" data-type=\"danger\" role=\"alert\">"),
        "{html}"
    );
    assert!(html.contains("Title is not valid</div>"), "{html}");
    // the typed value is back in the field
    assert!(html.contains("name=\"title\" value=\"bad\""), "{html}");

    // shown once
    let third = serve_at(&world.factory, with_cookies(request("GET", "/"), &jar), &site.root);
    let html = third.body_text();
    assert!(!html.contains("Title is not valid"), "{html}");
    assert!(html.contains("name=\"title\" value=\"\""), "{html}");

    // a good value: the message is info and the value is not carried back
    let good = serve_at(
        &world.factory,
        with_cookies(
            form_post(
                "/save",
                &format!("title=Fine&moquiFormName=Edit&moquiSessionToken={token}"),
            ),
            &jar,
        ),
        &site.root,
    );
    assert_eq!(good.status, 302, "{}", good.body_text());
    let after = serve_at(&world.factory, with_cookies(request("GET", "/"), &jar), &site.root).body_text();
    assert!(after.contains("<div class=\"alert\" data-type=\"info\""), "{after}");
    assert!(after.contains("Saved Fine</div>"), "{after}");
    assert!(after.contains("name=\"title\" value=\"\""), "{after}");

    // the token also comes as a header, as the client sends it
    let mut ajax = form_post("/save", "title=Header");
    ajax.set_header("x-csrf-token", token);
    let by_header = serve_at(&world.factory, with_cookies(ajax, &jar), &site.root);
    assert_eq!(by_header.status, 302, "{}", by_header.body_text());

    // a transition that turns the check off
    let open = serve_at(&world.factory, form_post("/ajax", "a=1"), &site.root);
    assert_eq!(open.status, 200, "{}", open.body_text());
}

/// A multipart field: its name, its value and for a file the file name and type.
type Part<'a> = (&'a str, &'a str, Option<(&'a str, &'a str)>);

fn multipart(parts: &[Part<'_>]) -> (String, Vec<u8>) {
    let mut body = Vec::new();
    for (name, value, file) in parts {
        body.extend_from_slice(b"--BoUnD\r\n");
        match file {
            Some((file_name, content_type)) => body.extend_from_slice(
                format!(
                    "Content-Disposition: form-data; name=\"{name}\"; filename=\"{file_name}\"\r\nContent-Type: {content_type}\r\n\r\n"
                )
                .as_bytes(),
            ),
            None => body.extend_from_slice(format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes()),
        }
        body.extend_from_slice(value.as_bytes());
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"--BoUnD--\r\n");
    ("multipart/form-data; boundary=BoUnD".to_string(), body)
}

fn upload_request(token: &str, parts: &[Part<'_>]) -> WebRequest {
    let mut all = vec![("moquiSessionToken", token, None)];
    all.extend_from_slice(parts);
    let (content_type, body) = multipart(&all);
    let mut post = request("POST", "/upload");
    post.set_header("content-type", content_type);
    post.body = body;
    post
}

#[test]
fn a_multipart_form_gives_parameters_and_the_uploaded_file() {
    let site = Site::new("upload");
    let world = World::open("");
    let mut jar = Vec::new();
    let page = serve_at(&world.factory, request("GET", "/"), &site.root);
    cookies(&page, &mut jar);
    let token = token_of(&page.body_text());

    let parts = [
        ("title", "Report", None),
        ("doc", "hello,world\n", Some(("C:\\fakepath\\data.csv", "text/csv"))),
    ];
    let response = serve_at(
        &world.factory,
        with_cookies(upload_request(&token, &parts), &jar),
        &site.root,
    );
    assert_eq!(response.status, 200, "{}", response.body_text());
    let json = crate::service::parse_json(&response.body_text()).unwrap();
    let get = |key: &str| match &json {
        moqui_lib::object::Value::Map(map) => moqui_lib::object::to_plain_string(map.get(key).unwrap()),
        other => panic!("{other:?}"),
    };
    assert_eq!(get("title"), "Report");
    assert_eq!(get("name"), "data.csv");
    assert_eq!(get("type"), "text/csv");
    assert_eq!(get("size"), "12");
    assert_eq!(get("text"), "hello,world\n");
    assert_eq!(get("count"), "1");

    // without the token a multipart post is refused as a urlencoded one is
    let (content_type, body) = multipart(&parts);
    let mut bare = request("POST", "/upload");
    bare.set_header("content-type", content_type);
    bare.body = body;
    assert_eq!(
        serve_at(&world.factory, with_cookies(bare, &jar), &site.root).status,
        401
    );

    // a program is not accepted unless the web app allows it
    let program = [("doc", "MZ\u{90}\u{0}", Some(("setup.exe", "application/octet-stream")))];
    let refused = serve_at(
        &world.factory,
        with_cookies(upload_request(&token, &program), &jar),
        &site.root,
    );
    assert_eq!(refused.status, 415, "{}", refused.body_text());
    assert!(refused.body_text().contains("setup.exe"), "{}", refused.body_text());
    let script = [("doc", "#!/bin/sh\necho hi", Some(("run.sh", "text/x-sh")))];
    assert_eq!(
        serve_at(
            &world.factory,
            with_cookies(upload_request(&token, &script), &jar),
            &site.root
        )
        .status,
        415
    );

    // a body that is not multipart at all
    let mut broken = request("POST", "/upload");
    broken.set_header("content-type", "multipart/form-data; boundary=BoUnD");
    broken.body = b"--BoUnD\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nno end".to_vec();
    let response = serve_at(&world.factory, with_cookies(broken, &jar), &site.root);
    assert_eq!(response.status, 400, "{}", response.body_text());
}

#[test]
fn the_upload_cap_is_webapp_max_upload_and_other_bodies_stop_at_webapp_max_body() {
    let site = Site::new("cap");
    let world = World::open("");
    moqui_lib::env::set_property(
        "moqui_conf__webapp_list__webapp__WEBROOT__web_protection__requests__max_upload",
        "2k",
    );
    let big = "x".repeat(3000);
    let parts = [("doc", big.as_str(), Some(("a.txt", "text/plain")))];
    let (content_type, body) = multipart(&parts);
    let mut post = request("POST", "/upload");
    post.set_header("content-type", content_type.clone());
    post.body = body;
    let response = serve_at(&world.factory, post, &site.root);
    moqui_lib::env::clear_property("moqui_conf__webapp_list__webapp__WEBROOT__web_protection__requests__max_upload");
    assert_eq!(response.status, 413, "{}", response.body_text());

    // a form post has its own cap, webapp-list/webapp[webroot]/web-protection/requests@max-body (default 10 MiB), even when uploads may be larger
    moqui_lib::env::set_property(
        "moqui_conf__webapp_list__webapp__WEBROOT__web_protection__requests__max_body",
        "1m",
    );
    let mut large = request("POST", "/save");
    large.set_header("content-type", "application/x-www-form-urlencoded");
    large.body = vec![b'a'; 1024 * 1024 + 1];
    let status = serve_at(&world.factory, large, &site.root).status;
    moqui_lib::env::clear_property("moqui_conf__webapp_list__webapp__WEBROOT__web_protection__requests__max_body");
    assert_eq!(status, 413);
}

#[test]
fn a_failed_request_in_a_browser_is_an_html_error_page_and_elsewhere_json() {
    let site = Site::new("errors");
    let world = World::open("");
    let mut get = request("GET", "/NoSuchScreen");
    get.set_header("accept", "text/html,application/xhtml+xml");
    let page = serve_at(&world.factory, get, &site.root);
    // the fixture root has no error screens, so the host falls back to the JSON body
    assert_eq!(page.status, 404, "{}", page.body_text());
    let json = serve_at(&world.factory, request("GET", "/NoSuchScreen"), &site.root);
    assert_eq!(json.status, 404);
    assert_eq!(json.header("Content-Type"), Some("application/json"));
}

/// The webapp's `error-screen` of an error type names the page a browser gets, as Java's `getErrorScreenNode`.
#[test]
fn a_browser_error_shows_the_error_screen_the_conf_names() {
    let dir = std::env::temp_dir().join(format!("moqui-error-screen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Root.xml"),
        format!(
            r#"<screen require-authentication="false"><subscreens>
            <subscreens-item name="Oops" location="{}"/></subscreens><widgets><subscreens-active/></widgets></screen>"#,
            dir.join("Oops.xml").display()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("Oops.xml"),
        r#"<screen require-authentication="false"><widgets><label text="Nothing at ${errorType}"/></widgets></screen>"#,
    )
    .unwrap();
    let world = World::open(
        r#"<moqui-conf><webapp-list><webapp name="webroot">
            <error-screen error="not-found" screen-path="Oops"/></webapp></webapp-list></moqui-conf>"#,
    );
    let mut get = request("GET", "/NoSuchScreen");
    get.set_header("accept", "text/html");
    let page = serve_at(&world.factory, get, &dir.join("Root.xml").to_string_lossy());
    assert_eq!(page.status, 404, "{}", page.body_text());
    assert!(
        page.body_text().contains("Nothing at not-found"),
        "{}",
        page.body_text()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The screens around the page of a failure may call services, which do not run while an error is held: the request's are
/// set aside for the render, and are there again after it.
#[test]
fn the_error_page_renders_with_the_requests_errors_set_aside() {
    let dir = std::env::temp_dir().join(format!("moqui-error-aside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let services = dir.join("ShellServices.xml");
    std::fs::write(
        &services,
        r#"<services><service verb="get" noun="ShellName" authenticate="false" transaction="ignore">
        <out-parameters><parameter name="shellName"/></out-parameters>
        <actions><set field="shellName" value="The Shell"/></actions></service></services>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("Root.xml"),
        format!(
            r#"<screen require-authentication="false">
            <always-actions><service-call name="get#ShellName" out-map="shell"/></always-actions>
            <transition name="close" require-session-token="false">
                <actions><script>ec.message.addError('The order is closed'); throw new Error('The order is closed')</script></actions>
                <default-response url="."/></transition>
            <subscreens><subscreens-item name="Oops" location="{}"/></subscreens>
            <widgets><label text="Shell: ${{shell?.shellName}}"/><subscreens-active/></widgets></screen>"#,
            dir.join("Oops.xml").display()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("Oops.xml"),
        r#"<screen require-authentication="false"><widgets><label text="Failed: ${errorMessage}"/></widgets></screen>"#,
    )
    .unwrap();
    let conf: String = ["bad-request", "internal-error"]
        .map(|kind| format!(r#"<error-screen error="{kind}" screen-path="Oops"/>"#))
        .concat();
    let world = World::open(&format!(
        r#"<moqui-conf><webapp-list><webapp name="webroot">{conf}</webapp></webapp-list></moqui-conf>"#
    ));
    let context = world.factory.new_context();
    let _entered = context.enter();
    let failures = crate::service::lint(std::slice::from_ref(&services)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let mut post = request("POST", "/close");
    post.set_header("accept", "text/html");
    let page = serve_at(&world.factory, post, &dir.join("Root.xml").to_string_lossy());
    let html = page.body_text();
    assert_eq!(page.status, 400, "{html}");
    assert!(html.contains("Shell: The Shell"), "{html}");
    assert!(
        html.contains("Failed: ") && html.contains("The order is closed"),
        "{html}"
    );

    // the request's own is there after it, for the log, and none of the error page's
    assert_eq!(context.message().errors(), ["The order is closed"]);
    let aside = crate::screen::RequestErrorsAside::push();
    assert!(context.message().errors().is_empty());
    context.message().add_error("one of the error page's own");
    drop(aside);
    assert_eq!(context.message().errors(), ["The order is closed"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A root screen that wraps what is below it in the real header and footer, and mounts the real error screens.
fn shell_root(name: &str) -> Site {
    let dir = std::env::temp_dir().join(format!("moqui-shell-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let webroot = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/webroot/screen");
    let webroot = webroot.canonicalize().unwrap();
    let screen = r#"<screen require-authentication="false">
    <always-actions>
        <set field="html_scripts" from="new Set()"/>
        <set field="footer_scripts" from="new Set()"/>
        <set field="html_stylesheets" from="new Set()"/>
        <set field="footer_stylesheets" from="new Set()"/>
    </always-actions>
    <transition name="refuse" require-session-token="false">
        <actions><script>ec.message.addError('The order is closed'); throw new Error(ec.message.errorsString)</script></actions>
        <default-response url="."/>
    </transition>
    <subscreens default-item="Home">
        <subscreens-item name="error" location="WEBROOT/webroot/error.xml"/>
    </subscreens>
    <widgets>
        <render-mode><text type="html" location="SHELL/Header.html.fancy" no-boundary-comment="true"/></render-mode>
        <render-mode><text template="true">${sri.renderSubscreen()}</text></render-mode>
        <render-mode><text type="html" location="SHELL/Footer.html.fancy"/></render-mode>
    </widgets>
</screen>"#
        .replace("WEBROOT", &webroot.display().to_string())
        .replace("SHELL", &dir.display().to_string());
    // a templated text is a file of the screen's own directory here (sections.rs template_location_allowed)
    for file in ["Header.html.fancy", "Footer.html.fancy"] {
        std::fs::copy(webroot.join("includes").join(file), dir.join(file)).unwrap();
    }
    std::fs::write(dir.join("Shell.xml"), screen).unwrap();
    std::fs::create_dir_all(dir.join("Shell")).unwrap();
    std::fs::write(
        dir.join("Shell/Home.xml"),
        r#"<screen require-authentication="false" default-menu-title="Home Page"><widgets><label text="the home page"/></widgets></screen>"#,
    )
    .unwrap();
    let root = dir.join("Shell.xml").to_string_lossy().into_owned();
    Site { dir, root }
}

#[test]
fn the_shell_wraps_a_page_and_the_real_error_pages_show_the_error_context() {
    let site = shell_root("errors");
    let world = World::open("");
    let mut home = request("GET", "/");
    home.set_header("accept", "text/html");
    let page = serve_at(&world.factory, home, &site.root);
    let html = page.body_text();
    assert_eq!(page.status, 200, "{html}");
    assert!(html.starts_with("<!DOCTYPE html>\n<html lang="), "{html}");
    assert!(html.contains("<meta name=\"moquiSessionToken\" content=\""), "{html}");
    assert!(html.contains("<title>Shell - Home Page</title>"), "{html}");
    assert!(html.contains("<span>the home page</span>"), "{html}");
    assert!(html.trim_end().ends_with("</body>\n</html>"), "{html}");

    let mut missing = request("GET", "/NoSuchScreen");
    missing.set_header("accept", "text/html");
    let page = serve_at(&world.factory, missing, &site.root);
    let html = page.body_text();
    assert_eq!(page.status, 404, "{html}");
    assert!(
        html.contains("<h1><i class=\"fa fa-link text-danger\"></i> Page Not Found (404)</h1>"),
        "{html}"
    );
    assert!(html.contains("Could not find <code>NoSuchScreen</code>"), "{html}");
    // error.xml names /css and /js paths. They are not screens or files under this temporary root, so each URL is
    // `#`, as Java's getUrlWithBase when the target does not exist, and has no version (no content to name).
    assert!(html.contains("<link rel=\"stylesheet\" href=\"#\">"), "{html}");
    assert!(html.contains("<script src=\"#\">"), "{html}");
    // the html client is not deferred (Header.html.fancy), so moqui.request is there while the body parses
    assert!(!html.contains("defer"), "{html}");
    let lower = html.to_ascii_lowercase();
    assert!(!lower.contains("jquery") && !lower.contains("bootstrap"), "{html}");

    // a refused request is not called a fault of the server
    let mut refused = request("POST", "/refuse");
    refused.set_header("accept", "text/html");
    let page = serve_at(&world.factory, refused, &site.root);
    assert_eq!(page.status, 400);
    let html = page.body_text();
    assert!(
        html.contains("Request Not Accepted (400)</h1>") && html.contains("The order is closed"),
        "{html}"
    );

    // an API path keeps the JSON error
    let mut rest = request("GET", "/rest/NoSuchService");
    rest.set_header("accept", "text/html");
    assert_eq!(
        serve_at(&world.factory, rest, &site.root).header("Content-Type"),
        Some("application/json")
    );
}

/// The footer's scripts and style sheets of this site carry their content's `?v=` (`sri.assetVersion`: the first 16 hex digits
/// of the file's SHA-256), as the header's do, so a browser takes a changed file at once (the client of `/qapps` is a
/// footer script; a browser kept its day-old copy after an upgrade: plans/archive/MR-Upgrade-Framework.md, Round 2 browser check)
/// and keeps an unchanged one across a restart; a file changed in place gets a new one. One with a query, of another site
/// or with no file there is written as given.
#[test]
fn the_footer_scripts_and_style_sheets_carry_their_content_version() {
    use sha2::Digest as _;
    let site = shell_root("footer-version");
    std::fs::write(
        site.dir.join("Shell/Home.xml"),
        r#"<screen require-authentication="false"><actions><script>
            footer_scripts.add('/js/Client.js'); footer_scripts.add('/js/Asked.js?x=1'); footer_scripts.add('https://cdn.example/a.js')
            footer_scripts.add('/js/Missing.js'); footer_stylesheets.add('/css/Late.css')
        </script></actions><widgets><label text="the home page"/></widgets></screen>"#,
    )
    .unwrap();
    std::fs::create_dir_all(site.dir.join("Shell/js")).unwrap();
    std::fs::create_dir_all(site.dir.join("Shell/css")).unwrap();
    std::fs::write(site.dir.join("Shell/js/Client.js"), "var client = 1;").unwrap();
    std::fs::write(site.dir.join("Shell/css/Late.css"), "a { color: red; }").unwrap();
    let version = |text: &str| -> String {
        sha2::Sha256::digest(text.as_bytes())[..8]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    };
    let world = World::open("");
    let page = || {
        let mut home = request("GET", "/");
        home.set_header("accept", "text/html");
        let page = serve_at(&world.factory, home, &site.root);
        assert_eq!(page.status, 200, "{}", page.body_text());
        page.body_text()
    };
    let html = page();
    assert!(
        html.contains(&format!(
            "<script src=\"/js/Client.js?v={}\"></script>",
            version("var client = 1;")
        )),
        "{html}"
    );
    assert!(
        html.contains(&format!(
            "<link rel=\"stylesheet\" href=\"/css/Late.css?v={}\">",
            version("a { color: red; }")
        )),
        "{html}"
    );
    assert!(html.contains("<script src=\"/js/Asked.js?x=1\"></script>"), "{html}");
    assert!(
        html.contains("<script src=\"https://cdn.example/a.js\"></script>"),
        "{html}"
    );
    assert!(html.contains("<script src=\"/js/Missing.js\"></script>"), "{html}");
    // the file changed (another size): its link changes with it
    std::fs::write(site.dir.join("Shell/js/Client.js"), "var client = 22;").unwrap();
    let html = page();
    assert!(
        html.contains(&format!(
            "<script src=\"/js/Client.js?v={}\"></script>",
            version("var client = 22;")
        )),
        "{html}"
    );
}

/// A subscreen's NotFound answers 404 with the Not Found page whether its `<actions>` or its `<pre-actions>` throw it,
/// though the shell above it has written its header by the time the actions run.
#[test]
fn a_subscreen_not_found_in_its_actions_answers_404() {
    let site = shell_root("actions-not-found");
    let throws = r#"<script>throw Object.assign(new Error('No such page here'),{moquiErrorKind:'NotFound'})</script>"#;
    for (name, phase) in [("InActions", "actions"), ("InPreActions", "pre-actions")] {
        std::fs::write(
            site.dir.join(format!("Shell/{name}.xml")),
            format!(
                r#"<screen require-authentication="false"><{phase}>{throws}</{phase}><widgets><label text="the {name} page"/></widgets></screen>"#
            ),
        )
        .unwrap();
    }
    let world = World::open("");
    for name in ["InActions", "InPreActions"] {
        let mut get = request("GET", &format!("/{name}"));
        get.set_header("accept", "text/html");
        let page = serve_at(&world.factory, get, &site.root);
        let html = page.body_text();
        assert_eq!(page.status, 404, "{name}: {html}");
        assert!(html.contains("Page Not Found (404)"), "{name}: {html}");
        assert!(!html.contains(&format!("the {name} page")), "{name}: {html}");
    }
}

/// A screen of the path that fails is written in place, the shell around it kept, and the page answers 500 with no-store:
/// the screen the request addresses has lost its content, so the page is no answer for 200 or for a cache, whether the
/// addressed screen failed or one above it did. A section or an included screen that fails is written in place with the
/// page's 200, as Java does.
#[test]
fn a_path_screen_that_fails_answers_500_and_an_included_one_200() {
    let site = shell_root("path-failure");
    let shell = site.dir.join("Shell");
    let throws = r#"<actions><script>throw new Error('the page broke')</script></actions>"#;
    std::fs::write(
        shell.join("Broken.xml"),
        format!(r#"<screen require-authentication="false">{throws}<widgets><label text="the broken page"/></widgets></screen>"#),
    )
    .unwrap();
    // a screen above the addressed one that fails: its subscreen never renders
    std::fs::write(
        shell.join("Above.xml"),
        format!(
            r#"<screen require-authentication="false" default-menu-include="false">{throws}<subscreens default-item="Below"/><widgets><text template="true">${{sri.renderSubscreen()}}</text></widgets></screen>"#
        ),
    )
    .unwrap();
    std::fs::create_dir_all(shell.join("Above")).unwrap();
    std::fs::write(
        shell.join("Above/Below.xml"),
        r#"<screen require-authentication="false"><widgets><label text="the page below"/></widgets></screen>"#,
    )
    .unwrap();
    // a page whose included screen and section fail, its own content shown
    std::fs::write(
        shell.join("Holds.xml"),
        format!(
            r#"<screen require-authentication="false"><widgets><label text="the holding page"/><include-screen location="{}"/><section name="Late">{throws}<widgets><label text="never"/></widgets></section></widgets></screen>"#,
            shell.join("Missing.xml").display()
        ),
    )
    .unwrap();
    let world = World::open("");
    for (path, shown) in [("/Broken", "the broken page"), ("/Above/Below", "the page below")] {
        let mut get = request("GET", path);
        get.set_header("accept", "text/html");
        let page = serve_at(&world.factory, get, &site.root);
        let html = page.body_text();
        assert_eq!(page.status, 500, "{path}: {html}");
        assert_eq!(page.header("Cache-Control"), Some("no-store"), "{path}");
        assert!(html.contains("Error rendering screen ["), "{path}: {html}");
        assert!(html.contains("the page broke"), "{path}: {html}");
        assert!(!html.contains(shown), "{path}: {html}");
        // the shell's header and footer are still there around the error
        assert!(html.starts_with("<!DOCTYPE html>"), "{path}: {html}");
        assert!(html.trim_end().ends_with("</html>"), "{path}: {html}");
    }
    let mut get = request("GET", "/Holds");
    get.set_header("accept", "text/html");
    let page = serve_at(&world.factory, get, &site.root);
    let html = page.body_text();
    assert_eq!(page.status, 200, "{html}");
    assert_ne!(page.header("Cache-Control"), Some("no-store"), "{html}");
    assert!(html.contains("the holding page"), "{html}");
    assert!(html.contains("Missing.xml"), "{html}");
    assert!(html.contains("the page broke"), "{html}");
    assert!(!html.contains("never"), "{html}");
}

/// `auto-fields-service` builds a field for each in-parameter, `auto-widget-service` the widget of one field, and the form's
/// transition that calls one service puts `validate-service` on the fields that are its parameters.
#[test]
fn a_form_builds_its_fields_from_a_service() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-service-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let services = dir.join("FormServices.xml");
    std::fs::write(
        &services,
        r#"<services>
    <service verb="save" noun="Widget" authenticate="false">
        <in-parameters>
            <parameter name="title" required="true"/>
            <parameter name="count" type="Integer"/>
            <parameter name="when" type="Timestamp"/>
            <parameter name="note"/>
        </in-parameters>
    </service>
</services>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("Form.xml"),
        r#"<screen require-authentication="false">
    <transition name="save"><service-call name="save#Widget"/><default-response url="."/></transition>
    <widgets>
        <form-single name="Auto" transition="save">
            <auto-fields-service service-name="save#Widget"/>
            <field name="note"><default-field title="Note"><text-area/></default-field></field>
            <field name="submitButton"><default-field><submit/></default-field></field>
        </form-single>
        <form-single name="Single" transition="save">
            <field name="when"><default-field><auto-widget-service service-name="save#Widget" field-type="find"/></default-field></field>
            <field name="title"><default-field><text-line/></default-field></field>
        </form-single>
    </widgets>
</screen>"#,
    )
    .unwrap();
    let world = World::open("");
    {
        let ctx = world.factory.new_context();
        let _entered = ctx.enter();
        let failures = crate::service::lint(std::slice::from_ref(&services)).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    let root = dir.join("Form.xml").to_string_lossy().into_owned();
    let page = serve_at(&world.factory, request("GET", "/"), &root);
    let html = page.body_text();
    assert_eq!(page.status, 200, "{html}");
    assert!(html.contains("name=\"title\""), "{html}");
    assert!(html.contains("id=\"Auto_count\""), "{html}");
    assert!(
        html.contains("<input type=\"datetime-local\" name=\"when\" id=\"Auto_when\""),
        "{html}"
    );
    // validate-service: the required parameter is required, the integer one numeric
    assert!(html.contains("name=\"title\" value=\"\" required"), "{html}");
    assert!(
        html.contains("name=\"count\" value=\"\" data-wide inputmode=\"decimal\""),
        "{html}"
    );
    // the form's own field replaces the service's
    assert!(
        html.contains("<textarea") && html.contains("id=\"Auto_note\""),
        "{html}"
    );
    // a date find from auto-widget-service
    assert!(html.contains("name=\"when_from\""), "{html}");
    // `when` is a service timestamp, not an entity field named fromDate, so it has no auto default.
    assert!(!html.contains("ec.user.nowTimestamp"), "{html}");
    // qvt checks the Integer parameter as a whole number, from getFieldValidationJsRules
    let mut get = request("GET", "/");
    get.query.push(("renderMode".into(), "qvt".into()));
    let qvt = serve_at(&world.factory, get, &root).body_text();
    assert!(
        qvt.contains("$mq.isStringInteger(value)") && qvt.contains("Please enter a valid whole number"),
        "{qvt}"
    );
    // tui sends the same rules as data, and the required parameter as `required`
    let mut get = request("GET", "/");
    get.query.push(("renderMode".into(), "tui".into()));
    let tui = serve_at(&world.factory, get, &root).body_text();
    assert!(
        tui.contains(r#""rules":[{"kind":"integer","message":"Please enter a valid whole number"}]"#),
        "{tui}"
    );
    assert!(tui.contains(r#""name":"title","required":true"#), "{tui}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `DbForm` for `ALL_USERS` that modifies a screen form adds its field when the form renders, and a form that extends
/// `DbForm#id` is made of the `DbForm` fields.
#[test]
fn db_forms_modify_and_extend_a_form() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-dbform-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("Form.xml").to_string_lossy().into_owned();
    std::fs::write(
        &root,
        r#"<screen require-authentication="false">
    <widgets>
        <form-single name="Plain">
            <field name="title"><default-field><text-line/></default-field></field>
        </form-single>
        <form-single name="FromDb" extends="DbForm#GATE_BASE"/>
    </widgets>
</screen>"#,
    )
    .unwrap();
    let world = World::open("");
    {
        let ctx = world.factory.new_context();
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        let row = |entity: &str, fields: &[(&str, &str)]| {
            let mut value = world.facade.make_value(entity).unwrap();
            for (name, text) in fields {
                value.set(*name, moqui_lib::object::Value::string(*text));
            }
            value.create(&world.facade).unwrap();
        };
        row(
            "moqui.screen.form.DbForm",
            &[
                ("formId", "GATE_MOD"),
                ("modifyXmlScreenForm", &format!("{root}#Plain")),
            ],
        );
        row(
            "moqui.screen.form.DbFormUserGroup",
            &[("formId", "GATE_MOD"), ("userGroupId", "ALL_USERS")],
        );
        row(
            "moqui.screen.form.DbFormField",
            &[
                ("formId", "GATE_MOD"),
                ("fieldName", "extra"),
                ("fieldTypeEnumId", "DBFFT_text-line"),
                ("title", "Extra"),
            ],
        );
        row("moqui.screen.form.DbForm", &[("formId", "GATE_BASE")]);
        row(
            "moqui.screen.form.DbFormField",
            &[
                ("formId", "GATE_BASE"),
                ("fieldName", "kind"),
                ("fieldTypeEnumId", "DBFFT_drop-down"),
                ("title", "Kind"),
            ],
        );
        row(
            "moqui.screen.form.DbFormFieldOption",
            &[
                ("formId", "GATE_BASE"),
                ("fieldName", "kind"),
                ("sequenceNum", "1"),
                ("keyValue", "A"),
                ("text", "Alpha"),
            ],
        );
        row(
            "moqui.screen.form.DbFormFieldAttribute",
            &[
                ("formId", "GATE_BASE"),
                ("fieldName", "kind"),
                ("attributeName", "allow-empty"),
                ("value", "true"),
            ],
        );
    }
    let page = serve_at(&world.factory, request("GET", "/"), &root);
    let html = page.body_text();
    assert_eq!(page.status, 200, "{html}");
    assert!(html.contains("id=\"Plain_title\""), "{html}");
    assert!(html.contains("<label for=\"Plain_extra\">Extra</label>"), "{html}");
    assert!(html.contains("<label for=\"FromDb_kind\">Kind</label>"), "{html}");
    assert!(html.contains(">Alpha</option>"), "{html}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A form-list that groups by a field sums the others over the group, draws its sub-list fields in rows under the
/// group's row, and ends with the show-total row, in html and in qvt (whose template the Vue compiler takes).
#[test]
fn an_aggregated_form_list_groups_rows_with_sub_rows_and_totals() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-aggregate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("Form.xml").to_string_lossy().into_owned();
    std::fs::write(
        &root,
        r#"<screen require-authentication="false">
    <actions>
        <script>lines = [{party: 'Acme', amount: 2, item: 'Bolt'}, {party: 'Zed', amount: 5, item: 'Nut'}, {party: 'Acme', amount: 3, item: 'Gear'}]</script>
    </actions>
    <widgets>
        <form-list name="Lines" list="lines" skip-form="false">
            <field name="party" aggregate="group-by"><default-field title="Party"><display/></default-field></field>
            <field name="amount" aggregate="sum" show-total="true"><default-field title="Amount"><display/></default-field></field>
            <field name="item" aggregate="sub-list"><default-field title="Item"><display/></default-field></field>
        </form-list>
    </widgets>
</screen>"#,
    )
    .unwrap();
    let world = World::open("");
    let html = serve_at(&world.factory, request("GET", "/"), &root).body_text();
    let body = &html[html.find("<tbody>").expect("rows")..];
    let acme = body.find(">Acme<").expect("the Acme group");
    assert_eq!(body.matches(">Acme<").count(), 1, "one row for the group: {body}");
    assert!(body[acme..].find(">5<").is_some(), "Acme's amounts summed: {body}");
    let sub = body.find("<tr class=\"sub-rows\">").expect("sub rows");
    assert!(
        body[sub..].find(">Bolt<").is_some() && body[sub..].find(">Gear<").is_some(),
        "{body}"
    );
    let total = body.find("<tr data-total=\"\">").expect("the total row");
    assert!(body[total..].contains(">10<"), "{body}");
    assert!(
        body.contains("id=\"Lines_item_0_1\""),
        "a sub row's inputs have ids of their own: {body}"
    );
    assert!(
        html.contains("<tr class=\"sub-header\">") && html.contains(">Item<"),
        "{html}"
    );

    let mut get = request("GET", "/");
    get.query.push(("renderMode".into(), "qvt".into()));
    let qvt = serve_at(&world.factory, get, &root).body_text();
    assert!(
        qvt.contains("tr sub-rows") && qvt.contains("Gear") && qvt.contains("text-weight-bold"),
        "{qvt}"
    );
    // as Java: the sub-list titles once in the head, not over each row's sub-rows
    assert_eq!(qvt.matches("tr sub-header").count(), 1, "{qvt}");
    assert!(qvt.matches("tr sub-rows").count() > 1, "{qvt}");
    super::qvt::assert_compiles(&["aggregate".to_string()], &[qvt]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `group-by` field the list does not show is not in the group key, as Java's `includeFields`: a field left out of the
/// columns, a field whose `hide` holds, and a field outside the columns of the request's `_uiType`.
#[test]
fn a_group_by_field_the_list_does_not_show_does_not_split_the_groups() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-group-shown-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, invoice: &str, columns: &str| {
        let path = dir.join(name);
        std::fs::write(
            &path,
            format!(
                r#"<screen require-authentication="false">
    <actions>
        <script>lines = [{{party: 'Acme', invoice: 'i1', amount: 1}}, {{party: 'Acme', invoice: 'i2', amount: 2}}, {{party: 'Zed', invoice: 'i3', amount: 4}}]</script>
    </actions>
    <widgets>
        <form-list name="Lines" list="lines">
            <field name="party" aggregate="group-by"><default-field title="Party"><display/></default-field></field>
            <field name="invoice" aggregate="group-by"{invoice}><default-field title="Invoice"><display/></default-field></field>
            <field name="amount" aggregate="sum"><default-field title="Amount"><display/></default-field></field>
            {columns}
        </form-list>
    </widgets>
</screen>"#
            ),
        )
        .unwrap();
        path.to_string_lossy().into_owned()
    };
    let world = World::open("");
    let acme_rows = |root: &str, ui_type: Option<&str>| {
        let mut get = request("GET", "/");
        if let Some(kind) = ui_type {
            get.query.push(("_uiType".into(), kind.into()));
        }
        let html = serve_at(&world.factory, get, root).body_text();
        let body = html[html.find("<tbody>").expect("rows")..].to_string();
        (body.matches(">Acme<").count(), body)
    };

    let columns = write(
        "Columns.xml",
        "",
        r#"<form-list-column><field-ref name="party"/></form-list-column><form-list-column><field-ref name="amount"/></form-list-column>"#,
    );
    let (count, body) = acme_rows(&columns, None);
    assert_eq!(count, 1, "invoice is not a column: {body}");
    assert!(body.contains(">3<"), "Acme's amounts summed: {body}");

    let hidden = write("Hidden.xml", r#" hide="true""#, "");
    let (count, body) = acme_rows(&hidden, None);
    assert_eq!(count, 1, "invoice is hidden: {body}");

    let typed = write(
        "Typed.xml",
        "",
        r#"<columns type="mobile"><column><field-ref name="party"/></column><column><field-ref name="amount"/></column></columns>
            <columns><column><field-ref name="party"/></column><column><field-ref name="invoice"/></column><column><field-ref name="amount"/></column></columns>"#,
    );
    let (count, body) = acme_rows(&typed, Some("mobile"));
    assert_eq!(count, 1, "the mobile columns leave invoice out: {body}");
    let (count, body) = acme_rows(&typed, None);
    assert_eq!(count, 2, "the untyped columns show invoice: {body}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A group average includes the first row. 10, 20 and 30 show as 20, and the count field shows 3.
#[test]
fn an_average_form_list_includes_the_first_row() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-average-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("Form.xml").to_string_lossy().into_owned();
    std::fs::write(
        &root,
        r#"<screen require-authentication="false">
    <actions>
        <script>rows = [{g:'A', n:10}, {g:'A', n:20}, {g:'A', n:30}]</script>
    </actions>
    <widgets>
        <form-list name="Avg" list="rows">
            <field name="g" aggregate="group-by"><default-field><display/></default-field></field>
            <field name="n" aggregate="avg"><default-field><display/></default-field></field>
            <field name="nCount"><default-field><display/></default-field></field>
        </form-list>
    </widgets>
</screen>"#,
    )
    .unwrap();
    let world = World::open("");
    let html = serve_at(&world.factory, request("GET", "/"), &root).body_text();
    assert_eq!(html.matches(">A<").count(), 1, "{html}");
    assert!(html.contains(">20<") || html.contains(">20.0000000000<"), "{html}");
    assert!(html.contains(">3<"), "{html}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A rendered form-list records `_formListRendered` and adds its row count on the shared map, after aggregation.
/// `noResultsAbort` reads those with property access: a count of 0 aborts, and a missing rendered flag does not.
#[test]
fn a_rendered_form_list_counts_its_rows_on_the_shared_map() {
    use indexmap::IndexMap;
    use moqui_lib::object::Value;

    let dir = std::env::temp_dir().join(format!("moqui-forms-list-count-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let lists = dir.join("Lists.xml");
    std::fs::write(
        &lists,
        r#"<screen require-authentication="false">
    <actions><script><![CDATA[
        none = []
        two = [{id:'a'},{id:'b'}]
        four = [{id:'c'},{id:'d'},{id:'e'},{id:'f'}]
    ]]></script></actions>
    <widgets>
        <form-list name="None" list="none"><field name="id"><default-field><display/></default-field></field></form-list>
        <form-list name="Two" list="two"><field name="id"><default-field><display/></default-field></field></form-list>
        <form-list name="Four" list="four"><field name="id"><default-field><display/></default-field></field></form-list>
    </widgets></screen>"#,
    )
    .unwrap();
    let empty = dir.join("Empty.xml");
    std::fs::write(
        &empty,
        r#"<screen require-authentication="false">
    <actions><script>none = []</script></actions>
    <widgets>
        <form-list name="None" list="none"><field name="id"><default-field><display/></default-field></field></form-list>
    </widgets></screen>"#,
    )
    .unwrap();
    let groups = dir.join("Groups.xml");
    std::fs::write(
        &groups,
        r#"<screen require-authentication="false">
    <actions><script>lines = [{party:'Acme', amount:2}, {party:'Zed', amount:5}, {party:'Acme', amount:3}]</script></actions>
    <widgets>
        <form-list name="Groups" list="lines">
            <field name="party" aggregate="group-by"><default-field><display/></default-field></field>
            <field name="amount" aggregate="sum"><default-field><display/></default-field></field>
        </form-list>
    </widgets></screen>"#,
    )
    .unwrap();
    let world = World::open("");
    let render = |path: &str| {
        let ctx = world.factory.new_context();
        let _entered = ctx.enter();
        let page = serve_at(&world.factory, request("GET", "/"), path);
        assert_eq!(page.status, 200, "{}", page.body_text());
        let shared = ctx.shared_map();
        (
            shared.get("_formListRendered").cloned(),
            shared.get("_formListResultCount").cloned(),
        )
    };
    assert_eq!(
        render(&empty.to_string_lossy()),
        (Some(Value::Bool(true)), Some(Value::I64(0)))
    );
    assert_eq!(
        render(&lists.to_string_lossy()),
        (Some(Value::Bool(true)), Some(Value::I64(6)))
    );
    // Three source rows in two groups. The count is the rows after aggregation.
    assert_eq!(
        render(&groups.to_string_lossy()),
        (Some(Value::Bool(true)), Some(Value::I64(2)))
    );

    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    let _ = serve_at(&world.factory, request("GET", "/"), &lists.to_string_lossy());
    // A bare name does not see the shared map.
    assert!(!crate::script::eval_condition("_formListRendered").unwrap());
    assert!(crate::script::eval_condition("ec.context.sharedMap._formListRendered").unwrap());
    let send = "attachmentInfo != null && (screenScheduled.noResultsAbort != 'Y' || !ec.context.sharedMap._formListRendered || ec.context.sharedMap._formListResultCount)";
    let mut scheduled = IndexMap::default();
    scheduled.insert("noResultsAbort".into(), Value::string("Y"));
    crate::script::set_context_name("screenScheduled", Value::Map(scheduled)).unwrap();
    crate::script::set_context_name("attachmentInfo", Value::Map(IndexMap::default())).unwrap();
    assert!(crate::script::eval_condition(send).unwrap(), "a count of 6 still sends");
    ctx.shared_map().insert("_formListResultCount".into(), Value::I64(0));
    assert!(!crate::script::eval_condition(send).unwrap(), "a count of 0 aborts");
    ctx.shared_map().shift_remove("_formListRendered");
    assert!(
        crate::script::eval_condition(send).unwrap(),
        "no rendered flag does not abort"
    );
    ctx.shared_map().insert("_formListRendered".into(), Value::Bool(true));
    let mut allow = IndexMap::default();
    allow.insert("noResultsAbort".into(), Value::string("N"));
    crate::script::set_context_name("screenScheduled", Value::Map(allow)).unwrap();
    assert!(
        crate::script::eval_condition(send).unwrap(),
        "noResultsAbort other than Y sends"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A section-iterate in a form-list cell renders as a unit of its own; the cells after it still belong to the row's
/// form, so the row's submit posts the row.
#[test]
fn a_section_in_a_form_list_cell_keeps_the_rows_form_for_the_cells_after_it() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-section-cell-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("Form.xml").to_string_lossy().into_owned();
    std::fs::write(
        &root,
        r#"<screen require-authentication="false">
    <transition name="pack"><default-response url="."/></transition>
    <actions>
        <script>lines = [{item: 'Bolt', parts: ['a', 'b']}]</script>
    </actions>
    <widgets>
        <form-list name="Lines" list="lines" transition="pack">
            <field name="item"><default-field><display/></default-field></field>
            <field name="parts"><default-field>
                <section-iterate name="PartSection" list="parts" entry="part"><widgets>
                    <label text="${part}"/>
                </widgets></section-iterate>
            </default-field></field>
            <field name="quantity"><default-field><text-line size="6"/></default-field></field>
            <field name="packButton"><default-field><submit/></default-field></field>
        </form-list>
    </widgets>
</screen>"#,
    )
    .unwrap();
    let world = World::open("");
    let html = serve_at(&world.factory, request("GET", "/"), &root).body_text();
    assert!(html.contains("id=\"Lines_0\""), "the row's form: {html}");
    assert!(
        html.contains("id=\"Lines_quantity_0\"") && html.contains("id=\"Lines_packButton_0\""),
        "{html}"
    );
    let button = &html[html.find("id=\"Lines_packButton_0\"").unwrap()..];
    assert!(
        button[..button.find('>').unwrap()].contains("form=\"Lines_0\""),
        "{html}"
    );
    let quantity = &html[html.find("id=\"Lines_quantity_0\"").unwrap()..];
    assert!(
        quantity[..quantity.find('>').unwrap()].contains("form=\"Lines_0\""),
        "{html}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A list column whose title is written only on its conditional-field is headed by that title in every render mode, an
/// empty one by nothing (but in csv), and not by the field name in words (PR-UI-040: Staff's "Rate Text" and "Staff Link").
#[test]
fn a_list_column_titled_only_on_its_conditional_field_is_headed_by_that_title() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-conditional-title-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("Form.xml").to_string_lossy().into_owned();
    std::fs::write(
        &root,
        r#"<screen require-authentication="false">
    <transition name="staff"><default-response url="."/></transition>
    <actions>
        <script>shown = true; candidates = [{name: 'Ana', rateText: 'USD 140', marginText: '12%'}]</script>
    </actions>
    <widgets>
        <form-list name="Candidates" list="candidates" skip-form="true">
            <field name="name"><default-field title="Candidate"><display/></default-field></field>
            <field name="rateText"><conditional-field condition="shown" title="Cost"><display/></conditional-field>
                <default-field><ignored/></default-field></field>
            <field name="marginText"><conditional-field condition="shown" title="Margin"><display/></conditional-field></field>
            <field name="staffLink"><conditional-field condition="shown" title=""><link url="staff" text="Staff"/></conditional-field>
                <default-field><ignored/></default-field></field>
        </form-list>
    </widgets>
</screen>"#,
    )
    .unwrap();
    let world = World::open("");
    for mode in ["html", "qvt", "tui", "csv"] {
        let mut get = request("GET", "/");
        get.query.push(("renderMode".into(), mode.into()));
        let out = serve_at(&world.factory, get, &root).body_text();
        assert!(out.contains("Cost") && out.contains("Margin"), "{mode}: {out}");
        assert!(
            !out.contains("Rate Text") && !out.contains("Margin Text"),
            "{mode}: {out}"
        );
        // an empty title is a blank header; a csv column always has a name, as for an empty default-field title
        assert!(mode == "csv" || !out.contains("Staff Link"), "{mode}: {out}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A native date-time or time input starts at its value rounded to the minute step, so the browser takes it as valid
/// and the form posts the time it shows: the hour and the day roll over when needed.
#[test]
fn a_date_time_starts_on_its_minute_step() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-minute-step-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("Form.xml").to_string_lossy().into_owned();
    std::fs::write(
        &root,
        r#"<screen require-authentication="false">
    <transition name="pack"><default-response url="."/></transition>
    <widgets>
        <form-single name="Pack" transition="pack">
            <field name="packDate"><default-field><date-time default-value="2026-10-23 10:01"/></default-field></field>
            <field name="lateDate"><default-field><date-time default-value="2026-10-23 23:58"/></default-field></field>
            <field name="quarterDate"><default-field>
                <date-time default-value="2026-10-23 10:08" minute-stepping="15"/></default-field></field>
            <field name="packTime"><default-field><date-time type="time" default-value="10:01"/></default-field></field>
            <field name="lateTime"><default-field><date-time type="time" default-value="23:59"/></default-field></field>
            <field name="textDate"><default-field>
                <date-time default-value="2026-10-23 10:01" format="dd/MM/yyyy HH:mm"/></default-field></field>
        </form-single>
    </widgets>
</screen>"#,
    )
    .unwrap();
    let world = World::open("");
    let html = serve_at(&world.factory, request("GET", "/"), &root).body_text();
    let value = |name: &str| {
        let at = html
            .find(&format!("id=\"Pack_{name}\""))
            .unwrap_or_else(|| panic!("{name}: {html}"));
        let rest = &html[at..];
        let input = &rest[..rest.find('>').unwrap()];
        let start = input
            .find("value=\"")
            .map(|index| index + 7)
            .unwrap_or_else(|| panic!("{input}"));
        input[start..start + input[start..].find('"').unwrap()].to_string()
    };
    assert_eq!(value("packDate"), "2026-10-23T10:00");
    assert_eq!(value("lateDate"), "2026-10-24T00:00");
    assert_eq!(value("quarterDate"), "2026-10-23T10:15");
    assert_eq!(value("packTime"), "10:00");
    assert_eq!(value("lateTime"), "00:00");
    // a text input with its own format has no step and keeps its minutes
    assert!(
        !value("textDate").is_empty() && !value("textDate").ends_with("10:00"),
        "{html}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A day saved as the user's midnight reaches the date widget again as epoch text, and shows as that day, so a form saved as it
/// is keeps it: for a user alone anywhere, and for colleagues in turn west of UTC. The text of a whole UTC day is that day for
/// everybody.
#[test]
fn a_date_widget_shows_the_users_day_of_a_time_stamp() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-user-day-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("Form.xml").to_string_lossy().into_owned();
    std::fs::write(
        &root,
        r#"<screen require-authentication="false">
    <transition name="save"><default-response url="."/></transition>
    <widgets>
        <form-single name="Edit" transition="save">
            <field name="fromDate"><default-field><date-time type="date"/></default-field></field>
        </form-single>
    </widgets>
</screen>"#,
    )
    .unwrap();
    let world = World::open("");
    let shown = |zone: &str, text: &str| {
        let mut get = request("GET", "/");
        get.query.push(("fromDate".into(), text.to_string()));
        let html = crate::l10n::with_time_zone(zone, || serve_at(&world.factory, get, &root)).body_text();
        let (_, value) = html
            .split_once("id=\"Edit_fromDate\" value=\"")
            .unwrap_or_else(|| panic!("{html}"));
        value.split('"').next().unwrap_or_default().to_string()
    };
    let millis = |text: &str| text.parse::<jiff::Timestamp>().unwrap().as_millisecond().to_string();
    // what a save stores: the day is read as the user's midnight
    let save = |zone: &str, day: &str| {
        let of_zone = crate::l10n::zone_by_name(zone).unwrap();
        let midnight = moqui_lib::object::parse_timestamp(day, &of_zone).unwrap();
        midnight.as_millisecond().to_string()
    };
    for day in ["2026-08-01", "2026-12-31"] {
        let utc = millis(&format!("{day}T00:00:00Z"));
        for zone in [
            "Pacific/Auckland",
            "Asia/Kolkata",
            "Europe/Berlin",
            "America/Chicago",
            "UTC",
        ] {
            let mut stored = save(zone, day);
            for _ in 0..2 {
                assert_eq!(shown(zone, &stored), day, "{zone}");
                stored = save(zone, &shown(zone, &stored));
            }
            assert_eq!(shown(zone, &utc), day, "{zone}");
            assert_eq!(shown(zone, day), day, "{zone}");
        }
        let mut stored = save("America/New_York", day);
        for turn in 0..5 {
            let zone = ["America/Chicago", "America/New_York"][turn % 2];
            assert_eq!(shown(zone, &stored), day, "save {turn}, {zone}");
            stored = save(zone, &shown(zone, &stored));
        }
    }
    // the user's day of a time east of UTC, the UTC day west of it
    assert_eq!(shown("Pacific/Auckland", &millis("2026-08-01T20:30:00Z")), "2026-08-02");
    assert_eq!(shown("America/Chicago", &millis("2026-08-02T03:30:00Z")), "2026-08-02");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pass-through parameter the form has a field for is posted by that field only, so a service gets one value and
/// not a list of two; the others are hidden inputs.
#[test]
fn a_pass_through_parameter_with_a_field_is_not_also_hidden() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-pass-through-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("Form.xml").to_string_lossy().into_owned();
    std::fs::write(
        &root,
        r#"<screen require-authentication="false">
    <transition name="pack"><default-response url="."/></transition>
    <widgets>
        <form-single name="PackItem" transition="pack" pass-through-parameters="true">
            <field name="shipmentId"><default-field><hidden/></default-field></field>
            <field name="quantity"><default-field><text-line/></default-field></field>
        </form-single>
    </widgets>
</screen>"#,
    )
    .unwrap();
    let world = World::open("");
    let mut get = request("GET", "/");
    get.query.push(("shipmentId".to_string(), "100000".to_string()));
    get.query.push(("facilityId".to_string(), "ZIRET_WH".to_string()));
    let html = serve_at(&world.factory, get, &root).body_text();
    assert_eq!(html.matches("name=\"shipmentId\"").count(), 1, "{html}");
    assert_eq!(html.matches("name=\"facilityId\"").count(), 1, "{html}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `{screen}/actions/{tree}` answers the jstree nodes of a tree: the root's sub-nodes for `treeNodeId=#`, a node's own
/// for its id and `treeNodeName`, with the children of the nodes on `treeOpenPath`.
#[test]
fn a_tree_answers_its_node_data() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-tree-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("Tree.xml").to_string_lossy().into_owned();
    std::fs::write(
        &root,
        r#"<screen require-authentication="false">
    <transition name="show"><default-response url="."/></transition>
    <widgets>
        <tree name="Places">
            <tree-node name="Country">
                <actions><set field="cities" from="nodeList_entry.cities"/></actions>
                <link url="show" text="${nodeList_entry.name}" id="${nodeList_entry.code}"><parameter name="code" from="nodeList_entry.code"/></link>
                <tree-sub-node node-name="City" list="cities"/>
            </tree-node>
            <tree-node name="City">
                <condition><expression>nodeList_entry.name != 'Hidden'</expression></condition>
                <label text="${nodeList_entry.name}" id="${treeNodeId}/${nodeList_entry.name}"/>
            </tree-node>
            <tree-sub-node node-name="Country" list="countries">
                <actions><script>countries = [{code: 'FR', name: 'France', cities: [{name: 'Paris'}, {name: 'Hidden'}]}, {code: 'IS', name: 'Iceland', cities: []}]</script></actions>
            </tree-sub-node>
        </tree>
    </widgets>
</screen>"#,
    )
    .unwrap();
    let world = World::open("");
    let fetch = |pairs: &[(&str, &str)]| -> serde_json::Value {
        let mut get = request("GET", "/actions/Places");
        get.query = pairs
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect();
        let response = serve_at(&world.factory, get, &root);
        assert_eq!(response.status, 200, "{}", response.body_text());
        serde_json::from_str(&response.body_text()).unwrap()
    };
    let top = fetch(&[("treeNodeId", "#")]);
    assert_eq!(top[0]["id"], "FR", "{top}");
    assert_eq!(top[0]["text"], "France");
    assert_eq!(top[0]["li_attr"]["treeNodeName"], "Country");
    assert_eq!(top[0]["children"], true, "France has a city to show: {top}");
    assert_eq!(top[1]["children"], false, "{top}");
    // `show` only redirects to `.`, so the link is the screen itself, with the node's parameter.
    assert_eq!(top[0]["a_attr"]["href"].as_str().unwrap(), "/?code=FR", "{top}");
    let opened = fetch(&[("treeNodeId", "#"), ("treeOpenPath", "FR")]);
    assert_eq!(opened[0]["state"]["opened"], true, "{opened}");
    assert_eq!(opened[0]["children"][0]["id"], "FR/Paris", "{opened}");
    assert_eq!(
        opened[0]["children"].as_array().unwrap().len(),
        1,
        "the condition leaves out Hidden: {opened}"
    );
    let cities = fetch(&[("treeNodeId", "FR"), ("treeNodeName", "Country")]);
    // a node's own request has no Country entry in the context, so no cities
    assert!(cities.as_array().unwrap().is_empty(), "{cities}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A tree link that loads a container (`dynamic-load-id`) through a transition that changes data is marked
/// `loadMethod: post`, so the client sends it as a POST with its parameters in the body and the session token; the same
/// link as a GET with its query is refused and runs nothing (SEC-RTE-08, Tools' DataDocFields `createFieldDynamic`). A
/// link through a read-only transition or one with no actions stays a load by GET, and no href is a `javascript:` URL.
#[test]
fn a_tree_link_that_loads_through_a_writing_transition_is_a_post() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-tree-post-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("Tree.xml").to_string_lossy().into_owned();
    std::fs::write(
        &root,
        r#"<screen require-authentication="false">
    <transition name="add"><actions><script>ec.web.sendJsonResponse({added: code})</script></actions>
        <default-response type="none"/></transition>
    <transition name="look" read-only="true"><default-response url="."/></transition>
    <transition name="open"><default-response url="."/></transition>
    <widgets>
        <tree name="Places">
            <tree-node name="Country">
                <link url="add" text="+ ${nodeList_entry}" id="${nodeList_entry}" dynamic-load-id="Fields"><parameter name="code" from="nodeList_entry"/></link>
            </tree-node>
            <tree-node name="Look">
                <link url="look" text="${nodeList_entry}" id="L${nodeList_entry}" dynamic-load-id="Fields"><parameter name="code" from="nodeList_entry"/></link>
            </tree-node>
            <tree-sub-node node-name="Country" list="countries"><actions><script>countries = ['FR']</script></actions></tree-sub-node>
            <tree-node name="Open">
                <link url="open" text="${nodeList_entry}" id="O${nodeList_entry}" dynamic-load-id="Fields"><parameter name="code" from="nodeList_entry"/></link>
            </tree-node>
            <tree-sub-node node-name="Look" list="looks"><actions><script>looks = ['IS']</script></actions></tree-sub-node>
            <tree-sub-node node-name="Open" list="opens"><actions><script>opens = ['NO']</script></actions></tree-sub-node>
        </tree>
    </widgets>
</screen>"#,
    )
    .unwrap();
    let world = World::open("");
    let mut get = request("GET", "/actions/Places");
    get.query.push(("treeNodeId".to_string(), "#".to_string()));
    let response = serve_at(&world.factory, get, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    let top: serde_json::Value = serde_json::from_str(&response.body_text()).unwrap();
    assert_eq!(top[0]["a_attr"]["loadMethod"], "post", "{top}");
    assert_eq!(top[0]["a_attr"]["loadId"], "Fields", "{top}");
    assert_eq!(top[0]["a_attr"]["href"], "/add?code=FR", "{top}");
    // a read-only transition, and one with no actions (mr-marble's message thread tree), still load by GET
    assert!(top[1]["a_attr"].get("loadMethod").is_none(), "{top}");
    assert_eq!(top[2]["a_attr"]["loadId"], "Fields", "{top}");
    assert!(top[2]["a_attr"].get("loadMethod").is_none(), "{top}");
    assert!(!top.to_string().contains("javascript:"), "{top}");

    let mut by_get = request("GET", "/add");
    by_get.query.push(("code".to_string(), "FR".to_string()));
    let refused = serve_at(&world.factory, by_get, &root);
    assert_eq!(refused.status, 400, "{}", refused.body_text());
    assert!(!refused.body_text().contains("added"), "{}", refused.body_text());
    let posted = serve_at(&world.factory, form_post("/add", "code=FR"), &root);
    assert_eq!(posted.status, 200, "{}", posted.body_text());
    assert!(posted.body_text().contains("\"added\""), "{}", posted.body_text());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A template file under a screen that says `include-child-content` renders inside the screen with the request in its
/// context; under another screen it is refused. A binary file is still sent.
#[test]
fn template_files_under_a_screen_render_as_its_child_content() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-child-content-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Alone")).unwrap();
    std::fs::create_dir_all(dir.join("Wrapped")).unwrap();
    std::fs::write(
        dir.join("Alone.xml"),
        r#"<screen require-authentication="false"><widgets><label text="alone screen"/></widgets></screen>"#,
    )
    .unwrap();
    std::fs::write(dir.join("Alone/Note.html.fancy"), "<p>Note for ${who}</p>").unwrap();
    std::fs::write(
        dir.join("Wrapped.xml"),
        r#"<screen require-authentication="false" include-child-content="true"><widgets><label text="wrapper"/><subscreens-active/></widgets></screen>"#,
    )
    .unwrap();
    std::fs::write(dir.join("Wrapped/Page.md.fancy"), "# Hello ${who}\n").unwrap();
    std::fs::write(dir.join("Wrapped/dot.png"), [0x89u8, b'P', b'N', b'G']).unwrap();
    let world = World::open("");
    let get = |root: &str, path: &str| {
        let mut get = request("GET", path);
        get.query.push(("who".into(), "Ada".into()));
        serve_at(&world.factory, get, &dir.join(root).to_string_lossy())
    };
    // Under a screen that does not include child content a template is a source, and refused.
    let alone = get("Alone.xml", "/Note.html.fancy");
    assert_eq!(alone.status, 404, "{}", alone.body_text());
    let wrapped = get("Wrapped.xml", "/Page.md.fancy").body_text();
    assert!(
        wrapped.contains("wrapper") && wrapped.contains("<h1>Hello Ada</h1>"),
        "{wrapped}"
    );
    let image = get("Wrapped.xml", "/dot.png");
    assert_eq!(image.status, 200);
    assert_eq!(image.header("content-type"), Some("image/png"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A drop-down with dynamic-options whose current value is not among its options shows the label the transition gives
/// for it, as `getFieldTransitionValue`.
#[test]
fn a_dynamic_drop_down_shows_the_transition_label_of_its_value() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-transition-value-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("Form.xml").to_string_lossy().into_owned();
    std::fs::write(
        &root,
        r#"<screen require-authentication="false">
    <transition name="kinds" read-only="true"><actions><script>ec.web.sendJsonResponse([{value: term, label: 'Kind ' + term}])</script></actions>
        <default-response type="none"/></transition>
    <actions><set field="kind" value="K7"/></actions>
    <widgets>
        <form-single name="Pick">
            <field name="kind"><default-field><drop-down><dynamic-options transition="kinds" server-search="true"/></drop-down></default-field></field>
        </form-single>
    </widgets>
</screen>"#,
    )
    .unwrap();
    let world = World::open("");
    let mut get = request("GET", "/");
    get.query.push(("renderMode".into(), "qvt".into()));
    let qvt = serve_at(&world.factory, get, &root).body_text();
    assert!(qvt.contains("Kind K7"), "{qvt}");
    let html = serve_at(&world.factory, request("GET", "/"), &root).body_text();
    assert!(html.contains(">Kind K7</option>"), "{html}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The label is that of the option whose value it is, asked for as the browser asks: a transition that finds others too, or
/// gives the selected one only when it is named, shows the right label, and one that does not know the value shows the value.
#[test]
fn a_dynamic_drop_down_never_shows_the_label_of_another_value() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-other-value-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("Form.xml").to_string_lossy().into_owned();
    let answers = [
        ("found", "[{value: 'K71', label: 'Other'}, {value: 'K7', label: 'Kind seven'}]"),
        (
            "asked",
            "{options: [{value: 'K1', label: 'Other'}].concat(selected === 'K7' ? [{value: 'K7', label: 'Kind asked'}] : [])}",
        ),
        ("unknown", "[{value: 'K1', label: 'Other'}, 'Other']"),
        ("named", "[{kindId: 'K1', kindName: 'Other'}, {kindId: 'K7', kindName: 'Kind named'}]"),
        ("one", "{value: 'K7', label: 'Kind alone'}"),
        ("oneOther", "{value: 'K1', label: 'Other'}"),
    ];
    let transitions: String = answers
        .iter()
        .map(|(name, answer)| {
            format!(
                r#"<transition name="{name}" read-only="true"><actions><script>ec.web.sendJsonResponse({answer})</script></actions>
                <default-response type="none"/></transition>"#
            )
        })
        .collect();
    let fields: String = answers
        .iter()
        .map(|(name, _)| {
            let named = if *name == "named" {
                r#" value-field="kindId" label-field="kindName""#
            } else {
                ""
            };
            format!(
                r#"<field name="{name}Kind" from="'K7'"><default-field><drop-down>
                <dynamic-options transition="{name}" server-search="true"{named}/></drop-down></default-field></field>"#
            )
        })
        .collect();
    std::fs::write(
        &root,
        format!(
            r#"<screen require-authentication="false">{transitions}
    <widgets><form-single name="Pick">{fields}
        <field name="amount" from="'5'"><default-field><display dynamic-transition="oneOther"/></default-field></field>
    </form-single></widgets></screen>"#
        ),
    )
    .unwrap();
    let world = World::open("");
    let html = serve_at(&world.factory, request("GET", "/"), &root).body_text();
    for label in ["Kind seven", "Kind asked", "Kind named", "Kind alone"] {
        assert!(html.contains(&format!(">{label}</option>")), "{label}: {html}");
    }
    assert_eq!(html.matches(">K7</option>").count(), 2, "{html}");
    assert!(!html.contains(">Other</option>"), "{html}");
    let mut get = request("GET", "/");
    get.query.push(("renderMode".into(), "qvt".into()));
    let qvt = serve_at(&world.factory, get, &root).body_text();
    for label in ["Kind seven", "Kind asked", "Kind named", "Kind alone"] {
        assert!(qvt.contains(label), "{label}: {qvt}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A multi form-list posts `name_N` for each row with `_isMulti=true`; the service-call shortcut of the transition it posts
/// to (whose `multi` then defaults to `parameter`) calls the service once for each row. A shortcut no multi form posts to
/// is one call with `_isMulti=true` too, and in a row a value the always-actions pinned is not replaced by a posted
/// `name_N` (SEC-RTE-81).
#[test]
fn a_multi_form_post_calls_the_transition_service_for_each_row() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-multi-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let services = dir.join("RowServices.xml");
    std::fs::write(
        &services,
        r#"<services>
    <service verb="save" noun="Row" authenticate="false">
        <in-parameters><parameter name="testId"/><parameter name="testMedium"/></in-parameters>
        <actions><entity-make-value entity-name="moqui.test.TestEntity" value-field="made" map="context"/><entity-create value-field="made"/></actions>
    </service>
</services>"#,
    )
    .unwrap();
    let root = dir.join("Rows.xml").to_string_lossy().into_owned();
    std::fs::write(
        &root,
        r#"<screen require-authentication="false">
    <transition name="saveRows" require-session-token="false"><service-call name="save#Row"/><default-response type="none"/></transition>
    <transition name="saveExplicit" require-session-token="false"><service-call name="save#Row" multi="true" in-map="Object.assign({}, context, {testMedium: 'inmap'})"/><default-response type="none"/></transition>
    <widgets><form-list name="Rows" list="rows" transition="saveRows" multi="true">
        <field name="testId"><default-field><display/></default-field></field>
        <field name="testMedium"><default-field><text-line/></default-field></field></form-list></widgets>
</screen>"#,
        )
        .unwrap();
    let pinned = dir.join("Pinned.xml").to_string_lossy().into_owned();
    std::fs::write(
        &pinned,
        r#"<screen require-authentication="false">
    <always-actions><set field="testMedium" value="pinned"/></always-actions>
    <transition name="saveOne" require-session-token="false"><service-call name="save#Row"/><default-response type="none"/></transition>
    <transition name="saveRows" require-session-token="false"><service-call name="save#Row"/><default-response type="none"/></transition>
    <widgets><form-list name="Rows" list="rows" transition="saveRows" multi="true">
        <field name="testId"><default-field><display/></default-field></field>
        <field name="testMedium"><default-field><text-line/></default-field></field></form-list></widgets>
</screen>"#,
    )
    .unwrap();
    let world = World::open("");
    {
        let ctx = world.factory.new_context();
        let _entered = ctx.enter();
        let failures = crate::service::lint(std::slice::from_ref(&services)).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    let posted = serve_at(
        &world.factory,
        form_post(
            "/saveRows",
            "testId_0=R0&testMedium_0=first&testId_1=R1&testMedium_1=second&_isMulti=true",
        ),
        &root,
    );
    assert!(posted.status < 400, "{}", posted.body_text());
    let medium = |id: &str| {
        let ctx = world.factory.new_context();
        let _entered = ctx.enter();
        world
            .facade
            .find("moqui.test.TestEntity")
            .unwrap()
            .eq("testId", moqui_lib::object::Value::string(id))
            .one()
            .unwrap()
            .and_then(|row| row.get("testMedium").map(moqui_lib::object::to_plain_string))
    };
    assert_eq!(medium("R0").as_deref(), Some("first"));
    assert_eq!(medium("R1").as_deref(), Some("second"));
    // an explicit multi call no multi form posts to: what its in-map sets itself is kept over a posted row
    let explicit = serve_at(
        &world.factory,
        form_post("/saveExplicit", "_isMulti=true&testId_0=E0&testMedium_0=posted"),
        &root,
    );
    assert!(explicit.status < 400, "{}", explicit.body_text());
    assert_eq!(medium("E0").as_deref(), Some("inmap"));
    // no multi form posts to saveOne: the post is one call with the screen's values, and the rows reach nothing
    let one = serve_at(
        &world.factory,
        form_post(
            "/saveOne",
            "testId=S1&testMedium=posted&_isMulti=true&testId_0=S2&testMedium_0=posted",
        ),
        &pinned,
    );
    assert!(one.status < 400, "{}", one.body_text());
    assert_eq!(medium("S1").as_deref(), Some("pinned"));
    assert_eq!(medium("S2"), None, "a posted row of a single call");
    // a multi form's rows run, each with the pinned value in place of the posted one
    let rows = serve_at(
        &world.factory,
        form_post(
            "/saveRows",
            "testMedium=posted&_isMulti=true&testId_0=P0&testMedium_0=posted",
        ),
        &pinned,
    );
    assert!(rows.status < 400, "{}", rows.body_text());
    assert_eq!(medium("P0").as_deref(), Some("pinned"));
    // the request's plain value the same as the pinned one does not let the row's through
    let same = serve_at(
        &world.factory,
        form_post(
            "/saveRows",
            "testMedium=pinned&_isMulti=true&testId_0=P1&testMedium_0=posted",
        ),
        &pinned,
    );
    assert!(same.status < 400, "{}", same.body_text());
    assert_eq!(medium("P1").as_deref(), Some("pinned"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `ec.web.sendTextResponse(text, contentType, filename)` sends the text with that type (UTF-8, text/plain by default) and with
/// a file name as an attachment of that name, a null text as empty; an uploaded file reads in the charset given to
/// `getString(charset)` (and its stream to `getText(charset)`), UTF-8 without one.
#[test]
fn a_text_response_takes_a_type_and_a_file_name_and_an_upload_reads_in_its_charset() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-text-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("Text.xml").to_string_lossy().into_owned();
    std::fs::write(
        &root,
        r#"<screen require-authentication="false">
    <transition name="csv" read-only="true"><actions><script>ec.web.sendTextResponse('a,b\n', 'text/csv', 'Report 1.csv')</script></actions>
        <default-response type="none"/></transition>
    <transition name="page" read-only="true"><actions><script>ec.web.sendTextResponse('&lt;p&gt;x&lt;/p&gt;', 'text/html', null)</script></actions>
        <default-response type="none"/></transition>
    <transition name="none" read-only="true"><actions><script>ec.web.sendTextResponse(null)</script></actions>
        <default-response type="none"/></transition>
    <transition name="upload" require-session-token="false">
        <actions><script><![CDATA[
            const doc = ec.web.multiPartParameters.doc
            ec.web.sendJsonResponse({utf8: doc.getString(), w1252: doc.getString('windows-1252'), latin: doc.getString('ISO-8859-1'),
                stream: doc.getInputStream().getText('windows-1252')})
        ]]></script></actions>
        <default-response type="none"/>
    </transition>
    <widgets><label text="text"/></widgets>
</screen>"#,
    )
    .unwrap();
    let world = World::open("");
    let csv = serve_at(&world.factory, request("GET", "/csv"), &root);
    assert_eq!(csv.status, 200, "{}", csv.body_text());
    assert_eq!(csv.body_text(), "a,b\n");
    assert_eq!(csv.header("Content-Type"), Some("text/csv;charset=UTF-8"));
    assert_eq!(
        csv.header("Content-Disposition"),
        Some("attachment; filename=\"Report_1.csv\"; filename*=utf-8''Report%201.csv")
    );
    let html = serve_at(&world.factory, request("GET", "/page"), &root);
    assert_eq!(
        html.header("Content-Type"),
        Some("text/html;charset=UTF-8"),
        "{}",
        html.body_text()
    );
    assert_eq!(
        html.header("Content-Disposition"),
        Some("inline"),
        "as Java's with no file name"
    );
    assert_eq!(html.body_text(), "<p>x</p>");
    let none = serve_at(&world.factory, request("GET", "/none"), &root);
    assert_eq!(none.status, 200);
    assert_eq!(none.body_text(), "");
    assert_eq!(none.header("Content-Type"), Some("text/plain;charset=UTF-8"));

    // "café “quoted”" in windows-1252: é is E9, the quotes 93 and 94
    let mut body = Vec::new();
    body.extend_from_slice(
        b"--BoUnD\r\nContent-Disposition: form-data; name=\"doc\"; filename=\"contacts.csv\"\r\nContent-Type: text/csv\r\n\r\n",
    );
    body.extend_from_slice(&[
        b'c', b'a', b'f', 0xE9, b' ', 0x93, b'q', b'u', b'o', b't', b'e', b'd', 0x94,
    ]);
    body.extend_from_slice(b"\r\n--BoUnD--\r\n");
    let mut post = request("POST", "/upload");
    post.set_header("content-type", "multipart/form-data; boundary=BoUnD");
    post.body = body;
    let answer = serve_at(&world.factory, post, &root);
    assert_eq!(answer.status, 200, "{}", answer.body_text());
    let json = crate::service::parse_json(&answer.body_text()).unwrap();
    let get = |key: &str| match &json {
        moqui_lib::object::Value::Map(map) => moqui_lib::object::to_plain_string(map.get(key).unwrap()),
        other => panic!("{other:?}"),
    };
    assert_eq!(get("w1252"), "café \u{201c}quoted\u{201d}");
    assert_eq!(get("stream"), "café \u{201c}quoted\u{201d}");
    assert_eq!(
        get("latin"),
        "café \u{93}quoted\u{94}",
        "ISO-8859-1 is byte for byte, as Java"
    );
    assert_eq!(
        get("utf8"),
        "caf\u{fffd} \u{fffd}quoted\u{fffd}",
        "not UTF-8: replaced, as Java's decoder"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The request owns its spooled uploads: a script that keeps one past its request (here on the global object, which
/// both engines' runtimes keep for the thread) does not keep its spool file, which goes when the request ends, and a
/// later request that reaches it gets an error, not the bytes.
#[test]
fn a_spooled_upload_goes_when_its_request_ends_while_a_script_still_holds_it() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-spool-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("Keep.xml").to_string_lossy().into_owned();
    std::fs::write(
        &root,
        r#"<screen require-authentication="false">
    <transition name="keep" require-session-token="false">
        <actions><script><![CDATA[
            // own properties of the global object: a plain assignment would go to the context stack
            const keep = (name, value) => Object.defineProperty(globalThis, name, {value, writable: true, configurable: true})
            const upload = ec.web.multiPartParameters.doc
            const stream = upload.getInputStream()
            keep('keptUpload', upload)
            keep('keptStream', stream)
            ec.web.sendJsonResponse({size: upload.size, head: stream.read(0, 3).length})
        ]]></script></actions>
        <default-response type="none"/>
    </transition>
    <transition name="read" read-only="true">
        <actions><script><![CDATA[
            let failed = ''
            try { globalThis.keptUpload.getString() } catch (e) { failed = String(e.message) }
            delete globalThis.keptUpload
            delete globalThis.keptStream
            ec.web.sendJsonResponse({failed: failed})
        ]]></script></actions>
        <default-response type="none"/>
    </transition>
    <widgets><label text="keep"/></widgets>
</screen>"#,
    )
    .unwrap();
    let world = World::open("");
    let spool = crate::web::multipart::Spool {
        dir: dir.join("spool"),
        memory_limit: 100,
        field_limit: 1000,
        fields_total: usize::MAX,
        memory_total: usize::MAX,
        max_total: u64::MAX,
    };
    let big = "x".repeat(5000);
    let (content_type, body) = multipart(&[("doc", big.as_str(), Some(("big.txt", "text/plain")))]);
    let mut reader = crate::web::multipart::MultipartReader::new(&content_type, Some(spool.clone())).unwrap();
    reader.feed(&body).unwrap();
    let mut post = request("POST", "/keep");
    post.set_header("content-type", content_type);
    post.multipart = Some(std::sync::Arc::new(reader.finish().unwrap()));
    assert_eq!(std::fs::read_dir(&spool.dir).unwrap().count(), 1);
    let kept = serve_at(&world.factory, post, &root);
    assert_eq!(kept.status, 200, "{}", kept.body_text());
    assert!(kept.body_text().contains("5000"), "{}", kept.body_text());
    assert_eq!(
        std::fs::read_dir(&spool.dir).unwrap().count(),
        0,
        "the spool file went with its request"
    );
    let read = serve_at(&world.factory, request("GET", "/read"), &root);
    assert_eq!(read.status, 200, "{}", read.body_text());
    let text = read.body_text();
    // QuickJS's object reads the gone file; oxide's object was let go when its script ended
    assert!(
        text.contains("no longer available") || text.contains("was let go"),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// What a client shows of a refused transition carries the messages only, never the Rust source location of the
/// error (`crates/...rs:line:col` after "Rust:"), which stays in the server log: a service whose body fails in Rust
/// (its failure in the message facade), a service that is not there called from a script, and the JSON answer of a
/// script after a failed call.
#[test]
fn a_refused_transitions_errors_carry_no_rust_source_location() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-rust-origin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let services = dir.join("OriginServices.xml");
    std::fs::write(
        &services,
        "<services><service verb=\"fail\" noun=\"InRust\" authenticate=\"anonymous-all\"><actions><script><![CDATA[\n\
         ec.resource.getLocationText('component://MissingDiagnostics/screen/A.xml')\n]]></script></actions></service></services>",
    )
    .unwrap();
    let screen = r#"<screen require-authentication="false">
    <transition name="failService" require-session-token="false">
        <service-call name="fail#InRust"/>
        <default-response url="."/><error-response url="."/>
    </transition>
    <transition name="missingService" require-session-token="false">
        <actions><script>ec.service.sync().name('no.such.Services.do#Nothing').call()</script></actions>
        <default-response url="."/><error-response url="."/>
    </transition>
    <transition name="throws" require-session-token="false">
        <actions><script>ec.resource.getLocationText('component://MissingDiagnostics/screen/B.xml')</script></actions>
        <default-response url="."/><error-response url="."/>
    </transition>
    <transition name="jsonAnswer" require-session-token="false">
        <actions><script>
            ec.service.sync().name('fail#InRust').call()
            ec.web.sendJsonResponse({done: false})
        </script></actions>
        <default-response type="none"/>
    </transition>
    <widgets><label text="the page"/></widgets>
</screen>"#;
    std::fs::write(dir.join("Origin.xml"), screen).unwrap();
    let root = dir.join("Origin.xml").to_string_lossy().into_owned();
    let world = World::open("");
    {
        let ctx = world.factory.new_context();
        let _entered = ctx.enter();
        let failures = crate::service::lint(std::slice::from_ref(&services)).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    for path in ["/failService", "/missingService", "/throws", "/jsonAnswer"] {
        let mut post = request("POST", path);
        post.set_header("accept", "application/json");
        post.set_header("x-requested-with", "XMLHttpRequest");
        let answer = serve_at(&world.factory, post, &root);
        let text = answer.body_text();
        assert!(
            text.contains("MissingDiagnostics") || text.contains("no.such.Services"),
            "{path}: {} {text}",
            answer.status
        );
        assert!(!text.contains("crates/") && !text.contains("Rust:"), "{path}: {text}");
        assert!(!text.contains(".rs:"), "{path}: {text}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An auto foreign key with 1 to 200 related rows is a drop-down. `fromDate` on an edit defaults to now.
/// Zero rows and more than 200 are a text line with no size. Display stays `display-entity`.
#[test]
fn an_auto_foreign_key_is_a_drop_down_and_from_date_defaults_to_now() {
    use moqui_lib::node::MNode;
    use moqui_lib::object::Value;

    let dir = std::env::temp_dir().join(format!("moqui-forms-auto-fk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let services = dir.join("AutoServices.xml");
    std::fs::write(
        &services,
        r#"<services>
    <service verb="save" noun="Source" authenticate="false">
        <in-parameters>
            <parameter name="dataSourceTypeEnumId" entity-name="moqui.basic.DataSource"/>
            <parameter name="when" type="Timestamp"/>
            <parameter name="memberFrom" type="Timestamp" entity-name="moqui.security.UserGroupMember" field-name="fromDate"/>
        </in-parameters>
    </service>
</services>"#,
    )
    .unwrap();
    let widget = |field: &str, entity: &str, kind: &str| {
        format!(
            r#"<field name="{field}"><default-field><auto-widget-entity entity-name="{entity}" field-type="{kind}"/></default-field></field>"#
        )
    };
    let screen = format!(
        r#"<screen require-authentication="false"><widgets>
        <form-single name="MemberEdit"><auto-fields-entity entity-name="moqui.security.UserGroupMember" field-type="edit"/></form-single>
        <form-single name="MemberFind"><auto-fields-entity entity-name="moqui.security.UserGroupMember" field-type="find"/></form-single>
        <form-single name="CustomEdit"><auto-fields-entity entity-name="moqui.test.TestCustom" field-type="edit"/></form-single>
        <form-single name="ServerEdit"><auto-fields-entity entity-name="moqui.basic.email.EmailServer" field-type="edit"/></form-single>
        <form-list name="AccountList" list="rows"><auto-fields-entity entity-name="moqui.security.UserAccount" field-type="display"/></form-list>
        <form-single name="EnumDisplay">{display}</form-single>
        <form-single name="EnumEdit">{edit}{indicator}</form-single>
        <form-single name="EnumFind">{find}</form-single>
        <form-list name="EnumHeader" list="rows">{header}</form-list>
        <form-single name="UpdateMasterEntityValue">{edit}</form-single>
        <form-single name="PlainEdit">{edit}</form-single>
        <form-single name="SourceEdit">{source}</form-single>
        <form-single name="ManyTypes">{edit}</form-single>
        <form-single name="Run"><auto-fields-service service-name="save#Source" field-type="edit"/></form-single>
    </widgets></screen>"#,
        display = widget("enumTypeId", "moqui.basic.Enumeration", "display"),
        edit = widget("enumTypeId", "moqui.basic.Enumeration", "edit"),
        indicator = widget("optionIndicator", "moqui.basic.Enumeration", "edit"),
        find = widget("enumTypeId", "moqui.basic.Enumeration", "find"),
        header = widget("enumTypeId", "moqui.basic.Enumeration", "find-display"),
        source = widget("dataSourceTypeEnumId", "moqui.basic.DataSource", "edit"),
    );
    std::fs::write(dir.join("Auto.xml"), screen).unwrap();
    let root = dir.join("Auto.xml").to_string_lossy().into_owned();
    let world = World::open("");
    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    let failures = crate::service::lint(std::slice::from_ref(&services)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");

    let assembled = |name: &str| {
        let facade = crate::screen::ScreenFacade::of(&world.factory);
        let def = facade.screen_def(&world.factory, &root).unwrap();
        let form = crate::screen::form::assemble(&facade, &world.factory, &def, name).unwrap();
        MNode::parse_text(name, &form.xml).unwrap()
    };
    let field_of = |form: &MNode, name: &str| {
        form.children_named("field")
            .into_iter()
            .find(|field| field.attribute_is("name", name))
            .unwrap_or_else(|| panic!("{name} in {}", form.write_string()))
    };
    let sub_of = |form: &MNode, name: &str, sub: &str| {
        field_of(form, name)
            .first_named(sub)
            .unwrap_or_else(|| panic!("{sub} of {name} in {}", form.write_string()))
    };

    // SEC-DAT-92: the auto fields leave out an encrypted field and the password fields, which the form would show
    // decrypted or as the stored hash
    let server = assembled("ServerEdit");
    let names = |form: &MNode| -> Vec<String> {
        form.children_named("field")
            .iter()
            .filter_map(|field| field.attribute("name"))
            .collect()
    };
    assert!(names(&server).contains(&"smtpHost".to_string()), "{:?}", names(&server));
    assert!(
        !names(&server)
            .iter()
            .any(|name| name == "mailPassword" || name == "smtpPassword"),
        "{:?}",
        names(&server)
    );
    // a json field has no widget
    assert_eq!(names(&assembled("CustomEdit")), ["testId", "testMedium"]);
    let accounts = assembled("AccountList");
    assert!(
        names(&accounts).contains(&"username".to_string()),
        "{:?}",
        names(&accounts)
    );
    assert!(
        !names(&accounts)
            .iter()
            .any(|name| name == "currentPassword" || name == "passwordSalt"),
        "{:?}",
        names(&accounts)
    );

    let member = assembled("MemberEdit");
    let group = sub_of(&member, "userGroupId", "default-field");
    let line = group.first_named("text-line").expect("no related rows is a text line");
    assert!(!line.has_attribute("size"), "{}", line.write_string());
    assert!(group.first_named("drop-down").is_none());
    let from = sub_of(&member, "fromDate", "default-field")
        .first_named("date-time")
        .unwrap();
    assert_eq!(
        from.attribute("default-value").as_deref(),
        Some("${ec.l10n.format(ec.user.nowTimestamp, 'yyyy-MM-dd HH:mm')}")
    );
    let thru = sub_of(&member, "thruDate", "default-field")
        .first_named("date-time")
        .unwrap();
    assert!(!thru.has_attribute("default-value"), "{}", thru.write_string());
    let member_find = assembled("MemberFind");
    let found = sub_of(&member_find, "fromDate", "default-field")
        .first_named("date-find")
        .unwrap();
    assert!(!found.has_attribute("default-value"), "{}", found.write_string());

    let insert = |entity: &str, pairs: &[(&str, &str)]| {
        let mut row = world.facade.make_value(entity).unwrap();
        for (name, value) in pairs {
            row.set(*name, Value::string(*value));
        }
        row.create(&world.facade).unwrap();
    };
    for index in 1..=2 {
        insert(
            "moqui.basic.EnumerationType",
            &[("enumTypeId", &format!("T{index}")), ("description", "Type")],
        );
    }
    let edited = assembled("EnumEdit");
    let drop = sub_of(&edited, "enumTypeId", "default-field")
        .first_named("drop-down")
        .expect("1 to 200 related rows is a drop-down");
    assert_eq!(drop.attribute("allow-empty").as_deref(), Some("true"));
    let options = drop.first_named("entity-options").unwrap();
    assert_eq!(
        options.attribute("text").as_deref(),
        Some("${description || ''} [${enumTypeId}]")
    );
    let find = options.first_named("entity-find").unwrap();
    assert_eq!(
        find.attribute("entity-name").as_deref(),
        Some("moqui.basic.EnumerationType")
    );
    assert_eq!(find.attribute("limit").as_deref(), Some("200"));
    assert_eq!(
        find.first_named("order-by").unwrap().attribute("field-name").as_deref(),
        Some("description")
    );
    let indicator = sub_of(&edited, "optionIndicator", "default-field")
        .first_named("drop-down")
        .unwrap();
    let keys: Vec<String> = indicator
        .children_named("option")
        .iter()
        .filter_map(|option| option.attribute("key"))
        .collect();
    assert_eq!(keys, ["Y", "N"]);
    assert!(indicator.first_named("entity-options").is_none());

    let find_form = assembled("EnumFind");
    assert!(sub_of(&find_form, "enumTypeId", "default-field")
        .first_named("drop-down")
        .is_some());
    let header = assembled("EnumHeader");
    assert!(sub_of(&header, "enumTypeId", "header-field")
        .first_named("drop-down")
        .is_some());
    assert!(sub_of(&header, "enumTypeId", "default-field")
        .first_named("display-entity")
        .is_some());
    let display = assembled("EnumDisplay");
    assert!(sub_of(&display, "enumTypeId", "default-field")
        .first_named("display-entity")
        .is_some());
    assert!(sub_of(&display, "enumTypeId", "default-field")
        .first_named("drop-down")
        .is_none());

    let master = assembled("UpdateMasterEntityValue");
    let link = sub_of(&master, "enumTypeId", "default-field")
        .first_named("link")
        .expect("UpdateMasterEntityValue adds an edit link");
    assert_eq!(link.attribute("url").as_deref(), Some("edit"));
    assert_eq!(
        link.attribute("text").as_deref(),
        Some("Edit Enumeration Type [${fieldValues.enumTypeId}]")
    );
    assert_eq!(link.attribute("condition").as_deref(), Some("enumTypeId"));
    assert_eq!(link.attribute("link-type").as_deref(), Some("anchor"));
    let parameters = link.children_named("parameter");
    assert_eq!(parameters[0].attribute("name").as_deref(), Some("aen"));
    assert_eq!(
        parameters[0].attribute("value").as_deref(),
        Some("moqui.basic.EnumerationType")
    );
    assert_eq!(parameters[1].attribute("name").as_deref(), Some("enumTypeId"));
    assert_eq!(
        parameters[1].attribute("from").as_deref(),
        Some("fieldValues.enumTypeId")
    );
    assert!(sub_of(&assembled("PlainEdit"), "enumTypeId", "default-field")
        .first_named("link")
        .is_none());

    for index in 0..201 {
        insert(
            "moqui.basic.Enumeration",
            &[
                ("enumId", &format!("Other{index}")),
                ("enumTypeId", "OtherType"),
                ("description", "Other"),
            ],
        );
    }
    insert(
        "moqui.basic.Enumeration",
        &[
            ("enumId", "Wanted"),
            ("enumTypeId", "DataSourceType"),
            ("description", "Wanted"),
        ],
    );
    let source = assembled("SourceEdit");
    let source_drop = sub_of(&source, "dataSourceTypeEnumId", "default-field")
        .first_named("drop-down")
        .expect("the title filter keeps the count inside 1..=200");
    let source_find = source_drop
        .first_named("entity-options")
        .unwrap()
        .first_named("entity-find")
        .unwrap();
    let condition = source_find.first_named("econdition").unwrap();
    assert_eq!(condition.attribute("field-name").as_deref(), Some("enumTypeId"));
    assert_eq!(condition.attribute("value").as_deref(), Some("DataSourceType"));
    assert_eq!(
        source_find.attribute("entity-name").as_deref(),
        Some("moqui.basic.Enumeration")
    );

    for index in 3..=201 {
        insert(
            "moqui.basic.EnumerationType",
            &[("enumTypeId", &format!("T{index}")), ("description", "Type")],
        );
    }
    let many = assembled("ManyTypes");
    let many_line = sub_of(&many, "enumTypeId", "default-field")
        .first_named("text-line")
        .expect("more than 200 related rows is a text line");
    assert!(!many_line.has_attribute("size"), "{}", many_line.write_string());
    assert!(sub_of(&many, "enumTypeId", "default-field")
        .first_named("drop-down")
        .is_none());

    let run = assembled("Run");
    assert!(sub_of(&run, "dataSourceTypeEnumId", "default-field")
        .first_named("drop-down")
        .is_some());
    assert!(sub_of(&run, "when", "default-field")
        .first_named("date-time")
        .unwrap()
        .attribute("default-value")
        .is_none());
    assert_eq!(
        sub_of(&run, "memberFrom", "default-field")
            .first_named("date-time")
            .unwrap()
            .attribute("default-value")
            .as_deref(),
        Some("${ec.l10n.format(ec.user.nowTimestamp, 'yyyy-MM-dd HH:mm')}")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A form-list's `list` that is a name in the context is that list as it is, as Java's `expression(list)` gives the object:
/// a time stamp in a row a host call put there is formatted by its field's format and keeps its class, and a long is a
/// Long, where a read through a script gave the time stamp's milliseconds and an Integer. An expression is evaluated, and
/// its time stamp's milliseconds text shows in the date format.
#[test]
fn a_form_list_reads_a_context_list_with_its_value_types() {
    use indexmap::IndexMap;
    use moqui_lib::object::Value;

    let dir = std::env::temp_dir().join(format!("moqui-forms-typed-list-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let screen = dir.join("Typed.xml");
    std::fs::write(
        &screen,
        r#"<screen require-authentication="false">
    <widgets>
        <form-list name="Typed" list="typedRows">
            <field name="when"><default-field><display format="yyyy-MM-dd HH:mm"/></default-field></field>
            <field name="count"><default-field><display/></default-field></field>
        </form-list>
        <form-list name="Nested" list="holder.rows">
            <field name="when"><default-field><display format="yyyy-MM-dd HH:mm"/></default-field></field>
        </form-list>
    </widgets></screen>"#,
    )
    .unwrap();
    let mut row = IndexMap::default();
    let world = World::open("");
    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    // in the zone the render formats in
    let zone = crate::l10n::time_zone();
    let stamp = moqui_lib::object::parse_timestamp("2024-03-05 14:07", &zone)
        .map(Value::Timestamp)
        .unwrap();
    row.insert("when".to_string(), stamp);
    row.insert("count".to_string(), Value::I64(7));
    let rows = Value::List(vec![Value::Map(row)]);
    crate::script::set_context_name("typedRows", rows.clone()).unwrap();
    let mut holder = IndexMap::default();
    holder.insert("rows".to_string(), rows);
    crate::script::set_context_name("holder", Value::Map(holder)).unwrap();
    let page = crate::screen::make_render(&world.factory)
        .root_screen(screen.to_string_lossy())
        .render_mode("html")
        .render()
        .unwrap();
    let text = page.body_text();
    assert_eq!(page.status, 200, "{text}");
    let typed = &text[text.find("Typed").unwrap()..text.find("Nested").unwrap_or(text.len())];
    assert!(
        typed.contains(r#"<span class="display Timestamp">2024-03-05 14:07</span>"#),
        "{typed}"
    );
    assert!(typed.contains(r#"<span class="display Long">7</span>"#), "{typed}");
    // The expression still goes through the script, where its time stamp is the milliseconds' text; under the display's
    // date format that text is the time stamp it was.
    let nested = &text[text.find("Nested").unwrap()..];
    assert!(
        nested.contains(r#"<span class="display String">2024-03-05 14:07</span>"#),
        "{nested}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// F14 for services (plans/archive/design-dev-aide.md): a form assembled while a service overlay holds the thread (a render in a
/// Dev AIDE Try) is made from the overlay's definition and is not kept, and one kept before is not used then; a render
/// after it has the registry's definition again.
#[test]
fn a_form_made_under_a_service_overlay_is_not_kept() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-service-overlay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("service")).unwrap();
    let services = dir.join("service/OverServices.xml");
    let widget_service = |parameter: &str| {
        format!(
            r#"<services><service verb="save" noun="Widget" authenticate="false"><in-parameters><parameter name="{parameter}"/></in-parameters></service></services>"#
        )
    };
    std::fs::write(&services, widget_service("onDisk")).unwrap();
    let screen = dir.join("Uses.xml");
    std::fs::write(
        &screen,
        r#"<screen require-authentication="false"><widgets><form-single name="Run"><auto-fields-service service-name="OverServices.save#Widget" field-type="edit"/></form-single></widgets></screen>"#,
    )
    .unwrap();
    let screen = screen.to_string_lossy().into_owned();
    let world = World::open("");
    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    assert!(crate::service::lint(std::slice::from_ref(&services))
        .unwrap()
        .is_empty());
    let facade = crate::screen::ScreenFacade::of(&world.factory);
    let assembled = || {
        let def = facade.screen_def(&world.factory, &screen).unwrap();
        crate::screen::form::assemble(&facade, &world.factory, &def, "Run")
            .unwrap()
            .xml
            .clone()
    };
    assert!(assembled().contains("onDisk"));
    let overlay = crate::service::overlay::ServiceOverlay::build(&[crate::service::overlay::OverlayFile {
        location: "component://test/service/OverServices.xml".into(),
        path: services.clone(),
        text: widget_service("inTheBuffer"),
    }])
    .unwrap();
    let under = crate::service::overlay::with(std::sync::Arc::new(overlay), assembled);
    assert!(under.contains("inTheBuffer") && !under.contains("onDisk"), "{under}");
    let after = assembled();
    assert!(after.contains("onDisk") && !after.contains("inTheBuffer"), "{after}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// plans/archive/High-Level-Review.md HL-015: a service reload drops only the screens whose forms looked up a service it
/// resolved again. A screen with a form of the changed service is made again with its new parameters; one that uses
/// no service is kept; one whose form took an implicit entity-auto name is made again when a service of that name is
/// added, since the lookup that found none is kept too.
#[test]
fn a_service_reload_makes_again_only_the_screens_that_looked_up_its_services() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-service-reload-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let services = dir.join("ReloadServices.xml");
    let widget_service = |parameters: &str| {
        format!(
            r#"<services><service verb="save" noun="Widget" authenticate="false"><in-parameters>{parameters}</in-parameters></service></services>"#
        )
    };
    std::fs::write(&services, widget_service(r#"<parameter name="first"/>"#)).unwrap();
    let screen = |name: &str, form: &str| {
        let path = dir.join(format!("{name}.xml"));
        std::fs::write(
            &path,
            format!(r#"<screen require-authentication="false"><widgets>{form}</widgets></screen>"#),
        )
        .unwrap();
        path.to_string_lossy().into_owned()
    };
    let uses = screen(
        "Uses",
        r#"<form-single name="Run"><auto-fields-service service-name="save#Widget" field-type="edit"/></form-single>"#,
    );
    let plain = screen(
        "Plain",
        r#"<form-single name="Run"><field name="title"><default-field><text-line/></default-field></field></form-single>"#,
    );
    let auto = screen(
        "Auto",
        r#"<form-single name="Run"><auto-fields-service service-name="create#moqui.basic.Enumeration" field-type="edit"/></form-single>"#,
    );
    let world = World::open("");
    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    assert!(crate::service::lint(std::slice::from_ref(&services))
        .unwrap()
        .is_empty());
    let facade = crate::screen::ScreenFacade::of(&world.factory);
    let assembled = |location: &str| {
        let def = facade.screen_def(&world.factory, location).unwrap();
        let form = crate::screen::form::assemble(&facade, &world.factory, &def, "Run").unwrap();
        (def, form.xml.clone())
    };
    let (_, uses_form) = assembled(&uses);
    assert!(
        uses_form.contains("first") && !uses_form.contains("second"),
        "{uses_form}"
    );
    let (plain_def, _) = assembled(&plain);
    let (auto_def, auto_form) = assembled(&auto);
    assert!(auto_form.contains("enumId"), "an entity-auto form: {auto_form}");
    let kept = |location: &str, def: &std::sync::Arc<crate::screen::ScreenDef>| {
        std::sync::Arc::ptr_eq(def, &facade.screen_def(&world.factory, location).unwrap())
    };

    // the service gains a parameter: the screen that used it is made again with it, the others stay
    std::fs::write(
        &services,
        widget_service(r#"<parameter name="first"/><parameter name="second"/>"#),
    )
    .unwrap();
    let reload = crate::service::define::reload(std::slice::from_ref(&services)).unwrap();
    let dropped = facade.forget_services(&reload.resolved);
    assert_eq!(dropped, std::slice::from_ref(&uses), "{reload:?}");
    assert!(kept(&plain, &plain_def) && kept(&auto, &auto_def));
    let (_, uses_form) = assembled(&uses);
    assert!(uses_form.contains("second"), "{uses_form}");

    // a service named as the implicit one is added: the screen whose form found none is made again
    let named = dir.join("ReloadEntityAuto.xml");
    std::fs::write(
        &named,
        r#"<services><service verb="create" noun="moqui.basic.Enumeration" authenticate="false"><in-parameters><parameter name="ownField"/></in-parameters></service></services>"#,
    )
    .unwrap();
    let reload = crate::service::define::reload(std::slice::from_ref(&named)).unwrap();
    assert!(
        reload
            .resolved
            .iter()
            .any(|name| name == "create#moqui.basic.Enumeration"),
        "{reload:?}"
    );
    let dropped = facade.forget_services(&reload.resolved);
    assert!(dropped.contains(&auto), "{dropped:?}");
    assert!(kept(&plain, &plain_def));
    let (_, auto_form) = assembled(&auto);
    assert!(auto_form.contains("ownField"), "{auto_form}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A templated `<text>` renders only a component's own file: one beside the screen renders, while a location the
/// request names elsewhere (another directory, `dbresource://`, `file:`, a path with `..`, a file under a dot directory
/// beside the screen, as a repository's `.git`) is logged and renders nothing, so a print screen's `templateLocation` or a wiki page's location cannot run a planted `.fancy` file as server
/// script (SEC-SCR-81).
#[test]
fn a_templated_text_renders_only_a_component_file() {
    let base = std::env::temp_dir().join(format!("moqui-forms-template-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (screens, planted) = (base.join("screens"), base.join("planted"));
    std::fs::create_dir_all(&screens).unwrap();
    std::fs::create_dir_all(&planted).unwrap();
    std::fs::write(screens.join("Own.html.fancy"), "own ${1 + 1}").unwrap();
    std::fs::write(planted.join("Evil.html.fancy"), "evil ${1 + 1}").unwrap();
    std::fs::create_dir_all(screens.join(".git")).unwrap();
    std::fs::write(screens.join(".git").join("Evil.html.fancy"), "evil ${1 + 1}").unwrap();
    let root = screens.join("Root.xml").to_string_lossy().into_owned();
    std::fs::write(
        &root,
        r#"<screen require-authentication="false"><widgets><text type="html" location="${templateLocation}"/></widgets></screen>"#,
    )
    .unwrap();
    let world = World::open("");
    let render = |location: &str| {
        let mut get = request("GET", "/");
        get.query.push(("templateLocation".into(), location.into()));
        serve_at(&world.factory, get, &root).body_text()
    };
    let own = render(&screens.join("Own.html.fancy").to_string_lossy());
    assert!(own.contains("own 2"), "{own}");
    let planted_file = planted.join("Evil.html.fancy").to_string_lossy().into_owned();
    let dotted = format!("{}/../planted/Evil.html.fancy", screens.display());
    for location in [
        planted_file.clone(),
        format!("file://{planted_file}"),
        "dbresource://WikiSpace/X/Evil.html.fancy".to_string(),
        dotted,
        "component://webroot/../../../tmp/Evil.html.fancy".to_string(),
        screens
            .join(".git")
            .join("Evil.html.fancy")
            .to_string_lossy()
            .into_owned(),
        "component://webroot/.git/Evil.html.fancy".to_string(),
    ] {
        let text = render(&location);
        assert!(
            !text.contains("evil 2") && !text.contains("evil ${"),
            "{location}: {text}"
        );
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// The warnings an event logs, as text.
struct WarnLines(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

impl tracing::Subscriber for WarnLines {
    fn enabled(&self, _metadata: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        struct Text(String);
        impl tracing::field::Visit for Text {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                self.0.push_str(&format!("{}={value:?} ", field.name()));
            }
        }
        if *event.metadata().level() == tracing::Level::WARN {
            let mut text = Text(String::new());
            event.record(&mut text);
            self.0.lock().unwrap().push(text.0);
        }
    }

    fn enter(&self, _span: &tracing::span::Id) {}

    fn exit(&self, _span: &tracing::span::Id) {}
}

/// Big-Reviews1 4.8: a form-list that draws more rows than `screen-facade@list-warn-rows` with no page keys is logged
/// as a warning, once for the screen's form; one with its keys, or a csv render, which asks for every row, is not.
#[test]
fn a_list_drawn_long_with_no_page_keys_is_logged_once() {
    let dir = std::env::temp_dir().join(format!("moqui-forms-list-warn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let screen = |name: &str, keys: &str| {
        let path = dir.join(name);
        std::fs::write(
            &path,
            format!(
                r#"<screen require-authentication="false">
    <actions><script>rows = [1, 2, 3, 4, 5].map(n => ({{n}})){keys}</script></actions>
    <widgets>
        <form-list name="Rows" list="rows" skip-form="true">
            <field name="n"><default-field title="N"><display/></default-field></field>
        </form-list>
    </widgets>
</screen>"#
            ),
        )
        .unwrap();
        path.to_string_lossy().into_owned()
    };
    let unpaged = screen("Unpaged.xml", "");
    let exported = screen("Exported.xml", "");
    let paged = screen("Paged.xml", "; rowsCount = 5; rowsPageMaxIndex = 0");
    let world = World::open(r#"<moqui-conf><screen-facade list-warn-rows="3"/></moqui-conf>"#);
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    tracing::subscriber::with_default(WarnLines(lines.clone()), || {
        let mut csv = request("GET", "/");
        csv.query.push(("renderMode".into(), "csv".into()));
        assert!(serve_at(&world.factory, csv, &exported).body_text().contains('5'));
        for _ in 0..2 {
            assert!(serve_at(&world.factory, request("GET", "/"), &unpaged)
                .body_text()
                .contains(">5<"));
        }
        serve_at(&world.factory, request("GET", "/"), &paged);
    });
    let warned: Vec<String> = lines
        .lock()
        .unwrap()
        .iter()
        .filter(|line| line.contains("list-warn-rows"))
        .cloned()
        .collect();
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(
        warned[0].contains("Unpaged.xml") && warned[0].contains("rows=5"),
        "{warned:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
