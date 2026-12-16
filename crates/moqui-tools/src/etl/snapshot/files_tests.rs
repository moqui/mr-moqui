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

use super::*;
use moqui_core::entity::{EntityFacade, WriteSwitches};

/// The test facade as the target, so an imported file is opened as the server opens it.
struct Stored<'a>(&'a EntityFacade);

impl Target for Stored<'_> {
    fn write(&mut self, mapping: &Mapping, rows: &[Write]) -> Result<(), Error> {
        // as the importer's writer does
        let _scope = WriteSwitches {
            preserve_source_stamps: true,
            ..Default::default()
        }
        .enter();
        for write in rows {
            let mut find = self.0.find(&mapping.entity)?.use_cache(false);
            for (name, value) in mapping.table.key.iter().zip(&write.key) {
                find = find.eq(&shared::camel(name), value.clone());
            }
            let mut row = self.0.make_value(&mapping.entity)?;
            for (name, value) in &write.row {
                row.set(name, value.clone());
            }
            if let Some(saved) = find.one()? {
                assert!(write.replay);
                let unlike = self.0.fields_unlike_stored(&mapping.entity, row.fields(), &saved)?;
                assert!(unlike.is_empty(), "{unlike:?}");
                continue;
            }
            row.create(self.0)?;
        }
        Ok(())
    }
}

fn source(set: &Set, rows: [&[&str]; 3]) -> MemorySource {
    let tables = set.mappings.iter().zip(rows);
    let fill = |(m, rows): (&Mapping, &[&str])| {
        let rows = rows.iter().map(|text| named(&m.table, text)).collect();
        (m.table.clone(), rows)
    };
    MemorySource::new(tables.map(fill).collect())
}

fn target() -> EntityFacade {
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    facade
}

#[test]
fn a_stored_file_opens_at_its_location_with_its_versions_after_an_interrupted_run() {
    let large = "x".repeat(70_000);
    let nodes = [
        "resource_id=10 filename=mantle is_file=N",
        "resource_id=11 parent_resource_id=10 filename=content is_file=N",
        "resource_id=12 parent_resource_id=11 filename=a.txt is_file=Y last_updated_stamp=7",
        "resource_id=13 parent_resource_id=11 filename=b.bin is_file=Y",
    ];
    let files = [
        "resource_id=12 mime_type=text/plain version_name=02 root_version_name=01 file_data=second".to_string(),
        format!("resource_id=13 version_name=01 root_version_name=01 file_data={large}"),
    ];
    let versions = [
        "resource_id=12 version_name=01 version_date=5 user_id=JO is_diff=N file_data=first",
        "resource_id=12 version_name=02 previous_version_name=01 version_date=6 user_id=JO is_diff=N",
        "resource_id=13 version_name=01 version_date=5 is_diff=N",
    ];
    let run_on = |facade: &EntityFacade, stops: usize| {
        // the target has the first directory, and gave another node the id of one of the source's
        facade
            .write_db_resource("dbresource://mantle/seed.txt", b"seed")
            .unwrap();
        let (set, mut mapper) = frozen("java-files", "tree", files::prepare(facade));
        let mut source = source(&set, [&nodes, &files.each_ref().map(String::as_str), &versions]);
        let file = File::new();
        let mut written = 0;
        for at in 0..=stops {
            let mut j = file.open(&set, "target", at == 0);
            let result = run(&set, &mut source, &mut j, &mut mapper, &mut Stored(facade), 2, |_| {
                written += 1;
                if written <= stops {
                    Err(Error::new("fixture interruption"))
                } else {
                    Ok(())
                }
            });
            assert_eq!(result.is_ok(), at == stops);
        }
        let j = file.open(&set, "target", false);
        for m in &set.mappings {
            assert_eq!(j.counts(&m.name).unwrap().keys().collect::<Vec<_>>(), ["written"]);
        }
    };
    for stops in [0, 4] {
        let facade = target();
        run_on(&facade, stops);
        let a = "dbresource://mantle/content/a.txt";
        let read = |version| facade.read_db_resource_version(a, version).unwrap().unwrap();
        assert_eq!(facade.read_db_resource_bytes(a).unwrap().unwrap(), b"second");
        assert_eq!((read("01"), read("02")), (b"first".to_vec(), b"second".to_vec()));
        let history = facade.db_resource_version_history(a).unwrap();
        assert_eq!(history.len(), 2);
        let b = "dbresource://mantle/content/b.bin";
        assert_eq!(facade.read_db_resource_bytes(b).unwrap().unwrap(), large.as_bytes());
        assert_eq!(facade.stat_db_resource(b).unwrap().unwrap().size, 70_000);
        assert!(
            facade.db_resource_content_blob(b, None).unwrap().is_some(),
            "over the size kept in a row"
        );
        // one directory, with the target's own file still in it
        assert_eq!(facade.db_resource_children("dbresource://").unwrap().len(), 1);
        assert!(facade
            .read_db_resource_bytes("dbresource://mantle/seed.txt")
            .unwrap()
            .is_some());
        // the next write goes on from the imported version
        facade.write_db_resource(a, b"third").unwrap();
        assert_eq!(read("03"), b"third");
        assert_eq!(read("02"), b"second");
    }
}

