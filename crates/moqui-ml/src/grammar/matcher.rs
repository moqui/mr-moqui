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

//! The matcher: a pushdown automaton over bytes for the compiled schema. A state is a set of stacks (an alternative of
//! `anyOf` or a list of types is a stack of its own until a byte rules it out); a byte that no stack accepts is
//! refused. Numbers and literals end at the first byte that cannot continue them, which their parent then reads.

use super::schema::{Lits, Node, NodeId, Nodes};

/// Whitespace between a value's parts, at most this many bytes in a row (a model that loops on spaces is held; a
/// pretty-printed object's newline and indent fit).
const WS_MAX: u8 = 12;

/// A number's characters, at most.
const NUM_MAX: u8 = 24;

/// Stacks kept at once (alternatives that a byte has not yet told apart).
const MAX_STACKS: usize = 64;

/// The node of `false`, `null` and `true`, for a value of no schema ([`Nodes::new`] adds it first).
pub(crate) const LITERALS: NodeId = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Node(NodeId),
    Any(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum At {
    Open,
    AfterKey,
    AfterValue,
    AfterComma,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StrAt {
    Normal,
    Escape,
    Hex(u8),
    /// Inside a UTF-8 character, this many continuation bytes to come.
    Utf8(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NumAt {
    Start,
    Minus,
    Zero,
    Int,
    Dot,
    Frac,
    E,
    ESign,
    Exp,
}

impl NumAt {
    fn is_final(self) -> bool {
        matches!(self, NumAt::Zero | NumAt::Int | NumAt::Frac | NumAt::Exp)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Frame {
    /// A value to come (whitespace first is allowed).
    Value(Target),
    Obj {
        node: NodeId,
        used: u64,
        cur: u16,
        at: At,
    },
    AnyObj {
        depth: u8,
        at: At,
    },
    Arr {
        node: NodeId,
        count: u32,
        at: At,
    },
    AnyArr {
        depth: u8,
        at: At,
    },
    Str(StrAt),
    Num {
        at: NumAt,
        integer: bool,
        len: u8,
    },
    /// One of a node's literals (`key`: the keys of the object below it), `[lo, hi)` those matching so far.
    Lit {
        node: NodeId,
        key: bool,
        lo: u32,
        hi: u32,
        pos: u32,
    },
    Tool {
        node: NodeId,
        at: u8,
        chosen: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stack {
    frames: Vec<Frame>,
    /// Whitespace bytes in a row so far.
    ws: u8,
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\n' | b'\t' | b'\r')
}

impl Nodes {
    /// Nodes with [`LITERALS`] first.
    pub(crate) fn new() -> Nodes {
        let mut nodes = Nodes::default();
        let lits = ["false", "null", "true"].iter().map(|t| t.as_bytes().into()).collect();
        nodes.list.push(Node::Lit(Lits(lits)));
        nodes
    }

    fn lits_of(&self, node: NodeId, key: bool) -> &[Box<[u8]>] {
        match (self.get(node), key) {
            (Node::Lit(lits), false) => &lits.0,
            (Node::Object { keys, .. }, true) => &keys.0,
            _ => &[],
        }
    }
}

/// The stacks a value of `root` starts as.
pub(crate) fn start(root: NodeId) -> Vec<Stack> {
    vec![Stack {
        frames: vec![Frame::Value(Target::Node(root))],
        ws: 0,
    }]
}

/// The stacks after byte `b` (empty: refused).
pub(crate) fn step(nodes: &Nodes, stacks: &[Stack], b: u8) -> Vec<Stack> {
    let mut out = Vec::new();
    for stack in stacks {
        feed(nodes, stack.clone(), b, &mut out);
    }
    if out.len() > 1 {
        out.dedup();
        out.truncate(MAX_STACKS);
    }
    out
}

/// Whether a stack may end here: its value is complete (a number or literal at the top level ends here too).
pub(crate) fn can_end(nodes: &Nodes, stacks: &[Stack]) -> bool {
    stacks.iter().any(|s| match s.frames.as_slice() {
        [] => true,
        [Frame::Num { at, .. }] => at.is_final(),
        [Frame::Lit { node, key, lo, pos, .. }] => nodes
            .lits_of(*node, *key)
            .get(*lo as usize)
            .is_some_and(|l| l.len() == *pos as usize),
        _ => false,
    })
}

/// Whether every stack is inside a string of any text (where any byte but a quote, a backslash or a control byte
/// keeps it there).
pub(crate) fn in_free_string(stacks: &[Stack]) -> bool {
    !stacks.is_empty()
        && stacks
            .iter()
            .all(|s| matches!(s.frames.last(), Some(Frame::Str(StrAt::Normal))))
}

/// Whitespace in a structural place: taken while fewer than [`WS_MAX`] in a row.
fn take_ws(mut st: Stack, out: &mut Vec<Stack>) {
    if st.ws < WS_MAX {
        st.ws += 1;
        out.push(st);
    }
}

fn top(st: &mut Stack) -> &mut Frame {
    st.frames
        .last_mut()
        .expect("a frame is on the stack (checked by the caller)")
}

/// Starts a value of `target` with byte `b` (not whitespace) on top of `st` in place of its `Value` frame. Answers
/// whether `b` must still be read by the new top (a number or a literal reads its first byte itself).
fn begin(nodes: &Nodes, mut st: Stack, target: Target, b: u8, out: &mut Vec<Stack>) {
    let frame = match target {
        Target::Any(depth) => match b {
            b'{' if depth > 0 => Some(Frame::AnyObj {
                depth: depth - 1,
                at: At::Open,
            }),
            b'[' if depth > 0 => Some(Frame::AnyArr {
                depth: depth - 1,
                at: At::Open,
            }),
            b'"' => Some(Frame::Str(StrAt::Normal)),
            b'-' | b'0'..=b'9' => {
                *top(&mut st) = Frame::Num {
                    at: NumAt::Start,
                    integer: false,
                    len: 0,
                };
                return feed(nodes, st, b, out);
            }
            b't' | b'f' | b'n' => {
                *top(&mut st) = lit_frame(nodes, LITERALS, false);
                return feed(nodes, st, b, out);
            }
            _ => None,
        },
        Target::Node(id) => match nodes.get(id) {
            Node::Any(depth) => return begin(nodes, st, Target::Any(*depth), b, out),
            Node::AnyObject(depth) => (b == b'{').then_some(Frame::AnyObj {
                depth: *depth,
                at: At::Open,
            }),
            Node::Object { .. } => (b == b'{').then_some(Frame::Obj {
                node: id,
                used: 0,
                cur: 0,
                at: At::Open,
            }),
            Node::Array { .. } => (b == b'[').then_some(Frame::Arr {
                node: id,
                count: 0,
                at: At::Open,
            }),
            Node::Str => (b == b'"').then_some(Frame::Str(StrAt::Normal)),
            Node::Num { integer } => {
                *top(&mut st) = Frame::Num {
                    at: NumAt::Start,
                    integer: *integer,
                    len: 0,
                };
                return feed(nodes, st, b, out);
            }
            Node::Lit(_) => {
                *top(&mut st) = lit_frame(nodes, id, false);
                return feed(nodes, st, b, out);
            }
            Node::Choice(alternatives) => {
                for alt in alternatives {
                    let mut branch = st.clone();
                    *top(&mut branch) = Frame::Value(Target::Node(*alt));
                    feed(nodes, branch, b, out);
                }
                return;
            }
            Node::Tool { .. } => (b == b'{').then_some(Frame::Tool {
                node: id,
                at: 1,
                chosen: 0,
            }),
        },
    };
    if let Some(frame) = frame {
        *top(&mut st) = frame;
        out.push(st);
    }
}

fn lit_frame(nodes: &Nodes, node: NodeId, key: bool) -> Frame {
    Frame::Lit {
        node,
        key,
        lo: 0,
        hi: nodes.lits_of(node, key).len() as u32,
        pos: 0,
    }
}

/// The property of the `i`th key of object `node`.
fn key_prop(nodes: &Nodes, node: NodeId, i: usize) -> usize {
    match nodes.get(node) {
        Node::Object { key_props, .. } => key_props.get(i).copied().unwrap_or(usize::MAX),
        _ => usize::MAX,
    }
}

fn used_bit(used: u64, prop: usize) -> bool {
    prop < 64 && used & (1 << prop) != 0
}

/// A literal below finished as its `index`th alternative: an object's key or a tool call's part moves its parent on (a
/// literal value does not: its parent is already past it).
fn finished_lit(nodes: &Nodes, st: &mut Stack, index: usize, key: bool) {
    let Some(parent) = st.frames.last_mut() else { return };
    match parent {
        Frame::Obj { node, used, cur, at } if key => {
            let prop = key_prop(nodes, *node, index);
            if prop < 64 {
                *used |= 1 << prop;
            }
            *cur = prop as u16;
            *at = At::AfterKey;
        }
        Frame::Tool { at, chosen, .. } if matches!(*at, 2 | 5 | 8) => {
            if *at == 5 {
                *chosen = index as u32;
            }
            *at += 1;
        }
        _ => {}
    }
}

fn feed(nodes: &Nodes, mut st: Stack, b: u8, out: &mut Vec<Stack>) {
    let ws = is_ws(b);
    if !ws {
        st.ws = 0;
    }
    loop {
        let Some(&frame) = st.frames.last() else {
            // the value is complete: only trailing whitespace
            if ws {
                take_ws(st, out);
            }
            return;
        };
        match frame {
            Frame::Value(target) => {
                if ws {
                    return take_ws(st, out);
                }
                return begin(nodes, st, target, b, out);
            }
            Frame::Str(at) => {
                let next = match at {
                    StrAt::Normal => match b {
                        b'"' => {
                            st.frames.pop();
                            return out.push(st);
                        }
                        b'\\' => StrAt::Escape,
                        0..=0x1f | 0x80..=0xc1 | 0xf5..=0xff => return,
                        0xc2..=0xdf => StrAt::Utf8(1),
                        0xe0..=0xef => StrAt::Utf8(2),
                        0xf0..=0xf4 => StrAt::Utf8(3),
                        _ => StrAt::Normal,
                    },
                    StrAt::Utf8(n) => match b {
                        0x80..=0xbf if n == 1 => StrAt::Normal,
                        0x80..=0xbf => StrAt::Utf8(n - 1),
                        _ => return,
                    },
                    StrAt::Escape => match b {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => StrAt::Normal,
                        b'u' => StrAt::Hex(4),
                        _ => return,
                    },
                    StrAt::Hex(n) => {
                        if !b.is_ascii_hexdigit() {
                            return;
                        }
                        if n == 1 {
                            StrAt::Normal
                        } else {
                            StrAt::Hex(n - 1)
                        }
                    }
                };
                *top(&mut st) = Frame::Str(next);
                return out.push(st);
            }
            Frame::Num { at, integer, len } => {
                let digit = b.is_ascii_digit();
                let next = if len >= NUM_MAX {
                    None
                } else {
                    match (at, b) {
                        (NumAt::Start, b'-') => Some(NumAt::Minus),
                        (NumAt::Start | NumAt::Minus, b'0') => Some(NumAt::Zero),
                        (NumAt::Start | NumAt::Minus, _) if digit => Some(NumAt::Int),
                        (NumAt::Int, _) if digit => Some(NumAt::Int),
                        (NumAt::Zero | NumAt::Int, b'.') if !integer => Some(NumAt::Dot),
                        (NumAt::Dot | NumAt::Frac, _) if digit => Some(NumAt::Frac),
                        (NumAt::Zero | NumAt::Int | NumAt::Frac, b'e' | b'E') if !integer => Some(NumAt::E),
                        (NumAt::E, b'+' | b'-') => Some(NumAt::ESign),
                        (NumAt::E | NumAt::ESign | NumAt::Exp, _) if digit => Some(NumAt::Exp),
                        _ => None,
                    }
                };
                match next {
                    Some(next) => {
                        *top(&mut st) = Frame::Num {
                            at: next,
                            integer,
                            len: len + 1,
                        };
                        return out.push(st);
                    }
                    None if at.is_final() => {
                        // the number ends; its parent reads the byte
                        st.frames.pop();
                        continue;
                    }
                    None => return,
                }
            }
            Frame::Lit { node, key, lo, hi, pos } => {
                let lits = nodes.lits_of(node, key);
                let parent_used = if key {
                    match st.frames.get(st.frames.len().wrapping_sub(2)) {
                        Some(Frame::Obj { used, .. }) => *used,
                        _ => 0,
                    }
                } else {
                    0
                };
                let p = pos as usize;
                let range = &lits[lo as usize..hi as usize];
                let first = range.iter().position(|l| l.get(p) == Some(&b));
                if let Some(first) = first {
                    let count = range[first..].iter().take_while(|l| l.get(p) == Some(&b)).count();
                    let (nlo, nhi) = (lo as usize + first, lo as usize + first + count);
                    let open = !key || (nlo..nhi).any(|i| !used_bit(parent_used, key_prop(nodes, node, i)));
                    if open {
                        *top(&mut st) = Frame::Lit {
                            node,
                            key,
                            lo: nlo as u32,
                            hi: nhi as u32,
                            pos: pos + 1,
                        };
                        return out.push(st);
                    }
                    return;
                }
                let complete = lits.get(lo as usize).is_some_and(|l| l.len() == p);
                if complete && !(key && used_bit(parent_used, key_prop(nodes, node, lo as usize))) {
                    st.frames.pop();
                    finished_lit(nodes, &mut st, lo as usize, key);
                    continue;
                }
                return;
            }
            Frame::Obj { node, used, cur, at } => {
                let Node::Object { values, required, .. } = nodes.get(node) else {
                    return;
                };
                if ws {
                    return take_ws(st, out);
                }
                let all_required = required.iter().enumerate().all(|(i, r)| !r || used_bit(used, i));
                let some_unused = (0..values.len()).any(|i| !used_bit(used, i));
                match (at, b) {
                    (At::Open | At::AfterComma, b'"') if some_unused => {
                        st.frames.push(lit_frame(nodes, node, true));
                        continue;
                    }
                    (At::Open, b'}') | (At::AfterValue, b'}') if all_required => {
                        st.frames.pop();
                        return out.push(st);
                    }
                    (At::AfterKey, b':') => {
                        let Some(&value) = values.get(cur as usize) else { return };
                        *top(&mut st) = Frame::Obj {
                            node,
                            used,
                            cur,
                            at: At::AfterValue,
                        };
                        st.frames.push(Frame::Value(Target::Node(value)));
                        return out.push(st);
                    }
                    (At::AfterValue, b',') if some_unused => {
                        *top(&mut st) = Frame::Obj {
                            node,
                            used,
                            cur,
                            at: At::AfterComma,
                        };
                        return out.push(st);
                    }
                    _ => return,
                }
            }
            Frame::AnyObj { depth, at } => {
                if ws {
                    return take_ws(st, out);
                }
                let next = match (at, b) {
                    (At::Open | At::AfterComma, b'"') => {
                        *top(&mut st) = Frame::AnyObj {
                            depth,
                            at: At::AfterKey,
                        };
                        st.frames.push(Frame::Str(StrAt::Normal));
                        return out.push(st);
                    }
                    (At::Open | At::AfterValue, b'}') => {
                        st.frames.pop();
                        return out.push(st);
                    }
                    (At::AfterKey, b':') => {
                        *top(&mut st) = Frame::AnyObj {
                            depth,
                            at: At::AfterValue,
                        };
                        st.frames.push(Frame::Value(Target::Any(depth)));
                        return out.push(st);
                    }
                    (At::AfterValue, b',') => At::AfterComma,
                    _ => return,
                };
                *top(&mut st) = Frame::AnyObj { depth, at: next };
                return out.push(st);
            }
            Frame::Arr { node, count, at } => {
                let Node::Array { items, min, max } = nodes.get(node) else {
                    return;
                };
                if ws {
                    return take_ws(st, out);
                }
                let room = max.is_none_or(|m| count < m);
                match (at, b) {
                    (At::Open | At::AfterValue, b']') if count >= *min => {
                        st.frames.pop();
                        return out.push(st);
                    }
                    (At::AfterValue, b',') if room => {
                        *top(&mut st) = Frame::Arr {
                            node,
                            count,
                            at: At::AfterComma,
                        };
                        return out.push(st);
                    }
                    (At::Open | At::AfterComma, _) if room => {
                        *top(&mut st) = Frame::Arr {
                            node,
                            count: count + 1,
                            at: At::AfterValue,
                        };
                        st.frames.push(Frame::Value(Target::Node(*items)));
                        continue;
                    }
                    _ => return,
                }
            }
            Frame::AnyArr { depth, at } => {
                if ws {
                    return take_ws(st, out);
                }
                match (at, b) {
                    (At::Open | At::AfterValue, b']') => {
                        st.frames.pop();
                        return out.push(st);
                    }
                    (At::AfterValue, b',') => {
                        *top(&mut st) = Frame::AnyArr {
                            depth,
                            at: At::AfterComma,
                        };
                        return out.push(st);
                    }
                    (At::Open | At::AfterComma, _) => {
                        *top(&mut st) = Frame::AnyArr {
                            depth,
                            at: At::AfterValue,
                        };
                        st.frames.push(Frame::Value(Target::Any(depth)));
                        continue;
                    }
                    _ => return,
                }
            }
            Frame::Tool { node, at, chosen } => {
                let Node::Tool {
                    name_key,
                    names,
                    args_key,
                    args,
                } = nodes.get(node)
                else {
                    return;
                };
                if ws {
                    return take_ws(st, out);
                }
                let set = |st: &mut Stack, at: u8| {
                    *top(st) = Frame::Tool { node, at, chosen };
                };
                match (at, b) {
                    (1, _) => {
                        set(&mut st, 2);
                        st.frames.push(lit_frame(nodes, *name_key, false));
                        continue;
                    }
                    (3, b':') => {
                        set(&mut st, 4);
                        return out.push(st);
                    }
                    (4, _) => {
                        set(&mut st, 5);
                        st.frames.push(lit_frame(nodes, *names, false));
                        continue;
                    }
                    (6, b',') => {
                        set(&mut st, 7);
                        return out.push(st);
                    }
                    (7, _) => {
                        set(&mut st, 8);
                        st.frames.push(lit_frame(nodes, *args_key, false));
                        continue;
                    }
                    (9, b':') => {
                        let Some(&value) = args.get(chosen as usize) else {
                            return;
                        };
                        set(&mut st, 10);
                        st.frames.push(Frame::Value(Target::Node(value)));
                        return out.push(st);
                    }
                    (10, b'}') => {
                        st.frames.pop();
                        return out.push(st);
                    }
                    _ => return,
                }
            }
        }
    }
}
