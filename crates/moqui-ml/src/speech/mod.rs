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

//! Speech models small enough for a weak CPU with no GPU, each whole in Rust on its authors' own CPU runtime rather than
//! on candle ([ML-Helper-Initial](../../../../plans/ML-Helper-Initial.md)): [`recognizer`] is TinyASR (speech to text),
//! [`phonon`] and [`pocket`] are Phonon and Pocket TTS (text to speech), and [`voice`] is Silero's voice activity
//! detector alone, for a model that hears live. They compute on the CPU whatever the session's
//! device is. `ec.ml.TinyAsr`, `ec.ml.Phonon`, `ec.ml.PocketTts` and `ec.ml.VoiceDetector` (src/js/speech.rs) are their bindings.
//!
//! They are behind the `small-speech` feature. A catalog entry that needs them names it in its `requires`
//! ([`provides`]).

#[cfg(feature = "small-speech")]
pub mod phonon;
#[cfg(feature = "small-speech")]
pub mod pocket;
#[cfg(feature = "small-speech")]
pub mod recognizer;
#[cfg(feature = "small-speech")]
pub mod voice;

/// Whether this build has everything `requires` names (a catalog entry's `requires`).
pub fn provides(requires: &[String]) -> bool {
    requires
        .iter()
        .all(|part| cfg!(feature = "small-speech") && part == crate::catalog::SMALL_SPEECH)
}

/// Gives xn, the tensor library of the two speakers, as many threads as the engine's compute pool has, at its low
/// priority. xn keeps threads of its own, one for each core unless told, and takes this once in a process.
#[cfg(feature = "small-speech")]
pub(crate) fn share_threads() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let workers = rayon::current_num_threads().saturating_sub(1);
        let config = xn::threadpool::PoolConfig {
            workers,
            spin_budget: None,
        };
        xn::threadpool::start_pool_with(config, |work| {
            std::thread::Builder::new()
                .name("ml-speech".to_string())
                .spawn(move || {
                    crate::session::pool::lower_priority();
                    work();
                })
                // xn waits for every one of its workers at each step, so it cannot go on with fewer
                .expect("a thread for speech");
        });
    });
}
