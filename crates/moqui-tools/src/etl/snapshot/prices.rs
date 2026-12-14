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

//! Java's product prices and the registered price rules. A price keeps its ID. The price rules of PricePolicy.js are
//! checked here, since the writer runs without them: a price they refuse is reported for review and never changed, so
//! a public price with no vendor is not given one (R43).

use super::{
    journal::db,
    journal::encode,
    overlap::{bounds, Installed, INSTALLED_REASON},
    shared::{camel, field, is_id, number, primary, project_columns, same_value, table, Pages},
    source::SnapshotSource,
    Journal, Mapper, Mapping, Outcome,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::{params, OptionalExtension};
use rust_decimal::Decimal;
use std::collections::{BTreeMap, BTreeSet};

const PRICE: &str = "product_price";
const RULE: &str = "product_price_modify";

/// What narrows a price, as `optional` of PricePolicy.js: an empty one is for any store, vendor and so on.
const NARROWS: [&str; 8] = [
    "product_store_id",
    "vendor_party_id",
    "customer_party_id",
    "price_purpose_enum_id",
    "quantity_uom_id",
    "term_uom_id",
    "agreement_id",
    "agreement_item_seq_id",
];

struct Prices<'a> {
    target: &'a dyn Installed,
    facts: Facts,
}

/// What the frozen source says about the records a price names.
#[derive(Default)]
struct Facts {
    internal: BTreeSet<String>,
    suppliers: BTreeSet<String>,
    /// The organization of each store and each agreement.
    stores: BTreeMap<String, String>,
    agreements: BTreeMap<String, String>,
    agreement_items: BTreeSet<(String, String)>,
    enum_types: BTreeMap<String, String>,
    uom_types: BTreeMap<String, String>,
    tax_authorities: BTreeSet<String>,
}

pub(super) fn prepare(target: &dyn Installed) -> (Vec<Mapping>, impl Mapper + '_) {
    let mappings = [
        (
            "mantle.product.ProductPriceModify",
            table(RULE, "price_modify_id", "service_register_id sequence_num last_updated_stamp"),
        ),
        (
            "mantle.product.ProductPriceModifyParameter",
            table(
                "product_price_modify_parameter",
                "price_modify_id parameter_name",
                "parameter_value last_updated_stamp",
            ),
        ),
        (
            "mantle.product.ProductPrice",
            table(
                PRICE,
                "product_price_id",
                "product_id product_store_id vendor_party_id customer_party_id price_type_enum_id price_purpose_enum_id from_date thru_date min_quantity price price_uom_id term_uom_id tax_in_price tax_amount tax_percentage tax_authority_id agreement_id agreement_item_seq_id other_party_item_name other_party_item_id comments quantity_increment quantity_included quantity_uom_id preferred_order_enum_id supplier_rating_type_enum_id standard_lead_time_days can_drop_ship last_updated_stamp",
            ),
        ),
    ]
    .map(|(entity, table)| primary(entity, table));
    (
        mappings.into(),
        Prices {
            target,
            facts: Facts::default(),
        },
    )
}

