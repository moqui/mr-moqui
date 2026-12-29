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

//! A JSON schema compiled to the nodes the matcher walks (the subset tool calls use; mod.rs says which).

use serde_json::Value as Json;

/// A node's index in [`Nodes`].
pub(crate) type NodeId = u32;

/// How deep a value of no schema (or of a part of the schema not held) may nest.
pub(crate) const ANY_DEPTH: u8 = 6;

/// A literal's alternatives: JSON texts, sorted, so those sharing a prefix are next to each other.
#[derive(Debug)]
pub(crate) struct Lits(pub Vec<Box<[u8]>>);

impl Lits {
    fn new(mut items: Vec<Vec<u8>>) -> Lits {
        items.sort();
        items.dedup();
        Lits(items.into_iter().map(Vec::into_boxed_slice).collect())
    }
}

#[derive(Debug)]
pub(crate) enum Node {
    /// Any JSON value, nesting at most `depth` more.
    Any(u8),
    /// Any JSON object, its values nesting at most `depth` more.
    AnyObject(u8),
    /// An object of the listed properties only: keys (JSON texts, with their quotes, sorted) with each one's property
    /// index; the properties' value nodes and whether each is required. No properties listed is [`Node::Any`].
    Object {
        keys: Lits,
        key_props: Vec<usize>,
        values: Vec<NodeId>,
        required: Vec<bool>,
    },
    Array {
        items: NodeId,
        min: u32,
        max: Option<u32>,
    },
    /// A string of any text.
    Str,
    Num {
        integer: bool,
    },
    /// One of these JSON texts (an enum, a const, true or false, null).
    Lit(Lits),
    /// Any one of the alternatives (anyOf, oneOf, a list of types).
    Choice(Vec<NodeId>),
    /// A tool call: `{"<name_key>": <one of the names>, "<args_key>": <that tool's arguments>}`, in that order.
    Tool {
        name_key: NodeId,
        names: NodeId,
        args_key: NodeId,
        /// By the name's index in `names`' sorted literals.
        args: Vec<NodeId>,
    },
}

/// The most required properties of one object: the matcher keeps which properties were given in 64 bits, and the
/// required ones take the first.
pub(crate) const MAX_REQUIRED: usize = 64;

/// The kinds of JSON Schema's `type`.
const KINDS: usize = 7;

/// The most nodes a grammar has: some thousands of tools of 64 properties each.
const MAX_NODES: usize = 500_000;

#[derive(Debug, Default)]
pub(crate) struct Nodes {
    pub(crate) list: Vec<Node>,
    /// Why the schema cannot be held (an object of more than [`MAX_REQUIRED`] required properties, more than [`MAX_NODES`]
    /// nodes), set by a compile.
    pub(crate) refused: Option<String>,
}

impl Nodes {
    fn add(&mut self, node: Node) -> NodeId {
        if self.list.len() < MAX_NODES {
            self.list.push(node);
        } else {
            // refused: the id is of a node that is never matched
            self.refused
                .get_or_insert_with(|| format!("a schema of more than {MAX_NODES} parts"));
        }
        (self.list.len() - 1) as NodeId
    }

    pub(crate) fn get(&self, id: NodeId) -> &Node {
        &self.list[id as usize]
    }

    /// A literal node of JSON values.
    fn lits(&mut self, values: &[Json]) -> NodeId {
        let texts = values
            .iter()
            .map(|v| serde_json::to_string(v).unwrap_or_default().into_bytes())
            .collect();
        self.add(Node::Lit(Lits::new(texts)))
    }

    /// `schema` compiled; parts outside the subset are [`Node::Any`].
    pub(crate) fn compile(&mut self, schema: &Json, depth: usize) -> NodeId {
        let Some(s) = schema.as_object() else {
            // `true` or no schema: any value; `false` cannot be produced either, so it too is any
            return self.add(Node::Any(ANY_DEPTH));
        };
        if depth > 32 {
            return self.add(Node::Any(ANY_DEPTH));
        }
        if let Some(value) = s.get("const") {
            return self.lits(std::slice::from_ref(value));
        }
        if let Some(Json::Array(values)) = s.get("enum") {
            if !values.is_empty() {
                return self.lits(values);
            }
        }
        for key in ["anyOf", "oneOf"] {
            if let Some(Json::Array(alternatives)) = s.get(key) {
                let alts: Vec<NodeId> = alternatives.iter().map(|a| self.compile(a, depth + 1)).collect();
                return match alts.len() {
                    0 => self.add(Node::Any(ANY_DEPTH)),
                    1 => alts[0],
                    _ => self.add(Node::Choice(alts)),
                };
            }
        }
        let nullable = s.get("nullable").and_then(Json::as_bool) == Some(true);
        let node = match s.get("type") {
            Some(Json::String(kind)) => self.typed(kind, s, depth),
            Some(Json::Array(kinds)) => {
                // each kind once: a repeated one says nothing more, and would compile its parts again
                let mut distinct: Vec<&str> = Vec::new();
                for kind in kinds.iter().filter_map(Json::as_str) {
                    if !distinct.contains(&kind) && distinct.len() < KINDS {
                        distinct.push(kind);
                    }
                }
                let alts: Vec<NodeId> = distinct.into_iter().map(|kind| self.typed(kind, s, depth)).collect();
                match alts.len() {
                    0 => self.add(Node::Any(ANY_DEPTH)),
                    1 => alts[0],
                    _ => self.add(Node::Choice(alts)),
                }
            }
            _ if s.contains_key("properties") => self.typed("object", s, depth),
            _ if s.contains_key("items") => self.typed("array", s, depth),
            _ => self.add(Node::Any(ANY_DEPTH)),
        };
        if nullable {
            let null = self.lits(&[Json::Null]);
            return self.add(Node::Choice(vec![node, null]));
        }
        node
    }

