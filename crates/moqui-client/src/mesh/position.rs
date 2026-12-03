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

//! The app radio's own advert position from this device (plans/archive/Chat-Mesh.md §4.11, CM16). A radio's advert
//! position is public to every radio that hears it, so it is sent only when the user turns it on for that radio
//! ([`RadioSetting::position_out`], off by default) and never otherwise:
//!
//! - **Where it comes from** ([`own_position`]): on a phone the location share's fixes while it sends one (the same
//!   feed the share's service hands Rust, [`super::device_position`]); on the desktop the position entered in the Mesh
//!   radio dialog.
//! - **When it goes** ([`due`]): set on the radio (`MeshNetwork::set_position`) with a flood advert, the first time and
//!   then after a move of [`MOVED_E6`] once [`GAP_MS`] has passed, so a walk does not flood the mesh with adverts.
//! - **Off**: only a position this app set is cleared. Each position it sets is kept in the account's store
//!   ([`SENT_STATE`], so it holds across a restart) before it is set; while the setting is off and the radio's advert
//!   still carries that position, it is cleared (0, 0: none) and a flood advert says so, at most once in
//!   [`CLEAR_EVERY_MS`]; the mark goes once that advert has gone (an advert that failed is sent again), or when the
//!   radio carries another position (one another app set), which is left alone ([`when_off`]). Clearing cannot erase
//!   the copies other radios already keep of an earlier advert.

use super::radio::RadioLink;
use crate::account::RadioSetting;
use crate::app::Client;

/// The account store's name of the position this app last set on the radio, `lat,lon` in millionths.
pub(crate) const SENT_STATE: &str = "position";

/// A position, millionths of a degree: latitude, longitude.
pub type Point = (i32, i32);

/// The least move that sends a new position, millionths of a degree (about 110 m north to south).
pub const MOVED_E6: i64 = 1_000;
/// The least time between two positions sent, milliseconds.
pub const GAP_MS: i64 = 5 * 60_000;
/// The least time between two tries to clear the radio's position, milliseconds.
pub const CLEAR_EVERY_MS: i64 = 60_000;

/// What the radio's link keeps of its position.
#[derive(Default)]
pub(crate) struct State {
    /// The device's latest fix, while the setting sends it.
    pub(crate) fix: Option<Point>,
    /// The position last set on the radio, and when (ms).
    pub(crate) sent: Option<(Point, i64)>,
    /// When the radio's position was last cleared (ms).
    pub(crate) cleared: Option<i64>,
    /// The position this app last set on the radio, as the store keeps it; read once (the outer `None`: not yet).
    pub(crate) mark: Option<Option<Point>>,
}

/// What to do with the radio's position while the setting is off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Off {
    /// The radio still carries the position this app set: clear it, and advertise that.
    Clear,
    /// The radio carries none, its clearing advert not known to have gone: send it (again), then drop the mark.
    Advert,
    /// The radio carries a position this app did not set: drop the mark, leave the radio alone.
    Forget,
    /// Nothing to do now.
    Keep,
}

fn valid((latitude, longitude): Point) -> bool {
    latitude.unsigned_abs() <= 90_000_000 && longitude.unsigned_abs() <= 180_000_000 && (latitude, longitude) != (0, 0)
}

/// The radio's own position from this device: none unless `setting` turns it on; the device's `fix` where there is
/// one (a phone sharing its location), else the position entered; none for a position out of range.
#[must_use]
pub fn own_position(setting: &RadioSetting, fix: Option<Point>) -> Option<Point> {
    if !setting.position_out {
        return None;
    }
    fix.or(setting.latitude_e6.zip(setting.longitude_e6))
        .filter(|point| valid(*point))
}

/// Whether `next` goes on the radio at `now_ms`, after `last` (the position last set and when): the first, else a
/// move of at least [`MOVED_E6`] once [`GAP_MS`] has passed.
#[must_use]
pub fn due(last: Option<(Point, i64)>, next: Point, now_ms: i64) -> bool {
    match last {
        None => true,
        Some(((latitude, longitude), at)) => {
            let moved = (i64::from(next.0) - i64::from(latitude))
                .abs()
                .max((i64::from(next.1) - i64::from(longitude)).abs());
            moved >= MOVED_E6 && now_ms.saturating_sub(at) >= GAP_MS
        }
    }
}

