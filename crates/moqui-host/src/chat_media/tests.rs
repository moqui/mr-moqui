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

//! The media of chat files (plans/archive/Media.md §2.5 "Chat") over a fake of the resources and the media jobs: with a helper,
//! a video's poster and size, a sound's waveform from the helper, AMR and 3GP given a playable variant, Safari's voice
//! note made Ogg Opus; in process, a WebM voice note remuxed with its peaks; without a helper only what is read in
//! process, and the file as it came; a poster past the day's bytes left out.

use std::cell::RefCell;
use std::collections::BTreeMap;

use super::process::{is_sound, is_video, process, variant_preset, File, Ops, PEAK_COUNT};
use super::turns::Turns;
use crate::media::{JobError, PeaksResult, ProbeResult, StoredMedia, Transcoded};

#[derive(Default)]
struct Fake {
    files: RefCell<BTreeMap<String, Vec<u8>>>,
    helper: bool,
    deleted: RefCell<Vec<String>>,
    jobs: RefCell<Vec<String>>,
    /// A probe's or a remux's length in place of the real one: a recording longer than a voice note.
    long_ms: Option<u64>,
}

impl Fake {
    fn with(helper: bool, location: &str, bytes: &[u8]) -> Fake {
        let fake = Fake {
            helper,
            ..Fake::default()
        };
        fake.files.borrow_mut().insert(location.to_string(), bytes.to_vec());
        fake
    }

    fn job(&self, what: &str) -> Result<(), JobError> {
        self.jobs.borrow_mut().push(what.to_string());
        if self.helper {
            Ok(())
        } else {
            Err(JobError::NotAvailable("no helper".to_string()))
        }
    }

    fn stored(&self, location: &str, bytes: &[u8]) -> StoredMedia {
        self.files.borrow_mut().insert(location.to_string(), bytes.to_vec());
        StoredMedia {
            location: location.to_string(),
            content_type: String::new(),
            made: true,
            ..StoredMedia::default()
        }
    }
}

impl Ops for Fake {
    fn read(&self, location: &str) -> Option<Vec<u8>> {
        self.files.borrow().get(location).cloned()
    }
    fn size(&self, location: &str) -> Option<u64> {
        self.files.borrow().get(location).map(|bytes| bytes.len() as u64)
    }
    fn write(&self, location: &str, bytes: &[u8]) -> Result<(), String> {
        self.files.borrow_mut().insert(location.to_string(), bytes.to_vec());
        Ok(())
    }
    fn delete(&self, location: &str) {
        self.deleted.borrow_mut().push(location.to_string());
    }
    fn probe(&self, _location: &str) -> Result<ProbeResult, JobError> {
        self.job("probe")?;
        Ok(ProbeResult {
            duration_ms: Some(self.long_ms.unwrap_or(12_500)),
            has_video: true,
            width: Some(1280),
            height: Some(720),
            ..ProbeResult::default()
        })
    }
    fn poster(&self, _location: &str) -> Result<StoredMedia, JobError> {
        self.job("poster")?;
        Ok(self.stored("runtime://tmp/media-variant/ab/poster.jpg", &[0xFF; 3000]))
    }
    fn variant(&self, _location: &str, preset: &str) -> Result<StoredMedia, JobError> {
        self.job(preset)?;
        let extension = if preset == "web-audio" { "mp3" } else { "webm" };
        Ok(self.stored(&format!("runtime://tmp/media-variant/cd/v.{extension}"), &[1; 500]))
    }
    fn transcode(&self, _location: &str, preset: &str, output: &str) -> Result<Transcoded, JobError> {
        self.job(preset)?;
        let ogg = moqui_audio::ogg::encode_opus(&[0i16; 9_600], 1).unwrap();
        let bytes = ogg.len() as u64;
        self.files.borrow_mut().insert(output.to_string(), ogg);
        Ok(Transcoded {
            bytes,
            ..Transcoded::default()
        })
    }
    fn peaks(&self, _location: &str, count: u32) -> Result<PeaksResult, JobError> {
        self.job("peaks")?;
        Ok(PeaksResult {
            peaks: vec![200; count as usize],
            duration_ms: 3_000,
            made: true,
        })
    }
    fn remux_webm(&self, bytes: &[u8]) -> Result<(Vec<u8>, u64), String> {
        let (ogg, duration_ms) = super::audio::remux_webm(bytes)?;
        Ok((ogg, self.long_ms.unwrap_or(duration_ms)))
    }
    fn waveform(&self, bytes: &[u8], count: u32) -> Result<(Vec<u8>, u64), String> {
        super::audio::waveform(bytes, count, 600)
    }
}

