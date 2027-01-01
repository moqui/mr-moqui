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

//! The built-in speech worker without the `llm` feature (plans/archive/Machine-Learning.md §2.7): `calls/agent@url`
//! `local:` answers `notBuiltIn`, so the agent leg ends with that reason. The worker itself is `worker/mod.rs`.

use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;

use super::transport::ChannelTransport;

/// The URL scheme of the built-in worker.
pub(crate) const SCHEME: &str = "local:";

/// The leg a worker would serve.
#[derive(Debug, Clone)]
pub(crate) struct Leg {
    pub room: String,
    pub call: String,
    pub user: Option<String>,
    pub owner: moqui_core::edge::owner::Owner,
}

/// No worker in this build: `notBuiltIn`.
pub(crate) fn open(
    _factory: &Arc<ExecutionContextFactory>,
    _url: &str,
    _leg: &Leg,
) -> Result<ChannelTransport, &'static str> {
    Err("notBuiltIn")
}
