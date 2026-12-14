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

//! Java's sequences: the target goes on counting after the last id Java gave out. Both start at 100000, so a new
//! record would otherwise get the id of one that Java deleted, with what is still kept of it.

use moqui_core::{context::ExecutionContext, entity::EntityFacade};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};

use super::{
    shared::{number, primary, project_columns, table, Pages},
    Journal, Mapper, Mapping, Outcome, SnapshotSource, Table,
};

pub(super) const SEQUENCE: &str = "moqui.entity.SequenceValueItem";

struct Sequences<'a>(&'a EntityFacade);

pub(super) fn prepare(facade: &EntityFacade) -> (Vec<Mapping>, impl Mapper + '_) {
    (vec![primary(SEQUENCE, sequences())], Sequences(facade))
}

fn sequences() -> Table {
    table("sequence_value_item", "seq_name", "seq_num last_updated_stamp")
}

/// The last id reserved by a sequence, in either system.
fn last(value: Option<&Value>) -> Option<i64> {
    let last = number(value?)?;
    last.is_integer().then(|| i64::try_from(last).ok()).flatten()
}

/// The last id the target reserved of a sequence, `None` for one it has not used.
fn reserved(facade: &EntityFacade, name: &Value) -> Result<Option<i64>, Error> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let row = facade
        .find(SEQUENCE)?
        .use_cache(false)
        .eq("seqName", name.clone())
        .one()?;
    Ok(row.and_then(|row| last(row.get("seqNum"))))
}

/// Whether the target counts on after every sequence of the source.
pub(super) fn check(facade: &EntityFacade, source: &mut dyn SnapshotSource, limit: usize) -> Result<(), Error> {
    let wanted = sequences();
    let found = source.table("public", &wanted.name, &wanted.columns, &wanted.key)?;
    let mut behind = Vec::new();
    let mut pages = Pages::new(&found, limit);
    while let Some(page) = pages.next(source)? {
        for row in page {
            if last(row.get("seq_num")) > reserved(facade, &row["seq_name"])? {
                behind.push(row["seq_name"].as_str().unwrap_or_default().to_string());
            }
        }
    }
    if behind.is_empty() {
        return Ok(());
    }
    Err(Error::new(format!(
        "The target can give a new record the id of one Java deleted: {} of its sequences are behind the source's, \
         the first is {}. Run java-sequences before java-audit",
        behind.len(),
        behind[0]
    )))
}

impl Mapper for Sequences<'_> {
    fn project(&mut self, m: &Mapping, source: &ValueMap, _: Option<&[Value]>, _: &Journal) -> Result<Outcome, Error> {
        let key = m.table.key(source)?;
        let Some(java) = last(source.get("seq_num")).filter(|java| *java >= 0) else {
            return Ok(Outcome::Failed("invalid-sequence"));
        };
        if reserved(self.0, &key[0])?.is_some_and(|target| target >= java) {
            return Ok(Outcome::Reconciled(key));
        }
        let mut row = project_columns(source);
        row.insert("seqNum".into(), Value::I64(java));
        Ok(Outcome::Write { key, row })
    }
}
