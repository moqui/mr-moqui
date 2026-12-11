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

//! The key of a screen action: the `shortcut` attribute of a `link`, a `container-dialog`, a `dynamic-dialog` or a
//! `submit` (docs/ui/TUI.md and docs/ui/Qvt-Client.md, Keys). A shortcut is one printable character, typed with no
//! Ctrl or Alt, so it never acts while focus is in a text field; a capital letter is that letter with Shift. The clients
//! keep the keys of [`RESERVED`] for themselves: a shortcut on one of them never acts, and `moqui lint --screens`
//! reports it.

/// The key of a `shortcut` attribute: one character that is not a space or a control character, else `None`.
pub fn parse(text: &str) -> Option<char> {
    let mut chars = text.trim().chars();
    let key = chars.next()?;
    (chars.next().is_none() && !key.is_whitespace() && !key.is_control()).then_some(key)
}

/// The pairs of a `status-bar`'s `shortcuts` (`OrderApproved:a, OrderCompleted:F`): each status id with its key text
/// as written (for [`parse`]; empty for a pair with no colon), a pair with no status before its colon as `None`.
/// Neither of those last two acts.
pub fn pairs(text: &str) -> Vec<Option<(&str, &str)>> {
    text.split(',')
        .filter(|pair| !pair.trim().is_empty())
        .map(|pair| {
            let (status, key) = pair.split_once(':').unwrap_or((pair, ""));
            Some((status.trim(), key)).filter(|(status, _)| !status.is_empty())
        })
        .collect()
}

/// The keys the clients keep for themselves, each with what it does: the terminal's single keys in either scheme
/// (`moqui-tui`'s keymaps, whose test checks this list holds them), the browser shell's, the go-to prefix of the apps'
/// keymap chords, and the next and previous record.
pub const RESERVED: &[(char, &str)] = &[
    ('?', "the keys (help) in both clients"),
    ('c', "quick create in the browser"),
    ('g', "go to: the apps' chords and the terminal's path prompt"),
    ('[', "the previous record"),
    (']', "the next record"),
    ('j', "the next row or field in the terminal (Modern)"),
    ('k', "the previous row or field in the terminal (Modern)"),
    ('e', "edit the row in the terminal"),
    ('f', "a list's find in the terminal"),
    ('s', "a list's sort in the terminal"),
    ('v', "a list's next view in the terminal"),
    ('o', "open in the browser, in the terminal"),
    ('n', "the next match in the terminal"),
    ('N', "the previous match in the terminal"),
    ('#', "number the links in the terminal"),
    ('=', "info in the terminal"),
    (':', "the palette in the terminal"),
    ('/', "find text in the terminal"),
    ('+', "quick create in the terminal"),
    ('*', "select all rows in the terminal"),
    ('1', "subscreen tab 1 in the terminal"),
    ('2', "subscreen tab 2 in the terminal"),
    ('3', "subscreen tab 3 in the terminal"),
    ('4', "subscreen tab 4 in the terminal"),
    ('5', "subscreen tab 5 in the terminal"),
    ('6', "subscreen tab 6 in the terminal"),
    ('7', "subscreen tab 7 in the terminal"),
    ('8', "subscreen tab 8 in the terminal"),
    ('9', "subscreen tab 9 in the terminal"),
];

/// What a reserved key does, or `None` for a key a shortcut may take.
pub fn reserved(key: char) -> Option<&'static str> {
    RESERVED
        .iter()
        .find(|(reserved, _)| *reserved == key)
        .map(|(_, what)| *what)
}

#[cfg(test)]
#[path = "shortcut_tests.rs"]
mod tests;
