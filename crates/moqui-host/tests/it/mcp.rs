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

//! The MCP server (docs/ai/MCP.md; plans/archive/LLM-A2A-Assist.md 4.16) over HTTP on a seeded server on embedded Postgres: the
//! public documents, the transport's refusals (GET, a foreign Origin, a missing version header), `server/discover`
//! without credentials, auth and permissions, `tools/list` sorted and private with its TTL, `screen` going on in its
//! session, a read, and a write that answers `input_required` with its link: the owner opens the link's conversation
//! in the drawer of their browser session and approves the card there (a header login cannot), and the client's retry
//! with the `requestState` runs it once, then replays it. With `MCP_SDK_PYTHON` naming a python that has the `mcp`
//! SDK (2.3.0), `tests/fixtures/mcp/smoke_mcp_sdk.py` runs the official client against the same server.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum", feature = "llm"))]

use std::net::SocketAddr;
use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use serde_json::{json, Value as Json};

use crate::common::{
    exchange, http_request, merge_cookies, session_token, sign_in, start_with_conf_files, start_with_conf_properties,
};

/// A Java Moqui checkout's add-on component directory (`context::layout::JAVA_DIRS`).
const JAVA_COMPONENT: &str = moqui_core::context::layout::JAVA_DIRS[2];

const CONF: &str = r#"<llm-facade><mcp server-enabled="true" approval-wait-seconds="2" tools-ttl-ms="60000"/></llm-facade>
    <screen-facade><screen location="component://webroot/screen/webroot/apps.xml">
        <subscreens-item name="mcpscreens" menu-title="MCP Screens" location="component://mcpscreens/screen/McpScreens.xml"/>
    </screen></screen-facade>"#;

/// A component with one form that saves an `EnumerationType`, for `screen` writes through MCP.
const FILES: [(&str, &str); 3] = [
    (
        "components/addon/mcpscreens/component.xml",
        r#"<component name="mcpscreens"/>"#,
    ),
    (
        "components/addon/mcpscreens/screen/McpScreens.xml",
        r#"<screen require-authentication="true" default-menu-title="MCP Screens">
    <subscreens default-item="Edit"/><widgets><subscreens-active/></widgets></screen>"#,
    ),
    (
        "components/addon/mcpscreens/screen/McpScreens/Edit.xml",
        r#"<screen require-authentication="true" default-menu-title="Edit">
    <transition name="updateEnumType"><service-call name="update#moqui.basic.EnumerationType"/>
        <default-response url="."/></transition>
    <actions><entity-find-one entity-name="moqui.basic.EnumerationType" value-field="enumType">
        <field-map field-name="enumTypeId" value="MCP_SCREEN"/></entity-find-one></actions>
    <widgets><form-single name="EditEnumType" transition="updateEnumType" map="enumType">
        <field name="enumTypeId"><default-field><hidden/></default-field></field>
        <field name="description"><default-field title="Description"><text-line/></default-field></field>
        <field name="submitButton"><default-field title="Save"><submit/></default-field></field>
    </form-single></widgets></screen>"#,
    ),
];

const DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.basic.EnumerationType enumTypeId="MCP_TYPE" description="Before"/>
    <moqui.basic.EnumerationType enumTypeId="MCP_SDK_TYPE" description="Before"/>
    <moqui.basic.EnumerationType enumTypeId="MCP_SCREEN" description="Before"/>
    <moqui.agent.AgentToolExposure toolName="update_enum_type" serviceName="update#moqui.basic.EnumerationType"
        title="Change an enumeration type" description="Changes the description of an enumeration type"
        exposeMcp="Y" exposeAssistant="N" lockVersion="2"/>
    <moqui.agent.AgentToolExposure toolName="find_enums" serviceName="org.moqui.impl.BasicServices.find#Enumeration"
        title="Find enumerations" exposeMcp="Y" lockVersion="1"/>
    <moqui.agent.AgentSkill skillId="MCP_IT_SHIP" skillName="it-ship" title="Ship an order" description="Use when shipping an order."
        skillKind="procedure" body="Ship order {{orderId}} today." statusId="AgskPublished" provenance="admin"
        frontMatterJson='{"arguments":[{"name":"orderId","description":"The order","required":true}]}'/>
    <moqui.agent.AgentSkill skillId="MCP_IT_REF" skillName="it-facts" title="Facts" description="Use when reading facts."
        skillKind="reference" body="Facts." statusId="AgskPublished" provenance="admin"/>
    <moqui.security.ArtifactGroup artifactGroupId="MCP_TEST" description="MCP test"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="MCP_TEST" artifactName="component://mcpscreens/.*"
        nameIsPattern="Y" artifactTypeEnumId="AT_XML_SCREEN" inheritAuthz="Y"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="MCP_TEST" artifactName="component://mcpscreens/.*"
        nameIsPattern="Y" artifactTypeEnumId="AT_XML_SCREEN_TRANS" inheritAuthz="Y"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="MCP_TEST" artifactName="component://webroot/screen/webroot/apps.xml"
        artifactTypeEnumId="AT_XML_SCREEN" inheritAuthz="Y"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="MCP_TEST" artifactName=".*Enumeration.*"
        nameIsPattern="Y" artifactTypeEnumId="AT_SERVICE"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="MCP_TEST" artifactName="moqui\.basic\.Enumeration.*"
        nameIsPattern="Y" artifactTypeEnumId="AT_ENTITY"/>
    <moqui.security.UserAccount userId="MCP_ANN" username="ann.mcp" userFullName="Ann MCP"
        currentPassword="16ac58bbfa332c1c55bd98b53e60720bfa90d394" passwordHashType="SHA" locale="en_US" timeZone="US/Central"/>
    <moqui.security.UserAccount userId="MCP_BOB" username="bob.mcp" userFullName="Bob MCP"
        currentPassword="16ac58bbfa332c1c55bd98b53e60720bfa90d394" passwordHashType="SHA"/>
    <moqui.security.UserAccount userId="MCP_CARL" username="carl.mcp" userFullName="Carl MCP"
        currentPassword="16ac58bbfa332c1c55bd98b53e60720bfa90d394" passwordHashType="SHA"/>
    <moqui.security.UserGroup userGroupId="MCP_CALLERS" description="MCP callers"/>
    <moqui.security.UserGroupMember userGroupId="MCP_CALLERS" userId="MCP_ANN" fromDate="1265184000000"/>
    <moqui.security.UserGroupMember userGroupId="MCP_CALLERS" userId="MCP_BOB" fromDate="1265184000000"/>
    <moqui.security.UserGroupPermission userGroupId="MCP_CALLERS" userPermissionId="AgentUse" fromDate="1265184000000"/>
    <!-- Through Comms they set up their own drives. The MCP calls have no inherited screen grant. -->
    <moqui.security.UserGroupMember userGroupId="BASIC_COMMS_USERS" userId="MCP_ANN" fromDate="0"/>
    <moqui.security.UserGroupMember userGroupId="BASIC_COMMS_USERS" userId="MCP_BOB" fromDate="0"/>
    <!-- bob may use the Dashboards app (its report services): report resources are his, not ann's -->
    <moqui.security.UserGroup userGroupId="MCP_DASH" description="Dashboards users"/>
    <moqui.security.UserGroupMember userGroupId="MCP_DASH" userId="MCP_BOB" fromDate="1265184000000"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="MCP_DASH_APP" userGroupId="MCP_DASH" artifactGroupId="DASHBOARDS_APP"
        authzTypeEnumId="AUTHZT_ALWAYS" authzActionEnumId="AUTHZA_ALL"/>
    <!-- ann is an MCP user as the seed's group makes one: the services MCP resources read through -->
    <moqui.security.UserGroupMember userGroupId="AGENT_MCP_USERS" userId="MCP_ANN" fromDate="1265184000000"/>
    <moqui.security.UserGroupPermission userGroupId="MCP_CALLERS" userPermissionId="McpServerUse" fromDate="1265184000000"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="MCP_TEST_CALLERS" userGroupId="MCP_CALLERS" artifactGroupId="MCP_TEST"
        authzTypeEnumId="AUTHZT_ALWAYS" authzActionEnumId="AUTHZA_ALL"/>
    <!-- carl uses the agents in the drawer but may not call the MCP server -->
    <moqui.security.UserGroup userGroupId="MCP_DRAWER" description="Drawer only"/>
    <moqui.security.UserGroupMember userGroupId="MCP_DRAWER" userId="MCP_CARL" fromDate="1265184000000"/>
    <moqui.security.UserGroupPermission userGroupId="MCP_DRAWER" userPermissionId="AgentUse" fromDate="1265184000000"/>
