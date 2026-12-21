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

//! The engine's own log (`tracing`) as lines on standard error: the server's supervisor keeps the last of them (said
//! with an error when the helper ends) and passes them on to its own log. `RUST_LOG` (which the server passes on) sets
//! the level, `info` by default; a line is `LEVEL target: message key=value ...`, one line, at most 400 bytes.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::Mutex;

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

/// The longest line written (the supervisor keeps 400 bytes of each).
const LINE_MAX: usize = 400;

static RECENT: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

pub(crate) fn tail() -> Vec<String> {
    RECENT
        .lock()
        .map(|lines| lines.iter().cloned().collect())
        .unwrap_or_default()
}

/// Sends the process's `tracing` to standard error at `RUST_LOG`'s level (its first word: `error`, `warn`, `info`,
/// `debug` or `trace`), once.
pub fn init() {
    let level = std::env::var("RUST_LOG").ok().as_deref().map_or(Level::INFO, level_of);
    let _ = tracing::subscriber::set_global_default(Stderr { level });
}

/// The level a `RUST_LOG` value names: its first directive's, `info` when it names none.
fn level_of(text: &str) -> Level {
    let first = text.split(',').next().unwrap_or_default();
    let name = first.rsplit('=').next().unwrap_or_default().trim().to_ascii_lowercase();
    match name.as_str() {
        "error" => Level::ERROR,
        "warn" => Level::WARN,
        "debug" => Level::DEBUG,
        "trace" => Level::TRACE,
        _ => Level::INFO,
    }
}

struct Stderr {
    level: Level,
}

impl Subscriber for Stderr {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() <= self.level
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let metadata = event.metadata();
        let mut line = format!("{} {}: ", metadata.level(), metadata.target());
        event.record(&mut Line(&mut line));
        line.retain(|c| c != '\n' && c != '\r');
        if line.len() > LINE_MAX {
            let mut at = LINE_MAX;
            while !line.is_char_boundary(at) {
                at -= 1;
            }
            line.truncate(at);
        }
        let _ = writeln!(std::io::stderr().lock(), "{line}");
        // Model scripts and dependencies may include caller data. Expose only the
        // helper's operational events through the authenticated management endpoint.
        if metadata.target().starts_with("moqui_ml_helper::") {
            if let Ok(mut lines) = RECENT.lock() {
                if lines.len() == 100 {
                    lines.pop_front();
                }
                lines.push_back(line);
            }
        }
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

/// An event's message and fields onto its line.
struct Line<'a>(&'a mut String);

impl Visit for Line<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.0, "{value:?}");
        } else {
            let _ = write!(self.0, " {}={value:?}", field.name());
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.0.push_str(value);
        } else {
            let _ = write!(self.0, " {}={value}", field.name());
        }
    }
}
