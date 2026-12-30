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

//! The seeded server of Gate 3 and the plain HTTP client its tests use, shared by `gate3.rs` and `gate3_browser.rs`.
//!
//! The fixture is `component://tools/screen/System/Access/ArtifactGroupDetail.xml`. The tools screens are
//! not mounted under any app by the conf in this repository, so the setup adds the mount in a `conf/MoquiDevConf.xml` of its
//! temporary runtime, which is where a deployment would.

// Each test binary that includes this module uses part of it.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// The built-in runtime files, as crates/moqui links them.
use moqui_embedded_data as _;
use moqui_host::{start_server, LoadFlags};

#[cfg(feature = "test-client")]
pub mod cdp;

/// [`moqui_host::load_data`] with every data file in: a file that fails is rolled back and reported, and the load goes
/// on without it, so a test on what is left would fail somewhere else or pass on less than it says.
pub fn load_data(runtime: &Path, framework: &Path, cluster_dir: &Path, flags: &LoadFlags) -> moqui_host::LoadReport {
    let report = moqui_host::load_data(runtime, framework, cluster_dir, flags).unwrap();
    assert!(
        report.failed_files.is_empty(),
        "data files failed to load: {:#?}",
        report.failed_files
    );
    report
}

/// Drive an app service under its caller's real screen grant. Nested services and queued jobs must
/// be able to check that grant too, even when the fixture uses a disabled guard to prepare its rows.
pub fn through_screen<T>(screen: &str, body: impl FnOnce() -> T) -> T {
    use moqui_core::context::{Authz, ExecutionContext, Tarpit};
    ExecutionContext::with_current(|context| {
        let _checked = context.require_authz();
        context
            .push_checked("AT_XML_SCREEN", screen, "view", Authz::Required, Tarpit::Skip, None)
            .unwrap_or_else(|err| panic!("could not open {screen}: {err}"));
        let result = body();
        context.pop().unwrap();
        result
    })
    .expect("a screen needs an entered test context")
}

/// The fixture screen under the plain `html` root.
pub const FIXTURE: &str = "/System/Access/ArtifactGroupDetail";

/// The conf of the test runtime. `companion` is the location of a screen with qjs and qvue text of its own, `widgets` and `static_list`
/// the screens of the browser smoke.
fn conf(companion: &str, widgets: &str, static_list: &str, extra: &str) -> String {
    format!(
        r#"<moqui-conf>
    {extra}
    <screen-facade>
        <screen location="component://webroot/screen/webroot.xml">
            <subscreens-item name="System" menu-title="System" location="component://tools/screen/System.xml"/>
            <subscreens-item name="Tools" menu-title="Tools" location="component://tools/screen/Tools.xml"/>
        </screen>
        <screen location="component://webroot/screen/webroot/apps.xml">
            <subscreens-item name="System" menu-title="System" location="component://tools/screen/System.xml"/>
            <subscreens-item name="GateCompanion" menu-title="Companion" menu-include="false" location="{companion}"/>
            <subscreens-item name="GateWidgets" menu-title="Widgets" menu-include="false" location="{widgets}"/>
            <subscreens-item name="GateStaticList" menu-title="Static List" menu-include="false" location="{static_list}"/>
        </screen>
    </screen-facade>
</moqui-conf>"#
    )
}

/// A screen with the three client forms: its widgets are the qvt template, and it has a qjs object and a qvue component file.
const COMPANION: &str = r#"<screen require-authentication="false">
    <widgets>
        <label text="Companion {{literal}} text" type="p"/>
        <render-mode>
            <text type="qjs"><![CDATA[define([], function () { return { data: function () { return { count: 1 }; } }; });]]></text>
            <text type="qvue"><![CDATA[<template><p>{{count}}</p></template>
<script>export default { data() { return { count: 2 }; } }</script>]]></text>
        </render-mode>
    </widgets>
</screen>"#;

/// The client features the browser smoke drives that the fixture does not have: click to edit, a background submit with a date, a
/// drop-down, a multiple drop-down (Tom Select in html) and a message, a form-list with the column picker, sort and pages, and Chart.js and Mermaid in the qvt text. Each transition
/// answers JSON with what it received, so the smoke reads what the server got from the response.
const WIDGETS: &str = r#"<screen require-authentication="false">
    <transition name="saveValue"><actions><script>ec.web.sendJsonResponse({saved: value || ''})</script></actions>
        <default-response type="none"/></transition>
    <transition name="saveNote"><actions><script>ec.web.sendJsonResponse({note: note || '', when: when || '', kind: kind || '', tags: tags || ''})</script></actions>
        <default-response type="none"/></transition>
    <transition name="checkCode"><actions><script>if (!/\d/.test(code || '')) ec.message.addValidationError(null, 'code', null, 'Code needs a digit', null)</script></actions>
        <default-response url="."/></transition>
    <transition name="formSelectColumns"><actions><script>ec.web.sendJsonResponse({columnsTree: columnsTree || ''})</script></actions>
        <default-response type="none"/></transition>
    <actions>
        <entity-find entity-name="moqui.basic.Enumeration" list="enumList">
            <search-form-inputs default-order-by="enumId"/></entity-find>
    </actions>
    <widgets>
        <label text="Gate widgets" type="h4"/>
        <container-box id="GateClosedBox" initial="closed"><box-header title="Gate closed box"/>
            <box-body><label text="Shown once opened" type="p"/></box-body></container-box>
        <editable id="GateEditable" text="Edit me" transition="saveValue" widget-type="text"/>
        <form-single name="NoteForm" transition="saveNote" background-submit="true" background-message="Note sent">
            <field name="note"><default-field title="Note"><text-line/></default-field></field>
            <field name="when"><default-field title="When"><date-time type="date"/></default-field></field>
            <field name="kind"><default-field title="Kind"><drop-down>
                <option key="A" text="Alpha"/><option key="B" text="Beta"/></drop-down></default-field></field>
            <field name="tags"><default-field title="Tags"><drop-down allow-multiple="true">
                <option key="X" text="Ex"/><option key="Y" text="Why"/></drop-down></default-field></field>
            <field name="submitButton"><default-field title="Send"><submit/></default-field></field>
        </form-single>
        <form-single name="CodeForm" transition="checkCode" background-submit="true" background-message="Code saved">
            <field name="code"><default-field title="Code"><text-line/></default-field></field>
            <field name="checkButton"><default-field title="Check"><submit/></default-field></field>
        </form-single>
        <form-list name="EnumList" list="enumList" select-columns="true">
            <field name="enumId"><header-field title="Enum ID" show-order-by="true"/><default-field><display/></default-field></field>
            <field name="description"><header-field show-order-by="true"/><default-field><display/></default-field></field>
            <field name="enumTypeId"><default-field><display/></default-field></field>
        </form-list>
        <render-mode><text type="qvt"><![CDATA[<div id="GateCharts"><m-chart :config="{type: 'bar', data: {labels: ['a', 'b'], datasets: [{label: 'n', data: [1, 2]}]}}" height="200px"></m-chart>
<m-mermaid height="200px">graph TD; GateA-->GateB</m-mermaid></div>]]></text></render-mode>
    </widgets>
</screen>"#;

/// A server-static screen with a long list: the static form-list's pages and sort run in the browser against `/actions`.
const STATIC_LIST: &str = r#"<screen require-authentication="false" server-static="qvt">
    <transition name="pickEnums"><actions><script>ec.web.sendJsonResponse({picked: enumId_0})</script></actions><default-response type="none"/></transition>
    <actions>
        <entity-find entity-name="moqui.basic.Enumeration" list="enumList">
            <search-form-inputs default-order-by="enumId"/></entity-find>
    </actions>
    <widgets>
        <label text="Enumerations of ${ec.user.username}" type="h4"/>
        <form-list name="EnumList" list="enumList" header-dialog="true" saved-finds="true" show-csv-button="true" select-columns="true" views="list,board">
            <view-board group-field="enumTypeId" card-fields="description"/>
            <row-selection id-field="enumId"><action><dialog button-text="Pick"/>
                <form-single name="PickForm" transition="pickEnums"><field name="go"><default-field title="Pick Them"><submit/></default-field></field></form-single>
            </action></row-selection>
            <field name="enumId"><header-field title="Enum ID" show-order-by="true"/><default-field><display/></default-field></field>
            <field name="description"><header-field show-order-by="true"><text-find/></header-field><default-field><display/></default-field></field>
        </form-list>
    </widgets>
</screen>"#;

/// The component of a deployment that marks the fixture screen server-static for qvt without editing the screen: a `screen-extend` file.
const STATIC_EXTEND: &str = r#"<screen-extend server-static="qvt"/>"#;

