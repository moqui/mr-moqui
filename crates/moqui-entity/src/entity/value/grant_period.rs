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

//! User grants occupy half-open intervals of one group and subject. The id names an interval, not the
//! business match. Lock the latter before reading its intervals, even when none exists yet (R18).

use sha2::{Digest, Sha256};

use super::{EntityFacade, Error, FieldMap, Value};

pub(super) struct Grant {
    scope: &'static str,
    id: &'static str,
    subject: &'static str,
}

pub(super) fn grant(entity: &str) -> Option<Grant> {
    match entity {
        "moqui.security.UserGroupMember" => Some(Grant {
            scope: "UserGroupMember",
            id: "userGroupMemberId",
            subject: "userId",
        }),
        "moqui.security.UserGroupPermission" => Some(Grant {
            scope: "UserGroupPermission",
            id: "userGroupPermissionId",
            subject: "userPermissionId",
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
        let group = required("userGroupId")?;
        let subject = required(self.subject)?;
        let id = required(self.id)?;
        let period = Interval::read(fields)?;
        // Length-prefix the group so free-form ids with embedded delimiters still name distinct pairs.
        let mut key = format!("{}:{group}{subject}", group.len());
        // A permission alone can occupy all 255 characters of lockKey. Literal keys start with a digit.
        if key.len() > 255 {
            key = format!("h{}", moqui_lib::codec::hex_encode(&Sha256::digest(key.as_bytes())));
        }
        facade.lock_named_row(self.scope, &key)?;
        let current = facade
            .find(entity)?
            .eq("userGroupId", Value::string(group))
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
