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
        &json!({"model": " r ", "query": "orders", "documents": ["a", {"text": "b"}, "c"], "top_n": 2,
        "return_documents": true}),
    )
    .unwrap();
    assert_eq!(
        (rerank.model.as_str(), rerank.documents.len(), rerank.top_n),
        ("r", 3, Some(2))
    );
    assert_eq!(rerank.prompt_chars, 9);
    let answer = answer("r", &rerank, &[0.1, 0.9, 0.5], 12).unwrap();
    assert_eq!(
        answer["results"],
        json!([{"index": 1, "relevance_score": 0.9_f32, "document": {"text": "b"}},
            {"index": 2, "relevance_score": 0.5_f32, "document": {"text": "c"}}])
    );
    assert_eq!(answer["usage"]["total_tokens"], 12);
    for (body, param) in [
        (json!({"query": "q", "documents": ["a"]}), "model"),
        (json!({"model": "r", "query": " ", "documents": ["a"]}), "query"),
        (
            json!({"model": "r", "query": "q".repeat(MAX_QUERY_CHARS + 1), "documents": ["a"]}),
            "query",
        ),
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
        let refused = read(&body).unwrap_err();
        assert_eq!(
            (refused.status, refused.param.as_deref()),
            (400, Some(param)),
            "{refused}"
        );
    }
}

/// A score JSON cannot hold is written finite (an infinity as the largest number of its sign) and a NaN, no score,
/// ranks after every number, even a negative infinity, and is written as the lowest; scores that are not one a document
/// are the engine's 500, not a panic.
#[test]
fn scores_are_written_finite_and_one_a_document() {
    let rerank = read(&json!({"model": "r", "query": "q", "documents": ["a", "b", "c", "d"]})).unwrap();
    let answer = answer("r", &rerank, &[f32::NAN, -0.5, f32::INFINITY, f32::NEG_INFINITY], 4).unwrap();
    assert_eq!(
        answer["results"],
        json!([{"index": 2, "relevance_score": f32::MAX}, {"index": 1, "relevance_score": -0.5_f32},
            {"index": 3, "relevance_score": f32::MIN}, {"index": 0, "relevance_score": f32::MIN}])
    );
    // NaNs of either sign keep the request's order among themselves
    let nans = super::answer("r", &rerank, &[-f32::NAN, f32::NAN, 0.5, -f32::NAN], 4).unwrap();
    let order: Vec<u64> = nans["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["index"].as_u64().unwrap())
        .collect();
    assert_eq!(order, [2, 0, 1, 3]);
    let short = super::answer("r", &rerank, &[0.1], 3).unwrap_err();
    assert_eq!((short.status, short.kind.as_str()), (500, "server_error"));
}
