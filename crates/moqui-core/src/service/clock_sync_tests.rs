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

fn reading(timesyncd: bool, timedatectl: Option<&str>) -> Reading {
    Reading {
        timesyncd,
        timedatectl: timedatectl.map(str::to_string),
    }
}

#[test]
fn the_time_services_reading_says_whether_the_clock_is_synchronized() {
    // systemd-timesyncd's mark: synchronized, whatever else
    assert_eq!(of_reading(Some(&reading(true, None))), ClockSync::Synced);
    assert_eq!(of_reading(Some(&reading(true, Some("no")))), ClockSync::Synced);
    // timedatectl's NTPSynchronized, as it prints it
    assert_eq!(of_reading(Some(&reading(false, Some("yes\n")))), ClockSync::Synced);
    assert_eq!(of_reading(Some(&reading(false, Some("no\n")))), ClockSync::Unsynced);
    // nothing, an answer of another kind, or a platform with no reading: unknown, not unsure
    assert_eq!(of_reading(Some(&reading(false, None))), ClockSync::Unknown);
    assert_eq!(of_reading(Some(&reading(false, Some("")))), ClockSync::Unknown);
    assert_eq!(
        of_reading(Some(&reading(false, Some("Failed to connect to bus")))),
        ClockSync::Unknown
    );
    assert_eq!(of_reading(None), ClockSync::Unknown);
    assert!(ClockSync::Unsynced.unsure());
    assert!(!ClockSync::Unknown.unsure());
    assert!(!ClockSync::Synced.unsure());
}

#[test]
fn a_radios_clock_is_not_set_from_an_unsure_clock_unless_set_anyway() {
    assert!(radio_clock_allowed(ClockSync::Synced, false));
    assert!(radio_clock_allowed(ClockSync::Unknown, false));
    assert!(!radio_clock_allowed(ClockSync::Unsynced, false));
    assert!(radio_clock_allowed(ClockSync::Unsynced, true));
}

#[test]
fn a_factorys_own_state_is_its_clock_in_place_of_the_hosts_reading() {
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
    );
    set_for_factory(ctx.factory(), Some(ClockSync::Unsynced));
    assert_eq!(current(ctx.factory()), ClockSync::Unsynced);
    set_for_factory(ctx.factory(), Some(ClockSync::Synced));
    assert_eq!(current(ctx.factory()), ClockSync::Synced);
}
