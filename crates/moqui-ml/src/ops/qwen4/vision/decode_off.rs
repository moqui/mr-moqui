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

//! decode.rs in the phone apps, which have no model that sees and leave the image decoders out.

use super::prepare::{ImageLimits, OP};
use super::Pixels;
use crate::error::{Error, Result};

pub(super) fn decode(_: &[u8], _: &ImageLimits) -> Result<(Pixels, ())> {
    Err(Error::invalid(OP, "this build reads no images"))
}

pub(super) fn upright_size(_: &[u8], _: &ImageLimits) -> Result<(usize, usize)> {
    Err(Error::invalid(OP, "this build reads no images"))
}
