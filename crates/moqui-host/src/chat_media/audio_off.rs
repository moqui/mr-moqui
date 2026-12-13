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

//! A chat sound worked on in process, in a build without moqui-audio (no `rtc` feature): nothing is, so a voice note
//! stays as it came unless the media helper converts it, and a waveform comes from the helper only.

/// Not in this build.
pub(super) fn remux_webm(_bytes: &[u8]) -> Result<(Vec<u8>, u64), String> {
    Err("this build reads no WebM (the rtc feature)".to_string())
}

/// Not in this build.
pub(super) fn waveform(_bytes: &[u8], _count: u32, _max_seconds: usize) -> Result<(Vec<u8>, u64), String> {
    Err("this build decodes no audio (the rtc feature)".to_string())
}
