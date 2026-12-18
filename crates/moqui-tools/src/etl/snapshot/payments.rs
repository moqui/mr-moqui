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

//! Preserve shared payment and application identities. A private movement is identified
//! by the original payment and its physical direction, even for a transfer within a book.
use super::{
    db, encode,
    owners::index,
    shared::{calendar_day, field, java_id, project_columns, table},
    Journal, Mapper, Mapping, Outcome, SnapshotSource, Table,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::{params, Connection, OptionalExtension};

const HEADER: &str = "mantle.account.payment.Payment";
const SIDE: &str = "mantle.account.payment.PaymentOrganization";
pub(super) const LEG: &str = "mantle.account.payment.PaymentLeg";
const RESPONSE: &str = "mantle.account.method.PaymentGatewayResponse";
/// The movements of a shared payment, one for each capture its gateway made (`java-payments`, orders.rs `Routed`).
pub(super) const CAPTURE_OUT: &str = "capture_leg_out";
pub(super) const CAPTURE_IN: &str = "capture_leg_in";
const POST: &str = "mantle.ledger.transaction.AcctgTrans";
const OUT: &str = "outgoing";
const IN: &str = "incoming";
#[derive(Default)]
struct Payments {
    zone: Option<jiff::tz::TimeZone>,
}

pub(super) fn prepare() -> (Vec<Mapping>, impl Mapper) {
    let payment=table("payment","payment_id",
        "payment_type_enum_id from_party_id to_party_id payment_instrument_enum_id payment_method_id to_payment_method_id payment_gateway_config_id order_id order_part_seq_id order_item_seq_id status_id effective_date settlement_date due_date payment_auth_code payment_ref_num comments memo dist_group_enum_id amount amount_uom_id applied_total unapplied_total for_invoice_id refund_for_payment_id fin_account_id fin_account_auth_id fin_account_trans_id override_gl_account_id override_org_party_id party_relationship_id time_period_id original_currency_amount original_currency_uom_id present_flag swiped_flag process_attempt needs_nsf_retry visit_id acctg_trans_result_enum_id reconcile_status_id payment_method_file_id last_updated_stamp");
    let application=table("payment_application","payment_application_id",
        "payment_id invoice_id billing_account_id override_gl_account_id to_payment_id to_invoice_id tax_auth_geo_id amount_applied amount_originally_applied applied_date acctg_trans_result_enum_id last_updated_stamp");
    let post=table("acctg_trans","acctg_trans_id",
        "acctg_trans_type_enum_id organization_party_id description transaction_date is_posted posted_date scheduled_posting_date gl_journal_id gl_fiscal_type_enum_id voucher_ref voucher_date group_status_id amount_uom_id local_currency_uom_id original_currency_uom_id asset_id asset_issuance_id asset_receipt_id physical_inventory_id other_party_id invoice_id payment_id payment_application_id to_invoice_id to_payment_id fin_account_trans_id shipment_id work_effort_id their_acctg_trans_id reversed_by_acctg_trans_id reverse_of_acctg_trans_id last_updated_stamp");
    let entry=table("acctg_trans_entry","acctg_trans_id acctg_trans_entry_seq_id",
        "debit_credit_flag amount local_currency_amount original_currency_amount description voucher_ref gl_account_type_enum_id gl_account_id due_date reconcile_status_id settlement_term_id is_summary product_id external_product_id asset_id invoice_item_seq_id last_updated_stamp");
    let response=table("payment_gateway_response","payment_gateway_response_id",
        "payment_gateway_config_id payment_operation_enum_id payment_id payment_method_id fin_account_id amount amount_uom_id reference_num alt_reference sub_reference approval_code response_code reason_code reason_message avs_result cv_result score_result transaction_date transaction_status result_success result_declined result_error result_nsf result_bad_expire result_bad_card_number last_updated_stamp");
    let statement=table("payment_method_trans","payment_method_id fit_id",
        "trans_type trans_code posted_date trans_amount trans_name trans_memo check_number ref_number payment_id acctg_trans_id acctg_trans_entry_seq_id no_reconcile last_updated_stamp");
    let mappings = [
        ("payment", HEADER, "primary", payment.clone()),
        ("payment_out", SIDE, OUT, payment.clone()),
        ("payment_in", SIDE, IN, payment.clone()),
        (
            "payment_application",
            "mantle.account.payment.PaymentApplication",
            "primary",
            application,
        ),
        ("payment_gateway_response", RESPONSE, "primary", response.clone()),
        ("acctg_trans", POST, "primary", post.clone()),
        ("acctg_trans_links", POST, "reversals", post),
        (
            "acctg_trans_entry",
            "mantle.ledger.transaction.AcctgTransEntry",
            "primary",
            entry,
        ),
        ("leg_out", LEG, OUT, payment.clone()),
        ("leg_in", LEG, IN, payment),
        (CAPTURE_OUT, LEG, OUT, response.clone()),
        (CAPTURE_IN, LEG, IN, response),
        (
            "payment_method_trans",
            "mantle.account.method.PaymentMethodTrans",
            "primary",
            statement,
        ),
    ]
    .into_iter()
    .map(|(name, entity, role, table)| Mapping {
        name: name.into(),
        entity: entity.into(),
        role: role.into(),
        table,
    })
    .collect();
    (mappings, Payments::default())
}

pub(super) fn evidence() -> Vec<Table> {
    vec![
        table("party_role","party_id role_type_id",""),
        table("payment_method","payment_method_id","owner_party_id"),
        table("payment_method_file","payment_method_file_id","payment_method_id"),
        table("payment","payment_id","from_party_id to_party_id override_org_party_id payment_method_id to_payment_method_id refund_for_payment_id"),
        table("invoice","invoice_id","from_party_id to_party_id override_org_party_id"),
        table("acctg_trans","acctg_trans_id","organization_party_id payment_id payment_application_id invoice_id to_payment_id to_invoice_id acctg_trans_type_enum_id reversed_by_acctg_trans_id reverse_of_acctg_trans_id"),
    ]
}
pub(super) fn dependency(j: &Journal, name: &str, id: &Value) -> Result<Option<Outcome>, Error> {
    if id.is_null() || j.resolve(name, std::slice::from_ref(id))?.is_some() {
        return Ok(None);
    }
    Ok(Some(Outcome::Blocked {
        mapping: name.into(),
        key: vec![id.clone()],
    }))
}
fn method_owner(conn: &Connection, id: Option<&str>) -> Result<Option<String>, Error> {
    conn.query_row(
        "SELECT owner_party_id FROM d1_payment_method WHERE payment_method_id=?",
        [id],
        |r| r.get(0),
    )
    .optional()
    .map(Option::flatten)
    .map_err(db)
}
#[derive(Default)]
struct Movement {
    org: Option<String>,
    method: Option<String>,
    post: Option<String>,
    file: bool,
}
struct Books {
    sides: [Movement; 2],
    refund: bool,
}
fn resolve(conn: &Connection, row: &ValueMap) -> Result<Result<Books, &'static str>, Error> {
    let id = field(row, "payment_id");
    let internal = |party: Option<&str>| -> Result<Option<String>, Error> {
        conn.query_row(
            "SELECT party_id FROM d1_party_role WHERE party_id=? AND role_type_id='OrgInternal'",
            [party],
            |r| r.get(0),
        )
        .optional()
        .map_err(db)
    };
    let mut sides: [Movement; 2] = Default::default();
    let from = field(row, "from_party_id");
    let to = field(row, "to_party_id");
    sides[0].org = internal(from)?;
    sides[1].org = internal(to)?;
    if let Some(org) = field(row, "override_org_party_id") {
        if sides[0].org.is_some() == sides[1].org.is_some() || internal(Some(org))?.is_none() {
            return Ok(Err("payment_override_conflict"));
        }
        for side in &mut sides {
            if side.org.is_some() {
                side.org = Some(org.into());
            }
        }
    }
    let refund = field(row, "refund_for_payment_id");
    if let Some(original) = refund {
        if !conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM d1_payment WHERE payment_id=? AND payment_id<>?
            AND from_party_id=? AND to_party_id=? AND override_org_party_id IS ? AND refund_for_payment_id IS NULL)",
                params![original, id, to, from, field(row, "override_org_party_id")],
                |r| r.get::<_, bool>(0),
            )
            .map_err(db)?
        {
            return Ok(Err("payment_refund_conflict"));
        }
    }
    for (side, key) in sides.iter_mut().zip(["payment_method_id", "to_payment_method_id"]) {
        if let Some(method) = field(row, key) {
            let owner = method_owner(conn, Some(method))?;
            if owner.is_some() && side.org == owner {
                side.method = Some(method.into());
            } else if side.org.is_some() || internal(owner.as_deref())?.is_some() {
                return Ok(Err("payment_account_conflict"));
            }
        }
    }
    if sides.iter().all(|s| s.org.is_none()) {
        return Ok(Err("payment_book_unknown"));
    }
    let both = sides.iter().all(|s| s.org.is_some());
    if both
        && (!row["override_gl_account_id"].is_null()
            || !matches!(field(row, "reconcile_status_id"), None | Some("PmtrNot")))
    {
        return Ok(Err("payment_private_conflict"));
    }
    if let Some(file) = field(row, "payment_method_file_id") {
        let account = conn
            .query_row(
                "SELECT payment_method_id FROM d1_payment_method_file WHERE payment_method_file_id=?",
                [file],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(db)?
            .flatten();
        for side in &mut sides {
            side.file = account.is_some() && account == side.method;
        }
        if sides[0].file == sides[1].file {
            return Ok(Err("payment_file_conflict"));
        }
    }
    let mut posts = conn
        .prepare(
            "SELECT acctg_trans_id,organization_party_id,acctg_trans_type_enum_id FROM d1_acctg_trans
        WHERE payment_id=? AND payment_application_id IS NULL AND reversed_by_acctg_trans_id IS NULL
        AND reverse_of_acctg_trans_id IS NULL",
        )
        .map_err(db)?;
    for item in posts
        .query_map([id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(db)?
    {
        let (post, org, kind) = item.map_err(db)?;
        let i = match kind.as_deref() {
            Some("AttOutgoingPayment" | "AttDisbursement") => 0,
            Some("AttIncomingPayment" | "AttReceipt") => 1,
            Some("AttPayment") if !both => usize::from(sides[0].org.is_none()),
            Some("AttPayment") => return Ok(Err("payment_post_direction")),
            _ => continue,
        };
        if org.is_none() || sides[i].org != org || sides[i].post.replace(post).is_some() {
            return Ok(Err("payment_post_conflict"));
        }
    }
    if both
        && !row["acctg_trans_result_enum_id"].is_null()
        && (field(row, "acctg_trans_result_enum_id") != Some("AtrSuccess") || sides.iter().any(|s| s.post.is_none()))
    {
        return Ok(Err("payment_post_result_unknown"));
    }
    Ok(Ok(Books {
        sides,
        refund: refund.is_some(),
    }))
}

/// A payment's header, one of its books, or one of its legs, by the mapping's entity and role.
pub(super) fn project_payment(m: &Mapping, source: &ValueMap, j: &Journal) -> Result<Outcome, Error> {
    let id = &source["payment_id"];
    if m.entity != HEADER {
        if let Some(blocked) = dependency(j, "payment", id)? {
            return Ok(blocked);
        }
    }
    let books = match resolve(&j.conn, source)? {
        Ok(b) => b,
        Err(reason) => return Ok(Outcome::Failed(reason)),
    };
    if m.entity == HEADER {
        let mut row = project_columns(source);
        for key in [
            "overrideGlAccountId",
            "acctgTransResultEnumId",
            "reconcileStatusId",
            "paymentMethodFileId",
        ] {
            row.shift_remove(key);
        }
        return Ok(Outcome::Write {
            key: vec![id.clone()],
            row,
        });
    }
    let i = usize::from(m.role == IN);
    let side = &books.sides[i];
    let Some(org) = &side.org else {
        return Ok(Outcome::Excluded("no_movement"));
    };
    let direction = if (i == 0) ^ books.refund {
        "payable"
    } else {
        "receivable"
    };
    let key = vec![id.clone(), Value::string(org.clone()), Value::string(direction)];
    let mut row: ValueMap = ["paymentId", "organizationPartyId", "direction"]
        .into_iter()
        .map(String::from)
        .zip(key.iter().cloned())
        .collect();
    row.insert("lastUpdatedStamp".into(), source["last_updated_stamp"].clone());
    if m.entity == SIDE {
        row.insert("statusId".into(), source["status_id"].clone());
        // how its money moves, as syncBooks of PaymentOrganizations.js fills it: a later delivery posts by these
        row.insert("legRole".into(), Value::string(m.role.clone()));
        let method = side.method.clone().map_or(Value::Null, Value::string);
        row.insert("legPaymentMethodId".into(), method);
        if books.sides[1 - i].org.is_none() || side.post.is_some() {
            row.insert("overrideGlAccountId".into(), source["override_gl_account_id"].clone());
            row.insert(
                "acctgTransResultEnumId".into(),
                source["acctg_trans_result_enum_id"].clone(),
            );
        }
        return Ok(Outcome::Write { key, row });
    }
    if let Some(blocked) = dependency(j, ["payment_out", "payment_in"][i], id)? {
        return Ok(blocked);
    }
    if let Some(post) = &side.post {
        let value = Value::string(post.clone());
        if let Some(blocked) = dependency(j, "acctg_trans", &value)? {
            return Ok(blocked);
        }
        row.insert("acctgTransId".into(), value);
    }
    let leg = java_id("PL", &[&encode(&[id.clone(), Value::string(m.role.clone())])?]);
    row.insert("paymentLegId".into(), leg.clone());
    row.insert("legRole".into(), Value::string(m.role.clone()));
    row.insert("amount".into(), source["amount"].clone());
    row.insert("amountUomId".into(), source["amount_uom_id"].clone());
    row.insert(
        "paymentMethodId".into(),
        side.method.clone().map_or(Value::Null, Value::string),
    );
    row.insert(
        "reconcileStatusId".into(),
        Value::string(field(source, "reconcile_status_id").unwrap_or("PmtrNot")),
    );
    if side.file {
        row.insert("paymentMethodFileId".into(), source["payment_method_file_id"].clone());
    }
    Ok(Outcome::Write { key: vec![leg], row })
}

/// Whether a transaction is one of no settlement: none of its invoice, payment or application references. `java-ledger`
/// imports those, `java-payments` the others. It must be in `d1_acctg_trans`.
pub(super) fn outside(conn: &Connection, acctg_trans_id: &str) -> Result<bool, Error> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM d1_acctg_trans WHERE acctg_trans_id=? AND payment_id IS NULL
        AND payment_application_id IS NULL AND invoice_id IS NULL AND to_invoice_id IS NULL AND to_payment_id IS NULL)",
        [acctg_trans_id],
        |r| r.get::<_, bool>(0),
    )
    .map_err(db)
}

