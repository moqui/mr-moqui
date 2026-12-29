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
use super::SpecFeatures;

const SPEC: &str = r#"// hemp: a:scenario/S
spec({})

// hemp: a:scenario/S#c1aaa
// what it is for
feature("1. Pack the \"order\"", {
    // hemp: a:scenario/S#c9zzz
    expect() { true },
})

feature(
    "ships" + " it", {
    expect() { true },
})
const later = 1
// hemp: a:scenario/S#c2aaa

feature("a #kind order ships in #days days", {
    expect() { true },
    where: [{ kind: "large", days: 2 }],
})
feature("issue #kind stays", { expect() { true } })
feature("a rush order ships in 1 days", { expect() { true } })
"#;

#[test]
fn a_tag_joins_the_feature_right_below_it() {
    let features = SpecFeatures::of(SPEC).unwrap();
    let names: Vec<String> = features.0.iter().map(super::SpecFeature::shown).collect();
    assert_eq!(
        names,
        [
            "1. Pack the \"order\"",
            "ships it",
            "a ... order ships in ... days",
            "issue #kind stays",
            "a rush order ships in 1 days"
        ]
    );
    let below = |line| features.below(line).map(super::SpecFeature::shown);
    // above spec(), which is no feature
    assert_eq!(below(1), None);
    // two comment lines above the feature
    assert_eq!(below(4).as_deref(), Some("1. Pack the \"order\""));
    // in a feature's body: above none
    assert_eq!(below(7), None);
    // after another statement, with a blank line below it
    assert_eq!(below(16).as_deref(), Some("a ... order ships in ... days"));
}

#[test]
fn a_result_is_of_the_one_feature_its_name_can_be() {
    let features = SpecFeatures::of(SPEC).unwrap();
    let whose = |name: &str| -> Vec<u32> {
        let of = features.0.iter().filter(|feature| features.is_of(name, feature));
        of.map(|feature| feature.line).collect()
    };
    assert_eq!(whose("ships it"), [11]);
    assert_eq!(whose("a large order ships in 2 days"), [18]);
    // the feature written with just this name has it, not the one whose row could
    assert_eq!(whose("a rush order ships in 1 days"), [23]);
    // a feature renamed since: no feature's
    assert_eq!(whose("1. Pack the order"), Vec::<u32>::new());
    // two that could have it: neither's
    let two = SpecFeatures::of(
        "feature('#a ships', { expect() { 1 }, where() { return [] } })\nfeature('it #b', { expect() { 1 }, where: [] })",
    ).unwrap();
    assert!(!two.0.iter().any(|feature| two.is_of("it ships", feature)));
    assert!(SpecFeatures::of("feature(").is_none());
    assert!(SpecFeatures::of("spec({})").unwrap().0.is_empty());
}
