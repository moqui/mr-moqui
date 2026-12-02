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

use super::*;

const NOW: i64 = 1_800_000_000_000;

fn setting(on: bool, entered: Option<Point>) -> RadioSetting {
    RadioSetting {
        position_out: on,
        latitude_e6: entered.map(|point| point.0),
        longitude_e6: entered.map(|point| point.1),
        ..RadioSetting::default()
    }
}

#[test]
fn a_position_goes_out_only_when_the_user_turned_it_on() {
    let entered = (45_123_450, -111_456_780);
    let fix = (45_200_000, -111_400_000);
    // off (the default): neither the device's fix nor the position entered
    assert_eq!(own_position(&RadioSetting::default(), Some(fix)), None);
    assert_eq!(own_position(&setting(false, Some(entered)), Some(fix)), None);
    // on: the device's fix where it has one (a phone sharing its location), else the position entered
    assert_eq!(own_position(&setting(true, Some(entered)), Some(fix)), Some(fix));
    assert_eq!(own_position(&setting(true, Some(entered)), None), Some(entered));
    assert_eq!(own_position(&setting(true, None), None), None);
    // a position out of range, or none at all (0, 0), never
    assert_eq!(own_position(&setting(true, Some((91_000_000, 0))), None), None);
    assert_eq!(own_position(&setting(true, None), Some((0, 0))), None);
}

#[test]
fn a_position_is_sent_first_then_after_a_real_move_and_a_pause() {
    let here = (45_123_450, -111_456_780);
    assert!(due(None, here, NOW));
    // the same place, or a small move: not again
    assert!(!due(Some((here, NOW - GAP_MS * 10)), here, NOW));
    assert!(!due(Some((here, NOW - GAP_MS * 10)), (here.0 + 999, here.1), NOW));
    // a move of about 110 m: once the pause has passed
    let moved = (here.0, here.1 + 1_000);
    assert!(!due(Some((here, NOW - GAP_MS + 1)), moved, NOW));
    assert!(due(Some((here, NOW - GAP_MS)), moved, NOW));
}

#[test]
fn only_the_position_this_app_set_is_cleared_while_off() {
    let off = RadioSetting::default();
    let mine = (45_123_450, -111_456_780);
    // off, the radio still carrying the position this app set: cleared, not again within the minute
    assert_eq!(when_off(&off, Some(mine), Some(mine), None, NOW), Off::Clear);
    assert_eq!(
        when_off(&off, Some(mine), Some(mine), Some(NOW - CLEAR_EVERY_MS + 1), NOW),
        Off::Keep
    );
    assert_eq!(
        when_off(&off, Some(mine), Some(mine), Some(NOW - CLEAR_EVERY_MS), NOW),
        Off::Clear
    );
    // cleared, its advert not known to have gone (failed, or a restart): the advert, then the mark goes
    assert_eq!(when_off(&off, Some((0, 0)), Some(mine), None, NOW), Off::Advert);
    assert_eq!(when_off(&off, Some((0, 0)), Some(mine), Some(NOW - 1), NOW), Off::Keep);
    // another app's position since: the mark goes and the radio is left alone
    assert_eq!(when_off(&off, Some((1, 2)), Some(mine), None, NOW), Off::Forget);
    // no mark (a position another app set), a radio that cannot say, or the setting on: nothing
    assert_eq!(when_off(&off, Some(mine), None, None, NOW), Off::Keep);
    assert_eq!(when_off(&off, None, Some(mine), None, NOW), Off::Keep);
    assert_eq!(
        when_off(&setting(true, None), Some(mine), Some(mine), None, NOW),
        Off::Keep
    );
    assert_eq!(parse_mark("45123450,-111456780"), Some(mine));
    assert_eq!(parse_mark("x,1"), None);
}
