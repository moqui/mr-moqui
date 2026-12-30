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
//! What an agent watches as a user without the permission to watch all data (docs/ai/Assist.md "Watching for changes"), on a
//! seeded server: a record by a screen that shows it to that user, the rows that come into a screen's list, and a page while
//! others type in it. The rest of the watch
//! tool is tested in `moqui_llm::agent_watch`.

#![cfg(all(feature = "embedded-postgres", feature = "axum", feature = "llm"))]

use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::object::{to_plain_string, Value};
use moqui_llm::provider::fake::{self, Reply, Step};
use moqui_llm::run::{start_run, wait_for, RunState, StartRequest};
use serde_json::{json, Value as Json};
use yrs::updates::encoder::Encode;

const ENDPOINT: &str = "agent-watch-fake";
const VIEWER: &str = "AGW_VIEWER";
const OTHER: &str = "EX_JOHN_DOE";
const EMAIL: &str = "moqui.basic.email.EmailMessage";
const PATH: &str = "/apps/agentwatch";
const WAIT: Duration = Duration::from_secs(30);

const DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.llm.LlmEndpoint llmEndpointId="agent-watch-fake" protocol="fake" description="Watch fake" isLocal="Y"/>
    <moqui.llm.LlmModel modelId="agent-watch" llmEndpointId="agent-watch-fake" providerModel="fake-1" tier="fast" contextWindow="32768"/>
    <moqui.llm.LlmFeatureBinding featureId="assist" modelId="agent-watch" reasoningLevel="none"/>
    <moqui.agent.AgentToolPolicy agentToolPolicyId="AGW_WATCH" agentId="assist" sequenceNum="901" toolPattern="watch"/>
    <moqui.security.UserAccount userId="AGW_VIEWER" username="agw.viewer" userFullName="Watch Viewer"/>
    <moqui.security.UserGroup userGroupId="AGW_VIEW" description="Agent watch viewers"/>
    <moqui.security.UserGroupMember userGroupId="AGW_VIEW" userId="AGW_VIEWER" fromDate="0"/>
    <moqui.security.UserGroupPermission userGroupId="AGW_VIEW" userPermissionId="AgentUse" fromDate="0"/>
    <moqui.security.ArtifactGroup artifactGroupId="AGW_APPS" description="Agent watch screens"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="AGW_APPS" artifactName="component://webroot/screen/webroot/apps.xml"
        artifactTypeEnumId="AT_XML_SCREEN" inheritAuthz="Y"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="AGW_APPS" userGroupId="AGW_VIEW" artifactGroupId="AGW_APPS"
        authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_VIEW"/>
    <moqui.basic.email.EmailMessage emailMessageId="AGW_MINE" toUserId="AGW_VIEWER" subject="First" body="Hidden"/>
    <moqui.basic.email.EmailMessage emailMessageId="AGW_THEIRS" toUserId="EX_JOHN_DOE" subject="Not theirs to see"/>
</entity-facade-xml>"#;

const CONF: &str = r#"<screen-facade>
    <screen location="component://webroot/screen/webroot/apps.xml">
        <subscreens-item name="agentwatch" menu-title="Agent Watch" location="component://agentwatch/screen/AgentWatch.xml"/>
    </screen>
</screen-facade>
<llm-facade><agent-watch quiet-seconds="0" longest-quiet-seconds="0"/></llm-facade>"#;

/// Shows a user the messages sent to them, as a screen filters by what the user may see.
const SCREEN: &str = r#"<screen require-authentication="true" default-menu-title="Agent Watch">
    <parameter name="emailMessageId"/>
    <actions>
        <entity-find entity-name="moqui.basic.email.EmailMessage" list="messageList">
            <econdition field-name="toUserId" from="ec.user.userId"/>
            <econdition field-name="emailMessageId" ignore-if-empty="true"/>
            <select-field field-name="emailMessageId,subject"/></entity-find>
        <!-- read and not shown -->
        <entity-find entity-name="moqui.basic.email.EmailMessage" list="othersList">
            <econdition field-name="toUserId" operator="not-equals" from="ec.user.userId"/></entity-find>
    </actions>
    <widgets><form-list name="Messages" list="messageList" skip-form="true">
        <field name="emailMessageId"><default-field><display/></default-field></field>
        <field name="subject"><default-field><display/></default-field></field>
    </form-list></widgets>
