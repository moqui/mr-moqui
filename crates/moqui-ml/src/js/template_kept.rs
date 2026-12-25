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

//! What a chat template may keep in a variable. minijinja walks a value (to print, compare or drop it) by a call for each
//! level, and the fuel of a render pays for a million levels, or for a namespace that holds itself, which has no end. So
//! what a template assigns to a namespace's attribute, the one thing a loop's turns share, is looked through as it is
//! assigned, and so is the value of a `set` that writes out a list, a map or a tuple: neither nests deeper than
//! [`MAX_NEST`], and an attribute holds no namespace. A value within that is assigned as it is.
//!
//! The template says so itself: `{% set ns.a = x %}` is read as `{% set ns.a = moqui_kept_[(x)] %}`, a lookup in an object
//! that gives its key back. A lookup, as the fuel of a filter or a function would count the value once more.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use minijinja::machinery::{tokenize, Token};
use minijinja::syntax::SyntaxConfig;
use minijinja::value::{Object, ObjectRepr, Tuple};
use minijinja::{Environment, Error, ErrorKind, Value};

/// How deep a value may nest that a template keeps: more than a request's JSON can.
const MAX_NEST: usize = 128;

/// The values that may be looked through in a render: a list of 4,000 made an item at a time.
const MAX_LOOKS: usize = 10_000_000;

/// The most tokens of one tag. A published template has some tens in one, and a map of languages over 2,000; the parser and
/// the compiler go down a chain (`a.b.b`, `1+1+1`) again for each link of it.
const MAX_TAG: usize = 10_000;

/// The names of the two lookups, for an attribute and for another variable.
const ATTRIBUTE: &str = "moqui_kept_";
const VARIABLE: &str = "moqui_set_";

/// `template` with the value of each `set` this module looks through put in its lookup.
pub(super) fn marked(template: &str, syntax: SyntaxConfig) -> Result<String, Error> {
    let mut tokens = Vec::new();
    let mut in_tag = 0;
    for token in tokenize(template, false, syntax) {
        // the parser says what is wrong with it
        let Ok((token, span)) = token else { break };
        if matches!(token, Token::Ident(ATTRIBUTE | VARIABLE)) {
            return Err(refused("its names moqui_kept_ and moqui_set_ are the server's"));
        }
        in_tag = match token {
            Token::BlockStart | Token::VariableStart | Token::TemplateData(_) => 0,
            _ => in_tag + 1,
        };
        if in_tag > MAX_TAG {
            return Err(refused(&format!(
                "a tag of it has more than {MAX_TAG} names, values and signs"
            )));
        }
        tokens.push((token, span.start_offset as usize, span.end_offset as usize));
    }
    let mut out = String::with_capacity(template.len() + 256);
    let mut copied = 0;
    let mut at = 0;
    while at + 1 < tokens.len() {
        let start = at;
        at += 1;
        if !matches!(tokens[start].0, Token::BlockStart) || !matches!(tokens[at].0, Token::Ident("set")) {
            continue;
        }
        let end = tokens[at..]
            .iter()
            .position(|(token, _, _)| matches!(token, Token::BlockEnd))
            .map_or(tokens.len(), |length| at + length);
        let set = &tokens[at..end];
        at = end;
        let assign = set.iter().position(|(token, _, _)| matches!(token, Token::Assign));
        let target = &set[..assign.unwrap_or(set.len())];
        let attribute = target.iter().any(|(token, _, _)| matches!(token, Token::Dot));
        let Some(value) = assign.map(|assign| &set[assign..]).filter(|value| value.len() > 1) else {
            // the text of a block, which only a filter makes something else
            if attribute && target.iter().any(|(token, _, _)| matches!(token, Token::Pipe)) {
                return Err(refused("a set block with a filter assigns to a namespace"));
            }
            continue;
        };
        if !attribute && !value.windows(2).any(|pair| writes_out(&pair[0].0, &pair[1].0)) {
            continue;
        }
        let (from, to) = (value[0].2, value[value.len() - 1].2);
        out.push_str(&template[copied..from]);
        out.push_str(if attribute { ATTRIBUTE } else { VARIABLE });
        out.push_str("[(");
        out.push_str(&template[from..to]);
        out.push_str(")]");
        copied = to;
    }
    out.push_str(&template[copied..]);
    Ok(out)
}

