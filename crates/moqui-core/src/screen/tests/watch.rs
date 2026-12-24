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
use crate::screen::serve_at;
use crate::watch::{record_key, Credential, Live, TabKey, TabNews, TAB_HEADER};
use crate::web::{WebRequest, WebResponse};

const JOB: &str = "moqui.basic.print.PrintJob";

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
             <actions><script>context.point = {find}; printJobId = point.printJobId;</script></actions>\
             <widgets><context record-entity=\"{JOB}\" record-id=\"${{printJobId}}\"/><label text=\"x\"/></widgets></screen>"
        );
        std::fs::write(dir.join(format!("Root/{file}.xml")), screen).unwrap();
    }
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
        let world = World::open("");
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

/// A static template holds no data, a request without the header or without a part is of no page, a write is no read, and
/// with the conf's switch off nothing is registered.
#[test]
fn a_request_that_shows_no_records_registers_nothing() {
    let page = Page::open("none");
    let sets = || page.world.facade.watches().stats().sets;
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
