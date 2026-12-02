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

//! A mapping's policy: the mark, the priority order, the filter and what becomes of a delivery the budget is short
//! for. The policy against fake radios is in `tests/airtime.rs`.

use super::*;

#[test]
fn the_mark_starts_a_message_and_is_stripped() {
    assert_eq!(
        strip_mark("@mesh the gate is open").as_deref(),
        Some("the gate is open")
    );
    assert_eq!(strip_mark("  @MESH: gate").as_deref(), Some("gate"));
    assert_eq!(strip_mark("@mesh").as_deref(), Some(""));
    assert_eq!(strip_mark("@meshy gate"), None, "a word of its own");
    assert_eq!(strip_mark("the gate @mesh"), None, "at the start only");
    assert_eq!(strip_mark("@me"), None);
}

#[test]
fn a_command_goes_before_a_direct_message_a_tagged_one_and_the_rest() {
    let kind = |command, direct, tagged| Kind {
        command,
        direct,
        tagged,
    };
    assert_eq!(priority_of(kind(true, false, true), Priority::Rest), Priority::Command);
    assert_eq!(priority_of(kind(false, true, true), Priority::Rest), Priority::Direct);
    assert_eq!(priority_of(kind(false, false, true), Priority::Rest), Priority::Tagged);
    assert_eq!(priority_of(Kind::default(), Priority::Rest), Priority::Rest);
    // a mapping's priority raises its messages, never lowers them
    assert_eq!(priority_of(Kind::default(), Priority::Direct), Priority::Direct);
    assert_eq!(
        priority_of(kind(true, false, false), Priority::Tagged),
        Priority::Command
    );
    let mut order = [Priority::Rest, Priority::Command, Priority::Tagged, Priority::Direct];
    order.sort();
    assert_eq!(
        order,
        [Priority::Command, Priority::Direct, Priority::Tagged, Priority::Rest]
    );
    assert_eq!(Priority::of_enum("CrpTagged"), Some(Priority::Tagged));
}

#[test]
fn the_filter_lets_through_what_it_names_and_always_commands_and_direct_rooms() {
    let plain = Kind::default();
    let tagged = Kind {
        tagged: true,
        ..Kind::default()
    };
    let answer = Kind {
        command: true,
        ..Kind::default()
    };
    let direct = Kind {
        direct: true,
        ..Kind::default()
    };
    let never = || -> bool { panic!("the mentions are read only for a mentions filter") };
    assert!(passes(Filter::All, plain, never));
    assert!(!passes(Filter::Tagged, plain, never));
    assert!(passes(Filter::Tagged, tagged, never));
    assert!(passes(Filter::Mentions, plain, || true));
    assert!(!passes(Filter::Mentions, plain, || false));
    assert!(passes(Filter::Mentions, tagged, never));
    assert!(!passes(Filter::None, tagged, never));
    for filter in [Filter::None, Filter::Tagged, Filter::Mentions] {
        assert!(passes(filter, answer, || false));
        assert!(passes(filter, direct, || false));
    }
    assert_eq!(Filter::of_enum("CrfNone"), Some(Filter::None));
    // a none filter's digest comes hourly unless set
    assert_eq!(digest_minutes(Filter::None, None), NONE_DIGEST_MINUTES);
    assert_eq!(digest_minutes(Filter::None, Some(15)), 15);
    assert_eq!(digest_minutes(Filter::All, None), 0);
    assert_eq!(digest_minutes(Filter::All, Some(0)), 0);
}

#[test]
fn a_short_budget_waits_digests_the_rest_or_drops_the_lowest_over_the_cap() {
    let room = Queue::default();
    // the rest of a mapping with a digest goes into it, as does one of the rest that waited an hour; others wait
    assert_eq!(when_short(Priority::Rest, (true, false), 5_000, room), Short::Digest);
    assert_eq!(when_short(Priority::Rest, (false, true), 5_000, room), Short::Digest);
    assert_eq!(
        when_short(Priority::Tagged, (true, true), 5_000, room),
        Short::Wait(5_000)
    );
    assert_eq!(
        when_short(Priority::Rest, (false, false), 5_000, room),
        Short::Wait(5_000)
    );
    // over the cap: dropped when nothing lower waits in the queue, else it waits for the lower to go first
    let full = |lower_waits| Queue {
        over_cap: true,
        lower_waits,
    };
    assert_eq!(
        when_short(Priority::Rest, (false, false), 5_000, full(false)),
        Short::Drop
    );
    assert_eq!(
        when_short(Priority::Direct, (false, false), 5_000, full(true)),
        Short::Wait(5_000)
    );
    assert_eq!(
        when_short(Priority::Direct, (false, false), 5_000, full(false)),
        Short::Drop
    );
}
