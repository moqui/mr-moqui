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

/// A rerank request of texts or objects with a text, its refusals, and the results best first, the first top_n, with
/// their documents when asked.
#[test]
fn a_rerank_request_is_read_and_answered() {
    let rerank = read(
        json!({"model": " r ", "query": "orders", "documents": ["a", {"text": "b"}, "c"], "top_n": 2,
            "return_documents": true})
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    assert_eq!(
        (rerank.model.as_str(), rerank.documents.len(), rerank.top_n),
        ("r", 3, Some(2))
    );
    assert_eq!(rerank.prompt_chars, 9);
    let answer = answer("r", &rerank, &[0.1, 0.9, 0.5], 12);
    assert_eq!(
        answer["results"],
        json!([{"index": 1, "relevance_score": 0.9_f32, "document": {"text": "b"}},
            {"index": 2, "relevance_score": 0.5_f32, "document": {"text": "c"}}])
    );
    assert_eq!(answer["usage"]["total_tokens"], 12);
    for (body, param) in [
        (json!({"query": "q", "documents": ["a"]}), "model"),
        (json!({"model": "r", "query": " ", "documents": ["a"]}), "query"),
        (json!({"model": "r", "query": "q", "documents": []}), "documents"),
        (json!({"model": "r", "query": "q", "documents": [1]}), "documents"),
        (
            json!({"model": "r", "query": "q", "documents": ["a"], "top_n": 0}),
            "top_n",
        ),
        (
            json!({"model": "r", "query": "q", "documents": ["a"], "rank_fields": []}),
            "rank_fields",
        ),
    ] {
        let refused = read(body.to_string().as_bytes()).unwrap_err();
        assert_eq!(
            (refused.status, refused.param.as_deref()),
            (400, Some(param)),
            "{refused}"
        );
    }
}