</entity-facade-xml>"#;

/// A caller with a login key.
struct Caller {
    address: SocketAddr,
    key: String,
}

fn meta(caps: Json) -> Json {
    json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientCapabilities": caps,
        "io.modelcontextprotocol/clientInfo": {"name": "it-client", "version": "1"}})
}

impl Caller {
    /// One request with the headers a client sends, `extra` over them (an empty value drops one): the status, the
    /// headers and the body.
    fn post(&self, body: &Json, extra: &[(&str, &str)]) -> (u16, Vec<(String, String)>, Json) {
        let method = body["method"].as_str().unwrap_or_default().to_string();
        let auth = format!("Bearer {}", self.key);
        let mut headers: Vec<(String, String)> = vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Accept".to_string(), "application/json, text/event-stream".to_string()),
            ("MCP-Protocol-Version".to_string(), "2026-07-28".to_string()),
            ("Mcp-Method".to_string(), method),
            ("Authorization".to_string(), auth),
        ];
        // tools/call and prompts/get by their name, resources/read by its uri
        if let Some(name) = body["params"]["name"]
            .as_str()
            .or_else(|| body["params"]["uri"].as_str())
        {
            headers.push(("Mcp-Name".to_string(), name.to_string()));
        }
        for (name, value) in extra {
            headers.retain(|(known, _)| !known.eq_ignore_ascii_case(name));
            if !value.is_empty() {
                headers.push(((*name).to_string(), (*value).to_string()));
            }
        }
        let refs: Vec<(&str, &str)> = headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        let (status, headers, text) = exchange(self.address, &http_request("POST", "/mcp", &refs, &body.to_string()));
        let body = if text.is_empty() {
            Json::Null
        } else {
            serde_json::from_str(&text).unwrap_or_else(|_| json!({"unparsed": text}))
        };
        (status, headers, body)
    }

    fn rpc(&self, method: &str, params: Json) -> (u16, Json) {
        let (status, _, body) = self.post(
            &json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}),
            &[],
        );
        (status, body)
    }

    /// The result of a `tools/call` that must be answered with one.
    fn call(&self, name: &str, arguments: Json, extra: Json) -> Json {
        let mut params =
            json!({"name": name, "arguments": arguments, "_meta": meta(json!({"elicitation": {"url": {}}}))});
        if let (Some(params), Some(extra)) = (params.as_object_mut(), extra.as_object()) {
            params.extend(extra.clone());
        }
        let (status, response) = self.rpc("tools/call", params);
        assert!(
            status == 200 && response.get("result").is_some(),
            "{name}: {status} {response}"
        );
        response["result"].clone()
    }
}

/// MCP resources over HTTP with authorization on (plans/archive/MCP-Resources-Prompts-Apps.md MR1, MR2): wiki pages, drive
/// files and report definitions read through their services as the caller, and refused alike when not theirs.
#[test]
fn the_mcp_resources_over_http() {
    if !crate::common::own_process() {
        return;
    }
    let gate = start_with_conf_files("mcp", Some(DATA), CONF, &[], &FILES);
    let factory = Arc::clone(gate.server.factory());
    let address = gate.server.address();
    let ann = Caller {
        address,
        key: login_key(&factory, "ann.mcp"),
    };
    let bob = Caller {
        address,
        key: login_key(&factory, "bob.mcp"),
    };

    // resources with authorization on (MR1): a wiki page of an open space, not one of a space ann may not view
    wiki_pages(&factory);
    let read = |uri: &str| {
        let (status, body) = ann.rpc("resources/read", json!({"uri": uri, "_meta": meta(json!({}))}));
        assert_eq!(status, 200, "{uri}: {body}");
        body
    };
    let page = read("moqui://wiki/MCPOPEN/Guide");
    assert!(
        page["result"]["contents"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("Read the guide."),
        "{page}"
    );
    assert_eq!(page["result"]["contents"][0]["mimeType"], "text/markdown");
    let secret = read("moqui://wiki/MCPSECRT/Plans");
    assert_eq!(secret["error"]["code"].as_i64(), Some(-32602), "{secret}");
    let (status, listed) = ann.rpc("resources/list", json!({"_meta": meta(json!({}))}));
    assert_eq!(status, 200, "{listed}");
    let uris: Vec<&str> = listed["result"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|resource| resource["uri"].as_str())
        .collect();
    assert!(
        uris.contains(&"moqui://wiki/MCPOPEN/Guide") && !uris.iter().any(|uri| uri.contains("MCPSECRT")),
        "{uris:?}"
    );
    assert!(uris.contains(&"moqui://skill/it-facts") && uris.contains(&"moqui://constitution"));
    // MR2: a file of ann's drive, not one of bob's; a report for bob (the Dashboards app's), not for ann
    let ann_drive = drive_file(&factory, "ann.mcp", "notes/Hello.txt", "Hello from the drive.");
    let bob_drive = drive_file(&factory, "bob.mcp", "Private.txt", "Bob's own.");
    let file = read(&format!("moqui://drive/{ann_drive}/notes/Hello.txt"));
    assert_eq!(file["result"]["contents"][0]["text"], "Hello from the drive.", "{file}");
    for refused in [
        format!("moqui://drive/{bob_drive}/Private.txt"),
        format!("moqui://drive/{ann_drive}/notes/../notes/Hello.txt"),
        "moqui://report/monitor-overview".to_string(),
    ] {
        assert_eq!(read(&refused)["error"]["code"].as_i64(), Some(-32602), "{refused}");
    }
    let (_, listed) = ann.rpc("resources/list", json!({"_meta": meta(json!({}))}));
    let uris: Vec<&str> = listed["result"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|resource| resource["uri"].as_str())
        .collect();
    assert!(
        !uris.iter().any(|uri| uri.starts_with("moqui://report/")),
        "no report without the Dashboards app: {uris:?}"
    );
    let (status, dashboard) = bob.rpc(
        "resources/read",
        json!({"uri": "moqui://report/monitor-overview", "_meta": meta(json!({}))}),
    );
    assert_eq!(status, 200, "{dashboard}");
    let panels = dashboard["result"]["contents"][0]["text"].as_str().unwrap_or_default();
    assert!(
        panels.contains("## Panels") && panels.contains("moqui://report/monitor-overview/requests"),
        "{dashboard}"
    );
    assert!(read("moqui://constitution")["result"]["contents"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .contains("C01"));
    // MCP Apps: the report chart's page with Chart.js in it, and report_run_query naming it for a client of apps
    let apps = json!({"extensions": {"io.modelcontextprotocol/ui": {"mimeTypes": ["text/html;profile=mcp-app"]}}});
    let (status, panel) = bob.rpc(
        "resources/read",
        json!({"uri": "ui://moqui/report-chart", "_meta": meta(apps.clone())}),
    );
    assert_eq!(status, 200, "{panel}");
    let page = &panel["result"]["contents"][0];
    assert_eq!(page["mimeType"], "text/html;profile=mcp-app");
    assert!(
        page["text"].as_str().unwrap_or_default().contains("Chart.js"),
        "Chart.js is inlined"
    );
    let (_, tools) = bob.rpc("tools/list", json!({"_meta": meta(apps)}));
    let query = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "report_run_query")
        .cloned()
        .unwrap_or_else(|| panic!("report_run_query is listed for bob: {tools}"));
    assert_eq!(
        query["_meta"]["ui"]["resourceUri"], "ui://moqui/report-chart",
        "{query}"
    );
    a_page_is_watched(&factory, &ann);
    a_page_is_edited(&factory, &ann);
    let watch_is_listed = || {
        let (_, tools) = ann.rpc("tools/list", json!({"_meta": meta(json!({}))}));
        tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "watch")
    };
    assert!(watch_is_listed());
    // ann made a remote chat member's user: an outside agent's, it reads no drive and no wiki space but its turns' rooms'
    {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let facade = factory.entity().unwrap();
        for (entity, fields) in [
            (
                "moqui.agent.AgentRemoteEndpoint",
                vec![
                    ("remoteEndpointId", "MCP_EP"),
                    ("kindEnumId", "ArekWebhook"),
                    ("url", "https://hooks.example.com/x"),
                ],
            ),
            (
                "moqui.agent.AgentDefinition",
                vec![
                    ("agentId", "mcp_remote"),
                    ("agentName", "Remote"),
                    ("surfaces", "chat"),
                    ("chatUserId", "MCP_ANN"),
                    ("remoteEndpointId", "MCP_EP"),
                ],
            ),
        ] {
            let mut value = facade.make_value(entity).unwrap();
            for (name, text) in fields {
                value.set(name, moqui_lib::object::Value::string(text));
            }
            value.create(&facade).unwrap();
        }
    }
    for refused in [
        format!("moqui://drive/{ann_drive}/notes/Hello.txt"),
        "moqui://wiki/MCPOPEN/Guide".to_string(),
    ] {
        assert_eq!(
            read(&refused)["error"]["code"].as_i64(),
            Some(-32602),
            "a remote member reads no {refused}"
        );
    }
    let page = ann.call("page_read", json!({"page": "MCPOPEN/Guide"}), json!({}));
    assert!(!page.to_string().contains("Read the guide."), "nor by its tool: {page}");
    let watched = ann.call("watch", json!({"action": "list"}), json!({}));
    assert_eq!(watched["isError"], json!(true), "nor watches a thing: {watched}");
}

