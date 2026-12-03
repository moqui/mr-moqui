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

//! A direct message to the server's radio is a line (plans/archive/Chat-Mesh.md §4.3, docs/interfaces/Chat-Mesh.md):
//!
//! - `rooms`: the rooms followed on the mesh, each with its tag (`1 Ops, 2 Family`);
//! - `<n> text` posts to room n; a line that is none of these posts to the room used last;
//! - `to <name> text` writes to a person (a direct room, followed);
//! - `follow <room>`, `unfollow <n>`, `quiet <duration>` or `quiet <n> <duration>` (`30m`, `2h`, `1d`, `off`),
//!   `more` (the rest of the last message cut), `help`;
//! - `!<command>` is a chat command (docs/tools/Chat-Commands.md): it goes to the user's room with the node, tag 0, as
//!   `0 <command>` does, and the node's answer comes back as `0 <answer>`;
//! - `link <code>`, or the 8 digits alone, from a radio not linked yet;
//! - `unlock [code]`, `lock`, `lock all` and `where`, admin over a mesh (plans/archive/Chat-Mesh.md §4.6, §4.8;
//!   moqui-core's `mesh_admin`), from a registered address; also as `!unlock`, `!lock`, `!where`.
//!
//! - `<room>~<ref> text`, an mr-moqui app's line (plans/archive/Chat-Mesh.md §4.7, CM9), from a registered address only: `<room>`
//!   a follow's tag (up to 3 digits) or `#<chatRoomId>` (followed first), `<ref>` the first 10 lower-case hex digits
//!   of SHA-256 of the app's `clientRef`. It is posted with the `clientRef` `mesh.<ref>`, so the app's later send of
//!   the same message over IP is a duplicate, and answered `~<ref> <eventSeq> <tag>` (or `~<ref> no <reasonCode>`).
//!
//! The words are read in any case. A line that starts with a number posts to that room, so a message that starts with
//! a number goes with its tag (`1 5 people here`).

/// A line as the node reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    Empty,
    Help,
    Rooms,
    More,
    /// `<n> text`.
    Post {
        tag: i64,
        text: String,
    },
    /// A line that is no command: to the room used last.
    Bare(String),
    /// `to <name> text`.
    To {
        name: String,
        text: String,
    },
    Follow(String),
    Unfollow(i64),
    /// `quiet [n] <duration>`: minutes (None: off).
    Quiet {
        tag: Option<i64>,
        minutes: Option<i64>,
    },
    /// `!<command>`: to the node.
    Command(String),
    /// `link <code>`.
    Link(String),
    /// `unlock` or `unlock <code>`: an admin session (§4.6).
    Unlock(Option<String>),
    /// `lock`, or `lock all`.
    Lock {
        all: bool,
    },
    /// `where`: the server's local addresses (§4.8).
    Where,
    /// `<room>~<ref> text`: an app's line (§4.7).
    AppPost {
        room: AppRoom,
        reference: String,
        text: String,
    },
    /// A command word with what it needs missing: what to say.
    Invalid(&'static str),
}

/// The room of an app's line: a follow's tag, or a room by its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppRoom {
    Tag(i64),
    Id(String),
}

/// The length of an app line's reference: hex digits of SHA-256 of its `clientRef`.
pub const REF_LEN: usize = 10;

/// The first word of an app's line, `<room>~<ref>`: its room and reference.
fn app_word(word: &str) -> Option<(AppRoom, String)> {
    let (room, reference) = word.split_once('~')?;
    let hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
    if reference.len() != REF_LEN || !reference.chars().all(hex) {
        return None;
    }
    let room = if let Some(id) = room.strip_prefix('#') {
        let id_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-');
        if id.is_empty() || id.len() > 64 || !id.chars().all(id_char) {
            return None;
        }
        AppRoom::Id(id.to_string())
    } else {
        if room.is_empty() || room.len() > 3 || !room.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        AppRoom::Tag(room.parse().ok()?)
    };
    Some((room, reference.to_string()))
}

/// The longest quiet: a week.
pub const QUIET_MAX_MINUTES: i64 = 7 * 24 * 60;

/// Minutes of a duration: `30m`, `2h`, `1d` (a number alone is minutes).
pub fn duration_minutes(text: &str) -> Option<i64> {
    let text = text.trim().to_ascii_lowercase();
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    let number: i64 = digits.parse().ok()?;
    let unit = text.get(digits.len()..).unwrap_or_default().trim();
    let factor = match unit {
        "" | "m" | "min" | "mins" | "minute" | "minutes" => 1,
        "h" | "hr" | "hrs" | "hour" | "hours" => 60,
        "d" | "day" | "days" => 24 * 60,
        _ => return None,
    };
    Some(number.saturating_mul(factor).min(QUIET_MAX_MINUTES)).filter(|minutes| *minutes > 0)
}

/// The 8 digits of a link code, when the line is one alone.
pub fn bare_code(text: &str) -> Option<&str> {
    let text = text.trim();
    (text.len() == 8 && text.bytes().all(|b| b.is_ascii_digit())).then_some(text)
}

