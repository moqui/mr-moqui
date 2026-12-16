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

//! One picture of one of the server's pages as its user (docs/ai/Assist.md, "Screenshots"): a browser of its own with a
//! fresh profile and only the server's origin in reach, signed in by a key good once, at the user's window's size, colors,
//! language and time zone. It opens the page, puts back what the user typed and opened, hides what may not go to AI, takes
//! the picture and is gone, also when any of that fails or takes too long. A worker runs it ([`super::Worker`]), and a node
//! with no worker runs it itself with its own Chromium (`presenter/picture.rs`).
//!
//! The message: what a session's `start` has ([`StartSpec`]), `home` the page's path, and `view`: `{dark, locale, timeZone,
//! right, scroll, dialogs, forms: [{domId, values, dirty}], target: {role, name, nth}}`, and `side`. The answer: `png`, `width`,
//! `height`, `path`, `title`, `screens` (the paths loaded in what is shown), `left` (what the gray blocks are), `fields` (put
//! back), `missing` (what could not be) and `found` (the target is on the page).

use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::{mpsc, Semaphore, SemaphorePermit};

use super::session::screenshot::{Clip, UserView};
use super::session::{Answer, Session, StartSpec};

/// The pictures taken at once by one worker, or by a node: each is a browser.
pub const AT_ONCE: usize = 2;
/// How long one waits for its turn.
const TURN_WAIT: Duration = Duration::from_secs(15);
/// How long all of one may take: its browser's start, the page, the picture.
const PICTURE_WAIT: Duration = Duration::from_secs(40);
/// How long the page may take to load, in milliseconds.
const READY_MS: u32 = 15_000;

/// A turn among the pictures taken at once.
///
/// # Errors
///
/// `busy` when none came.
pub async fn turn(pictures: &Semaphore) -> Result<SemaphorePermit<'_>, (&'static str, String)> {
    match tokio::time::timeout(TURN_WAIT, pictures.acquire()).await {
        Ok(Ok(permit)) => Ok(permit),
        _ => Err(("busy", "other pictures are being taken now".to_string())),
    }
}

/// Take the picture `message` asks for with the Chromium at `binary`, its profile under `temp`.
///
/// # Errors
///
/// `(error, why)`, one of the protocol's: `kept` when the page is kept from agents, `unproved` when what may be shown of it
/// could not be told, `failed` or `badRequest` otherwise.
pub async fn take(binary: &Path, temp: &Path, message: &Value) -> Answer {
    let mut message = message.clone();
    // a picture has no session on its worker; the browser's log names it so
    message["session"] = json!("picture");
    let mut spec = StartSpec::from_message(&message).map_err(|why| ("badRequest", why))?;
    let (Some(home), Some(_)) = (spec.home.take(), spec.sign_in.as_ref()) else {
        return Err(("badRequest", "picture needs signIn and home".to_string()));
    };
    let view = message.get("view").cloned().unwrap_or_else(|| json!({}));
    let text = |name: &str| view.get(name).and_then(Value::as_str).unwrap_or_default().to_string();
    spec.user = Some(UserView {
        dark: view.get("dark").and_then(Value::as_bool).unwrap_or(false),
        locale: text("locale"),
        time_zone: text("timeZone"),
    });
    let side = message
        .get("side")
        .and_then(Value::as_u64)
        .and_then(|side| u32::try_from(side).ok());
    let side = moqui_llm::images::side_of(side);
    // dropped when its time is over: the session's browser is killed and its profile removed with it
    let taken = async {
        let (events, _none) = mpsc::unbounded_channel();
        let session = Session::start(binary, temp, spec, events).await.map_err(|err| {
            let why = err.to_string();
            let code = if why.contains("the sign-in failed") {
                "unopened"
            } else {
                "failed"
            };
            (code, why)
        })?;
        let answer = of_page(&session, &home, &view, side).await;
        session.close().await;
        answer
    };
    match tokio::time::timeout(PICTURE_WAIT, taken).await {
        Ok(answer) => answer,
        Err(_) => Err((
            "failed",
            format!("the page was not drawn in {} seconds", PICTURE_WAIT.as_secs()),
        )),
    }
}

async fn of_page(session: &Session, home: &str, view: &Value, side: u32) -> Answer {
    session.open_own(home).await?;
    session.prepare().await?;
    let ready = session.run(&format!("moquiPicture.ready({READY_MS})")).await?;
    match ready["problem"].as_str() {
        Some("loading") => return Err(("failed", "the page did not finish loading".to_string())),
        Some("elsewhere") => {
            let (url, _) = session.location().await;
            let at = url.split(['?', '#']).next().unwrap_or_default();
            return Err(("unopened", format!("it came to {at}")));
        }
        Some(_) => return Err(("unproved", "the page's scripts did not run".to_string())),
        None => {}
    }
    let restored = session.run(&format!("moquiPicture.restore({view})")).await?;
    let target = view.get("target").cloned().unwrap_or(Value::Null);
    let framed = session.run(&format!("moquiPicture.frame({target})")).await?;
    let (shot, covered) = session.covered(false, Clip::of(&framed["clip"]), false, side).await?;
    Ok(json!({
        "png": shot["png"], "width": shot["width"], "height": shot["height"],
        "path": covered["path"], "title": ready["title"], "screens": covered["screens"], "left": covered["left"],
        "fields": restored["fields"], "missing": restored["missing"], "found": framed["found"],
    }))
}
