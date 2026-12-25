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

use std::io::{Read as _, Write as _};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::sync::lock;
use moqui_lib::tls_pin::hex;
use rcgen::PublicKeyData as _;
use rustls::pki_types::PrivateKeyDer;
use sha2::{Digest as _, Sha256};

use super::{candidates, LanConf, Path, Probe, Routes, Target, Tried};
use crate::account::{Account, Accounts};
use crate::proxy::{Proxy, Request};

/// A scratch directory of its own for a test's `accounts.json`.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-client-lan-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The accounts of `dir` with one account on `server`, pinned to `pins`.
fn accounts_with(
    dir: &std::path::Path,
    server: &str,
    pins: &[String],
    entered: &[&str],
    announced: &[&str],
) -> Arc<Mutex<Accounts>> {
    let mut accounts = Accounts::load(dir);
    accounts.put(Account {
        id: "acct".to_string(),
        server: server.to_string(),
        username: "john.doe".to_string(),
        pins: pins.to_vec(),
        pin_dates: pins.iter().map(|pin| (pin.clone(), super::now_secs())).collect(),
        local_addresses: entered.iter().map(ToString::to_string).collect(),
        server_local: announced.iter().map(ToString::to_string).collect(),
        ..Default::default()
    });
    accounts.save().unwrap();
    Arc::new(Mutex::new(accounts))
}

fn address(text: &str) -> SocketAddr {
    text.parse().unwrap()
}

/// A probe that answers for `up` only, keeping what it was asked.
fn probe_of(up: &'static [&'static str], asked: &Arc<Mutex<Vec<SocketAddr>>>) -> Probe {
    let asked = Arc::clone(asked);
    Arc::new(move |address, _pins| {
        lock(&asked).push(address);
        up.iter().any(|text| address == self::address(text))
    })
}

#[test]
fn the_local_addresses_are_tried_remembered_then_entered_then_announced_each_once() {
    let conf = LanConf {
        pins: vec![[1; 32]],
        remembered: vec!["10.0.0.9:8443".to_string()],
        entered: vec![
            "10.0.0.7".to_string(),
            "10.0.0.9:8443".to_string(),
            "[fd00::3]".to_string(),
        ],
        announced: vec![
            "192.168.1.4:443".to_string(),
            "10.0.0.7:443".to_string(),
            "not an address:x".to_string(),
        ],
        // the radio's word leads only to addresses a site's own network has
        heard: vec![
            "10.0.0.11:443".to_string(),
            "203.0.113.4:443".to_string(),
            "[fe80::7]:443".to_string(),
            "[2001:db8::7]:443".to_string(),
        ],
    };
    assert_eq!(
        candidates(&conf, 443),
        vec![
            address("10.0.0.9:8443"),
            address("10.0.0.7:443"),
            address("[fd00::3]:443"),
            address("192.168.1.4:443"),
            address("10.0.0.11:443"),
            address("[fe80::7]:443"),
        ]
    );
    let many = LanConf {
        announced: (0..40).map(|n| format!("10.0.1.{n}:443")).collect(),
        ..LanConf::default()
    };
    assert_eq!(candidates(&many, 443).len(), super::LISTED);
}

