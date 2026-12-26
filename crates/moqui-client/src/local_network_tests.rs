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

use std::sync::Arc;

use super::*;

/// A host that answers `allowed` and keeps what it was asked for.
fn asking(allowed: bool) -> (LocalNetwork, Arc<Mutex<Vec<Need>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&asked);
    let network = LocalNetwork::new(Box::new(move |need| {
        lock(&kept).push(need);
        allowed
    }));
    (network, asked)
}

#[test]
fn a_host_is_on_the_local_network_by_its_address_or_its_kind_of_name() {
    for server in [
        "https://192.168.1.5:8443",
        "https://10.0.0.2",
        "https://172.16.4.4",
        "https://169.254.1.1",
        "https://100.64.0.9",
        "https://[fd00::5]:8443",
        "https://[fe80::1]",
        "https://moqui.local",
        "https://ERP.lan/moqui",
        "https://office",
        "192.168.1.50",
    ] {
        assert!(local_name(&host_of(server)), "{server}");
    }
    for server in [
        "https://erp.example.com",
        "https://127.0.0.1:8080",
        "https://localhost:8443",
        "https://[::1]:8443",
        "https://8.8.8.8",
        "https://100.128.0.1",
        "https://[2001:db8::1]",
    ] {
        assert!(!local_name(&host_of(server)), "{server}");
    }
}

/// The person is asked at a sign-in to a server on the local network, before anything is sent, and told what to do when
/// they do not allow it; a server elsewhere asks nothing.
#[test]
fn a_sign_in_to_a_local_server_asks_first_and_one_elsewhere_never() {
    let (network, asked) = asking(false);
    let refused = network.person_connects("https://192.168.1.5:8443").unwrap_err();
    assert_eq!(refused.to_string(), NOT_ALLOWED);
    assert_eq!(lock(&asked).clone(), [Need::Person]);
    let (network, asked) = asking(true);
    assert!(network.person_connects("https://192.168.1.5:8443").is_ok());
    assert!(network.person_connects("https://127.0.0.1:8443").is_ok());
    network.request_to("https://erp.example.test");
    assert_eq!(lock(&asked).clone(), [Need::Person]);
    network.request_to("https://moqui.local");
    assert_eq!(lock(&asked).clone(), [Need::Person, Need::Server]);
}

/// The crate asks at each place that reaches for the local network: the sign-ins, a request on an account's path and the
/// search. The process has one asker, so what this thread's calls ask is counted alone.
#[test]
fn the_sign_ins_the_requests_and_the_search_ask() {
    static ASKED: Mutex<Vec<(std::thread::ThreadId, Need)>> = Mutex::new(Vec::new());
    assert!(set_ask(Box::new(|need| {
        lock(&ASKED).push((std::thread::current().id(), need));
        // the search goes on in the other tests of this process; a person's need is refused, so nothing connects here
        need != Need::Person
    })));
    assert!(!set_ask(Box::new(|_| true)), "set once");
    let me = std::thread::current().id();
    let taken = || -> Vec<Need> {
        let mut asked = lock(&ASKED);
        let mine = asked
            .iter()
            .filter(|(id, _)| *id == me)
            .map(|(_, need)| *need)
            .collect();
        asked.retain(|(id, _)| *id != me);
        mine
    };
    // a link-local address with no interface named: it counts, and a connection to it fails at once, not after a wait
    let base = "https://[fe80::1]:9";
    let refused = crate::login::sign_in(base, "john.doe", "moqui", "", "Phone").unwrap_err();
    assert_eq!(refused.to_string(), NOT_ALLOWED);
    assert_eq!(taken(), [Need::Person]);
    assert_eq!(crate::sso::providers(base).unwrap_err().to_string(), NOT_ALLOWED);
    assert_eq!(taken(), [Need::Person]);
    let routes = crate::lan::Routes::new(None);
    let _ = routes.route(base, |_| Ok::<_, crate::lan::Tried<String>>(()));
    assert_eq!(taken(), [Need::Server]);
    assert!(may_search());
    assert_eq!(taken(), [Need::Search]);
}