/// What the radio's advert position needs at `now_ms` with the setting off: cleared while it is still the one this
/// app set (`mark`), and its clearing advert sent while the mark stays and the radio carries none, each at most once
/// in [`CLEAR_EVERY_MS`] (`last_try`); the mark dropped once the radio carries one another app set; else nothing (the
/// setting on, no mark, or a radio that cannot say).
#[must_use]
pub fn when_off(
    setting: &RadioSetting,
    radio: Option<Point>,
    mark: Option<Point>,
    last_try: Option<i64>,
    now_ms: i64,
) -> Off {
    let (Some(mark), Some(radio)) = (mark, radio) else {
        return Off::Keep;
    };
    if setting.position_out {
        return Off::Keep;
    }
    let act = if radio == mark {
        Off::Clear
    } else if radio == (0, 0) {
        Off::Advert
    } else {
        return Off::Forget;
    };
    if last_try.is_none_or(|at| now_ms.saturating_sub(at) >= CLEAR_EVERY_MS) {
        act
    } else {
        Off::Keep
    }
}

fn parse_mark(text: &str) -> Option<Point> {
    let (latitude, longitude) = text.split_once(',')?;
    Some((latitude.trim().parse().ok()?, longitude.trim().parse().ok()?))
}

/// The position this app last set on the account's radio, as its store keeps it.
fn stored_mark(client: &Client, account: &str) -> Option<Point> {
    client
        .with_store(account, |store| store.mesh_state(SENT_STATE))
        .flatten()
        .as_deref()
        .and_then(parse_mark)
}

/// Keep (or drop, `None`) the position this app set on the account's radio.
fn keep_mark(client: &Client, link: &RadioLink, mark: Option<Point>) {
    moqui_lib::sync::lock(&link.position).mark = Some(mark);
    let text = mark.map(|(latitude, longitude)| format!("{latitude},{longitude}"));
    if let Some(Err(err)) = client.with_store(&link.account, |store| store.set_mesh_state(SENT_STATE, text.as_deref()))
    {
        tracing::warn!(
            "Mesh radio of {}: the position it set was not kept: {err}",
            link.account
        );
    }
}

/// A degree from millionths.
fn degrees(e6: i32) -> f64 {
    f64::from(e6) / 1e6
}

/// The radio's thread, connected: its position set and advertised when due; off, the position this app set cleared
/// while the radio still carries it ([`when_off`]).
pub(crate) fn step(client: &Client, link: &RadioLink, now_ms: i64) {
    let loaded = moqui_lib::sync::lock(&link.position).mark;
    let mark = match loaded {
        Some(mark) => mark,
        None => {
            let mark = stored_mark(client, &link.account);
            moqui_lib::sync::lock(&link.position).mark = Some(mark);
            mark
        }
    };
    let (next, off) = {
        let mut state = moqui_lib::sync::lock(&link.position);
        let off = when_off(&link.setting, link.core.own_position(), mark, state.cleared, now_ms);
        if matches!(off, Off::Clear | Off::Advert) {
            state.cleared = Some(now_ms);
        }
        let next = own_position(&link.setting, state.fix).filter(|next| due(state.sent, *next, now_ms));
        (next, off)
    };
    if off == Off::Forget {
        keep_mark(client, link, None);
        return;
    }
    if off == Off::Clear {
        if let Err(err) = link.core.set_position(0.0, 0.0) {
            tracing::info!(
                "Mesh radio of {}: its advert position was not cleared: {err}",
                link.account
            );
            return;
        }
    }
    if matches!(off, Off::Clear | Off::Advert) {
        // the mark stays until the mesh has been told: a failed advert goes again
        match link.core.send_advert(true) {
            Ok(()) => keep_mark(client, link, None),
            Err(err) => tracing::info!("Mesh radio of {}: its advert was not sent: {err}", link.account),
        }
        return;
    }
    let Some(next) = next else { return };
    // noted first: a radio that refuses is not asked again until the next move
    moqui_lib::sync::lock(&link.position).sent = Some((next, now_ms));
    // this app's own, kept before it is set (a stop in between still clears it later): cleared when the setting is
    // turned off, and never one another app sets
    keep_mark(client, link, Some(next));
    if let Err(err) = link.core.set_position(degrees(next.0), degrees(next.1)) {
        tracing::info!("Mesh radio of {}: its advert position was not set: {err}", link.account);
        return;
    }
    if let Err(err) = link.core.send_advert(true) {
        tracing::info!("Mesh radio of {}: its advert was not sent: {err}", link.account);
    }
}

#[cfg(test)]
#[path = "position_tests.rs"]
mod tests;
