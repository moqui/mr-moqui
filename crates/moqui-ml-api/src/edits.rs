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
//! An image edit's request, `POST /images/edits` (docs/ai/Gateway.md, "Images"): OpenAI's `multipart/form-data` form,
//! which the caller parses within [`FORM`]. Its files, named `image` or `image[]`, are the images to edit, at most
//! [`MAX_IMAGES`]; its text fields are those of an image request ([`crate::making::check_making`]). A `mask` is not
//! taken: the models here change the image as the prompt says, not a part of it that is marked.

use serde_json::{json, Map, Value as Json};

use crate::audio::{check_names, too_many_parts, FilePart, FormText, MAX_FORM_PARTS};
use crate::making::{check_images, MAX_IMAGES, MAX_IMAGE_BYTES, MAX_PROMPT_CHARS};
use crate::request::{prepare_fields, Kind, Request};
use crate::ApiError;

/// The text of a form: its longest is the prompt, of up to 4 bytes a character.
pub const FORM: FormText = FormText {
    field: 4 * MAX_PROMPT_CHARS,
    all: 4 * MAX_PROMPT_CHARS + 4096,
};

/// A parsed form's parts, before its images are copied: each of the allowlist ([`Kind::fields`]), its files images only,
/// 1 to [`MAX_IMAGES`] of them.
///
/// # Errors
///
/// The 400 naming what is wrong (413 for a file over [`MAX_IMAGE_BYTES`]).
pub fn check_parts(fields: &[(String, String)], files: &[FilePart<'_>]) -> Result<(), ApiError> {
    if fields.len() + files.len() > MAX_FORM_PARTS {
        return Err(too_many_parts());
    }
    let names = fields.iter().map(|(name, _)| name.as_str());
    check_names(Kind::ImageEdits, names.chain(files.iter().map(|file| file.field_name)))?;
    let bad = |param: &str, why: &str| Err(ApiError::invalid(Some(param), "invalid_value", why));
    if let Some(other) = files.iter().find(|file| !is_image(file.field_name)) {
        return bad(
            other.field_name,
            &format!("{} is a text field, not a file", other.field_name),
        );
    }
    if files.is_empty() {
        return bad("image", "the form needs a file part named image: the image to edit");
    }
    if files.len() > MAX_IMAGES {
        return bad("image", &format!("at most {MAX_IMAGES} images are edited together"));
    }
    if files.iter().any(|file| file.size > MAX_IMAGE_BYTES as u64) {
        return Err(ApiError::new(
            413,
            "invalid_request_error",
            Some("file_too_large"),
            Some("image"),
            &format!("an image is over {MAX_IMAGE_BYTES} bytes"),
        ));
    }
    Ok(())
}

fn is_image(name: &str) -> bool {
    matches!(name, "image" | "image[]")
}

/// The request of a form whose parts [`check_parts`] passed, with its images' files.
///
/// # Errors
///
/// The 400 naming the field at fault.
pub fn read(form: &[(String, String)], images: Vec<Vec<u8>>) -> Result<Request, ApiError> {
    let mut fields = Map::new();
    for (name, value) in form {
        if is_image(name) {
            let why = "image must be a file part (an image file), not a text field";
            return Err(ApiError::invalid(Some(name), "invalid_value", why));
        }
        let value = match name.as_str() {
            // numbers, as the JSON request has them; one that is none is refused as that request's is
            "n" | "seed" => value.trim().parse::<u64>().map_or_else(|_| json!(value), Json::from),
            _ => json!(value),
        };
        fields.insert(name.clone(), value);
    }
    check_images(&images).map_err(|why| ApiError::invalid(Some("image"), "invalid_image", &why))?;
    let mut request = prepare_fields(Kind::ImageEdits, fields)?;
    request.images = images;
    Ok(request)
}

#[cfg(test)]
#[path = "edits_tests.rs"]
mod tests;
