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

//! The airtime budget: the region's limit, its window, the priorities' ceilings, the radio's own count and the answers'
//! limit.

use super::*;

const MINUTE: i64 = 60_000;

/// 1% of 10 minutes: 6 s, in a region allowing 10%.
fn meter() -> Meter {
    let meter = Meter::default();
    meter.set_budget(Budget {
        share_pct: 1.0,
        window_ms: 10 * MINUTE,
        queue_cap: 5,
        legal_pct: Some(10.0),
    });
    meter
}

#[test]
fn the_budget_is_a_share_of_a_rolling_window() {
    let meter = meter();
    assert_eq!(meter.budget().airtime_ms(), 6_000);
    meter.spend(0, Duration::from_millis(2_000));
    meter.spend(4 * MINUTE, Duration::from_millis(2_000));
    assert_eq!(meter.used(5 * MINUTE), 4_000);
    // the first send leaves the window ten minutes after it
    assert_eq!(meter.used(10 * MINUTE), 2_000);
    assert_eq!(meter.used(14 * MINUTE), 0);
}

#[test]
fn the_lower_priorities_leave_room_for_the_higher() {
    let meter = meter();
    meter.spend(0, Duration::from_millis(4_000));
    // the rest may fill 75% (4.5 s), a tagged message 90% (5.4 s), a direct one all 6 s, an answer twice it
    assert_eq!(meter.check(Priority::Rest, MINUTE, 400), Ok(()));
    let wait = meter.check(Priority::Rest, MINUTE, 600).unwrap_err();
    assert_eq!(wait, 9 * MINUTE, "until the 4 s leave the window");
    assert_eq!(meter.check(Priority::Tagged, MINUTE, 1_400), Ok(()));
    assert!(meter.check(Priority::Tagged, MINUTE, 1_500).is_err());
    assert_eq!(meter.check(Priority::Direct, MINUTE, 2_000), Ok(()));
    assert!(meter.check(Priority::Direct, MINUTE, 2_100).is_err());
    assert_eq!(meter.check(Priority::Command, MINUTE, 8_000), Ok(()));
    assert!(
        meter.check(Priority::Command, MINUTE, 8_100).is_err(),
        "answers have a ceiling too"
    );
    // an empty window takes one send of any length
    assert_eq!(meter.check(Priority::Rest, 11 * MINUTE, 9_000), Ok(()));
    assert!(Priority::Command < Priority::Direct && Priority::Tagged < Priority::Rest);
}

#[test]
fn an_answers_ceiling_never_passes_the_regions_limit() {
    let at_limit = Budget {
        legal_pct: Some(1.0),
        ..meter().budget()
    };
    assert_eq!(
        at_limit.ceiling_ms(Priority::Command),
        6_000,
        "the region's 1%, not twice the budget"
    );
    assert_eq!(at_limit.ceiling_ms(Priority::Direct), 6_000);
    let nowhere = Budget {
        legal_pct: None,
        ..at_limit
    };
    assert_eq!(nowhere.ceiling_ms(Priority::Command), 12_000);
}

#[test]
fn answers_are_limited_a_key_and_a_room_an_hour_with_one_busy_line() {
    let meter = meter();
    let names = |key: &str| vec![format!("key:{key}"), "room:R1".to_string()];
    for _ in 0..ANSWERS_AN_HOUR {
        assert_eq!(meter.answer(&names("a"), 0, 10, 10).0, Answer::Send);
    }
    assert_eq!(meter.answer(&names("a"), 1, 10, 10).0, Answer::Busy);
    assert_eq!(meter.answer(&names("a"), 2, 10, 10).0, Answer::Drop);
    // the room is over its limit for another key too, and was told already
    assert_eq!(meter.answer(&names("b"), 3, 10, 10).0, Answer::Drop);
    assert_eq!(meter.answer(&["key:b".to_string()], 3, 10, 10).0, Answer::Send);
    // an hour on, again
    assert_eq!(meter.answer(&names("a"), 61 * MINUTE, 10, 10).0, Answer::Send);
    // past the ceiling: the busy line only while it fits
    let full = self::meter();
    full.spend(0, Duration::from_millis(12_000));
    assert_eq!(full.answer(&names("c"), 1, 100, 100).0, Answer::Drop);
    assert!(full.limited_at().is_some());
}

