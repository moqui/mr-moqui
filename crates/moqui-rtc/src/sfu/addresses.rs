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

//! Whose the datagrams from an address are. A STUN check says itself which connection it is for, and is signed with that
//! connection's password; everything else goes by where it comes from. Anybody in a call can sign a check for their own leg
//! and send it with somebody else's address as its source, so:
//!
//! - An address is learned only from a check, for the leg the check names.
//! - It is the leg's whose check came from it first, until none came for [`HELD_FOR`]. A link to another media node takes it
//!   from a leg at once: the nodes' addresses are known beforehand, and no browser is at one.
//! - A few are kept of each leg ([`HELD_MOST`]), and a leg checked from too many ends ([`CHECKED_MOST`]).
//!
//! A phone that changes networks is checked from its new address, which it then has besides the old one.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use super::{PeerId, Proto};

/// An address is the leg's whose check came from it first, until none came for this long: a browser checks each few seconds.
pub(super) const HELD_FOR: Duration = Duration::from_secs(30);
/// The addresses kept of one leg, those something came from last. A browser has one for each of its networks and relays.
pub(super) const HELD_MOST: usize = 8;
/// The addresses one leg may be checked from until it restarts ICE: its ICE session keeps each of them until then.
pub(super) const CHECKED_MOST: usize = 512;

pub(super) type Address = (Proto, SocketAddr);

struct Holder {
    peer: PeerId,
    /// When its last check came from there.
    checked: Instant,
    /// When anything did.
    heard: Instant,
}

#[derive(Default)]
struct OfPeer {
    held: Vec<Address>,
    checked_from: HashSet<Address>,
}

/// What a check makes of the address it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Learned {
    /// It is the leg's.
    Own,
    /// It is another's, and stays so.
    Anothers,
    /// It is one more than a leg may have.
    TooMany,
}

#[derive(Default)]
pub(super) struct Addresses {
    holders: HashMap<Address, Holder>,
    peers: HashMap<PeerId, OfPeer>,
}

impl Addresses {
    pub(super) fn holder(&self, from: Address) -> Option<PeerId> {
        self.holders.get(&from).map(|holder| holder.peer)
    }

    /// Something that is no check came from an address that is known.
    pub(super) fn heard(&mut self, from: Address, now: Instant) {
        if let Some(holder) = self.holders.get_mut(&from) {
            holder.heard = now;
        }
    }

    /// A check for `peer` came from this address. `outranks` when it takes the address from whoever has it.
    pub(super) fn learn(&mut self, from: Address, peer: PeerId, outranks: bool, now: Instant) -> Learned {
        if let Some(holder) = self.holders.get_mut(&from) {
            if holder.peer == peer {
                (holder.checked, holder.heard) = (now, now);
                return Learned::Own;
            }
            if !outranks && now.saturating_duration_since(holder.checked) < HELD_FOR {
                return Learned::Anothers;
            }
        }
        let own = self.peers.entry(peer).or_default();
        if !own.checked_from.contains(&from) {
            if own.checked_from.len() >= CHECKED_MOST {
                return Learned::TooMany;
            }
            own.checked_from.insert(from);
        }
        if own.held.len() >= HELD_MOST {
            let heard = |address: &Address| self.holders.get(address).map(|holder| holder.heard);
            let oldest = own.held.iter().copied().min_by_key(heard);
            if let Some(oldest) = oldest {
                own.held.retain(|address| *address != oldest);
                self.holders.remove(&oldest);
            }
        }
        own.held.push(from);
        let holder = Holder {
            peer,
            checked: now,
            heard: now,
        };
        if let Some(last) = self.holders.insert(from, holder) {
            if let Some(last) = self.peers.get_mut(&last.peer) {
                last.held.retain(|address| *address != from);
            }
        }
        Learned::Own
    }

    /// The peer's ICE session began again, and let go of where it was checked from. What it has stays its own meanwhile.
    pub(super) fn restarted(&mut self, peer: PeerId) {
        if let Some(own) = self.peers.get_mut(&peer) {
            own.checked_from.clear();
        }
    }

    pub(super) fn forget(&mut self, peer: PeerId) {
        let held = self.peers.remove(&peer).map(|own| own.held).unwrap_or_default();
        for address in held {
            self.holders.remove(&address);
        }
    }

    /// The addresses a peer has.
    #[cfg(test)]
    pub(super) fn held(&self, peer: PeerId) -> Vec<Address> {
        let held = self.holders.iter().filter(|(_, holder)| holder.peer == peer);
        held.map(|(address, _)| *address).collect()
    }

    /// Whether each of the two maps says what the other does.
    #[cfg(test)]
    pub(super) fn agree(&self) -> bool {
        let held: usize = self.peers.values().map(|own| own.held.len()).sum();
        held == self.holders.len()
            && self.peers.iter().all(|(peer, own)| {
                let mut addresses = own.held.iter();
                addresses.all(|address| self.holder(*address) == Some(*peer))
            })
    }
}