/// The second pass of a reversed transaction: its links to the transaction it reverses or that reverses it, once both
/// are written and the other names it back. `None` when the links can be written; `reversal_outside_set` when the other
/// is imported by the other ledger set.
pub(super) fn reversal(j: &Journal, source: &ValueMap) -> Result<Option<Outcome>, Error> {
    let own = field(source, "acctg_trans_id").unwrap_or_default();
    let mut linked = false;
    for (key, sql) in [
        (
            "reversed_by_acctg_trans_id",
            "SELECT reverse_of_acctg_trans_id FROM d1_acctg_trans
          WHERE acctg_trans_id=? AND organization_party_id=?",
        ),
        (
            "reverse_of_acctg_trans_id",
            "SELECT reversed_by_acctg_trans_id FROM d1_acctg_trans
          WHERE acctg_trans_id=? AND organization_party_id=?",
        ),
    ] {
        if let Some(other) = field(source, key) {
            linked = true;
            let known = j
                .conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM d1_acctg_trans WHERE acctg_trans_id=?)",
                    [other],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(db)?;
            if !known {
                return Ok(Some(Outcome::Failed("reversal_conflict")));
            }
            // the other is another set's, java-payments' or java-ledger's, and never comes to this journal
            if outside(&j.conn, other)? != outside(&j.conn, own)? {
                return Ok(Some(Outcome::Failed("reversal_outside_set")));
            }
            // a transaction that failed keeps its links waiting with it
            if let Some(blocked) = dependency(j, "acctg_trans", &source["acctg_trans_id"])? {
                return Ok(Some(blocked));
            }
            if let Some(blocked) = dependency(j, "acctg_trans", &source[key])? {
                return Ok(Some(blocked));
            }
            let back = j
                .conn
                .query_row(sql, params![other, field(source, "organization_party_id")], |r| {
                    r.get::<_, Option<String>>(0)
                })
                .optional()
                .map_err(db)?
                .flatten();
            if back.as_deref() != field(source, "acctg_trans_id") || Some(other) == back.as_deref() {
                return Ok(Some(Outcome::Failed("reversal_conflict")));
            }
        }
    }
    Ok((!linked).then_some(Outcome::Excluded("no_reversal")))
}

