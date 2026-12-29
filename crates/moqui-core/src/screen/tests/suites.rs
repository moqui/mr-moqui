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

//! Suites of apps (`screen/suites.rs`): a house suite with a shell of its own, a work suite with the theme's, and an app of
//! neither. What the shell of a page offers and counts is its suite's, a user the hooks of two suites refuse is one neither lets the
//! person reach, a suite the user has no app of is none, and what a provider or a nested render sets for the user ends with it.

use std::collections::BTreeMap;
use std::path::PathBuf;

use moqui_lib::object::Value;
use serde_json::json;

use super::{basic, request, World};
use crate::context::{Error, ExecutionContext};
use crate::screen::shell::{run_in_app, AppContexts, ProviderApp};
use crate::screen::{serve_at, SUITE_HEADER};

const ROOT: &str = r#"<screen require-authentication="false">
    <transition name="shellData" read-only="true" begin-transaction="false"><actions><script><![CDATA[
        const shellData = sri.getShellData()
        if (shellData != null) ec.web.sendJsonResponse(shellData)
    ]]></script></actions><default-response type="none"/></transition>
    <transition name="shellSearch" read-only="true" begin-transaction="false"><actions><script><![CDATA[
        ec.web.sendJsonResponse(sri.getShellSearch(ec.web.parameters.text, null, null))
    ]]></script></actions><default-response type="none"/></transition>
    <transition name="ask" read-only="true" begin-transaction="false"><actions><script><![CDATA[
        ec.web.sendJsonResponse(ec.service.sync().name('test.Suites.ask#Hook').parameters({hook: ec.web.parameters.hook}).call())
    ]]></script></actions><default-response type="none"/></transition>
    <transition name="kinds" read-only="true" begin-transaction="false"><actions><script>
        ec.web.sendJsonResponse(sri.getShellProviders('quickCreate'))</script></actions><default-response type="none"/></transition>
    <subscreens default-item="apps"/>
    <widgets><subscreens-active/></widgets>
</screen>"#;