impl Facts {
    fn read(source: &mut dyn SnapshotSource, limit: usize) -> Result<Self, Error> {
        let mut facts = Self::default();
        for wanted in [
            table("party_role", "party_id role_type_id", ""),
            table("product_store", "product_store_id", "organization_party_id"),
            table("agreement", "agreement_id", "organization_party_id"),
            table("agreement_item", "agreement_id agreement_item_seq_id", ""),
            table("enumeration", "enum_id", "enum_type_id"),
            table("uom", "uom_id", "uom_type_enum_id"),
            table("tax_authority", "tax_authority_id", ""),
        ] {
            let found = source.table("public", &wanted.name, &wanted.columns, &wanted.key)?;
            let mut pages = Pages::new(&found, limit);
            while let Some(page) = pages.next(source)? {
                for row in page {
                    let text = |name: &str| field(&row, name).unwrap_or_default().to_string();
                    match found.name.as_str() {
                        "party_role" => match field(&row, "role_type_id") {
                            Some("OrgInternal") => drop(facts.internal.insert(text("party_id"))),
                            Some("Supplier") => drop(facts.suppliers.insert(text("party_id"))),
                            _ => {}
                        },
                        "product_store" => {
                            facts
                                .stores
                                .insert(text("product_store_id"), text("organization_party_id"));
                        }
                        "agreement" => {
                            facts
                                .agreements
                                .insert(text("agreement_id"), text("organization_party_id"));
                        }
                        "agreement_item" => {
                            facts
                                .agreement_items
                                .insert((text("agreement_id"), text("agreement_item_seq_id")));
                        }
                        "enumeration" => {
                            facts.enum_types.insert(text("enum_id"), text("enum_type_id"));
                        }
                        "uom" => {
                            facts.uom_types.insert(text("uom_id"), text("uom_type_enum_id"));
                        }
                        _ => {
                            facts.tax_authorities.insert(text("tax_authority_id"));
                        }
                    }
                }
            }
        }
        Ok(facts)
    }

    /// Why `validate` of PricePolicy.js would refuse a price, in its order: who sells to whom, the dates, then the terms.
    fn refusal(&self, row: &ValueMap) -> Option<&'static str> {
        let id = |name: &str| field(row, name).filter(|id| !id.trim().is_empty());
        let (vendor, customer) = (id("vendor_party_id"), id("customer_party_id"));
        let internal = |party: Option<&str>| party.is_some_and(|party| self.internal.contains(party));
        let organization = if internal(vendor) {
            vendor
        } else if vendor.is_some() && internal(customer) {
            if !vendor.is_some_and(|vendor| self.suppliers.contains(vendor)) {
                return Some("review-price-supplier");
            }
            customer
        } else if vendor.is_none() && customer.is_none() {
            return Some("review-public-price");
        } else {
            return Some("review-price-parties");
        };
        let dated = bounds(&row["from_date"], &row["thru_date"]).is_some_and(|(from, thru)| from < thru);
        if row["from_date"].is_null() || !dated {
            return Some("invalid-price-dates");
        }
        if !self.terms(row) {
            return Some("invalid-price-terms");
        }
        let of_organization = |name: &str, owners: &BTreeMap<String, String>| {
            id(name).is_none_or(|id| owners.get(id).map(String::as_str) == organization)
        };
        let item = match (id("agreement_id"), id("agreement_item_seq_id")) {
            (_, None) => true,
            (None, Some(_)) => false,
            (Some(agreement), Some(item)) => self.agreement_items.contains(&(agreement.into(), item.into())),
        };
        if !item
            || !of_organization("product_store_id", &self.stores)
            || !of_organization("agreement_id", &self.agreements)
        {
            return Some("review-price-organization");
        }
        None
    }

    fn terms(&self, row: &ValueMap) -> bool {
        let id = |name: &str| field(row, name).filter(|id| !id.trim().is_empty());
        let number = |name: &str| number(&row[name]);
        let of_type = |name: &str, kind: &str| {
            id(name).is_none_or(|id| self.enum_types.get(id).is_some_and(|found| found == kind))
        };
        let unit = |id: &str| self.uom_types.get(id).map(String::as_str);
        let quantity_unit = id("quantity_uom_id").is_none_or(|uom| match unit(uom) {
            None | Some("UT_CURRENCY_MEASURE") => false,
            Some("UT_OTHER_MEASURE") => matches!(uom, "OTH_ea" | "OTH_ct" | "OTH_pp"),
            Some(kind) => !["PACK", "CASE", "BOX"].iter().any(|pack| kind.contains(pack)),
        });
        id("product_id").is_some()
            && id("price_type_enum_id").is_some()
            && of_type("price_type_enum_id", "ProductPriceType")
            && of_type("price_purpose_enum_id", "ProductPricePurpose")
            && of_type("preferred_order_enum_id", "SupplierPreferredOrder")
            && of_type("supplier_rating_type_enum_id", "SupplierRatingType")
            && id("price_uom_id").and_then(unit) == Some("UT_CURRENCY_MEASURE")
            && id("term_uom_id").is_none_or(|uom| unit(uom).is_some())
            && quantity_unit
            && number("price").is_some_and(|price| price >= Decimal::ZERO)
            && [
                "min_quantity",
                "quantity_increment",
                "quantity_included",
                "standard_lead_time_days",
            ]
            .iter()
            .all(|name| number(name).is_none_or(|n| n >= Decimal::ZERO))
            && ["tax_in_price", "can_drop_ship"]
                .iter()
                .all(|name| id(name).is_none_or(|flag| matches!(flag, "Y" | "N")))
            && (id("tax_in_price") != Some("Y")
                || id("tax_authority_id").is_some_and(|authority| self.tax_authorities.contains(authority)))
            && number("tax_percentage").is_none_or(|n| n >= Decimal::ZERO && n <= Decimal::ONE_HUNDRED)
    }
}

