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

//! Making images: the request and answer of `POST /images/generations` (docs/ai/Gateway.md, "Images"; an edit's form is
//! [`crate::edits`]'s), and the file a model's pixels go out as. The server's own calls (moqui-llm `imagine`) hold to the same bounds.
//!
//! - **A request** ([`check_making`]) has a prompt of at most [`MAX_PROMPT_CHARS`], and a size that is `auto` or
//!   `<width>x<height>` ([`check_side`], [`MAX_PIXELS`]). A `seed`, which OpenAI's API does not have, makes an image
//!   again. It is one image, a PNG in base64: a URL would need a place to keep the file. The images to edit are files
//!   within [`check_images`]'s bounds.
//! - **The file** ([`png`]) says that a model made it, in the ways other programs read: IPTC's digital source type in
//!   its XMP, and the model and seed in text chunks. There is no way to make one without them.

use base64::Engine as _;
use serde_json::{json, Map, Value as Json};

use crate::ApiError;

/// The longest prompt, in characters. A model may read less of it (512 tokens for the first), and says so.
pub const MAX_PROMPT_CHARS: usize = 4_000;
/// The least and the most pixels of a side, which is a multiple of [`SIDE_STEP`].
pub const MIN_SIDE: u32 = 256;
pub const MAX_SIDE: u32 = 2_048;
pub const SIDE_STEP: u32 = 16;
/// The most pixels of an image: a square of [`MAX_SIDE`].
pub const MAX_PIXELS: u64 = MAX_SIDE as u64 * MAX_SIDE as u64;
/// A side when none is given, and the other when one is.
pub const DEFAULT_SIDE: u32 = 1_024;
/// The most images edited together, the most bytes of one (a PNG, JPEG, GIF or WebP file) and of all of them, which is
/// what a request to the built-in engine may carry (moqui-ml-proto's `image`).
pub const MAX_IMAGES: usize = 4;
pub const MAX_IMAGE_BYTES: usize = 20 << 20;
pub const MAX_IMAGES_BYTES: usize = 23 << 20;
/// IPTC's digital source type of an image made by a trained model.
const SOURCE_TYPE: &str = "http://cv.iptc.org/newscodes/digitalsourcetype/trainedAlgorithmicMedia";

/// What to make, `None` being the model's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Making<'a> {
    pub prompt: &'a str,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub seed: Option<u32>,
    /// The files of the images to edit; none makes a new image.
    pub images: &'a [Vec<u8>],
}

/// The media type of an image file by how it begins, of those that can be edited.
pub fn image_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

/// At most [`MAX_IMAGES`] images to edit, each a file of a type of [`image_type`] and within the bounds of bytes.
///
/// # Errors
///
/// The first thing past one.
pub fn check_images(images: &[Vec<u8>]) -> Result<(), String> {
    if images.len() > MAX_IMAGES {
        return Err(format!("at most {MAX_IMAGES} images are edited together"));
    }
    for (at, image) in images.iter().enumerate() {
        if image.len() > MAX_IMAGE_BYTES {
            return Err(format!("image {} is over {MAX_IMAGE_BYTES} bytes", at + 1));
        }
        if image_type(image).is_none() {
            return Err(format!("image {} is not a PNG, JPEG, GIF or WebP file", at + 1));
        }
    }
    if images.iter().map(Vec::len).sum::<usize>() > MAX_IMAGES_BYTES {
        return Err(format!("the images are over {MAX_IMAGES_BYTES} bytes together"));
    }
    Ok(())
}

/// A prompt of 1 to [`MAX_PROMPT_CHARS`] characters.
///
/// # Errors
///
/// What is wrong with it.
pub fn check_prompt(prompt: &str) -> Result<(), String> {
    let chars = prompt.chars().count();
    if prompt.trim().is_empty() {
        return Err("there is no prompt to make an image from".to_string());
    }
    if chars > MAX_PROMPT_CHARS {
        return Err(format!(
            "the prompt is {chars} characters, over the {MAX_PROMPT_CHARS} taken"
        ));
    }
    Ok(())
}

