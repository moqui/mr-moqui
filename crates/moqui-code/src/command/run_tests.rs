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

#[test]
fn dispatch_modes_round_trip() {
    for mode in [Mode::Start, Mode::Queue, Mode::Steer, Mode::Restart, Mode::Defer] {
        assert_eq!(Mode::parse(mode.name()), Some(mode));
    }
    assert_eq!(Mode::parse("later"), None);
}

#[test]
fn a_free_thread_starts_the_run() {
    for mode in [Mode::Start, Mode::Queue, Mode::Steer, Mode::Restart] {
        assert_eq!(plan(mode, None, None, false, false), Plan::Start, "{mode:?}");
    }
    assert_eq!(plan(Mode::Defer, None, None, false, false), Plan::Prepare);
}

#[test]
fn a_busy_thread_follows_the_mode() {
    let active = Some("r1");
    assert_eq!(plan(Mode::Start, active, None, false, false), Plan::Enqueue { first: true });
    assert_eq!(plan(Mode::Queue, active, None, true, false), Plan::Enqueue { first: false });
    assert_eq!(plan(Mode::Steer, active, None, false, false), Plan::Steer("r1".into()));
    assert_eq!(plan(Mode::Restart, active, None, false, false), Plan::Restart("r1".into()));
    assert_eq!(plan(Mode::Defer, active, None, false, false), Plan::Prepare);
}

#[test]
fn queue_mode_waits_behind_queued_or_held_runs() {
    assert_eq!(plan(Mode::Queue, None, None, true, false), Plan::Enqueue { first: false });
    assert_eq!(plan(Mode::Queue, None, None, false, true), Plan::Enqueue { first: false });
}

#[test]
fn every_run_command_is_a_client_command() {
    for kind in TYPES {
        assert!(!kind.internal && !kind.creates_thread, "{}", kind.name);
    }
}
