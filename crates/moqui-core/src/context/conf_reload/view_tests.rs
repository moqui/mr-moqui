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

use std::path::PathBuf;

use super::*;
use crate::context::conf::{conf_files_of, merge_files};
use crate::context::tests::TempRuntime;

const DEFAULT: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<moqui-conf>
    <!-- The purpose of the instance:
        production, dev or test. -->
    <instance purpose="production"/>
    <webapp-list>
        <webapp name="webroot" http-port="8080">
            <session-config timeout="60"/><!-- minutes -->
        </webapp>
    </webapp-list>
    <smtp-server enabled="false" password="hunter2"/>
</moqui-conf>
"#;

const COMPONENT: &str = r#"<moqui-conf>
    <webapp-list>
        <webapp name="webroot">
            <session-config timeout="90"/>
        </webapp>
    </webapp-list>
</moqui-conf>
"#;

const RUNTIME: &str = r#"<moqui-conf>
    <instance purpose="dev"/>
    <webapp-list>
        <webapp name="webroot" http-port="9090"/>
    </webapp-list>
</moqui-conf>
"#;

struct Files {
    /// Kept until the test ends: dropping it removes the files.
    _runtime: TempRuntime,
    files: Vec<ConfFile>,
}

fn files() -> Files {
    let runtime = TempRuntime::new("conf-view");
    let framework = runtime.path().join("framework");
    let component = runtime.path().join("components/addon/app");
    std::fs::create_dir_all(framework.join("conf")).unwrap();
    std::fs::create_dir_all(&component).unwrap();
    std::fs::write(framework.join("conf/MoquiDefaultConf.xml"), DEFAULT).unwrap();
    std::fs::write(component.join("MoquiConf.xml"), COMPONENT).unwrap();
    std::fs::write(runtime.path().join("conf/MoquiDevConf.xml"), RUNTIME).unwrap();
    let components: Vec<(String, PathBuf)> = vec![("app".to_string(), component)];
    let files = conf_files_of(&framework, runtime.path(), &components, false).unwrap();
    Files {
        _runtime: runtime,
        files,
    }
}

fn child<'a>(node: &'a ViewNode, name: &str, key: Option<&str>) -> &'a ViewNode {
    node.children
        .iter()
        .find(|child| child.name == name && child.key.as_deref() == key)
        .unwrap_or_else(|| panic!("no {name} {key:?} under {}", node.name))
}

fn attr<'a>(node: &'a ViewNode, name: &str) -> &'a ViewAttr {
    node.attrs
        .iter()
        .find(|attr| attr.name == name)
        .unwrap_or_else(|| panic!("no attribute {name} on {}", node.name))
}

#[test]
fn the_view_has_each_values_file_class_and_default_comments() {
    let held = files();
    let files = &held.files;
    let roles: Vec<&str> = file_infos(files).iter().map(|info| info.role).collect();
    assert_eq!(roles, ["default", "component", "runtime"]);
    assert!(!file_infos(files)[0].editable);
    assert!(file_infos(files)[2].editable);

    let merged = with_merge_sources(|| merge_files(files, None)).unwrap();
    let view = build_view(files, &merged, None, &[]);

    let purpose = child(&view.root, "instance", None);
    assert_eq!(purpose.path, "instance");
    assert_eq!(
        purpose.comments,
        ["The purpose of the instance:\nproduction, dev or test."]
    );
    assert_eq!(purpose.sources, [At { file: 0, line: 5 }, At { file: 2, line: 2 }]);
    assert_eq!(attr(purpose, "purpose").value, "dev");
    assert_eq!(attr(purpose, "purpose").source, Some(At { file: 2, line: 2 }));

    let webapp = child(child(&view.root, "webapp-list", None), "webapp", Some("webroot"));
    assert_eq!(webapp.path, "webapp-list/webapp[webroot]");
    assert_eq!(webapp.class, "live");
    assert_eq!(
        webapp.sources,
        [
            At { file: 0, line: 7 },
            At { file: 1, line: 3 },
            At { file: 2, line: 4 }
        ]
    );
    let port = attr(webapp, "http-port");
    assert_eq!(port.value, "9090");
    assert_eq!(port.class, Some("restart"));
    assert_eq!(port.source, Some(At { file: 2, line: 4 }));
    // the component's session-config merged into the default's, which keeps its comment on the same line
    let session = child(webapp, "session-config", None);
    assert_eq!(session.class, "live");
    assert_eq!(session.sources, [At { file: 0, line: 8 }, At { file: 1, line: 4 }]);
    assert_eq!(session.comments, ["minutes"]);
    assert_eq!(attr(session, "timeout").value, "90");
    assert_eq!(attr(session, "timeout").class, None);

    // a secret is masked, by the attribute's name
    let smtp = child(&view.root, "smtp-server", None);
    assert_eq!(attr(smtp, "password").value, MASKED);
    assert_eq!(attr(smtp, "enabled").value, "false");
    // the SMTP listener applies its settings while the server runs (plans/archive/Runtime-Config.md RC8): no restart reason
    assert_eq!(smtp.class, "apply");
    assert!(smtp.reason.is_none());
}

