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

//! The images of a chat request for the built-in engine: an `image_url` part (Chat Completions) or an `input_image`
//! (Responses) with the file itself in a `data:` URL. Nothing is fetched and no file is read: any other URL is refused,
//! as is a `file_id`. The bytes go beside the messages ([`Images::bytes`]), each named by its place there; whoever sends
//! them on holds them to the protocol's limits (moqui-ml-proto's `image`), and the engine alone decodes them.
//!
//! A sound (Chat Completions' `input_audio`), for a model that hears, is one more file of the same list.

use base64::Engine as _;
use serde_json::{json, Value as Json};

use crate::ApiError;

/// The images read so far.
#[derive(Default)]
pub(crate) struct Images {
    pub bytes: Vec<Vec<u8>>,
    /// How many of them are sounds.
    pub sounds: usize,
}

fn refused(at: &str, code: &str, why: &str) -> ApiError {
    ApiError::invalid(Some("messages"), code, &format!("{at} has an image {why}"))
}

impl Images {
    /// The content part, of type `image_url` or `input_image`, as the local protocol has it, its bytes taken.
    pub fn take(&mut self, part: &Json, at: &str) -> Result<Json, ApiError> {
        let given = part.get("image_url").filter(|url| !url.is_null());
        let url = given.and_then(|url| url.as_str().or_else(|| url.get("url")?.as_str()));
        let Some(url) = url else {
            return Err(refused(
                at,
                "invalid_value",
                "with no image_url: give the image itself as a data: URL",
            ));
        };
        let bytes = decoded(url.trim()).map_err(|(code, why)| refused(at, code, &why))?;
        self.bytes.push(bytes);
        Ok(json!({"type": "image", "image": self.bytes.len() - 1}))
    }

    /// The content part, of type `input_audio`, as the local protocol has it, its bytes taken: a WAV or Ogg Opus file in
    /// base64.
    pub fn take_sound(&mut self, part: &Json, at: &str) -> Result<Json, ApiError> {
        let refused = |code: &str, why: &str| {
            let message = format!("{at} has a sound {why}");
            ApiError::invalid(Some("messages"), code, &message)
        };
        let given = &part["input_audio"];
        let format = given["format"].as_str().unwrap_or("wav");
        if !matches!(format, "wav" | "ogg" | "opus") {
            let why = "of a format the engine does not read: it reads wav and Ogg Opus (opus)";
            return Err(refused("unsupported_audio", why));
        }
        let data = given["data"].as_str().filter(|data| !data.trim().is_empty());
        let data = data.ok_or_else(|| refused("invalid_value", "with no data: give its file in base64"))?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim());
        self.bytes
            .push(bytes.map_err(|_| refused("invalid_audio", "whose data is not base64"))?);
        self.sounds += 1;
        Ok(json!({"type": "audio", "audio": self.bytes.len() - 1}))
    }
}

/// The bytes in a `data:image/...;base64,` URL; else the error's code and why.
fn decoded(url: &str) -> Result<Vec<u8>, (&'static str, String)> {
    const ONLY: &str =
        "the built-in engine fetches nothing, so an image is given as a data: URL (data:image/png;base64,...)";
    let scheme = url.split_once(':').map_or("", |(scheme, _)| scheme);
    if !scheme.eq_ignore_ascii_case("data") {
        // the scheme alone: a URL may hold a secret, and an error is logged
        let said: String = scheme.chars().filter(char::is_ascii_alphanumeric).take(12).collect();
        let said = if said.is_empty() { "no".to_string() } else { said };
        return Err(("unsupported_image_url", format!("by a URL of {said} scheme: {ONLY}")));
    }
    let Some((head, data)) = url[scheme.len() + 1..].split_once(',') else {
        return Err(("invalid_image_url", "whose data: URL has no data".to_string()));
    };
    let mut head = head.split(';');
    let media = head.next().unwrap_or_default().trim().to_ascii_lowercase();
    if !matches!(
        media.as_str(),
        "image/png" | "image/jpeg" | "image/jpg" | "image/gif" | "image/webp"
    ) {
        return Err((
            "unsupported_image",
            "of a type the engine does not read: it reads PNG, JPEG, GIF and WebP".to_string(),
        ));
    }
    if !head.any(|word| word.trim().eq_ignore_ascii_case("base64")) {
        return Err(("invalid_image_url", "whose data: URL is not base64".to_string()));
    }
    base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .map_err(|_| ("invalid_image_url", "whose data: URL is not valid base64".to_string()))
}
