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

//! A read-only snapshot supplies all ownership evidence. Temp indexes are recreated at
//! every start, so a resume cannot mistake a previously imported role for source evidence.
use super::{
    db,
    overlap::Installed,
    shared::{camel, primary, project_columns, same_value, table, Pages},
    Journal, Mapper, Mapping, Outcome, SnapshotSource, Table,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::{params, Connection, OptionalExtension};

/// The cutoff in microseconds, and the target, whose installed rows (a holiday calendar both seed) are taken as theirs.
struct Owners<'a>(i64, &'a dyn Installed);

pub(super) fn prepare(as_of_us: i64, installed: &dyn Installed) -> (Vec<Mapping>, impl Mapper + '_) {
    let mappings = [
        ("mantle.work.effort.WorkEffort", table("work_effort", "work_effort_id",
            "universal_id source_reference_id parent_work_effort_id root_work_effort_id work_effort_type_enum_id purpose_enum_id visibility_enum_id resolution_enum_id work_type_enum_id owner_party_id product_store_id status_id status_flow_id priority send_notification_email percent_complete revision_number work_effort_name description location facility_id info_url shipment_method_enum_id estimated_start_date estimated_completion_date actual_start_date actual_completion_date recur_start_cron recur_limit recur_end_date all_day_start all_day_end estimated_work_time estimated_setup_time remaining_work_time actual_work_time actual_setup_time total_time_allowed estimated_work_duration actual_work_duration actual_break_duration time_uom_id actual_cost actual_client_cost total_client_cost_allowed cost_uom_id last_updated_stamp")),
        ("mantle.other.budget.Budget", table("budget", "budget_id",
            "budget_type_enum_id time_period_id sub_time_period_type_id status_id currency_uom_id description comments last_updated_stamp")),
        ("mantle.other.budget.BudgetItem", table("budget_item", "budget_id budget_item_seq_id",
            "budget_item_type_enum_id item_type_enum_id gl_account_id amount product_id quantity quantity_uom_id purpose justification sub_time_period_id last_updated_stamp")),
        ("mantle.other.budget.BudgetItemDetail", table("budget_item_detail", "budget_item_detail_id",
            "budget_id budget_item_seq_id facility_id asset_id amount product_id quantity last_updated_stamp")),
        ("mantle.other.budget.BudgetParty", table("budget_party", "budget_id party_id role_type_id",
            "last_updated_stamp")),
        ("mantle.other.budget.BudgetRevision", table("budget_revision", "budget_id revision_seq_id",
            "date_revised description last_updated_stamp")),
        ("mantle.other.budget.BudgetRevisionImpact", table("budget_revision_impact", "budget_id budget_item_seq_id revision_seq_id",
            "revised_amount add_delete_flag revision_reason last_updated_stamp")),
        ("mantle.other.tax.TaxStatement", table("tax_statement", "tax_statement_id",
            "time_period_id party_id party_relationship_id tax_authority_id form_id form_response_id last_updated_stamp")),
        ("mantle.order.return.ReturnHeader", table("return_header", "return_id",
            "status_id customer_party_id vendor_party_id payment_method_id use_single_refund_payment fin_account_id entry_date postal_contact_mech_id telecom_contact_mech_id facility_id shipment_method_enum_id carrier_party_id currency_uom_id supplier_rma_id visit_id system_message_remote_id display_id external_id origin_id last_updated_stamp")),
        ("mantle.order.return.ReturnItem", table("return_item", "return_id return_item_seq_id",
            "parent_item_seq_id return_reason_enum_id return_response_enum_id response_immediate item_type_enum_id product_id replacement_product_id description order_id order_item_seq_id status_id inventory_status_id return_quantity received_quantity return_price response_amount external_id response_date replacement_order_id fin_account_trans_id refund_payment_id last_updated_stamp")),
        ("mantle.order.return.ReturnItemBilling", table("return_item_billing", "return_id return_item_seq_id invoice_id invoice_item_seq_id",
            "asset_receipt_id quantity amount last_updated_stamp")),
        ("mantle.request.Request", table("request", "request_id",
            "request_type_enum_id request_category_id status_id request_name description priority request_date response_required_date request_resolution_enum_id root_work_effort_id facility_id product_store_id sales_channel_enum_id email_contact_mech_id maximum_amount_uom_id currency_uom_id filed_by_party_id visit_id last_updated_stamp")),
        ("mantle.request.requirement.Requirement", table("requirement", "requirement_id",
            "requirement_type_enum_id status_id facility_id deliverable_id asset_id product_id description requirement_start_date required_by_date estimated_budget quantity use_case reason last_updated_stamp")),
        ("mantle.product.receipt.AssetReceipt", table("asset_receipt", "asset_receipt_id",
            "asset_id product_id order_id order_item_seq_id shipment_id shipment_item_source_id shipment_package_seq_id invoice_id invoice_item_seq_id return_id return_item_seq_id work_effort_id received_by_user_id received_date item_description quantity_accepted quantity_rejected rejection_reason_enum_id acctg_trans_result_enum_id last_updated_stamp")),
        ("mantle.product.issuance.AssetIssuance", table("asset_issuance", "asset_issuance_id",
            "asset_id asset_reservation_id order_id order_item_seq_id shipment_id shipment_item_source_id product_id invoice_id invoice_item_seq_id return_id return_item_seq_id work_effort_id facility_id asset_maintenance_id issued_by_user_id issued_date quantity quantity_cancelled acctg_trans_result_enum_id last_updated_stamp")),
        ("mantle.product.asset.PhysicalInventory", table("physical_inventory", "physical_inventory_id",
            "physical_inventory_date status_id facility_id party_id comments last_updated_stamp")),
        ("mantle.product.asset.PhysicalInventoryCount", table("physical_inventory_count", "physical_inventory_count_id",
            "physical_inventory_id facility_id location_seq_id product_id lot_id count_date quantity_on_hand comments last_updated_stamp")),
        ("mantle.product.asset.AssetDetail", table("asset_detail", "asset_detail_id",
            "asset_id effective_date quantity_on_hand_diff available_to_promise_diff unit_cost asset_reservation_id other_asset_id shipment_id product_id order_id order_item_seq_id return_id return_item_seq_id work_effort_id asset_maintenance_id asset_issuance_id asset_receipt_id physical_inventory_id physical_inventory_count_id variance_reason_enum_id description acctg_trans_result_enum_id last_updated_stamp")),
        ("mantle.product.ProductReview", table("product_review", "product_review_id",
            "product_store_id product_id user_id status_id posted_anonymous posted_date_time product_rating product_review last_updated_stamp")),
        ("mantle.product.subscription.Subscription", table("subscription", "subscription_id",
            "subscription_type_enum_id subscription_resource_id subscriber_party_id deliver_to_contact_mech_id order_id order_item_seq_id product_id external_subscription_id resource_instance_id description from_date thru_date purchase_from_date purchase_thru_date available_time available_time_uom_id use_time use_time_uom_id use_count_limit last_updated_stamp")),
    ].into_iter().map(|(entity, table)| primary(entity, table)).collect();
    (mappings, Owners(as_of_us, installed))
}

