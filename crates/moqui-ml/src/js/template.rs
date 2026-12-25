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

//! Chat templates (plans/archive/Machine-Learning.md §2.1.2, Generating): a Hugging Face `chat_template` rendered as
//! transformers' `apply_chat_template` renders it, through minijinja: `trim_blocks` and `lstrip_blocks`, loop
//! controls, `namespace`, Python's string and dict methods (minijinja-contrib's pycompat), `raise_exception`,
//! `strftime_now`, and a `tojson` that writes what Python's `json.dumps(x, ensure_ascii=False)` writes (`", "` and
//! `": "` between items, keys in their own order) rather than minijinja's HTML-safe compact JSON.
//!
//! A template is downloaded data and renders natively, out of reach of the script's interrupt, so a render is bounded:
//! fuel (minijinja's measure of work and of the bytes made), recursion depth and output length; `tojson`, which runs
//! outside that measure, by the depth, the indent and the bytes it writes. What a template keeps in a variable nests only
//! so deep ([`super::template_kept`]).
//!
//! transformers' own tag `{% generation %}` ... `{% endgeneration %}` (it marks the assistant's text, for a training
//! mask; Qwen4's template has it) renders its body as it is: it is read as `{% if true %}` ... `{% endif %}`, its
//! whitespace control kept.

use std::fmt::Write as _;

use minijinja::value::{Kwargs, ValueKind};
use minijinja::{Environment, Error, ErrorKind, Value};

/// `template` with each `{% generation %}` and `{% endgeneration %}` tag (whitespace control and spacing as written)
/// read as `{% if true %}` and `{% endif %}`.
fn generation_tags(template: &str) -> std::borrow::Cow<'_, str> {
    if !template.contains("generation") {
        return std::borrow::Cow::Borrowed(template);
    }
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(at) = rest.find("{%") {
        out.push_str(&rest[..at]);
        let tag = &rest[at..];
        let Some(end) = tag.find("%}") else {
            break;
        };
        let inner = &tag[2..end];
        let (open_dash, body) = match inner.strip_prefix('-') {
            Some(b) => ("-", b),
            None => ("", inner),
        };
        let (body, close_dash) = match body.strip_suffix('-') {
            Some(b) => (b, "-"),
            None => (body, ""),
        };
        match body.trim() {
            "generation" => out.push_str(&format!("{{%{open_dash} if true {close_dash}%}}")),
            "endgeneration" => out.push_str(&format!("{{%{open_dash} endif {close_dash}%}}")),
            _ => out.push_str(&tag[..end + 2]),
        }
        rest = &tag[end + 2..];
    }
    out.push_str(rest);
    std::borrow::Cow::Owned(out)
}

/// Renders `template` with `vars` (`messages`, `tools`, `add_generation_prompt`, `bos_token` and the rest).
///
/// Printing, comparing or dropping a value takes a call for each level of it, so a render has a thread with room for as
/// many as a template can make ([`STACK`]).
pub fn chat_template(template: &str, vars: Vec<(String, Value)>) -> crate::Result<String> {
    if template.len() > MAX_TEMPLATE {
        let why = format!(
            "the template is {} bytes, and at most {MAX_TEMPLATE} are read",
            template.len()
        );
        return Err(crate::Error::invalid("chat_template", why));
    }
    std::thread::scope(|scope| {
        let start = |stack: usize| {
            let vars = vars.clone();
            std::thread::Builder::new()
                .name("chat-template".to_string())
                .stack_size(stack)
                .spawn_scoped(scope, move || render(template, vars))
        };
        start(STACK)
            .or_else(|e| {
                tracing::warn!(
                    "no thread with a stack of {STACK} bytes for a chat template, a smaller one is taken: {e}"
                );
                start(SMALL_STACK)
            })
            .map_err(|e| crate::Error::invalid("chat_template", format!("no thread to render on: {e}")))?
            .join()
            .unwrap_or_else(|_| Err(crate::Error::invalid("chat_template", "the render broke off")))
    })
}