/// Put one price in the schedule, its columns by the source's names.
fn add(conn: &rusqlite::Connection, key: Option<&str>, row: &ValueMap) -> Result<(), Error> {
    let Some((start, finish)) = bounds(&row["from_date"], &row["thru_date"]) else {
        return Ok(());
    };
    let text = |name: &str| field(row, name).unwrap_or_default();
    let tier = number(&row["min_quantity"]).unwrap_or_default().normalize().to_string();
    let narrows = NARROWS.map(|name| field(row, name));
    let precedence = narrows.iter().flatten().count();
    // the prices that could hold at once: one product, type, currency and tier, at one precedence
    let tier = serde_json::json!([
        text("product_id"),
        text("price_type_enum_id"),
        text("price_uom_id"),
        tier,
        precedence
    ])
    .to_string();
    conn.prepare_cached("INSERT INTO price_periods VALUES (?,?,?,?,?,?,?,?,?,?,?,?,0)")
        .map_err(db)?
        .execute(params![
            key, tier, start, finish, narrows[0], narrows[1], narrows[2], narrows[3], narrows[4], narrows[5],
            narrows[6], narrows[7]
        ])
        .map_err(db)?;
    Ok(())
}

impl Prices<'_> {
    /// The target's row with this row's key, when there is one: the same in every field, or not.
    fn installed(&self, m: &Mapping, row: &ValueMap) -> Result<Option<bool>, Error> {
        let fields: Vec<_> = row.keys().filter(|name| *name != "lastUpdatedStamp").cloned().collect();
        let keys: Vec<_> = m.table.key.iter().map(|part| camel(part)).collect();
        let mut found = None;
        self.target
            .rows(&m.entity, &fields, Some((&keys[0], &row[&keys[0]])), &mut |saved| {
                if keys.iter().all(|key| saved[key] == row[key]) {
                    found = Some(fields.iter().all(|name| same_value(&saved[name], &row[name])));
                }
                Ok(())
            })?;
        Ok(found)
    }
}

