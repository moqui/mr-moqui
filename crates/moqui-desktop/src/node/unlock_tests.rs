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

use std::collections::HashMap;
use std::sync::atomic::AtomicUsize;

use moqui_lib::error::Error;

use super::*;

/// A wallet in memory, which may refuse to keep anything.
#[derive(Clone, Default)]
struct Wallet {
    kept: Arc<Mutex<HashMap<String, String>>>,
    refuses: bool,
}

impl KeyStore for Wallet {
    fn get(&self, account: &str) -> Option<String> {
        self.kept.lock().unwrap().get(account).cloned()
    }

    fn set(&self, account: &str, key: &str) -> Result<(), Error> {
        if self.refuses {
            return Err(Error::new("the wallet is locked"));
        }
        self.kept.lock().unwrap().insert(account.to_string(), key.to_string());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), Error> {
        self.kept.lock().unwrap().remove(account);
        Ok(())
    }
}

/// The answers with `wallet`, and how often the window went to the prompt.
fn answers(wallet: Option<Wallet>) -> (Arc<Answers>, Arc<AtomicUsize>) {
    let shown = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&shown);
    let answers = Answers::with(
        "node-seal:/runtime".to_string(),
        wallet.map(|wallet| Box::new(wallet) as Box<dyn KeyStore>),
        Arc::new(Prompts::default()),
        Some(Box::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        })),
    );
    (Arc::new(answers), shown)
}

