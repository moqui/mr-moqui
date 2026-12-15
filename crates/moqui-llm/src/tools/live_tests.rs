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

fn live() -> LiveLine {
    LiveLine {
        tool_call_id: "T1".to_string(),
        extra_keys: Vec::new(),
        shown: String::new(),
        at: None,
    }
}

/// The last line that says something, as a program leaves it on the screen, with no secret; not twice, and not more
/// often than a person reads.
#[test]
fn the_last_output_line_goes_out_once_in_a_while() {
    let start = Instant::now();
    let mut line = live();
    let shown = line.next("one\n\u{1b}[32mtwo ok\u{1b}[0m\n\n", start);
    assert_eq!(shown.as_deref(), Some("two ok"));
    assert_eq!(line.next("three", start + OUTPUT_EVERY / 2), None, "just now");
    let later = start + OUTPUT_EVERY;
    assert_eq!(line.next("two ok", later), None, "the one shown");
    assert_eq!(line.next("10%\r20%\r", later).as_deref(), Some("20%"));
    let secret = line.next("login --token abc ghp_abcdefghijklmnop1234", later + OUTPUT_EVERY);
    assert_eq!(secret.as_deref(), Some("login --token [redacted] [redacted]"));
    let long = line.next(&"x".repeat(500), later + OUTPUT_EVERY * 2).unwrap();
    assert_eq!(long.chars().count(), OUTPUT_MAX);
    assert_eq!(live().next(" \n", start), None);
}

#[test]
fn a_short_result_is_short() {
    assert_eq!(brief(&exit_brief(0, 14), &[]).as_deref(), Some("exit 0, 14 s"));
    assert_eq!(brief("a\nb", &[]).as_deref(), Some("a b"));
    assert_eq!(brief(" ", &[]), None);
    assert_eq!(brief(&"word ".repeat(20), &[]).unwrap().chars().count(), BRIEF_MAX);
}
