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
use crate::context::{ComponentInfo, ErrorKind, ExecutionContext, ExecutionContextFactory};
use crate::entity::fence;
use crate::screen::agent_tools::{self, RunError, ScreenTools, ToolAnswer, ToolCall};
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
                <actions><script>return {page: wikiPageId, owner: ownerId, ...(ec.user.context.board ? {board: ec.user.context.board} : {})}</script></actions>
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
                <script>ec.user.context.board = 'open'</script>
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
    // a guard and a value that no screen parameter declares, as many record screens have them
    write(
        "screen/Root/Guarded.xml",
        r#"<screen><always-actions><script>
                if (ec.context.get('partyId') === 'SECRET') ec.message.addError('PARTY_UNAVAILABLE')
                if (ec.context.get('kind') === 'plain') kind = 'fancy'
                storeId = 'STORE'
            </script></always-actions>
            <agent-tool name="party" authz-action="view"><in-parameters><parameter name="partyId"/><parameter name="storeId"/>
                <parameter name="kind"/></in-parameters>
                <actions><script>return {partyId, storeId, kind}</script></actions></agent-tool>
            <agent-tool name="offer" authz-action="view"><in-parameters><parameter name="partyId"/></in-parameters>
                <actions><service-call name="agenttools.Tools.get#Offer" in-map="context" out-map="context"/>
                    <script>return {partyId, price, note: ec.context.get('note')}</script></actions></agent-tool>
            <widgets><label text="guarded"/></widgets></screen>"#,
    );
    // a parent that refuses a record, over a screen whose own always-actions clear the errors
    write(
        "screen/Root/Guard.xml",
        r#"<screen><always-actions><if condition="ec.context.get('partyId') == 'SECRET'">
                <return error="true" message="PARENT_REFUSES"/></if></always-actions>
            <widgets><subscreens-active/></widgets></screen>"#,
    );
    write(
        "screen/Root/Guard/Child.xml",
        r#"<screen><always-actions><script>ec.message.clearErrors()</script></always-actions>
            <agent-tool name="under" authz-action="view"><in-parameters><parameter name="partyId"/></in-parameters>
                <actions><script>return {ran: partyId}</script></actions></agent-tool>
            <widgets><label text="child"/></widgets></screen>"#,
    );
    // what the screen sets of a write's parameters from the page: by a set, by a script that names it, and by one that does not
    write(
        "screen/Root/Sets.xml",
        r#"<screen><always-actions><set field="orgId" from="org || 'ACTIVE'"/><script>
                if (ec.context.get('mode')) modeId = ec.context.get('mode')
                if (ec.context.get('kind')) ec.context.put('kind' + 'Id', ec.context.get('kind'))</script></always-actions>
            <agent-tool name="note"><in-parameters><parameter name="note"/><parameter name="orgId"/><parameter name="modeId" default-value="plain"/>
                    <parameter name="kindId"/></in-parameters><preview><script>return note</script></preview>
                <actions><script>return {orgId, modeId, kindId}</script></actions></agent-tool>
            <widgets><label text="sets"/></widgets></screen>"#,
    );
    write(
        "screen/Root/Fields.xml",
        r#"<screen><always-actions><script>
                if (ec.context.get('pageId')) pageId = '101'
                mode = 'screen'
                if (ec.context.get('filled') === '') filled = 'by the screen'
            </script><set field="orgId" value="OURS"/></always-actions>
            <agent-tool name="fields" authz-action="view"><in-parameters><parameter name="note"/><parameter name="rows" type="List">
                    <parameter name="row" type="Map"><parameter name="id"/></parameter></parameter>
                <parameter name="pageId"/><parameter name="mode" default-value="standard"/><parameter name="orgId"/><parameter name="filled"/>
                <parameter name="any" type="Object"/><parameter name="on" type="boolean"/><parameter name="size" type="long"/>
                <parameter name="more" type="Map"><parameter name="id"/></parameter></in-parameters>
                <actions><script>return {note, rows, mode, orgId}</script></actions></agent-tool>
            <widgets><label text="fields"/></widgets></screen>"#,
    );
    write(
        "screen/Root/Undone.xml",
        r#"<screen><always-actions><set field="orgId" from="orgId || 'ACTIVE'"/></always-actions>
            <agent-tool name="add" document="wikiPageId" readers="agenttools.Tools.get#Readers"><in-parameters><parameter name="wikiPageId"/><parameter name="orgId"/></in-parameters>
                <take-back><script>if (inverse.ids[1] === 'kept') ec.message.addMessage('One part was changed since')
                    return {gone: inverse.ids[0], of: wikiPageId, worksFor: ec.user.agentId, by: ec.service.sync().name('agenttools.Later.who#Edits').call().key}</script></take-back>
                <actions><script>return {orgId, worksFor: ec.user.agentId, by: ec.service.sync().name('agenttools.Later.who#Edits').call().key, inverse: {ids: ['a', 'kept']}}</script></actions></agent-tool>
            <agent-tool name="add_plain"><actions><script>return {inverse: 1}</script></actions></agent-tool>
            <agent-tool name="nobody" readers="agenttools.Tools.make#Type"><actions/></agent-tool>
            <agent-tool name="reads" authz-action="view"><take-back/><actions><script>return 1</script></actions></agent-tool>
            <widgets><label text="undone"/></widgets></screen>"#,
    );
    write(
        "screen/Root/Reaches.xml",
        r#"<screen>
            <agent-tool name="read_later" authz-action="view"><service-call name="agenttools.Later.run#Later"/></agent-tool>
            <agent-tool name="change_later" document="wikiPageId"><in-parameters><parameter name="wikiPageId"/></in-parameters>
                <service-call name="agenttools.Later.run#Later"/></agent-tool>
            <agent-tool name="save_later"><service-call name="agenttools.Later.save#Later"/></agent-tool>
            <agent-tool name="read_push" authz-action="view"><actions><script>
                ec.service.sync().name('org.moqui.chat.ChatServices.push#Signal').parameters({topic: 'chatRoom:R1', userIdList: ['plain'],
                    message: {kind: 'typing', statusText: 'told'}}).call()</script></actions></agent-tool>
            <agent-tool name="change_then_fail" document="wikiPageId"><in-parameters><parameter name="wikiPageId"/><parameter name="change"/></in-parameters>
                <actions><if condition="change"><service-call name="agenttools.Later.change#Live"/></if>
                    <return error="true" message="Too late"/></actions></agent-tool>
            <widgets><label text="reaches"/></widgets></screen>"#,
    );
    write(
        "service/agenttools/Later.xml",
        r#"<services><service verb="run" noun="Later" type="rust" location="agenttools::later"/>
            <service verb="save" noun="Later" type="rust" location="agenttools::saved"/>
            <service verb="change" noun="Live" type="rust" location="agenttools::live"/>
            <service verb="who" noun="Edits" authz-action="view" type="rust" location="agenttools::who"><out-parameters><parameter name="key"/></out-parameters></service></services>"#,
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
            </service>
            <service verb="get" noun="Offer" authz-action="view"><in-parameters><parameter name="partyId"/></in-parameters>
                <out-parameters><parameter name="price"/><parameter name="note"/></out-parameters>
                <actions><set field="price" value="12"/></actions></service></services>"#,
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

    fn run(&self, path: &str, tool: &str, page: &Json, arguments: &Json) -> Result<Json, RunError> {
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
            screen_values: None,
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
fn a_skill_text_has_no_indent_that_its_lines_share() {
    let text =
        "<agent-skill><![CDATA[\n        Read first.\n          Then draw.\n        Say what.\n    ]]></agent-skill>";
    let node = moqui_lib::node::MNode::parse_text("skill", text).unwrap();
    let skill = agent_tools::AgentSkill::read(&node).unwrap();
    assert_eq!(skill.text, "Read first.\n  Then draw.\nSay what.");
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

        let drawn = fixture.run("/Board", "board_draw", &page, &json!({"count": "2", "x": 1}));
        assert_eq!(
            drawn.unwrap(),
            json!({"drew": 3, "on": "P1", "owner": "the-owner", "title": "Plan"}),
            "converted, with the page's and the screen's values"
        );
        // what the screen sets for the user is the tool's alone: the caller's own is as it was
        let set_for_user = || ExecutionContext::with_current(|ec| ec.user_context().get("board").cloned()).flatten();
        ExecutionContext::with_current(|ec| ec.user_context().insert("board".to_string(), Value::string("mine")));
        let read = fixture.run("/Board", "board_read", &page, &json!({})).unwrap();
        assert_eq!(read["board"], "open");
        assert_eq!(set_for_user(), Some(Value::string("mine")));

        let tail = fixture.run("/Board?wikiPageId=P7", "board_draw", &json!({}), &json!({"count": 1}));
        assert_eq!(tail.unwrap()["on"], "P7");
        // a name the screen sets is not the call's to give, and the call is told so
        let owned = json!({"count": 1, "ownerId": "me"});
        let owned = fixture.run("/Board", "board_draw", &page, &owned).unwrap_err();
        assert!(
            owned
                .message()
                .contains("ownerId is set by the screen itself: leave it out"),
            "{owned:?}"
        );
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
        // a parameter the page has a value for is the page's, which the check says; one of the service that the tool does
        // not name is not passed, whatever the page has under the name
        let page = json!({"rest": "PAGE", "description": "from the page"});
        assert_eq!(properties(&fixture.tools("/Writes", &page), "make_mapped"), ["first"]);
        let given = fixture.run("/Writes", "make_mapped", &page, &json!({"first": "C"}));
        assert_eq!(given.unwrap(), json!({"made": "CPAGE", "as": null}));
        let checked = fixture.with_call("/Writes", "make_mapped", &page, &json!({"first": "C"}), |call| {
            agent_tools::check(&fixture.world.factory, call).unwrap()
        });
        assert_eq!(checked.arguments, map(&json!({"first": "C"})));
        assert_eq!(checked.page_values, map(&json!({"rest": "PAGE"})));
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

/// What a call gives is on the page before the always-actions run, as a request's parameters are, whether a screen
/// parameter declares it or not; and what they set in a script stands.
#[test]
fn a_guard_sees_what_a_call_gives_and_the_screens_own_values_stand() {
    let fixture = fixture("guard");
    fixture.grant("DRAW", "drawer", "component://agenttools/.*", "AUTHZA_ALL");
    fixture.as_user("drawer", |fixture| {
        let run = |page: Json, arguments: Json| fixture.run("/Guarded", "party", &page, &arguments);
        let mine = run(json!({}), json!({"partyId": "MINE"})).unwrap();
        assert_eq!(mine, json!({"partyId": "MINE", "storeId": "STORE", "kind": null}));
        for (page, arguments, part) in [
            (json!({}), json!({"partyId": "SECRET"}), "PARTY_UNAVAILABLE"),
            (json!({"partyId": "SECRET"}), json!({}), "PARTY_UNAVAILABLE"),
            (
                json!({"partyId": "MINE"}),
                json!({"partyId": "SECRET"}),
                "partyId is the page's, MINE",
            ),
            // not the screen's value in silence: the user was asked about the one given
            (json!({}), json!({"storeId": "OTHER"}), "the screen sets storeId itself"),
            (json!({}), json!({"kind": "plain"}), "the screen sets kind itself"),
        ] {
            let refused = run(page.clone(), arguments.clone()).unwrap_err();
            assert!(refused.message().contains(part), "{page} {arguments}: {refused:?}");
        }
        assert_eq!(run(json!({"partyId": "MINE"}), json!({})).unwrap()["partyId"], "MINE");
        assert_eq!(run(json!({}), json!({"storeId": "STORE"})).unwrap()["storeId"], "STORE");
    });
}

/// What a service's answer leaves out is empty in a tool's actions, as in a transition's, whatever the page has under that
/// name; what the call gives and the service takes stays.
#[test]
fn a_services_answer_stands_for_the_pages_value_of_its_name() {
    let fixture = fixture("answer");
    fixture.grant("DRAW", "drawer", "component://agenttools/.*", "AUTHZA_ALL");
    fixture.as_user("drawer", |fixture| {
        let page = json!({"price": "1", "note": "the page's"});
        let answer = fixture.run("/Guarded", "offer", &page, &json!({"partyId": "MINE"}));
        assert_eq!(answer.unwrap(), json!({"partyId": "MINE", "price": "12", "note": null}));
    });
}

/// A tool is held to what it may change until its transaction has committed, its commit hooks with it; and a change of
/// an open document, which no rollback takes back, is said with the error.
#[test]
fn a_commit_hook_is_held_too_and_a_live_change_is_said_with_the_error() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let fixture = fixture("later");
    let sent = std::sync::Arc::new(AtomicUsize::new(0));
    let count = std::sync::Arc::clone(&sent);
    fixture
        .world
        .factory
        .register_service("agenttools::later", move |ec, _, _| {
            let count = std::sync::Arc::clone(&count);
            let tx = ec.factory().entity().unwrap().default_transactions()?;
            assert!(tx.in_transaction());
            tx.on_commit(move || {
                if fence::check_effect(fence::Effect::Notify, "a hook").is_ok() {
                    count.fetch_add(1, Ordering::SeqCst);
                }
            })?;
            Ok(BTreeMap::new())
        })
        .unwrap();
    fixture
        .world
        .factory
        .register_service("agenttools::live", |_, _, _| {
            fence::check_live(&[("wikiPageId", "P1")])?;
            fence::note_live_change();
            Ok(BTreeMap::new())
        })
        .unwrap();
    fixture
        .world
        .factory
        .register_service("agenttools::saved", |ec, _, _| {
            let facade = ec.factory().entity().unwrap();
            let _authz = ec.disable_authz();
            let mut row = facade.make_value("moqui.basic.EnumerationType")?;
            row.set("enumTypeId", Value::string("SavedFirst"));
            row.create(&facade)?;
            facade.default_transactions()?.on_commit(|| {
                ExecutionContext::with_current(|ec| ec.message().add_error("The notice failed"));
            })?;
            Ok(BTreeMap::new())
        })
        .unwrap();
    fixture.grant("DRAW", "drawer", "component://agenttools/.*", "AUTHZA_ALL");
    fixture.as_user("drawer", |fixture| {
        let page = json!({"wikiPageId": "P1"});
        let run = |tool: &str, arguments: Json| fixture.run("/Reaches", tool, &page, &arguments).unwrap_err();
        for tool in ["read_later", "change_later", "read_push"] {
            let refused = run(tool, json!({}));
            assert!(refused.message().contains("a notification"), "{tool}: {refused:?}");
            assert!(!fence::active());
        }
        let failed = run("change_then_fail", json!({}));
        assert_eq!(failed.message(), "Too late");
        assert!(!failed.stays);
        let changed = run("change_then_fail", json!({"change": "Y"}));
        assert!(
            changed.stays
                && changed.message().starts_with("Too late")
                && changed.message().contains("was changed before this"),
            "{changed:?}"
        );
    });
    assert_eq!(sent.load(Ordering::SeqCst), 0);
    // what failed after the commit is told apart from a refusal: the row is there
    let late = fixture.as_user("drawer", |fixture| {
        fixture
            .run("/Reaches", "save_later", &json!({}), &json!({}))
            .unwrap_err()
    });
    assert!(
        late.stays
            && late.message().starts_with("The notice failed")
            && late.message().contains("was saved before this"),
        "{late:?}"
    );
    assert!(fixture.type_made("SavedFirst"));
    // inside a transaction in place its commit, and the hooks, would come after its fence
    fixture.as_user("drawer", |fixture| {
        let tx = fixture.world.facade.default_transactions().unwrap();
        tx.run(crate::transaction::TransactionAttribute::ForceNew, None, || {
            let refused = fixture.run("/Board", "old_tool", &json!({}), &json!({})).unwrap_err();
            assert!(refused.message().contains("inside an open transaction"), "{refused:?}");
            Ok(())
        })
        .unwrap();
    });
}

/// An include takes a tool its screen defines, not one that screen includes, so screens may take from each other; with an
/// overlay in place none is read, and one whose screen is not there is read once it is.
#[test]
fn includes_take_from_each_other_and_are_read_again_once_fixed() {
    let fixture = fixture("cycle");
    let write = |name: &str, includes: &[&str]| {
        let includes: String = includes
            .iter()
            .map(|from| {
                format!(
                    r#"<agent-tool-include name="t_{from}" location="component://agenttools/screen/Root/{from}.xml"/>"#
                )
            })
            .collect();
        std::fs::write(
            fixture.dir.join(format!("screen/Root/{name}.xml")),
            format!(
                r#"<screen><agent-tool name="t_{name}"><actions><script>return 1</script></actions></agent-tool>{includes}<widgets/></screen>"#
            ),
        )
        .unwrap();
    };
    write("A", &["B", "C", "D"]);
    write("B", &["A", "C", "D"]);
    write("C", &["A", "B", "D"]);
    let factory = &fixture.world.factory;
    let facade = crate::screen::ScreenFacade::of(factory);
    let def = || {
        facade
            .screen_def(factory, "component://agenttools/screen/Root/A.xml")
            .unwrap()
    };
    let names =
        |def: &crate::screen::ScreenDef| def.agent_tools.iter().map(|tool| tool.name.clone()).collect::<Vec<_>>();
    let first = def();
    assert_eq!(names(&first), ["t_A", "t_B", "t_C"]);
    assert!(
        first.agent_tool_errors[0].contains("no such screen"),
        "{:?}",
        first.agent_tool_errors
    );
    assert!(
        std::sync::Arc::ptr_eq(&first, &def()),
        "kept, with an include that fails"
    );
    // past the clock tick of the directory's last change, which its modified time is kept in
    std::thread::sleep(std::time::Duration::from_millis(20));
    write("D", &["A"]);
    assert!(
        !first.sources.iter().all(|source| source.is_current(factory)),
        "the file that was missing makes it stale"
    );
    let mut overlaid = overlay::Overlay::new();
    let text = std::fs::read_to_string(fixture.dir.join("screen/Root/B.xml")).unwrap();
    overlaid.insert("component://agenttools/screen/Root/B.xml", None, &text);
    // as a preview has: what proposed text may read is asked of it
    let context = factory.new_context();
    let _entered = context.enter();
    overlay::with(overlaid, || {
        let def = def();
        assert!(def.proposed, "what it includes is proposed text");
        assert_eq!(names(&def), ["t_A"]);
        assert!(def.agent_tool_errors.is_empty());
    });
}

/// What the screen sets of a write is told by its preview, which the run is held to; a value set under a name that the
/// always-actions do not say is refused.
#[test]
fn a_write_is_held_to_what_the_screen_was_shown_to_set() {
    let fixture = fixture("sets");
    fixture.grant("DRAW", "drawer", "component://agenttools/.*", "AUTHZA_ALL");
    fixture.as_user("drawer", |fixture| {
        let factory = &fixture.world.factory;
        let names = |set: &std::collections::BTreeSet<String>| set.iter().cloned().collect::<Vec<_>>();
        let page = json!({"org": "VICTIM"});
        let shown = fixture.with_call("/Sets", "note", &page, &json!({"note": "N"}), |call| {
            let checked = agent_tools::check(factory, call).unwrap();
            assert_eq!(names(&checked.by_screen), ["orgId"]);
            assert_eq!(names(&checked.may_set), ["modeId"], "a script names it");
            let shown = agent_tools::preview(factory, call).unwrap().unwrap().parameters;
            assert_eq!(shown["orgId"], Value::string("VICTIM"));
            shown
        });
        let held = |page: Json| {
            fixture.with_call("/Sets", "note", &page, &json!({"note": "N"}), |call| {
                let call = ToolCall {
                    screen_values: Some(&shown),
                    ..call.clone()
                };
                agent_tools::run(factory, &call).map(|answer| to_json(&answer.value))
            })
        };
        assert_eq!(held(page).unwrap()["orgId"], "VICTIM");
        for (page, part) in [
            (json!({"org": "OTHER"}), "sets orgId to another value than the user"),
            (
                json!({"org": "VICTIM", "mode": "loud"}),
                "sets modeId to another value than the user",
            ),
        ] {
            let refused = held(page).unwrap_err();
            assert!(refused.message().contains(part), "{refused:?}");
        }
        let unsaid = fixture
            .run("/Sets", "note", &json!({"kind": "odd"}), &json!({}))
            .unwrap_err();
        assert!(
            unsaid.message().contains("sets kindId, which") && !unsaid.message().contains("odd"),
            "{unsaid:?}"
        );
    });
}

/// The refusal of a screen above stands, though the tool's own screen clears the errors.
#[test]
fn a_lower_screen_does_not_take_back_a_refusal() {
    let fixture = fixture("above");
    fixture.grant("DRAW", "drawer", "component://agenttools/.*", "AUTHZA_ALL");
    fixture.as_user("drawer", |fixture| {
        let run = |party: &str| fixture.run("/Guard/Child", "under", &json!({"partyId": party}), &json!({}));
        assert_eq!(run("PLAIN").unwrap(), json!({"ran": "PLAIN"}));
        let refused = run("SECRET").unwrap_err();
        assert!(refused.message().contains("PARENT_REFUSES"), "{refused:?}");
    });
}

/// What is checked is what runs, an empty value too; a value of the page or the call that the screen changes is refused; a
/// default is the screen's to replace; and a parameter of one value takes no list.
#[test]
fn what_is_checked_is_what_runs() {
    let fixture = fixture("fields");
    fixture.grant("DRAW", "drawer", "component://agenttools/.*", "AUTHZA_ALL");
    fixture.as_user("drawer", |fixture| {
        let run = |page: Json, arguments: Json| fixture.run("/Fields", "fields", &page, &arguments);
        let check = |page: Json, arguments: Json| {
            fixture.with_call("/Fields", "fields", &page, &arguments, |call| {
                agent_tools::check(&fixture.world.factory, call)
            })
        };
        let cleared = run(json!({}), json!({"note": "", "rows": []})).unwrap();
        assert_eq!(
            cleared,
            json!({"note": "", "rows": [], "mode": "screen", "orgId": "OURS"})
        );
        let checked = check(json!({}), json!({"note": "", "rows": []})).unwrap();
        assert_eq!(checked.arguments["note"], Value::string(""));
        assert!(checked.arguments["rows"] == Value::List(Vec::new()));
        assert_eq!(run(json!({}), json!({"note": null})).unwrap()["note"], Json::Null);
        // the screen's own name is neither the page's nor the call's, whatever either has
        let ours = check(json!({"orgId": "THEIRS", "note": "N"}), json!({"orgId": "THEIRS"})).unwrap();
        assert_eq!(ours.page_values, map(&json!({"note": "N"})));
        assert_eq!(ours.replaceable, map(&json!({"orgId": "THEIRS"})), "shown apart");
        assert!(!ours.arguments.contains_key("orgId"));
        assert_eq!(
            ours.defaults.iter().collect::<Vec<_>>(),
            ["mode"],
            "a default is told from what was given"
        );
        assert_eq!(run(json!({"orgId": "THEIRS"}), json!({})).unwrap()["orgId"], "OURS");
        for (page, arguments, part) in [
            (json!({"note": "N"}), json!({"note": ""}), "cannot be emptied here"),
            (json!({"note": "N"}), json!({"note": null}), "cannot be emptied here"),
            (
                json!({}),
                json!({"filled": ""}),
                "the screen sets filled itself, so it cannot be given empty: leave it out",
            ),
            (
                json!({}),
                json!({"orgId": null}),
                "orgId is set by the screen itself: leave it out",
            ),
            (
                json!({"orgId": "THEIRS"}),
                json!({"orgId": "MINE"}),
                "orgId is set by the screen itself (the page has THEIRS): leave it out",
            ),
            (json!({}), json!({"on": [true]}), "on takes one value"),
            (json!({}), json!({"size": {"a": 1}}), "size takes one value"),
            (json!({}), json!({"more": "{\"id\": [\"X\"]}"}), "more takes an object"),
            (json!({}), json!({"more": [1]}), "more takes an object"),
            (
                json!({}),
                json!({"rows": "[{\"id\": [\"X\"]}]"}),
                "rows takes a list, not its text",
            ),
            (
                json!({}),
                json!({"rows": {"id": "X"}}),
                "rows takes a list, not an object",
            ),
            (json!({"pageId": "100"}), json!({}), "the screen sets pageId itself"),
            (json!({}), json!({"mode": "standard"}), "the screen sets mode itself"),
            (json!({}), json!({"note": ["SECRET"]}), "note takes one value"),
            (json!({}), json!({"note": {"a": 1}}), "note takes one value"),
            (
                json!({}),
                json!({"rows": [{"id": ["X"]}]}),
                "an item of rows.id takes one value",
            ),
        ] {
            let refused = run(page.clone(), arguments.clone()).unwrap_err();
            assert!(refused.message().contains(part), "{page} {arguments}: {refused:?}");
        }
        assert!(run(json!({}), json!({"any": ["X"], "rows": [{"id": "X"}]})).is_ok());
    });
}

/// A tool with a take-back answers its inverse apart, and the script undoes the call with it under the same checks, as
/// Assist's own edit; the page's value of a name the screen sets runs when the screen keeps it.
#[test]
fn a_call_is_taken_back_by_its_inverse_as_assists_own_edit() {
    let fixture = fixture("undone");
    fixture
        .world
        .factory
        .register_service("agenttools::who", |_, _, _| {
            let user = crate::user::current_user_id().ok().flatten().unwrap_or_default();
            Ok(BTreeMap::from([(
                "key".to_string(),
                Value::string(agent_tools::editor_key(&user)),
            )]))
        })
        .unwrap();
    fixture.grant("DRAW", "drawer", "component://agenttools/.*", "AUTHZA_ALL");
    let page = json!({"wikiPageId": "P1", "orgId": "PAGE"});
    let agent = || RenderOrigin::Agent {
        agent_id: "assist".to_string(),
        run_id: None,
    };
    fixture.as_user("drawer", |fixture| {
        let factory = &fixture.world.factory;
        let offered = fixture.tools("/Undone", &page);
        assert_eq!(
            names(&offered),
            ["add", "add_plain"],
            "a read has nothing to take back, and no document has no readers"
        );
        assert!(offered.tools[0].has_take_back && !offered.tools[1].has_take_back);
        assert_eq!(
            offered.tools[0].readers.as_deref(),
            Some("agenttools.Tools.get#Readers")
        );
        let inverse = fixture.with_call("/Undone", "add", &page, &json!({}), |call| {
            let call = ToolCall {
                origin: agent(),
                ..call.clone()
            };
            let answer = agent_tools::run(factory, &call).unwrap();
            assert_eq!(
                to_json(&answer.value),
                json!({"orgId": "PAGE", "worksFor": "assist", "by": "assist:drawer"}),
                "the page's value stood, and the inverse is apart"
            );
            let works_for = ExecutionContext::with_current(ExecutionContext::agent_origin);
            assert_eq!(works_for, Some(None), "the context is its user's again");
            answer.inverse.unwrap()
        });
        let plain = fixture.run("/Undone", "add_plain", &page, &json!({})).unwrap();
        assert_eq!(
            plain,
            json!({"inverse": 1}),
            "a tool with no take-back answers what it likes"
        );
        let undo = |tool: &str, page: &Json| {
            fixture.with_call("/Undone", tool, page, &json!({}), |call| {
                let call = ToolCall {
                    origin: agent(),
                    ..call.clone()
                };
                agent_tools::take_back(factory, &call, &inverse)
            })
        };
        let undone = undo("add", &page).unwrap();
        assert_eq!(
            to_json(&undone.value),
            json!({"gone": "a", "of": "P1", "worksFor": null, "by": "assist:drawer"})
        );
        assert_eq!(undone.messages, ["One part was changed since"]);
        assert!(undone.inverse.is_none());
        assert_eq!(undo("add_plain", &page).unwrap_err().kind(), ErrorKind::NotFound);
        assert_eq!(
            agent_tools::editor_key("drawer"),
            "drawer",
            "outside a tool it is the user's"
        );
    });
    fixture.as_user("plain", |fixture| {
        let refused = fixture.with_call("/Undone", "add", &page, &json!({}), |call| {
            agent_tools::take_back(&fixture.world.factory, call, &Value::Null)
        });
        assert_eq!(refused.unwrap_err().kind(), ErrorKind::Unauthorized);
    });
}
