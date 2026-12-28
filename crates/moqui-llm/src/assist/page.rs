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

//! `POST page`: the tab's answer to what the `page` tool asked of it ([`crate::tools::page`]), and what a turn says the
//! tab can answer.
//!
//! An answer goes to one request once: the run still waits on it, the tab that was asked answers and still owns the
//! follow, and its page is at the version that was asked about. It is the browser's own report of its page, so it is
//! kept as data: capped, its paths read as any page state's, and its failures only by code. For a picture it says what the
//! server draws the page by (`view`), or names one that was taken there and is kept with the conversation's images already
//! (`image`, as `F12`); which of the two is used is [`crate::tools::page_picture`]'s.

use serde_json::{json, Value as Json};

use super::state::session_path;
use super::{Answer, Caller, DrawerError, Params};
use crate::prompt::Surface;
use crate::run::{quietly, waits};
use crate::tools::page::{Asked, MAX_CHARS};
use crate::tools::{caps, PauseKind};

/// What a tab says it could not do ([`crate::tools::page`] has the words the model reads).
const PROBLEMS: [&str; 20] = [
    "gone", "hidden", "closed", "off", "path", "loading", "unsaved", "busy", "failed", "write", "unknown", "link",
    "leave", "secret", "disabled", "kind", "choice", "withheld", "refused", "mermaid",
];
/// The forms with unsaved changes that are named, and the longest name.
const MAX_FORMS: usize = 10;
const MAX_FORM_NAME: usize = 120;
/// The outline may end with a line of its own past its cut.
const PAST_CUT: usize = 500;
const MAX_TITLE: usize = 300;
/// Why an act was not done, in the tab's words.
const MAX_DETAIL: usize = 1500;
/// The bytes of a page's text that is looked through for secrets.
const MAX_PICTURED: usize = 4_000_000;
/// The paths one call may ask of, whether they only read.
const MAX_READS: usize = 200;
/// The screens loaded in parts of the page that are named.
const MAX_PARTS: usize = 50;
/// The bytes of the shapes a Mermaid source came to.
const MAX_SHAPES: usize = 500_000;

/// The capabilities of a turn's tab: the `page` tool for a drawer whose client answers it (`pageView`, the version of
/// what it answers: 1 reads, points and goes, 2 acts too; an older one refuses an act).
pub(crate) fn turn_caps(params: &Params, surface: Surface) -> Vec<String> {
    let answers = surface == Surface::Drawer && params.int("pageView").is_some_and(|version| version >= 1);
    answers.then(|| caps::PAGE.to_string()).into_iter().collect()
}

/// `POST page`: `{runId, requestId, clientId, contextVersion, answer: {ok, path, title, text, elements, parts} | {ok: false,
/// problem, detail, path}, state}`, `state` the page a `go` came to; `forms` names those with unsaved changes. 409 when the request is over or answered, 403 from another tab.
/// With `reads` (paths of screens and transitions, at most [`MAX_READS`]) it answers, of no run, which of them only read and draw
/// nothing but the framework's own ([`moqui_core::screen::reads`]): `{reads: {path: bool}}`, what an act's telling goes by.
/// With `secrets` (`{text}`, all that a page shows) it answers where the secrets in it are, for the covers of a picture taken in
/// the user's own browser: `{secrets: [[from, to]]}` in UTF-16 units ([`crate::picture::secret_spans`]).
/// With `may` (screen paths) in place of `answer` it asks before an act whether the user lets agents work those screens, and
/// answers `{may}`; the request goes on.
pub(super) fn page(caller: &Caller, params: &Params) -> Answer {
    if let Some(paths) = params.json("reads").filter(Json::is_array) {
        let root = crate::screen::root_screen(&caller.factory);
        let told: serde_json::Map<String, Json> = (paths.as_array().into_iter().flatten().filter_map(Json::as_str))
            .take(MAX_READS)
            .map(|path| {
                (
                    path.to_string(),
                    json!(moqui_core::screen::reads::only(&caller.factory, &root, path)),
                )
            })
            .collect();
        return Ok(json!({"reads": told}));
    }
    if let Some(text) = params
        .json("secrets")
        .and_then(|asked| Some(asked["text"].as_str()?.to_string()))
    {
        if text.len() > MAX_PICTURED {
            return Err(DrawerError::invalid("the text of the page is too long for a picture"));
        }
        let llm = crate::facade(&caller.factory);
        return Ok(json!({"secrets": crate::picture::secret_spans(&text, &llm.conf().content_log.redact_keys)}));
    }
    let run_id = params.required("runId")?;
    let request_id = params.required("requestId")?;
    let client_id = params.client_id("clientId")?;
    let version = params
        .int("contextVersion")
        .ok_or_else(|| DrawerError::invalid("contextVersion is required"))?;
    let run = caller.run(&run_id)?;
    let over = || DrawerError::conflict("this request to the page is over");
    let waits_for_it = run.state.is_paused()
        && run.pause_kind == Some(PauseKind::Page)
        && run.pause_ref.as_deref() == Some(request_id.as_str());
    let asked = Asked::of(&request_id).filter(|_| waits_for_it).ok_or_else(over)?;
    if asked.client_id != client_id {
        return Err(DrawerError::refused("another tab was asked"));
    }
    let owner = super::follow_stamp(&caller.facade, &run.conversation_id).client_id;
    if let Some(screens) = params.json("may").filter(Json::is_array) {
        let narrowed = crate::run::narrow::of_run(&caller.facade, &run_id)?;
        let _narrowed = moqui_core::user::withhold::scoped_withheld(narrowed);
        let known = |path: &Json| path.as_str().and_then(session_path).unwrap_or_default();
        let parts: Vec<String> = screens.as_array().into_iter().flatten().map(known).collect();
        let asked = !parts.is_empty() && owner.as_deref() == Some(client_id.as_str());
        let may = asked && crate::tools::page::withheld_screen(&json!({"parts": parts})).is_none();
        return Ok(json!({"may": may}));
    }
    let found = if owner.as_deref() != Some(client_id.as_str()) {
        json!({"problem": "elsewhere"})
    } else if asked.context_version != version {
        json!({"problem": "changed"})
    } else {
        let answer = params
            .json("answer")
            .filter(Json::is_object)
            .ok_or_else(|| DrawerError::invalid("answer is required"))?;
        let mut found = found_of(&answer, &crate::facade(&caller.factory).conf().content_log.redact_keys)?;
        // a picture is not drawn of the page with a file that Assist may not open, as the page state does not name it
        if let Some(Json::Object(parameters)) = found.pointer_mut("/view/parameters") {
            let source = parameters.get(super::write::FILE_SOURCE).and_then(Json::as_str);
            if source.is_some_and(|source| !moqui_core::document::assist_may_open(source)) {
                parameters.remove(super::write::FILE_SOURCE);
            }
        }
        found
    };
    // the page a go came to is where the conversation's own screen goes on from, as after the user's navigation
    if found.get("problem").is_none() {
        if let Some(state) = super::write::state_of(caller, params) {
            super::write::sync(caller, &run.conversation_id, &state);
        }
    }
    let taken = quietly(|| waits::answered(&caller.factory, &caller.facade, &run_id, &request_id, &found))?;
    if taken {
        Ok(json!({"runId": run_id, "taken": true}))
    } else {
        Err(over())
    }
}

