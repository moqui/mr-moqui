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

//! `moqui watch` (docs/ai/MCP.md "Watching for changes"): waits until a page, a sheet, a screen or a record of a running
//! server changes, says what and by whom, and ends. For an agent at work in a terminal, which starts it in the background
//! and goes on when it ends. It calls the MCP server's `watch` tool, as the user of the login key `moqui tui --server` keeps
//! for that server, or `MOQUI_LOGIN_KEY`.

use std::time::{Duration, Instant};

use moqui_lib::error::Error;
use serde_json::{json, Value as Json};

use crate::devtools_remote::Remote;
use crate::term_cli::{flag, take};

/// The longest one wait call holds the connection, as the server allows.
const WAIT_SLICE: u64 = 45;
/// How long the command waits that names no time, an hour.
const TIMEOUT: u64 = 3_600;

/// `moqui watch ...`: 0 when something changed, 2 when its time passed and 1 on an error.
///
/// # Errors
///
/// Returns an error when the server cannot be reached or refuses the watch, or the arguments are wrong.
pub fn dispatch(rest: &[String]) -> Result<i32, Error> {
    let mut args: Vec<String> = rest.to_vec();
    let Some(server) = take(&mut args, "--server") else {
        println!("{}", crate::usage::command_help("watch").unwrap_or_default());
        return if rest.is_empty() {
            Ok(0)
        } else {
            Err(Error::new("moqui watch: --server URL names the server"))
        };
    };
    let mut start = json!({"action": "start"});
    for name in ["page", "sheet", "path", "entity", "id"] {
        if let Some(value) = take(&mut args, &format!("--{name}")) {
            start[name] = json!(value);
        }
    }
    if flag(&mut args, "--own") {
        start["own"] = json!(true);
    }
    let since = take(&mut args, "--since");
    let seconds = match take(&mut args, "--timeout") {
        Some(text) => text
            .parse::<u64>()
            .map_err(|_| Error::new(format!("--timeout {text}: a number of seconds")))?,
        None => TIMEOUT,
    };
    if let Some(unknown) = args.first() {
        return Err(Error::new(format!(
            "moqui watch: {unknown} is no option of it (moqui help watch)"
        )));
    }
    let remote = Remote::connect(&server)?;
    let mut position = match since {
        Some(since) => since,
        None => {
            let begun = remote.result("watch", start)?;
            let words = begun["content"][0]["text"].as_str().unwrap_or_default();
            eprintln!("{words}");
            position_of(&begun).ok_or_else(|| Error::new("the server gave no position to wait from"))?
        }
    };
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        // rounded up, as a wait of no time answers at once and the last second would be calls without a pause
        let left = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .div_ceil(1000);
        let left = u64::try_from(left).unwrap_or(WAIT_SLICE).clamp(1, WAIT_SLICE);
        let answer = remote
            .result("watch", json!({"action": "wait", "since": position, "seconds": left}))
            .map_err(|error| Error::new(format!("{error}\nNothing is lost: go on with --since \"{position}\"")))?;
        if answer["structuredContent"]["changed"].as_bool() == Some(true) {
            println!("{}", answer["content"][0]["text"].as_str().unwrap_or_default());
            return Ok(0);
        }
        position = position_of(&answer).unwrap_or(position);
        if Instant::now() >= deadline {
            eprintln!("moqui watch: nothing changed in {seconds} s. Go on with --since \"{position}\"");
            return Ok(2);
        }
    }
}

fn position_of(answer: &Json) -> Option<String> {
    let position = answer["structuredContent"]["position"].as_str()?;
    (!position.is_empty()).then(|| position.to_string())
}
