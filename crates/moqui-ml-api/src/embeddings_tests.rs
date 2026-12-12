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

use serde_json::{json, Value as Json};

use super::*;

/// An embeddings request's input and encoding read, its dimensions held to the model's, and OpenAI's list written as
/// floats or base64.
#[test]
fn embeddings_are_read_and_written() {
    let ask = read(&json!({"input": ["a", "b"], "encoding_format": "base64", "dimensions": 2})).unwrap();
    assert_eq!((ask.texts.len(), ask.base64), (2, true));
    assert!(check_dimensions(&ask, 2, "m").is_ok());
    let refused = check_dimensions(&ask, 3, "m").unwrap_err();
    assert!(refused.message.contains("3 dimensions"), "{refused}");
    for body in [
        json!({"input": "a", "encoding_format": "int8"}),
        json!({"input": [1, 2]}),
        json!({"input": []}),
    ] {
        assert_eq!(read(&body).unwrap_err().status, 400, "{body}");
    }
    let floats = answer("m", vec![vec![1.0, 0.5]], false, 4);
    assert_eq!(floats["data"][0]["embedding"], json!([1.0, 0.5]));
    assert_eq!(floats["usage"], json!({"prompt_tokens": 4, "total_tokens": 4}));
    let packed = answer("m", vec![vec![1.0]], true, 1);
    assert_eq!(packed["data"][0]["embedding"], "AACAPw==");
}

/// The count of inputs holds on every path (OpenAI's own limit); an input's size and the size of all of them are the
/// built-in engine's alone (read), so an endpoint's pass-through (prepare) is held only to its own server's.
#[test]
fn the_input_is_bounded_on_its_paths() {
    let prepared = |input: &Json| {
        let body = json!({"model": "m", "input": input}).to_string();
        crate::request::prepare(crate::request::Kind::Embeddings, body.as_bytes())
    };
    let many = json!(vec!["a"; MAX_INPUTS + 1]);
    assert_eq!(check_count(&many).unwrap_err().param.as_deref(), Some("input"));
    assert_eq!(
        read(&json!({"input": many})).unwrap_err().param.as_deref(),
        Some("input")
    );
    assert_eq!(prepared(&many).unwrap_err().param.as_deref(), Some("input"));
    let long = json!(["x".repeat(MAX_INPUT_CHARS + 1)]);
    let total = json!(vec![
        "x".repeat(MAX_INPUT_CHARS);
        MAX_PROMPT_CHARS / MAX_INPUT_CHARS + 1
    ]);
    for input in [&long, &total] {
        let refused = read(&json!({"input": input})).unwrap_err();
        assert_eq!(refused.param.as_deref(), Some("input"), "{refused}");
        assert!(prepared(input).is_ok(), "an endpoint's limits are its own");
    }
    // token lists: an input's tokens, and their count in the total
    let tokens = json!(vec![1; MAX_INPUT_CHARS + 1]);
    let refused = check_input(&tokens).unwrap_err();
    assert!(refused.message.contains("tokens"), "{refused}");
    let token_lists = json!(vec![vec![1; MAX_INPUT_CHARS]; MAX_PROMPT_CHARS / MAX_INPUT_CHARS + 1]);
    assert!(check_input(&token_lists).is_err());
    assert!(prepared(&tokens).is_ok());
    assert!(check_input(&json!(vec!["a"; MAX_INPUTS])).is_ok());
    assert!(check_input(&json!([[1, 2], [3]])).is_ok());
}
