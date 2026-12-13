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

//! The app's own question before the vault's device memory keeps the open key on this computer or opens it from there
//! (`moqui_client_tauri::ShellHost::confirm_vault_memory`, plans/archive/Vault-Instances.md V5): a native dialog (`rfd`,
//! as the backup's), whose words are the app's and never the page's. A server page's script can call `vault_memory`
//! itself, so this dialog, not anything the page sends, is the person's consent; on the desktop a restore has no other
//! prompt (the OS key store opens with the computer's sign-in). On Linux the dialog is zenity's; with no zenity the
//! answer is Cancel and device memory is refused.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use moqui_client_tauri::vault::{duration_text, MemoryAnswer, MemoryAsk};
use tauri::{AppHandle, Manager};

/// The dialog's title, text and confirming button for `ask` of `account` (as `vault::account_text` names it, from the
/// app's record; empty when the app has none); the other button is Cancel.
pub(crate) fn words(ask: MemoryAsk, account: &str) -> (&'static str, String, &'static str) {
    let asked = if account.is_empty() {
        "Your vault page asked for this".to_string()
    } else {
        format!("The vault page of {account} asked for this")
    };
    match ask {
        MemoryAsk::Remember { minutes } => (
            "Remember your vault key on this computer?",
            format!(
                "MR Moqui keeps your vault key on this computer for {}. Until then your vault opens here without its \
                 passphrase, for anyone using this computer as you. {asked}; if you did not, choose Cancel.",
                duration_text(minutes)
            ),
            "Remember",
        ),
        MemoryAsk::Restore => (
            "Open your vault with the key this computer remembers?",
            format!(
                "Your vault opens without its passphrase, with the key this computer keeps. {asked}; if you did not, \
                 choose Cancel."
            ),
            "Open",
        ),
    }
}

/// Whether the dialog's `answer` is the confirming button `accept`: `Custom` with its label, or `Ok` where the OS's
/// dialog has no buttons of its own words (Windows' plain message box). A dialog that did not show answers `Cancel`.
pub(crate) fn accepted(answer: &rfd::MessageDialogResult, accept: &str) -> bool {
    match answer {
        rfd::MessageDialogResult::Ok => true,
        rfd::MessageDialogResult::Custom(label) => label == accept,
        _ => false,
    }
}

/// The longest the app waits for the person's answer: a restore asks while it holds the account's memory lock, which
/// a sign-out of the account waits for. No answer by then is a no; the OS's dialog cannot be closed from here, so it
/// stays until the person answers it, and that late answer does nothing.
const ANSWER_WAIT: Duration = Duration::from_secs(60);

/// The person's answer from `receiver`, waiting at most `wait`: no answer, or a dialog that went without one, is a no.
pub(crate) fn answer_within(receiver: &Receiver<bool>, wait: Duration) -> bool {
    match receiver.recv_timeout(wait) {
        Ok(yes) => yes,
        Err(RecvTimeoutError::Timeout) => {
            tracing::info!("The vault's device memory dialog had no answer in time: taken as a no");
            false
        }
        Err(RecvTimeoutError::Disconnected) => false,
    }
}

/// One of these dialogs is on the screen, from when it is shown until the person closes it, also after the app
/// stopped waiting for it ([`ANSWER_WAIT`]): no other is shown meanwhile, so no stack of identical dialogs builds up
/// for a person to click through, one of them the live one.
static ON_SCREEN: LazyLock<Arc<AtomicBool>> = LazyLock::new(|| Arc::new(AtomicBool::new(false)));

/// What a shown dialog calls once the person closed it, with their answer; dropped without a call (a dialog that
/// never showed), it lets the next dialog show all the same.
pub(crate) type Closed = Box<dyn FnOnce(bool) + Send>;

/// Clears the on-screen flag when dropped.
struct OffScreen(Arc<AtomicBool>);

