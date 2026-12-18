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

//! Java's legacy manufacturing BOMs as draft `ProductBom` rows (plans/archive/Data-Model-Review.md M10, §12 #44). The rows of
//! `ProductAssoc` of type `PatMfgBom` stay as they are, imported by `java-merchandising` as history; this set makes of
//! those in effect at `--owner-as-of` what `import#LegacyBom` (`product/Boms.js`) makes for one product: the product's
//! BOM for its organization and the method `MAIN`, and a draft consume line for each component, which a user reviews and
//! releases. A line's `legacyAssocKey` is the id `java-merchandising` gives its row, so the per-product action passes over
//! the lines made here and imports only the rest.
//!
//! A kit's components (a `PtPickAssembly` product) are not a BOM (`kit-component`), and a row not in effect at the
//! instant stays history only (`not-in-effect`); both are excluded, as the other types are (`not-a-bom`). The BOM is the
//! product's owner's, when that is an internal organization; a product of no internal owner (`bom-owner-unknown`), with
//! no quantity unit (`quantity-unit-missing`), missing from the source (`product-missing`) or with a `MAIN` BOM of that
//! organization in the target already (`bom-exists`) fails all its rows for review. A line that would not convert fails
//! alone: a component missing from the source (`component-missing`) or of another owner (`component-not-available`), the
//! product itself (`self-component`), a component in effect twice (`duplicate-component`), a quantity that is not
//! positive (`invalid-quantity`) or a scrap factor outside zero to one (`invalid-scrap-factor`), a row whose dates are not
//! instants (`invalid-bom-row`), or one whose `ProductAssoc` the target does not hold (`assoc-not-imported`: it failed in
//! `java-merchandising`, and a line must name a row that is there). The BOM of a product with such a line is not complete
//! (`legacyImportComplete` N, the lines in `legacyImportIssuesJson` as the action writes them), so it cannot be released
//! until a user imports or acknowledges them. A sequence of 0 or none is 10, as the action takes it.

use std::collections::BTreeMap;

use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::OptionalExtension;
use rust_decimal::Decimal;

use super::{
    db,
    journal::encode,
    overlap::Installed,
    owners::{index, Facts},
    shared::{field, java_id, number, period_id, stamp, table, Pages},
    Journal, Mapper, Mapping, Outcome, SnapshotSource, Table,
};

const TABLE: &str = "product_assoc";
const BOM: &str = "mantle.product.bom.ProductBom";
const ITEM: &str = "mantle.product.bom.ProductBomItem";
/// The mappings: the BOM, from the product's first line, and its lines. Neither is named as the table: the audit log of
/// `product_assoc` goes with the rows `java-merchandising` keeps.
const HEADER: &str = "product_assoc_bom";
const LINE: &str = "product_assoc_bom_item";
const TYPE: &str = "PatMfgBom";
const METHOD: &str = "MAIN";

