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

//! Parses and checks of untrusted text: a file a dev tool checks before it is saved, a model's proposal, a caller's
//! condition or snippet. oxc's parser recurses once for each level of the deepest chain of a text (brackets, `!`,
//! `x=>`, `a?b:`) with no stack check, so a text nested deep enough overflows the stack it is parsed on and ends the
//! process; a check of such a text goes through [`run`], which refuses a text past its cap, runs a short one where it
//! is, and runs any other on a thread whose stack is sized to the text, at most [`LARGE_AT_ONCE`] large ones at once
//! (one that waits past [`TURN_WAIT`] gives up). A text that parses but is nested deeper than [`MAX_DEPTH`] is an
//! error of the check: the server's own loader and engine parse it again on a worker's stack, inline, after it is
//! saved. What could not be checked is said ([`Bounded::unchecked`]), never taken for a pass.

use std::cell::Cell;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use oxc_ast::ast::{Program, SourceType};
use oxc_parser::{ParseOptions, Parser};

use super::parse::{with_arena, MAX_EXPRESSION, PARSE_STACK};
use crate::context::Error;

/// The longest whole text (a script, a script body, an actions block, a unit of a file) a check reads.
pub const MAX_CHECKED: usize = 256 * 1024;

/// The longest services file a check reads as a whole: each unit of it (an attribute, a body, an actions block) is read
/// up to its own cap.
pub const MAX_FILE: usize = 4 * 1024 * 1024;

/// The longest screen, form or widget template file a check reads as a whole: generating each actions block of one
/// costs more than a service's, and a screen this long is not written by hand.
pub const MAX_SCREEN_FILE: usize = 1024 * 1024;

/// How long the checks of one file may take in all (generating and parsing its actions blocks); what is left past it
/// is a warning that it was not checked.
pub const FILE_BUDGET: Duration = Duration::from_secs(10);

/// The longest attribute or expression a check reads, as a template's expression (SEC-SCR-82).
pub const MAX_ATTRIBUTE: usize = MAX_EXPRESSION;

/// The deepest a checked text may nest, as the depth of its syntax tree (its ESTree JSON's objects and arrays): the
/// loader, a reload and the engine parse it again inline, on a service worker's stack (2 MiB) or a main thread's (1 MiB
/// on Windows). oxc takes up to about 890 bytes of an optimized build's stack a level (`(class extends(`, `()=>`), so
/// 1,000 levels need under 0.9 MiB.
pub const MAX_DEPTH: usize = 1000;

/// The stack reserved for each byte of a text past [`PARSE_STACK`]: oxc recurses once a level of its deepest chain,
/// about 670 bytes a level as this workspace builds it (oxc at opt-level 3 in every profile, `.cargo/config.toml`;
/// an unoptimized oxc would need several times more), so a text of only `(`, `!` or `x=>` cannot reach the end of it.
/// The stack is reserved, not used: only the pages a parse touches are taken.
const STACK_PER_BYTE: usize = 2 * 1024;

/// A text this short is checked on the caller's thread: its deepest chain needs less stack than any thread has.
const INLINE: usize = 512;

/// A text longer than this is a large check: it may touch hundreds of megabytes of its stack.
const LARGE: usize = MAX_EXPRESSION;

/// How many large checks run at once; others wait for one to end.
pub const LARGE_AT_ONCE: usize = 2;

/// How long a large check waits for its turn before it gives up (busy: a warning that it was not checked).
#[cfg(not(test))]
pub const TURN_WAIT: Duration = Duration::from_secs(5);
#[cfg(test)]
pub const TURN_WAIT: Duration = Duration::from_millis(300);

/// What a bounded check came to: its result, or why it was not checked.
#[derive(Clone, Debug, PartialEq)]
pub enum Bounded<T> {
    Done(T),
    /// The text is longer than the check reads.
    TooLarge {
        len: usize,
        cap: usize,
    },
    /// The check's thread did not start or stopped, or it waited past [`TURN_WAIT`] for its turn.
    NotRun(String),
}

impl<T> Bounded<T> {
    /// The result, when the check ran.
    pub fn done(self) -> Option<T> {
        match self {
            Self::Done(value) => Some(value),
            _ => None,
        }
    }

