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

//! A fixed, low-risk pair for exercising the operator entry point against a disposable source.
//! Only the fixture namespace is imported. No manifest can choose arbitrary destination fields.

use moqui_lib::error::Error;
use moqui_lib::object::{Value, ValueMap};
use moqui_tools::etl::snapshot::{source::Table, Journal, Mapper, Mapping, Outcome, Set};

pub(super) fn prepare(snapshot: &str) -> (Set, Fixture) {
    let mapping = |name: &str, entity: &str, columns: &[&str], key: &[&str]| Mapping {
        name: name.into(),
        entity: entity.into(),
        role: "fixture".into(),
        table: Table {
            schema: "public".into(),
            name: format!("snapshot_fixture_{name}"),
            columns: columns.iter().map(|&s| s.into()).collect(),
            key: key.iter().map(|&s| s.into()).collect(),
        },
    };
    (
        Set {
            snapshot: snapshot.into(),
            revision: "fixture-1".into(),
            mappings: vec![
                mapping(
                    "kind",
                    "moqui.basic.EnumerationType",
                    &["kind", "description"],
                    &["kind"],
                ),
                mapping(
                    "item",
                    "moqui.basic.Enumeration",
                    &["kind", "item", "description"],
                    &["kind", "item"],
                ),
            ],
        },
        Fixture,
    )
}

pub(super) struct Fixture;

impl Mapper for Fixture {
    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        _assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        let mut row = ValueMap::default();
        let Some(id) = source
            .get(&m.name)
            .and_then(Value::as_str)
            .filter(|s| s.starts_with("Fixture") && s.len() <= 40)
        else {
            return Ok(Outcome::Failed("invalid-fixture-id"));
        };
        if m.name == "item" {
            let key = vec![source["kind"].clone()];
            let Some(parent) = journal.resolve("kind", &key)? else {
                return Ok(Outcome::Blocked {
                    mapping: "kind".into(),
                    key,
                });
            };
            row.insert("enumTypeId".into(), parent[0].clone());
            row.insert("enumId".into(), Value::string(id));
        } else {
            row.insert("enumTypeId".into(), Value::string(id));
        }
        row.insert("description".into(), source["description"].clone());
        Ok(Outcome::Write {
            key: vec![Value::string(id)],
            row,
        })
    }
}
