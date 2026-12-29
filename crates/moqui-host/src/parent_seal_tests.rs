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

use std::sync::Mutex;
use std::time::Duration;

use moqui_core::seal::SealConf;

use super::*;

const PASSPHRASE: &str = "the node's wallet-held passphrase";

/// A keeper of the seal in `dir`, as a gate finds it before it is opened. The test purpose, with the cheap passphrase
/// cost every test of this process may set (a production instance refuses it).
fn keeper_in(dir: &std::path::Path) -> Keeper {
    moqui_core::seal::methods::passphrase::set_cost_for_tests(moqui_vault::kdf::Argon2Params::FLOOR);
    let keeper = Keeper::open(&dir.join("seal.json"), SealConf::with_purpose("test")).unwrap();
    keeper.set_base_delay(Duration::from_millis(1));
    keeper
}

/// A parent that answers from `answers` in turn and keeps every ask.
fn scripted(answers: Vec<Answer>) -> (Parent, Arc<Mutex<Vec<String>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::clone(&asked);
    let answers = Mutex::new(answers.into_iter());
    let parent: Parent = Arc::new(move |ask: &Ask| {
        heard.lock().unwrap().push(ask_value(ask).to_string());
        Ok(answers.lock().unwrap().next().unwrap_or(Answer::Cancel))
    });
    (parent, asked)
}

fn shares_of(asked: &[String]) -> Vec<String> {
    let recovery: Value = asked
        .iter()
        .map(|text| serde_json::from_str::<Value>(text).unwrap())
        .find(|value| value["ask"] == "recovery")
        .unwrap();
    strings(&recovery["shares"]).unwrap()
}

