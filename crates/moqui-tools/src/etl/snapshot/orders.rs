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

//! Reconstruct orders from seller evidence and preserve the original part and line keys.
//! The receiving seller retains the order ID. An order for one vendor is never combined
//! with another order, even if every shipment and payment reference matches.
use super::{
    shared::{digest, project_columns, table, text, Pages},
    Journal, Mapper, Mapping, Outcome, SnapshotSource, Table,
};
use moqui_core::l10n::iso_minor_digits;
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rust_decimal::{Decimal, RoundingStrategy};
use std::collections::{BTreeMap, BTreeSet};

const HEADER: &str = "mantle.order.OrderHeader";
const ITEM: &str = "mantle.order.OrderItem";
/// A recurring base's cadence, last order and auto-invoice, which Java kept on its header: an extension of the order in
/// MR (plans/archive/Data-Model-Review.md K5, 12 #2), a row for each header with a cadence, on the order that keeps the Java id.
const RECURRENCE: &str = "mantle.order.OrderRecurrence";
const RECURRENCE_MAPPING: &str = "order_recurrence";
/// The recurrence of an order Java's base split into: the lead's is written, another seller's order fails for review.
const RECURRENCE_SPLIT: &str = "recurrence_seller_split";
pub(super) fn definitions() -> Vec<(&'static str, Table)> {
    vec![
        ("mantle.order.OrderHeader",table("order_header","order_id",
            "order_name entry_date placed_date approved_date completed_date status_id processing_status_id order_revision currency_uom_id billing_account_id product_store_id sales_channel_enum_id terminal_id display_id external_id external_revision origin_id origin_url sync_status_id system_message_remote_id visit_id entered_by_party_id parent_order_id recur_cron_expression last_ordered_date recur_auto_invoice remaining_sub_total grand_total last_updated_stamp")),
        ("mantle.order.OrderPart",table("order_part","order_id order_part_seq_id",
            "parent_part_seq_id part_name status_id vendor_party_id customer_party_id other_party_order_id other_party_order_date facility_id carrier_party_id shipment_method_enum_id trade_term_enum_id settlement_term_id postal_contact_mech_id telecom_contact_mech_id tracking_number shipping_instructions may_split signature_required_enum_id gift_message is_gift is_new_customer part_total priority ship_after_date ship_before_date estimated_ship_date estimated_delivery_date estimated_pick_up_date valid_from_date valid_thru_date auto_cancel_date dont_cancel_set_date dont_cancel_set_user_id disable_promotions disable_shipping_calc disable_tax_calc reservation_auto_enum_id last_updated_stamp")),
        ("mantle.order.OrderItem",table("order_item","order_id order_item_seq_id",
            "order_part_seq_id parent_item_seq_id item_type_enum_id product_id product_feature_id other_party_product_id product_parameter_set_id item_description comments quantity quantity_uom_id quantity_cancelled selected_amount priority required_by_date unit_amount unit_list_price is_modified_price standard_cost external_item_seq_id from_asset_id product_price_id product_category_id is_promo promo_quantity promo_times_used store_promotion_id promo_code_id promo_code_text subscription_id fin_account_id fin_account_trans_id override_gl_account_id sales_opportunity_id source_reference_id source_percentage amount_already_included exempt_amount customer_reference_id tax_authority_id last_updated_stamp")),
        ("mantle.order.OrderPartContactMech",table("order_part_contact_mech","order_id order_part_seq_id contact_mech_purpose_id contact_mech_id",
            " last_updated_stamp")),
        ("mantle.order.OrderPartParty",table("order_part_party","order_id order_part_seq_id party_id role_type_id",
            "sequence_num last_updated_stamp")),
        ("mantle.order.OrderPartTerm",table("order_part_term","order_id order_part_seq_id settlement_term_id",
            " last_updated_stamp")),
        ("mantle.order.OrderItemParty",table("order_item_party","order_id order_item_seq_id party_id role_type_id",
            " last_updated_stamp")),
        ("mantle.order.OrderItemWorkEffort",table("order_item_work_effort","order_id order_item_seq_id work_effort_id",
            "required_work for_status_id last_updated_stamp")),
        ("mantle.order.OrderItemBilling",table("order_item_billing","order_item_billing_id",
            "order_id order_item_seq_id invoice_id invoice_item_seq_id asset_issuance_id asset_receipt_id shipment_id quantity amount last_updated_stamp")),
        ("mantle.shipment.ShipmentItemSource",table("shipment_item_source","shipment_item_source_id",
            "shipment_id product_id bin_location_number order_id order_item_seq_id return_id return_item_seq_id status_id quantity quantity_not_handled quantity_picked invoice_id invoice_item_seq_id last_updated_stamp")),
        ("mantle.order.OrderContent",table("order_content","order_content_id",
            "order_content_type_enum_id order_id order_item_seq_id party_id role_type_id content_location description content_date viewed_date user_id last_updated_stamp")),
    ]
}

pub(super) fn evidence() -> Vec<Table> {
    vec![
        table("party_role","party_id role_type_id",""),
        table("uom","uom_id","fraction_digits"),
        table("product_store","product_store_id","organization_party_id"),
        table("payment","payment_id","order_id order_part_seq_id order_item_seq_id from_party_id to_party_id amount_uom_id refund_for_payment_id status_id amount"),
        table("invoice","invoice_id","from_party_id"),
        table("shipment","shipment_id","from_party_id to_party_id"),
        table("shipment_route_segment","shipment_id shipment_route_segment_seq_id","origin_facility_id destination_facility_id"),
        table("facility","facility_id","owner_party_id parent_facility_id"),
        table("asset","asset_id","owner_party_id facility_id"),
        table("asset_issuance","asset_issuance_id","asset_id shipment_id shipment_item_source_id facility_id"),
        table("asset_receipt","asset_receipt_id","asset_id shipment_id shipment_item_source_id"),
        table("order_header","order_id","currency_uom_id product_store_id grand_total"),
        table("order_part","order_id order_part_seq_id","vendor_party_id customer_party_id parent_part_seq_id"),
        table("order_item","order_id order_item_seq_id","order_part_seq_id parent_item_seq_id item_type_enum_id quantity selected_amount unit_amount"),
    ]
}

fn number(v: &ValueMap, k: &str) -> Option<Decimal> {
    v.get(k).and_then(Value::as_decimal)
}
fn value(s: &str) -> Value {
    if s.is_empty() {
        Value::Null
    } else {
        Value::string(s.to_owned())
    }
}
fn order_id(id: &str, seller: &str) -> String {
    format!("JAVA_SO_{:.32}", digest(&[id, "\0", seller]))
}

