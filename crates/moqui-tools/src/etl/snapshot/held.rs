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

//! An optional reference to a row an earlier set held for review or left out (R43: a Java price the price rules refuse is reported,
//! not changed, and the orders that used it are not lost). The row that names it is written with the reference empty,
//! and the Java id it named is kept in the journal's `held_reference` table (by target, mapping, source key and field),
//! so the reference can be set again once the held row is accepted and imported; the run's remarks count them. Only a
//! reference MR's entity does not need is treated so ([`HELD`]): a required one, or a key part, waits with its row.

use std::collections::BTreeMap;

use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::params;

use super::{db, encode, overlap::Installed, Journal, Mapper, Mapping, Outcome, SnapshotSource};

/// Each optional reference a row may name to a row an earlier set holds for review: the entity and field that name it,
/// the entity named and its key field, and the set that holds it.
pub(super) const HELD: &[(&str, &str, &str, &str, &str)] = &[
    (
        "mantle.order.OrderItem",
        "productPriceId",
        "mantle.product.ProductPrice",
        "productPriceId",
        "java-prices",
    ),
    // a source of a transfer or a return, which java-orders leaves out (not_order_linked)
    (
        "mantle.product.receipt.AssetReceipt",
        "shipmentItemSourceId",
        "mantle.shipment.ShipmentItemSource",
        "shipmentItemSourceId",
        "java-orders",
    ),
    (
        "mantle.product.issuance.AssetIssuance",
        "shipmentItemSourceId",
        "mantle.shipment.ShipmentItemSource",
        "shipmentItemSourceId",
        "java-orders",
    ),
];

/// `inner`, with each [`HELD`] reference of its rows to a row the target does not hold written empty and recorded.
pub(super) fn holding<'a, M: Mapper + 'a>(inner: M, target: &'a dyn Installed) -> impl Mapper + 'a {
    Holding {
        inner,
        target,
        known: BTreeMap::new(),
        counts: BTreeMap::new(),
    }
}

struct Holding<'a, M> {
    inner: M,
    target: &'a dyn Installed,
    /// Whether the target holds a named row, by its entity and id.
    known: BTreeMap<(&'static str, String), bool>,
    /// The references written empty, by entity and field.
    counts: BTreeMap<(&'static str, &'static str, &'static str), u64>,
}

impl<M> Holding<'_, M> {
    fn holds(&mut self, entity: &'static str, field: &'static str, id: &str) -> Result<bool, Error> {
        if let Some(known) = self.known.get(&(entity, id.to_string())) {
            return Ok(*known);
        }
        let fields = [field.to_string()];
        let mut found = false;
        self.target
            .rows(entity, &fields, Some((field, &Value::string(id))), &mut |_| {
                found = true;
                Ok(())
            })?;
        self.known.insert((entity, id.to_string()), found);
        Ok(found)
    }
}

impl<M: Mapper> Mapper for Holding<'_, M> {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        self.known.clear();
        journal
            .conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS held_reference (target TEXT, mapping TEXT, source_key TEXT, field TEXT,
                held TEXT, PRIMARY KEY (target, mapping, source_key, field)) WITHOUT ROWID",
            )
            .map_err(db)?;
        self.inner.preflight(mappings, source, journal, limit)
    }

    fn page_limit(&self, mapping: &Mapping, limit: usize) -> usize {
        self.inner.page_limit(mapping, limit)
    }

    fn remarks(&self) -> Vec<String> {
        let mut remarks = self.inner.remarks();
        for ((entity, field, set), n) in &self.counts {
            remarks.push(format!(
                "{n} rows of {entity} name a row {set} holds for review or leaves out: imported with {field} empty, each one's Java id \
                 in the journal's held_reference, to set again once the row is accepted"
            ));
        }
        remarks
    }

    fn finish(&mut self, mapping: &Mapping, journal: &mut Journal) -> Result<(), Error> {
        self.inner.finish(mapping, journal)
    }

    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        let mut outcome = self.inner.project(m, source, assigned, journal)?;
        let Outcome::Write { row, .. } = &mut outcome else {
            return Ok(outcome);
        };
        for &(entity, field, named, key, set) in HELD.iter().filter(|held| held.0 == m.entity) {
            let Some(id) = row.get(field).and_then(Value::as_str).filter(|id| !id.is_empty()) else {
                continue;
            };
            let id = id.to_string();
            if self.holds(named, key, &id)? {
                continue;
            }
            row.insert(field.into(), Value::Null);
            journal
                .conn
                .execute(
                    "INSERT OR REPLACE INTO held_reference VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![journal.target, m.name, encode(&m.table.key(source)?)?, field, id],
                )
                .map_err(db)?;
            *self.counts.entry((entity, field, set)).or_default() += 1;
        }
        Ok(outcome)
    }
}
