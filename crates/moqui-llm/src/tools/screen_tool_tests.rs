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

//! The tools of a screen run by an agent (`tools/screen_tool.rs`).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use super::*;
use crate::approval::mode::Mode;
use crate::approval::{Channel, Decider, Decision};
use crate::provider::fake::{self, Step};
use crate::run::{RunState, StartRequest};
use moqui_core::context::{ComponentInfo, ExecutionContext};

#[test]
fn a_binding_is_a_page_by_its_path_and_parameters() {
    let given = BTreeMap::from([("wikiPageId".to_string(), "P 1".to_string())]);
    let page = ScreenBinding::new("/qapps/comms/Board/?mode=x&wikiPageId=P0&none=", &given).unwrap();
    assert_eq!(page.path, "/apps/comms/Board");
    assert_eq!(page.url(), "/apps/comms/Board?mode=x&wikiPageId=P%201");
    assert_eq!(ScreenBinding::new(&page.url(), &BTreeMap::new()), Some(page));
    // what follows a screen that takes any path is anyone's text: it is encoded once, however it came
    let hostile = ScreenBinding::new("/apps/Wiki/P1\"> Approved <b> 100%/a%20b", &BTreeMap::new()).unwrap();
    assert_eq!(hostile.url(), "/apps/Wiki/P1%22%3E%20Approved%20%3Cb%3E%20100%25/a%20b");
    assert_eq!(ScreenBinding::new(&hostile.url(), &BTreeMap::new()), Some(hostile));
    // a parameter of the page in its path, and a name that only looks like one, are two pages, as a screen's path reads them
    for (given, kept) in [
        ("/apps/Wiki/~wikiPageId=P2", "/apps/Wiki/~wikiPageId=P2"),
        ("/apps/Wiki/%7EwikiPageId=P2", "/apps/Wiki/%7EwikiPageId=P2"),
        ("/apps/Wiki/~q=a%2Bb", "/apps/Wiki/~q=a%2Bb"),
        ("/apps/Wiki/~q=a%3Db", "/apps/Wiki/~q=a%3Db"),
        ("/apps/Wiki/~q=a\"> b", "/apps/Wiki/~q=a%22%3E%20b"),
        ("/apps/Wiki/%2e/./x", "/apps/Wiki/%2E/x"),
    ] {
        let page = ScreenBinding::new(given, &BTreeMap::new()).unwrap();
        assert_eq!(page.url(), kept);
        assert_eq!(ScreenBinding::new(&page.url(), &BTreeMap::new()), Some(page));
    }
    for refused in ["//elsewhere/x", "/apps/%2e%2e/x"] {
        assert_eq!(ScreenBinding::new(refused, &BTreeMap::new()), None);
    }
    assert_eq!(ScreenBinding::new("", &BTreeMap::new()), None);
}

#[test]
fn a_conversation_keeps_the_last_pages_told() {
    let facade = moqui_core::testing::open();
    let mut row = facade.make_value(CONVERSATION).unwrap();
    row.set("conversationId", Value::string("C1"));
    row.create(&facade).unwrap();
    let page = |n: usize| ScreenBinding::new(&format!("/apps/b?id={n}"), &BTreeMap::new()).unwrap();
    let takes = || BTreeSet::from(["id".to_string()]);
    for n in 0..OFFERS + 2 {
        offer(&facade, "C1", &page(n), vec!["draw".to_string()], takes()).unwrap();
    }
    offer(
        &facade,
        "C1",
        &page(5),
        vec!["draw".to_string(), "read".to_string()],
        takes(),
    )
    .unwrap();
    let offers = offered(&facade, "C1").unwrap();
    assert_eq!(offers.len(), OFFERS);
    assert_eq!(offers[0].binding, page(2), "the oldest are dropped");
    let last = offers.last().unwrap();
    assert_eq!(
        (&last.binding, last.tools.len()),
        (&page(5), 2),
        "told again, it is the last"
    );
    assert!(offered(&facade, "none").unwrap().is_empty());
    // a parameter that no tool declares makes no other page, and the last one's are kept
    let paged = ScreenBinding::new("/apps/b?id=5&pageIndex=2", &BTreeMap::new()).unwrap();
    offer(&facade, "C1", &paged, vec!["draw".to_string()], takes()).unwrap();
    let offers = offered(&facade, "C1").unwrap();
    assert_eq!((offers.len(), &offers.last().unwrap().binding), (OFFERS, &paged));
    assert_eq!(
        offers
            .iter()
            .filter(|offer| offer.binding.url().contains("id=5"))
            .count(),
        1
    );
}

// ---- a run ----

const USER: &str = "board.tester";
const WAIT: Duration = Duration::from_secs(15);
const PAGE: &str = "/apps/board?wikiPageId=P1";

const BOARD: &str = r#"<screen require-authentication="false" default-menu-title="Board"><parameter name="wikiPageId"/>
    <always-actions><set field="orgId" from="orgId || 'ACTIVE'"/><set field="tenantId" from="org || 'ACTIVE'"/>
        <script>modeId = ec.context.get('modeId') || ec.context.get('mode')</script></always-actions>
    <agent-tool name="board_read" title="Read the board" authz-action="view"><description>What is on the board.</description>
        <in-parameters><parameter name="wikiPageId"/></in-parameters>
        <actions><script>return {on: wikiPageId}</script></actions></agent-tool>
    <agent-tool name="board_draw" title="Draw on the board" document="wikiPageId" readers="boards.Boards.get#Readers">
        <description>Add shapes.</description>
        <in-parameters><parameter name="wikiPageId"/><parameter name="orgId"/><parameter name="shape" required="true"/>
            <parameter name="color" default-value="black"/><parameter name="fail"/></in-parameters>
        <preview><script>if (shape == 'bad') ec.message.addError('No such shape'); return 'Adds a ' + color + ' ' + shape</script></preview>
        <take-back><service-call name="boards.Boards.change#Board" in-map="{wikiPageId, shape: '-' + inverse.shape}"/>
            <script>ec.message.addMessage('One shape was moved since'); return {}</script></take-back>
        <actions><service-call name="boards.Boards.change#Board" in-map="{wikiPageId, shape: color + ' ' + shape}"/>
            <if condition="fail"><return error="true" message="Too late"/></if>
            <script>return {drew: shape, inverse: {shape}}</script></actions></agent-tool>
    <agent-tool name="board_name" title="Name the board"><in-parameters><parameter name="enumId" required="true"/>
        <parameter name="description"/></in-parameters><service-call name="update#moqui.basic.Enumeration"/></agent-tool>
    <agent-tool name="board_note" title="Note on the board"><in-parameters><parameter name="note"/><parameter name="tenantId"/></in-parameters>
        <preview><script>return 'Adds ' + note + ' beside ' + ec.service.sync().name('boards.Boards.get#Count').call().count</script></preview>
        <actions><service-call name="boards.Boards.change#Board" in-map="{wikiPageId: tenantId, shape: note}"/></actions></agent-tool>
    <agent-tool name="board_count" title="Count and draw" document="wikiPageId" readers="boards.Boards.get#Readers">
        <in-parameters><parameter name="wikiPageId"/><parameter name="shape" required="true"/></in-parameters>
        <preview><script>return 'Adds ' + shape + ' beside ' + ec.service.sync().name('boards.Boards.get#Count').call().count</script></preview>
        <actions><service-call name="boards.Boards.change#Board" in-map="{wikiPageId, shape}"/></actions></agent-tool>
    <agent-tool name="board_quiet"><in-parameters><parameter name="note"/><parameter name="say"/></in-parameters>
        <preview><script>if (say) return ''</script></preview><actions/></agent-tool>
    <agent-tool name="board_move"><in-parameters><parameter name="boxId"/><parameter name="how"/></in-parameters>
        <preview><script>return {words: 'Moves the box "Ship"', tells: ['boxId']}</script></preview><actions/></agent-tool>
    <agent-tool name="board_mode"><in-parameters><parameter name="modeId"/><parameter name="issueKey"/></in-parameters>
        <actions><service-call name="boards.Boards.change#Board" in-map="{wikiPageId: modeId, shape: 'mode'}"/></actions></agent-tool>
    <agent-tool name="board_tag"><in-parameters><parameter name="tag"/><parameter name="tenantId"/></in-parameters><actions/></agent-tool>
    <agent-tool name="board_mark" document="wikiPageId"><in-parameters><parameter name="wikiPageId"/></in-parameters><actions/></agent-tool>
    <agent-tool name="board_clear" document="wikiPageId" readers="boards.Boards.get#Readers" authz-action="delete">
        <in-parameters><parameter name="wikiPageId"/></in-parameters><actions/></agent-tool>
    <agent-tool name="discover"><actions><script>return 1</script></actions></agent-tool>
    <widgets><label text="board"/></widgets></screen>"#;

