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

//! A session's pictures: the visible part of the page, the element of a ref, or the whole page up to a bound, as a PNG.
//! Before one of the server's own pages, what may not go to AI is hidden in it and the place of each covered by a flat
//! block (the webroot's `js/WebrootAssistCover.js`, which asks the page's own reader); when that cannot be told there is no picture. The whole page as
//! its user is [`super::super::picture`].

use std::time::Duration;

use moqui_lib::error::Error;
use serde_json::{json, Value};

use moqui_llm::browser::BrowserSize;

use super::{failed, lock, refused, Answer, Session};

/// The script a page is made ready with.
const SCRIPT: &str =
    include_str!("../../../../runtime/components/base/webroot/screen/webroot/js/WebrootAssistCover.js");
/// How long one capture may take.
const SHOT_WAIT: Duration = Duration::from_secs(15);
/// The most CSS pixels of a whole page's height, as a multiple of its width: more could not be read at the size a model takes.
const FULL_TIMES: f64 = 3.0;
/// How often what may be shown is looked at again when the page changed while its picture was taken.
const TRIES: usize = 3;
/// How often the text is looked through for secrets, each time with those found before covered.
const ROUNDS: usize = 12;

/// The browser of a page's user, beside its size.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct UserView {
    pub(crate) dark: bool,
    /// A locale as a browser names it (`es-MX`), or empty.
    pub(crate) locale: String,
    /// An IANA time zone, or empty.
    pub(crate) time_zone: String,
}

/// Run in every page of a user's session before its own scripts: no socket, stream or service worker. The server refuses
/// the session's sockets too; this keeps the page from asking again and again.
const ALONE: &str = r"(() => {
  const closed = class extends EventTarget {
    constructor() {
      super();
      this.readyState = 3;
      setTimeout(() => { const event = new Event('close'); if (this.onclose) this.onclose(event); this.dispatchEvent(event); }, 0);
    }
    send() {}
    close() {}
  };
  for (const name of ['WebSocket', 'EventSource']) Object.defineProperty(window, name, { value: closed, configurable: false });
  try { delete Navigator.prototype.serviceWorker; } catch (_) {}
})()";

/// A part of the page's window, in CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Clip {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

impl Clip {
    /// From `{x, y, width, height}`; none when it has no area.
    pub(crate) fn of(value: &Value) -> Option<Self> {
        let side = |name: &str| value.get(name).and_then(Value::as_f64).filter(|side| side.is_finite());
        let clip = Self {
            x: side("x")?.max(0.0),
            y: side("y")?.max(0.0),
            width: side("width")?,
            height: side("height")?,
        };
        (clip.width >= 1.0 && clip.height >= 1.0).then_some(clip)
    }
}

impl Session {
    /// The content tab as the user's own browser: its colors, language and time zone, alone.
    pub(super) async fn as_user(&self, user: &UserView) -> Result<(), Error> {
        self.page_call("Page.addScriptToEvaluateOnNewDocument", json!({ "source": ALONE }))
            .await?;
        self.page_call("Network.setBypassServiceWorker", json!({ "bypass": true }))
            .await?;
        self.colors(user.dark).await?;
        self.page_call("Emulation.setScrollbarsHidden", json!({ "hidden": true }))
            .await?;
        // a locale or a time zone the browser does not know leaves its own
        for (method, name, value) in [
            ("Emulation.setLocaleOverride", "locale", user.locale.replace('-', "_")),
            ("Emulation.setTimezoneOverride", "timezoneId", user.time_zone.clone()),
        ] {
            if !value.is_empty() {
                if let Err(err) = self.page_call(method, json!({ name: value })).await {
                    tracing::debug!("{method} of {value}: {err}");
                }
            }
        }
        Ok(())
    }

    /// The content tab at `size`.
    pub(crate) async fn resize(&self, size: BrowserSize) -> Result<(), (&'static str, String)> {
        if *lock(&self.size) != size {
            self.apply_size(size).await.map_err(failed)?;
        }
        Ok(())
    }

    /// Light or dark as the system's colors.
    pub(crate) async fn colors(&self, dark: bool) -> Result<(), Error> {
        self.page_call(
            "Emulation.setEmulatedMedia",
            json!({ "features": [
                { "name": "prefers-color-scheme", "value": if dark { "dark" } else { "light" } },
                { "name": "prefers-reduced-motion", "value": "reduce" },
            ] }),
        )
        .await
        .map(|_| ())
    }

