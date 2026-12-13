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

#[test]
fn the_load_is_read_from_linux_and_macos_texts() {
    assert_eq!(parse_load("0.52 0.58 0.59 1/467 12345\n"), Some(0.52));
    assert_eq!(parse_load("{ 8.48 10.73 9.32 }\n"), Some(8.48));
    assert_eq!(parse_load(""), None);
    assert_eq!(parse_load("{ nan 1 1 }"), None);
    assert!(load_factor() >= 1.0, "never less than 1");
}

#[test]
fn a_test_within_the_budget_passes_and_one_far_past_it_fails() {
    assert_within(Instant::now());
    let long_ago = Instant::now()
        .checked_sub(Duration::from_secs(100_000))
        .expect("the clock reaches back");
    let failed = std::panic::catch_unwind(|| assert_within(long_ago));
    assert!(failed.is_err(), "past any load's stretch");
}

#[test]
fn the_speed_is_the_median_ratio_to_the_reference_and_never_below_one() {
    let dir = std::env::temp_dir().join(format!("moqui-test-speed-{}", std::process::id()));
    let path = dir.join("test-speed.json");
    let reference: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(r#"{"boot": 1000, "entities": 500, "screens": 2000}"#).unwrap();
    let ms = Duration::from_millis;
    // 1.5, 1.0 and 2.0 times the reference: the median
    let slower = [("boot", ms(1_500)), ("entities", ms(500)), ("screens", ms(4_000))];
    assert!((write_speed(&path, &slower, &reference).unwrap() - 1.5).abs() < 1e-9);
    let written: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(written["measured"]["screens"], 4_000);
    assert_eq!(written["reference"]["boot"], 1_000);
    // faster than the reference: the budget is not cut below 15 seconds
    let faster = [("boot", ms(500)), ("entities", ms(200)), ("screens", ms(900))];
    assert!((write_speed(&path, &faster, &reference).unwrap() - 1.0).abs() < 1e-9);
    // a part the reference does not have is left out
    let other = [("boot", ms(3_000)), ("unknown", ms(100_000))];
    assert!((write_speed(&path, &other, &reference).unwrap() - 3.0).abs() < 1e-9);
    let _ = std::fs::remove_dir_all(&dir);
}
