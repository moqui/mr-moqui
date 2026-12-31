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

//! `read_text` and `read_json`: a model's own files, and nothing outside its directory.
//! `read_image`: the picture a request came with.

use super::super::test_util::runtime_with;

/// An image a request came with, as a tensor of -1 to 1: its size cut to whole multiples or brought within an area, and
/// what is no image is refused as the request's fault.
#[test]
fn a_script_reads_an_image_it_is_given() {
    use image::ImageEncoder;
    let js = runtime_with(64 * 1024 * 1024, None);
    let png = |width: u32, height: u32| {
        // red grows to the right by 2 a pixel, green downward by 3
        let rgb: Vec<u8> = (0..height)
            .flat_map(|y| (0..width).flat_map(move |x| [(x * 2) as u8, (y * 3) as u8, 255]))
            .collect();
        let mut file = Vec::new();
        image::codecs::png::PngEncoder::new(&mut file)
            .write_image(&rgb, width, height, image::ExtendedColorType::Rgb8)
            .unwrap();
        format!("new Uint8Array({file:?})")
    };
    let read = |image: &str, options: &str| js.text(&format!("`${{ec.ml.read_image({image}, {options}).shape}}`"));
    assert_eq!(read(&png(40, 36), "{}"), "1,3,36,40");
    // cut at its middle, not resampled: 4 columns and 2 rows go on each side
    let cut = js.text(&format!(
        "const c = ec.ml.read_image({}, {{multiple: 16}}); const at = (ch, y, x) => Math.round((c.select(1, ch)\
         .select(1, y).select(1, x).item() + 1) * 127.5); `${{c.shape}} ${{at(0, 0, 0)}} ${{at(1, 0, 0)}} ${{at(2, 5, 5)}}`",
        png(40, 36)
    ));
    assert_eq!(cut, "1,3,32,32 8 6 255");
    assert_eq!(read(&png(120, 60), "{max_area: 1024, multiple: 16}"), "1,3,16,32");
    assert_eq!(
        read(&png(5, 80), "{multiple: 16}"),
        "1,3,80,16",
        "a side under one multiple is enlarged"
    );
    assert!(js
        .error("ec.ml.read_image(new Uint8Array([1, 2, 3]))")
        .contains("image refused: "));
    assert!(js.error("ec.ml.read_image('a.png')").contains("not a Uint8Array"));
    // a size of its own, whatever its shape
    assert_eq!(read(&png(40, 36), "{width: 28, height: 56}"), "1,3,56,28");
    assert!(js
        .error(&format!("ec.ml.read_image({}, {{width: 28}})", png(4, 4)))
        .contains("height"));
    let size = js.text(&format!(
        "const z = ec.ml.image_size({}); `${{z.width}} ${{z.height}}`",
        png(40, 36)
    ));
    assert_eq!(size, "40 36");
    assert!(js
        .error("ec.ml.image_size(new Uint8Array([1]))")
        .contains("image refused: "));
    let same = "const [h, b] = [ec.ml.sha256, new Uint8Array([97, 98])];\
        `${h('ab') === h(b)} ${h('a', 'b') === h('ab')} ${h('ab').length}`";
    assert_eq!(js.text(same), "true false 64");
    assert!(js
        .error("ec.ml.read_image(new Uint8Array(1), {max_area: 100, multiple: 16})")
        .contains("max_area"));
}

#[test]
fn a_script_reads_its_models_text_and_json_files_and_nothing_else() {
    let dir = std::env::temp_dir().join(format!("moqui-ml-files-{}", std::process::id()));
    let model = dir.join("model");
    std::fs::create_dir_all(model.join("sub")).unwrap();
    std::fs::write(
        model.join("config.json"),
        r#"{"hidden_size": 64, "rope_scaling": null, "names": ["a", "b"]}"#,
    )
    .unwrap();
    std::fs::write(model.join("sub/notes.txt"), "héllo\n").unwrap();
    std::fs::write(model.join("bad.json"), "{not json").unwrap();
    std::fs::write(dir.join("secret.txt"), "outside").unwrap();
    let js = runtime_with(64 * 1024 * 1024, Some(model.clone()));
    assert_eq!(
        js.text("const c = ec.ml.read_json('config.json'); `${c.hidden_size} ${c.rope_scaling} ${c.names.join()}`"),
        "64 null a,b"
    );
    let absolute = model.join("sub/notes.txt").display().to_string();
    assert_eq!(js.text(&format!("ec.ml.read_text({absolute:?})")), "héllo\n");
    assert!(js.error("ec.ml.read_json('bad.json')").contains("is not JSON"));
    assert!(js.error("ec.ml.read_text('../secret.txt')").contains("outside"));
    assert!(js.error("ec.ml.read_text('missing.txt')").contains("missing.txt"));
    let none = runtime_with(64 * 1024 * 1024, None);
    assert!(none
        .error("ec.ml.read_text('config.json')")
        .contains("no model directory"));
    let _ = std::fs::remove_dir_all(&dir);
}
