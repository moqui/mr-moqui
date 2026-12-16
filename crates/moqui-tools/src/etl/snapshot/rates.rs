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

//! Java's unit conversions, the exchange rates among them (plans/archive/Data-Model-Review.md D5, §12 #21). Java kept the factor
//! as a double; MR keeps a `number-rate`, a decimal of 12 places. The factor is the shortest decimal its double prints,
//! rounded half up to 12 places, so the target holds what posting reads back. A factor that is not finite, that rounds
//! to zero from one that is not, or that has more than 16 whole digits fails its row (`invalid-rate`). A conversion keeps
//! its Java id; one the target already installs (the framework's units, which Java installs too) is taken as that row
//! when it converts the same, and refused for review (`installed-rate-differs`) when it does not.

use super::{
    overlap::Installed,
    shared::{camel, is_id, number, primary, project_columns, same_value, table},
    Journal, Mapper, Mapping, Outcome,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rust_decimal::{Decimal, RoundingStrategy};

const TABLE: &str = "uom_conversion";
const ENTITY: &str = "moqui.basic.UomConversion";
/// The places of a `number-rate` (`NUMERIC(28,12)`), and the whole digits left of them.
const PLACES: u32 = 12;
const WHOLE_DIGITS: u32 = 16;
/// What an installed conversion is compared on.
const COMPARED: &str = "uom_id to_uom_id from_date thru_date conversion_factor conversion_offset";

struct Rates<'a> {
    target: &'a dyn Installed,
}

pub(super) fn prepare(target: &dyn Installed) -> (Vec<Mapping>, impl Mapper + '_) {
    let rows = table(
        TABLE,
        "uom_conversion_id",
        "uom_id to_uom_id from_date thru_date conversion_factor conversion_offset purpose_enum_id last_updated_stamp",
    );
    (vec![primary(ENTITY, rows)], Rates { target })
}

/// A factor as the decimal a `number-rate` keeps: null stays null; `None` for one that cannot be kept.
pub(super) fn rate(value: &Value) -> Option<Value> {
    let exact = match value {
        Value::Null => return Some(Value::Null),
        // the shortest text of the double, which is what Java printed and what was entered
        Value::F64(double) if double.is_finite() => format!("{double}")
            .parse::<Decimal>()
            .or_else(|_| Decimal::from_scientific(&format!("{double:e}")))
            .ok()?,
        Value::F64(_) => return None,
        other => number(other)?,
    };
    let kept = exact.round_dp_with_strategy(PLACES, RoundingStrategy::MidpointAwayFromZero);
    if (kept.is_zero() && !exact.is_zero()) || kept.abs() >= Decimal::from(10u64.pow(WHOLE_DIGITS)) {
        return None;
    }
    // without trailing zeros, so a value compares as the same whatever places its source printed
    Some(Value::Decimal(kept.normalize()))
}

impl Rates<'_> {
    /// Whether the target holds the conversion's id: the same conversion, or another.
    fn held(&self, row: &ValueMap, id: &Value) -> Result<Option<bool>, Error> {
        let compared: Vec<String> = COMPARED.split_whitespace().map(camel).collect();
        let fields: Vec<String> = ["uomConversionId".to_string()]
            .into_iter()
            .chain(compared.iter().cloned())
            .collect();
        let mut found = None;
        self.target
            .rows(ENTITY, &fields, Some(("uomConversionId", id)), &mut |saved| {
                let at = |name: &String| row.get(name).cloned().unwrap_or(Value::Null);
                found = Some(compared.iter().all(|name| same_value(&saved[name], &at(name))));
                Ok(())
            })?;
        Ok(found)
    }
}

impl Mapper for Rates<'_> {
    fn project(
        &mut self,
        mapping: &Mapping,
        source: &ValueMap,
        _assigned: Option<&[Value]>,
        _journal: &Journal,
    ) -> Result<Outcome, Error> {
        let key = mapping.table.key(source)?;
        if !key.iter().all(is_id) {
            return Ok(Outcome::Failed("invalid-rate-key"));
        }
        let Some(factor) = source.get("conversion_factor").and_then(rate) else {
            return Ok(Outcome::Failed("invalid-rate"));
        };
        let mut row = project_columns(source);
        row.insert("conversionFactor".into(), factor);
        match self.held(&row, &key[0])? {
            Some(true) => return Ok(Outcome::Reconciled(key)),
            Some(false) => return Ok(Outcome::Failed("installed-rate-differs")),
            None => {}
        }
        Ok(Outcome::Write { key, row })
    }
}
