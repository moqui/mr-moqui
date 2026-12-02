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

//! Ad-hoc commands (XEP-0050) as a client runs another entity's, with their data forms (XEP-0004): JMP's account
//! commands (plans/archive/JMP-Chat.md J7), which its bot offers its users at the gateway (`reset sip account`, `configure
//! calls`, the balance). No I/O: the stanzas are built and read here, and sent by whoever holds the stream.
//!
//! A form is read whole (title, instructions, fields with type, label, required, options and values; reported fields
//! and items of a result are left out) and a submitted form carries each field's values.

use minidom::Element;

use crate::ns;
use crate::session::xml::{attr, E};

/// Ad-hoc commands.
pub const COMMANDS: &str = "http://jabber.org/protocol/commands";

/// A data form's field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Field {
    pub var: String,
    /// `text-single`, `text-private`, `list-single`, `boolean`, `fixed`, `hidden`, ... (`text-single` when none).
    pub kind: String,
    pub label: String,
    pub description: String,
    pub required: bool,
    /// The options of a list: (label, value).
    pub options: Vec<(String, String)>,
    pub values: Vec<String>,
}

impl Field {
    /// The first value, or empty.
    pub fn value(&self) -> &str {
        self.values.first().map_or("", String::as_str)
    }
}

/// A data form (XEP-0004).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Form {
    /// `form`, `submit`, `cancel` or `result`.
    pub kind: String,
    pub title: String,
    pub instructions: Vec<String>,
    pub fields: Vec<Field>,
}

impl Form {
    /// Read an `<x xmlns='jabber:x:data'/>`.
    pub fn parse(x: &Element) -> Form {
        Form {
            kind: attr(x, "type"),
            title: x.get_child("title", ns::DATA).map(Element::text).unwrap_or_default(),
            instructions: x
                .children()
                .filter(|child| child.is("instructions", ns::DATA))
                .map(Element::text)
                .collect(),
            fields: x
                .children()
                .filter(|child| child.is("field", ns::DATA))
                .map(|field| Field {
                    var: attr(field, "var"),
                    kind: match attr(field, "type") {
                        kind if kind.is_empty() => "text-single".to_string(),
                        kind => kind,
                    },
                    label: attr(field, "label"),
                    description: field.get_child("desc", ns::DATA).map(Element::text).unwrap_or_default(),
                    required: field.has_child("required", ns::DATA),
                    options: field
                        .children()
                        .filter(|child| child.is("option", ns::DATA))
                        .map(|option| {
                            (
                                attr(option, "label"),
                                option
                                    .get_child("value", ns::DATA)
                                    .map(Element::text)
                                    .unwrap_or_default(),
                            )
                        })
                        .collect(),
                    values: field
                        .children()
                        .filter(|child| child.is("value", ns::DATA))
                        .map(Element::text)
                        .collect(),
                })
                .collect(),
        }
    }

    /// The field named `var`.
    pub fn field(&self, var: &str) -> Option<&Field> {
        self.fields.iter().find(|field| field.var == var)
    }

    /// The form submitted with `values` (var, values) for its fields; a hidden field (FORM_TYPE) keeps its own.
    pub fn submit(&self, values: &[(String, Vec<String>)]) -> Element {
        let mut x = E::new("x", ns::DATA).a("type", "submit");
        for field in &self.fields {
            if field.var.is_empty() || field.kind == "fixed" {
                continue;
            }
            let given = values
                .iter()
                .find(|(var, _)| *var == field.var)
                .map(|(_, values)| values);
            let values = match given {
                Some(values) => values.clone(),
                None if field.kind == "hidden" || !field.values.is_empty() => field.values.clone(),
                None => continue,
            };
            let mut el = E::new("field", ns::DATA).a("var", field.var.clone());
            for value in values {
                el = el.c(E::new("value", ns::DATA).t(value));
            }
            x = x.c(el);
        }
        x.build()
    }
}

