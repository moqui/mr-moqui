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

use std::time::Duration;

use super::{begin, cookie, finish, site, wait, SignedIn, COOKIE_MAX};

#[test]
fn only_known_sites() {
    assert_eq!(site("spotify"), Ok("spotify"));
    assert!(site("Spotify").is_err());
    assert!(site("").is_err());
    assert!(site("example").is_err());
}

#[test]
fn a_cookie_is_a_plain_token() {
    assert_eq!(cookie("AQBx-_.~%2F09").as_deref(), Some("AQBx-_.~%2F09"));
    assert_eq!(cookie(""), None);
    assert_eq!(cookie("a b"), None);
    assert_eq!(cookie("a;b=c"), None);
    assert_eq!(cookie("a\"b"), None);
    assert_eq!(cookie("a\nb"), None);
    assert_eq!(cookie("é"), None);
    assert!(cookie(&"x".repeat(COOKIE_MAX)).is_some());
    assert_eq!(cookie(&"x".repeat(COOKIE_MAX + 1)), None);
}

// one test: the waiting sign-in is the process's one
#[test]
fn the_page_that_asked_gets_the_cookie_once() {
    let short = Duration::from_millis(50);
    // the cookie
    let rx = begin("spotify");
    finish("spotify", "abc");
    assert_eq!(wait(&rx, short), Some(SignedIn { cookie: "abc".into() }));
    // a second close goes nowhere
    finish("spotify", "def");
    assert_eq!(wait(&rx, short), None);
    // the user left the screen
    let rx = begin("spotify");
    finish("spotify", "");
    assert_eq!(wait(&rx, short), None);
    // a bad cookie is none
    let rx = begin("spotify");
    finish("spotify", "a;b");
    assert_eq!(wait(&rx, short), None);
    // another site's close is not this one's answer
    let rx = begin("spotify");
    finish("other", "abc");
    assert_eq!(wait(&rx, short), None);
    // a newer sign-in ends the older: the older hears none, the newer gets the cookie
    let newer = begin("spotify");
    assert_eq!(wait(&rx, short), None);
    finish("spotify", "xyz");
    assert_eq!(wait(&newer, short), Some(SignedIn { cookie: "xyz".into() }));
}