pub(super) fn evidence() -> Vec<Table> {
    vec![
        table("party_role","party_id role_type_id",""),
        table("facility","facility_id","owner_party_id parent_facility_id"),
        table("time_period","time_period_id","party_id"),
        table("product_store","product_store_id","organization_party_id"),
        table("work_effort","work_effort_id","root_work_effort_id parent_work_effort_id owner_party_id facility_id work_effort_type_enum_id purpose_enum_id"),
        table("work_effort_party","work_effort_id party_id role_type_id from_date","thru_date"),
        table("request_party","request_id party_id role_type_id from_date","thru_date"),
        table("requirement_party","requirement_id party_id role_type_id from_date","thru_date"),
        table("asset","asset_id","owner_party_id facility_id"),
        table("order_header","order_id","product_store_id"),
        table("order_item","order_id order_item_seq_id","order_part_seq_id"),
        table("order_part","order_id order_part_seq_id","vendor_party_id"),
        table("shipment_route_segment","shipment_id shipment_route_segment_seq_id","destination_facility_id"),
        table("return_header","return_id","vendor_party_id customer_party_id"),
        table("budget","budget_id","time_period_id"),
        table("physical_inventory_count","physical_inventory_count_id","physical_inventory_id facility_id"),
        table("physical_inventory","physical_inventory_id","facility_id"),
        table("asset_receipt","asset_receipt_id","asset_id shipment_id"),
        table("asset_issuance","asset_issuance_id","asset_id facility_id"),
    ]
}

