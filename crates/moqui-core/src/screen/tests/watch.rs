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

//! What a request with a tab's header registers in Entity Watch, and what the tab is told of the next write.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;

use moqui_lib::object::Value;

use super::{header_value, request, webroot, World};
use crate::screen::{serve_at, RenderOrigin};
use crate::watch::check::CHECK_HEADER;
use crate::watch::{form_text, record_key, Credential, Form, Live, TabKey, TabNews, TAB_HEADER, WATCHED_HEADER};
use crate::web::{WebRequest, WebResponse};

const JOB: &str = "moqui.basic.print.PrintJob";
/// Who may use an account, from a date and until one.
const MEMBER: &str = "moqui.basic.email.EmailAccountUser";

/// A screen about a print job, the same server-static, and transitions that read and write it.
fn fixture(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-watch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root")).unwrap();
    let anyone = "require-authentication=\"false\"";
    std::fs::write(
        dir.join("Root.xml"),
        format!("<screen {anyone}><widgets><subscreens-active/></widgets></screen>"),
    )
    .unwrap();
    let find =
        format!("ec.entity.find(\"{JOB}\").condition(\"printJobId\", ec.web.parameters.id).disableAuthz().one()");
    for (file, extra) in [("Point", ""), ("PointStatic", " server-static=\"qvt\"")] {
        let screen = format!(
            "<screen {anyone}{extra}>\
             <transition name=\"read\" method=\"get\" read-only=\"true\"><actions><script>\
             ec.web.sendJsonResponse({{ jobName: {find}.jobName }});</script></actions>\
             <default-response type=\"none\"/></transition>\
             <transition name=\"save\"><actions><script>const point = {find};\
             point.jobName = ec.web.parameters.jobName; ec.entity.find(\"{JOB}\").disableAuthz();\
             ec.artifactExecution.disableAuthz(); point.update();</script></actions>\
             <default-response type=\"none\"/></transition>\
             <transition name=\"note\"><actions><script>ec.message.addMessage(\"saved note\");</script></actions>\
             <default-response url=\"/Notes\"/></transition>\
             <actions><script>context.point = {find}; printJobId = point.printJobId;</script></actions>\
             <widgets><context record-entity=\"{JOB}\" record-id=\"${{printJobId}}\"/><label text=\"x\"/></widgets></screen>"
        );
        std::fs::write(dir.join(format!("Root/{file}.xml")), screen).unwrap();
    }
    let writes = format!(
        "<screen {anyone}>\
         <transition name=\"caught\" method=\"get\" read-only=\"true\"><actions><script>ec.artifactExecution.disableAuthz();\
         try {{ const job = {find}; job.jobName = \"x\"; job.update(); }} catch (err) {{ }}\
         ec.web.sendJsonResponse({{ made: true }});</script></actions><default-response type=\"none\"/></transition>\
         <transition name=\"opened\" method=\"get\" read-only=\"true\"><actions><script>\
         const last = ec.user.getPreference(\"LAST_POINT\"); ec.user.setPreference(\"LAST_POINT\", ec.web.parameters.at || \"check\");\
         ec.web.sendJsonResponse({{ last: last }});</script></actions><default-response type=\"none\"/></transition>\
         <actions><script>ec.artifactExecution.disableAuthz(); const job = {find}; job.jobName = \"x\";\
         job.update();</script></actions><widgets><label text=\"x\"/></widgets></screen>"
    );
    std::fs::write(dir.join("Root/Writes.xml"), writes).unwrap();
    // a find with the user's own authorization, of the record that the request names
    let named = format!(
        "<screen {anyone}><actions><script>printJobId = ec.web.parameters.id;\
         ec.entity.find(\"{JOB}\").condition(\"printJobId\", ec.web.parameters.found).one();</script></actions>\
         <widgets><context record-entity=\"{JOB}\" record-id=\"${{printJobId}}\"/></widgets></screen>"
    );
    std::fs::write(dir.join("Root/Named.xml"), named).unwrap();
    // the jobs of one name, and a page that fails after it read them
    let jobs = format!(
        "<screen {anyone}><actions><script>context.jobs = ec.entity.find(\"{JOB}\")\
         .condition(\"jobName\", ec.web.parameters.name).list();\
         if (ec.web.parameters.fail) ec.web.sendError(500, \"no\", null);</script></actions><widgets><label text=\"x\"/></widgets></screen>"
    );
    std::fs::write(dir.join("Root/Jobs.xml"), jobs).unwrap();
    let notes = format!(
        "<screen {anyone}><widgets><render-mode><text type=\"qvt\">${{ec.web.savedMessages.map((one) =&gt; one.message).join()}}</text></render-mode>\
         </widgets></screen>"
    );
    std::fs::write(dir.join("Root/Notes.xml"), notes).unwrap();
    // a form that is refused, a page that shows what was typed into it, and one whose service fills the user's context
    let form = format!(
        "<screen {anyone}><transition name=\"save\"><actions><script>ec.message.addError(\"no\");</script></actions>\
         <default-response type=\"none\"/><error-response type=\"none\"/></transition>\
         <widgets><render-mode><text type=\"qvt\">typed ${{ec.web.errorParameters.jobName}}</text></render-mode></widgets></screen>"
    );
    std::fs::write(dir.join("Root/Form.xml"), form).unwrap();
    let scoped = format!(
        "<screen {anyone}><always-actions><service-call name=\"setup#Scope\"/></always-actions><actions><script>\
         context.jobs = ec.entity.find(\"{JOB}\").condition(\"jobName\", \"late\").list();</script></actions>\
         <widgets><label text=\"x\"/></widgets></screen>"
    );
    std::fs::write(dir.join("Root/Scoped.xml"), scoped).unwrap();
    let services = format!(
        "<services><service verb=\"setup\" noun=\"Scope\" authenticate=\"false\" read-only=\"true\"><actions><script>\
         ec.user.context.jobOwners = Array.from(ec.entity.find(\"{JOB}\").selectField(\"printJobId,username\").disableAuthz().list(),\
         (row) => row.username);</script></actions></service></services>"
    );
    std::fs::write(dir.join("scope.xml"), services).unwrap();
    dir
}