</screen>"#;

fn watch(id: &str, arguments: &Json) -> Reply {
    Reply::steps(vec![
        Step::Tool {
            id: id.to_string(),
            name: "watch".to_string(),
            arguments: arguments.to_string(),
            pieces: 1,
        },
        Step::Finish("tool_calls".to_string()),
    ])
}

struct Bed {
    factory: Arc<ExecutionContextFactory>,
    conversation_id: Option<String>,
}

impl Bed {
    /// A turn of the viewer's with these replies of the model: what its tools answered.
    fn turn(&mut self, replies: Vec<Reply>) -> Vec<String> {
        fake::clear(ENDPOINT);
        fake::script(ENDPOINT, replies);
        let context = self.factory.new_context();
        let _entered = context.enter();
        let request = StartRequest {
            user_id: VIEWER.to_string(),
            text: "Go on".to_string(),
            conversation_id: self.conversation_id.clone(),
            ..StartRequest::default()
        };
        let started = start_run(&self.factory, &request).unwrap();
        assert_eq!(
            wait_for(&self.factory, &started.run_id, WAIT).unwrap(),
            RunState::Completed
        );
        self.conversation_id = Some(started.conversation_id);
        self.rows(
            "moqui.agent.AgentToolCall",
            "agentRunId",
            &started.run_id,
            "resultSummary",
        )
    }

    fn rows(&self, entity: &str, field: &str, value: &str, wanted: &str) -> Vec<String> {
        let context = self.factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let find = self.factory.entity().unwrap().find(entity).unwrap();
        let rows = find
            .eq(field, Value::string(value))
            .order_by("lastUpdatedStamp", false)
            .list()
            .unwrap();
        let text = |row: &moqui_core::entity::EntityValue| row.get(wanted).map(to_plain_string).unwrap_or_default();
        rows.values().iter().map(text).collect()
    }

    /// The changes kept of the one watch there is that is on, and how it ended.
    fn kept(&self) -> (String, String) {
        let conversation_id = self.conversation_id.as_deref().unwrap();
        let of = |field: &str| {
            self.rows("moqui.agent.AgentWatch", "conversationId", conversation_id, field)
                .join(" ")
        };
        (of("changesJson"), of("endReason"))
    }

    /// The model's request of a turn that does nothing: what it was told is in it.
    fn told(&mut self) -> String {
        self.turn(vec![Reply::text("I see.")]);
        fake::requests(ENDPOINT).pop().unwrap()["messages"].to_string()
    }

    fn set(&self, id: &str, field: &str, text: &str) {
        self.as_other(|| {
            let facade = self.factory.entity().unwrap();
            let mut row = facade.make_value(EMAIL).unwrap();
            row.set("emailMessageId", Value::string(id));
            row.set(field, Value::string(text));
            row.update(&facade).unwrap();
        });
    }

    /// A service as the other user, on a screen that grants it.
    fn serve(&self, name: &str, parameters: &[(&str, &str)]) -> std::collections::BTreeMap<String, Value> {
        let parameters = parameters
            .iter()
            .map(|(key, value)| ((*key).to_string(), Value::string(*value)))
            .collect();
        self.as_other(|| {
            crate::common::through_screen("component://basic-comms/screen/BasicComms.xml", || {
                moqui_core::service::sync(name, &parameters).unwrap()
            })
        })
    }

    fn as_other<T>(&self, work: impl FnOnce() -> T) -> T {
        let context = self.factory.new_context();
        let _entered = context.enter();
        let lifted = || {
            let _authz = moqui_core::context::ExecutionContext::with_current(|ec| ec.disable_authz());
            work()
        };
        moqui_core::user::as_user(OTHER, lifted).unwrap()
    }
}

fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < deadline, "not in time: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn an_agent_watches_what_its_user_may_see() {
    if !crate::common::own_process() {
        return;
    }
    let files = [
        (
            "components/addon/agentwatch/component.xml",
            r#"<component name="agentwatch"/>"#,
        ),
        ("components/addon/agentwatch/screen/AgentWatch.xml", SCREEN),
    ];
    let gate = crate::common::start_with_conf_files("agent-watch", Some(DATA), CONF, &[], &files);
    let mut bed = Bed {
        factory: Arc::clone(gate.server.factory()),
        conversation_id: None,
    };
    a_record_on_a_screen(&mut bed);
    bed.conversation_id = None;
    a_list_on_a_screen(&mut bed);
    bed.conversation_id = None;
    a_page_others_type_in(&mut bed);
}

fn a_record_on_a_screen(bed: &mut Bed) {
    let start = |more: Json| {
        let mut arguments = json!({"action": "start"});
        arguments
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        arguments
    };
    let answers = bed.turn(vec![
        // by itself it needs the permission; on the screen, one that the screen does not show its user is not there
        watch("c1", &start(json!({"entity": EMAIL, "id": "AGW_MINE"}))),
        watch("c2", &start(json!({"entity": EMAIL, "id": "AGW_THEIRS", "path": PATH}))),
        watch("c3", &start(json!({"path": "/apps/agentwatch/Nowhere"}))),
        watch("c4", &start(json!({"entity": EMAIL, "id": "AGW_MINE", "path": PATH}))),
        Reply::text("Watched."),
    ]);
    assert!(answers[0].contains("AgentWatchAll"), "{answers:?}");
    assert!(
        answers[1].contains("does not show EmailMessage AGW_THEIRS"),
        "{answers:?}"
    );
    assert!(answers[2].contains("not_watched"), "{answers:?}");
    assert!(answers[3].contains("is watched as"), "{answers:?}");

    // what the screen does not show is not told of, nor that it changed
    bed.set("AGW_MINE", "body", "Still hidden");
    bed.set("AGW_THEIRS", "subject", "Nobody's business");
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(bed.kept(), (String::new(), String::new()));
    bed.set("AGW_MINE", "subject", "Second");
    until("the change is kept", || !bed.kept().0.is_empty());
    let told = bed.told();
    assert!(told.contains("AGW_MINE") && told.contains("changed by"), "{told}");
    assert!(
        !told.contains("Fields:") && !told.contains("Second") && !told.contains("hidden"),
        "{told}"
    );

    // a message that is the viewer's no more is not on the screen: the watch ends
    bed.set("AGW_MINE", "toUserId", OTHER);
    until("the watch ended", || !bed.kept().1.is_empty());
    assert!(bed.told().contains("it ended"));
}

/// A row that nobody read yet comes into the list that a screen shows: also into one that was empty.
fn a_list_on_a_screen(bed: &mut Bed) {
    let path = format!("{PATH}?emailMessageId=AGW_NEW");
    let answers = bed.turn(vec![
        watch("c1", &json!({"action": "start", "path": path})),
        Reply::text("Watched."),
    ]);
    assert!(answers[0].contains("is watched as"), "{answers:?}");
    let send = |id: &str, to: &str| {
        bed.as_other(|| {
            let facade = bed.factory.entity().unwrap();
            let mut row = facade.make_value(EMAIL).unwrap();
            for (field, text) in [("emailMessageId", id), ("toUserId", to), ("subject", "New here")] {
                row.set(field, Value::string(text));
            }
            row.create(&facade).unwrap();
        });
    };
    // one that the screen reads and does not show, and one that its list does not have
    send("AGW_NEW_THEIRS", OTHER);
    send("AGW_NEW_2", VIEWER);
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(bed.kept(), (String::new(), String::new()));
    send("AGW_NEW", VIEWER);
    until("the new row is kept", || !bed.kept().0.is_empty());
    let told = bed.told();
    assert!(told.contains("changed by") && !told.contains("New here"), "{told}");
}

