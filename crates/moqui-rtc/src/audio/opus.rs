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

//! Opus for the call audio core (plans/archive/Comms-Framework.md §6.4): the encoder and decoder are moqui-audio's
//! (plans/archive/Machine-Learning.md §2.1.1), re-exported here, and [`OpusCodec`] puts them behind the [`Codec`] trait
//! for a SIP leg that negotiated Opus.

pub use moqui_audio::opus::{packet_valid, OpusDecoder, OpusEncoder, VOICE_BITRATE};

use super::codec::{Codec, CodecError};
use super::RATE;

/// Opus behind the [`Codec`] trait: a SIP leg that negotiated Opus.
pub struct OpusCodec {
    encoder: OpusEncoder,
    decoder: OpusDecoder,
}

impl OpusCodec {
    pub fn new() -> Result<Self, CodecError> {
        Ok(OpusCodec {
            encoder: OpusEncoder::new(VOICE_BITRATE)?,
            decoder: OpusDecoder::new()?,
        })
    }
}

impl Codec for OpusCodec {
    fn name(&self) -> &'static str {
        "opus"
    }

    fn rate(&self) -> u32 {
        RATE
    }

    fn encode(&mut self, pcm: &[i16], out: &mut Vec<u8>) -> Result<(), CodecError> {
        out.extend_from_slice(self.encoder.encode(pcm)?);
        Ok(())
    }

    fn decode(&mut self, payload: &[u8], out: &mut Vec<i16>) -> Result<(), CodecError> {
        self.decoder.decode(payload, out).map(|_| ())
    }

    fn conceal(&mut self, samples: usize, out: &mut Vec<i16>) {
        self.decoder.conceal(samples, out);
    }
}