/// A command another entity offers (a disco item of its commands node).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub node: String,
    pub name: String,
}

/// The iq asking `to` for its commands (XEP-0050 §2.2), from `from` (none on a client's stream, where the server sets it).
pub fn list(id: &str, from: &str, to: &str) -> Element {
    let mut iq = E::new("iq", ns::CLIENT).a("type", "get").a("id", id.to_string());
    if !from.is_empty() {
        iq = iq.a("from", from.to_string());
    }
    iq.a("to", to.to_string())
        .c(E::new("query", ns::DISCO_ITEMS).a("node", COMMANDS))
        .build()
}

/// The commands of a disco#items answer.
pub fn commands_of(answer: &Element) -> Vec<Command> {
    answer
        .get_child("query", ns::DISCO_ITEMS)
        .map(|query| {
            query
                .children()
                .filter(|item| item.is("item", ns::DISCO_ITEMS))
                .map(|item| Command {
                    node: attr(item, "node"),
                    name: match attr(item, "name") {
                        name if name.is_empty() => attr(item, "node"),
                        name => name,
                    },
                })
                .filter(|command| !command.node.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// The iq running command `node` at `to`: `action` (`execute`, `next`, `prev`, `complete`, `cancel`) of session
/// `session` (none to start), with a submitted form; `from` as [`list`]'s.
pub fn execute(
    id: &str,
    from: &str,
    to: &str,
    node: &str,
    action: &str,
    session: &str,
    form: Option<Element>,
) -> Element {
    let mut command = E::new("command", COMMANDS)
        .a("node", node.to_string())
        .a("action", action.to_string());
    if !session.is_empty() {
        command = command.a("sessionid", session.to_string());
    }
    if let Some(form) = form {
        command = command.c(form);
    }
    let mut iq = E::new("iq", ns::CLIENT).a("type", "set").a("id", id.to_string());
    if !from.is_empty() {
        iq = iq.a("from", from.to_string());
    }
    iq.a("to", to.to_string()).c(command).build()
}

/// What a command answered: its session, status (`executing`, `completed`, `canceled`), the actions it allows next,
/// its notes (type and text) and its form.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub node: String,
    pub session: String,
    pub status: String,
    pub actions: Vec<String>,
    pub notes: Vec<(String, String)>,
    pub form: Option<Form>,
    /// The iq's error condition, when it was refused.
    pub error: Option<String>,
}

impl Answer {
    /// Read a command's answer (an iq result or error).
    pub fn of(answer: &Element) -> Answer {
        if attr(answer, "type") == "error" {
            let condition = answer
                .get_child("error", ns::CLIENT)
                .and_then(|error| error.children().find(|child| child.ns() == ns::STANZAS))
                .map_or_else(
                    || "undefined-condition".to_string(),
                    |condition| condition.name().to_string(),
                );
            return Answer {
                error: Some(condition),
                ..Answer::default()
            };
        }
        let Some(command) = answer.get_child("command", COMMANDS) else {
            return Answer {
                error: Some("no command in the answer".to_string()),
                ..Answer::default()
            };
        };
        Answer {
            node: attr(command, "node"),
            session: attr(command, "sessionid"),
            status: attr(command, "status"),
            actions: command
                .get_child("actions", COMMANDS)
                .map(|actions| {
                    let mut list: Vec<String> = actions.children().map(|action| action.name().to_string()).collect();
                    let execute = attr(actions, "execute");
                    if !execute.is_empty() && !list.contains(&execute) {
                        list.insert(0, execute);
                    }
                    list
                })
                .unwrap_or_default(),
            notes: command
                .children()
                .filter(|child| child.is("note", COMMANDS))
                .map(|note| {
                    (
                        match attr(note, "type") {
                            kind if kind.is_empty() => "info".to_string(),
                            kind => kind,
                        },
                        note.text(),
                    )
                })
                .collect(),
            form: command.get_child("x", ns::DATA).map(Form::parse),
            error: None,
        }
    }
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
