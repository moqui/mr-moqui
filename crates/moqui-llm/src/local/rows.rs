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

//! The rows of the built-in models beyond their catalog entries (plans/archive/Machine-Learning.md §2.3 "A model added
//! by hand", §2.4, D13): `moqui.llm.LlmLocalModel`, read by the engine when it resolves a model's name and written by
//! the Built-in page's services ([`super::admin`]), and `moqui.llm.LlmLocalModelSpeed`, what a model did when it was
//! tried here. Reference: docs/ai/Built-In-Models.md, "The Built-in page".
//!
//! A row with a `location` is a model added by hand: its directory or weight file, mode and script. A row without one
//! holds only the settings of the catalog model of its id, and its `filesLocation`: the directory its files are read
//! from in place of its directory in the store. The settings, for either: `settingsJson` merged over the
//! catalog entry's settings, `contextLength` as the script's `max_tokens`, `device` and `dtype`, and
//! `idleUnloadMinutes`.

use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};
use serde_json::Value as Json;

use moqui_core::entity::{EntityFacade, EntityValue};

use crate::{int_of, text_of};

/// The models' rows.
pub const LOCAL_MODEL: &str = "moqui.llm.LlmLocalModel";
/// What each model did here, per device.
pub const LOCAL_MODEL_SPEED: &str = "moqui.llm.LlmLocalModelSpeed";

/// The longest id of a model added by hand: an `LlmModel` of the same id is made beside it.
pub const MAX_ID: usize = 40;

/// An `LlmLocalModel` row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LocalModelRow {
    pub id: String,
    pub description: Option<String>,
    /// A model added by hand: its directory or weight file, resolved. `None` for a catalog model's settings.
    pub location: Option<String>,
    /// A catalog model's own files location, resolved: the directory its files are read from in place of its directory
    /// in the store.
    pub files_location: Option<String>,
    /// Use in place: never write to or remove files in the supplied directory.
    pub files_in_place: bool,
    /// Whether the files location was a mount point (another disk's) when it was set: it is refused while nothing is
    /// mounted on it. `None` for a row set some other way (a data load): the engine finds out at its first take.
    pub files_mounted: Option<bool>,
    pub mode: Option<String>,
    /// `component://...`, or the path of a `.js` file in the model's own directory.
    pub script_location: Option<String>,
    /// The SHA-256 a script from the model's directory was confirmed with.
    pub script_sha256: Option<String>,
    pub confirmed_by: Option<String>,
    /// When it was confirmed, in epoch milliseconds.
    pub confirmed_date: Option<i64>,
    /// A JSON object merged over the catalog entry's settings.
    pub settings: Option<Json>,
    pub context_length: Option<u32>,
    pub device: Option<String>,
    pub dtype: Option<String>,
    pub idle_unload_minutes: Option<u64>,
}

impl LocalModelRow {
    /// Whether it is a model added by hand (it has a location).
    pub fn is_hand(&self) -> bool {
        self.location.is_some()
    }

    /// Whether its script is a file of the model's own directory (not a component's), which must be confirmed.
    pub fn own_script(&self) -> bool {
        self.script_location
            .as_deref()
            .is_some_and(|location| !location.starts_with("component://"))
    }

    /// Whether its own script was confirmed (by someone, with a hash).
    pub fn confirmed(&self) -> bool {
        self.confirmed_date.is_some() && self.script_sha256.is_some()
    }

    /// The row as read.
    pub fn of_value(row: &EntityValue) -> LocalModelRow {
        let number = |field: &str| int_of(row, field).filter(|n| *n >= 0);
        LocalModelRow {
            id: text_of(row, "localModelId").unwrap_or_default(),
            description: text_of(row, "description"),
            location: text_of(row, "location"),
            files_location: text_of(row, "filesLocation"),
            files_in_place: text_of(row, "filesInPlace").as_deref() == Some("Y"),
            files_mounted: match text_of(row, "filesMounted").as_deref() {
                Some("Y") => Some(true),
                Some("N") => Some(false),
                _ => None,
            },
            mode: text_of(row, "mode"),
            script_location: text_of(row, "scriptLocation"),
            script_sha256: text_of(row, "scriptHash").map(|hash| hash.to_ascii_lowercase()),
            confirmed_by: text_of(row, "confirmedByUserId"),
            confirmed_date: row.get("confirmedDate").and_then(millis_of),
            settings: text_of(row, "settingsJson").and_then(|text| match serde_json::from_str::<Json>(&text) {
                Ok(json @ Json::Object(_)) => Some(json),
                _ => {
                    tracing::error!(
                        "the settingsJson of built-in model {} is not a JSON object; it is left out",
                        text_of(row, "localModelId").unwrap_or_default()
                    );
                    None
                }
            }),
            context_length: number("contextLength").and_then(|n| u32::try_from(n).ok()),
            device: text_of(row, "device"),
            dtype: text_of(row, "dtype"),
            idle_unload_minutes: number("idleUnloadMinutes").and_then(|n| u64::try_from(n).ok()),
        }
    }