    /// Why the text was not checked, as a warning says it; none when it was.
    pub fn unchecked(&self) -> Option<String> {
        match self {
            Self::Done(_) => None,
            Self::TooLarge { len, cap } => Some(format!("not checked: {len} bytes, over the {cap} a check reads")),
            Self::NotRun(why) => Some(format!("could not check: {why}")),
        }
    }

    /// The result, or an error saying why there is none: for a caller that refuses what it could not check.
    ///
    /// # Errors
    ///
    /// The text was not checked.
    pub fn into_result(self) -> Result<T, Error> {
        match self {
            Self::Done(value) => Ok(value),
            other => Err(Error::new(other.unchecked().unwrap_or_default())),
        }
    }
}

thread_local! {
    /// The stack of this thread when [`run`] started it, else 0: a check inside a check runs where it is when that is
    /// enough.
    static BOUNDED_STACK: Cell<usize> = const { Cell::new(0) };
    /// Whether this thread runs a check that holds a large check's turn: a large check inside it takes none of its own,
    /// so none waits while holding one.
    static HOLDS_TURN: Cell<bool> = const { Cell::new(false) };
}

/// The stack a check of `len` bytes runs on.
fn stack_for(len: usize) -> usize {
    PARSE_STACK.max(len.saturating_mul(STACK_PER_BYTE))
}

/// Run `body`, a check of untrusted text `len` bytes long: refused past `cap`; where it is when the text is short, or
/// when this thread is already a check's with stack enough (and, for a large one, holds a turn); else on a thread of
/// its own with a stack sized to the text. A large check takes a turn first, and gives up past [`TURN_WAIT`].
pub fn run<R: Send>(len: usize, cap: usize, body: impl FnOnce() -> R + Send) -> Bounded<R> {
    if len > cap {
        return Bounded::TooLarge { len, cap };
    }
    if len <= INLINE {
        return Bounded::Done(body());
    }
    let stack = stack_for(len);
    let current = BOUNDED_STACK.with(Cell::get);
    let holds = HOLDS_TURN.with(Cell::get);
    let turn = if len > LARGE && !holds {
        match Turn::take_within(TURN_WAIT) {
            Some(turn) => Some(turn),
            None => return Bounded::NotRun(format!("busy: {LARGE_AT_ONCE} large checks are running")),
        }
    } else {
        None
    };
    let holding = holds || turn.is_some();
    if current >= stack {
        let _held = Held::set(holding);
        return Bounded::Done(body());
    }
    let out = std::thread::scope(|scope| {
        let spawned = std::thread::Builder::new()
            .name("moqui-untrusted".to_string())
            .stack_size(stack)
            .spawn_scoped(scope, move || {
                BOUNDED_STACK.with(|own| own.set(stack));
                HOLDS_TURN.with(|own| own.set(holding));
                body()
            });
        match spawned {
            Ok(thread) => match thread.join() {
                Ok(out) => Bounded::Done(out),
                Err(_) => Bounded::NotRun("its check stopped".to_string()),
            },
            Err(err) => Bounded::NotRun(format!("its thread did not start: {err}")),
        }
    });
    drop(turn);
    out
}

/// This thread's [`HOLDS_TURN`] for an inline check, put back as it was when the check ends, a panic too.
struct Held(bool);

impl Held {
    fn set(holding: bool) -> Self {
        Self(HOLDS_TURN.with(|own| own.replace(holding)))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        HOLDS_TURN.with(|own| own.set(self.0));
    }
}

/// The large checks running now.
static LARGE_RUNNING: Mutex<usize> = Mutex::new(0);
static LARGE_ENDED: Condvar = Condvar::new();

/// A large check's turn, given back when it is dropped (a check that panicked too).
struct Turn;

