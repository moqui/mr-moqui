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

//! Output held to a JSON schema (plans/archive/Machine-Learning.md §2.11, "Arguments that parse"): a [`Grammar`] masks
//! a decoding step's logits to the tokens whose bytes can continue a value of the schema, and follows the tokens
//! sampled. A chat script holds a tool call's arguments to the tool's parameters, or a whole reply to a response
//! schema.
//!
//! **The schema subset** (what tool calls use; docs/dev/JS-ML.md, Grammars): `type` `object` (its `properties` only, in
//! any order, each at most once, `required` ones before the close; an object of no `properties` is any object),
//! `array` (`items`, `minItems`, `maxItems`), `string`, `number`, `integer`, `boolean`, `null`, a list of types,
//! `enum` and `const` (of any JSON values), `anyOf` and `oneOf` (each alternative followed until a byte rules it out),
//! and OpenAPI's `nullable`. Anything else (`$ref`, `allOf`, `not`, `pattern`, `format`, string lengths, number ranges,
//! `additionalProperties`) is not held: such a part is any JSON value, nesting at most 6 deep. Whitespace between parts
//! is at most 12 bytes in a row, a number at most 24 characters. A string is any text with JSON's escapes, its bytes
//! held to UTF-8's sequences (a token that is part of a character passes where that part may come).
//!
//! **The mask** walks a trie of the vocabulary's token bytes ([`Vocab`], made once per tokenizer) with the matcher's
//! state, so a step visits only the tokens that start as the schema allows; inside a free string every token of plain
//! bytes passes at once and only the rest are walked. A special token (one with no bytes: `<|im_end|>`) never passes.

mod matcher;
mod schema;

use std::sync::Arc;

use serde_json::Value as Json;

use crate::tokenizer::TokenBytes;
use matcher::Stack;
use schema::{NodeId, Nodes};

/// A vocabulary as the mask walks it: every token's bytes in a trie, and those of plain string bytes apart.
pub struct Vocab {
    size: usize,
    all: Trie,
    /// Tokens with a byte a free string does not take as it is (a quote, a backslash, a control byte), in a trie.
    not_plain: Trie,
    /// Tokens every byte of which a free string takes as it is.
    plain: Vec<u32>,
    bytes: TokenBytes,
}

/// Tokens' bytes and ids, sorted by bytes.
type Items<'a> = [(&'a [u8], u32)];

/// A byte trie: each node's edges (byte, child) and the tokens ending there.
#[derive(Default)]
struct Trie {
    edges: Vec<(u8, u32)>,
    /// Per node: its edges `edges[start..start + len]`, its tokens `tokens[start..start + len]`.
    nodes: Vec<(u32, u32, u32, u32)>,
    tokens: Vec<u32>,
}

impl Trie {
    /// The trie of `items` (bytes, id), sorted by bytes.
    fn build(items: &Items<'_>) -> Trie {
        let mut trie = Trie::default();
        trie.nodes.push((0, 0, 0, 0));
        // one level for each byte of a token, and a token may be long: the nodes to fill wait in a list, not on the stack
        let mut waiting: Vec<(usize, &Items<'_>, usize)> = vec![(0, items, 0)];
        while let Some((node, items, depth)) = waiting.pop() {
            trie.fill(node, items, depth, &mut waiting);
        }
        trie
    }

    /// Node `node`, whose tokens `items` are the same in their first `depth` bytes; its children go in `waiting`.
    fn fill<'a>(
        &mut self,
        node: usize,
        items: &'a Items<'a>,
        depth: usize,
        waiting: &mut Vec<(usize, &'a Items<'a>, usize)>,
    ) {
        // the tokens ending here come first in sorted order
        let ending = items.iter().take_while(|(b, _)| b.len() == depth).count();
        let token_start = self.tokens.len() as u32;
        self.tokens.extend(items[..ending].iter().map(|(_, id)| *id));
        let rest = &items[ending..];
        let mut groups: Vec<(u8, &'a Items<'a>)> = Vec::new();
        let mut i = 0;
        while i < rest.len() {
            let b = rest[i].0[depth];
            let n = rest[i..].iter().take_while(|(bytes, _)| bytes[depth] == b).count();
            groups.push((b, &rest[i..i + n]));
            i += n;
        }
        let edge_start = self.edges.len() as u32;
        self.nodes[node] = (edge_start, groups.len() as u32, token_start, ending as u32);
        for (b, group) in groups {
            let child = self.nodes.len();
            self.nodes.push((0, 0, 0, 0));
            self.edges.push((b, child as u32));
            waiting.push((child, group, depth + 1));
        }
    }

    fn edges(&self, node: u32) -> &[(u8, u32)] {
        let (start, len, _, _) = self.nodes[node as usize];
        &self.edges[start as usize..(start + len) as usize]
    }

    fn tokens(&self, node: u32) -> &[u32] {
        let (_, _, start, len) = self.nodes[node as usize];
        &self.tokens[start as usize..(start + len) as usize]
    }
}

fn plain_byte(b: u8) -> bool {
    b >= 0x20 && b != b'"' && b != b'\\'
}