    /// The `browser` tool's `screenshot`: people in the call watch the tab, so it is changed only where something on it
    /// must be covered, for as long as the capture takes.
    pub(super) async fn screenshot(&self, reference: Option<&str>, full: bool, side: u32) -> Answer {
        let full = full && reference.is_none();
        let clip = match reference {
            Some(reference) => {
                let object = self.element(reference).await?;
                let at = self
                    .call_on(
                        &object,
                        "function () { this.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'instant' }); \
                         const r = this.getBoundingClientRect(), x = Math.max(0, r.left - 12), y = Math.max(0, r.top - 12); \
                         return { x, y, width: Math.min(innerWidth, r.right + 12) - x, \
                         height: Math.min(innerHeight, r.bottom + 12) - y }; }",
                        &[],
                    )
                    .await?;
                Some(Clip::of(&at).ok_or_else(|| refused(format!("{reference} is not shown on the page")))?)
            }
            None => None,
        };
        let (url, title) = self.location().await;
        let mut said = match (reference, full) {
            (Some(reference), _) => format!("a picture of {reference}"),
            (None, true) => "a picture of the whole page".to_string(),
            (None, false) => "a picture of the visible part of the page".to_string(),
        };
        let (shot, left) = if self.internal(&url) {
            let (shot, covered) = self
                .covered(true, clip, full, side)
                .await
                .map_err(|(error, why)| match error {
                    "kept" => refused(format!("the page is kept from agents: {why}")),
                    "unproved" => refused(why),
                    _ => (error, why),
                })?;
            (shot, covered["left"].clone())
        } else {
            (self.capture(clip, full, side).await?, Value::Null)
        };
        if let Some(cut) = shot.get("cut").and_then(Value::as_i64) {
            said.push_str(&format!(", cut at {cut} pixels of its height"));
        }
        let left: Vec<&str> = left
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if !left.is_empty() {
            said.push_str(&format!("; the gray blocks are kept from agents: {}", left.join(", ")));
        }
        Ok(json!({
            "text": format!("{said}\nurl: {url}\ntitle: {title}"), "url": url, "title": title,
            "internal": self.internal(&url), "png": shot["png"],
        }))
    }

    /// A capture with what may not go to AI hidden, and what the page said of it (`{left, screens, path}`). The page is
    /// looked at again after the capture: when it changed to something it may not show, the picture is dropped and taken
    /// again.
    ///
    /// # Errors
    ///
    /// `kept` when the page is kept from agents as a whole, `unproved` when what may be shown could not be told.
    pub(crate) async fn covered(
        &self,
        loose: bool,
        clip: Option<Clip>,
        full: bool,
        side: u32,
    ) -> Result<(Value, Value), (&'static str, String)> {
        // a capture of what is below the window makes the window small and large again for a moment: the page draws itself
        // for it, after it was looked at. So the window is made as high as the page first, and is captured as it is then
        let was = *lock(&self.size);
        let cut = match full {
            false => None,
            true => match self.as_high_as_the_page().await {
                Ok(cut) => Some(cut),
                Err(why) => {
                    let _ = self.resize(was).await;
                    return Err(why);
                }
            },
        };
        let result = self.covered_once(loose, clip, full, side).await;
        // a presenter's tab goes on being watched, however this ended
        if loose {
            let _ = self.run("window.moquiPicture && moquiPicture.uncover()").await;
        }
        if full {
            self.resize(was).await?;
            if let Some((_, top)) = cut {
                let _ = self
                    .run(&format!("window.scrollTo({{ top: {top}, behavior: 'instant' }})"))
                    .await;
            }
        }
        result.map(|(mut shot, covered)| {
            if let Some(cut) = cut.and_then(|(cut, _)| cut) {
                shot["cut"] = json!(cut);
            }
            (shot, covered)
        })
    }

    /// The window made as high as its page, up to a bound, with what is drawn for it waited for: the height it was cut
    /// at, if it was, and how far the page was scrolled.
    async fn as_high_as_the_page(&self) -> Result<(Option<f64>, f64), (&'static str, String)> {
        self.prepare().await?;
        let size = *lock(&self.size);
        let page = self
            .run("({ height: document.documentElement.scrollHeight, top: window.scrollY })")
            .await?;
        let number = |name: &str| page[name].as_f64().unwrap_or(0.0);
        let most = (f64::from(size.width) * FULL_TIMES).max(f64::from(size.height)).round();
        let height = number("height").clamp(f64::from(size.height), most);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped
        self.resize(BrowserSize {
            height: height as u32,
            ..size
        })
        .await?;
        self.run("window.scrollTo({ top: 0, behavior: 'instant' })").await?;
        // a page that cannot say when it is drawn is told of by the covers
        let _ = self.run("moquiPicture.ready(4000)").await;
        Ok(((number("height") > most).then_some(most), number("top")))
    }

