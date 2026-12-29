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

//! The attached wireframes' names and checks (plans/archive/Dev-HEMP.md H20).

use super::*;

#[test]
fn an_attached_image_is_named_for_its_outline_and_checked_by_its_bytes() {
    assert!(image_of("Pack", "Pack.png"));
    assert!(image_of("Pack", "Pack-2.SVG"));
    assert!(!image_of("Pack", "Pack-x.png"));
    assert!(!image_of("Pack", "Package.png"));
    assert!(!image_of("Pack", "Pack.xml"));
    assert_eq!(next_image_name(&[], "Pack", "png"), "Pack.png");
    assert_eq!(
        next_image_name(&["Pack.png".into(), "Pack-2.svg".into()], "Pack", "jpg"),
        "Pack-3.jpg"
    );
    assert_eq!(next_image_name(&["Pack-2.png".into()], "Pack", "png"), "Pack-3.png");
    assert_eq!(image_extension("a.PNG", b"\x89PNG\r\n\x1a\nrest").unwrap(), "png");
    assert_eq!(image_extension("a.jpeg", &[0xff, 0xd8, 0xff, 0xe0]).unwrap(), "jpg");
    assert_eq!(
        image_extension("a.svg", b"<?xml version=\"1.0\"?><svg/>").unwrap(),
        "svg"
    );
    assert!(image_extension("a.png", b"<svg/>").is_err());
    assert!(image_extension("a.html", b"<svg/>").is_err());
}

#[test]
fn a_files_images_are_named_for_it_when_it_is_renamed() {
    let dir = std::env::temp_dir().join(format!("dev-aide-image-moves-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["Pack.png", "Pack-2.svg", "Packing.png", "Pack.xml"] {
        std::fs::write(dir.join(name), "x").unwrap();
    }
    let found = moves(&dir, "Pack", "Ship");
    let _ = std::fs::remove_dir_all(&dir);
    let pair = |from: &str, to: &str| (from.to_string(), to.to_string());
    assert_eq!(found, [pair("Pack-2.svg", "Ship-2.svg"), pair("Pack.png", "Ship.png")]);
}

#[test]
fn an_image_is_written_to_a_new_file_and_never_over_one() {
    let dir = std::env::temp_dir().join(format!("dev-aide-outline-images-{}", std::process::id()));
    let path = dir.join("outline").join("Pack.png");
    write_new(&path, "outline/Pack.png", b"first").unwrap();
    let again = write_new(&path, "outline/Pack.png", b"second").unwrap_err().to_string();
    assert!(again.contains("outline/Pack.png is there already"), "{again}");
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    let _ = std::fs::remove_dir_all(&dir);
}
