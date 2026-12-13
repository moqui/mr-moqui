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

//! MeshCore's companion protocol (plans/archive/Chat-Mesh.md §4.1): our own codec, written against the protocol
//! document (docs.meshcore.io/companion_protocol) and, where it is silent or differs, the companion firmware's sources
//! (`examples/companion_radio/MyMesh.cpp`, v1.18.0, MIT), read as references and not linked.
//!
//! - [`frame`]: stream framing for serial and TCP; Bluetooth passes whole frames.
//! - [`Command`] and [`Event`]: typed frames each way, with no I/O and no clock.
//! - [`Session`]: one command in flight with its timeout, pushes apart; time is passed in.
//! - [`Connection`]: a session on a link of its own threads, with reconnect and backoff.
//! - [`MeshCore`]: the [`crate::MeshNetwork`] trait over a connection.

// One public path for each item: the modules are the crate's, their items re-exported here; the codes are public as
// `consts`.
mod client;
pub(crate) mod command;
mod connection;
pub mod consts;
mod event;
mod frame;
mod session;

pub use client::{hashtag_secret, mesh_contact, mesh_event, MeshCore, PrefixMatch, TRAITS};
pub use command::{Command, DataRoute, RawCommand, StatsKind};
pub use connection::{ConnectOptions, Connection, LinkEvent, Status};
pub use event::{
    hex, path_byte_len, path_hops, unhex, AdvertType, ChannelData, ChannelMessage, Contact, ContactMessage, DeviceInfo,
    ErrorCode, Event, PublicKey, SecretKey, SelfInfo, Stats, TextType,
};
pub use frame::{encode_frame, Direction, FrameDecoder, FrameTooLong};
pub use session::{ExchangeError, Framing, Output, Reply, Session, DEFAULT_TIMEOUT};

/// The codec without a session: bytes in, events out, commands in, bytes out. For a caller that matches replies
/// itself; most use [`Session`].
pub struct Codec {
    framing: Framing,
    decoder: FrameDecoder,
}

impl Codec {
    pub fn new(framing: Framing) -> Self {
        Codec {
            framing,
            decoder: FrameDecoder::new(Direction::FromRadio),
        }
    }

    /// Stream bytes in any pieces (serial, TCP): the events of every frame they complete.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Event> {
        self.decoder
            .push(bytes)
            .iter()
            .map(|frame| Event::decode(frame))
            .collect()
    }

    /// One whole frame (a Bluetooth notification).
    pub fn decode_frame(&self, frame: &[u8]) -> Event {
        Event::decode(frame)
    }

    /// A command's bytes for the link: framed on a stream, as is on Bluetooth.
    pub fn encode(&self, command: &Command) -> Result<Vec<u8>, FrameTooLong> {
        let payload = command.encode();
        match self.framing {
            Framing::Stream => encode_frame(Direction::ToRadio, &payload),
            Framing::Datagram if payload.len() > consts::MAX_FRAME_SIZE => Err(FrameTooLong(payload.len())),
            Framing::Datagram => Ok(payload),
        }
    }
}

#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod tests;