struct Page {
    world: World,
    root: String,
    cookie: String,
    token: String,
    saves: Cell<u32>,
}

impl Page {
    fn open(name: &str) -> Self {
        Self::with_conf(name, "")
    }

    fn with_conf(name: &str, conf: &str) -> Self {
        let world = World::open(conf);
        world.user("ada", None);
        for id in ["P1", "P2"] {
            let mut point = world.facade.make_value(JOB).unwrap();
            point.set("printJobId", Value::string(id));
            point.set("jobName", Value::string("first"));
            point.create(&world.facade).unwrap();
        }
        let root = fixture(name).join("Root.xml").to_string_lossy().into_owned();
        let mut login = request("POST", "/rest/login");
        login.set_header("content-type", "application/x-www-form-urlencoded");
        login.body = b"username=ada&password=secret".to_vec();
        let answer = serve_at(&world.factory, login, &webroot().to_string_lossy());
        assert_eq!(answer.status, 200, "{}", answer.body_text());
        let cookie = header_value(&answer, "Set-Cookie").unwrap();
        let cookie = cookie.split(';').next().unwrap().split_once('=').unwrap().1.to_string();
        let token = header_value(&answer, "X-CSRF-Token").unwrap_or_default();
        Self {
            world,
            root,
            cookie,
            token,
            saves: Cell::new(0),
        }
    }

    fn send(&self, mut request: WebRequest, tab: &str) -> WebResponse {
        request.session_cookie = Some(self.cookie.clone());
        request.set_header("x-csrf-token", self.token.clone());
        if !tab.is_empty() {
            request.set_header(TAB_HEADER, tab);
        }
        serve_at(&self.world.factory, request, &self.root)
    }

    fn get(&self, path: &str, tab: &str) -> WebResponse {
        let mut asked = request("GET", path);
        asked.query = vec![("id".to_string(), "P1".to_string())];
        self.send(asked, tab)
    }

    /// The same request again, to look for changes.
    fn check(&self, path: &str, tab: &str) -> WebResponse {
        let mut asked = request("GET", path);
        asked.query = vec![("id".to_string(), "P1".to_string())];
        asked.set_header(CHECK_HEADER, "1");
        self.send(asked, tab)
    }

    fn save(&self, id: &str, tab: &str) {
        let mut asked = request("POST", "/Point/save");
        asked.set_header("content-type", "application/x-www-form-urlencoded");
        // another value each time: a save that changes nothing is told to nobody
        self.saves.set(self.saves.get() + 1);
        asked.body = format!("id={id}&jobName=name{}", self.saves.get()).into_bytes();
        let answer = self.send(asked, tab);
        assert_eq!(answer.status, 200, "{}", answer.body_text());
    }

    /// The tab `tab` of the user says it shows `scope`, and is told what there is.
    fn news(&self, tab: &str, scope: &str, load: u64) -> Vec<TabNews> {
        let watches = self.world.facade.watches();
        let key = TabKey {
            user: Arc::from("ada"),
            tab: Arc::from(tab),
        };
        let live = Live {
            visible: true,
            editing: false,
            scopes: vec![(Arc::from(scope), load)],
            up_to: load,
            heard: None,
        };
        assert_eq!(
            watches.show(key, Credential::Session(Arc::from("")), 7, live),
            Vec::<Arc<str>>::new(),
            "{scope} is held"
        );
        watches.take_news()
    }
}

/// A page's render, a server-static screen's data and a transition that only reads register what they read, each for the
/// part of the page the header names. A write of another tab is told to it, its own is told apart, and a write of a
/// record it does not show is not told.
#[test]
fn a_request_registers_what_it_read_for_its_tab() {
    let page = Page::open("reads");
    for (path, scope, load) in [
        ("/Point.qvt", "page", 1),
        ("/PointStatic/actions", "static", 2),
        ("/Point/read", "data", 3),
    ] {
        let answer = page.get(path, &format!("tab1;;{scope};{load}"));
        assert_eq!(answer.status, 200, "{path}: {}", answer.body_text());
        assert!(page.news("tab1", scope, load).is_empty(), "{path}");
        page.save("P2", "tab2");
        assert!(page.news("tab1", scope, load).is_empty(), "{path}: another record");
        page.save("P1", "tab2");
        let news = page.news("tab1", scope, load);
        assert_eq!(news.len(), 1, "{path}: {news:?}");
        let part = &news[0].scopes[0];
        assert!(part.changed && !part.own, "{path}: {part:?}");
        // the screens name the record they are about; the transition does not
        let changes: Vec<(&str, &str, Vec<&str>)> = part
            .focus
            .iter()
            .map(|focus| {
                let fields = focus.change.fields.iter().map(|field| &**field).collect();
                (&*focus.id, focus.change.origin.user.as_deref().unwrap_or(""), fields)
            })
            .collect();
        if scope == "data" {
            assert!(changes.is_empty(), "{changes:?}");
        } else {
            assert_eq!(changes.len(), 1, "{path}: {changes:?}");
            assert_eq!((changes[0].0, changes[0].1), ("P1", "ada"));
            assert!(changes[0].2.contains(&"jobName"), "{changes:?}");
        }
        page.save("P1", "tab1");
        let news = page.news("tab1", scope, load);
        assert!(news[0].scopes[0].own && !news[0].scopes[0].changed, "{path}: {news:?}");
    }
    let watchers = page.world.facade.watches().watchers_of(
        record_key(
            &page.world.facade,
            JOB,
            &[("printJobId".into(), Value::string("P1"))].into(),
        )
        .unwrap()
        .unwrap(),
    );
    assert!(watchers.is_empty(), "the last part shown names no record: {watchers:?}");
}