/// The admin lines: `unlock` and anything that starts with it (`unlock <code>`, the code's words joined: a code never
/// reaches a room), `lock`, `lock all`, `where`; another line that starts with `lock` or `where` is a line to a room.
fn admin_line(text: &str) -> Option<Line> {
    let words: Vec<&str> = text.split_whitespace().collect();
    // any case, with punctuation after it (`Unlock,` `unlock:`)
    let first = words
        .first()?
        .trim_end_matches(|c: char| c.is_ascii_punctuation())
        .to_ascii_lowercase();
    match (first.as_str(), words.get(1..).unwrap_or_default()) {
        ("unlock", []) => Some(Line::Unlock(None)),
        // a code is never posted: whatever follows unlock is the code, its words joined
        ("unlock", code) => Some(Line::Unlock(Some(code.concat()))),
        ("lock", []) => Some(Line::Lock { all: false }),
        ("lock", [all]) if all.eq_ignore_ascii_case("all") => Some(Line::Lock { all: true }),
        ("where", []) => Some(Line::Where),
        _ => None,
    }
}

/// Reads one line. See the module notes.
pub fn parse(text: &str) -> Line {
    let text = text.trim();
    if text.is_empty() {
        return Line::Empty;
    }
    // an app's line first: its first word is nothing a person types
    let first = text.split(char::is_whitespace).next().unwrap_or_default();
    if let Some((room, reference)) = app_word(first) {
        return Line::AppPost {
            room,
            reference,
            text: text.get(first.len()..).unwrap_or_default().trim().to_string(),
        };
    }
    if let Some(command) = text.strip_prefix('!') {
        let command = command.trim();
        if let Some(admin) = admin_line(command) {
            return admin;
        }
        return Line::Command(if command.is_empty() {
            "help".to_string()
        } else {
            command.to_string()
        });
    }
    let (word, rest) = match text.split_once(char::is_whitespace) {
        Some((word, rest)) => (word, rest.trim()),
        None => (text, ""),
    };
    let lower = word.to_ascii_lowercase();
    match lower.as_str() {
        "help" | "?" if rest.is_empty() => return Line::Help,
        "rooms" if rest.is_empty() => return Line::Rooms,
        "more" if rest.is_empty() => return Line::More,
        "follow" => {
            return if rest.is_empty() {
                Line::Invalid("follow <room>: a room you are in")
            } else {
                Line::Follow(rest.to_string())
            };
        }
        "unfollow" => {
            return match rest.parse::<i64>() {
                Ok(tag) if tag >= 0 => Line::Unfollow(tag),
                _ => Line::Invalid("unfollow <n>: the room's number from rooms"),
            };
        }
        "quiet" => {
            let words: Vec<&str> = rest.split_whitespace().collect();
            let off = |word: &str| word.eq_ignore_ascii_case("off");
            return match words.as_slice() {
                [one] if off(one) => Line::Quiet {
                    tag: None,
                    minutes: None,
                },
                [one] => match duration_minutes(one) {
                    Some(minutes) => Line::Quiet {
                        tag: None,
                        minutes: Some(minutes),
                    },
                    None => Line::Invalid("quiet 2h, quiet 30m, quiet off, or quiet <n> 2h for one room"),
                },
                [tag, when] => match (tag.parse::<i64>(), off(when), duration_minutes(when)) {
                    (Ok(tag), true, _) => Line::Quiet {
                        tag: Some(tag),
                        minutes: None,
                    },
                    (Ok(tag), false, Some(minutes)) => Line::Quiet {
                        tag: Some(tag),
                        minutes: Some(minutes),
                    },
                    _ => Line::Invalid("quiet 2h, quiet 30m, quiet off, or quiet <n> 2h for one room"),
                },
                _ => Line::Invalid("quiet 2h, quiet 30m, quiet off, or quiet <n> 2h for one room"),
            };
        }
        "to" => {
            return match rest.split_once(char::is_whitespace) {
                // a code is never sent on, to a person either
                Some((_, said)) if matches!(admin_line(said), Some(Line::Unlock(_))) => {
                    Line::Invalid("unlock goes to the server alone, never to a person")
                }
                Some((name, said)) if !said.trim().is_empty() => Line::To {
                    name: name.to_string(),
                    text: said.trim().to_string(),
                },
                _ => Line::Invalid("to <name> <text>"),
            };
        }
        "link" if !rest.is_empty() => return Line::Link(rest.to_string()),
        _ => {}
    }
    if let Some(admin) = admin_line(text) {
        return admin;
    }
    if let Ok(tag) = word.parse::<i64>() {
        if word.bytes().all(|b| b.is_ascii_digit()) && word.len() <= 3 {
            return if rest.is_empty() {
                Line::Invalid("<n> <text>: what to post after the room's number")
            } else if let Some(unlock @ Line::Unlock(_)) = admin_line(rest) {
                // `0 unlock 123456`, a code sent to the room with the node or any other, is the adapter's
                unlock
            } else {
                Line::Post {
                    tag,
                    text: rest.to_string(),
                }
            };
        }
    }
    Line::Bare(text.to_string())
}
