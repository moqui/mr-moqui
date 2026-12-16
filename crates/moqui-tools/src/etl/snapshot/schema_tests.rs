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

//! Every set reads only what Java's schema has: the catalog of the rehearsal's Java database (testdata/java-schema.tsv),
//! so a projection of a column Java never had (an MR field, a Java field its entity left commented out) fails here
//! rather than stopping a set against a real source.

use moqui_core::entity::crypto::CryptConfig;

use super::*;

/// Java's tables, each with its primary key and columns, and no rows.
pub(super) fn java_schema() -> Vec<Table> {
    include_str!("testdata/java-schema.tsv")
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .map(|line| {
            let parts: Vec<&str> = line.split('\t').collect();
            let [name, key, columns] = parts[..] else {
                panic!("not a table line: {line}");
            };
            Table {
                schema: "public".into(),
                name: name.into(),
                key: key.split(',').map(String::from).collect(),
                columns: columns.split(' ').map(String::from).collect(),
            }
        })
        .collect()
}

fn crypt() -> CryptConfig {
    CryptConfig {
        pass: "isolated-snapshot-test".into(),
        salt: "20201202".into(),
        iterations: 10,
        algorithm: "PBEWithHmacSHA256AndAES_128".into(),
    }
}

#[test]
fn every_set_projects_only_tables_keys_and_columns_of_javas_schema() {
    let facade = moqui_core::testing::open();
    let folder = Folder::new();
    let schema = java_schema();
    assert!(schema.len() > 500);
    for def in &SETS {
        let mut source = MemorySource::new(schema.iter().map(|t| (t.clone(), Vec::new())).collect());
        let (set, mut mapper) = if def.name == "java-proof" {
            // the registry's entry checks the target's reservations first, which only a rehearsal target has
            let prepared: Prepared = proof::prepare(&facade, Some(crypt())).unwrap().into();
            let set = Set {
                snapshot: "frozen".into(),
                revision: def.revision.into(),
                mappings: prepared.mappings,
            };
            (set, prepared.mapper)
        } else {
            def.prepare(Inputs {
                snapshot: "frozen",
                target: &facade,
                source: &mut source,
                page_size: 8,
                crypt: Some(crypt()),
                owner_as_of: def.options.contains(&SetOption::OwnerAsOf).then_some(7),
                content_index: None,
                key_maps: def.options.contains(&SetOption::KeyMaps).then_some(&folder.0),
            })
            .unwrap()
        };
        for m in &set.mappings {
            let t = &m.table;
            let read = source.table(&t.schema, &t.name, &t.columns, &t.key);
            assert!(
                read.is_ok(),
                "{} {} reads {}({}) by ({}), not all of which Java's schema has",
                def.name,
                m.name,
                t.name,
                t.columns.join(" "),
                t.key.join(" ")
            );
        }
        // what a set reads before its first write (its evidence, the other tables it looks rows up in) as well
        let file = File::new();
        let mut journal = file.open(&set, "schema", true);
        let result = run(
            &set,
            &mut source,
            &mut journal,
            &mut mapper,
            &mut Sink::default(),
            8,
            |_| Ok(()),
        );
        if let Err(err) = result {
            assert!(!err.to_string().contains("fixture"), "{}: {err}", def.name);
        }
    }
}