/// What preflight found of a row in effect.
enum Verdict {
    Excluded(&'static str),
    Failed(&'static str),
    Clean,
}

/// A product's BOM: its id, the key of its first clean line, and its fields.
struct Plan {
    id: Value,
    first: Vec<Value>,
    organization: String,
    unit: String,
    name: Value,
    issues: Vec<(String, &'static str)>,
}

struct Boms<'a> {
    target: &'a dyn Installed,
    /// The instant a line must be in effect at, in microseconds.
    as_of: i64,
    /// By encoded key, every `PatMfgBom` row.
    verdicts: BTreeMap<String, Verdict>,
    /// By product, the BOMs that have a clean line.
    plans: BTreeMap<String, Plan>,
}

pub(super) fn prepare(target: &dyn Installed, as_of: i64) -> (Vec<Mapping>, impl Mapper + '_) {
    let rows = table(
        TABLE,
        "product_id to_product_id product_assoc_type_enum_id from_date",
        "thru_date sequence_num quantity scrap_factor instruction last_updated_stamp",
    );
    let mappings = [(HEADER, BOM, "bom"), (LINE, ITEM, "line")]
        .into_iter()
        .map(|(name, entity, role)| Mapping {
            name: name.into(),
            entity: entity.into(),
            role: role.into(),
            table: rows.clone(),
        })
        .collect();
    let mapper = Boms {
        target,
        as_of,
        verdicts: BTreeMap::new(),
        plans: BTreeMap::new(),
    };
    (mappings, mapper)
}

/// What the rows are read against: the products and the internal organizations.
pub(super) fn evidence() -> Vec<Table> {
    vec![
        table("party_role", "party_id role_type_id", ""),
        table(
            "product",
            "product_id",
            "product_type_enum_id owner_party_id amount_uom_id product_name",
        ),
    ]
}

/// The ids of a product's BOM and of a line.
pub(super) fn bom_id(product: &str) -> Value {
    java_id("BM", &[TABLE, product])
}

pub(super) fn line_id(key: &[Value]) -> Result<Value, Error> {
    Ok(java_id("BI", &[TABLE, &encode(key)?]))
}

/// The id `java-merchandising` gives the row, which the line keeps as `legacyAssocKey`.
pub(super) fn assoc_id(key: &[Value]) -> Result<Value, Error> {
    Ok(period_id(TABLE, &encode(key)?))
}

/// What a user is told of a line that did not convert, as `import#LegacyBom` keeps its findings.
fn message(reason: &str) -> &'static str {
    match reason {
        "component-missing" => "The component is not a product",
        "component-not-available" => "The component is another organization's product",
        "self-component" => "A product cannot consume itself",
        "duplicate-component" => "The component is in the BOM twice",
        "invalid-quantity" => "BOM line quantity must be positive",
        "invalid-scrap-factor" => "Scrap factor must be between zero and one",
        "invalid-bom-row" => "The legacy association's dates are not valid",
        "assoc-not-imported" => "The legacy association was not imported",
        _ => "The line did not convert",
    }
}

/// A product of the source: its type, owner, quantity unit and name.
struct Product {
    kind: Option<String>,
    owner: Option<String>,
    unit: Option<String>,
    name: Option<String>,
}

fn product(facts: &Facts<'_>, id: &str) -> Result<Option<Product>, Error> {
    facts
        .0
        .query_row(
            "SELECT product_type_enum_id, owner_party_id, amount_uom_id, product_name FROM d1_product WHERE product_id=?",
            [id],
            |r| {
                Ok(Product {
                    kind: r.get(0)?,
                    owner: r.get(1)?,
                    unit: r.get(2)?,
                    name: r.get(3)?,
                })
            },
        )
        .optional()
        .map_err(db)
}

impl Boms<'_> {
    /// Whether the target holds a `MAIN` BOM of the product and organization other than the one this set makes.
    fn bom_exists(&self, product: &str, organization: &str) -> Result<bool, Error> {
        let own = bom_id(product);
        let fields: Vec<String> = ["productBomId", "organizationPartyId", "methodCode"]
            .into_iter()
            .map(String::from)
            .collect();
        let mut found = false;
        self.target
            .rows(BOM, &fields, Some(("productId", &Value::string(product))), &mut |row| {
                found |= row["productBomId"] != own
                    && row["organizationPartyId"].as_str() == Some(organization)
                    && row["methodCode"].as_str() == Some(METHOD);
                Ok(())
            })?;
        Ok(found)
    }

    /// The same verdict for each of a product's rows in effect.
    fn all(&mut self, rows: &[(Vec<Value>, String, ValueMap)], verdict: impl Fn() -> Verdict) {
        for (_, encoded, _) in rows {
            self.verdicts.insert(encoded.clone(), verdict());
        }
    }

    /// Whether a row is in effect at the instant, or `None` when its dates are not instants.
    fn in_effect(&self, row: &ValueMap) -> Option<bool> {
        let starts = stamp(&row["from_date"])?.as_microsecond() <= self.as_of;
        let ends = match &row["thru_date"] {
            Value::Null => false,
            value => stamp(value)?.as_microsecond() <= self.as_of,
        };
        Some(starts && !ends)
    }

    /// Whether the target holds the `ProductAssoc` `java-merchandising` makes of the row.
    fn assoc_imported(&self, key: &[Value]) -> Result<bool, Error> {
        let id = assoc_id(key)?;
        let mut found = false;
        self.target.rows(
            "mantle.product.ProductAssoc",
            &["productAssocId".to_string()],
            Some(("productAssocId", &id)),
            &mut |_| {
                found = true;
                Ok(())
            },
        )?;
        Ok(found)
    }

