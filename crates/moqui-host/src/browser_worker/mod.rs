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

//! `moqui browser-worker` (plans/Assist-Presenter.md §2.2): the process that runs the presenter sessions' Chromium, one
//! per session, and answers its node over the worker socket ([`protocol`]). It loads no conf and opens no database: a
//! worker in production runs under a user of its own or in a container, with nothing of the node's.

pub mod protocol;

/// Run the worker with its command line (after `browser-worker`); the exit status.
pub fn main(args: &[String]) -> i32 {
    let _ = args;
    eprintln!("moqui browser-worker: not built yet");
    2
}
