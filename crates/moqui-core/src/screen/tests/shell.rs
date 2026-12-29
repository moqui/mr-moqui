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

//! The suite shell's data (`shellData`, `sri.getShellData`), the palette search (`shellSearch`, `sri.getShellSearch`)
//! and `org.moqui.ui.ShellServices`: the apps the user may open with their menus and `<shell-providers>`, an app root
//! that fails logged and left out, the palette sources of those apps only, a failing source logged and left out, the
//! theme values of the user's qapps theme, and the counts sent on the `shellCounts` topic, coalesced per user.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::object::Value;
use serde_json::json;

use super::{basic, request, stamp, World};
use crate::screen::serve_at;

fn screen_authz_conf() -> &'static str {
    "<moqui-conf><artifact-execution-facade><artifact-execution type=\"AT_XML_SCREEN\" authz-enabled=\"true\"/></artifact-execution-facade></moqui-conf>"
}

/// A root screen with the `shellData` and `shellSearch` transitions of webroot.xml, and its apps root.
const ROOT: &str = r#"<screen require-authentication="false">
    <transition name="shellData" read-only="true" begin-transaction="false"><actions><script><![CDATA[
        const shellData = sri.getShellData()
        if (shellData != null) ec.web.sendJsonResponse(shellData)
    ]]></script></actions><default-response type="none"/></transition>
    <transition name="shellProviders" read-only="true" begin-transaction="false"><actions><script><![CDATA[
        const kind = ec.web.parameters.kind
        // twice in one request: the second is the kept one
        const first = sri.getShellProviders(kind)
        const again = sri.getShellProviders(kind)
        ec.web.sendJsonResponse({first: first, same: JSON.stringify(first) === JSON.stringify(again)})
    ]]></script></actions><default-response type="none"/></transition>
    <transition name="savePreference"><actions><script><![CDATA[
        ec.user.setPreference('SHELL_DENSITY', 'compact')
        ec.user.setPreference('KEYMAP', '{"global": {"palette": "Mod+É"}}')
        ec.web.sendJsonResponse({saved: true})
    ]]></script></actions><default-response type="none"/></transition>
    <transition name="shellSearch" read-only="true" begin-transaction="false"><actions><script><![CDATA[
        const params = ec.web.parameters
        const found = sri.getShellSearch(params.text, params.groups, params.limit)
        if (found != null) ec.web.sendJsonResponse(found)
    ]]></script></actions><default-response type="none"/></transition>
    <transition name="providers" read-only="true" begin-transaction="false"><actions><script><![CDATA[
        const params = ec.web.parameters
        const out = ec.service.sync().name('org.moqui.ui.ShellServices.call#Providers').parameters({hook: params.hook,
            mutation: params.mutation == 'true', sourceId: params.sourceId || null, parameters: {text: 'hello'}}).disableAuthz().call() || {}
        const errors = ec.message.hasError() ? ec.message.errorsString : ''
        ec.message.clearErrors()
        ec.web.sendJsonResponse({results: out.results || [], failedParts: out.failedParts || [], unavailable: out.unavailable, errors: errors})
    ]]></script></actions><default-response type="none"/></transition>
    <transition name="reach" read-only="true" begin-transaction="false"><actions><script><![CDATA[
        const out = ec.service.sync().name('test.Shell.call#Reach').call() || {}
        const errors = ec.message.hasError() ? ec.message.errorsString : ''
        ec.message.clearErrors()
        ec.web.sendJsonResponse({results: out.results || [], errors: errors})
    ]]></script></actions><default-response type="none"/></transition>
    <subscreens default-item="apps"/>
    <widgets><subscreens-active/></widgets>
</screen>"#;

/// The palette sources, the today source and the counts services the providers and themes name.
const SERVICES: &str = r#"<services>
    <service verb="get" noun="Counts" authenticate="false">
        <in-parameters><parameter name="userId"/></in-parameters>
        <out-parameters><parameter name="counts" type="Map"/></out-parameters>
        <actions><script>counts = {today: 3, chat: 1, user: userId}</script></actions>
    </service>
    <service verb="get" noun="OtherCounts" authenticate="false">
        <in-parameters><parameter name="userId"/></in-parameters>
        <out-parameters><parameter name="counts" type="Map"/></out-parameters>
        <actions><script>counts = {other: true}</script></actions>
    </service>
    <service verb="get" noun="ZonedCounts">
        <description>authenticate and authorization as a Mantle service has them: no app's authorization covers it</description>
        <in-parameters><parameter name="userId"/></in-parameters>
        <out-parameters><parameter name="counts" type="Map"/></out-parameters>
        <actions><script>counts = {zone: ec.user.timeZone, locale: ec.user.locale, user: userId}</script></actions>
    </service>
    <service verb="get" noun="IdiomCounts" authenticate="false">
        <description>the Java idiom of Mantle's get#ShellCounts: off for the reads, on again after only if it was on</description>
        <in-parameters><parameter name="userId"/></in-parameters>
        <out-parameters><parameter name="counts" type="Map"/></out-parameters>
        <actions><script><![CDATA[
            const wasDisabled = ec.artifactExecution.disableAuthz()
            try { counts = {idiom: true, wasDisabled: wasDisabled} } finally { if (!wasDisabled) ec.artifactExecution.enableAuthz() }
        ]]></script></actions>
    </service>
    <service verb="get" noun="BadCounts" authenticate="false">
        <in-parameters><parameter name="userId"/></in-parameters>
        <out-parameters><parameter name="counts" type="Map"/></out-parameters>
        <actions><script>throw new Error('the counts are down')</script></actions>
    </service>
    <service verb="get" noun="InboxOne" authenticate="false">
        <in-parameters><parameter name="text"/></in-parameters>
        <out-parameters><parameter name="threadList" type="List"/><parameter name="stack"/></out-parameters>
        <actions><script>threadList = [{itemId: 'one-1', subject: text}]; stack = ec.artifactExecution.getStackNameString()</script></actions>
    </service>
    <service verb="get" noun="InboxDown" authenticate="false">
        <in-parameters><parameter name="text"/></in-parameters>
        <actions><script>throw new Error('the inbox is down')</script></actions>
    </service>
    <service verb="get" noun="InboxSecret" authenticate="false">
        <in-parameters><parameter name="text"/></in-parameters>
        <out-parameters><parameter name="threadList" type="List"/></out-parameters>
        <actions><script>threadList = [{itemId: 'secret-1'}]</script></actions>
    </service>
    <service verb="search" noun="Records" authenticate="false">
        <in-parameters><parameter name="text"/><parameter name="limit" type="Integer"/><parameter name="docTypes" type="List"/>
            <parameter name="idMatch" type="Boolean"/></in-parameters>
        <out-parameters><parameter name="rows" type="List"/><parameter name="moreUrl"/></out-parameters>
        <actions><script><![CDATA[
            rows = []
            for (let i = 0; i < 10; i++) rows.push({title: text + ' ' + i, subtitle: (docTypes || []).join(',') + (idMatch ? ' id' : ''),
                icon: 'sym_o_label', url: '/qapps/open/List?i=' + i})
            moreUrl = '/qapps/open/List?text=' + text
        ]]></script></actions>
    </service>
    <service verb="search" noun="Stack" authenticate="false">
        <in-parameters><parameter name="text"/><parameter name="limit" type="Integer"/><parameter name="docTypes" type="List"/>
            <parameter name="idMatch" type="Boolean"/></in-parameters>
        <out-parameters><parameter name="rows" type="List"/></out-parameters>
        <actions><script>rows = [{title: 'stack', subtitle: ec.artifactExecution.getStackNameString()}]</script></actions>
    </service>
    <service verb="search" noun="Ids" authenticate="false">
        <in-parameters><parameter name="text"/><parameter name="limit" type="Integer"/><parameter name="docTypes" type="List"/>
            <parameter name="idMatch" type="Boolean"/></in-parameters>
        <out-parameters><parameter name="rows" type="List"/></out-parameters>
        <actions><script>rows = [{title: 'Order ' + text, subtitle: idMatch ? 'id' : 'text', url: '/qapps/open/List?id=' + text}]</script></actions>
    </service>
    <service verb="search" noun="Fail" authenticate="false">
        <in-parameters><parameter name="text"/></in-parameters>
        <out-parameters><parameter name="rows" type="List"/></out-parameters>
        <actions><script>throw new Error('the source is down')</script></actions>
    </service>
    <service verb="search" noun="Empty" authenticate="false">
        <in-parameters><parameter name="text"/></in-parameters>
        <out-parameters><parameter name="rows" type="List"/></out-parameters>
        <actions><script>rows = []</script></actions>
    </service>
    <service verb="offer" noun="Mine" authenticate="false">
        <description>a quick-create condition: offered to plain alone, as the app that declares it</description>
        <in-parameters><parameter name="kind"/></in-parameters>
        <out-parameters><parameter name="offer" type="Boolean"/></out-parameters>
        <actions><script><![CDATA[
            offer = kind == 'offered' && ec.user.username == 'plain' && ec.artifactExecution.getStackNameString().includes('Apps/Open.xml')
        ]]></script></actions>
    </service>
    <service verb="offer" noun="Opener" authenticate="false">
        <description>a file-opener's condition, asked with its name as kind</description>
        <in-parameters><parameter name="kind"/></in-parameters>
        <out-parameters><parameter name="offer" type="Boolean"/></out-parameters>
        <actions><script>offer = kind == 'note' &amp;&amp; ec.user.username == 'plain'</script></actions>
    </service>
    <service verb="offer" noun="Down" authenticate="false">
        <in-parameters><parameter name="kind"/></in-parameters>
        <out-parameters><parameter name="offer" type="Boolean"/></out-parameters>
        <actions><script>throw new Error('the condition is down')</script></actions>
    </service>
    <service verb="consent" noun="Yes" authenticate="false">
        <in-parameters><parameter name="text"/></in-parameters>
        <out-parameters><parameter name="consent" type="Boolean"/></out-parameters>
        <actions><script>consent = true</script></actions>
    </service>
    <service verb="consent" noun="No">
        <description>a conf's sms-consent provider: needs a user, so it answers only because it runs with authorization disabled</description>
        <in-parameters><parameter name="text"/></in-parameters>
        <out-parameters><parameter name="consent" type="Boolean"/></out-parameters>
        <actions><script>consent = false</script></actions>
    </service>
    <service verb="call" noun="Reach">
        <description>a caller under an inheritable always-allow of its own (as the XMPP client services, add#Member among them)</description>
        <out-parameters><parameter name="results" type="List"/></out-parameters>
        <actions><script><![CDATA[
            results = ec.service.sync().name('org.moqui.ui.ShellServices.call#Providers').parameters({hook: 'chat-target',
                parameters: {userIdList: ['someone']}}).call()?.results || []
        ]]></script></actions>
    </service>
    <service verb="get" noun="Reach">
        <description>a chat-target provider: what it calls is authorized as its app, which grants only view</description>
        <in-parameters><parameter name="userIdList" type="List"/></in-parameters>
        <out-parameters><parameter name="refusedUserIdList" type="List"/><parameter name="wrote" type="Boolean"/></out-parameters>
        <actions><script><![CDATA[
            refusedUserIdList = []
            try { ec.service.sync().name('test.Shell.create#Thing').call(); wrote = !ec.message.hasError() } catch (err) { wrote = false }
            ec.message.clearErrors()
        ]]></script></actions>
    </service>
    <service verb="get" noun="Rows">
        <description>a world-source provider that checks nothing: whose rows its find returns</description>
        <out-parameters><parameter name="owners" type="List"/></out-parameters>
        <actions><script><![CDATA[
            owners = Array.from(ec.entity.find('test.shell.Load').orderBy('loadId').list()).map((load) => load.ownerPartyId)
        ]]></script></actions>
    </service>
    <service verb="create" noun="Thing">
        <actions><script>made = true</script></actions>
    </service>
    <service verb="take" noun="Thing">
        <description>an act: a change of its app, by its verb</description>
        <in-parameters><parameter name="text"/></in-parameters>
        <out-parameters><parameter name="taken"/><parameter name="stack"/></out-parameters>
        <actions><script>taken = text; stack = ec.artifactExecution.getStackNameString()</script></actions>
    </service>
    <service verb="take" noun="Peek" authz-action="view">
        <description>an act that says it only views, so a viewer's grant would do for it</description>
        <out-parameters><parameter name="taken"/></out-parameters>
        <actions><script>taken = 'peeked'</script></actions>
    </service>
    <service verb="take" noun="Open" authenticate="false">
        <description>an act that asks for no authorization</description>
        <out-parameters><parameter name="taken"/></out-parameters>
        <actions><script>taken = 'opened'</script></actions>
    </service>
    <service verb="search" noun="Secret" authenticate="false">
        <in-parameters><parameter name="text"/></in-parameters>
        <out-parameters><parameter name="rows" type="List"/></out-parameters>
        <actions><script>rows = [{title: 'secret ' + text, url: '/qapps/secret'}]</script></actions>
    </service>
</services>"#;

/// [`ROOT`] and an apps root with: `open`, which everyone may view, with a menu three deep and every kind of provider;
/// `secret`, for the ADMIN group, with a palette source; `broken`, which does not parse; `needs`, which needs a parameter;
/// and `hidden`, out of the menu. `open` mounts a `Chatter` panel (a `.qvue` one, as BOSS's apps mount `Shared/Chatter`)
/// and no `RecordFiles`. The services are under `service/test`.
fn tree(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-shell-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for path in ["Root", "Apps/Open/Sub/Deep1", "service/test"] {
        std::fs::create_dir_all(dir.join(path)).unwrap();
    }
    let base = dir.to_string_lossy().into_owned();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text.replace("{dir}", &base)).unwrap();
    write("Root.xml", ROOT);
    write(
        "Root/apps.xml",
        r#"<screen require-authentication="false" default-menu-title="Applications">
            <subscreens default-item="open">
                <subscreens-item name="open" menu-title="Open App" menu-index="1" location="{dir}/Apps/Open.xml"/>
                <subscreens-item name="secret" menu-title="Secret App" menu-index="2" location="{dir}/Apps/Secret.xml"/>
                <subscreens-item name="broken" menu-title="Broken App" menu-index="3" location="{dir}/Apps/Broken.xml"/>
                <subscreens-item name="needs" menu-title="Needs App" menu-index="4" location="{dir}/Apps/Needs.xml"/>
                <subscreens-item name="hidden" menu-title="Hidden App" menu-index="5" menu-include="false" location="{dir}/Apps/Hidden.xml"/>
            </subscreens>
            <widgets><subscreens-active/></widgets>
        </screen>"#,
    );
    write(
        "Apps/Open.xml",
        r#"<screen require-authentication="true" default-menu-title="Open App" menu-image="sym_o_hub" menu-image-type="icon">
            <subscreens default-item="List">
                <subscreens-item name="List" menu-title="List" menu-index="1" location="{dir}/Apps/Open/List.xml"/>
                <subscreens-item name="Detail" menu-title="Detail" menu-index="2" location="{dir}/Apps/Open/Detail.xml"/>
                <subscreens-item name="Sub" menu-title="Sub" menu-index="3" location="{dir}/Apps/Open/Sub.xml"/>
                <subscreens-item name="QuickNote" menu-include="false" location="{dir}/Apps/Open/QuickNote.xml"/>
                <subscreens-item name="QuickCreate" menu-include="false" location="{dir}/Apps/Open/QuickCreate.xml"/>
                <subscreens-item name="Chatter" menu-include="false" location="{dir}/Apps/Open/Chatter.xml"/>
                <subscreens-item name="Record" menu-include="false" location="{dir}/Apps/Open/Record.xml"/>
            </subscreens>
            <shell-providers>
                <quick-create kind="note" label="Quick note" icon="sym_o_note_add" screen="open/QuickNote" sequence="20">
                    <parameter name="from" value="the shell"/></quick-create>
                <quick-create kind="task" label="Task" sequence="10"/>
                <quick-create kind="secret" label="Secret thing" screen="secret"/>
                <quick-create kind="lost" label="Lost" screen="open/NoSuchScreen"/>
                <quick-create kind="activity" label="Activity" requires-record="true" sequence="30"/>
                <quick-create kind="offered" label="Offered" screen="open/QuickNote" condition-service="test.Shell.offer#Mine" sequence="40"/>
                <quick-create kind="failing" label="Failing" screen="open/QuickNote" condition-service="test.Shell.offer#Down" sequence="41"/>
                <quick-create kind="missing" label="Missing" condition-service="test.Shell.offer#NoSuchCondition" sequence="42"/>
                <today-source service="test.Shell.get#TodayItems" label="Open items"/>
                <palette-action label="Open the list" icon="sym_o_list" screen="open/List"/>
                <palette-type doc-type="OpenDoc"/>
                <palette-source group="Fail" label="Failing" service="test.Shell.search#Fail" sequence="10"/>
                <palette-source group="Records" label="Records" icon="sym_o_search" service="test.Shell.search#Records" prefix="~" sequence="20"/>
                <palette-source group="Ids" label="Id lookup" service="test.Shell.search#Ids" id-pattern="[A-Z]{2}[0-9]+" sequence="5"/>
                <palette-source group="Stack" service="test.Shell.search#Stack" id-pattern="STACK" sequence="40"/>
                <palette-source group="Empty" service="test.Shell.search#Empty" sequence="30"/>
                <notification-topic topic="OpenAlert"/>
                <keymap scope="open">
                    <key keys="g l" label="Go to the list" screen="open/List"/>
                    <key keys="c" label="Create" action="quickCreate"/>
                    <key keys="g s" label="Secret" screen="secret"/>
                </keymap>
                <account-menu-item label="Preferences" icon="sym_o_tune" screen="open/List"/>
                <file-opener name="note" label="Make a note" icon="sym_o_note" screen="open/QuickNote" extensions="MD, .txt,"
                        dialog="true" condition-service="test.Shell.offer#Opener" sequence="20"/>
                <file-opener name="list" label="Open in the list" screen="open/List?view=all" extensions="csv" sequence="10"/>
                <file-opener name="secret" label="Secret" screen="secret" extensions="csv"/>
                <file-opener name="failing" label="Failing" screen="open/List" extensions="csv" condition-service="test.Shell.offer#Down"/>
                <file-opener name="nothing" label="For no file" screen="open/List" extensions=" "/>
                <inbox-source name="open.one" service="test.Shell.get#InboxOne" sequence="20"/>
                <inbox-source name="open.down" service="test.Shell.get#InboxDown" sequence="10"/>
                <inbox-source name="open.nameless" service=""/>
                <sms-consent name="shared.consent" service="test.Shell.consent#Yes"/>
                <chat-target name="open.reach" service="test.Shell.get#Reach"/>
                <frobnicate/>
            </shell-providers>
            <widgets><subscreens-active/></widgets>
        </screen>"#,
    );
    let plain = |title: &str| {
        format!(
            r#"<screen require-authentication="true" default-menu-title="{title}"><widgets><label text="{title}"/></widgets></screen>"#
        )
    };
    write("Apps/Open/List.xml", &plain("List"));
    write("Apps/Open/QuickNote.xml", &plain("Quick note"));
    write("Apps/Open/QuickCreate.xml", &plain("Quick create"));
    write(
        "Apps/Open/Record.xml",
        r#"<screen require-authentication="true" default-menu-title="Record"><parameter name="recordId"/><widgets>
            <label text="a record"/>
            <chatter record-entity="test.Record" record-id="${recordId}"/>
            <record-files record-entity="test.Record" record-id="${recordId}"/>
        </widgets></screen>"#,
    );
    write(
        "Apps/Open/Chatter.xml",
        r#"<screen require-authentication="true" default-menu-title="Chatter" render-modes="vue,qvue"><widgets/></screen>"#,
    );
    write(
        "Apps/Open/Detail.xml",
        r#"<screen require-authentication="true" default-menu-title="Detail"><parameter name="detailId" required="true"/><widgets/></screen>"#,
    );
    write(
        "Apps/Open/Sub.xml",
        r#"<screen require-authentication="true" default-menu-title="Sub">
            <subscreens default-item="Deep1"><subscreens-item name="Deep1" menu-title="Deep one" location="{dir}/Apps/Open/Sub/Deep1.xml"/></subscreens>
            <widgets><subscreens-active/></widgets></screen>"#,
    );
    write(
        "Apps/Open/Sub/Deep1.xml",
        r#"<screen require-authentication="true" default-menu-title="Deep one">
            <subscreens default-item="Deep2"><subscreens-item name="Deep2" menu-title="Deep two" location="{dir}/Apps/Open/Sub/Deep1/Deep2.xml"/></subscreens>
            <widgets><subscreens-active/></widgets></screen>"#,
    );
    std::fs::create_dir_all(dir.join("Apps/Open/Sub/Deep1")).unwrap();
    write("Apps/Open/Sub/Deep1/Deep2.xml", &plain("Deep two"));
    write(
        "Apps/Secret.xml",
        r#"<screen require-authentication="true" default-menu-title="Secret App">
            <shell-providers>
                <palette-type doc-type="SecretDoc"/>
                <palette-source group="Secret" service="test.Shell.search#Secret"/>
                <inbox-source name="secret.two" service="test.Shell.get#InboxSecret" sequence="30"/>
            </shell-providers>
            <widgets><label text="secret"/></widgets></screen>"#,
    );
    write(
        "Apps/Broken.xml",
        r#"<screen require-authentication="false"><widgets><label text="broken"></widgets></screen>"#,
    );
    write(
        "Apps/Needs.xml",
        r#"<screen require-authentication="false"><parameter name="needId" required="true"/><widgets/></screen>"#,
    );
    write("Apps/Hidden.xml", &plain("Hidden"));
    write("service/test/Shell.xml", SERVICES);
    dir
}

