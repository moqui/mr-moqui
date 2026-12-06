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

//! The default compute pool: candle's own count where it leaves two logical cores, else half of them.

use super::pick_default;

#[test]
fn the_default_pool_matches_candles_split_and_leaves_two_cores() {
    // an M1 Pro: 6 performance cores of 8, and a 10-core one: 8 of 10
    assert_eq!(pick_default(6, 8), 6);
    assert_eq!(pick_default(8, 10), 8);
    // SMT: physical is half the logical either way
    assert_eq!(pick_default(16, 32), 16);
    // no SMT: candle would take every core, so half of them (candle's parts then run in even rounds)
    assert_eq!(pick_default(8, 8), 4);
    assert_eq!(pick_default(2, 2), 1);
    assert_eq!(pick_default(1, 1), 1);
}
