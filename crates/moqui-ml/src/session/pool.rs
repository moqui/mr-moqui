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

//! The compute threads (plans/archive/Machine-Learning.md §2.1.4, "Two thread counts"): candle's matmul (gemm) and the
//! tokenizers compute on rayon's global pool, which `ml@threads` sizes once per process, before anything computes; the
//! default ([`default_threads`]) matches candle's own split of a matmul and leaves at least two logical cores for
//! requests and calls' media threads. The pool's threads, and the session threads, run at a low priority where that can
//! be done without `unsafe`, so a transcription does not break a call's audio.
//!
//! candle's element-wise operations do not run here: candle keeps threads of its own for them, sized by
//! `CANDLE_NUM_THREADS` (else `RAYON_NUM_THREADS`, else the physical cores) at the normal priority, and on macOS at a
//! raised one. Only the environment sizes them (setting it at run time is not sound with other threads running), so an
//! operator who must leave cores free sets `CANDLE_NUM_THREADS` and `RAYON_NUM_THREADS` before the server starts.
//!
//! The priorities:
//!
//! - **Linux** (and Android): the thread's nice value is raised to 10 (`setpriority` on its thread id, through rustix;
//!   Linux applies nice per thread). Lowering a priority needs no privilege.
//! - **macOS and others**: left at the normal priority (macOS's per-thread QoS class has no safe binding); the bounded
//!   pool is what leaves cores for the rest.

use std::sync::OnceLock;

/// The compute threads when `ml@threads` is 0: candle's own count when it leaves at least two logical cores for the
/// rest, else half the logical cores (at least one).
///
/// candle's CPU matmul splits each multiply into as many parts as its own count (`RAYON_NUM_THREADS`, else the
/// physical cores, the performance cores on Apple silicon), whatever the pool's size. A pool smaller than that count
/// and not a divisor of it runs the parts in uneven rounds: on an M1 Pro (6 performance cores, 8 logical) a pool of 4
/// took a third longer per multiply than a pool of 6. With SMT the two rules agree (physical = half the logical).
pub fn default_threads() -> usize {
    let logical = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    pick_default(candle_core::utils::get_num_threads(), logical)
}

/// [`default_threads`]' rule, for `candle` threads of candle's and `logical` cores.
pub(crate) fn pick_default(candle: usize, logical: usize) -> usize {
    if candle >= 1 && candle + 2 <= logical {
        candle
    } else {
        (logical / 2).max(1)
    }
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
    {
        let _ = rustix::process::setpriority_process(Some(rustix::thread::gettid()), 10);
    }
}

#[cfg(test)]
#[path = "pool_tests.rs"]
mod tests;
