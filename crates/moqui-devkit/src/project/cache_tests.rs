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

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::*;
use moqui_core::context::ExecutionContextFactory;

/// An MR Moqui clone in a fresh directory: this repository's framework (linked) and a component with one entity.
fn mr_clone(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("moqui-project-cache-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let framework = std::fs::canonicalize(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime/components/base/framework"
    ))
    .unwrap();
    std::fs::create_dir_all(root.join("runtime/components/base")).unwrap();
    moqui_lib::fs_link::link(&framework, &root.join("runtime/components/base/framework")).unwrap();
    // only the sets the manifest lists load
    std::fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../runtime/components/components.xml"),
        root.join("runtime/components/components.xml"),
    )
    .unwrap();
    let component = root.join("runtime/components/addon/proj-a");
    std::fs::create_dir_all(component.join("entity")).unwrap();
    std::fs::write(component.join("component.xml"), r#"<component name="proj-a"/>"#).unwrap();
    std::fs::write(component.join("MoquiConf.xml"), "<moqui-conf/>").unwrap();
    std::fs::write(
        component.join("entity/ProjEntities.xml"),
        r#"<entities><entity entity-name="ProjThing" package="proj"><field name="thingId" type="id" is-pk="true"/></entity></entities>"#,
    )
    .unwrap();
    std::fs::canonicalize(root).unwrap()
}

fn clean(root: &Path) {
    forget(root);
    let _ = std::fs::remove_dir_all(root);
}

/// A production instance reads no other project, and its one answer does not tell a project from a missing path.
#[test]
fn a_production_instance_answers_only_its_own_runtime() {
    let root = mr_clone("production");
    let ctx = ExecutionContextFactory::test_context();
    let own = Arc::clone(ctx.factory());
    moqui_core::web::TEST_PRODUCTION.with(|production| production.set(Some(true)));
    let project = requested(&root.display().to_string(), false, &own, false)
        .err()
        .unwrap();
    let missing = requested("/no/such/moqui/project", false, &own, false).err().unwrap();
    let java = requested(&root.display().to_string(), true, &own, false).err().unwrap();
    assert_eq!(project.to_string(), NOT_AVAILABLE);
    assert_eq!(missing.to_string(), NOT_AVAILABLE);
    assert_eq!(java.to_string(), NOT_AVAILABLE);
    assert!(!kept().contains(&root), "nothing of it was read");
    assert!(requested("", false, &own, false).unwrap().is_none());
    let own_runtime = std::fs::canonicalize(own.runtime_dir()).unwrap();
    assert!(requested(&own_runtime.display().to_string(), false, &own, false)
        .unwrap()
        .is_none());
    moqui_core::web::TEST_PRODUCTION.with(|production| production.set(None));
    clean(&root);
}

/// Another project on this host is read only for an admin (SEC-DEV-82): anyone else gets one answer whatever the path
/// holds, and nothing of it is read; the server's own runtime is answered from its rows.
#[test]
fn another_project_is_read_only_for_an_admin() {
    let root = mr_clone("not-admin");
    let ctx = ExecutionContextFactory::test_context();
    let own = Arc::clone(ctx.factory());
    let _entered = ctx.enter();
    let project = requested(&root.display().to_string(), false, &own, false)
        .err()
        .unwrap();
    let missing = requested("/no/such/moqui/project", false, &own, false).err().unwrap();
    assert_eq!(project.to_string(), ADMIN_ONLY);
    assert_eq!(missing.to_string(), ADMIN_ONLY);
    assert!(!kept().contains(&root), "nothing of it was read");
    let own_runtime = std::fs::canonicalize(own.runtime_dir()).unwrap();
    assert!(requested(&own_runtime.display().to_string(), false, &own, false)
        .unwrap()
        .is_none());
    clean(&root);
}

/// A project that does not boot again (a conf saved half-edited) still answers from the index read before, and boots
/// again once the conf is fixed.
#[test]
fn a_failed_boot_again_keeps_the_index_read_before() {
    let root = mr_clone("reboot");
    let project = super::super::detect(&root).unwrap();
    let dirs = project.model_dirs(|| None).unwrap();
    let first = open(project.clone(), dirs.clone(), false).unwrap();
    assert!(first.describe("entity:proj.ProjThing").is_some());
    // a user not in ADMIN (none is signed in here) drops nothing of it by a full rebuild (SEC-DEV-82)
    forget_requested(&root.display().to_string(), false);
    assert!(kept().contains(&root), "the index stays");
    let summary = first.summary();
    assert!(
        summary.files > 0 && summary.components.contains(&"proj-a".to_string()),
        "{summary:?}"
    );

    let conf = root.join("runtime/components/addon/proj-a/MoquiConf.xml");
    std::fs::write(&conf, "<moqui-conf><unclosed").unwrap();
    std::thread::sleep(RECHECK + Duration::from_millis(100));
    let kept = open(project.clone(), dirs.clone(), false).unwrap();
    assert!(Arc::ptr_eq(&first, &kept), "the index read before answers");
    assert!(kept.describe("entity:proj.ProjThing").is_some());

    std::fs::write(&conf, "<moqui-conf/>").unwrap();
    std::thread::sleep(RECHECK + Duration::from_millis(100));
    let again = open(project, dirs, false).unwrap();
    assert!(!Arc::ptr_eq(&first, &again), "booted again once the conf reads");
    assert!(again.describe("entity:proj.ProjThing").is_some());
    clean(&root);
}