/// Whether `token` after `before` begins a list, a map or a tuple, and no index or call.
fn writes_out(before: &Token<'_>, token: &Token<'_>) -> bool {
    match token {
        Token::Comma | Token::BraceOpen => true,
        Token::BracketOpen | Token::ParenOpen => match before {
            Token::Ident(word) => ["and", "or", "not", "in", "is", "if", "else"].contains(word),
            Token::BracketClose | Token::ParenClose | Token::BraceClose | Token::Str(_) | Token::String(_) => false,
            _ => true,
        },
        _ => false,
    }
}

/// The two lookups of [`marked`].
pub(super) fn install(env: &mut Environment<'_>) {
    let looks = Arc::new(AtomicUsize::new(0));
    for (name, attribute) in [(ATTRIBUTE, true), (VARIABLE, false)] {
        let looks = Arc::clone(&looks);
        env.add_global(name, Value::from_object(Kept { attribute, looks }));
    }
}

#[derive(Debug)]
struct Kept {
    /// For a namespace's attribute.
    attribute: bool,
    looks: Arc<AtomicUsize>,
}

impl Object for Kept {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Plain
    }

    fn get_value(self: &Arc<Self>, value: &Value) -> Option<Value> {
        Some(match self.look(value, 0) {
            Ok(None) => value.clone(),
            Ok(Some(made)) if self.attribute => made,
            Ok(Some(_)) => value.clone(),
            Err(error) => Value::from(error),
        })
    }
}

impl Kept {
    /// Look through `value`, `level` deep in what is assigned. Out: the same with its items at hand, where it or a part of it
    /// takes them from another value each time it is read (a slice, two lists added), so that such do not add up unseen.
    fn look(&self, value: &Value, level: usize) -> Result<Option<Value>, Error> {
        let Some(object) = value.as_object() else {
            return Ok(None);
        };
        if level > MAX_NEST {
            return Err(refused(&format!("a value nests more than {MAX_NEST} deep")));
        }
        let kind = object.type_name();
        if kind.ends_with("::Namespace") || kind.ends_with("::Loop") {
            return if self.attribute {
                Err(refused("a namespace or a loop is assigned to a namespace"))
            } else {
                Ok(None)
            };
        }
        let mut changed = false;
        let mut one = |value: Value| -> Result<Value, Error> {
            if self.looks.fetch_add(1, Ordering::Relaxed) >= MAX_LOOKS {
                return Err(refused(&format!(
                    "{} {MAX_LOOKS} values it keeps",
                    super::template::TEXT_PASSES
                )));
            }
            let made = self.look(&value, level + 1)?;
            changed |= made.is_some();
            Ok(made.unwrap_or(value))
        };
        match object.repr() {
            ObjectRepr::Map => {
                let lazy = kind.contains("MergeDict") || kind.contains("ProxyMapObject");
                let pairs = object
                    .try_iter_pairs()
                    .into_iter()
                    .flatten()
                    .map(|(key, value)| Ok((one(key)?, one(value)?)))
                    .collect::<Result<Vec<_>, Error>>()?;
                Ok((lazy || changed).then(|| Value::from_pairs(pairs)))
            }
            ObjectRepr::Seq | ObjectRepr::Iterable => {
                let items = object
                    .try_iter()
                    .into_iter()
                    .flatten()
                    .map(&mut one)
                    .collect::<Result<Vec<_>, Error>>()?;
                let held = value.is_tuple() || object.is::<Vec<Value>>();
                Ok((!held || changed).then(|| {
                    if value.is_tuple() {
                        Value::from(Tuple::from(items))
                    } else if object.repr() == ObjectRepr::Iterable {
                        Value::make_object_iterable(items, |items| Box::new(items.iter().cloned()))
                    } else {
                        Value::from(items)
                    }
                }))
            }
            _ => Ok(None),
        }
    }
}

fn refused(why: &str) -> Error {
    Error::new(
        ErrorKind::InvalidOperation,
        format!("a chat template is refused: {why}"),
    )
}
