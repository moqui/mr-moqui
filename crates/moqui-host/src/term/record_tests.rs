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

use super::{cast_output, history_output, strip_queries, Copies, Keep, Recorder, Wrote, HISTORY_MAX};

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-record-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn the_terminals_queries_are_left_out_and_a_split_one_waits_for_its_end() {
    let (kept, rest) = strip_queries(
        b"a\x1b[c b\x1b[>c c\x1b[6n d\x1b]11;?\x07 e\x1b[31mred\x1b]0;title\x07",
        false,
    );
    assert_eq!(kept, b"a b c d e\x1b[31mred\x1b]0;title\x07");
    assert!(rest.is_empty());
    // what a program copied to the clipboard is not copied again
    let (kept, _) = strip_queries(b"f\x1b]52;c;aGk=\x07 g\x1b]52;c;?\x1b\\ h\x1b]8;;/x\x07", true);
    assert_eq!(kept, b"f g h\x1b]8;;/x\x07");
    // a number is read as a terminal reads it
    let (kept, _) = strip_queries(
        b"i\x1b[06n j\x1b[?0\x006n k\x1b\x00[5n l\x1b]0\x0011;?\x07 m\x1b]4;1;?;2;?\x07 n\x1b[14;2t \x1b[?25h\x1b]104;1\x07",
        true,
    );
    assert_eq!(kept, b"i j k l m n \x1b[?25h\x1b]104;1\x07");
    let (kept, rest) = strip_queries(b"ok\x1b[3", false);
    assert_eq!((kept.as_slice(), rest), (&b"ok"[..], &b"\x1b[3"[..]));
    let (kept, rest) = strip_queries(b"ok\x1b[3", true);
    assert_eq!((kept.as_slice(), rest), (&b"ok\x1b[3"[..], &b""[..]));
}

/// The clipboard's sequence in each form a terminal takes it, and beside sequences it breaks off.
const COPIED: [&[u8]; 14] = [
    b"\x1b]52;c;aGk=\x07",
    b"\x1b]52;c;aGk=\x1b\\",
    b"\xc2\x9d52;c;aGk=\xc2\x9c",
    b"\xc2\x9d52;c;aGk=\x07",
    b"\x9d52;c;aGk=\x9c",
    b"\x1b]52;c;a\xe2\x9c\x9dk=\x07",
    b"\x1b]52;p;?\xc2\x9c",
    b"\x1b]52;c;\x18",
    // with zeros before its number, and controls the terminal passes over in it and before its bracket
    b"\x1b]0052;c;aGk=\x07",
    b"\x1b]5\x002;c;aGk=\x07",
    b"\x1b]\x0052\x01;c;aGk=\x1b\\",
    b"\x1b\x00]52;c;aGk=\x07",
    b"\x1b\x0a\x7f]\x0d0\x7f52;c;aGk=\xc2\x9c",
    b"\xc2\x9d0\x0052;c;aGk=\x07",
];

#[test]
fn a_copy_is_left_out_in_each_form_it_has() {
    for copy in COPIED {
        let shown = |before: &[u8], after: &[u8]| [before, copy, after].concat();
        let (kept, _) = strip_queries(&shown(b"a", b"b"), true);
        assert_eq!(kept, b"ab", "{copy:?}");
        // a title and a CSI sequence it breaks off are not taken for its beginning
        let (kept, _) = strip_queries(&shown(b"\x1b]0;title", b"b"), true);
        assert_eq!(kept, b"\x1b]0;titleb", "{copy:?}");
        let (kept, _) = strip_queries(&shown(b"\x1b[3", b"b"), true);
        assert_eq!(kept, b"\x1b[3b", "{copy:?}");
    }
    // a character whose bytes a control has is a character
    let text = "\u{1b}]0;caf\u{e9} \u{271d}\u{7}\u{271d}\u{1b}[1m\u{49d}";
    assert_eq!(strip_queries(text.as_bytes(), true).0, text.as_bytes());
}

