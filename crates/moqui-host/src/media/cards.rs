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

//! The pictures a composed call recording lays over its tiles (plans/archive/Media.md §2.2 "Text in a composed video", §2.4):
//! the server draws them, since the helper's FFmpeg has no `drawtext`, and passes them as PNG inputs.
//!
//! - **A label** ([`label_png`]): the name in white on a translucent dark bar, [`LABEL_HEIGHT`] high, as wide as the
//!   name (cut with an ellipsis past [`LABEL_MAX_WIDTH`]); the helper lays it at the foot of the tile's picture.
//! - **A card** ([`card_png`]): what a tile shows where the person has no picture: a colour of their name, a circle with
//!   their avatar (an image the server holds for them, cropped to a square) or their initials, and the name under it.
//!
//! The glyphs are Atkinson Hyperlegible Next (SIL OFL-1.1, `fonts/OFL.txt`), the qvt shell's text font, its latin and
//! latin-ext subsets as TrueType (the shell's WOFF2 files decoded), drawn with `ab_glyph`; a character neither subset
//! has is left out (a name in another script shows its initials' card without the text it lacks). An avatar is
//! decoded by `image` within [`AVATAR_LIMITS`]; one that is not an image, or too large, is passed over for initials.

use std::io::Cursor;
use std::sync::OnceLock;

use ab_glyph::{point, Font, FontRef, GlyphId, PxScale, ScaleFont, VariableFont};
use image::{imageops, Rgba, RgbaImage};

/// The height of a label, in pixels.
pub(crate) const LABEL_HEIGHT: u32 = 36;
/// The widest a label is.
pub(crate) const LABEL_MAX_WIDTH: u32 = 720;
/// The size of a card (16:9, a camera tile's shape; the helper fits it to the tile).
pub(crate) const CARD_WIDTH: u32 = 640;
pub(crate) const CARD_HEIGHT: u32 = 360;
/// The most bytes and pixels of an avatar decoded.
pub(crate) const AVATAR_MAX_BYTES: usize = 2 * 1024 * 1024;
const AVATAR_LIMITS: (u32, u32) = (4096, 4096);
/// The weight of the text (the font's `wght` axis runs 200 to 800).
const WEIGHT: f32 = 600.0;

static LATIN: &[u8] = include_bytes!("fonts/AtkinsonHyperlegibleNext-latin.ttf");
static LATIN_EXT: &[u8] = include_bytes!("fonts/AtkinsonHyperlegibleNext-latin-ext.ttf");
/// The font's copyright and licence (SIL OFL-1.1), which travel with every copy of it: the binary carries them here.
pub const FONT_LICENSE: &str = include_str!("fonts/OFL.txt");

/// The two subsets, at the text's weight; none when a font does not parse (a build fault, logged once).
fn fonts() -> &'static [FontRef<'static>] {
    static FONTS: OnceLock<Vec<FontRef<'static>>> = OnceLock::new();
    FONTS.get_or_init(|| {
        [LATIN, LATIN_EXT]
            .into_iter()
            .filter_map(|bytes| match FontRef::try_from_slice(bytes) {
                Ok(mut font) => {
                    font.set_variation(b"wght", WEIGHT);
                    Some(font)
                }
                Err(error) => {
                    tracing::error!("A font of the recording labels does not parse: {error}");
                    None
                }
            })
            .collect()
    })
}

/// A glyph of `c` and the font it is in: the first subset that has it.
fn glyph_of(c: char) -> Option<(usize, GlyphId)> {
    fonts()
        .iter()
        .enumerate()
        .find_map(|(index, font)| Some(font.glyph_id(c)).filter(|id| id.0 != 0).map(|id| (index, id)))
}

/// `text`'s glyphs at `px` laid on one line: (font, glyph, x) and the line's width.
fn line(text: &str, px: f32) -> (Vec<(usize, GlyphId, f32)>, f32) {
    let scale = PxScale::from(px);
    let mut placed = Vec::new();
    let mut x = 0.0f32;
    let mut previous: Option<(usize, GlyphId)> = None;
    for c in text.chars() {
        let Some((index, id)) = glyph_of(c) else {
            continue;
        };
        let font = fonts()[index].as_scaled(scale);
        if let Some((_, before)) = previous.filter(|(font_of, _)| *font_of == index) {
            x += font.kern(before, id);
        }
        placed.push((index, id, x));
        x += font.h_advance(id);
        previous = Some((index, id));
    }
    (placed, x)
}

