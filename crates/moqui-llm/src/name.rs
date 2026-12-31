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

//! The user's own name for Assist, and hearing it (docs/ai/Assist.md "The assistant's name").
//!
//! A user may name the system agent `assist` ("Pip"): the preference `ASSIST_NAME`. The name is what the drawer and the
//! terminal show and what the prompt of the user's drawer and terminal runs calls the agent ([`assistant_name`]); chat
//! keeps the shared name, since there the agent is one chat user every member sees. It is also the wake word of voice
//! (plans/archive/Machine-Learning.md §2.8 Assist in calls, §2.10 local listening): [`addressed`] tells whether heard
//! text begins with the name and gives the request after it. Once a user has a name only that name wakes their
//! assistant; with none, "Assist" does ([`wake_name`]).

use crate::prompt::Surface;

/// The user preference that holds the user's name for Assist.
pub const PREFERENCE: &str = "ASSIST_NAME";
/// The agent the name belongs to.
pub const AGENT_ID: &str = "assist";
/// The name when the user has none, and the name in a prompt the user's name does not apply to.
pub const DEFAULT_NAME: &str = "Assist";
/// The longest name, in characters.
pub const MAX_CHARS: usize = 32;
/// The most words in a name.
pub const MAX_WORDS: usize = 3;
/// The words heard before a name that are skipped ("hey Pip, …"); a name of only these is refused, since it could not
/// be told from them.
const FILLERS: [&str; 8] = ["hey", "hi", "ok", "okay", "so", "um", "uh", "oh"];
/// The most fillers skipped before the name.
const MAX_FILLERS: usize = 2;

/// `raw` as a name: one line, spaces collapsed, or why it is not one (a sentence for the user).
///
/// # Errors
///
/// When it is empty, longer than [`MAX_CHARS`], of more than [`MAX_WORDS`] words, does not start with a letter, has a
/// character other than a letter, a combining mark, an apostrophe, a hyphen or a period, or is only filler words.
pub fn clean(raw: &str) -> Result<String, &'static str> {
    let name = raw
        .split(|ch: char| ch.is_whitespace() || ch.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if name.is_empty() {
        return Err("A name needs at least one letter.");
    }
    if name.chars().count() > MAX_CHARS {
        return Err("A name is at most 32 characters.");
    }
    if name.split(' ').count() > MAX_WORDS {
        return Err("A name is at most three words.");
    }
    if !name.chars().next().is_some_and(char::is_alphabetic) {
        return Err("A name starts with a letter.");
    }
    if !name
        .chars()
        .all(|ch| ch.is_alphabetic() || is_mark(ch) || " '’-.".contains(ch))
    {
        return Err("A name has only letters, spaces, apostrophes, hyphens and periods.");
    }
    if words(&name).iter().all(|word| FILLERS.contains(&word.as_str())) {
        return Err("A name cannot be only a word like \"hey\" or \"ok\", which is said before a name.");
    }
    Ok(name)
}

/// The user's name for Assist: their preference when it is a name ([`clean`]), else `None`. A preference that cannot
/// be read, or is not a name (set by hand in the user's preferences), is logged and left out.
#[must_use]
pub fn user_name(user_id: &str) -> Option<String> {
    let stored = match moqui_core::user::get_preference_for(PREFERENCE, Some(user_id)) {
        Ok(Some(value)) if !value.trim().is_empty() => value,
        Ok(_) => return None,
        Err(error) => {
            tracing::error!("the preference {PREFERENCE} of {user_id} could not be read: {error}");
            return None;
        }
    };
    match clean(&stored) {
        Ok(name) => Some(name),
        Err(why) => {
            tracing::warn!("the preference {PREFERENCE} of {user_id} is not a name and is not used: {why}");
            None
        }
    }
}

/// Whether the user's name applies to `agent_id` on `surface`: the agent `assist` on the user's own surfaces, the
/// drawer and the terminal.
#[must_use]
pub fn personal(agent_id: &str, surface: Surface) -> bool {
    agent_id == AGENT_ID && matches!(surface, Surface::Drawer | Surface::Tui)
}

/// The name the prompt calls `agent_id` for `user_id` on `surface`: the user's name where it applies ([`personal`]),
/// else [`DEFAULT_NAME`] (what the prompt has always said, for every agent).
#[must_use]
pub fn assistant_name(agent_id: &str, user_id: &str, surface: Surface) -> String {
    personal(agent_id, surface)
        .then(|| user_name(user_id))
        .flatten()
        .unwrap_or_else(|| DEFAULT_NAME.to_string())
}

/// The word that wakes `user_id`'s assistant: their name, else [`DEFAULT_NAME`].
#[must_use]
pub fn wake_name(user_id: &str) -> String {
    user_name(user_id).unwrap_or_else(|| DEFAULT_NAME.to_string())
}

