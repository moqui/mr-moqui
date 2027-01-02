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

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use super::{frame_script, own_referer, page_address, Act, Answer, Gate, NO_HOLDS};

fn yes(_page: u64) -> Answer {
    Answer::Yes
}

fn never(_page: u64) -> Answer {
    panic!("asked")
}

#[test]
fn a_tap_allows_one_download_and_the_next_is_asked_about() {
    let gate = Gate::default();
    let now = Instant::now();
    gate.tapped(now);
    // a page's loop in the one tap
    let first = gate.began(now + Duration::from_secs(1));
    let second = gate.began(now + Duration::from_secs(1));
    assert!(gate.allows(Act::Download, first, "a", never));
    assert!(
        gate.allows(Act::Download, second, "a", |_| Answer::Yes),
        "asked, and yes"
    );
    assert!(!gate.allows(Act::Download, gate.began(now), "a", |_| Answer::No));

    // two taps, the first's server the slower to answer
    gate.tapped(now);
    let slow = gate.began(now);
    gate.tapped(now);
    assert!(gate.allows(Act::Download, gate.began(now), "a", never));
    assert!(gate.allows(Act::Download, slow, "a", never));

    // a file that the page fetched first, and one long after
    gate.tapped(now);
    assert!(gate.began(now + Duration::from_secs(9)).tap.is_some());
    assert!(gate.began(now + Duration::from_secs(11)).tap.is_none());
}

#[test]
fn a_no_holds_until_the_page_is_loaded_again() {
    let gate = Gate::default();
    let now = Instant::now();
    assert!(!gate.allows(Act::Download, gate.began(now), "a", |_| Answer::No));
    // asked, it would be saved: a panic in the question is a refusal, so `never` tells nothing here
    assert!(
        !gate.allows(Act::Download, gate.began(now), "a", yes),
        "not asked again"
    );
    // a tap still allows its own
    gate.tapped(now);
    assert!(gate.allows(Act::Download, gate.began(now), "a", never));
    let before = gate.began(now + Duration::from_secs(60));
    gate.page_gone();
    assert!(!gate.allows(Act::Download, before, "a", yes), "of the page before");
    assert!(
        gate.allows(Act::Download, gate.began(now + Duration::from_secs(60)), "a", |_| {
            Answer::Yes
        })
    );
    // the app not in front: this one is refused, and the page may ask later
    let later = now + Duration::from_secs(60);
    assert!(!gate.allows(Act::Download, gate.began(later), "a", |_| Answer::NotAsked));
    assert!(gate.allows(Act::Download, gate.began(later), "a", |_| Answer::Yes));
}

#[test]
fn one_question_is_open_at_a_time() {
    let gate = Arc::new(Gate::default());
    let asked = Arc::new(AtomicUsize::new(0));
    let (opened, open) = mpsc::channel();
    let (answer, answered) = mpsc::channel();
    let first = {
        let (gate, asked) = (Arc::clone(&gate), Arc::clone(&asked));
        std::thread::spawn(move || {
            gate.allows(Act::Download, gate.began(Instant::now()), "a", |_| {
                asked.fetch_add(1, Ordering::SeqCst);
                opened.send(()).unwrap();
                answered.recv().unwrap()
            })
        })
    };
    open.recv().unwrap();
    let rest: Vec<_> = (0..8)
        .map(|_| {
            let (gate, asked) = (Arc::clone(&gate), Arc::clone(&asked));
            let began = gate.began(Instant::now());
            std::thread::spawn(move || {
                gate.allows(Act::Download, began, "a", |_| {
                    asked.fetch_add(1, Ordering::SeqCst);
                    Answer::Yes
                })
            })
        })
        .collect();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(asked.load(Ordering::SeqCst), 1, "the rest wait");
    answer.send(Answer::No).unwrap();
    assert!(!first.join().unwrap());
    for one in rest {
        assert!(!one.join().unwrap());
    }
    assert_eq!(asked.load(Ordering::SeqCst), 1, "the no was theirs too");
}

#[test]
fn an_answer_for_a_page_that_went_is_a_no() {
    let gate = Gate::default();
    let began = gate.began(Instant::now());
    assert!(!gate.allows(Act::Download, began, "a", |page| {
        assert_eq!(gate.page_gone(), page + 1);
        Answer::Yes
    }));
}