// Only pass static schema projections. Bind identifiers and instants, never build SQL from row values.
pub(super) fn index(
    inputs: Vec<Table>,
    source: &mut dyn SnapshotSource,
    journal: &mut Journal,
    limit: usize,
) -> Result<(), Error> {
    use rusqlite::types::Value as Sql;
    let tx = journal.conn.transaction().map_err(db)?;
    for input in inputs {
        // Every identifier below is a fixed member of the projection. No source values enter SQL.
        let table = source.table("public", &input.name, &input.columns, &input.key)?;
        let name = format!("d1_{}", input.name);
        let columns = input.columns.join(",");
        let marks = vec!["?"; input.columns.len()].join(",");
        tx.execute_batch(&format!(
            "DROP TABLE IF EXISTS temp.{name};
                CREATE TEMP TABLE {name}({columns});
                CREATE INDEX {name}_key ON {name}({})",
            input.key.join(",")
        ))
        .map_err(db)?;
        let mut add = tx
            .prepare(&format!("INSERT INTO {name} VALUES ({marks})"))
            .map_err(db)?;
        let mut pages = Pages::new(&table, limit);
        while let Some(rows) = pages.next(source)? {
            for row in &rows {
                // The status timeline never needs other fields' audit values in the temporary database.
                if input.name == "entity_audit_log"
                    && (row["changed_field_name"].as_str() != Some("statusId")
                        || !matches!(
                            row["changed_entity_name"].as_str(),
                            Some("Invoice" | "mantle.account.invoice.Invoice")
                        ))
                {
                    continue;
                }
                add.execute(rusqlite::params_from_iter(input.columns.iter().map(|key| {
                    match &row[key] {
                        Value::Timestamp(at) => Sql::Integer(at.as_microsecond()),
                        v => v.as_str().map_or(Sql::Null, |id| Sql::Text(id.into())),
                    }
                })))
                .map_err(db)?;
            }
        }
    }
    tx.commit().map_err(db)
}