/// A first start makes the passphrase seal with the answer, asking again after one too short; it shows the recovery
/// shares until they are said kept. The next start opens it with the passphrase after a wrong one, or with the
/// shares, on the same root; a closed prompt leaves it sealed.
#[test]
fn the_app_makes_the_seal_shows_its_shares_once_and_opens_it_again() {
    let dir = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-parent-seal").unwrap();
    let first = keeper_in(&dir);
    let (parent, asked) = scripted(vec![
        Answer::Passphrase("short".into()),
        Answer::Passphrase(PASSPHRASE.into()),
        Answer::Passphrase("not an answer to shares".into()),
        Answer::Saved,
        Answer::Saved,
    ]);
    open(&first, &parent).unwrap();
    assert!(first.is_unsealed());
    let root = first.status().root_id;
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 5, "{asked:?}");
    assert!(
        asked[0].contains(r#""create":true"#) && asked[0].contains(r#""error":"""#),
        "{}",
        asked[0]
    );
    assert!(
        asked[1].contains(r#""create":true"#) && !asked[1].contains(r#""error":"""#),
        "{}",
        asked[1]
    );
    assert!(asked[2].contains(r#""ask":"recovery""#) && asked[3] == asked[2]);
    assert_eq!(asked[4], r#"{"ask":"opened"}"#);
    let shares = shares_of(&asked);
    assert_eq!(shares.len(), 5);
    drop(first);

    let canceled = keeper_in(&dir);
    let (parent, _) = scripted(vec![Answer::Cancel]);
    assert!(open(&canceled, &parent).is_err());
    assert!(!canceled.is_unsealed());

    let (parent, asked) = scripted(vec![
        Answer::Passphrase("a wrong passphrase, long enough".into()),
        Answer::Passphrase(PASSPHRASE.into()),
        Answer::Saved,
    ]);
    // the wait after the wrong one is a millisecond here
    let parent: Parent = Arc::new(move |ask: &Ask| {
        std::thread::sleep(Duration::from_millis(5));
        parent(ask)
    });
    open(&canceled, &parent).unwrap();
    assert_eq!(canceled.status().root_id, root);
    let asked = asked.lock().unwrap().clone();
    assert!(asked[0].contains(r#""create":false"#), "{}", asked[0]);
    assert!(asked[1].contains("wrong passphrase"), "{}", asked[1]);
    drop(canceled);

    // the passphrase lost: the shares open the seal, and a new passphrase is asked for, a short one again
    let by_shares = keeper_in(&dir);
    let (parent, asked) = scripted(vec![
        Answer::Shares(vec![shares[0].clone()]),
        Answer::Shares(vec![String::new(), shares[3].clone(), shares[4].clone()]),
        Answer::Passphrase("short".into()),
        Answer::Passphrase(NEW_PASSPHRASE.into()),
        Answer::Saved,
    ]);
    open(&by_shares, &parent).unwrap();
    assert_eq!(by_shares.status().root_id, root);
    let asked = asked.lock().unwrap().clone();
    assert!(asked[1].contains("1 of the 3 recovery shares"), "{}", asked[1]);
    assert!(
        asked[2].contains(r#""ask":"rekey""#) && asked[2].contains(r#""error":"""#),
        "{}",
        asked[2]
    );
    assert!(
        asked[3].contains(r#""ask":"rekey""#) && asked[3].contains("12 characters"),
        "{}",
        asked[3]
    );
    assert_eq!(asked[4], r#"{"ask":"opened"}"#);
    drop(by_shares);
    let next = keeper_in(&dir);
    let (parent, _) = scripted(vec![Answer::Passphrase(NEW_PASSPHRASE.into()), Answer::Saved]);
    open(&next, &parent).unwrap();
    assert_eq!(next.status().root_id, root);
    std::fs::remove_dir_all(dir).unwrap();
}

const NEW_PASSPHRASE: &str = "the passphrase made after the shares";

/// The dev seal of a node that now starts as production: the passphrase answered goes to the rekey off it, which makes
/// a new root and the recovery shares, shown until saved; the next start opens it by that passphrase. A cancel of the
/// new passphrase after a recovery keeps the old one, and the boot goes on.
#[test]
fn the_dev_seal_is_replaced_and_a_cancelled_new_passphrase_keeps_the_old() {
    let dir = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-parent-seal").unwrap();
    let dev = Keeper::open(&dir.join("seal.json"), SealConf::with_purpose("dev")).unwrap();
    dev.start(Mode::Operator).unwrap();
    let dev_root = dev.status().root_id;
    drop(dev);
    let keeper = keeper_in(&dir);
    let (parent, asked) = scripted(vec![
        Answer::Passphrase(PASSPHRASE.into()),
        Answer::Saved,
        Answer::Saved,
    ]);
    open(&keeper, &parent).unwrap();
    let asked = asked.lock().unwrap().clone();
    assert!(
        asked[0].contains(r#""create":true"#) && asked[0].contains(r#""dev":true"#),
        "{}",
        asked[0]
    );
    let shares = shares_of(&asked);
    assert_eq!(shares.len(), 5);
    let status = keeper.status();
    assert_eq!(status.method, "passphrase");
    assert_ne!(status.root_id, dev_root);
    drop(keeper);

    let by_shares = keeper_in(&dir);
    let (parent, asked) = scripted(vec![
        Answer::Shares(shares[..3].to_vec()),
        Answer::Cancel,
        Answer::Saved,
    ]);
    open(&by_shares, &parent).unwrap();
    assert!(by_shares.is_unsealed());
    assert!(asked.lock().unwrap()[1].contains(r#""ask":"rekey""#));
    drop(by_shares);
    let (parent, _) = scripted(vec![Answer::Passphrase(PASSPHRASE.into()), Answer::Saved]);
    open(&keeper_in(&dir), &parent).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

/// A backup's `moqui` that the recovery shares open is given no new passphrase, as the node may run beside it: the app is
/// not asked for one, and the seal's file stays as it is.
#[test]
fn a_tool_the_shares_open_leaves_the_seals_file_as_it_is() {
    let dir = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-parent-seal").unwrap();
    let (parent, asked) = scripted(vec![
        Answer::Passphrase(PASSPHRASE.into()),
        Answer::Saved,
        Answer::Saved,
    ]);
    open(&keeper_in(&dir), &parent).unwrap();
    let shares = shares_of(&asked.lock().unwrap());
    let before = std::fs::read(dir.join("seal.json")).unwrap();

    let keeper = keeper_in(&dir);
    let (parent, asked) = scripted(vec![
        Answer::Shares(shares[..3].to_vec()),
        Answer::Passphrase(NEW_PASSPHRASE.into()),
    ]);
    open(&keeper, &for_tool(&parent)).unwrap();
    assert!(keeper.is_unsealed());
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!(asked[1], r#"{"ask":"opened"}"#);
    assert_eq!(std::fs::read(dir.join("seal.json")).unwrap(), before);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A cancel while the new seal's shares are shown ends the boot, though the seal is made and open.
#[test]
fn a_cancel_at_the_recovery_shares_ends_the_boot() {
    let dir = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-parent-seal").unwrap();
    let keeper = keeper_in(&dir);
    let (parent, asked) = scripted(vec![Answer::Passphrase(PASSPHRASE.into()), Answer::Cancel]);
    let err = open(&keeper, &parent).unwrap_err();
    assert!(err.to_string().contains("recovery shares were not saved"), "{err}");
    assert_eq!(asked.lock().unwrap().len(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Shares never said to be saved are replaced at the next start by a new set, on the same root: the new ones open the
/// seal and the old ones no longer do. Once they are said saved, a start asks and changes nothing.
#[test]
fn shares_never_saved_are_replaced_at_the_next_start() {
    let dir = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-parent-seal").unwrap();
    let first = keeper_in(&dir);
    let (parent, asked) = scripted(vec![
        Answer::Passphrase(PASSPHRASE.into()),
        Answer::Saved,
        Answer::Saved,
    ]);
    open(&first, &parent).unwrap();
    let root = first.status().root_id;
    let old = shares_of(&asked.lock().unwrap());
    assert!(
        !asked.lock().unwrap().iter().any(|ask| ask.contains("sharesSaved")),
        "a seal just made shows its shares anyway"
    );
    drop(first);

    let next = keeper_in(&dir);
    let (parent, asked) = scripted(vec![
        Answer::Passphrase(PASSPHRASE.into()),
        Answer::NewShares,
        Answer::Saved,
        Answer::Saved,
    ]);
    open(&next, &parent).unwrap();
    assert_eq!(next.status().root_id, root);
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked[1], r#"{"ask":"sharesSaved"}"#);
    assert_eq!(asked[3], r#"{"ask":"opened"}"#);
    let new = shares_of(&asked);
    assert_eq!(new.len(), 5);
    assert!(new.iter().all(|share| !old.contains(share)));
    drop(next);

    let saved = keeper_in(&dir);
    let (parent, asked) = scripted(vec![
        Answer::Passphrase(PASSPHRASE.into()),
        Answer::Saved,
        Answer::Saved,
    ]);
    open(&saved, &parent).unwrap();
    assert!(!asked.lock().unwrap().iter().any(|ask| ask.contains("recovery")));
    drop(saved);

    let by_old = keeper_in(&dir);
    let (parent, _) = scripted(vec![Answer::Shares(old[..3].to_vec())]);
    assert!(open(&by_old, &parent).is_err(), "the old shares open nothing");
    assert!(!by_old.is_unsealed());
    drop(by_old);
    let by_new = keeper_in(&dir);
    let (parent, _) = scripted(vec![Answer::Shares(new[..3].to_vec()), Answer::Cancel, Answer::Saved]);
    open(&by_new, &parent).unwrap();
    assert_eq!(by_new.status().root_id, root);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn asks_and_answers_round_trip_and_others_are_refused() {
    for ask in [
        Ask::Open {
            create: true,
            dev: true,
            error: "why".into(),
        },
        Ask::Rekey { error: "why".into() },
        Ask::Recovery {
            shares: vec!["a".into(), "b".into()],
            threshold: 3,
        },
        Ask::SharesSaved,
        Ask::Opened,
    ] {
        assert_eq!(ask_of(&ask_value(&ask)), Some(ask));
    }
    for answer in [
        Answer::Passphrase("p".into()),
        Answer::Shares(vec!["s".into()]),
        Answer::Saved,
        Answer::NewShares,
        Answer::Cancel,
    ] {
        assert_eq!(answer_of(&answer_value(&answer)), Some(answer));
    }
    assert_eq!(ask_of(&json!({"ask": "unseal"})), None);
    assert_eq!(answer_of(&json!({"answer": "shares", "shares": [1]})), None);
}

/// The app's side of the socket answers each ask, and stops after the seal opens when a tool's stdin follows; a frame
/// over the limit is refused.
#[cfg(unix)]
#[test]
fn the_app_answers_on_the_socket_until_the_seal_opens() {
    use std::os::unix::net::UnixStream;

    use super::socket::{read_frame, write_frame};

    let (mut app, mut node) = UnixStream::pair().unwrap();
    let asking = std::thread::spawn(move || {
        let mut answers = Vec::new();
        for ask in [
            Ask::Open {
                create: false,
                dev: false,
                error: String::new(),
            },
            Ask::Opened,
        ] {
            write_frame(&mut node, &encode(&ask_value(&ask)).unwrap()).unwrap();
            answers.push(answer_of(&decode(&read_frame(&mut node).unwrap()).unwrap()).unwrap());
        }
        // what follows the opening is the tool's own stdin
        write_frame(&mut node, b"after").unwrap();
        answers
    });
    answer(&mut app, true, &|ask: &Ask| match ask {
        Ask::Open { .. } => Answer::Passphrase(PASSPHRASE.into()),
        _ => Answer::Saved,
    })
    .unwrap();
    assert_eq!(&*read_frame(&mut app).unwrap(), b"after");
    assert_eq!(
        asking.join().unwrap(),
        vec![Answer::Passphrase(PASSPHRASE.into()), Answer::Saved]
    );

    let (mut app, mut node) = UnixStream::pair().unwrap();
    std::io::Write::write_all(&mut node, &(70_000_u32).to_be_bytes()).unwrap();
    assert!(answer(&mut app, false, &|_: &Ask| Answer::Cancel).is_err());
    assert!(write_frame(&mut node, &vec![0_u8; 70_000]).is_err());
    drop(node);
    let (mut app, node) = UnixStream::pair().unwrap();
    drop(node);
    // the node's end closing ends the answers
    assert!(answer(&mut app, false, &|_: &Ask| Answer::Cancel).is_ok());
}