/// Ask on a thread of its own, as the node's gate does, and answer what is shown with `reply`.
fn ask_and_reply(answers: &Arc<Answers>, ask: Ask, reply: impl FnOnce(Shown) -> Answer) -> Answer {
    let asking = Arc::clone(answers);
    let thread = std::thread::spawn(move || asking.answer(&ask));
    let prompts = answers.prompts();
    let shown = loop {
        if let Some(shown) = prompts.shown() {
            break shown;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    prompts.answer(reply(shown)).unwrap();
    thread.join().unwrap()
}

fn open(error: &str) -> Ask {
    Ask::Open {
        create: false,
        dev: false,
        error: error.to_string(),
    }
}

/// A first start with a wallet makes a passphrase, keeps it there, and asks nobody; the next start answers from it.
#[test]
fn the_wallet_keeps_a_generated_passphrase_and_answers_with_it() {
    let wallet = Wallet::default();
    let (answers, shown) = answers(Some(wallet.clone()));
    let created = answers.answer(&Ask::Open {
        create: true,
        dev: false,
        error: String::new(),
    });
    let Answer::Passphrase(passphrase) = &created else {
        panic!("{created:?}");
    };
    assert!(passphrase.len() >= 40, "{passphrase}");
    assert_eq!(wallet.get("node-seal:/runtime").as_deref(), Some(passphrase.as_str()));
    assert_eq!(answers.answer(&Ask::Opened), Answer::Saved);
    assert_eq!(answers.answer(&open("")), created);
    assert_eq!(shown.load(Ordering::SeqCst), 0);
}

/// A wallet that will not keep it: the person chooses a passphrase, at least 12 characters, and it is held in memory
/// for the backups; a backup's answers never prompt.
#[test]
fn with_no_wallet_the_person_chooses_and_a_backup_answers_from_memory() {
    let (answers, shown) = answers(Some(Wallet {
        refuses: true,
        ..Wallet::default()
    }));
    let chosen = ask_and_reply(
        &answers,
        Ask::Open {
            create: true,
            dev: false,
            error: String::new(),
        },
        |shown| {
            assert!(
                matches!(&shown, Shown::Choose { error, renew: false } if error.contains("cannot keep")),
                "{shown:?}"
            );
            assert_eq!(
                answers_short(),
                Err("that answer does not fit what the node asks".to_string())
            );
            Answer::Passphrase("a chosen passphrase".to_string())
        },
    );
    assert_eq!(chosen, Answer::Passphrase("a chosen passphrase".to_string()));
    assert_eq!(shown.load(Ordering::SeqCst), 1);
    assert_eq!(answers.answer(&Ask::Opened), Answer::Saved);

    let tool = Answers::for_tool(Path::new("/runtime"), Some(answers.prompts()));
    assert_eq!(tool.answer(&open("")), chosen);
    let none = Answers::for_tool(Path::new("/elsewhere"), None);
    assert_eq!(none.answer(&open("")), Answer::Cancel);
}

/// The refusal of a short passphrase while the choose prompt is shown.
fn answers_short() -> Result<(), String> {
    let prompts = Prompts::default();
    moqui_lib::sync::lock(&prompts.state).shown = Some(Shown::Choose {
        error: String::new(),
        renew: false,
    });
    prompts.answer(Answer::Passphrase("too short".to_string()))
}

/// The wallet's passphrase does not open the seal: the person is asked, told why, and the passphrase they type that
/// opens it replaces the wallet's.
#[test]
fn a_wrong_wallet_entry_is_replaced_by_the_typed_passphrase() {
    let wallet = Wallet::default();
    wallet.set("node-seal:/runtime", "an old passphrase").unwrap();
    let (answers, _) = answers(Some(wallet.clone()));
    assert_eq!(
        answers.answer(&open("")),
        Answer::Passphrase("an old passphrase".to_string())
    );
    let typed = ask_and_reply(&answers, open("wrong passphrase: refused"), |shown| {
        assert!(matches!(&shown, Shown::Open { error } if error.starts_with("The passphrase in the OS wallet")));
        Answer::Passphrase("the right passphrase".to_string())
    });
    assert_eq!(typed, Answer::Passphrase("the right passphrase".to_string()));
    assert_eq!(answers.answer(&Ask::Opened), Answer::Saved);
    assert_eq!(
        wallet.get("node-seal:/runtime").as_deref(),
        Some("the right passphrase")
    );
}

/// The new seal's shares are shown until said saved; a cancel (the node stopped, the app quitting) ends a wait.
#[test]
fn the_shares_stay_until_saved_while_the_node_goes_on_and_a_cancel_ends_a_wait() {
    let (answers, _) = answers(None);
    let recovery = Ask::Recovery {
        shares: vec!["one".to_string(), "two".to_string()],
        threshold: 3,
    };
    // the node is answered at once, and the window waits
    assert!(!answers.prompts().shows_shares());
    assert_eq!(answers.answer(&recovery), Answer::Saved);
    assert_eq!(answers.answer(&Ask::Opened), Answer::Saved);
    let prompts = answers.prompts();
    assert!(prompts.shows_shares());
    assert_eq!(prompts.shown().unwrap().to_json()["threshold"], 3);
    assert!(prompts
        .answer(Answer::Passphrase("not an answer to it".to_string()))
        .is_err());
    let window = std::thread::spawn({
        let prompts = Arc::clone(&prompts);
        move || prompts.shares_saved()
    });
    std::thread::sleep(Duration::from_millis(50));
    assert!(!window.is_finished(), "until they are saved");
    prompts.answer(Answer::Saved).unwrap();
    assert!(window.join().unwrap());
    assert!(prompts.shown().is_none());

    // a quit with them on the page: the window goes nowhere
    assert_eq!(answers.answer(&recovery), Answer::Saved);
    let quit = Arc::new(Prompts::default());
    quit.show_shares(prompts.shown().unwrap(), &|| {});
    quit.cancel();
    assert!(!quit.shares_saved());
    prompts.answer(Answer::Saved).unwrap();

    let asking = Arc::clone(&answers);
    let waiting = std::thread::spawn(move || asking.answer(&open("")));
    while answers.prompts().shown().is_none() {
        std::thread::sleep(Duration::from_millis(5));
    }
    answers.prompts().cancel();
    assert_eq!(waiting.join().unwrap(), Answer::Cancel);
    assert!(answers.prompts().answer(Answer::Saved).is_err());
}

/// Shares that were on the page when the app quit are replaced at the next start, and only then: not once they are
/// saved, nor for a backup's `moqui`; opening the seal with them says they are kept.
#[test]
fn shares_not_saved_before_a_quit_are_made_anew_at_the_next_start() {
    let dir = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-unsaved-shares").unwrap();
    let file = dir.join("db").join(UNSAVED_FILE);
    let start = || {
        let (answers, _) = answers(Some(Wallet::default()));
        *answers.prompts().unsaved.lock().unwrap() = Some(file.clone());
        answers
    };
    let shares = || Ask::Recovery {
        shares: vec!["one".to_string()],
        threshold: 3,
    };
    let create = Ask::Open {
        create: true,
        dev: false,
        error: String::new(),
    };
    let first = start();
    assert_eq!(
        first.answer(&Ask::SharesSaved),
        Answer::Saved,
        "a seal from before this file"
    );
    assert!(matches!(first.answer(&create), Answer::Passphrase(_)));
    assert!(file.exists(), "before the seal is made");
    first.answer(&shares());
    assert_eq!(first.prompts().shown().unwrap().to_json()["again"], false);
    assert!(
        first.prompts().answer(Answer::Cancel).is_err(),
        "only saving them takes them away"
    );
    first.prompts().cancel();
    assert!(file.exists());

    let tool = Answers::with("node-seal:/runtime".to_string(), None, start().prompts(), None);
    assert_eq!(tool.answer(&Ask::SharesSaved), Answer::Saved);

    let second = start();
    assert_eq!(second.answer(&Ask::SharesSaved), Answer::NewShares);
    second.answer(&shares());
    assert_eq!(second.prompts().shown().unwrap().to_json()["again"], true);
    second.prompts().answer(Answer::Saved).unwrap();
    assert!(!file.exists());
    assert_eq!(start().answer(&Ask::SharesSaved), Answer::Saved);

    std::fs::write(&file, "").unwrap();
    let opened_by_them = start();
    opened_by_them.answer(&Ask::Rekey { error: String::new() });
    assert!(!file.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

/// A new start's prompts cancel the last start's.
#[test]
fn a_new_start_cancels_the_last_one() {
    let unlock = Unlock::default();
    let first = unlock.begin();
    let second = unlock.begin();
    assert!(first.canceled.load(Ordering::SeqCst));
    assert!(!second.canceled.load(Ordering::SeqCst));
    unlock.cancel();
    assert!(second.canceled.load(Ordering::SeqCst));
}

/// After the recovery shares opened the seal, a new passphrase: generated and kept in the wallet, or with no wallet
/// chosen by the person on the renew prompt.
#[test]
fn a_new_passphrase_after_the_shares_comes_from_the_wallet_or_the_person() {
    let wallet = Wallet::default();
    let (answers, shown) = answers(Some(wallet.clone()));
    let renewed = answers.answer(&Ask::Rekey { error: String::new() });
    let Answer::Passphrase(passphrase) = &renewed else {
        panic!("{renewed:?}");
    };
    assert_eq!(wallet.get("node-seal:/runtime").as_deref(), Some(passphrase.as_str()));
    assert_eq!(shown.load(Ordering::SeqCst), 0);

    let (answers, _) = answers_without_wallet();
    let chosen = ask_and_reply(&answers, Ask::Rekey { error: String::new() }, |shown| {
        assert!(matches!(&shown, Shown::Choose { renew: true, .. }), "{shown:?}");
        assert_eq!(shown.to_json()["renew"], true);
        Answer::Passphrase("a renewed passphrase".to_string())
    });
    assert_eq!(chosen, Answer::Passphrase("a renewed passphrase".to_string()));
}

/// The dev seal of a node now production: replaced with no prompt when the wallet has nothing for it; when the wallet
/// keeps a production passphrase for it, the person is asked, since the seal file may have been swapped.
#[test]
fn the_dev_seal_is_replaced_quietly_only_when_the_wallet_has_nothing_for_it() {
    let dev = Ask::Open {
        create: true,
        dev: true,
        error: String::new(),
    };
    let wallet = Wallet::default();
    let (answers_a, shown) = answers(Some(wallet.clone()));
    assert!(matches!(answers_a.answer(&dev), Answer::Passphrase(_)));
    assert_eq!(shown.load(Ordering::SeqCst), 0);
    assert!(wallet.get("node-seal:/runtime").is_some());

    let (answers_b, _) = answers(Some(wallet));
    let replied = ask_and_reply(&answers_b, dev, |shown| {
        assert!(
            matches!(&shown, Shown::Choose { error, renew: false } if error.contains("development seal")),
            "{shown:?}"
        );
        Answer::Cancel
    });
    assert_eq!(replied, Answer::Cancel);
}

fn answers_without_wallet() -> (Arc<Answers>, Arc<AtomicUsize>) {
    answers(None)
}
