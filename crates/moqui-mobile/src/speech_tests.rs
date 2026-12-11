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

//! Speech on the phone (feature `speech`): the model scripts staged from the app's embedded files, and the phone's
//! engine running a fake script from them until the app goes to the background. The engine, the downloads and the
//! unmetered wait are tested in moqui-client (`speech::tests`), the commands' own logic in moqui-client-tauri.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_client::speech::{DeviceSpeech, Network};
use sha2::{Digest, Sha256};
use tauri::utils::assets::{AssetKey, AssetsIter, CspHash};

use super::stage_scripts;

/// The app's embedded files, as Tauri hands them over.
struct Files(Vec<(String, Vec<u8>)>);

impl tauri::Assets<tauri::DynRuntime> for Files {
    fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        self.0
            .iter()
            .find(|(name, _)| name == key.as_ref())
            .map(|(_, body)| Cow::Borrowed(body.as_slice()))
    }

    fn iter(&self) -> Box<AssetsIter<'_>> {
        Box::new(
            self.0
                .iter()
                .map(|(name, body)| (Cow::Borrowed(name.as_str()), Cow::Borrowed(body.as_slice()))),
        )
    }

    fn csp_hashes(&self, _html_path: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        Box::new(std::iter::empty())
    }
}

/// A directory of its own under the system's temporary directory, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("moqui-mobile-speech-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The framework's `ml/` as `./moq android` stages it, under `/ml/`.
fn framework_files() -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).expect("ml").filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .expect("under ml")
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((format!("/ml/{rel}"), std::fs::read(&path).expect("read")));
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml");
    let mut out = Vec::new();
    walk(&root, &root, &mut out);
    out
}

/// The desktop has no network check; the phone's in a test says unmetered.
struct Unmetered;

impl Network for Unmetered {
    fn metered(&self) -> bool {
        false
    }
}

/// plans/archive/Machine-Learning.md §2.10: the app carries the framework's model scripts with the shell's files and
/// the engine reads them from the app's data directory, written once and again only when the app's change.
#[test]
fn the_apps_model_scripts_are_staged_once_and_again_when_they_change() {
    let scratch = Scratch::new("staged");
    let dir = scratch.0.join("speech/scripts");
    let mut files = framework_files();
    files.push(("/shell/index.html".to_string(), b"<html></html>".to_vec()));
    let staged = stage_scripts(&Files(files.clone()), &dir)
        .expect("staged")
        .expect("the app carries scripts");
    assert_eq!(staged, dir);
    for file in ["catalog.json", "qwen3_asr.js", "qwen3_tts.js", "lib/transformer.js"] {
        assert!(dir.join(file).is_file(), "{file}");
    }
    assert!(!scratch.0.join("speech/shell").exists() && !dir.join("index.html").exists());

    // the same files: nothing is written again
    std::fs::write(dir.join("marker"), b"kept").expect("marker");
    stage_scripts(&Files(files.clone()), &dir).expect("staged again");
    assert!(dir.join("marker").exists(), "unchanged scripts are not written again");

    // a new version of the app: its scripts replace the old, whole
    let (_, body) = files
        .iter_mut()
        .find(|(name, _)| name == "/ml/qwen3_asr.js")
        .expect("asr");
    body.extend_from_slice(b"\n// changed\n");
    stage_scripts(&Files(files), &dir).expect("staged anew");
    assert!(!dir.join("marker").exists(), "the directory is the new version's");
    assert!(std::fs::read_to_string(dir.join("qwen3_asr.js"))
        .expect("asr")
        .ends_with("// changed\n"));
    assert!(!dir.with_extension("new").exists() && !dir.with_extension("old").exists());

    // the phone offers every speech model of the framework from them (no filter by device; the tested 0.6B ones
    // first in each family, the ones used when both are there), never a path
    let speech = DeviceSpeech::phone(&dir, &scratch.0.join("speech/models"), Arc::new(Unmetered));
    let answer = moqui_client_tauri::speech::models_json(&speech);
    let ids: Vec<&str> = answer["models"]
        .as_array()
        .expect("models")
        .iter()
        .filter_map(|model| model["id"].as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "qwen3-asr-0.6b",
            "qwen3-asr-1.7b",
            "qwen3-tts-0.6b-customvoice",
            "qwen3-tts-1.7b-customvoice"
        ]
    );
    assert!(!answer.to_string().contains(&scratch.0.display().to_string()));
    speech.shutdown();

    // no scripts in the app (a build with no staged shell), and a name that is not a plain path
    assert_eq!(
        stage_scripts(&Files(Vec::new()), &scratch.0.join("none")).expect("none"),
        None
    );
    let escaping = Files(vec![("/ml/../outside.js".to_string(), b"({})".to_vec())]);
    assert!(stage_scripts(&escaping, &scratch.0.join("escaping")).is_err());
    assert!(!scratch.0.join("outside.js").exists());
}

