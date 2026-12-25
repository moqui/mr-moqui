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

//! What the server keeps of a call's chunks while its caller takes none.

use moqui_ml_proto::types::{Chunk, EngineConfig};

use super::*;

fn wire() -> Arc<Wire> {
    Wire::new("none", Configure::of(EngineConfig::default()), Duration::from_secs(1))
}

/// A call waiting for its answers, as [`Wire::request`] leaves it.
fn waiting(wire: &Wire, call: u64) -> Answers {
    let (reply, replies) = mpsc::channel();
    let waiting = Arc::new(Waiting::default());
    let pending = Pending {
        reply,
        waiting: Arc::clone(&waiting),
    };
    lock(&wire.state).pending.insert(call, pending);
    Answers { replies, waiting }
}

fn token(call: u64) -> Envelope {
    let token = serde_json::json!("a");
    Envelope::of_call(call, Body::Chunk(Chunk::Token { token }))
}

fn next(answers: &Answers) -> Reply {
    answers.recv_timeout(Duration::ZERO).expect("a reply waits")
}

#[test]
fn a_helper_that_runs_ahead_of_a_caller_fails_the_call() {
    let wire = wire();
    lock(&wire.state).paced = true;
    let (slow, other) = (waiting(&wire, 1), waiting(&wire, 2));
    for _ in 0..CHUNKS_KEPT {
        wire.route(token(1));
    }
    // one taken makes room for one
    assert!(matches!(next(&slow), Reply::Message(_)));
    wire.route(token(1));
    assert!(lock(&wire.state).pending.contains_key(&1));
    wire.route(token(1));
    assert!(!lock(&wire.state).pending.contains_key(&1), "the call is given up");
    for _ in 0..CHUNKS_KEPT {
        assert!(matches!(next(&slow), Reply::Message(_)));
    }
    assert!(matches!(next(&slow), Reply::Lost(_)));
    // another call goes on
    wire.route(token(2));
    assert!(matches!(next(&other), Reply::Message(_)));
}

#[test]
fn the_bytes_that_wait_are_bounded_too() {
    let wire = wire();
    let answers = waiting(&wire, 1);
    let picture = |bytes: u64| {
        let pixels = vec![0; bytes as usize];
        let (frames, width, height) = (1, 1, 1);
        Envelope::of_call(
            1,
            Body::Chunk(Chunk::Pictures {
                frames,
                width,
                height,
                pixels,
            }),
        )
    };
    // one alone passes at any size, and the next past the bound does not
    wire.route(picture(CHUNK_BYTES_KEPT));
    wire.route(picture(1));
    assert!(matches!(next(&answers), Reply::Message(_)));
    assert!(matches!(next(&answers), Reply::Lost(_)));
}
