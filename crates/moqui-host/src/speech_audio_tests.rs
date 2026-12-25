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

//! A file's audio for a transcript (plans/archive/Machine-Learning.md §2.9): WAV and Ogg Opus read in place, any other
//! file through a fake media helper (`phone-wav` at 16 kHz, removed by the caller), and refused `notAvailable` without
//! one; only a file's first bytes read to tell its type, and the byte cap (`calls/transcript@max-file-mb`) kept.

use std::cell::RefCell;
use std::collections::HashMap;

use super::{in_process_type, prepare, refusal_of, Limits, Ops, HEAD_BYTES, PRESET, SPEECH_RATE};
use crate::media::{JobError, MediaParams};

/// A job the fake helper ran: its source, preset, rate, loudness and where it cut the sound.
type Job = (String, String, Option<u32>, bool, Option<u64>);

/// Files in memory and a fake media helper that writes a WAV for anything, or is not there.
struct Fake {
    files: RefCell<HashMap<String, Vec<u8>>>,
    helper: bool,
    /// The size of what the helper makes, as its stat says.
    made_size: Option<u64>,
    jobs: RefCell<Vec<Job>>,
    deleted: RefCell<Vec<String>>,
    /// The most bytes any read asked for.
    most_read: RefCell<usize>,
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
            made_size: None,
            jobs: RefCell::new(Vec::new()),
            deleted: RefCell::new(Vec::new()),
            most_read: RefCell::new(0),
        }
    }
}

/// Only a caller with authorization disabled, which checked who may read the file, has its audio prepared.
#[test]
fn a_file_is_prepared_for_no_other_caller() {
    let ctx = moqui_core::context::ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::inline(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    let _entered = ctx.enter();
    let parameters = std::collections::BTreeMap::from([(
        "location".to_string(),
        moqui_lib::object::Value::string("dbresource://chat/files/voice.wav"),
    )]);
    let reason = || {
        let out = super::prepare_speech_audio(&parameters, &facade).unwrap();
        out.get("reasonCode").map(moqui_lib::object::to_plain_string)
    };
    assert_eq!(reason().as_deref(), Some("notAllowed"));
    let _authz = ctx.disable_authz();
    assert_ne!(reason().as_deref(), Some("notAllowed"));
}

/// The default limits: 256 MB, four hours.
fn limits() -> Limits {
    Limits::of_setting("", 0)
}

impl Ops for Fake {
    fn head(&self, location: &str, max: usize) -> Option<(u64, Vec<u8>)> {
        let files = self.files.borrow();
        let bytes = files.get(location)?;
        let mut most = self.most_read.borrow_mut();
        *most = (*most).max(max);
        let size = if location.starts_with("runtime://") {
            self.made_size.unwrap_or(bytes.len() as u64)
        } else {
            bytes.len() as u64
        };
        Some((size, bytes[..bytes.len().min(max)].to_vec()))
    }

    fn transcode(&self, location: &str, preset: &str, params: &MediaParams, output: &str) -> Result<(), JobError> {
        if !self.helper {
            return Err(JobError::NotAvailable("no moqui-gpl-helper at /opt/x".to_string()));
        }
        self.jobs.borrow_mut().push((
            location.to_string(),
            preset.to_string(),
            params.sample_rate,
            params.loudness,
            params.end_ms,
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
    let wav = prepare(&fake, "db://a/talk.wav", "", limits()).unwrap();
    assert_eq!((wav.media_type, wav.temporary), ("audio/wav", false));
    assert_eq!(wav.location, "db://a/talk.wav");
    let ogg = prepare(&fake, "db://a/note.ogg", "Note.OGG", limits()).unwrap();
    assert_eq!((ogg.media_type, ogg.temporary), ("audio/ogg", false));
    assert!(fake.jobs.borrow().is_empty(), "no job for either");
    assert_eq!(
        *fake.most_read.borrow(),
        HEAD_BYTES,
        "only the first bytes are read to tell the type"
    );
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
    let made = prepare(&fake, "db://a/talk.mp3", "talk.mp3", limits()).unwrap();
    assert_eq!((made.media_type, made.temporary), ("audio/wav", true));
    assert_eq!(made.location, "runtime://tmp/speech-audio/t1.wav");
    // a file named .wav that is not one goes to the helper too
    prepare(&fake, "db://a/fake.wav", "", limits()).unwrap();
    let jobs = fake.jobs.borrow();
    assert_eq!(jobs.len(), 2);
    assert_eq!(
        jobs[0],
        // cut at the length 256 MB of 16 kHz WAV holds (2 h 19 min), under the four hours asked
        (
            "db://a/talk.mp3".to_string(),
            PRESET.to_string(),
            Some(16_000),
            true,
            Some(8_388_000)
        )
    );
}

#[test]
fn a_file_over_the_cap_goes_through_the_helper_cut_to_fit_and_else_is_refused() {
    // a cap of 1 MB: about 32 seconds of the helper's 16 kHz WAV
    let small = Limits::of_setting("1", 0);
    assert_eq!(small.max_bytes, 1024 * 1024);
    let big = moqui_audio::wav::write(&vec![0i16; 600_000], 48_000);
    assert!(big.len() as u64 > small.max_bytes);
    let fake = Fake::new(true, &[("db://a/long.wav", big.clone())]);
    let made = prepare(&fake, "db://a/long.wav", "long.wav", small).unwrap();
    assert!(made.temporary, "made by the helper, not read in place");
    let end_ms = fake.jobs.borrow()[0].4.unwrap();
    assert!(
        (30_000..=32_768).contains(&end_ms),
        "cut at the length that fits the cap: {end_ms}"
    );
    assert_eq!(
        *fake.most_read.borrow(),
        HEAD_BYTES,
        "the big file itself is never read whole"
    );
    // the helper's WAV over the cap all the same: removed, refused
    let mut over = Fake::new(true, &[("db://a/long.wav", big.clone())]);
    over.made_size = Some(small.max_bytes + 1);
    let refused = prepare(&over, "db://a/long.wav", "", small).unwrap_err();
    assert_eq!(refused.reason, "tooLarge");
    assert_eq!(over.deleted.borrow().as_slice(), ["runtime://tmp/speech-audio/t1.wav"]);
    // no helper: a WAV over the cap is too large, not "not available"
    let alone = Fake::new(false, &[("db://a/long.wav", big)]);
    let refused = prepare(&alone, "db://a/long.wav", "", small).unwrap_err();
    assert_eq!(refused.reason, "tooLarge");
    assert!(refused.text.contains("1 MB"), "{}", refused.text);
    // the setting's default and maxSeconds
    assert_eq!(
        Limits::of_setting("x", 60),
        Limits {
            max_bytes: 256 * 1024 * 1024,
            max_seconds: 60
        }
    );
}

#[test]
fn without_a_helper_only_wav_and_ogg_opus_are_taken() {
    let fake = Fake::new(false, &[("db://a/talk.m4a", b"\x00\x00\x00\x20ftypM4A ".to_vec())]);
    let refused = prepare(&fake, "db://a/talk.m4a", "", limits()).unwrap_err();
    assert_eq!(refused.reason, "notAvailable");
    assert!(!refused.text.contains('/'), "no path: {}", refused.text);
    let bad = refusal_of(&JobError::Helper {
        code: "bad_input".to_string(),
        message: "Invalid data found when processing input /tmp/w0/in/a".to_string(),
    });
    assert_eq!(bad.reason, "badAudio");
    assert_eq!(refusal_of(&JobError::Busy).reason, "busy");
}