/// A bank statement line's organization and leg, or why it has none.
pub(super) fn statement(j: &Journal, source: &ValueMap, row: &mut ValueMap) -> Result<Option<Outcome>, Error> {
    let method = field(source, "payment_method_id");
    let Some(owner) = method_owner(&j.conn, method)? else {
        return Ok(Some(Outcome::Failed("statement_owner_unknown")));
    };
    if !j
        .conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM d1_party_role WHERE party_id=? AND role_type_id='OrgInternal')",
            [&owner],
            |r| r.get::<_, bool>(0),
        )
        .map_err(db)?
    {
        return Ok(Some(Outcome::Failed("statement_owner_unknown")));
    }
    if let Some(payment) = field(source, "payment_id") {
        let (out, inc) = j
            .conn
            .query_row(
                "SELECT payment_method_id,to_payment_method_id FROM d1_payment WHERE payment_id=?",
                [payment],
                |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .map_err(db)?;
        let (mapping, book, kind, legacy) = match (out.as_deref() == method, inc.as_deref() == method) {
            (true, false) => ("leg_out", "payment_out", "AttOutgoingPayment", "AttDisbursement"),
            (false, true) => ("leg_in", "payment_in", "AttIncomingPayment", "AttReceipt"),
            _ => return Ok(Some(Outcome::Failed("statement_account_conflict"))),
        };
        let key = vec![source["payment_id"].clone()];
        if j.resolve(book, &key)?.as_ref().and_then(|k| k[1].as_str()) != Some(owner.as_str()) {
            return Ok(Some(Outcome::Failed("statement_account_conflict")));
        }
        if let Some(post) = field(source, "acctg_trans_id") {
            let valid = j
                .conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM d1_acctg_trans
                 WHERE acctg_trans_id=? AND organization_party_id=? AND payment_id=?
                AND acctg_trans_type_enum_id IN (?,?,'AttPayment') AND payment_application_id IS NULL
                AND reversed_by_acctg_trans_id IS NULL AND reverse_of_acctg_trans_id IS NULL)",
                    params![post, owner, payment, kind, legacy],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(db)?;
            if !valid {
                return Ok(Some(Outcome::Failed("statement_post_conflict")));
            }
        }
        let Some(leg) = j.resolve(mapping, &key)? else {
            return Ok(Some(Outcome::Blocked {
                mapping: mapping.into(),
                key,
            }));
        };
        row.insert("paymentLegId".into(), leg[0].clone());
    } else if let Some(post) = field(source, "acctg_trans_id") {
        let valid = j
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM d1_acctg_trans
                 WHERE acctg_trans_id=? AND organization_party_id=? AND payment_id IS NULL)",
                params![post, owner],
                |r| r.get::<_, bool>(0),
            )
            .map_err(db)?;
        if !valid {
            return Ok(Some(Outcome::Failed("statement_post_conflict")));
        }
    }
    row.insert("organizationPartyId".into(), Value::string(owner));
    Ok(None)
}