/// A server's boot writes process-wide properties (the conf's default properties, generated secrets) and a test sets its own,
/// so a test that starts a server runs in a process of its own ([`own_process`]), where it takes the write lock
/// uncontended; in the test binary's process, a test that only boots a factory to load data, and sets no property,
/// takes the read lock with the others like it: [`shared`].
static SERIAL: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// The lock of the tests that start a server or set process properties, alone in their process. Hold it for the whole
/// test, which runs in a process of its own ([`own_process`]).
pub fn serial() -> std::sync::RwLockWriteGuard<'static, ()> {
    assert_own_process();
    test_crypt_pass();
    SERIAL.write().unwrap_or_else(|err| err.into_inner())
}

/// The tests' runtimes run on a production purpose with no seal, where the crypt pass is unset unless the environment
/// gives it (plans/archive/Sealed-Secrets.md S4): one fixed pass, as a process property, for every load and server of this test
/// process. A test that sets its own keeps it.
pub fn test_crypt_pass() {
    const CRYPT_PASS: &str = "moqui_conf__entity_facade__crypt_pass";
    if moqui_lib::env::get_property(CRYPT_PASS).is_none_or(|pass| pass.is_empty()) {
        moqui_lib::env::set_property(CRYPT_PASS, "gate-test-crypt-pass-not-a-secret".to_string());
    }
}

/// The variable that names the test a child process of [`own_process`] runs.
const OWN_PROCESS: &str = "MOQUI_TEST_OWN_PROCESS";

/// Run the calling test in a process of its own: a test that starts a server or sets process properties begins with
///
/// ```ignore
/// if !crate::common::own_process() {
///     return;
/// }
/// ```
///
/// In the test binary's process this runs the binary again for this test alone (`--exact`, by the name libtest gives
/// the test's thread), shows the child's output, fails when the child failed, and answers false: the test is done. In
/// the child it answers true and the test runs, with the process's properties to itself, so tests that start servers
/// run in parallel instead of one at a time. As many children as there are CPUs run at once
/// (`MOQUI_TEST_PROCESSES` sets another number).
pub fn own_process() -> bool {
    moqui_lib::env::set_property("MOQUI_SHARED_RUNTIME", "off");
    test_crypt_pass();
    let test = std::thread::current()
        .name()
        .expect("libtest names a test's thread for the test")
        .to_string();
    if std::env::var(OWN_PROCESS).is_ok_and(|name| name == test) {
        return true;
    }
    let _slot = ProcessSlot::take();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            test.as_str(),
            "--exact",
            "--include-ignored",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(OWN_PROCESS, &test)
        .output()
        .expect("run the test in a process of its own");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    // libtest shows it when the test fails, or with --nocapture
    print!("{text}");
    assert!(output.status.success(), "{test} failed in its own process");
    assert!(
        text.contains("1 passed"),
        "{test} did not run in its own process (is it named for its test?)"
    );
    false
}

/// Whether the tests run from a git checkout of mr-moqui, for a test of what needs one: the Dev AIDE makes the tree of a
/// spec run or a build from it (`container_run::tree`), and the repository is a root of the Workspace. Outside one (a
/// source release) it says the test is skipped and answers false; ask it before [`own_process`].
pub fn in_checkout() -> bool {
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.git");
    let found = top.exists();
    if !found {
        eprintln!("SKIPPED: this test needs a git checkout of mr-moqui");
    }
    found
}

/// Whether this is the child process of [`own_process`].
pub fn in_own_process() -> bool {
    std::env::var_os(OWN_PROCESS).is_some()
}

/// A test that starts a server or sets process properties runs in a process of its own.
fn assert_own_process() {
    assert!(
        in_own_process(),
        "a test that starts a server or sets process properties runs in a process of its own: begin it with \
         `if !crate::common::own_process() {{ return; }}`"
    );
}

/// One of the child processes [`own_process`] may run at once.
struct ProcessSlot;

static PROCESS_SLOTS: (std::sync::Mutex<usize>, std::sync::Condvar) =
    (std::sync::Mutex::new(0), std::sync::Condvar::new());

impl ProcessSlot {
    fn take() -> Self {
        let limit = std::env::var("MOQUI_TEST_PROCESSES")
            .ok()
            .and_then(|text| text.parse::<usize>().ok())
            .filter(|limit| *limit > 0)
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(4, std::num::NonZero::get));
        let (running, freed) = &PROCESS_SLOTS;
        let mut count = running.lock().unwrap_or_else(|err| err.into_inner());
        while *count >= limit {
            count = freed.wait(count).unwrap_or_else(|err| err.into_inner());
        }
        *count += 1;
        Self
    }
}

impl Drop for ProcessSlot {
    fn drop(&mut self) {
        let (running, freed) = &PROCESS_SLOTS;
        *running.lock().unwrap_or_else(|err| err.into_inner()) -= 1;
        freed.notify_one();
    }
}

/// The lock of a test that loads data or runs a cluster without a server or a process property. It runs beside the others of its
/// kind, and not beside a test that holds [`serial`]. Hold it for the whole test.
pub fn shared() -> std::sync::RwLockReadGuard<'static, ()> {
    test_crypt_pass();
    SERIAL.read().unwrap_or_else(|err| err.into_inner())
}

/// The seeded server the gate tests share the setup of. Fields drop in order: the server stops before its directories go.
pub struct Gate {
    pub server: moqui_host::Server,
    /// The runtime directory the server reads, removed when the gate drops.
    pub runtime: PathBuf,
    /// The embedded cluster directory: `data` is the socket directory, `pgpass-app` the password of the server's role.
    pub cluster_dir: PathBuf,
    _properties: PropertyReset,
    /// `None` for a second gate, which runs under the first one's lock ([`start_second`]).
    _serial: Option<std::sync::RwLockWriteGuard<'static, ()>>,
    _runtime: DirGuard,
    _cluster: DirGuard,
}

impl Gate {
    /// A real process/factory restart against the same stopped embedded database.
    #[allow(dead_code)]
    pub fn restart(self) -> Self {
        let Self {
            server,
            runtime,
            cluster_dir,
            _properties,
            _serial,
            _runtime,
            _cluster,
        } = self;
        drop(server);
        let framework = repo_root().join("runtime/components/base/framework");
        let bind = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
        let server = moqui_host::start_server(&runtime, &framework, &cluster_dir, bind).unwrap();
        Self {
            server,
            runtime,
            cluster_dir,
            _properties,
            _serial,
            _runtime,
            _cluster,
        }
    }
}

pub fn start(label: &str) -> Gate {
    start_with(label, false)
}

/// [`start`] with one more `entity-facade-xml` document loaded after the grants, for the rows a test needs.
pub fn start_with_data(label: &str, data: &str) -> Gate {
    start_seeded(label, false, Some((data, None)), "", &[], &[], &[])
}

#[derive(Clone, Copy)]
enum BaseSet {
    Linked,
    Copied,
    NativeAgents,
}

/// The Assist recordings use the native AgentRun statuses, before Agent Code adds harness states.
/// Select that component set for both the initial seed and the server that reads it.
#[allow(dead_code)]
pub fn start_native_agents(label: &str, data: &str) -> Gate {
    start_seeded_under(
        Some(serial()),
        label,
        false,
        Some((data, None)),
        "",
        &[],
        &[],
        &[],
        BaseSet::NativeAgents,
    )
}

/// Load the seed (the framework files and each component's `data` directory), the demo users, and the grants of the fixture, then serve on an
/// ephemeral port. With `static_fixture` a `screen-extend` marks the fixture server-static for qvt.
pub fn start_with(label: &str, static_fixture: bool) -> Gate {
    start_seeded(label, static_fixture, None, "", &[], &[], &[])
}

/// The token of the token-route gate's public link, and of a revoked one ([`start_token_route`]).
#[allow(dead_code)]
pub const LINK_TOKEN: &str = "GateLinkToken0123456789abcdefXY";
#[allow(dead_code)]
pub const REVOKED_TOKEN: &str = "GateRevokedToken0123456789abcde";