/// An allowed project is read on a production instance too (the row is the admin's decision), into its own index, and
/// its stamp follows its files: the same files give the same stamp, a changed file a new one.
#[test]
fn an_allowed_project_is_read_anywhere_and_its_stamp_follows_its_files() {
    let root = mr_clone("allowed");
    let ctx = ExecutionContextFactory::test_context();
    let own = Arc::clone(ctx.factory());
    moqui_core::web::TEST_PRODUCTION.with(|production| production.set(Some(true)));
    let project = allowed(&root.display().to_string(), false, &own, false).unwrap();
    moqui_core::web::TEST_PRODUCTION.with(|production| production.set(None));
    assert!(project.describe("entity:proj.ProjThing").is_some());
    let first = project.stamp();
    assert!(
        first.files > 0 && first.hash.len() == 24 && first.built_at > 0,
        "{first:?}"
    );
    assert_eq!(project.stamp(), first);

    let entities = root.join("runtime/components/addon/proj-a/entity/ProjEntities.xml");
    std::fs::write(
        &entities,
        r#"<entities><entity entity-name="ProjOther" package="proj"><field name="otherId" type="id" is-pk="true"/></entity></entities>"#,
    )
    .unwrap();
    std::thread::sleep(RECHECK + Duration::from_millis(100));
    let again = allowed(&root.display().to_string(), false, &own, false).unwrap();
    assert!(again.describe("entity:proj.ProjOther").is_some());
    assert!(again.describe("entity:proj.ProjThing").is_none(), "a miss is a miss");
    let changed = again.stamp();
    assert_ne!(changed.hash, first.hash);
    assert_eq!(changed.files, first.files);

    for refused in [
        "relative/dir",
        "/no/such/moqui/project",
        &format!("{}/../x", root.display()),
    ] {
        assert!(allowed(refused, false, &own, false).is_err(), "{refused}");
    }
    clean(&root);
}

/// A project's directory is shown as a reader may know it wherever a path begins with it, also at the end of a text, and
/// the same letters in a URL, a location or a longer name stay, however short the directory is.
#[test]
fn a_projects_directories_are_shown_only_where_a_path_begins() {
    let places = super::Places::of(
        [
            ("/app", ""),
            ("/app/runtime", "runtime"),
            ("/app/runtime/components/shop", "component://shop"),
        ]
        .into_iter()
        .map(|(directory, shown)| (std::path::PathBuf::from(directory), shown.to_string())),
    );
    for (text, shown) in [
        ("/app", "."),
        ("/app/runtime", "runtime"),
        ("/app/runtime/components/shop", "component://shop"),
        (
            "/app/runtime/components/shop/entity/A.xml",
            "component://shop/entity/A.xml",
        ),
        (
            "/app/runtime/components/shop-extra/B.xml",
            "runtime/components/shop-extra/B.xml",
        ),
        (
            "not read: /app/pom.xml: no such file",
            "not read: pom.xml: no such file",
        ),
        (
            "in \"/app\", at:/app/a and (/app/b) file=/app/c",
            "in \".\", at:a and (b) file=c",
        ),
        ("<path>/app/a</path>,/app/b;/app/c", "<path>a</path>,b;c"),
        ("file:///app/d.xml is under /app.", "file://d.xml is under .."),
    ] {
        assert_eq!(places.shown_in(text).as_deref(), Some(shown), "{text}");
    }
    for text in [
        "https://example.com/app/x",
        "https://app/x",
        "component://shop/app/x.xml",
        "/apple/x",
        "/app.old/x",
        "/app-2",
        "/qapps/app/find",
        "",
    ] {
        assert_eq!(places.shown_in(text), None, "{text}");
    }
}