/// A side of [`MIN_SIDE`] to [`MAX_SIDE`] pixels, in steps of [`SIDE_STEP`].
///
/// # Errors
///
/// Saying which side and what is taken.
pub fn check_side(name: &str, side: u32) -> Result<(), String> {
    if (MIN_SIDE..=MAX_SIDE).contains(&side) && side.is_multiple_of(SIDE_STEP) {
        return Ok(());
    }
    Err(format!(
        "the {name} {side} is not {MIN_SIDE} to {MAX_SIDE} pixels in steps of {SIDE_STEP}"
    ))
}

impl<'a> Making<'a> {
    /// The width and height, [`DEFAULT_SIDE`] for one not given.
    pub fn sides(&self) -> (u32, u32) {
        (self.width.unwrap_or(DEFAULT_SIDE), self.height.unwrap_or(DEFAULT_SIDE))
    }

    /// The bounds of the prompt and the size.
    ///
    /// # Errors
    ///
    /// The first thing past one.
    pub fn check(&self) -> Result<(), String> {
        check_prompt(self.prompt)?;
        for (name, side) in [("width", self.width), ("height", self.height)] {
            if let Some(side) = side {
                check_side(name, side)?;
            }
        }
        check_images(self.images)
    }

    /// What a request's fields ask for ([`check_making`] passed them), of its `images`.
    pub fn of(fields: &'a Map<String, Json>, images: &'a [Vec<u8>]) -> Self {
        let size = size_of(fields).unwrap_or_default();
        Making {
            prompt: fields.get("prompt").and_then(Json::as_str).unwrap_or_default(),
            width: size.map(|(width, _)| width),
            height: size.map(|(_, height)| height),
            seed: fields
                .get("seed")
                .and_then(Json::as_u64)
                .and_then(|seed| u32::try_from(seed).ok()),
            images,
        }
    }
}

/// The width and height of `size`, `<width>x<height>`; `None` for `auto` or none, the model's own.
fn size_of(fields: &Map<String, Json>) -> Result<Option<(u32, u32)>, String> {
    let size = match fields.get("size") {
        None | Some(Json::Null) => return Ok(None),
        Some(Json::String(size)) => size.trim(),
        Some(_) => return Err("size is text, such as 1024x1024".to_string()),
    };
    if size == "auto" {
        return Ok(None);
    }
    let sides = size.split_once('x').and_then(|(width, height)| {
        let side = |text: &str| text.parse::<u32>().ok();
        Some((side(width)?, side(height)?))
    });
    let (width, height) = sides.ok_or("size is <width>x<height> in pixels, such as 1024x1024, or auto")?;
    check_side("width", width)?;
    check_side("height", height)?;
    Ok(Some((width, height)))
}

/// An image request's fields: the prompt, the size, a seed, and the one kind of answer there is.
///
/// # Errors
///
/// The 400 naming the field at fault.
pub fn check_making(fields: &Map<String, Json>) -> Result<(), ApiError> {
    let bad = |param: &str, code: &str, why: &str| Err(ApiError::invalid(Some(param), code, why));
    match fields.get("prompt") {
        Some(Json::String(prompt)) => {
            if let Err(why) = check_prompt(prompt) {
                return bad("prompt", "invalid_value", &why);
            }
        }
        _ => {
            return bad(
                "prompt",
                "invalid_value",
                "prompt must be the text to make an image from",
            )
        }
    }
    if let Err(why) = size_of(fields) {
        return bad("size", "invalid_value", &why);
    }
    match fields.get("seed") {
        None | Some(Json::Null) => {}
        Some(seed) if seed.as_u64().is_some_and(|seed| u32::try_from(seed).is_ok()) => {}
        Some(_) => return bad("seed", "invalid_value", "seed is a whole number from 0 to 4294967295"),
    }
    for (field, only) in [("response_format", "b64_json"), ("output_format", "png")] {
        let given = fields.get(field).filter(|value| !value.is_null());
        if given.is_some_and(|value| value.as_str() != Some(only)) {
            return bad(
                field,
                "unsupported_value",
                &format!("{field} is {only}, the only one there is"),
            );
        }
    }
    Ok(())
}