/// A gate with the token route `tk` (`component://example/screen/PublicLink.xml`, checked by
/// `FileServices.check#PublicShareToken`) and a drive with a `docs` folder shared by john.doe through the link
/// [`LINK_TOKEN`] (note "For the gate") and the revoked link [`REVOKED_TOKEN`].
#[allow(dead_code)]
pub fn start_token_route(label: &str) -> Gate {
    let hash = |token: &str| moqui_core::user::single_use_hash(token).unwrap();
    let data = format!(
        r#"<entity-facade-xml type="seed">
    <moqui.resource.ResourceDrive driveId="TKD" driveName="Token drive" driveKindEnumId="RdkShared" rootLocation="dbresource://tokendrive"
            ownerUserId="EX_JOHN_DOE"/>
    <moqui.resource.DbResource resourceId="TKR1" filename="tokendrive" isFile="N"/>
    <moqui.resource.DbResource resourceId="TKR2" parentResourceId="TKR1" filename="docs" isFile="N"/>
    <moqui.resource.ResourceShare resourceShareId="TKS1" driveId="TKD" path="" isDirectory="Y" isLink="Y" linkTokenHash="{}"
            permissionEnumId="RspView" comments="For the gate" createdByUserId="EX_JOHN_DOE" openedCount="0"/>
    <moqui.resource.ResourceShare resourceShareId="TKS2" driveId="TKD" path="" isDirectory="Y" isLink="Y" linkTokenHash="{}"
            permissionEnumId="RspView" comments="Revoked" createdByUserId="EX_JOHN_DOE" revokedDate="2026-01-01 00:00:00"/>
</entity-facade-xml>"#,
        hash(LINK_TOKEN),
        hash(REVOKED_TOKEN)
    );
    let conf = r#"<webapp-list><webapp name="webroot"><token-route name="tk" screen-location="component://example/screen/PublicLink.xml"
        token-service="org.moqui.resource.FileServices.check#PublicShareToken" title="Shared with you"/>
        <token-route name="tkp" screen-location="component://example/screen/PublicLink.xml"
        token-service="org.moqui.resource.FileServices.check#PublicShareToken" post-transition="files"/></webapp></webapp-list>"#;
    start_seeded(label, false, Some((&data, None)), conf, &[], &[], &[])
}

/// [`start`] with more conf in the runtime's `MoquiDevConf.xml`, such as a response header of this server only, and process properties
/// that hold while the gate does, in the test's own process ([`own_process`]). They are cleared when it drops.
pub fn start_with_conf(label: &str, extra_conf: &str, properties: &[(&str, &str)]) -> Gate {
    let mut gate = start_seeded(label, false, None, extra_conf, &[], &[], &[]);
    for (name, value) in properties {
        moqui_lib::env::set_property(&property_name(name), (*value).to_string());
    }
    gate._properties = PropertyReset(properties.iter().map(|(name, _)| property_name(name)).collect());
    gate
}

/// [`start_with_data`] with process properties the server reads while it starts, such as the cluster transport. They are set
/// before the load, in the test's own process ([`own_process`]), and cleared when the gate drops.
pub fn start_with_properties(label: &str, data: Option<&str>, properties: &[(&str, &str)]) -> Gate {
    start_seeded(label, false, data.map(|text| (text, None)), "", properties, &[], &[])
}

/// [`start_with_properties`] with more conf in the runtime's `MoquiDevConf.xml` (the children of `moqui-conf`), such
/// as `<ssh-server sftp-root="dbresource://sftp"/>`.
pub fn start_with_conf_properties(
    label: &str,
    data: Option<&str>,
    extra_conf: &str,
    properties: &[(&str, &str)],
) -> Gate {
    start_seeded(
        label,
        false,
        data.map(|text| (text, None)),
        extra_conf,
        properties,
        &[],
        &[],
    )
}

/// [`start_with_files`] with more conf in the runtime's `MoquiDevConf.xml` (the children of `moqui-conf`).
pub fn start_with_conf_files(
    label: &str,
    data: Option<&str>,
    extra_conf: &str,
    properties: &[(&str, &str)],
    files: &[(&str, &str)],
) -> Gate {
    start_seeded(
        label,
        false,
        data.map(|text| (text, None)),
        extra_conf,
        properties,
        files,
        &[],
    )
}

/// [`start_with_properties`] with files written into the runtime directory before the server starts, by path relative
/// to it, such as a component of the test's own (`component/<name>/component.xml` and its `service` files).
pub fn start_with_files(label: &str, data: Option<&str>, properties: &[(&str, &str)], files: &[(&str, &str)]) -> Gate {
    start_seeded(label, false, data.map(|text| (text, None)), "", properties, files, &[])
}

/// [`start_with_conf`] with symlinks created in the runtime directory before the server starts.
///
/// Each pair is an absolute source path and a path relative to the runtime, such as a component directory the seed
/// template does not carry. The link is created after the runtime copy and before the server boots. `data_types`
/// selects which documents in `data` load; `None` is the seed set.
pub fn start_with_links(
    label: &str,
    extra_conf: &str,
    data: Option<&str>,
    data_types: Option<&[&str]>,
    links: &[(&str, &str)],
) -> Gate {
    start_seeded(
        label,
        false,
        data.map(|text| (text, data_types)),
        extra_conf,
        &[],
        &[],
        links,
    )
}

/// [`start_with_files`] with symlinks too: a component the seed template does not carry, linked in (such as a dev
/// component, with `instance@purpose` dev among the properties).
#[allow(dead_code)]
pub fn start_with_files_and_links(
    label: &str,
    data: Option<&str>,
    properties: &[(&str, &str)],
    files: &[(&str, &str)],
    links: &[(&str, &str)],
) -> Gate {
    start_seeded(
        label,
        false,
        data.map(|text| (text, None)),
        "",
        properties,
        files,
        links,
    )
}

/// [`start_with_files_and_links`] on copies: the base set and the components of `copies` are the runtime's own
/// directories, none a link into this checkout. For a test that works on every repository the server finds (Fetch all, Pull
/// all): the checkout is the owner's, whose branch no test moves and whose remote none asks.
#[allow(dead_code)]
pub fn start_apart(
    label: &str,
    data: Option<&str>,
    properties: &[(&str, &str)],
    files: &[(&str, &str)],
    copies: &[(&str, &str)],
) -> Gate {
    start_seeded_under(
        Some(serial()),
        label,
        false,
        data.map(|text| (text, None)),
        "",
        properties,
        files,
        copies,
        BaseSet::Copied,
    )
}

/// [`start_with_files_and_links`] with more conf in the runtime's `MoquiDevConf.xml` too.
pub fn start_with_conf_files_and_links(
    label: &str,
    data: Option<&str>,
    extra_conf: &str,
    properties: &[(&str, &str)],
    files: &[(&str, &str)],
    links: &[(&str, &str)],
) -> Gate {
    start_seeded(
        label,
        false,
        data.map(|text| (text, None)),
        extra_conf,
        properties,
        files,
        links,
    )
}

/// The listeners a test's server keeps closed unless the test names them (plans/archive/Runtime-Config.md §8.2), by
/// environment name and value: HTTPS, which the conf turns on at 8443, a port a running server holds, while a test
/// binds HTTP on an address of its own; and SSH, which the conf turns on at 2222 on every address (§3.9), so parallel
/// test servers would contend for it and each would open a port to the network.
pub const TEST_LISTENERS_OFF: [(&str, &str); 3] = [
    (
        "moqui_conf__webapp_list__webapp__WEBROOT__https_listen_enabled",
        "false",
    ),
    // with no HTTPS listener, no link or redirect goes to https (the dev conf's https-enabled would send a plain request to
    // an https port nobody serves)
    ("moqui_conf__webapp_list__webapp__WEBROOT__https_enabled", "false"),
    ("moqui_conf__ssh_server__enabled", "false"),
];

/// The cluster port of a test's server, unless the test names `cluster-member@listen` (plans/archive/Runtime-Config.md §8.2,
/// RC6): on, as before the switch, so a gate and the members a test starts beside it post to each other from their
/// start rather than once one has noticed the other (`auto`, the default, opens it only while another member is live).
/// The one test of `auto` names it (`it/cluster_port.rs`).
pub const TEST_CLUSTER_LISTEN: (&str, &str) = ("moqui_conf__cluster_member__listen", "on");

/// The address of a test's SSH server, unless the test names `ssh-server@host` (plans/archive/Runtime-Config.md §3.9): loopback,
/// as the conf's default was before it became every address, so a test that turns SSH on is reached at an address its
/// client trusts as this machine's and opens no port to the network.
pub const TEST_SSH_HOST: (&str, &str) = ("moqui_conf__ssh_server__host", "127.0.0.1");

/// Set each of [`TEST_LISTENERS_OFF`], [`TEST_CLUSTER_LISTEN`] and [`TEST_SSH_HOST`] the test has not set itself, by the
/// properties it gave the gate or set before: called before each boot, after the test's own properties.
pub fn listeners_off() {
    let defaults = TEST_LISTENERS_OFF
        .into_iter()
        .chain([TEST_CLUSTER_LISTEN, TEST_SSH_HOST]);
    for (name, value) in defaults {
        if moqui_lib::env::get_property(name).is_none() {
            moqui_lib::env::set_property(name, value);
        }
    }
}

