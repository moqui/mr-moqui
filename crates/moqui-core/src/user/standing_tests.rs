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

use moqui_lib::object::Value;

use super::*;
use crate::context::ExecutionContextFactory;
use crate::user::{hash_password, login_user, logout, session};

/// A password sign-in stands while the password is the same and the account's access is not ended: over a sign-out, and
/// over a sign-in that hashes the same password again; a new password or the end of the access ends it.
#[test]
fn a_password_sign_in_stands_until_the_password_changes_or_the_access_is_ended() {
    let ctx = ExecutionContextFactory::test_context();
    let _entered = ctx.enter();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let mut account = facade.make_value("moqui.security.UserAccount").unwrap();
    // a password stored by an older hash, which the first sign-in writes again
    let old = password::simple_hash("Secret1!", "salt", "SHA-256", false).unwrap();
    for (name, value) in [
        ("userId", "ada"),
        ("username", "ada"),
        ("currentPassword", old.as_str()),
        ("passwordSalt", "salt"),
        ("passwordHashType", "SHA-256"),
        ("passwordBase64", "N"),
    ] {
        account.set(name, Value::string(value));
    }
    account.create(&facade).unwrap();

    let standing = PasswordStanding::of("ada").unwrap().expect("ada has a password");
    login_user("ada", "Secret1!").unwrap();
    assert!(standing.holds("ada").unwrap(), "the same password, hashed again");
    assert!(standing.holds_for(&facade, "ada").unwrap());
    let standing = PasswordStanding::of("ada").unwrap().unwrap();
    logout().unwrap();
    assert!(standing.holds("ada").unwrap(), "a sign-out elsewhere");

    let update = |fields: &[(&str, Value)]| {
        let mut value = facade.make_value("moqui.security.UserAccount").unwrap();
        value.set("userId", Value::string("ada"));
        for (name, field) in fields {
            value.set(*name, field.clone());
        }
        value.update(&facade).unwrap();
    };
    update(&[("accessEndedDate", login::now_value())]);
    assert!(!standing.holds("ada").unwrap());
    let standing = PasswordStanding::of("ada").unwrap().unwrap();
    assert!(standing.holds("ada").unwrap(), "a sign-in after it");

    update(&[
        ("currentPassword", Value::string(hash_password("Another2!").unwrap())),
        ("passwordSetDate", login::now_value()),
    ]);
    assert!(!standing.holds("ada").unwrap());
    assert!(PasswordStanding::of("nobody").unwrap().is_none());
    session::reset_session();
}
