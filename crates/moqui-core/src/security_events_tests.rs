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

use std::time::{Duration, Instant};

use super::{LineLimiter, LIMITER_KEYS};

/// A client's flood is a few lines a minute, and the next minute's first line says how many more there were.
#[test]
fn a_flood_from_one_key_is_a_few_lines_a_minute() {
    let limiter = LineLimiter::default();
    let start = Instant::now();
    assert_eq!(limiter.take("a", 2, start), Some(0));
    assert_eq!(limiter.take("a", 2, start), Some(0));
    for _ in 0..7 {
        assert_eq!(limiter.take("a", 2, start + Duration::from_secs(59)), None);
    }
    // another key has lines of its own
    assert_eq!(limiter.take("b", 2, start), Some(0));
    assert_eq!(limiter.take("a", 2, start + Duration::from_secs(60)), Some(7));
    assert_eq!(limiter.take("a", 2, start + Duration::from_secs(60)), Some(0));
}

/// Keys past the most it holds share one, so many addresses at once neither fill the memory nor the log.
#[test]
fn more_keys_than_it_holds_share_one() {
    let limiter = LineLimiter::default();
    let now = Instant::now();
    let written = (0..LIMITER_KEYS + 50)
        .filter(|key| limiter.take(&key.to_string(), 1, now).is_some())
        .count();
    assert_eq!(written, LIMITER_KEYS + 1);
    // the minute over, the held keys go
    assert_eq!(limiter.take("new", 1, now + Duration::from_secs(61)), Some(0));
    assert_eq!(moqui_lib::sync::lock(&limiter.keys).len(), 1);
}
