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

use moqui_lib::error::Error as LibError;

use super::{file, Error, Keeper};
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
        file::stage(&self.path, &seal)?.commit()?;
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
        file::stage(&self.path, &seal)?.commit()?;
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

/// Have `facade` keep the "v2 only" marks in `keeper`'s seal file.
pub fn install(facade: &EntityFacade, keeper: Arc<Keeper>) {
    facade.set_v2_only_store(Arc::new(SealMarks { keeper }));
}

#[cfg(test)]
#[path = "v2_only_tests.rs"]
mod tests;