impl Drop for OffScreen {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Ask with `show`, which puts the dialog up and calls the [`Closed`] it is given when the person closes it, waiting at
/// most `wait` for the answer: yes or no. While a dialog of `on_screen` is still on the screen, a new ask shows nothing
/// and answers busy, which is not the person's decline. The flag is cleared only by the [`Closed`] (called, or dropped
/// by a dialog that never showed).
pub(crate) fn ask_once(
    on_screen: &Arc<AtomicBool>,
    wait: Duration,
    show: impl FnOnce(Closed) -> Result<(), String>,
) -> MemoryAnswer {
    if on_screen.swap(true, Ordering::SeqCst) {
        tracing::info!("The vault's device memory dialog is still on the screen: no other is shown");
        return MemoryAnswer::Busy;
    }
    let (sender, receiver) = std::sync::mpsc::channel();
    let off = OffScreen(Arc::clone(on_screen));
    let closed: Closed = Box::new(move |yes| {
        drop(off);
        let _ = sender.send(yes);
    });
    if let Err(err) = show(closed) {
        tracing::error!("The vault's device memory dialog did not show: {err}");
        return MemoryAnswer::No;
    }
    answer_within(&receiver, wait).into()
}

/// Ask the person, shown on the main thread and waited for on this one (never the main thread), at most
/// [`ANSWER_WAIT`]: yes, no, or busy while an earlier dialog is still on the screen.
pub(crate) fn confirm(app: &AppHandle, ask: MemoryAsk, account: &str) -> MemoryAnswer {
    let (title, text, accept) = words(ask, account);
    ask_once(&ON_SCREEN, ANSWER_WAIT, |closed| {
        app.run_on_main_thread(move || {
            let answer = rfd::AsyncMessageDialog::new()
                .set_level(rfd::MessageLevel::Warning)
                .set_title(title)
                .set_description(text)
                .set_buttons(rfd::MessageButtons::OkCancelCustom(
                    accept.to_string(),
                    "Cancel".to_string(),
                ))
                .show();
            std::thread::spawn(move || closed(accepted(&tauri::async_runtime::block_on(answer), accept)));
        })
        .map_err(|err| err.to_string())
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::{accepted, answer_within, ask_once, words, Closed};
    use moqui_client_tauri::vault::{MemoryAnswer, MemoryAsk};

    /// A dialog the app stopped waiting for stays on the screen until the person closes it, and no other is shown
    /// meanwhile (each new ask is busy, not a no), so no stack of identical dialogs builds up; once it is closed, or
    /// one fails to show, the next ask shows again.
    #[test]
    fn no_second_dialog_while_one_is_still_on_the_screen() {
        let on_screen = Arc::new(AtomicBool::new(false));
        let wait = Duration::from_millis(20);
        let left_open: Mutex<Option<Closed>> = Mutex::new(None);
        // shown, never answered in time: a no, and still on the screen
        let answer = ask_once(&on_screen, wait, |closed| {
            *left_open.lock().unwrap() = Some(closed);
            Ok(())
        });
        assert_eq!(answer, MemoryAnswer::No);
        assert!(on_screen.load(Ordering::SeqCst));
        // a new ask shows nothing and is busy, even one the person would say yes to
        let shown = AtomicBool::new(false);
        let answer = ask_once(&on_screen, wait, |closed| {
            shown.store(true, Ordering::SeqCst);
            closed(true);
            Ok(())
        });
        assert_eq!(answer, MemoryAnswer::Busy);
        assert!(!shown.load(Ordering::SeqCst));
        // the person closes the old one (a late yes, which does nothing): the next ask shows and is answered
        let closed = left_open.lock().unwrap().take().unwrap();
        closed(true);
        assert!(!on_screen.load(Ordering::SeqCst));
        let answer = ask_once(&on_screen, wait, |closed| {
            closed(true);
            Ok(())
        });
        assert_eq!(answer, MemoryAnswer::Yes);
        // a dialog that fails to show is a no and leaves the way open (its dropped `Closed` clears the flag)
        let answer = ask_once(&on_screen, wait, |_| Err("no main thread".to_string()));
        assert_eq!(answer, MemoryAnswer::No);
        assert!(!on_screen.load(Ordering::SeqCst));
    }

    /// The app waits a bounded time for the answer: none in time, or a dialog gone without one, is a no.
    #[test]
    fn no_answer_in_time_is_a_no() {
        let (sender, receiver) = std::sync::mpsc::channel();
        assert!(!answer_within(&receiver, Duration::from_millis(20)));
        sender.send(true).unwrap();
        assert!(answer_within(&receiver, Duration::from_millis(20)));
        drop(sender);
        assert!(!answer_within(&receiver, Duration::from_secs(5)));
    }

    /// The dialog's words are the app's: the time it names is the one the vault keeps the key for, it names the account
    /// that asks, and only its own confirming button (or Ok) is a yes.
    #[test]
    fn the_vault_memory_dialog_says_what_it_does_and_only_its_button_confirms() {
        let (title, text, accept) = words(MemoryAsk::Remember { minutes: 90 }, "john.doe on moqui.example");
        assert!(title.contains("Remember"));
        assert!(text.contains("for 1 hour 30 minutes."), "{text}");
        assert!(
            text.contains("The vault page of john.doe on moqui.example asked for this"),
            "{text}"
        );
        assert_eq!(accept, "Remember");
        let (_, text, accept) = words(MemoryAsk::Restore, "john.doe on moqui.example");
        assert!(text.contains("without its passphrase"), "{text}");
        assert!(text.contains("john.doe on moqui.example"), "{text}");
        assert_eq!(accept, "Open");
        let (_, text, _) = words(MemoryAsk::Restore, "");
        assert!(text.contains("Your vault page asked for this"), "{text}");
        assert!(accepted(&rfd::MessageDialogResult::Ok, "Open"));
        assert!(accepted(&rfd::MessageDialogResult::Custom("Open".to_string()), "Open"));
        assert!(!accepted(
            &rfd::MessageDialogResult::Custom("Cancel".to_string()),
            "Open"
        ));
        assert!(!accepted(&rfd::MessageDialogResult::Cancel, "Open"));
        assert!(!accepted(&rfd::MessageDialogResult::No, "Open"));
    }
}