fn a_page_others_type_in(bed: &mut Bed) {
    bed.serve(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[("wikiSpaceId", "AGW"), ("description", "Plans")],
    );
    let made = bed.serve(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", "AGW"),
            ("pageName", "Plan"),
            (
                "pageText",
                "# Plan\n\nStart.\n\n## Steps\n\nOne.\n\n## Risks\n\nNone.\n",
            ),
        ],
    );
    let page_id = to_plain_string(made.get("wikiPageId").unwrap());
    let key = format!("WikiPage:{page_id}");
    bed.serve(
        "org.moqui.resource.WikiServices.create#WikiSpace",
        &[
            ("wikiSpaceId", "AGW_HR"),
            ("description", "Not for all"),
            ("restrictView", "Y"),
        ],
    );
    let hidden = bed.serve(
        "org.moqui.resource.WikiServices.update#WikiPage",
        &[
            ("wikiSpaceId", "AGW_HR"),
            ("pageName", "Hidden"),
            ("pageText", "# Hidden\n"),
        ],
    );
    let hidden_id = to_plain_string(hidden.get("wikiPageId").unwrap());
    let answers = bed.turn(vec![
        watch("c1", &json!({"action": "start", "page": "AGW/Plan"})),
        // one that is not there and one the user may not read are answered alike
        watch("c2", &json!({"action": "start", "page": "AGW/Nothing"})),
        watch("c3", &json!({"action": "start", "page": hidden_id})),
        Reply::text("Watched."),
    ]);
    assert!(answers[0].contains("is watched as"), "{answers:?}");
    assert!(answers[1].contains("not_watched"), "{answers:?}");
    assert_eq!(answers[1], answers[2]);

    // typed into the open page: told by its section, with nothing saved yet
    let context = bed.factory.new_context();
    let _entered = context.enter();
    moqui_collab::join(&key, OTHER, &yrs::StateVector::default().encode_v1()).unwrap();
    assert!(moqui_collab::append(&key, OTHER, "Another risk.\n").unwrap());
    until("the edit is kept", || !bed.kept().0.is_empty());
    let told = bed.told();
    assert!(
        told.contains("Risks") && !told.contains("Steps") && !told.contains("Another risk"),
        "{told}"
    );
    // the version saved of it holds what was told already
    let seq = |bed: &Bed| bed.rows("moqui.agent.AgentWatch", "targetId", &page_id, "changeSeq");
    let before = seq(bed);
    bed.serve(
        "org.moqui.resource.CollabServices.save#CollabDocument",
        &[("documentKey", key.as_str())],
    );
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(seq(bed), before);

    // another agent says which section it goes on with, and changes nothing yet
    let parameters = [
        ("documentKey", Value::string(key.as_str())),
        ("changeList", Value::List(Vec::new())),
        ("workingOn", Value::string("Steps")),
    ];
    let parameters = parameters.map(|(name, value)| (name.to_string(), value)).into();
    let taken = bed.as_other(|| {
        let origin = moqui_core::context::AgentOrigin {
            agent_id: "dev".to_string(),
            run_id: None,
            withheld: None,
            floor_scope: None,
            mesh_session: None,
        };
        moqui_core::context::ExecutionContext::with_current(|ec| ec.set_agent_origin(Some(origin)));
        crate::common::through_screen("component://basic-comms/screen/BasicComms.xml", || {
            moqui_core::service::sync("org.moqui.resource.CollabServices.edit#CollabPage", &parameters).unwrap()
        })
    });
    assert!(taken.contains_key("changedSectionList"), "{taken:?}");
    until("the taken section is kept", || seq(bed) != before);
    let told = bed.told();
    assert!(
        told.contains("At work on a section now") && told.contains("Steps"),
        "{told}"
    );
}
