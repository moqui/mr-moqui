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

//! The decrypt log's side in the entity facade (plans/archive/Sealed-Secrets.md §3.10, A decrypt log): each read that opens an
//! encrypted field is told to the [`DecryptLog`] the framework sets, with the record and the key version and never the
//! value; a field marked `audit="required"` is not read when its line cannot be written.

use moqui_db::model::FieldAudit;
use moqui_lib::error::Error;

use super::crypto::{audit_hmac, FieldKeys};
use super::facade::EntityFacade;

/// One read of an encrypted field: what the line of the decrypt log names.
#[derive(Debug, Clone)]
pub struct DecryptRead<'a> {
    /// The entity the value is stored in (a view's member entity, not the view).
    pub entity: &'a str,
    pub field: &'a str,
    /// The record's primary key values, in definition order.
    pub pk: &'a [String],
    /// The key version the value was written under (`field.2`), or `java` for a value in a format of Moqui Java.
    pub key_id: &'a str,
    pub audit: FieldAudit,
    /// An HMAC of the value under the audit key, for a field marked `audit-hmac="true"`.
    pub value_hmac: Option<String>,
}

/// Where the framework keeps the decrypt log ([`EntityFacade::set_decrypt_log`]).
pub trait DecryptLog: Send + Sync {
    /// Record `read`. An error means its line could not be written: for an `audit="required"` field the read then
    /// fails; for any other the log keeps a count of the lines it lost (a gap) and the read goes on.
    ///
    /// # Errors
    ///
    /// The line could not be written (only asked of a `required` field at once).
    fn record(&self, read: &DecryptRead<'_>) -> Result<(), Error>;
}

/// The key version of a stored value: the id in a `v2` value, `java` for the formats of Moqui Java.
#[must_use]
pub fn stored_key_id(stored: &str) -> &str {
    stored
        .strip_prefix(super::crypto::V2_PREFIX)
        .and_then(|rest| rest.split(':').next())
        .unwrap_or("java")
}

impl EntityFacade {
    /// Tell the decrypt log of one read of `field` of `entity` (the entity it is stored in), bound to `pk`, whose stored
    /// text was `stored` and whose value is `plain`. With no log set, nothing.
    ///
    /// # Errors
    ///
    /// A field marked `audit="required"` whose line could not be written: the read must not answer the value.
    pub(crate) fn log_decrypt(
        &self,
        entity: &str,
        field: &str,
        pk: &[String],
        stored: &str,
        plain: &str,
        keys: Option<&FieldKeys>,
    ) -> Result<(), Error> {
        let Some(log) = self.decrypt_log() else {
            return Ok(());
        };
        let (audit, hmac) = self
            .with_entity(entity, |definition, _, _| {
                Ok(definition
                    .fields
                    .iter()
                    .find(|candidate| candidate.name == field)
                    .map(|candidate| (candidate.audit, candidate.audit_hmac))
                    .unwrap_or_default())
            })
            .unwrap_or_default();
        // a field read on a hot path is counted, with no line of its own to carry an HMAC: none is made
        let value_hmac = (hmac && audit != FieldAudit::Count)
            .then_some(keys)
            .flatten()
            .map(|keys| audit_hmac(keys, entity, field, plain));
        let read = DecryptRead {
            entity,
            field,
            pk,
            key_id: stored_key_id(stored),
            audit,
            value_hmac,
        };
        match log.record(&read) {
            Ok(()) => Ok(()),
            Err(err) if audit == FieldAudit::Required => Err(Error::new(format!(
                "{entity}.{field} is read only with a line in the decrypt log, which could not be written"
            ))
            .with_source(err)),
            Err(_) => Ok(()),
        }
    }
}

#[cfg(test)]
#[path = "decrypt_log_tests.rs"]
mod tests;
