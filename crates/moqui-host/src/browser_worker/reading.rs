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

//! What the `browser` tool reads of a page as text: `read` and `find`. On one of the server's own pages, what may not go
//! to AI is told by the page itself, as for a picture ([`super::screenshot`], the webroot's `js/WebrootAssistCover.js`):
//! each element to leave out is marked for the moment of the read, the DOM and its marks are taken as a snapshot, and the
//! accessibility tree is written without them ([`axtree::Kept`]). When that cannot be told, nothing is read.

use serde_json::{json, Value};

use super::{failed, lock, overlay, refused, Answer, Session};
use crate::browser_worker::axtree::{self, Kept};

/// How often the text is looked through for secrets, each time with those found before left out.
const ROUNDS: usize = 12;
/// How long the page's own reader may take to start, in milliseconds.
const READER_WAIT: u64 = 4000;

impl Session {
    pub(super) async fn read(&self, max_chars: Option<usize>) -> Answer {
        let (url, title) = self.location().await;
        let internal = self.internal(&url);
        let budget = max_chars
            .unwrap_or(axtree::DEFAULT_MAX_CHARS)
            .clamp(500, axtree::MAX_CHARS);
        let taken: Result<(Value, Option<Kept>), (&'static str, String)> = async {
            // before the tree and after it: what came or went between the two is told by one of them, or left out
            let mut kept = if internal { Some(self.kept().await?) } else { None };
            let tree = self
                .page_call("Accessibility.getFullAXTree", json!({}))
                .await
                .map_err(failed)?;
            if let Some(kept) = &mut kept {
                kept.join(self.kept().await?);
            }
            Ok((tree, kept))
        }
        .await;
        if internal {
            self.unmark().await;
        }
        let (tree, kept) = taken?;
        let rendered = axtree::render(&tree, &url, &title, budget, kept.as_ref());
        *lock(&self.refs) = rendered.refs;
        Ok(json!({ "text": rendered.text, "url": url, "title": title, "internal": internal }))
    }

    /// Scroll to `text` in what may be read of the page.
    pub(super) async fn find(&self, text: &str) -> Answer {
        let internal = self.internal(&self.location().await.0);
        let found: Answer = async {
            if internal {
                self.mark().await?;
            }
            let context = self.world().await?;
            self.page_call(
                "Runtime.evaluate",
                json!({ "expression": overlay::find_expression(text), "contextId": context, "returnByValue": true }),
            )
            .await
            .map_err(failed)
        }
        .await;
        if internal {
            self.unmark().await;
        }
        match found?.pointer("/result/value").and_then(Value::as_str) {
            Some(around) => self.answer(format!("found and scrolled to: {around}")).await,
            None => Err(refused(format!("{text} is not on this page"))),
        }
    }

    /// What is left out of a read of the page as it is now.
    async fn kept(&self) -> Result<Kept, (&'static str, String)> {
        let why = self.mark().await?;
        let snapshot = self
            .page_call("DOMSnapshot.captureSnapshot", json!({ "computedStyles": [] }))
            .await
            .map_err(failed)?;
        Kept::of(&snapshot, why).ok_or_else(|| failed("the browser gave no copy of the page"))
    }

    /// Mark what may not be read; the reason of each mark, by its number.
    async fn mark(&self) -> Result<Vec<String>, (&'static str, String)> {
        let untold = |why: String| {
            tracing::warn!("a page was not read: {why}");
            refused("what of this page may be read by an agent could not be told; try again once it has loaded")
        };
        self.prepare().await?;
        for _ in 0..ROUNDS {
            let page = self
                .run(&format!("moquiPicture.mark({READER_WAIT})"))
                .await
                .map_err(|(_, why)| untold(why))?;
            if let Some(why) = page["none"].as_str().filter(|why| !why.is_empty()) {
                return Err(refused(format!("the page is kept from agents: {why}")));
            }
            let spans = self.secrets_in(&page);
            if spans.is_empty() {
                let why = page["why"].as_array().map(Vec::as_slice).unwrap_or_default();
                return Ok(why
                    .iter()
                    .map(|why| why.as_str().unwrap_or_default().to_string())
                    .collect());
            }
            let held = self
                .run(&format!("moquiPicture.hold({})", json!(spans)))
                .await
                .map_err(|(_, why)| untold(why))?;
            if held != true {
                return Err(untold("a secret in the text has no place on the page".to_string()));
            }
        }
        Err(untold("the text went on having secrets".to_string()))
    }

    /// The page without the marks of a read, whatever came of it.
    async fn unmark(&self) {
        let _ = self
            .run("window.moquiPicture && (moquiPicture.unmark(), moquiPicture.uncover())")
            .await;
    }
}