#[test]
fn the_radios_own_count_replaces_the_estimates() {
    let meter = meter();
    meter.radio_count(0, 100);
    meter.spend(10_000, Duration::from_millis(700));
    meter.spend(20_000, Duration::from_millis(700));
    assert_eq!(meter.used(30_000), 1_400);
    // the radio says 2 s went out since its last read (its own sends, acknowledgements, adverts)
    meter.radio_count(MINUTE, 102);
    assert_eq!(meter.used(MINUTE), 2_000);
    meter.spend(MINUTE + 1, Duration::from_millis(500));
    assert_eq!(meter.used(MINUTE + 2), 2_500);
    // a restarted radio counts from 0 again: a new start, no change
    meter.radio_count(2 * MINUTE, 3);
    assert_eq!(meter.used(2 * MINUTE), 2_500);
    assert!(meter.radio_counts());
}

#[test]
fn each_session_takes_the_larger_of_its_count_and_the_rows() {
    let meter = meter();
    meter.seed(5 * MINUTE, 4 * MINUTE, 3_000);
    meter.seed(5 * MINUTE, 4 * MINUTE, 3_000);
    assert_eq!(meter.used(5 * MINUTE), 3_000, "only what the meter lacks");
    // the meter spent more since: the row adds nothing
    meter.spend(6 * MINUTE, Duration::from_millis(2_000));
    meter.seed(6 * MINUTE, 4 * MINUTE, 3_000);
    assert_eq!(meter.used(6 * MINUTE), 5_000);
    // another node wrote more: the difference, at when it wrote, in order
    meter.seed(7 * MINUTE, 6 * MINUTE - 1, 6_000);
    assert_eq!(meter.used(7 * MINUTE), 6_000);
    assert_eq!(
        meter.used(14 * MINUTE),
        3_000,
        "the seed at 4 min left, the later ones stay"
    );
    assert_eq!(meter.used(17 * MINUTE), 0);
}

#[test]
fn a_reservation_holds_the_airtime_until_it_goes() {
    let meter = meter();
    meter.spend(0, Duration::from_millis(3_000));
    // the rest's 4.5 s: one of 1 s fits, a second does not while the first is held
    let hold = meter.reserve(Priority::Rest, 1, 1_000).expect("fits");
    assert!(
        meter.reserve(Priority::Rest, 1, 1_000).is_err(),
        "the first holds its airtime"
    );
    assert_eq!(meter.used(1), 4_000);
    // sent: its own spend counts, the hold goes
    meter.spend(2, Duration::from_millis(1_000));
    drop(hold);
    assert_eq!(meter.used(3), 4_000);
    // an answer holds its airtime too
    let (answer, held) = meter.answer(&["key:a".to_string()], 4, 500, 100);
    assert_eq!((answer, held.is_some(), meter.used(4)), (Answer::Send, true, 4_500));
}

#[test]
fn a_blocked_channel_sends_nothing() {
    let meter = meter();
    meter.set_budget(Budget {
        legal_pct: Some(0.0),
        ..meter.budget()
    });
    assert!(
        meter.check(Priority::Rest, 0, 1).is_err(),
        "not even into an empty window"
    );
    assert!(meter.reserve(Priority::Direct, 0, 1).is_err());
    assert_eq!(meter.answer(&["key:a".to_string()], 0, 1, 1).0, Answer::Drop);
}

#[test]
fn drops_are_counted() {
    let meter = meter();
    meter.note_dropped(1);
    assert_eq!((meter.take_dropped(), meter.take_dropped()), (1, 0));
    assert_eq!(meter.limited_at(), Some(1));
}