fn render(template: &str, vars: Vec<(String, Value)>) -> crate::Result<String> {
    let mut env = Environment::new();
    let syntax = minijinja::syntax::SyntaxConfig::builder()
        .trim_blocks(true)
        .lstrip_blocks(true)
        .build()
        .map_err(|e| crate::Error::invalid("chat_template", e))?;
    env.set_syntax(syntax.clone());
    super::template_kept::install(&mut env);
    env.set_unknown_method_callback(minijinja_contrib::pycompat::unknown_method_callback);
    let written = std::sync::atomic::AtomicUsize::new(0);
    env.add_filter("tojson", move |value: Value, kwargs: Kwargs| {
        tojson(&value, &kwargs, &written)
    });
    env.add_function("raise_exception", |message: String| -> Result<Value, Error> {
        Err(Error::new(ErrorKind::InvalidOperation, message))
    });
    env.add_function("strftime_now", |format: String| -> Result<Value, Error> {
        Ok(Value::from(strftime_now(&format)))
    });
    env.set_fuel(Some(FUEL));
    env.set_recursion_limit(RECURSION_LIMIT);
    let ctx = Value::from_pairs(vars);
    let mut out = Capped(Vec::new());
    super::template_kept::marked(&generation_tags(template), syntax)
        .and_then(|marked| {
            env.template_from_str(&marked)?
                .render_captured_to(ctx, &mut out)
                .map(|_| ())
        })
        .map_err(|e| {
            let mut message = e.to_string();
            let mut source = std::error::Error::source(&e);
            while let Some(inner) = source {
                let _ = write!(message, ": {inner}");
                source = inner.source();
            }
            crate::Error::invalid("chat_template", message)
        })?;
    String::from_utf8(out.0).map_err(|e| crate::Error::invalid("chat_template", e))
}

/// The work a render may do: one fuel per instruction and per 64 bytes it makes (minijinja's measure), so a template
/// that loops without end or doubles a string is stopped well before it takes much time or memory. A real chat
/// template over a long conversation uses a small fraction of it.
const FUEL: u64 = 2_000_000;

/// The longest template read. The published ones have at most some tens of thousands of bytes; how deep an expression nests
/// (`a.b.b`, `1+1+1`) is bounded by it alone.
const MAX_TEMPLATE: usize = 128 * 1024;

/// How deep macros, includes and nested expressions may go.
const RECURSION_LIMIT: usize = 50;

/// The most text a render may give.
const MAX_OUTPUT: usize = 4 * 1024 * 1024;

/// How the error begins of a template that gives more text than that, in what it prints or in a `tojson`: the scripts tell a
/// prompt that no context holds by it (`framework/ml/lib/chat_text.js`).
pub(super) const TEXT_PASSES: &str = "the rendered text passes";

/// The stack of a render's thread, which takes memory only as far as it is used. A value of 400,000 levels prints,
/// compares and drops in it (at most 1,300 bytes a level in a debug build, 670 in a release). The deepest one a template can
/// make is some ten thousand levels: what it keeps has at most 128, an expression adds at most the parser's 150, and
/// macros and loops call themselves at most [`RECURSION_LIMIT`] deep, with as many statements in each other. A chain of
/// operators or attributes is read and dropped by a call for each, at most [`MAX_TEMPLATE`] / 2.
const STACK: usize = 512 * 1024 * 1024;

/// The stack where the system has no room for that one: for any template that is not made to nest.
const SMALL_STACK: usize = 128 * 1024 * 1024;

/// How deep a value `tojson` writes may nest: more than a request's JSON can.
const MAX_JSON_DEPTH: usize = 128;

/// The most spaces a level of `tojson` may be indented by; templates use 2 or 4.
const MAX_INDENT: usize = 100;

/// The most text all the `tojson` of a render may write, [`MAX_OUTPUT`] each.
const MAX_JSON: usize = 8 * MAX_OUTPUT;

