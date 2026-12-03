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

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use moqui_client_tauri::vault::{duration_text, MemoryAsk};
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

/// Ask the person, shown on the main thread and waited for on this one (never the main thread), at most
/// [`ANSWER_WAIT`]: whether they confirmed.
pub(crate) fn confirm(app: &AppHandle, ask: MemoryAsk, account: &str) -> bool {
    let (title, text, accept) = words(ask, account);
    let (sender, receiver) = std::sync::mpsc::channel();
    let shown = app.run_on_main_thread(move || {
        let answer = rfd::AsyncMessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title(title)
            .set_description(text)
            .set_buttons(rfd::MessageButtons::OkCancelCustom(
                accept.to_string(),
                "Cancel".to_string(),
            ))
            .show();
        std::thread::spawn(move || {
            let _ = sender.send(accepted(&tauri::async_runtime::block_on(answer), accept));
        });
    });
    if let Err(err) = shown {
        tracing::error!("The vault's device memory dialog did not show: {err}");
        return false;
    }
    answer_within(&receiver, ANSWER_WAIT)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{accepted, answer_within, words};
    use moqui_client_tauri::vault::MemoryAsk;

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
