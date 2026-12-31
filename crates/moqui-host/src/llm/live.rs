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

//! `GET /assist/live`: the socket of a live conversation with Assist (docs/ai/Assist.md, "Talking"). This file is the
//! transport only; what is said, and for whom, is `moqui_llm::assist::live`.
//!
//! It is checked as a run's event stream is ([`super::sse`]): by origin, then by the session cookie or, for the apps' host,
//! the `login_key` header; the sign-in and `AgentUse` are asked about again each minute. The first frame is
//! `{"type": "start", ...}`; then binary frames are the user's sound (16 kHz mono, 16-bit little-endian) and text frames
//! the page's messages. The binary frame after a `{"type": "picture"}` is a picture's file. To the page, a binary frame is speech: the reply's number (u32, little-endian), then 24 kHz mono
//! sound. A conversation may send no more sound than time passes, and [`TEXTS_PER_MINUTE`] messages; of its pictures those
//! past [`PICTURES_PER_MINUTE`] are left out.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use moqui_core::context::ExecutionContextFactory;
use moqui_llm::assist::live::{self, In, Out, Page, HEAR_RATE};
use serde_json::{json, Value as Json};
use tokio::sync::mpsc;

use super::sse::Opened;
use crate::http::{Closing, HttpState};
use crate::notws::{send_within, take, Bucket, RequestSite};

/// The longest frame of the page's: a picture; and the longest of sound, over a second.
const MAX_FRAME: usize = 512 * 1024;
const MAX_SOUND: usize = 64 * 1024;
const TEXTS_PER_MINUTE: u32 = 240;
const PICTURES_PER_MINUTE: u32 = 90;
/// The conversations one user may begin in a minute.
const STARTS_PER_MINUTE: u32 = 12;
/// How long the page has to say what it wants.
const START_WITHIN: Duration = Duration::from_secs(10);
/// The sound a page may be ahead of the clock, in seconds: what a slow network held back arrives at once.
const AHEAD_SECONDS: f64 = 10.0;
/// The frames that wait for a page that takes them slowly.
const WAITING: usize = 256;

pub(crate) async fn upgrade(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    site: RequestSite,
    Closing(closing): Closing,
    State(state): State<Arc<HttpState>>,
) -> Response {
    let (user_id, opened) = match super::sse::user_of(&state, &headers, &site).await {
        Ok(found) => found,
        Err(response) => return *response,
    };
    static STARTS: OnceLock<Mutex<HashMap<String, Bucket>>> = OnceLock::new();
    if !take(STARTS.get_or_init(Mutex::default), &user_id, STARTS_PER_MINUTE) {
        return crate::http::plain(429, "too many conversations begun; wait a minute");
    }
    let factory = Arc::clone(&state.factory);
    ws.max_message_size(MAX_FRAME)
        .on_upgrade(move |socket| run_socket(socket, factory, user_id, opened, closing))
}

/// The page's first message.
async fn start_of(socket: &mut WebSocket) -> Option<Json> {
    let first = tokio::time::timeout(START_WITHIN, async {
        loop {
            match socket.recv().await? {
                Ok(Message::Text(text)) => return serde_json::from_str::<Json>(text.as_str()).ok(),
                Ok(Message::Ping(_) | Message::Pong(_) | Message::Binary(_)) => {}
                Ok(Message::Close(_)) | Err(_) => return None,
            }
        }
    });
    first.await.ok().flatten().filter(|start| start["type"] == "start")
}

/// Say why, as the page shows it, and close.
async fn end(mut socket: WebSocket, code: u16, end: Json) {
    if send_within(&mut socket, Message::Text(end.to_string().into())).await {
        let reason = end["reason"].as_str().unwrap_or_default().to_string();
        let _ = send_within(
            &mut socket,
            Message::Close(Some(CloseFrame {
                code,
                reason: reason.into(),
            })),
        )
        .await;
    }
}

