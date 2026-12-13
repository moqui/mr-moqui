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

//! The model store (plans/archive/Machine-Learning.md §2.3): `moqui_ml_meta::store`, which has no candle
//! (plans/archive/ML-Helper.md §2.1), at its old path, with [`need`]'s functions that open a device to say where
//! weights are held on it.

pub use moqui_ml_meta::store::*;

pub mod need;

#[cfg(test)]
pub(crate) mod scratch;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
