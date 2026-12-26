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

//! Helper processes speaking JSON lines (plans/archive/Media.md §2.3 "One supervisor"): a program of its own, such as
//! `moqui-gpl-helper`, that mr-moqui starts and talks to over its standard input and output, one JSON object a line. The
//! protocols are mr-moqui's and CC0 (docs/interfaces/Mesh-Helper.md, docs/interfaces/Media-Helper.md); this crate is
//! what they share. No framework dependency.
//!
//! - [`lookup`]: where a helper's program is found (beside the server's executable, then on the `PATH`, or as
//!   configured).
//! - `proto` (feature `proto`): the line framing (`read_line`, `LineSplitter`, `write_line`, `MAX_LINE`), the
//!   envelope of a typed line (`encode_line`, `parse_line`, `decode_body` with its `Check`), the version agreement
//!   (`negotiate`, `EXIT_VERSION`) and `open_enum!`. A helper links it through its protocol's crate.
//! - `process` (feature `process`): mr-moqui's side, the process started (`Spawn`, `CommandSpawn`) and supervised
//!   (`Supervisor`) for a protocol's `Layer`, with the watchdogs a layer picks from (`NoAnswerCount`,
//!   `ProgressWatch`). With `apart`, one request answered by a process that then ends (`process::apart`).
//! - `confine` (feature `confine`): what such a process does to hold itself: Landlock, seccomp, no core dump.

#[cfg(feature = "confine")]
pub mod confine;
pub mod lookup;
#[cfg(feature = "process")]
pub mod process;
#[cfg(feature = "proto")]
pub mod proto;

/// serde for `open_enum!`, which expands in the protocol crates.
#[cfg(feature = "proto")]
#[doc(hidden)]
pub use serde as __serde;