/// An open wiki space with a page, and a space whose view is restricted (ann has no WikiSpaceUser row), by bob.
fn wiki_pages(factory: &Arc<ExecutionContextFactory>) {
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("bob.mcp").unwrap();
    crate::common::through_screen("component://basic-comms/screen/BasicComms.xml", || {
        let call = |name: &str, parameters: Json| {
            let parameters = moqui_lib::json::from_json(&parameters);
            let moqui_lib::object::Value::Map(map) = parameters else {
                unreachable!()
            };
            moqui_core::service::call::sync_checked(
                name,
                &map.into_iter().collect(),
                &moqui_core::service::call::CallOptions::default(),
            )
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        };
        call(
            "org.moqui.resource.WikiServices.create#WikiSpace",
            json!({"wikiSpaceId": "MCPOPEN", "description": "Open"}),
        );
        call(
            "org.moqui.resource.WikiServices.update#WikiPage",
            json!({"wikiSpaceId": "MCPOPEN", "pageName": "Guide", "pageText": "# Guide\n\nRead the guide.\n"}),
        );
        call(
            "org.moqui.resource.WikiServices.create#WikiSpace",
            json!({"wikiSpaceId": "MCPSECRT", "description": "Secret", "restrictView": "Y"}),
        );
        call(
            "org.moqui.resource.WikiServices.update#WikiPage",
            json!({"wikiSpaceId": "MCPSECRT", "pageName": "Plans", "pageText": "# Plans\n\nSecret.\n"}),
        );
    })
}

/// The tool `watch` over HTTP (docs/ai/MCP.md "Watching for changes"): a wait of ann's ends as bob changes the page, and a page
/// she may not read is refused as one that is not there.
fn a_page_is_watched(factory: &Arc<ExecutionContextFactory>, ann: &Caller) {
    let start = |page: &str| ann.call("watch", json!({"action": "start", "page": page}), json!({}));
    let (secret, nothing) = (start("MCPSECRT/Plans"), start("MCPOPEN/Nothing"));
    assert_eq!((&secret["isError"], text(&secret)), (&json!(true), text(&nothing)));
    let begun = start("MCPOPEN/Guide");
    let since = begun["structuredContent"]["position"].as_str().unwrap_or_default();
    assert!(!since.is_empty(), "{begun}");
    let began = std::time::Instant::now();
    let changed = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(500));
            guide_changes(factory);
        });
        ann.call(
            "watch",
            json!({"action": "wait", "since": since, "seconds": 25}),
            json!({}),
        )
    });
    assert_eq!(changed["structuredContent"]["changed"], json!(true), "{changed}");
    assert!(
        began.elapsed() < std::time::Duration::from_secs(20),
        "it ended with the change"
    );
    let told = text(&changed);
    assert!(
        told.contains("Sections: \"More\"") && !told.contains("Something new"),
        "{told}"
    );
    // the role group of the server's agent bounds it as it does the other calls
    let role = |group: moqui_lib::object::Value| {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let facade = factory.entity().unwrap();
        let mut agent = facade.make_value("moqui.agent.AgentDefinition").unwrap();
        agent.set("agentId", moqui_lib::object::Value::string("mcp"));
        agent.set("roleGroupId", group);
        agent.update(&facade).unwrap();
    };
    role(moqui_lib::object::Value::string("MCP_DASH"));
    let bounded = start("MCPOPEN/Guide");
    role(moqui_lib::object::Value::Null);
    assert_eq!(text(&bounded), text(&nothing));
}

/// `page_read` and `page_edit` over HTTP (docs/ai/MCP.md "Pages edited together"): a page as it is now, an edit that asks unless
/// its exposure's approval mode is the policy's, the client known at the page by its name, and no page of a space not hers.
fn a_page_is_edited(factory: &Arc<ExecutionContextFactory>, ann: &Caller) {
    let secret = ann.call("page_read", json!({"page": "MCPSECRT/Plans"}), json!({}));
    assert!(text(&secret).contains("There is no such page"), "{secret}");
    let page = ann.call("page_read", json!({"page": "MCPOPEN/Guide"}), json!({}));
    assert!(text(&page).contains("Read the guide."), "{page}");
    let addressed = ann.call("page_read", json!({"page": "moqui://wiki/MCPOPEN/Guide"}), json!({}));
    assert_eq!(text(&addressed), text(&page), "by its address among the resources");
    let edit = json!({"page": "MCPOPEN/Guide", "changes": [{"insert": "By ann's client.", "section": "Guide"}], "working_on": "Guide"});
    let asked = ann.call("page_edit", edit.clone(), json!({}));
    assert_eq!(asked["resultType"], "input_required", "{asked}");
    assert!(
        asked.to_string().contains("Guide (MCPOPEN/Guide)"),
        "who approves is told the page: {asked}"
    );
    let rows = |entity: &str, field: &str| {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let rows = factory.entity().unwrap().find(entity).unwrap().list().unwrap();
        let text = |row: &moqui_core::entity::EntityValue| row.get(field).map(moqui_lib::object::to_plain_string);
        rows.values().iter().filter_map(text).collect::<Vec<_>>()
    };
    assert!(rows("moqui.resource.CollabDocumentAgent", "agentName").is_empty());
    let mode = |value: moqui_lib::object::Value| {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let facade = factory.entity().unwrap();
        let mut exposure = facade.make_value("moqui.agent.AgentToolExposure").unwrap();
        exposure.set("toolName", moqui_lib::object::Value::string("page_edit"));
        exposure.set("mcpApprovalModeEnumId", value);
        exposure.update(&facade).unwrap();
    };
    mode(moqui_lib::object::Value::string("AgamPolicy"));
    let made = ann.call("page_edit", edit, json!({}));
    mode(moqui_lib::object::Value::Null);
    let said = text(&made);
    assert!(said.contains("written") && !said.contains("inverse"), "{made}");
    assert!(rows("moqui.resource.CollabDocument", "snapshotText")
        .iter()
        .any(|content| content.contains("By ann's client.")));
    assert_eq!(rows("moqui.resource.CollabDocumentAgent", "agentName"), ["it-client"]);
}

/// bob adds a section to the page ann reads.
fn guide_changes(factory: &Arc<ExecutionContextFactory>) {
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("bob.mcp").unwrap();
    crate::common::through_screen("component://basic-comms/screen/BasicComms.xml", || {
        let parameters = [
            ("wikiSpaceId", "MCPOPEN"),
            ("pageName", "Guide"),
            ("pageText", "# Guide\n\nRead the guide.\n\n## More\n\nSomething new.\n"),
        ];
        let parameters = parameters
            .map(|(name, value)| (name.to_string(), moqui_lib::object::Value::string(value)))
            .into();
        moqui_core::service::call::sync_checked(
            "org.moqui.resource.WikiServices.update#WikiPage",
            &parameters,
            &moqui_core::service::call::CallOptions::default(),
        )
        .unwrap_or_else(|error| panic!("the guide is changed: {error}"));
    });
}