/// The request in `heard` when it is addressed to `name`, as a slice of `heard`: it begins with the name (after up to
/// two fillers such as "hey"), and the name is followed by the end, a space or punctuation. `Some("")` is the name
/// alone. Speech to text's ways with a name are taken: any case and punctuation, accents ("José" heard as "jose"), the
/// name's words joined by any space, hyphen or period, a doubled last letter ("Pipp"), and for a word of five letters
/// or more one letter added, dropped or changed. A word that only begins with the name ("Pipeline", "Pip's") and the
/// name later in a sentence ("… ask Pip") are not addressed.
#[must_use]
pub fn addressed<'a>(heard: &'a str, name: &str) -> Option<&'a str> {
    let wanted = words(name);
    if wanted.is_empty() {
        return None;
    }
    let tokens = tokens(heard);
    for skip in 0..=MAX_FILLERS {
        let Some(fillers) = tokens.get(..skip) else {
            break;
        };
        if !fillers.iter().all(|token| FILLERS.contains(&token.folded.as_str())) {
            break;
        }
        let Some(said) = tokens.get(skip..skip + wanted.len()) else {
            break;
        };
        if !said
            .iter()
            .zip(&wanted)
            .all(|(token, word)| same_word(&token.folded, word))
        {
            continue;
        }
        let end = said.last().map_or(0, |token| token.end);
        let rest = &heard[end..];
        // the name's last word ends at a character that is not part of a word; one that runs on ("Pip-line", "Pip2") is
        // another word
        if rest
            .chars()
            .next()
            .is_some_and(|ch| !(ch.is_whitespace() || ",:;.!?…".contains(ch)))
        {
            return None;
        }
        return Some(rest.trim_start_matches(|ch: char| ch.is_whitespace() || ",:;.!?…-–—".contains(ch)));
    }
    None
}

/// What stops an assistant that works, in the languages the small speech models hear, folded as [`tokens`] are.
const STOPS: &[&[&str]] = &[
    &["stop"],
    &["cancel"],
    &["cancel", "that"],
    &["stop", "that"],
    &["never", "mind"],
    &["nevermind"],
    &["forget", "it"],
    &["para"],
    &["cancela"],
    &["olvidalo"],
    &["arrete"],
    &["annule"],
    &["laisse", "tomber"],
    &["stopp"],
    &["abbrechen"],
    &["vergiss", "es"],
    &["ferma"],
    &["fermati"],
    &["annulla"],
    &["lascia", "stare"],
    &["pare"],
    &["esquece"],
];
/// What may be said around them.
const AROUND_STOPS: &[&str] = &[
    "ok", "okay", "no", "please", "por", "favor", "s'il", "te", "plait", "bitte", "per", "favore", "assist",
];

/// Whether `heard` is nothing but a stop ("Stop, never mind.", "No, cancel that please."): each of its words is of one or
/// goes around one, so "stop at the second one" is none.
#[must_use]
pub fn is_stop(heard: &str) -> bool {
    let tokens = tokens(heard);
    let (mut at, mut stops) = (0, false);
    while at < tokens.len() {
        let stop = STOPS
            .iter()
            .filter(|stop| {
                let said = tokens.get(at..at + stop.len());
                said.is_some_and(|said| said.iter().zip(**stop).all(|(token, word)| token.folded == *word))
            })
            .map(|stop| stop.len())
            .max();
        match stop {
            Some(words) => {
                stops = true;
                at += words;
            }
            None if AROUND_STOPS.contains(&tokens[at].folded.as_str()) => at += 1,
            None => return false,
        }
    }
    stops
}

/// A word of heard text: where it ends in the text, and folded.
struct Token {
    end: usize,
    folded: String,
}

/// The words of `text`: runs of letters, digits, combining marks and apostrophes within a word.
fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut chars = text.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        let next_is_word = chars.peek().is_some_and(|(_, next)| word_char(*next));
        let inside = word_char(ch) || (start.is_some() && (ch == '\'' || ch == '’') && next_is_word);
        if inside {
            start.get_or_insert(at);
        } else if let Some(from) = start.take() {
            out.push(Token {
                end: at,
                folded: fold(&text[from..at]),
            });
        }
    }
    if let Some(from) = start {
        out.push(Token {
            end: text.len(),
            folded: fold(&text[from..]),
        });
    }
    out
}

/// The folded words of a name.
fn words(name: &str) -> Vec<String> {
    tokens(name).into_iter().map(|token| token.folded).collect()
}

fn word_char(ch: char) -> bool {
    ch.is_alphanumeric() || is_mark(ch)
}

/// A combining diacritical mark (U+0300 to U+036F), as a name written decomposed has.
fn is_mark(ch: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&ch)
}

/// `word` for comparison: lower case, Latin diacritics taken off, the typographic apostrophe as the plain one.
fn fold(word: &str) -> String {
    moqui_lib::geo::admin1::fold_name(word).replace('’', "'")
}

/// Whether `heard` is the name's word `wanted` as speech to text may write it.
fn same_word(heard: &str, wanted: &str) -> bool {
    if heard == wanted {
        return true;
    }
    let heard: Vec<char> = heard.chars().collect();
    let wanted: Vec<char> = wanted.chars().collect();
    doubled_last(&heard, &wanted) || doubled_last(&wanted, &heard) || (wanted.len() >= 5 && one_edit(&heard, &wanted))
}

/// Whether `long` is `short` with its last letter doubled ("pipp" for "pip").
fn doubled_last(long: &[char], short: &[char]) -> bool {
    long.len() == short.len() + 1 && long.starts_with(short) && short.last() == long.last()
}

/// Whether `one` and `other` differ by one letter added, dropped or changed.
fn one_edit(one: &[char], other: &[char]) -> bool {
    let (short, long) = if one.len() <= other.len() {
        (one, other)
    } else {
        (other, one)
    };
    match long.len() - short.len() {
        0 => short.iter().zip(long).filter(|(a, b)| a != b).count() == 1,
        1 => {
            let same_start = short.iter().zip(long).take_while(|(a, b)| a == b).count();
            short.get(same_start..) == long.get(same_start + 1..)
        }
        _ => false,
    }
}

#[cfg(test)]
#[path = "name_tests.rs"]
mod tests;