impl Vocab {
    /// The vocabulary of a tokenizer's token bytes ([`crate::tokenizer::Tokenizer::token_bytes`]).
    pub fn new(bytes: TokenBytes) -> Vocab {
        let mut items: Vec<(&[u8], u32)> = bytes
            .iter()
            .enumerate()
            .filter_map(|(id, b)| b.as_deref().filter(|b| !b.is_empty()).map(|b| (b, id as u32)))
            .collect();
        items.sort_unstable();
        let all = Trie::build(&items);
        let mut plain = Vec::new();
        let mut rest = Vec::new();
        for &(b, id) in &items {
            // whole characters of plain bytes: a part of a UTF-8 character is walked, as the matcher checks it
            if b.iter().all(|&x| plain_byte(x)) && std::str::from_utf8(b).is_ok() {
                plain.push(id);
            } else {
                rest.push((b, id));
            }
        }
        let not_plain = Trie::build(&rest);
        let size = bytes.len();
        drop(items);
        Vocab {
            size,
            all,
            not_plain,
            plain,
            bytes,
        }
    }

    /// The number of token ids.
    pub fn size(&self) -> usize {
        self.size
    }
}

/// A schema's grammar over one vocabulary, and where the output is in it.
pub struct Grammar {
    nodes: Arc<Nodes>,
    root: NodeId,
    vocab: Arc<Vocab>,
    stacks: Vec<Stack>,
}

/// What a grammar holds the output to.
#[derive(Debug, Clone)]
pub enum Spec {
    /// A value of a JSON schema (the subset the module says).
    Schema(Json),
    /// A tool call: `{"<name_key>": "<a tool's name>", "<args_key>": <that tool's arguments>}`, tools by name and
    /// parameters schema (`null`: any object).
    Tools {
        tools: Vec<(String, Json)>,
        name_key: String,
        args_key: String,
    },
}

impl Grammar {
    /// A grammar of `spec` over `vocab`, at the start of the value.
    ///
    /// # Errors
    ///
    /// A schema it cannot hold: an object of more than 64 required properties.
    pub fn new(spec: &Spec, vocab: Arc<Vocab>) -> Result<Grammar, String> {
        let mut nodes = Nodes::new();
        let root = match spec {
            Spec::Schema(schema) => nodes.compile(schema, 0),
            Spec::Tools {
                tools,
                name_key,
                args_key,
            } => nodes.tool(tools, name_key, args_key),
        };
        if let Some(why) = nodes.refused.take() {
            return Err(format!("the schema cannot be held: {why}"));
        }
        Ok(Grammar {
            stacks: matcher::start(root),
            nodes: Arc::new(nodes),
            root,
            vocab,
        })
    }

    /// Back to the start of the value.
    pub fn reset(&mut self) {
        self.stacks = matcher::start(self.root);
    }

    /// Whether the value is complete (only whitespace may follow).
    pub fn done(&self) -> bool {
        matcher::can_end(&self.nodes, &self.stacks)
    }

    /// Whether `bytes` can come next; the state is not changed.
    pub fn allows_bytes(&self, bytes: &[u8]) -> bool {
        self.after(bytes).is_some()
    }

    fn after(&self, bytes: &[u8]) -> Option<Vec<Stack>> {
        let mut stacks = self.stacks.clone();
        for &b in bytes {
            stacks = matcher::step(&self.nodes, &stacks, b);
            if stacks.is_empty() {
                return None;
            }
        }
        Some(stacks)
    }

    /// Takes token `id` as the next output: false, with the state unchanged, when the grammar does not allow it.
    pub fn accept(&mut self, id: u32) -> bool {
        let Some(Some(bytes)) = self.vocab.bytes.get(id as usize) else {
            return false;
        };
        let bytes = bytes.clone();
        self.accept_bytes(&bytes)
    }

    /// Takes `bytes` as the next output: false, with the state unchanged, when the grammar does not allow them.
    pub fn accept_bytes(&mut self, bytes: &[u8]) -> bool {
        match self.after(bytes) {
            Some(stacks) => {
                self.stacks = stacks;
                true
            }
            None => false,
        }
    }

    /// Which token ids may come next, by id; `None` when none may (the alternatives that could go on were past the
    /// matcher's limit of stacks and dropped), so a mask is not left with every token at minus infinity.
    pub fn allowed_or_none(&self) -> Option<Vec<bool>> {
        let allowed = self.allowed();
        allowed.contains(&true).then_some(allowed)
    }

    /// Which token ids may come next, by id.
    pub fn allowed(&self) -> Vec<bool> {
        let mut allowed = vec![false; self.vocab.size];
        let trie = if matcher::in_free_string(&self.stacks) {
            for &id in &self.vocab.plain {
                allowed[id as usize] = true;
            }
            &self.vocab.not_plain
        } else {
            &self.vocab.all
        };
        // the nodes reached and where the output is at each; a list, since a token may be long
        let mut waiting = vec![(0, self.stacks.clone())];
        while let Some((node, stacks)) = waiting.pop() {
            for &(b, child) in trie.edges(node) {
                let next = matcher::step(&self.nodes, &stacks, b);
                if next.is_empty() {
                    continue;
                }
                for &id in trie.tokens(child) {
                    allowed[id as usize] = true;
                }
                if !trie.edges(child).is_empty() {
                    waiting.push((child, next));
                }
            }
        }
        allowed
    }

    /// `logits` (a step's, one per token id; ids past the vocabulary are refused) with every token the grammar does
    /// not allow set to minus infinity; left as they are when it allows none ([`Grammar::allowed_or_none`]), and the
    /// token then sampled is refused by [`Grammar::accept`], so the output goes on unconstrained.
    pub fn mask(&self, logits: &mut [f32]) {
        let Some(allowed) = self.allowed_or_none() else { return };
        for (i, logit) in logits.iter_mut().enumerate() {
            if !allowed.get(i).copied().unwrap_or(false) {
                *logit = f32::NEG_INFINITY;
            }
        }
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
