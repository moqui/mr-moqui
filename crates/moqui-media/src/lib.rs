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

//! Media for the framework (plans/archive/Media.md §2.2, M2). No framework dependency.
//!
//! - `proto` (feature `helper-proto`): the JSON lines between mr-moqui and the media helper (`moqui-gpl-helper media`,
//!   which links FFmpeg), CC0, which the helper links too (docs/interfaces/Media-Helper.md): [`proto::Request`] with
//!   its [`proto::Command`]s (`hello`, `probe`, `thumbnail`, `transcode`, `compose`, `waveform`, `pcm`, `cancel`,
//!   `shutdown`), each with its job id and the job's directories ([`proto::JobDirs`]), the built-in and an admin's
//!   presets ([`proto::Preset`]), and [`proto::FromHelper`], the helper's answers, progress and typed errors.
//! - `fake` (feature `fake`): a fake media helper over in-memory pipes, started through moqui-helper's `Spawn`, that a
//!   test scripts: canned probes and thumbnails, progress, a hang, a crash, a memory figure over the limit, a version
//!   refused.

#[cfg(feature = "fake")]
pub mod fake;
#[cfg(feature = "helper-proto")]
pub mod proto;