/// What a hook answers a page and the topics it leaves to the other shell; and the services of the apps.
const SERVICES: &str = r#"<services>
    <service verb="ask" noun="Hook" authenticate="false">
        <in-parameters><parameter name="hook"/></in-parameters>
        <out-parameters><parameter name="sources" type="List"/><parameter name="of" type="List"/><parameter name="refused" type="List"/>
            <parameter name="allowed" type="List"/>
            <parameter name="failed" type="Integer"/><parameter name="unavailable" type="Boolean"/>
            <parameter name="topics" type="List"/><parameter name="apps" type="List"/><parameter name="mode"/></out-parameters>
        <actions><script><![CDATA[
            const out = ec.service.sync().name('org.moqui.ui.ShellServices.call#Providers')
                .parameters({hook: hook, everySuite: ec.web.parameters.every === 'true', parameters: {userIdList: ['carol', 'dan', 'eve', 'sam']}}).disableAuthz().call() || {}
            const results = Array.from(out.results || [])
            sources = results.map((one) => one.sourceId)
            of = results.map((one) => one.of ?? null)
            refused = out.refusedUserIdList ?? null
            allowed = out.allowedUserIdList ?? null
            failed = Array.from(out.failedParts || []).length
            unavailable = out.unavailable
            topics = ec.service.sync().name('org.moqui.ui.ShellServices.get#OtherSuiteTopics').call().topicList
            apps = ec.service.sync().name('org.moqui.ui.ShellServices.get#OtherSuiteApps').call().appNameList
            mode = ec.user.context.mode ?? null
        ]]></script></actions>
    </service>
    <service verb="offer" noun="Visit" authenticate="false">
        <description>a kind for the first house alone</description>
        <in-parameters><parameter name="kind"/></in-parameters>
        <out-parameters><parameter name="offer" type="Boolean"/></out-parameters>
        <actions><script>offer = ec.user.context.mode == 'House:H1'</script></actions>
    </service>
    <service verb="enter" noun="House" authenticate="false">
        <in-parameters><parameter name="appName"/><parameter name="houseId"/></in-parameters>
        <out-parameters><parameter name="available" type="Boolean"/></out-parameters>
        <actions><script><![CDATA[
            available = ec.user.username != 'homeless'
            ec.user.context.mode = `${appName}:${houseId || 'any'}`
            ec.user.context.entered = (ec.user.context.entered || 0) + 1
        ]]></script></actions>
    </service>
    <service verb="get" noun="Of" authenticate="false">
        <out-parameters><parameter name="of"/></out-parameters>
        <actions><script>of = ec.user.context.mode ?? null; ec.user.context.mode = 'left behind'</script></actions>
    </service>
    <service verb="get" noun="HouseRefuses" authenticate="false">
        <description>the house app reaches its people alone, sam and dan, and says of sam, and of eve whom it refuses, that they may be
            reached</description>
        <in-parameters><parameter name="userIdList" type="List"/></in-parameters>
        <out-parameters><parameter name="refusedUserIdList" type="List"/><parameter name="allowedUserIdList" type="List"/></out-parameters>
        <actions><script>refusedUserIdList = Array.from(userIdList).filter((id) => !['sam', 'dan'].includes(id))
            allowedUserIdList = ['sam', 'eve', 'zoe']</script></actions>
    </service>
    <service verb="get" noun="WorkRefuses" authenticate="false">
        <description>the work app reaches its people alone: carol and dan</description>
        <in-parameters><parameter name="userIdList" type="List"/></in-parameters>
        <out-parameters><parameter name="refusedUserIdList" type="List"/></out-parameters>
        <actions><script>refusedUserIdList = Array.from(userIdList).filter((id) => !['carol', 'dan'].includes(id))</script></actions>
    </service>
    <service verb="get" noun="Down" authenticate="false">
        <in-parameters><parameter name="userIdList" type="List"/></in-parameters>
        <actions><script>throw new Error('the provider is down')</script></actions>
    </service>
    <service verb="search" noun="Mine" authenticate="false">
        <in-parameters><parameter name="text"/></in-parameters>
        <out-parameters><parameter name="rows" type="List"/></out-parameters>
        <actions><script>rows = [{title: `${text} of ${ec.user.context.mode || 'nobody'}`}]</script></actions>
    </service>
    <service verb="get" noun="ThemeCounts" authenticate="false">
        <in-parameters><parameter name="userId"/></in-parameters>
        <out-parameters><parameter name="counts" type="Map"/></out-parameters>
        <actions><script><![CDATA[
            counts = {today: 3, leaves: ec.service.sync().name('org.moqui.ui.ShellServices.get#OtherSuiteTopics')
                .parameters({userId: userId}).call().topicList}
        ]]></script></actions>
    </service>
    <service verb="get" noun="HouseCounts" authenticate="false">
        <in-parameters><parameter name="userId"/></in-parameters>
        <out-parameters><parameter name="counts" type="Map"/></out-parameters>
        <actions><script><![CDATA[
            counts = {today: 1, leaves: ec.service.sync().name('org.moqui.ui.ShellServices.get#OtherSuiteTopics')
                .parameters({userId: userId}).call().topicList}
        ]]></script></actions>
    </service>
</services>"#;

struct Suites {
    dir: PathBuf,
    world: World,
}

