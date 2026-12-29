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

use super::read;
use moqui_ml_api::audio::FORM;

const TYPE: &str = "multipart/form-data; boundary=\"b-1\"";

fn part(name: &str, value: &str) -> String {
    format!("--b-1\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
}

#[test]
fn a_form_is_read_into_its_fields_and_files() {
    let body = format!(
        "preamble\r\n{}--b-1\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a \\\"b\\\".wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF--b-\r\n--b-1--\r\n",
        part("model", "stt")
    );
    let form = read(TYPE, body.as_bytes(), FORM).unwrap();
    assert_eq!(form.fields, vec![("model".to_string(), "stt".to_string())]);
    assert_eq!(form.files.len(), 1);
    assert_eq!(form.files[0].field_name, "file");
    assert_eq!(form.files[0].content_type, "audio/wav");
    assert_eq!(&body.as_bytes()[form.files[0].bytes.clone()], b"RIFF--b-");
}

#[test]
fn a_form_past_its_bounds_or_its_boundary_is_refused() {
    let many: String = (0..20).map(|n| part(&format!("f{n}"), "x")).collect::<String>() + "--b-1--\r\n";
    assert_eq!(
        read(TYPE, many.as_bytes(), FORM).unwrap_err().code.as_deref(),
        Some("invalid_value")
    );
    let long = part("prompt", &"x".repeat(5000)) + "--b-1--\r\n";
    let refused = read(TYPE, long.as_bytes(), FORM).unwrap_err();
    assert_eq!(refused.param.as_deref(), Some("prompt"));
    let unended = part("model", "stt");
    assert_eq!(
        read(TYPE, unended.as_bytes(), FORM).unwrap_err().code.as_deref(),
        Some("invalid_multipart")
    );
    assert_eq!(
        read("multipart/form-data", b"", FORM).unwrap_err().code.as_deref(),
        Some("invalid_multipart")
    );
}
