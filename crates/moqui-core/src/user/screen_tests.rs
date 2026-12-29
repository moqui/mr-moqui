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

/// ASVS v5.0.0-6.2.4, 6.2.12: the shipped list is whole (its count, sorted with no entry twice, as the search needs)
/// and finds passwords of the source list whatever their case; one that is not in it is not found.
#[test]
fn the_common_list_is_sorted_and_finds_common_passwords_in_any_case() {
    let (entries, rest) = COMMON.as_chunks::<HASH_BYTES>();
    assert!(rest.is_empty());
    assert_eq!(entries.len(), 46_483, "scripts/common-passwords.py says the count");
    assert!(entries.is_sorted_by(|one, next| one < next));
    for known in [
        "password1",
        "Password1!",
        "qwerty123",
        "ILOVEYOU",
        "trustno1",
        "123456789",
    ] {
        assert!(common(&known.to_lowercase()), "{known}");
    }
    for other in ["", "correct horse battery staple", "Vq7-lantern-otter", " password1"] {
        assert!(!common(other), "{other}");
    }
}

/// ASVS v5.0.0-6.2.4, 6.2.11: another spelling of the same letters (full-width, or an accent as a letter of its own) is
/// as easy to guess, so it is refused too, for the list, the names and the deployment's words.
#[test]
fn another_spelling_of_the_same_letters_is_refused_too() {
    crate::user::session::reset_session();
    let ctx = crate::context::ExecutionContextFactory::test_context_with_conf(
        "<moqui-conf><user-facade><password refuse-words=\"Café-Nord\"/></user-facade></moqui-conf>",
    );
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let mut account = facade.make_value("moqui.security.UserAccount").unwrap();
    account.set("userId", Value::string("zoe"));
    account.set("username", Value::string("zoe.müller"));
    account.create(&facade).unwrap();
    let refused = |password: &str| password_refused(password, "zoe").unwrap();
    for (password, why) in [
        (
            "\u{ff30}\u{ff41}\u{ff53}\u{ff53}\u{ff57}\u{ff4f}\u{ff52}\u{ff44}\u{ff11}",
            REFUSED_COMMON,
        ),
        ("Quartz-Mu\u{308}ller-41", REFUSED_OWN),
        ("Quartz-\u{ff2d}\u{ff4f}\u{ff31}\u{ff35}\u{ff29}-41", REFUSED_SYSTEM),
        ("Quartz-Cafe\u{301}-Nord-41", REFUSED_WORD),
    ] {
        assert_eq!(refused(password).as_deref(), Some(why), "{password}");
    }
    assert_eq!(refused("Lantern-qua\u{308}rtz-\u{ff14}\u{ff11}"), None);
    crate::user::session::reset_session();
}

/// ASVS v5.0.0-6.2.11: the words taken from names: the whole and its parts, none so short that it would refuse most
/// passwords.
#[test]
fn names_give_their_words_and_short_ones_none() {
    let words = |names: BTreeSet<String>| names.into_iter().collect::<Vec<_>>();
    assert_eq!(words(names_in("Ada.Lovelace")), ["ada.lovelace", "lovelace"]);
    assert_eq!(words(names_in("Al Kim")), ["al kim"]);
    assert!(names_in("ann").is_empty() && names_in("  ").is_empty());
    assert_eq!(
        words(organization_names("Ironstone Supply Co.")),
        ["ironstone", "ironstone supply co.", "ironstonesupplyco"]
    );
    for (host, word) in [
        ("erp.acme.example", Some("acme")),
        ("shop.acme.co.uk", Some("acme")),
        ("Acme.example", Some("acme")),
        // the domain's own name decides, never a name in front of it
        ("shop.ibm.com", None),
        ("shop.ibm.de", None),
        ("shop.ibm.co.uk", None),
        ("acme.co", Some("acme")),
        ("localhost", None),
        ("pass.localhost", None),
        ("10.20.30.40", None),
        ("", None),
    ] {
        assert_eq!(host_word(host).as_deref(), word, "{host}");
    }
    assert_eq!(words(conf_words("Widget, ab,,  Orchard ")), ["orchard", "widget"]);
}