    /// Its settings over its catalog entry's, as the engine builds a spec with them
    /// (`moqui_ml_proto::types::ModelSpec::from_catalog_own`, which the standalone helper's settings share).
    #[cfg(feature = "ml")]
    pub fn own_settings(&self) -> moqui_ml_proto::types::OwnSettings {
        moqui_ml_proto::types::OwnSettings {
            settings: self.settings.clone(),
            context_length: self.context_length,
            device: self.device.clone(),
            dtype: self.dtype.clone(),
        }
    }

    /// What the engine's cached spec of the model depends on in this row.
    pub fn fingerprint(&self) -> String {
        format!(
            "{:?}\u{1}{:?}\u{1}{:?}\u{1}{:?}\u{1}{:?}\u{1}{:?}\u{1}{:?}\u{1}{:?}\u{1}{:?}\u{1}{:?}\u{1}{:?}",
            self.location,
            (&self.files_location, self.files_in_place),
            self.files_mounted,
            self.mode,
            self.script_location,
            self.script_sha256,
            self.confirmed_date,
            self.settings,
            self.context_length,
            self.device,
            self.dtype
        )
    }
}

/// A date-time value as epoch milliseconds.
pub(crate) fn millis_of(value: &Value) -> Option<i64> {
    match value {
        Value::Null => None,
        Value::Timestamp(stamp) => Some(stamp.as_millisecond()),
        Value::I64(n) => Some(*n),
        Value::I32(n) => Some(i64::from(*n)),
        other => {
            let text = to_plain_string(other);
            text.trim().parse::<i64>().ok().or_else(|| {
                text.trim()
                    .parse::<jiff::Timestamp>()
                    .ok()
                    .map(|stamp| stamp.as_millisecond())
            })
        }
    }
}

/// The row of `id`, through the entity cache.
///
/// # Errors
///
/// The entity cannot be read.
pub fn read(facade: &EntityFacade, id: &str) -> Result<Option<LocalModelRow>, Error> {
    Ok(facade
        .find(LOCAL_MODEL)?
        .eq("localModelId", Value::string(id))
        .use_cache(true)
        .disable_authz()
        .one()?
        .as_ref()
        .map(LocalModelRow::of_value))
}

/// Every row, by id.
///
/// # Errors
///
/// The entity cannot be read.
pub fn list(facade: &EntityFacade) -> Result<Vec<LocalModelRow>, Error> {
    Ok(facade
        .find(LOCAL_MODEL)?
        .use_cache(true)
        .disable_authz()
        .order_by("localModelId", false)
        .list()?
        .values()
        .iter()
        .map(LocalModelRow::of_value)
        .collect())
}

/// What a model did when it was last tried here, on one device.
#[derive(Clone, Debug, PartialEq)]
pub struct Speed {
    pub id: String,
    pub device: String,
    pub rate: f64,
    pub unit: String,
}

/// Every speed row.
///
/// # Errors
///
/// The entity cannot be read.
pub fn speeds(facade: &EntityFacade) -> Result<Vec<Speed>, Error> {
    Ok(facade
        .find(LOCAL_MODEL_SPEED)?
        .disable_authz()
        .order_by("localModelId", false)
        .list()?
        .values()
        .iter()
        .filter_map(|row| {
            Some(Speed {
                id: text_of(row, "localModelId")?,
                device: text_of(row, "device")?,
                rate: text_of(row, "rate")?.parse().ok()?,
                unit: text_of(row, "rateUnit").unwrap_or_default(),
            })
        })
        .collect())
}

/// Keeps what `id` did on `device` now, in place of what it did before.
///
/// # Errors
///
/// The row cannot be written.
pub fn store_speed(facade: &EntityFacade, id: &str, device: &str, rate: f64, unit: &str) -> Result<(), Error> {
    let mut row = facade.make_value(LOCAL_MODEL_SPEED)?;
    row.set("localModelId", Value::string(id));
    row.set("device", Value::string(device));
    let rate = rust_decimal::Decimal::from_f64_retain(rate)
        .map(|rate| rate.round_dp(3))
        .unwrap_or_default();
    row.set("rate", Value::Decimal(rate));
    row.set("rateUnit", Value::string(unit));
    row.set("triedDate", moqui_core::user::now_value());
    row.set(
        "triedByUserId",
        moqui_core::user::current_user_id()
            .ok()
            .flatten()
            .map_or(Value::Null, Value::string),
    );
    row.create_or_update(facade)
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
