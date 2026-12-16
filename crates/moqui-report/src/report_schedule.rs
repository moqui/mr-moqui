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

//! A report schedule is two rows: the legacy `moqui.screen.ScreenScheduled` (timing, output, recipients of an
//! owner-mode schedule, the `paused` switch the runner reads for every schedule) and its extension
//! `moqui.report.ReportSchedule` (the definition, the owner, the delivery mode, the cap, the pause reason and the
//! revision; plans/archive/data-model-review/Framework-Content.md 2.7). The code reads one value with both rows' fields
//! ([`read`], [`owned_by`]) and writes it back through [`save`], which puts each field on its own row.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::{error::Error, object::Value};

pub(crate) const SCHEDULE: &str = "moqui.screen.ScreenScheduled";
pub(crate) const REPORT: &str = "moqui.report.ReportSchedule";

/// The fields of [`REPORT`], beside its key.
pub(crate) const REPORT_FIELDS: [&str; 6] = [
    "reportDefinitionId",
    "reportOwnerUserId",
    "deliveryMode",
    "recipientCap",
    "pausedReason",
    "versionNumber",
];

fn id_of(row: &EntityValue) -> &str {
    row.get("screenScheduledId").and_then(Value::as_str).unwrap_or("")
}

/// The report fields of the schedule `id` set on `row` (its `ScreenScheduled` row), for reading; a plain screen
/// schedule has none.
///
/// # Errors
///
/// When the extension cannot be read.
pub(crate) fn merge(facade: &EntityFacade, mut row: EntityValue) -> Result<EntityValue, Error> {
    let id = id_of(&row).to_owned();
    if let Some(report) = facade
        .find(REPORT)?
        .use_cache(false)
        .eq("screenScheduledId", Value::string(&id))
        .one()?
    {
        for name in REPORT_FIELDS {
            if let Some(value) = report.get(name) {
                row.set(name, value.clone());
            }
        }
    }
    Ok(row)
}

/// The schedule `id` with its report fields; locked (its `ScreenScheduled` row) when `lock`.
///
/// # Errors
///
/// When a row cannot be read.
pub(crate) fn read(facade: &EntityFacade, id: &str, lock: bool) -> Result<Option<EntityValue>, Error> {
    let found = facade
        .find(SCHEDULE)?
        .use_cache(false)
        .eq("screenScheduledId", Value::string(id))
        .for_update(lock)
        .one()?;
    found.map(|row| merge(facade, row)).transpose()
}

/// The report schedules of `owner`, by id, each with its report fields.
///
/// # Errors
///
/// When a row cannot be read.
pub(crate) fn owned_by(facade: &EntityFacade, owner: &str) -> Result<Vec<EntityValue>, Error> {
    let reports = facade
        .find(REPORT)?
        .use_cache(false)
        .eq("reportOwnerUserId", Value::string(owner))
        .order_by("screenScheduledId", false)
        .list()?;
    let mut rows = Vec::new();
    for report in reports.iter() {
        let id = id_of(report);
        if let Some(row) = read(facade, id, false)? {
            rows.push(row);
        }
    }
    Ok(rows)
}

/// Write `row` (a value [`read`] gave, or a new `ScreenScheduled` value with report fields set on it): each field to
/// its own row, the extension made when it is missing.
///
/// # Errors
///
/// When a write fails.
pub(crate) fn save(facade: &EntityFacade, row: &EntityValue, create: bool) -> Result<(), Error> {
    let id = id_of(row).to_owned();
    if id.is_empty() {
        return Err(Error::new("a report schedule needs its id"));
    }
    let mut screen = facade.make_value(SCHEDULE)?;
    let mut report = facade.make_value(REPORT)?;
    for (name, value) in row.fields().iter() {
        if REPORT_FIELDS.contains(&&**name) {
            report.set(&**name, value.clone());
        } else if &**name != "lastUpdatedStamp" {
            screen.set(&**name, value.clone());
        }
    }
    report.set("screenScheduledId", Value::string(&id));
    if create {
        screen.create(facade)?;
        report.create(facade)
    } else {
        screen.update(facade)?;
        report.create_or_update(facade)
    }
}

/// Set report fields of the schedule `id` alone, as an update of its extension.
///
/// # Errors
///
/// When the write fails.
pub(crate) fn update_report(facade: &EntityFacade, id: &str, fields: &[(&str, Value)]) -> Result<i64, Error> {
    facade
        .find(REPORT)?
        .eq("screenScheduledId", Value::string(id))
        .update_all(fields.iter().map(|(name, value)| ((*name).to_owned(), value.clone())))
}
