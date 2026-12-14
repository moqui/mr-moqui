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

//! Split a Java invoice without issuing it again. Each book has a separate journal projection.
//! The commercial amounts and all applications stay on their original identities.
use super::{
    db,
    owners::{index, table},
    proof::project_columns,
    Journal, Mapper, Mapping, Outcome, Set, SnapshotSource, Table,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::{params, Connection, OptionalExtension};

const HEADER: &str = "mantle.account.invoice.Invoice";
const SIDE: &str = "mantle.account.invoice.InvoiceOrganization";
const AR: &str = "receivable";
const AP: &str = "payable";
const FINAL: &str = "InvoiceFinalized";
const ISSUED: &[&str] = &[FINAL, "InvoiceSent", "InvoiceAcked"];
const PRIVATE_AR: &[&str] = &["InvoicePmtRecvd", "InvoiceWriteOff"];
const PRIVATE_AP: &[&str] = &[
    "InvoiceReceived",
    "InvoiceApproved",
    "InvoicePmtSent",
    "InvoiceBilledThrough",
];
struct Invoices;

pub fn prepare(snapshot: &str) -> (Set, impl Mapper) {
    let header = table("invoice","invoice_id",
        "invoice_type_enum_id from_party_id to_party_id status_id billing_account_id invoice_date due_date settlement_term_id paid_date invoice_message reference_number other_party_order_id description currency_uom_id override_org_party_id product_store_id party_relationship_id time_period_id acctg_trans_result_enum_id system_message_remote_id external_id origin_id invoice_total applied_payments_total unpaid_total last_updated_stamp");
    let item=table("invoice_item","invoice_id invoice_item_seq_id",
        "parent_item_seq_id item_type_enum_id override_gl_account_id asset_id product_id other_party_product_id parent_invoice_id parent_invoice_item_seq_id taxable_flag quantity quantity_uom_id amount description item_date is_adjustment sales_opportunity_id tax_authority_id payroll_adjustment_id fin_account_id fin_account_trans_id bill_thru_vendor_name bill_thru_vendor_ref last_updated_stamp");
    let party = table(
        "invoice_party",
        "invoice_id party_id role_type_id",
        "last_updated_stamp",
    );
    let mappings = [
        ("invoice", HEADER, "primary", header.clone()),
        ("invoice_receivable", SIDE, AR, header.clone()),
        ("invoice_payable", SIDE, AP, header),
        ("invoice_item", "mantle.account.invoice.InvoiceItem", "primary", item),
        ("invoice_party", "mantle.account.invoice.InvoiceParty", "primary", party),
    ]
    .into_iter()
    .map(|(name, entity, role, table)| Mapping {
        name: name.into(),
        entity: entity.into(),
        role: role.into(),
        table,
    })
    .collect();
    (
        Set {
            snapshot: snapshot.into(),
            revision: "java-invoices-1".into(),
            mappings,
        },
        Invoices,
    )
}

pub(super) fn evidence() -> Vec<Table> {
    vec![
        table(
            "invoice",
            "invoice_id",
            "from_party_id to_party_id override_org_party_id",
        ),
        table("party_role", "party_id role_type_id", ""),
        table(
            "acctg_trans",
            "acctg_trans_id",
            "organization_party_id invoice_id acctg_trans_type_enum_id",
        ),
        table(
            "entity_audit_log",
            "audit_history_seq_id",
            "changed_entity_name changed_field_name pk_primary_value changed_date new_value_text",
        ),
    ]
}

fn field<'a>(source: &'a ValueMap, name: &str) -> Option<&'a str> {
    source.get(name).and_then(Value::as_str)
}

