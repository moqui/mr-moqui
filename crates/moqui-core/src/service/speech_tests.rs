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

//! Text to speech's own parts in the framework (plans/archive/Machine-Learning.md §2.6): the stream a screen's
//! transition answers, the statuses of its refusals, the formats and the prompt cache's key. The calls through a bound
//! model are moqui-llm's tests (`speak_tests.rs`), where the hook is linked.

use super::*;
use crate::resource::source::ByteSource;

fn source(chunks: Vec<Result<Vec<u8>, SpeechError>>) -> SpeechSource {
    let (sender, receiver) = std::sync::mpsc::sync_channel(8);
    for chunk in chunks {
        sender.send(chunk).unwrap();
    }
    SpeechSource::new("spoken audio", receiver, b"Ogg".to_vec(), STREAM_WAIT)
}

#[test]
fn a_stream_gives_what_is_ready_in_order_then_ends() {
    let stream = source(vec![Ok(b"S1".to_vec()), Ok(b"23".to_vec())]);
    assert_eq!(stream.len(), crate::web::ResponseStream::UNKNOWN_LENGTH);
    // what was held and what is ready, at most the window asked for
    assert_eq!(stream.read_at(0, 4).unwrap(), b"OggS");
    assert!(stream.read_at(0, 4).is_err(), "read in order only");
    assert_eq!(stream.read_at(4, 100).unwrap(), b"123");
    // the speaking thread is gone: the end
    assert!(stream.read_at(7, 100).unwrap().is_empty());
}

#[test]
fn a_failure_after_the_first_audio_ends_the_body_abnormally() {
    let stream = source(vec![Err(SpeechError::new("failed", "the model stopped"))]);
    assert_eq!(stream.read_at(0, 100).unwrap(), b"Ogg");
    let error = stream.read_at(3, 100).unwrap_err();
    assert!(error.message().contains("the model stopped"), "{error}");
}

#[test]
fn refusals_have_their_statuses_and_formats_their_names() {
    assert_eq!(
        [
            "invalid",
            "refused",
            "quota",
            "notConfigured",
            "notBuiltIn",
            "timeout",
            "failed"
        ]
        .map(refusal_status),
        [400, 403, 429, 503, 503, 504, 502]
    );
    assert_eq!(SpeechFormat::parse(""), Some(SpeechFormat::OggOpus));
    assert_eq!(SpeechFormat::parse(" WAV "), Some(SpeechFormat::Wav));
    assert_eq!(SpeechFormat::parse("mp3"), None);
    assert_eq!(SpeechFormat::Pcm.media_type(16_000), "audio/pcm;rate=16000");
}

#[test]
fn a_prompt_s_key_changes_with_its_text_voice_language_and_model_version() {
    let key = prompt_key("Press one", "ryan", "en", "local||qwen3-tts|{}|rev1");
    assert_eq!(key.len(), 32);
    assert!(key.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(key, prompt_key("Press one", "ryan", "en", "local||qwen3-tts|{}|rev1"));
    for other in [
        prompt_key("Press two", "ryan", "en", "local||qwen3-tts|{}|rev1"),
        prompt_key("Press one", "serena", "en", "local||qwen3-tts|{}|rev1"),
        prompt_key("Press one", "ryan", "", "local||qwen3-tts|{}|rev1"),
        prompt_key("Press one", "ryan", "en", "local||qwen3-tts|{}|rev2"),
        // the parts are kept apart: moving a character from one to the next is another key
        prompt_key("Press on", "eryan", "en", "local||qwen3-tts|{}|rev1"),
    ] {
        assert_ne!(other, key);
    }
}

#[test]
fn a_stream_stops_the_model_when_its_client_goes_away_or_stalls() {
    let (sender, receiver) = std::sync::mpsc::sync_channel::<Chunk>(1);
    assert!(send_chunk(&sender, Ok(b"a".to_vec()), Duration::from_secs(5)));
    // the channel is full and nobody reads: given up after the stall
    let started = std::time::Instant::now();
    assert!(!send_chunk(&sender, Ok(b"b".to_vec()), Duration::from_millis(100)));
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(100) && waited < Duration::from_secs(2),
        "{waited:?}"
    );
    // a reader that takes one makes room
    assert_eq!(receiver.recv().unwrap().unwrap(), b"a");
    assert!(send_chunk(&sender, Ok(b"c".to_vec()), Duration::from_millis(100)));
    // the client went away: at once
    drop(receiver);
    let started = std::time::Instant::now();
    assert!(!send_chunk(&sender, Ok(b"d".to_vec()), Duration::from_secs(5)));
    assert!(started.elapsed() < Duration::from_millis(50));
}

#[test]
fn the_streams_at_once_are_bounded() {
    let of = |user: &str| std::iter::from_fn(|| STREAMS.take(user).ok()).collect::<Vec<Place>>();
    // a user's own bound leaves room for the others, until the server's
    let first = of("SPEECH_A");
    assert_eq!(first.len(), MAX_STREAMS_EACH);
    assert_eq!(STREAMS.take("SPEECH_A").err(), Some(Full::User));
    let others = [of("SPEECH_B"), of("SPEECH_C")];
    assert!(!others[0].is_empty());
    assert_eq!(STREAMS.take("SPEECH_D").err(), Some(Full::Server));
    drop((first, others));
    assert!(
        STREAMS.take("SPEECH_A").is_ok(),
        "a place is given back when its stream ends"
    );
}

#[test]
fn the_sweep_removes_old_parts_and_the_oldest_prompts_over_the_cap() {
    let dir = std::env::temp_dir().join(format!("speech-prompts-{}-{}", std::process::id(), part_name("t")));
    std::fs::create_dir_all(&dir).unwrap();
    let old = std::time::SystemTime::now() - Duration::from_secs(7200);
    let write = |name: &str, bytes: usize, modified: std::time::SystemTime| {
        let path = dir.join(name);
        std::fs::write(&path, vec![0_u8; bytes]).unwrap();
        std::fs::File::options()
            .append(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    };
    write("a.wav", 1000, old);
    write("b.wav", 1000, old + Duration::from_secs(60));
    write("c.wav", 1000, std::time::SystemTime::now());
    write("x.1-1.part", 10, old);
    write("y.1-2.part", 10, std::time::SystemTime::now());
    sweep_prompts(&dir, Some(2000));
    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(left, ["b.wav", "c.wav", "y.1-2.part"]);
    assert_ne!(part_name("k"), part_name("k"), "each writer its own partial file");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_rate_that_is_not_8000_to_48000_is_refused_not_taken_as_the_default() {
    let read = |rate: &str| {
        let parameters = BTreeMap::from([
            ("text".to_string(), Value::string("Hi")),
            ("rate".to_string(), Value::string(rate)),
        ]);
        SpeakParameters::read(&parameters, "test").map(|asked| asked.rate)
    };
    assert_eq!(read("16000").unwrap(), Some(16_000));
    assert_eq!(read("").unwrap(), None, "empty is the model's own");
    for bad in ["-5", "abc", "96000", "16000.5"] {
        let error = read(bad).err().unwrap();
        assert_eq!(error.code, "invalid", "{bad}");
    }
}
