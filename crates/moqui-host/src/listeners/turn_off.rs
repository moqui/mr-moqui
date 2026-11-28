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

//! The TURN server's entry in a build without it (the `rtc` feature): its row says not built, and its switch turned on,
//! at the start or while the server runs, is logged. Live as the built entry is, so its setting's conf class is the
//! same in every build.

use moqui_core::context::conf_env::switch_on;
use moqui_core::startup::State;
use moqui_lib::error::Error;

use super::{Ctx, Listener, Stage, StopPhase, Wanted, Wrapped};
use crate::port_check::Target;

const NAME: &str = "TURN";
const ENABLED: &str = "media-server/turn-server@enabled";

pub(crate) struct Turn;

impl Turn {
    pub(crate) fn new() -> Self {
        Self
    }
}

impl Listener for Turn {
    /// Whether its switch is on: the start runs again, and logs, when it changes.
    type Bind = bool;
    type InPlace = ();
    type Run = Wrapped<std::convert::Infallible>;

    fn name(&self) -> &'static str {
        NAME
    }

    fn stage(&self) -> Stage {
        Stage::Comms
    }

    fn stop_phase(&self) -> StopPhase {
        StopPhase::BeforeFactory
    }

    /// As the built entry: after call media.
    fn stop_rank(&self) -> u8 {
        3
    }

    fn live(&self) -> bool {
        true
    }

    fn selectors(&self) -> &'static [&'static str] {
        &[ENABLED]
    }

    fn wanted(&self, ctx: &Ctx) -> Wanted<bool, ()> {
        Wanted::On {
            bind: switch_on(&ctx.conf.value(ENABLED).unwrap_or_default()),
            in_place: (),
        }
    }

    fn start(&self, ctx: &Ctx, enabled: &bool, _in_place: &()) -> Result<Option<Self::Run>, Error> {
        if *enabled {
            tracing::error!("{ENABLED} is true but this build has no TURN server (the rtc feature)");
        }
        moqui_core::startup::listener(ctx.factory, NAME, State::NotBuilt);
        Ok(None)
    }

    fn overlaps(&self, _old: &bool, _new: &bool) -> bool {
        true
    }

    fn target(&self, _bind: &bool) -> Option<Target> {
        None
    }
}
