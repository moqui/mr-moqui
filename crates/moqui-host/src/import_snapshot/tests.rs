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

//! CLI validation runs before opening either database.
use super::*;

fn arguments(extra: &str) -> Vec<String> {
    format!("--set fixture --source conn.json --snapshot frozen --journal map.db --operator jones {extra}")
        .split_ascii_whitespace()
        .map(String::from)
        .collect()
}

#[test]
fn closed_registry_and_explicit_journal_creation() {
    let opt = parse(&arguments("")).unwrap();
    assert_eq!(opt.page_size, 512);
    assert!(!opt.create);
    let opt = parse(&arguments("--create --page-size 4096 --interrupt-after-page 2")).unwrap();
    assert!(opt.create);
    assert_eq!(opt.page_size, 4096);
    assert_eq!(opt.interrupt_after, Some(2));
    for extra in [
        "--content-index manifest.json",
        "--create --create",
        "--password secret",
        "--source second",
        "--page-size 0",
        "--page-size 4097",
        "--interrupt-after-page 0",
        "--operator",
    ] {
        assert!(parse(&arguments(extra)).is_err(), "{extra}");
    }
    let mut invalid = arguments("");
    for set in [
        "java-proof",
        "java-grants",
        "java-classifications",
        "java-events",
        "java-aliases",
        "java-party-points",
        "java-party-facts",
        "java-facility-links",
        "java-party-contacts",
        "java-store-policies",
        "java-invoices",
        "java-payments",
        "java-content",
        "java-notes",
        "java-orders",
        "java-marketing",
        "java-business-roles",
        "java-people",
        "java-asset-links",
        "java-work-assignments",
        "java-work-links",
        "java-merchandising",
        "java-store-links",
        "java-catalog-links",
    ] {
        invalid[1] = set.into();
        assert_eq!(parse(&invalid).unwrap().set, set);
    }
    invalid[1] = "java-owners".into();
    assert!(parse(&invalid).is_err());
    invalid.extend(["--owner-as-of".into(), "1706745600000".into()]);
    assert_eq!(parse(&invalid).unwrap().owner_as_of, Some(1_706_745_600_000_000));
    invalid[1] = "script".into();
    assert!(parse(&invalid).is_err());
}

#[test]
fn source_binding_keeps_credentials_separate_from_arguments_and_errors() {
    let text = r#"{"snapshot":"frozen","db_type":"postgres","host":"/tmp/sock","port":5434,
        "database":"snap","user":"reader","password":"private","crypt":{"pass":"secret","salt":"12345678","iterations":10,"algorithm":"PBE"}}"#;
    let (conf, crypt) = decode(text, "frozen").unwrap();
    assert_eq!(conf.port, "5434");
    assert_eq!(crypt.unwrap().iterations, 10);
    for invalid in [
        text.replace("frozen", "other"),
        text.replace("iterations", "extra"),
        text.replace("5434", "false"),
        text.replace("host", "unknown"),
    ] {
        let Err(err) = decode(&invalid, "frozen") else {
            panic!("bad source settings accepted")
        };
        assert!(!err.message().contains("secret"));
        assert!(!err.message().contains("private"));
    }
}

#[test]
fn a_running_or_unprepared_cluster_and_a_racing_importer_are_refused() {
    let root = std::env::temp_dir().join(format!(
        "moqui-import-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let data = root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    assert!(super::super::offline(&root).is_err());
    File::create(data.join("PG_VERSION")).unwrap();
    let held = super::super::offline(&root).unwrap();
    assert!(super::super::offline(&root).is_err());
    drop(held);
    File::create(data.join("postmaster.pid")).unwrap();
    assert!(super::super::offline(&root).is_err());
    std::fs::remove_dir_all(root).unwrap();
}
