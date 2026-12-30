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
//! What becomes of the times of a condition.

use jiff::{SignedDuration, Timestamp};
use moqui_db::sql::{typed_value, Condition, FieldRef};
use moqui_lib::object::Value;

use super::{at, Times, Unsure};

/// A time that may have been now, in each way it is taken; one that was given out as now goes on with the clock.
#[test]
fn a_time_that_may_have_been_now_is_taken_as_it_is_to_be() {
    let made = Timestamp::now();
    let (time, given) = (
        made - SignedDuration::from_secs(30),
        made - SignedDuration::from_millis(5),
    );
    let now = made + SignedDuration::from_hours(1);
    let times = Times::of(vec![given], made, made);
    let day = |time: Timestamp| typed_value(Some("Date"), Value::Timestamp(time));
    let stamp = |time: Timestamp| Value::Timestamp(time);
    let read = |condition: &Condition, unsure| at(&times.marked(condition, unsure), made, now);
    let not = |inner: Condition| Condition::Not(Box::new(inner));
    let from = |time| Condition::less_equal("fromDate", stamp(time));
    let thru = |time| Condition::greater("thruDate", stamp(time));

    // it only takes away: on either side, and where it is denied
    let both = |one: Condition, other: Condition| Condition::And(vec![one, other]);
    let either = |one: Condition, other: Condition| Condition::Or(vec![one, other]);
    assert_eq!(read(&from(time), Unsure::Narrow), both(from(time), from(now)));
    assert_eq!(read(&thru(time), Unsure::Narrow), both(thru(time), thru(now)));
    assert_eq!(
        read(&not(from(time)), Unsure::Narrow),
        not(either(from(time), from(now)))
    );
    let not_in = |time| Condition::NotIn(FieldRef::new("fromDate"), vec![stamp(time)]);
    assert_eq!(read(&not_in(time), Unsure::Narrow), both(not_in(time), not_in(now)));
    let on = |day: Value| Condition::equals("startDate", day);
    let on_both = both(on(day(made)), Condition::equals("startDate", stamp(now)));
    assert_eq!(read(&on(day(made)), Unsure::Narrow), on_both);
    // one end of what it is between may be now and the other not
    let ago = made - SignedDuration::from_hours(9);
    let between = Condition::Between(FieldRef::new("fromDate"), stamp(ago), stamp(time));
    let begins = Condition::greater_equal("fromDate", stamp(ago));
    assert_eq!(
        read(&between, Unsure::Narrow),
        both(begins, both(from(time), from(now)))
    );

    // of what is not to be missed, the other way
    assert_eq!(read(&from(time), Unsure::Wide), either(from(time), from(now)));
    assert_eq!(read(&not(from(time)), Unsure::Wide), not(both(from(time), from(now))));
    assert_eq!(read(&from(time), Unsure::Given), from(time));
    assert_eq!(read(&from(time), Unsure::Now), from(now));

    // what was given out as now is now whichever it is, and one before the last minute is what it is
    let old = made - SignedDuration::from_secs(61);
    for unsure in [Unsure::Narrow, Unsure::Wide, Unsure::Given] {
        assert_eq!(
            read(&both(from(given), thru(given)), unsure),
            both(from(now), thru(now))
        );
        assert_eq!(read(&from(old), unsure), from(old));
    }
    // a map that took long, or that was made a while ago and kept
    let kept = Times::of(Vec::new(), made - SignedDuration::from_mins(5), made);
    assert_ne!(kept.marked(&from(old), Unsure::Narrow), from(old));
}