#[derive(Default)]
struct Book {
    id: String,
    owner: String,
    buyer: String,
    subtotal: Decimal,
    total: Decimal,
    part: String,
}
#[derive(Default)]
struct Line {
    part: String,
    parent: String,
    amount: Decimal,
    eligible: bool,
    charge: bool,
    // Original line key, once for each target order. A part-specific allocation always wins.
    shares: Vec<(usize, Decimal)>,
}
/// A payment for a whole order, as evidence of who collected for it.
struct Collected {
    id: String,
    payee: (String, String, String),
    refunded: bool,
    amount: Option<Decimal>,
}
#[derive(Default)]
struct Order {
    currency: String,
    store: String,
    total: Option<Decimal>,
    parts: BTreeMap<String, (String, String, String)>,
    items: BTreeMap<String, Line>,
    collected: Vec<Collected>,
    /// Payee, payer and currency of the payments that say who collected ([`Order::settle_payees`]).
    payees: BTreeSet<(String, String, String)>,
    books: Vec<Book>,
    part_book: BTreeMap<String, usize>,
    /// Each part's total after the order's split: its own lines and the shares of order-level charges its seller's
    /// first part takes. Java's part_total has none of those charges.
    part_totals: BTreeMap<String, Decimal>,
    /// A line whose amount is past the decimal's range: the order fails as order_amount_overflow.
    overflow: bool,
    error: Option<&'static str>,
}
type Check<T> = Result<T, &'static str>;
fn sum(mut items: impl Iterator<Item = Decimal>) -> Check<Decimal> {
    items.try_fold(Decimal::ZERO, |a, b| a.checked_add(b).ok_or("allocation_overflow"))
}
pub(super) fn shares(amount: Decimal, weights: &[Decimal], digits: u32) -> Check<Vec<Decimal>> {
    let scale = Decimal::from(10u64.checked_pow(digits).ok_or("currency_precision_unknown")?);
    let total = sum(weights.iter().copied())?;
    let units = amount.abs().checked_mul(scale).ok_or("allocation_overflow")?;
    if total <= Decimal::ZERO || !units.fract().is_zero() {
        return Err("allocation_basis_invalid");
    }
    let mut whole = Vec::new();
    let mut remainders = Vec::new();
    for (index, w) in weights.iter().enumerate() {
        let product = units.checked_mul(*w).ok_or("allocation_overflow")?;
        let remainder = product % total;
        remainders.push((index, remainder));
        whole.push((product - remainder) / total);
    }
    remainders.sort_by_key(|(_, r)| std::cmp::Reverse(*r));
    let mut left = units - whole.iter().copied().sum::<Decimal>();
    for (index, _) in remainders {
        if left.is_zero() {
            break;
        }
        whole[index] += Decimal::ONE;
        left -= Decimal::ONE;
    }
    let divisor = if amount.is_sign_negative() { -scale } else { scale };
    Ok(whole.into_iter().map(|v| v / divisor).collect())
}
/// Java's `setScale` and `roundCurrency`: a half goes away from zero.
fn half_up(amount: Decimal, digits: u32) -> Decimal {
    amount.round_dp_with_strategy(digits, RoundingStrategy::MidpointAwayFromZero)
}
/// Java's `get#OrderItemTotal`: quantity by selected amount by unit amount, to 2 digits in any currency. A cancel takes
/// its quantity off `quantity` too, and an amount already included in the price (VAT) is in the line as it stands, so
/// neither is taken off again. `None` past the decimal's range.
fn line_total(row: &ValueMap) -> Option<Decimal> {
    let selected = number(row, "selected_amount")
        .filter(|d| !d.is_zero())
        .unwrap_or(Decimal::ONE);
    let quantity = number(row, "quantity").unwrap_or(Decimal::ONE);
    let unit = number(row, "unit_amount").unwrap_or_default();
    let total = quantity.checked_mul(selected)?.checked_mul(unit)?;
    Some(half_up(total, 2))
}
impl Order {
    /// Who collected: the payees of the live payments. One refunded in full says so only when nothing live does.
    fn settle_payees(&mut self, refunds: &BTreeMap<String, Decimal>) {
        let refunded = |p: &Collected| {
            let back = refunds.get(&p.id).copied().unwrap_or_default();
            p.refunded || p.amount.is_some_and(|amount| back > Decimal::ZERO && back >= amount)
        };
        let (refunded, live): (Vec<_>, Vec<_>) = std::mem::take(&mut self.collected).into_iter().partition(refunded);
        let evidence = if live.is_empty() { refunded } else { live };
        self.payees = evidence.into_iter().map(|p| p.payee).collect();
    }
    fn assign(&mut self, id: &str, proof: &Evidence) -> Check<()> {
        let internal = |s: &str| proof.internal.contains(s);
        let mut customer = None;
        let mut all_sales = true;
        let mut sellers = vec![];
        let mut buyers = BTreeMap::new();
        for (vendor, buyer, _) in self.parts.values() {
            let (owner, second) = if internal(vendor) {
                (
                    vendor.clone(),
                    if vendor != buyer && internal(buyer) {
                        buyer.clone()
                    } else {
                        String::new()
                    },
                )
            } else if internal(buyer) {
                all_sales = false;
                (buyer.clone(), String::new())
            } else {
                return Err("order_owner_unknown");
            };
            if let Some(prior) = buyers.insert(owner.clone(), second.clone()) {
                if prior != second {
                    return Err("order_buyer_conflict");
                }
            } else {
                sellers.push(owner);
            }
            if *customer.get_or_insert(buyer) != buyer {
                all_sales = false
            }
        }
        if sellers.is_empty() {
            let org = proof
                .stores
                .get(&self.store)
                .filter(|s| internal(s))
                .ok_or("order_owner_unknown")?;
            sellers.push(org.clone());
        }
        if sellers.len() > 1 {
            if !all_sales || customer.is_none_or(|s| s.is_empty()) || self.payees.len() > 1 {
                return Err("order_scope_conflict");
            }
            if let Some((party, payer, currency)) = self.payees.first() {
                let rank = sellers
                    .iter()
                    .position(|s| s == party)
                    .ok_or("group_recipient_conflict")?;
                if Some(payer) != customer || currency != &self.currency {
                    return Err("group_payment_conflict");
                }
                sellers.rotate_left(rank);
            }
        }
        for owner in sellers {
            let key = if self.books.is_empty() {
                id.to_owned()
            } else {
                order_id(id, &owner)
            };
            self.books.push(Book {
                id: key,
                buyer: buyers.remove(&owner).unwrap_or_default(),
                owner,
                ..Default::default()
            });
        }
        for (part, (seller, buyer, _)) in &self.parts {
            let owner = if internal(seller) { seller } else { buyer };
            let i = self
                .books
                .iter()
                .position(|b| b.owner == *owner)
                .ok_or("order_owner_unknown")?;
            self.part_book.insert(part.clone(), i);
            if self.books[i].part.is_empty() {
                self.books[i].part = part.clone();
            }
        }
        for (part, (_, _, parent)) in &self.parts {
            if !parent.is_empty() && self.part_book.get(parent) != self.part_book.get(part) {
                return Err("part_parent_conflict");
            }
        }
        let mut weights = vec![Decimal::ZERO; self.books.len()];
        let mut parts: BTreeMap<(usize, String), Decimal> = BTreeMap::new();
        for line in self.items.values_mut() {
            if line.part.is_empty() && self.books.len() > 1 {
                continue;
            }
            let i = if line.part.is_empty() {
                0
            } else {
                *self.part_book.get(&line.part).ok_or("order_part_unknown")?
            };
            line.shares.push((i, line.amount));
            let part = if line.part.is_empty() {
                self.books[i].part.clone()
            } else {
                line.part.clone()
            };
            let held = parts.entry((i, part)).or_default();
            *held = sum([*held, line.amount].into_iter())?;
            if line.eligible {
                weights[i] = sum([weights[i], line.amount].into_iter())?;
            }
            if !line.charge {
                self.books[i].subtotal = sum([self.books[i].subtotal, line.amount].into_iter())?;
            }
        }
        // Java's update#OrderPartTotal rounds each part to the currency, and the order is the sum of its parts.
        let digits = proof.currency_digits(&self.currency)?;
        for ((i, part), total) in parts {
            let total = half_up(total, digits);
            self.books[i].total = sum([self.books[i].total, total].into_iter())?;
            self.part_totals.insert(part, total);
        }
        for line in self.items.values_mut().filter(|r| r.shares.is_empty()) {
            if !line.charge || !line.parent.is_empty() {
                return Err("order_line_ambiguous");
            }
            for (i, amount) in shares(line.amount, &weights, digits)?.into_iter().enumerate() {
                if !weights[i].is_zero() {
                    line.shares.push((i, amount));
                    self.books[i].total = sum([self.books[i].total, amount].into_iter())?;
                    let held = self.part_totals.entry(self.books[i].part.clone()).or_default();
                    *held = sum([*held, amount].into_iter())?;
                }
            }
        }
        for line in self.items.values() {
            if !line.parent.is_empty()
                && self
                    .items
                    .get(&line.parent)
                    .is_none_or(|p| p.shares.len() != 1 || p.shares[0].0 != line.shares[0].0)
            {
                return Err("line_parent_conflict");
            }
        }
        if self.books.len() > 1 {
            let total = sum(self.books.iter().map(|b| b.total))?;
            if self.total != Some(total) {
                return Err("order_amount_conflict");
            }
        }
        Ok(())
    }
    /// The book of a line billed on an invoice the seller issued: a split charge line is the share of the
    /// issuing seller, any other line its own book.
    fn billed(&self, item: &str, issuer: &str) -> Check<usize> {
        match self.locate(item, "") {
            Err("item_reference_ambiguous") => self
                .items
                .get(item)
                .and_then(|line| {
                    line.shares
                        .iter()
                        .map(|&(i, _)| i)
                        .find(|&i| self.books[i].owner == issuer)
                })
                .ok_or("item_reference_ambiguous"),
            located => located,
        }
    }
    fn locate(&self, item: &str, part: &str) -> Check<usize> {
        if let Some(error) = self.error {
            return Err(error);
        }
        if !item.is_empty() {
            let line = self.items.get(item).ok_or("order_item_unknown")?;
            if line.shares.len() != 1 || (!part.is_empty() && part != line.part) {
                return Err("item_reference_ambiguous");
            }
            return Ok(line.shares[0].0);
        }
        if !part.is_empty() {
            return self.part_book.get(part).copied().ok_or("order_part_unknown");
        }
        if self.books.len() == 1 {
            Ok(0)
        } else {
            Err("order_reference_ambiguous")
        }
    }
}

