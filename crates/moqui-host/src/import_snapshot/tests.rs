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
    let mut args = arguments("");
    for set in crate::import_sets::sets() {
        args.truncate(10);
        args[1] = set.name.into();
        let needs = set.options.iter().any(|option| option.required());
        assert_eq!(parse(&args).is_err(), needs, "{}", set.name);
        // each option is taken by the sets that list it, and by no other
        for option in SetOption::ALL.into_iter().filter(|option| !option.required()) {
            let mut args = args.clone();
            args.extend([option.flag().into(), "1".into()]);
            assert_eq!(
                parse(&args).is_ok(),
                set.options.contains(&option) && !needs,
                "{}",
                set.name
            );
        }
        for option in set.options.iter().filter(|option| option.required()) {
            args.extend([option.flag().into(), "1706745600000".into()]);
        }
        assert_eq!(parse(&args).unwrap().set.name, set.name);
    }
    args.truncate(10);
    args[1] = "java-owners".into();
    args.extend(["--owner-as-of".into(), "1706745600000".into()]);
    assert_eq!(parse(&args).unwrap().owner_as_of, Some(1_706_745_600_000_000));
    args[11] = "yesterday".into();
    assert!(parse(&args).is_err());
    args.truncate(10);
    args[1] = "script".into();
    assert!(parse(&args).is_err());
    let help = crate::usage::command_help("import-snapshot").unwrap();
    for set in crate::import_sets::sets() {
        assert!(
            help.contains(&format!("\n  {:<23}{}", set.name, set.covers)),
            "{}",
            set.name
        );
    }
    assert!(help.contains("(needs --owner-as-of UNIX_MILLIS)") && help.contains("(takes --content-index FILE)"));
}

/// Settings that give Java's crypt key are refused, before the source is opened, by a runtime that does not read Java's
/// formats, and the refusal names the setting; ones with no key, or a runtime that reads them, go on.
#[test]
fn an_import_with_java_s_key_needs_the_setting_that_reads_its_formats() {
    let refused = check_reads_java(true, false).unwrap_err();
    for part in [
        "entity-facade@crypt-read-java",
        "moqui_conf__entity_facade__crypt_read_java=true",
    ] {
        assert!(refused.message().contains(part), "{refused}");
    }
    assert!(check_reads_java(true, true).is_ok());
    assert!(check_reads_java(false, false).is_ok());
}

#[test]
fn source_binding_keeps_credentials_separate_from_arguments_and_errors() {
    let text = r#"{"snapshot":"frozen","db_type":"postgres","host":"/tmp/sock","port":5434,
        "time_zone":"UTC","server_time_zone":"Etc/UTC","database":"snap","user":"reader","password":"private","crypt":{"pass":"secret","salt":"12345678","iterations":10,"algorithm":"PBE"}}"#;
    let (conf, crypt, zones, hash_type) = decode(text, "frozen").unwrap();
    assert!(hash_type.is_none());
    assert_eq!(conf.port, "5434");
    assert_eq!(crypt.unwrap().iterations, 10);
    assert!(zones.database == jiff::tz::TimeZone::UTC && zones.server == jiff::tz::TimeZone::UTC);
    // each zone is asked for; one that is not UTC is the converting reader's, and one the zone database lacks is named
    for (name, other) in [("time_zone", "America/Chicago"), ("server_time_zone", "Europe/London")] {
        let given = if name == "time_zone" {
            "\"time_zone\":\"UTC\","
        } else {
            "\"server_time_zone\":\"Etc/UTC\","
        };
        let refused = |text: String| decode(&text, "frozen").map(drop).unwrap_err().message().to_string();
        assert!(refused(text.replace(given, "")).contains(name));
        let (_, _, zones, _) = decode(&text.replace(given, &format!("\"{name}\":\"{other}\",")), "frozen").unwrap();
        let zone = if name == "time_zone" {
            zones.database
        } else {
            zones.server
        };
        assert_eq!(zone.iana_name(), Some(other));
        let said = refused(text.replace(given, &format!("\"{name}\":\"Mars/Olympus\",")));
        assert!(
            said.contains(name) && said.contains("Mars/Olympus") && !said.contains("private"),
            "{said}"
        );
    }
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

#[test]
fn a_journal_of_a_source_in_another_zone_belongs_to_its_zones() {
    // a UTC source keeps the revision its journals were made with
    assert_eq!(super::zoned("java-ledger-1", "UTC", "UTC"), "java-ledger-1");
    let chicago = super::zoned("java-ledger-1", "America/Chicago", "America/Chicago");
    assert_eq!(chicago, "java-ledger-1-zones-America/Chicago-America/Chicago");
    assert_ne!(chicago, super::zoned("java-ledger-1", "America/Chicago", "UTC"));
}

#[test]
fn a_password_hash_type_mr_verifies_is_taken_and_another_is_refused_by_name() {
    let text = r#"{"snapshot":"frozen","db_type":"postgres","host":"h","database":"snap","user":"reader",
        "time_zone":"UTC","server_time_zone":"UTC","password_hash_type":"KIND"}"#;
    for kind in ["SHA-256", "sha", "argon2"] {
        let (.., hash_type) = decode(&text.replace("KIND", kind), "frozen").unwrap();
        assert_eq!(hash_type.as_deref(), Some(kind));
    }
    let (.., none) = decode(&text.replace("KIND", " "), "frozen").unwrap();
    assert!(none.is_none());
    let said = decode(&text.replace("KIND", "SHA-512"), "frozen")
        .map(drop)
        .unwrap_err();
    assert!(
        said.message().contains("SHA-512") && said.message().contains("password_hash_type"),
        "{said}"
    );
}
