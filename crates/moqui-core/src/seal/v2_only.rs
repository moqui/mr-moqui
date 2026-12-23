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

//! The "v2 only" mark of each entity, kept in `seal.json` (plans/archive/Sealed-Secrets.md §3.2, No fallback; S1.5): once an
//! entity holds no value of an encrypted field in a format of Moqui Java (the rewrap moved them all), one read there is
//! refused, neither Java's ciphertext nor plaintext. The mark is in the seal's file, not the database, so a writer of
//! the database cannot clear it by putting an old-format row back. Each runtime (each cluster member) has its own
//! seal file and so its own marks: the rewrap marks the entities on the member that runs it.

use std::sync::Arc;

use moqui_entity::entity::rewrap::OldValue;
use moqui_lib::error::Error as LibError;

use super::{file, Error, Keeper};
use crate::cluster::lock::Name;
use crate::entity::EntityFacade;

impl Keeper {
    /// Whether `entity` is marked "v2 only" in this runtime's seal file.
    #[must_use]
    pub fn is_v2_only(&self, entity: &str) -> bool {
        self.inner()
            .file
            .as_ref()
            .is_some_and(|seal| seal.v2_only.contains(entity))
    }

    /// Mark `entity` "v2 only" in the seal file; one marked already is left.
    ///
    /// # Errors
    ///
    /// The runtime has no seal yet, another process changed the seal's root, or the file cannot be written.
    pub fn mark_v2_only(&self, entity: &str) -> Result<(), Error> {
        let mut inner = self.inner();
        if inner.ephemeral {
            return Ok(());
        }
        let held = file::lock(&self.path)?;
        self.refresh(&mut inner, &held)?;
        let Some(seal) = inner.file.as_ref() else {
            return Err(Error::new("this runtime has no seal yet"));
        };
        if seal.v2_only.contains(entity) {
            return Ok(());
        }
        let mut seal = seal.clone();
        seal.v2_only.insert(entity.to_string());
        self.write(&inner, &mut seal)?;
        inner.file = Some(seal);
        Ok(())
    }

    /// Clear every mark: the database under the seal was replaced (a clean database under a kept seal, or a restore of
    /// one from before the marks), so its rows may hold old-format values again that a rewrap moves.
    ///
    /// # Errors
    ///
    /// The runtime has no seal yet, or the file cannot be written.
    pub fn clear_v2_only(&self) -> Result<(), Error> {
        let mut inner = self.inner();
        if inner.ephemeral {
            return Ok(());
        }
        let held = file::lock(&self.path)?;
        self.refresh(&mut inner, &held)?;
        let Some(seal) = inner.file.as_ref() else {
            return Err(Error::new("this runtime has no seal yet"));
        };
        if seal.v2_only.is_empty() {
            return Ok(());
        }
        let mut seal = seal.clone();
        seal.v2_only.clear();
        self.write(&inner, &mut seal)?;
        inner.file = Some(seal);
        Ok(())
    }
}

/// The entity facade's store of the marks: this runtime's seal file.
pub struct SealMarks {
    keeper: Arc<Keeper>,
}

impl moqui_entity::entity::rewrap::V2OnlyStore for SealMarks {
    fn is_v2_only(&self, entity: &str) -> bool {
        self.keeper.is_v2_only(entity)
    }

    fn mark_v2_only(&self, entity: &str) -> Result<(), LibError> {
        self.keeper.mark_v2_only(entity).map_err(Into::into)
    }
}

/// Start the rewrap of every encrypted field (`moqui_entity::entity::rewrap::rewrap_all`) on a thread of its own and
/// return at once: for `moqui operator rotate`, once a new field key version is active (plans/archive/Sealed-Secrets.md §3.11).
/// What it did is logged.
///
/// # Errors
///
/// The thread cannot be started.
pub fn start_rewrap(facade: EntityFacade) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("moqui-rewrap".to_string())
        .spawn(move || {
            let reports = moqui_entity::entity::rewrap::rewrap_all(&facade, "");
            let sum =
                |pick: fn(&moqui_entity::entity::rewrap::RewrapReport) -> u64| reports.iter().map(pick).sum::<u64>();
            tracing::info!(
                "rewrap done: {} rows rewrapped, {} skipped, {} values still in a format of Moqui Java",
                sum(|report| report.rewrapped),
                sum(|report| report.skipped),
                sum(|report| report.old_format_left)
            );
        })
        .map(|_| ())
}