struct Books<'a> {
    seller: Option<String>,
    buyer: Option<String>,
    shared: String,
    state: &'a str,
}
fn resolve<'a>(conn: &Connection, source: &'a ValueMap) -> Result<Result<Books<'a>, &'static str>, Error> {
    let id = field(source, "invoice_id");
    let internal = |party: Option<&str>| -> Result<Option<String>, Error> {
        conn.query_row(
            "SELECT party_id FROM d1_party_role WHERE party_id=? AND role_type_id='OrgInternal'",
            [party],
            |r| r.get(0),
        )
        .optional()
        .map_err(db)
    };
    let mut seller = internal(field(source, "from_party_id"))?;
    let mut buyer = internal(field(source, "to_party_id"))?;
    let credit = field(source, "invoice_type_enum_id") == Some("InvoiceCreditMemo");
    if credit {
        std::mem::swap(&mut seller, &mut buyer);
    }
    let mut ledger = conn
        .prepare(
            "SELECT DISTINCT organization_party_id,acctg_trans_type_enum_id FROM d1_acctg_trans WHERE invoice_id=?",
        )
        .map_err(db)?;
    let mut proven = [false; 2];
    for entry in ledger
        .query_map([id], |r| {
            Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?))
        })
        .map_err(db)?
    {
        let (org, kind) = entry.map_err(db)?;
        let side = match kind.as_deref() {
            Some("AttSalesInvoice" | "AttCreditMemo" | "AttVendRtnInvoice") => 0,
            Some(
                "AttPurchaseInvoice"
                | "AttVendCreditMemo"
                | "AttCustRtnInvoice"
                | "AttPayrollInvoice"
                | "AttTaxInvoice"
                | "AttGarnishmentInvoice"
                | "AttCommissionInvoice",
            ) => 1,
            _ => continue,
        };
        let target = if side == 0 { &mut seller } else { &mut buyer };
        if org.is_none()
            || internal(org.as_deref())? != org
            || target.is_some() && *target != org
            || target.is_none() && field(source, "override_org_party_id") != org.as_deref()
        {
            return Ok(Err("invoice_book_conflict"));
        }
        *target = org;
        proven[side] = true;
    }
    if let Some(org) = field(source, "override_org_party_id") {
        if seller.as_deref().or(buyer.as_deref()) != Some(org) || seller.is_some() && buyer.is_some() {
            return Ok(Err("invoice_override_conflict"));
        }
    }
    if seller.is_none() && buyer.is_none() {
        return Ok(Err("invoice_book_unknown"));
    }
    // Java has no creditForInvoiceId. Require actual direction evidence before reversing endpoints.
    if credit && (seller.is_some() && !proven[0] || buyer.is_some() && !proven[1]) {
        return Ok(Err("credit_direction_unknown"));
    }
    let Some(state) = field(source, "status_id") else {
        return Ok(Err("invoice_state_unknown"));
    };
    let shared = if PRIVATE_AR.contains(&state) || PRIVATE_AP.contains(&state) {
        if (PRIVATE_AR.contains(&state) && seller.is_none()) || (PRIVATE_AP.contains(&state) && buyer.is_none()) {
            return Ok(Err("invoice_direction_conflict"));
        }
        let mut history = conn
            .prepare(
                "SELECT DISTINCT new_value_text,changed_date FROM d1_entity_audit_log
            WHERE pk_primary_value=? AND changed_entity_name IN (?, 'Invoice') AND changed_field_name='statusId'
            AND new_value_text IN ('InvoiceFinalized','InvoiceSent','InvoiceAcked')
            ORDER BY changed_date DESC LIMIT 2",
            )
            .map_err(db)?;
        let states = history
            .query_map(params![id, HEADER], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
            })
            .map_err(db)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db)?;
        if states.len() == 2 && states[0].1 == states[1].1 {
            return Ok(Err("invoice_history_conflict"));
        }
        states.into_iter().next().map_or_else(|| FINAL.into(), |v| v.0)
    } else if ISSUED.contains(&state) || matches!(state, "InvoiceIncoming" | "InvoiceInProcess" | "InvoiceCancelled") {
        state.into()
    } else {
        return Ok(Err("invoice_state_unknown"));
    };
    Ok(Ok(Books {
        seller,
        buyer,
        shared,
        state,
    }))
}

impl Mapper for Invoices {
    fn preflight(
        &mut self,
        _: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        index(evidence(), source, journal, limit)?;
        journal.conn.execute_batch("CREATE INDEX d1_invoice_post ON d1_acctg_trans(invoice_id);
            CREATE INDEX d1_invoice_history ON d1_entity_audit_log(pk_primary_value,changed_entity_name,changed_field_name)").map_err(db)
    }
    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        _: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        let id = &source["invoice_id"];
        if m.entity != HEADER && journal.resolve("invoice", std::slice::from_ref(id))?.is_none() {
            return Ok(Outcome::Blocked {
                mapping: "invoice".into(),
                key: vec![id.clone()],
            });
        }
        if m.entity != HEADER && m.entity != SIDE {
            let mut row = project_columns(source);
            let parties = journal
                .conn
                .query_row(
                    "SELECT from_party_id,to_party_id,override_org_party_id FROM d1_invoice WHERE invoice_id=?",
                    [id.as_str()],
                    |r| Ok([r.get::<_, Option<String>>(0)?, r.get(1)?, r.get(2)?]),
                )
                .map_err(db)?;
            for (field, value) in ["invoiceFromPartyId", "invoiceToPartyId", "invoiceOverrideOrgPartyId"]
                .into_iter()
                .zip(parties)
            {
                row.insert(field.into(), value.map_or(Value::Null, Value::string));
            }
            return Ok(Outcome::Write {
                row,
                key: m.table.key(source)?,
            });
        }
        let books = match resolve(&journal.conn, source)? {
            Ok(books) => books,
            Err(reason) => return Ok(Outcome::Failed(reason)),
        };
        if m.entity == HEADER {
            let mut row = project_columns(source);
            row.shift_remove("paidDate");
            row.shift_remove("acctgTransResultEnumId");
            row.insert("statusId".into(), Value::string(books.shared));
            return Ok(Outcome::Write {
                key: vec![id.clone()],
                row,
            });
        }
        let single = books.seller.is_none() || books.buyer.is_none();
        let (org, private) = if m.role == AR {
            (books.seller, PRIVATE_AR)
        } else {
            (books.buyer, PRIVATE_AP)
        };
        let Some(org) = org else {
            return Ok(Outcome::Excluded("no_book"));
        };
        let status = if private.contains(&books.state) {
            books.state
        } else {
            &books.shared
        };
        let key = vec![id.clone(), Value::string(org), Value::string(m.role.clone())];
        let mut row: ValueMap = ["invoiceId", "organizationPartyId", "direction"]
            .into_iter()
            .map(String::from)
            .zip(key.iter().cloned())
            .collect();
        row.insert("statusId".into(), Value::string(status));
        // A shared result is no evidence of a successful post on both sides. Keep the ledger links by invoice and book.
        if single {
            row.insert(
                "acctgTransResultEnumId".into(),
                source["acctg_trans_result_enum_id"].clone(),
            );
        }
        if matches!(status, "InvoicePmtSent" | "InvoicePmtRecvd" | "InvoiceBilledThrough") {
            row.insert("paidDate".into(), source["paid_date"].clone());
        }
        row.insert("lastUpdatedStamp".into(), source["last_updated_stamp"].clone());
        Ok(Outcome::Write { row, key })
    }
}
