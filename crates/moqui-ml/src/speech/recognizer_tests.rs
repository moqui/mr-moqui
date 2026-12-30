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

use std::io::Write;

use super::*;

/// A model's file is a download: one that unzips to more than the most a file may be is refused, not read into memory
/// whole, and one that is no recognizer is an error, not a panic.
#[test]
fn a_file_is_unzipped_up_to_a_limit_and_a_broken_one_is_refused() {
    let dir = std::env::temp_dir().join(format!("moqui-ml-recognizer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let zip = |name: &str, bytes: &mut dyn std::io::Read| {
        let path = dir.join(name);
        let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::copy(bytes, &mut out).expect("zips");
        std::fs::write(&path, out.finish().expect("zips")).expect("written");
        path
    };
    let small = zip("small.bin.gz", &mut &b"hello"[..]);
    assert_eq!(read(&small).expect("reads"), b"hello");
    let large = zip("large.bin.gz", &mut std::io::repeat(0).take(MAX_FILE + 1));
    assert!(
        std::fs::metadata(&large).expect("there").len() < 4 << 20,
        "it is small on the disk"
    );
    assert!(read(&large)
        .expect_err("too large")
        .to_string()
        .contains("over 256 MiB"));

    let mut plain = std::fs::File::create(dir.join("plain.gz")).expect("a file");
    plain.write_all(b"not gzip").expect("written");
    assert!(read(&dir.join("plain.gz")).is_err());
    assert!(Recognizer::load(&small, &small, None).is_err());
    let _ = std::fs::remove_dir_all(dir);
}