/// A list on a page is watched by its condition: the tab is told of a row that comes into it, though the page did not read it,
/// and of no other. What is no page of a tab, or fails, leaves no list behind.
#[test]
fn a_list_on_a_page_is_told_of_a_row_that_comes_into_it() {
    let page = Page::open("jobs");
    let facade = &page.world.facade;
    let lists = || facade.watches().stats().lists;
    let get = |tab: &str, name: &str, fail: &str| {
        let mut asked = request("GET", "/Jobs.qvt");
        asked.query = vec![
            ("name".to_string(), name.to_string()),
            ("fail".to_string(), fail.to_string()),
        ];
        page.send(asked, tab).status
    };
    let make = |id: &str, name: &str| {
        let mut job = facade.make_value(JOB).unwrap();
        job.set("printJobId", Value::string(id));
        job.set("jobName", Value::string(name));
        job.create(facade).unwrap();
    };
    assert_eq!((get("", "late", ""), get("tab1", "late", ""), lists()), (200, 200, 0));
    assert_ne!(get("tab1;;page;1", "late", "Y"), 200);
    assert_eq!(lists(), 0, "a failed page");
    assert_eq!((get("tab1;;page;2", "late", ""), lists()), (200, 1));
    assert!(page.news("tab1", "page", 2).is_empty());
    make("P3", "early");
    assert!(page.news("tab1", "page", 2).is_empty());
    make("P4", "late");
    let news = page.news("tab1", "page", 2);
    assert_eq!(news.len(), 1, "{news:?}");
    let part = &news[0].scopes[0];
    assert!(
        part.changed && part.focus.is_empty(),
        "nothing of the row is said: {part:?}"
    );
}

/// A page had the record that its context names when a find with its user's own authorization gave it: not when no find did, and
/// not when code read it with authorization disabled, as a check that then refuses does.
#[test]
fn a_page_that_only_names_a_record_did_not_read_it() {
    let page = Page::open("named");
    let had = |path: &str, found: &str, load: u64| {
        let mut asked = request("GET", path);
        asked.query = vec![
            ("id".to_string(), "P1".to_string()),
            ("found".to_string(), found.to_string()),
        ];
        let answer = page.send(asked, &format!("tab1;;page;{load}"));
        assert_eq!(answer.status, 200, "{path}: {}", answer.body_text());
        assert!(page.news("tab1", "page", load).is_empty());
        let key = [("printJobId".into(), Value::string("P1"))].into();
        let key = record_key(&page.world.facade, JOB, &key).unwrap().unwrap();
        let watchers = page.world.facade.watches().watchers_of(key);
        assert_eq!(watchers.len(), 1, "{path}");
        watchers[0].read
    };
    assert!(!had("/Named.qvt", "GONE", 1));
    assert!(had("/Named.qvt", "P1", 2));
    assert!(!had("/Point.qvt", "", 3));
    assert!(!had("/PointStatic/actions", "", 4));
}

/// A static template holds no data, a request without the header or without a part is of no page, a write is no read, and
/// with the conf's switch off nothing is registered.
#[test]
fn a_request_that_shows_no_records_registers_nothing() {
    let page = Page::open("none");
    let sets = || page.world.facade.watches().stats().sets;
    // without it a server-static screen is sent as any other, with its data
    let compiler = webroot().with_file_name("webroot/libs/vue/compiler-dom.cjs.js");
    assert!(
        compiler.exists(),
        "{} is missing; run ./moq build-js",
        compiler.display()
    );
    for (path, tab) in [
        ("/PointStatic.qvt", "tab1;;page;1"),
        ("/Point.qvt", ""),
        ("/Point.qvt", "tab1"),
        ("/Point.qvt", "tab 1;;page;1"),
        ("/NoSuch.qvt", "tab1;;page;1"),
    ] {
        page.get(path, tab);
        assert_eq!(sets(), 0, "{path} {tab}");
    }
    page.save("P1", "tab1;;page;1");
    assert_eq!(sets(), 0, "a transition that writes");
    let off = moqui_lib::node::MNode::parse_text(
        "conf",
        "<moqui-conf><entity-facade><entity-watch enabled=\"false\"/></entity-facade></moqui-conf>",
    )
    .unwrap();
    page.world.facade.watches().configure(&off);
    assert_eq!(page.get("/Point.qvt", "tab1;;page;1").status, 200);
    assert_eq!(sets(), 0, "switched off");
}

/// A check answers the page as the request did, and leaves nothing behind: no write goes through it, and what the session
/// gives once is there for the page after it. The answer of a page that shows such a thing says so.
#[test]
fn a_page_looking_for_changes_leaves_nothing_behind() {
    let page = Page::open("check");
    let watched = |answer: &WebResponse| header_value(answer, WATCHED_HEADER);
    let first = page.get("/Point.qvt", "tab1;;page;1");
    assert_eq!(watched(&first).as_deref(), Some("1"));
    let checked = page.check("/Point.qvt", "tab1;;page;2");
    assert_eq!((checked.status, checked.body_text()), (200, first.body_text()));

    let refused = page.check("/Writes.qvt", "tab1;;writes;3");
    assert_eq!(watched(&refused).as_deref(), Some("refused"), "{}", refused.body_text());
    let name = page.get("/Point/read", "tab1").body_text();
    assert!(name.contains("first"), "{name}");
    // nor is it an error when the page went on without what it could not write
    let refused = page.check("/Writes/caught", "tab1;;writes;3");
    assert_eq!((refused.status, watched(&refused).as_deref()), (200, Some("refused")));
    // what a page remembers of its user is of the page they opened, and no reason to refuse the check
    let checked = page.check("/Writes/opened", "tab1;;opened;3");
    assert_eq!((checked.status, watched(&checked).as_deref()), (200, Some("1")));
    let last = page.get("/Writes/opened", "tab1;;opened;4").body_text();
    assert!(last.contains("null"), "{last}");
    let last = page.check("/Writes/opened", "tab1;;opened;5").body_text();
    assert!(last.contains("check"), "as the page set it: {last}");

    let mut note = request("POST", "/Point/note");
    note.set_header("content-type", "application/x-www-form-urlencoded");
    page.send(note, "tab1");
    for path in ["/Notes.qvt", "/Notes.qvt"] {
        let checked = page.check(path, "tab1;;notes;4");
        assert!(checked.body_text().contains("saved note"), "{}", checked.body_text());
    }
    let shown = page.get("/Notes.qvt", "tab1;;notes;5");
    assert!(shown.body_text().contains("saved note"), "{}", shown.body_text());
    assert_eq!(watched(&shown).as_deref(), Some("once"));
    let after = page.get("/Notes.qvt", "tab1;;notes;6");
    assert!(!after.body_text().contains("saved note"), "{}", after.body_text());
    assert_eq!(watched(&after).as_deref(), Some("1"));
}