    fn typed(&mut self, kind: &str, s: &serde_json::Map<String, Json>, depth: usize) -> NodeId {
        match kind {
            "object" => {
                let Some(Json::Object(properties)) = s
                    .get("properties")
                    .filter(|p| p.as_object().is_some_and(|p| !p.is_empty()))
                else {
                    return self.add(Node::AnyObject(ANY_DEPTH));
                };
                let required: Vec<&str> = s
                    .get("required")
                    .and_then(Json::as_array)
                    .map(|r| r.iter().filter_map(Json::as_str).collect())
                    .unwrap_or_default();
                // the required properties first, so each has one of the matcher's 64 bits of what was given
                let (mut ordered, rest): (Vec<_>, Vec<_>) = properties
                    .iter()
                    .partition(|(name, _)| required.contains(&name.as_str()));
                if ordered.len() > MAX_REQUIRED {
                    self.refused.get_or_insert_with(|| {
                        format!(
                            "an object of {} required properties (at most {MAX_REQUIRED} can be held)",
                            ordered.len()
                        )
                    });
                }
                ordered.extend(rest);
                let mut values = Vec::with_capacity(properties.len());
                let mut req = Vec::with_capacity(properties.len());
                let mut keyed: Vec<(Vec<u8>, usize)> = Vec::with_capacity(properties.len());
                for (i, (name, schema)) in ordered.into_iter().enumerate() {
                    values.push(self.compile(schema, depth + 1));
                    req.push(required.contains(&name.as_str()));
                    keyed.push((serde_json::to_string(name).unwrap_or_default().into_bytes(), i));
                }
                keyed.sort();
                let key_props = keyed.iter().map(|(_, i)| *i).collect();
                let keys = Lits(keyed.into_iter().map(|(k, _)| k.into_boxed_slice()).collect());
                self.add(Node::Object {
                    keys,
                    key_props,
                    values,
                    required: req,
                })
            }
            "array" => {
                let items = match s.get("items") {
                    Some(items) => self.compile(items, depth + 1),
                    None => self.add(Node::Any(ANY_DEPTH)),
                };
                let bound = |key: &str| {
                    s.get(key)
                        .and_then(Json::as_u64)
                        .map(|n| n.min(u64::from(u32::MAX)) as u32)
                };
                self.add(Node::Array {
                    items,
                    min: bound("minItems").unwrap_or(0),
                    max: bound("maxItems"),
                })
            }
            "string" => self.add(Node::Str),
            "number" => self.add(Node::Num { integer: false }),
            "integer" => self.add(Node::Num { integer: true }),
            "boolean" => self.lits(&[Json::Bool(false), Json::Bool(true)]),
            "null" => self.lits(&[Json::Null]),
            _ => self.add(Node::Any(ANY_DEPTH)),
        }
    }

    /// A tool call over `tools` (name and parameters schema each), keyed `name_key` and `args_key`.
    pub(crate) fn tool(&mut self, tools: &[(String, Json)], name_key: &str, args_key: &str) -> NodeId {
        let name_key = self.lits(&[Json::String(name_key.to_string())]);
        let args_key = self.lits(&[Json::String(args_key.to_string())]);
        let names: Vec<Json> = tools.iter().map(|(n, _)| Json::String(n.clone())).collect();
        let names_node = self.lits(&names);
        let sorted: Vec<Box<[u8]>> = match self.get(names_node) {
            Node::Lit(lits) => lits.0.clone(),
            _ => Vec::new(),
        };
        let mut args = Vec::with_capacity(sorted.len());
        for text in &sorted {
            let schema = tools
                .iter()
                .find(|(n, _)| serde_json::to_string(n).unwrap_or_default().as_bytes() == &text[..])
                .map(|(_, s)| s.clone())
                .unwrap_or(Json::Null);
            // a tool's arguments are an object, whatever its schema leaves out
            let schema = match schema {
                Json::Null => serde_json::json!({"type": "object"}),
                other => other,
            };
            args.push(self.compile(&schema, 0));
        }
        self.add(Node::Tool {
            name_key,
            names: names_node,
            args_key,
            args,
        })
    }
}
