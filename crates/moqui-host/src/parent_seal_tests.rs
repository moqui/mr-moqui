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

/// A keeper of a new production runtime's seal, started as a gate starts it: waiting.
fn keeper_in(dir: &std::path::Path) -> Keeper {
    let keeper = Keeper::open(&dir.join("seal.json"), SealConf::with_purpose("production")).unwrap();
    keeper.set_base_delay(Duration::from_millis(1));
    assert!(matches!(keeper.start(Mode::Operator).unwrap(), Start::Waiting(_)));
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

    let by_shares = keeper_in(&dir);
    let (parent, asked) = scripted(vec![
        Answer::Shares(vec![shares[0].clone()]),
        Answer::Shares(vec![String::new(), shares[3].clone(), shares[4].clone()]),
        Answer::Saved,
    ]);
    open(&by_shares, &parent).unwrap();
    assert_eq!(by_shares.status().root_id, root);
    let asked = asked.lock().unwrap().clone();
    assert!(asked[1].contains("1 of the 3 recovery shares"), "{}", asked[1]);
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

#[test]
fn asks_and_answers_round_trip_and_others_are_refused() {
    for ask in [
        Ask::Open {
            create: true,
            error: "why".into(),
        },
        Ask::Recovery {
            shares: vec!["a".into(), "b".into()],
            threshold: 3,
        },
        Ask::Opened,
    ] {
        assert_eq!(ask_of(&ask_value(&ask)), Some(ask));
    }
    for answer in [
        Answer::Passphrase("p".into()),
        Answer::Shares(vec!["s".into()]),
        Answer::Saved,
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