impl Mapper for Owners<'_> {
    fn preflight(
        &mut self,
        _: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        index(evidence(), source, journal, limit)
    }

    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        _: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        let mut row = project_columns(source);
        let facts = Facts(&journal.conn, self.0);
        let field = |name: &str| source.get(name).and_then(Value::as_str);
        let mut nullable = false;
        let owner = match m.name.as_str() {
            "budget" | "tax_statement" => facts.period(field("time_period_id"))?,
            name if name.starts_with("budget_") => {
                let id = field("budget_id");
                let period = facts.lookup("SELECT time_period_id FROM d1_budget WHERE budget_id=?", id)?;
                facts.period(period.as_deref())?
            }
            name if name.starts_with("return_") => {
                let (vendor, customer): (Option<String>, Option<String>) = facts
                    .0
                    .query_row(
                        "SELECT vendor_party_id, customer_party_id FROM d1_return_header WHERE return_id=?",
                        [field("return_id")],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(db)?
                    .unwrap_or_default();
                let a = facts.internal(vendor.as_deref())?;
                let b = facts.internal(customer.as_deref())?;
                nullable = a.is_some() && b.is_some();
                if name == "return_header" {
                    row.insert("intercompany".into(), Value::string(if nullable { "Y" } else { "N" }));
                } else {
                    for (key, party) in [("returnVendorPartyId", a.clone()), ("returnCustomerPartyId", b.clone())] {
                        row.insert(key.into(), party.map_or(Value::Null, Value::string));
                    }
                }
                if nullable {
                    None
                } else {
                    a.or(b)
                }
            }
            "work_effort" => {
                nullable = matches!(field("work_effort_type_enum_id"), Some("WetTask" | "WetEvent"))
                    && !matches!(field("purpose_enum_id"), Some("WepProductionRun" | "WepMaintenance"))
                    && field("root_work_effort_id").is_none_or(|id| Some(id) == field("work_effort_id"))
                    && field("parent_work_effort_id").is_none();
                facts.work(field("work_effort_id"))?
            }
            "request" if field("request_type_enum_id") == Some("RqtHrCase") => {
                nullable = true;
                None
            }
            "request" => {
                // Unassigned intake has no organization; a request naming a store, facility or project whose owner is
                // not an internal organization (or is missing) is reported rather than imported as intake.
                nullable = ["product_store_id", "facility_id", "root_work_effort_id"]
                    .iter()
                    .all(|name| field(name).is_none());
                facts.request(
                    field("request_id"),
                    field("product_store_id"),
                    field("facility_id"),
                    field("root_work_effort_id"),
                )?
            }
            "requirement" => {
                let role = facts.role("requirement", field("requirement_id"))?;
                let facility = facts.facility(field("facility_id"))?;
                if role.is_some() && facility.is_some() && role != facility {
                    return Ok(Outcome::Failed("owner_conflict"));
                }
                role.or(facility)
            }
            "physical_inventory" => facts.facility(field("facility_id"))?,
            "physical_inventory_count" => {
                let facility = facts.lookup(
                    "SELECT facility_id FROM d1_physical_inventory WHERE physical_inventory_id=?",
                    field("physical_inventory_id"),
                )?;
                if field("facility_id").is_some() && field("facility_id") != facility.as_deref() {
                    return Ok(Outcome::Failed("inventory_facility_conflict"));
                }
                facts.facility(facility.as_deref())?
            }
            "asset_receipt"
                if field("asset_id").is_none()
                    && (!matches!(source.get("quantity_accepted"), Some(Value::Null) | None)
                        && !source["quantity_accepted"].as_decimal().is_some_and(|q| q.is_zero())
                        || !source
                            .get("quantity_rejected")
                            .and_then(Value::as_decimal)
                            .is_some_and(|q| q > Default::default())) =>
            {
                None
            }
            "asset_receipt" | "asset_issuance" | "asset_detail" => facts.stock(
                field("asset_id"),
                field("asset_receipt_id"),
                field("asset_issuance_id"),
                field("physical_inventory_id"),
                field("physical_inventory_count_id"),
            )?,
            "product_review" => facts.store(field("product_store_id"))?,
            "subscription" => {
                let store = facts.lookup(
                    "SELECT product_store_id FROM d1_order_header WHERE order_id=?",
                    field("order_id"),
                )?;
                if store.is_some() {
                    facts.store(store.as_deref())?
                } else if field("order_item_seq_id").is_none() {
                    let vendor: Option<String> = facts
                        .0
                        .query_row(
                            "SELECT CASE WHEN count(DISTINCT vendor_party_id)>1 THEN ? ELSE min(vendor_party_id) END
                         FROM d1_order_part WHERE order_id=?",
                            params![CONFLICT, field("order_id")],
                            |r| r.get(0),
                        )
                        .map_err(db)?;
                    if vendor.as_deref() == Some(CONFLICT) {
                        return Ok(Outcome::Failed("owner_conflict"));
                    }
                    facts.internal(vendor.as_deref())?
                } else {
                    let vendor:Option<String>=facts.0.query_row("SELECT p.vendor_party_id FROM d1_order_item i
                        JOIN d1_order_part p USING(order_id,order_part_seq_id) WHERE i.order_id=? AND i.order_item_seq_id=?",
                        params![field("order_id"),field("order_item_seq_id")],|r|r.get(0)).optional().map_err(db)?.flatten();
                    facts.internal(vendor.as_deref())?
                }
            }
            _ => return Err(Error::new("Unknown transaction owner mapping")),
        };
        if owner.as_deref() == Some(CONFLICT) {
            return Ok(Outcome::Failed("owner_conflict"));
        }
        if owner.is_none() && !nullable {
            return Ok(Outcome::Failed("owner_unknown"));
        }
        row.insert("organizationPartyId".into(), owner.map_or(Value::Null, Value::string));
        let key = m.table.key(source)?;
        // a record the target installed (Mantle and Java seed the same holidays) is the same one, or for review
        match installed_same(self.1, m, &key, &row)? {
            Some(true) => Ok(Outcome::Reconciled(key)),
            Some(false) => Ok(Outcome::Failed("installed-row-differs")),
            None => Ok(Outcome::Write { key, row }),
        }
    }
}

/// The target's row of the source key, when it has one: the same as `row` in each of its fields (blank as none, a number
/// by value), stamps aside, or not.
fn installed_same(
    installed: &dyn Installed,
    m: &Mapping,
    key: &[Value],
    row: &ValueMap,
) -> Result<Option<bool>, Error> {
    let keys: Vec<String> = m.table.key.iter().map(|part| camel(part)).collect();
    let fields: Vec<String> = row
        .keys()
        .filter(|name| !matches!(name.as_str(), "lastUpdatedStamp" | "createdStamp"))
        .cloned()
        .collect();
    let blank = |v: &Value| v.is_null() || v.as_str().is_some_and(str::is_empty);
    let mut found = None;
    installed.rows(&m.entity, &fields, Some((&keys[0], &key[0])), &mut |saved| {
        if keys.iter().zip(key).all(|(name, part)| same_value(&saved[name], part)) {
            let same = |name: &String| {
                let (a, b) = (&saved[name], &row[name]);
                (blank(a) && blank(b)) || same_value(a, b)
            };
            found = Some(fields.iter().all(same));
        }
        Ok(())
    })?;
    Ok(found)
}