/// A text file of `username`'s personal drive at `path`: its drive id.
pub(crate) fn drive_file(factory: &Arc<ExecutionContextFactory>, username: &str, path: &str, text: &str) -> String {
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user(username).unwrap();
    crate::common::through_screen("component://basic-comms/screen/BasicComms.xml", || {
        let options = moqui_core::service::call::CallOptions::default();
        let drives = moqui_core::service::call::sync_checked(
            "org.moqui.resource.FileServices.get#UserDrives",
            &std::collections::BTreeMap::new(),
            &options,
        )
        .unwrap();
        let drive_id = drives
            .get("personalDriveId")
            .map(moqui_lib::object::to_plain_string)
            .expect("a personal drive");
        let parameters: std::collections::BTreeMap<String, moqui_lib::object::Value> =
            [("driveId", drive_id.as_str()), ("path", path), ("text", text)]
                .into_iter()
                .map(|(key, value)| (key.to_string(), moqui_lib::object::Value::string(value)))
                .collect();
        moqui_core::service::call::sync_checked("org.moqui.resource.FileServices.save#Text", &parameters, &options)
            .unwrap_or_else(|error| panic!("save#Text: {error}"));
        drive_id
    })
}

fn login_key(factory: &Arc<ExecutionContextFactory>, username: &str) -> String {
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user(username).unwrap();
    moqui_core::user::get_login_key(None).unwrap()
}

/// A browser session's cookie and token, for the owner's decision.
fn browser(address: SocketAddr, username: &str) -> (String, String) {
    let cookie = sign_in(address, username, "moqui");
    let (_, headers, html) = exchange(
        address,
        &http_request("GET", "/qapps", &[("Cookie", &cookie), ("Accept", "text/html")], ""),
    );
    let token = session_token(&html)
        .or_else(|| crate::common::header(&headers, "moquiSessionToken"))
        .expect("a session token");
    (merge_cookies(&cookie, &headers), token)
}

fn description(factory: &Arc<ExecutionContextFactory>, enum_type_id: &str) -> String {
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    factory
        .entity()
        .unwrap()
        .find("moqui.basic.EnumerationType")
        .unwrap()
        .eq("enumTypeId", moqui_lib::object::Value::string(enum_type_id))
        .one()
        .unwrap()
        .and_then(|row| row.get("description").map(moqui_lib::object::to_plain_string))
        .unwrap_or_default()
}