#[derive(Default)]
struct Evidence {
    internal: BTreeSet<String>,
    digits: BTreeMap<String, u32>,
    stores: BTreeMap<String, String>,
    facilities: BTreeMap<String, (String, String)>,
    assets: BTreeMap<String, (String, String)>,
    stock: BTreeMap<String, Vec<Movement>>,
    destinations: BTreeMap<String, String>,
    endpoints: BTreeMap<String, (String, String)>,
    routes: BTreeMap<String, (String, String)>,
    /// Each invoice's issuer, which says which seller a split charge line billed on it belongs to.
    invoices: BTreeMap<String, String>,
}

struct Movement {
    shipment: String,
    asset: String,
    // A receipt uses the last destination, an issue its recorded facility.
    issue_at: Option<String>,
}

impl Evidence {
    /// The digits of a currency as Java's `roundCurrency` has them: its `Uom`'s, which Java's own data leaves empty, else
    /// the ISO currency's.
    fn currency_digits(&self, currency: &str) -> Check<u32> {
        match self.digits.get(currency) {
            Some(digits) => Ok(*digits),
            None => u32::try_from(iso_minor_digits(currency)).map_err(|_| "currency_precision_unknown"),
        }
    }

    fn facility<'a>(&'a self, mut id: &'a str) -> Check<Option<&'a String>> {
        let mut seen = BTreeSet::new();
        while !id.is_empty() {
            if !seen.insert(id) {
                return Err("shipment_facility_conflict");
            }
            let (owner, parent) = self.facilities.get(id).ok_or("shipment_facility_unknown")?;
            if !owner.is_empty() {
                return Ok(self.internal.get(owner));
            }
            id = parent;
        }
        Ok(None)
    }

    fn stock_owner(&self, source: &str, shipment: &str) -> Check<Option<&String>> {
        let mut resolved = None;
        for movement in self.stock.get(source).into_iter().flatten() {
            if !movement.shipment.is_empty() && movement.shipment != shipment {
                return Err("shipment_source_conflict");
            }
            let asset = self.assets.get(&movement.asset);
            let owner = asset.and_then(|(party, _)| self.internal.get(party));
            let at = movement
                .issue_at
                .as_ref()
                .or_else(|| self.destinations.get(shipment))
                .filter(|id| !id.is_empty())
                .or_else(|| asset.map(|(_, id)| id));
            let facility = at.map(|id| self.facility(id)).transpose()?.flatten();
            if owner.is_some() && facility.is_some() && owner != facility {
                return Err("stock_owner_conflict");
            }
            let org = owner.or(facility).ok_or("stock_owner_unknown")?;
            if resolved.replace(org).is_some_and(|old| old != org) {
                return Err("stock_owner_conflict");
            }
        }
        Ok(resolved)
    }
}

#[derive(Default)]
pub(super) struct Orders {
    orders: BTreeMap<String, Order>,
    proof: Evidence,
}