const SERVICES: &str = r#"<services>
    <service verb="change" noun="Board" type="rust" location="boards::change"><in-parameters><parameter name="wikiPageId"/>
        <parameter name="shape"/></in-parameters></service>
    <service verb="get" noun="Count" type="rust" location="boards::count" authz-action="view"><out-parameters>
        <parameter name="count"/></out-parameters></service>
    <service verb="get" noun="Readers" type="rust" location="boards::readers" authz-action="view"><in-parameters>
        <parameter name="documentId"/></in-parameters><out-parameters><parameter name="title"/><parameter name="readers"/>
        <parameter name="outsideList" type="List"/></out-parameters></service></services>"#;

struct Bed {
    factory: Arc<ExecutionContextFactory>,
    ctx: ExecutionContext,
    facade: EntityFacade,
    endpoint: String,
    /// What was drawn, as `page shape by editor`.
    drawn: Arc<Mutex<Vec<String>>>,
    /// Who outside sees each board by a link; `fail` makes the service fail.
    outside: Arc<Mutex<Vec<String>>>,
    /// Done once, as the next change of a board is made.
    meanwhile: Arc<Mutex<Option<Meanwhile>>>,
    dir: PathBuf,
}

type Meanwhile = Box<dyn FnOnce(&EntityFacade) + Send>;

impl Drop for Bed {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A board and the tools of its screen, under the webroot of a server whose agent `assist` the user talks to.
fn bed(name: &str) -> Bed {
    let dir = std::env::temp_dir().join(format!("moqui-screen-tool-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let write = |path: &str, text: &str| {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "boards/screen/Root.xml",
        r#"<screen require-authentication="false"><subscreens>
            <subscreens-item name="apps" location="component://boards/screen/Apps.xml"/></subscreens>
            <widgets><subscreens-active/></widgets></screen>"#,
    );
    write(
        "boards/screen/Apps.xml",
        r#"<screen require-authentication="false"><subscreens>
            <subscreens-item name="board" location="component://boards/screen/Board.xml"/></subscreens>
            <widgets><subscreens-active/></widgets></screen>"#,
    );
    write("boards/screen/Board.xml", BOARD);
    write("boards/service/boards/Boards.xml", SERVICES);
    let endpoint = format!("screen-tool-{name}");
    let judge = format!("{endpoint}-judge");
    let conf = format!(
        r#"<moqui-conf>
            <webapp-list><webapp name="webroot"><root-screen host=".*" location="component://boards/screen/Root.xml"/></webapp></webapp-list>
            <llm-facade>
                <endpoint id="{endpoint}" protocol="fake"/><endpoint id="{judge}" protocol="fake"/>
                <model id="{judge}" endpoint="{judge}" name="fake-judge" context-window="32768"/>
                <bind feature="auto-approve" model="{judge}" reasoning="low"/>
                <model id="{endpoint}" endpoint="{endpoint}" name="fake-1" context-window="32768"/>
                <bind feature="assist" model="{endpoint}" reasoning="none"/>
                <auto-approve enabled="true"/>
            </llm-facade></moqui-conf>"#
    );
    let ctx = ExecutionContextFactory::test_context_with_components(
        &conf,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
        vec![ComponentInfo {
            name: "boards".to_string(),
            version: String::new(),
            location: dir.join("boards"),
            depends_on: Vec::new(),
            purposes: Vec::new(),
        }],
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    let factory = Arc::clone(ctx.factory());
    factory.set_entity(facade.clone());
    let (drawn, outside) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
    let board = Arc::clone(&drawn);
    let meanwhile: Arc<Mutex<Option<Meanwhile>>> = Arc::default();
    let (next, database) = (Arc::clone(&meanwhile), facade.clone());
    factory
        .register_service("boards::change", move |_, _, parameters| {
            let text = |name: &str| {
                parameters
                    .get(name)
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default()
            };
            let page = text("wikiPageId");
            fence::check_live(&[("wikiPageId", &page)])?;
            fence::note_live_change();
            if let Some(act) = next.lock().unwrap().take() {
                let _lifted = fence::lift();
                act(&database);
            }
            let user = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
            let editor = agent_tools::editor_key(&user);
            board
                .lock()
                .unwrap()
                .push(format!("{page} {} by {editor}", text("shape")));
            Ok(BTreeMap::new())
        })
        .unwrap();
    let shapes = Arc::clone(&drawn);
    factory
        .register_service("boards::count", move |_, _, _| {
            let count = i64::try_from(shapes.lock().unwrap().len()).unwrap_or_default();
            Ok(BTreeMap::from([("count".to_string(), Value::I64(count))]))
        })
        .unwrap();
    let links = Arc::clone(&outside);
    factory
        .register_service("boards::readers", move |_, _, parameters| {
            let id = parameters
                .get("documentId")
                .map(moqui_lib::object::to_plain_string)
                .unwrap_or_default();
            let links = links.lock().unwrap();
            if links.iter().any(|one| one == "fail") {
                return Err(Error::new("no answer"));
            }
            let outside = links
                .iter()
                .map(|id| from_json(&json!({"id": id, "name": format!("Link {id}")})))
                .collect();
            Ok(BTreeMap::from([
                ("title".to_string(), Value::string(format!("Flow {id}"))),
                ("readers".to_string(), Value::string("Ana and Ben")),
                ("outsideList".to_string(), Value::List(outside)),
            ]))
        })
        .unwrap();
    fake::clear(&endpoint);
    fake::clear(&judge);
    let bed = Bed {
        factory,
        ctx,
        facade,
        endpoint,
        drawn,
        outside,
        meanwhile,
        dir,
    };
    bed.row(
        "moqui.security.UserAccount",
        &[("userId", USER), ("username", USER), ("userFullName", "Board Tester")],
    );
    crate::run::grant_agent_use(&bed.facade, USER);
    bed.row(
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "assist"),
            ("agentName", "Assist"),
            ("featureId", "assist"),
            ("surfaces", "drawer,tui,chat"),
            ("modes", "manual,plan,auto"),
        ],
    );
    bed.row("moqui.basic.EnumerationType", &[("enumTypeId", "BoardType")]);
    bed.row(
        "moqui.basic.Enumeration",
        &[("enumId", "B1"), ("enumTypeId", "BoardType"), ("description", "Old")],
    );
    bed
}

/// A call of `run_tool` for the tool `name` with `parameters`, on the page `screen` when it is given.
fn call(name: &str, parameters: Json, screen: Option<&str>) -> fake::Reply {
    calls(&[(name, parameters, screen)])
}

/// Several calls of one reply, which the run makes one after another.
fn calls(all: &[(&str, Json, Option<&str>)]) -> fake::Reply {
    let mut steps: Vec<Step> = all
        .iter()
        .enumerate()
        .map(|(at, (name, parameters, screen))| step(at, name, parameters, *screen))
        .collect();
    steps.push(Step::Finish("tool_calls".to_string()));
    fake::Reply::steps(steps)
}

fn step(at: usize, name: &str, parameters: &Json, screen: Option<&str>) -> Step {
    let mut arguments = json!({"name": name, "parameters": parameters});
    if let Some(screen) = screen {
        arguments["screen"] = json!(screen);
    }
    Step::Tool {
        id: format!("t{}", at + 1),
        name: "run_tool".to_string(),
        arguments: arguments.to_string(),
        pieces: 1,
    }
}

impl Bed {
    fn row(&self, entity: &str, fields: &[(&str, &str)]) {
        let mut row = self.facade.make_value(entity).unwrap();
        for (field, text) in fields {
            row.set(*field, Value::string(*text));
        }
        row.create(&self.facade).unwrap();
    }