/// The process property a test's name sets: a conf selector (`edge/node@url`, as the edge consts are) is set by its
/// environment name, as an override is (plans/archive/Conf-Paths.md §1); a property by its own name.
pub fn property_name(name: &str) -> String {
    if name.contains('@') {
        moqui_core::context::conf_env::env_name_of(name)
    } else {
        name.to_string()
    }
}

/// Clears the properties a gate set, before the gate gives up the lock.
#[derive(Default)]
pub struct PropertyReset(Vec<String>);

impl PropertyReset {
    /// Clears these properties when it drops.
    pub fn of(names: &[&str]) -> Self {
        Self(names.iter().map(|name| property_name(name)).collect())
    }
}

impl PropertyReset {
    /// Clears this property too when it drops.
    fn add(&mut self, name: &str) {
        self.0.push(property_name(name));
    }
}

/// The conf secrets the gate's boot generated into its `runtime/.env` (`moqui_conf__...`, plans/archive/Conf-Paths.md §3), as
/// process properties until the gate drops: a member started in this process takes them, as a cluster's members share
/// one `.env` (conf/local-cluster/README.md); each runtime would otherwise generate keys of its own.
fn share_generated_secrets(runtime: &Path, reset: &mut PropertyReset) {
    let text = std::fs::read_to_string(runtime.join(".env")).unwrap_or_default();
    for (name, value) in moqui_lib::env::parse_dotenv(&text) {
        if moqui_lib::node::path::env_segments(&name).is_some() && moqui_lib::env::get_property(&name).is_none() {
            moqui_lib::env::set_property(&name, value);
            reset.add(&name);
        }
    }
}

impl Drop for PropertyReset {
    fn drop(&mut self) {
        for name in &self.0 {
            moqui_lib::env::set_property(name, String::new());
        }
    }
}