#[test]
fn a_node_with_no_usable_path_fails_alone_and_an_installed_file_is_not_replaced() {
    let facade = target();
    facade.write_db_resource("dbresource://same.txt", b"same").unwrap();
    facade
        .write_db_resource("dbresource://other.txt", b"installed")
        .unwrap();
    facade.write_db_resource("dbresource://taken/x", b"x").unwrap();
    let nodes = [
        "resource_id=1 filename=same.txt is_file=Y",
        "resource_id=2 filename=other.txt is_file=Y",
        "resource_id=3 filename=taken is_file=Y",
        "resource_id=4 filename=a/b is_file=N",
        "resource_id=5 parent_resource_id=4 filename=under.txt is_file=Y",
        "resource_id=6 parent_resource_id=99 filename=lost.txt is_file=Y",
        "resource_id=7 filename=good.txt is_file=Y",
        "resource_id=8 filename=good.txt is_file=Y",
        "resource_id=9 filename=folder is_file=N",
        "resource_id=a filename=.. is_file=N",
        "resource_id=b filename=. is_file=N",
        "resource_id=c filename=a\\b is_file=Y",
        "resource_id=d filename=a\u{7}b is_file=Y",
    ];
    let files = [
        "resource_id=1 version_name=01 file_data=same",
        "resource_id=2 version_name=01 file_data=source",
        "resource_id=5 version_name=01 file_data=u",
        "resource_id=7 version_name=02 file_data=good",
        "resource_id=9 version_name=01 file_data=d",
    ];
    let versions = [
        "resource_id=1 version_name=01 is_diff=N",
        "resource_id=7 version_name=01 is_diff=Y file_data=patch",
        "resource_id=7 version_name=02 is_diff=N",
    ];
    let (set, mut mapper) = frozen("java-files", "alone", files::prepare(&facade));
    let mut source = source(&set, [&nodes, &files, &versions]);
    let file = File::new();
    let mut j = file.open(&set, "target", true);
    run(&set, &mut source, &mut j, &mut mapper, &mut Stored(&facade), 4, |_| {
        Ok(())
    })
    .unwrap();
    for (mapping, key, expected) in [
        ("db_resource", vec!["3"], "path-taken"),
        ("db_resource", vec!["4"], "invalid-file-name"),
        ("db_resource", vec!["a"], "invalid-file-name"),
        ("db_resource", vec!["b"], "invalid-file-name"),
        ("db_resource", vec!["c"], "invalid-file-name"),
        ("db_resource", vec!["d"], "invalid-file-name"),
        ("db_resource", vec!["6"], "no-path-to-file"),
        ("db_resource", vec!["7"], "written"),
        ("db_resource", vec!["8"], "duplicate-path"),
        ("db_resource_file", vec!["1"], "written"),
        ("db_resource_file", vec!["2"], "installed-file-differs"),
        ("db_resource_file", vec!["7"], "written"),
        ("db_resource_file", vec!["9"], "file-data-on-directory"),
        (
            "db_resource_file_history",
            vec!["1", "01"],
            "installed-file-keeps-its-versions",
        ),
        ("db_resource_file_history", vec!["7", "01"], "review-difference-version"),
        ("db_resource_file_history", vec!["7", "02"], "written"),
    ] {
        assert_eq!(reason(&j, mapping, &key), expected, "{mapping} {key:?}");
    }
    for (mapping, key) in [("db_resource", "5"), ("db_resource_file", "5")] {
        assert!(reason(&j, mapping, &[key]).starts_with("[\"db_resource\""), "{mapping}");
    }
    let read = |location| facade.read_db_resource_bytes(location).unwrap().unwrap();
    assert_eq!(read("dbresource://other.txt"), b"installed");
    assert_eq!(read("dbresource://good.txt"), b"good");
}
