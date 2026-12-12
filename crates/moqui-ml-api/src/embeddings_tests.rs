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