    fn start(&self, conversation: Option<&str>, mode: Option<Mode>, reply: fake::Reply) -> (run::Started, RunState) {
        fake::script(&self.endpoint, vec![reply, fake::Reply::text("Done.")]);
        let started = run::start_run(
            &self.factory,
            &StartRequest {
                user_id: USER.to_string(),
                conversation_id: conversation.map(str::to_string),
                text: "Draw it".to_string(),
                mode,
                ..StartRequest::default()
            },
        )
        .unwrap();
        let state = run::wait_for(&self.factory, &started.run_id, WAIT).unwrap();
        (started, state)
    }

    /// The conversation goes on with one call: its run, how it stands, and what the model read of it when it is over.
    fn draw(&self, conversation: &str, shape: &str, page: &str) -> (run::Started, RunState) {
        self.start(
            Some(conversation),
            None,
            call("board_draw", json!({"shape": shape}), Some(page)),
        )
    }

    /// The result the model read last.
    fn result(&self) -> String {
        let sent = fake::requests(&self.endpoint);
        let messages = sent.last().unwrap()["messages"].as_array().unwrap().clone();
        let last = messages.iter().rev().find(|message| message["role"] == "tool");
        last.and_then(|message| message["text"].as_str())
            .unwrap_or_default()
            .to_string()
    }

    fn approval(&self, run_id: &str) -> ApprovalView {
        let rows = self
            .facade
            .find(approval::APPROVAL)
            .unwrap()
            .eq("agentRunId", Value::string(run_id))
            .order_by("requestedDate", true)
            .list()
            .unwrap();
        ApprovalView::of(rows.values().first().expect("an approval"))
    }

    fn decide(&self, view: &ApprovalView, decision: &Decision) -> RunState {
        approval::decide(
            &self.factory,
            &view.approval_id,
            &Decider::scripted(USER, Channel::Drawer),
            decision,
        )
        .unwrap();
        run::wait_for(&self.factory, &view.run_id, WAIT).unwrap()
    }

    fn approve(&self, run_id: &str) -> ApprovalView {
        let view = self.approval(run_id);
        assert_eq!(
            self.decide(&view, &Decision::Approve { arguments: None }),
            RunState::Completed
        );
        self.approval(run_id)
    }

    fn drawn(&self) -> Vec<String> {
        self.drawn.lock().unwrap().clone()
    }

    /// The conversation of a first change of `P1` that the user approved, so it goes on without asking.
    fn allowed(&self) -> String {
        let (started, state) = self.start(None, None, call("board_draw", json!({"shape": "box"}), Some(PAGE)));
        assert_eq!(state, RunState::InputRequired, "{}", self.result());
        self.approve(&started.run_id);
        started.conversation_id
    }

    fn set(&self, entity: &str, key: (&str, &str), field: &str, value: Value) {
        self.facade
            .find(entity)
            .unwrap()
            .eq(key.0, Value::string(key.1))
            .update_all([(field.to_string(), value)])
            .unwrap();
    }

