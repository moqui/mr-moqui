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

//! A chat sound worked on in process (plans/archive/Media.md §2.5 "Chat"), by moqui-audio: a voice note's WebM remuxed to Ogg
//! Opus, never re-encoded, and a WAV's or Ogg Opus file's waveform.

/// The WebM `bytes`' Opus as an Ogg Opus file, and its length in milliseconds; its first second decoded back before
/// it is answered, so a file that would not play never takes the original's place.
pub(super) fn remux_webm(bytes: &[u8]) -> Result<(Vec<u8>, u64), String> {
    let serial = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.subsec_nanos())
        .unwrap_or(1);
    let remuxed = moqui_audio::webm::to_ogg_opus(bytes, serial)?;
    match moqui_audio::ogg::decode_opus(&remuxed.ogg, 1) {
        Ok(pcm) if !pcm.is_empty() => Ok((remuxed.ogg, remuxed.duration_ms)),
        Ok(_) => Err("the remuxed Ogg Opus has no audio".to_string()),
        Err(why) => Err(format!("the remuxed Ogg Opus does not decode: {why}")),
    }
}

/// A WAV's or Ogg Opus file's `count` peaks and its length in milliseconds; refused for one of `max_seconds` or longer,
/// whose waveform the media helper reads whole.
pub(super) fn waveform(bytes: &[u8], count: u32, max_seconds: usize) -> Result<(Vec<u8>, u64), String> {
    let wave = moqui_audio::peaks::of_file(bytes, count as usize, max_seconds)?;
    if wave.duration_ms >= (max_seconds as u64).saturating_mul(1000) {
        return Err(format!("longer than {max_seconds} seconds"));
    }
    Ok((wave.peaks, wave.duration_ms))
}