fn refusal(reason: &str, text: &str) -> Json {
    json!({"type": "end", "reason": reason, "text": text})
}

/// What a page's sound is checked by: no faster than time passes.
struct Clock {
    began: Instant,
    samples: u64,
}

impl Clock {
    fn takes(&mut self, samples: usize) -> bool {
        self.samples += samples as u64;
        let sent = self.samples as f64 / f64::from(HEAR_RATE);
        sent <= self.began.elapsed().as_secs_f64() * 1.05 + AHEAD_SECONDS
    }
}

fn sound(bytes: &[u8]) -> Vec<f32> {
    let (samples, _) = bytes.as_chunks::<2>();
    samples
        .iter()
        .map(|sample| f32::from(i16::from_le_bytes(*sample)) / 32_768.0)
        .collect()
}

/// None for the pieces of a conversation in a call, which has no page.
fn frame(out: Out) -> Option<Message> {
    Some(match out {
        Out::Message(message) => Message::Text(message.to_string().into()),
        Out::Speech { reply, pcm } => {
            let mut bytes = Vec::with_capacity(pcm.len() + 4);
            bytes.extend_from_slice(&u32::try_from(reply).unwrap_or(u32::MAX).to_le_bytes());
            bytes.extend_from_slice(&pcm);
            Message::Binary(bytes.into())
        }
        Out::Piece { .. } | Out::PieceEnd(_) => return None,
    })
}

/// Check the start as the user and begin the conversation on its thread; what it says comes on the receiver, its end
/// last.
async fn begin(
    factory: &Arc<ExecutionContextFactory>,
    user_id: &str,
    start: Json,
) -> Result<(Sender<In>, mpsc::Receiver<Out>), Json> {
    let user = user_id.to_string();
    let ready = crate::worker::on_pool(&Arc::downgrade(factory), move |_| {
        Ok(moqui_core::user::as_user(&user, || live::prepare(&start)))
    })
    .await;
    let ready = match ready {
        Ok(Some(Ok(ready))) => ready,
        Ok(Some(Err(refused))) => return Err(refusal(refused.code, &refused.message)),
        Ok(None) => return Err(refusal("signedOut", "You are not signed in")),
        Err(error) => {
            tracing::warn!("a live conversation was not begun: {error}");
            return Err(refusal("failed", "The conversation could not be started"));
        }
    };
    let (input, hears) = channel();
    let (says, output) = mpsc::channel(WAITING);
    let factory = Arc::clone(factory);
    let spawned = std::thread::Builder::new()
        .name("moqui-live-talk".to_string())
        .spawn(move || {
            let page: Arc<Page> = Arc::new({
                let says = says.clone();
                move |out| says.blocking_send(out).is_ok()
            });
            let end = live::talk(&factory, ready, &hears, &page);
            let _ = says.blocking_send(Out::Message(end));
        });
    match spawned {
        Ok(_) => Ok((input, output)),
        Err(error) => {
            tracing::error!("the thread of a live conversation did not start: {error}");
            Err(refusal("failed", "The conversation could not be started"))
        }
    }
}

/// Whether the socket's user is still signed in with `AgentUse`. A busy pool or a failed read changes nothing.
async fn stands(factory: &Arc<ExecutionContextFactory>, opened: &mut Opened, user_id: &str) -> bool {
    let (mut asked, user_id) = (opened.clone(), user_id.to_string());
    let found = crate::worker::on_pool(&Arc::downgrade(factory), move |factory| {
        let stands = asked
            .stands(factory, &user_id)
            .map_err(|error| moqui_core::context::Error::new(error.message()))?;
        Ok((asked, stands))
    })
    .await;
    match found {
        Ok((asked, stands)) => {
            *opened = asked;
            stands
        }
        Err(error) => {
            tracing::warn!("the sign-in of a live conversation was not checked: {error}");
            true
        }
    }
}