fn text(result: &Json) -> String {
    result["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

#[test]
fn the_mcp_server_over_http_on_postgres() {
    if !crate::common::own_process() {
        return;
    }
    let gate = start_with_conf_files("mcp", Some(DATA), CONF, &[], &FILES);
    let factory = Arc::clone(gate.server.factory());
    let address = gate.server.address();
    let ann = Caller {
        address,
        key: login_key(&factory, "ann.mcp"),
    };
    let bob = Caller {
        address,
        key: login_key(&factory, "bob.mcp"),
    };
    let carl = Caller {
        address,
        key: login_key(&factory, "carl.mcp"),
    };

    // the public documents
    let (status, headers, card) = exchange(address, &http_request("GET", "/mcp/server-card", &[], ""));
    assert_eq!(status, 200, "{card}");
    assert_eq!(
        crate::common::header(&headers, "content-type").as_deref(),
        Some("application/mcp-server-card+json")
    );
    assert_eq!(
        crate::common::header(&headers, "access-control-allow-origin").as_deref(),
        Some("*")
    );
    let card: Json = serde_json::from_str(&card).unwrap();
    assert_eq!(card["remotes"][0]["url"], "http://localhost/mcp");
    assert_eq!(card["remotes"][0]["supportedProtocolVersions"], json!(["2026-07-28"]));
    let (status, _, same) = exchange(address, &http_request("GET", "/.well-known/mcp.json", &[], ""));
    assert_eq!(
        (status, serde_json::from_str::<Json>(&same).unwrap()),
        (200, card.clone())
    );
    let (status, _, catalog) = exchange(address, &http_request("GET", "/.well-known/ai-catalog.json", &[], ""));
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_str::<Json>(&catalog).unwrap()["entries"][0]["url"],
        "http://localhost/mcp/server-card"
    );
    let (status, _, setup) = exchange(address, &http_request("GET", "/mcp/setup", &[], ""));
    assert!(status == 200 && setup.contains("http://localhost/mcp"), "{setup}");

    // the transport refuses before it reads
    let (status, headers, _) = exchange(address, &http_request("GET", "/mcp", &[], ""));
    assert_eq!(
        (status, crate::common::header(&headers, "allow").as_deref()),
        (405, Some("POST"))
    );
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {"_meta": meta(json!({}))}});
    assert_eq!(ann.post(&list, &[("Origin", "https://evil.example.com")]).0, 403);
    assert_eq!(
        ann.post(&list, &[("Origin", "http://localhost")]).0,
        200,
        "the server's own origin"
    );
    let (status, _, missing) = ann.post(&list, &[("MCP-Protocol-Version", "")]);
    assert_eq!((status, missing["error"]["code"].as_i64()), (400, Some(-32020)));
    let (status, _, mismatch) = ann.post(&list, &[("Mcp-Method", "tools/call")]);
    assert_eq!((status, mismatch["error"]["code"].as_i64()), (400, Some(-32020)));

    // discover is public; the rest needs credentials and the permissions
    let nobody = Caller {
        address,
        key: "not-a-key".to_string(),
    };
    let (status, discovered) = nobody.rpc("server/discover", json!({"_meta": meta(json!({}))}));
    assert_eq!(status, 200, "{discovered}");
    assert_eq!(discovered["result"]["supportedVersions"], json!(["2026-07-28"]));
    assert!(discovered["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("requestState"));
    let (status, _, refused) = nobody.post(&list, &[]);
    assert_eq!((status, refused["error"]["code"].as_i64()), (401, Some(-31401)));
    assert_eq!(
        carl.rpc("tools/list", json!({"_meta": meta(json!({}))})).0,
        403,
        "AgentUse alone is not enough"
    );

    let (status, listed) = ann.rpc("tools/list", json!({"_meta": meta(json!({}))}));
    assert_eq!(status, 200, "{listed}");
    assert_eq!(listed["result"]["cacheScope"], "private");
    assert_eq!(listed["result"]["ttlMs"], 60_000);
    let names: Vec<String> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted, "sorted by name");
    for name in ["data", "find_enums", "search", "skill", "update_enum_type"] {
        assert!(names.iter().any(|known| known == name), "{name} in {names:?}");
    }

    // prompts: the caller's procedure skills, with authorization on (plans/archive/MCP-Resources-Prompts-Apps.md MP1)
    let (status, prompts) = ann.rpc("prompts/list", json!({"_meta": meta(json!({}))}));
    assert_eq!(status, 200, "{prompts}");
    let prompt_names: Vec<&str> = prompts["result"]["prompts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|prompt| prompt["name"].as_str())
        .collect();
    assert!(
        prompt_names.contains(&"it-ship") && !prompt_names.contains(&"it-facts"),
        "{prompt_names:?}"
    );
    let (status, got) = ann.rpc(
        "prompts/get",
        json!({"name": "it-ship", "arguments": {"orderId": "O-7"}, "_meta": meta(json!({}))}),
    );
    assert_eq!(status, 200, "{got}");
    assert!(
        got["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap()
            .contains("Ship order O-7 today."),
        "{got}"
    );
    assert_eq!(
        carl.rpc("prompts/list", json!({"_meta": meta(json!({}))})).0,
        403,
        "prompts need the MCP permissions too"
    );

    // run_tool runs the tools of a screen, so it goes with `screen`
    let has = |wanted: &str| names.iter().any(|name| name == wanted);
    assert_eq!(has("run_tool"), has("screen"), "{names:?}");

    // screen goes on in its session, which only its user may name
    if names.iter().any(|name| name == "screen") {
        let first = ann.call("screen", json!({"go": "/apps"}), json!({}));
        let session = first["_meta"]["org.moqui/session"].as_str().unwrap().to_string();
        assert!(text(&first).contains(&format!("session: {session}")), "{first}");
        let again = ann.call("screen", json!({"session": session}), json!({}));
        assert_eq!(again["_meta"]["org.moqui/session"], session.as_str(), "{again}");
        let foreign = bob.call("screen", json!({"session": session}), json!({}));
        assert_eq!(foreign["isError"], true, "{foreign}");
        // MCP Apps: for a client that renders them, the page for the record card beside the text
        let apps = meta(json!({"elicitation": {"url": {}},
            "extensions": {"io.modelcontextprotocol/ui": {"mimeTypes": ["text/html;profile=mcp-app"]}}}));
        let (_, tools) = ann.rpc("tools/list", json!({"_meta": apps.clone()}));
        let screen = tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "screen")
            .cloned();
        assert_eq!(
            screen.map(|tool| tool["_meta"]["ui"]["resourceUri"].clone()),
            Some(json!("ui://moqui/record-card"))
        );
        let carded = ann.call("screen", json!({"session": session}), json!({"_meta": apps}));
        let card = &carded["structuredContent"];
        assert_eq!(
            card["path"].as_str().map(|path| path.starts_with("/apps")),
            Some(true),
            "{carded}"
        );
        let url = card["url"].as_str().unwrap_or_default();
        assert!(
            url.starts_with("http") && url.ends_with(card["path"].as_str().unwrap_or("?")),
            "the page on this server: {carded}"
        );
        assert!(
            card["title"].as_str().is_some_and(|title| !title.is_empty()),
            "{carded}"
        );
        let page = card["text"].as_str().unwrap_or_default();
        assert!(
            !page.is_empty() && !page.contains("session: "),
            "the page as the model read it, no session line"
        );
        // exactly the text the model read (its ai-opt-out fields masked by the render), less the session line
        assert!(text(&carded).starts_with(page), "{carded}");
        assert!(
            first.get("structuredContent").is_none(),
            "none for a client without apps"
        );
    } else {
        eprintln!("SKIPPED: the screen checks of the MCP test: this build has no screen sessions (the tui feature)");
    }

    // a read
    let found = ann.call("find_enums", json!({"enumTypeId": "MCP_TYPE"}), json!({}));
    assert_eq!(found["isError"], false, "{found}");

    // a write: the link, the owner's decision in Moqui, the retry runs it once
    let arguments = json!({"enumTypeId": "MCP_TYPE", "description": "After"});
    let asked = ann.call("update_enum_type", arguments.clone(), json!({}));
    assert_eq!(asked["resultType"], "input_required", "{asked}");
    let url = asked["inputRequests"]["approval"]["params"]["url"]
        .as_str()
        .unwrap()
        .to_string();
    let conversation = url
        .strip_prefix("http://localhost/qapps?assist=")
        .expect("the drawer's link")
        .to_string();
    let request_state = asked["requestState"].as_str().unwrap().to_string();
    assert_eq!(description(&factory, "MCP_TYPE"), "Before");
    // another user's retry with the state is refused
    let stolen = bob.rpc(
        "tools/call",
        json!({"name": "update_enum_type", "arguments": arguments, "requestState": request_state,
            "_meta": meta(json!({"elicitation": {"url": {}}}))}),
    );
    assert_eq!(stolen.1["error"]["code"].as_i64(), Some(-32602), "{stolen:?}");
    // the owner opens the link: the drawer shows the call's conversation with its card
    let (cookie, session) = browser(address, "ann.mcp");
    let (status, _, shown) = exchange(
        address,
        &http_request(
            "GET",
            &format!("/assist/conversation?conversationId={conversation}"),
            &[
                ("Cookie", &cookie),
                ("Accept", "application/json"),
                ("X-CSRF-Token", &session),
            ],
            "",
        ),
    );
    assert_eq!(status, 200, "{shown}");
    let shown: Json = serde_json::from_str(&shown).unwrap();
    let card = &shown["pending"]["approvals"][0];
    assert_eq!(card["targetName"], "update#moqui.basic.EnumerationType", "{shown}");
    let approval_id = card["approvalId"].as_str().unwrap().to_string();
    assert_eq!(shown["activeRun"]["state"], "TASK_STATE_AUTH_REQUIRED", "{shown}");
    // the MCP client, a header login, cannot decide
    let decide = json!({"approvalId": approval_id, "decision": "approve"}).to_string();
    let bearer = format!("Bearer {}", ann.key);
    let (status, _, _) = exchange(
        address,
        &http_request(
            "POST",
            "/assist/decide",
            &[
                ("Authorization", &bearer),
                ("Accept", "application/json"),
                ("Content-Type", "application/json"),
            ],
            &decide,
        ),
    );
    assert!(
        status == 401 || status == 403,
        "a header login decides nothing: {status}"
    );
    // still pending: the retry that said it opened the link waits, then asks again with the same state
    let waited = ann.call(
        "update_enum_type",
        arguments.clone(),
        json!({"requestState": request_state, "inputResponses": {"approval": {"action": "accept"}}}),
    );
    assert_eq!(waited["resultType"], "input_required", "{waited}");
    assert_eq!(waited["requestState"], request_state.as_str());
    let (status, _, decided) = exchange(
        address,
        &http_request(
            "POST",
            "/assist/decide",
            &[
                ("Cookie", &cookie),
                ("Accept", "application/json"),
                ("Content-Type", "application/json"),
                ("X-CSRF-Token", &session),
            ],
            &decide,
        ),
    );
    assert_eq!(status, 200, "{decided}");
    assert_eq!(
        description(&factory, "MCP_TYPE"),
        "Before",
        "the decision does not run it; the retry does"
    );
    let ran = ann.call(
        "update_enum_type",
        arguments.clone(),
        json!({"requestState": request_state, "inputResponses": {"approval": {"action": "accept"}}}),
    );
    assert_eq!(
        (ran["resultType"].as_str(), ran["isError"].as_bool()),
        (Some("complete"), Some(false)),
        "{ran}"
    );
    assert_eq!(description(&factory, "MCP_TYPE"), "After");
    let replayed = ann.call(
        "update_enum_type",
        arguments.clone(),
        json!({"requestState": request_state}),
    );
    assert_eq!(replayed["content"], ran["content"], "a replay of the stored answer");

    if names.iter().any(|name| name == "screen") {
        screen_writes(&factory, &ann, address);
    }

    // the official SDK client, when a python with mcp 2.3.0 is named; CI without one skips it, loudly
    let python = std::env::var("MCP_SDK_PYTHON").unwrap_or_default();
    if python.is_empty() {
        eprintln!(
            "SKIPPED: the MCP SDK smoke check (tests/fixtures/mcp/smoke_mcp_sdk.py) did not run: MCP_SDK_PYTHON is \
             not set; docs/ai/MCP.md says how to make the venv"
        );
        return;
    }
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mcp/smoke_mcp_sdk.py");
    let output = std::process::Command::new(&python)
        .arg("-I")
        .arg(&script)
        .arg(format!("http://{address}"))
        .env("MCP_TOKEN", &ann.key)
        .env("MCP_OWNER_COOKIE", &cookie)
        .env("MCP_OWNER_CSRF", &session)
        .env("MCP_READ_TOOL", "find_enums")
        .env("MCP_READ_ARGS", json!({"enumTypeId": "MCP_TYPE"}).to_string())
        .env("MCP_WRITE_TOOL", "update_enum_type")
        .env(
            "MCP_WRITE_ARGS",
            json!({"enumTypeId": "MCP_SDK_TYPE", "description": "By the SDK"}).to_string(),
        )
        .output()
        .expect("the python of MCP_SDK_PYTHON runs");
    let printed = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    eprintln!("{printed}");
    assert!(output.status.success(), "the MCP SDK smoke script failed:\n{printed}");
    assert_eq!(description(&factory, "MCP_SDK_TYPE"), "By the SDK");
}

#[test]
fn the_mcp_server_is_off_by_default() {
    if !crate::common::own_process() {
        return;
    }
    let gate = start_with_conf_properties("mcp-off", None, "", &[]);
    let address = gate.server.address();
    for path in [
        "/mcp/server-card",
        "/.well-known/mcp.json",
        "/.well-known/ai-catalog.json",
        "/mcp/setup",
    ] {
        let (status, _, _) = exchange(address, &http_request("GET", path, &[], ""));
        assert_eq!(status, 404, "{path}");
    }
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": {"_meta": meta(json!({}))}})
        .to_string();
    let (status, _, _) = exchange(
        address,
        &http_request(
            "POST",
            "/mcp",
            &[
                ("Content-Type", "application/json"),
                ("MCP-Protocol-Version", "2026-07-28"),
                ("Mcp-Method", "server/discover"),
            ],
            &body,
        ),
    );
    assert_eq!(status, 404);
}

/// A loopback proxy that adds `Authorization` to each request it forwards to `target`, one request a connection: the
/// published conformance suite sends no credentials. Out: its address.
fn auth_proxy(target: SocketAddr, authorization: String) -> SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let authorization = authorization.clone();
            std::thread::spawn(move || {
                use std::io::{BufRead, BufReader, Read, Write};
                let mut reader = BufReader::new(client.try_clone().unwrap());
                let mut head = String::new();
                let mut length = 0_usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    if line == "\r\n" {
                        break;
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some(value) = lower.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap_or(0);
                    }
                    if !lower.starts_with("connection:") && !lower.starts_with("authorization:") {
                        head.push_str(&line);
                    }
                }
                let mut body = vec![0_u8; length];
                if reader.read_exact(&mut body).is_err() {
                    return;
                }
                head.push_str(&format!("Authorization: {authorization}\r\nConnection: close\r\n\r\n"));
                let Ok(mut server) = std::net::TcpStream::connect(target) else {
                    return;
                };
                let _ = server.write_all(head.as_bytes());
                let _ = server.write_all(&body);
                let mut answer = Vec::new();
                let _ = server.read_to_end(&mut answer);
                let mut client = client;
                let _ = client.write_all(&answer);
            });
        }
    });
    address
}

