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
//! is, and runs any other on a thread whose stack is sized to the text, at most [`LARGE_AT_ONCE`] large ones at once.
//! What could not be checked is said ([`Bounded::unchecked`]), never taken for a pass.

use std::cell::Cell;
use std::sync::{Condvar, Mutex};

use oxc_ast::ast::SourceType;
use oxc_parser::{ParseOptions, Parser};

use super::parse::{with_arena, MAX_EXPRESSION, PARSE_STACK};
use crate::context::Error;

/// The longest whole text (a file, a script body, an actions block) a check reads.
pub const MAX_CHECKED: usize = 256 * 1024;

/// The longest attribute or expression a check reads, as a template's expression (SEC-SCR-82).
pub const MAX_ATTRIBUTE: usize = MAX_EXPRESSION;

/// The stack reserved for each byte of a text past [`PARSE_STACK`]: about a kilobyte a level of its deepest chain in a
/// debug build and less in a release one, so a text of only `(`, `!` or `x=>` cannot reach the end of it. The stack is
/// reserved, not used: only the pages a parse touches are taken.
const STACK_PER_BYTE: usize = 2 * 1024;

/// A text this short is checked on the caller's thread: its deepest chain needs less stack than any thread has.
const INLINE: usize = 512;

/// A text longer than this is a large check: it may touch hundreds of megabytes of its stack.
const LARGE: usize = MAX_EXPRESSION;

/// How many large checks run at once; others wait for one to end.
pub const LARGE_AT_ONCE: usize = 2;

/// What a bounded check came to: its result, or why it was not checked.
#[derive(Clone, Debug, PartialEq)]
pub enum Bounded<T> {
    Done(T),
    /// The text is longer than the check reads.
    TooLarge {
        len: usize,
        cap: usize,
    },
    /// The check's thread did not start, or stopped.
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
        match self.unchecked() {
            Some(why) => Err(Error::new(why)),
            None => Ok(self.done().expect("a check that ran")),
        }
    }
}

thread_local! {
    /// The stack of this thread when [`run`] started it, else 0: a check inside a check runs where it is when that is
    /// enough, and never waits for a large check's turn while holding one.
    static BOUNDED_STACK: Cell<usize> = const { Cell::new(0) };
}

/// The stack a check of `len` bytes runs on.
fn stack_for(len: usize) -> usize {
    PARSE_STACK.max(len.saturating_mul(STACK_PER_BYTE))
}

/// Run `body`, a check of untrusted text `len` bytes long: refused past `cap`, where it is when the text is short or
/// this thread is already a check's with stack enough, else on a thread of its own with a stack sized to the text.
pub fn run<R: Send>(len: usize, cap: usize, body: impl FnOnce() -> R + Send) -> Bounded<R> {
    if len > cap {
        return Bounded::TooLarge { len, cap };
    }
    let stack = stack_for(len);
    let current = BOUNDED_STACK.with(Cell::get);
    if len <= INLINE || current >= stack {
        return Bounded::Done(body());
    }
    let _turn = (current == 0 && len > LARGE).then(Turn::take);
    std::thread::scope(|scope| {
        let spawned = std::thread::Builder::new()
            .name("moqui-untrusted".to_string())
            .stack_size(stack)
            .spawn_scoped(scope, move || {
                BOUNDED_STACK.with(|own| own.set(stack));
                body()
            });
        match spawned {
            Ok(thread) => match thread.join() {
                Ok(out) => Bounded::Done(out),
                Err(_) => Bounded::NotRun("its check stopped".to_string()),
            },
            Err(err) => Bounded::NotRun(format!("its thread did not start: {err}")),
        }
    })
}

/// The large checks running now.
static LARGE_RUNNING: Mutex<usize> = Mutex::new(0);
static LARGE_ENDED: Condvar = Condvar::new();

/// A large check's turn, given back when it is dropped.
struct Turn;

impl Turn {
    fn take() -> Self {
        let mut running = LARGE_RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        while *running >= LARGE_AT_ONCE {
            running = LARGE_ENDED
                .wait(running)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        *running += 1;
        Self
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut running = LARGE_RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *running = running.saturating_sub(1);
        LARGE_ENDED.notify_one();
    }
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

/// The first syntax error of a JavaScript file's text, with the byte offset it is at; `Done(None)` when it parses.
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
            first.or_else(|| {
                parsed
                    .fatal_error
                    .then(|| (0, "the text is not JavaScript".to_string()))
            })
        })
    })
}

/// The error of [`super::parse_js`] over an untrusted expression or script body, read up to `cap`
/// ([`MAX_ATTRIBUTE`] for an attribute, [`MAX_CHECKED`] for a body); `Done(None)` when it parses.
pub fn js_error(expr: &str, cap: usize) -> Bounded<Option<Error>> {
    run(expr.len(), cap, || super::parse_js(expr).err())
}

/// [`super::check_actions`] over untrusted XML actions: the script they generate, parsed.
pub fn check_actions(xml: &str) -> Bounded<Result<(), Error>> {
    run(xml.len(), MAX_CHECKED, || super::check_actions(xml))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let half = MAX_CHECKED / 2 - 1;
        let closed = format!("{}1{}", "(".repeat(half), ")".repeat(half));
        assert_eq!(
            small_stack(move || syntax_error(&closed, JsFile::Script)),
            Bounded::Done(None)
        );
        let long = "(".repeat(MAX_CHECKED + 1);
        let unchecked = small_stack(move || syntax_error(&long, JsFile::Script).unchecked());
        assert!(unchecked.is_some_and(|why| why.starts_with("not checked")));
        let attribute = "(".repeat(MAX_ATTRIBUTE + 1);
        assert!(matches!(js_error(&attribute, MAX_ATTRIBUTE), Bounded::TooLarge { .. }));
    }

    /// XML actions with a script body nested deep generate a script that is parsed on a stack sized to them.
    #[test]
    fn deep_actions_are_checked_without_overflow() {
        let body = "[".repeat(100_000);
        let xml = format!("<actions><script>{body}</script></actions>");
        let checked = small_stack(move || check_actions(&xml));
        assert!(matches!(checked, Bounded::Done(Err(_))), "{checked:?}");
    }

    /// At most LARGE_AT_ONCE large checks run at once; a check inside one runs where it is.
    #[test]
    fn large_checks_take_turns() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let threads: Vec<_> = (0..6)
            .map(|_| {
                let (now, most) = (now.clone(), most.clone());
                std::thread::spawn(move || {
                    run(LARGE + 1, MAX_CHECKED, || {
                        let running = now.fetch_add(1, Ordering::SeqCst) + 1;
                        most.fetch_max(running, Ordering::SeqCst);
                        // a check inside: no turn of its own, so no wait
                        assert_eq!(run(LARGE + 1, MAX_CHECKED, || 1), Bounded::Done(1));
                        std::thread::sleep(std::time::Duration::from_millis(30));
                        now.fetch_sub(1, Ordering::SeqCst);
                    })
                })
            })
            .collect();
        for thread in threads {
            assert_eq!(thread.join().unwrap(), Bounded::Done(()));
        }
        assert!(most.load(Ordering::SeqCst) <= LARGE_AT_ONCE, "{most:?}");
    }
}
