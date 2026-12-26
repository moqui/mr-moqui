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

//! The built-in machine learning engine in a helper process (plans/archive/ML-Helper.md §2.1, H1, H-4;
//! docs/interfaces/Ml-Helper.md): one `moqui_ml::session::Engine`, many sessions, over the process's standard input
//! and output in moqui-ml-proto's frames. The server (moqui-llm's `local::remote`) starts it, supervises it and talks to
//! it; desktop and Android keep the engine in their own process.
//!
//! - [`serve`]: the helper's life. Its hello (versions, engine, build, devices, memory), the server's welcome and
//!   configure, then the server's messages read on the calling thread, which never waits on a call: an open runs on a
//!   thread of its own, each session's calls on its session's thread, and every answer goes out through one writer
//!   thread behind a bounded queue. A cancel stops the call it names (or gives up an open's wait), a close lets the
//!   session go, and the end of the input (or a shutdown) shuts the engine down.
//! - [`hello`]: what the helper says of itself: the devices this build computes on, opened and probed.
//! - [`sandbox`]: the helper's limits on itself: no core dump, and on Linux Landlock to the configure's directories
//!   and a seccomp filter against new sockets.
//! - [`log`]: the engine's own log, to standard error, which the server keeps and passes on; a model script's log lines
//!   go to the server as messages.
//! - [`api`]: the serve mode, `moqui-ml-helper serve` (plans/archive/Candle-Vulkan.md §6, RH2): OpenAI's API over HTTP from
//!   this engine, for a server or a desktop on another machine.
//! - [`standalone`]: the helper with no server (RH3): its own settings, the framework's scripts and catalog in the
//!   binary, and `moqui-ml-helper pull` and `list`.

pub mod api;
pub mod hello;
pub mod log;
pub mod sandbox;
mod serve;
pub mod standalone;

pub use serve::{serve, Options};

/// This helper's version, as its hello says it.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The source revision this helper was built from (build.rs: `MOQUI_BUILD_REVISION`, else the git commit, else
/// `unknown`), as its hello says it, which the server compares with its own.
pub const REVISION: &str = env!("MOQUI_ML_HELPER_REVISION");
