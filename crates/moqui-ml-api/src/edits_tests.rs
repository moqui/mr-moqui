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
//! An image edit's form: its parts checked, its text read as an image request's, and its images as they are.

use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

fn text(fields: &[(&str, &str)]) -> Vec<(String, String)> {
    fields
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

#[test]
fn a_form_is_an_image_request_with_its_images() {
    let form = text(&[
        ("model", "m"),
        ("prompt", "Make it snow"),
        ("n", "1"),
        ("seed", "7"),
        ("size", "auto"),
    ]);
    let request = read(&form, vec![PNG.to_vec(), PNG.to_vec()]).unwrap();
    assert_eq!((request.kind, request.model.as_str()), (Kind::ImageEdits, "m"));
    let making = crate::making::Making::of(&request.fields, &request.images);
    assert_eq!(
        (making.prompt, making.width, making.seed, making.images.len()),
        ("Make it snow", None, Some(7), 2)
    );
}

#[test]
fn what_is_past_a_bound_is_refused_by_its_field() {
    let file = |field_name, size| FilePart { field_name, size };
    let one = [file("image", 8)];
    let prompt = text(&[("prompt", "a")]);
    check_parts(&prompt, &one).unwrap();
    for (fields, files, status, param) in [
        (&prompt, vec![], 400, "image"),
        (&prompt, vec![file("image[]", 8); MAX_IMAGES + 1], 400, "image"),
        (&prompt, vec![file("image", 8), file("mask", 8)], 400, "mask"),
        (&prompt, vec![file("image", 8), file("prompt", 8)], 400, "prompt"),
        (&prompt, vec![file("image", MAX_IMAGE_BYTES as u64 + 1)], 413, "image"),
        (&text(&[("quality", "high")]), one.to_vec(), 400, "quality"),
    ] {
        let error = check_parts(fields, &files).unwrap_err();
        assert_eq!((error.status, error.param.as_deref()), (status, Some(param)));
    }
    let refused = |fields: &[(&str, &str)], image: &[u8]| {
        let error = read(&text(fields), vec![image.to_vec()]).unwrap_err();
        error.param.unwrap_or_default()
    };
    let good = [("model", "m"), ("prompt", "a")];
    assert_eq!(refused(&good, b"<svg/>"), "image");
    assert_eq!(refused(&[good[0], good[1], ("image", "a.png")], PNG), "image");
    assert_eq!(refused(&[good[0], good[1], ("n", "2")], PNG), "n");
    assert_eq!(refused(&[good[0], good[1], ("seed", "x")], PNG), "seed");
    assert_eq!(refused(&[good[0]], PNG), "prompt");
    assert_eq!(refused(&[good[1]], PNG), "model");
}
