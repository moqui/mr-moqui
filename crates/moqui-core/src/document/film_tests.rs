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

use std::sync::Arc;

use super::*;

fn frame(at: u64) -> Value {
    let mut frame = moqui_lib::object::ValueMap::default();
    frame.insert("atMs".to_string(), from_json(&json!(at)));
    frame.insert("content".to_string(), Value::Bytes(at.to_string().into_bytes()));
    Value::Map(frame)
}

fn told(frames: &[u64], rest: &Json) -> Told {
    let Value::Map(rest) = from_json(rest) else {
        unreachable!()
    };
    let mut told: Told = rest.into_iter().collect();
    told.insert(
        "frameList".to_string(),
        Value::List(frames.iter().map(|at| frame(*at)).collect()),
    );
    told
}

fn page(request: Json, told: Told) -> Result<ResultPage> {
    let mut doc = opened(&Film::default(), &request, Arc::new(|| false))?;
    lay(&mut doc, told)?;
    page::finish(&mut doc, &request, "v")
}

fn words() -> Json {
    json!({"hasVideo":true,"hasAudio":true,"durationMs":60_000,"wordsKind":"subtitles","lineList":[
        {"startMs":1000,"endMs":2000,"text":"Good morning."},
        {"startMs":2500,"endMs":4000,"text":"The pump is broken."},
        {"startMs":50_000,"endMs":52_000,"text":"It runs again."}]})
}

#[test]
fn pictures_and_words_go_by_their_times() {
    let read = page(
        json!({"range":{"timeMs":[900, 60_000]}}),
        told(&[880, 30_000], &words()),
    )
    .unwrap();
    let at: Vec<Json> = read.result["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part["at"]["timeMs"].clone())
        .collect();
    // the first frame is from before the part, and a pause parts what is said
    assert_eq!(
        at,
        [
            json!([900, 901]),
            json!([1000, 4000]),
            json!([30_000, 30_001]),
            json!([50_000, 52_000])
        ]
    );
    assert_eq!(read.result["parts"][0]["image"], 1);
    assert_eq!(
        read.result["parts"][1]["text"],
        "0:01 Good morning.\n0:02 The pump is broken."
    );
    assert_eq!(read.result["parts"][2]["image"], 2);
    let names: Vec<&str> = read.images.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["At 0:00", "At 0:30"]);
    assert_eq!(read.images[1].1, b"30000");
    assert_eq!(read.result["views"], json!(["image", "transcript"]));
    // never all of a film
    assert_eq!(read.result["coverage"]["complete"], false);
}

#[test]
fn pictures_alone_say_that_there_are_words() {
    let read = page(json!({"view":"image"}), told(&[30_000], &words())).unwrap();
    assert_eq!(read.result["parts"].as_array().unwrap().len(), 1);
    assert!(read.result["warnings"].to_string().contains("Something is said"));
}

#[test]
fn a_search_finds_a_line_and_its_time() {
    let found = page(json!({"op":"search","query":"PUMP"}), told(&[], &words())).unwrap();
    assert_eq!(found.result["parts"].as_array().unwrap().len(), 1);
    assert_eq!(found.result["parts"][0]["at"]["timeMs"], json!([2500, 4000]));
}

#[test]
fn a_film_that_cannot_be_shown_or_heard_says_why() {
    let silent = json!({"hasVideo":true,"hasAudio":true});
    let why = |request: Json, told: Told| page(request, told).unwrap_err();
    assert_eq!(
        why(json!({"view":"image","vision":false}), told(&[], &silent)),
        "needsVision"
    );
    assert_eq!(why(json!({"vision":false}), told(&[], &silent)), "needsVision");
    assert_eq!(why(json!({"view":"transcript"}), told(&[], &silent)), "needsTranscript");
    assert_eq!(why(json!({"view":"rows"}), told(&[], &silent)), "invalidView");
    assert_eq!(
        why(json!({"range":{"lines":[1, 2]}}), told(&[], &silent)),
        "invalidRange"
    );
    assert_eq!(
        why(json!({}), told(&[], &json!({"reasonCode":"featureOff"}))),
        "featureOff"
    );
    let heard = json!({"wordsKind":"subtitles","lineList":[{"startMs":1,"endMs":2,"text":"Hello"}]});
    assert_eq!(why(json!({"view":"image"}), told(&[], &heard)), "featureOff");
    let info = page(json!({"op":"info","vision":false}), told(&[], &words())).unwrap();
    assert_eq!(info.result["outline"][0]["lengthMs"], 60_000);
    assert_eq!(info.result["outline"][0]["words"], "subtitles");
}