    /// Judge the `PatMfgBom` rows of one product, in key order.
    fn judge(&mut self, facts: &Facts<'_>, product_id: &str, rows: Vec<(Vec<Value>, ValueMap)>) -> Result<(), Error> {
        let mut current = Vec::new();
        // a row of no valid dates fails, and makes the product's BOM incomplete if it has one
        let mut invalid = Vec::new();
        for (key, row) in rows {
            let encoded = encode(&key)?;
            match self.in_effect(&row) {
                None => {
                    invalid.push((
                        field(&row, "to_product_id").unwrap_or_default().to_string(),
                        "invalid-bom-row",
                    ));
                    self.verdicts.insert(encoded, Verdict::Failed("invalid-bom-row"));
                }
                Some(false) => {
                    self.verdicts.insert(encoded, Verdict::Excluded("not-in-effect"));
                }
                Some(true) => current.push((key, encoded, row)),
            }
        }
        if current.is_empty() {
            return Ok(());
        }
        let found = product(facts, product_id)?;
        let Some(found) = found else {
            self.all(&current, || Verdict::Failed("product-missing"));
            return Ok(());
        };
        if found.kind.as_deref() == Some("PtPickAssembly") {
            self.all(&current, || Verdict::Excluded("kit-component"));
            return Ok(());
        }
        let Some(organization) = facts.internal(found.owner.as_deref())? else {
            self.all(&current, || Verdict::Failed("bom-owner-unknown"));
            return Ok(());
        };
        let Some(unit) = found.unit.clone() else {
            self.all(&current, || Verdict::Failed("quantity-unit-missing"));
            return Ok(());
        };
        if self.bom_exists(product_id, &organization)? {
            self.all(&current, || Verdict::Failed("bom-exists"));
            return Ok(());
        }
        let mut seen = BTreeMap::<String, usize>::new();
        for (_, _, row) in &current {
            *seen
                .entry(field(row, "to_product_id").unwrap_or_default().to_string())
                .or_default() += 1;
        }
        let mut first = None;
        let mut issues = invalid;
        for (key, encoded, row) in current {
            let component_id = field(&row, "to_product_id").unwrap_or_default().to_string();
            let quantity = match &row["quantity"] {
                Value::Null => Some(Decimal::ONE),
                value => number(value),
            };
            let scrap = match &row["scrap_factor"] {
                Value::Null => Some(Decimal::ZERO),
                value => number(value),
            };
            let reason = if component_id == product_id {
                Some("self-component")
            } else if seen.get(&component_id).copied().unwrap_or_default() > 1 {
                Some("duplicate-component")
            } else if !quantity.is_some_and(|q| q > Decimal::ZERO) {
                Some("invalid-quantity")
            } else if !scrap.is_some_and(|s| (Decimal::ZERO..=Decimal::ONE).contains(&s)) {
                Some("invalid-scrap-factor")
            } else {
                match product(facts, &component_id)? {
                    None => Some("component-missing"),
                    Some(component)
                        if !matches!(component.owner.as_deref(), None | Some("_NA_"))
                            && component.owner.as_deref() != Some(organization.as_str()) =>
                    {
                        Some("component-not-available")
                    }
                    Some(_) if !self.assoc_imported(&key)? => Some("assoc-not-imported"),
                    Some(_) => None,
                }
            };
            if let Some(reason) = reason {
                issues.push((component_id, reason));
                self.verdicts.insert(encoded, Verdict::Failed(reason));
            } else {
                if first.is_none() {
                    first = Some(key);
                }
                self.verdicts.insert(encoded, Verdict::Clean);
            }
        }
        if let Some(first) = first {
            let plan = Plan {
                id: bom_id(product_id),
                first,
                organization,
                unit,
                name: found.name.map_or(Value::Null, Value::string),
                issues,
            };
            self.plans.insert(product_id.to_string(), plan);
        }
        Ok(())
    }

    fn header(plan: &Plan, product_id: &Value, source: &ValueMap) -> ValueMap {
        let issues: Vec<_> = plan
            .issues
            .iter()
            .map(|(component, reason)| serde_json::json!({"recordId": component, "message": message(reason)}))
            .collect();
        let mut row = ValueMap::default();
        row.insert("productBomId".into(), plan.id.clone());
        row.insert("productId".into(), product_id.clone());
        row.insert("organizationPartyId".into(), Value::string(&plan.organization));
        row.insert("methodCode".into(), Value::string(METHOD));
        row.insert("bomName".into(), plan.name.clone());
        row.insert("baseQuantity".into(), Value::Decimal(Decimal::ONE));
        row.insert("quantityUomId".into(), Value::string(&plan.unit));
        row.insert("isPhantom".into(), Value::string("N"));
        row.insert("leadTimeDays".into(), Value::Decimal(Decimal::ZERO));
        row.insert("prepareDays".into(), Value::Decimal(Decimal::ZERO));
        let complete = if issues.is_empty() { "Y" } else { "N" };
        row.insert("legacyImportComplete".into(), Value::string(complete));
        row.insert(
            "legacyImportIssuesJson".into(),
            Value::string(serde_json::Value::Array(issues).to_string()),
        );
        row.insert("changeReason".into(), Value::string("Imported from Java's legacy BOM"));
        row.insert("lastUpdatedStamp".into(), source["last_updated_stamp"].clone());
        row
    }