fn root_of(dir: &std::path::Path) -> String {
    dir.join("Root.xml").to_string_lossy().into_owned()
}

/// Allow `group` to view the screen at `location`, in an artifact group of its own.
fn allow(world: &World, id: &str, group: &str, location: &str) {
    world.grant_screen(id, group, location, "AUTHZT_ALWAYS");
}

fn row(world: &World, entity: &str, fields: &[(&str, Value)]) {
    let mut value = world.facade.make_value(entity).unwrap();
    for (name, field) in fields {
        value.set(*name, field.clone());
    }
    value.create(&world.facade).unwrap();
}

fn theme_value(world: &World, theme: &str, sequence: i64, kind: &str, value: &str) {
    row(
        world,
        "moqui.screen.ScreenThemeResource",
        &[
            ("screenThemeId", Value::string(theme)),
            ("sequenceNum", Value::I64(sequence)),
            ("resourceTypeEnumId", Value::string(kind)),
            ("resourceValue", Value::string(value)),
        ],
    );
}

/// The users (plain; admin in ADMIN; other with a theme of its own; grouped in a group with a theme), the screen
/// grants, the themes and the services of [`tree`].
fn world(dir: &std::path::Path) -> World {
    world_with(dir, screen_authz_conf())
}

/// [`world`] with authorization enabled for screens and services, as the default configuration has it.
fn service_authz_world(dir: &std::path::Path) -> World {
    world_with(
        dir,
        "<moqui-conf><artifact-execution-facade><artifact-execution type=\"AT_XML_SCREEN\" authz-enabled=\"true\"/>\
         <artifact-execution type=\"AT_SERVICE\" authz-enabled=\"true\"/></artifact-execution-facade></moqui-conf>",
    )
}

fn world_with(dir: &std::path::Path, conf: &str) -> World {
    filled(World::open(conf), dir)
}

/// `world` with the users, grants, themes and services of [`world`].
fn filled(world: World, dir: &std::path::Path) -> World {
    world.user("plain", None);
    world.user("admin", Some("ADMIN"));
    world.user("other", None);
    world.user("grouped", Some("COUNTERS"));
    allow(
        &world,
        "OPEN_VIEW",
        "ALL_USERS",
        &dir.join("Apps/Open.xml").to_string_lossy(),
    );
    allow(
        &world,
        "SECRET_VIEW",
        "ADMIN",
        &dir.join("Apps/Secret.xml").to_string_lossy(),
    );
    // No ScreenTheme of the Quasar type is in this database, so a user with no theme of their own gets DEFAULT_QUASAR.
    theme_value(&world, "DEFAULT_QUASAR", 1, "STRT_TRAY_TODAY", "open/List");
    theme_value(&world, "DEFAULT_QUASAR", 2, "STRT_TRAY_CHAT", "secret");
    theme_value(&world, "DEFAULT_QUASAR", 3, "STRT_QUICK_CREATE", "open/QuickCreate");
    theme_value(&world, "DEFAULT_QUASAR", 4, "STRT_CHATTER_SCREEN", "Chatter");
    theme_value(&world, "DEFAULT_QUASAR", 5, "STRT_TUI_KEY_SCHEME", "Classic");
    theme_value(&world, "DEFAULT_QUASAR", 6, "STRT_TUI_BREAKPOINTS", "md = 110");
    theme_value(&world, "DEFAULT_QUASAR", 7, "STRT_TUI_BREAKPOINTS", "lg = wide");
    theme_value(&world, "DEFAULT_QUASAR", 8, "STRT_TUI_COLORS", "primary = #1976d2");
    theme_value(&world, "DEFAULT_QUASAR", 9, "STRT_TUI_KEYS", "back = f3 | alt+left");
    theme_value(&world, "DEFAULT_QUASAR", 10, "STRT_TUI_KEYS", "refresh = f5");
    theme_value(&world, "DEFAULT_QUASAR", 11, "STRT_TUI_KEYS", "no equals sign");
    // The browser's brand colors are the terminal's too, under its own colors.
    theme_value(
        &world,
        "DEFAULT_QUASAR",
        12,
        "STRT_QUASAR_CONFIG",
        r##"{"brand":{"primary":"#1565c0","negative":"#c10015","dark":"#1d1d1d"},"notify":{}}"##,
    );
    theme_value(
        &world,
        "DEFAULT_QUASAR",
        5,
        "STRT_SHELL_COUNTS_SERVICE",
        "test.Shell.get#Counts",
    );
    theme_value(
        &world,
        "OTHER_QUASAR",
        1,
        "STRT_SHELL_COUNTS_SERVICE",
        "test.Shell.get#OtherCounts",
    );
    theme_value(
        &world,
        "GROUP_QUASAR",
        1,
        "STRT_SHELL_COUNTS_SERVICE",
        "test.Shell.get#BadCounts",
    );
    theme_value(
        &world,
        "ZONED_QUASAR",
        1,
        "STRT_SHELL_COUNTS_SERVICE",
        "test.Shell.get#ZonedCounts",
    );
    theme_value(
        &world,
        "MISSING_QUASAR",
        1,
        "STRT_SHELL_COUNTS_SERVICE",
        "test.Shell.get#NoSuchCounts",
    );
    row(
        &world,
        "moqui.security.UserScreenTheme",
        &[
            ("userId", Value::string("other")),
            ("screenThemeTypeEnumId", Value::string("STT_INTERNAL_QUASAR")),
            ("screenThemeId", Value::string("OTHER_QUASAR")),
        ],
    );
    row(
        &world,
        "moqui.security.UserGroupScreenTheme",
        &[
            ("userGroupId", Value::string("COUNTERS")),
            ("screenThemeTypeEnumId", Value::string("STT_INTERNAL_QUASAR")),
            ("screenThemeId", Value::string("GROUP_QUASAR")),
            ("sequenceNum", Value::I64(1)),
        ],
    );
    row(
        &world,
        "moqui.basic.LocalizedMessage",
        &[
            ("original", Value::string("Quick note")),
            ("locale", Value::string("en")),
            ("localized", Value::string("Quick note (en)")),
        ],
    );
    load_services(&world, &[dir.join("service/test/Shell.xml"), shell_services_xml()]);
    world
}

fn shell_services_xml() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/framework/service/org/moqui/ui/ShellServices.xml")
}

fn load_services(world: &World, services: &[PathBuf]) {
    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    let failures = crate::service::lint(services).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
}

/// `org.moqui.ui.ShellServices` alone, for a world without the test tree.
fn shell_services(world: &World) {
    load_services(world, &[shell_services_xml()]);
}

fn get(world: &World, root: &str, user: Option<&str>, path: &str, query: &[(&str, &str)]) -> (u16, serde_json::Value) {
    let mut get = request("GET", path);
    for (name, value) in query {
        get.query.push(((*name).to_string(), (*value).to_string()));
    }
    if let Some(user) = user {
        get.set_header("authorization", basic(user));
    }
    let response = serve_at(&world.factory, get, root);
    let json = serde_json::from_str(&response.body_text()).unwrap_or(serde_json::Value::Null);
    (response.status, json)
}

fn names(list: &serde_json::Value, key: &str) -> Vec<String> {
    list.as_array()
        .unwrap_or_else(|| panic!("not a list: {list}"))
        .iter()
        .map(|item| item[key].as_str().unwrap_or("").to_string())
        .collect()
}

fn logged(lines: &Arc<Mutex<Vec<String>>>) -> String {
    lines.lock().unwrap().join("\n")
}

