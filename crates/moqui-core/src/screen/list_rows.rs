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

//! The rows of one view of a form-list, asked for on their own (docs/ui/Qvt-Client.md, "The rows of a view"). A merged
//! qvt render writes the list and the rows of the view it shows; when the user picks another, the client asks for the
//! screen's address again with [`PARAMETER`] naming the form and the view, and gets that view's rows alone.
//!
//! The render is the screen's own: the same login, authorization, actions and find. It only reads. It runs in the firm
//! fence, so an action of the screen that writes is refused and not done a second time; it is not put on the screen
//! history; and it leaves the messages saved for the next page to that page.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;

use moqui_lib::object::{to_plain_string, Value};

use super::render::RenderState;
use super::sri;
use crate::context::ExecutionContext;
use crate::{script, web};

/// The request parameter: `<form id>.<view>`.
pub(super) const PARAMETER: &str = "moquiListRows";

/// The views a form-list may have (mr-xml-form.xsd, `views`).
const VIEWS: [&str; 5] = ["list", "board", "calendar", "tree", "lanes"];

/// The form and the view a request asks the rows of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Asked {
    /// The id the form has in the page: its name, with the entry of a section-iterate it is in.
    pub form_id: String,
    pub view: String,
}

/// What a request asks for, None for any other render and for a view there is none of.
pub(super) fn asked(parameters: &BTreeMap<String, Value>) -> Option<Asked> {
    let text = to_plain_string(parameters.get(PARAMETER)?);
    let (form_id, view) = text.rsplit_once('.')?;
    (!form_id.is_empty() && VIEWS.contains(&view)).then(|| Asked {
        form_id: form_id.to_string(),
        view: view.to_string(),
    })
}

/// The state of such a render, unset in any other.
#[derive(Debug, Default)]
pub(crate) struct ListRows {
    asked: OnceCell<Asked>,
    /// The screen's widgets render, so what is in the body is the page's and no answer of its actions.
    rendering: Cell<bool>,
    /// Where the rows start in the body, and the page's own end text, held while the rows are written.
    started: RefCell<Option<(usize, String, String)>>,
    rows: RefCell<Option<String>>,
    /// The first error the page would show in place of what it stopped.
    failure: RefCell<Option<String>>,
}

impl ListRows {
    pub fn ask(&self, asked: Asked) {
        let _ = self.asked.set(asked);
    }

    pub fn asked(&self) -> Option<&Asked> {
        self.asked.get()
    }

    pub fn rendering(&self) {
        self.rendering.set(true);
    }

    /// The rows are written: the rest of the screen has nothing to add.
    pub fn done(&self) -> bool {
        self.rows.borrow().is_some()
    }

    /// An error written in the page, which is the answer when the rows are not reached.
    pub fn failed(&self, text: &str) {
        if self.asked().is_some() {
            self.failure.borrow_mut().get_or_insert_with(|| text.to_string());
        }
    }

    /// Whether the form-list `name` is not the one asked for, so its rows are not read.
    pub fn skips(&self, name: &str) -> bool {
        self.asked().is_some_and(|asked| {
            self.done() || !script::expand(name).is_ok_and(|name| asked.form_id.starts_with(name.as_str()))
        })
    }
}

/// `sri.startListRows()`: what is written from here to [`end`] is the answer.
pub(crate) fn start(state: &RenderState) {
    if state.list_rows.asked().is_none() {
        return;
    }
    state.list_rows.started.replace(Some((
        web::output_body_len().unwrap_or(0),
        state.after_text.take(),
        state.script_text.take(),
    )));
}

/// `sri.endListRows()`: the rows are written, with the text their cells put at the end of the page (a link's form).
pub(crate) fn end(state: &RenderState) {
    let Some((start, after, script)) = state.list_rows.started.take() else {
        return;
    };
    sri::flush_end_text(state);
    let rows = web::with_body(|body| String::from_utf8_lossy(body.get(start..).unwrap_or_default()).into_owned());
    web::truncate_output(start);
    state.after_text.replace(after);
    state.script_text.replace(script);
    state.list_rows.rows.replace(Some(rows));
    state.dont_do_render.set(true);
}

/// The answer of a request for rows once the screen has rendered: the rows alone, in place of the page. A screen that
/// did not get to them answers an error, with what its messages or the page say; an answer its actions sent stands.
pub(super) fn answer(state: &RenderState) {
    if state.list_rows.asked().is_none() {
        return;
    }
    if let Some(rows) = state.list_rows.rows.take() {
        if web::discard_output() {
            sri::start_output(state);
            web::write_output(&rows);
        }
        return;
    }
    if state.dont_do_render.get() || !state.list_rows.rendering.get() || !web::discard_output() {
        return;
    }
    let mut errors = ExecutionContext::with_current(|ec| ec.message().errors().join("\n")).unwrap_or_default();
    if errors.is_empty() {
        errors = state.list_rows.failure.take().unwrap_or_default();
    }
    if errors.is_empty() {
        web::send_json_error(404, "The list is no longer on this page. Load the page again.");
    } else {
        web::send_json_error(400, &errors);
    }
}