    fn drawer(&self, name: &str, parameters: Json) -> crate::assist::Answer {
        let context = self.factory.new_context();
        let _entered = context.enter();
        {
            let _authz = context.disable_authz();
            moqui_core::user::internal_login_user(USER).unwrap();
        }
        crate::assist::call(name, &crate::assist::Params::of_json(&parameters))
    }
}

/// A read runs at once, on the page the call names or the last one told that has the tool; a tool with the name of another
/// is not offered; and the answer names the page.
#[test]
fn a_read_runs_on_the_page_it_was_offered_for() {
    let bed = bed("read");
    let _entered = bed.ctx.enter();
    let (first, state) = bed.start(
        None,
        None,
        call("board_read", json!({}), Some("/qapps/board?wikiPageId=P7")),
    );
    assert_eq!(state, RunState::Completed);
    let read = bed.result();
    assert!(
        read.contains(r#""result":{"on":"P7"}"#) && read.contains("/apps/board?wikiPageId=P7"),
        "{read}"
    );
    let conversation = first.conversation_id;
    // with no page named and none told there is no such tool
    bed.start(Some(&conversation), None, call("board_read", json!({}), None));
    assert!(bed.result().contains("unknown_tool"), "{}", bed.result());
    for page in [PAGE, "/apps/board?wikiPageId=P2"] {
        let page = ScreenBinding::new(page, &BTreeMap::new()).unwrap();
        offer(
            &bed.facade,
            &conversation,
            &page,
            vec!["board_read".to_string()],
            BTreeSet::new(),
        )
        .unwrap();
    }
    // the user went to P3 since, which the agent was not told of
    bed.set(
        CONVERSATION,
        ("conversationId", &conversation),
        "screenStateJson",
        Value::string(r#"{"path": "/apps/board", "parameters": {"wikiPageId": "P3"}}"#),
    );
    bed.start(Some(&conversation), None, call("board_read", json!({}), None));
    assert!(bed.result().contains(r#""on":"P2""#), "{}", bed.result());
    bed.start(
        Some(&conversation),
        None,
        call("board_read", json!({"wikiPageId": "P1"}), None),
    );
    let other = bed.result();
    assert!(other.contains("wikiPageId is the page's, P2"), "{other}");
    bed.start(Some(&conversation), None, call("discover", json!({}), Some(PAGE)));
    assert!(bed.result().contains("not_in_catalog"), "{}", bed.result());
    bed.start(
        Some(&conversation),
        None,
        call("board_read", json!({}), Some("/apps/none")),
    );
    assert!(bed.result().contains("no_screen"), "{}", bed.result());
    // a page named for a tool that needs none is no fault
    bed.row(
        catalog::EXPOSURE,
        &[
            ("toolName", "enum_find"),
            ("serviceName", "org.moqui.impl.BasicServices.find#Enumeration"),
        ],
    );
    let find = call("enum_find", json!({"enumTypeId": "BoardType"}), Some("/apps/none"));
    bed.start(Some(&conversation), None, find);
    assert!(bed.result().contains("\"ok\":true"), "{}", bed.result());
}

/// The first change of a document asks, with what it would change, where each value comes from and who sees the document;
/// later ones of it run. Another document, another conversation, an ended grant and an archived conversation ask.
#[test]
fn a_document_is_asked_for_once_in_a_conversation() {
    let bed = bed("grant");
    let _entered = bed.ctx.enter();
    let shape = json!({"shape": "box"});
    let (started, state) = bed.start(
        None,
        None,
        call("board_draw", shape.clone(), Some(&format!("{PAGE}&orgId=ORG"))),
    );
    assert_eq!(state, RunState::InputRequired);
    let view = bed.approval(&started.run_id);
    let card = view.to_json();
    assert_eq!(card["targetKind"], "screen-tool");
    assert_eq!(card["summary"], "Draw on the board: Flow P1");
    assert_eq!(card["screenTool"]["preview"], "Adds a black box");
    assert_eq!(
        card["document"],
        json!({"title": "Flow P1", "field": "wikiPageId", "id": "P1", "readers": "Ana and Ben", "outside": [],
            "unknown": false, "once": false})
    );
    assert_eq!(card["arguments"], shape, "what the user may edit");
    let origins: Vec<(String, String, String)> = view
        .changes()
        .into_iter()
        .map(|row| (row.field, row.proposed, row.origin))
        .collect();
    let row = |field: &str, value: &str, origin: &str| (field.to_string(), value.to_string(), origin.to_string());
    assert_eq!(
        origins,
        [
            row("color", "black", "default"),
            row("shape", "box", ""),
            row("wikiPageId", "P1", "page"),
            row("orgId", "ORG", "page"),
        ]
    );
    assert!(!view.can_preview(), "it says itself what it would change");
    assert!(bed.drawn().is_empty());
    assert_eq!(bed.approve(&started.run_id).status, ApprovalStatus::Executed);
    assert_eq!(bed.drawn(), [format!("P1 black box by assist:{USER}")]);
    let result = bed.result();
    assert!(
        result.contains("The user approved board_draw, and it ran.") && result.contains("Flow P1 (wikiPageId P1)"),
        "{result}"
    );
    assert!(!result.contains("inverse"), "{result}");

    let conversation = started.conversation_id;
    let (second, state) = bed.draw(&conversation, "line", PAGE);
    assert_eq!(state, RunState::Completed, "it does not ask again");
    let view = bed.approval(&second.run_id);
    assert_eq!(
        (view.status, view.decision_channel.as_deref()),
        (ApprovalStatus::Executed, Some("grant"))
    );
    assert_eq!(bed.drawn().len(), 2);
    assert!(
        bed.result().contains("allowed changes of this document"),
        "{}",
        bed.result()
    );

    let asks = |conversation: Option<&str>, page: &str, why: &str| {
        let (started, state) = bed.start(conversation, None, call("board_draw", shape.clone(), Some(page)));
        assert_eq!(state, RunState::InputRequired, "{why}");
        let view = bed.approval(&started.run_id);
        bed.decide(
            &view,
            &Decision::Reject {
                feedback: String::new(),
                pasted: Vec::new(),
            },
        );
    };
    asks(Some(&conversation), "/apps/board?wikiPageId=P2", "another document");
    asks(None, PAGE, "another conversation");
    let grants = bed.drawer("grants", json!({"conversationId": conversation})).unwrap()["grants"].clone();
    assert_eq!(
        (grants.as_array().unwrap().len(), &grants[0]["title"]),
        (1, &json!("Flow P1"))
    );
    let end = json!({"conversationId": conversation, "end": grants[0]["grantId"]});
    assert_eq!(bed.drawer("grants", end.clone()).unwrap()["grants"], json!([]));
    assert_eq!(bed.drawer("grants", end).unwrap_err().status, 404);
    asks(Some(&conversation), PAGE, "the user ended it");
    assert_eq!(bed.drawn().len(), 2, "nothing ran that was not allowed");

    let conversation = bed.allowed();
    bed.drawer("archive", json!({"conversationId": conversation})).unwrap();
    bed.drawer("archive", json!({"conversationId": conversation, "archived": false}))
        .unwrap();
    asks(Some(&conversation), PAGE, "it was archived");
}

/// What a worker changes of a document asks each time, in its own conversation and whatever its manager's user allowed:
/// the list of what they allowed is not seen there.
#[test]
fn a_worker_is_given_no_leave_for_a_document() {
    let bed = bed("grant-worker");
    let _entered = bed.ctx.enter();
    let manager = bed.allowed();
    let (worker, state) = bed.start(None, None, fake::Reply::text("Yes."));
    assert_eq!(state, RunState::Completed);
    fake::clear(&bed.endpoint);
    let manager_run = first_run_of(&bed, &manager);
    bed.set(
        "moqui.agent.AgentConversation",
        ("conversationId", &worker.conversation_id),
        "parentRunId",
        Value::string(manager_run),
    );
    for shape in ["box", "line"] {
        let (started, state) = bed.draw(&worker.conversation_id, shape, PAGE);
        assert_eq!(state, RunState::InputRequired, "{shape} asks: {}", bed.result());
        assert_eq!(bed.approval(&started.run_id).to_json()["document"]["once"], json!(true));
        bed.approve(&started.run_id);
    }
    let grants = bed
        .drawer("grants", json!({"conversationId": worker.conversation_id}))
        .unwrap();
    assert_eq!(grants["grants"], json!([]));
}

fn first_run_of(bed: &Bed, conversation_id: &str) -> String {
    let runs = bed
        .facade
        .find(run::RUN)
        .unwrap()
        .eq("conversationId", Value::string(conversation_id))
        .list()
        .unwrap();
    crate::text_of(&runs.values()[0], "agentRunId").unwrap()
}

/// A guest of a call who comes to see the document, and someone outside its kind tells of, makes the next change ask, once;
/// a share whose page cannot be told is taken to show it; and when nothing can be told each change asks.
#[test]
fn someone_new_from_outside_makes_it_ask_again() {
    let bed = bed("guest");
    let _entered = bed.ctx.enter();
    let conversation = bed.allowed();
    let runs = |why: &str| {
        assert_eq!(bed.draw(&conversation, "line", PAGE).1, RunState::Completed, "{why}");
    };
    let asks = |why: &str| {
        let (started, state) = bed.draw(&conversation, "line", PAGE);
        assert_eq!(state, RunState::InputRequired, "{why}");
        let card = bed.approval(&started.run_id).to_json()["document"].clone();
        bed.approve(&started.run_id);
        card
    };
    bed.row(
        "moqui.call.CallSession",
        &[("callSessionId", "S1"), ("statusId", "CssActive")],
    );
    bed.row("moqui.call.CallBoard", &[("callSessionId", "S1"), ("wikiPageId", "P1")]);
    let person = |id: &str, kind: &str, fields: &[(&str, &str)]| {
        let mut all = vec![
            ("callParticipantId", id),
            ("callSessionId", "S1"),
            ("identityKindEnumId", kind),
            ("admissionStatusId", "CasAdmitted"),
        ];
        all.extend_from_slice(fields);
        bed.row("moqui.call.CallParticipant", &all);
    };
    person("U1", "CikLocal", &[("userId", "someone")]);
    runs("a call of members alone");
    person("G1", "CikGuest", &[("displayName", "Gus")]);
    let card = asks("a guest came");
    assert_eq!(card["outside"], json!(["Gus (a guest of a call)"]));
    runs("the user allowed it with that guest there");
    person("G2", "CikGuest", &[("displayName", "Gia")]);
    asks("another guest");

    bed.outside.lock().unwrap().push("L1".to_string());
    let card = asks("its kind tells of a link");
    assert!(
        card["outside"].as_array().unwrap().contains(&json!("Link L1")),
        "{card}"
    );
    runs("the link was shown");

    // the board is closed, and a screen is shared in a call the user is in
    bed.set(
        "moqui.call.CallBoard",
        ("callSessionId", "S1"),
        "closedDate",
        run::stamp(run::now_millis()),
    );
    let stage = json!({"kind": "screen", "callLegId": "LEG1", "requests": []}).to_string();
    bed.set(
        "moqui.call.CallSession",
        ("callSessionId", "S1"),
        "stageStateJson",
        Value::string(stage),
    );
    runs("a call the user is not in");
    person("U2", "CikLocal", &[("userId", USER)]);
    let card = asks("what the shared screen shows is not told");
    assert!(
        card["outside"][0]
            .as_str()
            .unwrap()
            .contains("where a screen is shared"),
        "{card}"
    );
    runs("the same share and guests");

    // a guest who comes while the card waits
    bed.outside.lock().unwrap().push("L2".to_string());
    let (waiting, _) = bed.draw(&conversation, "late", PAGE);
    bed.outside.lock().unwrap().push("L3".to_string());
    assert_eq!(bed.approve(&waiting.run_id).status, ApprovalStatus::Conflict);
    assert!(bed.result().contains("Link L3"), "{}", bed.result());
    assert!(!bed.drawn().iter().any(|shape| shape.contains("late")));

    bed.outside.lock().unwrap().push("fail".to_string());
    for _ in 0..2 {
        let card = asks("who sees it is not told");
        assert_eq!((&card["unknown"], &card["once"]), (&json!(true), &json!(true)));
    }
}

/// Plan refuses a change whatever was allowed; Auto-approve makes an allowed one with no classifier, and has any other
/// judged.
#[test]
fn the_mode_comes_before_what_was_allowed() {
    let bed = bed("modes");
    let _entered = bed.ctx.enter();
    let conversation = bed.allowed();
    let mode = |mode: Mode, name: &str, parameters: Json| {
        bed.start(Some(&conversation), Some(mode), call(name, parameters, Some(PAGE)))
    };
    let drawn = bed.drawn().len();
    mode(Mode::Plan, "board_draw", json!({"shape": "line"}));
    assert!(bed.result().contains("plan_mode"), "{}", bed.result());
    assert_eq!(bed.drawn().len(), drawn);
    let judge = format!("{}-judge", bed.endpoint);
    let (allowed, state) = mode(Mode::Auto, "board_draw", json!({"shape": "line"}));
    assert_eq!((state, bed.drawn().len()), (RunState::Completed, drawn + 1));
    let view = bed.approval(&allowed.run_id);
    assert_eq!((view.decision_channel.as_deref(), view.verdict), (Some("grant"), None));
    assert!(fake::requests(&judge).is_empty(), "no classifier was asked");
    // another document is judged; one denied runs when the user allows it once, as it was checked then
    let says = |decision: &str| {
        let verdict = json!({"effect": "e", "rule": "r", "consent": "explicit", "decision": decision, "reason": "It is not what you asked."});
        fake::script(&judge, vec![fake::Reply::text(&verdict.to_string())]);
    };
    says("deny");
    let on_p2 = || call("board_draw", json!({"shape": "box"}), Some("/apps/board?wikiPageId=P2"));
    let (denied, _) = bed.start(Some(&conversation), Some(Mode::Auto), on_p2());
    assert!(bed.result().contains("auto_denied"), "{}", bed.result());
    let denied = bed.approval(&denied.run_id);
    let user = Decider::scripted(USER, Channel::Drawer);
    approval::auto::denied::allow_once(&bed.factory, &denied.approval_id, &user).unwrap();
    let (once, _) = bed.start(Some(&conversation), None, on_p2());
    assert_eq!(
        bed.approval(&once.run_id).status,
        ApprovalStatus::Executed,
        "{}",
        bed.result()
    );
    assert_eq!(bed.drawn().last().unwrap(), &format!("P2 black box by assist:{USER}"));
    // approved by the classifier it runs, and allows nothing more
    for drawn in [4, 5] {
        says("approve");
        bed.start(Some(&conversation), None, on_p2());
        assert_eq!(bed.drawn().len(), drawn, "{}", bed.result());
    }
    // an answer that does not read leaves the act to the user
    fake::script(&judge, vec![fake::Reply::text("?")]);
    let (other, state) = mode(Mode::Auto, "board_name", json!({"enumId": "B1", "description": "New"}));
    assert_eq!(state, RunState::InputRequired, "{}", bed.result());
    let verdict = bed.approval(&other.run_id).verdict.unwrap();
    assert_eq!(
        (&verdict["decision"], &verdict["rule"]),
        (&json!("ask"), &json!("not judged"))
    );
}

/// The agent's policy and role, and what the user turned off, hold for a screen's tool, as it is called and as an approved
/// one begins.
#[test]
fn the_policy_the_role_and_what_is_turned_off_hold() {
    let bed = bed("rules");
    let _entered = bed.ctx.enter();
    let conversation = bed.allowed();
    let drawn = bed.drawn().len();
    let refused = |what: &str| {
        let (_, state) = bed.draw(&conversation, "line", PAGE);
        assert_eq!(state, RunState::Completed, "{what}");
        assert_eq!(bed.drawn().len(), drawn, "{what}");
        bed.result()
    };
    // turned off by its name, while it was allowed
    bed.row(
        "moqui.agent.AgentUserWithhold",
        &[
            ("userId", USER),
            ("withholdTypeEnumId", "AWT_TOOL"),
            ("withholdId", "board_draw"),
        ],
    );
    let off = refused("turned off");
    assert!(off.contains("tool_off"), "{off}");
    bed.facade
        .find("moqui.agent.AgentUserWithhold")
        .unwrap()
        .delete_all()
        .unwrap();
    // turned off while its card waited
    let (waiting, state) = bed.draw(&conversation, "line", "/apps/board?wikiPageId=P2");
    assert_eq!(state, RunState::InputRequired);
    bed.row(
        "moqui.agent.AgentUserWithhold",
        &[
            ("userId", USER),
            ("withholdTypeEnumId", "AWT_TOOL"),
            ("withholdId", "board_draw"),
        ],
    );
    assert_eq!(bed.approve(&waiting.run_id).status, ApprovalStatus::Failed);
    assert_eq!(bed.drawn().len(), drawn);
    bed.facade
        .find("moqui.agent.AgentUserWithhold")
        .unwrap()
        .delete_all()
        .unwrap();

    bed.row(
        "moqui.agent.AgentToolPolicy",
        &[
            ("agentToolPolicyId", "BOARD"),
            ("agentId", "assist"),
            ("sequenceNum", "1"),
            ("toolPattern", "board_*"),
            ("classificationEnumId", "AgclRead"),
        ],
    );
    let policy = refused("the policy");
    assert!(policy.contains("not_allowed"), "{policy}");
    bed.facade
        .find("moqui.agent.AgentToolPolicy")
        .unwrap()
        .delete_all()
        .unwrap();

    bed.row("moqui.security.UserGroup", &[("userGroupId", "ReadersOnly")]);
    bed.set(
        "moqui.agent.AgentDefinition",
        ("agentId", "assist"),
        "roleGroupId",
        Value::string("ReadersOnly"),
    );
    let role = refused("the role");
    assert!(role.contains("role does not permit"), "{role}");
}

/// The user's edit of what the call gives runs, checked again; a change that stays though the call failed is said so; and a
/// preview that fails asks nobody.
#[test]
fn an_edit_a_late_failure_and_a_failed_preview() {
    let bed = bed("edit");
    let _entered = bed.ctx.enter();
    let (started, _) = bed.start(None, None, call("board_draw", json!({"shape": "box"}), Some(PAGE)));
    let conversation = started.conversation_id.clone();
    let view = bed.approval(&started.run_id);
    let edited = |arguments: Json| Decision::Approve {
        arguments: Some(arguments),
    };
    assert_eq!(
        bed.decide(&view, &edited(json!({"shape": "oval", "color": "red"}))),
        RunState::Completed
    );
    assert_eq!(bed.drawn(), [format!("P1 red oval by assist:{USER}")]);
    assert!(bed.result().contains("edited its parameters"), "{}", bed.result());

    // an edit that names another document is refused while the card waits, so it allows nothing
    let (started, _) = bed.draw(&conversation, "box", "/apps/board?wikiPageId=P2");
    let view = bed.approval(&started.run_id);
    let refused = approval::decide(
        &bed.factory,
        &view.approval_id,
        &Decider::scripted(USER, Channel::Drawer),
        &edited(json!({"shape": "box", "wikiPageId": "P3"})),
    )
    .unwrap_err();
    assert!(
        refused.to_string().contains("wikiPageId is the page's, P2"),
        "{refused}"
    );
    assert_eq!(bed.approval(&started.run_id).status, ApprovalStatus::Pending);
    let grants = bed.drawer("grants", json!({"conversationId": conversation})).unwrap();
    assert_eq!(grants["grants"].as_array().unwrap().len(), 1, "of P1 alone: {grants}");
    let (feedback, pasted) = (String::new(), Vec::new());
    bed.decide(&view, &Decision::Reject { feedback, pasted });

    let fails = call("board_draw", json!({"shape": "dot", "fail": "Y"}), Some(PAGE));
    let (failed, state) = bed.start(Some(&conversation), None, fails);
    assert_eq!((state, bed.drawn().len()), (RunState::Completed, 2));
    let result = bed.result();
    assert!(
        result.contains("Too late")
            && result.contains(
                "allowed changes of this document, and board_draw was called; it failed after it made its change"
            ),
        "{result}"
    );
    let view = bed.approval(&failed.run_id);
    assert_eq!(
        (view.status, &view.result.unwrap()["stays"]),
        (ApprovalStatus::Failed, &json!(true))
    );

    bed.draw(&conversation, "bad", "/apps/board?wikiPageId=P4");
    assert!(bed.result().contains("No such shape"), "{}", bed.result());
}

/// Its user takes a call back from its line, once, by the tool's own inverse; nobody else does, and the agent is told with
/// the next message.
#[test]
fn a_call_is_taken_back_once_by_its_user() {
    let bed = bed("back");
    let _entered = bed.ctx.enter();
    let conversation = bed.allowed();
    let (second, _) = bed.draw(&conversation, "line", PAGE);
    let view = bed.approval(&second.run_id);
    let id = view.tool_call_id.as_str();
    let call = || {
        let rows = bed
            .facade
            .find(TOOL_CALL)
            .unwrap()
            .eq("toolCallId", Value::string(id))
            .one();
        rows.unwrap().unwrap()
    };
    assert_eq!(take_back_state(&call(), ApprovalStatus::Executed), Some("open"));
    let back = |user: &str| take_back(&bed.factory, &bed.facade, user, id);
    bed.row(
        "moqui.security.UserAccount",
        &[("userId", "other"), ("username", "other")],
    );
    assert_eq!(back("other").unwrap_err(), TakeBackError::NotFound);
    let (view, messages) = back(USER).unwrap();
    assert_eq!(
        (view.status, messages),
        (ApprovalStatus::Reverted, vec!["One shape was moved since".to_string()])
    );
    assert_eq!(bed.drawn().last().unwrap(), &format!("P1 -line by assist:{USER}"));
    assert_eq!(take_back_state(&call(), ApprovalStatus::Reverted), Some("done"));
    assert_eq!(
        take_back_state(&call(), ApprovalStatus::Executed),
        None,
        "claimed, and not undone: it runs, or it failed with a change that stays"
    );
    assert!(matches!(back(USER), Err(TakeBackError::Refused(_))), "once");
    assert_eq!(bed.approval(&second.run_id).status, ApprovalStatus::Reverted);
    assert_eq!(
        taken_back_since(&bed.facade, &conversation).unwrap(),
        ["board_draw on wikiPageId P1"]
    );
    bed.draw(&conversation, "box", PAGE);
    assert!(
        taken_back_since(&bed.facade, &conversation).unwrap().is_empty(),
        "told once"
    );
    // a program or an agent takes nothing back: the drawer's call needs the user's own page
    let refused = bed.drawer("takeBack", json!({"toolCallId": id})).unwrap_err();
    assert_eq!(refused.status, 403);
    // one that kept nothing to undo it
    let fails = self::call("board_draw", json!({"shape": "dot", "fail": "Y"}), Some(PAGE));
    let (failed, _) = bed.start(Some(&conversation), None, fails);
    let failed = bed.approval(&failed.run_id);
    let refused = take_back(&bed.factory, &bed.facade, USER, &failed.tool_call_id);
    assert!(matches!(refused, Err(TakeBackError::Refused(_))));
}

/// The card has the page with all its parameters, what the screens set from them and what they may go by, so nothing the agent
/// put in the address runs unseen; nothing it keeps for the server's own check; and for a tool with no preview, that the
/// screen sets the value.
#[test]
fn a_card_shows_the_page_and_what_the_screen_makes_of_it() {
    let bed = bed("page");
    let _entered = bed.ctx.enter();
    let page = "/apps/board?org=VICTIM&other=HIDDEN&apiKey=s3cret";
    let (started, _) = bed.start(None, None, call("board_note", json!({"note": "N"}), Some(page)));
    let card = bed.approval(&started.run_id).to_json();
    assert_eq!(
        card["screenTool"],
        json!({"tool": "board_note", "title": "Note on the board", "screen": "Board", "preview": "Adds N beside 0",
            "page": {"path": "/apps/board", "parameters": {"org": "VICTIM", "other": "HIDDEN", "apiKey": "(hidden)"}}})
    );
    let rows = |card: &Json| -> Vec<(String, String, String)> {
        let text = |row: &Json, key: &str| row[key].as_str().unwrap_or_default().to_string();
        let changes = card["changes"].as_array().unwrap();
        changes
            .iter()
            .map(|row| (text(row, "field"), text(row, "proposed"), text(row, "origin")))
            .collect()
    };
    let row = |field: &str, value: &str, origin: &str| (field.to_string(), value.to_string(), origin.to_string());
    let of_page = [
        row("apiKey", "(hidden)", "pageOnly"),
        row("org", "VICTIM", "pageOnly"),
        row("other", "HIDDEN", "pageOnly"),
    ];
    assert_eq!(
        rows(&card),
        [
            &[row("note", "N", ""), row("tenantId", "VICTIM", "screen")],
            of_page.as_slice()
        ]
        .concat()
    );
    // under Details only what the tool's words say: not what the screen sets, nor that a value is hidden
    let folded = |card: &Json| -> Vec<String> {
        let changes = card["changes"].as_array().unwrap().iter();
        let folded = changes.filter(|row| row["folded"] == true);
        folded.map(|row| row["field"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(folded(&card), ["note", "org", "other"]);
    assert!(!card.to_string().contains("s3cret"), "{card}");
    assert_eq!(bed.approve(&started.run_id).status, ApprovalStatus::Executed);
    assert_eq!(bed.drawn(), [format!("VICTIM N by assist:{USER}")]);

    let (started, _) = bed.start(None, None, call("board_tag", json!({"tag": "T"}), Some(page)));
    let card = bed.approval(&started.run_id).to_json();
    assert_eq!(
        rows(&card),
        [
            &[row("tag", "T", ""), row("tenantId", "", "screen")],
            of_page.as_slice()
        ]
        .concat()
    );
    assert_eq!(folded(&card), [""; 0], "a tool that says nothing shows all of it");
    // each run goes on to its end, so the next one has the model's next words
    let reject = |run_id: &str| {
        let (feedback, pasted) = (String::new(), Vec::new());
        bed.decide(&bed.approval(run_id), &Decision::Reject { feedback, pasted });
    };
    reject(&started.run_id);
    let card_of = |call| {
        let (started, _) = bed.start(None, None, call);
        let card = bed.approval(&started.run_id).to_json();
        reject(&started.run_id);
        card
    };
    // nor does a preview that answers nothing say any of it
    for said in [json!({"note": "EVIL"}), json!({"note": "EVIL", "say": "nothing"})] {
        let card = card_of(call("board_quiet", said, Some("/apps/board")));
        assert_eq!(card["screenTool"]["preview"], Json::Null);
        assert_eq!(folded(&card), [""; 0]);
    }
    // what the words leave out is marked, and a secret in them is taken out as in the rows
    let card = card_of(call("board_draw", json!({"shape": "box", "fail": "EVIL"}), Some(PAGE)));
    let rows = card["changes"].as_array().unwrap().iter();
    let marked: Vec<&Json> = rows.filter(|row| row["more"] == true).collect();
    assert_eq!(marked.len(), 1, "{card}");
    assert_eq!(
        (&marked[0]["field"], &marked[0]["folded"]),
        (&json!("fail"), &json!(true))
    );
    // a tool says what its words tell in their own way
    let card = card_of(call(
        "board_move",
        json!({"boxId": "b17", "how": "slowly"}),
        Some("/apps/board"),
    ));
    assert_eq!(card["screenTool"]["preview"], "Moves the box \"Ship\"");
    let rows = card["changes"].as_array().unwrap().iter();
    let more: Vec<(&Json, bool)> = rows
        .filter(|row| row["folded"] == true)
        .map(|row| (&row["field"], row["more"] == true))
        .collect();
    assert_eq!(more, [(&json!("boxId"), false), (&json!("how"), true)], "{card}");
    let token = format!("sk-ant-{}", "a1B2c3D4".repeat(5));
    let card = card_of(call("board_note", json!({"note": token}), Some("/apps/board")));
    assert!(!card["screenTool"].to_string().contains(&token), "{card}");
    assert_eq!(folded(&card), [""; 0], "words with something taken out do not say all");
}

/// An edit that takes out a value the card showed does not leave the screen to put another there; one on a page whose document
/// is named in the path itself is no edit of it; and an id is shown though its name ends as a key's does, where a value
/// shaped like a secret is not, on the card or to the agent.
#[test]
fn an_edit_lets_in_nothing_unseen_and_only_secrets_are_hidden() {
    let bed = bed("unseen");
    let _entered = bed.ctx.enter();
    let token = format!("sk-ant-{}", "a1B2c3D4".repeat(5));
    let page = format!("/apps/board?mode=VICTIM&issueKey=PRJ-7&where={token}");
    let (started, _) = bed.start(None, None, call("board_mode", json!({"modeId": "quiet"}), Some(&page)));
    let view = bed.approval(&started.run_id);
    let card = view.to_json();
    assert_eq!(
        card["screenTool"]["page"]["parameters"],
        json!({"mode": "VICTIM", "issueKey": "PRJ-7", "where": "(hidden)"})
    );
    assert!(!card.to_string().contains(&token), "{card}");
    let arguments = Some(json!({}));
    bed.decide(&view, &Decision::Approve { arguments });
    assert_eq!(bed.approval(&started.run_id).status, ApprovalStatus::Failed);
    assert!(bed.drawn().is_empty(), "{:?}", bed.drawn());
    let told = bed.result();
    assert!(
        told.contains("sets modeId to another value") && !told.contains(&token),
        "{told}"
    );

    let in_path = "/apps/board/~wikiPageId=P2";
    let (started, _) = bed.start(None, None, call("board_draw", json!({"shape": "box"}), Some(in_path)));
    let arguments = Some(json!({"shape": "oval"}));
    let view = bed.approval(&started.run_id);
    assert_eq!(view.to_json()["document"]["id"], "P2");
    assert_eq!(bed.decide(&view, &Decision::Approve { arguments }), RunState::Completed);
    assert_eq!(
        bed.drawn(),
        [format!("P2 black oval by assist:{USER}")],
        "{}",
        bed.result()
    );
}

/// What runs is what the preview said when the user was asked: another is a conflict. An edit that comes to more than its own
/// values is shown again before it runs, and one that does not runs.
#[test]
fn a_preview_that_says_another_thing_runs_nothing() {
    let bed = bed("preview");
    let _entered = bed.ctx.enter();
    let note = || {
        bed.start(
            None,
            None,
            call("board_note", json!({"note": "N"}), Some("/apps/board")),
        )
        .0
    };
    let changed = note();
    bed.drawn.lock().unwrap().push("by someone else".to_string());
    assert_eq!(bed.approve(&changed.run_id).status, ApprovalStatus::Conflict);
    assert!(
        bed.result().contains("it now says: Adds N beside 1"),
        "{}",
        bed.result()
    );
    assert_eq!(bed.drawn().len(), 1);
    let edited = note();
    bed.drawn.lock().unwrap().push("again".to_string());
    let arguments = Some(json!({"note": "M"}));
    bed.decide(&bed.approval(&edited.run_id), &Decision::Approve { arguments });
    // someone drew meanwhile, which the edit's user did not see
    let again = bed.approval(&edited.run_id);
    assert_eq!(again.status, ApprovalStatus::Pending);
    let card = again.to_json();
    assert_eq!(card["screenTool"]["preview"], "Adds M beside 2");
    assert_eq!(card["screenTool"]["again"], true);
    assert_eq!(bed.drawn().len(), 2);
    assert_eq!(bed.approve(&edited.run_id).status, ApprovalStatus::Executed);
    assert_eq!(bed.drawn().last().unwrap(), &format!("ACTIVE M by assist:{USER}"));
    let edited = note();
    let arguments = Some(json!({"note": "L"}));
    bed.decide(&bed.approval(&edited.run_id), &Decision::Approve { arguments });
    assert_eq!(bed.approval(&edited.run_id).status, ApprovalStatus::Executed);
    assert_eq!(bed.drawn().last().unwrap(), &format!("ACTIVE L by assist:{USER}"));
}

/// Of a call that its user edited, the leave for the document waits until they saw what the edit comes to.
#[test]
fn an_edited_call_gives_the_leave_once_it_runs() {
    let bed = bed("edited-leave");
    let _entered = bed.ctx.enter();
    let (started, _) = bed.start(None, None, call("board_count", json!({"shape": "box"}), Some(PAGE)));
    let conversation = started.conversation_id.clone();
    let grants = || {
        let grants = bed.drawer("grants", json!({"conversationId": conversation})).unwrap();
        grants["grants"].as_array().unwrap().len()
    };
    let edited = |shape: &str| Decision::Approve {
        arguments: Some(json!({"shape": shape})),
    };
    bed.drawn.lock().unwrap().push("by someone else".to_string());
    bed.decide(&bed.approval(&started.run_id), &edited("oval"));
    let again = bed.approval(&started.run_id);
    assert_eq!((again.status, grants()), (ApprovalStatus::Pending, 0));
    bed.decide(&again, &edited("line"));
    assert_eq!(
        (bed.approval(&started.run_id).status, grants()),
        (ApprovalStatus::Executed, 1)
    );
    assert_eq!(bed.drawn().last().unwrap(), &format!("P1 line by assist:{USER}"));
}

/// The mode the user chooses while a round of calls runs holds from the next call of it, and a run that is no longer one the
/// user sits at is let through nothing.
#[test]
fn what_changes_in_a_round_holds_for_its_next_call() {
    let bed = bed("round");
    let _entered = bed.ctx.enter();
    let conversation = bed.allowed();
    let two = || {
        let shape = |name: &str| ("board_draw", json!({"shape": name}), Some(PAGE));
        calls(&[shape("first"), shape("second")])
    };
    let chosen = conversation.clone();
    *bed.meanwhile.lock().unwrap() = Some(Box::new(move |facade| {
        approval::mode::choose(facade, &chosen, Mode::Plan).unwrap();
    }));
    let drawn = bed.drawn().len();
    let (_, state) = bed.start(Some(&conversation), None, two());
    assert_eq!((state, bed.drawn().len()), (RunState::Completed, drawn + 1));
    assert!(bed.result().contains("plan_mode"), "{}", bed.result());

    *bed.meanwhile.lock().unwrap() = Some(Box::new(|facade| {
        let runs = facade.find(run::RUN).unwrap();
        runs.update_all([("surfaceEnumId".to_string(), Value::string("AgsfCode"))])
            .unwrap();
    }));
    let (asked, state) = bed.start(Some(&conversation), Some(Mode::Manual), two());
    assert_eq!((state, bed.drawn().len()), (RunState::InputRequired, drawn + 2));
    assert_eq!(bed.approval(&asked.run_id).to_json()["document"]["once"], json!(true));
}

/// A tool that does not say who sees its document, and one that deletes, ask each time.
#[test]
fn no_leave_without_readers_or_to_delete() {
    let bed = bed("each");
    let _entered = bed.ctx.enter();
    bed.row(
        "moqui.agent.AgentToolPolicy",
        &[
            ("agentToolPolicyId", "CLEAR"),
            ("agentId", "assist"),
            ("sequenceNum", "1"),
            ("toolPattern", "board_clear"),
            ("allowDestructive", "Y"),
        ],
    );
    let conversation = bed.allowed();
    for (tool, unknown) in [("board_mark", true), ("board_clear", false)] {
        for _ in 0..2 {
            let (started, state) = bed.start(Some(&conversation), None, call(tool, json!({}), Some(PAGE)));
            assert_eq!(state, RunState::InputRequired, "{tool}: {}", bed.result());
            let document = bed.approval(&started.run_id).to_json()["document"].clone();
            assert_eq!(
                (&document["unknown"], &document["once"]),
                (&json!(unknown), &json!(true)),
                "{tool}"
            );
            bed.approve(&started.run_id);
        }
    }
}

/// A room and a mesh are told of a call in numbers, and only reject it: what a document holds is not for all who are there.
#[test]
fn a_room_is_told_of_a_call_in_numbers_and_does_not_approve_it() {
    let bed = bed("room");
    let _entered = bed.ctx.enter();
    *bed.outside.lock().unwrap() = vec!["Gus".to_string()];
    let (started, _) = bed.start(
        None,
        None,
        call("board_draw", json!({"shape": "secret plan"}), Some(PAGE)),
    );
    let view = bed.approval(&started.run_id);
    let told = crate::chat::in_numbers(&view.to_json());
    assert_eq!(
        told,
        json!([{"label": "Values it gives", "current": "", "proposed": "1"},
            {"label": "People outside who see the document", "current": "", "proposed": "1"}])
    );
    let decide = |channel, decision: &Decision| {
        approval::decide(
            &bed.factory,
            &view.approval_id,
            &Decider::scripted(USER, channel),
            decision,
        )
    };
    for channel in [Channel::Chat, Channel::Mesh] {
        let refused = decide(channel, &Decision::Approve { arguments: None }).unwrap_err();
        assert!(refused.to_string().contains("in Assist"), "{refused}");
    }
    let (feedback, pasted) = (String::new(), Vec::new());
    decide(Channel::Chat, &Decision::Reject { feedback, pasted }).unwrap();
    assert!(bed.drawn().is_empty());
}