/// The scenarios of the published conformance suite (`@modelcontextprotocol/conformance` 0.2.0-alpha.12, required for
/// 2026-07-28) that hold for any server. The rest need its reference server's own tools, resources and prompts.
const CONFORMANCE: [&str; 4] = ["server-stateless", "tools-list", "dns-rebinding-protection", "caching"];

/// The checks of those scenarios that do not apply here, so their failure is expected: the diagnostic tools of the
/// suite's reference server. The caching hints of prompts and resources are checked since this server serves them.
const NOT_APPLICABLE: [&str; 4] = [
    "sep-2575-server-rejects-undeclared-capability",
    "sep-2575-missing-capability-http-400",
    "sep-2575-http-server-no-independent-requests-on-stream",
    "sep-2575-server-no-log-without-loglevel",
];

/// The `[check-id] STATUS` lines of the suite's output, its colors left out.
fn conformance_checks(printed: &str) -> Vec<(String, String)> {
    let mut plain = String::new();
    let mut chars = printed.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for c in chars.by_ref() {
                if c == 'm' {
                    break;
                }
            }
        } else {
            plain.push(c);
        }
    }
    plain
        .lines()
        .filter_map(|line| {
            let (_, rest) = line.split_once('[')?;
            let (id, rest) = rest.split_once(']')?;
            let status = rest.split_whitespace().next()?;
            matches!(status, "SUCCESS" | "FAILURE" | "SKIPPED" | "WARNING" | "INFO")
                .then(|| (id.trim().to_string(), status.to_string()))
        })
        .collect()
}

#[test]
fn the_published_conformance_suite_where_it_applies() {
    if !crate::common::own_process() {
        return;
    }
    // the suite's CLI (its node_modules/.bin/conformance, with Node 24 on the PATH); CI without one skips it, loudly
    let cli = std::env::var("MCP_CONFORMANCE").unwrap_or_default();
    if cli.is_empty() {
        eprintln!(
            "SKIPPED: the MCP conformance scenarios did not run: MCP_CONFORMANCE is not set; docs/ai/MCP.md says how to \
             install the suite"
        );
        return;
    }
    let gate = start_with_conf_properties("mcp-conformance", Some(DATA), CONF, &[]);
    let factory = Arc::clone(gate.server.factory());
    let proxy = auth_proxy(
        gate.server.address(),
        format!("Bearer {}", login_key(&factory, "ann.mcp")),
    );
    let results = std::env::temp_dir().join(format!("mcp-conformance-{}", std::process::id()));
    let mut failed = Vec::new();
    let mut passed = 0;
    for scenario in CONFORMANCE {
        let output = std::process::Command::new(&cli)
            .args([
                "server",
                "--url",
                &format!("http://{proxy}/mcp"),
                "--scenario",
                scenario,
            ])
            .args(["--spec-version", "2026-07-28"])
            .current_dir(std::env::temp_dir())
            .env("CONFORMANCE_RESULTS_DIR", &results)
            .output()
            .expect("the conformance CLI runs");
        let printed = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        eprintln!("--- {scenario}\n{printed}");
        let checks = conformance_checks(&printed);
        assert!(
            !checks.is_empty() || output.status.success(),
            "{scenario} ran no checks:\n{printed}"
        );
        for (id, status) in checks {
            match status.as_str() {
                "SUCCESS" => passed += 1,
                "FAILURE" if !NOT_APPLICABLE.contains(&id.as_str()) => failed.push(format!("{scenario}: {id}")),
                _ => {}
            }
        }
    }
    eprintln!("conformance: {passed} checks passed, {} failed", failed.len());
    assert!(passed > 0 && failed.is_empty(), "conformance checks failed: {failed:?}");
}

/// A `screen` press that saves, through MCP: held for its approval, approved in the owner's browser and run by the
/// retry; then handed off with Edit in screen, where the retry waits (not answering at once) until the user's own save.
fn screen_writes(factory: &Arc<ExecutionContextFactory>, ann: &Caller, address: SocketAddr) {
    let (cookie, session) = browser(address, "ann.mcp");
    let decide = |approval_id: &str, decision: &str| {
        let body = json!({"approvalId": approval_id, "decision": decision}).to_string();
        let (status, _, text) = exchange(
            address,
            &http_request(
                "POST",
                "/assist/decide",
                &[
                    ("Cookie", &cookie),
                    ("Accept", "application/json"),
                    ("Content-Type", "application/json"),
                    ("X-CSRF-Token", &session),
                ],
                &body,
            ),
        );
        assert_eq!(status, 200, "{decision}: {text}");
        serde_json::from_str::<Json>(&text).unwrap()
    };
    let save = |text: &str| json!({"go": "/apps/mcpscreens/Edit", "set": {"Description": text}, "do": "Save"});
    let accept = |state: &str| json!({"requestState": state, "inputResponses": {"approval": {"action": "accept"}}});

    // approved: the retry saves the exact held request
    let arguments = save("Saved through MCP");
    let asked = ann.call("screen", arguments.clone(), json!({}));
    assert_eq!(asked["resultType"], "input_required", "{asked}");
    let approval_id = asked["_meta"]["org.moqui/approval"]["approvalId"]
        .as_str()
        .unwrap()
        .to_string();
    let state = asked["requestState"].as_str().unwrap().to_string();
    assert_eq!(description(factory, "MCP_SCREEN"), "Before", "held, not saved");
    decide(&approval_id, "approve");
    let ran = ann.call("screen", arguments, accept(&state));
    assert_eq!(
        (ran["resultType"].as_str(), ran["isError"].as_bool()),
        (Some("complete"), Some(false)),
        "{ran}"
    );
    assert!(text(&ran).contains("session: "), "{ran}");
    assert_eq!(description(factory, "MCP_SCREEN"), "Saved through MCP");

    // Edit in screen: the retry waits for the user's own save instead of answering at once
    let arguments = save("Proposed through MCP");
    let asked = ann.call("screen", arguments.clone(), json!({}));
    assert_eq!(asked["resultType"], "input_required", "{asked}");
    let approval_id = asked["_meta"]["org.moqui/approval"]["approvalId"]
        .as_str()
        .unwrap()
        .to_string();
    let state = asked["requestState"].as_str().unwrap().to_string();
    let edited = decide(&approval_id, "edit");
    assert!(edited["handoffId"].is_string(), "{edited}");
    let started = std::time::Instant::now();
    let waited = ann.call("screen", arguments.clone(), accept(&state));
    assert_eq!(waited["resultType"], "input_required", "{waited}");
    assert!(
        started.elapsed() >= std::time::Duration::from_millis(1500),
        "a retry during a hand-off waits approval-wait-seconds: {:?}",
        started.elapsed()
    );
    let body = format!("enumTypeId=MCP_SCREEN&description=Saved+by+the+user&moquiSessionToken={session}");
    let (status, _, saved) = exchange(
        address,
        &http_request(
            "POST",
            "/apps/mcpscreens/Edit/updateEnumType",
            &[
                ("Cookie", &cookie),
                ("Content-Type", "application/x-www-form-urlencoded"),
                ("Accept", "application/json"),
            ],
            &body,
        ),
    );
    assert!(status < 400, "{status} {saved}");
    assert_eq!(description(factory, "MCP_SCREEN"), "Saved by the user");
    let resolved = ann.call("screen", arguments, accept(&state));
    assert_eq!(resolved["resultType"], "complete", "{resolved}");
    assert!(text(&resolved).contains("saved this write themselves"), "{resolved}");
}

