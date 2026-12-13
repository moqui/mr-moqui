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

use crate::reload::reload_paths;
use crate::ArtifactKind;
use moqui_core::context::{ComponentInfo, ExecutionContext, ExecutionContextFactory};

struct Bed {
    ctx: ExecutionContext,
    dir: PathBuf,
}

impl Drop for Bed {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Bed {
    fn factory(&self) -> &Arc<ExecutionContextFactory> {
        self.ctx.factory()
    }

    fn component(&self) -> PathBuf {
        self.dir.join("devtest")
    }

    fn write(&self, relative: &str, text: &str) -> PathBuf {
        let path = self.component().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }
}

/// A framework directory and one component, `devtest`, in a scratch directory.
fn bed(name: &str) -> Bed {
    let dir = std::env::temp_dir().join(format!("moqui-devtools-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("framework")).unwrap();
    std::fs::create_dir_all(dir.join("devtest")).unwrap();
    let component = ComponentInfo {
        name: "devtest".to_string(),
        version: String::new(),
        location: dir.join("devtest"),
        depends_on: Vec::new(),
        purposes: Vec::new(),
    };
    let ctx = ExecutionContextFactory::test_context_with_components(
        "",
        moqui_core::service::ServicePools::idle(),
        dir.join("framework"),
        vec![component],
    );
    Bed { ctx, dir }
}

fn services(body: &str) -> String {
    format!("<services>{body}</services>")
}

fn service(verb: &str, value: &str) -> String {
    format!(r#"<service verb="{verb}" noun="Thing"><actions><set field="from" value="{value}"/></actions></service>"#)
}

fn defined(name: &str) -> Option<String> {
    moqui_core::service::define::find(name).map(|def| def.actions.clone())
}

#[test]
fn a_changed_service_file_reloads_its_services_added_and_removed() {
    let bed = bed("services");
    let path = bed.write(
        "service/devtest/Things.xml",
        &services(&format!("{}{}", service("run", "first"), service("keep", "first"))),
    );
    let _entered = bed.ctx.enter();
    assert!(defined("devtest.Things.run#Thing").unwrap().contains("first"));
    bed.write(
        "service/devtest/Things.xml",
        &services(&format!("{}{}", service("keep", "second"), service("add", "second"))),
    );
    let report = reload_paths(bed.factory(), &[path]);
    assert_eq!(report.files.len(), 1, "{report:?}");
    let file = &report.files[0];
    assert_eq!(file.kind, ArtifactKind::Service);
    assert_eq!(file.component.as_deref(), Some("devtest"));
    assert_eq!(file.added, ["devtest.Things.add#Thing"], "{file:?}");
    assert_eq!(file.removed, ["devtest.Things.run#Thing"], "{file:?}");
    assert!(file.problems.is_empty(), "{file:?}");
    assert!(
        file.summary.starts_with("service file reloaded: 2 services"),
        "{}",
        file.summary
    );
    assert!(defined("devtest.Things.run#Thing").is_none());
    assert!(defined("devtest.Things.keep#Thing").unwrap().contains("second"));
    assert!(defined("devtest.Things.add#Thing").is_some());
    assert_eq!(crate::recent_reports(bed.factory()).len(), 1);
}

#[test]
fn a_service_file_that_does_not_parse_keeps_the_services_loaded_before() {
    let bed = bed("broken");
    let path = bed.write("service/devtest/Broken.xml", &services(&service("run", "good")));
    let _entered = bed.ctx.enter();
    assert!(defined("devtest.Broken.run#Thing").unwrap().contains("good"));
    bed.write(
        "service/devtest/Broken.xml",
        "<services><service verb=\"run\" noun=\"Thing\">",
    );
    let report = reload_paths(bed.factory(), &[path]);
    let file = &report.files[0];
    assert_eq!(file.problems.len(), 1, "{file:?}");
    assert_eq!(file.problems[0].rule, "reload.service");
    assert!(file.summary.contains("does not parse"), "{}", file.summary);
    assert!(defined("devtest.Broken.run#Thing").unwrap().contains("good"));
}

#[test]
fn a_changed_seca_file_rebuilds_the_rule_set() {
    let bed = bed("seca");
    let rule = |id: &str| {
        format!(
            r#"<seca id="{id}" service="devtest.Things.run#Thing" when="post-service"><actions><log message="x"/></actions></seca>"#
        )
    };
    bed.write("service/devtest/Things.xml", &services(&service("run", "first")));
    let path = bed.write("service/Things.secas.xml", &format!("<secas>{}</secas>", rule("one")));
    let _entered = bed.ctx.enter();
    let before = moqui_core::service::reload_eca_rules(bed.factory()).seca;
    bed.write(
        "service/Things.secas.xml",
        &format!("<secas>{}{}</secas>", rule("one"), rule("two")),
    );
    let report = reload_paths(bed.factory(), &[path]);
    let file = &report.files[0];
    assert_eq!(file.kind, ArtifactKind::Seca);
    assert_eq!(before, 1);
    assert!(file.summary.contains("2 SECA"), "{}", file.summary);
}

#[test]
fn a_seca_rule_on_a_service_added_since_runs_after_the_service_file_reloads() {
    let bed = bed("seca-new-service");
    let rule = r#"<seca id="onNew" service="devtest.Things.add#Thing" when="post-service"><actions><script>ec.message.addMessage("onNew ran")</script></actions></seca>"#;
    let path = bed.write("service/devtest/Things.xml", &services(&service("run", "first")));
    bed.write("service/Things.secas.xml", &format!("<secas>{rule}</secas>"));
    let _entered = bed.ctx.enter();
    moqui_core::service::reload_eca_rules(bed.factory());
    // the rule names a service not defined yet: left out
    assert!(moqui_core::service::info::seca_rule_texts("devtest.Things.add#Thing").is_empty());
    bed.write(
        "service/devtest/Things.xml",
        &services(&format!(
            "{}{}",
            service("run", "first"),
            service("add", "first").replace("<service ", r#"<service authenticate="false" "#)
        )),
    );
    let report = reload_paths(bed.factory(), &[path]);
    assert_eq!(report.files[0].added, ["devtest.Things.add#Thing"], "{report:?}");
    assert_eq!(
        moqui_core::service::info::seca_rule_texts("devtest.Things.add#Thing").len(),
        1
    );
    // the rule was kept as read and checked again (HL-015): it runs on a call of the new service
    bed.factory().set_entity(moqui_core::testing::open());
    moqui_core::service::sync("devtest.Things.add#Thing", &std::collections::BTreeMap::new()).unwrap();
    assert!(
        bed.ctx
            .message()
            .messages()
            .iter()
            .any(|message| message == "onNew ran"),
        "{:?}",
        bed.ctx.message().messages()
    );
}

#[test]
fn a_screen_extend_that_does_not_parse_leaves_its_screen_rendering() {
    let bed = bed("extend-broken");
    bed.write(
        "screen/Base.xml",
        r#"<screen><widgets><container id="Main"><label text="base"/></container></widgets></screen>"#,
    );
    bed.write(
        "screen-extend/devtest/screen/Base.xml",
        "<screen-extend><widgets-extend name=\"Main\">",
    );
    let _entered = bed.ctx.enter();
    let facade = moqui_core::screen::ScreenFacade::of(bed.factory());
    let def = facade.screen_def(bed.factory(), "component://devtest/screen/Base.xml");
    assert!(def.is_ok(), "{:?}", def.err());
}

#[test]
fn files_are_classified_by_their_place_and_kinds_that_do_not_reload_say_why() {
    let bed = bed("kinds");
    let paths: Vec<PathBuf> = [
        "entity/DevEntities.xml",
        "entity/Dev.eecas.xml",
        "service/devtest/Dev.rest.xml",
        "screen/Dev/Page.xml",
        "screen/Dev/Page.qvue",
        "screen-extend/example/screen/Gallery/Page.xml",
        "data/DevSeedData.xml",
        "component.xml",
        "src/lib.rs",
        "skill/dev.md",
        "README.md",
        "hemp/story/FulfilOrder.xml",
        "hemp/actors.xml",
        "hemp/board/Session.excalidraw",
        "hemp/outline/Pack.excalidraw",
        "hemp/supporting/Slip.js",
        "hemp/outline/Pack/sketch.png",
        "hemp/story/Old/Nested.xml",
    ]
    .iter()
    .map(|relative| bed.write(relative, "<x/>"))
    .collect();
    let _entered = bed.ctx.enter();
    let report = reload_paths(bed.factory(), &paths);
    let kind_of = |name: &str| {
        report
            .files
            .iter()
            .find(|file| Path::new(&file.path).ends_with(name))
            .map(|file| file.kind)
    };
    assert_eq!(kind_of("entity/DevEntities.xml"), Some(ArtifactKind::Entity));
    assert_eq!(kind_of("entity/Dev.eecas.xml"), Some(ArtifactKind::Eeca));
    assert_eq!(kind_of("service/devtest/Dev.rest.xml"), Some(ArtifactKind::Rest));
    assert_eq!(kind_of("screen/Dev/Page.xml"), Some(ArtifactKind::Screen));
    assert_eq!(kind_of("screen/Dev/Page.qvue"), Some(ArtifactKind::ScreenText));
    assert_eq!(
        kind_of("screen-extend/example/screen/Gallery/Page.xml"),
        Some(ArtifactKind::ScreenExtend)
    );
    assert_eq!(kind_of("data/DevSeedData.xml"), Some(ArtifactKind::Data));
    assert_eq!(kind_of("component.xml"), Some(ArtifactKind::Conf));
    assert_eq!(kind_of("src/lib.rs"), Some(ArtifactKind::Rust));
    assert_eq!(kind_of("skill/dev.md"), Some(ArtifactKind::Skill));
    // A file of no known kind is left out.
    assert_eq!(kind_of("README.md"), None);
    // A HEMP set's XML files and boards are reported, so the index reads them again on a save; its supporting documents
    // and images are not, though a `.js` elsewhere is a script.
    assert_eq!(kind_of("hemp/story/FulfilOrder.xml"), Some(ArtifactKind::Hemp));
    assert_eq!(kind_of("hemp/actors.xml"), Some(ArtifactKind::Hemp));
    assert_eq!(kind_of("hemp/board/Session.excalidraw"), Some(ArtifactKind::Board));
    assert_eq!(kind_of("hemp/outline/Pack.excalidraw"), Some(ArtifactKind::Board));
    assert_eq!(kind_of("hemp/supporting/Slip.js"), None);
    assert_eq!(kind_of("hemp/outline/Pack/sketch.png"), None);
    assert_eq!(kind_of("hemp/story/Old/Nested.xml"), None);
    // Kinds are reloaded in dependency order: the conf and Rust first, then entities, services, rules, screens.
    let orders: Vec<ArtifactKind> = report.files.iter().map(|file| file.kind).collect();
    let entity = orders.iter().position(|kind| *kind == ArtifactKind::Entity).unwrap();
    let screen = orders.iter().position(|kind| *kind == ArtifactKind::Screen).unwrap();
    assert!(entity < screen, "{orders:?}");
    assert!(report.restart && report.rebuild);
    let entity_file = report
        .files
        .iter()
        .find(|file| file.kind == ArtifactKind::Entity)
        .unwrap();
    assert!(entity_file.restart && entity_file.summary.contains("restart"));
    // A path outside every component is not reported.
    let outside = reload_paths(bed.factory(), &[bed.dir.join("elsewhere.xml")]);
    assert!(outside.files.is_empty());
}

#[cfg(feature = "watch")]
#[test]
fn the_watcher_reloads_a_service_file_changed_on_disk() {
    let bed = bed("watch");
    bed.write("service/devtest/Watched.xml", &services(&service("run", "first")));
    {
        let _entered = bed.ctx.enter();
        assert!(defined("devtest.Watched.run#Thing").unwrap().contains("first"));
    }
    assert!(crate::watch::watch(
        bed.factory(),
        std::time::Duration::from_millis(100)
    ));
    // An editor's write to a temporary file and rename over the original.
    let temp = bed.write("service/devtest/.Watched.xml.swp", &services(&service("run", "second")));
    std::fs::rename(&temp, bed.component().join("service/devtest/Watched.xml")).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let reports = crate::recent_reports(bed.factory());
        if let Some(report) = reports.first() {
            assert_eq!(report.files.len(), 1, "{report:?}");
            assert_eq!(report.files[0].kind, ArtifactKind::Service);
            break;
        }
        assert!(std::time::Instant::now() < deadline, "no reload within 10 s");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let _entered = bed.ctx.enter();
    assert!(defined("devtest.Watched.run#Thing").unwrap().contains("second"));
}

/// Each rule a check quotes is in its skill section word for word (plans/archive/design-dev-aide.md 13.1), so a person and a
/// model read the same rule.
#[test]
fn each_check_rule_is_in_its_skill_section() {
    let skill = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime/components/base/framework/skill/moqui-coding-agent.md"
    ))
    .unwrap();
    for (rule, section, sentence) in crate::check::RULES {
        let start = skill
            .find(&format!("\n## {section}\n"))
            .unwrap_or_else(|| panic!("{rule}: no section {section}"));
        let body = &skill[start + 1..];
        let body = &body[..body[3..].find("\n## ").map_or(body.len(), |end| end + 3)];
        assert!(
            body.contains(sentence),
            "{rule}: \"{sentence}\" is not in section {section}"
        );
    }
}

/// The Rust services register at the `moqui_devkit::` locations the service files name, and at no other.
#[test]
fn the_services_register_at_the_locations_the_service_file_names() {
    let mut map = std::collections::BTreeMap::new();
    crate::service::register(&mut map).unwrap();
    let registered: Vec<&str> = map.keys().copied().collect();
    let dir = moqui_core::context::framework_dir().join("service/org/moqui");
    let text: String = ["dev/DevToolsServices.xml", "dev/ComponentServices.xml"]
        .iter()
        .map(|name| std::fs::read_to_string(dir.join(name)).unwrap())
        .collect();
    let mut named: Vec<String> = text
        .split("location=\"")
        .skip(1)
        .filter_map(|rest| rest.split_once('"').map(|(location, _)| location.to_string()))
        .filter(|location| location.starts_with("moqui_devkit::"))
        .collect();
    named.sort_unstable();
    named.dedup();
    assert_eq!(registered, named);
}

/// plans/archive/High-Level-Review.md HL-015, opt-in: the phases of a service reload of one changed file as the loaded files
/// grow: the reload's own parse check, path collection, reading and parsing, resolution, the screens dropped for the
/// services resolved again and the artifact index update, with the files read and services resolved. Run:
/// `cargo test -p moqui-devkit --lib service_reload_phases -- --ignored --nocapture`.
#[test]
#[ignore = "measurement; run with --ignored --nocapture"]
fn service_reload_phases_as_loaded_files_grow() {
    let ms = |duration: std::time::Duration| duration.as_secs_f64() * 1000.0;
    println!(
        "files | read resolved | check(ms) collect(ms) load(ms) resolve(ms) screen-forget(ms) index(ms) | whole reload(ms)"
    );
    for count in [100_usize, 400, 1600] {
        let bed = bed(&format!("reload-phases-{count}"));
        let _entered = bed.ctx.enter();
        let _authz = bed.ctx.disable_authz();
        let body = |index: usize, value: &str| {
            let mut text = String::new();
            for verb in ["create", "update", "delete", "get", "find"] {
                text.push_str(&format!(
                    r#"<service verb="{verb}" noun="Thing{index}"><in-parameters><parameter name="id" required="true"/></in-parameters><actions><set field="from" value="{value}"/></actions></service>"#
                ));
            }
            services(&text)
        };
        let paths: Vec<PathBuf> = (0..count)
            .map(|index| bed.write(&format!("service/devtest/F{index:04}.xml"), &body(index, "first")))
            .collect();
        assert!(moqui_core::service::lint(&paths).unwrap().is_empty());
        let changed = bed.write("service/devtest/F0000.xml", &body(0, "second"));
        let started = std::time::Instant::now();
        let root = moqui_lib::node::MNode::parse_file(&changed).unwrap();
        let check = started.elapsed();
        // As the reload does: the checked root is not read again.
        let reload = moqui_core::service::reload_parsed_definitions(
            std::slice::from_ref(&changed),
            vec![(changed.clone(), root)],
        )
        .unwrap();
        assert_eq!(reload.defined, 5);
        assert_eq!(reload.phases.files, 1, "only the changed file is read");
        assert_eq!(reload.phases.resolved, 5, "only its services resolve again");
        let started = std::time::Instant::now();
        moqui_core::screen::ScreenFacade::of(bed.factory()).forget_services(&reload.resolved);
        let screen_forget = started.elapsed();
        bed.factory().set_entity(moqui_core::testing::open());
        let started = std::time::Instant::now();
        let index = crate::index::update_files(bed.factory(), std::slice::from_ref(&changed));
        let index_ms = index.map(|_| ms(started.elapsed()));
        bed.write("service/devtest/F0000.xml", &body(0, "third"));
        let whole = reload_paths(bed.factory(), std::slice::from_ref(&changed));
        assert!(whole.problems().next().is_none(), "{:?}", whole.summary());
        let phases = &reload.phases;
        println!(
            "{count:>5} | {:>4} {:>8} | {:>9.2} {:>11.2} {:>8.2} {:>11.2} {:>17.3} {:>9} | {:>16}",
            phases.files,
            phases.resolved,
            ms(check),
            ms(phases.collect),
            ms(phases.load),
            ms(phases.resolve),
            ms(screen_forget),
            index_ms.map_or_else(|err| format!("({err})"), |ms| format!("{ms:.2}")),
            whole.millis,
        );
    }
}

/// A repository's `ci.xml` is checked by its schema (`mr-git-ci.xsd`, F19): a typo in an attribute or an element is a
/// warning, a missing required attribute too, and a good file has no problem; its `service` containers are not
/// service references.
#[test]
fn a_ci_file_is_checked_by_its_schema() {
    let bed = bed("ci-check");
    let good = r#"<ci>
    <pipeline name="test" on="push merge-request">
        <job name="unit" image="rust:1">
            <service name="db" image="postgres:16"/>
            <step name="test" run="cargo test"/>
        </job>
    </pipeline>
</ci>"#;
    // the framework's XSDs, as a runtime has them
    let xsd = bed.dir.join("framework/xsd");
    std::fs::create_dir_all(&xsd).unwrap();
    for entry in std::fs::read_dir(moqui_core::context::framework_dir().join("xsd")).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), xsd.join(entry.file_name())).unwrap();
    }
    let path = bed.write("ci.xml", good);
    let problems = crate::check::check_text(bed.factory(), &path, good);
    assert!(problems.is_empty(), "{problems:?}");
    let bad = good
        .replace(r#"image="rust:1""#, r#"imag="rust:1""#)
        .replace("<step ", "<stpe ");
    let problems = crate::check::check_text(bed.factory(), &path, &bad);
    let rules: Vec<&str> = problems.iter().map(|problem| problem.rule.as_str()).collect();
    assert!(rules.contains(&"schema.unknown-attribute"), "{problems:?}");
    assert!(rules.contains(&"schema.missing-attribute"), "{problems:?}");
    assert!(rules.contains(&"schema.unknown-element"), "{problems:?}");
}
