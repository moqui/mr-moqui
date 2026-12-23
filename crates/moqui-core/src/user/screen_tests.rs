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
        ("localhost", None),
        ("pass.localhost", None),
        ("10.20.30.40", None),
        ("", None),
    ] {
        assert_eq!(host_word(host).as_deref(), word, "{host}");
    }
    assert_eq!(words(conf_words("Widget, ab,,  Orchard ")), ["orchard", "widget"]);
}