impl Orders {
    /// A header-only reference has no line evidence to choose among split sellers.
    pub(super) fn header_scope(&self, id: &str) -> Result<(Value, Value), &'static str> {
        let order = self.orders.get(id).ok_or("order_unknown")?;
        let b = &order.books[order.locate("", "")?];
        Ok((value(&b.owner), value(&b.buyer)))
    }
    pub(super) fn load(source: &mut dyn SnapshotSource, limit: usize) -> Result<Self, Error> {
        let mut plan = Self::default();
        let p = &mut plan.proof;
        let mut refunds: BTreeMap<String, Decimal> = BTreeMap::new();
        for t in evidence() {
            let t = source.table("public", &t.name, &t.columns, &t.key)?;
            let mut pages = Pages::new(&t, limit);
            while let Some(page) = pages.next(source)? {
                for row in page {
                    let f = |k| text(&row, k).to_owned();
                    match t.name.as_str() {
                        "party_role" => {
                            if f("role_type_id") == "OrgInternal" {
                                p.internal.insert(f("party_id"));
                            }
                        }
                        "invoice" => {
                            p.invoices.insert(f("invoice_id"), f("from_party_id"));
                        }
                        "uom" => {
                            if let Some(n) = match &row["fraction_digits"] {
                                Value::I32(v) => u32::try_from(*v).ok(),
                                Value::I64(v) => u32::try_from(*v).ok(),
                                v => v.as_decimal().and_then(|n| u32::try_from(n).ok()),
                            } {
                                p.digits.insert(f("uom_id"), n);
                            }
                        }
                        "product_store" => {
                            p.stores.insert(f("product_store_id"), f("organization_party_id"));
                        }
                        "facility" => {
                            p.facilities
                                .insert(f("facility_id"), (f("owner_party_id"), f("parent_facility_id")));
                        }
                        "asset" => {
                            p.assets.insert(f("asset_id"), (f("owner_party_id"), f("facility_id")));
                        }
                        "asset_issuance" | "asset_receipt" => {
                            let source = f("shipment_item_source_id");
                            if !source.is_empty() {
                                p.stock.entry(source).or_default().push(Movement {
                                    shipment: f("shipment_id"),
                                    asset: f("asset_id"),
                                    issue_at: (t.name == "asset_issuance").then(|| f("facility_id")),
                                });
                            }
                        }
                        "shipment" => {
                            p.endpoints
                                .insert(f("shipment_id"), (f("from_party_id"), f("to_party_id")));
                        }
                        "shipment_route_segment" => {
                            let end = f("destination_facility_id");
                            if !end.is_empty() {
                                p.destinations.insert(f("shipment_id"), end.clone());
                            }
                            p.routes
                                .entry(f("shipment_id"))
                                .and_modify(|r| r.1.clone_from(&end))
                                .or_insert((f("origin_facility_id"), end));
                        }
                        "payment" => {
                            // a payment that moved nothing is no evidence of who collected, or of a refund
                            if matches!(text(&row, "status_id"), "PmntDeclined" | "PmntVoid" | "PmntCancelled") {
                                continue;
                            }
                            let amount = number(&row, "amount");
                            let original = f("refund_for_payment_id");
                            if !original.is_empty() {
                                let back = refunds.entry(original).or_default();
                                *back = back.saturating_add(amount.unwrap_or_default());
                            } else if !f("order_id").is_empty()
                                && f("order_part_seq_id").is_empty()
                                && f("order_item_seq_id").is_empty()
                            {
                                plan.orders.entry(f("order_id")).or_default().collected.push(Collected {
                                    id: f("payment_id"),
                                    payee: (f("to_party_id"), f("from_party_id"), f("amount_uom_id")),
                                    refunded: text(&row, "status_id") == "PmntRefunded",
                                    amount,
                                });
                            }
                        }
                        "order_header" => {
                            let order = plan.orders.entry(f("order_id")).or_default();
                            order.currency = f("currency_uom_id");
                            order.store = f("product_store_id");
                            order.total = number(&row, "grand_total");
                        }
                        "order_part" => {
                            plan.orders.entry(f("order_id")).or_default().parts.insert(
                                f("order_part_seq_id"),
                                (f("vendor_party_id"), f("customer_party_id"), f("parent_part_seq_id")),
                            );
                        }
                        "order_item" => {
                            // a line past the decimal's range fails its own order, never the projection of the others
                            let Some(amount) = line_total(&row) else {
                                plan.orders.entry(f("order_id")).or_default().overflow = true;
                                continue;
                            };
                            let charge = matches!(
                                f("item_type_enum_id").as_str(),
                                "ItemDiscount"
                                    | "ItemPromoDiscount"
                                    | "ItemDiscountAppease"
                                    | "ItemShipping"
                                    | "ItemShippingOther"
                                    | "ItemFee"
                                    | "ItemMiscCharge"
                            );
                            let eligible = matches!(
                                f("item_type_enum_id").as_str(),
                                "ItemProduct"
                                    | "ItemServiceProduct"
                                    | "ItemRental"
                                    | "ItemReplacement"
                                    | "ItemInventory"
                                    | "ItemAsset"
                                    | "ItemExpSupplies"
                            ) && amount > Decimal::ZERO
                                && f("parent_item_seq_id").is_empty();
                            let line = Line {
                                part: f("order_part_seq_id"),
                                parent: f("parent_item_seq_id"),
                                amount,
                                eligible,
                                charge,
                                shares: vec![],
                            };
                            plan.orders
                                .entry(f("order_id"))
                                .or_default()
                                .items
                                .insert(f("order_item_seq_id"), line);
                        }
                        _ => unreachable!(),
                    }
                }
            }
        }
        for (id, order) in &mut plan.orders {
            order.settle_payees(&refunds);
            order.error = if order.overflow {
                Some("order_amount_overflow")
            } else {
                order.assign(id, p).err()
            };
        }
        Ok(plan)
    }

    /// The organizations that dispatch and receive a shipment: those of its first origin and last destination facility,
    /// else its internal parties, as `operators` of ShipmentSources.js has them. Empty for none.
    pub(super) fn operators(&self, shipment: &str) -> Check<(String, String)> {
        let Some((from, to)) = self.proof.endpoints.get(shipment) else {
            return Err("shipment_unknown");
        };
        let route = self.proof.routes.get(shipment);
        let org = |party: &String| self.proof.internal.get(party).cloned().unwrap_or_default();
        let operator = |facility: Option<&String>, fallback: &String| -> Check<String> {
            if let Some(id) = facility.filter(|s| !s.is_empty()) {
                return Ok(self.proof.facility(id)?.cloned().unwrap_or_default());
            }
            Ok(org(fallback))
        };
        Ok((operator(route.map(|p| &p.0), from)?, operator(route.map(|p| &p.1), to)?))
    }

    /// The organizations of a shipment line that `java-orders` writes, as `owners` of ShipmentSources.js reads them:
    /// its seller and stock owner where internal, its dispatch and receipt organizations. `None` for a line the set
    /// fails or leaves out.
    pub(super) fn line_owners(&self, line: &ValueMap) -> Option<Vec<String>> {
        let order = self.orders.get(text(line, "order_id"))?;
        let item = text(line, "order_item_seq_id");
        let i = order.locate(item, "").ok()?;
        let part = match order.items.get(item) {
            Some(found) if !found.part.is_empty() => &found.part,
            _ if order.parts.len() == 1 => &order.books[i].part,
            _ => return None,
        };
        let (seller, _, _) = order.parts.get(part)?;
        let mut row = ValueMap::default();
        self.source(line, &mut row, part, seller).ok()?;
        let internal = |name: &str| text(&row, name).to_owned();
        let parties = ["vendorPartyId", "stockOwnerPartyId"]
            .map(|name| self.proof.internal.get(text(&row, name)).cloned().unwrap_or_default());
        let operators = ["dispatchOrganizationPartyId", "receiptOrganizationPartyId"].map(internal);
        Some(
            parties
                .into_iter()
                .chain(operators)
                .filter(|id| !id.is_empty())
                .collect(),
        )
    }

    fn source(&self, source: &ValueMap, row: &mut ValueMap, part: &str, vendor: &str) -> Check<()> {
        let shipment = text(source, "shipment_id");
        let (dispatch, receipt) = self.operators(shipment)?;
        let owner = self
            .proof
            .stock_owner(text(source, "shipment_item_source_id"), shipment)?
            .cloned()
            .or_else(|| self.proof.internal.get(vendor).cloned())
            .unwrap_or_else(|| {
                if dispatch.is_empty() {
                    receipt.clone()
                } else {
                    dispatch.clone()
                }
            });
        if owner.is_empty() {
            return Err("stock_owner_unknown");
        }
        row.insert("orderPartSeqId".into(), value(part));
        row.insert("vendorPartyId".into(), value(vendor));
        row.insert("stockOwnerPartyId".into(), value(&owner));
        row.insert("dispatchOrganizationPartyId".into(), value(&dispatch));
        row.insert("receiptOrganizationPartyId".into(), value(&receipt));
        Ok(())
    }
}

