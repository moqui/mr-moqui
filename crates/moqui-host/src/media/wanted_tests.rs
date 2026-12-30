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

//! What a player waits for: how many at once, in which order, and when it ends.

use moqui_media::proto::{Command, StreamInfo};

use super::super::tests::{base, config, fake, jobs as jobs_on, ready, start, Scratch};
use super::*;

const LONG: Duration = Duration::from_secs(600);

fn is_waiting(wanting: &Wanting, base: &str) -> Option<bool> {
    match wanting.state(base) {
        Some(VariantState::Wanted(wanted)) => Some(wanted.is_waiting),
        _ => None,
    }
}

/// One job for all who ask, a few for a user, the films in their order and what codes no picture beside them.
#[test]
fn films_are_converted_one_after_another() {
    let wanting = Wanting::default();
    let turn = |base: &str| wanting.wait_turn(base, 1, LONG, || false);
    assert!(wanting.take("first", "bob", true).unwrap().is_some());
    assert!(wanting.take("first", "carol", true).unwrap().is_none());
    assert!(wanting.take("second", "carol", true).unwrap().is_some());
    assert!(wanting.take("words", "bob", false).unwrap().is_some());
    assert_eq!(is_waiting(&wanting, "first"), Some(true));
    turn("first").unwrap();
    turn("words").unwrap();
    assert_eq!(is_waiting(&wanting, "first"), Some(false));
    wanting.went("first", Some(0.5), LONG);
    let half = Wanted {
        fraction: Some(0.5),
        is_waiting: false,
    };
    assert_eq!(wanting.state("first"), Some(VariantState::Wanted(half)));
    std::thread::scope(|scope| {
        let second = scope.spawn(|| turn("second"));
        assert_eq!(is_waiting(&wanting, "second"), Some(true));
        wanting.done("first", Ok(()));
        second.join().unwrap().unwrap();
    });
    assert_eq!(is_waiting(&wanting, "second"), Some(false));
    assert_eq!(wanting.state("first"), None);
    for n in 0..MOST_OF_USER - 1 {
        assert!(wanting.take(&n.to_string(), "bob", true).unwrap().is_some());
    }
    assert_eq!(wanting.take("more", "bob", true).unwrap_err(), JobError::Busy);
}

/// A film that keeps its picture waits for none, until its picture is coded after all.
#[test]
fn a_film_that_keeps_its_picture_waits_for_none() {
    let wanting = Wanting::default();
    let turn = |base: &str, stops: bool| wanting.wait_turn(base, 1, LONG, || stops);
    wanting.take("whole", "bob", true).unwrap();
    turn("whole", false).unwrap();
    wanting.take("sound", "carol", false).unwrap();
    turn("sound", false).unwrap();
    assert_eq!(is_waiting(&wanting, "sound"), Some(false));
    wanting.is_coded_after_all("sound");
    assert_eq!(is_waiting(&wanting, "sound"), Some(true));
    assert!(turn("sound", true).is_err());
    wanting.done("whole", Ok(()));
    turn("sound", false).unwrap();
    // it has its turn, which is not asked for again
    wanting.is_coded_after_all("sound");
    assert_eq!(is_waiting(&wanting, "sound"), Some(false));
}

/// Without an ask its job is cancelled, waiting or at work; what was cancelled may be asked for again at once, and what failed
/// is answered so for a while.
#[test]
fn what_nobody_waits_for_ends() {
    let wanting = Wanting::default();
    let cancel = wanting.take("film", "bob", true).unwrap().unwrap();
    let over = wanting.wait_turn("film", 1, Duration::ZERO, || false).unwrap_err();
    assert_eq!(over.reason_code(), "cancelled");
    wanting.went("film", None, LONG);
    assert!(!cancel.load(Ordering::Relaxed));
    wanting.went("film", None, Duration::ZERO);
    assert!(cancel.load(Ordering::Relaxed));
    wanting.done("film", Err(over));
    assert_eq!(wanting.failed_lately("film"), None);
    wanting.done("film", Err(JobError::NoSpace));
    assert_eq!(wanting.failed_lately("film"), Some(JobError::NoSpace));
}

/// A part is kept where one container holds it: the picture first.
#[test]
fn a_film_keeps_what_a_web_container_holds() {
    let film = |video: &str, audio: &str| MediaInfo {
        streams: [(StreamKind::Video, video), (StreamKind::Audio, audio)]
            .into_iter()
            .map(|(kind, codec)| StreamInfo {
                kind,
                codec: codec.to_string(),
                ..StreamInfo::default()
            })
            .collect(),
        ..MediaInfo::default()
    };
    let of = |video: &str, audio: &str| {
        kept(&film(video, audio), true, true).map(|params| (params.web_format, params.keep_video, params.keep_audio))
    };
    let (mp4, webm) = (Some(WebFormat::Mp4), Some(WebFormat::Webm));
    assert_eq!(of("h264", "aac"), Some((mp4, true, true)));
    assert_eq!(of("hevc", "dts"), Some((mp4, true, false)));
    assert_eq!(of("vp8", "vorbis"), Some((webm, true, true)));
    assert_eq!(of("mpeg4", "opus"), Some((webm, false, true)));
    assert_eq!(of("mpeg4", "mp3"), None);
    assert_eq!(kept(&film("h264", "aac"), false, false), None);
}

/// The lines of a film's subtitles are stored as the helper made them, and its directory goes.
#[test]
fn subtitles_are_taken_out_by_the_helper() {
    let scratch = Scratch::new("subtitles");
    let fake = fake(|_| {});
    let pool = start(&fake, config());
    ready(&pool);
    let source = jobs::SourceInput::file(&scratch.source("film.mkv")).unwrap();
    let mut is_stored = false;
    jobs_on(&pool, &base(&scratch))
        .subtitles(source, |file| {
            is_stored = file.is_file();
            Ok(())
        })
        .unwrap();
    assert!(is_stored);
    let is_asked = |command: &Command| matches!(command, Command::Subtitles(_));
    assert!(fake.requests().iter().any(|request| is_asked(&request.command)));
    assert_eq!(scratch.jobs_left(), 0);
}
