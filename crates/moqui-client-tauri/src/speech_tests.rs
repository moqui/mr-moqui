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

//! The speech commands' own logic: what `speech_models` answers over the framework's catalog, and the bound on a
//! recording before it is decoded. The device's speech itself is tested in moqui-client (`speech::tests`).

use std::path::Path;

use moqui_client::speech::{DeviceSpeech, MAX_TRANSCRIBE_SECONDS, TRANSCRIBE_RATE};

use super::{models_json, recording_fits};

/// plans/archive/Machine-Learning.md §2.10: the shell is offered the framework's Qwen3-ASR and Qwen3-TTS, each with its
/// size, state, licence and attribution, and never a path on the device.
#[test]
fn the_shell_is_offered_the_frameworks_speech_models_with_no_path() {
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml");
    let models = std::env::temp_dir().join(format!("moqui-client-tauri-speech-{}", std::process::id()));
    let speech = DeviceSpeech::open(&scripts, &models);
    let answer = models_json(&speech);
    assert_eq!(answer["built"], true);
    let list = answer["models"].as_array().expect("models");
    let ids: Vec<&str> = list.iter().filter_map(|model| model["id"].as_str()).collect();
    // every speech model of the catalog, whatever the device: the person may try any. The tested 0.6B ones come
    // first in each family, so with more than one downloaded they are the ones used (the first present of its kind)
    assert_eq!(
        ids,
        [
            "qwen3-asr-0.6b",
            "qwen3-asr-1.7b",
            "qwen3-tts-0.6b-customvoice",
            "qwen3-tts-1.7b-customvoice"
        ],
        "speech models only"
    );
    for model in list {
        assert_eq!(model["state"], "missing", "{model}");
        assert!(
            model["bytes"].as_u64().is_some_and(|bytes| bytes > 1_000_000_000),
            "{model}"
        );
        assert_eq!(model["licence"]["weights"], "Apache-2.0", "{model}");
        assert!(
            model["attribution"].as_str().is_some_and(|text| !text.is_empty()),
            "{model}"
        );
    }
    let text = answer.to_string();
    assert!(
        !text.contains(&models.display().to_string()) && !text.contains("framework/ml"),
        "{text}"
    );
    speech.shutdown();
}

#[test]
fn a_recording_past_the_longest_is_refused_before_it_is_decoded() {
    let longest = MAX_TRANSCRIBE_SECONDS * TRANSCRIBE_RATE as usize * 2;
    assert!(recording_fits(0));
    assert!(recording_fits(longest.div_ceil(3) * 4));
    assert!(!recording_fits(longest.div_ceil(3) * 4 + 4));
}
