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

//! The Agent Code client view model and sync rules (plans/agent-code/14-Clients.md §2, phase C0).
//!
//! | Layer | Module | Owns |
//! |---|---|---|
//! | Store | [`reducer`] | The shell and thread projections and their cursors. Pure: the same item gives the same state. |
//! | Sync engine | [`sync`] | One namespace per environment and account, follows, sign-in and sign-out, the resume cursor |
//! | Outbox | [`outbox`] | Queued commands with a `commandId`, the order per thread, receipts and drafts |
//!
//! The web client runs the same reducer in JavaScript (the `agent-code-sync` block of `Workbench.qvue`). Both run the
//! vectors in `tests/fixtures/agent-code/reducer/` and must give the same output (`CL-REDUCER`).
//!
//! Nothing here talks to the network. The socket layer gives stream items to [`sync::Engine`] and sends what
//! [`outbox::Outbox::due`] returns.

pub mod outbox;
pub mod reducer;
pub mod sync;

#[cfg(test)]
mod tests;
