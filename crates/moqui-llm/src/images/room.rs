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
//! Which images of a conversation go when it must give room, and in which order: those of earlier turns the model has
//! seen, then those of the newest user message, and last of all the ones it has not seen yet (after its last reply: just
//! attached, or with the results it is about to read). Within each, the oldest first. One that goes unseen says so in
//! its line ([`Gone::NoRoom`]).

use super::send::Limits;
use super::tokens::KEEP_IMAGES;
use super::Gone;
use crate::provider::Role;
use crate::window::History;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Older,
    NewestMessage,
    Unseen,
}

/// An image still sent: its entry and place there.
struct At {
    rank: Rank,
    entry: usize,
    image: usize,
    size: u64,
}

/// The images still sent, in the order they go.
fn order(history: &History) -> Vec<At> {
    let sent = || history.entries.iter().enumerate().filter(|(_, entry)| !entry.compacted);
    let last_of = |role: Role| {
        sent()
            .filter(|(_, entry)| entry.message.role == role)
            .map(|(at, _)| at)
            .next_back()
    };
    let (reply, newest) = (last_of(Role::Assistant), history.user_turns().last().copied());
    let mut all: Vec<At> = sent()
        .flat_map(|(entry, of)| {
            let rank = if reply.is_none_or(|reply| entry > reply) {
                Rank::Unseen
            } else if newest == Some(entry) {
                Rank::NewestMessage
            } else {
                Rank::Older
            };
            let images = of.message.images.iter().enumerate();
            images
                .filter(|(_, image)| image.gone.is_none())
                .map(move |(at, image)| At {
                    rank,
                    entry,
                    image: at,
                    size: image.size,
                })
        })
        .collect();
    // stable: the oldest stays first in its rank
    all.sort_by_key(|at| at.rank);
    all
}

fn leave_out(history: &mut History, gone: &[At]) -> usize {
    for at in gone {
        let entry = &mut history.entries[at.entry];
        entry.message.images[at.image].gone = Some(match at.rank {
            Rank::Unseen => Gone::NoRoom,
            Rank::Older | Rank::NewestMessage => Gone::LeftOut,
        });
        entry.dirty = true;
    }
    gone.len()
}

/// Leave out the images of earlier turns, but the newest of them while fewer than [`KEEP_IMAGES`] stay in all. Out: how
/// many.
pub fn leave_older(history: &mut History) -> usize {
    let all = order(history);
    let older = all.iter().take_while(|at| at.rank == Rank::Older).count();
    let keep = KEEP_IMAGES.saturating_sub(all.len() - older);
    leave_out(history, &all[..older.saturating_sub(keep)])
}

/// Leave out the next image that goes, whichever it is. Out: whether there was one.
pub fn leave_next(history: &mut History) -> bool {
    let all = order(history);
    leave_out(history, &all[..all.len().min(1)]) > 0
}

/// Leave out what is over `limits`, when they do not all fit: those of earlier turns down to half of them, so the next
/// image does not change the history again; the others only over the limits themselves. Out: how many.
pub fn leave_over(history: &mut History, limits: &Limits) -> usize {
    let all = order(history);
    let fits = |count: usize, base64: u64, limits: &Limits| count <= limits.count && base64 <= limits.base64;
    let of = |at: &At| at.size.div_ceil(3) * 4;
    if fits(all.len(), all.iter().map(of).sum(), limits) {
        return 0;
    }
    let half = Limits {
        count: limits.count / 2,
        base64: limits.base64 / 2,
    };
    let (mut kept, mut base64) = (0, 0);
    for at in all.iter().rev() {
        let within = if at.rank == Rank::Older && kept >= KEEP_IMAGES {
            &half
        } else {
            limits
        };
        if !fits(kept + 1, base64 + of(at), within) {
            break;
        }
        kept += 1;
        base64 += of(at);
    }
    leave_out(history, &all[..all.len() - kept])
}
