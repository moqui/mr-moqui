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

//! A component placed in a component directory of a running server loads without a restart (plans/archive/Component-Deploy.md,
//! Phase 2): its new entity's table and an `extend-entity` column made before the model is swapped in, its conf mount
//! and property applied, its service callable, its seed data loaded and its demo data not, and a row recording it. A
//! component with Rust code is refused, and one loaded already. A component a git deploy staged moves into place and
//! loads for a user with COMPONENT_DEPLOY, and is refused without it (the fetch itself needs a remote, checked live).
//! A component kept in the database whose files are missing at start is written out from its repository. A conf with a
//! `service-type` waits for a restart, a component's data loads again, and a working clone with changes is not removed
//! unless the remove is confirmed. What a component depends on loads with it.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum"))]

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_devkit::deploy::load::{self, Mode};
use moqui_lib::object::{to_plain_string, Value};

const FILES: &[(&str, &str)] = &[
    ("component.xml", r#"<component name="hotdeploy" version="1.0"/>"#),
    (
        "MoquiConf.xml",
        r#"<moqui-conf>
    <hotdeploy title="Hot Deploy"/>
    <screen-facade><screen location="component://webroot/screen/webroot/apps.xml">
        <subscreens-item name="hotdeploy" menu-title="Hot Deploy" location="component://hotdeploy/screen/HotDeploy.xml"/>
    </screen></screen-facade>
    <webapp-list><webapp name="webroot"><token-route name="hot" screen-location="component://hotdeploy/screen/HotPublic.xml"
        token-service="hot.HotServices.check#HotToken" title="Hot link"/></webapp></webapp-list>
</moqui-conf>"#,
    ),
    (
        "entity/HotEntities.xml",
        r#"<entities>
    <entity entity-name="HotThing" package="hot.deploy">
        <field name="thingId" type="id" is-pk="true"/>
        <field name="name" type="text-medium"/>
    </entity>
    <extend-entity entity-name="Enumeration" package="moqui.basic"><field name="hotNote" type="text-medium"/></extend-entity>
</entities>"#,
    ),
    (
        "service/hot/HotServices.xml",
        r#"<services>
    <service verb="count" noun="Things">
        <out-parameters><parameter name="count" type="Long"/></out-parameters>
        <actions><entity-find-count entity-name="hot.deploy.HotThing" count-field="count"/></actions>
    </service>
    <service verb="ping" noun="Hot"><actions><log message="ping"/></actions></service>
    <service verb="check" noun="HotToken" authenticate="anonymous-all">
        <in-parameters><parameter name="token" required="true"/></in-parameters>
        <out-parameters><parameter name="valid" type="Boolean"/><parameter name="routeContext" type="Map"/></out-parameters>
        <actions><set field="valid" from="token == 'HotToken0123456789abcdefXYZ'"/></actions>
    </service>
</services>"#,
    ),
    (
        "service/Hot.secas.xml",
        r#"<secas><seca id="HotPinged" service="hot.HotServices.ping#Hot" when="post-service">
    <actions><service-call name="create#hot.deploy.HotThing" in-map="{thingId: 'PINGED', name: 'Pinged'}" disable-authz="true"/></actions>
</seca></secas>"#,
    ),
    (
        "screen/HotDeploy.xml",
        r#"<screen xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-xml-screen.xsd">
    <widgets><label text="Hot deployed"/></widgets>
</screen>"#,
    ),
    (
        "screen/HotPublic.xml",
        r#"<screen require-authentication="false" default-menu-include="false">
    <widgets><label text="Hot public page"/></widgets>
</screen>"#,
    ),
    (
        "data/HotSeedData.xml",
        r#"<entity-facade-xml type="seed">
    <hot.deploy.HotThing thingId="ONE" name="One"/>
    <moqui.basic.EnumerationType enumTypeId="HotType" description="Hot"/>
    <moqui.basic.Enumeration enumId="HOT_ENUM" enumTypeId="HotType" description="Hot" hotNote="extended"/>
</entity-facade-xml>"#,
    ),
    (
        "data/HotDemoData.xml",
        r#"<entity-facade-xml type="demo"><hot.deploy.HotThing thingId="DEMO" name="Demo"/></entity-facade-xml>"#,
    ),
];

fn place(runtime: &std::path::Path, component: &str, files: &[(&str, &str)]) {
    for (path, text) in files {
        let path = runtime.join("components/addon").join(component).join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

fn in_context<T>(factory: &Arc<ExecutionContextFactory>, body: impl FnOnce() -> T) -> T {
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    body()
}

fn field(factory: &Arc<ExecutionContextFactory>, entity: &str, key: (&str, &str), name: &str) -> Option<String> {
    let facade = factory.entity().unwrap();
    let row = facade
        .find(entity)
        .unwrap()
        .condition(moqui_db::sql::Condition::equals(key.0, Value::string(key.1)))
        .disable_authz()
        .use_cache(false)
        .one()
        .unwrap()?;
    row.get(name).map(to_plain_string)
}

#[test]
fn a_component_placed_on_a_running_server_loads_without_a_restart() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start("component-deploy");
    let factory = Arc::clone(gate.server.factory());
    place(&gate.runtime, "hotdeploy", FILES);

    let found = in_context(&factory, || load::scan(&factory)).unwrap();
    assert!(found.iter().any(|component| component.name == "hotdeploy"), "{found:?}");
    let preview = in_context(&factory, || load::preview(&factory, "hotdeploy")).unwrap();
    assert!(preview.refusals.is_empty(), "{:?}", preview.refusals);
    assert!(!preview.restart_needed, "{:#?}", preview.conf.changes);
    assert_eq!(preview.entities.added, ["hot.deploy.HotThing"]);
    assert!(preview
        .entities
        .changed
        .contains(&"moqui.basic.Enumeration".to_string()));
    assert_eq!(preview.data_types.get("seed"), Some(&1));
    assert_eq!(preview.data_types.get("demo"), Some(&1));

    let report = in_context(&factory, || load::load(&factory, "hotdeploy", Mode::Now, &[]));
    assert_eq!(report.status, "deployed", "{:#?}", report.problems);
    assert!(report.problems.is_empty(), "{:#?}", report.problems);
    assert!(factory
        .components()
        .iter()
        .any(|component| component.name == "hotdeploy"));
    // the seed data loaded, into the new table and the extended one; the demo data did not
    assert_eq!(
        field(&factory, "hot.deploy.HotThing", ("thingId", "ONE"), "name").as_deref(),
        Some("One")
    );
    assert_eq!(
        field(&factory, "hot.deploy.HotThing", ("thingId", "DEMO"), "name"),
        None
    );
    assert_eq!(
        field(&factory, "moqui.basic.Enumeration", ("enumId", "HOT_ENUM"), "hotNote").as_deref(),
        Some("extended")
    );
    // its service, its conf mount and its own conf element
    let out = in_context(&factory, || {
        moqui_core::service::sync("hot.HotServices.count#Things", &BTreeMap::new()).unwrap()
    });
    assert_eq!(out.get("count").map(to_plain_string).as_deref(), Some("1"));
    let screens = format!("{:?}", moqui_core::screen::ScreenFacade::of(&factory).conf().screens);
    assert!(
        screens.contains("component://hotdeploy/screen/HotDeploy.xml"),
        "{screens}"
    );
    assert_eq!(
        factory
            .conf_value("hotdeploy@title")
            .map(|found| found.value)
            .as_deref(),
        Some("Hot Deploy")
    );
    assert_eq!(
        field(
            &factory,
            "moqui.server.DeployedComponent",
            ("componentName", "hotdeploy"),
            "statusId"
        )
        .as_deref(),
        Some("DcpDeployed")
    );

    // its SECA runs after its service
    in_context(&factory, || {
        moqui_core::service::sync("hot.HotServices.ping#Hot", &BTreeMap::new()).unwrap();
    });
    assert_eq!(
        field(&factory, "hot.deploy.HotThing", ("thingId", "PINGED"), "name").as_deref(),
        Some("Pinged"),
        "the component's SECA ran"
    );
    // its token route: the screen for its token, the short page for another
    let address = gate.server.address();
    let html = [("Accept", "text/html")];
    let (status, _, page) = crate::common::exchange(
        address,
        &crate::common::http_request("GET", "/hot/HotToken0123456789abcdefXYZ.qvt", &html, ""),
    );
    assert_eq!(status, 200, "{page}");
    assert!(page.contains("Hot public page"), "{page}");
    let (status, _, page) = crate::common::exchange(
        address,
        &crate::common::http_request("GET", "/hot/NoSuchToken0123456789abcde", &html, ""),
    );
    assert_eq!(status, 404, "{page}");

    // its data loaded again puts back a seed row changed since; a rerun is safe
    in_context(&factory, || {
        let facade = factory.entity().unwrap();
        let mut row = facade.make_value("hot.deploy.HotThing").unwrap();
        row.set("thingId", Value::string("ONE"));
        row.set("name", Value::string("Changed"));
        row.update(&facade).unwrap();
    });
    for _ in 0..2 {
        let again = in_context(&factory, || load::load_component_data(&factory, "hotdeploy", &[])).unwrap();
        assert!(again.problems.is_empty(), "{:#?}", again.problems);
        assert!(again.records > 0, "{again:?}");
        assert_eq!(
            field(&factory, "hot.deploy.HotThing", ("thingId", "ONE"), "name").as_deref(),
            Some("One")
        );
    }
    assert_eq!(
        field(&factory, "hot.deploy.HotThing", ("thingId", "DEMO"), "name"),
        None,
        "demo data is not of the default types"
    );
    // a start tells a purpose component's seed by the first record of its first seed file: there, then not
    let hot = factory
        .components()
        .iter()
        .find(|component| component.name == "hotdeploy")
        .cloned()
        .unwrap();
    assert_eq!(load::seed_present(&factory, &hot), Some(true));
    in_context(&factory, || {
        let facade = factory.entity().unwrap();
        let mut one = facade.make_value("hot.deploy.HotThing").unwrap();
        one.set("thingId", Value::string("ONE"));
        one.delete(&facade).unwrap();
    });
    assert_eq!(load::seed_present(&factory, &hot), Some(false));
    let framework = factory
        .components()
        .iter()
        .find(|c| c.name == "webroot")
        .cloned()
        .unwrap();
    assert_ne!(load::seed_present(&factory, &framework), Some(false));
    in_context(&factory, || load::load_component_data(&factory, "hotdeploy", &[])).unwrap();
    assert_eq!(load::seed_present(&factory, &hot), Some(true));
    assert!(in_context(&factory, || load::load_component_data(&factory, "hotnowhere", &[])).is_err());

    // loaded once only; a component with Rust code waits for a build
    let again = in_context(&factory, || load::preview(&factory, "hotdeploy"));
    assert!(again.is_err());
    place(
        &gate.runtime,
        "hotnative",
        &[
            ("component.xml", r#"<component name="hotnative"/>"#),
            ("Cargo.toml", "[package]\nname = \"hotnative\"\n"),
        ],
    );
    let native = in_context(&factory, || load::preview(&factory, "hotnative")).unwrap();
    assert!(
        native.restart_reasons.iter().any(|reason| reason.contains("Rust code")),
        "{:?}",
        native.restart_reasons
    );
    // a `service-type` binds a runner at boot: the preview says the load waits for a restart
    place(
        &gate.runtime,
        "hotrunner",
        &[
            ("component.xml", r#"<component name="hotrunner"/>"#),
            (
                "MoquiConf.xml",
                r#"<moqui-conf><service-facade><service-type name="hotrunner" runner-class="hot.Runner"/></service-facade></moqui-conf>"#,
            ),
        ],
    );
    let runner = in_context(&factory, || load::preview(&factory, "hotrunner")).unwrap();
    assert!(runner.restart_needed, "{:#?}", runner.conf.changes);
    assert!(
        runner
            .conf
            .changes
            .iter()
            .any(|change| change.unit.contains("service-type[hotrunner]") && change.class == "restart"),
        "{:#?}",
        runner.conf.changes
    );

    // the components put back as they were (what a load rolled back after step 3 does) drop its `component://` root
    let root = "component://hotdeploy/component.xml";
    assert!(factory.resource().get(root).is_ok_and(|found| found.exists()));
    let loaded = factory.components();
    let previous: Vec<_> = loaded.iter().filter(|info| info.name != "hotdeploy").cloned().collect();
    factory.replace_components(previous);
    assert!(
        factory.resource().get(root).is_err(),
        "the root of a rolled back load is gone"
    );
    factory.replace_components(loaded.to_vec());
    assert!(factory.resource().get(root).is_ok_and(|found| found.exists()));
}

/// A working clone (`storage` clone) with a change not committed is left in place by a remove that is not confirmed,
/// which names the change; a confirmed remove moves it aside.
#[test]
fn a_working_clone_with_changes_is_removed_only_when_confirmed() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start("component-remove-clone");
    let factory = Arc::clone(gate.server.factory());
    let location = gate.runtime.join("components/addon/hotclone");
    std::fs::create_dir_all(&location).unwrap();
    std::fs::write(location.join("component.xml"), r#"<component name="hotclone"/>"#).unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .current_dir(&location)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    std::fs::write(
        location.join("component.xml"),
        r#"<component name="hotclone" version="2"/>"#,
    )
    .unwrap();
    in_context(&factory, || {
        let facade = factory.entity().unwrap();
        let mut row = facade.make_value("moqui.server.DeployedComponent").unwrap();
        row.set("componentName", Value::string("hotclone"));
        row.set("source", Value::string("git"));
        row.set("storage", Value::string("clone"));
        row.set("location", Value::string(location.display().to_string()));
        row.set("statusId", Value::string("DcpDeployed"));
        row.create(&facade).unwrap();
    });

    let dirty = in_context(&factory, || load::remove(&factory, "hotclone", false)).unwrap();
    let load::Removed::Dirty(changes) = dirty else {
        panic!("a clone with a change is not removed unconfirmed: {dirty:?}");
    };
    assert!(
        changes.iter().any(|change| change.contains("component.xml")),
        "{changes:?}"
    );
    assert!(location.join("component.xml").is_file(), "the clone stays");
    assert_eq!(
        field(
            &factory,
            "moqui.server.DeployedComponent",
            ("componentName", "hotclone"),
            "statusId"
        )
        .as_deref(),
        Some("DcpDeployed")
    );

    let removed = in_context(&factory, || load::remove(&factory, "hotclone", true)).unwrap();
    let load::Removed::MovedTo(moved) = removed else {
        panic!("a confirmed remove moves the clone: {removed:?}");
    };
    assert!(!location.exists());
    assert!(std::path::Path::new(&moved).join("component.xml").is_file(), "{moved}");
    assert_eq!(
        field(
            &factory,
            "moqui.server.DeployedComponent",
            ("componentName", "hotclone"),
            "statusId"
        )
        .as_deref(),
        Some("DcpRemoved")
    );
}

/// The files a git deploy's preview staged move into `components/addon` and load; without COMPONENT_DEPLOY the deploy
/// is refused. The fetch is not here: it needs a remote.
#[cfg(feature = "git")]
#[test]
fn a_staged_git_deploy_moves_into_place_and_loads() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start_with_properties(
        "component-git-deploy",
        Some(
            r#"<entity-facade-xml type="seed"><moqui.security.UserAccount userId="DEPLOY_NOBODY" username="deploy.nobody" disabled="N"/></entity-facade-xml>"#,
        ),
        &[("moqui_conf__component_deploy__enabled", "true")],
    );
    let factory = Arc::clone(gate.server.factory());
    let deployed = gate.runtime.join("components/addon");
    let staged = deployed.join(".staging-hotgit-a1");
    for (path, text) in [
        ("component.xml", r#"<component name="hotgit" version="1.0"/>"#),
        (
            "service/hotgit/GitServices.xml",
            r#"<services><service verb="say" noun="Hello"><out-parameters><parameter name="text"/></out-parameters>
                <actions><set field="text" value="hello"/></actions></service></services>"#,
        ),
    ] {
        let path = staged.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    in_context(&factory, || {
        let facade = factory.entity().unwrap();
        let mut row = facade.make_value("moqui.server.DeployedComponent").unwrap();
        row.set("componentName", Value::string("hotgit"));
        row.set("source", Value::string("git"));
        row.set("storage", Value::string("database"));
        row.set("location", Value::string(deployed.join("hotgit").display().to_string()));
        row.set("stagedDirectory", Value::string(".staging-hotgit-a1"));
        row.set("statusId", Value::string("DcpStaged"));
        row.create(&facade).unwrap();
    });
    let refused = as_user(&factory, "deploy.nobody", || {
        moqui_devkit::deploy::git::deploy(&factory, "hotgit", Mode::Now, &[])
    });
    assert_eq!(refused.status, "failed");
    assert!(
        refused.problems[0].contains("COMPONENT_DEPLOY"),
        "{:?}",
        refused.problems
    );
    assert!(staged.is_dir(), "a refused deploy leaves the staged files");
    let (report, out) = as_user(&factory, "john.doe", || {
        let report = moqui_devkit::deploy::git::deploy(&factory, "hotgit", Mode::Now, &[]);
        let out = moqui_core::service::sync("hotgit.GitServices.say#Hello", &BTreeMap::new());
        (report, out)
    });
    assert_eq!(report.status, "deployed", "{:#?}", report.problems);
    assert!(deployed.join("hotgit/component.xml").is_file());
    assert!(!staged.exists());
    assert_eq!(out.unwrap().get("text").map(to_plain_string).as_deref(), Some("hello"));
}

#[cfg(feature = "git")]
fn as_user<T>(factory: &Arc<ExecutionContextFactory>, username: &str, body: impl FnOnce() -> T) -> T {
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    moqui_core::user::internal_login_user(username).unwrap();
    body()
}

/// At start a component kept in the database whose files are missing (a new container) is written out from its
/// repository, at the deployed commit, for the boot to load (plans/archive/Component-Deploy.md, Phase 4).
#[cfg(feature = "git")]
#[test]
fn a_component_kept_in_the_database_is_written_out_when_its_files_are_missing() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start("component-restore");
    let factory = Arc::clone(gate.server.factory());
    let commit = as_user(&factory, "john.doe", || {
        let facade = factory.entity().unwrap();
        let mut repository = facade.make_value("moqui.resource.GitRepository").unwrap();
        repository.set("repositoryId", Value::string("component-hotdb"));
        repository.set("repositoryKind", Value::string("db"));
        repository.set("branch", Value::string("main"));
        repository.create(&facade).unwrap();
        let files: BTreeMap<String, Value> = [
            ("component.xml", r#"<component name="hotdb"/>"#),
            ("service/hotdb/DbServices.xml", "<services/>"),
        ]
        .into_iter()
        .map(|(path, text)| (path.to_string(), Value::string(text)))
        .collect();
        let parameters: BTreeMap<String, Value> = [
            ("repositoryId".to_string(), Value::string("component-hotdb")),
            ("message".to_string(), Value::string("first")),
            ("fileMap".to_string(), Value::Map(files.into_iter().collect())),
        ]
        .into_iter()
        .collect();
        let out = moqui_core::service::sync("org.moqui.git.GitServices.commit#GitFiles", &parameters).unwrap();
        let commit = out.get("commitId").map(to_plain_string).unwrap();
        let mut row = facade.make_value("moqui.server.DeployedComponent").unwrap();
        row.set("componentName", Value::string("hotdb"));
        row.set("source", Value::string("git"));
        row.set("storage", Value::string("database"));
        row.set("gitRepositoryId", Value::string("component-hotdb"));
        row.set("commitId", Value::string(commit.as_str()));
        row.set("statusId", Value::string("DcpDeployed"));
        row.create(&facade).unwrap();
        commit
    });
    assert!(!commit.is_empty());
    let location = gate.runtime.join("components/addon/hotdb");
    assert!(!location.exists());
    assert_eq!(moqui_devkit::deploy::git::restore(&factory), 1);
    assert_eq!(
        std::fs::read_to_string(location.join("component.xml")).unwrap(),
        r#"<component name="hotdb"/>"#
    );
    assert!(location.join("service/hotdb/DbServices.xml").is_file());
    // written once: a start with the files does nothing
    assert_eq!(moqui_devkit::deploy::git::restore(&factory), 0);
    let found = moqui_core::context::discover_again(&factory).unwrap();
    assert!(found.iter().any(|component| component.name == "hotdb"));
    // removed on another member: its files here go aside at start
    in_context(&factory, || {
        let facade = factory.entity().unwrap();
        let mut row = facade.make_value("moqui.server.DeployedComponent").unwrap();
        row.set("componentName", Value::string("hotdb"));
        row.set("statusId", Value::string("DcpRemoved"));
        row.update(&facade).unwrap();
    });
    assert_eq!(moqui_devkit::deploy::git::restore(&factory), 1);
    assert!(!location.exists());
    assert!(gate.runtime.join("components/addon/.removed").is_dir());
}

fn status(factory: &Arc<ExecutionContextFactory>, component: &str) -> Option<String> {
    let key = ("componentName", component);
    field(factory, "moqui.server.DeployedComponent", key, "statusId")
}

/// Issue #328: a load takes what the component depends on with it, in order; the artifact index of a dev instance has all
/// of a loaded component; a restart asked for because it was not loaded is no longer asked for; a component whose
/// `component.xml` cannot be read hides no other; and one with Rust code is refused now but left for the next start, whose
/// boot loads its data.
#[test]
fn a_load_takes_its_dependencies_and_rust_code_waits_for_the_next_start() {
    if !crate::common::own_process() {
        return;
    }
    let gate =
        crate::common::start_with_properties("component-depends", None, &[("moqui_conf__instance__purpose", "dev")]);
    let factory = Arc::clone(gate.server.factory());
    // hota-top depends on hotz-mid, which depends on hotz-base: neither the names' order nor one level finds them
    let depends = |name: &str, on: &str| format!(r#"<component name="{name}"><depends-on name="{on}"/></component>"#);
    let mid = depends("hotz-mid", "hotz-base");
    let top = depends("hota-top", "hotz-mid");
    let entity = r#"<entities><entity entity-name="Base" package="hotz"><field name="baseId" type="id" is-pk="true"/></entity></entities>"#;
    place(
        &gate.runtime,
        "hotz-base",
        &[
            ("component.xml", r#"<component name="hotz-base"/>"#),
            ("entity/BaseEntities.xml", entity),
            (
                "data/BaseDemoData.xml",
                r#"<entity-facade-xml type="demo"><hotz.Base baseId="DEMO"/></entity-facade-xml>"#,
            ),
        ],
    );
    place(&gate.runtime, "hotz-mid", &[("component.xml", mid.as_str())]);
    // the data of the top one goes in the table of the first
    place(
        &gate.runtime,
        "hota-top",
        &[
            ("component.xml", top.as_str()),
            (
                "data/TopSeedData.xml",
                r#"<entity-facade-xml type="seed"><hotz.Base baseId="TOP"/></entity-facade-xml>"#,
            ),
        ],
    );
    place(&gate.runtime, "hot-half", &[("component.xml", "<component name=")]);

    let (found, unread) = in_context(&factory, || load::scan_all(&factory)).unwrap();
    let names: Vec<&str> = found.iter().map(|component| component.name.as_str()).collect();
    assert_eq!(names, ["hotz-base", "hotz-mid", "hota-top"]);
    assert_eq!(unread.len(), 1, "{unread:?}");
    assert!(unread[0].contains("hot-half"), "{unread:?}");

    let preview = in_context(&factory, || load::preview(&factory, "hota-top")).unwrap();
    assert_eq!(preview.loads_first, ["hotz-base", "hotz-mid"]);
    assert_eq!(preview.blocked(Mode::Now), Vec::<String>::new());
    assert_eq!(preview.entities.added, ["hotz.Base"]);

    in_context(&factory, || {
        moqui_devkit::index::build_files(&factory, Vec::new(), false).unwrap()
    });
    let manifest = gate.runtime.join("components/addon/hota-top/component.xml");
    moqui_devkit::note_restart(&factory, &manifest, Some("hota-top"), "not loaded");
    let restarts = || {
        moqui_devkit::recent_reports(&factory)
            .iter()
            .any(|report| report.restart)
    };
    assert!(restarts());
    // demo data is the asked component's alone: what it depends on loads the default types
    let types = ["seed".to_string(), "demo".to_string()];
    let report = in_context(&factory, || load::load(&factory, "hota-top", Mode::Now, &types));
    assert_eq!(report.status, "deployed", "{:#?}", report.problems);
    assert!(report.problems.is_empty(), "{:#?}", report.problems);
    assert_eq!(report.loaded_first, ["hotz-base", "hotz-mid"]);
    assert!(!restarts(), "the component noted is loaded");
    for name in ["hotz-base", "hotz-mid", "hota-top"] {
        assert_eq!(status(&factory, name).as_deref(), Some("DcpDeployed"), "{name}");
    }
    assert!(field(&factory, "hotz.Base", ("baseId", "TOP"), "baseId").is_some());
    assert!(field(&factory, "hotz.Base", ("baseId", "DEMO"), "baseId").is_none());
    let indexed = in_context(&factory, || moqui_devkit::index::describe(&factory, "entity:hotz.Base")).unwrap();
    assert!(indexed.is_some(), "the index has the entity of a component loaded live");

    // a server a test starts has no dev watcher of its own
    assert!(moqui_devkit::watch::start(&factory));
    // Rust code: not now, and nothing is changed by the refusal; at the next start, whose boot loads the data
    place(
        &gate.runtime,
        "hot-native",
        &[
            ("component.xml", r#"<component name="hot-native"/>"#),
            ("Cargo.toml", "[package]\nname = \"hot-native\"\n"),
            (
                "data/NativeSeedData.xml",
                r#"<entity-facade-xml type="seed"><hotz.Base baseId="NATIVE"/></entity-facade-xml>"#,
            ),
        ],
    );
    let preview = in_context(&factory, || load::preview(&factory, "hot-native")).unwrap();
    assert!(preview.refusals.is_empty(), "{:?}", preview.refusals);
    assert!(preview.restart_reasons[0].contains("Rust code"), "{preview:?}");
    // the dev watcher says in the reload log that it was put there, and asks for no restart
    let started = std::time::Instant::now();
    // one in a set whose directory was not there when the watcher started too
    let late = gate.runtime.join("components/dev/hot-late");
    assert!(!gate.runtime.join("components/dev").exists());
    std::fs::create_dir_all(&late).unwrap();
    std::fs::write(late.join("component.xml"), r#"<component name="hot-late"/>"#).unwrap();
    let noted = |name: &str| {
        moqui_devkit::recent_reports(&factory).iter().any(|report| {
            let found = |file: &moqui_devkit::FileReload| {
                file.component.as_deref() == Some(name) && file.summary.contains("found, not loaded")
            };
            report.files.iter().any(found) && !report.restart
        })
    };
    while !noted("hot-native") || !noted("hot-late") {
        assert!(
            started.elapsed().as_secs() < 30,
            "the watcher did not notice the component"
        );
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    assert!(!restarts());
    let now = in_context(&factory, || load::load(&factory, "hot-native", Mode::Now, &[]));
    assert_eq!(now.status, "failed");
    assert_eq!(status(&factory, "hot-native"), None);
    let later = in_context(&factory, || load::load(&factory, "hot-native", Mode::AtRestart, &[]));
    assert_eq!(later.status, "pending-restart", "{:#?}", later.problems);
    assert!(field(&factory, "hotz.Base", ("baseId", "NATIVE"), "baseId").is_none());

    // a boot takes no component.xml that does not parse
    std::fs::remove_dir_all(gate.runtime.join("components/addon/hot-half")).unwrap();
    drop(factory);
    let gate = gate.restart();
    let factory = Arc::clone(gate.server.factory());
    assert_eq!(status(&factory, "hot-native").as_deref(), Some("DcpDeployed"));
    assert!(field(&factory, "hotz.Base", ("baseId", "NATIVE"), "baseId").is_some());
}
