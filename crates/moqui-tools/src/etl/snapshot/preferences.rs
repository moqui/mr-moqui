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

//! Each organization's accounting preference (plans/archive/data-model-review/Accounting.md 7, `PartyAcctgPreference`). Java's
//! fields are all still the preference's: R42 moved MR's own switches to the dated policies (`AccountingPolicy`,
//! `DocumentPolicy`, `SalesPolicy`, `WarehousePolicy`), none of which Java had, so no Java field becomes a policy row,
//! and `invoiceApprovalRequired` and `allowAccountingSelfApproval`, which Java had not either, keep their defaults. A
//! preference the target installs for the organization (DefaultSettings, which both seed) is taken as that row when
//! every field is the same, and fails as `installed-preference-differs` when one is not, as `java-ledger-config` does.
//! Java's preference has no invoice or order counters (its entity has them commented out, and its numbers come from the
//! sequences `java-sequences` raises), so MR's `invoiceLastNumber`, `orderLastNumber` and `invoiceLastRestartDate` stay
//! empty.

use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};

use super::{
    overlap::Installed,
    shared::{primary, project_columns, same_value, table},
    Journal, Mapper, Mapping, Outcome,
};

const PREFERENCE: &str = "mantle.ledger.config.PartyAcctgPreference";

/// Java's fields (its `party_acctg_preference` columns), which the comparison reads too.
const COLUMNS: &str = "fiscal_year_start_month fiscal_year_start_day real_time_gl_summary hourly_time_period_type_id \
    salary_time_period_type_id tax_form_enum_id payroll_tax_form_enum_id tax_classification_enum_id employer_class_enum_id \
    cogs_method_enum_id base_currency_uom_id local_currency_uom_id invoice_sequence_enum_id invoice_id_prefix \
    use_invoice_id_for_returns order_sequence_enum_id order_id_prefix refund_payment_method_id error_gl_journal_id \
    gl_account_code_mask settlement_term_id";

pub(super) fn prepare(target: &dyn Installed) -> (Vec<Mapping>, impl Mapper + '_) {
    let columns = format!("{COLUMNS} last_updated_stamp");
    let preference = table("party_acctg_preference", "organization_party_id", &columns);
    (vec![primary(PREFERENCE, preference)], Preferences { target })
}

struct Preferences<'a> {
    target: &'a dyn Installed,
}

/// Empty text is no value: Java and the seed loader each write one of them.
fn same(a: &Value, b: &Value) -> bool {
    let blank = |v: &Value| v.is_null() || v.as_str().is_some_and(str::is_empty);
    (blank(a) && blank(b)) || same_value(a, b)
}

impl Mapper for Preferences<'_> {
    fn project(&mut self, m: &Mapping, source: &ValueMap, _: Option<&[Value]>, _: &Journal) -> Result<Outcome, Error> {
        let row = project_columns(source);
        let key = m.table.key(source)?;
        let fields: Vec<String> = row.keys().filter(|name| *name != "lastUpdatedStamp").cloned().collect();
        let mut held = None;
        self.target.rows(
            PREFERENCE,
            &fields,
            Some(("organizationPartyId", &key[0])),
            &mut |saved| {
                held = Some(fields.iter().all(|name| same(&saved[name], &row[name])));
                Ok(())
            },
        )?;
        Ok(match held {
            Some(true) => Outcome::Reconciled(key),
            Some(false) => Outcome::Failed("installed-preference-differs"),
            None => Outcome::Write { key, row },
        })
    }
}
