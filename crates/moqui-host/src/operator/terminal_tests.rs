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

use moqui_core::context::Error;
use zeroize::Zeroizing;

use super::new_passphrase;

/// A new passphrase is asked for again until the same one comes twice and is long enough, an empty line stops it, and a
/// line that cannot be read ends it with the reason.
#[test]
fn a_new_passphrase_is_asked_for_until_one_is_taken_and_no_longer_than_it_can_be_read() {
    let ask = |lines: &[&str]| {
        let mut left = lines.iter();
        let mut asked = 0;
        let got = new_passphrase(&mut |_| {
            asked += 1;
            let line = left
                .next()
                .ok_or_else(|| Error::new("the terminal shows what is typed"))?;
            Ok((!line.is_empty()).then(|| Zeroizing::new(line.to_string())))
        });
        (got.map(|taken| taken.map(|text| text.to_string())), asked)
    };
    let long = "a long pass phrase";
    let (taken, asked) = ask(&["short", long, "another pass phrase", long, long]);
    assert_eq!((taken.unwrap().as_deref(), asked), (Some(long), 5));
    assert_eq!(ask(&[""]).0.unwrap(), None);
    assert_eq!(ask(&[long, ""]).0.unwrap(), None);
    let (refused, asked) = ask(&[]);
    assert_eq!(asked, 1);
    assert!(refused.unwrap_err().to_string().contains("shows what is typed"));
}