/// The output, refused past [`MAX_OUTPUT`].
struct Capped(Vec<u8>);

impl std::io::Write for Capped {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.0.len() + buf.len() > MAX_OUTPUT {
            return Err(std::io::Error::other(format!("{TEXT_PASSES} {MAX_OUTPUT} bytes")));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// JSON as a template value, for Rust callers (object keys in serde_json's order).
pub fn json_value(value: &serde_json::Value) -> Value {
    match value {
        serde_json::Value::Null => Value::from(()),
        serde_json::Value::Bool(b) => Value::from(*b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) => Value::from(i),
            None => Value::from(n.as_f64().unwrap_or(0.0)),
        },
        serde_json::Value::String(s) => Value::from(s.as_str()),
        serde_json::Value::Array(items) => items.iter().map(json_value).collect(),
        serde_json::Value::Object(map) => Value::from_pairs(map.iter().map(|(k, v)| (k.as_str(), json_value(v)))),
    }
}

/// `tojson(x, indent=None, sort_keys=False)` as transformers defines it over `json.dumps`. `written` counts what the
/// render's calls of it wrote.
fn tojson(value: &Value, kwargs: &Kwargs, written: &std::sync::atomic::AtomicUsize) -> Result<Value, Error> {
    let indent: Option<usize> = kwargs.get("indent")?;
    let sort_keys: Option<bool> = kwargs.get("sort_keys")?;
    let ensure_ascii: Option<bool> = kwargs.get("ensure_ascii")?;
    kwargs.assert_all_used()?;
    if let Some(indent) = indent.filter(|n| *n > MAX_INDENT) {
        return Err(refused(format!("an indent of {indent} is more than {MAX_INDENT}")));
    }
    let mut out = String::new();
    let style = Style {
        indent,
        sort_keys: sort_keys.unwrap_or(false),
        ensure_ascii: ensure_ascii.unwrap_or(false),
    };
    write_json(&mut out, value, &style, 0)?;
    if written.fetch_add(out.len(), std::sync::atomic::Ordering::Relaxed) + out.len() > MAX_JSON {
        return Err(refused(format!("{TEXT_PASSES} {MAX_JSON} bytes of JSON in all")));
    }
    Ok(Value::from(out))
}

fn refused(why: String) -> Error {
    Error::new(ErrorKind::InvalidOperation, format!("tojson: {why}"))
}

struct Style {
    indent: Option<usize>,
    sort_keys: bool,
    ensure_ascii: bool,
}

fn newline(out: &mut String, style: &Style, level: usize) {
    if let Some(n) = style.indent {
        out.push('\n');
        out.push_str(&" ".repeat(n * level));
    }
}

fn write_json(out: &mut String, value: &Value, style: &Style, level: usize) -> Result<(), Error> {
    if level > MAX_JSON_DEPTH {
        return Err(refused(format!("the value nests more than {MAX_JSON_DEPTH} deep")));
    }
    // a value that holds one part many times is short in memory and long as text
    if out.len() > MAX_OUTPUT {
        return Err(refused(format!("{TEXT_PASSES} {MAX_OUTPUT} bytes")));
    }
    match value.kind() {
        ValueKind::Undefined | ValueKind::None => out.push_str("null"),
        ValueKind::Bool => out.push_str(if value.is_true() { "true" } else { "false" }),
        ValueKind::Number => {
            if value.is_integer() {
                let _ = write!(out, "{value}");
            } else {
                let f = f64::try_from(value.clone()).unwrap_or(f64::NAN);
                out.push_str(&python_float(f));
            }
        }
        ValueKind::String => write_string(out, value.as_str().unwrap_or(""), style.ensure_ascii),
        ValueKind::Seq | ValueKind::Iterable => {
            let mut items = value.try_iter()?.peekable();
            if items.peek().is_none() {
                out.push_str("[]");
                return Ok(());
            }
            out.push('[');
            for (i, item) in items.enumerate() {
                if i > 0 {
                    out.push_str(if style.indent.is_some() { "," } else { ", " });
                }
                newline(out, style, level + 1);
                write_json(out, &item, style, level + 1)?;
            }
            newline(out, style, level);
            out.push(']');
        }
        ValueKind::Map => {
            let mut keys: Vec<Value> = value.try_iter()?.collect();
            if style.sort_keys {
                keys.sort_by_key(|k| k.to_string());
            }
            if keys.is_empty() {
                out.push_str("{}");
                return Ok(());
            }
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push_str(if style.indent.is_some() { "," } else { ", " });
                }
                newline(out, style, level + 1);
                let name = match k.as_str() {
                    Some(s) => s.to_string(),
                    None => k.to_string(),
                };
                write_string(out, &name, style.ensure_ascii);
                out.push_str(": ");
                write_json(out, &value.get_item(k)?, style, level + 1)?;
            }
            newline(out, style, level);
            out.push('}');
        }
        _ => write_string(out, &value.to_string(), style.ensure_ascii),
    }
    Ok(())
}

