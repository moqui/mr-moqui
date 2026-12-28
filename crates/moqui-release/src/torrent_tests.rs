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

use sha2::{Digest, Sha256};

use super::{hex, piece_length, run};
use crate::testutil::scratch;

const NAME: &str = "mr-moqui-9.9.9-source.tar.gz";

fn seeds() -> Vec<String> {
    // the second as docs/release-homes may have it, with a slash at its end
    vec![
        "https://one.example/v9.9.9".to_string(),
        "https://two.example/releases/v9.9.9/".to_string(),
    ]
}

/// The size of a file, and the size and SHA-256 of the whole torrent that libtorrent 2.0.11 makes of it with the same
/// pieces and web seeds, its creation date left out: the file is `(i * 7 + (i >> 8) * 13 + (i >> 16) * 29) & 255` at
/// each `i`. Under a block; under a piece, its blocks no power of two; one piece; a second one of a byte; five.
const LIBTORRENT: [(u64, usize, &str); 5] = [
    (
        10_000,
        402,
        "b770c497573f26e89fabb5d4f558ad625c1ac9d91d4b11f99e577b1155db9064",
    ),
    (
        3 * 16_384 - 5,
        402,
        "b3cfecb53ea6357339a79d80c9e390b7298285233fcdc03fbdc7f076a4dfbfc2",
    ),
    (
        262_144,
        404,
        "4838d52a1fc5e9c57a66ca2a4cfb9f6065234fe7548796249e9b0423fa84feb4",
    ),
    (
        262_145,
        526,
        "24b72de3cd87b99859a6dbabc54dad530a8c763a6255340014d20e2f67b31e64",
    ),
    (
        5 * 262_144 - 7,
        686,
        "b0cca7451fd477309cbcc91761aa7cd5db47a5215fd71f0aaf97903ed5fa6bee",
    ),
];

#[test]
fn a_torrent_is_the_one_libtorrent_makes() {
    let dir = scratch("torrent");
    let file = dir.join(NAME);
    for (size, length, sum) in LIBTORRENT {
        let data: Vec<u8> = (0..size)
            .map(|i| u8::try_from((i * 7 + (i >> 8) * 13 + (i >> 16) * 29) & 255).unwrap())
            .collect();
        std::fs::write(&file, data).unwrap();
        run(&seeds(), &[file.to_string_lossy().into_owned()]).unwrap();
        let torrent = std::fs::read(dir.join(format!("{NAME}.torrent"))).unwrap();
        assert_eq!(
            (torrent.len(), hex(&Sha256::digest(&torrent)).as_str()),
            (length, sum),
            "{size} bytes"
        );
    }
}

#[test]
fn pieces_double_when_there_would_be_too_many() {
    let mib = 1024 * 1024;
    assert_eq!(piece_length(1), mib / 4);
    assert_eq!(piece_length(512 * mib), mib / 4);
    assert_eq!(piece_length(512 * mib + 1), mib / 2);
    assert_eq!(piece_length(1_035_314_475), mib / 2);
    assert_eq!(piece_length(5000 * mib), 4 * mib);
}

#[test]
fn what_makes_no_torrent_is_refused() {
    let dir = scratch("torrent-refused");
    let path = |name: &str, text: &str| {
        let file = dir.join(name);
        std::fs::write(&file, text).unwrap();
        file.to_string_lossy().into_owned()
    };
    let refused = |seeds: &[String], file: &str| run(seeds, &[file.to_string()]).unwrap_err();
    assert!(refused(&seeds(), &path("empty.tar.gz", "")).contains("is empty"));
    assert!(refused(&seeds(), &path("a file.tar.gz", "x")).contains("is named with"));
    let good = path("good.tar.gz", "x");
    assert!(refused(&[], &good).contains("needs --web-seed"));
    assert!(refused(&["http://one.example/v1".to_string()], &good).contains("is not https"));
    assert!(!dir.join("good.tar.gz.torrent").exists());
}