/// The seeded cluster every gate starts from, built once per moq suite. Standalone Cargo runs keep it under
/// `target/<profile>/moqui-test-template`.
///
/// Loading the seed (the framework files and each component's data), the demo users and the grants is most of the time a gate
/// takes to start. Its result does not depend on the test, so it is loaded once into a template, and each gate copies the
/// stopped cluster. The template is keyed by the inputs of the load, so an edit to the data, the framework or the sources of the
/// crates builds a new one, and the old ones are removed.
struct Template {
    native_agents: bool,
    /// The fixture screens. The grants name them by location, so a gate's conf must point at these files.
    companion: PathBuf,
    widgets: PathBuf,
    static_list: PathBuf,
    /// The stopped cluster directory after the loads: `data`, the `pgpass` files and the libxml2 shim.
    cluster: PathBuf,
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The repo's own runtime directory, where `./moq chromium-download` puts `chromium`.
pub fn repo_runtime() -> PathBuf {
    let runtime = repo_root().join("runtime");
    std::fs::canonicalize(&runtime).unwrap_or(runtime)
}

/// The Chromium that `./moq chromium-download` put in the repo's `runtime/chromium`.
pub fn downloaded_chromium() -> Option<PathBuf> {
    moqui_host::chromium::downloaded_chromium(&repo_runtime())
}

/// The files under `path` as a hash of names, sizes and modification times, for the key of the template.
fn stamp_tree(path: &Path, hasher: &mut std::collections::hash_map::DefaultHasher) {
    use std::hash::Hash;
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    path.file_name().hash(hasher);
    if meta.is_dir() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(path)
            .map(|dir| dir.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default();
        entries.sort();
        for entry in entries {
            if entry.file_name().is_some_and(|name| name == "target" || name == ".git") {
                continue;
            }
            stamp_tree(&entry, hasher);
        }
    } else {
        meta.len().hash(hasher);
        meta.modified().ok().hash(hasher);
    }
}

fn template_key() -> String {
    use std::hash::{Hash, Hasher};
    let root = repo_root();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (COMPANION, WIDGETS, STATIC_LIST).hash(&mut hasher);
    for part in [
        "runtime/components/base",
        "runtime/components/dev/example",
        "Cargo.lock",
    ] {
        stamp_tree(&root.join(part), &mut hasher);
    }
    let mut crates: Vec<PathBuf> = std::fs::read_dir(root.join("crates"))
        .map(|dir| dir.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    crates.sort();
    for krate in crates {
        stamp_tree(&krate.join("src"), &mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

/// `cp -a` of the contents of `from` into the existing directory `to`, as a reflink where the file system has them
/// (GNU `--reflink=auto`; macOS's `cp` names a clone `-c`, which falls back to a copy off APFS).
fn copy_dir(from: &Path, to: &Path) {
    let reflink = if cfg!(target_os = "macos") {
        "-c"
    } else {
        "--reflink=auto"
    };
    let status = std::process::Command::new("cp")
        .arg("-a")
        .arg(reflink)
        .arg(format!("{}/.", from.display()))
        .arg(to)
        .status()
        .expect("cp");
    assert!(status.success(), "cp {} {}", from.display(), to.display());
}

/// Build the template now if it is missing. A test that logs before its gate starts calls this first: the load of a
/// template runs a server of its own in this process, whose search would take the lines waiting for the gate's.
pub fn build_missing_template() {
    template();
}

fn template() -> &'static Template {
    test_crypt_pass();
    static TEMPLATE: std::sync::OnceLock<Template> = std::sync::OnceLock::new();
    TEMPLATE.get_or_init(|| build_template(false))
}

/// The `target/<profile>` directory of this test binary, the home of the caches the test runs share. Cargo 1.100's
/// build directory puts a test binary in `target/<profile>/build/<package>/<hash>/out/`; earlier ones in
/// `target/<profile>/deps/`.
pub fn profile_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "build" || name == "deps"))
        .and_then(Path::parent)
        .expect("target/<profile> above the test binary")
        .to_path_buf()
}

fn build_template(native_agents: bool) -> Template {
    // Each cache prunes stale keys. Keep the two component sets in separate caches.
    let name = if native_agents {
        "moqui-test-template-native-agents"
    } else {
        "moqui-test-template"
    };
    // moq gives all the suite's processes one new directory. No source-tree scan or prior seed is needed.
    let run_cache = std::env::var_os("MOQUI_TEST_TEMPLATE_DIR").filter(|dir| !dir.is_empty());
    let (cache, key) = match &run_cache {
        Some(dir) => (PathBuf::from(dir).join(name), "seed".to_string()),
        None => (profile_dir().join(name), template_key()),
    };
    let fixtures = cache.join(format!("fixtures-{key}"));
    let done = cache.join(&key);
    std::fs::create_dir_all(&fixtures).unwrap();
    let template = Template {
        native_agents,
        companion: fixtures.join("GateCompanion.xml"),
        widgets: fixtures.join("GateWidgets.xml"),
        static_list: fixtures.join("GateStaticList.xml"),
        cluster: done.join("cluster"),
    };
    write_fixture(&template.companion, COMPANION);
    write_fixture(&template.widgets, WIDGETS);
    write_fixture(&template.static_list, STATIC_LIST);
    // One process builds a missing template; the others (the child processes of own_process) wait for it.
    let lock = std::fs::File::create(cache.join(format!("{key}.lock"))).unwrap();
    lock.lock().unwrap();
    if !done.is_dir() {
        let building = cache.join(format!("{key}.building-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&building);
        std::fs::create_dir_all(&building).unwrap();
        // The cluster loads in a short path (a unix socket path has a length limit) and is copied in when it is done.
        let cluster_dir = temp_dir("moqui-template-pg");
        let cluster_guard = DirGuard(cluster_dir.clone());
        std::fs::create_dir_all(&cluster_dir).unwrap();
        let runtime = building.join("runtime");
        std::fs::create_dir_all(&runtime).unwrap();
        // the template is the gates' production runtime whichever test builds it: a test that set another purpose (a
        // dev instance's) would make a seal whose cluster password goes away with this runtime (plans/archive/Sealed-Secrets.md
        // S4), where a production boot with no seal leaves the cluster its own pgpass files, which each gate's copy reads
        const PURPOSE: &str = "moqui_conf__instance__purpose";
        let purpose = moqui_lib::env::get_property(PURPOSE);
        moqui_lib::env::clear_property(PURPOSE);
        seed(&runtime, &cluster_dir, &template, "");
        if let Some(purpose) = purpose {
            moqui_lib::env::set_property(PURPOSE, purpose);
        }
        std::fs::remove_dir_all(&runtime).unwrap();
        std::fs::create_dir_all(building.join("cluster")).unwrap();
        copy_dir(&cluster_dir, &building.join("cluster"));
        drop(cluster_guard);
        if std::fs::rename(&building, &done).is_err() {
            // Another process built the same template first.
            let _ = std::fs::remove_dir_all(&building);
        }
        // Only the persistent cache has other keys to prune. moq removes the whole run directory.
        if run_cache.is_none() {
            for entry in std::fs::read_dir(&cache).into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.contains(&key) {
                    let _ = std::fs::remove_dir_all(entry.path());
                }
            }
        }
    }
    template
}

/// Write a fixture screen unless it already has `text`: a temporary file renamed into place, so a server another process
/// boots never reads it half written.
fn write_fixture(path: &Path, text: &str) {
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return;
    }
    let part = path.with_extension(format!("part-{}", std::process::id()));
    std::fs::write(&part, text).unwrap();
    std::fs::rename(&part, path).unwrap();
}

/// Write the conf and the links of a runtime directory. The Postgres install is shared ([`temp_dir`]), so the gate does
/// not unpack Postgres again.
fn prepare_runtime(runtime: &Path, fixtures: &Template, extra_conf: &str) {
    std::fs::create_dir_all(runtime.join("conf")).unwrap();
    std::fs::write(
        runtime.join("conf/MoquiDevConf.xml"),
        conf(
            &fixtures.companion.display().to_string(),
            &fixtures.widgets.display().to_string(),
            &fixtures.static_list.display().to_string(),
            extra_conf,
        ),
    )
    .unwrap();
    let base =
        std::fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base")).unwrap();
    if fixtures.native_agents {
        let set = runtime.join("components/base");
        std::fs::create_dir_all(&set).unwrap();
        std::fs::copy(
            base.parent().unwrap().join("components.xml"),
            runtime.join("components/components.xml"),
        )
        .unwrap();
        for entry in std::fs::read_dir(&base).unwrap() {
            let entry = entry.unwrap();
            if entry.file_name() != "agent-code" && entry.path().is_dir() {
                moqui_lib::fs_link::link(&entry.path(), &set.join(entry.file_name())).unwrap();
            }
        }
    } else {
        moqui_core::context::layout::link_base_set(&base, runtime).unwrap();
    }
    // The example dev component (its gallery, the Example entity, the token route screen) loads from component/ here, so
    // the gates have it on their production purpose; in the repository runtime it loads only on a dev instance.
    let example = std::fs::canonicalize(repo_root().join("runtime/components/dev/example")).unwrap();
    std::fs::create_dir_all(runtime.join("components/addon")).unwrap();
    moqui_lib::fs_link::link(&example, &runtime.join("components/addon/example")).unwrap();
}

/// Load the seed (the framework files and each component's `data` directory), the demo users, and the grants of the fixture.
fn seed(runtime: &Path, cluster_dir: &Path, fixtures: &Template, extra_conf: &str) {
    prepare_runtime(runtime, fixtures, extra_conf);
    let framework = repo_root().join("runtime/components/base/framework");
    let base = std::fs::canonicalize(repo_root().join("runtime/components/base")).unwrap();
    // The seed load reads the data directory of each component too: the default themes, the pagination text, the access to the
    // applications list (webroot) and the System and Tools app groups (tools).
    let seeded = load_data(runtime, &framework, cluster_dir, &LoadFlags::default());
    assert!(seeded.enumeration > 0, "enumeration {}", seeded.enumeration);
    let demo = base.join("webroot/data/WebrootSecurityDemoData.xml");
    let demo_flags = LoadFlags {
        location: Some(demo.display().to_string()),
        data_types: Some(vec!["demo".to_string()]),
        confirm_demo_data: true,
        ..LoadFlags::default()
    };
    load_data(runtime, &framework, cluster_dir, &demo_flags);
    // The artifact group the screen shows (SYSTEM_APP, from the tools component's own security data) gets a second
    // authorization and a tarpit to list, and its member says N for the pattern flag the tools data leaves empty.
    // The screens of the browser smoke read entities, so ADMIN gets them as an artifact group that passes its authorization on.
    let gate_members: String = [&fixtures.widgets, &fixtures.static_list]
        .iter()
        .map(|location| {
            format!(
                r#"<moqui.security.ArtifactGroupMember artifactGroupId="GATE_SCREENS" artifactName="{}"
                artifactTypeEnumId="AT_XML_SCREEN" nameIsPattern="N" inheritAuthz="Y"/>"#,
                location.display()
            )
        })
        .collect();
    let grant = runtime.join("system-app.xml");
    std::fs::write(
        &grant,
        r#"<entity-facade-xml type="seed">
            <moqui.security.ArtifactGroup artifactGroupId="GATE_SCREENS" description="Gate 3 browser screens"/>
            GATE_MEMBERS
            <moqui.security.ArtifactAuthz artifactAuthzId="GATE_SCREENS_ADMIN" userGroupId="ADMIN"
                artifactGroupId="GATE_SCREENS" authzTypeEnumId="AUTHZT_ALWAYS" authzActionEnumId="AUTHZA_ALL"/>
            <moqui.security.ArtifactGroupMember artifactGroupId="SYSTEM_APP"
                artifactName="component://tools/screen/System.xml" artifactTypeEnumId="AT_XML_SCREEN" nameIsPattern="N"/>
            <moqui.security.ArtifactAuthz artifactAuthzId="SYSTEM_APP_ALL" userGroupId="ALL_USERS"
                artifactGroupId="SYSTEM_APP" authzTypeEnumId="AUTHZT_DENY" authzActionEnumId="AUTHZA_UPDATE"/>
            <moqui.security.ArtifactTarpit artifactTarpitId="SYSTEM_APP_TARPIT" userGroupId="ALL_USERS"
                artifactGroupId="SYSTEM_APP" maxHitsCount="100" maxHitsDuration="60" tarpitDuration="30"/>
            </entity-facade-xml>"#
            .replace("GATE_MEMBERS", &gate_members),
    )
    .unwrap();
    let grant_flags = LoadFlags {
        location: Some(grant.display().to_string()),
        ..LoadFlags::default()
    };
    load_data(runtime, &framework, cluster_dir, &grant_flags);
    drop_telemetry(cluster_dir);
}

/// Drop the telemetry tables the loads above wrote, so the template is the same whichever test builds it: the log lines
/// of the loads reach `otel_logs` only when the building process installed the logger, and a table made then is not
/// day-partitioned for a test that asks for that.
#[cfg(feature = "embedded-postgres")]
fn drop_telemetry(cluster_dir: &Path) {
    use moqui_core::driver::DbDriver;
    let (cluster, driver) = moqui_host::db::embedded::EmbeddedCluster::start(cluster_dir, 10).unwrap();
    let mut conn = driver.connect().unwrap();
    let telemetry = "(name LIKE 'otel\\_%' OR name IN ('monitor_annotations', 'browser_replays'))";
    let tables = conn
        .query(
            &format!(
                "SELECT c.relname AS name FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE n.nspname = 'search' AND c.relkind IN ('r', 'p') AND NOT c.relispartition AND {}",
                telemetry.replace("name", "c.relname")
            ),
            &[],
        )
        .unwrap();
    for row in &tables {
        let name = row
            .get("name")
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default();
        conn.execute(&format!("DROP TABLE IF EXISTS search.\"{name}\" CASCADE"), &[])
            .unwrap();
    }
    if !tables.is_empty() {
        conn.execute(
            &format!(
                "DELETE FROM search.document_index WHERE {}",
                telemetry.replace("name", "document_id")
            ),
            &[],
        )
        .unwrap();
    }
    drop(conn);
    drop(cluster);
}

#[cfg(not(feature = "embedded-postgres"))]
fn drop_telemetry(_cluster_dir: &Path) {}

/// The passwords of the embedded cluster that [`load_data`] or a server of `runtime` made, for a test that opens the
/// cluster again. A fresh runtime boots as a dev instance (the built-in `conf/MoquiDevConf.xml`), which keeps them in
/// the runtime's dev seal, not in files beside the data (plans/archive/Sealed-Secrets.md S4). None for a runtime with no
/// seal (a production one, as the template's): the start then reads the cluster's `pgpass` files.
#[cfg(feature = "embedded-postgres")]
#[allow(dead_code)]
pub fn cluster_passwords(runtime: &Path) -> moqui_host::db::embedded::ClusterPasswords {
    use moqui_core::seal::secrets;
    let keeper = moqui_core::seal::file::path_in(runtime)
        .exists()
        .then(|| moqui_core::seal::keeper_of(runtime))
        .flatten();
    let kept = |name: &str| {
        let value = keeper.as_ref()?.bootstrap_secret(name).unwrap()?;
        Some(String::from_utf8(value.to_vec()).unwrap())
    };
    moqui_host::db::embedded::ClusterPasswords {
        superuser: kept(secrets::DATASOURCE_PASSWORD),
        app: kept(secrets::EMBEDDED_APP_PASSWORD),
        replication: kept(secrets::EMBEDDED_REPLICATION_PASSWORD),
    }
}

/// The role a gate's server signs in to its embedded cluster as, and its password, for a connection of the test's own.
#[cfg(feature = "embedded-postgres")]
#[allow(dead_code)]
pub fn app_login(gate: &Gate) -> (&'static str, String) {
    let password = std::fs::read_to_string(gate.cluster_dir.join("pgpass-app")).unwrap();
    (moqui_host::db::embedded::APP_ROLE, password.trim().to_string())
}

/// Start the embedded cluster at `cluster_dir` that [`load_data`] made for `runtime`, with its passwords
/// ([`cluster_passwords`]).
#[cfg(feature = "embedded-postgres")]
#[allow(dead_code)]
pub fn start_loaded(
    runtime: &Path,
    cluster_dir: &Path,
    max_connections: u32,
) -> (
    moqui_host::db::embedded::EmbeddedCluster,
    moqui_host::db::postgres::PostgresDriver,
) {
    let mut options = moqui_host::db::embedded::StartOptions::new(max_connections);
    options.passwords = cluster_passwords(runtime);
    moqui_host::db::embedded::EmbeddedCluster::start_with(cluster_dir, &options).unwrap()
}

/// A second seeded server beside the gate a test holds, on its own runtime and database: a remote for a client of the
/// first (the A2A and MCP clients over loopback). It runs under the first gate's lock, so it takes none, and sets no
/// process property; drop it before the first.
#[allow(dead_code)]
pub fn start_second(label: &str, data: Option<&str>, extra_conf: &str) -> Gate {
    start_seeded_under(
        None,
        label,
        false,
        data.map(|text| (text, None)),
        extra_conf,
        &[],
        &[],
        &[],
        BaseSet::Linked,
    )
}

/// [`start_second`] with more conf, process properties set before it boots (and cleared when it drops), and files
/// written into its runtime directory first: another node beside the first, such as an edge node in front of it. The
/// first gate's server has read its own properties already; the two still share every property neither sets.
#[allow(dead_code)]
pub fn start_second_with(label: &str, extra_conf: &str, properties: &[(&str, &str)], files: &[(&str, &str)]) -> Gate {
    start_seeded_under(
        None,
        label,
        false,
        None,
        extra_conf,
        properties,
        files,
        &[],
        BaseSet::Linked,
    )
}

/// Another member of a gate's cluster, in this process (a child process the gate's test started): a server on its own
/// runtime directory against the gate's running database at `cluster_dir`, whose postmaster it adopts and leaves
/// running. Its process properties are set first. Drop the server before the runtime directory.
#[allow(dead_code)]
pub fn start_member(label: &str, cluster_dir: &Path, properties: &[(&str, &str)]) -> (moqui_host::Server, DirGuard) {
    start_member_with_files(label, cluster_dir, "", properties, &[])
}

/// [`start_member`] with more conf and files written into its runtime directory first (a certificate, a test
/// component): another member of an edge cluster, say.
#[allow(dead_code)]
pub fn start_member_with_files(
    label: &str,
    cluster_dir: &Path,
    extra_conf: &str,
    properties: &[(&str, &str)],
    files: &[(&str, &str)],
) -> (moqui_host::Server, DirGuard) {
    assert_own_process();
    for (name, value) in properties {
        moqui_lib::env::set_property(&property_name(name), (*value).to_string());
    }
    listeners_off();
    // the port it advertises to the gate, which an ephemeral `0` would not be
    moqui_lib::env::set_property("moqui_conf__cluster_member__https_port", free_port().to_string());
    let runtime = temp_dir(&format!("moqui-gate3-rt-{label}"));
    let guard = DirGuard(runtime.clone());
    std::fs::create_dir_all(&runtime).unwrap();
    prepare_runtime(&runtime, template(), extra_conf);
    for (path, text) in files {
        let path = runtime.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let framework = repo_root().join("runtime/components/base/framework");
    let bind = SocketAddr::from(([127, 0, 0, 1], 0));
    let server = start_server(&runtime, &framework, cluster_dir, bind).unwrap();
    (server, guard)
}

/// The generated secrets a second member of a local cluster takes from the first: the session cookie key (its sessions
/// are the first's), the cluster's certificate (each member checks the others' fingerprints) and the key of the
/// encrypted fields of the one database.
#[allow(dead_code)]
pub const MEMBER_SHARED_SECRETS: [&str; 4] = [
    "webapp-list/webapp[webroot]/session-config@cookie-key",
    "cluster-member@tls-cert",
    "cluster-member@tls-key",
    "entity-facade@crypt-pass",
];

/// Give `command`, the process of a second member of `first`'s cluster, each of `selectors` as `first` has it, by its
/// environment name. A booted server keeps a generated secret in its seal (plans/archive/Sealed-Secrets.md S4), not a process
/// property, so it is read by selector from the first's own factory (this process may run another server, an edge
/// node, booted after it).
#[allow(dead_code)]
pub fn share_secrets(
    command: &mut std::process::Command,
    first: &moqui_core::context::ExecutionContextFactory,
    selectors: &[&str],
) {
    for selector in selectors {
        let value = first
            .secret(selector)
            .unwrap_or_else(|err| panic!("the secret {selector}: {err}"));
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            command.env(moqui_core::context::conf_env::env_name_of(selector), value.as_str());
        }
    }
}

/// A loopback TCP port free now, for a listener whose port a test names before the server starts (in its conf, a link
/// URL, or a port a cluster member advertises, which an ephemeral `0` is not). The server binds it later, so the port
/// is taken from below the kernel's ephemeral range (32768 and up on Linux, 49152 on macOS): a port the kernel hands
/// out for `:0` is also the local port of a later outgoing connection, and under the parallel suite's thousands of
/// client connections one of them took it before the server bound it ("Address already in use"). Each process starts
/// at its own place in the range (the tests run in processes of their own) and goes on from there.
#[allow(dead_code)]
pub fn free_port() -> u16 {
    use std::sync::atomic::{AtomicU32, Ordering};
    const LOW: u32 = 20_000;
    const SPAN: u32 = 12_000;
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let start = std::process::id().wrapping_mul(2_654_435_761) % SPAN;
    for _ in 0..SPAN {
        let port = u16::try_from(LOW + (start + NEXT.fetch_add(1, Ordering::Relaxed)) % SPAN).unwrap();
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map(|addr| addr.port())
        .unwrap()
}

fn start_seeded(
    label: &str,
    static_fixture: bool,
    data: Option<(&str, Option<&[&str]>)>,
    extra_conf: &str,
    properties: &[(&str, &str)],
    files: &[(&str, &str)],
    links: &[(&str, &str)],
) -> Gate {
    start_seeded_under(
        Some(serial()),
        label,
        static_fixture,
        data,
        extra_conf,
        properties,
        files,
        links,
        BaseSet::Linked,
    )
}

#[allow(clippy::too_many_arguments)]
fn start_seeded_under(
    serial: Option<std::sync::RwLockWriteGuard<'static, ()>>,
    label: &str,
    static_fixture: bool,
    data: Option<(&str, Option<&[&str]>)>,
    extra_conf: &str,
    properties: &[(&str, &str)],
    files: &[(&str, &str)],
    links: &[(&str, &str)],
    base_set: BaseSet,
) -> Gate {
    let apart = matches!(base_set, BaseSet::Copied);
    assert_own_process();
    let mut reset = PropertyReset::of(&properties.iter().map(|(name, _)| *name).collect::<Vec<_>>());
    for (name, value) in properties {
        moqui_lib::env::set_property(&property_name(name), (*value).to_string());
    }
    listeners_off();
    let native;
    let template = if matches!(base_set, BaseSet::NativeAgents) {
        native = build_template(true);
        &native
    } else {
        template()
    };
    let runtime = temp_dir(&format!("moqui-gate3-rt-{label}"));
    // A simulation adds sim-<pid>/data below the cluster. Keep its canonical socket path below macOS's
    // 103-byte limit even when the test's descriptive label is long; the runtime still carries that label.
    let cluster_dir = temp_dir("moqui-g3-pg");
    let runtime_guard = DirGuard(runtime.clone());
    let cluster_guard = DirGuard(cluster_dir.clone());
    std::fs::create_dir_all(&runtime).unwrap();
    std::fs::create_dir_all(&cluster_dir).unwrap();
    prepare_runtime(&runtime, template, extra_conf);
    if apart {
        for link in ["components/base", "components/addon/example"] {
            let link = runtime.join(link);
            let from = link.canonicalize().unwrap();
            std::fs::remove_file(&link).unwrap();
            std::fs::create_dir(&link).unwrap();
            copy_dir(&from, &link);
        }
    }
    copy_dir(&template.cluster, &cluster_dir);
    if static_fixture {
        let component = runtime.join("components/addon/gate-static");
        let extend = component.join("screen-extend/tools/screen/System/Access");
        std::fs::create_dir_all(&extend).unwrap();
        std::fs::write(component.join("component.xml"), r#"<component name="gate-static"/>"#).unwrap();
        std::fs::write(extend.join("ArtifactGroupDetail.xml"), STATIC_EXTEND).unwrap();
    }
    for (path, text) in files {
        let path = runtime.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    for (from, to) in links {
        let dest = runtime.join(to);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        if apart {
            std::fs::create_dir(&dest).unwrap();
            copy_dir(Path::new(from), &dest);
        } else {
            moqui_lib::fs_link::link(Path::new(from), &dest).unwrap();
        }
    }
    let framework = if apart {
        runtime.join("components/base/framework")
    } else {
        repo_root().join("runtime/components/base/framework")
    };
    if let Some((data, data_types)) = data {
        let extra = runtime.join("test-data.xml");
        std::fs::write(&extra, data).unwrap();
        let extra_flags = LoadFlags {
            location: Some(extra.display().to_string()),
            data_types: data_types.map(|types| types.iter().map(|kind| (*kind).to_string()).collect()),
            confirm_demo_data: true,
            ..LoadFlags::default()
        };
        load_data(&runtime, &framework, &cluster_dir, &extra_flags);
    }

    // 0 binds an ephemeral cluster port, so a test run beside another server does not need 8444 free; a gate whose
    // cluster has another member names a port of its own (`free_port`), which it advertises to that member
    if !properties
        .iter()
        .any(|(name, _)| *name == "moqui_conf__cluster_member__https_port")
    {
        moqui_lib::env::set_property("moqui_conf__cluster_member__https_port", "0");
    }
    let bind = SocketAddr::from(([127, 0, 0, 1], 0));
    let server = start_server(&runtime, &framework, &cluster_dir, bind).unwrap();
    share_generated_secrets(&runtime, &mut reset);
    Gate {
        server,
        runtime: runtime.clone(),
        cluster_dir: cluster_dir.clone(),
        _properties: reset,
        _serial: serial,
        _runtime: runtime_guard,
        _cluster: cluster_guard,
    }
}

/// A seeded runtime with its own copy of the template's cluster, prepared and not started: for a test that starts its
/// server itself, such as the sealed start, whose start blocks until it is unsealed. Drop it after the server.
pub struct Seeded {
    pub runtime: PathBuf,
    pub cluster_dir: PathBuf,
    _runtime: DirGuard,
    _cluster: DirGuard,
}

/// A [`Seeded`] runtime with `extra_conf` in its conf.
pub fn seeded(label: &str, extra_conf: &str) -> Seeded {
    assert_own_process();
    listeners_off();
    let template = template();
    let runtime = temp_dir(&format!("moqui-gate3-rt-{label}"));
    let cluster_dir = temp_dir("moqui-g3-pg");
    let seeded = Seeded {
        runtime: runtime.clone(),
        cluster_dir: cluster_dir.clone(),
        _runtime: DirGuard(runtime.clone()),
        _cluster: DirGuard(cluster_dir.clone()),
    };
    std::fs::create_dir_all(&runtime).unwrap();
    std::fs::create_dir_all(&cluster_dir).unwrap();
    prepare_runtime(&runtime, template, extra_conf);
    copy_dir(&template.cluster, &cluster_dir);
    seeded
}

/// The framework directory the gates start with.
pub fn framework_dir() -> PathBuf {
    repo_root().join("runtime/components/base/framework")
}

pub fn header(headers: &[(String, String)], name: &str) -> Option<String> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
}

/// The cookies a response sets as a `Cookie` header value.
pub fn cookies_of(headers: &[(String, String)]) -> String {
    headers
        .iter()
        .filter(|(key, _)| key.eq_ignore_ascii_case("set-cookie"))
        .filter_map(|(_, value)| value.split(';').next().map(str::to_string))
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn basic(username: &str, password: &str) -> String {
    format!("Basic {}", base64(&format!("{username}:{password}").into_bytes()))
}

/// Sign in through the login form, as a browser does. Returns the session cookie.
pub fn sign_in(address: SocketAddr, username: &str, password: &str) -> String {
    let (_, headers, _) = exchange(address, &http_request("GET", "/Login", &[], ""));
    let cookie = cookies_of(&headers);
    let body = format!("username={username}&password={password}");
    let post = http_request(
        "POST",
        "/Login/login",
        &[
            ("Cookie", &cookie),
            ("Content-Type", "application/x-www-form-urlencoded"),
        ],
        &body,
    );
    let (status, headers, text) = exchange(address, &post);
    assert_eq!(status, 302, "{text}");
    merge_cookies(&cookie, &headers)
}

/// `cookie` with the cookies a response sets replacing those of the same name.
pub fn merge_cookies(cookie: &str, headers: &[(String, String)]) -> String {
    let mut jar: Vec<(String, String)> = cookie
        .split("; ")
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    for pair in cookies_of(headers).split("; ") {
        if let Some((name, value)) = pair.split_once('=') {
            match jar.iter_mut().find(|(known, _)| known == name) {
                Some(entry) => entry.1 = value.to_string(),
                None => jar.push((name.to_string(), value.to_string())),
            }
        }
    }
    jar.iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// The value of `<meta name="moquiSessionToken" content="...">` in a page.
pub fn session_token(html: &str) -> Option<String> {
    let marker = "<meta name=\"moquiSessionToken\" content=\"";
    let start = html.find(marker)? + marker.len();
    let end = html[start..].find('"')? + start;
    Some(html[start..end].to_string())
}

pub fn http_request(method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> String {
    let mut out = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n");
    for (name, value) in headers {
        out.push_str(name);
        out.push_str(": ");
        out.push_str(value);
        out.push_str("\r\n");
    }
    if !body.is_empty() || method.eq_ignore_ascii_case("POST") {
        out.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    out.push_str("\r\n");
    out.push_str(body);
    out
}

pub fn exchange(address: SocketAddr, request: &str) -> (u16, Vec<(String, String)>, String) {
    let (status, headers, body) = exchange_bytes(address, request);
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

/// [`exchange`] with the bodies as bytes, for a binary upload or a response such as an xlsx render.
#[allow(dead_code)]
pub fn exchange_bytes(
    address: SocketAddr,
    request: &(impl AsRef<[u8]> + ?Sized),
) -> (u16, Vec<(String, String)>, Vec<u8>) {
    let mut stream = begin_exchange(address, request);
    end_exchange(&mut stream, "")
}

/// Send `request`, whole or its first part ([`end_exchange`]).
#[allow(dead_code)]
pub fn begin_exchange(address: SocketAddr, request: &(impl AsRef<[u8]> + ?Sized)) -> TcpStream {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    stream.set_write_timeout(Some(Duration::from_secs(30))).unwrap();
    stream.write_all(request.as_ref()).unwrap();
    stream
}

/// Send the `rest` of a request and read its answer.
#[allow(dead_code)]
pub fn end_exchange(
    stream: &mut TcpStream,
    rest: &(impl AsRef<[u8]> + ?Sized),
) -> (u16, Vec<(String, String)>, Vec<u8>) {
    stream.write_all(rest.as_ref()).unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0_u8; 8192];
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(count) => buf.extend_from_slice(&tmp[..count]),
            Err(err) if err.kind() == std::io::ErrorKind::TimedOut || err.kind() == std::io::ErrorKind::WouldBlock => {
                if response_complete(&buf) {
                    break;
                }
                panic!("timed out after {} bytes: {}", buf.len(), String::from_utf8_lossy(&buf));
            }
            Err(err) => panic!("read failed after {} bytes: {err}", buf.len()),
        }
        if response_complete(&buf) {
            break;
        }
    }
    parse_response(&buf)
}

fn response_complete(buf: &[u8]) -> bool {
    let Some(split) = find_header_end(buf) else {
        return false;
    };
    let head = String::from_utf8_lossy(&buf[..split]);
    if is_chunked(&head) {
        // a streamed body ends with the last chunk, of size 0, and its blank line
        return buf[split + 4..].ends_with(b"0\r\n\r\n");
    }
    let Some(length) = content_length(&head) else {
        return false;
    };
    buf.len() >= split + 4 + length
}

/// Whether a response head says its body is chunked (a screen render streams it).
fn is_chunked(head: &str) -> bool {
    head.split("\r\n").any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.trim().eq_ignore_ascii_case("transfer-encoding") && value.to_ascii_lowercase().contains("chunked")
        })
    })
}

/// The body of a chunked response: each chunk's bytes, without the size lines.
fn dechunk(mut body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(line_end) = body.windows(2).position(|window| window == b"\r\n") {
        let size_text = String::from_utf8_lossy(&body[..line_end]);
        let Ok(size) = usize::from_str_radix(size_text.split(';').next().unwrap_or("").trim(), 16) else {
            break;
        };
        let start = line_end + 2;
        if size == 0 || body.len() < start + size {
            break;
        }
        out.extend_from_slice(&body[start..start + size]);
        body = body.get(start + size + 2..).unwrap_or(&[]);
    }
    out
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|window| window == b"\r\n\r\n")
}