async fn run_socket(
    mut socket: WebSocket,
    factory: Arc<ExecutionContextFactory>,
    user_id: String,
    mut opened: Opened,
    mut closing: tokio::sync::watch::Receiver<bool>,
) {
    static TEXTS: OnceLock<Mutex<HashMap<String, Bucket>>> = OnceLock::new();
    static PICTURES: OnceLock<Mutex<HashMap<String, Bucket>>> = OnceLock::new();
    let Some(start) = start_of(&mut socket).await else {
        return end(socket, 1008, refusal("invalid", "The conversation was not started")).await;
    };
    if !stands(&factory, &mut opened, &user_id).await {
        return end(
            socket,
            1008,
            refusal("forbidden", "Talking with Assist needs the permission AgentUse"),
        )
        .await;
    }
    let (input, mut output) = match begin(&factory, &user_id, start).await {
        Ok(begun) => begun,
        Err(refused) => return end(socket, 1008, refused).await,
    };
    let mut clock = Clock {
        began: Instant::now(),
        samples: 0,
    };
    let mut check = tokio::time::interval(crate::recheck::every());
    check.tick().await;
    let mut picture_next = false;
    // leaving this loop drops `input`, by which the conversation's thread ends
    let ended = loop {
        tokio::select! {
            received = socket.recv() => match received {
                Some(Ok(Message::Binary(bytes))) if std::mem::take(&mut picture_next) => {
                    if take(PICTURES.get_or_init(Mutex::default), &user_id, PICTURES_PER_MINUTE) {
                        let _ = input.send(In::Picture(bytes.to_vec()));
                    }
                }
                Some(Ok(Message::Binary(bytes))) => {
                    if bytes.len() > MAX_SOUND || !clock.takes(bytes.len() / 2) {
                        break (1008, refusal("invalid", "The page sent more sound than there was time for"));
                    }
                    // an ended conversation's own words are still to come on `output`
                    let _ = input.send(In::Sound(sound(&bytes)));
                }
                Some(Ok(Message::Text(text))) => {
                    if !take(TEXTS.get_or_init(Mutex::default), &user_id, TEXTS_PER_MINUTE) {
                        break (1008, refusal("invalid", "The page sent too many messages"));
                    }
                    match serde_json::from_str::<Json>(text.as_str()) {
                        Ok(message) if message["type"] == "picture" => picture_next = true,
                        Ok(message) => {
                            let _ = input.send(In::Message(message));
                        }
                        Err(_) => {}
                    }
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
            },
            said = output.recv() => match said {
                Some(Out::Message(message)) if message["type"] == "end" => break (1000, message),
                Some(out) => {
                    if let Some(frame) = frame(out) {
                        if !send_within(&mut socket, frame).await {
                            return;
                        }
                    }
                }
                // its thread is gone without a word: it panicked
                None => break (1011, refusal("failed", "The conversation failed")),
            },
            _ = check.tick() => {
                if !stands(&factory, &mut opened, &user_id).await {
                    break (1008, refusal("signedOut", "You are not signed in any more"));
                }
            }
            // the guard of wait_for is not Send: drop it inside the arm's own future
            () = async { let _ = closing.wait_for(|stopped| *stopped).await; } => {
                break (1001, refusal("stopping", "The server is stopping"));
            }
        }
    };
    end(socket, ended.0, ended.1).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_may_come_no_faster_than_time_passes() {
        let mut clock = Clock {
            began: Instant::now(),
            samples: 0,
        };
        for _ in 0..9 {
            assert!(clock.takes(HEAR_RATE as usize));
        }
        assert!(!clock.takes(HEAR_RATE as usize * 3));
    }

    #[test]
    fn frames_carry_16_bit_little_endian_sound_and_the_reply_s_number() {
        assert_eq!(sound(&[0, 0x40, 0, 0xC0, 7]), [0.5, -0.5]);
        let out = Out::Speech {
            reply: 3,
            pcm: vec![1, 2],
        };
        assert_eq!(frame(out), Some(Message::Binary(vec![3, 0, 0, 0, 1, 2].into())));
    }
}
