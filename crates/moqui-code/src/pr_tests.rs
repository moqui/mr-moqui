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

use super::{
    end_all, holds_settle, link, list, observe, parse_target, unlink, unlink_states, unwatch, watch, Checks, PrRefusal,
    Read, Target, Until, Wake,
};
use crate::shell::CONVERSATION;

const T0: i64 = 1_700_000_000_000;

fn facade() -> moqui_core::entity::EntityFacade {
    let facade = crate::state_lease::tests::facade();
    for (id, parent) in [("T1", None), ("T2", Some("T1"))] {
        let mut row = facade.make_value(CONVERSATION).unwrap();
        row.set("conversationId", Value::string(id));
        if let Some(parent) = parent {
            row.set("parentConversationId", Value::string(parent));
        }
        row.create(&facade).unwrap();
    }
    facade
}

fn gh(n: i64) -> Target {
    parse_target(&format!("https://github.com/Acme/Widget/pull/{n}"), "github.com").unwrap()
}

fn read(head: &str, state: &str, checks: Checks) -> Read {
    Read {
        head_sha: head.into(),
        state: state.into(),
        checks,
        title: "t".into(),
    }
}

#[test]
fn targets_normalize() {
    let a = gh(7);
    assert_eq!(a.host_kind, "github");
    assert_eq!(a.display_key(), "acme/widget#7");
    for same in [
        "https://www.github.com/acme/widget/pull/7/files?x=1",
        "http://github.com/ACME/widget.git/pull/7#discussion",
        "acme/Widget#7",
    ] {
        assert_eq!(parse_target(same, "github.com").unwrap(), a, "{same}");
    }
    let gl = parse_target("https://gitlab.example.org/grp/sub/proj/-/merge_requests/12", "x").unwrap();
    assert_eq!(
        (gl.host_kind.as_str(), gl.owner.as_str(), gl.repository.as_str()),
        ("gitlab", "grp/sub", "proj")
    );
    assert_eq!(gl.url(), "https://gitlab.example.org/grp/sub/proj/-/merge_requests/12");
    let sm = parse_target("https://smithy.lab.local/acme/app/mr/42", "smithy.lab.local").unwrap();
    assert_eq!(sm.host_kind, "smithy");
    assert_eq!(sm.url(), "https://smithy.lab.local/acme/app/mr/42");
    assert_eq!(parse_target("acme/app#42", "smithy.lab.local").unwrap(), sm);

    let fj = parse_target("https://code.example.org/o/r/pulls/3", "x").unwrap();
    assert_eq!(fj.host_kind, "forgejo");
    for bad in [
        "",
        "https://github.com/acme/pull/1",
        "acme/widget#0",
        "https://github.com/a/b/issues/1",
        "ftp://x/a/b/pull/1",
    ] {
        assert!(
            matches!(parse_target(bad, "github.com"), Err(PrRefusal::BadTarget(_))),
            "{bad}"
        );
    }
}