const ROOT: &str = "dbresource://chat/R1/A1";

fn file(name: &str, content_type: &str, voice_note: bool) -> File {
    File {
        id: "A1".to_string(),
        location: format!("{ROOT}/{name}"),
        file_name: name.to_string(),
        content_type: content_type.to_string(),
        folder: ROOT.to_string(),
        voice_note,
        in_process_only: false,
    }
}

fn in_upload(mut file: File) -> File {
    file.in_process_only = true;
    file
}

/// A WebM as MediaRecorder writes it (a Segment and a Cluster of unknown size), with `seconds` of a tone as Opus.
fn recorder_webm(seconds: usize) -> Vec<u8> {
    let element = |id: &[u8], body: &[u8]| {
        let mut out = id.to_vec();
        out.push(0x01);
        out.extend_from_slice(&(body.len() as u64).to_be_bytes()[1..]);
        out.extend_from_slice(body);
        out
    };
    let unknown = [0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
    let mut head = b"OpusHead".to_vec();
    head.extend_from_slice(&[1, 1, 0x38, 0x01, 0x80, 0xBB, 0, 0, 0, 0, 0]);
    let mut file = element(&[0x1A, 0x45, 0xDF, 0xA3], &element(&[0x42, 0x82], b"webm"));
    file.extend_from_slice(&[0x18, 0x53, 0x80, 0x67]);
    file.extend_from_slice(&unknown);
    let entry = [
        element(&[0xD7], &[1]),
        element(&[0x86], b"A_OPUS"),
        element(&[0x63, 0xA2], &head),
    ]
    .concat();
    file.extend(element(&[0x16, 0x54, 0xAE, 0x6B], &element(&[0xAE], &entry)));
    file.extend_from_slice(&[0x1F, 0x43, 0xB6, 0x75]);
    file.extend_from_slice(&unknown);
    let pcm: Vec<i16> = (0..48_000 * seconds)
        .map(|i| ((i as f64 * 0.0576).sin() * 12_000.0) as i16)
        .collect();
    let mut encoder = moqui_audio::opus::OpusEncoder::new(32_000).unwrap();
    for frame in pcm.chunks(960) {
        let packet = encoder.encode(frame).unwrap().to_vec();
        file.extend(element(&[0xA3], &[&[0x81, 0, 0, 0x80][..], &packet].concat()));
    }
    file
}

#[test]
fn files_are_sorted_into_sounds_videos_and_those_that_need_a_playable_variant() {
    assert!(is_sound("Voice note.webm", "audio/webm"));
    assert!(is_sound("song.mp3", ""));
    assert!(!is_sound("clip.webm", "video/webm"));
    assert!(is_video("clip.webm", "video/webm"));
    assert!(is_video("IMG_0001.MOV", "application/octet-stream"));
    assert!(!is_video("photo.jpg", "image/jpeg"));
    assert_eq!(variant_preset("voice.amr", "audio/amr"), Some("web-audio"));
    assert_eq!(variant_preset("clip.3gp", "video/3gpp"), Some("web-video"));
    assert_eq!(variant_preset("clip.3gp", "audio/3gpp"), Some("web-audio"));
    assert_eq!(variant_preset("song.mp3", "audio/mpeg"), None);
    assert_eq!(variant_preset("clip.mp4", "video/mp4"), None);
}

#[test]
fn with_a_helper_a_video_gets_its_poster_beside_it_and_its_length_and_size() {
    let fake = Fake::with(true, &format!("{ROOT}/clip.mp4"), b"not really a video");
    let media = process(&fake, &file("clip.mp4", "video/mp4", false), None);
    assert_eq!(
        (media.duration_ms, media.width, media.height),
        (Some(12_500), Some(1280), Some(720))
    );
    let poster = media.poster.clone().unwrap();
    assert_eq!(poster.location, format!("{ROOT}/clip.mp4.poster.jpg"));
    assert_eq!(poster.size, 3000);
    assert!(fake.read(&poster.location).is_some());
    assert_eq!(media.derived_size(), 3000);
    assert_eq!((media.variant, media.peaks, media.converted), (None, None, None));
}

#[test]
fn a_poster_past_the_days_bytes_is_not_made() {
    let fake = Fake::with(true, &format!("{ROOT}/clip.mp4"), b"video");
    let media = process(&fake, &file("clip.mp4", "video/mp4", false), Some(2_999));
    assert_eq!(media.poster, None);
    assert_eq!(media.duration_ms, Some(12_500));
}

#[test]
fn mms_audio_and_video_get_a_variant_a_browser_plays_and_an_amr_its_waveform_from_the_helper() {
    let fake = Fake::with(true, &format!("{ROOT}/voice.amr"), b"#!AMR\n");
    let media = process(&fake, &file("voice.amr", "audio/amr", false), None);
    assert_eq!(media.variant.unwrap().location, format!("{ROOT}/voice.amr.play.mp3"));
    assert_eq!(media.peaks.as_deref().map(str::len), Some(88), "64 peaks as base64");
    assert_eq!(media.duration_ms, Some(3_000));

    let fake = Fake::with(true, &format!("{ROOT}/clip.3gp"), b"3gp");
    let media = process(&fake, &file("clip.3gp", "video/3gpp", false), None);
    assert_eq!(media.variant.unwrap().location, format!("{ROOT}/clip.3gp.play.webm"));
    assert!(media.poster.is_some());
}

#[test]
fn a_webm_voice_note_is_remuxed_to_ogg_opus_in_process_with_its_peaks_and_no_helper() {
    let location = format!("{ROOT}/Voice note 1.webm");
    let fake = Fake::with(false, &location, &recorder_webm(2));
    let media = process(&fake, &file("Voice note 1.webm", "audio/webm", true), None);
    let (converted, name) = media.converted.clone().unwrap();
    assert_eq!(name, "Voice note 1.ogg");
    assert_eq!(converted.location, format!("{ROOT}/Voice note 1.ogg"));
    let ogg = fake.read(&converted.location).unwrap();
    assert!(ogg.starts_with(b"OggS"));
    assert_eq!(converted.size, ogg.len() as u64);
    assert!(
        media.duration_ms.unwrap().abs_diff(2_000) <= 40,
        "{:?}",
        media.duration_ms
    );
    assert_eq!(media.peaks.as_deref().map(str::len), Some(88));
    assert!(
        fake.jobs.borrow().is_empty(),
        "no helper asked: {:?}",
        fake.jobs.borrow()
    );
    // the caller deletes the original once the row names the Ogg
    assert!(fake.deleted.borrow().is_empty());
}

#[test]
fn safaris_voice_note_goes_through_the_helper_and_without_one_stays_as_it_came() {
    let location = format!("{ROOT}/Voice note 2.m4a");
    let fake = Fake::with(true, &location, b"\x00\x00\x00\x20ftypM4A ");
    let media = process(&fake, &file("Voice note 2.m4a", "audio/mp4", true), None);
    assert_eq!(media.converted.unwrap().0.location, format!("{ROOT}/Voice note 2.ogg"));
    assert_eq!(*fake.jobs.borrow(), ["probe", "voice-ogg"]);
    assert!(media.peaks.is_some(), "peaks of the Ogg Opus, in process");

    let fake = Fake::with(false, &location, b"\x00\x00\x00\x20ftypM4A ");
    let media = process(&fake, &file("Voice note 2.m4a", "audio/mp4", true), None);
    assert_eq!(media, Default::default(), "kept as it came, nothing to show");
}

#[test]
fn an_ogg_opus_sound_is_read_in_process_and_a_file_that_is_neither_gets_nothing() {
    let location = format!("{ROOT}/note.ogg");
    let ogg = moqui_audio::ogg::encode_opus(&vec![8_000i16; 48_000], 1).unwrap();
    let fake = Fake::with(false, &location, &ogg);
    let media = process(&fake, &file("note.ogg", "audio/ogg", true), None);
    assert_eq!(media.converted, None, "already Ogg Opus");
    assert!(media.peaks.is_some());
    assert_eq!(PEAK_COUNT, 64);

    let fake = Fake::with(true, &format!("{ROOT}/a.pdf"), b"%PDF");
    assert_eq!(
        process(&fake, &file("a.pdf", "application/pdf", false), None),
        Default::default()
    );
    assert!(fake.jobs.borrow().is_empty());
}

#[test]
fn during_the_upload_only_in_process_work_runs_and_the_helper_is_left_to_the_job_after_it() {
    // Safari's voice note: nothing in process, so no job of the helper inside the upload
    let location = format!("{ROOT}/Voice note 3.m4a");
    let fake = Fake::with(true, &location, b"\x00\x00\x00\x20ftypM4A ");
    let media = process(&fake, &in_upload(file("Voice note 3.m4a", "audio/mp4", true)), None);
    assert_eq!(media, Default::default());
    assert!(fake.jobs.borrow().is_empty(), "{:?}", fake.jobs.borrow());
    // a WebM one is remuxed with its peaks, still with no job
    let location = format!("{ROOT}/Voice note 4.webm");
    let fake = Fake::with(true, &location, &recorder_webm(1));
    let media = process(&fake, &in_upload(file("Voice note 4.webm", "audio/webm", true)), None);
    assert!(media.converted.is_some() && media.peaks.is_some());
    assert!(fake.jobs.borrow().is_empty(), "{:?}", fake.jobs.borrow());
    // an AMR file and a video wait for the job: no peaks, probe, poster or variant asked for
    let fake = Fake::with(true, &format!("{ROOT}/voice.amr"), b"#!AMR\n");
    assert_eq!(
        process(&fake, &in_upload(file("voice.amr", "audio/amr", false)), None),
        Default::default()
    );
    let fake = Fake::with(true, &format!("{ROOT}/clip.mp4"), b"video");
    assert_eq!(
        process(&fake, &in_upload(file("clip.mp4", "video/mp4", false)), None),
        Default::default()
    );
    assert!(fake.jobs.borrow().is_empty());
}

#[test]
fn a_recording_longer_than_a_voice_note_is_kept_as_an_ordinary_sound() {
    let location = format!("{ROOT}/Voice note 5.webm");
    let mut fake = Fake::with(true, &location, &recorder_webm(1));
    fake.long_ms = Some(16 * 60 * 1000);
    let media = process(&fake, &file("Voice note 5.webm", "audio/webm", true), None);
    assert_eq!(media.converted, None);
    assert!(!fake.jobs.borrow().contains(&"voice-ogg".to_string()));
    let location = format!("{ROOT}/Voice note 6.m4a");
    let mut fake = Fake::with(true, &location, b"\x00\x00\x00\x20ftypM4A ");
    fake.long_ms = Some(16 * 60 * 1000);
    let media = process(&fake, &file("Voice note 6.m4a", "audio/mp4", true), None);
    assert_eq!(media.converted, None);
    assert_eq!(fake.jobs.borrow()[0], "probe");
    assert!(!fake.jobs.borrow().contains(&"voice-ogg".to_string()));
    assert!(media.peaks.is_some(), "its waveform from the helper, as any sound's");
}

/// Where the jobs that wait go: a list of what the service workers would run next.
type Given =
    std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<(super::turns::Ticket, (&'static str, usize))>>>;

fn turn(who: &str, key: usize) -> super::turns::Asked<usize> {
    super::turns::Asked {
        server: 1,
        who: who.to_string(),
        key,
    }
}

fn give(given: &Given) -> impl Fn(super::turns::Ticket, (&'static str, usize)) {
    let given = std::sync::Arc::clone(given);
    move |ticket, job| given.lock().unwrap().push_back((ticket, job))
}

/// A few of a user's files hold a thread, a part of the threads those of all users, and the others none. Each is made
/// once, given on its own when one before it ends, and a user with none running goes before one with many waiting.
#[test]
fn a_few_files_hold_a_thread_and_each_is_made() {
    use std::sync::{mpsc, Arc};
    use std::time::Duration;
    let turns: Arc<Turns<usize, (&'static str, usize)>> = Arc::new(Turns::new());
    let most = super::turns::Most { each: 2, all: 3 };
    let given = Given::default();
    let (started, starts) = mpsc::channel();
    let running: Vec<_> = [("ann", 0), ("ann", 1), ("bob", 2)]
        .into_iter()
        .map(|(who, key)| {
            let (turns, started, hand_on) = (Arc::clone(&turns), started.clone(), give(&given));
            let (open, gate) = mpsc::channel::<()>();
            let thread = std::thread::spawn(move || {
                let work = || {
                    started.send(()).unwrap();
                    let _ = gate.recv_timeout(Duration::from_secs(20));
                    key
                };
                turns.run(turn(who, key), most, || Ok(Some((who, key))), work, hand_on)
            });
            starts.recv_timeout(Duration::from_secs(20)).unwrap();
            (open, thread)
        })
        .collect();
    // asked for twice, on this thread, which waits for none; the third user finds all the threads for files taken
    let wait = |who: &'static str, key: usize| {
        let ran = turns.run(turn(who, key), most, || Ok(Some((who, key))), || key, give(&given));
        assert_eq!(ran, None);
    };
    for key in (10..20).chain(10..20) {
        wait("ann", key);
    }
    wait("cid", 30);
    // one that cannot be held is not made past the bounds
    let ran = turns.run(turn("cid", 31), most, || Err(()), || 31, give(&given));
    assert_eq!(ran, None);
    for (key, (open, thread)) in running.into_iter().enumerate() {
        open.send(()).unwrap();
        assert_eq!(thread.join().unwrap(), Some(key), "the answer is the job's own");
    }
    let first = given.lock().unwrap().front().map(|(_, job)| *job);
    assert_eq!(first, Some(("cid", 30)), "who has none running goes first");
    assert_eq!(given.lock().unwrap().len(), 3, "as many as there is room for");
    let mut made = Vec::new();
    loop {
        let Some((ticket, (who, key))) = given.lock().unwrap().pop_front() else {
            break;
        };
        made.extend(turns.run(turn(who, key), most, || Ok(Some((who, key))), || key, give(&given)));
        assert_eq!(turns.over(ticket, false, give(&given)), None);
    }
    made.sort_unstable();
    assert_eq!(made, (10..20).chain([30]).collect::<Vec<_>>());
    assert_eq!(turns.forget(1), 0);
}

/// A file whose job panics is the only one that ends: its place is free again and the next is given.
#[test]
fn a_file_that_fails_ends_no_other() {
    let turns: Turns<usize, (&'static str, usize)> = Turns::new();
    let most = super::turns::Most { each: 1, all: 1 };
    let given = Given::default();
    let run =
        |key: usize, work: &dyn Fn()| turns.run(turn("ann", key), most, || Ok(Some(("ann", key))), work, give(&given));
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run(1, &|| {
            assert_eq!((run(2, &|| ()), run(3, &|| ())), (None, None));
            panic!("the file's own");
        })
    }));
    assert!(failed.is_err());
    let (ticket, job) = given.lock().unwrap().pop_front().unwrap();
    assert_eq!(job, ("ann", 2));
    // that one is stored for later: its place goes to the one after it
    assert_eq!(turns.over(ticket, false, give(&given)), None);
    assert_eq!(given.lock().unwrap().front().map(|(_, job)| *job), Some(("ann", 3)));
    assert_eq!(run(3, &|| ()), Some(()));
}

/// A user whose files are refused when their turn comes holds up nobody: their other files are forgotten, and those of
/// another user go on, also when what is given is over at once.
#[test]
fn a_user_who_is_refused_holds_up_no_other() {
    let turns: Turns<usize, (&'static str, usize)> = Turns::new();
    let most = super::turns::Most { each: 1, all: 1 };
    let given = Given::default();
    let run = |who: &'static str, key: usize, work: &dyn Fn()| {
        turns.run(turn(who, key), most, || Ok(Some((who, key))), work, give(&given))
    };
    let first = run("bob", 0, &|| {
        for key in 1..=50 {
            assert_eq!(run("ann", key, &|| ()), None);
        }
        for key in 51..=53 {
            assert_eq!(run("bob", key, &|| ()), None);
        }
    });
    assert_eq!(first, Some(()));
    let (ticket, job) = given.lock().unwrap().pop_front().unwrap();
    assert_eq!(job, ("ann", 1));
    assert_eq!(turns.over(ticket, true, give(&given)), Some(("ann".to_string(), 49)));
    let mut made = Vec::new();
    loop {
        let Some((ticket, (who, key))) = given.lock().unwrap().pop_front() else {
            break;
        };
        assert_eq!(run(who, key, &|| ()), Some(()));
        turns.over(ticket, false, give(&given));
        made.push(key);
    }
    assert_eq!(made, [51, 52, 53]);
    // each is over while it is given: the giving goes on, as far as there may be files at once
    let most = super::turns::Most { each: 1, all: 2 };
    let hold = |key: usize| turns.run(turn("ann", key), most, || Ok(Some(("ann", key))), || (), |_, _| ());
    let blocked = turns.run(
        turn("ann", 60),
        most,
        || Ok(None),
        || (61..=65).map(hold).collect::<Vec<_>>(),
        |ticket, _| {
            turns.over(ticket, false, |_, _| panic!("the one that gives goes on"));
        },
    );
    assert_eq!(blocked.unwrap(), vec![None; 5]);
    assert_eq!(turns.forget(1), 3, "the others are for the next tick");
}