pub(super) fn prepare(source: &mut dyn SnapshotSource, limit: usize) -> Result<(Vec<Mapping>, Orders), Error> {
    let plan = Orders::load(source, limit)?;
    let mut mappings = vec![];
    let width = plan
        .orders
        .values()
        .map(|o| o.books.len())
        .max()
        .unwrap_or_default()
        .max(1);
    for (entity, t) in definitions() {
        let copies = if matches!(entity, HEADER | ITEM) { width } else { 1 };
        for n in 0..copies {
            let name = if n == 0 {
                t.name.clone()
            } else {
                format!("{}_seller_{}", t.name, n + 1)
            };
            mappings.push(Mapping {
                name,
                entity: entity.into(),
                role: n.to_string(),
                table: t.clone(),
            });
        }
    }
    for n in 0..width {
        mappings.push(Mapping {
            name: if n == 0 {
                RECURRENCE_MAPPING.into()
            } else {
                format!("{RECURRENCE_MAPPING}_seller_{}", n + 1)
            },
            entity: RECURRENCE.into(),
            role: format!("recurrence:{n}"),
            table: table(
                "order_header",
                "order_id",
                "recur_cron_expression last_ordered_date recur_auto_invoice last_updated_stamp",
            ),
        });
    }
    Ok((mappings, plan))
}
fn stamp(row: &mut ValueMap, b: &Book) {
    row.insert("organizationPartyId".into(), value(&b.owner));
    row.insert("buyerOrganizationPartyId".into(), value(&b.buyer));
}
impl Mapper for Orders {
    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        _: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        let mut row = project_columns(source);
        let mut key = m.table.key(source)?;
        let id = text(source, "order_id");
        let part = text(source, "order_part_seq_id");
        let item = text(source, "order_item_seq_id");
        let Some(order) = self.orders.get(id) else {
            return Ok(if id.is_empty() {
                Outcome::Excluded("not_order_linked")
            } else {
                Outcome::Failed("order_unknown")
            });
        };
        let recurrence = m.role.strip_prefix("recurrence:");
        // only a base has a recurrence: a header without a cadence has none to lose, even when the order fails
        if recurrence.is_some() && !source.get("recur_cron_expression").is_some_and(super::shared::is_id) {
            return Ok(Outcome::Excluded("not_recurring"));
        }
        if let Some(reason) = order.error {
            return Ok(Outcome::Failed(reason));
        }
        if let Some(slot) = recurrence {
            // it stays with the order that kept the Java id, after its header
            let slot = slot
                .parse::<usize>()
                .map_err(|_| Error::new("Invalid recurrence output slot"))?;
            if slot > 0 {
                // a base sold by two sellers: its other sellers' orders are named for review, never left recurring unseen
                return Ok(if order.books.get(slot).is_some() {
                    Outcome::Failed(RECURRENCE_SPLIT)
                } else {
                    Outcome::Excluded("no_sibling")
                });
            }
            let parent = vec![value(id)];
            if journal.resolve("order_header", &parent)?.is_none() {
                return Ok(Outcome::Blocked {
                    mapping: "order_header".into(),
                    key: parent,
                });
            }
            let Some(lead) = order.books.first() else {
                return Ok(Outcome::Excluded("no_sibling"));
            };
            let target = value(&lead.id);
            row.insert("orderId".into(), target.clone());
            return Ok(Outcome::Write { row, key: vec![target] });
        }
        let slot = m
            .role
            .parse::<usize>()
            .map_err(|_| Error::new("Invalid order output slot"))?;
        let index = match m.entity.as_str() {
            HEADER => {
                let Some(book) = order.books.get(slot) else {
                    return Ok(Outcome::Excluded("no_sibling"));
                };
                // the recurrence is the order's OrderRecurrence (RECURRENCE_MAPPING), no longer fields of its header
                for field in ["recurCronExpression", "lastOrderedDate", "recurAutoInvoice"] {
                    row.shift_remove(field);
                }
                stamp(&mut row, book);
                if order.books.len() > 1 {
                    row.insert("grandTotal".into(), Value::Decimal(book.total));
                    row.insert("remainingSubTotal".into(), Value::Decimal(book.subtotal));
                }
                if slot > 0 {
                    row.insert("leadOrderId".into(), value(id));
                    for field in [
                        "displayId",
                        "externalId",
                        "externalRevision",
                        "originId",
                        "originUrl",
                        "syncStatusId",
                        "systemMessageRemoteId",
                        "productStoreId",
                        "visitId",
                        "billingAccountId",
                        "parentOrderId",
                        "orderName",
                    ] {
                        row.insert(field.into(), Value::Null);
                    }
                }
                slot
            }
            ITEM => {
                let line = &order.items[item];
                let Some(&(i, amount)) = line.shares.get(slot) else {
                    return Ok(Outcome::Excluded("no_allocation"));
                };
                if part.is_empty() && order.books.len() > 1 {
                    row.insert("orderPartSeqId".into(), value(&order.books[i].part));
                    row.insert("quantity".into(), Value::Decimal(Decimal::ONE));
                    row.insert("quantityCancelled".into(), Value::Null);
                    row.insert("selectedAmount".into(), Value::Null);
                    row.insert("amountAlreadyIncluded".into(), Value::Null);
                    row.insert("unitAmount".into(), Value::Decimal(amount));
                }
                stamp(&mut row, &order.books[i]);
                i
            }
            _ => {
                let located = if m.name == "order_item_billing" && part.is_empty() {
                    let issuer = self
                        .proof
                        .invoices
                        .get(text(source, "invoice_id"))
                        .cloned()
                        .unwrap_or_default();
                    order.billed(item, &issuer)
                } else {
                    order.locate(item, part)
                };
                let i = match located {
                    Ok(i) => i,
                    Err(reason) => return Ok(Outcome::Failed(reason)),
                };
                // a shipment line has its own two organizations, set below
                if m.name != "shipment_item_source" {
                    stamp(&mut row, &order.books[i]);
                }
                if m.name == "order_part" && order.books.len() > 1 {
                    let total = order.part_totals.get(part).copied().unwrap_or_default();
                    row.insert("partTotal".into(), Value::Decimal(total));
                }
                if m.name == "shipment_item_source" {
                    let p = match order.items.get(item) {
                        Some(line) if !line.part.is_empty() => &line.part,
                        _ if order.parts.len() == 1 => &order.books[i].part,
                        _ => return Ok(Outcome::Failed("shipment_part_unknown")),
                    };
                    let Some((seller, _, _)) = order.parts.get(p) else {
                        return Ok(Outcome::Failed("shipment_part_unknown"));
                    };
                    if let Err(reason) = self.source(source, &mut row, p, seller) {
                        return Ok(Outcome::Failed(reason));
                    }
                }
                i
            }
        };
        if m.entity != HEADER || slot > 0 {
            let name = if index == 0 || m.entity == HEADER {
                "order_header".into()
            } else {
                format!("order_header_seller_{}", index + 1)
            };
            let parent = vec![value(id)];
            if journal.resolve(&name, &parent)?.is_none() {
                return Ok(Outcome::Blocked {
                    mapping: name,
                    key: parent,
                });
            }
        }
        let target = value(&order.books[index].id);
        if m.table.key[0] == "order_id" {
            key[0] = target.clone();
        }
        row.insert("orderId".into(), target);
        Ok(Outcome::Write { row, key })
    }
}