#[test]
fn the_regions_limit_is_the_sub_band_the_whole_channel_is_in() {
    let limit = |khz, hz| legal_limit_pct(Some(khz), Some(hz));
    // ETSI EN 300 220-2 V3.3.1 Table 1: MeshCore's EU and UK presets in band O, 10%
    assert_eq!(limit(869_525, 250_000), Some(10.0));
    assert_eq!(limit(869_618, 62_500), Some(10.0));
    // band M, 1%; band K, 0.1%; band Q, 1%
    assert_eq!(limit(868_100, 125_000), Some(1.0));
    assert_eq!(limit(864_000, 125_000), Some(0.1));
    assert_eq!(limit(869_850, 125_000), Some(1.0));
    // a channel wider than band O reaches the alarm bands on both sides, where it may not send at all
    assert_eq!(limit(869_525, 500_000), Some(0.0));
    // across L and M, both 1%; across M into the alarm band, nothing
    assert_eq!(limit(868_000, 125_000), Some(1.0));
    assert_eq!(limit(868_550, 125_000), Some(0.0));
    assert!(Budget::of(None, None, None, (Some(868_550), Some(125_000))).blocked());
    assert!(!Budget::of(None, None, None, (Some(868_100), Some(125_000))).blocked());
    // partly outside 862 to 870 MHz: the most restrictive it touches inside
    assert_eq!(limit(869_950, 250_000), Some(1.0));
    assert_eq!(limit(862_050, 250_000), Some(0.1));
    // outside the EU's band no limit is known
    assert_eq!(limit(910_525, 250_000), None);
    assert_eq!(legal_limit_pct(None, None), None);
}

#[test]
fn the_default_share_is_half_the_regions_limit_at_most_one_percent_and_never_above_it() {
    let at = |khz| (Some(khz), Some(125_000));
    // band O allows 10%, but a flood is sent again by every repeater: 1%
    assert_eq!(Budget::of(None, None, None, at(869_525)).share_pct, 1.0);
    assert_eq!(Budget::of(None, None, None, at(868_100)).share_pct, 0.5);
    assert_eq!(Budget::of(None, None, None, at(864_000)).share_pct, 0.05);
    assert_eq!(Budget::of(None, None, None, at(910_525)).share_pct, 1.0);
    let set = Budget::of(Some(0.8), Some(30), Some(10), at(868_100));
    assert_eq!((set.share_pct, set.window_ms, set.queue_cap), (0.8, 30 * MINUTE, 10));
    // above the region's limit it is cut to the limit; a window is at most an hour
    let over = Budget::of(Some(20.0), Some(120), None, at(868_100));
    assert_eq!((over.share_pct, over.window_ms), (1.0, 60 * MINUTE));
    assert_eq!(Budget::default().airtime_ms(), 36_000);
}

/// A radio that says its share of the last hour (a radio running Meshtastic, CM11b): the share stands for the window,
/// compared with the budget's own, and the estimates since the read before stay on top of it.
#[test]
fn the_radios_share_of_the_last_hour_stands_for_the_window() {
    let meter = meter();
    meter.spend(10_000, Duration::from_millis(900));
    // 0.5% of the 10-minute window: 3 s, in place of the estimate
    meter.radio_share(MINUTE, 0.5, 1);
    assert_eq!(meter.used(MINUTE), 3_000);
    assert!(meter.radio_counts());
    // sends since are estimated on top until the next read
    meter.spend(MINUTE + 10, Duration::from_millis(700));
    assert_eq!(meter.used(MINUTE + 20), 3_700);
    // the same figure read again (the radio's metrics unchanged): the estimates since stay, nothing is replaced
    meter.radio_share(MINUTE + 30, 0.5, 1);
    assert_eq!(meter.used(MINUTE + 30), 3_700);
    // a new figure: the share again, with the estimates since the read before, which it may not have yet
    meter.radio_share(2 * MINUTE, 0.6, 2);
    assert_eq!(meter.used(2 * MINUTE), 4_300);
    meter.radio_share(3 * MINUTE, 0.6, 3);
    assert_eq!(meter.used(3 * MINUTE), 3_600);
    // past the budget's own share (1%: 6 s), a room's message waits; a command's answer still fits
    // a count started again (the helper restarted) is a new figure too
    meter.radio_share(4 * MINUTE, 1.5, 1);
    assert!(meter.check(Priority::Rest, 4 * MINUTE, 100).is_err());
    assert!(meter.check(Priority::Command, 4 * MINUTE, 100).is_ok());
    // a radio that stops saying it: estimates only
    meter.no_radio_count();
    assert!(!meter.radio_counts());
}