impl Mapper for Payments {
    fn preflight(
        &mut self,
        _: &[Mapping],
        source: &mut dyn SnapshotSource,
        j: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        self.zone = Some(source.zones().database);
        index(evidence(), source, j, limit)?;
        j.conn
            .execute_batch("CREATE INDEX d1_payment_post ON d1_acctg_trans(payment_id)")
            .map_err(db)
    }
    fn project(&mut self, m: &Mapping, source: &ValueMap, _: Option<&[Value]>, j: &Journal) -> Result<Outcome, Error> {
        if m.table.name == "payment" {
            let mut out = project_payment(m, source, j)?;
            if let (HEADER, Outcome::Write { row, .. }) = (m.entity.as_str(), &mut out) {
                calendar_day(row, "dueDate", self.zone.as_ref());
            }
            return Ok(out);
        }
        // a payment of one seller, or of none, moves once: its legs are those of the payment
        if matches!(m.name.as_str(), CAPTURE_OUT | CAPTURE_IN) {
            return Ok(Outcome::Excluded("payment_moves_once"));
        }
        // a response of a payment the source does not hold has none to wait for
        if m.name == "payment_gateway_response" {
            if let Some(payment) = field(source, "payment_id") {
                let known = j
                    .conn
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM d1_payment WHERE payment_id=?)",
                        [payment],
                        |r| r.get::<_, bool>(0),
                    )
                    .map_err(db)?;
                if !known {
                    return Ok(Outcome::Failed("response_payment_unknown"));
                }
            }
        }
        if let Some(post) = field(source, "acctg_trans_id") {
            if outside(&j.conn, post)? {
                return Ok(Outcome::Excluded("outside_settlement"));
            }
        }
        for (key, dep) in [
            ("payment_id", "payment"),
            ("to_payment_id", "payment"),
            ("payment_application_id", "payment_application"),
            ("acctg_trans_id", "acctg_trans"),
        ] {
            if m.name != dep {
                if let Some(value) = source.get(key) {
                    if let Some(blocked) = dependency(j, dep, value)? {
                        return Ok(blocked);
                    }
                }
            }
        }
        let mut row = project_columns(source);
        match m.name.as_str() {
            "payment_application" => {
                let (query, id) = if source["payment_id"].is_null() {
                    (
                        "SELECT from_party_id,to_party_id,override_org_party_id FROM d1_invoice WHERE invoice_id=?",
                        field(source, "invoice_id"),
                    )
                } else {
                    (
                        "SELECT from_party_id,to_party_id,override_org_party_id FROM d1_payment WHERE payment_id=?",
                        field(source, "payment_id"),
                    )
                };
                let Some(parties) = j
                    .conn
                    .query_row(query, [id], |r| {
                        Ok([r.get::<_, Option<String>>(0)?, r.get(1)?, r.get(2)?])
                    })
                    .optional()
                    .map_err(db)?
                else {
                    return Ok(Outcome::Failed("application_document_unknown"));
                };
                for (k, v) in ["scopeFromPartyId", "scopeToPartyId", "scopeOverrideOrgPartyId"]
                    .into_iter()
                    .zip(parties)
                {
                    row.insert(k.into(), v.map_or(Value::Null, Value::string));
                }
            }
            "acctg_trans" | "acctg_trans_links" => {
                if m.name == "acctg_trans" {
                    row.shift_remove("reversedByAcctgTransId");
                    row.shift_remove("reverseOfAcctgTransId");
                } else if let Some(outcome) = reversal(j, source)? {
                    return Ok(outcome);
                }
            }
            "payment_method_trans" => {
                if let Some(outcome) = statement(j, source, &mut row)? {
                    return Ok(outcome);
                }
            }
            // scoped by its payment's parties, as an application is (PaymentScopeEntities.xml)
            "payment_gateway_response" => {
                if let Some(payment) = field(source, "payment_id") {
                    let Some(parties) = j
                        .conn
                        .query_row(
                            "SELECT from_party_id,to_party_id,override_org_party_id FROM d1_payment WHERE payment_id=?",
                            [payment],
                            |r| Ok([r.get::<_, Option<String>>(0)?, r.get(1)?, r.get(2)?]),
                        )
                        .optional()
                        .map_err(db)?
                    else {
                        return Ok(Outcome::Failed("response_payment_unknown"));
                    };
                    for (k, v) in ["scopeFromPartyId", "scopeToPartyId", "scopeOverrideOrgPartyId"]
                        .into_iter()
                        .zip(parties)
                    {
                        row.insert(k.into(), v.map_or(Value::Null, Value::string));
                    }
                }
            }
            _ => (),
        }
        Ok(Outcome::Write {
            key: m.table.key(source)?,
            row,
        })
    }
}
