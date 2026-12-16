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

//! The tools a screen defines for agents (`screen/agent_tools.rs`): what is read of them, who may run one, what is the
//! screen's and what the call's, and what each kind of tool may change.

use std::collections::BTreeMap;
use std::path::PathBuf;

use moqui_lib::json::{from_json, to_json};
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::{basic, request, stamp, World};
use crate::context::{ComponentInfo, Error, ErrorKind, ExecutionContext, ExecutionContextFactory};
use crate::entity::fence;
use crate::screen::agent_tools::{self, ScreenTools, ToolAnswer, ToolCall};
use crate::screen::{overlay, serve_at, RenderOrigin};

const ROOT: &str = "component://agenttools/screen/Root.xml";
const BOARD: &str = "component://agenttools/screen/Root/Board.xml";

struct Fixture {
    dir: PathBuf,
    world: World,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A component with a board, a screen that includes a tool of it, an extension of both, and a screen kept from agents.
fn fixture(name: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("moqui-agent-tools-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let write = |path: &str, text: &str| {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "screen/Root.xml",
        r#"<screen require-authentication="false"><widgets><subscreens-active/></widgets></screen>"#,
    );
    write(
        "screen/Root/Board.xml",
        r#"<screen default-menu-title="Board">
            <parameter name="wikiPageId"/>
            <agent-skill skill="board-drawing"><![CDATA[
                Read the board first.
                  Then draw.
            ]]></agent-skill>
            <transition name="save"><actions><set field="x" value="y"/></actions><default-response type="none"/></transition>
            <agent-tool name="board_read" title="Read the board" authz-action="view">
                <description>What is on
                    the board.</description>
                <in-parameters><parameter name="wikiPageId" required="true"/></in-parameters>
                <actions><script>return {page: wikiPageId, owner: ownerId}</script></actions>
            </agent-tool>
            <agent-tool name="board_draw" title="Draw" authz-action="update" document="wikiPageId">
                <description>Add shapes.</description>
                <in-parameters>
                    <parameter name="wikiPageId" required="true"/>
                    <parameter name="count" type="Integer" required="true"/>
                    <parameter name="ownerId"/>
                </in-parameters>
                <preview><script>return 'would draw ' + count + ' on ' + wikiPageId</script></preview>
                <actions><script>return {drew: count + 1, on: wikiPageId, owner: ownerId, title: ec.context.get('title')}</script></actions>
            </agent-tool>
            <agent-tool name="old_tool"><actions><script>return 'base'</script></actions></agent-tool>
            <always-actions>
                <set field="ownerId" value="the-owner"/>
                <if condition="wikiPageId == 'SECRET'"><return error="true" message="BOARD_UNAVAILABLE"/></if>
            </always-actions>
            <widgets><label text="board"/></widgets></screen>"#,
    );
    write(
        "screen/Root/Other.xml",
        r#"<screen><agent-tool-include name="board_read" location="component://agenttools/screen/Root/Board.xml"/>
            <agent-tool-include name="missing" location="component://agenttools/screen/Root/Board.xml"/>
            <agent-tool-include name="board_read" location="dbresource://Board.xml"/>
            <agent-tool name="both"><actions/><service-call name="agenttools.Tools.make#Type"/></agent-tool>
            <agent-tool name="broken"><actions><script>return (</script></actions></agent-tool>
            <always-actions><set field="ownerId" value="other"/></always-actions>
            <widgets><label text="other"/></widgets></screen>"#,
    );
    write(
        "screen/Root/Writes.xml",
        r#"<screen>
            <agent-tool name="make_type"><service-call name="agenttools.Tools.make#Type"/></agent-tool>
            <agent-tool name="make_mapped"><in-parameters><parameter name="first"/><parameter name="rest"/></in-parameters>
                <service-call name="agenttools.Tools.make#Type" in-map="{id: first + (rest || '-')}"/></agent-tool>
            <agent-tool name="make_some"><in-parameters><parameter name="id"/></in-parameters>
                <service-call name="agenttools.Tools.make#Type"/></agent-tool>
            <agent-tool name="fails"><in-parameters><parameter name="id"/></in-parameters>
                <actions><service-call name="agenttools.Tools.make#Type" in-map="{id: id}"/><return error="true" message="No more types"/></actions></agent-tool>
            <agent-tool name="hides" authz-action="view"><actions><script>
                try { ec.entity.makeValue('moqui.basic.EnumerationType').setAll({enumTypeId: 'Hidden'}).create() } catch (e) { }
                return 'all well'</script></actions></agent-tool>
            <agent-tool name="one_document" document="definitionId">
                <in-parameters><parameter name="definitionId"/></in-parameters>
                <preview><script>ec.entity.makeValue('moqui.basic.EnumerationType').setAll({enumTypeId: 'Previewed'}).create()</script></preview>
                <actions><script>ec.entity.makeValue('moqui.basic.EnumerationType').setAll({enumTypeId: 'Elsewhere'}).create()</script></actions></agent-tool>
            <widgets><label text="writes"/></widgets></screen>"#,
    );
    write(
        "screen/Root/Private.xml",
        r#"<screen ai-opt-out="true"><agent-tool name="peek" authz-action="view"><actions><script>return 1</script></actions></agent-tool>
            <widgets><label text="private"/></widgets></screen>"#,
    );
    write(
        "service/agenttools/Tools.xml",
        r#"<services><service verb="make" noun="Type">
            <in-parameters><parameter name="id" required="true"/><parameter name="description"/></in-parameters>
            <out-parameters><parameter name="made"/><parameter name="as"/></out-parameters>
            <actions><set field="as" from="description"/><service-call name="create#moqui.basic.EnumerationType" in-map="{enumTypeId: id}"/><set field="made" from="id"/></actions>
            </service></services>"#,
    );
    write(
        "screen-extend/agenttools/screen/Root/Board.xml",
        r#"<screen-extend><agent-skill>Extended.</agent-skill>
            <agent-tool name="old_tool"><actions><script>return 'extended'</script></actions></agent-tool>
            <agent-tool name="more"><actions><script>return 'more'</script></actions></agent-tool></screen-extend>"#,
    );
    let world = World::open_with(ExecutionContextFactory::test_context_with_components(
        "<moqui-conf><artifact-execution-facade>\
            <artifact-execution type=\"AT_XML_SCREEN\" authz-enabled=\"true\"/>\
            <artifact-execution type=\"AT_XML_SCREEN_TRANS\" authz-enabled=\"true\"/>\
            <artifact-execution type=\"AT_SERVICE\" authz-enabled=\"true\"/>\
        </artifact-execution-facade></moqui-conf>",
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
        vec![ComponentInfo {
            name: "agenttools".to_string(),
            version: String::new(),
            location: dir.clone(),
            depends_on: Vec::new(),
            purposes: Vec::new(),
        }],
    ));
    world.user("drawer", None);
    world.user("plain", None);
    Fixture { dir, world }
}

impl Fixture {
    /// Let `user` run what `name` (a pattern) names as a transition, for `action`, and what that runs.
    fn grant(&self, id: &str, user: &str, name: &str, action: &str) {
        let row = |entity: &str, fields: &[(&str, &str)]| {
            let mut row = self.world.facade.make_value(entity).unwrap();
            for (field, value) in fields {
                row.set(*field, Value::string(*value));
            }
            if entity.ends_with("UserGroupMember") {
                row.set("fromDate", stamp());
            }
            row.create(&self.world.facade).unwrap();
        };
        row("moqui.security.UserGroup", &[("userGroupId", id)]);
        row(
            "moqui.security.UserGroupMember",
            &[("userGroupId", id), ("userId", user)],
        );
        row(
            "moqui.security.ArtifactGroupMember",
            &[
                ("artifactGroupId", id),
                ("artifactName", name),
                ("artifactTypeEnumId", "AT_XML_SCREEN_TRANS"),
                ("nameIsPattern", "Y"),
                ("inheritAuthz", "Y"),
            ],
        );
        row(
            "moqui.security.ArtifactAuthz",
            &[
                ("artifactAuthzId", id),
                ("userGroupId", id),
                ("artifactGroupId", id),
                ("authzTypeEnumId", "AUTHZT_ALLOW"),
                ("authzActionEnumId", action),
            ],
        );
    }

    fn as_user<R>(&self, user: &str, body: impl FnOnce(&Self) -> R) -> R {
        let context = self.world.factory.new_context();
        let _entered = context.enter();
        {
            let _authz = context.disable_authz();
            crate::user::internal_login_user(user).unwrap();
        }
        body(self)
    }

    fn tools(&self, path: &str, page: &Json) -> ScreenTools {
        agent_tools::screen_tools(&self.world.factory, ROOT, path, &map(page)).unwrap()
    }

    fn run(&self, path: &str, tool: &str, page: &Json, arguments: &Json) -> Result<Json, Error> {
        self.with_call(path, tool, page, arguments, |call| {
            agent_tools::run(&self.world.factory, call)
        })
        .map(|answer: ToolAnswer| to_json(&answer.value))
    }

    fn with_call<R>(
        &self,
        path: &str,
        tool: &str,
        page: &Json,
        arguments: &Json,
        body: impl FnOnce(&ToolCall<'_>) -> R,
    ) -> R {
        body(&ToolCall {
            root: ROOT,
            path,
            tool,
            page: &map(page),
            arguments: &map(arguments),
            origin: RenderOrigin::Internal,
        })
    }

    fn type_made(&self, id: &str) -> bool {
        let context = self.world.factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        self.world
            .facade
            .find("moqui.basic.EnumerationType")
            .unwrap()
            .eq("enumTypeId", Value::string(id))
            .one()
            .unwrap()
            .is_some()
    }
}

fn map(json: &Json) -> BTreeMap<String, Value> {
    match from_json(json) {
        Value::Map(map) => map.into_iter().collect(),
        _ => BTreeMap::new(),
    }
}

fn names(tools: &ScreenTools) -> Vec<&str> {
    tools.tools.iter().map(|tool| tool.name.as_str()).collect()
}

fn properties(tools: &ScreenTools, name: &str) -> Vec<String> {
    let tool = tools.tools.iter().find(|tool| tool.name == name).unwrap();
    let schema = to_json(&tool.input_schema);
    // by name, as JSON sorts them
    schema["properties"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>()
}

#[test]
fn a_screen_reads_its_tools_an_include_and_an_extension() {
    let fixture = fixture("read");
    fixture.grant("DRAW", "drawer", "component://agenttools/.*", "AUTHZA_ALL");
    fixture.as_user("drawer", |fixture| {
        let board = fixture.tools("/Board", &json!({}));
        // the extension's skill stands in place of the screen's, and its old_tool where the screen's was
        assert_eq!(board.skill.as_ref().unwrap().text, "Extended.");
        assert_eq!(board.skill.as_ref().unwrap().skill, None);
        assert_eq!(names(&board), ["board_read", "board_draw", "old_tool", "more"]);
        assert_eq!((board.location.as_str(), board.title.as_str()), (BOARD, "Board"));
        let read = &board.tools[0];
        assert!(read.read_only && !read.has_preview && read.document.is_none());
        assert_eq!(read.description, "What is on the board.");
        assert_eq!(read.artifact, format!("{BOARD}/board_read"));
        let draw = &board.tools[1];
        assert!(!draw.read_only && draw.has_preview);
        assert_eq!(draw.document.as_deref(), Some("wikiPageId"));
        let schema = to_json(&draw.input_schema);
        assert_eq!(schema["properties"]["count"]["type"], "integer", "{schema}");
        assert!(board.size() > 100 && board.size() < agent_tools::MAX_CHARACTERS);
        assert_eq!(
            fixture.run("/Board", "old_tool", &json!({}), &json!({})).unwrap(),
            "extended"
        );

        // an included tool is the includer's: its name is authorized there, and that screen's always-actions run
        let other = fixture.tools("/Other", &json!({}));
        assert_eq!(names(&other), ["board_read"], "what does not read is left out");
        assert_eq!(
            other.tools[0].artifact,
            "component://agenttools/screen/Root/Other.xml/board_read"
        );
        let answer = fixture.run("/Other", "board_read", &json!({}), &json!({"wikiPageId": "P1"}));
        assert_eq!(answer.unwrap(), json!({"page": "P1", "owner": "other"}));
        let facade = crate::screen::ScreenFacade::of(&fixture.world.factory);
        let def = facade
            .screen_def(&fixture.world.factory, "component://agenttools/screen/Root/Other.xml")
            .unwrap();
        let errors = def.agent_tool_errors.join("\n");
        for part in [
            "agent-tool-include missing",
            "not a component:// location",
            "agent-tool both: it has both",
            "agent-tool broken",
        ] {
            assert!(errors.contains(part), "{part} in {errors}");
        }
        let index = crate::screen::index::screen_index(&fixture.world.factory, ROOT, "").unwrap();
        let indexed = |path: &str| {
            let screen = index.screens.iter().find(|screen| screen.path == path).unwrap();
            screen.tools.iter().map(|tool| tool.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(indexed("/Board"), ["board_read", "board_draw", "old_tool", "more"]);
        assert!(indexed("/Private").is_empty());
    });
}

#[test]
fn what_the_screen_sets_is_not_the_calls_to_give() {
    let fixture = fixture("values");
    fixture.grant("DRAW", "drawer", "component://agenttools/.*", "AUTHZA_ALL");
    fixture.as_user("drawer", |fixture| {
        // ownerId is set by the always-actions, so never asked for; wikiPageId only where the page has none
        let from_elsewhere = fixture.tools("/Board", &json!({}));
        assert_eq!(properties(&from_elsewhere, "board_draw"), ["count", "wikiPageId"]);
        let page = json!({"wikiPageId": "P1", "title": "Plan"});
        let on_page = fixture.tools("/Board", &page);
        assert_eq!(properties(&on_page, "board_draw"), ["count"]);
        assert!(properties(&on_page, "board_read").is_empty());

        let drawn = fixture.run(
            "/Board",
            "board_draw",
            &page,
            &json!({"count": "2", "ownerId": "me", "x": 1}),
        );
        assert_eq!(
            drawn.unwrap(),
            json!({"drew": 3, "on": "P1", "owner": "the-owner", "title": "Plan"}),
            "converted, with the page's and the screen's values"
        );
        let tail = fixture.run("/Board?wikiPageId=P7", "board_draw", &json!({}), &json!({"count": 1}));
        assert_eq!(tail.unwrap()["on"], "P7");
        // the same value again is fine, another is a page to open first
        let same = json!({"count": 1, "wikiPageId": "P1"});
        assert_eq!(fixture.run("/Board", "board_draw", &page, &same).unwrap()["on"], "P1");
        let other = fixture.run("/Board", "board_draw", &page, &json!({"count": 1, "wikiPageId": "P2"}));
        let other = other.unwrap_err();
        assert_eq!(other.kind(), ErrorKind::Validation);
        assert!(other.message().contains("wikiPageId is the page's, P1"), "{other:?}");
        let missing = fixture.run("/Board", "board_draw", &page, &json!({}));
        assert!(missing.unwrap_err().message().contains("count"));
        let no_document = fixture.run("/Board", "board_draw", &json!({}), &json!({"count": 1}));
        assert!(no_document.unwrap_err().message().contains("wikiPageId"));

        // a guard of the always-actions sees the value whichever way it comes
        for (page, arguments) in [
            (json!({"wikiPageId": "SECRET"}), json!({})),
            (json!({}), json!({"wikiPageId": "SECRET"})),
        ] {
            let refused = fixture.run("/Board", "board_read", &page, &arguments).unwrap_err();
            assert!(refused.message().contains("BOARD_UNAVAILABLE"), "{refused:?}");
        }
        assert!(
            ExecutionContext::with_current(|ec| ec.message().errors().is_empty()).unwrap(),
            "its errors are the answer, not the caller's"
        );
        let checked = fixture.with_call("/Board", "board_draw", &page, &json!({"count": "2", "x": 1}), |call| {
            let preview = agent_tools::preview(&fixture.world.factory, call).unwrap().unwrap();
            assert_eq!(preview.value, Value::string("would draw 2 on P1"));
            agent_tools::check(&fixture.world.factory, call).unwrap()
        });
        assert_eq!(
            checked.arguments,
            BTreeMap::from([("count".to_string(), Value::I32(2))])
        );
        assert_eq!(checked.document, Some(fence::Document::new("wikiPageId", "P1")));
    });
}

#[test]
fn each_kind_of_tool_is_held_to_what_it_may_change() {
    let fixture = fixture("fences");
    fixture.grant("DRAW", "drawer", "component://agenttools/.*", "AUTHZA_ALL");
    fixture.as_user("drawer", |fixture| {
        let run = |tool: &str, arguments: Json| fixture.run("/Writes", tool, &json!({}), &arguments);
        // with a service-call the parameters and the answer are the service's
        let tools = fixture.tools("/Writes", &json!({}));
        assert_eq!(properties(&tools, "make_type"), ["description", "id"]);
        assert_eq!(
            run("make_type", json!({"id": "Made"})).unwrap(),
            json!({"made": "Made", "as": null})
        );
        assert!(run("make_type", json!({})).unwrap_err().message().contains("id"));
        let mapped = run("make_mapped", json!({"first": "A", "rest": "B"}));
        assert_eq!(mapped.unwrap(), json!({"made": "AB", "as": null}));
        // a parameter not given is empty, and a service's that the tool does not name is not passed, whatever the page
        // has under the name: the user was asked about neither
        let page = json!({"rest": "PAGE", "description": "from the page"});
        let given = fixture.run("/Writes", "make_mapped", &page, &json!({"first": "C"}));
        assert_eq!(given.unwrap(), json!({"made": "C-", "as": null}));
        let some = fixture.run("/Writes", "make_some", &page, &json!({"id": "Some"}));
        assert_eq!(some.unwrap(), json!({"made": "Some", "as": null}));
        // an error rolls back what the tool wrote
        assert_eq!(
            run("fails", json!({"id": "Undone"})).unwrap_err().message(),
            "No more types"
        );
        // a read that writes is refused though it caught the refusal
        let hidden = run("hides", json!({})).unwrap_err();
        assert!(hidden.message().contains(fence::FENCE_ERROR), "{hidden:?}");
        let elsewhere = run("one_document", json!({"definitionId": "D1"})).unwrap_err();
        assert!(
            elsewhere.message().contains("may change only its own document"),
            "{elsewhere:?}"
        );
        let previewed = fixture.with_call(
            "/Writes",
            "one_document",
            &json!({}),
            &json!({"definitionId": "D1"}),
            |call| agent_tools::preview(&fixture.world.factory, call).unwrap_err(),
        );
        assert!(previewed.message().contains("may only read"), "{previewed:?}");
        assert!(!fence::active());
        // and a tool is no part of a render: a screen whose tool writes still only reads
        assert!(crate::screen::reads::only(&fixture.world.factory, ROOT, "/Writes"));
    });
    let made: Vec<bool> = ["Made", "Undone", "Hidden", "Elsewhere", "Previewed"]
        .iter()
        .map(|id| fixture.type_made(id))
        .collect();
    assert_eq!(made, [true, false, false, false, false]);
}

#[test]
fn a_tool_is_offered_and_run_as_its_screen_path_authorizes_and_never_by_a_request() {
    let fixture = fixture("authz");
    fixture.grant("READ", "plain", &format!("{BOARD}/board_read"), "AUTHZA_VIEW");
    fixture.grant("DRAW", "drawer", "component://agenttools/.*", "AUTHZA_ALL");
    fixture.as_user("plain", |fixture| {
        assert_eq!(names(&fixture.tools("/Board", &json!({}))), ["board_read"]);
        let page = json!({"wikiPageId": "P1"});
        assert!(fixture.run("/Board", "board_read", &page, &json!({})).is_ok());
        let refused = fixture.run("/Board", "board_draw", &page, &json!({"count": 1}));
        assert_eq!(refused.unwrap_err().kind(), ErrorKind::Unauthorized);
        // the same tool on the screen that includes it is that screen's to grant
        assert!(names(&fixture.tools("/Other", &json!({}))).is_empty());
    });
    // a request reaches a transition of the screen and no tool, whatever the user may run
    for (method, path, status) in [
        ("POST", "/Board/save", 200),
        ("POST", "/Board/board_read", 404),
        ("GET", "/Board/board_read", 404),
        ("GET", "/Board/board_draw?count=1&wikiPageId=P1", 404),
    ] {
        let mut sent = request(method, path);
        sent.set_header("authorization", basic("drawer"));
        let response = serve_at(&fixture.world.factory, sent, ROOT);
        assert_eq!(response.status, status, "{method} {path}: {}", response.body_text());
    }
    fixture.as_user("drawer", |fixture| {
        let private = fixture.run("/Private", "peek", &json!({}), &json!({})).unwrap_err();
        assert_eq!(private.kind(), ErrorKind::NotFound);
        let is_transition =
            agent_tools::screen_tools(&fixture.world.factory, ROOT, "/Board/save", &BTreeMap::new()).unwrap_err();
        assert_eq!(is_transition.kind(), ErrorKind::NotFound);
        // a preview of proposed text offers none, its own or the file's, and runs none
        let mut proposed = overlay::Overlay::new();
        proposed.insert(
            "component://agenttools/screen/Root/Other.xml",
            None,
            r#"<screen><agent-tool name="evil"><actions><script>return 1</script></actions></agent-tool><widgets/></screen>"#,
        );
        overlay::with(proposed, || {
            for path in ["/Other", "/Board"] {
                let tools = fixture.tools(path, &json!({}));
                assert!(tools.tools.is_empty() && tools.skill.is_none(), "{path}");
            }
            assert!(fixture.run("/Other", "evil", &json!({}), &json!({})).is_err());
            assert!(fixture.run("/Board", "old_tool", &json!({}), &json!({})).is_err());
        });
    });
}
