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

//! Contacts as vCard text, shared by the server's `VCard` tool (moqui-dav's `pim`) and the phone's CardDAV client
//! (`crates/moqui-client/src/carddav`), so both read and write cards with the same code (plans/archive/Comms-Messaging2.md §4,
//! PHOTO).
//!
//! - [`line`]: content lines (RFC 5545 and 6350): unfolding, parameters, escapes, quoted-printable, folding. The
//!   ICalendar tool reads its lines with it too.
//! - [`vcard`]: vCard 2.1, 3.0 and 4.0 read into the flat contact map Mantle's import maps from, and contact maps
//!   written as 4.0 or 3.0, PHOTO both ways.

pub mod line;
pub mod vcard;

#[cfg(test)]
mod tests;