fn content_length(head: &str) -> Option<usize> {
    for line in head.split("\r\n").skip(1) {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("content-length") {
            return value.trim().parse().ok();
        }
    }
    None
}

fn parse_response(buf: &[u8]) -> (u16, Vec<(String, String)>, Vec<u8>) {
    let split = find_header_end(buf);
    let head = String::from_utf8_lossy(split.map_or(buf, |at| &buf[..at]));
    let mut body = split.map_or(Vec::new(), |at| buf[at + 4..].to_vec());
    if is_chunked(&head) {
        body = dechunk(&body);
    }
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("0")
        .parse()
        .unwrap_or(0);
    let mut headers = Vec::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    (status, headers, body)
}

fn base64(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut index = 0;
    while index + 3 <= bytes.len() {
        let chunk = ((bytes[index] as u32) << 16) | ((bytes[index + 1] as u32) << 8) | (bytes[index + 2] as u32);
        push_base64(&mut out, chunk, 4);
        index += 3;
    }
    let rest = bytes.len() - index;
    if rest == 1 {
        push_base64(&mut out, (bytes[index] as u32) << 16, 2);
        out.push('=');
        out.push('=');
    } else if rest == 2 {
        let chunk = ((bytes[index] as u32) << 16) | ((bytes[index + 1] as u32) << 8);
        push_base64(&mut out, chunk, 3);
        out.push('=');
    }
    out
}

