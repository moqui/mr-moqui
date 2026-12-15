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
//! The `vision` probe of `probe#Model` (docs/ai/Assist.md, Models): a small picture with a word and a number in it,
//! which the model is asked to read back. A model that answers without having seen it cannot guess them.

use super::send::{Picture, Pictures};
use super::ImageRef;
use crate::conf::{ProtocolId, ReasoningLevel};
use crate::provider::{ErrorClass, Message, ModelRequest, Reply};
use crate::registry::{Target, Verdict};

/// The picture: black text on white, 320 by 120 pixels.
const PICTURE: &[u8] = include_bytes!("probe.png");
/// What its text says.
const WORD: &str = "harbor";
const NUMBER: &str = "47";

/// Why `target` is not asked: the built-in engine takes no images yet, which is no verdict on the model.
pub fn not_asked(target: &Target) -> Option<&'static str> {
    (target.endpoint.protocol == ProtocolId::Local).then_some("the built-in engine takes no images yet")
}

/// The request: the picture itself, stored nowhere.
pub fn request() -> ModelRequest {
    let image = ImageRef {
        artifact_id: "0".to_string(),
        part_seq: 1,
        name: "probe".to_string(),
        media_type: "image/png".to_string(),
        width: 320,
        height: 120,
        size: PICTURE.len() as u64,
        sha256: moqui_core::resource::blob::blob_id(PICTURE),
        gone: None,
    };
    let mut pictures = Pictures::default();
    pictures.show(&image, Picture::new(&image.media_type, PICTURE));
    ModelRequest {
        history: vec![Message {
            images: vec![image],
            ..Message::user(
                "Write the word and the number you read in the picture, and nothing else. When you see no picture, \
                 answer: none",
            )
        }],
        pictures: Some(pictures),
        reasoning: Some(ReasoningLevel::None),
        max_output: Some(256),
        ..ModelRequest::default()
    }
}

/// What the reply says of the model, with the evidence; `None` when it says nothing of it. A failure is a no only when
/// it names the picture: a wrong no would blind a model that sees.
pub fn judge(reply: &Reply) -> (Option<Verdict>, String) {
    if let Some(error) = reply.finish.error() {
        // a server's own failure too: llama.cpp with no projector answers 500, "image input is not supported"
        let answered = matches!(error.class, ErrorClass::BadRequest | ErrorClass::Server);
        let why = error.to_string().to_ascii_lowercase();
        let refused = answered && ["image", "vision", "multimodal"].iter().any(|word| why.contains(word));
        return (refused.then_some(Verdict::No), format!("the call failed: {error}"));
    }
    let said: String = reply.text.trim().chars().take(120).collect();
    if said.is_empty() {
        return (None, format!("the reply has no text; finish {}", reply.finish.as_str()));
    }
    let text = reply.text.to_ascii_lowercase();
    match (text.contains(WORD), text.contains(NUMBER)) {
        (true, true) => (Some(Verdict::Yes), format!("read the picture: {said}")),
        (false, false) => (Some(Verdict::No), format!("did not read the picture: {said}")),
        _ => (Some(Verdict::Partial), format!("read part of the picture: {said}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{Finish, ProviderError};

    #[test]
    fn a_reply_is_judged_by_what_it_read_and_a_failure_by_what_it_names() {
        let said = |text: &str| {
            judge(&Reply {
                text: text.to_string(),
                finish: Finish::Stop,
                ..Reply::empty()
            })
        };
        assert_eq!(said("Harbor 47").0, Some(Verdict::Yes));
        assert_eq!(said("HARBOR 41").0, Some(Verdict::Partial));
        assert_eq!(said("none").0, Some(Verdict::No));
        assert_eq!(said("").0, None);
        let failed = |class, message: &str| {
            judge(&Reply {
                finish: Finish::Error(ProviderError::new(class, message)),
                ..Reply::empty()
            })
        };
        assert_eq!(
            failed(ErrorClass::Server, "image input is not supported").0,
            Some(Verdict::No)
        );
        assert_eq!(failed(ErrorClass::BadRequest, "Your credit balance is too low").0, None);
        assert_eq!(failed(ErrorClass::Network, "the image server is away").0, None);
    }
}
