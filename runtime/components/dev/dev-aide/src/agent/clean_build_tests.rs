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

/// One clean build at a time for a user, whichever landing it is of: a second is refused while the first runs, and may start
/// once it ended. Another user's is theirs.
#[test]
fn one_clean_build_runs_at_a_time_for_a_user() {
    let user = "CLEAN_ONE";
    let stop = claim(user, "A1", Vec::new(), 9).unwrap();
    assert!(claim(user, "A2", Vec::new(), 9)
        .unwrap_err()
        .contains("one runs at a time"));
    assert!(claim(user, "A1", Vec::new(), 9).is_err());
    claim("CLEAN_OTHER", "A3", Vec::new(), 9).unwrap();
    with_build(user, |build| {
        build.ran.push(json!({"line": "shop Cart: 3 passed", "passed": true}))
    });
    assert!(!stop.load(Ordering::Relaxed));
    end(
        user,
        &Came {
            error: None,
            stopped: false,
        },
    );
    assert_eq!(lock(&BUILDS)[user].state, "passed");
    claim(user, "A2", Vec::new(), 9).unwrap();
    assert_eq!(lock(&BUILDS)[user].approval, "A2");
}

/// What a build came to: no moqui built is an error, a spec that failed or did not run fails it, and a stop is told as one.
#[test]
fn a_build_ends_with_what_came_of_it() {
    let came = |user: &str, ran: &[bool], notes: &[&str], error: Option<&str>, stopped: bool| {
        claim(user, "A1", notes.iter().map(|note| (*note).to_string()).collect(), 99).unwrap();
        for passed in ran {
            with_build(user, |build| build.ran.push(json!({"line": "x", "passed": passed})));
        }
        end(
            user,
            &Came {
                error: error.map(str::to_string),
                stopped,
            },
        );
        lock(&BUILDS)[user].clone()
    };
    assert_eq!(came("CLEAN_A", &[true, true], &[], None, false).state, "passed");
    assert_eq!(came("CLEAN_B", &[true, false], &[], None, false).state, "failed");
    assert_eq!(
        came("CLEAN_C", &[true], &["Cart did not run"], None, false).state,
        "failed"
    );
    assert_eq!(came("CLEAN_D", &[], &[], None, false).state, "failed");
    let failed = came("CLEAN_E", &[], &[], Some("The build failed"), false);
    assert_eq!(
        (failed.state, failed.error.as_deref()),
        ("error", Some("The build failed"))
    );
    assert_eq!(came("CLEAN_F", &[true], &[], None, true).state, "stopped");
    // a thread that ends before it is done ends its build all the same
    claim("CLEAN_G", "A1", Vec::new(), 99).unwrap();
    drop(Ends("CLEAN_G".into()));
    assert_eq!(lock(&BUILDS)["CLEAN_G"].state, "error");
    assert!(lock(&BUILDS)["CLEAN_G"].ended.is_some());
}

/// Each clean build has a volume as large as a build slot, so no more run at once on the server than `agent-build-slots`,
/// whoever's they are; one that ended leaves room.
#[test]
fn no_more_clean_builds_run_than_there_are_build_slots() {
    let mut all = BTreeMap::new();
    claim_in(&mut all, "ANN", "A1", Vec::new(), 2).unwrap();
    claim_in(&mut all, "BOB", "A2", Vec::new(), 2).unwrap();
    let refused = claim_in(&mut all, "CAROL", "A3", Vec::new(), 2).unwrap_err();
    assert!(refused.contains("agent-build-slots"), "{refused}");
    all.get_mut("ANN").unwrap().ended = Some(1);
    claim_in(&mut all, "CAROL", "A3", Vec::new(), 2).unwrap();
}