#[test]
fn shell_data_lists_the_apps_the_user_may_open_with_their_menus_providers_theme_values_and_counts() {
    let dir = tree("data");
    let world = world(&dir);
    let root = root_of(&dir);
    let lines = Arc::new(Mutex::new(Vec::new()));
    let (status, data) = tracing::subscriber::with_default(crate::testing::LogSubscriber(Arc::clone(&lines)), || {
        get(&world, &root, Some("plain"), "/shellData", &[])
    });
    assert_eq!(status, 200, "{data}");
    // the app list's set and order: secret needs ADMIN, broken does not parse, needs needs a parameter, hidden is not in the menu
    assert_eq!(names(&data["apps"], "name"), ["open"], "{data}");
    let open = &data["apps"][0];
    assert_eq!(open["title"], "Open App");
    assert_eq!(open["image"], "sym_o_hub");
    assert_eq!(open["imageType"], "icon");
    assert_eq!(open["path"], "/qapps/open");
    // the menu to depth two: a screen with a required parameter, one out of the menu and the third level are not in it
    let menu: Vec<(String, String, i64)> = open["menu"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["title"].as_str().unwrap().to_string(),
                item["path"].as_str().unwrap().to_string(),
                item["depth"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        menu,
        [
            ("List".to_string(), "/qapps/open/List".to_string(), 1),
            ("Sub".to_string(), "/qapps/open/Sub".to_string(), 1),
            ("Deep one".to_string(), "/qapps/open/Sub/Deep1".to_string(), 2),
        ],
        "{data}"
    );

    let providers = &open["providers"];
    // in sequence order; a kind with no screen opens the theme's quick create screen for it; one the user may not open
    // and one to no screen are left out
    assert_eq!(
        providers["quickCreate"],
        json!([
            {"kind": "task", "label": "Task", "icon": null, "url": "/qapps/open/QuickCreate?kind=task", "requiresRecord": false, "sequence": 10},
            {"kind": "note", "label": "Quick note (en)", "icon": "sym_o_note_add", "url": "/qapps/open/QuickNote?from=the+shell",
                "requiresRecord": false, "sequence": 20},
            {"kind": "activity", "label": "Activity", "icon": null, "url": "/qapps/open/QuickCreate?kind=activity", "requiresRecord": true,
                "sequence": 30},
            {"kind": "offered", "label": "Offered", "icon": null, "url": "/qapps/open/QuickNote", "requiresRecord": false, "sequence": 40}
        ]),
        "{data}"
    );
    assert_eq!(
        providers["todaySources"],
        json!([{"service": "test.Shell.get#TodayItems", "label": "Open items"}])
    );
    assert_eq!(
        providers["paletteActions"],
        json!([{"label": "Open the list", "icon": "sym_o_list", "url": "/qapps/open/List", "sequence": null}])
    );
    assert_eq!(providers["paletteTypes"], json!(["OpenDoc"]));
    assert_eq!(
        providers["paletteSources"],
        json!([
            {"group": "Ids", "label": "Id lookup", "icon": null, "prefix": null, "idPattern": "[A-Z]{2}[0-9]+", "sequence": 5},
            {"group": "Fail", "label": "Failing", "icon": null, "prefix": null, "idPattern": null, "sequence": 10},
            {"group": "Records", "label": "Records", "icon": "sym_o_search", "prefix": "~", "idPattern": null, "sequence": 20},
            {"group": "Empty", "label": "Empty", "icon": null, "prefix": null, "idPattern": null, "sequence": 30},
            {"group": "Stack", "label": "Stack", "icon": null, "prefix": null, "idPattern": "STACK", "sequence": 40}
        ])
    );
    // the palette sources' services stay on the server
    assert!(!data.to_string().contains("test.Shell.search"), "{data}");
    // the record panels the theme names, as this app mounts them: Chatter with its render modes, no RecordFiles subscreen
    assert_eq!(
        open["recordScreens"],
        json!({"chatter": {"url": "/qapps/open/Chatter", "renderModes": ["vue", "qvue"]}, "recordFiles": null}),
        "{data}"
    );
    assert_eq!(providers["notificationTopics"], json!(["OpenAlert"]));
    assert_eq!(
        providers["keymaps"],
        json!([{"scope": "open", "keys": [
            {"keys": "g l", "label": "Go to the list", "url": "/qapps/open/List", "action": null},
            {"keys": "c", "label": "Create", "url": null, "action": "quickCreate"}
        ]}])
    );
    assert_eq!(
        providers["accountMenuItems"],
        json!([{"label": "Preferences", "icon": "sym_o_tune", "url": "/qapps/open/List", "sequence": null}])
    );
    // the file openers: one whose screen the user may not open, one whose condition fails and one for no file are left out
    assert_eq!(
        providers["fileOpeners"],
        json!([
            {"name": "list", "label": "Open in the list", "icon": null, "url": "/qapps/open/List?view=all", "extensions": ["csv"],
                "dialog": false, "sequence": 10},
            {"name": "note", "label": "Make a note", "icon": "sym_o_note", "url": "/qapps/open/QuickNote", "extensions": ["md", "txt"],
                "dialog": true, "sequence": 20}
        ]),
        "{data}"
    );
    // the theme values of DEFAULT_QUASAR: a screen the user may not open is null, a subscreen name is as written
    assert_eq!(
        data["shell"],
        json!({"trayToday": "/qapps/open/List", "trayChat": null, "trayNotifications": null, "trayDialer": null, "quickCreate": "/qapps/open/QuickCreate",
            "mailScreen": null, "messagesScreen": null, "callsScreen": null, "chatterScreen": "Chatter", "recordFilesScreen": null})
    );
    assert_eq!(data["counts"], json!({"today": 3, "chat": 1, "user": "plain"}));
    // the tui values: every key row, and the rows that do not read are left out and logged
    assert_eq!(
        data["tui"],
        json!({"breakpoints": {"md": 110}, "colors": {"primary": "#1976d2", "negative": "#c10015"},
            "keys": {"back": "f3 | alt+left", "refresh": "f5"}, "drawerOpen": null, "mouse": null,
            "keyScheme": "classic", "entityWatch": true, "locale": "en_US",
            "timeZone": crate::l10n::server_time_zone_name()})
    );
    let text = logged(&lines);
    assert!(
        text.contains("TUI breakpoint lg = wide is not a column count"),
        "{text}"
    );
    assert!(text.contains("[no equals sign] is not name = value"), "{text}");
    let broken = dir.join("Apps/Broken.xml").to_string_lossy().into_owned();
    assert!(
        text.contains(&format!("Leaving app broken [{broken}] out of the shell")),
        "{text}"
    );
    assert!(
        text.contains("Leaving quick-create open/NoSuchScreen of app open out of the shell"),
        "{text}"
    );
    assert!(text.contains("shell-providers has no element frobnicate"), "{text}");
    assert!(
        text.contains("a file-opener needs a name, a label, a screen and extensions; skipped")
            && text.contains("the condition service test.Shell.offer#Down of file-opener failing failed"),
        "{text}"
    );

    // ADMIN may open the secret app, and the providers and theme values that open it
    let (_, admin) = get(&world, &root, Some("admin"), "/shellData", &[]);
    assert_eq!(names(&admin["apps"], "name"), ["open", "secret"], "{admin}");
    assert_eq!(
        names(&admin["apps"][0]["providers"]["quickCreate"], "kind"),
        ["secret", "task", "note", "activity"]
    );
    // a condition that answers false leaves its opener out
    assert_eq!(
        names(&admin["apps"][0]["providers"]["fileOpeners"], "name"),
        ["secret", "list"]
    );
    assert_eq!(
        admin["apps"][0]["providers"]["keymaps"][0]["keys"][2]["url"],
        "/qapps/secret"
    );
    assert_eq!(admin["shell"]["trayChat"], "/qapps/secret");
    assert_eq!(admin["apps"][1]["providers"]["paletteTypes"], json!(["SecretDoc"]));
    // an app that mounts no record panel has none, and that is not an error
    assert_eq!(
        admin["apps"][1]["recordScreens"],
        json!({"chatter": null, "recordFiles": null})
    );

    // a user's own theme: its counts service and none of the default's values
    let (_, other) = get(&world, &root, Some("other"), "/shellData", &[]);
    assert_eq!(other["counts"], json!({"other": true}), "{other}");
    assert_eq!(other["shell"]["trayToday"], serde_json::Value::Null);
    // and no Chatter, since that theme names none
    assert_eq!(other["apps"][0]["recordScreens"]["chatter"], serde_json::Value::Null);
    assert_eq!(
        other["apps"][0]["providers"]["quickCreate"][0]["kind"], "note",
        "no quick create screen in this theme"
    );
    // a group's theme whose counts service fails: no counts, and the rest is there
    let (status, grouped) = get(&world, &root, Some("grouped"), "/shellData", &[]);
    assert_eq!(status, 200);
    assert_eq!(grouped["counts"], serde_json::Value::Null);
    assert_eq!(names(&grouped["apps"], "name"), ["open"]);

    let (status, _) = get(&world, &root, None, "/shellData", &[]);
    assert_eq!(status, 401);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `sri.getShellProviders(kind)` answers the providers of `getShellData` without the menus, record screens and counts, all
/// kinds or the one asked for, for the apps the user may open; a kind that is not one is an error. It is kept per session,
/// user, locale and theme: the second call of a request is the kept answer, a login drops it, and a changed app root
/// screen file is read again.
#[test]
fn shell_providers_are_the_providers_of_the_shell_data_alone_and_kept_per_session() {
    let dir = tree("providers");
    let world = world(&dir);
    let root = root_of(&dir);
    let (status, data) = get(&world, &root, Some("plain"), "/shellData", &[]);
    assert_eq!(status, 200, "{data}");
    let (status, answer) = get(&world, &root, Some("plain"), "/shellProviders", &[]);
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["same"], true, "{answer}");
    let providers = &answer["first"];
    assert_eq!(names(&providers["apps"], "name"), ["open"], "{providers}");
    let open = &providers["apps"][0];
    assert_eq!(
        open["providers"], data["apps"][0]["providers"],
        "the same providers as the shell data"
    );
    assert_eq!(open["title"], "Open App");
    assert_eq!(open["path"], "/qapps/open");
    for left_out in ["menu", "recordScreens"] {
        assert!(open.get(left_out).is_none(), "{left_out} in {open}");
    }
    assert!(
        providers.get("counts").is_none() && providers.get("shell").is_none(),
        "{providers}"
    );
    // one kind
    let (_, answer) = get(
        &world,
        &root,
        Some("plain"),
        "/shellProviders",
        &[("kind", "todaySources")],
    );
    assert_eq!(
        answer["first"]["apps"][0]["providers"],
        json!({"todaySources": [{"service": "test.Shell.get#TodayItems", "label": "Open items"}]}),
        "{answer}"
    );
    // a login drops the session's: ADMIN gets the secret app too
    let (_, admin) = get(
        &world,
        &root,
        Some("admin"),
        "/shellProviders",
        &[("kind", "paletteTypes")],
    );
    assert_eq!(names(&admin["first"]["apps"], "name"), ["open", "secret"], "{admin}");
    assert_eq!(
        admin["first"]["apps"][1]["providers"],
        json!({"paletteTypes": ["SecretDoc"]})
    );
    let (status, _) = get(&world, &root, Some("plain"), "/shellProviders", &[("kind", "menus")]);
    assert_ne!(status, 200, "not a provider kind");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The kept providers of a key are used while the screens they were read from are current and dropped by a session's
/// prefix (a login or logout in it); a changed screen file is a miss.
#[test]
fn kept_shell_providers_follow_their_screens_and_the_session() {
    let dir = tree("providers-kept");
    let world = world(&dir);
    let facade = crate::screen::ScreenFacade::of(&world.factory);
    facade.set_check_interval(Some(std::time::Duration::ZERO));
    let location = dir.join("Apps/Open.xml").to_string_lossy().into_owned();
    let def = facade.screen_def(&world.factory, &location).unwrap();
    facade.put_shell_providers(
        "v1\u{1}plain".to_string(),
        json_value(json!({"apps": []})),
        vec![Arc::clone(&def)],
    );
    facade.put_shell_providers(
        "v2\u{1}plain".to_string(),
        json_value(json!({"apps": [1]})),
        vec![Arc::clone(&def)],
    );
    assert!(facade.cached_shell_providers(&world.factory, "v1\u{1}plain").is_some());
    facade.forget_shell_providers("v1\u{1}");
    assert!(facade.cached_shell_providers(&world.factory, "v1\u{1}plain").is_none());
    assert!(facade.cached_shell_providers(&world.factory, "v2\u{1}plain").is_some());
    // the app root screen changes: the kept providers are not used
    std::thread::sleep(std::time::Duration::from_millis(20));
    let text = std::fs::read_to_string(&location).unwrap();
    std::fs::write(&location, text.replace("Open items", "Open items now")).unwrap();
    let modified = std::time::SystemTime::now() + std::time::Duration::from_secs(2);
    let _ = std::fs::File::options()
        .write(true)
        .open(&location)
        .and_then(|file| file.set_modified(modified));
    assert!(facade.cached_shell_providers(&world.factory, "v2\u{1}plain").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A token route's token is its credential: the Visit a request starts records `/<name>/:token` for a request path or a
/// Referer under the route (token_route.rs), and keeps a path under no route; a `token-path`'s token is left out too,
/// and so are the query and the fragment of a private path's address, each of the two addresses judged by itself.
#[test]
fn a_visit_leaves_out_a_token_routes_token() {
    let dir = tree("visit-token");
    let world = world_with(
        &dir,
        "<moqui-conf><webapp-list><webapp name=\"webroot\"><token-route name=\"tk\" \
         screen-location=\"component://none/Shared.xml\" token-service=\"none.check#Token\"/>\
         <token-path pattern=\"/**/held-mail/{token}\"/></webapp></webapp-list>\
         <telemetry><private-path path=\"/savePreference\"/><private-path path=\"/apps/venue\"/></telemetry>\
         <artifact-execution-facade><artifact-execution type=\"AT_XML_SCREEN\" authz-enabled=\"true\"/>\
         </artifact-execution-facade></moqui-conf>",
    );
    let root = root_of(&dir);
    const TOKEN: &str = "VisitToken0123456789";
    let mut post = request("POST", "/savePreference");
    post.set_header("authorization", basic("plain"));
    post.set_header("referer", format!("https://example.com/tk/{TOKEN}/files?x=1"));
    let response = serve_at(&world.factory, post, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    let mut get = request("GET", &format!("/tk/{TOKEN}"));
    get.set_header("authorization", basic("other"));
    get.set_header(
        "referer",
        "https://example.com/apps/tk/Something12345/held-mail/HeldMailToken01?x=1",
    );
    serve_at(&world.factory, get, &root);
    // both of private pages, whose queries name a room and a meeting
    let mut private = request("POST", "/savePreference");
    private.query.push(("room".to_string(), "seal".to_string()));
    private.set_header("authorization", basic("grouped"));
    private.set_header("referer", "https://example.com/qapps/venue?chatRoomId=100123#agenda");
    serve_at(&world.factory, private, &root);
    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let facade = world.factory.entity().unwrap();
    let visit = |user: &str, field: &str| {
        facade
            .find("moqui.server.Visit")
            .unwrap()
            .eq("userId", Value::string(user))
            .list()
            .unwrap()
            .iter()
            .next()
            .and_then(|visit| visit.get(field).map(moqui_lib::object::to_plain_string))
            .unwrap_or_default()
    };
    assert_eq!(
        visit("plain", "initialReferrer"),
        "https://example.com/tk/:token/files?x=1",
        "a referrer keeps its query though the page it led to is a private one"
    );
    assert!(
        visit("grouped", "initialRequest").ends_with("/savePreference"),
        "{}",
        visit("grouped", "initialRequest")
    );
    assert_eq!(visit("grouped", "initialReferrer"), "https://example.com/qapps/venue");
    assert!(
        visit("other", "initialRequest").ends_with("/tk/:token"),
        "{}",
        visit("other", "initialRequest")
    );
    assert_eq!(
        visit("other", "initialReferrer"),
        "https://example.com/apps/tk/Something12345/held-mail/:token?x=1",
        "a path under no route is kept, a token path's token is not (SEC-PSF-03)"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A request that sets user preferences tells the page in its response: `X-Moqui-Preferences`, the JSON map of what it set,
/// percent-encoded as `encodeURIComponent`; a request that sets none has no such header.
#[test]
fn a_response_carries_the_preferences_its_request_set() {
    let dir = tree("preferences");
    let world = world(&dir);
    let root = root_of(&dir);
    let mut post = request("POST", "/savePreference");
    post.set_header("authorization", basic("plain"));
    post.set_header("user-agent", "GateAgent/1.0");
    post.set_header("accept-language", "de-DE,de;q=0.9");
    post.set_header("referer", "https://example.com/from");
    let response = serve_at(&world.factory, post, &root);
    assert_eq!(response.status, 200, "{}", response.body_text());
    // the visit the login started records the request, as Java's
    {
        let ctx = world.factory.new_context();
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        let facade = world.factory.entity().unwrap();
        let visits = facade
            .find("moqui.server.Visit")
            .unwrap()
            .eq("userId", Value::string("plain"))
            .list()
            .unwrap();
        let visit = visits.iter().next().expect("a visit of the login");
        let text = |field: &str| {
            visit
                .get(field)
                .map(moqui_lib::object::to_plain_string)
                .unwrap_or_default()
        };
        assert_eq!(text("initialUserAgent"), "GateAgent/1.0");
        assert_eq!(text("initialLocale"), "de_DE");
        assert_eq!(text("initialReferrer"), "https://example.com/from");
        assert!(
            text("initialRequest").ends_with("/savePreference"),
            "{}",
            text("initialRequest")
        );
        assert_eq!(text("webappName"), "webroot");
    }
    let header = response
        .headers
        .iter()
        .find(|(name, _)| name == "X-Moqui-Preferences")
        .map(|(_, value)| value.clone())
        .unwrap_or_else(|| panic!("no preferences header: {:?}", response.headers));
    assert!(header.is_ascii() && !header.contains(['"', '{', ' ']), "{header}");
    let decoded = String::from_utf8(
        (0..header.len())
            .scan(0, |skip, at| {
                if *skip > 0 {
                    *skip -= 1;
                    return Some(None);
                }
                if header.as_bytes()[at] == b'%' {
                    *skip = 2;
                    Some(Some(u8::from_str_radix(&header[at + 1..at + 3], 16).unwrap()))
                } else {
                    Some(Some(header.as_bytes()[at]))
                }
            })
            .flatten()
            .collect(),
    )
    .unwrap();
    let map: serde_json::Value = serde_json::from_str(&decoded).unwrap();
    assert_eq!(
        map,
        json!({"KEYMAP": "{\"global\": {\"palette\": \"Mod+É\"}}", "SHELL_DENSITY": "compact"})
    );
    let mut again = request("GET", "/shellData");
    again.set_header("authorization", basic("plain"));
    let response = serve_at(&world.factory, again, &root);
    assert!(!response.headers.iter().any(|(name, _)| name == "X-Moqui-Preferences"));
    let _ = std::fs::remove_dir_all(&dir);
}

fn json_value(json: serde_json::Value) -> Value {
    moqui_lib::json::from_json(&json)
}

/// In the html mode the chatter and record-files elements are a plain link to the subscreen of the current app root that the
/// html theme names, with the record, and nothing when the theme names none (record-files here) or there is no record.
#[test]
fn an_html_record_panel_is_a_link_to_the_theme_screen_of_the_app() {
    let dir = tree("html-panel");
    let world = world(&dir);
    row(
        &world,
        "moqui.security.UserScreenTheme",
        &[
            ("userId", Value::string("plain")),
            ("screenThemeTypeEnumId", Value::string("STT_INTERNAL")),
            ("screenThemeId", Value::string("PLAIN_HTML")),
        ],
    );
    theme_value(&world, "PLAIN_HTML", 1, "STRT_CHATTER_SCREEN", "Chatter");
    let root = root_of(&dir);
    let page = |query: &[(&str, &str)]| {
        let mut get = request("GET", "/apps/open/Record");
        for (name, value) in query {
            get.query.push(((*name).to_string(), (*value).to_string()));
        }
        get.set_header("authorization", basic("plain"));
        let response = serve_at(&world.factory, get, &root);
        assert_eq!(response.status, 200, "{}", response.body_text());
        response.body_text()
    };
    let text = page(&[("recordId", "R 1")]);
    assert!(
        text.contains(r#"<a href="/apps/open/Chatter?recordEntity=test.Record&amp;recordId=R+1" class="record-panel-link">Chatter</a>"#),
        "{text}"
    );
    assert!(!text.contains("RecordFiles"), "{text}");
    let none = page(&[]);
    assert!(
        none.contains("a record") && !none.contains("record-panel-link"),
        "{none}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shell_search_runs_only_the_sources_of_the_apps_the_user_may_open() {
    let dir = tree("search");
    let world = world(&dir);
    let root = root_of(&dir);
    let search = |user: Option<&str>, query: &[(&str, &str)]| get(&world, &root, user, "/shellSearch", query);

    let lines = Arc::new(Mutex::new(Vec::new()));
    let (status, found) = tracing::subscriber::with_default(crate::testing::LogSubscriber(Arc::clone(&lines)), || {
        search(Some("plain"), &[("text", "abc"), ("limit", "3")])
    });
    assert_eq!(status, 200, "{found}");
    // Ids needs an id, Fail fails (logged), Empty answers nothing, and Secret is of an app plain may not open
    assert_eq!(names(&found["groups"], "group"), ["Records"], "{found}");
    let records = &found["groups"][0];
    assert_eq!(records["label"], "Records");
    assert_eq!(records["icon"], "sym_o_search");
    assert_eq!(records["prefix"], "~");
    assert_eq!(records["moreUrl"], "/qapps/open/List?text=abc");
    assert_eq!(records["rows"].as_array().unwrap().len(), 3, "{found}");
    assert_eq!(
        records["rows"][0],
        json!({"title": "abc 0", "subtitle": "OpenDoc", "icon": "sym_o_label", "url": "/qapps/open/List?i=0"}),
        "the document types of the apps the user may open, and no idMatch"
    );
    let text = logged(&lines);
    assert!(
        text.contains("Leaving palette group Fail (test.Shell.search#Fail) of app open out of the search"),
        "{text}"
    );
    assert!(text.contains("the source is down"), "{text}");

    // ADMIN runs the secret app's source too, first by sequence, and the document types of both apps go to each source
    let (_, admin) = search(Some("admin"), &[("text", "abc")]);
    assert_eq!(names(&admin["groups"], "group"), ["Secret", "Records"], "{admin}");
    assert_eq!(
        admin["groups"][1]["rows"].as_array().unwrap().len(),
        5,
        "five rows by default"
    );
    assert_eq!(admin["groups"][1]["rows"][0]["subtitle"], "OpenDoc,SecretDoc");
    assert_eq!(admin["groups"][0]["label"], "Secret", "the group name without a label");

    // an id runs the id-pattern source, with idMatch
    let (_, ids) = search(Some("plain"), &[("text", "SO123")]);
    assert_eq!(names(&ids["groups"], "group"), ["Ids", "Records"], "{ids}");
    assert_eq!(ids["groups"][0]["rows"][0]["subtitle"], "id");
    assert_eq!(ids["groups"][1]["rows"][0]["subtitle"], "OpenDoc");

    // a source runs as the app root that registered it, so that app's authorization record and its entity filters apply
    let (_, stack) = search(Some("plain"), &[("text", "STACK")]);
    assert_eq!(names(&stack["groups"], "group"), ["Records", "Stack"], "{stack}");
    let frames = stack["groups"][1]["rows"][0]["subtitle"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(
        frames.contains("Apps/Open.xml"),
        "the app root is on the stack under the source: {frames}"
    );

    // groups narrows the sources, and names only the whitelisted ones: never another app's or a service
    let (_, narrowed) = search(Some("plain"), &[("text", "SO123"), ("groups", "Records, Secret")]);
    assert_eq!(names(&narrowed["groups"], "group"), ["Records"], "{narrowed}");
    let (_, service) = search(
        Some("plain"),
        &[("text", "abc"), ("groups", "test.Shell.search#Secret")],
    );
    assert_eq!(service["groups"], json!([]), "{service}");
    let (_, empty) = search(Some("plain"), &[("text", "  ")]);
    assert_eq!(empty["groups"], json!([]));
    let (status, _) = search(None, &[("text", "abc")]);
    assert_eq!(status, 401);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shell_counts_come_from_the_service_of_the_users_qapps_theme_and_a_failing_one_is_logged_once() {
    let dir = tree("counts");
    let world = world(&dir);
    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    let counts = |user: &str| crate::service::shell::shell_counts(user).theme.map(Value::Map);
    // DEFAULT_QUASAR without a theme of the user's; a user's own; none without the theme value
    assert_eq!(
        counts("plain").map(|value| moqui_lib::json::to_json(&value)),
        Some(json!({"today": 3, "chat": 1, "user": "plain"}))
    );
    assert_eq!(
        counts("other").map(|value| moqui_lib::json::to_json(&value)),
        Some(json!({"other": true}))
    );
    {
        let _authz = ctx.disable_authz();
        let mut theme = world.facade.make_value("moqui.security.UserScreenTheme").unwrap();
        theme.set("userId", Value::string("admin"));
        theme.set("screenThemeTypeEnumId", Value::string("STT_INTERNAL_QUASAR"));
        theme.set("screenThemeId", Value::string("EMPTY_QUASAR"));
        theme.create(&world.facade).unwrap();
    }
    let lines = Arc::new(Mutex::new(Vec::new()));
    tracing::subscriber::with_default(crate::testing::LogSubscriber(Arc::clone(&lines)), || {
        assert_eq!(counts("admin"), None, "no counts service in the theme");
        // a failing service and a missing one: no counts, each logged once however often it is asked
        for _ in 0..3 {
            assert_eq!(counts("grouped"), None);
        }
        let mut theme = world.facade.make_value("moqui.security.UserScreenTheme").unwrap();
        theme.set("userId", Value::string("plain"));
        theme.set("screenThemeTypeEnumId", Value::string("STT_INTERNAL_QUASAR"));
        theme.set("screenThemeId", Value::string("MISSING_QUASAR"));
        let _authz = ctx.disable_authz();
        theme.create(&world.facade).unwrap();
        assert_eq!(counts("plain"), None);
        assert_eq!(counts("plain"), None);
    });
    // (the service call logs the error of its body each time, as any failing service's)
    let text = logged(&lines);
    let shell_line = |service: &str| format!("The shell counts service {service}");
    assert_eq!(
        text.matches(&shell_line("test.Shell.get#BadCounts")).count(),
        1,
        "{text}"
    );
    assert!(text.contains("the counts are down"), "{text}");
    assert_eq!(
        text.matches(&shell_line("test.Shell.get#NoSuchCounts")).count(),
        1,
        "{text}"
    );
    assert!(
        ctx.message().errors().is_empty(),
        "the failures are not the caller's errors"
    );

    // the service: the current user by default, another user's counts only for internal work
    crate::user::internal_login_user("other").unwrap();
    let out = crate::service::sync("org.moqui.ui.ShellServices.get#ShellCounts", &BTreeMap::new()).unwrap();
    assert_eq!(
        out.get("counts").map(moqui_lib::json::to_json),
        Some(json!({"other": true}))
    );
    let theirs = BTreeMap::from([("userId".to_string(), Value::string("grouped"))]);
    let out = crate::service::sync("org.moqui.ui.ShellServices.get#ShellCounts", &theirs).unwrap();
    assert!(!out.contains_key("counts"), "{out:?}");
    assert!(
        ctx.message().errors().join("\n").contains("another user's counts"),
        "{:?}",
        ctx.message().errors()
    );
    ctx.message().clear_errors();
    let _authz = ctx.disable_authz();
    let out = crate::service::sync("org.moqui.ui.ShellServices.get#ShellCounts", &theirs).unwrap();
    assert_eq!(out.get("counts"), Some(&Value::Null), "the group's service fails");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The `shellCounts` transition of webroot.xml (the shell's poll while the socket is down), as that file writes it, under
/// the test root: 401 without a user, else `{counts}` of the user's theme service, null without one.
#[test]
fn the_shell_counts_transition_answers_the_counts_of_the_current_user() {
    let dir = tree("counts-transition");
    let webroot = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/webroot/screen/webroot.xml"),
    )
    .unwrap();
    let start = webroot
        .find("<transition name=\"shellCounts\"")
        .expect("webroot.xml has shellCounts");
    let end = start + webroot[start..].find("</transition>").unwrap() + "</transition>".len();
    let root_text = ROOT.replacen(
        "<subscreens default-item",
        &format!("{}\n    <subscreens default-item", &webroot[start..end]),
        1,
    );
    std::fs::write(dir.join("Root.xml"), root_text).unwrap();
    let world = world(&dir);
    let root = root_of(&dir);
    let (status, _) = get(&world, &root, None, "/shellCounts", &[]);
    assert_eq!(status, 401);
    let (status, answer) = get(&world, &root, Some("plain"), "/shellCounts", &[]);
    assert_eq!(status, 200, "{answer}");
    assert_eq!(
        answer,
        json!({"counts": {"today": 3, "chat": 1, "user": "plain"}, "suites": {}})
    );
    let (_, answer) = get(&world, &root, Some("other"), "/shellCounts", &[]);
    assert_eq!(answer, json!({"counts": {"other": true}, "suites": {}}));
    {
        let ctx = world.factory.new_context();
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        row(
            &world,
            "moqui.security.UserScreenTheme",
            &[
                ("userId", Value::string("admin")),
                ("screenThemeTypeEnumId", Value::string("STT_INTERNAL_QUASAR")),
                ("screenThemeId", Value::string("EMPTY_QUASAR")),
            ],
        );
    }
    let (status, answer) = get(&world, &root, Some("admin"), "/shellCounts", &[]);
    assert_eq!(status, 200, "{answer}");
    assert_eq!(
        answer,
        json!({"counts": null, "suites": {}}),
        "no counts service in the theme"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// SEC-RTE-12: the `listViewColumns` and `statusBar` transitions of webroot.xml, as that file writes them, read status
/// items, enumerations and flows only for a signed-in user: 401 without one.
#[test]
fn the_board_and_status_bar_transitions_answer_only_a_user() {
    let dir = tree("board-transitions");
    let webroot = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/webroot/screen/webroot.xml"),
    )
    .unwrap();
    let mut transitions = String::new();
    for name in ["listViewColumns", "statusBar"] {
        let start = webroot
            .find(&format!("<transition name=\"{name}\""))
            .unwrap_or_else(|| panic!("webroot.xml has {name}"));
        let end = start + webroot[start..].find("</transition>").unwrap() + "</transition>".len();
        transitions.push_str(&webroot[start..end]);
        transitions.push('\n');
    }
    let root_text = ROOT.replacen(
        "<subscreens default-item",
        &format!("{transitions}    <subscreens default-item"),
        1,
    );
    std::fs::write(dir.join("Root.xml"), root_text).unwrap();
    let world = world(&dir);
    let root = root_of(&dir);
    let board = [("values", "STATUS_A,STATUS_B"), ("status", "true")];
    let bar = [("statusId", "STATUS_A"), ("stages", "STATUS_A,STATUS_B")];
    let (status, answer) = get(&world, &root, None, "/listViewColumns", &board);
    assert_eq!(status, 401, "{answer}");
    assert!(answer.get("columns").is_none(), "{answer}");
    let (status, answer) = get(&world, &root, None, "/statusBar", &bar);
    assert_eq!(status, 401, "{answer}");
    assert!(answer.get("stages").is_none(), "{answer}");
    // a user passes the gate to the service (not loaded in this world, so the answer carries its error)
    let (status, answer) = get(&world, &root, Some("plain"), "/listViewColumns", &board);
    assert_ne!(status, 401, "{answer}");
    assert!(answer.get("columns").is_some(), "{answer}");
    let (status, answer) = get(&world, &root, Some("plain"), "/statusBar", &bar);
    assert_ne!(status, 401, "{answer}");
    assert!(answer.get("stages").is_some(), "{answer}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An ext item with a `permission` is listed only for a user who holds it, beside one with none, which every user of the
/// screen gets (DC-UI-044: a Chat action the user would be refused is not offered), and one with an `app-root` list only under
/// the app roots it names.
#[test]
fn an_ext_item_is_listed_for_a_user_who_holds_its_permission_and_under_its_app_roots() {
    let dir = tree("ext-permission");
    let webroot = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/webroot/screen/webroot.xml"),
    )
    .unwrap();
    let start = webroot
        .find("<transition name=\"extItems\"")
        .expect("webroot.xml has extItems");
    let end = start + webroot[start..].find("</transition>").unwrap() + "</transition>".len();
    let root_text = ROOT.replacen(
        "<subscreens default-item",
        &format!("{}\n    <subscreens default-item", &webroot[start..end]),
        1,
    );
    std::fs::write(dir.join("Root.xml"), root_text).unwrap();
    std::fs::write(
        dir.join("Apps/Open/Detail.xml"),
        r#"<screen require-authentication="true" default-menu-title="Detail">
            <transition name="make"><default-response url="."/></transition>
            <ext-action name="test.everyone" slot="row-actions" sequence="1" label="Everyone" transition="make"/>
            <ext-action name="test.gated" slot="row-actions" sequence="2" label="Gated" transition="make" permission="TEST_EXT_GATED"/>
            <ext-action name="test.here" slot="row-actions" sequence="3" label="Here" transition="make" app-root="other,open"/>
            <ext-action name="test.elsewhere" slot="row-actions" sequence="4" label="Elsewhere" transition="make" app-root="other"/>
            <widgets/></screen>"#,
    )
    .unwrap();
    let world = world(&dir);
    {
        let ctx = world.factory.new_context();
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        row(
            &world,
            "moqui.security.UserPermission",
            &[("userPermissionId", Value::string("TEST_EXT_GATED"))],
        );
        row(
            &world,
            "moqui.security.UserGroupPermission",
            &[
                ("userGroupId", Value::string("COUNTERS")),
                ("userPermissionId", Value::string("TEST_EXT_GATED")),
                ("fromDate", stamp()),
            ],
        );
    }
    let root = root_of(&dir);
    let (status, plain) = get(&world, &root, Some("plain"), "/extItems/apps/open/Detail", &[]);
    assert_eq!(status, 200, "{plain}");
    assert_eq!(names(&plain["actions"], "name"), ["test.everyone", "test.here"]);
    let (status, grouped) = get(&world, &root, Some("grouped"), "/extItems/apps/open/Detail", &[]);
    assert_eq!(status, 200, "{grouped}");
    assert_eq!(
        names(&grouped["actions"], "name"),
        ["test.everyone", "test.gated", "test.here"]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A user whose qapps theme names `test.Shell.get#ZonedCounts`, with a time zone and a locale of their own.
fn zoned_user(world: &World, user: &str) {
    world.user(user, None);
    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let mut account = world.facade.make_value("moqui.security.UserAccount").unwrap();
    account.set("userId", Value::string(user));
    account.set("timeZone", Value::string("America/Chicago"));
    account.set("locale", Value::string("de"));
    account.update(&world.facade).unwrap();
    row(
        world,
        "moqui.security.UserScreenTheme",
        &[
            ("userId", Value::string(user)),
            ("screenThemeTypeEnumId", Value::string("STT_INTERNAL_QUASAR")),
            ("screenThemeId", Value::string("ZONED_QUASAR")),
        ],
    );
}

/// The counts service a theme names is trusted data and reads only that user's rows, and no app's authorization covers
/// it (a Mantle service under the webroot transitions): it runs for the current user without service authorization, in
/// shellData and the shellCounts transition, and the user's own time zone and locale apply. Another user's counts stay
/// refused to a caller with authorization on.
#[test]
fn the_counts_service_runs_for_the_current_user_without_service_authorization_in_the_users_zone() {
    let dir = tree("counts-authz");
    let webroot = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/webroot/screen/webroot.xml"),
    )
    .unwrap();
    let start = webroot.find("<transition name=\"shellCounts\"").unwrap();
    let end = start + webroot[start..].find("</transition>").unwrap() + "</transition>".len();
    let root_text = ROOT.replacen(
        "<subscreens default-item",
        &format!("{}\n    <subscreens default-item", &webroot[start..end]),
        1,
    );
    std::fs::write(dir.join("Root.xml"), root_text).unwrap();
    let world = service_authz_world(&dir);
    zoned_user(&world, "zoned");
    let root = root_of(&dir);
    let expected = json!({"zone": "America/Chicago", "locale": "de", "user": "zoned"});
    let (status, answer) = get(&world, &root, Some("zoned"), "/shellCounts", &[]);
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer, json!({"counts": expected, "suites": {}}));
    let (status, data) = get(&world, &root, Some("zoned"), "/shellData", &[]);
    assert_eq!(status, 200, "{data}");
    assert_eq!(data["counts"], expected, "{data}");

    // the service itself is refused to the user outside the shell, and get#ShellCounts still refuses another user's counts
    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("zoned").unwrap();
    let direct = BTreeMap::from([("userId".to_string(), Value::string("zoned"))]);
    let err = crate::service::sync("test.Shell.get#ZonedCounts", &direct).unwrap_err();
    assert!(err.to_string().contains("not authorized"), "{err}");
    let theirs = BTreeMap::from([("userId".to_string(), Value::string("plain"))]);
    let err = crate::service::sync("org.moqui.ui.ShellServices.get#ShellCounts", &theirs).unwrap_err();
    assert!(err.to_string().contains("not authorized"), "{err}");
    ctx.message().clear_errors();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The shellCounts messages for `user` the topic carried so far.
fn sent_counts(seen: &Arc<Mutex<Vec<serde_json::Value>>>, user: &str) -> Vec<serde_json::Value> {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|body| {
            body["topic"] == "shellCounts" && body["userIds"].as_array().is_some_and(|ids| ids.contains(&json!(user)))
        })
        .cloned()
        .collect()
}

fn wait_for(seen: &Arc<Mutex<Vec<serde_json::Value>>>, user: &str, count: usize, limit: Duration) -> usize {
    let start = Instant::now();
    loop {
        let found = sent_counts(seen, user).len();
        if found >= count || start.elapsed() > limit {
            return found;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A factory that has begun to shut down sends no counts, though a socket listens: its database is closing.
#[test]
fn publish_sends_nothing_once_the_factory_shuts_down() {
    let dir = tree("publish-closing");
    let world = world(&dir);
    let user = format!("closing{}", std::process::id());
    world.user(&user, None);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let keep = Arc::clone(&seen);
    let _subscription = crate::notify::subscribe(
        crate::notify::NOTIFICATION_MESSAGE,
        Arc::new(move |message| keep.lock().unwrap().push(message.body.clone())),
    )
    .unwrap();
    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    assert!(!world.factory.is_shutting_down());
    world.factory.shutdown();
    assert!(world.factory.is_shutting_down());
    let parameters = BTreeMap::from([("userIdList".to_string(), Value::string(&user))]);
    crate::service::sync("org.moqui.ui.ShellServices.publish#ShellCounts", &parameters).unwrap();
    assert_eq!(wait_for(&seen, &user, 1, Duration::from_millis(600)), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn publish_sends_the_counts_on_the_shell_counts_topic_once_per_window_and_after_the_commit() {
    let dir = tree("publish");
    let world = world(&dir);
    let user = format!("counted{}", std::process::id());
    world.user(&user, None);
    crate::service::shell::set_window(&world.factory, Duration::from_millis(400));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let keep = Arc::clone(&seen);
    let _subscription = crate::notify::subscribe(
        crate::notify::NOTIFICATION_MESSAGE,
        Arc::new(move |message| keep.lock().unwrap().push(message.body.clone())),
    )
    .unwrap();
    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let publish = || {
        let parameters = BTreeMap::from([(
            "userIdList".to_string(),
            Value::List(vec![Value::string(&user), Value::string(&user)]),
        )]);
        let started = Instant::now();
        crate::service::sync("org.moqui.ui.ShellServices.publish#ShellCounts", &parameters).unwrap();
        // it does not wait for the counts
        assert!(started.elapsed() < Duration::from_millis(300));
    };

    publish();
    assert_eq!(wait_for(&seen, &user, 1, Duration::from_secs(5)), 1);
    let first = &sent_counts(&seen, &user)[0];
    assert_eq!(
        first["message"],
        json!({"today": 3, "chat": 1, "user": user}),
        "{first}"
    );
    assert_eq!(first["showAlert"], false, "{first}");
    assert_eq!(
        first["notificationMessageId"],
        serde_json::Value::Null,
        "not persisted: {first}"
    );
    // three more inside the window are one send at its end
    publish();
    publish();
    publish();
    assert_eq!(wait_for(&seen, &user, 2, Duration::from_secs(5)), 2);
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(sent_counts(&seen, &user).len(), 2, "the folded requests are one send");

    // in a transaction it waits for the commit, and a rollback sends nothing
    let tx = world.facade.default_transactions().unwrap();
    assert!(tx.begin(None).unwrap());
    publish();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(sent_counts(&seen, &user).len(), 2, "nothing before the commit");
    tx.rollback().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(sent_counts(&seen, &user).len(), 2, "nothing after a rollback");
    assert!(tx.begin(None).unwrap());
    publish();
    tx.commit().unwrap();
    assert_eq!(wait_for(&seen, &user, 3, Duration::from_secs(5)), 3);

    // the sender has no session: the user's time zone and locale are set from the account, so "today" is the user's day
    let zoned = format!("zoned{}", std::process::id());
    zoned_user(&world, &zoned);
    let parameters = BTreeMap::from([("userIdList".to_string(), Value::string(&zoned))]);
    crate::service::sync("org.moqui.ui.ShellServices.publish#ShellCounts", &parameters).unwrap();
    assert_eq!(wait_for(&seen, &zoned, 1, Duration::from_secs(5)), 1);
    assert_eq!(
        sent_counts(&seen, &zoned)[0]["message"],
        json!({"zone": "America/Chicago", "locale": "de", "user": zoned})
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The terminal keeps F9's drawer choice as the `TUI_DRAWER_OPEN` preference through webroot's `/apps/setPreference`
/// (asked for as JSON, it answers 200 with an empty body and the `X-Moqui-Preferences` header), and the shell data gives
/// it back as `tui.drawerOpen`: null until it is set. Alt+P's mouse choice, `TUI_MOUSE`, is `tui.mouse` the same way,
/// and the palette's key scheme, `TUI_KEYS`, is `tui.keyScheme` when it names a scheme.
#[test]
fn the_drawer_choice_is_a_preference_the_shell_data_gives_back() {
    let world = World::open("");
    world.user("plain", None);
    let root = super::webroot().to_string_lossy().into_owned();
    let (status, data) = get(&world, &root, Some("plain"), "/shellData", &[]);
    assert_eq!(status, 200, "{data}");
    assert_eq!(data["tui"]["drawerOpen"], serde_json::Value::Null, "{data}");
    assert_eq!(data["tui"]["mouse"], serde_json::Value::Null, "{data}");
    let set_key = |key: &str, value: &str| {
        let mut post = request("POST", "/apps/setPreference");
        post.set_header("authorization", basic("plain"));
        post.set_header("accept", "application/json");
        post.set_header("content-type", "application/x-www-form-urlencoded");
        post.body = format!("preferenceKey={key}&preferenceValue={value}").into_bytes();
        serve_at(&world.factory, post, &root)
    };
    assert_eq!(set_key("TUI_MOUSE", "false").status, 200);
    let (_, data) = get(&world, &root, Some("plain"), "/shellData", &[]);
    assert_eq!(data["tui"]["mouse"], json!(false), "{data}");
    assert_eq!(data["tui"]["keyScheme"], serde_json::Value::Null, "{data}");
    for (value, expected) in [("classic", json!("classic")), ("vim", serde_json::Value::Null)] {
        assert_eq!(set_key("TUI_KEYS", value).status, 200);
        let (_, data) = get(&world, &root, Some("plain"), "/shellData", &[]);
        assert_eq!(data["tui"]["keyScheme"], expected, "{data}");
    }
    let set = |user: Option<&str>, value: &str| {
        let mut post = request("POST", "/apps/setPreference");
        if let Some(user) = user {
            post.set_header("authorization", basic(user));
        }
        post.set_header("accept", "application/json");
        post.set_header("content-type", "application/x-www-form-urlencoded");
        post.body = format!("preferenceKey=TUI_DRAWER_OPEN&preferenceValue={value}").into_bytes();
        serve_at(&world.factory, post, &root)
    };
    for (value, expected) in [("true", json!(true)), ("false", json!(false))] {
        let response = set(Some("plain"), value);
        assert_eq!(response.status, 200, "{}", response.body_text());
        assert_eq!(response.body_text(), "", "type none answers no body");
        assert!(
            response
                .headers
                .iter()
                .any(|(name, header)| name == "X-Moqui-Preferences" && header.contains("TUI_DRAWER_OPEN")),
            "{:?}",
            response.headers
        );
        let (status, data) = get(&world, &root, Some("plain"), "/shellData", &[]);
        assert_eq!(status, 200, "{data}");
        assert_eq!(data["tui"]["drawerOpen"], expected, "{data}");
    }
    // no user: setPreference refuses with a 401, as Java's AuthenticationRequiredException gave.
    let response = set(None, "true");
    assert_eq!(response.status, 401, "{}", response.body_text());
    assert!(
        response.body_text().contains("Authentication required"),
        "{}",
        response.body_text()
    );
}

/// A color scheme's style sheet (`/apps/colorSchemeCss`, no login needed): the brand colors as Quasar's `--q-*` and
/// `!important`, the others as `--m-*`, the dark panel and page also as `--q-dark` and `--q-dark-page`, the dark link giving way
/// to the user's accent color, then the scheme's extra CSS. A value that could break out of its declaration is left out, and an
/// unknown scheme is an empty sheet.
#[test]
fn a_color_scheme_is_a_style_sheet_of_its_tokens() {
    let world = World::open("");
    shell_services(&world);
    let root = super::webroot().to_string_lossy().into_owned();
    let mut scheme = world.facade.make_value("moqui.screen.ScreenColorScheme").unwrap();
    scheme.set("colorSchemeId", Value::string("TEST_SCHEME"));
    scheme.set(
        "extraCss",
        Value::string("body :focus-visible { outline:3px solid red; }"),
    );
    scheme.create(&world.facade).unwrap();
    for (mode, name, value) in [
        ("SCM_LIGHT", "primary", "#2563eb"),
        ("SCM_LIGHT", "page-bg", "#f1f5f9"),
        ("SCM_LIGHT", "text", "red; } body { display:none"),
        ("SCM_DARK", "panel-bg", "#111827"),
        ("SCM_DARK", "page-bg", "#0b1120"),
        ("SCM_DARK", "link", "#93c5fd"),
    ] {
        let mut color = world.facade.make_value("moqui.screen.ScreenColorSchemeColor").unwrap();
        color.set("colorSchemeId", Value::string("TEST_SCHEME"));
        color.set("colorModeEnumId", Value::string(mode));
        color.set("colorName", Value::string(name));
        color.set("colorValue", Value::string(value));
        color.create(&world.facade).unwrap();
    }
    let sheet = |id: &str| {
        let mut get = request("GET", "/apps/colorSchemeCss");
        get.query.push(("colorSchemeId".to_string(), id.to_string()));
        serve_at(&world.factory, get, &root)
    };
    let response = sheet("TEST_SCHEME");
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert!(
        response
            .headers
            .iter()
            .any(|(name, value)| name == "Content-Type" && value.starts_with("text/css")),
        "{:?}",
        response.headers
    );
    let css = response.body_text();
    assert!(
        css.contains("body:not(.body--dark) { --m-page-bg:#f1f5f9; --q-primary:#2563eb !important; }"),
        "{css}"
    );
    assert!(css.contains("--m-link:var(--m-accent-dark-link, #93c5fd)"), "{css}");
    assert!(
        css.contains("--m-panel-bg:#111827; --q-dark:#111827 !important"),
        "{css}"
    );
    assert!(
        css.contains("--m-page-bg:#0b1120; --q-dark-page:#0b1120 !important"),
        "{css}"
    );
    assert!(
        !css.contains("display:none"),
        "a value that breaks out of its declaration is left out: {css}"
    );
    assert!(
        css.ends_with("body :focus-visible { outline:3px solid red; }\n"),
        "{css}"
    );
    let response = sheet("NO_SUCH_SCHEME");
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert_eq!(response.body_text(), "");
}

const APPEARANCE_SERVICES: &str = r#"<services>
    <service verb="adjust" noun="Appearance" authenticate="false">
        <description>as a station's component would: the second scheme by default, and no fonts to choose</description>
        <in-parameters><parameter name="userId"/><parameter name="screenThemeId"/><parameter name="appearance" type="Map"/></in-parameters>
        <out-parameters><parameter name="appearance" type="Map"/></out-parameters>
        <actions><script>appearance.defaultSchemeId = 'SECOND'; appearance.policy.fonts = false; appearance.seenUser = userId</script></actions>
    </service>
    <service verb="fail" noun="Appearance" authenticate="false">
        <in-parameters><parameter name="appearance" type="Map"/></in-parameters>
        <out-parameters><parameter name="appearance" type="Map"/></out-parameters>
        <actions><script>throw new Error('the station is down')</script></actions>
    </service>
</services>"#;

/// A theme's appearance (`get#Appearance`): its default scheme, its policy and its appearance services, each getting what
/// the one before answered (a failing one is skipped). `setPreference` refuses a key the result locks with a 403 and
/// stores the others; the locked value is not given back.
#[test]
fn the_appearance_policy_and_services_of_the_theme_decide_what_a_user_may_change() {
    let world = World::open("");
    world.user("plain", None);
    let dir = std::env::temp_dir().join(format!("moqui-appearance-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("service/test")).unwrap();
    std::fs::write(dir.join("service/test/Look.xml"), APPEARANCE_SERVICES).unwrap();
    load_services(&world, &[dir.join("service/test/Look.xml"), shell_services_xml()]);
    row(
        &world,
        "moqui.screen.ScreenTheme",
        &[
            ("screenThemeId", Value::string("DEFAULT_QUASAR")),
            ("screenThemeTypeEnumId", Value::string("STT_INTERNAL_QUASAR")),
        ],
    );
    for (id, sequence) in [("FIRST", 1), ("SECOND", 2)] {
        row(
            &world,
            "moqui.screen.ScreenColorScheme",
            &[
                ("colorSchemeId", Value::string(id)),
                ("screenThemeId", Value::string("DEFAULT_QUASAR")),
                ("sequenceNum", Value::I64(sequence)),
            ],
        );
    }
    theme_value(&world, "DEFAULT_QUASAR", 1, "STRT_DEFAULT_COLOR_SCHEME", "FIRST");
    theme_value(
        &world,
        "DEFAULT_QUASAR",
        2,
        "STRT_APPEARANCE_POLICY",
        r#"{"accent": false}"#,
    );
    theme_value(
        &world,
        "DEFAULT_QUASAR",
        3,
        "STRT_APPEARANCE_SERVICE",
        "test.Look.fail#Appearance",
    );
    theme_value(
        &world,
        "DEFAULT_QUASAR",
        4,
        "STRT_APPEARANCE_SERVICE",
        "test.Look.adjust#Appearance",
    );

    let root = super::webroot().to_string_lossy().into_owned();
    let set = |key: &str, value: &str| {
        let mut post = request("POST", "/apps/setPreference");
        post.set_header("authorization", basic("plain"));
        post.set_header("accept", "application/json");
        post.set_header("content-type", "application/x-www-form-urlencoded");
        post.body = format!("preferenceKey={key}&preferenceValue={value}").into_bytes();
        serve_at(&world.factory, post, &root)
    };
    for key in ["THEME_PRIMARY_COLOR", "THEME_FONT_BODY"] {
        let response = set(key, "x");
        assert_eq!(response.status, 403, "{key}: {}", response.body_text());
        assert!(response.body_text().contains(key), "{}", response.body_text());
    }
    assert_eq!(set("THEME_RADIUS", "square").status, 200);
    assert_eq!(
        set("QUASAR_LEFT_OPEN", "true").status,
        200,
        "not an appearance preference"
    );

    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("plain").unwrap();
    assert!(crate::user::set_preference("THEME_PRIMARY_COLOR_DARK", Some("#fff")).is_err());
    let out = crate::service::sync("org.moqui.ui.ShellServices.get#Appearance", &BTreeMap::new()).unwrap();
    let appearance = out.get("appearance").map(moqui_lib::json::to_json).unwrap();
    assert_eq!(appearance["screenThemeId"], json!("DEFAULT_QUASAR"), "{appearance}");
    assert_eq!(appearance["seenUser"], json!("plain"), "{appearance}");
    assert_eq!(appearance["defaultSchemeId"], json!("SECOND"), "{appearance}");
    assert_eq!(appearance["schemeId"], json!("SECOND"), "{appearance}");
    assert_eq!(appearance["policy"]["accent"], json!(false), "{appearance}");
    assert_eq!(appearance["policy"]["fonts"], json!(false), "{appearance}");
    assert_eq!(appearance["policy"]["scheme"], json!(true), "{appearance}");
    assert_eq!(appearance["values"], json!({"THEME_RADIUS": "square"}), "{appearance}");
    assert_eq!(
        names(&appearance["colorSchemes"], "id"),
        ["FIRST", "SECOND"],
        "{appearance}"
    );
    // the policy alone, as JSON text, is the same
    let out = crate::service::sync("org.moqui.ui.ShellServices.get#AppearancePolicy", &BTreeMap::new()).unwrap();
    let text = out
        .get("policy")
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default();
    let policy: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(policy, appearance["policy"], "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn theme(world: &World, id: &str, kind: &str, parent: Option<&str>, description: &str) {
    let mut fields = vec![
        ("screenThemeId", Value::string(id)),
        ("screenThemeTypeEnumId", Value::string(kind)),
        ("description", Value::string(description)),
    ];
    if let Some(parent) = parent {
        fields.push(("parentScreenThemeId", Value::string(parent)));
    }
    row(world, "moqui.screen.ScreenTheme", &fields);
}

/// A theme with a parent (docs/ui/Qvt-Client.md, Themes): a resource type it has any row of is its own (one empty row
/// hides the parent's), another comes from the parent; its color schemes come before the parent's and its default may
/// be one of those. A parent cycle ends the chain and is logged once.
#[test]
fn a_theme_takes_what_it_does_not_set_from_its_parent() {
    let world = World::open("");
    theme(&world, "BASE_QUASAR", "STT_INTERNAL_QUASAR", None, "Base");
    theme(
        &world,
        "CHILD_QUASAR",
        "STT_INTERNAL_QUASAR",
        Some("BASE_QUASAR"),
        "Child",
    );
    theme(&world, "LOOP_A", "STT_LOOP", Some("LOOP_B"), "");
    theme(&world, "LOOP_B", "STT_LOOP", Some("LOOP_A"), "");
    theme_value(&world, "BASE_QUASAR", 1, "STRT_STYLESHEET", "/base.css");
    theme_value(&world, "BASE_QUASAR", 2, "STRT_STYLESHEET", "/shell.css");
    theme_value(&world, "BASE_QUASAR", 3, "STRT_HEADER_LOGO", "/logo.png");
    theme_value(&world, "BASE_QUASAR", 4, "STRT_TRAY_CHAT", "BasicComms/Chat");
    theme_value(&world, "CHILD_QUASAR", 1, "STRT_STYLESHEET", "/shell.css");
    theme_value(&world, "CHILD_QUASAR", 2, "STRT_STYLESHEET", "/child.css");
    theme_value(&world, "CHILD_QUASAR", 3, "STRT_TRAY_CHAT", "");
    theme_value(&world, "CHILD_QUASAR", 4, "STRT_DEFAULT_COLOR_SCHEME", "BASE_SCHEME");
    for (id, owner) in [("BASE_SCHEME", "BASE_QUASAR"), ("CHILD_SCHEME", "CHILD_QUASAR")] {
        row(
            &world,
            "moqui.screen.ScreenColorScheme",
            &[
                ("colorSchemeId", Value::string(id)),
                ("screenThemeId", Value::string(owner)),
                ("sequenceNum", Value::I64(1)),
            ],
        );
    }
    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    let values = |theme: &str, kind: &str| crate::screen::sri::theme_resource_values(theme, kind).unwrap();
    assert_eq!(
        values("CHILD_QUASAR", "STRT_STYLESHEET"),
        ["/shell.css", "/child.css"],
        "its own replace the parent's"
    );
    assert_eq!(
        values("CHILD_QUASAR", "STRT_HEADER_LOGO"),
        ["/logo.png"],
        "from the parent"
    );
    assert!(
        values("CHILD_QUASAR", "STRT_TRAY_CHAT").is_empty(),
        "an empty row hides the parent's"
    );
    assert_eq!(values("BASE_QUASAR", "STRT_TRAY_CHAT"), ["BasicComms/Chat"]);

    let lines = Arc::new(Mutex::new(Vec::new()));
    tracing::subscriber::with_default(crate::testing::LogSubscriber(Arc::clone(&lines)), || {
        for _ in 0..3 {
            assert_eq!(crate::screen::sri::theme_chain("LOOP_A"), ["LOOP_A", "LOOP_B"]);
        }
        assert!(values("LOOP_A", "STRT_STYLESHEET").is_empty());
    });
    let text = logged(&lines);
    assert_eq!(text.matches("The parents of theme LOOP_A").count(), 1, "{text}");

    let appearance = crate::screen::sri::appearance::build_appearance(None, "CHILD_QUASAR").unwrap();
    let appearance = moqui_lib::json::to_json(&Value::Map(appearance));
    assert_eq!(
        names(&appearance["colorSchemes"], "id"),
        ["CHILD_SCHEME", "BASE_SCHEME"],
        "{appearance}"
    );
    assert_eq!(
        appearance["defaultSchemeId"],
        json!("BASE_SCHEME"),
        "a scheme of the parent: {appearance}"
    );
    assert_eq!(appearance["schemeId"], json!("BASE_SCHEME"), "{appearance}");
    assert_eq!(
        names(&appearance["themes"], "id"),
        ["BASE_QUASAR", "CHILD_QUASAR"],
        "the Quasar themes: {appearance}"
    );
}

/// The account menu's Theme (`/apps/setScreenTheme`, `set#UserScreenTheme`): a user picks a Quasar theme the appearance
/// offers. Their own `UserScreenTheme` is written, or deleted when the pick is the theme their groups give them, and
/// their color scheme is cleared. Refused, with nothing written: a theme of another type, an unknown one, a choice the
/// current theme's policy locks, and a request with no user.
#[test]
fn a_user_chooses_a_quasar_theme_the_appearance_offers() {
    let world = World::open("");
    world.user("plain", None);
    world.user("grouped", Some("STAFF"));
    load_services(&world, &[shell_services_xml()]);
    theme(&world, "DEFAULT_QUASAR", "STT_INTERNAL_QUASAR", None, "Default");
    theme(
        &world,
        "GREEN_QUASAR",
        "STT_INTERNAL_QUASAR",
        Some("DEFAULT_QUASAR"),
        "Green",
    );
    theme(
        &world,
        "LOCKED_QUASAR",
        "STT_INTERNAL_QUASAR",
        Some("DEFAULT_QUASAR"),
        "Locked",
    );
    theme(&world, "HTML_THEME", "STT_INTERNAL", None, "Html");
    theme_value(
        &world,
        "LOCKED_QUASAR",
        1,
        "STRT_APPEARANCE_POLICY",
        r#"{"theme": false}"#,
    );
    row(
        &world,
        "moqui.security.UserGroupScreenTheme",
        &[
            ("userGroupId", Value::string("STAFF")),
            ("screenThemeTypeEnumId", Value::string("STT_INTERNAL_QUASAR")),
            ("screenThemeId", Value::string("GREEN_QUASAR")),
            ("sequenceNum", Value::I64(1)),
        ],
    );

    let root = super::webroot().to_string_lossy().into_owned();
    let post = |user: Option<&str>, theme: &str| {
        let mut post = request("POST", "/apps/setScreenTheme");
        if let Some(user) = user {
            post.set_header("authorization", basic(user));
        }
        post.set_header("accept", "application/json");
        post.set_header("content-type", "application/x-www-form-urlencoded");
        post.body = format!("screenThemeId={theme}").into_bytes();
        serve_at(&world.factory, post, &root)
    };
    let own = |user: &str| {
        let ctx = world.factory.new_context();
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        world
            .facade
            .find("moqui.security.UserScreenTheme")
            .unwrap()
            .eq("userId", Value::string(user))
            .eq("screenThemeTypeEnumId", Value::string("STT_INTERNAL_QUASAR"))
            .one()
            .unwrap()
            .and_then(|row| row.get("screenThemeId").map(moqui_lib::object::to_plain_string))
    };
    assert_eq!(post(None, "GREEN_QUASAR").status, 401);

    {
        let ctx = world.factory.new_context();
        let _entered = ctx.enter();
        crate::user::internal_login_user("plain").unwrap();
        crate::user::set_preference("THEME_COLOR_SCHEME", Some("SLATE")).unwrap();
        let out = crate::service::sync("org.moqui.ui.ShellServices.get#Appearance", &BTreeMap::new()).unwrap();
        let appearance = out.get("appearance").map(moqui_lib::json::to_json).unwrap();
        assert_eq!(appearance["screenThemeId"], json!("DEFAULT_QUASAR"), "{appearance}");
        assert_eq!(
            names(&appearance["themes"], "description"),
            ["Default", "Green", "Locked"],
            "{appearance}"
        );
        assert_eq!(appearance["policy"]["theme"], json!(true), "{appearance}");
    }
    for refused in ["HTML_THEME", "NO_SUCH_THEME"] {
        let response = post(Some("plain"), refused);
        assert_eq!(response.status, 403, "{refused}: {}", response.body_text());
        assert_eq!(own("plain"), None, "{refused}");
    }
    let response = post(Some("plain"), "GREEN_QUASAR");
    assert_eq!(response.status, 200, "{}", response.body_text());
    assert!(
        response.body_text().contains("GREEN_QUASAR"),
        "{}",
        response.body_text()
    );
    assert_eq!(own("plain").as_deref(), Some("GREEN_QUASAR"));
    {
        let ctx = world.factory.new_context();
        let _entered = ctx.enter();
        assert_eq!(
            crate::user::get_preference_for("THEME_COLOR_SCHEME", Some("plain")).unwrap(),
            None,
            "a new theme opens in its own scheme"
        );
    }
    // back to the theme the user gets without a row of their own: the row goes
    assert_eq!(post(Some("plain"), "DEFAULT_QUASAR").status, 200);
    assert_eq!(own("plain"), None);

    // a member of a group with a theme: the group's is the one without a row
    assert_eq!(post(Some("grouped"), "DEFAULT_QUASAR").status, 200);
    assert_eq!(own("grouped").as_deref(), Some("DEFAULT_QUASAR"));
    assert_eq!(post(Some("grouped"), "GREEN_QUASAR").status, 200);
    assert_eq!(own("grouped"), None);

    // a theme whose policy locks the choice: it can be picked, and then not left
    assert_eq!(post(Some("plain"), "LOCKED_QUASAR").status, 200);
    let response = post(Some("plain"), "DEFAULT_QUASAR");
    assert_eq!(response.status, 403, "{}", response.body_text());
    assert!(
        response.body_text().contains("does not allow choosing another theme"),
        "{}",
        response.body_text()
    );
    assert_eq!(own("plain").as_deref(), Some("LOCKED_QUASAR"));
}

/// One execution context renders several screens, as a spec, a TUI session or an agent's renders do: the shell data
/// (whose counts service runs with authorization disabled by the framework and takes the Java idiom
/// `wasDisabled = disableAuthz(); ...; if (!wasDisabled) enableAuthz()`), a screen and a transition under an app whose
/// inheritable authorization is ALWAYS, a service called from that transition. None of them leaves authorization
/// disabled after it: the user is still refused the screen of an app they may not open.
#[test]
fn renders_under_always_and_the_shell_counts_leave_authorization_as_it_was() {
    let dir = tree("authz-scope");
    std::fs::write(
        dir.join("Apps/Open/List.xml"),
        r#"<screen require-authentication="true" default-menu-title="List">
            <transition name="touch"><actions><script><![CDATA[
                const shellData = sri.getShellData()
                const out = ec.service.sync().name('test.Shell.get#IdiomCounts').parameters({userId: ec.user.userId}).call()
                ec.web.sendJsonResponse({counts: shellData.counts, direct: out.counts, disabled: ec.artifactExecution.authzDisabled()})
            ]]></script></actions><default-response type="none"/></transition>
            <actions><script>const shellData = sri.getShellData()</script></actions>
            <widgets><label text="List"/></widgets></screen>"#,
    )
    .unwrap();
    let world = world(&dir);
    world.user("idiom", None);
    theme_value(
        &world,
        "IDIOM_QUASAR",
        1,
        "STRT_SHELL_COUNTS_SERVICE",
        "test.Shell.get#IdiomCounts",
    );
    row(
        &world,
        "moqui.security.UserScreenTheme",
        &[
            ("userId", Value::string("idiom")),
            ("screenThemeTypeEnumId", Value::string("STT_INTERNAL_QUASAR")),
            ("screenThemeId", Value::string("IDIOM_QUASAR")),
        ],
    );
    let root = root_of(&dir);
    let secret = dir.join("Apps/Secret.xml").to_string_lossy().into_owned();
    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("idiom").unwrap();
    let test = crate::screen::ScreenTest::new(&world.factory).root_screen(root.clone());
    let still_refused = |step: &str| {
        assert!(!ctx.authz_disabled(), "authorization is disabled after {step}");
        let err = crate::user::authorize("AT_XML_SCREEN", &secret, "view").unwrap_err();
        assert!(err.to_string().contains("not authorized"), "after {step}: {err}");
    };
    still_refused("login");

    // the shell data: its counts service ran with authorization disabled, by the framework
    let data = test.render("shellData", BTreeMap::new()).unwrap();
    assert_eq!(data.status(), 200, "{}", data.text());
    let data = data.json().unwrap();
    assert_eq!(data["counts"], json!({"idiom": true, "wasDisabled": true}), "{data}");
    still_refused("the shell data");

    // a screen under ALWAYS whose actions get the shell data
    let list = test.render("apps/open/List", BTreeMap::new()).unwrap();
    assert_eq!(list.status(), 200, "{}", list.text());
    assert!(list.text().contains("List"), "{}", list.text());
    still_refused("a screen under ALWAYS");

    // a transition under ALWAYS: the shell data, and the service called directly with authorization on
    let touch = test.render("apps/open/List/touch", BTreeMap::new()).unwrap();
    assert_eq!(touch.status(), 200, "{}", touch.text());
    let touch = touch.json().unwrap();
    assert_eq!(touch["direct"], json!({"idiom": true, "wasDisabled": false}), "{touch}");
    assert_eq!(touch["disabled"], json!(false), "{touch}");
    still_refused("a transition under ALWAYS");

    // the screen the user may not open is still refused by a render
    let refused = test.render("apps/secret", BTreeMap::new());
    assert!(
        refused.as_ref().map_or(true, |out| !out.text().contains("secret")),
        "{:?}",
        refused.map(|out| out.text())
    );
    still_refused("a refused render");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The provider hooks (plans/archive/Comms-Framework.md §3.3): call#Providers calls each provider of the apps the user may open,
/// as its app; a failing read is left out in failedParts while the others answer; a hook nobody declares is unavailable;
/// a mutation stops at the first failure; sourceId calls one.
#[test]
fn providers_of_the_apps_the_user_may_open_answer_and_a_failing_one_is_left_out() {
    let dir = tree("hooks");
    let world = world(&dir);
    let root = root_of(&dir);
    let call = |user: &str, query: &[(&str, &str)]| get(&world, &root, Some(user), "/providers", query);

    let lines = Arc::new(Mutex::new(Vec::new()));
    let (status, plain) = tracing::subscriber::with_default(crate::testing::LogSubscriber(Arc::clone(&lines)), || {
        call("plain", &[("hook", "inbox-source")])
    });
    assert_eq!(status, 200, "{plain}");
    assert_eq!(names(&plain["results"], "sourceId"), ["open.one"], "{plain}");
    assert_eq!(plain["results"][0]["threadList"][0]["subject"], "hello");
    assert!(
        plain["results"][0]["stack"]
            .as_str()
            .unwrap_or("")
            .contains("Apps/Open.xml"),
        "a provider runs as its app: {plain}"
    );
    assert_eq!(names(&plain["failedParts"], "sourceId"), ["open.down"], "{plain}");
    assert_eq!(plain["unavailable"], false);
    let text = logged(&lines);
    assert!(text.contains("inbox-source provider open.down"), "{text}");
    assert!(text.contains("needs a name and a service"), "{text}");

    // two apps' providers for one hook both answer, in sequence order, for a user who may open both
    let (_, admin) = call("admin", &[("hook", "inbox-source")]);
    assert_eq!(
        names(&admin["results"], "sourceId"),
        ["open.one", "secret.two"],
        "{admin}"
    );

    // a hook nobody declares is unavailable, which is not the same as no answer
    let (_, none) = call("plain", &[("hook", "call-context")]);
    assert_eq!(none["unavailable"], true, "{none}");
    assert_eq!(none["results"], json!([]));

    // a mutation stops at the first failure, which is an error; sourceId calls that provider alone
    let (_, mutation) = call("plain", &[("hook", "inbox-source"), ("mutation", "true")]);
    assert!(
        mutation["errors"].as_str().unwrap_or("").contains("the inbox is down"),
        "{mutation}"
    );
    assert_eq!(mutation["results"], json!([]), "{mutation}");
    let (_, one) = call(
        "plain",
        &[("hook", "inbox-source"), ("mutation", "true"), ("sourceId", "open.one")],
    );
    assert_eq!(names(&one["results"], "sourceId"), ["open.one"], "{one}");
    assert_eq!(one["errors"], "", "{one}");

    // a hook that is not one is refused
    let (_, bad) = call("plain", &[("hook", "frobnicate")]);
    assert!(
        bad["errors"].as_str().unwrap_or("").contains("not a provider hook"),
        "{bad}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A provider runs as its app, by the user's own grant of the app (DC-UI-043): called from under a caller's inheritable
/// always-allow of every action (a service group's, as the XMPP client services are), what it calls is authorized as the
/// app, which grants view, and not as the caller, so a write it tries is refused. Before, the app's frame inherited the
/// caller's grant, and with it none of the app's entity filters applied.
#[test]
fn a_provider_runs_with_its_apps_own_grant_not_one_its_caller_inherits() {
    let dir = tree("own-grant");
    let world = service_authz_world(&dir);
    let root = root_of(&dir);
    row(
        &world,
        "moqui.security.ArtifactGroupMember",
        &[
            ("artifactGroupId", Value::string("CALLERS")),
            ("artifactName", Value::string("test.Shell.call#Reach")),
            ("artifactTypeEnumId", Value::string("AT_SERVICE")),
            ("nameIsPattern", Value::string("N")),
            ("inheritAuthz", Value::string("Y")),
        ],
    );
    row(
        &world,
        "moqui.security.ArtifactAuthz",
        &[
            ("artifactAuthzId", Value::string("CALLERS_ALL")),
            ("userGroupId", Value::string("ALL_USERS")),
            ("artifactGroupId", Value::string("CALLERS")),
            ("authzTypeEnumId", Value::string("AUTHZT_ALWAYS")),
            ("authzActionEnumId", Value::string("AUTHZA_ALL")),
        ],
    );
    let (status, out) = get(&world, &root, Some("plain"), "/reach", &[]);
    assert_eq!(status, 200, "{out}");
    assert_eq!(out["errors"], "", "{out}");
    assert_eq!(names(&out["results"], "sourceId"), ["open.reach"], "{out}");
    assert_eq!(
        out["results"][0]["wrote"], false,
        "the provider wrote under its caller's grant: {out}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A guarded hook (`world-source`): its providers are asked for from outside the app, so each names the screen that guards
/// it. One with no screen, or whose path is no screen of its app, is logged and left out; one whose screen the user may not
/// view is left out without a word; and one that runs does so as that screen, so a section's own grant decides what it may
/// do, and the app's where the section has none, whatever the caller may.
#[test]
fn a_guarded_provider_runs_as_the_screen_that_guards_it_and_only_where_that_screen_opens() {
    let dir = tree("guarded");
    let open = dir.join("Apps/Open.xml");
    let screen = std::fs::read_to_string(&open).unwrap();
    let sources = r#"<world-source name="open.reading" service="test.Shell.get#Reach" screen="open/List" sequence="1"/>
        <world-source name="open.section" service="test.Shell.get#Reach" screen="open/Sub/Deep1" sequence="2"/>
        <world-source name="open.root" service="test.Shell.get#Reach" screen="open" sequence="3"/>
        <world-source name="open.bare" service="test.Shell.get#Reach"/>
        <world-source name="open.other" service="test.Shell.get#Reach" screen="secret"/>
        <world-source name="open.lost" service="test.Shell.get#Reach" screen="open/NoSuchScreen"/>"#;
    std::fs::write(&open, screen.replace("<frobnicate/>", sources)).unwrap();
    let world = service_authz_world(&dir);
    let root = root_of(&dir);
    // the app's view record as an allow, which a section's own record may refuse below it
    let mut view = world.facade.make_value("moqui.security.ArtifactAuthz").unwrap();
    view.set("artifactAuthzId", Value::string("OPEN_VIEW"));
    view.set("authzTypeEnumId", Value::string("AUTHZT_ALLOW"));
    view.update(&world.facade).unwrap();
    // the section's records: every action for everyone, and a refusal for the group of grouped
    let section = dir.join("Apps/Open/Sub/Deep1.xml").to_string_lossy().into_owned();
    world.grant_screen("SECTION_NONE", "COUNTERS", &section, "AUTHZT_DENY");
    world.grant_screen("SECTION_ALL", "ALL_USERS", &section, "AUTHZT_ALLOW");
    let mut every = world.facade.make_value("moqui.security.ArtifactAuthz").unwrap();
    every.set("artifactAuthzId", Value::string("SECTION_ALL"));
    every.set("authzActionEnumId", Value::string("AUTHZA_ALL"));
    every.update(&world.facade).unwrap();
    let lines = Arc::new(Mutex::new(Vec::new()));
    let ask = |user: &str| {
        let (status, out) = get(&world, &root, Some(user), "/providers", &[("hook", "world-source")]);
        assert_eq!(status, 200, "{out}");
        assert_eq!(out["errors"], "", "{out}");
        assert_eq!(out["failedParts"], json!([]), "{out}");
        let wrote: Vec<(String, bool)> = out["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["sourceId"].as_str().unwrap().to_string(),
                    row["wrote"].as_bool().unwrap(),
                )
            })
            .collect();
        wrote
    };
    let got = |name: &str, wrote: bool| (name.to_string(), wrote);
    let plain = tracing::subscriber::with_default(crate::testing::LogSubscriber(Arc::clone(&lines)), || ask("plain"));
    assert_eq!(
        plain,
        [
            got("open.reading", false),
            got("open.section", true),
            got("open.root", false)
        ],
        "the app grants view, the section every action"
    );
    let text = logged(&lines);
    assert!(text.contains("open.bare names no screen that guards it"), "{text}");
    assert!(
        text.contains("open.other") && text.contains("not a screen of the app"),
        "{text}"
    );
    assert!(text.contains("open.lost"), "{text}");

    let lines = Arc::new(Mutex::new(Vec::new()));
    let grouped =
        tracing::subscriber::with_default(crate::testing::LogSubscriber(Arc::clone(&lines)), || ask("grouped"));
    assert_eq!(grouped, [got("open.reading", false), got("open.root", false)]);
    assert!(
        !logged(&lines).contains("open.section"),
        "a refusal is not an error: {}",
        logged(&lines)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// An act (`world-act`) is guarded as a reading is, runs only as a mutation and by its name, and never for a user whose
/// grant of its screen is to view, whatever its service says of itself; and a reading never runs as a mutation.
#[test]
fn an_act_runs_alone_as_a_change_of_the_screen_that_guards_it() {
    let dir = tree("acts");
    let open = dir.join("Apps/Open.xml");
    let screen = std::fs::read_to_string(&open).unwrap();
    let acts = r#"<world-source name="open.reading" service="test.Shell.take#Thing" screen="open/Sub/Deep1"/>
        <world-act name="open.take" service="test.Shell.take#Thing" screen="open/Sub/Deep1" sequence="1"/>
        <world-act name="open.viewed" service="test.Shell.take#Thing" screen="open/List" sequence="2"/>
        <world-act name="open.peek" service="test.Shell.take#Peek" screen="open/Sub/Deep1" sequence="3"/>
        <world-act name="open.free" service="test.Shell.take#Open" screen="open/Sub/Deep1" sequence="4"/>
        <world-act name="open.bare" service="test.Shell.take#Thing"/>"#;
    std::fs::write(&open, screen.replace("<frobnicate/>", acts)).unwrap();
    let world = service_authz_world(&dir);
    let root = root_of(&dir);
    // the app lets everyone view, and its section has every action, but nothing for the group of grouped
    let mut view = world.facade.make_value("moqui.security.ArtifactAuthz").unwrap();
    view.set("artifactAuthzId", Value::string("OPEN_VIEW"));
    view.set("authzTypeEnumId", Value::string("AUTHZT_ALLOW"));
    view.update(&world.facade).unwrap();
    let section = dir.join("Apps/Open/Sub/Deep1.xml").to_string_lossy().into_owned();
    world.grant_screen("SECTION_NONE", "COUNTERS", &section, "AUTHZT_DENY");
    world.grant_screen("SECTION_ALL", "ALL_USERS", &section, "AUTHZT_ALLOW");
    let mut every = world.facade.make_value("moqui.security.ArtifactAuthz").unwrap();
    every.set("artifactAuthzId", Value::string("SECTION_ALL"));
    every.set("authzActionEnumId", Value::string("AUTHZA_ALL"));
    every.update(&world.facade).unwrap();
    let call = |user: &str, query: &[(&str, &str)]| {
        let (status, out) = get(&world, &root, Some(user), "/providers", query);
        assert_eq!(status, 200, "{out}");
        out
    };
    let act = |user: &str, name: &str| call(user, &[("hook", "world-act"), ("mutation", "true"), ("sourceId", name)]);
    let refused = |out: &serde_json::Value, words: &str| {
        assert!(out["errors"].as_str().unwrap_or("").contains(words), "{words}: {out}");
        assert_eq!(out["results"], json!([]), "{out}");
    };

    let done = act("plain", "open.take");
    assert_eq!(done["errors"], "", "{done}");
    assert_eq!(names(&done["results"], "sourceId"), ["open.take"], "{done}");
    assert_eq!(done["results"][0]["taken"], "hello");
    assert!(
        done["results"][0]["stack"].as_str().unwrap_or("").contains("Deep1.xml"),
        "an act runs as its screen: {done}"
    );

    // only as a mutation, and one by its name
    refused(&call("plain", &[("hook", "world-act")]), "called with mutation");
    refused(
        &call("plain", &[("hook", "world-act"), ("sourceId", "open.take")]),
        "called with mutation",
    );
    refused(
        &call("plain", &[("hook", "world-act"), ("mutation", "true")]),
        "the sourceId of one act",
    );
    // and a reading never as one
    refused(
        &call(
            "plain",
            &[
                ("hook", "world-source"),
                ("mutation", "true"),
                ("sourceId", "open.reading"),
            ],
        ),
        "only reads",
    );

    // a user who may only view the screen is refused by its own grant; an act that would run for one all the same never runs
    refused(&act("plain", "open.viewed"), "not authorized");
    refused(&act("plain", "open.peek"), "not authorized as a change");
    refused(&act("plain", "open.free"), "not authorized as a change");
    // one that names no screen, or whose screen the user may not view, is not there
    for (user, name) in [("plain", "open.bare"), ("grouped", "open.take")] {
        let out = act(user, name);
        assert_eq!(out["unavailable"], true, "{out}");
        assert_eq!(out["results"], json!([]), "{out}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The rows of a guarded provider are those its app shows the user: the filter sets of the app's own record hold for what the
/// provider finds, though its service checks nothing and it was asked for from a screen that has none.
#[test]
fn a_guarded_provider_finds_only_the_rows_its_apps_filters_leave() {
    let dir = tree("guarded-rows");
    let open = dir.join("Apps/Open.xml");
    let screen = std::fs::read_to_string(&open).unwrap();
    let source = r#"<world-source name="open.rows" service="test.Shell.get#Rows" screen="open/List"/>"#;
    std::fs::write(&open, screen.replace("<frobnicate/>", source)).unwrap();
    let text = Value::string;
    let owners = |filtered: bool| {
        // entities too, as the default configuration has it: a filter holds only where their authorization is checked
        let context = crate::context::ExecutionContextFactory::test_context_with_conf(
            "<moqui-conf><artifact-execution-facade><artifact-execution type=\"AT_XML_SCREEN\" authz-enabled=\"true\"/>\
             <artifact-execution type=\"AT_SERVICE\" authz-enabled=\"true\"/>\
             <artifact-execution type=\"AT_ENTITY\" authz-enabled=\"true\"/></artifact-execution-facade></moqui-conf>",
        );
        let (facade, _entities) = crate::user::facade_with(
            r#"<entities><entity entity-name="Load" package="test.shell"><field name="loadId" type="id" is-pk="true"/>
                <field name="ownerPartyId" type="id"/></entity></entities>"#,
        );
        let world = filled(World::open_on(context, facade), &dir);
        for (id, owner) in [("1", "OURS"), ("2", "THEIRS")] {
            row(
                &world,
                "test.shell.Load",
                &[("loadId", text(id)), ("ownerPartyId", text(owner))],
            );
        }
        if filtered {
            row(
                &world,
                "moqui.security.EntityFilterSet",
                &[("entityFilterSetId", text("OPEN_ROWS"))],
            );
            row(
                &world,
                "moqui.security.EntityFilter",
                &[
                    ("entityFilterId", text("OPEN_ROWS_OWNER")),
                    ("entityFilterSetId", text("OPEN_ROWS")),
                    ("entityName", text("test.shell.Load")),
                    ("filterMap", text("({ ownerPartyId: 'OURS' })")),
                ],
            );
            row(
                &world,
                "moqui.security.ArtifactAuthzFilter",
                &[
                    ("artifactAuthzId", text("OPEN_VIEW")),
                    ("entityFilterSetId", text("OPEN_ROWS")),
                ],
            );
        }
        let root = root_of(&dir);
        let (status, out) = get(&world, &root, Some("plain"), "/providers", &[("hook", "world-source")]);
        assert_eq!(status, 200, "{out}");
        assert_eq!(out["errors"], "", "{out}");
        out["results"][0]["owners"].clone()
    };
    assert_eq!(owners(false), json!(["OURS", "THEIRS"]), "with no filter");
    assert_eq!(owners(true), json!(["OURS"]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A provider a component's conf registers (Mantle's `sms-consent` answer) is asked beside the apps' even when an app's
/// provider has its name: no app stands in for its answer, so its no is there to refuse (Sms.js `consented`).
#[test]
fn a_conf_provider_is_asked_beside_an_apps_provider_of_the_same_name() {
    let dir = tree("conf-hooks");
    let world = world_with(
        &dir,
        "<moqui-conf><artifact-execution-facade><artifact-execution type=\"AT_XML_SCREEN\" authz-enabled=\"true\"/>\
         </artifact-execution-facade><screen-facade><shell-providers>\
         <sms-consent name=\"shared.consent\" service=\"test.Shell.consent#No\"/>\
         </shell-providers></screen-facade></moqui-conf>",
    );
    let root = root_of(&dir);
    let (status, out) = get(&world, &root, Some("plain"), "/providers", &[("hook", "sms-consent")]);
    assert_eq!(status, 200, "{out}");
    assert_eq!(
        names(&out["results"], "sourceId"),
        ["shared.consent", "shared.consent"],
        "{out}"
    );
    assert_eq!(out["results"][0]["consent"], true, "{out}");
    assert_eq!(out["results"][1]["consent"], false, "the conf's own answer: {out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The one hook a conf answers that runs as the user with authorization on (`socket-room`): its service needs the user's own
/// grant, sees that authorization is on whatever its caller has, and what it toggles ends with it. No app root declares one
/// and `call#Providers` calls none.
#[test]
fn a_rooms_provider_runs_as_the_user_with_authorization_on() {
    let dir = tree("room-hook");
    std::fs::write(
        dir.join("service/test/Room.xml"),
        r#"<services><service verb="admit" noun="Person">
            <in-parameters><parameter name="place"/></in-parameters>
            <out-parameters><parameter name="admitted" type="Boolean"/><parameter name="seen"/></out-parameters>
            <actions><script><![CDATA[
                admitted = true
                seen = [ec.user.userId, place, ec.artifactExecution.authzDisabled()].join()
                ec.artifactExecution.disableAuthz()
            ]]></script></actions></service></services>"#,
    )
    .unwrap();
    let world = world_with(
        &dir,
        "<moqui-conf><artifact-execution-facade><artifact-execution type=\"AT_SERVICE\" authz-enabled=\"true\"/>\
         </artifact-execution-facade><screen-facade><shell-providers>\
         <socket-room name=\"test\" service=\"test.Room.admit#Person\"/>\
         </shell-providers></screen-facade></moqui-conf>",
    );
    load_services(&world, &[dir.join("service/test/Room.xml"), shell_services_xml()]);
    row(
        &world,
        "moqui.security.ArtifactGroupMember",
        &[
            ("artifactGroupId", Value::string("ROOM")),
            ("artifactName", Value::string("test.Room.admit#Person")),
            ("artifactTypeEnumId", Value::string("AT_SERVICE")),
            ("nameIsPattern", Value::string("N")),
            ("inheritAuthz", Value::string("Y")),
        ],
    );
    row(
        &world,
        "moqui.security.ArtifactAuthz",
        &[
            ("artifactAuthzId", Value::string("ROOM")),
            ("userGroupId", Value::string("COUNTERS")),
            ("artifactGroupId", Value::string("ROOM")),
            ("authzTypeEnumId", Value::string("AUTHZT_ALLOW")),
            ("authzActionEnumId", Value::string("AUTHZA_ALL")),
        ],
    );
    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    let parameters = BTreeMap::from([("place".to_string(), Value::string("test/hall"))]);
    let ask = |name: &str, user: &str| crate::screen::shell::ask_room(name, user, &parameters);
    // as a caller of the system has it: with no user, and authorization off
    let _authz = ctx.disable_authz();
    let answer = ask("test", "grouped").unwrap().unwrap();
    assert_eq!(answer.get("seen"), Some(&Value::string("grouped,test/hall,false")));
    assert!(ask("test", "plain").unwrap().is_none(), "no grant, so refused");
    assert!(ask("other", "grouped").unwrap().is_none(), "no conf has it");
    assert!(ask("test", "nobody").unwrap().is_none(), "no such account");
    let hook = BTreeMap::from([("hook".to_string(), Value::string("socket-room"))]);
    let called = crate::service::sync("org.moqui.ui.ShellServices.call#Providers", &hook);
    let said = called.map_or_else(|err| err.to_string(), |_| ctx.message().errors().join(";"));
    assert!(said.contains("not a provider hook"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_quick_create_with_a_condition_is_offered_only_where_its_service_says_so_and_a_failing_one_hides_only_itself() {
    let dir = tree("condition");
    let world = world(&dir);
    let root = root_of(&dir);
    let lines = Arc::new(Mutex::new(Vec::new()));
    let kinds = |user: &str| {
        let (status, data) = get(&world, &root, Some(user), "/shellData", &[]);
        assert_eq!(status, 200, "{data}");
        let open = data["apps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|app| app["name"] == "open")
            .cloned()
            .unwrap_or_else(|| panic!("no open app: {data}"));
        names(&open["providers"]["quickCreate"], "kind")
    };
    let (plain, admin) = tracing::subscriber::with_default(crate::testing::LogSubscriber(Arc::clone(&lines)), || {
        (kinds("plain"), kinds("admin"))
    });
    // the service, run as the app that declares the kind, offers it to plain and not to admin; the failing and the missing
    // condition leave out their own kinds alone, and the kinds with no condition stay
    assert_eq!(plain, ["task", "note", "activity", "offered"], "{plain:?}");
    assert_eq!(admin, ["secret", "task", "note", "activity"], "{admin:?}");
    let text = logged(&lines);
    assert!(
        text.contains("the condition service test.Shell.offer#Down of quick-create failing failed")
            && text.contains("the condition is down"),
        "{text}"
    );
    assert!(
        text.contains("the condition service test.Shell.offer#NoSuchCondition of quick-create missing failed"),
        "{text}"
    );
    let (_, openers) = get(
        &world,
        &root,
        Some("plain"),
        "/shellProviders",
        &[("kind", "fileOpeners")],
    );
    assert_eq!(
        names(&openers["first"]["apps"][0]["providers"]["fileOpeners"], "name"),
        ["list", "note"],
        "{openers}"
    );
    // the shell providers read for the tray answer the same
    let (_, providers) = get(
        &world,
        &root,
        Some("plain"),
        "/shellProviders",
        &[("kind", "quickCreate")],
    );
    assert_eq!(
        names(&providers["first"]["apps"][0]["providers"]["quickCreate"], "kind"),
        ["task", "note", "activity", "offered"],
        "{providers}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The call-target providers of [`a_providers_authorization_toggles_end_with_its_call`], under `test.Toggle`.
const TOGGLES: &str = r#"<services>
    <service verb="get" noun="Pair">
        <description>a provider that disables authorization and enables it again</description>
        <in-parameters><parameter name="userIdList" type="List"/></in-parameters>
        <out-parameters><parameter name="refusedUserIdList" type="List"/></out-parameters>
        <actions><script>ec.artifactExecution.disableAuthz(); refusedUserIdList = []; ec.artifactExecution.enableAuthz()</script></actions>
    </service>
    <service verb="get" noun="Nested">
        <description>a provider that calls a service that toggles authorization</description>
        <in-parameters><parameter name="userIdList" type="List"/></in-parameters>
        <out-parameters><parameter name="refusedUserIdList" type="List"/></out-parameters>
        <actions><script>ec.service.sync().name('test.Toggle.toggle#Authz').call(); refusedUserIdList = []</script></actions>
    </service>
    <service verb="toggle" noun="Authz">
        <actions><script><![CDATA[
            const wasDisabled = ec.artifactExecution.disableAuthz()
            if (!wasDisabled) ec.artifactExecution.enableAuthz()
        ]]></script></actions>
    </service>
    <service verb="get" noun="Throws">
        <description>a provider that disables authorization and fails before it enables it</description>
        <in-parameters><parameter name="userIdList" type="List"/></in-parameters>
        <actions><script>ec.artifactExecution.disableAuthz(); throw new Error('the provider is down')</script></actions>
    </service>
    <service verb="get" noun="Seen">
        <description>a provider that answers whether it runs with authorization disabled</description>
        <in-parameters><parameter name="userIdList" type="List"/></in-parameters>
        <out-parameters><parameter name="refusedUserIdList" type="List"/><parameter name="disabled" type="Boolean"/></out-parameters>
        <actions><script>refusedUserIdList = []; disabled = ec.artifactExecution.authzDisabled()</script></actions>
    </service>
    <service verb="get" noun="RunAs">
        <description>a provider whose runAsUser body disables authorization and leaves it so</description>
        <in-parameters><parameter name="userIdList" type="List"/></in-parameters>
        <out-parameters><parameter name="refusedUserIdList" type="List"/><parameter name="disabled" type="Boolean"/></out-parameters>
        <actions><script><![CDATA[
            ec.artifactExecution.runAsUser('{hidden}', () => { ec.artifactExecution.disableAuthz() })
            refusedUserIdList = []
            disabled = ec.artifactExecution.authzDisabled()
        ]]></script></actions>
    </service>
    <service verb="consent" noun="Toggle">
        <description>a conf's sms-consent provider that enables authorization, which it runs with disabled, and fails</description>
        <in-parameters><parameter name="text"/></in-parameters>
        <actions><script>ec.artifactExecution.enableAuthz(); throw new Error('the consent records are down')</script></actions>
    </service>
</services>"#;

/// A provider's authorization toggles end with its call (found fixing the security review: chat refused no one after a
/// provider toggled authorization, as get#RefusedUsers then ran with it disabled). A disableAuthz/enableAuthz pair, a
/// service that toggles it, a runAsUser body that leaves it disabled, a provider that fails with it disabled, a conf's
/// provider that enables it and one that panics leave the caller's authorization as it was, whether the caller had it
/// on or had disabled it itself (and then it is still disabled until the caller's own enableAuthz), and the next
/// provider runs with it on.
#[test]
fn a_providers_authorization_toggles_end_with_its_call() {
    let dir = tree("toggles");
    let open = dir.join("Apps/Open.xml");
    let screen = std::fs::read_to_string(&open).unwrap();
    let reach = r#"<chat-target name="open.reach" service="test.Shell.get#Reach"/>"#;
    assert!(screen.contains(reach), "{screen}");
    let providers = r#"<call-target name="open.pair" service="test.Toggle.get#Pair" sequence="10"/>
        <call-target name="open.nested" service="test.Toggle.get#Nested" sequence="20"/>
        <call-target name="open.runas" service="test.Toggle.get#RunAs" sequence="25"/>
        <call-target name="open.throws" service="test.Toggle.get#Throws" sequence="30"/>
        <call-target name="open.seen" service="test.Toggle.get#Seen" sequence="40"/>"#;
    std::fs::write(&open, screen.replace(reach, providers)).unwrap();
    let location = open.to_string_lossy().into_owned();
    // the screen runAsUser runs as, which needs all actions
    let hidden = dir.join("Apps/Hidden.xml").to_string_lossy().into_owned();
    std::fs::write(
        dir.join("service/test/Toggle.xml"),
        TOGGLES.replace("{hidden}", &hidden),
    )
    .unwrap();
    // the call is made in a render under the apps root, where the providers are found; with wrap the caller disables
    // authorization itself around it, as the Java idiom does
    std::fs::write(
        dir.join("Apps/Open/List.xml"),
        r#"<screen require-authentication="true" default-menu-title="List">
            <transition name="ask"><actions><script><![CDATA[
                const wasDisabled = ec.web.parameters.wrap == 'true' ? ec.artifactExecution.disableAuthz() : true
                const out = ec.service.sync().name('org.moqui.ui.ShellServices.call#Providers')
                    .parameters({hook: ec.web.parameters.hook, parameters: {userIdList: ['someone']}}).call() || {}
                const inside = ec.artifactExecution.authzDisabled()
                if (!wasDisabled) ec.artifactExecution.enableAuthz()
                const results = out.results || []
                ec.web.sendJsonResponse({answer: [results.map((row) => row.sourceId).join(','),
                    (out.failedParts || []).map((row) => row.sourceId).join(','),
                    results.filter((row) => row.disabled != null).map((row) => row.sourceId + '=' + row.disabled).join(','),
                    'caller=' + inside].join(' | ')})
            ]]></script></actions><default-response type="none"/></transition>
            <widgets><label text="List"/></widgets></screen>"#,
    )
    .unwrap();
    let world = world_with(
        &dir,
        "<moqui-conf><artifact-execution-facade><artifact-execution type=\"AT_XML_SCREEN\" authz-enabled=\"true\"/>\
         </artifact-execution-facade><screen-facade><shell-providers>\
         <sms-consent name=\"conf.toggle\" service=\"test.Toggle.consent#Toggle\"/>\
         </shell-providers></screen-facade></moqui-conf>",
    );
    row(
        &world,
        "moqui.security.ArtifactGroupMember",
        &[
            ("artifactGroupId", Value::string("HIDDEN_ALL")),
            ("artifactName", Value::string(&hidden)),
            ("artifactTypeEnumId", Value::string("AT_XML_SCREEN")),
            ("nameIsPattern", Value::string("N")),
            ("inheritAuthz", Value::string("Y")),
        ],
    );
    row(
        &world,
        "moqui.security.ArtifactAuthz",
        &[
            ("artifactAuthzId", Value::string("HIDDEN_ALL")),
            ("userGroupId", Value::string("ALL_USERS")),
            ("artifactGroupId", Value::string("HIDDEN_ALL")),
            ("authzTypeEnumId", Value::string("AUTHZT_ALWAYS")),
            ("authzActionEnumId", Value::string("AUTHZA_ALL")),
        ],
    );
    // a load replaces the services registered, so the world's go again with these
    load_services(
        &world,
        &[
            dir.join("service/test/Shell.xml"),
            dir.join("service/test/Toggle.xml"),
            shell_services_xml(),
        ],
    );
    let secret = dir.join("Apps/Secret.xml").to_string_lossy().into_owned();
    let ctx = world.factory.new_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("plain").unwrap();
    let still_checked = |step: &str| {
        assert!(!ctx.authz_disabled(), "authorization is disabled after {step}");
        let err = crate::user::authorize("AT_XML_SCREEN", &secret, "view").unwrap_err();
        assert!(err.to_string().contains("not authorized"), "after {step}: {err}");
    };
    let holds = |script: &str| {
        assert_eq!(
            crate::script::eval_value(script).unwrap(),
            Value::Bool(true),
            "{script}"
        );
    };
    let root = root_of(&dir);
    let test = crate::screen::ScreenTest::new(&world.factory).root_screen(root);
    let ask = |hook: &str, wrap: bool| {
        let parameters = BTreeMap::from([
            ("hook".to_string(), Value::string(hook)),
            ("wrap".to_string(), Value::string(wrap.to_string())),
        ]);
        let out = test.render("apps/open/List/ask", parameters).unwrap();
        assert_eq!(out.status(), 200, "{}", out.text());
        out.json().unwrap()["answer"].as_str().unwrap_or_default().to_string()
    };
    let answered = "open.pair,open.nested,open.runas,open.seen | open.throws | open.runas=false,open.seen=false";

    // a caller with authorization on
    assert_eq!(ask("call-target", false), format!("{answered} | caller=false"));
    still_checked("the providers");
    // the caller's own toggles work as before
    holds("ec.artifactExecution.disableAuthz() === false && ec.artifactExecution.authzDisabled() === true");
    holds("(ec.artifactExecution.enableAuthz(), ec.artifactExecution.authzDisabled() === false)");
    still_checked("the caller's own disableAuthz and enableAuthz");

    // a caller that disabled authorization itself around the call: still disabled after it, until its own enableAuthz
    assert_eq!(ask("call-target", true), format!("{answered} | caller=true"));
    still_checked("the providers under the caller's disableAuthz");

    // a conf's provider, which runs with authorization disabled, enables it and fails
    let consent = "shared.consent | conf.toggle |  | caller=";
    assert_eq!(ask("sms-consent", false), format!("{consent}false"));
    still_checked("a conf's provider");
    assert_eq!(ask("sms-consent", true), format!("{consent}true"));
    still_checked("a conf's provider under the caller's disableAuthz");

    // a provider that panics: its app's frame is popped and the caller's authorization is back
    let stack = ctx.artifact_stack_names();
    let open = crate::screen::shell::ProviderApp {
        location,
        requires_authentication: true,
        ..Default::default()
    };
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::screen::shell::run_in_app(&open, &Default::default(), || -> Result<(), crate::context::Error> {
            ctx.script_disable_authz();
            panic!("a provider that panics");
        })
    }));
    assert!(panicked.is_err());
    assert_eq!(ctx.artifact_stack_names(), stack);
    still_checked("a provider that panicked");
    let _ = std::fs::remove_dir_all(&dir);
}