/// Python's `repr` of a float as `json.dumps` writes it.
fn python_float(f: f64) -> String {
    if f.is_nan() {
        return "NaN".to_string();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    let text = format!("{f}");
    let abs = f.abs();
    if abs != 0.0 && !(1e-4..1e16).contains(&abs) {
        // Python switches to exponent form outside this range: 1e-05, 1e+16
        let e = format!("{f:e}");
        let (mantissa, exp) = e.split_once('e').unwrap_or((&e, "0"));
        let exp: i32 = exp.parse().unwrap_or(0);
        return format!("{mantissa}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs());
    }
    if text.contains('.') {
        text
    } else {
        format!("{text}.0")
    }
}

fn write_string(out: &mut String, s: &str, ensure_ascii: bool) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c if ensure_ascii && !c.is_ascii() => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `strftime_now(format)` over UTC: `%Y %m %d %H %M %S %y %b %B %a %A %j %p %I %%`, the rest left as written.
fn strftime_now(format: &str) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    strftime(format, secs)
}

pub(crate) fn strftime(format: &str, secs: i64) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const DAYS: [&str; 7] = [
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
    ];
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (hour, minute, second) = (rem / 3600, rem % 3600 / 60, rem % 60);
    // days since 1970-01-01 to a civil date (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let cum = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let yday = cum[(month - 1) as usize] + day + i64::from(leap && month > 2);
    let weekday = DAYS[days.rem_euclid(7) as usize];
    let mut out = String::new();
    let mut chars = format.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('Y') => {
                let _ = write!(out, "{year}");
            }
            Some('y') => {
                let _ = write!(out, "{:02}", year % 100);
            }
            Some('m') => {
                let _ = write!(out, "{month:02}");
            }
            Some('d') => {
                let _ = write!(out, "{day:02}");
            }
            Some('-') => match chars.next() {
                Some('d') => {
                    let _ = write!(out, "{day}");
                }
                Some('m') => {
                    let _ = write!(out, "{month}");
                }
                Some(other) => {
                    out.push_str("%-");
                    out.push(other);
                }
                None => out.push_str("%-"),
            },
            Some('H') => {
                let _ = write!(out, "{hour:02}");
            }
            Some('I') => {
                let _ = write!(out, "{:02}", if hour % 12 == 0 { 12 } else { hour % 12 });
            }
            Some('p') => out.push_str(if hour < 12 { "AM" } else { "PM" }),
            Some('M') => {
                let _ = write!(out, "{minute:02}");
            }
            Some('S') => {
                let _ = write!(out, "{second:02}");
            }
            Some('j') => {
                let _ = write!(out, "{yday:03}");
            }
            Some('B') => out.push_str(MONTHS[(month - 1) as usize]),
            Some('b') => out.push_str(&MONTHS[(month - 1) as usize][..3]),
            Some('A') => out.push_str(weekday),
            Some('a') => out.push_str(&weekday[..3]),
            Some('%') => out.push('%'),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
    out
}
