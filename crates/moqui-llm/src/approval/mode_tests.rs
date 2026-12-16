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
use super::{choosable, offered, offered_with, Mode};
use crate::run::AgentDef;

fn agent(modes: &[Mode]) -> AgentDef {
    AgentDef {
        agent_id: "a".to_string(),
        modes: modes.to_vec(),
        ..AgentDef::default()
    }
}

/// A worker's run works in the narrower of its own mode and its manager's, which is the order of the modes.
#[test]
fn plan_is_narrower_than_manual_and_manual_than_auto() {
    assert_eq!(Mode::Plan.min(Mode::Manual), Mode::Plan);
    assert_eq!(Mode::Auto.min(Mode::Manual), Mode::Manual);
    assert_eq!(Mode::default(), Mode::Manual);
    for mode in Mode::ALL {
        assert_eq!(Mode::parse(mode.as_str()), Some(mode));
    }
}

/// An agent offers the modes it names, none (no chip) when it names only Manual, and Auto-approve only where the server
/// has it on, with an error that says so.
#[test]
fn an_agent_offers_the_modes_it_names_that_this_server_accepts() {
    let dev = agent(&[Mode::Manual, Mode::Plan, Mode::Auto]);
    assert_eq!(offered(&dev), [Mode::Manual, Mode::Plan]);
    assert_eq!(offered_with(&dev, true), [Mode::Manual, Mode::Plan, Mode::Auto]);
    let assist = agent(&[Mode::Manual, Mode::Plan]);
    assert_eq!(offered_with(&assist, true), [Mode::Manual, Mode::Plan]);
    assert_eq!(choosable(&dev, Mode::Plan), Ok(()));
    assert!(choosable(&dev, Mode::Auto)
        .unwrap_err()
        .contains("is off on this server"));
    let plain = agent(&[]);
    assert!(offered(&plain).is_empty());
    assert_eq!(choosable(&plain, Mode::Manual), Ok(()));
    assert!(choosable(&plain, Mode::Plan).unwrap_err().contains("no plan mode"));
}
