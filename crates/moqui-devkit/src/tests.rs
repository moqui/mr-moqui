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
    let text: String = [
        "dev/DevToolsServices.xml",
        "dev/ComponentServices.xml",
        "hemp/StoryServices.xml",
    ]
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

/// The tools a screen defines for agents: each rule of `agent_tool_check`, on the text as it is being written, and the
/// budget of a screen with its extensions.
#[test]
fn a_screens_agent_tools_are_checked() {
    let bed = bed("agent-tools");
    let _entered = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    bed.write(
        "service/devtest/Acts.xml",
        &services(
            r#"<service verb="draw" noun="Board"><in-parameters><parameter name="wikiPageId"/></in-parameters><actions/></service>
               <service verb="tidy" noun="Board"><actions><service-call name="devtest.Acts.do#Tidy"/></actions></service>
               <service verb="do" noun="Tidy"><actions><script>ec.service.sync().name('devtest.Acts.send', 'Note').call()</script></actions></service>
               <service verb="send" noun="Note"><actions/></service>"#,
        ),
    );
    let tool = |name: &str, rest: &str, body: &str| format!(r#"<agent-tool name="{name}" {rest}>{body}</agent-tool>"#);
    let actions = "<actions><script>return 1</script></actions>";
    let parameters = r#"<in-parameters><parameter name="wikiPageId"/></in-parameters>"#;
    let on_page = |body: &str| {
        let document = r#"document="wikiPageId" readers="devtest.Acts.draw#Board""#;
        tool("t", document, &format!("{parameters}{body}"))
    };
    bed.write(
        "screen/Shared.xml",
        &format!(
            "<screen>{}{}<widgets/></screen>",
            tool("shared_tool", "", actions),
            tool(
                "shared_document",
                r#"document="wikiPageId" readers="devtest.Acts.draw#Board""#,
                &format!("{parameters}{actions}")
            )
        ),
    );
    bed.write(
        "service/Board.js",
        "({ draw: (c) => c, tell: () => ec.service.sync().name('devtest.Acts.send#Note').call() })",
    );
    let path = bed.write("screen/Board.xml", "<screen><widgets/></screen>");
    let rules = |tools: &str| {
        let text = format!("<screen>{tools}<widgets/></screen>");
        crate::check::check_text(bed.factory(), &path, &text)
            .into_iter()
            .filter(|problem| !problem.rule.starts_with("schema."))
            .map(|problem| (problem.rule, problem.message))
            .collect::<Vec<_>>()
    };
    let include = |name: &str, screen: &str| {
        format!(r#"<agent-tool-include name="{name}" location="component://devtest/screen/{screen}.xml"/>"#)
    };
    for good in [
        format!("<agent-skill>Read it.</agent-skill>{}", on_page(actions)),
        // a key of a Map is no record
        on_page("<actions><script>const m = new Map(); m.delete('a'); return m</script></actions>"),
        tool(
            "t",
            r#"document="wikiPageId" readers="devtest.Acts.draw#Board""#,
            r#"<service-call name="devtest.Acts.draw#Board"/>"#,
        ),
        tool(
            "t",
            r#"document="wikiPageId" readers="devtest.Acts.draw#Board""#,
            &format!("{parameters}<take-back><script>return inverse.ids</script></take-back>{actions}"),
        ),
        include("shared_tool", "Shared"),
        include("shared_document", "Shared"),
        // what asks each time may delete and send
        tool("t", "", r#"<service-call name="devtest.Acts.tidy#Board"/>"#),
    ] {
        assert_eq!(rules(&good), vec![], "{good}");
    }
    for (bad, rule, part) in [
        (tool("a b", "", actions), "agent-tool.definition", "a name has letters"),
        (
            tool("t", "", ""),
            "agent-tool.definition",
            "neither actions nor a service-call",
        ),
        (
            tool("t", "", actions) + &tool("t", "", actions),
            "agent-tool.definition",
            "another tool is named t",
        ),
        (
            format!(
                r#"<transition name="t"><default-response type="none"/></transition>{}"#,
                tool("t", "", actions)
            ),
            "agent-tool.definition",
            "a transition is named t too",
        ),
        (include("missing", "Shared"), "agent-tool.include", "no such tool"),
        (include("shared_tool", "None"), "agent-tool.include", "shared_tool"),
        (
            tool("t", r#"document="roomId" readers="devtest.Acts.draw#Board""#, &format!("{parameters}{actions}")),
            "agent-tool.document",
            "roomId is not one of its parameters",
        ),
        (
            tool(
                "t",
                r#"document="wikiPageId" authz-action="view""#,
                &format!("{parameters}{actions}"),
            ),
            "agent-tool.document",
            "only reads",
        ),
        (
            tool("t", r#"readers="devtest.Acts.draw#Board""#, actions),
            "agent-tool.definition",
            "readers is for a document",
        ),
        (
            tool("t", r#"authz-action="view""#, &format!("<take-back/>{actions}")),
            "agent-tool.definition",
            "has nothing to take back",
        ),
        (
            on_page("<take-back><script>value.delete()</script></take-back><actions/>"),
            "agent-tool.document",
            "it deletes",
        ),
        (
            tool("t", r#"document="wikiPageId""#, &format!("{parameters}{actions}")),
            "agent-tool.document",
            "has no readers",
        ),
        (
            tool(
                "t",
                r#"document="wikiPageId" readers="devtest.Acts.draw#Board" authz-action="delete""#,
                &format!("{parameters}{actions}"),
            ),
            "agent-tool.document",
            "asks each time",
        ),
        (
            on_page("<actions><script>value.delete()</script></actions>"),
            "agent-tool.document",
            "it deletes",
        ),
        (
            on_page(r#"<actions><service-call name="delete#moqui.basic.Enumeration"/></actions>"#),
            "agent-tool.document",
            "delete#moqui.basic.Enumeration",
        ),
        (
            on_page(r#"<service-call name="devtest.Acts.tidy#Board"/>"#),
            "agent-tool.document",
            "which calls devtest.Acts.send#Note",
        ),
        (
            format!(r#"<always-actions><set field="wikiPageId" value="P1"/></always-actions>{}"#, on_page(actions)),
            "agent-tool.document",
            "set by the screen",
        ),
        (
            format!(r#"<parameter name="wikiPageId" from="x"/>{}"#, on_page(actions)),
            "agent-tool.document",
            "set by the screen",
        ),
        (
            on_page("<actions><script>return ec.resource.script('component://devtest/service/Board.js').draw(context)</script></actions>"),
            "agent-tool.document",
            "where it calls devtest.Acts.send#Note",
        ),
        (
            format!(
                r#"<always-actions><set field="wikiPageId" value="P1"/></always-actions>{}"#,
                include("shared_document", "Shared")
            ),
            "agent-tool.document",
            "agent-tool-include shared_document: its document wikiPageId is set by the screen",
        ),
        (tool("formSaveFind", "", actions), "agent-tool.definition", "a transition is named formSaveFind"),
        (
            on_page("<preview><script>return (</script></preview><actions/>"),
            "expression",
            "return (",
        ),
        (
            (0..9).map(|at| tool(&format!("t{at}"), "", actions)).collect(),
            "agent-tool.budget",
            "9 agent tools",
        ),
        (
            format!("<agent-skill>{}</agent-skill>", "word ".repeat(801)),
            "agent-tool.budget",
            "characters",
        ),
    ] {
        let found = rules(&bad);
        assert!(
            found
                .iter()
                .any(|(name, message)| name == rule && message.contains(part)),
            "{rule} {part}: {found:?}"
        );
    }

    // the schema knows a tool's own parameters, which are a service's and not the screen's of that element name
    let text = r#"<screen><parameter name="wikiPageId" from="x"/><agent-skill skill="s">Read it.</agent-skill>
        <agent-tool name="t" title="T" authz-action="update" document="wikiPageId"><description>Draws.</description>
        <in-parameters><parameter name="wikiPageId" required="true"/><parameter name="items" type="List"><description>Shapes.</description>
        <parameter name="item" type="Map"/></parameter><parameter name="n" type="Integer" default-value="1"><number-range min="1"/></parameter></in-parameters>
        <preview><script>return 1</script></preview><actions><script>return 1</script></actions></agent-tool>
        <agent-tool-include name="a" location="component://a/screen/B.xml"/><widgets><label text="b"/></widgets></screen>"#;
    let xsd = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/xsd");
    let schema = |text: &str| {
        let root = moqui_lib::node::MNode::parse_text("Board.xml", text).unwrap();
        crate::check::schema_problems(&xsd, &root, "Board.xml", text)
            .into_iter()
            .map(|problem| problem.message)
            .collect::<Vec<_>>()
    };
    assert_eq!(schema(text), Vec::<String>::new());
    assert_eq!(schema(&text.replace("title=", "titel=")).len(), 1);

    // an extension's tool named as a transition of the screen it extends
    bed.write(
        "screen/Based.xml",
        r#"<screen><transition name="save"><default-response type="none"/></transition><widgets/></screen>"#,
    );
    let clash = format!("<screen-extend>{}</screen-extend>", tool("save", "", actions));
    let clash_path = bed.write("screen-extend/devtest/screen/Based.xml", &clash);
    let found = crate::check::check_text(bed.factory(), &clash_path, &clash);
    assert!(
        found.len() == 1 && found[0].message.contains("a transition is named save"),
        "{found:?}"
    );

    // five tools of the screen and five of an extension are each within it, and ten on the page are not
    let tools = |prefix: &str| {
        (0..5)
            .map(|at| tool(&format!("{prefix}{at}"), "", actions))
            .collect::<String>()
    };
    bed.write(
        "screen/Board.xml",
        &format!("<screen>{}<widgets/></screen>", tools("a")),
    );
    let extend = format!("<screen-extend>{}</screen-extend>", tools("b"));
    let extend_path = bed.write("screen-extend/devtest/screen/Board.xml", &extend);
    assert_eq!(crate::check::check_text(bed.factory(), &extend_path, &extend).len(), 0);
    let merged = crate::check::check_extensions(bed.factory());
    assert!(
        merged
            .iter()
            .any(|problem| problem.rule == "agent-tool.budget" && problem.message.contains("10 agent tools")),
        "{merged:?}"
    );
}

/// The agent tools of the framework's own components read, keep to their documents and fit their budget, with the
/// extensions of each other. An add-on's are checked with `moqui check` (`--extensions` for the merged screens).
#[test]
fn the_base_components_agent_tools_are_sound() {
    let sets = moqui_core::context::framework_dir()
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .to_path_buf();
    let mut components = Vec::new();
    for set in ["base", "dev"] {
        for entry in std::fs::read_dir(sets.join(set)).unwrap().flatten() {
            let location = entry.path();
            if location.join("component.xml").is_file() {
                components.push(ComponentInfo {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    version: String::new(),
                    location,
                    depends_on: Vec::new(),
                    purposes: Vec::new(),
                });
            }
        }
    }
    assert!(components.len() > 4, "{}", sets.display());
    let mut files = Vec::new();
    let mut dirs: Vec<PathBuf> = components
        .iter()
        .flat_map(|component| ["screen", "screen-extend"].map(|dir| component.location.join(dir)))
        .collect();
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|extension| extension == "xml") {
                let text = std::fs::read_to_string(&path).unwrap();
                if text.contains("<agent-") {
                    files.push((path, text));
                }
            }
        }
    }
    if files.is_empty() {
        return;
    }
    let ctx = ExecutionContextFactory::test_context_with_components(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
        components.clone(),
    );
    let _entered = ctx.enter();
    let facade = moqui_core::testing::open();
    ctx.factory().set_entity(facade);
    let mut wrong = Vec::new();
    for (path, text) in &files {
        wrong.extend(
            crate::check::check_text(ctx.factory(), path, text)
                .into_iter()
                .filter(|problem| problem.rule.starts_with("agent-tool.") && problem.severity == crate::Severity::Error)
                .map(|problem| format!("{}:{} {}", problem.path, problem.line, problem.message)),
        );
        // with every extension merged
        let Some((component, screen)) = components.iter().find_map(|component| {
            let rest = path.strip_prefix(component.location.join("screen")).ok()?;
            Some((&component.name, rest.to_string_lossy().replace('\\', "/")))
        }) else {
            continue;
        };
        let location = format!("component://{component}/screen/{screen}");
        let def = moqui_core::screen::ScreenFacade::of(ctx.factory())
            .screen_def(ctx.factory(), &location)
            .unwrap();
        wrong.extend(def.agent_tool_errors.iter().map(|error| format!("{location}: {error}")));
        wrong.extend(crate::agent_tool_check::screen_over_budget(&def).map(|why| format!("{location}: {why}")));
    }
    assert_eq!(wrong, Vec::<String>::new());
}