#[test]
fn links_are_idempotent_and_unlink_ends_the_watch() {
    let facade = facade();
    let first = link(&facade, "T1", &[gh(1), gh(2)], "manual", T0).unwrap().unwrap();
    assert_eq!(first, vec![(1, true), (2, true)]);
    // an equivalent URL gives the same link; a repeated target in one batch gives one link
    let again = link(
        &facade,
        "T1",
        &[parse_target("acme/widget#2", "github.com").unwrap(), gh(2)],
        "manual",
        T0,
    )
    .unwrap()
    .unwrap();
    assert_eq!(again, vec![(2, false), (2, false)]);
    assert_eq!(
        link(&facade, "NOPE", &[gh(1)], "manual", T0).unwrap(),
        Err(PrRefusal::NoThread)
    );

    assert_eq!(watch(&facade, "T1", &gh(1), Until::Checks, T0).unwrap(), Ok(1));
    assert!(holds_settle(&facade, "T1").unwrap());
    assert_eq!(unlink(&facade, "T1", &gh(1), T0).unwrap(), 1);
    assert!(!holds_settle(&facade, "T1").unwrap());
    // a late read for the ended watch never wakes
    assert_eq!(
        observe(&facade, "T1", 1, Some(&read("b", "open", Checks::Failed)), T0).unwrap(),
        None
    );
    let (page, next) = list(&facade, "T1", &[], 0, 10).unwrap();
    assert_eq!(page.iter().map(|l| l.link_seq).collect::<Vec<_>>(), vec![2]);
    assert_eq!(next, None);
    // a link again revives the same row
    assert_eq!(
        link(&facade, "T1", &[gh(1)], "manual", T0).unwrap().unwrap(),
        vec![(1, true)]
    );
    let (page, next) = list(&facade, "T1", &[], 0, 1).unwrap();
    assert_eq!((page.len(), next), (1, Some(1)));
    // unlink by state keeps the open links
    observe(&facade, "T1", 2, None, T0).unwrap();
    watch(&facade, "T1", &gh(2), Until::Merged, T0).unwrap().unwrap();
    observe(&facade, "T1", 2, Some(&read("a", "merged", Checks::Passed)), T0).unwrap();
    assert_eq!(unlink_states(&facade, "T1", &["closed", "merged"], T0).unwrap(), 1);
    let (page, _) = list(&facade, "T1", &[], 0, 10).unwrap();
    assert_eq!(page.iter().map(|l| l.link_seq).collect::<Vec<_>>(), vec![1]);
}

#[test]
fn a_watch_wakes_once_per_change_and_only_on_top_level_threads() {
    let facade = facade();
    assert_eq!(
        watch(&facade, "T2", &gh(5), Until::Checks, T0).unwrap(),
        Err(PrRefusal::NotTopLevel)
    );
    let seq = watch(&facade, "T1", &gh(5), Until::Merged, T0).unwrap().unwrap();
    let obs = |r: Option<Read>| observe(&facade, "T1", seq, r.as_ref(), T0).unwrap();
    // the first read is the baseline, even with failed checks
    assert_eq!(obs(Some(read("a", "open", Checks::Failed))), None);
    assert_eq!(obs(None), None);
    assert_eq!(obs(Some(read("b", "open", Checks::Pending))), None);
    assert_eq!(obs(Some(read("b", "open", Checks::Failed))), Some(Wake::ChecksFailed));
    // the same revision and reason do not wake again
    assert_eq!(obs(Some(read("b", "open", Checks::Failed))), None);
    // a push re-arms nothing; the watch keeps its counters
    assert_eq!(watch(&facade, "T1", &gh(5), Until::Merged, T0).unwrap(), Ok(seq));
    assert_eq!(obs(Some(read("c", "open", Checks::Passed))), None);
    let (page, _) = list(&facade, "T1", &[], 0, 10).unwrap();
    assert_eq!(page[0].watch.as_ref().unwrap()["wakes"], 1);
    assert_eq!(obs(Some(read("c", "merged", Checks::Passed))), Some(Wake::Merged));
    assert!(!holds_settle(&facade, "T1").unwrap());

    // until=checks ends on passed checks; unwatch and end_all keep the link
    let seq = watch(&facade, "T1", &gh(6), Until::Checks, T0).unwrap().unwrap();
    observe(&facade, "T1", seq, Some(&read("a", "open", Checks::Pending)), T0).unwrap();
    assert_eq!(
        observe(&facade, "T1", seq, Some(&read("a", "open", Checks::Passed)), T0).unwrap(),
        Some(Wake::ChecksPassed)
    );
    assert!(!holds_settle(&facade, "T1").unwrap());
    watch(&facade, "T1", &gh(6), Until::Checks, T0).unwrap().unwrap();
    assert_eq!(unwatch(&facade, "T1", &gh(6), T0).unwrap(), Ok(true));
    assert_eq!(unwatch(&facade, "T1", &gh(9), T0).unwrap(), Err(PrRefusal::NotLinked));
    watch(&facade, "T1", &gh(6), Until::Checks, T0).unwrap().unwrap();
    assert_eq!(end_all(&facade, "T1", "settled", T0).unwrap(), 1);
    assert_eq!(
        list(&facade, "T1", &["unknown", "open", "merged"], 0, 10)
            .unwrap()
            .0
            .len(),
        2
    );
}
