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

//! The user's Turns allowed (docs/ai/Assist.md "Settings"): how many steps a run of theirs on the drawer or the terminal
//! may take before it asks to go on, the preference `ASSIST_MAX_TURNS`. It replaces the agent's step cap (or the conf's
//! `limits@max-steps`), up to `limits@user-max-steps`; a standard model's tool calls follow the step cap, so the one
//! number bounds both ([`crate::run::context::Budget::turn_tool_calls`]).

use crate::conf::LimitsConf;

/// The user preference that holds the user's turns.
pub const PREFERENCE: &str = "ASSIST_MAX_TURNS";
/// The values the settings offer; another is taken too, up to the ceiling.
pub const CHOICES: [u32; 5] = [25, 50, 100, 200, 400];

/// `raw` as turns: a whole number above 0, else `None` (empty clears the setting).
///
/// # Errors
///
/// When it is not a whole number above 0, or is above the ceiling (`limits@user-max-steps`, 0 none).
pub fn clean(raw: &str, limits: &LimitsConf) -> Result<Option<u32>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let turns = raw
        .parse::<u32>()
        .ok()
        .filter(|turns| *turns > 0)
        .ok_or_else(|| "Turns allowed is a whole number above 0.".to_string())?;
    if limits.user_max_steps > 0 && turns > limits.user_max_steps {
        return Err(format!("Turns allowed is at most {}.", limits.user_max_steps));
    }
    Ok(Some(turns))
}

/// The user's turns: their preference when it is a whole number above 0, lowered to the ceiling, else `None`. A
/// preference that cannot be read is logged and left out.
#[must_use]
pub fn user_turns(user_id: &str, limits: &LimitsConf) -> Option<u32> {
    let stored = match moqui_core::user::get_preference_for(PREFERENCE, Some(user_id)) {
        Ok(Some(value)) => value,
        Ok(None) => return None,
        Err(error) => {
            tracing::error!("the preference {PREFERENCE} of {user_id} could not be read: {error}");
            return None;
        }
    };
    let turns = stored.trim().parse::<u32>().ok().filter(|turns| *turns > 0)?;
    Some(ceiling(turns, limits))
}

/// `turns` lowered to `limits@user-max-steps` (0 is no ceiling).
#[must_use]
pub fn ceiling(turns: u32, limits: &LimitsConf) -> u32 {
    if limits.user_max_steps > 0 {
        turns.min(limits.user_max_steps)
    } else {
        turns
    }
}
