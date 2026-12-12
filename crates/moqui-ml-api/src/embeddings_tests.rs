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

use serde_json::json;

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

/// The input's bounds, on the request's path and the engine's: the count of inputs, an input's characters (or tokens),
/// and the characters in all.
#[test]
fn the_input_is_bounded_on_every_path() {
    let many = json!(vec!["a"; MAX_INPUTS + 1]);
    let long = json!(["x".repeat(MAX_INPUT_CHARS + 1)]);
    let tokens = json!(vec![1; MAX_INPUT_CHARS + 1]);
    let total = json!(vec![
        "x".repeat(MAX_INPUT_CHARS);
        MAX_PROMPT_CHARS / MAX_INPUT_CHARS + 1
    ]);
    for input in [&many, &long, &tokens, &total] {
        assert_eq!(check_input(input).unwrap_err().param.as_deref(), Some("input"));
        assert_eq!(read(&json!({"input": input})).unwrap_err().status, 400);
        let body = json!({"model": "m", "input": input}).to_string();
        let refused = crate::request::prepare(crate::request::Kind::Embeddings, body.as_bytes()).unwrap_err();
        assert_eq!(refused.param.as_deref(), Some("input"), "{refused}");
    }
    assert!(check_input(&json!(vec!["a"; MAX_INPUTS])).is_ok());
    assert!(check_input(&json!([[1, 2], [3]])).is_ok());
}