// The owner and payment sets may be resumed independently of the order set. Reconstruct
// the same deterministic seller keys from the frozen source, never from the live target.
struct Routed<M> {
    base: M,
    plan: Orders,
    payments: bool,
    /// The shared payments taken through a gateway, by id, with the captures it made of each.
    shared: BTreeMap<String, Shared>,
}

/// A payment for the orders of several sellers that goes through a gateway: it moves once for each capture, as
/// `movements` of PaymentOrganizations.js has it.
struct Shared {
    payment: ValueMap,
    /// Its successful captures (`PgoCapture`, `PgoAuthAndCapture`), by response id: amount and currency.
    captures: BTreeMap<String, (Option<Decimal>, String)>,
}

/// Why a shared payment's captures are no movements: its payment was voided, cancelled or declined (they are left out and
/// the payment stays as Java had it), or they are wrong together (each fails, and the payment's own leg with them, for
/// review: never its whole amount).
enum Captures {
    Untaken,
    Fail(&'static str),
}

impl Shared {
    /// The captures checked together, before any of them moves: one currency, the payment's; each above zero; no more
    /// than the payment, and all of it once Java took it.
    fn check(&self) -> Result<(), Captures> {
        if self.captures.is_empty() {
            return Ok(());
        }
        let payment = &self.payment;
        if matches!(
            text(payment, "status_id"),
            "PmntVoid" | "PmntCancelled" | "PmntDeclined"
        ) {
            return Err(Captures::Untaken);
        }
        let currency = text(payment, "amount_uom_id");
        if self.captures.values().any(|(_, uom)| uom != currency) {
            return Err(Captures::Fail("capture_currency_conflict"));
        }
        let gross = self.captures.values().try_fold(Decimal::ZERO, |sum, (amount, _)| {
            amount
                .filter(|amount| *amount > Decimal::ZERO)
                .and_then(|amount| sum.checked_add(amount))
        });
        let Some(gross) = gross else {
            return Err(Captures::Fail("capture_amount_invalid"));
        };
        let whole = number(payment, "amount").unwrap_or_default();
        if gross > whole {
            return Err(Captures::Fail("capture_exceeds_payment"));
        }
        if !UNTAKEN.contains(&text(payment, "status_id")) && gross != whole {
            return Err(Captures::Fail("capture_amount_conflict"));
        }
        Ok(())
    }
}

/// Java posted, filed or reconciled a payment once, which several captures leave unknown.
fn settled(leg: &ValueMap) -> bool {
    leg.contains_key("acctgTransId")
        || leg.contains_key("paymentMethodFileId")
        || leg.get("reconcileStatusId").and_then(Value::as_str) != Some("PmtrNot")
}

/// Statuses of a payment whose money its gateway has not taken.
const UNTAKEN: [&str; 6] = [
    "PmntProposed",
    "PmntPromised",
    "PmntAuthorized",
    "PmntDeclined",
    "PmntCancelled",
    "PmntVoid",
];
pub(super) fn routed<M: Mapper>(
    (mut mappings, base): (Vec<Mapping>, M),
    source: &mut dyn SnapshotSource,
    limit: usize,
) -> Result<(Vec<Mapping>, impl Mapper), Error> {
    let header = table("order_header", "order_id", "");
    let t = source.table("public", &header.name, &header.columns, &header.key)?;
    let plan = if source.count(&t)? == 0 {
        Orders::default()
    } else {
        Orders::load(source, limit)?
    };
    let payments = mappings.iter().any(|m| m.name == "payment");
    if payments {
        let side = mappings
            .iter()
            .find(|m| m.name == "payment_in")
            .ok_or_else(|| Error::new("Missing payment receipt mapping"))?
            .clone();
        for slot in 1..plan.orders.values().map(|o| o.books.len()).max().unwrap_or_default() {
            mappings.push(Mapping {
                name: format!("payment_seller_{}", slot + 1),
                role: slot.to_string(),
                ..side.clone()
            });
        }
    }
    Ok((
        mappings,
        Routed {
            base,
            plan,
            payments,
            shared: BTreeMap::new(),
        },
    ))
}

impl Orders {
    /// Whether a payment is one for the orders of several sellers (`isGroupPayment`).
    fn shares(&self, payment: &ValueMap) -> bool {
        ["order_part_seq_id", "order_item_seq_id", "refund_for_payment_id"]
            .iter()
            .all(|name| text(payment, name).is_empty())
            && self
                .orders
                .get(text(payment, "order_id"))
                .is_some_and(|order| order.books.len() > 1)
    }
    fn route(&self, source: &ValueMap, row: &mut ValueMap, payment: bool) -> Check<()> {
        let id = text(source, "order_id");
        if id.is_empty() {
            return Ok(());
        }
        let order = self.orders.get(id).ok_or("order_unknown")?;
        if let Some(reason) = order.error {
            return Err(reason);
        }
        let part = text(source, "order_part_seq_id");
        let item = text(source, "order_item_seq_id");
        if payment && part.is_empty() && item.is_empty() && order.books.len() > 1 {
            if self.shares(source) {
                row.insert("isGroupPayment".into(), value("Y"));
            }
            return Ok(());
        }
        let index = order.locate(item, part)?;
        row.insert("orderId".into(), value(&order.books[index].id));
        Ok(())
    }
    fn billing(&self, j: &Journal, payment: &str, invoice: &str) -> Result<Check<Option<(&Book, usize)>>, Error> {
        use super::db;
        use rusqlite::OptionalExtension;
        let id: Option<String> = j
            .conn
            .query_row(
                "SELECT order_id FROM d1_payment WHERE payment_id=? AND order_id IS NOT NULL
            AND order_part_seq_id IS NULL AND order_item_seq_id IS NULL AND refund_for_payment_id IS NULL",
                [payment],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)?;
        let Some((id, order)) = id
            .as_ref()
            .and_then(|id| self.orders.get(id).map(|o| (id, o)))
            .filter(|(_, o)| o.books.len() > 1)
        else {
            return Ok(Ok(None));
        };
        let mut query = j
            .conn
            .prepare(
                "SELECT b.order_id,b.order_item_seq_id,i.from_party_id,i.to_party_id=p.from_party_id
            AND i.invoice_type_enum_id='InvoiceSales' AND i.currency_uom_id=p.amount_uom_id AND l.invoice_id IS NOT NULL
            FROM d1_order_item_billing b JOIN d1_invoice i USING(invoice_id) JOIN d1_payment p ON p.payment_id=?
            LEFT JOIN d1_invoice_item l ON l.invoice_id=b.invoice_id AND l.invoice_item_seq_id=b.invoice_item_seq_id
            WHERE b.invoice_id=?",
            )
            .map_err(db)?;
        let mut rows = query.query([payment, invoice]).map_err(db)?;
        let mut seller = None;
        while let Some(r) = rows.next().map_err(db)? {
            let field = |i: usize| r.get::<_, Option<String>>(i).map(Option::unwrap_or_default).map_err(db);
            let Ok(index) = order.billed(&field(1)?, &field(2)?) else {
                return Ok(Err("seller_billing_unknown"));
            };
            let book = &order.books[index];
            if field(0)? != *id
                || field(2)? != book.owner
                || r.get::<_, Option<bool>>(3).map_err(db)? != Some(true)
                || seller.is_some_and(|(_, i)| i != index)
            {
                return Ok(Err("seller_billing_conflict"));
            }
            seller = Some((book, index));
        }
        Ok(seller.map(Some).ok_or("seller_billing_unknown"))
    }
}
impl<M> Routed<M> {
    /// The shared gateway payments of the source and their captures, read before the first write.
    fn shared_captures(
        &self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        limit: usize,
    ) -> Result<BTreeMap<String, Shared>, Error> {
        let of = |name: &str| {
            mappings
                .iter()
                .find(|m| m.name == name)
                .map(|m| m.table.clone())
                .ok_or_else(|| Error::new(format!("Missing mapping {name}")))
        };
        let mut shared = BTreeMap::new();
        let payments = of("payment")?;
        let mut pages = Pages::new(&payments, limit);
        while let Some(page) = pages.next(source)? {
            for row in page {
                if self.plan.shares(&row) && !text(&row, "payment_gateway_config_id").is_empty() {
                    let id = text(&row, "payment_id").to_owned();
                    shared.insert(
                        id,
                        Shared {
                            payment: row,
                            captures: BTreeMap::new(),
                        },
                    );
                }
            }
        }
        if shared.is_empty() {
            return Ok(shared);
        }
        let responses = of("payment_gateway_response")?;
        let mut pages = Pages::new(&responses, limit);
        while let Some(page) = pages.next(source)? {
            for row in page {
                if let Some(payment) = shared.get_mut(text(&row, "payment_id")) {
                    if is_capture(&row) {
                        payment.captures.insert(
                            text(&row, "payment_gateway_response_id").to_owned(),
                            (number(&row, "amount"), text(&row, "amount_uom_id").to_owned()),
                        );
                    }
                }
            }
        }
        Ok(shared)
    }