#[test]
fn the_lines_of_one_file_have_classes_and_follow_an_edited_text() {
    let held = files();
    let files = &held.files;
    let merged = with_merge_sources(|| merge_files(files, None)).unwrap();
    let lines = file_lines(files, 2, &merged);
    let found: Vec<(u32, &str, &str)> = lines
        .iter()
        .map(|line| (line.line, line.path.as_str(), line.class))
        .collect();
    assert_eq!(
        found,
        [
            (2, "instance", "restart"),
            (3, "webapp-list", "restart"),
            (4, "webapp-list/webapp[webroot]", "live"),
        ]
    );
    let webapp = &lines[2];
    assert!(webapp
        .attrs
        .iter()
        .any(|(name, class, _)| name == "http-port" && *class == "restart"));
    // the default conf's comment of the element a line merges into
    assert_eq!(
        lines[0].comments,
        ["The purpose of the instance:\nproduction, dev or test."]
    );

    // an edited text in place of the runtime conf: two lines down, a new session timeout
    let edited = RUNTIME.replace("<webapp-list>", "\n\n<webapp-list>").replace(
        r#"<webapp name="webroot" http-port="9090"/>"#,
        r#"<webapp name="webroot" http-port="9090"><session-config timeout="30"/></webapp>"#,
    );
    let runtime_path = files[2].path.clone();
    let merged = with_merge_sources(|| merge_files(files, Some((&runtime_path, &edited)))).unwrap();
    let lines = file_lines(files, 2, &merged);
    assert_eq!(lines.last().map(|line| line.line), Some(6));
    let view = build_view(files, &merged, None, &[]);
    let webapp = child(child(&view.root, "webapp-list", None), "webapp", Some("webroot"));
    assert_eq!(attr(child(webapp, "session-config", None), "timeout").value, "30");
}

#[test]
fn a_text_that_is_not_a_conf_file_is_a_problem() {
    let broken = text_problems("x.xml", "<moqui-conf>\n  <webapp-list>\n</moqui-conf>");
    assert_eq!(broken.len(), 1);
    assert_eq!(broken[0].severity, "error");
    assert!(broken[0].line > 1, "{broken:?}");
    let other = text_problems("x.xml", "<screen/>");
    assert!(other[0].message.contains("moqui-conf"));
    assert!(text_problems("x.xml", RUNTIME).is_empty());
}

/// Each attribute has its environment name; one an environment name set says which, from where; a secret by the
/// schema (the SSH host key) is masked as one by its name is (plans/archive/Conf-Paths.md §4).
#[test]
fn the_view_names_each_attributes_environment_name_and_what_set_it() {
    let held = files();
    let files = &held.files;
    let merged = with_merge_sources(|| merge_files(files, None)).unwrap();
    merged.append("ssh-server").set_attribute("host-key", "a-host-key");
    let overrides = crate::context::conf_env::apply_from(
        &merged,
        vec![(
            "MOQUI_CONF__WEBAPP_LIST__WEBAPP__WEBROOT__HTTP_PORT".to_string(),
            "8091".to_string(),
            crate::context::conf_env::Source::DotEnv,
        )],
    );
    let view = build_view(files, &merged, None, &overrides);
    let webapp = child(child(&view.root, "webapp-list", None), "webapp", Some("webroot"));
    let port = attr(webapp, "http-port");
    assert_eq!(port.value, "8091");
    assert_eq!(
        port.env.as_deref(),
        Some("moqui_conf__webapp_list__webapp__WEBROOT__http_port")
    );
    let set_by = port.set_by.as_ref().expect("set by the environment name");
    assert_eq!(set_by.name, "MOQUI_CONF__WEBAPP_LIST__WEBAPP__WEBROOT__HTTP_PORT");
    assert_eq!(set_by.source, "runtime/.env");
    let ssh = child(&view.root, "ssh-server", None);
    assert_eq!(attr(ssh, "host-key").value, MASKED);
    assert!(attr(webapp, "name").set_by.is_none());
}

/// What last set an attribute: the default conf, a component's or the runtime conf, else a `runtime/.env` name over
/// them all (Monitor › Settings tells the shipped value by it).
#[test]
fn the_setters_name_the_file_or_environment_name_that_set_each_value() {
    let held = files();
    let env_file = held._runtime.path().join(".env");
    std::fs::write(&env_file, "moqui_conf__smtp_server__enabled=true\n").unwrap();
    let setters = Setters::merge(&held.files, &env_file).unwrap();
    let set_in = |selector: &str| setters.set_in(&AttrPath::parse(selector).unwrap());
    assert_eq!(set_in("smtp-server@password"), Some(SetIn::File(ConfRole::Default)));
    assert_eq!(
        set_in("webapp-list/webapp[webroot]/session-config@timeout"),
        Some(SetIn::File(ConfRole::Component("app".to_string())))
    );
    assert_eq!(set_in("instance@purpose"), Some(SetIn::File(ConfRole::Runtime)));
    match set_in("smtp-server@enabled") {
        Some(SetIn::Name(set_by)) => assert_eq!(set_by.source, "runtime/.env"),
        other => panic!("smtp-server@enabled set by {other:?}"),
    }
    assert_eq!(set_in("instance@nonesuch"), None);
    assert_eq!(set_in("nonesuch@enabled"), None);
}