/// What was typed into a form that was refused goes to the session's next request, whichever that is. Only the answer of one that
/// asks for it is shown once: that of another is what it always is, and is looked at as that. A look takes nothing of it.
#[test]
fn a_refused_form_makes_only_the_page_that_shows_it_one_shown_once() {
    let page = Page::open("refused");
    let watched = |answer: &WebResponse| header_value(answer, WATCHED_HEADER);
    let refuse = || {
        let mut form = request("POST", "/Form/save");
        form.set_header("content-type", "application/x-www-form-urlencoded");
        form.body = b"moquiFormName=Edit&jobName=half".to_vec();
        page.send(form, "tab1");
    };
    refuse();
    let checked = page.check("/Form.qvt", "tab1;;form;1");
    assert_eq!(watched(&checked).as_deref(), Some("1"));
    assert!(!checked.body_text().contains("half"), "{}", checked.body_text());
    let shown = page.get("/Form.qvt", "tab1;;form;2");
    assert!(shown.body_text().contains("typed half"), "{}", shown.body_text());
    assert_eq!(watched(&shown).as_deref(), Some("once"));

    refuse();
    let other = page.get("/PointStatic/actions", "tab1;;static;3");
    assert_eq!((other.status, watched(&other).as_deref()), (200, Some("1")));
    let after = page.get("/Form.qvt", "tab1;;form;4");
    assert!(!after.body_text().contains("half"), "taken by the request before it");
}