impl Drop for Suites {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// `House` of the suite house, which declares its shell; `Work` of the suite work; and `Maps` of none. bob may open them all,
/// carol the house's, dan the work's; homeless may open all and has nothing in the house.
fn suites(name: &str) -> Suites {
    let dir = std::env::temp_dir().join(format!("moqui-suites-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for path in ["Root", "Apps/House", "Apps/Work", "Apps/Maps", "service/test"] {
        std::fs::create_dir_all(dir.join(path)).unwrap();
    }
    let base = dir.to_string_lossy().into_owned();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text.replace("{dir}", &base)).unwrap();
    write("Root.xml", ROOT);
    write("service/test/Suites.xml", SERVICES);
    write(
        "Root/apps.xml",
        r#"<screen require-authentication="false"><subscreens default-item="Maps">
            <subscreens-item name="Work" menu-title="Work" menu-index="1" location="{dir}/Apps/Work.xml"/>
            <subscreens-item name="House" menu-title="House" menu-index="2" location="{dir}/Apps/House.xml"/>
            <subscreens-item name="Maps" menu-title="Maps" menu-index="3" location="{dir}/Apps/Maps.xml"/>
        </subscreens><widgets><subscreens-active/></widgets></screen>"#,
    );
    let app = |name: &str, top: &str, providers: &str| {
        write(
            &format!("Apps/{name}.xml"),
            &format!(
                r#"<screen require-authentication="true" default-menu-title="{name}">{top}
                    <transition name="ask" read-only="true" begin-transaction="false"><actions><script><![CDATA[
                        ec.web.sendJsonResponse(ec.service.sync().name('test.Suites.ask#Hook').parameters({{hook: ec.web.parameters.hook}}).call())
                    ]]></script></actions><default-response type="none"/></transition>
                    <transition name="shellData" read-only="true" begin-transaction="false"><actions><script>
                        ec.web.sendJsonResponse(sri.getShellData())</script></actions><default-response type="none"/></transition>
                    <transition name="everySuite" read-only="true" begin-transaction="false"><actions><script>
                        ec.web.sendJsonResponse(sri.getShellProviders('notificationTopics', true))</script></actions>
                        <default-response type="none"/></transition>
                    <transition name="markAll" begin-transaction="false"><actions><script><![CDATA[
                        ec.service.sync().name('org.moqui.ui.NotificationServices.mark#NotificationsViewed')
                            .parameters({{inboxEnumId: ec.web.parameters.inbox}}).disableAuthz().call()
                        ec.web.sendJsonResponse({{}})
                    ]]></script></actions><default-response type="none"/></transition>
                    <transition name="nested" read-only="true" begin-transaction="false"><actions><script><![CDATA[
                        const before = ec.user.context.mode ?? null
                        const text = ec.screen.makeRender().rootScreen('{{dir}}/Root.xml').screenPath('apps/House/List').renderMode('text').render()
                        ec.web.sendJsonResponse({{before: before, inside: text.trim(), after: ec.user.context.mode ?? null}})
                    ]]></script></actions><default-response type="none"/></transition>
                    <subscreens default-item="List">
                        <subscreens-item name="List" location="{{dir}}/Apps/{name}/List.xml"/>
                        <subscreens-item name="Create" menu-include="false" location="{{dir}}/Apps/{name}/List.xml"/>
                    </subscreens>
                    {providers}
                    <widgets><subscreens-active/></widgets></screen>"#
            ),
        );
        write(
            &format!("Apps/{name}/List.xml"),
            &format!(
                r#"<screen require-authentication="true" default-menu-title="List"><widgets>
                    <label text="{name} ${{ec.user.context.mode || 'none'}}"/></widgets></screen>"#
            ),
        );
    };
    app(
        "House",
        r#"<parameter name="houseId"/><always-actions><script>ec.user.context.mode = 'House page'</script></always-actions>"#,
        r#"<shell-providers suite="house" context-service="test.Suites.enter#House">
            <shell-suite tray-today="House/List" quick-create="House/Create" counts-service="test.Suites.get#HouseCounts"/>
            <quick-create kind="chore" label="Chore"/>
            <quick-create kind="visit" label="Visit" condition-service="test.Suites.offer#Visit" sequence="2"/>
            <palette-source group="Mine" label="Mine" service="test.Suites.search#Mine"/>
            <notification-topic topic="ChoreDue"/>
            <notification-topic topic="Mention"/>
            <record-lookup name="shared.lookup" service="test.Suites.get#Of"/>
            <record-lookup name="house.lookup" service="test.Suites.get#Of" sequence="2"/>
            <sms-consent name="house.consent" service="test.Suites.get#Of"/>
            <chat-target name="house.people" service="test.Suites.get#HouseRefuses"/>
            <call-target name="house.calls" service="test.Suites.get#Down"/>
        </shell-providers>"#,
    );
    app(
        "Work",
        "",
        r#"<shell-providers suite="work">
            <quick-create kind="task" label="Task"/>
            <palette-source group="Mine" label="Mine" service="test.Suites.search#Mine"/>
            <notification-topic topic="TaskDue"/>
            <notification-topic topic="Mention"/>
            <record-lookup name="shared.lookup" service="test.Suites.get#Of"/>
            <sms-consent name="work.consent" service="test.Suites.get#Of"/>
            <chat-target name="work.people" service="test.Suites.get#WorkRefuses"/>
            <call-target name="work.calls" service="test.Suites.get#WorkRefuses"/>
            <home-source name="work.home" service="test.Suites.get#Of"/>
        </shell-providers>"#,
    );
    app(
        "Maps",
        "",
        r#"<shell-providers><quick-create kind="place" label="Place" screen="Maps/List"/><notification-topic topic="Arrived"/>
        </shell-providers>"#,
    );
    let world = World::open(&format!(
        r#"<moqui-conf><webapp-list><webapp name="webroot"><root-screen host=".*" location="{base}/Root.xml"/></webapp></webapp-list>
            <artifact-execution-facade><artifact-execution type="AT_XML_SCREEN" authz-enabled="true"/></artifact-execution-facade></moqui-conf>"#
    ));
    for user in ["bob", "homeless"] {
        world.user(user, Some("BOTH"));
    }
    world.user("carol", Some("HOUSE"));
    world.user("dan", Some("WORK"));
    let location = |app: &str| dir.join(format!("Apps/{app}.xml")).to_string_lossy().into_owned();
    world.grant_screen("MAPS_ALL", "ALL_USERS", &location("Maps"), "AUTHZT_ALWAYS");
    for (id, group, app) in [
        ("HOUSE_BOTH", "BOTH", "House"),
        ("HOUSE_HOUSE", "HOUSE", "House"),
        ("WORK_BOTH", "BOTH", "Work"),
        ("WORK_WORK", "WORK", "Work"),
    ] {
        world.grant_screen(id, group, &location(app), "AUTHZT_ALWAYS");
    }
    for (sequence, kind, value) in [
        (1, "STRT_TRAY_TODAY", "Work/List"),
        (2, "STRT_TRAY_CHAT", "Work/List"),
        (3, "STRT_QUICK_CREATE", "Work/Create"),
        (4, "STRT_CHATTER_SCREEN", "Chatter"),
        (5, "STRT_SHELL_COUNTS_SERVICE", "test.Suites.get#ThemeCounts"),
    ] {
        let mut row = world.facade.make_value("moqui.screen.ScreenThemeResource").unwrap();
        row.set("screenThemeId", Value::string("DEFAULT_QUASAR"));
        row.set("sequenceNum", Value::I64(sequence));
        row.set("resourceTypeEnumId", Value::string(kind));
        row.set("resourceValue", Value::string(value));
        row.create(&world.facade).unwrap();
    }
    {
        let ctx = world.factory.new_context();
        let _entered = ctx.enter();
        let services = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../runtime/components/base/framework/service/org/moqui/ui");
        let failures = crate::service::lint(&[
            dir.join("service/test/Suites.xml"),
            services.join("ShellServices.xml"),
            services.join("NotificationServices.xml"),
        ])
        .unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    Suites { dir, world }
}

impl Suites {
    fn root(&self) -> String {
        self.dir.join("Root.xml").to_string_lossy().into_owned()
    }

    /// The JSON a request of `user` answers, with the suite its page names in the header.
    fn get(&self, user: &str, path: &str, suite: Option<&str>, query: &[(&str, &str)]) -> serde_json::Value {
        let mut get = request("GET", path);
        for (name, value) in query {
            get.query.push(((*name).to_string(), (*value).to_string()));
        }
        get.set_header("authorization", basic(user));
        if let Some(suite) = suite {
            get.set_header(SUITE_HEADER, suite);
        }
        let response = serve_at(&self.world.factory, get, &self.root());
        assert_eq!(response.status, 200, "{path}: {}", response.body_text());
        serde_json::from_str(&response.body_text()).unwrap()
    }

    fn ask(&self, user: &str, path: &str, suite: Option<&str>, hook: &str) -> serde_json::Value {
        self.get(user, path, suite, &[("hook", hook)])
    }
}

fn names(list: &serde_json::Value, key: &str) -> Vec<String> {
    let list = list.as_array().unwrap_or_else(|| panic!("not a list: {list}"));
    list.iter()
        .map(|item| item[key].as_str().unwrap_or("").to_string())
        .collect()
}

/// The shell data of the root screen has every app with its suite and each suite's own shell and counts; a screen of a suite's app gets
/// its suite's apps and those of none, and the other suite's topics are counted only there.
#[test]
fn the_shell_data_says_the_suite_of_each_app_and_the_shell_and_counts_of_each_suite() {
    let suites = suites("data");
    let data = suites.get("bob", "/shellData", None, &[]);
    assert_eq!(names(&data["apps"], "name"), ["Work", "House", "Maps"]);
    assert_eq!(names(&data["apps"], "suite"), ["work", "house", ""]);
    assert_eq!(data["shell"]["trayToday"], "/qapps/Work/List");
    let house = &data["suites"]["house"];
    assert_eq!(house["shell"]["trayToday"], "/qapps/House/List", "{house}");
    assert_eq!(house["shell"]["trayChat"], json!(null), "not the theme's");
    assert_eq!(house["shell"]["chatterScreen"], "Chatter", "a name every app root has");
    assert!(
        data["suites"].get("work").is_none(),
        "the work suite has the theme's shell"
    );
    // a kind with no screen opens its own suite's quick-create screen
    let create = |app: usize| data["apps"][app]["providers"]["quickCreate"][0]["url"].clone();
    assert!(
        create(0).as_str().unwrap().starts_with("/qapps/Work/Create"),
        "{}",
        create(0)
    );
    assert!(
        create(1).as_str().unwrap().starts_with("/qapps/House/Create"),
        "{}",
        create(1)
    );
    // a topic of both is counted in both
    assert_eq!(data["counts"], json!({"today": 3, "leaves": ["ChoreDue"]}));
    assert_eq!(house["counts"], json!({"today": 1, "leaves": ["TaskDue"]}));

    let listed = |user: &str, path: &str, suite: Option<&str>| {
        names(&suites.get(user, path, suite, &[])["apps"], "name").join(",")
    };
    assert_eq!(listed("bob", "/apps/Work/shellData", None), "Work,Maps");
    assert_eq!(listed("bob", "/apps/House/shellData", None), "House,Maps");
    // the app's own suite, whatever the header says; an app of none has the suite the person came from
    assert_eq!(listed("bob", "/apps/House/shellData", Some("work")), "House,Maps");
    assert_eq!(listed("bob", "/apps/Maps/shellData", Some("house")), "House,Maps");
    assert_eq!(listed("bob", "/apps/Maps/shellData", None), "Work,House,Maps");
    // a list over all the user's apps, as the launcher has
    assert_eq!(listed("bob", "/apps/House/everySuite", None), "Work,House,Maps");
    assert_eq!(listed("dan", "/apps/Work/everySuite", None), "Work,Maps");
    // a suite the user has no app of, or that is none, leaves nothing out and gives nothing
    assert_eq!(listed("dan", "/apps/Maps/shellData", Some("house")), "Work,Maps");
    assert_eq!(listed("bob", "/apps/Maps/shellData", Some("castle")), "Work,House,Maps");

    // who has one suite has nothing of the other
    let work = suites.get("dan", "/shellData", None, &[]);
    assert_eq!(work["suites"], json!({}));
    assert_eq!(work["counts"], json!({"today": 3, "leaves": []}));
    let house = suites.get("carol", "/shellData", None, &[]);
    assert_eq!(names(&house["apps"], "name"), ["House", "Maps"]);
    assert_eq!(house["suites"]["house"]["counts"]["leaves"], json!([]));
}

/// Of a source two suites register, a search from a page of each runs that suite's, as its app and with what its context service set.
#[test]
fn a_search_asks_the_sources_of_the_suite_before_one_is_taken_of_two() {
    let suites = suites("search");
    let found = |user: &str, suite: Option<&str>| {
        let found = suites.get(user, "/shellSearch", suite, &[("text", "milk")]);
        found["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|group| names(&group["rows"], "title"))
            .collect::<Vec<_>>()
            .join(",")
    };
    assert_eq!(found("bob", Some("house")), "milk of House:any");
    assert_eq!(found("bob", Some("work")), "milk of nobody");
    assert_eq!(found("bob", None), "milk of nobody", "the first app's");
    assert_eq!(found("dan", Some("house")), "milk of nobody");
}

/// A hook's providers are those of the page's suite. A provider begins with what its context service sets, not with what another
/// suite's page or the provider before it left, and the caller goes on with its own.
#[test]
fn a_hook_asks_the_providers_of_the_suite_each_with_its_own_context() {
    let suites = suites("hooks");
    let work = suites.ask("bob", "/apps/Work/ask", None, "record-lookup");
    assert_eq!(work["sources"], json!(["shared.lookup"]));
    assert_eq!(work["of"], json!([null]));
    assert_eq!(work["mode"], json!(null));
    let house = suites.ask("bob", "/apps/House/ask", None, "record-lookup");
    assert_eq!(house["sources"], json!(["shared.lookup", "house.lookup"]));
    assert_eq!(house["of"], json!(["House:any", "House:any"]), "{house}");
    assert_eq!(house["mode"], "House page", "the page's own is back");
    assert_eq!(
        (&work["topics"], &house["topics"]),
        (&json!(["ChoreDue"]), &json!(["TaskDue"]))
    );
    let left_out =
        |user: &str, path: &str, suite: Option<&str>| suites.ask(user, path, suite, "home-source")["apps"].clone();
    assert_eq!((&work["apps"], &house["apps"]), (&json!(["House"]), &json!(["Work"])));
    assert_eq!(left_out("bob", "/ask", Some("house")), json!(["Work"]));
    assert_eq!(left_out("bob", "/ask", None), json!([]));
    assert_eq!(left_out("dan", "/ask", Some("house")), json!([]));
    // what a number's owner agreed to is asked of every suite, and the work provider sees nothing of the house's page
    let consent = suites.ask("bob", "/apps/House/ask", None, "sms-consent");
    assert_eq!(consent["sources"], json!(["work.consent", "house.consent"]));
    assert_eq!(consent["of"], json!([null, "House:any"]));
    // what is of no suite asks them all, each with its own context; whom a page may reach is still its suite's to say
    let every = |hook: &str| {
        let query = [("hook", hook), ("every", "true")];
        suites.get("bob", "/apps/Maps/ask", Some("house"), &query)
    };
    let all = every("home-source");
    assert_eq!((&all["sources"], &all["of"]), (&json!(["work.home"]), &json!([null])));
    // one that apps of two suites register is each suite's own
    let both = every("record-lookup");
    assert_eq!(
        both["sources"],
        json!(["shared.lookup", "shared.lookup", "house.lookup"])
    );
    assert_eq!(both["of"], json!([null, "House:any", "House:any"]));
    let reached = suites.ask("bob", "/apps/Maps/ask", Some("house"), "chat-target");
    assert_eq!(reached["refused"], json!(["carol", "eve"]));
    assert_eq!(every("chat-target")["refused"], reached["refused"]);
    // the house the page names in its header
    let mut named = request("GET", "/apps/House/ask");
    named.query.push(("hook".to_string(), "record-lookup".to_string()));
    named.set_header("authorization", basic("bob"));
    named.set_header(crate::screen::PAGE_PARAMETERS_HEADER, "houseId=H1&other=x");
    let named: serde_json::Value =
        serde_json::from_str(&serve_at(&suites.world.factory, named, &suites.root()).body_text()).unwrap();
    assert_eq!(named["of"], json!(["House:H1", "House:H1"]));
    // a page of a suite whose hook only the other suite answers has none
    let none = suites.ask("bob", "/apps/House/ask", None, "home-source");
    assert_eq!((&none["sources"], &none["unavailable"]), (&json!([]), &json!(true)));
    // an app with nothing for the user now
    let none = suites.ask("homeless", "/apps/House/ask", None, "record-lookup");
    assert_eq!((&none["sources"], &none["unavailable"]), (&json!([]), &json!(true)));
    assert_eq!(none["failed"], 0);
}

/// A kind with a condition is asked for what the page was opened for, and what a session keeps is of that page.
#[test]
fn a_kind_with_a_condition_follows_what_the_page_was_opened_for() {
    let suites = suites("kinds");
    let mut session = super::authc::Session::default();
    let mut get = |path: &str, house: &str| {
        let mut get = request("GET", path);
        match &session.cookie {
            Some(cookie) => get.session_cookie = Some(cookie.clone()),
            None => get.set_header("authorization", basic("bob")),
        }
        if !house.is_empty() {
            get.set_header(crate::screen::PAGE_PARAMETERS_HEADER, format!("houseId={house}"));
        }
        let response = serve_at(&suites.world.factory, get, &suites.root());
        session.follow(&response);
        assert_eq!(response.status, 200, "{}", response.body_text());
        let data: serde_json::Value = serde_json::from_str(&response.body_text()).unwrap();
        let apps = data["apps"].clone();
        (names(&apps[1]["providers"]["quickCreate"], "kind").join(","), apps)
    };
    // in this order: the second and the last find what the first kept
    for path in ["/shellData", "/kinds"] {
        for (house, kinds) in [
            ("", "chore"),
            ("H1", "chore,visit"),
            ("H2", "chore"),
            ("H1", "chore,visit"),
            ("", "chore"),
        ] {
            assert_eq!(get(path, house).0, kinds, "{path} {house}");
        }
    }
    let apps = get("/shellData", "").1;
    assert_eq!(
        (&apps[0]["followsPage"], &apps[1]["followsPage"]),
        (&json!(null), &json!(true))
    );
}

/// All of an inbox, and all there are, marked on a page of a suite leave what is of another suite's shell.
#[test]
fn marking_all_read_leaves_the_notifications_of_another_suites_shell() {
    let suites = suites("mark");
    let facade = &suites.world.facade;
    {
        let ctx = suites.world.factory.new_context();
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        for (topic, inbox) in [
            ("ChoreDue", "NinUpdates"),
            ("TaskDue", "NinUpdates"),
            ("Mention", "NinNotifications"),
        ] {
            let mut row = facade.make_value("moqui.security.user.NotificationTopic").unwrap();
            row.set("topic", Value::string(topic));
            row.set("inboxEnumId", Value::string(inbox));
            row.create(facade).unwrap();
        }
    }
    let send = |topic: &str| {
        let ctx = suites.world.factory.new_context();
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        let mut note = crate::notify::NotificationMessage::new();
        note.topic(topic).user_id("bob").title(topic).persist(true);
        note.send().unwrap();
    };
    let unread = || {
        let ctx = suites.world.factory.new_context();
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        let find = facade.find("moqui.security.user.NotificationMessageByUser").unwrap();
        let rows = find
            .eq("userId", Value::string("bob"))
            .eq("viewedDate", Value::Null)
            .order_by("topic", false)
            .list()
            .unwrap();
        let topics = rows
            .iter()
            .filter_map(|row| row.get("topic").map(moqui_lib::object::to_plain_string));
        topics.collect::<Vec<_>>().join(",")
    };
    let mark = |app: &str, inbox: &str| {
        let mut post = request("POST", &format!("/apps/{app}/markAll"));
        post.set_header("content-type", "application/x-www-form-urlencoded");
        post.body = format!("inbox={inbox}").into_bytes();
        post.set_header("authorization", basic("bob"));
        let response = serve_at(&suites.world.factory, post, &suites.root());
        assert_eq!(response.status, 200, "{}", response.body_text());
    };
    for topic in ["ChoreDue", "TaskDue", "Mention"] {
        send(topic);
    }
    mark("Work", "NinUpdates");
    assert_eq!(unread(), "ChoreDue,Mention", "the inbox's, but for the house's");
    send("TaskDue");
    mark("House", "");
    assert_eq!(unread(), "TaskDue", "all but the work's");
}

/// The counts sent to a user have those of the theme's shell and, by its name, of the suite with its own.
#[test]
fn the_counts_sent_are_of_each_suite_of_the_user() {
    let suites = suites("sent");
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let keep = std::sync::Arc::clone(&seen);
    // a user of its own: the subscription hears the other tests' too
    let user = format!("sent{}", std::process::id());
    suites.world.user(&user, Some("BOTH"));
    let told = user.clone();
    let _subscription = crate::notify::subscribe(
        crate::notify::NOTIFICATION_MESSAGE,
        std::sync::Arc::new(move |message| {
            let body = &message.body;
            let is_for = body["userIds"].as_array().is_some_and(|ids| ids.contains(&json!(told)));
            if is_for && body["topic"] == "shellCounts" {
                keep.lock().unwrap().push(body["message"].clone());
            }
        }),
    )
    .unwrap();
    let ctx = suites.world.factory.new_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let parameters = BTreeMap::from([("userIdList".to_string(), Value::string(&user))]);
    crate::service::sync("org.moqui.ui.ShellServices.publish#ShellCounts", &parameters).unwrap();
    let started = std::time::Instant::now();
    while seen.lock().unwrap().is_empty() && started.elapsed() < std::time::Duration::from_secs(5) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(
        *seen.lock().unwrap(),
        [json!({"today": 3, "leaves": ["ChoreDue"], "suites": {"house": {"today": 1, "leaves": ["TaskDue"]}}})]
    );
}

/// Whom two suites refuse. On a page of one its own providers decide; with none said, only whom both refuse. A suite named falsely takes
/// no refusal away: one the user has no app of is as none, and one whose hook has no provider leaves every provider asked.
#[test]
fn a_person_is_reached_in_the_suite_that_knows_them() {
    let suites = suites("reach");
    let refused = |user: &str, path: &str, suite: Option<&str>, hook: &str| {
        suites.ask(user, path, suite, hook)["refused"].clone()
    };
    assert_eq!(
        refused("bob", "/apps/Work/ask", None, "chat-target"),
        json!(["eve", "sam"])
    );
    assert_eq!(
        refused("bob", "/apps/House/ask", None, "chat-target"),
        json!(["carol", "eve"])
    );
    assert_eq!(
        refused("bob", "/ask", Some("work"), "chat-target"),
        json!(["eve", "sam"])
    );
    assert_eq!(refused("bob", "/ask", None, "chat-target"), json!(["eve"]));
    assert_eq!(
        refused("dan", "/ask", Some("house"), "chat-target"),
        json!(["eve", "sam"])
    );
    assert_eq!(
        refused("carol", "/ask", Some("work"), "chat-target"),
        json!(["carol", "eve"])
    );
    // a provider that fails refuses all in its suite, and only there
    assert_eq!(
        refused("bob", "/apps/House/ask", None, "call-target"),
        json!(["carol", "dan", "eve", "sam"])
    );
    assert_eq!(refused("bob", "/ask", None, "call-target"), json!(["eve", "sam"]));
    // so does the app that has nothing for the user now
    assert_eq!(
        refused("homeless", "/apps/House/ask", None, "chat-target"),
        json!(["carol", "dan", "eve", "sam"])
    );
    // whom a provider names as somebody who may be reached, unless its own suite refuses them; not to refuse says nothing
    let allowed = |path: &str, suite: Option<&str>, hook: &str| suites.ask("bob", path, suite, hook)["allowed"].clone();
    assert_eq!(allowed("/apps/House/ask", None, "chat-target"), json!(["sam"]));
    assert_eq!(allowed("/ask", None, "chat-target"), json!(["sam"]));
    assert_eq!(allowed("/apps/Work/ask", None, "chat-target"), json!([]));
    assert_eq!(allowed("/apps/House/ask", None, "call-target"), json!([]));
    // other hooks answer none
    assert_eq!(refused("bob", "/ask", None, "record-lookup"), json!(null));

    // work done as the user from another's page has no page: either suite lets them reach the person
    let ctx = suites.world.factory.new_context();
    let _entered = ctx.enter();
    let _page = ctx.enter_page_suite(Some("work".to_string()));
    let refused = crate::user::as_user("bob", || {
        let parameters = BTreeMap::from([
            ("hook".to_string(), Value::string("chat-target")),
            (
                "parameters".to_string(),
                moqui_lib::json::from_json(&json!({"userIdList": ["carol", "eve", "sam"]})),
            ),
        ]);
        crate::service::sync("org.moqui.ui.ShellServices.call#Providers", &parameters).unwrap()["refusedUserIdList"]
            .clone()
    });
    assert_eq!(refused, Some(Value::List(vec![Value::string("eve")])));
}

/// A suite with no provider of a refusal hook does not answer for the other's.
#[test]
fn a_suite_without_a_refusal_provider_leaves_the_other_suites_asked() {
    let suites = suites("fallback");
    let house = suites.dir.join("Apps/House.xml");
    let text = std::fs::read_to_string(&house).unwrap();
    let line = r#"<chat-target name="house.people" service="test.Suites.get#HouseRefuses"/>"#;
    assert!(text.contains(line));
    std::fs::write(&house, text.replace(line, "")).unwrap();
    let asked = suites.ask("bob", "/apps/House/ask", None, "chat-target");
    assert_eq!(asked["refused"], json!(["eve", "sam"]));
}

/// What a body sets in the user context ends with it, after an answer, an error and a panic; a render within a request leaves the
/// request's own as it was.
#[test]
fn the_user_context_is_the_callers_again_whatever_ran_inside() {
    let suites = suites("restore");
    let nested = suites.get("bob", "/apps/Work/nested", None, &[]);
    assert_eq!(nested["before"], json!(null));
    assert!(
        nested["inside"].as_str().unwrap().contains("House House page"),
        "{nested}"
    );
    assert_eq!(nested["after"], json!(null));

    let ctx = suites.world.factory.new_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    ctx.user_context().insert("mode".to_string(), Value::string("mine"));
    let mode = || ExecutionContext::with_current(|ec| ec.user_context().get("mode").cloned()).flatten();
    let other = || {
        ExecutionContext::with_current(|ec| ec.user_context().insert("mode".to_string(), Value::string("other")));
    };
    let app = ProviderApp::default();
    let contexts = AppContexts::default();
    let answer = run_in_app(&app, &contexts, || {
        other();
        Ok(mode())
    });
    assert_eq!(answer.unwrap().flatten(), Some(Value::string("other")));
    assert_eq!(mode(), Some(Value::string("mine")));
    let failed = run_in_app(&app, &contexts, || -> Result<(), Error> {
        other();
        Err(Error::new("down"))
    });
    assert!(failed.is_err());
    assert_eq!(mode(), Some(Value::string("mine")));
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_in_app(&app, &contexts, || -> Result<(), Error> {
            other();
            panic!("a provider that panics");
        })
    }));
    assert!(panicked.is_err());
    assert_eq!(mode(), Some(Value::string("mine")));
}
