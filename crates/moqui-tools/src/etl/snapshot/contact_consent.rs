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

//! Write the consent a Java address's solicitation flag stands for (plans/archive/Data-Model-Review.md 12 #26; Party.md §7). In MR
//! Moqui whether an address may be solicited is `PartyConsent`'s and `PartyContactMech.allowSolicitation` is derived from
//! it, so an address `java-party-contacts` brings with the flag `N` gets the withdrawal of its marketing purpose (an
//! email address's `PcpMarketingEmail`, a phone number's `PcpPhone`), once for the address however many purposes it has.
//! A Java flag has no organization, actor or time of its own: the row is global, from the import (`PcsImport`), dated by
//! the contact row's last change. A `Y` never becomes a grant (it would broaden permission for every organization): it
//! fails for review, as the contact set does. An address of another kind has no marketing purpose and is left out.

use super::{
    journal::encode,
    shared::{field, java_id, primary, table, Pages},
    source::SnapshotSource,
    Journal, Mapper, Mapping, Outcome,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use std::collections::BTreeMap;

const TABLE: &str = "party_contact_mech";

/// The purpose a refused address withdraws, by its kind.
fn purpose_of(kind: &str) -> Option<&'static str> {
    match kind {
        "CmtEmailAddress" => Some("PcpMarketingEmail"),
        "CmtTelecomNumber" => Some("PcpPhone"),
        _ => None,
    }
}

struct ContactConsent {
    /// The source's contact mechanisms and their kinds.
    kinds: BTreeMap<String, String>,
    /// For each refused address (party and contact mechanism), the key of the first of its contact rows: the one that writes.
    first: BTreeMap<(String, String), String>,
}

pub(super) fn prepare() -> (Vec<Mapping>, impl Mapper) {
    let links = table(
        TABLE,
        "party_id contact_mech_id contact_mech_purpose_id from_date",
        "allow_solicitation last_updated_stamp",
    );
    (
        vec![primary("mantle.party.PartyConsent", links)],
        ContactConsent {
            kinds: BTreeMap::new(),
            first: BTreeMap::new(),
        },
    )
}

/// Whether a contact row refuses solicitation.
fn refuses(row: &ValueMap) -> bool {
    field(row, "allow_solicitation") == Some("N")
}

impl Mapper for ContactConsent {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        _journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        let [mapping] = mappings else {
            return Err(Error::new("Expected the party contact mechanism mapping"));
        };
        let mechs = table("contact_mech", "contact_mech_id", "contact_mech_type_enum_id");
        let mechs = source.table("public", &mechs.name, &mechs.columns, &mechs.key)?;
        self.kinds.clear();
        let mut pages = Pages::new(&mechs, limit);
        while let Some(page) = pages.next(source)? {
            for row in page {
                if let (Some(id), Some(kind)) =
                    (field(&row, "contact_mech_id"), field(&row, "contact_mech_type_enum_id"))
                {
                    self.kinds.insert(id.into(), kind.into());
                }
            }
        }
        // the rows come in key order, so the first one seen of an address is its first
        self.first.clear();
        let mut pages = Pages::new(&mapping.table, limit);
        while let Some(page) = pages.next(source)? {
            for row in page {
                if !refuses(&row) {
                    continue;
                }
                let (Some(party), Some(mech)) = (field(&row, "party_id"), field(&row, "contact_mech_id")) else {
                    continue;
                };
                let key = encode(&mapping.table.key(&row)?)?;
                self.first.entry((party.into(), mech.into())).or_insert(key);
            }
        }
        Ok(())
    }

    fn project(
        &mut self,
        mapping: &Mapping,
        source: &ValueMap,
        _assigned: Option<&[Value]>,
        _journal: &Journal,
    ) -> Result<Outcome, Error> {
        match field(source, "allow_solicitation") {
            None | Some("") => return Ok(Outcome::Excluded("no-solicitation-choice")),
            Some("N") => {}
            // never a grant for every organization from a flag with no purpose, actor or time
            Some(_) => return Ok(Outcome::Failed("review-contact-consent")),
        }
        let (Some(party), Some(mech)) = (field(source, "party_id"), field(source, "contact_mech_id")) else {
            return Ok(Outcome::Failed("missing-contact-mechanism"));
        };
        let Some(kind) = self.kinds.get(mech) else {
            return Ok(Outcome::Failed("missing-contact-mechanism"));
        };
        let Some(purpose) = purpose_of(kind) else {
            return Ok(Outcome::Excluded("no-solicitation-purpose"));
        };
        let key = encode(&mapping.table.key(source)?)?;
        if self.first.get(&(party.to_string(), mech.to_string())) != Some(&key) {
            return Ok(Outcome::Excluded("same-address-consent"));
        }
        let id = java_id("CS", &[TABLE, party, mech]);
        let changed = match &source["last_updated_stamp"] {
            Value::Null => source["from_date"].clone(),
            stamp => stamp.clone(),
        };
        let row: ValueMap = [
            ("partyConsentId", id.clone()),
            ("partyId", Value::string(party)),
            ("contactMechId", Value::string(mech)),
            ("purposeEnumId", Value::string(purpose)),
            ("statusId", Value::string("PconWithdrawn")),
            ("consentDate", changed.clone()),
            ("sourceEnumId", Value::string("PcsImport")),
            (
                "evidenceText",
                Value::string("Java PartyContactMech.allowSolicitation N, imported as the address's withdrawal"),
            ),
            ("lastUpdatedStamp", changed),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect();
        Ok(Outcome::Write { key: vec![id], row })
    }
}
