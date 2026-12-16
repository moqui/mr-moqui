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
use crate::provider::{Message, ModelRequest, Reply};
use crate::registry::{Target, Verdict};
use crate::services;

/// The picture: black text on white, 320 by 120 pixels.
const PICTURE: &[u8] = include_bytes!("probe.png");
/// What its text says.
const WORD: &str = "harbor";
const NUMBER: &str = "47";

/// Why `target` is not asked: a model on the built-in engine that sees none now (its vision file is not here, or is
/// turned off), which is no verdict on the model.
pub fn not_asked(target: &Target) -> Option<String> {
    (target.endpoint.protocol == ProtocolId::Local)
        .then(|| crate::local::blind(target))
        .flatten()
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

/// What the reply says of `target`'s model, with the evidence; `None` when it says nothing of it. A no needs a reply the
/// model ended itself, or an error that names the picture: a wrong no would blind a model that sees.
pub fn judge(reply: &Reply, target: &Target) -> (Option<Verdict>, String) {
    if let Some(error) = reply.finish.error() {
        // llama.cpp with no projector: "image input is not supported"
        let refused = services::refused(reply, target, &["image", "vision", "multimodal"]);
        return (refused.then_some(Verdict::No), format!("the call failed: {error}"));
    }
    let said: String = reply.text.trim().chars().take(120).collect();
    let text = reply.text.to_ascii_lowercase();
    let read = [WORD, NUMBER].iter().filter(|part| text.contains(**part)).count();
    if read == 2 {
        return (Some(Verdict::Yes), format!("read the picture: {said}"));
    }
    if said.is_empty() || !services::finished(&reply.finish) {
        return (None, format!("finish {}: {said}", reply.finish.as_str()));
    }
    if read == 1 {
        (Some(Verdict::Partial), format!("read part of the picture: {said}"))
    } else {
        (Some(Verdict::No), format!("did not read the picture: {said}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conf::{EndpointConf, ModelConf};
    use crate::provider::{ErrorClass, Finish, ProviderError};

    #[test]
    fn a_reply_is_judged_by_what_it_read_and_a_failure_by_what_it_names() {
        let target = Target {
            endpoint: EndpointConf::new("e", ProtocolId::ChatCompletions, ""),
            model: ModelConf::new("m", "e", "llama-3.2-11b-vision-instruct"),
            reasoning: ReasoningLevel::None,
            feature: None,
            fell_back_from: None,
        };
        let ended = |text: &str, finish: Finish| {
            judge(
                &Reply {
                    text: text.to_string(),
                    finish,
                    ..Reply::empty()
                },
                &target,
            )
        };
        let said = |text: &str| ended(text, Finish::Stop);
        assert_eq!(said("Harbor 47").0, Some(Verdict::Yes));
        assert_eq!(said("HARBOR 41").0, Some(Verdict::Partial));
        assert_eq!(said("none").0, Some(Verdict::No));
        assert_eq!(said("").0, None);
        assert_eq!(ended("I cannot help with that.", Finish::Refusal).0, None);
        assert_eq!(ended("The picture seems to", Finish::Length).0, None);
        let failed = |class, message: &str| {
            judge(
                &Reply {
                    finish: Finish::Error(ProviderError::new(class, message)),
                    ..Reply::empty()
                },
                &target,
            )
        };
        assert_eq!(
            failed(ErrorClass::Server, "image input is not supported").0,
            Some(Verdict::No)
        );
        assert_eq!(failed(ErrorClass::BadRequest, "Your credit balance is too low").0, None);
        let gone = "model Llama-3.2-11b-vision-instruct does not exist";
        assert_eq!(failed(ErrorClass::BadRequest, gone).0, None);
        assert_eq!(failed(ErrorClass::Network, "the image server is away").0, None);
    }
}
