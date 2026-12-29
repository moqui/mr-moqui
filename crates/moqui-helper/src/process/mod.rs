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

//! mr-moqui's side of a helper process (plans/archive/Media.md §2.3 "One supervisor", moved from moqui-mesh's
//! `helper::network`, plans/archive/Chat-Mesh.md §4.9 CM11b): one supervisor that every helper protocol plugs into as a
//! [`Layer`].
//!
//! - **The process** ([`Spawn`]): the program the operator installed ([`CommandSpawn`]) or a test's fake. Its standard
//!   input carries the protocol's commands, written by a thread of its own through a bounded queue ([`WRITE_QUEUE`]),
//!   so a helper that does not read never holds a caller or a lock ([`Link::send`]); its standard output the answers
//!   and events, read a bounded line at a time and handed to the layer ([`Layer::line`]); its standard error its log,
//!   kept ([`Link::log_tail`], at most [`LOG_LINES`] of at most [`LOG_LINE_MAX`] bytes) and passed to `tracing`, at most
//!   [`LOG_RATE`] a second. Its environment is the server's `PATH`, `HOME`, `LANG`, `LC_*` and `RUST_LOG` only; it
//!   leads a process group of its own, killed as one.
//! - **Framing** ([`Framing`]): JSON lines by default; a protocol that frames a byte stream itself (the machine learning
//!   helper's length-prefixed frames of JSON and raw samples) reads its output as bytes ([`Layer::bytes`]) and writes
//!   with [`Link::send_bytes`].
//! - **The run** ([`Supervisor`]): the layer's arguments made, the process started, the layer's hello
//!   ([`Layer::handshake`]), then the link watched: the layer's own work each tick ([`Layer::tick`]) and its watchdog
//!   ([`Layer::hung`]) until the output closes. A program not installed is said as such ([`NOT_INSTALLED`]).
//! - **Restart with backoff.** The helper ending, or taken as hung by the layer's watchdog, ends the run
//!   ([`Ended`]): the layer fails what waited ([`Layer::lost`]) and says why ([`Layer::ended`]), and the helper starts
//!   again after the backoff ([`Backoff`]), doubling to its most, back at its least after a run that lasted; a helper
//!   refused at its hello waits the most. A hung one is killed at once; one that ended has [`STOP_GRACE`].
//! - **The watchdog is the layer's**: the mesh takes a helper as hung after commands in a row with no answer
//!   ([`NoAnswerCount`]); the media helper after no event for a while as a job runs ([`ProgressWatch`]).
//! - **Stop** ([`Supervisor::close`]): its input closed, which ends the helper, then a kill of its process group after
//!   [`STOP_GRACE`], so close never hangs.

#[cfg(feature = "apart")]
pub mod apart;
mod spawn;
mod supervise;
mod watchdog;

pub use spawn::{CommandSpawn, HelperChild, HelperProcess, Spawn, KEPT_ENV};
pub use supervise::{
    Backoff, Ended, Framing, Handshake, Layer, Link, SendError, Supervisor, LOG_LINES, LOG_LINE_MAX, LOG_RATE,
    NOT_INSTALLED, RUN_LASTED, STOP_GRACE, WRITE_QUEUE,
};
pub use watchdog::{HangPolicy, NoAnswerCount, ProgressWatch};

#[cfg(test)]
mod tests;