/// The dev tools over MCP (plans/archive/design-dev-aide.md 13.6, P3): on a dev instance with the dev-aide loaded, a caller with a
/// Dev AIDE permission lists `artifact`, `source` and `check` beside the server's own read tools and calls each; a caller
/// without one does not see them.
#[cfg(feature = "devtools")]
#[test]
fn the_dev_tools_over_mcp() {
    if !crate::common::own_process() {
        return;
    }
    let security = include_str!("../../../../runtime/components/dev/dev-aide/data/DevAideSecurityData.xml").replace(
        "</entity-facade-xml>",
        r#"<moqui.security.UserGroupMember userGroupId="DEV_AIDE_USERS" userId="MCP_ANN" fromDate="1265184000000"/>
</entity-facade-xml>"#,
    );
    let dev_aide = std::fs::canonicalize(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime/components/dev/dev-aide"
    ))
    .unwrap();
    // the dev-aide's seed records inside the test's own data file
    let records = security
        .split_once("<entity-facade-xml type=\"seed\">")
        .map_or("", |(_, rest)| rest)
        .replace("</entity-facade-xml>", "");
    let data = DATA.replace("</entity-facade-xml>", &format!("{records}</entity-facade-xml>"));
    let gate = crate::common::start_with_conf_files_and_links(
        "mcp-dev",
        Some(&data),
        CONF,
        &[
            ("moqui_conf__instance__purpose", "dev"),
            ("moqui_conf__dev_aide__developed_default", "false"),
        ],
        &FILES,
        &[(dev_aide.to_str().unwrap(), "components/dev/dev-aide")],
    );
    let factory = Arc::clone(gate.server.factory());
    let address = gate.server.address();
    let ann = Caller {
        address,
        key: login_key(&factory, "ann.mcp"),
    };
    let bob = Caller {
        address,
        key: login_key(&factory, "bob.mcp"),
    };
    let names = |caller: &Caller| -> Vec<String> {
        let (status, listed) = caller.rpc("tools/list", json!({"_meta": meta(json!({}))}));
        assert_eq!(status, 200, "{listed}");
        listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_string))
            .collect()
    };
    let listed = names(&ann);
    for tool in ["artifact", "source", "check"] {
        assert!(listed.contains(&tool.to_string()), "{tool} in {listed:?}");
    }
    assert!(
        !names(&bob).contains(&"artifact".to_string()),
        "no Dev AIDE permission, no dev tools"
    );

    let found = ann.call(
        "artifact",
        json!({"action": "find", "text": "EnumerationType", "kinds": "entity"}),
        json!({}),
    );
    let found: Json = serde_json::from_str(&text(&found)).unwrap_or_else(|_| panic!("{found}"));
    assert_eq!(
        found["artifacts"][0]["id"], "entity:moqui.basic.EnumerationType",
        "{found}"
    );
    let file = found["artifacts"][0]["file"].as_str().unwrap().to_string();
    assert!(file.starts_with("component://"), "{found}");
    let described = ann.call(
        "artifact",
        json!({"action": "describe", "id": "entity:moqui.basic.EnumerationType"}),
        json!({}),
    );
    assert!(text(&described).contains("\"parts\""), "{described}");
    let source = ann.call(
        "source",
        json!({"artifact": "entity:moqui.basic.EnumerationType"}),
        json!({}),
    );
    let source: Json = serde_json::from_str(&text(&source)).unwrap();
    assert!(source["text"].as_str().unwrap().contains("EnumerationType"), "{source}");
    // a folder lists its files, and with grep searches them; a file outside the roots and a denied one are refused
    let read = |arguments: Json| text(&ann.call("source", arguments, json!({})));
    let folder: Json = serde_json::from_str(&read(json!({"file": "component://framework/entity"}))).unwrap();
    assert!(folder["text"].as_str().unwrap().contains("LlmEntities.xml"), "{folder}");
    let hits: Json = serde_json::from_str(&read(
        json!({"file": "component://framework/entity", "grep": "entity-name=\"LlmQuota\""}),
    ))
    .unwrap();
    assert_eq!(hits["matches"], 1, "{hits}");
    assert!(
        hits["text"].as_str().unwrap().contains("entity/LlmEntities.xml:"),
        "{hits}"
    );
    let lines: Json = serde_json::from_str(&read(
        json!({"file": "component://framework/entity/LlmEntities.xml", "grep": "entity-name=\"LlmQuota\"", "context": 1}),
    ))
    .unwrap();
    assert_eq!(lines["text"].as_str().unwrap().lines().count(), 3, "{lines}");
    let roots: Json = serde_json::from_str(&read(json!({}))).unwrap();
    assert!(!roots["roots"].as_array().unwrap().is_empty(), "{roots}");
    for refused in ["component://framework/../../../../../etc/passwd", "/etc/passwd"] {
        for arguments in [json!({"file": refused}), json!({"file": refused, "grep": "root"})] {
            assert!(read(arguments).starts_with("{\"error\""), "{refused}");
        }
    }
    let checked = ann.call(
        "check",
        json!({"file": file, "text": "<entities><entity entity-name=\"Bad\" package=\"x\"><relationship type=\"one\" related=\"no.Such\"/></entity></entities>"}),
        json!({}),
    );
    let checked: Json = serde_json::from_str(&text(&checked)).unwrap();
    let rules: Vec<&str> = checked["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|problem| problem["rule"].as_str())
        .collect();
    assert!(rules.contains(&"reference.entity"), "{checked}");
    assert!(rules.contains(&"upstream.edit"), "the framework is upstream: {checked}");

    another_project(&ann, &factory, address);

    // moqui check, refs and lsp with --server: a local file checked by the server, by its component location
    #[cfg(all(feature = "devtools", feature = "tui"))]
    {
        std::env::set_var("MOQUI_LOGIN_KEY", &ann.key);
        let remote = moqui_host::devtools_remote::Remote::connect(&format!("http://{address}")).unwrap();
        std::env::remove_var("MOQUI_LOGIN_KEY");
        let file = std::fs::canonicalize(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../runtime/components/dev/example/entity/ExampleEntities.xml"
        ))
        .unwrap();
        let text = std::fs::read_to_string(&file).unwrap().replacen(
            "related=\"moqui.basic.StatusItem\"",
            "related=\"no.Such\"",
            1,
        );
        let problems = remote.check(&file, &text).unwrap();
        assert!(
            problems
                .iter()
                .any(|problem| problem.rule == "reference.entity" && problem.path == file.display().to_string()),
            "{problems:?}"
        );
        let found = remote.find("EnumerationType", &["entity".to_string()], 5);
        assert_eq!(found[0].id, "entity:moqui.basic.EnumerationType", "{found:?}");
        assert!(
            found[0].path.ends_with("BasicEntities.xml"),
            "the local file of its location: {found:?}"
        );
        assert!(!remote.uses("entity:moqui.basic.EnumerationType").is_empty());
    }
}

