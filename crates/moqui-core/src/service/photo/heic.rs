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

//! A HEIC's size and blocks of metadata, by heifer, with no pixel decoded.

use std::panic::AssertUnwindSafe;

use heifer_isobmff::boxes::Property;

use super::details::Opened;
use super::parts::{Block, Role};
use super::Fault;

pub(super) fn open(bytes: &[u8]) -> Result<Opened, Fault> {
    // a panic in it is this file's fault, as in `images_heic.rs`
    std::panic::catch_unwind(AssertUnwindSafe(|| open_unguarded(bytes))).unwrap_or(Err(Fault::BadInput))
}

fn open_unguarded(bytes: &[u8]) -> Result<Opened, Fault> {
    let info = heifer::read_info(bytes).map_err(|_| Fault::BadInput)?;
    if info.width == 0 || info.height == 0 {
        return Err(Fault::BadInput);
    }
    let mut opened = Opened {
        sides: (info.width, info.height),
        turned: false,
        blocks: Vec::new(),
    };
    // a sequence has no picture with metadata of its own
    if !info.has_primary_image {
        return Ok(opened);
    }
    let file = heifer::HeifFile::parse(bytes).map_err(|_| Fault::BadInput)?;
    opened.turned = file
        .item_properties(file.primary_id)
        .is_ok_and(|mut all| all.any(|one| matches!(one, Property::Rotation(_) | Property::Mirror(_))));
    // each by itself: one that cannot be read leaves the others
    let mut add = |role, block: Option<Vec<u8>>| {
        opened.blocks.extend(block.map(|bytes| Block { role, at: 0, bytes }));
    };
    add(Role::Tiff, file.exif(file.primary_id).ok().flatten());
    add(Role::Xmp, file.xmp(file.primary_id).ok().flatten());
    add(Role::Iptc, file.iptc(file.primary_id).ok().flatten());
    Ok(opened)
}
