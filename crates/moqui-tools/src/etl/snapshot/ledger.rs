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

//! The ledger postings of no settlement: inventory, shipment, asset, work and manual transactions, which name no
//! invoice, payment or application (`java-payments` imports those), with their entries, their reversals and the bank
//! statement lines matched to them (docs/tools/Database.md "The Java import sets"). Each keeps its Java key, its
//! organization's book, its amounts and its dates. A posted transaction whose debits are not its credits, one of no
//! internal organization and one naming a record the source does not hold fail alone, and their entries wait with them.
//! The operator's report reconciles each organization's months: the source's transactions, debits and credits.

use std::collections::{BTreeMap, BTreeSet};

use jiff::{tz::TimeZone, Timestamp};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rust_decimal::Decimal;

use super::{
    db,
    overlap::Installed,
    owners::index,
    payments::{self, dependency, outside, reversal, statement},
    shared::{field, number, project_columns, table, text, Pages},
    Journal, Mapper, Mapping, Outcome, SnapshotSource,
};

/// The tables a posting may name that a set imports (java-owners, java-shipments), by their key: the frozen source says
/// whether the record is there, and the target's foreign key whether it came.
const IMPORTED: [(&str, &str); 5] = [
    ("asset_issuance", "asset_issuance_id"),
    ("asset_receipt", "asset_receipt_id"),
    ("physical_inventory", "physical_inventory_id"),
    ("shipment", "shipment_id"),
    ("work_effort", "work_effort_id"),
];
/// The ones `java-copy` imports before this set (or the target installed), by their entity and key field: the target
/// must hold the record already.
const INSTALLED: [(&str, &str, &str); 6] = [
    ("asset", "mantle.product.asset.Asset", "assetId"),
    (
        "financial_account_trans",
        "mantle.account.financial.FinancialAccountTrans",
        "finAccountTransId",
    ),
    ("party", "mantle.party.Party", "partyId"),
    ("gl_journal", "mantle.ledger.transaction.GlJournal", "glJournalId"),
    ("gl_account", "mantle.ledger.account.GlAccount", "glAccountId"),
    ("product", "mantle.product.Product", "productId"),
];
/// What a transaction names, by its column and the table that holds it.
const NAMED: [(&str, &str); 9] = [
    ("asset_id", "asset"),
    ("asset_issuance_id", "asset_issuance"),
    ("asset_receipt_id", "asset_receipt"),
    ("physical_inventory_id", "physical_inventory"),
    ("shipment_id", "shipment"),
    ("work_effort_id", "work_effort"),
    ("fin_account_trans_id", "financial_account_trans"),
    ("other_party_id", "party"),
    ("gl_journal_id", "gl_journal"),
];
/// What an entry names besides its account.
const ENTRY_NAMED: [(&str, &str); 2] = [("product_id", "product"), ("asset_id", "asset")];

/// The keys of the imported tables a posting may name.
fn named() -> Vec<super::Table> {
    IMPORTED.into_iter().map(|(name, key)| table(name, key, "")).collect()
}

pub(super) fn prepare(target: &dyn Installed) -> (Vec<Mapping>, impl Mapper + '_) {
    let (settled, _) = payments::prepare();
    let mappings = settled
        .into_iter()
        .filter(|m| {
            matches!(
                m.name.as_str(),
                "acctg_trans" | "acctg_trans_links" | "acctg_trans_entry" | "payment_method_trans"
            )
        })
        .collect();
    (
        mappings,
        Ledger {
            target,
            known: BTreeSet::new(),
            sums: Sums::default(),
        },
    )
}

/// The sums of an organization's month in the source.
#[derive(Default)]
struct Month {
    transactions: u64,
    debits: Decimal,
    credits: Decimal,
}

struct Ledger<'a> {
    target: &'a dyn Installed,
    /// The records of [`INSTALLED`] the target was found to hold, by table and id.
    known: BTreeSet<(&'static str, String)>,
    sums: Sums,
}

/// What the source's postings of this set add up to, before the first write.
struct Sums {
    /// The posted transactions whose debits are not their credits.
    unbalanced: BTreeSet<String>,
    /// Unposted ones whose are not, imported as the drafts they are.
    drafts: u64,
    /// By organization and month, in the zone of the source's database, of the transactions of this set.
    months: BTreeMap<(String, String), Month>,
    zone: TimeZone,
}