/// A Java Moqui checkout in `dir`: Groovy sources in the framework (no component.xml, no conf) with an entity of its
/// own, and a component with an entity, a service and a screen whose transition calls it.
#[cfg(feature = "devtools")]
fn java_checkout_at(dir: &std::path::Path) {
    let write = |path: &str, text: &str| {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("framework/build.gradle", "");
    write("framework/src/main/groovy/org/moqui/Moqui.groovy", "class Moqui {}");
    write(
        "framework/entity/OlapEntities.xml",
        r#"<entities><entity entity-name="JavaOnlyFact" package="moqui.olap"><field name="factId" type="id" is-pk="true"/></entity></entities>"#,
    );
    write(
        &format!("runtime/{JAVA_COMPONENT}/fp-core/component.xml"),
        r#"<component name="fp-core"/>"#,
    );
    write(
        &format!("runtime/{JAVA_COMPONENT}/fp-core/entity/PicklistEntities.xml"),
        r#"<entities>
    <entity entity-name="PicklistBatch" package="fp.picklist">
        <field name="batchId" type="id" is-pk="true"/><field name="statusId" type="id"/>
    </entity>
    <entity entity-name="PicklistItem" package="fp.picklist">
        <field name="itemId" type="id" is-pk="true"/><field name="batchId" type="id"/>
    </entity>
</entities>"#,
    );
    write(
        &format!("runtime/{JAVA_COMPONENT}/fp-core/service/fp/BatchServices.xml"),
        r#"<services>
    <service verb="close" noun="Batch">
        <in-parameters><parameter name="batchId" required="true"/></in-parameters>
        <out-parameters><parameter name="statusId"/></out-parameters>
        <actions><entity-find-one entity-name="fp.picklist.PicklistBatch" value-field="batch"/></actions>
    </service>
</services>"#,
    );
    write(
        &format!("runtime/{JAVA_COMPONENT}/fp-core/screen/Batch/BatchDetails.xml"),
        &batch_screen("update#fp.picklist.PicklistBatch"),
    );
}

/// The fixture's screen, its transition calling `service`.
#[cfg(feature = "devtools")]
fn batch_screen(service: &str) -> String {
    format!(
        r#"<screen>
    <transition name="updateBatch">
        <actions><service-call name="{service}" in-map="[batchId:batchId]"/></actions>
        <default-response url="."/>
    </transition>
    <widgets/>
</screen>"#
    )
}

/// The dev tools about another project (plans/archive/design-dev-aide.md 13.6): a Java Moqui checkout named by its directory is
/// read on first use, answers refs, describe (an entity's fields, a service's parameters) and check, and a file
/// changed on disk changes the next answer with no restart; a relative or `..` path is refused.
#[cfg(feature = "devtools")]
fn another_project(ann: &Caller, factory: &Arc<ExecutionContextFactory>, address: SocketAddr) {
    let dir =
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("mcp-java-checkout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    java_checkout_at(&dir);
    let dir = std::fs::canonicalize(&dir).unwrap();
    let project = dir.display().to_string();
    let screen = dir.join(format!(
        "runtime/{JAVA_COMPONENT}/fp-core/screen/Batch/BatchDetails.xml"
    ));
    let answer = |arguments: Json| -> Json {
        let result = ann.call("artifact", arguments, json!({}));
        serde_json::from_str(&text(&result)).unwrap_or_else(|_| panic!("{result}"))
    };
    let used = |answer: &Json| -> Vec<String> {
        answer["refs"]
            .as_array()
            .unwrap_or_else(|| panic!("{answer}"))
            .iter()
            .filter_map(|row| {
                row["artifact"]["id"]
                    .as_str()
                    .map(|id| format!("{} {id}", row["how"].as_str().unwrap_or("")))
            })
            .collect()
    };
    let refs = || {
        answer(json!({"action": "refs", "direction": "out", "file": screen.display().to_string(), "project": project}))
    };
    // a Dev AIDE user who is no admin is refused another project on the host (SEC-DEV-82); ann is made one
    let refused = ann.call(
        "artifact",
        json!({"action": "refs", "direction": "out", "file": screen.display().to_string(), "project": project}),
        json!({}),
    );
    assert!(text(&refused).contains("read for an admin"), "{refused}");
    {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let facade = factory.entity().unwrap();
        moqui_core::user::internal_login_user("john.doe").unwrap();
        let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
        member.set("userGroupId", moqui_lib::object::Value::string("ADMIN"));
        member.set("userId", moqui_lib::object::Value::string("MCP_ANN"));
        member.set("fromDate", moqui_core::user::stamp_value(1_265_184_000_000));
        member.create(&facade).unwrap();
    }
    let first = refs();
    assert_eq!(first["project"]["layout"], "java", "{first}");
    assert!(
        // the entity-auto call resolves to the service derived from the entity
        used(&first).contains(&"service-call service:update#fp.picklist.PicklistBatch".to_string()),
        "{first}"
    );
    assert_eq!(
        first["refs"][0]["file"], "component://fp-core/screen/Batch/BatchDetails.xml",
        "{first}"
    );
    // its artifacts, not the server's
    let found = answer(json!({"action": "find", "text": "EnumerationType", "kinds": "entity", "project": project}));
    assert!(found["artifacts"].as_array().unwrap().is_empty(), "{found}");
    let entity = answer(json!({"action": "describe", "id": "entity:fp.picklist.PicklistBatch", "project": project}));
    // the fields; the services derived from the entity (entity-auto calls of it) are parts too
    let fields: Vec<&str> = entity["parts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|part| part["kind"] == "field")
        .filter_map(|part| part["name"].as_str())
        .collect();
    assert_eq!(fields, ["batchId", "statusId"], "{entity}");
    assert!(entity.get("side").is_none(), "no side in another project: {entity}");
    let service =
        answer(json!({"action": "describe", "id": "service:fp.BatchServices.close#Batch", "project": project}));
    assert_eq!(service["parameters"]["in"][0]["name"], "batchId", "{service}");
    assert_eq!(service["parameters"]["in"][0]["required"], true, "{service}");
    assert_eq!(service["parameters"]["out"][0]["name"], "statusId", "{service}");

    // changed on disk: the next answer has it, no restart
    std::fs::write(&screen, batch_screen("create#fp.picklist.PicklistItem")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(600));
    let second = refs();
    assert!(
        used(&second).contains(&"service-call service:create#fp.picklist.PicklistItem".to_string()),
        "{second}"
    );
    assert!(
        !used(&second).iter().any(|used| used.ends_with("PicklistBatch")),
        "{second}"
    );

    // the checks on the project's model: its entities resolve, the server's do not
    let checked = ann.call(
        "check",
        json!({"project": project, "file": "component://fp-core/entity/PicklistEntities.xml",
            "text": "<entities><entity entity-name=\"Bad\" package=\"x\"><relationship type=\"one\" related=\"moqui.basic.Enumeration\"/><relationship type=\"one\" related=\"fp.picklist.PicklistBatch\"/></entity></entities>"}),
        json!({}),
    );
    let checked: Json = serde_json::from_str(&text(&checked)).unwrap();
    let problems = checked["problems"].to_string();
    assert!(problems.contains("moqui.basic.Enumeration"), "{checked}");
    assert!(!problems.contains("fp.picklist.PicklistBatch"), "{checked}");

    // a checkout with a Gradle build and no sources yet is no Moqui project by its markers, and is one as Java
    let bare = dir.with_file_name(format!("mcp-java-bare-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&bare);
    java_checkout_at(&bare);
    std::fs::remove_dir_all(bare.join("framework/src")).unwrap();
    let bare = std::fs::canonicalize(&bare).unwrap();
    let bare_project = bare.display().to_string();
    let refused = ann.call(
        "artifact",
        json!({"action": "find", "text": "PicklistBatch", "project": bare_project}),
        json!({}),
    );
    assert_eq!(refused["isError"], true, "{refused}");
    let forced = answer(json!({"action": "find", "text": "PicklistBatch", "kinds": "entity",
        "project": bare_project, "projectLayout": "java"}));
    assert_eq!(forced["project"]["layout"], "java", "{forced}");
    assert_eq!(
        forced["artifacts"][0]["id"], "entity:fp.picklist.PicklistBatch",
        "{forced}"
    );

    // a path that is not plain and absolute is refused
    for bad in ["runtime", "/tmp/../etc"] {
        let result = ann.call(
            "artifact",
            json!({"action": "find", "text": "x", "project": bad}),
            json!({}),
        );
        assert_eq!(result["isError"], true, "{bad}: {result}");
    }

    // moqui refs --server URL --project DIR: the same answer through the CLI's client
    #[cfg(feature = "tui")]
    {
        std::env::set_var("MOQUI_LOGIN_KEY", &ann.key);
        let remote = moqui_host::devtools_remote::Remote::connect(&format!("http://{address}"))
            .unwrap()
            .with_project(&dir, false);
        std::env::remove_var("MOQUI_LOGIN_KEY");
        let answer = remote.file_refs(&screen, "out", "").unwrap();
        assert!(
            used(&answer).contains(&"service-call service:create#fp.picklist.PicklistItem".to_string()),
            "{answer}"
        );
        let found = remote.find("PicklistBatch", &["entity".to_string()], 5);
        assert_eq!(
            found[0].path,
            dir.join(format!("runtime/{JAVA_COMPONENT}/fp-core/entity/PicklistEntities.xml")),
            "{found:?}"
        );
        // --java goes to the server too
        std::env::set_var("MOQUI_LOGIN_KEY", &ann.key);
        let remote = moqui_host::devtools_remote::Remote::connect(&format!("http://{address}"))
            .unwrap()
            .with_project(&bare, true);
        std::env::remove_var("MOQUI_LOGIN_KEY");
        let found = remote.find("PicklistBatch", &["entity".to_string()], 5);
        assert_eq!(
            found.first().map(|row| row.id.as_str()),
            Some("entity:fp.picklist.PicklistBatch"),
            "{found:?}"
        );
    }
    #[cfg(not(feature = "tui"))]
    let _ = address;
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&bare);
}