fn push_base64(out: &mut String, chunk: u32, count: usize) {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let shifts = [18, 12, 6, 0];
    for shift in shifts.into_iter().take(count) {
        let piece = ((chunk >> shift) & 63) as usize;
        out.push(ALPHABET[piece] as char);
    }
}

/// A path under `/tmp` for a runtime or cluster directory. The runtimes of a test run share one Postgres install,
/// unpacked once in `target/<profile>/moqui-test-install`, rather than each unpacking its own.
pub fn temp_dir(prefix: &str) -> PathBuf {
    share_install();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let name = format!("{prefix}-{}-{nanos}", std::process::id());
    if Path::new("/tmp").is_dir() {
        PathBuf::from("/tmp").join(name)
    } else {
        std::env::temp_dir().join(name)
    }
}

/// Points `MOQUI_INSTALL` at the install the test runs share.
pub fn share_install() {
    static SHARED: std::sync::Once = std::sync::Once::new();
    SHARED.call_once(|| {
        let install = profile_dir().join("moqui-test-install");
        moqui_lib::env::set_property("MOQUI_INSTALL", install.display().to_string());
    });
}

pub struct DirGuard(pub PathBuf);

impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The rows of the dev agent and its workers and of their tool policy rules, to put in a test's data.
#[allow(dead_code)]
pub fn dev_agent_rows() -> String {
    [
        include_str!("../../../../runtime/components/dev/dev-aide/data/DevAideAgentData.xml"),
        include_str!("../../../../runtime/components/dev/dev-aide/data/DevAideAgentPolicyData.xml"),
        include_str!("../../../../runtime/components/dev/dev-aide/data/DevAideWorkerAgentData.xml"),
        include_str!("../../../../runtime/components/dev/dev-aide/data/DevAideWorkerData.xml"),
    ]
    .map(|file| {
        let start = file.find("<moqui.agent.").unwrap();
        &file[start..file.rfind("</entity-facade-xml>").unwrap()]
    })
    .concat()
}