impl Mapper for Prices<'_> {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        let Some(prices) = mappings.iter().find(|m| m.name == PRICE) else {
            return Ok(());
        };
        self.facts = Facts::read(source, limit)?;
        let tx = journal.conn.transaction().map_err(db)?;
        tx.execute_batch(
            "DROP TABLE IF EXISTS temp.price_periods;
            DROP TABLE IF EXISTS temp.price_ids;
            CREATE TEMP TABLE price_periods (
                source_key TEXT, tier TEXT, start INTEGER, finish INTEGER,
                n0 TEXT, n1 TEXT, n2 TEXT, n3 TEXT, n4 TEXT, n5 TEXT, n6 TEXT, n7 TEXT, conflict INTEGER
            );
            CREATE INDEX temp.price_tier ON price_periods(tier,start);
            CREATE UNIQUE INDEX temp.price_key ON price_periods(source_key) WHERE source_key IS NOT NULL;
            CREATE TEMP TABLE price_ids (id TEXT PRIMARY KEY) WITHOUT ROWID;",
        )
        .map_err(db)?;
        let mut pages = Pages::new(&prices.table, limit);
        while let Some(page) = pages.next(source)? {
            for row in page {
                tx.prepare_cached("INSERT INTO price_ids VALUES (?)")
                    .map_err(db)?
                    .execute([field(&row, "product_price_id")])
                    .map_err(db)?;
                // one the rules refuse is not imported, so it is not in the way of another
                if self.facts.refusal(&row).is_none() {
                    add(&tx, Some(&encode(&prices.table.key(&row)?)?), &row)?;
                }
            }
        }
        let columns: Vec<String> = ["product_price_id", "product_id", "price_type_enum_id", "price_uom_id"]
            .into_iter()
            .chain(["min_quantity", "from_date", "thru_date"])
            .chain(NARROWS)
            .map(String::from)
            .collect();
        let fields: Vec<_> = columns.iter().map(|column| camel(column)).collect();
        self.target.rows(&prices.entity, &fields, None, &mut |saved| {
            // a price with an ID of the source's is compared as that price, not as another one
            let own = tx
                .prepare_cached("SELECT EXISTS(SELECT 1 FROM price_ids WHERE id=?)")
                .map_err(db)?
                .query_row([field(&saved, "productPriceId")], |r| r.get::<_, bool>(0))
                .map_err(db)?;
            if own {
                return Ok(());
            }
            let named = columns.iter().zip(&fields);
            add(
                &tx,
                None,
                &named
                    .map(|(column, field)| (column.clone(), saved[field].clone()))
                    .collect(),
            )
        })?;
        // `overlaps` of PricePolicy.js: an empty narrowing matches any value, so at one precedence two prices collide
        // unless both name a value and the values differ.
        let apart = (0..NARROWS.len())
            .map(|n| format!("(a.n{n} IS NULL OR b.n{n} IS NULL OR a.n{n}=b.n{n})"))
            .collect::<Vec<_>>()
            .join(" AND ");
        let meets = |other: &str| {
            format!(
                "a.source_key IS NOT NULL AND a.conflict=0 AND EXISTS (SELECT 1 FROM price_periods b WHERE b.tier=a.tier
                AND b.rowid<>a.rowid AND b.start<a.finish AND b.finish>a.start AND b.source_key IS {other} AND {apart})"
            )
        };
        tx.execute_batch(&format!(
            "UPDATE price_periods AS a SET conflict=1 WHERE {};
            UPDATE price_periods AS a SET conflict=2 WHERE {};",
            meets("NOT NULL"),
            meets("NULL")
        ))
        .map_err(db)?;
        tx.commit().map_err(db)
    }

    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        _: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        let key = m.table.key(source)?;
        if !key.iter().all(is_id) {
            return Ok(Outcome::Failed("invalid-price-key"));
        }
        let row = project_columns(source);
        if m.name == PRICE {
            if let Some(reason) = self.facts.refusal(source) {
                return Ok(Outcome::Failed(reason));
            }
        } else if m.name != RULE && journal.resolve(RULE, &key[..1])?.is_none() {
            return Ok(Outcome::Blocked {
                mapping: RULE.into(),
                key: key[..1].to_vec(),
            });
        }
        // Java and MR can install the same rule or price. An interrupted write of this set is the same row too.
        match self.installed(m, &row)? {
            Some(true) => return Ok(Outcome::Reconciled(key)),
            Some(false) => return Ok(Outcome::Failed("installed-row-differs")),
            None => {}
        }
        if m.name == PRICE {
            let conflict: Option<i64> = journal
                .conn
                .prepare_cached("SELECT conflict FROM price_periods WHERE source_key=?")
                .map_err(db)?
                .query_row([encode(&key)?], |r| r.get(0))
                .optional()
                .map_err(db)?;
            match conflict {
                Some(0) => {}
                Some(2) => return Ok(Outcome::Failed(INSTALLED_REASON)),
                _ => return Ok(Outcome::Failed("overlapping-prices")),
            }
        }
        Ok(Outcome::Write { key, row })
    }
}