    /// A draft consume line, in the component's own quantity unit when it has one, as `store#BomItem` takes it.
    fn line(bom: Value, unit: &str, key: &[Value], source: &ValueMap) -> Result<ValueMap, Error> {
        let or = |name: &str, default: Value| match &source[name] {
            Value::Null => default,
            value => value.clone(),
        };
        let mut row = ValueMap::default();
        row.insert("productBomItemId".into(), line_id(key)?);
        row.insert("productBomId".into(), bom);
        row.insert("productId".into(), source["to_product_id"].clone());
        row.insert("roleEnumId".into(), Value::string("BmirConsume"));
        row.insert("quantity".into(), or("quantity", Value::Decimal(Decimal::ONE)));
        row.insert("quantityUomId".into(), Value::string(unit));
        row.insert("scrapFactor".into(), or("scrap_factor", Value::Decimal(Decimal::ZERO)));
        // as importLegacy's `assoc.sequenceNum || 10`: none or 0 is 10
        let sequence = match &source["sequence_num"] {
            value if number(value).is_none_or(|n| n.is_zero()) => Value::I64(10),
            value => value.clone(),
        };
        row.insert("sequenceNum".into(), sequence);
        row.insert("instruction".into(), source["instruction"].clone());
        row.insert("substitutionRuleEnumId".into(), Value::string("BsrNone"));
        row.insert("statusId".into(), Value::string("PbiDraft"));
        row.insert("removeOnRelease".into(), Value::string("N"));
        row.insert("legacyAssocKey".into(), assoc_id(key)?);
        row.insert("changeReason".into(), Value::string("Imported from Java's legacy BOM"));
        row.insert("lastUpdatedStamp".into(), source["last_updated_stamp"].clone());
        Ok(row)
    }
}

impl Mapper for Boms<'_> {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        self.verdicts.clear();
        self.plans.clear();
        index(evidence(), source, journal, limit)?;
        let table = mappings
            .first()
            .map(|m| m.table.clone())
            .ok_or_else(|| Error::new("The BOM set has no mapping"))?;
        let facts = Facts(&journal.conn, 0);
        let mut pages = Pages::new(&table, limit);
        // the key starts with the product, so its rows come together
        let mut last: Option<String> = None;
        let mut rows = Vec::new();
        while let Some(page) = pages.next(source)? {
            for row in page {
                if row["product_assoc_type_enum_id"].as_str() != Some(TYPE) {
                    continue;
                }
                let Some(id) = field(&row, "product_id").map(String::from) else {
                    continue;
                };
                if last.as_deref() != Some(id.as_str()) {
                    if let Some(done) = last.replace(id) {
                        self.judge(&facts, &done, std::mem::take(&mut rows))?;
                    }
                }
                let key = table.key(&row)?;
                rows.push((key, row));
            }
        }
        if let Some(done) = last {
            self.judge(&facts, &done, rows)?;
        }
        Ok(())
    }

    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        _: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        if source["product_assoc_type_enum_id"].as_str() != Some(TYPE) {
            return Ok(Outcome::Excluded("not-a-bom"));
        }
        let key = m.table.key(source)?;
        match self.verdicts.get(&encode(&key)?) {
            None => return Ok(Outcome::Failed("invalid-bom-row")),
            Some(Verdict::Excluded(reason)) => return Ok(Outcome::Excluded(reason)),
            Some(Verdict::Failed(reason)) => return Ok(Outcome::Failed(reason)),
            Some(Verdict::Clean) => {}
        }
        let product_id = field(source, "product_id").unwrap_or_default();
        let Some(plan) = self.plans.get(product_id) else {
            return Err(Error::new("A clean BOM line has no BOM"));
        };
        if m.role == "bom" {
            if key != plan.first {
                return Ok(Outcome::Excluded("same-bom"));
            }
            let row = Self::header(plan, &source["product_id"], source);
            return Ok(Outcome::Write {
                key: vec![plan.id.clone()],
                row,
            });
        }
        let Some(bom) = journal.resolve(HEADER, &plan.first)?.and_then(|k| k.into_iter().next()) else {
            return Ok(Outcome::Blocked {
                mapping: HEADER.into(),
                key: plan.first.clone(),
            });
        };
        let facts = Facts(&journal.conn, 0);
        let component = facts.lookup(
            "SELECT amount_uom_id FROM d1_product WHERE product_id=?",
            field(source, "to_product_id"),
        )?;
        let unit = component.unwrap_or_else(|| plan.unit.clone());
        let row = Self::line(bom, &unit, &key, source)?;
        Ok(Outcome::Write {
            key: vec![line_id(&key)?],
            row,
        })
    }
}
