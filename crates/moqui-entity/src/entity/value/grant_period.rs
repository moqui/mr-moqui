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

//! User grants occupy half-open intervals of one owner and subject. The id names an interval, not the
//! business match. Lock the latter before reading its intervals, even when none exists yet (R18).

use sha2::{Digest, Sha256};

use super::{Condition, EntityFacade, Error, FieldMap, Value};

pub(super) struct Grant {
    scope: &'static str,
    id: &'static str,
    owner: &'static str,
    subject: &'static str,
}

pub(super) fn grant(entity: &str) -> Option<Grant> {
    match entity {
        "moqui.security.UserGroupMember" => Some(Grant {
            owner: "userGroupId",
            scope: "UserGroupMember",
            id: "userGroupMemberId",
            subject: "userId",
        }),
        "moqui.security.UserGroupPermission" => Some(Grant {
            owner: "userGroupId",
            scope: "UserGroupPermission",
            id: "userGroupPermissionId",
            subject: "userPermissionId",
        }),
        "moqui.call.PhoneNumberUser" => Some(Grant {
            owner: "phoneNumber",
            scope: "PhoneNumberUser",
            id: "phoneNumberUserId",
            subject: "userId",
        }),
        "moqui.agent.AgentPresenterDirector" => Some(Grant {
            owner: "presenterSessionId",
            scope: "AgentPresenterDirector",
            id: "agentPresenterDirectorId",
            subject: "userId",
        }),
        "moqui.basic.email.EmailAccountUser" => Some(Grant {
            owner: "emailAccountId",
            scope: "EmailAccountUser",
            id: "emailAccountUserId",
            subject: "userId",
        }),
        _ => None,
    }
}

#[derive(PartialEq)]
struct Interval {
    start: jiff::Timestamp,
    end: Option<jiff::Timestamp>,
}

impl Interval {
    fn read(fields: &FieldMap) -> Result<Self, Error> {
        let Some(Value::Timestamp(start)) = fields.get("fromDate") else {
            return Err(Error::new("Missing or invalid grant start"));
        };
        let end = match fields.get("thruDate") {
            None | Some(Value::Null) => None,
            Some(Value::Timestamp(end)) if end >= start => Some(*end),
            _ => return Err(Error::new("Invalid grant end or end before start")),
        };
        Ok(Self { start: *start, end })
    }

    fn overlaps(&self, other: &Self) -> bool {
        // An immediately cancelled period remains in history and grants no access.
        self.end != Some(self.start)
            && other.end != Some(other.start)
            && self.end.is_none_or(|end| other.start < end)
            && other.end.is_none_or(|end| self.start < end)
    }
}

impl Grant {
    /// Lock the business match of `owner` and `subject` until the transaction ends.
    fn lock(&self, facade: &EntityFacade, owner: &str, subject: &str) -> Result<(), Error> {
        // Length-prefix the owner so free-form ids with embedded delimiters still name distinct pairs.
        let mut key = format!("{}:{owner}{subject}", owner.len());
        // A permission alone can occupy all 255 characters of lockKey. Literal keys start with a digit.
        if key.len() > 255 {
            key = format!("h{}", moqui_lib::codec::hex_encode(&Sha256::digest(key.as_bytes())));
        }
        facade.lock_named_row(self.scope, &key)
    }

    pub(super) fn check(
        &self,
        facade: &EntityFacade,
        entity: &str,
        fields: &FieldMap,
        stored: Option<&FieldMap>,
    ) -> Result<(), Error> {
        let required = |name: &str| {
            fields
                .get(name)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| Error::new(format!("Missing {name} on {entity}")))
        };
        let owner = required(self.owner)?;
        let subject = required(self.subject)?;
        let id = required(self.id)?;
        let period = Interval::read(fields)?;
        self.lock(facade, owner, subject)?;
        let current = facade
            .find(entity)?
            .eq(self.owner, Value::string(owner))
            .eq(self.subject, Value::string(subject))
            .disable_authz()
            .use_cache(false)
            .for_update(true)
            .list()?;
        let mut matched = false;
        for row in current.iter() {
            let other = Interval::read(row.fields())?;
            if row.get(self.id).and_then(Value::as_str) == Some(id) {
                matched = true;
                if let Some(original) = stored {
                    if other != Interval::read(original)? {
                        return Err(Error::new(format!("{entity} period changed concurrently")));
                    }
                }
            } else if period.overlaps(&other) {
                return Err(Error::new(format!("{entity} overlaps an existing grant period")));
            }
        }
        if stored.is_some() && !matched {
            return Err(Error::new(format!(
                "{entity} period is missing or has a different subject"
            )));
        }
        Ok(())
    }
}

impl EntityFacade {
    /// The half-open period containing `at`. Grant starts are required. An open end grants access indefinitely.
    pub fn grant_in_effect(at: Value) -> Condition {
        Condition::and(vec![
            Condition::less_equal("fromDate", at.clone()),
            Condition::or(vec![Condition::is_null("thruDate"), Condition::greater("thruDate", at)]),
        ])
    }

    /// Lock a group, phone number, presenter session or email account and its subject until the
    /// caller's transaction ends. Take this before reading a grant to change it, matching the
    /// order of the entity write (named lock, then rows).
    ///
    /// # Errors
    ///
    /// When `entity` is not a grant entity, an id is empty, or there is no transaction.
    pub fn lock_grant_periods(&self, entity: &str, owner: &str, subject: &str) -> Result<(), Error> {
        let Some(grant) = grant(entity) else {
            return Err(Error::new(format!("{entity} has no grant periods")));
        };
        if owner.is_empty() || subject.is_empty() {
            return Err(Error::new(format!(
                "Locking {entity} periods needs a {} and a {}",
                grant.owner, grant.subject
            )));
        }
        grant.lock(self, owner, subject)
    }
}