impl Turn {
    /// A turn, waiting at most `wait` for one; none when none came.
    fn take_within(wait: Duration) -> Option<Self> {
        let until = Instant::now() + wait;
        let mut running = LARGE_RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        while *running >= LARGE_AT_ONCE {
            let left = until.checked_duration_since(Instant::now())?;
            running = LARGE_ENDED
                .wait_timeout(running, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        *running += 1;
        Some(Self)
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut running = LARGE_RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *running = running.saturating_sub(1);
        LARGE_ENDED.notify_one();
    }
}

/// The depth of a parsed program's syntax tree: the deepest nesting of its ESTree JSON's objects and arrays, read
/// without parsing the JSON. Serialized on the check's own stack, which is sized for the text.
fn tree_depth(program: &Program<'_>) -> usize {
    let json = program.to_estree_json(false, false);
    let (mut depth, mut deepest, mut in_string, mut escaped) = (0usize, 0usize, false, false);
    for byte in json.bytes() {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

/// Whether a text of `len` bytes may nest past [`MAX_DEPTH`]: each byte adds at most two levels of the tree.
fn may_be_too_deep(len: usize) -> bool {
    len.saturating_mul(2).saturating_add(16) > MAX_DEPTH
}

/// The error of a program nested past [`MAX_DEPTH`], if it is.
fn depth_error(program: &Program<'_>) -> Option<String> {
    let depth = tree_depth(program);
    (depth > MAX_DEPTH).then(|| {
        format!(
            "it is nested {depth} deep, deeper than the {MAX_DEPTH} the server parses safely; split it into functions"
        )
    })
}

/// The depth error of a script or expression text that parses, read as a program (an expression parenthesized first).
fn text_depth_error(text: &str) -> Option<String> {
    if !may_be_too_deep(text.len()) {
        return None;
    }
    let options = ParseOptions {
        allow_return_outside_function: true,
        ..ParseOptions::default()
    };
    let wrapped = format!("({text}\n)");
    for source in [wrapped.as_str(), text] {
        let found = with_arena(|allocator| {
            let parsed = Parser::new(allocator, source, SourceType::unambiguous())
                .with_options(options)
                .parse();
            (!parsed.fatal_error && !parsed.diagnostics.has_errors()).then(|| depth_error(&parsed.program))
        });
        if let Some(error) = found {
            return error;
        }
    }
    None
}

/// How a JavaScript file is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsFile {
    /// A spec, as the test harness parses it (a script, default options; its condition lines ended first).
    Spec,
    /// A script as `file_function` runs it (a top-level `return` allowed), or a browser module when it imports or
    /// exports.
    Script,
}

/// The first syntax error of a JavaScript file's text, with the byte offset it is at, or that it nests past
/// [`MAX_DEPTH`]; `Done(None)` when it parses.
pub fn syntax_error(source: &str, kind: JsFile) -> Bounded<Option<(usize, String)>> {
    run(source.len(), MAX_CHECKED, || {
        with_arena(|allocator| {
            let (source_type, options) = match kind {
                JsFile::Spec => (SourceType::script(), ParseOptions::default()),
                JsFile::Script => (
                    SourceType::unambiguous(),
                    ParseOptions {
                        allow_return_outside_function: true,
                        ..ParseOptions::default()
                    },
                ),
            };
            let parsed = Parser::new(allocator, source, source_type)
                .with_options(options)
                .parse();
            let first = parsed.diagnostics.errors().next().map(|error| {
                (
                    error.labels.first().map_or(0, |label| label.offset() as usize),
                    error.message.to_string(),
                )
            });
            first
                .or_else(|| {
                    parsed
                        .fatal_error
                        .then(|| (0, "the text is not JavaScript".to_string()))
                })
                .or_else(|| {
                    may_be_too_deep(source.len())
                        .then(|| depth_error(&parsed.program))
                        .flatten()
                        .map(|why| (0, why))
                })
        })
    })
}

/// The error of [`super::parse_js`] over an untrusted expression or script body, read up to `cap`
/// ([`MAX_ATTRIBUTE`] for an attribute, [`MAX_CHECKED`] for a body), or that it nests past [`MAX_DEPTH`];
/// `Done(None)` when it parses.
pub fn js_error(expr: &str, cap: usize) -> Bounded<Option<Error>> {
    run(expr.len(), cap, || {
        super::parse_js(expr)
            .err()
            .or_else(|| text_depth_error(expr).map(|why| Error::new(format!("expression {why}"))))
    })
}

/// [`super::check_actions`] over untrusted XML actions: the script they generate, parsed, and not nested past
/// [`MAX_DEPTH`]. The script is generated on the caller's thread (the generator walks the XML in an engine of its own,
/// kept for each thread, and guards its own stack); only its parse, which recurses as deep as the text nests, runs
/// bounded, on a stack sized to the XML it came from.
pub fn check_actions(xml: &str) -> Bounded<Result<(), Error>> {
    if xml.len() > MAX_CHECKED {
        return Bounded::TooLarge {
            len: xml.len(),
            cap: MAX_CHECKED,
        };
    }
    if xml.trim().is_empty() {
        return Bounded::Done(Ok(()));
    }
    let script = match super::actions::generated_text(xml) {
        Ok(script) => script,
        Err(err) => return Bounded::Done(Err(err)),
    };
    run(xml.len(), MAX_CHECKED, || {
        super::parse::check_program(&script)?;
        match text_depth_error(&script) {
            Some(why) => Err(Error::new(format!("the generated script: {why}"))),
            None => Ok(()),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests that take turns run one at a time, so one's turns do not make another's wait.
    static TURNS: Mutex<()> = Mutex::new(());

    fn turns() -> std::sync::MutexGuard<'static, ()> {
        TURNS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Run `body` on a thread with a small stack, as a worker with less than the main thread's.
    fn small_stack<R: Send + 'static>(body: impl FnOnce() -> R + Send + 'static) -> R {
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(body)
            .unwrap()
            .join()
            .expect("checked in a 256 KiB stack")
    }

    /// A file's first syntax error names its place; a spec is read as the harness reads it (no top-level return), a
    /// script as file_function runs it.
    #[test]
    fn a_syntax_error_names_its_place() {
        let script = "spec({})\nfeature(\"a\", { expect() { 1 == 1 } })\nreturn 1\n";
        assert_eq!(syntax_error(script, JsFile::Script), Bounded::Done(None));
        let returned = syntax_error(script, JsFile::Spec).done().flatten();
        assert!(returned.is_some_and(|(offset, _)| offset >= script.find("return").unwrap()));
        let imports = "import x from \"y\"\nfeature(\"a\", {})\n";
        assert!(
            syntax_error(imports, JsFile::Spec).done().flatten().is_some(),
            "a spec is no module"
        );
        assert_eq!(
            syntax_error(imports, JsFile::Script),
            Bounded::Done(None),
            "a browser module"
        );
        let text = "feature(\"a\", {\n    expect() { 1 == 1 },\n    checkData(`<x/>`)\n})\n";
        let (offset, message) = syntax_error(text, JsFile::Spec)
            .done()
            .flatten()
            .expect("a syntax error");
        assert!(offset >= text.find("checkData").unwrap(), "{offset}: {message}");
        assert!(!message.is_empty());
    }

    /// Untrusted text nested as deep as its length allows is checked without overflowing a stack, from a caller with a
    /// small one: each chain oxc recurses through, up to the cap; past it the text is not checked, and says so.
    #[test]
    fn untrusted_text_nested_deep_does_not_overflow() {
        let _turns = turns();
        for chain in ["(", "[", "{", "!", "-", "x=>", "a=", "a?b:", "`${"] {
            let deep = chain.repeat(MAX_CHECKED / chain.len() - 1);
            let checked = small_stack(move || {
                (
                    syntax_error(&deep, JsFile::Script).done().flatten().is_some(),
                    js_error(&deep, MAX_CHECKED).done().flatten().is_some(),
                )
            });
            // unclosed, so both find an error; the point is that they come back
            assert_eq!(checked, (true, true), "{chain}");
        }
        let long = "(".repeat(MAX_CHECKED + 1);
        let unchecked = small_stack(move || syntax_error(&long, JsFile::Script).unchecked());
        assert!(unchecked.is_some_and(|why| why.starts_with("not checked")));
        let attribute = "(".repeat(MAX_ATTRIBUTE + 1);
        assert!(matches!(js_error(&attribute, MAX_ATTRIBUTE), Bounded::TooLarge { .. }));
        assert!(matches!(
            check_actions(&"x".repeat(MAX_CHECKED + 1)),
            Bounded::TooLarge { .. }
        ));
    }

    /// Valid JavaScript nested deeper than the loader parses safely is an error of the check, which reads it on its own
    /// stack (each chain the parser recurses through); nesting as real code does passes.
    #[test]
    fn valid_text_nested_too_deep_is_an_error() {
        let _turns = turns();
        let nested =
            |open: &str, close: &str, levels: usize| format!("{}1{}", open.repeat(levels), close.repeat(levels));
        // Test the depth refusal well beyond the limit on every path. The stack stress test
        // above still drives every chain to the byte cap. Keep a near-cap valid array too.
        let deep_levels = 4 * MAX_DEPTH;
        for deep in [
            nested("(", ")", deep_levels),
            nested("[", "]", 120_000),
            format!("{}1", "!".repeat(deep_levels)),
            format!("{}1", "x=>".repeat(deep_levels)),
            format!("{}0", "a?b:".repeat(deep_levels)),
        ] {
            let found = small_stack(move || {
                let file = syntax_error(&deep, JsFile::Script).done().flatten().map(|(_, why)| why);
                let body = js_error(&deep, MAX_CHECKED).done().flatten().map(|err| err.to_string());
                (file, body)
            });
            assert!(
                found.0.as_deref().is_some_and(|why| why.contains("nested")),
                "{found:?}"
            );
            assert!(
                found.1.as_deref().is_some_and(|why| why.contains("nested")),
                "{found:?}"
            );
        }
        let script = format!("<actions><script>{}</script></actions>", nested("[", "]", deep_levels));
        let checked = small_stack(move || check_actions(&script));
        assert!(
            matches!(&checked, Bounded::Done(Err(err)) if err.to_string().contains("nested")),
            "{checked:?}"
        );
        // as real code nests: fine
        assert_eq!(
            syntax_error(&nested("(", ")", 300), JsFile::Script),
            Bounded::Done(None)
        );
        assert!(matches!(
            check_actions(&format!(
                "<actions><script>{}</script></actions>",
                nested("[", "]", 300)
            )),
            Bounded::Done(Ok(()))
        ));
    }

    /// XML actions with a script body nested deep generate a script that is parsed on a stack sized to them.
    #[test]
    fn deep_actions_are_checked_without_overflow() {
        let _turns = turns();
        let body = "[".repeat(100_000);
        let xml = format!("<actions><script>{body}</script></actions>");
        let checked = small_stack(move || check_actions(&xml));
        assert!(matches!(checked, Bounded::Done(Err(_))), "{checked:?}");
    }

    /// The depth of a program text, as the check measures it.
    fn depth_of(text: &str) -> usize {
        with_arena(|allocator| {
            let parsed = Parser::new(allocator, text, SourceType::unambiguous()).parse();
            assert!(!parsed.diagnostics.has_errors(), "{text:.80}");
            tree_depth(&parsed.program)
        })
    }

    /// `open` repeated `n` times around `inner`, closed by `close` repeated as often.
    fn nested(open: &str, inner: &str, close: &str, n: usize) -> String {
        format!("{}{inner}{}", open.repeat(n), close.repeat(n))
    }

    /// The most times a construct nests and still passes the check: its text's depth at most MAX_DEPTH.
    fn deepest_passing(open: &str, inner: &str, close: &str) -> String {
        let (mut low, mut high) = (1, MAX_DEPTH);
        while low < high {
            let mid = (low + high).div_ceil(2);
            if depth_of(&nested(open, inner, close, mid)) <= MAX_DEPTH {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        nested(open, inner, close, low)
    }

    /// Every construct nested as deep as the check lets through parses inline, as the loader parses it, on a thread of
    /// 1 MiB (a Windows main thread's; a service worker has 2 MiB).
    #[test]
    fn the_deepest_text_that_passes_parses_on_a_small_stack() {
        for (open, inner, close) in [
            ("(class extends(", "Object", "){})"),
            ("()=>", "1", ""),
            ("async()=>", "1", ""),
            ("`${", "1", "}`"),
            ("(", "1", ")"),
            ("a[", "1", "]"),
            ("[", "1", "]"),
            ("!", "1", ""),
        ] {
            let text = deepest_passing(open, inner, close);
            assert_eq!(syntax_error(&text, JsFile::Script), Bounded::Done(None), "{open}");
            let parsed = std::thread::Builder::new()
                .stack_size(1024 * 1024)
                .spawn(move || super::super::parse_js(&text).is_ok())
                .unwrap()
                .join()
                .expect("parsed in 1 MiB");
            assert!(parsed, "{open}");
        }
    }

    /// A text one level under MAX_DEPTH passes, one level over it is an error.
    #[test]
    fn the_depth_limit_is_exact() {
        let at = |levels: usize| {
            let base = depth_of(&nested("(", "1", ")", 1)) - 1;
            nested("(", "1", ")", levels - base)
        };
        let under = at(MAX_DEPTH - 1);
        let over = at(MAX_DEPTH + 1);
        assert_eq!(depth_of(&under), MAX_DEPTH - 1);
        assert_eq!(depth_of(&over), MAX_DEPTH + 1);
        assert_eq!(syntax_error(&under, JsFile::Script), Bounded::Done(None));
        assert!(syntax_error(&over, JsFile::Script)
            .done()
            .flatten()
            .is_some_and(|(_, why)| why.contains("nested")));
    }

    /// A check that panics inline puts back whether its thread holds a turn.
    #[test]
    fn an_inline_check_that_panics_puts_its_turn_flag_back() {
        let _ = std::panic::catch_unwind(|| {
            let _held = Held::set(true);
            panic!("a check that fails");
        });
        assert!(!HOLDS_TURN.with(Cell::get));
    }

    /// A short text is checked on the caller's own thread.
    #[test]
    fn a_short_text_is_checked_where_it_is() {
        let caller = std::thread::current().id();
        assert_eq!(
            run(INLINE, MAX_CHECKED, || std::thread::current().id()),
            Bounded::Done(caller)
        );
        assert_ne!(
            run(INLINE + 1, MAX_CHECKED, || std::thread::current().id()),
            Bounded::Done(caller)
        );
    }

    /// At most LARGE_AT_ONCE large checks run at once; a large check inside one that holds a turn runs where it is.
    #[test]
    fn large_checks_take_turns() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let _turns = turns();
        let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let threads: Vec<_> = (0..6)
            .map(|_| {
                let (now, most) = (now.clone(), most.clone());
                std::thread::spawn(move || {
                    run(LARGE + 1, MAX_CHECKED, || {
                        let running = now.fetch_add(1, Ordering::SeqCst) + 1;
                        most.fetch_max(running, Ordering::SeqCst);
                        // a check inside: no turn of its own, so no wait
                        let outer = std::thread::current().id();
                        assert_eq!(
                            run(LARGE + 1, MAX_CHECKED, || std::thread::current().id()),
                            Bounded::Done(outer)
                        );
                        std::thread::sleep(Duration::from_millis(20));
                        now.fetch_sub(1, Ordering::SeqCst);
                    })
                })
            })
            .collect();
        for thread in threads {
            // with 6 threads and 2 turns of 20 ms each, none waits past TURN_WAIT
            assert_eq!(thread.join().unwrap(), Bounded::Done(()));
        }
        assert!(most.load(Ordering::SeqCst) <= LARGE_AT_ONCE, "{most:?}");
    }

    /// A large check that finds every turn taken gives up past TURN_WAIT and says it is busy, rather than wait.
    #[test]
    fn a_waiting_check_gives_up() {
        let _turns = turns();
        let held: Vec<Turn> = (0..LARGE_AT_ONCE)
            .map(|_| Turn::take_within(Duration::from_secs(10)).expect("a turn"))
            .collect();
        let started = Instant::now();
        let waited = run(LARGE + 1, MAX_CHECKED, || 1);
        assert!(waited.unchecked().is_some_and(|why| why.contains("busy")), "{waited:?}");
        assert!(started.elapsed() < TURN_WAIT * 4, "{:?}", started.elapsed());
        drop(held);
        assert_eq!(run(LARGE + 1, MAX_CHECKED, || 1), Bounded::Done(1));
    }

    /// A check that panics is not run, and gives its turn back.
    #[test]
    fn a_check_that_panics_gives_its_turn_back() {
        let _turns = turns();
        let panicked = run(LARGE + 1, MAX_CHECKED, || -> usize { panic!("a check that fails") });
        assert!(matches!(panicked, Bounded::NotRun(_)), "{panicked:?}");
        let held: Vec<Option<Turn>> = (0..LARGE_AT_ONCE)
            .map(|_| Turn::take_within(Duration::from_secs(10)))
            .collect();
        assert!(held.iter().all(Option::is_some), "a turn was kept");
    }
}
