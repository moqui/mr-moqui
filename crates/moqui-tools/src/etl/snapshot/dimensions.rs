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

//! Java's legacy product dimensions in `ProductUomDimension` (plans/archive/Data-Model-Review.md §12 #43). Each
//! `ProductDimension [productId, dimensionTypeId]` row becomes one `ProductUomDimension` under an id made from its key,
//! of no market segment: the twelve legacy types are the framework's `UomDimensionType` ids, `value` is copied and
//! `valueUomId` is its `uomId`. `ProductDimensionType` is not imported: the target's seed has the types.
//!
//! A row is reconciled with the dimension rows Java already had for the product and type with no market segment (Java's
//! `product_uom_dimension`, copied unchanged) and with those the target holds: the same value and unit is that row
//! already (`same-as-uom-dimension`, excluded); another value or unit fails for review (`dimension-conflict`). A row with
//! no value says nothing (`empty-dimension`, excluded), and a type the target has no `UomDimensionType` for fails
//! (`dimension-type-unmapped`).

use std::collections::{BTreeMap, BTreeSet};

use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};

use super::{
    journal::encode,
    overlap::Installed,
    shared::{field, is_id, java_id, primary, same_value, table, Pages},
    Journal, Mapper, Mapping, Outcome, SnapshotSource, Table,
};

const TABLE: &str = "product_dimension";
const ENTITY: &str = "mantle.product.ProductUomDimension";
const TYPE: &str = "moqui.basic.UomDimensionType";

/// A dimension's value and unit.
type Measure = (Value, Value);

struct Dimensions<'a> {
    target: &'a dyn Installed,
    /// The target's dimension types.
    types: BTreeSet<String>,
    /// Java's own `ProductUomDimension` rows of no market segment, by product and type.
    held: BTreeMap<(String, String), Vec<Measure>>,
}

pub(super) fn prepare(target: &dyn Installed) -> (Vec<Mapping>, impl Mapper + '_) {
    let rows = table(
        TABLE,
        "product_id dimension_type_id",
        "value value_uom_id last_updated_stamp",
    );
    let mapper = Dimensions {
        target,
        types: BTreeSet::new(),
        held: BTreeMap::new(),
    };
    (vec![primary(ENTITY, rows)], mapper)
}

/// What a row is reconciled with: Java's own dimension rows.
pub(super) fn evidence() -> Table {
    table(
        "product_uom_dimension",
        "product_uom_dimension_id",
        "product_id uom_dimension_type_id market_segment_id value uom_id",
    )
}

/// The id of the dimension a Java key becomes.
pub(super) fn id(key: &[Value]) -> Result<Value, Error> {
    Ok(java_id("UD", &[TABLE, &encode(key)?]))
}

impl Dimensions<'_> {
    /// The target's rows of the product and type with no market segment, other than the one this row becomes.
    fn installed(&self, product: &Value, kind: &str, own: &Value) -> Result<Vec<Measure>, Error> {
        let fields: Vec<String> = [
            "productUomDimensionId",
            "uomDimensionTypeId",
            "marketSegmentId",
            "value",
            "uomId",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let mut found = Vec::new();
        self.target
            .rows(ENTITY, &fields, Some(("productId", product)), &mut |row| {
                if row["uomDimensionTypeId"].as_str() == Some(kind)
                    && row["marketSegmentId"].is_null()
                    && row["productUomDimensionId"] != *own
                {
                    found.push((row["value"].clone(), row["uomId"].clone()));
                }
                Ok(())
            })?;
        Ok(found)
    }
}

impl Mapper for Dimensions<'_> {
    fn preflight(
        &mut self,
        _: &[Mapping],
        source: &mut dyn SnapshotSource,
        _: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        self.types.clear();
        self.held.clear();
        let types = &mut self.types;
        self.target
            .rows(TYPE, &["uomDimensionTypeId".to_string()], None, &mut |row| {
                if let Some(id) = row["uomDimensionTypeId"].as_str() {
                    types.insert(id.to_string());
                }
                Ok(())
            })?;
        let wanted = evidence();
        let table = source.table("public", &wanted.name, &wanted.columns, &wanted.key)?;
        let mut pages = Pages::new(&table, limit);
        while let Some(rows) = pages.next(source)? {
            for row in rows {
                if !row["market_segment_id"].is_null() {
                    continue;
                }
                let (Some(product), Some(kind)) = (field(&row, "product_id"), field(&row, "uom_dimension_type_id"))
                else {
                    continue;
                };
                let measure = (row["value"].clone(), row["uom_id"].clone());
                self.held
                    .entry((product.to_string(), kind.to_string()))
                    .or_default()
                    .push(measure);
            }
        }
        Ok(())
    }

    fn project(
        &mut self,
        mapping: &Mapping,
        source: &ValueMap,
        _: Option<&[Value]>,
        _: &Journal,
    ) -> Result<Outcome, Error> {
        let key = mapping.table.key(source)?;
        let (Some(product), Some(kind)) = (
            field(source, "product_id").filter(|_| is_id(&key[0])),
            field(source, "dimension_type_id").filter(|_| is_id(&key[1])),
        ) else {
            return Ok(Outcome::Failed("invalid-dimension-key"));
        };
        if source["value"].is_null() {
            return Ok(Outcome::Excluded("empty-dimension"));
        }
        if !self.types.contains(kind) {
            return Ok(Outcome::Failed("dimension-type-unmapped"));
        }
        let id = id(&key)?;
        let value = source["value"].clone();
        let unit = source["value_uom_id"].clone();
        let mut others = self
            .held
            .get(&(product.to_string(), kind.to_string()))
            .cloned()
            .unwrap_or_default();
        others.extend(self.installed(&source["product_id"], kind, &id)?);
        if !others.is_empty() {
            let same = others
                .iter()
                .all(|(other, other_unit)| same_value(other, &value) && *other_unit == unit);
            return Ok(if same {
                Outcome::Excluded("same-as-uom-dimension")
            } else {
                Outcome::Failed("dimension-conflict")
            });
        }
        let mut row = ValueMap::default();
        row.insert("productUomDimensionId".into(), id.clone());
        row.insert("productId".into(), source["product_id"].clone());
        row.insert("uomDimensionTypeId".into(), source["dimension_type_id"].clone());
        row.insert("marketSegmentId".into(), Value::Null);
        row.insert("value".into(), value);
        row.insert("uomId".into(), unit);
        row.insert("lastUpdatedStamp".into(), source["last_updated_stamp"].clone());
        Ok(Outcome::Write { key: vec![id], row })
    }
}