impl Default for Sums {
    fn default() -> Self {
        Self {
            unbalanced: BTreeSet::new(),
            drafts: 0,
            months: BTreeMap::new(),
            zone: TimeZone::UTC,
        }
    }
}

impl Sums {
    /// Sum each transaction's entries of this set, in their key order, so a transaction's entries are together.
    fn balance(&mut self, source: &mut dyn SnapshotSource, j: &Journal, limit: usize) -> Result<(), Error> {
        let entries = table(
            "acctg_trans_entry",
            "acctg_trans_id acctg_trans_entry_seq_id",
            "debit_credit_flag amount",
        );
        let entries = source.table("public", &entries.name, &entries.columns, &entries.key)?;
        let mut open: Option<(String, Decimal, Decimal)> = None;
        let mut pages = Pages::new(&entries, limit);
        while let Some(page) = pages.next(source)? {
            for row in page {
                let id = text(&row, "acctg_trans_id");
                if open.as_ref().is_some_and(|(of, ..)| of != id) {
                    if let Some((done, debits, credits)) = open.take() {
                        self.close(j, &done, debits, credits)?;
                    }
                }
                if open.is_none() {
                    if !outside(&j.conn, id)? {
                        continue;
                    }
                    open = Some((id.to_owned(), Decimal::ZERO, Decimal::ZERO));
                }
                let Some((_, debits, credits)) = open.as_mut() else {
                    continue;
                };
                let amount = number(&row["amount"]).unwrap_or_default();
                match text(&row, "debit_credit_flag") {
                    "D" => *debits += amount,
                    "C" => *credits += amount,
                    _ => {}
                }
            }
        }
        if let Some((done, debits, credits)) = open {
            self.close(j, &done, debits, credits)?;
        }
        Ok(())
    }

    fn close(&mut self, j: &Journal, id: &str, debits: Decimal, credits: Decimal) -> Result<(), Error> {
        let (org, posted, date): (Option<String>, Option<String>, Option<i64>) = j
            .conn
            .query_row(
                "SELECT organization_party_id,is_posted,transaction_date FROM d1_acctg_trans WHERE acctg_trans_id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(db)?;
        if debits != credits {
            if posted.as_deref() == Some("Y") {
                self.unbalanced.insert(id.to_owned());
            } else {
                self.drafts += 1;
            }
        }
        let month = date.and_then(|us| Timestamp::from_microsecond(us).ok()).map_or_else(
            || "undated".into(),
            |at| self.zone.to_datetime(at).strftime("%Y-%m").to_string(),
        );
        let sums = self.months.entry((org.unwrap_or_default(), month)).or_default();
        sums.transactions += 1;
        sums.debits += debits;
        sums.credits += credits;
        Ok(())
    }
}

impl Ledger<'_> {
    /// Whether a row names a record the source (for a table a set imports) or the target (for one none does) does not
    /// hold.
    fn unknown(&mut self, j: &Journal, source: &ValueMap, named: &[(&str, &str)]) -> Result<bool, Error> {
        for (column, table) in named {
            let Some(id) = field(source, column) else {
                continue;
            };
            if let Some((_, key)) = IMPORTED.iter().find(|(name, _)| name == table) {
                // every identifier is a fixed member of IMPORTED: no source value enters SQL
                let sql = format!("SELECT EXISTS(SELECT 1 FROM d1_{table} WHERE {key}=?)");
                if !j.conn.query_row(&sql, [id], |r| r.get::<_, bool>(0)).map_err(db)? {
                    return Ok(true);
                }
                continue;
            }
            let (name, entity, key) = INSTALLED
                .iter()
                .find(|(name, ..)| name == table)
                .ok_or_else(|| Error::new(format!("No key of {table}")))?;
            if self.known.contains(&(*name, id.to_owned())) {
                continue;
            }
            let mut found = false;
            let value = Value::string(id);
            self.target
                .rows(entity, &[key.to_string()], Some((key, &value)), &mut |_| {
                    found = true;
                    Ok(())
                })?;
            if !found {
                return Ok(true);
            }
            self.known.insert((*name, id.to_owned()));
        }
        Ok(false)
    }
}