/// `text` cut with an ellipsis to fit `width` at `px`.
fn fitted(text: &str, px: f32, width: f32) -> String {
    let text = text.trim();
    if line(text, px).1 <= width {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut keep = chars.len();
    while keep > 0 {
        keep -= 1;
        let cut: String = chars[..keep].iter().collect::<String>().trim_end().to_string() + "…";
        if line(&cut, px).1 <= width {
            return cut;
        }
    }
    "…".to_string()
}

/// `src` over `dst` with `alpha` (0 to 1) of its own.
fn over(dst: &mut Rgba<u8>, src: [u8; 3], alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    let below = f32::from(dst[3]) / 255.0;
    let out = a + below * (1.0 - a);
    if out <= 0.0 {
        return;
    }
    for i in 0..3 {
        let mixed = (f32::from(src[i]) * a + f32::from(dst[i]) * below * (1.0 - a)) / out;
        dst[i] = mixed.round().clamp(0.0, 255.0) as u8;
    }
    dst[3] = (out * 255.0).round() as u8;
}

/// `text` drawn on `image` at `px`, its baseline's left end at (`x`, `baseline`), in `colour`.
fn draw_text(image: &mut RgbaImage, text: &str, px: f32, x: f32, baseline: f32, colour: [u8; 3]) {
    let scale = PxScale::from(px);
    let (width, height) = (image.width(), image.height());
    for (index, id, at) in line(text, px).0 {
        let font = &fonts()[index];
        let glyph = id.with_scale_and_position(scale, point(x + at, baseline));
        let Some(outlined) = font.outline_glyph(glyph) else {
            continue;
        };
        let bounds = outlined.px_bounds();
        outlined.draw(|gx, gy, coverage| {
            let px_x = bounds.min.x as i64 + i64::from(gx);
            let px_y = bounds.min.y as i64 + i64::from(gy);
            if px_x >= 0 && px_y >= 0 && (px_x as u32) < width && (px_y as u32) < height {
                over(image.get_pixel_mut(px_x as u32, px_y as u32), colour, coverage);
            }
        });
    }
}

fn png(image: RgbaImage) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Err(error) =
        image::DynamicImage::ImageRgba8(image).write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
    {
        tracing::error!("A recording label was not encoded: {error}");
    }
    bytes
}

/// The name under a tile: white on a translucent dark bar, [`LABEL_HEIGHT`] high, as a PNG.
pub(crate) fn label_png(name: &str) -> Vec<u8> {
    let px = LABEL_HEIGHT as f32 * 0.6;
    let pad = LABEL_HEIGHT as f32 * 0.3;
    let text = fitted(name, px, LABEL_MAX_WIDTH as f32 - 2.0 * pad);
    let text_width = line(&text, px).1;
    let width = ((text_width + 2.0 * pad).ceil() as u32).clamp(LABEL_HEIGHT, LABEL_MAX_WIDTH) / 2 * 2;
    let mut image = RgbaImage::from_pixel(width, LABEL_HEIGHT, Rgba([0, 0, 0, 160]));
    let ascent = fonts()
        .first()
        .map_or(px * 0.8, |font| font.as_scaled(PxScale::from(px)).ascent());
    let descent = fonts()
        .first()
        .map_or(-px * 0.2, |font| font.as_scaled(PxScale::from(px)).descent());
    let baseline = (LABEL_HEIGHT as f32 + ascent + descent) / 2.0;
    draw_text(&mut image, &text, px, pad, baseline, [255, 255, 255]);
    png(image)
}

/// A name's initials: the first letter of its first and last words, upper case; `?` for none, or when the font has
/// no glyph for them (a name in a script neither subset holds), so a card never shows an empty circle.
pub(crate) fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| c.is_whitespace() || c == '·')
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .collect();
    let first = |word: &str| word.chars().find(|c| c.is_alphanumeric());
    let letters: String = match words.as_slice() {
        [] => return "?".to_string(),
        [one] => first(one).into_iter().collect(),
        [one, .., last] => first(one).into_iter().chain(first(last)).collect(),
    };
    let letters = letters.to_uppercase();
    if letters.chars().all(|c| glyph_of(c).is_some()) {
        letters
    } else {
        "?".to_string()
    }
}