// No source party ID can contain a NUL. Never store this marker in an entity or diagnostic.
pub(super) const CONFLICT: &str = "\0";
/// The tables of [`evidence`] in a journal, as of an instant in microseconds.
pub(super) struct Facts<'a>(pub(super) &'a Connection, pub(super) i64);
pub(super) type Owner = Result<Option<String>, Error>;
impl Facts<'_> {
    pub(super) fn lookup(&self, sql: &str, id: Option<&str>) -> Owner {
        let Some(id) = id else { return Ok(None) };
        Ok(self
            .0
            .query_row(sql, [id], |r| r.get(0))
            .optional()
            .map_err(db)?
            .flatten())
    }
    pub(super) fn internal(&self, id: Option<&str>) -> Owner {
        self.lookup(
            "SELECT party_id FROM d1_party_role WHERE party_id=? AND role_type_id='OrgInternal'",
            id,
        )
    }
    fn facility(&self, id: Option<&str>) -> Owner {
        let mut facility = id.map(String::from);
        let mut seen = std::collections::HashSet::new();
        while let Some(id) = facility {
            if !seen.insert(id.clone()) {
                return Ok(Some(CONFLICT.into()));
            }
            let owner = self.lookup("SELECT owner_party_id FROM d1_facility WHERE facility_id=?", Some(&id))?;
            if owner.is_some() {
                return self.internal(owner.as_deref());
            }
            facility = self.lookup(
                "SELECT parent_facility_id FROM d1_facility WHERE facility_id=?",
                Some(&id),
            )?;
        }
        Ok(None)
    }
    /// The one organization a request's own role, store, facility and project agree on.
    pub(super) fn request(
        &self,
        id: Option<&str>,
        store: Option<&str>,
        facility: Option<&str>,
        work: Option<&str>,
    ) -> Owner {
        let mut owners = vec![
            self.role("request", id)?,
            self.store(store)?,
            self.facility(facility)?,
            self.work(work)?,
        ];
        owners.retain(Option::is_some);
        owners.sort();
        owners.dedup();
        Ok(if owners.len() > 1 {
            Some(CONFLICT.into())
        } else {
            owners.pop().flatten()
        })
    }
    fn period(&self, id: Option<&str>) -> Owner {
        self.internal(
            self.lookup("SELECT party_id FROM d1_time_period WHERE time_period_id=?", id)?
                .as_deref(),
        )
    }
    fn store(&self, id: Option<&str>) -> Owner {
        self.internal(
            self.lookup(
                "SELECT organization_party_id FROM d1_product_store WHERE product_store_id=?",
                id,
            )?
            .as_deref(),
        )
    }
    fn role(&self, kind: &str, id: Option<&str>) -> Owner {
        let role = if kind != "work_effort" { "OrgInternal" } else { "Vendor" };
        let sql = format!(
            "SELECT DISTINCT a.party_id FROM d1_{kind}_party a JOIN d1_party_role p
             ON p.party_id=a.party_id AND p.role_type_id='OrgInternal'
             WHERE a.{kind}_id=? AND a.role_type_id=? AND a.from_date<=?3 AND (a.thru_date IS NULL OR a.thru_date>?3) LIMIT 2"
        );
        let mut statement = self.0.prepare(&sql).map_err(db)?;
        let ids = statement
            .query_map(params![id, role, self.1], |r| r.get(0))
            .map_err(db)?
            .collect::<Result<Vec<String>, _>>()
            .map_err(db)?;
        Ok(if ids.len() > 1 {
            Some(CONFLICT.into())
        } else {
            ids.into_iter().next()
        })
    }
    fn work(&self, id: Option<&str>) -> Owner {
        let mut work = id.map(String::from);
        let mut seen = std::collections::HashSet::new();
        let mut expected = None;
        while let Some(id) = work {
            if !seen.insert(id.clone()) {
                return Ok(Some(CONFLICT.into()));
            }
            let Some([root,parent,party,facility,kind,purpose])=self.0.query_row("SELECT root_work_effort_id,parent_work_effort_id,
              owner_party_id,facility_id,work_effort_type_enum_id,purpose_enum_id FROM d1_work_effort WHERE work_effort_id=?",
              [&id],|r|Ok([r.get::<_,Option<String>>(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?])).optional().map_err(db)? else{
                // a reference to work missing from the source: its owner is unknown, not in conflict
                return Ok(None)};
            if let Some(root) = root.filter(|r| *r != id) {
                if expected.as_ref().is_some_and(|want| *want != root) {
                    return Ok(Some(CONFLICT.into()));
                }
                expected = Some(root.clone());
                if parent.is_none() {
                    work = Some(root);
                    continue;
                }
            }
            if parent.is_some() {
                work = parent;
                continue;
            }
            if expected.as_ref().is_some_and(|want| *want != id) {
                return Ok(Some(CONFLICT.into()));
            }
            let owner = self.internal(party.as_deref())?;
            let alternate = if kind.as_deref() == Some("WetProject") {
                self.role("work_effort", Some(&id))?
            } else if matches!(purpose.as_deref(), Some("WepMaintenance" | "WepProductionRun"))
                || (party.is_none() && kind.as_deref() == Some("WetTask"))
            {
                self.facility(facility.as_deref())?
            } else {
                None
            };
            if owner.is_some() && alternate.is_some() && owner != alternate {
                return Ok(Some(CONFLICT.into()));
            }
            return Ok(owner.or(alternate));
        }
        Ok(None)
    }
    fn stock(
        &self,
        asset: Option<&str>,
        receipt: Option<&str>,
        issuance: Option<&str>,
        count: Option<&str>,
        line: Option<&str>,
    ) -> Owner {
        if receipt.is_some() && issuance.is_some() {
            let received = self.stock(asset, receipt, None, None, None)?;
            if received != self.stock(asset, None, issuance, None, None)? {
                return Ok(Some(CONFLICT.into()));
            }
        }
        let owner = self.internal(
            self.lookup("SELECT owner_party_id FROM d1_asset WHERE asset_id=?", asset)?
                .as_deref(),
        )?;
        let facility = if let Some(id) = issuance {
            if self
                .lookup(
                    "SELECT asset_id FROM d1_asset_issuance WHERE asset_issuance_id=?",
                    Some(id),
                )?
                .as_deref()
                != asset
            {
                return Ok(Some(CONFLICT.into()));
            }
            self.lookup(
                "SELECT facility_id FROM d1_asset_issuance WHERE asset_issuance_id=?",
                Some(id),
            )?
        } else if let Some(id) = receipt {
            if self
                .lookup(
                    "SELECT asset_id FROM d1_asset_receipt WHERE asset_receipt_id=?",
                    Some(id),
                )?
                .as_deref()
                != asset
            {
                return Ok(Some(CONFLICT.into()));
            }
            self.lookup("SELECT s.destination_facility_id FROM d1_asset_receipt r JOIN d1_shipment_route_segment s USING(shipment_id)
                WHERE r.asset_receipt_id=? AND s.destination_facility_id IS NOT NULL ORDER BY shipment_route_segment_seq_id DESC LIMIT 1",Some(id))?
        } else {
            None
        };
        let current = self.lookup("SELECT facility_id FROM d1_asset WHERE asset_id=?", asset)?;
        let location = facility.or_else(|| current.clone());
        if line.is_some() || count.is_some() {
            let header = self.lookup(
                "SELECT physical_inventory_id FROM d1_physical_inventory_count WHERE physical_inventory_count_id=?",
                line,
            )?;
            if line.is_some() && (header.is_none() || count.is_some() && header.as_deref() != count) {
                return Ok(Some(CONFLICT.into()));
            }
            let counted = self.lookup(
                "SELECT facility_id FROM d1_physical_inventory WHERE physical_inventory_id=?",
                header.as_deref().or(count),
            )?;
            let line_at = self.lookup(
                "SELECT facility_id FROM d1_physical_inventory_count WHERE physical_inventory_count_id=?",
                line,
            )?;
            if counted.is_none() || counted != current || counted != location || line_at.is_some() && line_at != counted
            {
                return Ok(Some(CONFLICT.into()));
            }
        }
        let at = self.facility(location.as_deref())?;
        if owner.is_some() && at.is_some() && owner != at {
            return Ok(Some(CONFLICT.into()));
        }
        Ok(owner.or(at))
    }
}