/// A fake speech to text script that takes a word from its shared library, so the library root is the staged
/// directory too.
const STT: &str = r"
({
  load() { return {}; },
  transcribe(model, pcm, opts) {
    const lib = ec.ml.require('lib/word.js');
    return {language: 'English', text: lib.word + ' ' + pcm.length};
  },
})
";

/// The weight file the fake model lists.
const WEIGHTS: &[u8] = b"{\"fake\": true}";

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// plans/archive/Machine-Learning.md §2.10: the phone runs a downloaded model on its CPU while the app is in front; in
/// the background the model unloads and dictation is refused, and it runs again when the app comes back.
#[test]
fn dictation_runs_from_the_staged_scripts_only_while_the_app_is_in_front() {
    let scratch = Scratch::new("front");
    let catalog = format!(
        r#"{{"format": 1, "models": [{{"id": "fake-stt", "mode": "stt", "name": "Fake", "script":
            "component://framework/ml/fake_stt.js", "files": [{{"path": "config.json", "url":
            "https://models.example/fake-stt/config.json", "sha256": "{}", "size": {}}}], "licence": {{"code":
            "Apache-2.0", "weights": "Apache-2.0"}}, "attribution": "Fake", "languages": ["en"], "working_memory_mb": 1}}]}}"#,
        sha256(WEIGHTS),
        WEIGHTS.len()
    );
    let files = Files(vec![
        ("/ml/catalog.json".to_string(), catalog.into_bytes()),
        ("/ml/fake_stt.js".to_string(), STT.as_bytes().to_vec()),
        ("/ml/lib/word.js".to_string(), b"(() => ({word: 'staged'}))()".to_vec()),
    ]);
    let scripts = stage_scripts(&files, &scratch.0.join("speech/scripts"))
        .expect("staged")
        .expect("scripts");
    let models = scratch.0.join("speech/models");
    std::fs::create_dir_all(models.join("fake-stt")).expect("model dir");
    std::fs::write(models.join("fake-stt/config.json"), WEIGHTS).expect("weights");
    let speech = DeviceSpeech::phone(&scripts, &models, Arc::new(Unmetered));

    let heard = speech.transcribe(vec![0.1; 1600], None).expect("transcribed");
    assert_eq!(heard.text, "staged 1600");
    let loaded = |speech: &DeviceSpeech| speech.models().iter().any(|model| model.loaded);
    assert!(loaded(&speech), "kept loaded while the app is in front");

    speech.set_foreground(false);
    // the engine shuts down, its model with it
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while loaded(&speech) {
        assert!(std::time::Instant::now() < deadline, "not unloaded in the background");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let refused = speech.transcribe(vec![0.1; 1600], None).expect_err("in the background");
    assert!(refused.contains("only while the app is open"), "{refused}");

    speech.set_foreground(true);
    assert_eq!(speech.transcribe(vec![0.1; 16], None).expect("again").text, "staged 16");
    speech.shutdown();
}
