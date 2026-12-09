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

//! A file's audio for a transcript (plans/Machine-Learning.md §2.9): WAV and Ogg Opus read in place, any other file
//! through a fake media helper (`phone-wav` at 16 kHz, removed by the caller), and refused `notAvailable` without one.

use std::cell::RefCell;
use std::collections::HashMap;

use super::{in_process_type, prepare, refusal_of, Ops, PRESET, SPEECH_RATE};
use crate::media::{JobError, MediaParams};

/// A job the fake helper ran: its source, preset, rate and loudness.
type Job = (String, String, Option<u32>, bool);

/// Files in memory and a fake media helper that writes a WAV for anything, or is not there.
struct Fake {
    files: RefCell<HashMap<String, Vec<u8>>>,
    helper: bool,
    jobs: RefCell<Vec<Job>>,
    deleted: RefCell<Vec<String>>,
}

impl Fake {
    fn new(helper: bool, files: &[(&str, Vec<u8>)]) -> Fake {
        Fake {
            files: RefCell::new(
                files
                    .iter()
                    .map(|(name, bytes)| (name.to_string(), bytes.clone()))
                    .collect(),
            ),
            helper,
            jobs: RefCell::new(Vec::new()),
            deleted: RefCell::new(Vec::new()),
        }
    }
}

impl Ops for Fake {
    fn read(&self, location: &str) -> Option<Vec<u8>> {
        self.files.borrow().get(location).cloned()
    }

    fn transcode(&self, location: &str, preset: &str, params: &MediaParams, output: &str) -> Result<(), JobError> {
        if !self.helper {
            return Err(JobError::NotAvailable("no mr-gpl-helper at /opt/x".to_string()));
        }
        self.jobs.borrow_mut().push((
            location.to_string(),
            preset.to_string(),
            params.sample_rate,
            params.loudness,
        ));
        let wav = moqui_audio::wav::write(&[0i16; 1_600], SPEECH_RATE);
        self.files.borrow_mut().insert(output.to_string(), wav);
        Ok(())
    }

    fn delete(&self, location: &str) {
        self.deleted.borrow_mut().push(location.to_string());
    }

    fn temp_name(&self) -> String {
        "t1".to_string()
    }
}

fn wav() -> Vec<u8> {
    moqui_audio::wav::write(&[0i16; 480], 48_000)
}

fn ogg() -> Vec<u8> {
    moqui_audio::ogg::encode_opus(&[0i16; 960], 1).unwrap()
}

#[test]
fn a_wav_or_ogg_opus_file_is_read_in_place() {
    let fake = Fake::new(true, &[("db://a/talk.wav", wav()), ("db://a/note.ogg", ogg())]);
    let wav = prepare(&fake, "db://a/talk.wav", "").unwrap();
    assert_eq!((wav.media_type, wav.temporary), ("audio/wav", false));
    assert_eq!(wav.location, "db://a/talk.wav");
    let ogg = prepare(&fake, "db://a/note.ogg", "Note.OGG").unwrap();
    assert_eq!((ogg.media_type, ogg.temporary), ("audio/ogg", false));
    assert!(fake.jobs.borrow().is_empty(), "no job for either");
    assert_eq!(in_process_type(b"RIFF\x00\x00\x00\x00AVI LIST"), None);
}

#[test]
fn any_other_file_goes_through_the_helper_as_a_16_khz_wav() {
    let mp3 = b"ID3\x04\x00\x00\x00\x00\x00\x00 an mp3".to_vec();
    let fake = Fake::new(
        true,
        &[
            ("db://a/talk.mp3", mp3),
            ("db://a/fake.wav", b"not a wav at all".to_vec()),
        ],
    );
    let made = prepare(&fake, "db://a/talk.mp3", "talk.mp3").unwrap();
    assert_eq!((made.media_type, made.temporary), ("audio/wav", true));
    assert_eq!(made.location, "runtime://tmp/speech-audio/t1.wav");
    // a file named .wav that is not one goes to the helper too
    prepare(&fake, "db://a/fake.wav", "").unwrap();
    let jobs = fake.jobs.borrow();
    assert_eq!(jobs.len(), 2);
    assert_eq!(
        jobs[0],
        ("db://a/talk.mp3".to_string(), PRESET.to_string(), Some(16_000), true)
    );
}

#[test]
fn without_a_helper_only_wav_and_ogg_opus_are_taken() {
    let fake = Fake::new(false, &[("db://a/talk.m4a", b"\x00\x00\x00\x20ftypM4A ".to_vec())]);
    let refused = prepare(&fake, "db://a/talk.m4a", "").unwrap_err();
    assert_eq!(refused.reason, "notAvailable");
    assert!(!refused.text.contains('/'), "no path: {}", refused.text);
    let bad = refusal_of(&JobError::Helper {
        code: "bad_input".to_string(),
        message: "Invalid data found when processing input /tmp/w0/in/a".to_string(),
    });
    assert_eq!(bad.reason, "badAudio");
    assert_eq!(refusal_of(&JobError::Busy).reason, "busy");
}
