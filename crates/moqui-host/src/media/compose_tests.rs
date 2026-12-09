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

use std::collections::BTreeMap;

use super::*;
use crate::media::types::{RecordingPart, RecordingPeriod, RecordingPerson};

/// Inputs that remember what was put.
#[derive(Default)]
struct Put {
    sources: Vec<String>,
    pictures: Vec<(String, usize)>,
}

impl Inputs for Put {
    fn source(&mut self, location: &str) -> Result<String, JobError> {
        self.sources.push(location.to_string());
        Ok(format!("/job/in/s{}", self.sources.len()))
    }

    fn picture(&mut self, name: &str, png: &[u8]) -> Result<String, JobError> {
        assert!(png.starts_with(b"\x89PNG"), "{name} is a PNG");
        self.pictures.push((name.to_string(), png.len()));
        Ok(format!("/job/in/{name}.png"))
    }
}

fn part(location: &str, kind: PartKind, name: &str, who: &str, offset: u64, duration: u64) -> RecordingPart {
    RecordingPart {
        location: location.to_string(),
        kind,
        name: name.to_string(),
        participant: Some(who.to_string()),
        start_offset_ms: offset,
        duration_ms: duration,
    }
}

/// Three people and a screen share: ann's camera cut in two, bob joining late with no camera, cy's camera and screen;
/// an empty period between two with segments.
fn export() -> RecordingExport {
    let people = [("p1", "Ann Lee"), ("p2", "Bob"), ("p3", "Cy")]
        .into_iter()
        .map(|(id, name)| {
            (
                id.to_string(),
                RecordingPerson {
                    name: name.to_string(),
                    avatar: None,
                },
            )
        })
        .collect::<BTreeMap<_, _>>();
    RecordingExport {
        periods: vec![
            RecordingPeriod {
                parts: vec![
                    part("db://r/1.webm", PartKind::Camera, "Ann Lee", "p1", 0, 30_000),
                    part("db://r/2.webm", PartKind::Camera, "Ann Lee", "p1", 31_000, 9_000),
                    part("db://r/3.ogg", PartKind::Audio, "Ann Lee", "p1", 0, 40_000),
                    part("db://r/4.ogg", PartKind::Audio, "Bob", "p2", 12_500, 27_500),
                    part("db://r/5.webm", PartKind::Camera, "Cy", "p3", 250, 39_000),
                    part("db://r/6.webm", PartKind::Screen, "Cy · screen", "p3", 5_000, 20_000),
                    part("db://r/7.ogg", PartKind::Mix, "Everyone (mixed)", "mix", 0, 40_100),
                ],
            },
            RecordingPeriod { parts: Vec::new() },
            RecordingPeriod {
                parts: vec![
                    part("db://r/8.webm", PartKind::Camera, "Ann Lee", "p1", 40, 5_000),
                    part("db://r/9.ogg", PartKind::Mix, "Everyone (mixed)", "mix", 0, 5_020),
                ],
            },
        ],
        people,
        audio_only: false,
        screen_large: true,
        mp4: false,
        width: 1281,
        height: 720,
    }
}

fn dirs() -> JobDirs {
    JobDirs {
        inputs: vec!["/job/in".to_string()],
        work: "/job/work".to_string(),
        max_input_bytes: None,
    }
}

