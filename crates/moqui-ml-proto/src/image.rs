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

//! The images of a chat request, and those an image model is to edit: what one may be, in one place for every side that takes one (the server before it
//! sends them, the helper's API, the frame's reader, and the engine as it decodes one), and how many tokens it makes.
//!
//! A message's content names an image by its place in the request's list ([`part`]); the bytes cross beside the JSON, as
//! the frame's payload. A sound's file, for a model that hears, is one of the same list, and a video is frames and a
//! sound of it ([`check_parts`]).

use serde_json::{json, Value};

/// The most images of a request.
pub const MAX_IMAGES: usize = 100;
/// The most bytes of one, encoded (a PNG, JPEG, GIF or WebP file).
pub const MAX_IMAGE_BYTES: usize = 20 << 20;
/// The most bytes of a request's images together: as base64 they are within the 32 MiB a chat's body may be to the
/// helper's API, and they cross in one frame ([`crate::frame::MAX_PAYLOAD`]).
pub const MAX_REQUEST_BYTES: usize = 23 << 20;
/// The most pixels one may decode to, and its longest side: what bounds the memory a small file can ask for.
pub const MAX_PIXELS: u64 = 64_000_000;
pub const MAX_SIDE: u32 = 30_000;

/// The side of an image's token in pixels (Qwen4's vision tower: 2 by 2 patches of 16).
pub const TOKEN_SIDE: usize = 32;
/// The fewest and the most tokens an image is sized to unless its model says otherwise, llama.cpp's for the tower: a
/// smaller image is enlarged, a larger one shrunk. A 1920 by 1080 screenshot is whole within them.
pub const MIN_TOKENS: usize = 8;
pub const MAX_TOKENS: usize = 46 * 46;

/// What an error that refuses an image begins with, wherever it is found, so that the request is answered as the
/// caller's mistake and not the engine's failure ([`refusal`]).
pub const REFUSED: &str = "image refused: ";

/// What an error that refuses to make an image as asked begins with (its size), for the same reason ([`making_refusal`]).
pub const MAKING_REFUSED: &str = "image not made as asked: ";

/// What an error says when there is no memory to read an image in now: no fault of the request's, which may be made
/// again.
pub const BUSY: &str = "too many images are being read now: try again in a moment";

/// Whether the images of these sizes may go in one request.
///
/// # Errors
///
/// Which limit they pass.
pub fn check(sizes: impl IntoIterator<Item = usize>) -> Result<(), String> {
    let (mut count, mut total) = (0usize, 0usize);
    for size in sizes {
        count += 1;
        total = total.saturating_add(size);
        if count > MAX_IMAGES {
            return Err(format!("a request has at most {MAX_IMAGES} images"));
        }
        if size == 0 {
            return Err(format!("image {count} is empty"));
        }
        if size > MAX_IMAGE_BYTES {
            return Err(format!(
                "image {count} is {size} bytes; one is at most {MAX_IMAGE_BYTES}"
            ));
        }
        if total > MAX_REQUEST_BYTES {
            return Err(format!(
                "a request's images are at most {MAX_REQUEST_BYTES} bytes together"
            ));
        }
    }
    Ok(())
}

/// Whether an image may be of `width` by `height` pixels.
///
/// # Errors
///
/// It is empty or too large.
pub fn check_size(width: u64, height: u64) -> Result<(), String> {
    check_size_within(width, height, MAX_PIXELS, MAX_SIDE)
}

/// [`check_size`] with limits of one's own.
pub fn check_size_within(width: u64, height: u64, pixels: u64, side: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("the image is empty".to_string());
    }
    let most = u64::from(side);
    if width > most || height > most || width * height > pixels {
        return Err(format!(
            "{width} by {height} pixels is too large: at most {} megapixels, {side} on a side",
            pixels / 1_000_000
        ));
    }
    Ok(())
}

/// The media type of `bytes` by how they begin, where they are an image the engine reads.
pub fn media_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

