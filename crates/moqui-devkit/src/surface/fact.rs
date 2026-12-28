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

//! One fact of a surface file: a line of words that name what it is (its key), then `name=value` attributes. A value
//! is escaped so it holds no space, `=` or newline (`%20`, `%3D`, `%0A`, and `%25` for `%`), so a line splits on
//! spaces and a key is never mistaken for an attribute.

use std::collections::BTreeMap;

/// A fact while it is made: its key words and its attributes, written in the order given.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fact {
    key: Vec<String>,
    attributes: Vec<(String, String)>,
}

impl Fact {
    /// A fact whose key is `words`.
    pub fn new<I, S>(words: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        Self {
            key: words.into_iter().map(|word| escape(word.as_ref())).collect(),
            attributes: Vec::new(),
        }
    }

    /// Add an attribute; an empty value is left out, so a fact does not change when an unset attribute is spelled
    /// another way.
    #[must_use]
    pub fn with(mut self, name: &str, value: impl AsRef<str>) -> Self {
        let value = value.as_ref();
        if !value.is_empty() {
            self.attributes.push((name.to_string(), escape(value)));
        }
        self
    }

    /// Add a yes or no attribute: `Y` or `N`.
    #[must_use]
    pub fn flag(self, name: &str, value: bool) -> Self {
        self.with(name, if value { "Y" } else { "N" })
    }

    /// The line.
    #[must_use]
    pub fn line(&self) -> String {
        let mut words: Vec<String> = self.key.clone();
        words.extend(self.attributes.iter().map(|(name, value)| format!("{name}={value}")));
        words.join(" ")
    }
}

/// Escape a word so it holds no space, `=` or line break.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '%' => out.push_str("%25"),
            ' ' => out.push_str("%20"),
            '=' => out.push_str("%3D"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            '\t' => out.push_str("%09"),
            other => out.push(other),
        }
    }
    out
}

/// A line read back: its key (the words before the first attribute, joined by a space) and its attributes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub key: String,
    pub attributes: BTreeMap<String, String>,
}

/// Read a line written by [`Fact::line`].
#[must_use]
pub fn parse(line: &str) -> Parsed {
    let mut key = Vec::new();
    let mut attributes = BTreeMap::new();
    for word in line.split(' ').filter(|word| !word.is_empty()) {
        match word.split_once('=') {
            Some((name, value)) => {
                attributes.insert(name.to_string(), value.to_string());
            }
            None if attributes.is_empty() => key.push(word),
            // a word after the attributes: part of the key, as written
            None => key.push(word),
        }
    }
    Parsed {
        key: key.join(" "),
        attributes,
    }
}

/// Sorted, distinct lines of `facts`, each ending in a newline: a surface file's text.
#[must_use]
pub fn text_of(facts: &[Fact]) -> String {
    let mut lines: Vec<String> = facts.iter().map(Fact::line).collect();
    lines.sort();
    lines.dedup();
    let mut text = String::new();
    for line in lines {
        text.push_str(&line);
        text.push('\n');
    }
    text
}