#[test]
fn a_recording_is_laid_out_by_its_manifest() {
    let mut put = Put::default();
    let compose = request(
        &export(),
        &mut put,
        dirs(),
        "/job/work/recording.webm".to_string(),
        Preset::WebVideo,
        TranscodeParams::default(),
    )
    .unwrap();
    // the empty period is left out; each period as long as its last segment's end
    assert_eq!(compose.periods.len(), 2);
    assert_eq!(compose.periods[0].duration_ms, 40_100);
    assert_eq!(compose.periods[1].duration_ms, 5_040);
    assert!(compose
        .periods
        .iter()
        .all(|period| period.layout == Layout::ScreenLarge));
    // the size even
    assert_eq!((compose.width, compose.height), (1280, 720));
    // each segment at its offset, its kind and its person's tile; the mix with no pictures
    let first = &compose.periods[0].segments;
    let placed: Vec<(SegmentKind, u64, Option<&str>)> = first
        .iter()
        .map(|s| (s.kind, s.start_offset_ms, s.participant.as_deref()))
        .collect();
    assert_eq!(
        placed,
        vec![
            (SegmentKind::Camera, 0, Some("p1")),
            (SegmentKind::Camera, 31_000, Some("p1")),
            (SegmentKind::Audio, 0, Some("p1")),
            (SegmentKind::Audio, 12_500, Some("p2")),
            (SegmentKind::Camera, 250, Some("p3")),
            (SegmentKind::Screen, 5_000, Some("p3")),
            (SegmentKind::Mix, 0, Some("mix")),
        ]
    );
    assert!(first[6].label.is_none() && first[6].avatar.is_none());
    // a label per name (ann, bob, cy, cy's screen) and a card per person, each drawn once and shared
    assert_eq!(first[0].label, first[1].label);
    assert_eq!(first[0].avatar, first[2].avatar);
    assert_eq!(first[4].avatar, first[5].avatar);
    assert_ne!(first[4].label, first[5].label);
    assert_eq!(compose.periods[1].segments[0].avatar, first[0].avatar);
    let labels = put
        .pictures
        .iter()
        .filter(|(name, _)| name.starts_with("label-"))
        .count();
    let cards = put
        .pictures
        .iter()
        .filter(|(name, _)| name.starts_with("card-"))
        .count();
    assert_eq!((labels, cards), (4, 3));
    // every source copied once
    assert_eq!(put.sources.len(), 9);
    // the request passes the protocol's checks (tiles, names, offsets)
    let line = moqui_media::proto::Request::new(1, moqui_media::proto::Command::Compose(compose.clone()))
        .encode()
        .unwrap();
    assert!(moqui_media::proto::Request::decode(&line).is_ok());
}

#[test]
fn the_sound_alone_sends_only_the_mix() {
    let mut export = export();
    export.audio_only = true;
    let mut put = Put::default();
    let compose = request(
        &export,
        &mut put,
        dirs(),
        "/job/work/recording.mp3".to_string(),
        Preset::WebAudio,
        TranscodeParams::default(),
    )
    .unwrap();
    assert_eq!(compose.periods.len(), 2);
    assert!(compose
        .periods
        .iter()
        .flat_map(|period| &period.segments)
        .all(|segment| segment.kind == SegmentKind::Mix && segment.label.is_none()));
    assert_eq!(compose.periods[0].duration_ms, 40_100);
    assert!(put.pictures.is_empty());
    assert_eq!(
        put.sources,
        vec!["db://r/7.ogg".to_string(), "db://r/9.ogg".to_string()]
    );
    // a recording with no mix has no sound to export
    for period in &mut export.periods {
        period.parts.retain(|part| part.kind != PartKind::Mix);
    }
    let refused = request(
        &export,
        &mut Put::default(),
        dirs(),
        "/job/work/recording.mp3".to_string(),
        Preset::WebAudio,
        TranscodeParams::default(),
    );
    assert!(matches!(refused, Err(JobError::Refused(_))));
}

#[test]
fn a_long_name_is_cut_to_the_protocols_most() {
    let mut export = export();
    export.periods[0].parts[0].name = "é".repeat(MAX_NAME);
    let compose = request(
        &export,
        &mut Put::default(),
        dirs(),
        "/job/work/recording.webm".to_string(),
        Preset::WebVideo,
        TranscodeParams::default(),
    )
    .unwrap();
    let name = &compose.periods[0].segments[0].name;
    assert!(name.len() <= MAX_NAME && name.chars().all(|c| c == 'é'));
}