/// The rows and columns of tokens an image of `width` by `height` pixels is sized to, within `least` and `most` tokens:
/// transformers' `smart_resize` as llama.cpp computes it (in f32, halves to even).
pub fn grid(width: usize, height: usize, least: usize, most: usize) -> (usize, usize) {
    const SIDE: f32 = TOKEN_SIDE as f32;
    const AREA: usize = TOKEN_SIDE * TOKEN_SIDE;
    let most = most.max(1);
    let least = least.min(most);
    let (w, h) = (width as f32, height as f32);
    let nearest = |x: f32| ((x / SIDE).round_ties_even() as usize).max(1);
    let (mut rows, mut cols) = (nearest(h), nearest(w));
    if rows * cols > most {
        let beta = (h * w / (most * AREA) as f32).sqrt();
        let down = |x: f32| ((x / beta / SIDE).floor() as usize).max(1);
        (rows, cols) = (down(h), down(w));
    } else if rows * cols < least {
        let beta = ((least * AREA) as f32 / (h * w)).sqrt();
        let up = |x: f32| ((x * beta / SIDE).ceil() as usize).max(1);
        (rows, cols) = (up(h), up(w));
    }
    // A strip so narrow that its short side was raised to a token can still be over: its long side gives way. The
    // reference has no such bound.
    if rows >= cols {
        (rows.min((most / cols).max(1)), cols)
    } else {
        (rows, cols.min((most / rows).max(1)))
    }
}

/// The tokens of an image of `width` by `height` pixels at the default limits.
pub fn tokens(width: u32, height: u32) -> u64 {
    let (rows, cols) = grid(width.max(1) as usize, height.max(1) as usize, MIN_TOKENS, MAX_TOKENS);
    (rows * cols) as u64
}

/// A part of a message's content: the request's image `index`.
pub fn part(index: usize) -> Value {
    json!({"type": "image", "image": index})
}

/// Whether a message of `messages` has a sound or a video, which few models take.
pub fn has_sound(messages: &Value) -> bool {
    parts(messages).any(|(_, part)| part["type"] == "audio" || part["type"] == "video")
}

/// The content parts of `messages`, each with its message's place.
fn parts(messages: &Value) -> impl Iterator<Item = (usize, &Value)> {
    let messages = messages.as_array().into_iter().flatten().enumerate();
    messages.flat_map(|(at, message)| {
        message["content"]
            .as_array()
            .into_iter()
            .flatten()
            .map(move |p| (at, p))
    })
}

/// Checks the content parts of `messages`, which are a caller's JSON by the time a script has them: one that is an
/// image, or names one, names one of the request's `count` files by its place and is nothing else. So does a sound
/// (`{type: "audio", audio}`), and a video (`{type: "video", frames, audio, every}`) by each of its frames and its
/// sound, if it has one; `every` is the whole seconds between two frames, one by default.
///
/// # Errors
///
/// What the first wrong one is.
pub fn check_parts(messages: &Value, count: usize) -> Result<(), String> {
    let names = |value: &Value| value.as_u64().is_some_and(|index| index < count as u64);
    let maybe = |value: &Value| value.is_null() || names(value);
    for (at, part) in parts(messages) {
        let is_image = part["type"] == "image" || part.get("image").is_some();
        let (what, files, right) = match part["type"].as_str() {
            _ if is_image => ("an image", "images", part["type"] == "image" && names(&part["image"])),
            Some("audio") => ("a sound", "files", names(&part["audio"])),
            Some("video") => {
                let frames = part["frames"].as_array().filter(|frames| !frames.is_empty());
                let every = &part["every"];
                let paced = every.is_null() || every.as_u64().is_some_and(|n| (1..=3600).contains(&n));
                let right = frames.is_some_and(|frames| frames.iter().all(names)) && maybe(&part["audio"]) && paced;
                ("a video", "files", right)
            }
            _ => continue,
        };
        if !right {
            return Err(format!(
                "{REFUSED}message {} has {what} part that names none of the request's {count} {files}",
                at + 1
            ));
        }
    }
    Ok(())
}

/// The text part beside it.
pub fn text_part(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

/// What an error says of an image it refuses ([`REFUSED`]), to its line's end.
pub fn refusal(error: &str) -> Option<&str> {
    after(error, REFUSED)
}

/// What an error says of an image it does not make as asked ([`MAKING_REFUSED`]).
pub fn making_refusal(error: &str) -> Option<&str> {
    after(error, MAKING_REFUSED)
}

fn after<'a>(error: &'a str, begins: &str) -> Option<&'a str> {
    let (_, said) = error.split_once(begins)?;
    Some(said.lines().next().unwrap_or_default().trim())
}

