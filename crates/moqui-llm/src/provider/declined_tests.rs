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
//! Why a model declined, as Claude says it (`stop_details`), streamed and in a whole body.

use serde_json::json;

use super::anthropic::AnthropicDecoder;
use super::{Assembler, Declined, Decoder, Finish};

#[test]
fn a_refusal_keeps_its_category_and_its_words() {
    let details = json!({"type": "refusal", "category": "cyber", "explanation": "This may harm a system."});
    let expected = Some(Declined {
        category: Some("cyber".to_string()),
        explanation: Some("This may harm a system.".to_string()),
    });
    let mut streamed = Vec::new();
    let mut decoder = AnthropicDecoder::default();
    for (event, data) in [
        (
            "message_delta",
            json!({"type": "message_delta", "delta": {"stop_reason": "refusal", "stop_details": details}}),
        ),
        ("message_stop", json!({"type": "message_stop"})),
    ] {
        let frame = super::sse::Frame {
            event: Some(event.to_string()),
            data: data.to_string(),
            id: None,
        };
        decoder.frame(&frame, &mut streamed);
    }
    let target = crate::registry::Target {
        endpoint: crate::conf::EndpointConf::new(
            "e",
            crate::conf::ProtocolId::AnthropicMessages,
            "https://fixture.llm.test/",
        ),
        model: crate::conf::ModelConf::new("m", "e", "model-1"),
        reasoning: crate::conf::ReasoningLevel::None,
        feature: None,
        fell_back_from: None,
    };
    let mut whole = Vec::new();
    let body = json!({"content": [], "stop_reason": "refusal", "stop_details": details});
    AnthropicDecoder::default().body(&body, &mut whole);
    for events in [streamed, whole] {
        let mut assembler = Assembler::new();
        events.iter().for_each(|event| assembler.add(event));
        let reply = assembler.finish(&target);
        assert_eq!((reply.finish, reply.declined), (Finish::Refusal, expected.clone()));
    }
}