    async fn covered_once(
        &self,
        loose: bool,
        clip: Option<Clip>,
        full: bool,
        side: u32,
    ) -> Result<(Value, Value), (&'static str, String)> {
        const UNTOLD: &str = "what of this page may be shown to an agent could not be told, so no picture was taken";
        let untold = |why: String| {
            tracing::warn!("a picture was not taken: {why}");
            ("unproved", UNTOLD.to_string())
        };
        let kept = |page: &Value| {
            page["none"]
                .as_str()
                .filter(|why| !why.is_empty())
                .map(|why| ("kept", why.to_string()))
        };
        self.prepare().await?;
        let mut wrong = Value::Null;
        let (mut tries, mut rounds) = (0, 0);
        while tries < TRIES && rounds < ROUNDS {
            rounds += 1;
            let covered = self
                .run(&format!("moquiPicture.cover({loose}, {full})"))
                .await
                .map_err(|(_, why)| untold(why))?;
            if let Some(kept) = kept(&covered) {
                return Err(kept);
            }
            // the secrets in the text that shows, by the rule of the server for a page's text: their elements are covered too,
            // and the text is looked at again, until there is none
            let spans = self.secrets_in(&covered);
            if !spans.is_empty() {
                let held = self
                    .run(&format!("moquiPicture.hold({})", json!(spans)))
                    .await
                    .map_err(|(_, why)| untold(why))?;
                if held != true {
                    return Err(untold("a secret in the text has no place on the page".to_string()));
                }
                continue;
            }
            tries += 1;
            if covered["ok"] != true {
                wrong = covered["wrong"].clone();
                continue;
            }
            let shot = self.capture(clip, false, side).await?;
            let after = self
                .run(&format!("moquiPicture.check({loose})"))
                .await
                .map_err(|(_, why)| untold(why))?;
            if let Some(kept) = kept(&after) {
                return Err(kept);
            }
            if !self.secrets_in(&after).is_empty() {
                wrong = json!("a secret came into the text");
            } else if after["ok"] == true && after["path"] == covered["path"] {
                return Ok((shot, after));
            } else {
                wrong = after["wrong"].clone();
            }
        }
        Err(untold(format!("the page went on changing: {wrong}")))
    }

    /// The secrets in the text a page gave (`cover`, `check`); all of it when it gave none.
    pub(super) fn secrets_in(&self, page: &Value) -> Vec<(usize, usize)> {
        match page["text"].as_str() {
            Some(text) => moqui_llm::picture::secret_spans(text, &self.redact_keys),
            None => vec![(0, usize::MAX)],
        }
    }

    /// Go to `path` of the server's own.
    pub(crate) async fn open_own(&self, path: &str) -> Result<(), (&'static str, String)> {
        let url = self.resolve(path)?;
        self.navigate(&url).await
    }

    /// Put [`SCRIPT`] in the page, once.
    pub(crate) async fn prepare(&self) -> Result<(), (&'static str, String)> {
        self.page_call("Runtime.evaluate", json!({ "expression": SCRIPT }))
            .await
            .map(|_| ())
            .map_err(failed)
    }

    /// Evaluate `expression` in the page itself and wait for what it comes to.
    pub(crate) async fn run(&self, expression: &str) -> Result<Value, (&'static str, String)> {
        let out = self
            .page_call(
                "Runtime.evaluate",
                json!({ "expression": expression, "awaitPromise": true, "returnByValue": true }),
            )
            .await
            .map_err(failed)?;
        if let Some(thrown) = out.get("exceptionDetails") {
            let text = thrown.pointer("/exception/description").and_then(Value::as_str);
            return Err(failed(format!("the page threw {}", text.unwrap_or("an error"))));
        }
        Ok(out.pointer("/result/value").cloned().unwrap_or(Value::Null))
    }

    /// `Page.captureScreenshot`: `clip` of the window, the window, or the whole page (`full`), scaled down so that its long
    /// side is at most `side` pixels. `{png, width, height}`, and `cut` when a whole page was longer.
    pub(crate) async fn capture(&self, clip: Option<Clip>, full: bool, side: u32) -> Answer {
        let size = *lock(&self.size);
        let metrics = self
            .page_call("Page.getLayoutMetrics", json!({}))
            .await
            .map_err(failed)?;
        let number = |path: &str| metrics.pointer(path).and_then(Value::as_f64).unwrap_or(0.0);
        let (top, left) = (number("/cssVisualViewport/pageY"), number("/cssVisualViewport/pageX"));
        let (mut area, mut cut) = (
            clip.unwrap_or(Clip {
                x: 0.0,
                y: 0.0,
                width: f64::from(size.width),
                height: f64::from(size.height),
            }),
            None,
        );
        if full && clip.is_none() {
            let window = f64::from(size.width);
            area.width = number("/cssContentSize/width").clamp(window, window * 2.0);
            let height = number("/cssContentSize/height").max(f64::from(size.height));
            let most = (area.width * FULL_TIMES).max(f64::from(size.height)).round();
            area.height = height.min(most);
            cut = (height > most).then_some(most);
        } else {
            // the clip is of the document
            area.x += left;
            area.y += top;
        }
        let device = f64::from(size.scale);
        let scale = (f64::from(side) / (area.width.max(area.height) * device)).min(1.0);
        let shot = self
            .connection
            .call(
                Some(&self.page),
                "Page.captureScreenshot",
                json!({ "format": "png", "captureBeyondViewport": full, "clip": {
                    "x": area.x, "y": area.y, "width": area.width, "height": area.height, "scale": scale } }),
                SHOT_WAIT,
            )
            .await
            .map_err(failed)?;
        let png = shot
            .get("data")
            .filter(|data| data.as_str().is_some_and(|data| !data.is_empty()))
            .ok_or_else(|| failed("the browser gave no picture"))?;
        let pixels = |side: f64| (side * scale * device).round();
        Ok(json!({ "png": png, "width": pixels(area.width), "height": pixels(area.height), "cut": cut }))
    }
}