/// What is asked of an image model, held to its settings: a side to `max_side`, and the `images` to edit to `max_images`,
/// without which it edits none.
///
/// # Errors
///
/// [`MAKING_REFUSED`] with what was asked and the limit.
pub fn check_making(settings: &Value, options: &Value, images: usize) -> Result<(), String> {
    let edits = settings.get("max_images").and_then(Value::as_u64).unwrap_or(0);
    if images > 0 && edits == 0 {
        return Err(format!(
            "{MAKING_REFUSED}this model edits no images: it makes one from a prompt alone"
        ));
    }
    if images as u64 > edits {
        return Err(format!(
            "{MAKING_REFUSED}this model edits at most {edits} images together, not {images}"
        ));
    }
    let Some(most) = settings.get("max_side").and_then(Value::as_u64) else {
        return Ok(());
    };
    for name in ["width", "height"] {
        if let Some(side) = options.get(name).and_then(Value::as_u64).filter(|side| *side > most) {
            return Err(format!(
                "{MAKING_REFUSED}the {name} {side} is over the {most} pixels this model makes"
            ));
        }
    }
    Ok(())
}

/// What is asked of a video model, held to its settings: `width` by `height` to `max_pixels`, and `frames` to `max_frames`,
/// where the model has them.
///
/// # Errors
///
/// What is past them, as [`making_refusal`] reads it.
pub fn check_video(settings: &Value, options: &Value) -> Result<(), String> {
    let most = |name: &str| settings.get(name).and_then(Value::as_u64).unwrap_or(u64::MAX);
    let asked = |name: &str| options.get(name).and_then(Value::as_u64).unwrap_or(0);
    let (width, height, frames) = (asked("width"), asked("height"), asked("frames"));
    let (pixels, length) = (most("max_pixels"), most("max_frames"));
    if width.saturating_mul(height) > pixels {
        return Err(format!(
            "{MAKING_REFUSED}{width} by {height} is more than the {pixels} pixels a frame of this model has"
        ));
    }
    if frames > length {
        return Err(format!(
            "{MAKING_REFUSED}{frames} frames are more than this model's {length}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_requests_images_are_held_to_their_count_and_bytes() {
        assert_eq!(check([]), Ok(()));
        assert_eq!(check([1; MAX_IMAGES]), Ok(()));
        assert!(check([1; MAX_IMAGES + 1]).unwrap_err().contains("100 images"));
        assert!(check([10, MAX_IMAGE_BYTES + 1]).unwrap_err().contains("image 2"));
        assert!(check([MAX_IMAGE_BYTES; 2]).unwrap_err().contains("together"));
        assert!(check([0]).is_err());
        const { assert!(MAX_REQUEST_BYTES <= crate::frame::MAX_PAYLOAD) };
        assert_eq!(check_size(8000, 8000), Ok(()));
        assert!(check_size(8001, 8000).is_err());
        assert!(check_size(1, 30_001).is_err());
        assert!(check_size(0, 5).is_err());
    }

    #[test]
    fn an_image_is_about_a_token_for_each_32_by_32() {
        assert_eq!(tokens(1920, 1080), 2040);
        assert_eq!(tokens(640, 480), 300);
        assert_eq!(tokens(320, 224), 70);
        assert!(tokens(3840, 2160) <= MAX_TOKENS as u64);
        assert!(tokens(10, 10) >= MIN_TOKENS as u64);
        assert!(tokens(30_000, 10) <= MAX_TOKENS as u64);
    }

    #[test]
    fn an_image_part_names_a_file_of_the_request_and_is_nothing_by_its_shape() {
        let said = |part: Value, count| check_parts(&json!([{"role": "user", "content": [part]}]), count);
        assert_eq!(said(part(1), 2), Ok(()));
        assert_eq!(said(text_part("image 5"), 0), Ok(()));
        assert_eq!(check_parts(&json!([{"role": "user", "content": "text"}]), 0), Ok(()));
        for wrong in [
            part(2),
            json!({"type": "image"}),
            json!({"type": "image", "image": {"tokens": 4}}),
            json!({"type": "image", "image": {"tokens": 4, "rows": 2, "cols": 2, "hash": "00"}}),
            json!({"type": "image", "image": [0]}),
            json!({"type": "image", "image": "0"}),
            json!({"type": "image", "image": 0.5}),
            json!({"type": "image", "image": -1}),
            json!({"type": "text", "text": "x", "image": 0}),
        ] {
            assert!(
                said(wrong.clone(), 2).is_err_and(|why| refusal(&why).is_some()),
                "{wrong}"
            );
        }
    }

    #[test]
    fn a_sound_and_a_video_name_files_of_the_request() {
        let messages = |part: Value| json!([{"role": "user", "content": [text_part("so"), part]}]);
        let said = |part: Value| check_parts(&messages(part), 3).is_ok();
        assert!(said(json!({"type": "audio", "audio": 2})));
        assert!(said(json!({"type": "video", "frames": [0, 1], "audio": 2, "every": 2})));
        assert!(said(json!({"type": "video", "frames": [0]})), "with no sound");
        for wrong in [
            json!({"type": "audio"}),
            json!({"type": "audio", "audio": 3}),
            json!({"type": "audio", "audio": 0, "image": 0}),
            json!({"type": "video", "frames": []}),
            json!({"type": "video", "frames": 1}),
            json!({"type": "video", "frames": [0, 3]}),
            json!({"type": "video", "frames": [0], "audio": 9}),
            json!({"type": "video", "frames": [0], "every": 0}),
            json!({"type": "video", "frames": [0], "every": 0.5}),
        ] {
            let error = check_parts(&messages(wrong.clone()), 3).unwrap_err();
            assert!(refusal(&error).is_some(), "{wrong}: {error}");
        }
        assert!(has_sound(&messages(json!({"type": "audio", "audio": 0}))));
        assert!(has_sound(&messages(json!({"type": "video", "frames": [0]}))));
        assert!(!has_sound(&messages(part(0))));
        assert!(!has_sound(&json!([{"role": "user", "content": "audio"}])));
    }

    #[test]
    fn what_is_past_a_models_own_limits_is_refused() {
        let settings = json!({"max_side": 1536, "max_images": 2});
        assert_eq!(
            check_making(&settings, &json!({"width": 1536, "height": null}), 2),
            Ok(())
        );
        assert_eq!(check_making(&json!({}), &json!({"width": 2048}), 0), Ok(()));
        for (settings, images, says) in [(&settings, 3, "at most 2"), (&json!({}), 1, "edits no images")] {
            let refused = check_making(settings, &json!({}), images).unwrap_err();
            assert!(making_refusal(&refused).unwrap().contains(says), "{refused}");
        }
        let refused = check_making(&settings, &json!({"width": 1024, "height": 2048}), 0).unwrap_err();
        let said = making_refusal(&refused).unwrap();
        assert!(said.contains("height 2048") && said.contains("1536"), "{said}");
        assert_eq!(refusal(&refused), None);
    }

    #[test]
    fn a_refusal_is_read_out_of_an_errors_text() {
        let script = format!("model 'm' (chat): Error: {REFUSED}image 2: not a PNG\n    at start");
        assert_eq!(refusal(&script), Some("image 2: not a PNG"));
        assert_eq!(refusal("out of memory"), None);
    }

    #[test]
    fn a_video_is_held_to_its_models_size_and_length() {
        let settings = json!({"max_pixels": 832 * 480, "max_frames": 121});
        let ask = |width: u32, frames: u32| json!({"width": width, "height": 480, "frames": frames});
        assert_eq!(check_video(&settings, &ask(832, 121)), Ok(()));
        assert_eq!(check_video(&json!({}), &ask(1280, 500)), Ok(()));
        for (options, says) in [(ask(864, 81), "864 by 480"), (ask(832, 125), "125 frames")] {
            let refused = check_video(&settings, &options).unwrap_err();
            assert!(
                making_refusal(&refused).is_some_and(|why| why.contains(says)),
                "{refused}"
            );
        }
    }
}
