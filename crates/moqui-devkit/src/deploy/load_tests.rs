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

use moqui_core::context::ComponentInfo;

use super::{entity_files, file_of, reload_files, xml_problems};

/// A component's files in a scratch directory, removed when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(name: &str, files: &[(&str, &str)]) -> Scratch {
    let dir = std::env::temp_dir().join(format!("moqui-deploy-load-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    Scratch(dir)
}

const FILES: &[(&str, &str)] = &[
    ("component.xml", "<component name=\"c\"/>"),
    ("MoquiConf.xml", "<moqui-conf/>"),
    ("Cargo.toml", "[package]"),
    ("src/lib.rs", ""),
    ("entity/CEntities.xml", "<entities/>"),
    ("entity/C.eecas.xml", "<eecas/>"),
    ("entity/account/InvoiceEntities.xml", "<entities/>"),
    ("entity/account/too-deep/Ignored.xml", "<entities/>"),
    ("service/c/CServices.xml", "<services/>"),
    ("screen/C.xml", "<screen/>"),
    ("data/CSeedData.xml", "<entity-facade-xml/>"),
    ("test/C.spec.js", ""),
    (".git/HEAD", "ref: refs/heads/main"),
];

/// The reload pipeline takes a component's services, screens and entity ECA rules; not its conf, `component.xml`,
/// entity definitions (relinked first), data (loaded last), Rust code, tests or git directory.
#[test]
fn the_reload_takes_the_artifacts_the_load_does_not_apply_itself() {
    let dir = scratch("reload", FILES);
    let relative: Vec<String> = reload_files(&dir.0)
        .iter()
        .map(|path| path.strip_prefix(&dir.0).unwrap().to_string_lossy().replace('\\', "/"))
        .collect();
    assert_eq!(
        relative,
        ["entity/C.eecas.xml", "screen/C.xml", "service/c/CServices.xml"]
    );
    let entities: Vec<PathBuf> = entity_files(&dir.0);
    assert_eq!(
        entities,
        [
            dir.0.join("entity/CEntities.xml"),
            dir.0.join("entity/account/InvoiceEntities.xml")
        ]
    );
}

/// A file that does not parse is named; data files and tests are not parsed here (the load reports each data file).
#[test]
fn an_xml_file_that_does_not_parse_is_a_refusal() {
    let dir = scratch(
        "parse",
        &[
            ("component.xml", "<component name=\"c\"/>"),
            ("service/Broken.xml", "<services><service"),
            ("data/Big.xml", "<entity-facade-xml"),
        ],
    );
    let problems = xml_problems(&dir.0);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("Broken.xml"), "{problems:?}");
}

#[test]
fn a_component_location_names_its_file_before_it_is_registered() {
    let component = ComponentInfo {
        name: "c".to_string(),
        version: String::new(),
        location: PathBuf::from("/srv/runtime/components/addon/c"),
        depends_on: Vec::new(),
        purposes: Vec::new(),
    };
    assert_eq!(
        file_of(&component, "component://c/data/CSeedData.xml"),
        PathBuf::from("/srv/runtime/components/addon/c/data/CSeedData.xml")
    );
}

/// SEC-TLS-104: a removal or a deploy moves only the directory of the component its row names: one under a `components`
/// directory named for it (or where it was found), never the runtime's `conf` or `db`, another component, or a path with
/// `..`; and only for a name a deploy takes.
#[test]
fn a_deployed_components_directory_is_its_own_under_components() {
    use super::component_location;
    use std::path::Path;
    let runtime = "/srv/moqui/runtime";
    assert!(component_location("shop", &format!("{runtime}/components/addon/shop"), None).is_ok());
    assert!(component_location(
        "shop",
        &format!("{runtime}/components/addon/shop-repo"),
        Some(Path::new(&format!("{runtime}/components/addon/shop-repo")))
    )
    .is_ok());
    for location in [
        format!("{runtime}/conf"),
        format!("{runtime}/db"),
        format!("{runtime}/components/addon/other"),
        format!("{runtime}/components/addon/../../conf/shop"),
        format!("{runtime}/shop"),
        "shop".to_string(),
    ] {
        assert!(component_location("shop", &location, None).is_err(), "{location}");
    }
    assert!(component_location("../conf", &format!("{runtime}/components/../conf"), None).is_err());
    assert!(component_location("", &format!("{runtime}/components/addon"), None).is_err());
}

/// MD5-5: a name the caller sent that no deploy takes is a refusal; a row that names a directory not the component's
/// own is this server's record gone wrong, a fault.
#[test]
fn a_bad_name_is_a_refusal_and_a_row_of_another_directory_a_fault() {
    use super::{check_name, component_location};
    use crate::deploy::ErrorKind;
    assert_eq!(check_name("../conf").unwrap_err().kind(), ErrorKind::BadRequest);
    let err = component_location("", "/srv/runtime/components/addon", None).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::BadRequest, "{err}");
    let err = component_location("shop", "/srv/runtime/conf", None).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::General, "{err}");
}

/// A report keeps the kind of what failed it for the service that records its problems, and out of its JSON.
#[test]
fn a_report_keeps_the_kind_of_what_failed_it_out_of_its_json() {
    use crate::deploy::ErrorKind;
    let mut report = super::LoadReport::default();
    report.fail(ErrorKind::Conflict, "shop is loaded already");
    assert_eq!(report.failure, ErrorKind::Conflict);
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["problems"], serde_json::json!(["shop is loaded already"]));
    assert!(json.get("failure").is_none(), "{json}");
}
