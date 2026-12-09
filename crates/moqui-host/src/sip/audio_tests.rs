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

//! Phone audio uploads (plans/Media.md §2.5 "Phone audio"): which files are converted here and which go to the media
//! helper, and what an upload is answered when the helper did not make the file.

use super::{in_process, refusal_of, Refusal};
use crate::media::JobError;

#[test]
fn a_wav_or_ogg_opus_is_read_here_and_any_other_audio_goes_to_the_helper() {
    let wav = moqui_audio::wav::write(&[0i16; 480], 48_000);
    let ogg = moqui_audio::ogg::encode_opus(&[0i16; 960], 1).unwrap();
    assert!(in_process(&wav));
    assert!(in_process(&ogg));
    // an Ogg that is not Opus (Vorbis), an MP3, an M4A, a RIFF that is not a WAV (an AVI)
    let mut vorbis = b"OggS".to_vec();
    vorbis.extend_from_slice(&[0u8; 24]);
    vorbis.extend_from_slice(b"\x01vorbis");
    assert!(!in_process(&vorbis));
    assert!(!in_process(b"ID3\x04\x00\x00\x00\x00\x00\x00 an mp3"));
    assert!(!in_process(b"\x00\x00\x00\x20ftypM4A \x00\x00\x00\x00"));
    assert!(!in_process(b"RIFF\x00\x00\x00\x00AVI LIST"));
    assert!(!in_process(b""));
}

#[test]
fn a_job_that_did_not_make_the_file_is_answered_by_its_reason_with_no_detail() {
    let none = refusal_of(&JobError::NotAvailable("no mr-gpl-helper at /opt/x".to_string()));
    assert_eq!(none.reason, "notAvailable");
    assert!(!none.text.contains('/'), "{}", none.text);
    let bad = refusal_of(&JobError::Helper {
        code: "bad_input".to_string(),
        message: "Invalid data found when processing input /tmp/w0/in/a".to_string(),
    });
    assert_eq!(
        bad,
        Refusal {
            reason: "badAudio",
            text: "The file is not media this server can read".to_string()
        }
    );
    assert_eq!(refusal_of(&JobError::Busy).reason, "mediaFailed");
    assert_eq!(
        refusal_of(&JobError::Timeout("past 1800 s".to_string())).reason,
        "mediaFailed"
    );
}