/// A project's data records are read with its entity model: a nested record is of its relationship's related entity by
/// the full name, also when the framework has an entity of the same short name (`Enumeration`).
#[test]
fn a_projects_nested_record_is_of_the_related_entity_by_its_full_name() {
    let root = mr_clone("records");
    let component = root.join("runtime/components/addon/proj-a");
    std::fs::write(
        component.join("entity/HolderEntities.xml"),
        r#"<entities>
    <entity entity-name="Holder" package="proj">
        <field name="holderId" type="id" is-pk="true"/>
        <relationship type="many" related="proj.other.Enumeration"><key-map field-name="holderId"/></relationship>
    </entity>
    <entity entity-name="Enumeration" package="proj.other">
        <field name="holderId" type="id" is-pk="true"/>
        <field name="itemSeqId" type="id" is-pk="true"/>
    </entity>
</entities>"#,
    )
    .unwrap();
    std::fs::create_dir_all(component.join("data")).unwrap();
    std::fs::write(
        component.join("data/HolderData.xml"),
        r#"<entity-facade-xml type="seed">
    <proj.Holder holderId="H1"><proj.other.Enumeration itemSeqId="01"/></proj.Holder>
</entity-facade-xml>"#,
    )
    .unwrap();
    let project = super::super::detect(&root).unwrap();
    let dirs = project.model_dirs(|| None).unwrap();
    let index = open(project, dirs, false).unwrap();
    assert!(index.describe("record:proj.Holder:H1").is_some());
    assert!(
        index.describe("record:proj.other.Enumeration:H1,01").is_some(),
        "{:?}",
        index
            .find("H1", &[], &[], 20)
            .iter()
            .map(|row| row.id.clone())
            .collect::<Vec<_>>()
    );
    clean(&root);
}

/// The files whose change boots the project again include the confs in the topology directories under `conf/`
/// (`conf/edge/MoquiEdgeConf.xml`), which `MOQUI_CONF` may name; a symbolic link to a directory (here a loop) is not
/// followed.
#[test]
fn a_topology_conf_is_in_the_structure() {
    let root = mr_clone("confdirs");
    std::fs::create_dir_all(root.join("runtime/conf/edge")).unwrap();
    std::fs::write(root.join("runtime/conf/MoquiDevConf.xml"), "<moqui-conf/>").unwrap();
    std::fs::write(root.join("runtime/conf/edge/MoquiEdgeConf.xml"), "<moqui-conf/>").unwrap();
    // a symbolic link to a directory (here a loop) is not followed
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("runtime/conf"), root.join("runtime/conf/edge/loop")).unwrap();
    let project = super::super::detect(&root).unwrap();
    let ctx = ExecutionContextFactory::test_context();
    let found = structure(&project, ctx.factory());
    assert!(
        found.contains_key(&project.runtime.join("conf/MoquiDevConf.xml")),
        "{found:?}"
    );
    assert!(
        found.contains_key(&project.runtime.join("conf/edge/MoquiEdgeConf.xml")),
        "{found:?}"
    );
    clean(&root);
}

/// A project's own `runtime/.env` sets its conf, and nothing of this process: not its settings, its default locale or its
/// time zone.
#[test]
fn a_projects_settings_stay_its_own() {
    let root = mr_clone("settings");
    std::fs::write(
        root.join("runtime/.env"),
        "PROJ_NOTE=theirs\nmoqui_conf__instance__default_locale=fr\nmoqui_conf__instance__default_time_zone=Asia/Tokyo\n",
    )
    .unwrap();
    let ours = || {
        (
            moqui_lib::env::get_prop_or_env("PROJ_NOTE"),
            moqui_core::l10n::server_locale(),
            moqui_core::l10n::server_time_zone_name(),
        )
    };
    let before = ours();
    let dirs = super::super::detect(&root).unwrap().model_dirs(|| None).unwrap();
    let factory = super::super::boot(&dirs).unwrap();
    let conf = moqui_lib::node::MNode::parse_text("moqui-conf", &factory.conf_text()).unwrap();
    let instance = conf.first_named("instance").unwrap();
    assert_eq!(instance.attribute("default-locale").as_deref(), Some("fr"));
    assert_eq!(ours(), before);
    clean(&root);
}

/// A component's files are the ones in it: a link to one of them is another, a link to a directory is not followed. An
/// address of another server is taken as it is written.
#[cfg(unix)]
#[test]
fn a_components_files_are_read_where_they_are() {
    let root = mr_clone("links");
    let component = root.join("runtime/components/addon/proj-a");
    let entities = component.join("entity");
    std::os::unix::fs::symlink(entities.join("ProjEntities.xml"), entities.join("Linked.xml")).unwrap();
    std::os::unix::fs::symlink(&component, entities.join("again")).unwrap();
    let files: Vec<String> = crate::index::directory_files("proj-a", &component)
        .into_iter()
        .map(|file| file.location)
        .collect();
    assert!(
        files.contains(&"component://proj-a/entity/Linked.xml".to_string()),
        "{files:?}"
    );
    assert!(
        files.contains(&"component://proj-a/entity/ProjEntities.xml".to_string()),
        "{files:?}"
    );
    assert!(!files.iter().any(|file| file.contains("/again/")), "{files:?}");
    let ctx = ExecutionContextFactory::test_context();
    assert!(crate::index::location_exists(
        ctx.factory(),
        "https://docs.example.com/guide.html"
    ));
    clean(&root);
}