#[test]
fn a_scan_finds_the_address_that_answers_and_the_request_goes_there_and_it_is_remembered() {
    let dir = scratch("order");
    let base = "https://erp.example.test";
    let pin = [7_u8; 32];
    let accounts = accounts_with(&dir, base, &[hex(&pin)], &["10.0.0.2:443"], &["10.0.0.3:443"]);
    let browsed = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&browsed);
    let asked = Arc::new(Mutex::new(Vec::new()));
    let routes = Routes::with_parts(
        Some(Arc::clone(&accounts)),
        Box::new(move |_| {
            counted.fetch_add(1, Ordering::Relaxed);
            vec![address("10.0.0.4:443")]
        }),
        probe_of(&["10.0.0.3:443"], &asked),
    );
    let mut seen = Vec::new();
    let answered = routes.route(base, |target| {
        seen.push(target.clone());
        match target {
            Target::Internet => Err(Tried::<()>::Unreachable("no".to_string())),
            Target::Lan { .. } => Ok("answered"),
        }
    });
    assert_eq!(answered.unwrap(), "answered");
    let pins: Arc<[[u8; 32]]> = vec![pin].into();
    assert_eq!(
        seen,
        vec![
            Target::Internet,
            Target::Lan {
                address: address("10.0.0.3:443"),
                pins: Arc::clone(&pins)
            },
        ]
    );
    assert_eq!(
        *lock(&asked),
        vec![address("10.0.0.2:443"), address("10.0.0.3:443")],
        "probed in order, a quarter second apart"
    );
    assert_eq!(
        browsed.load(Ordering::Relaxed),
        0,
        "no browse while a listed address answers"
    );
    assert_eq!(routes.path(base), Path::Lan);
    assert_eq!(
        lock(&accounts).get("acct").unwrap().remembered_local,
        vec!["10.0.0.3:443"]
    );
    // and it is saved
    assert_eq!(
        Accounts::load(&dir).get("acct").unwrap().remembered_local,
        vec!["10.0.0.3:443"]
    );

    // the next request goes to it first
    let mut seen = Vec::new();
    let _ = routes.route(base, |target| {
        seen.push(target.clone());
        Ok::<_, Tried<()>>(())
    });
    assert_eq!(
        seen,
        vec![Target::Lan {
            address: address("10.0.0.3:443"),
            pins: Arc::clone(&pins)
        }]
    );

    // the server's answer on a path ends it: no other path is tried
    let mut tries = 0;
    let answered = routes.route(base, |_| {
        tries += 1;
        Err::<(), _>(Tried::Answered("refused"))
    });
    assert!(matches!(answered, Err(Tried::Answered("refused"))));
    assert_eq!(tries, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dns_sd_is_asked_only_when_no_listed_address_answers() {
    let dir = scratch("browse");
    let base = "https://erp.example.test";
    let accounts = accounts_with(&dir, base, &[hex(&[7; 32])], &["10.0.0.2:443"], &[]);
    let browsed = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&browsed);
    let asked = Arc::new(Mutex::new(Vec::new()));
    let routes = Routes::with_parts(
        Some(Arc::clone(&accounts)),
        Box::new(move |_| {
            counted.fetch_add(1, Ordering::Relaxed);
            vec![address("10.0.0.4:443")]
        }),
        probe_of(&["10.0.0.4:443"], &asked),
    );
    let answered = routes.route(base, |target| match target {
        Target::Internet => Err(Tried::<()>::Unreachable("no".to_string())),
        Target::Lan { address, .. } => Ok(*address),
    });
    assert_eq!(answered.unwrap(), address("10.0.0.4:443"));
    assert_eq!(browsed.load(Ordering::Relaxed), 1);
    assert_eq!(lock(&accounts).get("acct").unwrap().remembered_local[0], "10.0.0.4:443");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_account_with_no_pin_never_tries_a_local_address() {
    let dir = scratch("nopin");
    let base = "https://erp.example.test";
    let accounts = accounts_with(&dir, base, &[], &["10.0.0.2:443"], &["10.0.0.3:443"]);
    let routes = Routes::with_parts(
        Some(accounts),
        Box::new(|_| panic!("no browse without a pin")),
        Arc::new(|_, _| panic!("no probe without a pin")),
    );
    let mut seen = Vec::new();
    let answered = routes.route(base, |target| {
        seen.push(target.clone());
        Err::<(), _>(Tried::<()>::Unreachable("down".to_string()))
    });
    assert!(matches!(answered, Err(Tried::Unreachable(_))));
    assert_eq!(seen, vec![Target::Internet]);
    assert_eq!(routes.path(base), Path::Offline);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Requests every few tenths of the wait after a scan found nothing do not hold the wait open: the LAN coming back is
/// found once the wait from that scan is over.
#[test]
fn steady_requests_while_offline_do_not_keep_the_lan_from_being_scanned_again() {
    let dir = scratch("window");
    let base = "https://erp.example.test";
    let accounts = accounts_with(&dir, base, &[hex(&[7; 32])], &["10.0.0.2:443"], &[]);
    let up = Arc::new(AtomicBool::new(false));
    let probed = Arc::clone(&up);
    let scans = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&scans);
    let routes = Routes::with_parts(
        Some(accounts),
        Box::new(|_| Vec::new()),
        Arc::new(move |_, _| {
            counted.fetch_add(1, Ordering::Relaxed);
            probed.load(Ordering::Relaxed)
        }),
    )
    .retrying_after(Duration::from_millis(300));
    let send = || {
        routes.route(base, |target| match target {
            Target::Internet => Err(Tried::<()>::Unreachable("no".to_string())),
            Target::Lan { .. } => Ok(()),
        })
    };
    let start = Instant::now();
    assert!(send().is_err());
    assert_eq!(scans.load(Ordering::Relaxed), 1);
    let mut reached = None;
    while start.elapsed() < Duration::from_secs(4) {
        std::thread::sleep(Duration::from_millis(50));
        if start.elapsed() > Duration::from_millis(150) {
            up.store(true, Ordering::Relaxed);
        }
        if send().is_ok() {
            reached = Some(start.elapsed());
            break;
        }
        // within the wait no scan runs
        if start.elapsed() < Duration::from_millis(250) {
            assert_eq!(scans.load(Ordering::Relaxed), 1);
            assert_eq!(routes.path(base), Path::Offline);
        }
    }
    let reached = reached.expect("the LAN is found again once the wait from the failed scan is over");
    assert!(reached < Duration::from_secs(3), "{reached:?}");
    assert_eq!(routes.path(base), Path::Lan);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn requests_that_fail_together_share_one_scan() {
    let dir = scratch("single");
    let base = "https://erp.example.test";
    let accounts = accounts_with(&dir, base, &[hex(&[7; 32])], &["10.0.0.2:443", "10.0.0.3:443"], &[]);
    let browsed = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&browsed);
    let probes = Arc::new(AtomicUsize::new(0));
    let probed = Arc::clone(&probes);
    // the requests all fail at once, and the first one's scan holds its browse until all six have failed and had time
    // to come to the scan
    let together = Arc::new(std::sync::Barrier::new(6));
    let arrived = Arc::new(AtomicUsize::new(0));
    let all_in = Arc::clone(&arrived);
    let routes = Arc::new(Routes::with_parts(
        Some(accounts),
        Box::new(move |_| {
            counted.fetch_add(1, Ordering::Relaxed);
            let until = Instant::now() + Duration::from_secs(5);
            while all_in.load(Ordering::Relaxed) < 6 && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(200));
            Vec::new()
        }),
        Arc::new(move |_, _| {
            probed.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(200));
            false
        }),
    ));
    let threads: Vec<_> = (0..6)
        .map(|_| {
            let routes = Arc::clone(&routes);
            let together = Arc::clone(&together);
            let arrived = Arc::clone(&arrived);
            std::thread::spawn(move || {
                routes
                    .route(base, |_| {
                        together.wait();
                        arrived.fetch_add(1, Ordering::Relaxed);
                        Err::<(), _>(Tried::<()>::Unreachable("no".to_string()))
                    })
                    .is_err()
            })
        })
        .collect();
    for thread in threads {
        assert!(thread.join().unwrap());
    }
    assert_eq!(browsed.load(Ordering::Relaxed), 1, "one browse for all of them");
    assert_eq!(probes.load(Ordering::Relaxed), 2, "each address probed once");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn accounts_json_of_an_earlier_client_loads_with_no_lan_path_and_writes_none_back() {
    let dir = scratch("old");
    let old = r#"{"accounts":[{"id":"a","server":"https://erp.example.test","username":"ann","userId":"U1",
        "display":"Ann","serverName":"ERP","deviceMode":"personal"}],"current":"a"}"#;
    std::fs::write(dir.join("accounts.json"), old).unwrap();
    let accounts = Accounts::load(&dir);
    let account = accounts.current().unwrap();
    assert_eq!(account.username, "ann");
    assert!(account.pins.is_empty() && account.local_addresses.is_empty() && account.remembered_local.is_empty());
    accounts.save().unwrap();
    let written = std::fs::read_to_string(dir.join("accounts.json")).unwrap();
    assert!(!written.contains("\"pins\"") && !written.contains("ocal"), "{written}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pins_are_learned_over_the_public_name_kept_several_and_never_changed_over_a_local_address() {
    let dir = scratch("learn");
    let base = "https://erp.example.test";
    let accounts = accounts_with(&dir, base, &[], &[], &[]);
    let routes = Routes::with_discovery(Some(Arc::clone(&accounts)), Box::new(|_| Vec::new()));
    let (first, second) = (hex(&[1; 32]), hex(&[2; 32]));
    routes.learn(
        base,
        &serde_json::json!({"pin": first, "addresses": ["10.0.0.5:443"]}),
        false,
    );
    let kept = lock(&accounts).get("acct").unwrap().clone();
    assert_eq!(kept.pins, vec![first.clone()]);
    assert_eq!(kept.server_local, vec!["10.0.0.5:443"]);
    // a node behind the same name with a key of its own: both kept, the remembered addresses too
    lock(&accounts).put(Account {
        remembered_local: vec!["10.0.0.5:443".to_string()],
        ..kept
    });
    routes.learn(
        base,
        &serde_json::json!({"pin": second, "addresses": ["10.0.0.5:443"]}),
        false,
    );
    routes.learn(
        base,
        &serde_json::json!({"pin": first, "addresses": ["10.0.0.5:443"]}),
        false,
    );
    let kept = lock(&accounts).get("acct").unwrap().clone();
    assert_eq!(kept.pins, vec![first.clone(), second.clone()]);
    assert_eq!(kept.remembered_local, vec!["10.0.0.5:443"]);
    // a bound for a server that names one at a time
    for n in 10..60_u8 {
        routes.learn(base, &serde_json::json!({"pin": hex(&[n; 32])}), false);
    }
    assert_eq!(lock(&accounts).get("acct").unwrap().pins.len(), super::PINS);
    // over a local address: the addresses, never a pin
    routes.learn(
        base,
        &serde_json::json!({"pin": hex(&[3; 32]), "addresses": ["10.0.0.6:443"]}),
        true,
    );
    let kept = lock(&accounts).get("acct").unwrap().clone();
    assert!(!kept.pins.contains(&hex(&[3; 32])));
    assert_eq!(kept.server_local, vec!["10.0.0.6:443"]);
    // an answer with no `lan` at all changes nothing; the server's `lan: {}` over its name is the path turned off
    routes.learn(base, &serde_json::Value::Null, false);
    assert!(!lock(&accounts).get("acct").unwrap().pins.is_empty());
    routes.learn(base, &serde_json::json!({}), false);
    assert!(lock(&accounts).get("acct").unwrap().pins.is_empty());
    // and signed in again, the account keeps what it entered
    lock(&accounts).set_local_addresses("acct", &[" 10.1.0.1 ".to_string(), String::new()]);
    lock(&accounts).put(Account {
        id: "acct".to_string(),
        server: base.to_string(),
        username: "john.doe".to_string(),
        ..Default::default()
    });
    assert_eq!(lock(&accounts).get("acct").unwrap().local_addresses, vec!["10.1.0.1"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_pins_are_exactly_those_the_server_lists_and_each_ends_when_it_is_not_named_for_thirty_days() {
    let dir = scratch("listed");
    let base = "https://erp.example.test";
    let accounts = accounts_with(&dir, base, &[hex(&[9; 32])], &[], &[]);
    let routes = Routes::with_discovery(Some(Arc::clone(&accounts)), Box::new(|_| Vec::new()));
    let pins = || routes.conf(base).map(|conf| conf.pins).unwrap_or_default();
    let (one, two, three) = (hex(&[1; 32]), hex(&[2; 32]), hex(&[3; 32]));
    // two members, each with a key of its own: both, and not the one from before
    routes.learn(base, &serde_json::json!({"pin": one, "pins": [one, two, one]}), false);
    assert_eq!(pins(), vec![[1; 32], [2; 32]]);
    // the second member's key replaced
    routes.learn(base, &serde_json::json!({"pin": one, "pins": [one, three]}), false);
    assert_eq!(pins(), vec![[1; 32], [3; 32]]);
    // a list with nothing in it, an answer with no list and no pin, and a list over a local address change no pin
    routes.learn(base, &serde_json::json!({"pins": []}), false);
    routes.learn(base, &serde_json::json!({"addresses": ["10.0.0.5:443"]}), false);
    routes.learn(base, &serde_json::json!({"pin": two, "pins": [two]}), true);
    assert_eq!(pins(), vec![[1; 32], [3; 32]]);

    let day = 24 * 60 * 60;
    let date = |pin: &str, days: u64| {
        let mut accounts = lock(&accounts);
        for account in accounts.on_server(base) {
            account
                .pin_dates
                .insert(pin.to_string(), super::now_secs() - days * day);
        }
    };
    // near the end still good, past it not; named again it is good again
    date(&one, 29);
    date(&three, 31);
    assert_eq!(pins(), vec![[1; 32]]);
    date(&one, 31);
    assert!(routes.conf(base).is_none(), "the public name only");
    routes.learn(base, &serde_json::json!({"pin": one, "pins": [one, three]}), false);
    assert_eq!(pins(), vec![[1; 32], [3; 32]]);
    // a server that names its own pin alone: the others go on until their time
    date(&three, 31);
    routes.learn(base, &serde_json::json!({"pin": two}), false);
    assert_eq!(pins(), vec![[2; 32], [1; 32]]);
    // a date more than a day ahead is no date: this device's clock was wrong then, or is now
    for (ahead, good) in [(day / 2, vec![[2; 32], [1; 32]]), (2 * day, vec![[1; 32]])] {
        for account in lock(&accounts).on_server(base) {
            account.pin_dates.insert(two.clone(), super::now_secs() + ahead);
        }
        assert_eq!(pins(), good, "{ahead} s ahead");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_same_pins_in_another_order_are_not_written_again() {
    let (one, two) = (hex(&[1; 32]), hex(&[2; 32]));
    let mut account = Account::default();
    assert!(super::confirm(&mut account, &[one.clone(), two.clone()], 1_000_000));
    assert!(!super::confirm(&mut account, &[two.clone(), one.clone()], 1_000_001));
    assert!(super::confirm(&mut account, std::slice::from_ref(&two), 1_000_002));
    assert!(super::confirm(
        &mut account,
        &[two, one],
        1_000_003 + super::DATED_EVERY
    ));
}

/// How far the server's clock is ahead of this device's, from the `Date` of its answers: kept to a minute.
#[test]
fn the_servers_clock_is_kept_as_it_answers() {
    let dir = scratch("clock");
    let base = "https://erp.example.test";
    let accounts = accounts_with(&dir, base, &[], &[], &[]);
    let routes = Routes::with_discovery(Some(Arc::clone(&accounts)), Box::new(|_| Vec::new()));
    let kept = || lock(&accounts).get("acct").unwrap().clock_offset_ms;
    let date = "Sun, 06 Nov 1994 08:49:37 GMT";
    let then = 784_111_777_000;
    routes.answered_at(base, "yesterday", then);
    assert_eq!(kept(), None);
    routes.answered_at("https://other.example.test", date, then);
    assert_eq!(kept(), None);
    routes.answered_at(base, date, then - 7_200_000);
    assert_eq!(kept(), Some(7_200_000));
    routes.answered_at(base, date, then - 7_201_500);
    assert_eq!(kept(), Some(7_200_000), "seconds change nothing");
    assert_eq!(
        Accounts::load(&dir).get("acct").unwrap().clock_offset_ms,
        Some(7_200_000)
    );
    routes.answered_at(base, date, then);
    assert_eq!(kept(), Some(0), "the device's clock set right");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn addresses_heard_by_mesh_are_announced_for_a_pinned_account_and_scanned_at_once() {
    let dir = scratch("mesh");
    let base = "https://erp.example.test";
    let accounts = accounts_with(&dir, base, &[hex(&[1; 32])], &[], &["10.0.0.5:443"]);
    let asked = Arc::new(Mutex::new(Vec::new()));
    let routes = Routes::with_parts(
        Some(Arc::clone(&accounts)),
        Box::new(|_| Vec::new()),
        probe_of(&["10.0.0.9:443"], &asked),
    )
    .retrying_after(Duration::from_secs(3600));
    // the public name and the old address both fail: offline, and the next scan would wait an hour
    let unreachable = |_: &Target| -> Result<(), Tried<()>> { Err(Tried::Unreachable("no route".to_string())) };
    assert!(routes.route(base, unreachable).is_err());
    assert_eq!(routes.path(base), Path::Offline);
    // the server's radio says where it is now: kept, and the next request scans it at once
    assert!(routes.heard_by_mesh(base, &["10.0.0.9:443".to_string()]));
    assert_eq!(lock(&accounts).get("acct").unwrap().mesh_local, vec!["10.0.0.9:443"]);
    let reached = routes.route(base, |target: &Target| -> Result<(), Tried<()>> {
        match target {
            Target::Lan { address, .. } if *address == self::address("10.0.0.9:443") => Ok(()),
            _ => Err(Tried::Unreachable("no route".to_string())),
        }
    });
    assert!(reached.is_ok());
    assert_eq!(routes.path(base), Path::Lan);
    // an account with no pin takes nothing: it never leaves its public name
    let other = scratch("mesh-nopin");
    let unpinned = accounts_with(&other, base, &[], &[], &[]);
    let routes = Routes::with_discovery(Some(Arc::clone(&unpinned)), Box::new(|_| Vec::new()));
    assert!(!routes.heard_by_mesh(base, &["10.0.0.9:443".to_string()]));
    assert!(lock(&unpinned).get("acct").unwrap().mesh_local.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&other);
}

/// A TLS server on loopback presenting a certificate of `key`, answering each request `200 ok` and keeping its head.
fn lan_server(key: &rcgen::KeyPair) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
    let cert = rcgen::CertificateParams::new(Vec::<String>::new())
        .unwrap()
        .self_signed(key)
        .unwrap();
    let mut config =
        rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                PrivateKeyDer::Pkcs8(key.serialize_der().into()),
            )
            .unwrap();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let config = Arc::new(config);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let heads = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&heads);
    std::thread::spawn(move || {
        for tcp in listener.incoming() {
            let Ok(tcp) = tcp else { return };
            let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
            let mut tls = rustls::StreamOwned::new(rustls::ServerConnection::new(Arc::clone(&config)).unwrap(), tcp);
            let mut head = Vec::new();
            let mut byte = [0_u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                match tls.read(&mut byte) {
                    Ok(1) => head.push(byte[0]),
                    _ => break,
                }
            }
            if head.is_empty() {
                continue;
            }
            lock(&kept).push(String::from_utf8_lossy(&head).into_owned());
            let _ = tls.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            let _ = tls.flush();
        }
    });
    (address, heads)
}

/// A port nothing listens on.
fn closed_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn get(path: &str) -> Request {
    Request {
        method: "GET".to_string(),
        path: path.to_string(),
        ..Default::default()
    }
}

#[test]
fn a_local_address_presenting_another_key_is_refused_and_not_remembered_and_the_pinned_one_is_used() {
    let dir = scratch("pin");
    let key = rcgen::KeyPair::generate().unwrap();
    let pin: [u8; 32] = Sha256::digest(key.subject_public_key_info()).into();
    let (local, heads) = lan_server(&key);
    // the configured address does not answer
    let base = format!("https://127.0.0.1:{}", closed_port());

    let accounts = accounts_with(&dir, &base, &[hex(&[9; 32])], &[&local.to_string()], &[]);
    let proxy = Proxy::with_routes(Arc::new(Routes::with_discovery(
        Some(Arc::clone(&accounts)),
        Box::new(|_| Vec::new()),
    )))
    .unwrap();
    let refused = proxy.send(&base, Some("key"), "http://app", get("/qapps/clientConfig"));
    assert!(refused.is_err());
    assert!(lock(&heads).is_empty(), "nothing was sent to the other key");
    assert!(lock(&accounts).get("acct").unwrap().remembered_local.is_empty());
    assert_eq!(proxy.routes().path(&base), Path::Offline);

    // pinned to another node's key and this one's: taken
    let dir2 = scratch("pin-right");
    let accounts = accounts_with(&dir2, &base, &[hex(&[9; 32]), hex(&pin)], &[&local.to_string()], &[]);
    let proxy = Proxy::with_routes(Arc::new(Routes::with_discovery(
        Some(Arc::clone(&accounts)),
        Box::new(|_| Vec::new()),
    )))
    .unwrap();
    let answered = proxy
        .send(&base, Some("key"), "http://app", get("/qapps/clientConfig?x=1"))
        .unwrap();
    assert!(answered.lan);
    assert_eq!(answered.status, 200);
    assert_eq!(answered.body().unwrap(), b"ok");
    let head = lock(&heads)[0].to_ascii_lowercase();
    assert!(head.starts_with("get /qapps/clientconfig?x=1 http/1.1"), "{head}");
    let configured = base.trim_start_matches("https://");
    assert!(
        head.contains(&format!("host: {configured}\r\n")),
        "the configured name: {head}"
    );
    assert!(head.contains("login_key: key\r\n"), "{head}");
    assert_eq!(proxy.routes().path(&base), Path::Lan);
    assert_eq!(
        lock(&accounts).get("acct").unwrap().remembered_local,
        vec![local.to_string()]
    );
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

/// DNS-SD on this host's multicast: a responder for one key and a browse that finds it, and not another key. Multicast
/// on CI hosts and containers is often filtered, so it is not in the default run; by hand:
/// `cargo test -p moqui-client --lib lan::tests::discovery -- --ignored`.
#[test]
#[ignore = "multicast: needs multicast DNS on this host's interfaces, which CI hosts and containers often filter"]
fn discovery_finds_the_server_by_its_fingerprint() {
    let pin = [0x5a_u8; 32];
    let daemon = mdns_sd::ServiceDaemon::new().unwrap();
    let properties = moqui_lib::lan::txt("Test", &pin);
    let info = mdns_sd::ServiceInfo::new(
        moqui_lib::lan::SERVICE_TYPE,
        "MR Moqui test",
        "moqui-test.local.",
        "",
        18443,
        properties.as_slice(),
    )
    .unwrap()
    .enable_addr_auto();
    daemon.register(info).unwrap();
    let found = super::discover(&[pin], Duration::from_secs(3));
    assert!(found.iter().all(|address| address.port() == 18443));
    assert!(!found.is_empty(), "found by its fingerprint");
    assert!(
        super::discover(&[[1; 32]], Duration::from_millis(1500)).is_empty(),
        "not another key"
    );
    let _ = daemon.shutdown();
}

/// The host's multicast hold (Android's `WifiManager.MulticastLock`) is taken for a browse and given back when it ends,
/// whether or not DNS-SD finds anything; it is the process's only one, set once. Counted for this thread, where the
/// browse runs, so another test's browse does not count.
#[test]
fn a_browse_holds_multicast_open_until_it_ends() {
    static TAKEN: Mutex<Vec<std::thread::ThreadId>> = Mutex::new(Vec::new());
    static HELD: Mutex<Vec<std::thread::ThreadId>> = Mutex::new(Vec::new());
    struct Hold(std::thread::ThreadId);
    impl Drop for Hold {
        fn drop(&mut self) {
            let mut held = lock(&HELD);
            if let Some(at) = held.iter().position(|id| *id == self.0) {
                held.remove(at);
            }
        }
    }
    assert!(super::set_multicast_hold(Box::new(|| {
        let me = std::thread::current().id();
        lock(&TAKEN).push(me);
        lock(&HELD).push(me);
        Some(Box::new(Hold(me)))
    })));
    assert!(!super::set_multicast_hold(Box::new(|| None)), "set once");
    let _ = super::discover(&[[1; 32]], Duration::from_millis(50));
    let me = std::thread::current().id();
    assert_eq!(lock(&TAKEN).iter().filter(|id| **id == me).count(), 1);
    assert!(!lock(&HELD).contains(&me), "given back");
}

/// A scan that panics (here in its discovery) still lets its waiters and the next failing request go on.
#[test]
fn a_scan_that_panics_does_not_hold_up_the_requests_after_it() {
    let dir = scratch("panic");
    let base = "https://erp.example.test";
    let accounts = accounts_with(&dir, base, &[hex(&[7; 32])], &["10.0.0.2:443"], &[]);
    let first = Arc::new(AtomicBool::new(true));
    let routes = Arc::new(Routes::with_parts(
        Some(accounts),
        Box::new(move |_| {
            assert!(!first.swap(false, Ordering::Relaxed), "the first browse fails");
            Vec::new()
        }),
        Arc::new(|_, _| false),
    ));
    let send = |routes: &Routes| routes.route(base, |_| Err::<(), _>(Tried::<()>::Unreachable("no".to_string())));
    let panicking = Arc::clone(&routes);
    assert!(
        std::thread::spawn(move || send(&panicking)).join().is_err(),
        "the first scan panicked"
    );
    let started = Instant::now();
    assert!(send(&routes).is_err());
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A host on the LAN that answers a probe a byte at a time, each well within one read's time, is given up on when the
/// whole handshake's time is up.
#[test]
fn a_host_that_answers_a_byte_at_a_time_is_given_up_on_at_the_handshakes_limit() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let Ok((mut tcp, _)) = listener.accept() else { return };
        // the head of a handshake record of 16 KiB, then its body a byte every 200 ms
        if tcp.write_all(&[0x16, 0x03, 0x03, 0x40, 0x00]).is_err() {
            return;
        }
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(200));
            if tcp.write_all(&[0]).is_err() {
                return;
            }
        }
    });
    let config = moqui_lib::lan::client_config(&[[1; 32]]).unwrap();
    let name = rustls::pki_types::ServerName::IpAddress(address.ip().into());
    let started = Instant::now();
    assert!(!super::handshake(address, config, name, Duration::from_millis(800)));
    let took = started.elapsed();
    assert!(
        took >= Duration::from_millis(700) && took < Duration::from_secs(2),
        "{took:?}"
    );
}
