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

//! Java's posting match tables (plans/archive/Data-Model-Review.md K2, R5): `InvoiceTypeTransType`, `ItemTypeGlAccount`,
//! `PaymentInstrumentGlAccount`, `PaymentTypeGlAccount`, `TaxAuthorityGlAccount` and `VarianceReasonGlAccount` have an
//! id of their own in MR and their Java key as fields. A row's id is made from its Java key. The target keeps one row
//! per organization and dimensions (posting refuses two of one rank that answer differently), so a row the target
//! already holds for them (the DefaultSettings rows Java and MR both install) is taken as that row when it names the
//! same accounts, and refused for review (`installed-mapping-differs`) when it does not. Load after the organizations,
//! the accounts, the tax authorities and the enumerations they name.

use super::{
    journal::encode,
    overlap::Installed,
    shared::{camel, id_field, is_id, java_id, primary, project_columns, same_value, table},
    Journal, Mapper, Mapping, Outcome,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};

struct Config {
    table: &'static str,
    entity: &'static str,
    /// The Java key: the dimensions with the organization.
    key: &'static str,
    /// What a row answers, compared with an installed row of the same key.
    answers: &'static str,
}

const CONFIGS: [Config; 6] = [
    Config {
        table: "invoice_type_trans_type",
        entity: "mantle.ledger.config.InvoiceTypeTransType",
        key: "invoice_type_enum_id organization_party_id is_payable",
        answers: "acctg_trans_type_enum_id gl_account_id",
    },
    Config {
        table: "item_type_gl_account",
        entity: "mantle.ledger.config.ItemTypeGlAccount",
        key: "item_type_enum_id organization_party_id direction",
        answers: "gl_account_id",
    },
    Config {
        table: "payment_instrument_gl_account",
        entity: "mantle.ledger.config.PaymentInstrumentGlAccount",
        key: "payment_instrument_enum_id organization_party_id is_payable",
        answers: "gl_account_id",
    },
    Config {
        table: "payment_type_gl_account",
        entity: "mantle.ledger.config.PaymentTypeGlAccount",
        key: "payment_type_enum_id organization_party_id is_payable is_applied",
        answers: "gl_account_id",
    },
    Config {
        table: "tax_authority_gl_account",
        entity: "mantle.ledger.config.TaxAuthorityGlAccount",
        key: "tax_authority_id organization_party_id",
        answers: "gl_account_id",
    },
    Config {
        table: "variance_reason_gl_account",
        entity: "mantle.ledger.config.VarianceReasonGlAccount",
        key: "variance_reason_enum_id organization_party_id",
        answers: "gl_account_id",
    },
];

/// The values a flag of the key may hold: E is the stored "either".
fn flag_values(column: &str) -> Option<&'static [&'static str]> {
    match column {
        "is_payable" | "is_applied" => Some(&["Y", "N", "E"]),
        "direction" => Some(&["I", "O", "E"]),
        _ => None,
    }
}

struct LedgerConfig<'a> {
    target: &'a dyn Installed,
}

pub(super) fn prepare(target: &dyn Installed) -> (Vec<Mapping>, impl Mapper + '_) {
    let mappings = CONFIGS
        .iter()
        .map(|config| {
            let columns = format!("{} last_updated_stamp", config.answers);
            primary(config.entity, table(config.table, config.key, &columns))
        })
        .collect();
    (mappings, LedgerConfig { target })
}

/// What the target holds of a row's organization and dimensions.
enum Held {
    /// The same row, under the installed id.
    Same(Value),
    Differs,
}

impl LedgerConfig<'_> {
    fn held(&self, config: &Config, row: &ValueMap, id: &Value) -> Result<Option<Held>, Error> {
        let id_name = id_field(config.entity);
        let dimensions: Vec<String> = config.key.split_whitespace().map(camel).collect();
        let answers: Vec<String> = config.answers.split_whitespace().map(camel).collect();
        let fields: Vec<String> = [id_name.clone()]
            .into_iter()
            .chain(dimensions.iter().cloned())
            .chain(answers.iter().cloned())
            .collect();
        let organization = row.get("organizationPartyId").cloned().unwrap_or(Value::Null);
        let mut found = None;
        self.target.rows(
            config.entity,
            &fields,
            Some(("organizationPartyId", &organization)),
            &mut |saved| {
                // a row of this set's own id is an interrupted write of it, which the writer compares
                if found.is_some() || saved[&id_name] == *id {
                    return Ok(());
                }
                let at = |name: &String| row.get(name).cloned().unwrap_or(Value::Null);
                if dimensions.iter().all(|name| same_value(&saved[name], &at(name))) {
                    found = Some(if answers.iter().all(|name| same_value(&saved[name], &at(name))) {
                        Held::Same(saved[&id_name].clone())
                    } else {
                        Held::Differs
                    });
                }
                Ok(())
            },
        )?;
        Ok(found)
    }
}

impl Mapper for LedgerConfig<'_> {
    fn project(
        &mut self,
        mapping: &Mapping,
        source: &ValueMap,
        _assigned: Option<&[Value]>,
        _journal: &Journal,
    ) -> Result<Outcome, Error> {
        let config = CONFIGS
            .iter()
            .find(|config| config.entity == mapping.entity)
            .ok_or_else(|| Error::new("Unexpected Java ledger configuration mapping"))?;
        let key = mapping.table.key(source)?;
        let valid = mapping
            .table
            .key
            .iter()
            .zip(&key)
            .all(|(column, value)| match flag_values(column) {
                Some(allowed) => value.as_str().is_some_and(|flag| allowed.contains(&flag)),
                None => is_id(value),
            });
        if !valid {
            return Ok(Outcome::Failed("invalid-mapping-key"));
        }
        let id = java_id("LC", &[config.table, &encode(&key)?]);
        let mut row = project_columns(source);
        row.insert(id_field(config.entity), id.clone());
        match self.held(config, &row, &id)? {
            Some(Held::Same(installed)) => return Ok(Outcome::Reconciled(vec![installed])),
            Some(Held::Differs) => return Ok(Outcome::Failed("installed-mapping-differs")),
            None => {}
        }
        Ok(Outcome::Write { key: vec![id], row })
    }
}