/// A page that loads itself again after a no, or under the question, is not asked about again until the person taps.
#[test]
fn a_no_holds_for_the_pages_that_load_with_no_tap() {
    let gate = Gate::default();
    let now = Instant::now();
    let later = now + Duration::from_secs(60);
    assert!(!gate.allows(Act::Download, gate.began(now), "a", |_| Answer::No));
    for _ in 0..3 {
        gate.page_gone();
        assert!(!gate.allows(Act::Download, gate.began(later), "a", yes));
    }
    assert!(
        gate.allows(Act::Download, gate.began(later), "b", yes),
        "another server's page is asked about"
    );
    // the person uses the page: its download, and a question for one with no tap
    gate.tapped(now);
    assert!(gate.allows(Act::Download, gate.began(now), "a", never));
    assert!(gate.allows(Act::Download, gate.began(later), "a", yes));

    // the page goes under its question
    assert!(!gate.allows(Act::Download, gate.began(later), "a", |_| {
        gate.page_gone();
        Answer::No
    }));
    assert!(!gate.allows(Act::Download, gate.began(later), "a", yes));
    // a tap, then another page
    gate.tapped(now);
    assert!(gate.allows(Act::Download, gate.began(later), "a", yes));
}

/// With no tap told, a no holds for its time, also over the pages that load meanwhile, and the person is then asked anew.
#[test]
fn a_no_lapses_and_is_for_what_was_asked() {
    let gate = Gate::default();
    let start = Instant::now();
    let ask = |act: Act, after: Duration, answer: Answer| {
        let now = start + after;
        gate.allows_at(|| now, act, gate.began(now), "a", |_| answer)
    };
    let soon = NO_HOLDS.saturating_sub(Duration::from_secs(1));
    assert!(!ask(Act::Link, Duration::ZERO, Answer::No));
    assert!(
        ask(Act::Download, Duration::ZERO, Answer::Yes),
        "a no to a link is none to a file"
    );
    assert!(!ask(Act::Download, soon, Answer::No));
    gate.page_gone();
    assert!(!ask(Act::Link, soon, Answer::Yes));
    assert!(ask(Act::Link, NO_HOLDS, Answer::Yes));
    assert!(!ask(Act::Download, NO_HOLDS, Answer::Yes), "its no came later");
    assert!(ask(Act::Download, soon + NO_HOLDS, Answer::Yes));
}

/// A tap that may have been in another origin's frame allows nothing, nor a server's page that it goes to first.
#[test]
fn a_download_whose_tap_is_not_the_pages_own_is_asked_about() {
    let gate = Gate::default();
    let now = Instant::now();
    gate.tapped(now);
    assert!(
        !gate.allows(Act::Download, gate.not_the_pages(gate.began(now)), "a", |_| {
            Answer::NotAsked
        })
    );
    gate.page_gone();
    assert!(!gate.allows(Act::Download, gate.began(now), "a", |_| Answer::NotAsked));
    gate.tapped(now);
    assert!(
        gate.allows(Act::Download, gate.began(now), "a", never),
        "the next tap is the page's"
    );
}

#[test]
fn a_frame_is_the_pages_own_by_its_referer() {
    let origin = "http://moqui-app.localhost";
    assert!(own_referer(Some("http://moqui-app.localhost/apps/x?y=1"), origin));
    for other in [
        None,
        Some(""),
        Some("null"),
        Some("https://evil.example/http://moqui-app.localhost/"),
        Some("http://moqui-app.localhost.evil.example/"),
        Some("http://moqui-shell.localhost/"),
    ] {
        assert!(!own_referer(other, origin), "{other:?}");
    }
    assert!(frame_script("http://moqui-app.localhost/a?b=\"</x").contains(r#""http://moqui-app.localhost/a?b=\"</x""#));
}

/// A frame's `src` is compared with the address, so it has to be the page's spelling, not the scheme's.
#[test]
fn the_address_a_frame_is_known_by_is_the_pages() {
    let uri = "moqui-app://localhost/apps/x.csv?a=1".parse().unwrap();
    assert_eq!(
        page_address("http://moqui-app.localhost", &uri),
        "http://moqui-app.localhost/apps/x.csv?a=1"
    );
}
