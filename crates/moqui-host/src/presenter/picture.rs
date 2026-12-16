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

//! Pictures of pages as their user ([`moqui_llm::picture`]), on the node: the sign-in key made for one, the browser that
//! takes it, and the end of its web session. The browser is a worker's where one is connected on this machine
//! (`calls/presenter`; a link to another machine is in the clear, and the key is the user's own), else this node's own Chromium, the one PDF uses, started for the picture and gone after it (`browser_worker/picture.rs`).

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use moqui_core::context::ExecutionContext;
use moqui_lib::sync::Abort;
use moqui_llm::picture::{PagePicture, PagePictures, PageRequest, PictureError};
use serde_json::{json, Value as Json};
use tokio::sync::Semaphore;

use crate::browser_worker::picture as worker;

/// How long a worker may take to answer: a turn, and the picture.
const WORKER_WAIT: Duration = Duration::from_secs(80);

/// The pictures this node takes at once with its own Chromium.
static TURNS: Semaphore = Semaphore::const_new(worker::AT_ONCE);

/// The provider of [`moqui_llm::picture`].
pub(crate) struct Pictures;

impl PagePictures for Pictures {
    fn take(&self, request: &PageRequest) -> Result<PagePicture, PictureError> {
        let failed = |err: &dyn std::fmt::Display| PictureError::Failed(err.to_string());
        let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
            .ok_or_else(|| PictureError::Failed("no execution context is entered".to_string()))?;
        let link = super::presenter().and_then(|presenter| presenter.links.near());
        let binary = match &link {
            Some(_) => None,
            None => Some(
                crate::chromium::find_test_browser(Some(factory.runtime_dir()), "").map_err(|why| {
                    tracing::info!("no picture of a page: {why}");
                    PictureError::NoBrowser("it has no Chromium".to_string())
                })?,
            ),
        };
        let id = moqui_core::user::random_string(16).map_err(|err| failed(&err))?;
        let mark = moqui_core::user::picture_mark(&id);
        // a read tool runs in the read fence: the key and the end of its session are the server's own rows
        let lifted = moqui_core::entity::fence::lift();
        let key = moqui_core::user::make_presenter_key(&request.user_id, &mark).map_err(|err| failed(&err))?;
        drop(lifted);
        let _ends = Ends {
            user_id: &request.user_id,
            mark: &mark,
        };
        let message = json!({
            "type": "picture",
            "picture": id,
            "size": request.size.to_json(),
            "origins": [super::server_origin()],
            "certPins": super::server_pins(&factory),
            "signIn": { "path": "/presenter/signin", "key": key },
            "home": browser_path(&request.path),
            "view": request.view,
            "side": request.side,
            "looks": request.looks.iter().map(|look| json!({ "size": look.size.to_json(), "dark": look.dark })).collect::<Vec<_>>(),
            "redactKeys": request.redact_keys,
        });
        let stop = request.stop.clone();
        let answer = match (link, binary) {
            (Some(link), _) => {
                let reply = crate::edge::block_on(async move {
                    let told = Arc::clone(&link);
                    tokio::select! {
                        reply = link.request(message, WORKER_WAIT) => reply.map_err(PictureError::Failed),
                        () = stopped(stop) => {
                            told.tell(&json!({ "type": "stop", "picture": id }));
                            Err(PictureError::Stopped)
                        }
                    }
                })
                .map_err(|err| failed(&err))??;
                if reply["ok"] != true {
                    let text = |name: &str| reply[name].as_str().unwrap_or_default().to_string();
                    return Err(refusal(&text("error"), text("message")));
                }
                reply
            }
            (None, Some(binary)) => {
                let temp = factory.runtime_dir().join("tmp");
                crate::edge::block_on(async move {
                    let taken = async {
                        let _turn = worker::turn(&TURNS).await?;
                        worker::take(&binary, &temp, &message).await
                    };
                    // left half way, its browser is killed
                    tokio::select! {
                        answer = taken => answer,
                        () = stopped(stop) => Err(("stopped", String::new())),
                    }
                })
                .map_err(|err| failed(&err))?
                .map_err(|(error, why)| refusal(error, why))?
            }
            (None, None) => return Err(PictureError::NoBrowser("it has no Chromium".to_string())),
        };
        picture_of(&answer).ok_or_else(|| PictureError::Failed("the browser gave no picture".to_string()))
    }
}

/// Ready once `stop` says so.
async fn stopped(stop: Abort) {
    while !stop.is_aborted() {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The web session of a picture ends with it, however it went; one whose server is gone ends by its time.
struct Ends<'a> {
    user_id: &'a str,
    mark: &'a str,
}

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        let _lifted = moqui_core::entity::fence::lift();
        if let Err(err) = moqui_core::user::end_marked_sessions(self.user_id, self.mark) {
            tracing::error!("the web session of a picture was not ended, it ends by its time: {err}");
        }
    }
}

/// The path a browser opens for a screen path: the app client's.
fn browser_path(path: &str) -> String {
    match path.strip_prefix("/apps") {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '?']) => format!("/qapps{rest}"),
        _ => path.to_string(),
    }
}

fn refusal(error: &str, why: String) -> PictureError {
    match error {
        "kept" => PictureError::Kept(why),
        "unproved" => PictureError::Unproved(why),
        "busy" => PictureError::Busy,
        "unopened" => PictureError::Unopened(why),
        "stopped" => PictureError::Stopped,
        "sandbox" => PictureError::NoBrowser(why),
        _ => PictureError::Failed(why),
    }
}

/// The PNG of a worker's answer, when it has one.
pub(super) fn bytes_of(answer: &Json) -> Option<Vec<u8>> {
    decoded(answer.get("png")?)
}

fn decoded(png: &Json) -> Option<Vec<u8>> {
    let png = png.as_str()?;
    base64::engine::general_purpose::STANDARD
        .decode(png)
        .ok()
        .filter(|bytes| !bytes.is_empty())
}

fn picture_of(answer: &Json) -> Option<PagePicture> {
    let text = |name: &str| answer[name].as_str().unwrap_or_default().to_string();
    let list = |name: &str| -> Vec<String> {
        let items = answer[name].as_array().into_iter().flatten();
        items.filter_map(Json::as_str).map(str::to_string).collect()
    };
    Some(PagePicture {
        bytes: bytes_of(answer)?,
        more: answer["more"]
            .as_array()
            .into_iter()
            .flatten()
            .map(decoded)
            .collect::<Option<_>>()?,
        path: text("path"),
        title: text("title"),
        screens: list("screens"),
        left: list("left"),
        fields: list("fields"),
        missing: list("missing"),
        found: answer["found"] == true,
    })
}