/// The tokens an image of `width` by `height` counts as in the usage: one for 16 by 16 pixels, as the models have it.
#[must_use]
pub fn image_tokens(width: u32, height: u32) -> u64 {
    u64::from(width.div_ceil(16)) * u64::from(height.div_ceil(16))
}

/// What a made image's file says of how it was made.
#[derive(Clone, Copy, Debug)]
pub struct Mark<'a> {
    /// The model's name.
    pub model: &'a str,
    pub seed: Option<u32>,
}

fn xml_text(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_control())
        .map(|ch| match ch {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            other => other.to_string(),
        })
        .collect()
}

/// The XMP packet that says it: IPTC's digital source type, and the model as the tool.
fn xmp(mark: &Mark<'_>) -> String {
    let model = xml_text(mark.model);
    format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
         <rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
         xmlns:Iptc4xmpExt=\"http://iptc.org/std/Iptc4xmpExt/2008-02-29/\" xmp:CreatorTool=\"{model}\" \
         Iptc4xmpExt:DigitalSourceType=\"{SOURCE_TYPE}\"/></rdf:RDF></x:xmpmeta>"
    )
}

/// The JPEG `bytes`, which has no XMP yet, saying that a model made it; `None` when it is no JPEG.
pub fn mark_jpeg(bytes: &[u8], mark: &Mark<'_>) -> Option<Vec<u8>> {
    const NAME: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
    let rest = bytes.strip_prefix(&[0xFF, 0xD8])?;
    let xmp = xmp(mark);
    // an APP1 segment right after the start, its length counting itself
    let length = u16::try_from(2 + NAME.len() + xmp.len()).ok()?;
    let mut out = Vec::with_capacity(bytes.len() + usize::from(length) + 2);
    out.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE1]);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(NAME);
    out.extend_from_slice(xmp.as_bytes());
    out.extend_from_slice(rest);
    Some(out)
}

/// RGB bytes, row by row, as a PNG that says a model made it ([`Mark`]). The prompt is not in it: a person who shares an
/// image may not know that they share that too.
///
/// # Errors
///
/// The bytes are not `width` by `height` pixels.
pub fn png(rgb: &[u8], width: u32, height: u32, mark: &Mark<'_>) -> Result<Vec<u8>, String> {
    let write = || -> Result<Vec<u8>, png::EncodingError> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder.add_itxt_chunk("XML:com.adobe.xmp".to_string(), xmp(mark))?;
        encoder.add_itxt_chunk("Software".to_string(), mark.model.to_string())?;
        encoder.add_itxt_chunk("Comment".to_string(), "Made by an AI model".to_string())?;
        if let Some(seed) = mark.seed {
            encoder.add_itxt_chunk("Seed".to_string(), seed.to_string())?;
        }
        let mut writer = encoder.write_header()?;
        writer.write_image_data(rgb)?;
        writer.finish()?;
        Ok(out)
    };
    write().map_err(|error| format!("the image could not be written as a PNG: {error}"))
}

/// The answer of an image of `width` by `height`: its PNG in base64, with the seed that makes it again, and its usage.
pub fn answer(png: &[u8], width: u32, height: u32, seed: Option<u32>, input_tokens: u64) -> Json {
    let output = image_tokens(width, height);
    let mut image = json!({"b64_json": base64::engine::general_purpose::STANDARD.encode(png)});
    if let Some(seed) = seed {
        image["seed"] = json!(seed);
    }
    json!({
        "created": crate::now_seconds(),
        "data": [image],
        "output_format": "png",
        "size": format!("{width}x{height}"),
        "usage": {
            "input_tokens": input_tokens,
            "output_tokens": output,
            "total_tokens": input_tokens.saturating_add(output)
        }
    })
}

#[cfg(test)]
#[path = "making_tests.rs"]
mod tests;
