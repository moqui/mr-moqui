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

fn sounds(pieces: &[[u64; 2]], mut told: Told) -> Told {
    let pieces = pieces.iter().map(|[start, end]| {
        let mut piece = moqui_lib::object::ValueMap::default();
        piece.insert("startMs".to_string(), from_json(&json!(start)));
        piece.insert("endMs".to_string(), from_json(&json!(end)));
        piece.insert("content".to_string(), Value::Bytes(start.to_string().into_bytes()));
        Value::Map(piece)
    });
    told.insert("soundList".to_string(), Value::List(pieces.collect()));
    told
}

#[test]
fn a_model_that_hears_has_the_sound_between_the_pictures() {
    let film = json!({"hasVideo":true,"hasAudio":true,"durationMs":60_000});
    let heard = |request, told| page(request, sounds(&[[0, 30_000], [30_000, 60_000]], told));
    let read = heard(json!({"hearing":true}), told(&[10_000, 50_000], &film)).unwrap();
    let parts = read.result["parts"].as_array().unwrap();
    let kinds: Vec<Json> = parts.iter().map(|part| json!([part["sound"], part["image"]])).collect();
    assert_eq!(
        kinds,
        [json!([1, null]), json!([null, 1]), json!([2, null]), json!([null, 2])]
    );
    assert_eq!(parts[2]["at"]["timeMs"], json!([30_000, 60_000]));
    assert_eq!(read.sounds[1], ("From 0:30 to 1:00".to_string(), b"30000".to_vec()));
    assert!(read.result["views"].to_string().contains("sound"));
    assert!(!read.result["warnings"].to_string().contains("not in writing"));
    // a part to the end
    let read = heard(
        json!({"hearing":true,"range":{"timeMs":[30_000, null]}}),
        told(&[50_000], &film),
    )
    .unwrap();
    assert!(!read.sounds.is_empty() && read.images.len() == 1);
    // its sound alone, also where there are words
    let read = heard(json!({"hearing":true,"view":"sound"}), told(&[], &words())).unwrap();
    assert_eq!(read.result["parts"].as_array().unwrap().len(), 2);
}

#[test]
fn a_sound_that_is_not_given_says_why() {
    let why = |request, about: &Json| page(request, told(&[], about)).err().unwrap();
    let long = json!({"hasVideo":true,"hasAudio":true,"durationMs":301_000});
    let mute = json!({"hasVideo":true,"hasAudio":false,"durationMs":1000});
    let sound = json!({"hearing":true,"view":"sound"});
    assert_eq!(why(json!({"view":"sound"}), &long), "needsHearing");
    assert_eq!(why(sound.clone(), &long), "limit");
    assert_eq!(why(sound, &mute), "invalidView");
    let read = page(json!({"hearing":true}), told(&[1000], &long)).unwrap();
    assert!(read.result["warnings"].to_string().contains("at most 5 minutes"));
    let read = page(json!({}), told(&[1000], &long)).unwrap();
    assert!(!read.result["views"].to_string().contains("sound"));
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
    assert_eq!(why(json!({"range":"all"}), told(&[], &silent)), "invalidRange");
    assert_eq!(
        why(json!({"range":{"timeMs":[null, null]}}), told(&[], &silent)),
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