/// The row of `moqui.server.NamedLock` that says a start found every encrypted value of the database in `v2`: no start
/// looks again, on any node, until an import from Moqui Java removes it ([`forget_checked`]).
const CHECKED: Name<'static> = Name::new("FieldFormat", "v2");

/// The line a server's start logs of the first value it finds that is not `v2`, and whether it is an error: one while such
/// values are refused, naming the setting that reads them and the rewrap; a warning while `entity-facade@crypt-read-java`
/// is on, with a value to rewrap or with none left. `None` where there is nothing to say.
#[must_use]
pub fn old_values_line(found: Option<&OldValue>, read_java: bool) -> Option<(bool, String)> {
    const REWRAP: &str = "org.moqui.impl.EntityServices.rewrap#EncryptedFields";
    const STATUS: &str = "org.moqui.impl.EntityServices.get#EncryptedFieldStatus";
    const JAVA: &str = "entity-facade@crypt-read-java";
    const PLAIN: &str = "entity-facade@crypt-read-plain";
    let Some(found) = found else {
        return read_java.then(|| {
            let text = format!(
                "{JAVA} is true and no value is in a format of Moqui Java: once the migration is done set it to \
                 false, so a value without an integrity check is refused"
            );
            (false, text)
        });
    };
    let place = format!(
        "{}{} of {}",
        if found.audit_copy {
            "a copy in the audit log of "
        } else {
            ""
        },
        found.field,
        found.entity
    );
    let (kind, setting) = if found.java {
        ("is in a format of Moqui Java", JAVA)
    } else {
        ("is plain text, never encrypted", PLAIN)
    };
    let more = format!("There may be others: {STATUS} counts them");
    Some(if read_java && found.java {
        let text = format!(
            "A value of an encrypted field {kind}, with no integrity check: {place}. {more}. Run {REWRAP}, then set \
             {JAVA} to false"
        );
        (false, text)
    } else {
        let text = format!(
            "A value of an encrypted field {kind}, which this server does not read: {place}. {more}. They are kept as \
             they are. Set {setting} to true, restart, run {REWRAP}, then set it back to false"
        );
        (true, text)
    })
}

/// Look for a value that is not `v2` on a thread of its own, once a server has started, and log what [`old_values_line`]
/// says: a database with none is read through, so a start does not wait for it, and only once ([`CHECKED`]).
///
/// # Errors
///
/// The thread cannot be started.
pub fn start_old_values_check(facade: EntityFacade) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("moqui-old-values".to_string())
        .spawn(move || match check_old_values(&facade) {
            Ok(Some((true, text))) => tracing::error!("{text}"),
            Ok(Some((false, text))) => tracing::warn!("{text}"),
            Ok(None) => {}
            Err(err) => tracing::error!(error = %err, "the check for encrypted values that are not v2 was not done"),
        })
        .map(|_| ())
}

/// What a start has to say of the values that are not `v2` ([`old_values_line`]). While Java's formats are read values
/// may still come in, so it looks at every start and keeps no mark.
fn check_old_values(facade: &EntityFacade) -> Result<Option<(bool, String)>, LibError> {
    let read_java = facade.crypt_read_java();
    if read_java {
        forget_checked(facade)?;
    } else if CHECKED.exists(facade)? {
        return Ok(None);
    }
    let found = moqui_entity::entity::rewrap::first_old_value(facade)?;
    if found.is_none() && !read_java {
        CHECKED.ensure(facade, crate::user::now_millis())?;
    }
    Ok(old_values_line(found.as_ref(), read_java))
}

/// Have the next start look for values that are not `v2` again: an import from Moqui Java writes to this database.
///
/// # Errors
///
/// The database cannot be written.
pub fn forget_checked(facade: &EntityFacade) -> Result<(), LibError> {
    CHECKED.remove(facade).map_err(Into::into)
}

/// Have `facade` keep the "v2 only" marks in `keeper`'s seal file.
pub fn install(facade: &EntityFacade, keeper: Arc<Keeper>) {
    facade.set_v2_only_store(Arc::new(SealMarks { keeper }));
}

#[cfg(test)]
#[path = "v2_only_tests.rs"]
mod tests;
