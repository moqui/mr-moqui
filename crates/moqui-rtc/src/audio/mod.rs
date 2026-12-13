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

//! The call audio core (plans/archive/Comms-Framework.md §5.1, §5.2, §6.4; the M0 gate in §6.2): the codecs, resampling, a
//! decoder per leg with its jitter buffer, and the mix-minus mixer that SIP legs, the mixed recording (W5) and captions
//! (W6) share.
//!
//! Everything here works on 20 ms frames of 48 kHz mono `i16` PCM ([`RATE`], [`FRAME`]), the rate of the browsers'
//! Opus. A SIP leg's codec runs at its own rate and goes through [`resample`].
//!
//! - [`opus`]: the Opus encoder and decoder of moqui-audio (opus-rs, a pure-Rust port of libopus 1.6), with loss
//!   concealment and in-band FEC, and [`opus::OpusCodec`], Opus behind the [`Codec`] trait.
//! - [`g711`] (μ-law and A-law) and [`g722`], in house; [`codec::by_name`] gives any of them behind one [`Codec`]
//!   trait, by its SDP name.
//! - [`resample`]: moqui-audio's polyphase windowed-sinc resampler, between 8, 16 and 48 kHz here.
//! - [`jitter::LegDecoder`]: a leg's Opus frames, reordered by RTP time, to one PCM frame a tick, concealing gaps.
//! - [`mixer::Mixer`]: each tick, everyone but a given leg, saturated to `i16`, with each leg's level.
//! - [`room::AudioRoom`]: the frames a room's tap hands out ([`crate::tap::OwnedFrame`]), decoded and mixed each tick.
//!
//! None of this runs on the media thread: a [`crate::tap::QueueTap`] copies the encoded frames out, and the consumer
//! decodes and mixes on its own thread. So a slow mixer drops frames at the queue, never stalls forwarding (§6.4).

pub mod codec;
pub mod g711;
pub mod g722;
pub mod jitter;
pub mod mixer;
pub mod opus;
pub mod room;

pub use codec::{Codec, CodecError};
/// The resampler, moqui-audio's (plans/archive/Machine-Learning.md §2.1.1).
pub use moqui_audio::resample;
/// The rate, frame, level and sample helpers, moqui-audio's.
pub use moqui_audio::{level_dbov, saturate, to_i16, FRAME, FRAME_MS, RATE, SILENT_DBOV};

#[cfg(test)]
mod tests;
