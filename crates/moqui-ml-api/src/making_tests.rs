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

//! An image request's fields checked and read, and a made image's file and answer.

use super::*;
use crate::request::{prepare, Kind};

fn fields(body: Json) -> Map<String, Json> {
    body.as_object().unwrap().clone()
}

#[test]
fn a_request_is_checked_and_read() {
    let body = json!({"model": "m", "prompt": "A fox", "size": "1024x768", "seed": 7, "n": 1, "output_format": "png"});
    let request = prepare(Kind::Images, body.to_string().as_bytes()).unwrap();
    assert_eq!((request.model.as_str(), request.prompt_chars), ("m", 5));
    let making = Making::of(&request.fields, &[]);
    assert_eq!(
        (making.prompt, making.width, making.height, making.seed),
        ("A fox", Some(1024), Some(768), Some(7))
    );
    // the model's own size
    let auto = fields(json!({"prompt": "A fox", "size": "auto", "seed": null}));
    check_making(&auto).unwrap();
    assert_eq!(Making::of(&auto, &[]).width, None);
}

#[test]
fn what_is_past_a_bound_is_refused_by_its_field() {
    for (body, param) in [
        (json!({}), "prompt"),
        (json!({"prompt": "  "}), "prompt"),
        (json!({"prompt": "a".repeat(MAX_PROMPT_CHARS + 1)}), "prompt"),
        (json!({"prompt": "a", "size": "big"}), "size"),
        (json!({"prompt": "a", "size": "1000x1024"}), "size"),
        (json!({"prompt": "a", "size": "1024x4096"}), "size"),
        (json!({"prompt": "a", "size": "1024x-16"}), "size"),
        (json!({"prompt": "a", "seed": 4_294_967_296_u64}), "seed"),
        (json!({"prompt": "a", "seed": "7"}), "seed"),
        (json!({"prompt": "a", "response_format": "url"}), "response_format"),
        (json!({"prompt": "a", "output_format": "webp"}), "output_format"),
    ] {
        let error = check_making(&fields(body.clone())).unwrap_err();
        assert_eq!((error.status, error.param.as_deref()), (400, Some(param)), "{body}");
    }
    let two = json!({"model": "m", "prompt": "a", "n": 2}).to_string();
    let error = prepare(Kind::Images, two.as_bytes()).unwrap_err();
    assert_eq!(error.param.as_deref(), Some("n"));
    let stream = json!({"model": "m", "prompt": "a", "stream": true}).to_string();
    let error = prepare(Kind::Images, stream.as_bytes()).unwrap_err();
    assert_eq!(error.param.as_deref(), Some("stream"));
}

#[test]
fn a_file_keeps_its_pixels_and_says_that_a_model_made_it() {
    let rgb: Vec<u8> = (0..32 * 16 * 3).map(|at| (at % 251) as u8).collect();
    let mark = Mark {
        model: "a <model> & \"more\"",
        seed: Some(42),
    };
    let file = png(&rgb, 32, 16, &mark).unwrap();
    let mut reader = ::png::Decoder::new(std::io::Cursor::new(&file)).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut pixels).unwrap();
    assert_eq!(pixels, rgb);
    let texts: Vec<(String, String)> = reader
        .info()
        .utf8_text
        .iter()
        .map(|chunk| (chunk.keyword.clone(), chunk.get_text().unwrap()))
        .collect();
    let text = |name: &str| texts.iter().find(|(key, _)| key == name).map(|(_, text)| text.as_str());
    let xmp = text("XML:com.adobe.xmp").unwrap();
    assert!(xmp.contains(SOURCE_TYPE), "{xmp}");
    assert!(xmp.contains("a &lt;model&gt; &amp; &quot;more&quot;"), "{xmp}");
    assert_eq!(text("Seed"), Some("42"));
    assert!(png(&rgb, 32, 32, &mark).is_err(), "too few pixels");

    let jpeg = mark_jpeg(&[0xFF, 0xD8, 0xFF, 0xDB, 0, 2], &mark).unwrap();
    let length = usize::from(u16::from_be_bytes([jpeg[4], jpeg[5]]));
    assert_eq!(
        (&jpeg[..4], &jpeg[4 + length..]),
        (&[0xFF, 0xD8, 0xFF, 0xE1][..], &[0xFF, 0xDB, 0, 2][..])
    );
    assert!(String::from_utf8_lossy(&jpeg[..4 + length]).ends_with("</x:xmpmeta>"));
    assert_eq!(mark_jpeg(&file, &mark), None);
}

#[test]
fn an_answer_has_the_file_its_seed_and_its_usage() {
    let body = answer(b"png", 1024, 768, Some(7), 12);
    assert_eq!(body["data"][0]["b64_json"], "cG5n");
    assert_eq!(
        (&body["data"][0]["seed"], &body["size"]),
        (&json!(7), &json!("1024x768"))
    );
    assert_eq!(
        body["usage"],
        json!({"input_tokens": 12, "output_tokens": 3072, "total_tokens": 3084})
    );
}