#[test]
fn a_window_that_watches_shows_all_but_the_copies_however_they_are_cut() {
    let shown = "\u{1b}[31mr\u{e9}d\u{1b}[0m\u{1b}]0;a title\u{7}\u{1b}]8;;https://example.com/a\u{1b}\\\u{271d}";
    for copy in COPIED {
        let all = [shown.as_bytes(), copy, shown.as_bytes(), copy, b"end"].concat();
        let wanted = [shown.as_bytes(), shown.as_bytes(), b"end"].concat();
        for size in [1, 2, 3, 5, 7, all.len()] {
            let mut copies = Copies::default();
            let kept: Vec<u8> = all.chunks(size).flat_map(|chunk| copies.without(chunk)).collect();
            assert_eq!(kept, wanted, "{copy:?} by {size}");
        }
    }
    // an ordinary sequence and a query go on: this is the window's own output, also where its number begins as a copy's
    let mut copies = Copies::default();
    let titles = b"\x1b]5;0;?\x07\x1b]520;x\x07\x1b]0;t\x07\x1b\x00[1m";
    let kept: Vec<u8> = titles.chunks(1).flat_map(|chunk| copies.without(chunk)).collect();
    assert_eq!(kept, titles);
    // one whose number never comes is held no longer than a while, and is left out
    let mut copies = Copies::default();
    assert!(copies.without(b"\x1b]").is_empty());
    for _ in 0..3 {
        assert!(copies.without(&[b'0'; 4000]).is_empty());
    }
    assert!(copies.held.len() < 8);
    assert_eq!(copies.without(b"52;c;aGk=\x07end"), b"end");
    let mut copies = Copies::default();
    assert_eq!(copies.without(b"\x1b[6n\x1b]11;?\x07"), b"\x1b[6n\x1b]11;?\x07");
}

#[test]
fn a_recording_is_asciicast_with_its_resizes_and_stops_at_its_limit() {
    let dir = scratch("file");
    let path = dir.join("bob").join("s1-1.cast");
    let mut recorder = Recorder::start(
        Keep::File {
            path: path.clone(),
            limit: 40,
        },
        80,
        24,
    )
    .unwrap();
    assert_eq!(recorder.output(b"hello \xc3").unwrap(), Wrote::Kept);
    assert_eq!(recorder.output(b"\xa9 \x1b[6nworld\r\n").unwrap(), Wrote::Kept);
    recorder.resize(100, 30).unwrap();
    assert_eq!(recorder.output(&[b'x'; 40]).unwrap(), Wrote::Full);
    assert_eq!(recorder.output(b"more").unwrap(), Wrote::Full);
    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let header: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(
        (header["version"].as_u64(), header["width"].as_u64()),
        (Some(2), Some(80))
    );
    assert!(lines.iter().any(|line| line.contains(r#""r","100x30""#)), "{text}");
    assert!(!text.contains("more"));
    assert_eq!(&cast_output(&path)[..16], "hello é world\r\n".as_bytes());
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(
        std::fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// A copy longer than what a recorder carries is left out too, however it comes.
#[test]
fn a_long_copy_is_not_recorded() {
    let dir = scratch("copy");
    let path = dir.join("s1.cast");
    let keep = Keep::File {
        path: path.clone(),
        limit: 1 << 20,
    };
    let mut recorder = Recorder::start(keep, 80, 24).unwrap();
    let copy = [
        &b"before \x1b]0"[..],
        b"52;c;",
        &[b'Q'; 20_000],
        b"\x07after \x1b]52;c;QQ",
    ]
    .concat();
    for chunk in copy.chunks(1000) {
        recorder.output(chunk).unwrap();
    }
    recorder.finish().unwrap();
    assert_eq!(cast_output(&path), b"before after ");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_history_rolls_its_segments_and_reads_back_in_order() {
    let dir = scratch("history");
    let keep = || Keep::History {
        dir: dir.clone(),
        stem: "s1-history".to_string(),
    };
    let mut recorder = Recorder::start(keep(), 80, 24).unwrap();
    let chunk = vec![b'y'; 256 * 1024];
    for _ in 0..48 {
        recorder.output(&chunk).unwrap();
    }
    recorder.output(b"the end").unwrap();
    recorder.finish().unwrap();
    let kept = history_output(&dir, "s1-history");
    assert!(kept.len() as u64 <= HISTORY_MAX, "{}", kept.len());
    assert!(kept.len() as u64 > HISTORY_MAX / 2);
    assert!(kept.ends_with(b"the end"));
    // started again, it goes on after what it kept
    let mut again = Recorder::start(keep(), 80, 24).unwrap();
    again.output(b" again").unwrap();
    again.finish().unwrap();
    assert!(history_output(&dir, "s1-history").ends_with(b"the end again"));
    super::remove_history(&dir, "s1-history");
    assert!(history_output(&dir, "s1-history").is_empty());
    let _ = std::fs::remove_dir_all(dir);
}
