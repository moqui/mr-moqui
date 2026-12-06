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

//! The compute threads (plans/Machine-Learning.md §2.1.4, "Two thread counts"): candle, gemm and tokenizers compute on
//! rayon's global pool, which `ml@threads` sizes once per process, before anything computes; the default leaves half
//! the logical cores for requests and calls' media threads. The pool's threads, and the session threads, run at a low
//! priority, so a transcription does not break a call's audio:
//!
//! - **Linux**: the thread's nice value is raised to 10 (`setpriority` on its thread id; Linux applies nice per
//!   thread). Lowering a priority needs no privilege.
//! - **macOS**: the thread's QoS class is set to utility (`pthread_set_qos_class_self_np`), which the scheduler runs
//!   below the default and user-interactive classes and, on Apple silicon, prefers to place on efficiency cores.
//! - **Other systems** (Windows): left at the normal priority.

use std::sync::OnceLock;

/// The compute threads when `ml@threads` is 0: half the logical cores, at least one.
pub fn default_threads() -> usize {
    let logical = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    (logical / 2).max(1)
}

/// Sizes rayon's global pool to `threads` (0: [`default_threads`]) with low-priority threads, once per process; a later
/// call changes nothing. Answers the number in effect: if the pool was already started (something computed first), it
/// keeps its size and that is logged.
pub fn init_compute_pool(threads: usize) -> usize {
    static SIZE: OnceLock<usize> = OnceLock::new();
    *SIZE.get_or_init(|| {
        let wanted = if threads == 0 { default_threads() } else { threads };
        let built = rayon::ThreadPoolBuilder::new()
            .num_threads(wanted)
            .thread_name(|i| format!("ml-compute-{i}"))
            .start_handler(|_| lower_priority())
            .build_global();
        match built {
            Ok(()) => wanted,
            Err(e) => {
                tracing::warn!("ml@threads: the compute pool was already started, keeping its size: {e}");
                rayon::current_num_threads()
            }
        }
    })
}

/// Lowers the calling thread's scheduling priority where the system allows (see the module's notes); a failure is
/// ignored.
pub fn lower_priority() {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    // SAFETY: gettid and setpriority have no memory preconditions; the result is only a status.
    unsafe {
        let tid = libc::gettid();
        let _ = libc::setpriority(libc::PRIO_PROCESS as _, tid as libc::id_t, 10);
    }
    #[cfg(target_vendor = "apple")]
    // SAFETY: sets the calling thread's own QoS class; no memory is passed.
    unsafe {
        let _ = libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
}