/// An account with john.doe's password.
#[allow(dead_code)]
pub fn add_user_like_john(facade: &moqui_core::entity::EntityFacade, user_id: &str, username: &str) {
    use moqui_lib::object::Value;
    let accounts = facade.find("moqui.security.UserAccount").unwrap();
    let john = accounts
        .eq("username", Value::string("john.doe"))
        .one()
        .unwrap()
        .unwrap();
    let mut account = facade.make_value("moqui.security.UserAccount").unwrap();
    for field in ["currentPassword", "passwordHashType", "passwordSalt", "passwordBase64"] {
        if let Some(value) = john.get(field) {
            account.set(field, value.clone());
        }
    }
    account.set("userId", Value::string(user_id));
    account.set("username", Value::string(username));
    account.create(facade).unwrap();
}

/// Put the account in a group that grants nothing: one in no group is an account from outside, which the terminal, others'
/// presence and the Constitution are closed to.
#[allow(dead_code)]
pub fn put_in_a_group(facade: &moqui_core::entity::EntityFacade, user_id: &str) {
    use moqui_lib::object::Value;
    const GROUP: &str = "TEST_INSIDERS";
    let groups = facade.find("moqui.security.UserGroup").unwrap();
    if groups.eq("userGroupId", Value::string(GROUP)).one().unwrap().is_none() {
        let mut group = facade.make_value("moqui.security.UserGroup").unwrap();
        group.set("userGroupId", Value::string(GROUP));
        group.create(facade).unwrap();
    }
    let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userGroupId", Value::string(GROUP));
    member.set("userId", Value::string(user_id));
    member.set("fromDate", Value::I64(0));
    member.create(facade).unwrap();
}

/// `mail.user` (`MAIL_USER`), with john.doe's password and the email factor `MAIL_FACTOR`.
#[allow(dead_code)]
pub fn add_mail_user(factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>) {
    use moqui_lib::object::Value;
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let facade = factory.entity().unwrap();
    add_user_like_john(&facade, "MAIL_USER", "mail.user");
    let mut factor = facade.make_value("moqui.security.UserAuthcFactor").unwrap();
    for (field, value) in [
        ("factorId", "MAIL_FACTOR"),
        ("userId", "MAIL_USER"),
        ("factorTypeEnumId", "UafEmail"),
        ("factorOption", "mail.user@example.com"),
    ] {
        factor.set(field, Value::string(value));
    }
    factor.set("fromDate", Value::I64(0));
    factor.create(&facade).unwrap();
}

/// Make the code just sent to `user_id` be `code`, which only the mail has: its row, with the attempt it was sent for, is
/// the server's own. The row's time goes back, as a factor gets one code in half a minute.
#[allow(dead_code)]
pub fn know_sent_code(
    factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>,
    user_id: &str,
    code: &str,
) {
    use moqui_lib::object::Value;
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let facade = factory.entity().unwrap();
    let mut row = facade
        .find("moqui.security.UserAuthcFactor")
        .unwrap()
        .eq("userId", Value::string(user_id))
        .eq("factorTypeEnumId", Value::string("UafSingleUse"))
        .order_by("fromDate", true)
        .limit(1)
        .one()
        .unwrap()
        .expect("a code was sent");
    let from = moqui_lib::object::to_plain_string(row.get("fromDate").unwrap());
    row.set("fromDate", Value::I64(from.parse::<i64>().expect("millis") - 60_000));
    row.set(
        "factorOption",
        Value::string(moqui_core::user::single_use_hash(code).unwrap()),
    );
    row.update(&facade).unwrap();
}

/// End every grant of `permission` on this server as an administrator does, while its users' work goes on.
#[allow(dead_code)]
pub fn end_grants(factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>, permission: &str) {
    let past = moqui_core::user::stamp_value(moqui_core::user::now_millis() - 1_000);
    set_grants_thru(factory, permission, past);
}

/// Take back [`end_grants`].
#[allow(dead_code)]
pub fn renew_grants(factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>, permission: &str) {
    set_grants_thru(factory, permission, moqui_lib::object::Value::Null);
}

#[allow(dead_code)]
fn set_grants_thru(
    factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>,
    permission: &str,
    thru: moqui_lib::object::Value,
) {
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    let _authz = context.disable_authz();
    let ended = factory
        .entity()
        .unwrap()
        .find("moqui.security.UserGroupPermission")
        .unwrap()
        .eq("userPermissionId", moqui_lib::object::Value::string(permission))
        .update_all([("thruDate".to_string(), thru)])
        .unwrap();
    assert!(ended > 0, "nobody was granted {permission}");
}
