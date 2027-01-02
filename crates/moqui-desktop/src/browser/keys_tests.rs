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

//! The keys of the tabs, and where each goes.

use super::super::{Kind, Tab};
use super::*;

fn key(key_code: i32, shift: bool, alt: bool, down: bool) -> WebKey {
    // Control on every OS, where the others have ⌘ on macOS
    let mac = cfg!(target_os = "macos") && !matches!(key_code, 9 | 33 | 34);
    WebKey {
        key_code,
        shift,
        control: !mac,
        alt,
        command: mac,
        down,
    }
}

#[test]
fn the_keys_of_the_tabs_are_a_browser_s() {
    for (code, shift, wanted) in [
        (78, false, Some(Action::NewWindow)),
        (84, false, Some(Action::NewTab)),
        (87, false, Some(Action::CloseTab)),
        (9, false, Some(Action::Next)),
        (9, true, Some(Action::Previous)),
        (34, false, Some(Action::Next)),
        (33, false, Some(Action::Previous)),
        (34, true, Some(Action::MoveRight)),
        (33, true, Some(Action::MoveLeft)),
        (49, false, Some(Action::At(0))),
        (56, false, Some(Action::At(7))),
        (57, false, Some(Action::Last)),
        (48, false, None), // 0: the page's zoom
        (84, true, None),
        (65, false, None),
    ] {
        assert_eq!(action(&key(code, shift, false, true)), wanted, "{code} {shift}");
        assert_eq!(action(&key(code, shift, true, true)), None, "with Alt: {code}");
        assert_eq!(action(&key(code, shift, false, false)), None, "its release: {code}");
    }
    // Control+Shift with a number on every OS, left to a website first
    for (code, wanted) in [
        (49, Some(Action::At(0))),
        (56, Some(Action::At(7))),
        (57, Some(Action::Last)),
        (48, None),
    ] {
        let shifted = WebKey {
            control: true,
            command: false,
            ..key(code, true, false, true)
        };
        assert_eq!(action(&shifted), wanted, "Ctrl+Shift, {code}");
        assert_eq!(page_first(&shifted), wanted.is_some(), "Ctrl+Shift, {code}");
        assert!(!page_first(&key(code, false, false, true)), "{code}");
    }
    assert!(page_first(&key(34, true, false, true)) && page_first(&key(33, true, false, true)));
    assert!(
        !page_first(&key(34, false, false, true)),
        "the next tab, before a website"
    );
    let typed = WebKey {
        control: false,
        command: false,
        ..key(87, false, false, true)
    };
    assert_eq!(action(&typed), None);
}

#[test]
fn a_tab_key_goes_around_and_counts_home() {
    let tab = |id: u32| Tab {
        id,
        kind: Kind::Page,
        label: format!("page-{id}"),
        url: String::new(),
        title: String::new(),
        private: false,
        profile: String::new(),
        loading: false,
        failed: None,
        zoom: 1.0,
        refused: Vec::new(),
        find: None,
    };
    let mut tabs = Tabs::default();
    assert_eq!(goes_to(&tabs, true, Action::Next), None, "Home alone");
    tabs.tabs = vec![tab(4), tab(7)];
    for (front, action, main, other) in [
        (Some(4), Action::Next, Some(Some(7)), Some(Some(7))),
        (Some(7), Action::Next, Some(None), Some(Some(4))),
        (Some(4), Action::Previous, Some(None), Some(Some(7))),
        (Some(7), Action::At(0), Some(None), Some(Some(4))),
        (Some(4), Action::At(1), None, Some(Some(7))),
        (Some(4), Action::At(5), None, None),
        (Some(4), Action::Last, Some(Some(7)), Some(Some(7))),
        (Some(7), Action::Last, None, None),
    ] {
        tabs.front = front;
        assert_eq!(
            goes_to(&tabs, true, action),
            main,
            "the main window: {front:?} {action:?}"
        );
        assert_eq!(
            goes_to(&tabs, false, action),
            other,
            "another window: {front:?} {action:?}"
        );
    }
}