impl Mapper for Ledger<'_> {
    fn preflight(
        &mut self,
        _: &[Mapping],
        source: &mut dyn SnapshotSource,
        j: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        let mut evidence = payments::evidence();
        for t in &mut evidence {
            if t.name == "acctg_trans" {
                t.columns.extend(["is_posted", "transaction_date"].map(String::from));
            }
        }
        evidence.extend(named());
        index(evidence, source, j, limit)?;
        self.sums = Sums::default();
        self.sums.zone = source.zones().database;
        self.sums.balance(source, j, limit)
    }

    fn remarks(&self) -> Vec<String> {
        let mut said: Vec<String> = self
            .sums
            .months
            .iter()
            .map(|((org, month), sums)| {
                format!(
                    "ledger {org} {month}: {} transactions, debits {}, credits {}",
                    sums.transactions, sums.debits, sums.credits
                )
            })
            .collect();
        if !self.sums.unbalanced.is_empty() {
            said.push(format!(
                "{} posted transactions whose debits are not their credits fail as ledger_unbalanced",
                self.sums.unbalanced.len()
            ));
        }
        if self.sums.drafts > 0 {
            said.push(format!(
                "{} unposted transactions whose debits are not their credits are imported as the drafts they are",
                self.sums.drafts
            ));
        }
        said
    }

    fn project(&mut self, m: &Mapping, source: &ValueMap, _: Option<&[Value]>, j: &Journal) -> Result<Outcome, Error> {
        let Some(post) = field(source, "acctg_trans_id") else {
            // a statement line matched to no posting is java-payments'
            return Ok(Outcome::Excluded("in_settlement"));
        };
        let known = j
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM d1_acctg_trans WHERE acctg_trans_id=?)",
                [post],
                |r| r.get::<_, bool>(0),
            )
            .map_err(db)?;
        if !known {
            return Ok(Outcome::Failed("ledger_transaction_unknown"));
        }
        if !outside(&j.conn, post)? {
            return Ok(Outcome::Excluded("in_settlement"));
        }
        let mut row = project_columns(source);
        match m.name.as_str() {
            "acctg_trans" => {
                let org = field(source, "organization_party_id");
                let internal = j
                    .conn
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM d1_party_role WHERE party_id=? AND role_type_id='OrgInternal')",
                        [org],
                        |r| r.get::<_, bool>(0),
                    )
                    .map_err(db)?;
                if !internal {
                    return Ok(Outcome::Failed("ledger_organization_unknown"));
                }
                if self.sums.unbalanced.contains(post) {
                    return Ok(Outcome::Failed("ledger_unbalanced"));
                }
                if self.unknown(j, source, &NAMED)? {
                    return Ok(Outcome::Failed("ledger_reference_unknown"));
                }
                // the reversals are linked by the second pass, once both are written
                row.shift_remove("reversedByAcctgTransId");
                row.shift_remove("reverseOfAcctgTransId");
            }
            "acctg_trans_links" => {
                if let Some(outcome) = reversal(j, source)? {
                    return Ok(outcome);
                }
            }
            "acctg_trans_entry" => {
                if let Some(blocked) = dependency(j, "acctg_trans", &source["acctg_trans_id"])? {
                    return Ok(blocked);
                }
                if self.unknown(j, source, &[("gl_account_id", "gl_account")])? {
                    return Ok(Outcome::Failed("ledger_account_unknown"));
                }
                if self.unknown(j, source, &ENTRY_NAMED)? {
                    return Ok(Outcome::Failed("ledger_reference_unknown"));
                }
            }
            "payment_method_trans" => {
                if let Some(blocked) = dependency(j, "acctg_trans", &source["acctg_trans_id"])? {
                    return Ok(blocked);
                }
                if let Some(outcome) = statement(j, source, &mut row)? {
                    return Ok(outcome);
                }
            }
            _ => return Err(Error::new(format!("Unknown ledger mapping {}", m.name))),
        }
        Ok(Outcome::Write {
            key: m.table.key(source)?,
            row,
        })
    }
}
