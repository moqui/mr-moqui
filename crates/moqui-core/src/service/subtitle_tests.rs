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

//! Subtitles made here, of made up words.

use super::*;
use crate::resource::source::MemorySource;

fn vtt(text: &str) -> String {
    written(&cues(text).unwrap())
}

/// The text of one cue with this line in it.
fn text(line: &str) -> String {
    cues(&format!("1\n00:00:01,000 --> 00:00:02,000\n{line}\n"))
        .unwrap()
        .pop()
        .map_or_else(String::new, |cue| cue.text)
}

#[test]
fn subrip_is_written_as_webvtt() {
    let srt = "1\r\n00:00:01,500 --> 00:00:03,000\r\nGood morning, <i>Bob</i>.\r\nTea?\r\n\r\n2\r\n01:02:03,04 --> 01:02:05,000\r\n{\\an8}Yes & no\r\n";
    assert_eq!(
        vtt(srt),
        "WEBVTT\n\n00:00:01.500 --> 00:00:03.000\nGood morning, <i>Bob</i>.\nTea?\n\n01:02:03.040 --> 01:02:05.000 line:0\nYes &amp; no\n"
    );
    // with no empty line between them, in another order, and one without an end
    let joined = "2\n00:00:05,000 --> 00:00:06,000\nsecond\n1\n00:00:01,000 --> 00:00:02,000\nfirst\n3\n00:00:09,000 --> 00:00:08,000\nnever\n";
    let said: Vec<String> = cues(joined).unwrap().into_iter().map(|cue| cue.text).collect();
    assert_eq!(said, ["first", "second"]);
}

#[test]
fn webvtt_keeps_its_places_and_none_of_its_styles() {
    let given = "WEBVTT - of Bob\n\nSTYLE\n::cue { color: red }\n\nNOTE\nfor Carol\n\nintro\n00:01.000 --> 00:02.000 align:start line:10% region:one position:5%,line-left size:200%\n<v Bob>Hello <c.loud>there</c> &amp; <00:00:01.500>you</v>\n";
    assert_eq!(
        vtt(given),
        "WEBVTT\n\n00:00:01.000 --> 00:00:02.000 align:start line:10% position:5%,line-left\nHello there &amp; you\n"
    );
}

#[test]
fn what_is_no_tag_of_three_is_text() {
    assert_eq!(
        text("<B>loud</B> <font color=\"#fff\">white</font>"),
        "<b>loud</b> white"
    );
    assert_eq!(
        text("<script>1 < 2 && 3 > 2</script>"),
        "&lt;script&gt;1 &lt; 2 &amp;&amp; 3 &gt; 2&lt;/script&gt;"
    );
    assert_eq!(text("<b><i>both</b> one"), "<b><i>both</i></b><i> one</i>");
    assert_eq!(text("a --&gt; b</u>"), "a --&gt; b");
    assert_eq!(text("{\\fad(1,2)}{no place}"), "{no place}");
    assert_eq!(text("<i></i> "), "");
}

#[test]
fn letters_are_read_as_they_were_written() {
    let line = "1\n00:00:01,000 --> 00:00:02,000\nGrüße, Bob\n";
    let wide = |of: fn(u16) -> [u8; 2]| line.encode_utf16().flat_map(of).collect::<Vec<u8>>();
    let marked = |mark: &[u8], bytes: Vec<u8>| [mark, &bytes].concat();
    let files = [
        (line.as_bytes().to_vec(), "UTF-8"),
        (marked(&[0xef, 0xbb, 0xbf], line.as_bytes().to_vec()), "UTF-8"),
        (marked(&[0xff, 0xfe], wide(u16::to_le_bytes)), "UTF-16LE"),
        (marked(&[0xfe, 0xff], wide(u16::to_be_bytes)), "UTF-16BE"),
        (wide(u16::to_le_bytes), "UTF-16LE"),
        (wide(u16::to_be_bytes), "UTF-16BE"),
        (WINDOWS_1252.encode(line).0.into_owned(), "windows-1252"),
    ];
    for (bytes, name) in files {
        let (text, encoding) = decoded(&bytes, "de");
        assert_eq!((encoding, cues(&text).unwrap()[0].text.as_str()), (name, "Grüße, Bob"));
    }
    let russian = WINDOWS_1251.encode("Привет").0.into_owned();
    assert_eq!(decoded(&russian, "ru"), ("Привет".to_string(), "windows-1251"));
}

#[test]
fn a_track_of_a_film_is_one_of_those_taken_out() {
    let lines = "{\"s\":2,\"b\":1000,\"e\":2000,\"t\":\"<i>Hello</i>\\nBob\"}\n{\"s\":3,\"b\":1000,\"e\":2000,\"t\":\"Hallo\"}\nno line\n";
    let made = written(&taken(lines.as_bytes(), 2).unwrap());
    assert_eq!(made, "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n<i>Hello</i>\nBob\n");
    assert!(taken(lines.as_bytes(), 4).unwrap().is_empty());
}

#[test]
fn files_and_cues_have_a_limit() {
    let long = text(&"word ".repeat(1000));
    assert!(long.chars().count() <= MOST_TEXT);
    let large = MemorySource::new(vec![b' '; usize::try_from(MOST_BYTES).unwrap() + 1]);
    assert_eq!(whole(&large, MOST_BYTES), Err(Fault::TooLarge));
    // lines of nothing but beginnings are read in no more time than others
    let begun = "<".repeat(200_000) + &"{\\".repeat(100_000);
    assert!(text(&begun).starts_with("&lt;&lt;"));
    assert!(cues("no subtitles\n\nat all").unwrap().is_empty());
    // what is written has one too
    let one = format!("00:00:01,000 --> 00:00:02,000\n{}\n\n", "&".repeat(MOST_TEXT));
    assert_eq!(cues(&one.repeat(MOST_WRITTEN / 10_000)), Err(Fault::TooLarge));
}
