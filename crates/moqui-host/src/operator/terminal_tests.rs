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

use std::sync::{Arc, Mutex};

use moqui_core::context::Error;
use moqui_core::seal::{Init, Keeper, MethodKind, SealConf};
use zeroize::Zeroizing;

use super::{new_passphrase, Asked};
use crate::parent_seal::{Ask, Parent};

/// A command that the recovery shares open asks for no new passphrase and leaves the seal's file as it is, as a server
/// may hold that seal beside it. The server itself takes one.
#[test]
fn the_shares_give_a_new_passphrase_to_the_server_only() {
    moqui_core::seal::methods::passphrase::set_cost_for_tests(moqui_vault::kdf::Argon2Params::FLOOR);
    let dir = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-seal-terminal").unwrap();
    let path = dir.join("seal.json");
    let closed = || Arc::new(Keeper::open(&path, SealConf::with_purpose("test")).unwrap());
    let issued = closed()
        .init(Init {
            method: MethodKind::Passphrase,
            passphrase: Some(Zeroizing::new("the server's passphrase".to_string())),
        })
        .unwrap();
    let new = "a new passphrase for it";
    let mut lines = vec!["r".to_string()];
    lines.extend(issued.recovery_shares[..3].iter().map(|share| share.to_string()));
    lines.extend([new.to_string(), new.to_string()]);
    // the lines left once the shares opened the seal, and whether its file is another then
    let opened_by = |asked: Asked| {
        let before = std::fs::read(&path).unwrap();
        let keeper = closed();
        let asker = Arc::clone(&keeper);
        let left = Arc::new(Mutex::new(lines.clone().into_iter()));
        let typed = Arc::clone(&left);
        let parent: Parent = Arc::new(move |ask: &Ask| {
            let mut read = |_: &str| Ok(typed.lock().unwrap().next().map(Zeroizing::new));
            super::answer(&asker, ask, asked, &mut read)
        });
        crate::parent_seal::open(&keeper, &parent).unwrap();
        assert!(keeper.is_unsealed());
        let left = left.lock().unwrap().len();
        (left, std::fs::read(&path).unwrap() != before)
    };
    assert_eq!(opened_by(Asked::Command), (2, false));
    assert_eq!(opened_by(Asked::Server), (0, true));
    std::fs::remove_dir_all(dir).unwrap();
}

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
