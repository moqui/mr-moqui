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

//! The datasets of IPTC that say something of a photo: its title, caption, keywords and the date it was made. They are in a
//! block of their own, or in one of Photoshop's blocks among others.

use super::text_of;

/// Photoshop's block that has the datasets.
const IPTC_BLOCK: u16 = 0x0404;
/// The most datasets and blocks that are looked through.
const MOST: usize = 4096;

#[derive(Debug, Default)]
pub(super) struct Iptc {
    pub(super) title: Option<String>,
    pub(super) caption: Option<String>,
    pub(super) keywords: Vec<String>,
    /// The date and the time as EXIF would have them, the time with its zone.
    pub(super) created: Option<String>,
}

pub(super) fn read(block: &[u8]) -> Iptc {
    let mut rest = photoshop(block).unwrap_or(block);
    let mut found = Iptc::default();
    let (mut date, mut time) = (None, None);
    for _ in 0..MOST {
        let [0x1c, record, number, high, low, after @ ..] = rest else {
            break;
        };
        // a length of over 32,767 bytes is said another way, which nothing that is read here needs
        let size = usize::from(u16::from_be_bytes([*high, *low]));
        let Some((value, after)) = after.split_at_checked(size).filter(|_| size < 0x8000) else {
            break;
        };
        rest = after;
        if *record != 2 {
            continue;
        }
        let once = |place: &mut Option<String>| {
            if place.is_none() {
                *place = Some(text_of(value));
            }
        };
        match number {
            5 => once(&mut found.title),
            25 => found.keywords.push(text_of(value)),
            55 => once(&mut date),
            60 => once(&mut time),
            120 => once(&mut found.caption),
            _ => {}
        }
    }
    found.created = date.and_then(|date| {
        let digits = |text: &str, size: usize| {
            text.get(..size)
                .filter(|part| part.bytes().all(|byte| byte.is_ascii_digit()))
                .map(str::to_string)
        };
        let date = digits(&date, 8)?;
        let mut made = format!("{}:{}:{}", &date[..4], &date[4..6], &date[6..]);
        if let Some((time, clock)) = time.as_deref().and_then(|time| Some((time, digits(time, 6)?))) {
            made.push_str(&format!(
                " {}:{}:{}{}",
                &clock[..2],
                &clock[2..4],
                &clock[4..],
                &time[6..]
            ));
        }
        Some(made)
    });
    found
}

/// The datasets among Photoshop's blocks: each its mark, number, name and size, and padded to an even size.
fn photoshop(block: &[u8]) -> Option<&[u8]> {
    let mut rest = block.strip_prefix(b"Photoshop 3.0\0").unwrap_or(block);
    for _ in 0..MOST {
        let [high, low, name, after @ ..] = rest.strip_prefix(b"8BIM")? else {
            return None;
        };
        // the name's length and its text, together padded
        let after = after.get(usize::from(*name | 1)..)?;
        let (size, after) = after.split_first_chunk::<4>()?;
        let size = usize::try_from(u32::from_be_bytes(*size)).ok()?;
        let data = after.get(..size)?;
        if u16::from_be_bytes([*high, *low]) == IPTC_BLOCK {
            return Some(data);
        }
        rest = after.get(size.checked_add(size % 2)?..)?;
    }
    None
}
