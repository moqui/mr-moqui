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

fn radios(count: usize) -> Vec<(String, f64)> {
    (0..count).map(|n| (format!("MR{n:02}"), n as f64)).collect()
}

#[test]
fn each_radio_is_a_series_of_its_own_within_the_cap() {
    let few = vec![("MR2".to_string(), 3.5), ("MR1".to_string(), 4.1)];
    assert_eq!(
        series(few, Fold::Min),
        vec![("MR1".to_string(), 4.1), ("MR2".to_string(), 3.5)]
    );
    let at_cap = series(radios(RADIO_SERIES_MAX), Fold::Sum);
    assert_eq!(at_cap.len(), RADIO_SERIES_MAX);
    assert!(at_cap.iter().all(|(radio, _)| radio != OTHER));
    assert!(series(Vec::new(), Fold::Max).is_empty());
}

#[test]
fn the_radios_past_the_cap_are_one_series_folded_as_the_gauge_folds() {
    let many = radios(RADIO_SERIES_MAX + 4);
    // the first fifteen by id, then the five others as one
    let summed = series(many.clone(), Fold::Sum);
    assert_eq!(summed.len(), RADIO_SERIES_MAX);
    assert_eq!(summed[RADIO_SERIES_MAX - 2].0, format!("MR{:02}", RADIO_SERIES_MAX - 2));
    assert_eq!(
        summed.last(),
        Some(&(OTHER.to_string(), (15 + 16 + 17 + 18 + 19) as f64))
    );
    assert_eq!(series(many.clone(), Fold::Min).last(), Some(&(OTHER.to_string(), 15.0)));
    assert_eq!(series(many, Fold::Max).last(), Some(&(OTHER.to_string(), 19.0)));
}

#[test]
fn the_radios_heard_are_those_heard_within_the_hour_by_the_radios_clock() {
    let now = 1_800_000_000;
    let heard = [
        Some(1_800_000_000 - 60),
        Some(1_800_000_000 - 3600),
        Some(1_800_000_000 - 3601),
        // a contact never heard, and one ahead of the clock (a radio whose clock runs ahead)
        None,
        Some(1_800_000_000 + 30),
    ];
    assert_eq!(heard_within(heard, now), 3);
    assert_eq!(heard_within([], now), 0);
}