/// What the tool reads of an `answer`: its fields checked, capped and with the secrets they name taken out, or the code of
/// what went wrong.
fn found_of(answer: &Json, redact_keys: &[String]) -> Result<Json, DrawerError> {
    let text = |key: &str| answer.get(key).and_then(Json::as_str).unwrap_or_default();
    if answer.get("ok").and_then(Json::as_bool) != Some(true) {
        let problem = PROBLEMS
            .iter()
            .find(|code| **code == text("problem"))
            .unwrap_or(&"failed");
        let forms: Vec<String> = answer
            .get("forms")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .map(|name| plain(&crate::prompt::one_line(name, MAX_FORM_NAME), MAX_FORM_NAME))
            .filter(|name| !name.is_empty())
            .take(MAX_FORMS)
            .collect();
        return Ok(json!({"problem": problem, "forms": forms,
            "detail": plain(&crate::prompt::one_line(text("detail"), MAX_DETAIL), MAX_DETAIL),
            "path": session_path(text("path").split(['?', '#']).next().unwrap_or_default()).map(|_| plain(text("path"), MAX_DETAIL)),
            "pointed": answer.get("pointed").and_then(Json::as_bool).unwrap_or(false)}));
    }
    let path =
        session_path(text("path")).ok_or_else(|| DrawerError::invalid("the answer's path is not a screen path"))?;
    // a part whose screen does not read as one is kept as unknown, never left out: the tool refuses it
    let mut parts: Vec<String> = answer
        .get("parts")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .take(MAX_PARTS + 1)
        .map(|part| part.as_str().and_then(session_path).unwrap_or_default())
        .collect();
    if parts.len() > MAX_PARTS {
        parts.truncate(MAX_PARTS);
        parts.push(String::new());
    }
    let clean = |text: String| crate::tools::title::without_secrets(&text, redact_keys);
    Ok(json!({
        "path": path,
        "title": clean(crate::prompt::one_line(text("title"), MAX_TITLE)),
        "text": clean(plain(text("text"), MAX_CHARS + PAST_CUT)),
        "elements": answer.get("elements").and_then(Json::as_u64).map_or(Json::Null, |count| json!(count)),
        "parts": parts,
        "view": crate::tools::page_picture::view_of(answer, redact_keys),
        "shapes": answer.get("shapes").filter(|shapes| shapes.is_array()).map(|shapes| {
            if shapes.to_string().len() <= MAX_SHAPES { shapes.clone() } else { json!("too large") }
        }),
        "image": answer.get("image").and_then(Json::as_str).map(|name| plain(name, 60)),
    }))
}

/// `text` cut to `max` characters, with no control character but the ends of its lines.
fn plain(text: &str, max: usize) -> String {
    text.chars()
        .filter(|ch| *ch == '\n' || !ch.is_control())
        .take(max)
        .collect()
}