/// A card's colour from the name: one of a few muted colours white text reads on, the same for the same name.
pub(crate) fn colour_of(name: &str) -> [u8; 3] {
    const COLOURS: [[u8; 3]; 8] = [
        [52, 101, 164],
        [117, 80, 123],
        [78, 154, 6],
        [196, 88, 0],
        [32, 128, 128],
        [164, 0, 64],
        [92, 92, 140],
        [128, 96, 32],
    ];
    let hash = name.bytes().fold(2_166_136_261u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
    });
    COLOURS[(hash % COLOURS.len() as u32) as usize]
}

/// An avatar decoded within the limits; none for one that is not an image or is too large.
fn decode_avatar(bytes: &[u8]) -> Option<RgbaImage> {
    if bytes.is_empty() || bytes.len() > AVATAR_MAX_BYTES {
        return None;
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(AVATAR_LIMITS.0);
    limits.max_image_height = Some(AVATAR_LIMITS.1);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok().map(|image| image.to_rgba8())
}

/// What a tile shows where the person has no picture, [`CARD_WIDTH`] by [`CARD_HEIGHT`], as a PNG: a colour of their
/// name, a circle with their avatar (cropped to a square) or initials, and the name under it.
pub(crate) fn card_png(name: &str, avatar: Option<&[u8]>) -> Vec<u8> {
    let (width, height) = (CARD_WIDTH, CARD_HEIGHT);
    let colour = colour_of(name);
    let mut image = RgbaImage::from_pixel(width, height, Rgba([colour[0], colour[1], colour[2], 255]));
    let diameter = (height as f32 * 0.46).round() as u32;
    let (cx, cy) = (width as f32 / 2.0, height as f32 * 0.42);
    let radius = diameter as f32 / 2.0;
    let picture = avatar.and_then(decode_avatar).map(|avatar| {
        let side = avatar.width().min(avatar.height()).max(1);
        let square = imageops::crop_imm(
            &avatar,
            (avatar.width() - side) / 2,
            (avatar.height() - side) / 2,
            side,
            side,
        )
        .to_image();
        imageops::resize(&square, diameter, diameter, imageops::FilterType::Triangle)
    });
    let left = (cx - radius).floor().max(0.0) as u32;
    let top = (cy - radius).floor().max(0.0) as u32;
    let lighter = colour.map(|c| c / 2 + 110);
    for y in top..(top + diameter + 1).min(height) {
        for x in left..(left + diameter + 1).min(width) {
            let distance = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            // an edge a pixel wide, smoothed
            let inside = (radius - distance + 0.5).clamp(0.0, 1.0);
            if inside <= 0.0 {
                continue;
            }
            let (fill, alpha) = match &picture {
                Some(picture) => {
                    let pixel =
                        picture.get_pixel((x - left).min(picture.width() - 1), (y - top).min(picture.height() - 1));
                    ([pixel[0], pixel[1], pixel[2]], inside * f32::from(pixel[3]) / 255.0)
                }
                None => (lighter, inside),
            };
            over(image.get_pixel_mut(x, y), fill, alpha);
        }
    }
    if picture.is_none() {
        let text = initials(name);
        let px = diameter as f32 * 0.42;
        let (_, text_width) = line(&text, px);
        let ascent = fonts()
            .first()
            .map_or(px * 0.7, |font| font.as_scaled(PxScale::from(px)).ascent());
        draw_text(
            &mut image,
            &text,
            px,
            cx - text_width / 2.0,
            cy + ascent * 0.36,
            [255, 255, 255],
        );
    }
    let px = height as f32 * 0.085;
    let text = fitted(name, px, width as f32 * 0.9);
    let (_, text_width) = line(&text, px);
    draw_text(
        &mut image,
        &text,
        px,
        cx - text_width / 2.0,
        cy + radius + px * 1.6,
        [255, 255, 255],
    );
    png(image)
}

#[cfg(test)]
#[path = "cards_tests.rs"]
mod tests;