/// What a service reads to fill the user's context, with authorization disabled, is no record of the page: it is told nothing of
/// what that did not read, and is to be read again when that would find otherwise.
#[test]
fn a_page_rests_on_what_a_setup_service_reads() {
    let page = Page::open("scoped");
    let facade = &page.world.facade;
    let ctx = page.world.factory.new_context();
    {
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        let services = std::path::Path::new(&page.root).with_file_name("scope.xml");
        let failures = crate::service::lint(&[services]).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    let shown = page.get("/Scoped.qvt", "tab1;;page;1");
    assert_eq!(shown.status, 200, "{}", shown.body_text());
    assert!(page.news("tab1", "page", 1).is_empty());
    let watches = facade.watches();
    let later = || {
        watches.answer_asks(facade);
        let mut news = watches.take_news();
        news.extend(watches.take_news_after(60_001));
        news.iter()
            .map(|news| (news.scopes[0].changed, news.scopes[0].lapsed))
            .collect::<Vec<_>>()
    };
    page.save("P2", "tab2");
    assert_eq!(later(), [], "another name");
    let mut job = facade
        .find(JOB)
        .unwrap()
        .eq("printJobId", Value::string("P2"))
        .one()
        .unwrap()
        .unwrap();
    job.set("username", Value::string("bob"));
    job.update(facade).unwrap();
    assert_eq!(later(), [(false, true)], "another owner");
}

/// The rows of a cached find are sorted out by their dates after it, so it answers the same when one comes: the page is told nothing
/// more by the old rights then, as a user whose employment ended with no write.
#[test]
fn a_page_ends_when_a_date_of_its_setup_comes() {
    let page = Page::open("dated");
    let facade = &page.world.facade;
    let root = std::path::Path::new(&page.root).with_file_name("Root");
    let anyone = "require-authentication=\"false\"";
    let screen = format!(
        "<screen {anyone}><always-actions><service-call name=\"setup#Dated\"/></always-actions><actions><script>\
         ec.entity.find(\"{JOB}\").condition(\"printJobId\", \"P1\").disableAuthz().one();</script></actions>\
         <widgets><label text=\"x\"/></widgets></screen>"
    );
    std::fs::write(root.join("Dated.xml"), screen).unwrap();
    let services = root.with_file_name("dated.xml");
    let service = format!(
        "<services><service verb=\"setup\" noun=\"Dated\" authenticate=\"false\" read-only=\"true\"><actions>\
         <entity-find entity-name=\"{MEMBER}\" list=\"members\" cache=\"true\"><date-filter/>\
         <econdition field-name=\"userId\" value=\"ada\"/></entity-find>\
         </actions></service></services>"
    );
    std::fs::write(&services, service).unwrap();
    let ctx = page.world.factory.new_context();
    {
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        let failures = crate::service::lint(&[services]).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    let ends = |id: &str, after: i64| {
        let ends = jiff::Timestamp::now() + jiff::SignedDuration::from_millis(after);
        let mut member = facade.make_value(MEMBER).unwrap();
        member.set("emailAccountUserId", Value::string(id));
        member.set("emailAccountId", Value::string(id));
        member.set("userId", Value::string("ada"));
        member.set("thruDate", Value::Timestamp(ends));
        member.create(facade).unwrap();
    };
    let told = |load: u64| {
        let mut news = page.news("tab1", "page", load);
        facade.watches().answer_asks(facade);
        news.extend(facade.watches().take_news());
        news.extend(facade.watches().take_news_after(60_001));
        news.iter()
            .map(|news| (news.scopes[0].changed, news.scopes[0].lapsed))
            .collect::<Vec<_>>()
    };
    for (load, (after, expected)) in [(60_000, (true, false)), (1_000, (false, true))]
        .into_iter()
        .enumerate()
    {
        let load = load as u64 + 1;
        ends(&format!("M{load}"), after);
        assert_eq!(page.get("/Dated.qvt", &format!("tab1;;page;{load}")).status, 200);
        assert_eq!(told(load), []);
        std::thread::sleep(std::time::Duration::from_millis(1_010));
        page.save("P1", "tab2");
        assert_eq!(told(load), [expected], "it ends after {after} ms");
    }
}

/// The app is asked whether the record of a form is shown, by a service that fills the user's context first: the page is still told
/// of all that it read before that.
#[test]
fn a_setup_that_the_app_calls_for_a_form_leaves_the_records_of_the_page() {
    let page = Page::open("seen");
    let root = std::path::Path::new(&page.root).with_file_name("Root");
    let screen = format!(
        "<screen require-authentication=\"false\"><transition name=\"save\"><default-response type=\"none\"/></transition>\
         <actions><script>context.made = {{ printJobId: \"P1\" }};\
         [\"P1\", \"P2\"].forEach((id) =&gt; ec.entity.find(\"{JOB}\").condition(\"printJobId\", id).disableAuthz().one())</script></actions>\
         <widgets><context record-entity=\"{JOB}\" record-id=\"P1\"/>\
         <form-single name=\"Made\" transition=\"save\" map=\"made\" co-edit=\"{JOB}\">\
         <field name=\"jobName\"><default-field><text-line/></default-field></field></form-single></widgets></screen>"
    );
    std::fs::write(root.join("Seen.xml"), screen).unwrap();
    let services = root.with_file_name("service").join("test/Seen.xml");
    std::fs::create_dir_all(services.parent().unwrap()).unwrap();
    let service = format!(
        "<services><service verb=\"setup\" noun=\"Scope\" authenticate=\"anonymous-all\" read-only=\"true\"><actions><script>\
         ec.user.context.jobOwners = Array.from(ec.entity.find(\"{JOB}\").selectField(\"printJobId,username\").disableAuthz().list(),\
         (row) =&gt; row.username);</script></actions></service>\
         <service verb=\"check\" noun=\"Seen\" authenticate=\"anonymous-all\"><in-parameters>\
         <parameter name=\"recordEntityName\"/><parameter name=\"recordId\"/><parameter name=\"checkOnly\"/></in-parameters>\
         <out-parameters><parameter name=\"recordVisible\" type=\"Boolean\"/></out-parameters><actions><script>\
         ec.service.sync().name(\"test.Seen.setup#Scope\").call(); recordVisible = true</script></actions></service></services>"
    );
    std::fs::write(&services, service).unwrap();
    let chat = crate::context::framework_dir().join("service/org/moqui/chat/ChatServices.xml");
    let ctx = page.world.factory.new_context();
    {
        let _entered = ctx.enter();
        let failures = crate::service::lint(&[chat, services]).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    let mut hook = page
        .world
        .facade
        .make_value("moqui.screen.ScreenThemeResource")
        .unwrap();
    for (name, value) in [
        ("screenThemeId", Value::string("DEFAULT_QUASAR")),
        ("sequenceNum", Value::I64(990)),
        ("resourceTypeEnumId", Value::string("STRT_RECORD_VISIBLE_SERVICE")),
        ("resourceValue", Value::string("test.Seen.check#Seen")),
    ] {
        hook.set(name, value);
    }
    hook.create(&page.world.facade).unwrap();
    let shown = page.get("/Seen.qvt", "tab1;;page;1");
    assert_eq!(shown.status, 200, "{}", shown.body_text());
    assert!(
        shown.body_text().contains("co-edit="),
        "the app was asked: {}",
        shown.body_text()
    );
    assert!(page.news("tab1", "page", 1).is_empty());
    for id in ["P1", "P2"] {
        page.save(id, "tab2");
        assert_eq!(page.news("tab1", "page", 1).len(), 1, "{id}");
    }
}

/// A terminal client in this process has neither a session nor a login key: its link stands for them, for its own renders
/// alone. A look of it writes nothing, what a screen renders within itself is not what the terminal shows, and what it
/// watched ends with the link.
#[test]
fn a_terminal_in_this_process_watches_by_its_link() {
    let page = Page::open("link");
    // a screen of one record that renders the screen of another
    let home = format!(
        "<screen require-authentication=\"false\"><actions><script>ec.entity.find(\"{JOB}\").condition(\"printJobId\", \"P2\").disableAuthz().one();\
         context.inner = ec.screen.render({{ rootScreen: \"{}\", screenPath: \"Point.qvt\", parameters: {{ id: \"P1\" }} }}).text;\
         </script></actions><widgets><label text=\"with ${{inner}}\"/></widgets></screen>",
        page.root
    );
    let root = std::path::Path::new(&page.root).with_file_name("Root");
    std::fs::write(root.join("Home.xml"), home).unwrap();
    let link: Arc<str> = Arc::from("7");
    let send = |path: &str, tab: &str, origin: RenderOrigin, checks: bool| {
        let context = page.world.factory.new_context();
        let _entered = context.enter();
        crate::user::internal_login_user("ada").unwrap();
        let asked = crate::watch::of_link(page.world.factory.entity().as_ref(), &link, checks);
        let output = crate::screen::make_render(&page.world.factory)
            .root_screen(page.root.as_str())
            .screen_path(path)
            .parameters([("id".to_string(), Value::string("P1"))].into())
            .origin(origin)
            .as_request(true)
            .header(TAB_HEADER, tab)
            .render();
        let mark = output
            .ok()
            .and_then(|output| output.header(WATCHED_HEADER).map(str::to_string));
        (mark, asked.refused())
    };
    let agent = RenderOrigin::Agent {
        agent_id: "assist".to_string(),
        run_id: None,
    };
    assert_eq!(send("/Point.qvt", "tab1;;t1;1", agent, false), (None, false));
    let watched = (Some("1".to_string()), false);
    assert_eq!(send("/Point.qvt", "tab1;;t1;1", RenderOrigin::Terminal, false), watched);
    assert!(page.news("tab1", "t1", 1).is_empty());
    page.save("P1", "tab2");
    assert!(page.news("tab1", "t1", 1)[0].scopes[0].changed);

    assert_eq!(send("/Point.qvt", "tab1;;t1;2", RenderOrigin::Terminal, true), watched);
    assert!(send("/Writes.qvt", "tab1;;t2;3", RenderOrigin::Terminal, true).1);
    let name = page.get("/Point/read", "tab2").body_text();
    assert!(name.contains("name1"), "{name}");
    // what the screen within it shows is not of its tab
    let shown = page.get("/Home.qvt", "").body_text();
    assert!(shown.contains("with ") && shown.contains("x&lt;"), "{shown}");
    assert_eq!(send("/Home.qvt", "tab3;;t1;1", RenderOrigin::Terminal, false), watched);
    page.save("P1", "tab2");
    let news = || {
        let news = page.news("tab3", "t1", 1).into_iter();
        news.filter(|news| &*news.tab == "tab3").count()
    };
    assert_eq!(news(), 0, "P1 is not on the screen");
    page.save("P2", "tab2");
    assert_eq!(news(), 1);
    // a render after it is of no link
    let context = page.world.factory.new_context();
    let _entered = context.enter();
    assert!(!crate::watch::link_request());
    let watches = page.world.facade.watches();
    assert_eq!((watches.clear_link("8"), watches.clear_link("7")), (0, 1));
}

/// A terminal client is told how its user's language says how long ago something was, which is another at each look.
#[test]
fn a_watched_terminal_document_has_the_words_of_a_time_ago() {
    let page = Page::open("ago");
    let document = |tab: &str| {
        let body = page.get("/Notes.tui", tab).body_text();
        serde_json::from_str::<serde_json::Value>(&body).expect("a document")
    };
    assert!(
        document("tab1;;t1;1").get("ago").is_none(),
        "the client knows the English words"
    );
    let mut words = page.world.facade.make_value("moqui.basic.LocalizedMessage").unwrap();
    for (name, value) in [
        ("original", "min ago"),
        ("locale", "default"),
        ("localized", "min atrás"),
    ] {
        words.set(name, Value::string(value));
    }
    words.create(&page.world.facade).unwrap();
    assert_eq!(document("tab1;;t1;2")["ago"], serde_json::json!(["min atrás"]));
    assert!(document("").get("ago").is_none());
}

/// The watches of a session end with it.
#[test]
fn a_logout_ends_the_watches_of_its_tabs() {
    let page = Page::open("logout");
    page.get("/Point.qvt", "tab1;;page;1");
    let watches = page.world.facade.watches();
    assert_eq!(watches.stats().tabs, 1);
    let mut logout = request("POST", "/rest/logout");
    logout.session_cookie = Some(page.cookie.clone());
    logout.set_header("x-csrf-token", page.token.clone());
    let answer = serve_at(&page.world.factory, logout, &webroot().to_string_lossy());
    assert_eq!(answer.status, 200, "{}", answer.body_text());
    assert_eq!(watches.stats().tabs, 0);
}

/// The check a tab was told to make is no hit of its user's at the tarpit; any other one is, so that the mark is no way
/// around it.
#[test]
fn only_a_check_the_server_asked_for_is_no_tarpit_hit() {
    let conf = "<moqui-conf><artifact-execution-facade><artifact-execution type=\"AT_XML_SCREEN_TRANS\" \
                authz-enabled=\"false\" tarpit-enabled=\"true\"/></artifact-execution-facade></moqui-conf>";
    let page = Page::with_conf("tarpit", conf);
    let row = |entity: &str, fields: &[(&str, Value)]| {
        let mut row = page.world.facade.make_value(entity).unwrap();
        for (name, value) in fields {
            row.set(*name, value.clone());
        }
        row.create(&page.world.facade).unwrap();
    };
    let group = ("artifactGroupId", Value::string("WATCH_TP"));
    row("moqui.security.ArtifactGroup", std::slice::from_ref(&group));
    let named = [
        group.clone(),
        ("artifactName", Value::string(".*")),
        ("nameIsPattern", Value::string("Y")),
        ("artifactTypeEnumId", Value::string("AT_XML_SCREEN_TRANS")),
    ];
    row("moqui.security.ArtifactGroupMember", &named);
    let tarpit = [
        group,
        ("userGroupId", Value::string("ALL_USERS")),
        ("maxHitsCount", Value::I64(50)),
        ("maxHitsDuration", Value::I64(60)),
        ("tarpitDuration", Value::I64(60)),
    ];
    row("moqui.security.ArtifactTarpit", &tarpit);

    let name = format!("{}/read", page.root.replace("Root.xml", "Root/Point.xml"));
    let key = format!("ada@AT_XML_SCREEN_TRANS:{name}");
    let hits = || page.world.factory.tarpit_times(&key).len();
    page.get("/Point/read", "tab1;;row;1");
    page.check("/Point/read", "tab1;;row;2");
    assert_eq!(hits(), 2, "nobody told it to look");
    page.news("tab1", "row", 2);
    page.save("P1", "");
    assert_eq!(page.news("tab1", "row", 2).len(), 1);
    assert_eq!(page.check("/Point/read", "tab1;;row;3").status, 200);
    assert_eq!(hits(), 2, "told to look");
    page.check("/Point/read", "tab1;;row;4");
    assert_eq!(hits(), 3, "told once, and looked");

    // a tab that says it shows what it does not is told to read that: so many times a minute and no more
    let key = TabKey {
        user: Arc::from("ada"),
        tab: Arc::from("tab1"),
    };
    let names = |load: u64| {
        let live = Live {
            visible: true,
            scopes: vec![(Arc::from("made-up"), load)],
            up_to: load,
            ..Live::default()
        };
        page.world
            .facade
            .watches()
            .show(key.clone(), Credential::Session(Arc::from("")), 7, live)
    };
    assert_eq!(names(5).len(), 1);
    page.check("/Point/read", "tab1;;made-up;6");
    assert_eq!(hits(), 3, "told to look");
    for load in 7..200 {
        names(load);
        let _the_most_are_taken = page.world.facade.watches().may_check(&key, "made-up");
    }
    names(200);
    page.check("/Point/read", "tab1;;made-up;201");
    assert_eq!(hits(), 4, "too many");
}

/// A form of a record is known by the same key to all who have it open, and says which fields its user may edit there: not
/// what is only shown, hidden, disabled, a password, encrypted in some entity, or said to be the user's own. A form that adds a record, one
/// of a script's map that names no entity, and one turned off are their user's alone. At a terminal they are the same forms.
#[test]
fn a_form_of_a_record_says_what_its_user_may_edit() {
    let page = Page::open("forms");
    let form = |name: &str, more: &str, fields: &str| {
        format!("<form-single name=\"{name}\" transition=\"save\" {more}>{fields}</form-single>")
    };
    let field = |name: &str, more: &str, widget: &str| {
        format!("<field name=\"{name}\" {more}><default-field>{widget}</default-field></field>")
    };
    let line = "<text-line/>";
    let own = [
        field("printJobId", "", "<hidden/>"),
        field("jobName", "", line),
        field("copies", "", line),
        field("jobId", "", "<text-line input-type=\"number\"/>"),
        field("statusId", "", "<display/>"),
        field("username", "co-edit=\"false\"", line),
        field("contentType", "", "<text-line disabled=\"true\"/>"),
        field("createdDate", "", "<date-time type=\"date-time\"/>"),
        field("colorMode", "", "<date-time type=\"date\" format=\"dd/MM/yyyy\"/>"),
        field("orientation", "", "<date-time type=\"time\"/>"),
        field("pageRanges", "", "<text-line mask=\"999-9999\"/>"),
        field("comments", "", line),
    ]
    .concat();
    let made = [
        field("jobName", "", line),
        field("comments", "", "<text-area/>"),
        field("secret", "", "<password/>"),
        field("apiKey", "", line),
    ]
    .concat();
    let entity = format!("co-edit=\"{JOB}\"");
    let widgets = [
        form("Own", "map=\"point\"", &own),
        form("Made", &format!("map=\"made\" {entity}"), &made),
        form("Adds", &format!("map=\"adds\" {entity}"), &made),
        form("Plain", "map=\"made\"", &made),
        form("Off", "map=\"point\" co-edit=\"false\"", &own),
    ]
    .concat();
    let screen = format!(
        "<screen require-authentication=\"false\"><transition name=\"save\"><default-response type=\"none\"/></transition>\
         <actions><script>context.point = ec.entity.find(\"{JOB}\").condition(\"printJobId\", ec.web.parameters.id).one();\
         context.made = {{ printJobId: \"P1\", jobName: \"x\" }}; context.adds = {{ printJobId: \"\" }};</script></actions>\
         <widgets>{widgets}</widgets></screen>"
    );
    std::fs::write(
        std::path::Path::new(&page.root)
            .with_file_name("Root")
            .join("Forms.xml"),
        screen,
    )
    .unwrap();
    let answer = page.get("/Forms.qvt", "t1;;s1;1");
    assert_eq!(answer.status, 200, "{}", answer.body_text());
    let body = answer.body_text();
    let forms = page.world.facade.watches().take_new_forms();
    let fields = |at: usize| {
        let form = &forms[at].1;
        let fields = form.fields.iter().map(|(name, kind)| format!("{name}:{kind}"));
        fields.collect::<Vec<String>>().join(" ")
    };
    assert_eq!(forms.len(), 2, "{body}");
    assert_eq!(
        fields(0),
        "jobName:text copies:number jobId:plain createdDate:instant YYYY-MM-DD HH:mm colorMode:date DD/MM/YYYY orientation:date HH:mm pageRanges:masked"
    );
    assert_eq!(fields(1), "jobName:text comments:long");
    for (_, form) in &forms {
        let known = format!("co-edit=\"{} {JOB} P1\"", form_text(form.key));
        assert!(body.contains(&known), "{known}: {body}");
    }
    assert_eq!(body.matches("co-edit=").count(), 2);
    let _ = page.get("/Forms.qvt", "t2;;s1;1");
    let again: Vec<u64> = page
        .world
        .facade
        .watches()
        .take_new_forms()
        .iter()
        .map(|(_, form)| form.key)
        .collect();
    assert_eq!(again, [forms[0].1.key, forms[1].1.key]);
    // a request that is no tab's draws the form as it always was
    assert!(!page.get("/Forms.qvt", "").body_text().contains("co-edit="));

    let body = page.get("/Forms.tui", "t3;;s1;1").body_text();
    let there = page.world.facade.watches().take_new_forms();
    let known = |forms: &[(TabKey, Arc<Form>)]| -> Vec<_> {
        forms.iter().map(|(_, form)| (form.key, form.fields.clone())).collect()
    };
    assert_eq!(known(&there), known(&forms), "{body}");
    assert_eq!(body.matches("\"coEdit\"").count(), 2, "{body}");
    assert!(!page.get("/Forms.tui", "").body_text().contains("coEdit"));
}

/// A form whose map a script makes names its record by the id of the request. Its draft is not for a user who was not given that
/// record: a filter kept it from them, or the screen's own check refused them after a read with authorization disabled. It is
/// for one whose own find gave it, whom the screen's script says it was given to, or whom the app's rule lets see it; not for one
/// whose page asks whether another user sees it.
#[test]
fn a_form_of_a_record_kept_from_its_user_is_shared_with_nobody() {
    let page = Page::open("kept");
    let find = |id: &str| format!("ec.entity.find(\"{JOB}\").condition(\"printJobId\", {id})");
    let screen = format!(
        "<screen require-authentication=\"false\"><transition name=\"save\"><default-response type=\"none\"/></transition>\
         <actions><script>const {{id, how}} = ec.web.parameters; context.made = {{ printJobId: id }};\
         if (how === \"hidden\") {hidden}.one(); if (how === \"checked\") {own}.disableAuthz().one();\
         if (how === \"found\") {own}.one(); if (how === \"said\") ec.entity.watchRecord(\"{JOB}\", id);\
         if (how === \"asked\") context.other = ec.service.sync().name(\"org.moqui.chat.ChatServices.check#RecordVisible\")\
         .parameters({{ recordEntityName: \"{JOB}\", recordId: id, userId: \"bob\" }}).disableAuthz().call().recordVisible;\
         if ([\"login\", \"system\"].includes(how)) context.other = ec.service.sync().name(\"test.Seen.find#As\")\
         .parameters({{ printJobId: id, how }}).disableAuthz().call().seen;</script></actions>\
         <widgets><context record-entity=\"{JOB}\" record-id=\"${{ec.web.parameters.id}}\"/>\
         <form-single name=\"Made\" transition=\"save\" map=\"made\" co-edit=\"{JOB}\">\
         <field name=\"jobName\"><default-field><text-line/></default-field></field></form-single>\
         <label text=\"other: ${{other}}\" condition=\"other != null\"/></widgets></screen>",
        hidden = find("\"GONE\""),
        own = find("id"),
    );
    let root = std::path::Path::new(&page.root).with_file_name("Root");
    std::fs::write(root.join("Kept.xml"), screen).unwrap();
    let forms_of = |tab: &str, mode: &str, id: &str, how: &str| -> Vec<u64> {
        let mut asked = request("GET", &format!("/Kept.{mode}"));
        asked.query = [("id", id), ("how", how)]
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .into();
        let answer = page.send(asked, &format!("{tab};;page;1"));
        assert_eq!(answer.status, 200, "{}", answer.body_text());
        let forms = page.world.facade.watches().take_new_forms();
        let named = ["co-edit=", "\"coEdit\""].map(|word| answer.body_text().matches(word).count());
        assert_eq!(named.iter().sum::<usize>(), forms.len(), "{mode} {id} {how}");
        page.news(tab, "page", 1);
        forms.iter().map(|(_, form)| form.key).collect()
    };
    let shared = |mode: &str, id: &str, how: &str| forms_of("t1", mode, id, how).len();
    for mode in ["qvt", "tui"] {
        let of = |how: &str| shared(mode, "P1", how);
        assert_eq!(["hidden", "checked", "found", "said"].map(of), [0, 0, 1, 1], "{mode}");
    }
    // so the one tab is no way into what another types there
    let [key] = forms_of("t1", "qvt", "P1", "found")[..] else {
        panic!("it is shared")
    };
    assert!(forms_of("t2", "qvt", "P1", "hidden").is_empty());
    let there = page.world.facade.watches().tabs_with_form(key);
    assert_eq!(there.iter().map(|(tab, _)| &*tab.tab).collect::<Vec<_>>(), ["t1"]);

    let service = root.with_file_name("service").join("test/Seen.xml");
    std::fs::create_dir_all(service.parent().unwrap()).unwrap();
    let rule = "<services><service verb=\"check\" noun=\"Seen\" authenticate=\"anonymous-all\"><in-parameters>\
         <parameter name=\"recordEntityName\"/><parameter name=\"recordId\"/><parameter name=\"checkOnly\"/></in-parameters>\
         <out-parameters><parameter name=\"recordVisible\" type=\"Boolean\"/></out-parameters>\
         <actions><script>const job = ec.entity.find(recordEntityName).condition(\"printJobId\", recordId).one();\
         recordVisible = !!job &amp;&amp; (ec.user.userId === \"bob\" || recordId === \"P1\")</script></actions></service>\
         <service verb=\"find\" noun=\"As\" authenticate=\"anonymous-all\"><in-parameters><parameter name=\"printJobId\"/><parameter name=\"how\"/>\
         </in-parameters><out-parameters><parameter name=\"seen\" type=\"Boolean\"/></out-parameters><actions><script>\
         const find = () =&gt; { seen = !!ec.entity.find(\"moqui.basic.print.PrintJob\").condition(\"printJobId\", printJobId).one() };\
         if (how === \"login\") ec.artifactExecution.runAsLogin(\"bob\", find);\
         else ec.artifactExecution.runAsSystem(() =&gt; { ec.user.internalLoginUser(\"bob\");\
         ec.artifactExecution.runAsUser(\"component://webroot/screen/webroot.xml\", find) })</script></actions></service></services>";
    std::fs::write(&service, rule).unwrap();
    let chat = crate::context::framework_dir().join("service/org/moqui/chat/ChatServices.xml");
    let context = page.world.factory.new_context();
    let failures = {
        let _entered = context.enter();
        crate::service::lint(&[chat, service]).unwrap()
    };
    assert!(failures.is_empty(), "{failures:?}");
    let mut hook = page
        .world
        .facade
        .make_value("moqui.screen.ScreenThemeResource")
        .unwrap();
    for (name, value) in [
        ("screenThemeId", Value::string("DEFAULT_QUASAR")),
        ("sequenceNum", Value::I64(990)),
        ("resourceTypeEnumId", Value::string("STRT_RECORD_VISIBLE_SERVICE")),
        ("resourceValue", Value::string("test.Seen.check#Seen")),
    ] {
        hook.set(name, value);
    }
    hook.create(&page.world.facade).unwrap();
    assert_eq!(["P1", "P2"].map(|id| shared("qvt", id, "checked")), [1, 0]);
    // what is read to answer whether bob sees it, and by a service that signs bob in, ada was not given
    page.world.user("bob", None);
    assert_eq!(shared("qvt", "P1", "asked"), 1);
    assert_eq!(
        ["asked", "login", "system"].map(|how| shared("qvt", "P2", how)),
        [0, 0, 0]
    );
    for how in ["asked", "login", "system"] {
        let mut asked = request("GET", "/Kept.qvt");
        asked.query = [("id", "P2"), ("how", how)]
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .into();
        let answer = page.send(asked, "t3;;page;1");
        assert!(
            answer.body_text().contains("other: true"),
            "{how}: {}",
            answer.body_text()
        );
    }
    // a page that looks for changes may ask it too
    let looked = page.check("/Kept.qvt", "t1;;page;2");
    assert_eq!(header_value(&looked, WATCHED_HEADER).as_deref(), Some("1"));
    assert!(looked.body_text().contains("co-edit="));
}