    /// One book's movement of a capture of a shared payment: the payment's leg of that book at the capture's amount,
    /// under an id of its own. Each capture's amount is its own; together they are no more than the payment's, and all
    /// of it once the payment was taken.
    fn capture(&self, m: &Mapping, response: &ValueMap, j: &Journal) -> Result<Outcome, Error> {
        if !is_capture(response) {
            return Ok(Outcome::Excluded("not_a_capture"));
        }
        let Some(shared) = self.shared.get(text(response, "payment_id")) else {
            return Ok(Outcome::Excluded("payment_moves_once"));
        };
        let payment = &shared.payment;
        match shared.check() {
            Ok(()) => {}
            Err(Captures::Untaken) => return Ok(Outcome::Excluded("captures_of_untaken_payment")),
            Err(Captures::Fail(reason)) => return Ok(Outcome::Failed(reason)),
        }
        let (amount, currency) = (number(response, "amount"), text(response, "amount_uom_id"));
        let id = &response["payment_gateway_response_id"];
        if j.resolve("payment_gateway_response", std::slice::from_ref(id))?
            .is_none()
        {
            return Ok(Outcome::Blocked {
                mapping: "payment_gateway_response".into(),
                key: vec![id.clone()],
            });
        }
        let leg = Mapping {
            name: if m.role == "incoming" { "leg_in" } else { "leg_out" }.into(),
            entity: super::payments::LEG.into(),
            role: m.role.clone(),
            table: m.table.clone(),
        };
        let mut row = match super::payments::project_payment(&leg, payment, j)? {
            Outcome::Write { row, .. } => row,
            other => return Ok(other),
        };
        // Java posted, filed and reconciled the payment once: one capture is that movement, several leave it unknown
        if settled(&row) && shared.captures.len() > 1 {
            return Ok(Outcome::Failed("capture_posting_ambiguous"));
        }
        let key = super::encode(&[id.clone(), value("capture"), value(&m.role)])?;
        let leg = super::shared::java_id("PL", &[&key]);
        row.insert("paymentLegId".into(), leg.clone());
        row.insert("paymentGatewayResponseId".into(), id.clone());
        row.insert("amount".into(), Value::Decimal(amount.unwrap_or_default()));
        row.insert("amountUomId".into(), value(currency));
        row.insert("lastUpdatedStamp".into(), response["last_updated_stamp"].clone());
        Ok(Outcome::Write { key: vec![leg], row })
    }
}

/// A capture its gateway made: Java's `PgoCapture`, or `PgoAuthAndCapture`, that succeeded.
fn is_capture(response: &ValueMap) -> bool {
    matches!(
        text(response, "payment_operation_enum_id"),
        "PgoCapture" | "PgoAuthAndCapture"
    ) && text(response, "result_success") == "Y"
}

impl<M: Mapper> Mapper for Routed<M> {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        j: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        self.base.preflight(mappings, source, j, limit)?;
        if self.payments && !self.plan.orders.is_empty() {
            // Include the original payment links alongside the ownership proof.
            let mut payment = super::payments::evidence()
                .into_iter()
                .find(|t| t.name == "payment")
                .ok_or_else(|| Error::new("Missing payment evidence"))?;
            payment
                .columns
                .extend(["order_id", "order_part_seq_id", "order_item_seq_id", "amount_uom_id"].map(String::from));
            super::owners::index(
                vec![
                    payment,
                    table(
                        "invoice",
                        "invoice_id",
                        "from_party_id to_party_id override_org_party_id invoice_type_enum_id currency_uom_id",
                    ),
                    table("invoice_item", "invoice_id invoice_item_seq_id", ""),
                    table("payment_application", "payment_application_id", "payment_id invoice_id"),
                    table(
                        "order_item_billing",
                        "order_item_billing_id",
                        "order_id order_item_seq_id invoice_id invoice_item_seq_id",
                    ),
                ],
                source,
                j,
                limit,
            )?;
            j.conn
                .execute_batch(
                    "CREATE INDEX seller_invoice ON d1_order_item_billing(invoice_id);
                CREATE INDEX seller_payment ON d1_payment_application(payment_id)",
                )
                .map_err(super::db)?;
            self.shared = self.shared_captures(mappings, source, limit)?;
        }
        Ok(())
    }
    fn finish(&mut self, m: &Mapping, j: &mut Journal) -> Result<(), Error> {
        self.base.finish(m, j)
    }
    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        assigned: Option<&[Value]>,
        j: &Journal,
    ) -> Result<Outcome, Error> {
        if m.name.starts_with("payment_seller_") {
            let slot = m.role.parse::<usize>().map_err(|_| Error::new("Invalid seller slot"))?;
            let payment = &source["payment_id"];
            if j.resolve("payment", std::slice::from_ref(payment))?.is_none() {
                return Ok(Outcome::Blocked {
                    mapping: "payment".into(),
                    key: vec![payment.clone()],
                });
            }
            let mut query=j.conn.prepare("SELECT payment_application_id,invoice_id FROM d1_payment_application WHERE payment_id=? AND invoice_id IS NOT NULL ORDER BY payment_application_id").map_err(super::db)?;
            let mut apps = query.query([text(source, "payment_id")]).map_err(super::db)?;
            let mut pending = None;
            while let Some(r) = apps.next().map_err(super::db)? {
                let app = Value::string(r.get::<_, String>(0).map_err(super::db)?);
                let invoice: String = r.get(1).map_err(super::db)?;
                if let Ok(Some((b, i))) = self.plan.billing(j, text(source, "payment_id"), &invoice)? {
                    if i != slot {
                        continue;
                    }
                    if j.resolve("payment_application", std::slice::from_ref(&app))?.is_none() {
                        pending = Some(Outcome::Blocked {
                            mapping: "payment_application".into(),
                            key: vec![app],
                        });
                        continue;
                    }
                    // no leg role or method: the money came to the lead, and this book only has its share
                    let key = vec![payment.clone(), value(&b.owner), value("receivable")];
                    let mut row: ValueMap = ["paymentId", "organizationPartyId", "direction"]
                        .map(String::from)
                        .into_iter()
                        .zip(key.iter().cloned())
                        .collect();
                    row.insert("statusId".into(), source["status_id"].clone());
                    row.insert("lastUpdatedStamp".into(), source["last_updated_stamp"].clone());
                    return Ok(Outcome::Write { row, key });
                }
            }
            return Ok(pending.unwrap_or(Outcome::Excluded("no_seller_application")));
        }
        if matches!(
            m.name.as_str(),
            super::payments::CAPTURE_OUT | super::payments::CAPTURE_IN
        ) {
            return self.capture(m, source, j);
        }
        let mut outcome = self.base.project(m, source, assigned, j)?;
        if let Outcome::Write { row, .. } = &mut outcome {
            // A shared payment taken through a gateway moves once for each capture (`capture`), never at its whole
            // amount. With none it has no movement yet; one that Java collected with no capture to show is reported.
            if m.entity == super::payments::LEG && m.table.name == "payment" && self.plan.shares(source) {
                if let Some(shared) = self.shared.get(text(source, "payment_id")) {
                    match shared.check() {
                        Ok(()) if !shared.captures.is_empty() => {
                            return Ok(if settled(row) && shared.captures.len() > 1 {
                                Outcome::Failed("capture_posting_ambiguous")
                            } else {
                                Outcome::Excluded("moves_per_capture")
                            });
                        }
                        Err(Captures::Fail(reason)) => return Ok(Outcome::Failed(reason)),
                        // a voided payment's captures moved nothing: it stays as Java had it
                        Ok(()) | Err(Captures::Untaken) => {}
                    }
                    let taken = !UNTAKEN.contains(&text(source, "status_id")) || settled(row);
                    return Ok(if taken {
                        Outcome::Failed("shared_capture_missing")
                    } else {
                        Outcome::Excluded("shared_payment_not_captured")
                    });
                }
            }
            if row.contains_key("orderId") {
                if let Err(reason) = self.plan.route(source, row, m.name == "payment") {
                    return Ok(Outcome::Failed(reason));
                }
            }
            if m.name == "payment_application" && !self.plan.orders.is_empty() && !text(source, "invoice_id").is_empty()
            {
                match self
                    .plan
                    .billing(j, text(source, "payment_id"), text(source, "invoice_id"))?
                {
                    Ok(Some((b, _))) => {
                        row.insert("sellerOrderId".into(), value(&b.id));
                        row.insert("sellerOrganizationPartyId".into(), value(&b.owner));
                    }
                    Ok(None) => (),
                    Err(reason) => return Ok(Outcome::Failed(reason)),
                }
            }
        }
        Ok(outcome)
    }
}
