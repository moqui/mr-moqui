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

//! The streams a session holds: a header is for one pass, whatever is asked, and a stream that ended is gone.

use serde_json::{json, Value};

use super::super::Session;
use super::{MAX_OPEN, NO_STREAM};
use crate::rng::TestRng;
use crate::stream::MIN_CHUNK_SIZE;
use crate::text::{hex, unhex};

const CHUNK: usize = MIN_CHUNK_SIZE as usize;

/// A session with the vault key of `v`, version 1, and the wrapped key of an item in it.
struct Bed {
    session: Session,
    rng: TestRng,
    item: Value,
}

impl Bed {
    fn new(name: &str) -> Self {
        let mut bed = Bed {
            session: Session::default(),
            rng: TestRng::new(name),
            item: json!({ "vault_id": "v", "key_version": 1, "item_id": "i" }),
        };
        bed.ok("vault_key_new", json!({ "vault_id": "v", "key_version": 1 }));
        let mut seal = bed.item.clone();
        seal["revision"] = json!(1);
        seal["body"] = json!("{}");
        bed.item["wrapped_item_key"] = bed.ok("item_seal", seal)["wrapped_item_key"].take();
        bed
    }

    fn call(&mut self, op: &str, mut args: Value) -> Result<Value, String> {
        args["op"] = json!(op);
        let mut answer: Value = serde_json::from_str(&self.session.call(&args.to_string(), &mut self.rng)).unwrap();
        if answer["ok"] == json!(true) {
            return Ok(answer["result"].take());
        }
        Err(answer["error"].as_str().unwrap().to_string())
    }

    fn ok(&mut self, op: &str, args: Value) -> Value {
        self.call(op, args).unwrap_or_else(|error| panic!("{op}: {error}"))
    }

    /// `op` for the item's key, with `more` and the stream's name.
    fn for_item(&mut self, op: &str, more: Value) -> Result<Value, String> {
        let mut args = self.item.clone();
        args["aad"] = json!(hex(b"file 7, version 2"));
        args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.call(op, args)
    }

    /// A stream begun to be sealed: its id and its header.
    fn seal(&mut self, more: Value) -> (Value, String) {
        let mut more = more;
        more["chunk_size"] = json!(CHUNK);
        let started = self.for_item("stream_encrypt_start", more).unwrap();
        (
            started["stream"].clone(),
            started["header"].as_str().unwrap().to_string(),
        )
    }

    fn sealed(&mut self, step: &str, stream: &Value, plaintext: &[u8]) -> Result<String, String> {
        let args = json!({ "stream": stream, "plaintext": hex(plaintext) });
        let answer = self.call(&format!("stream_encrypt_{step}"), args)?;
        Ok(answer["ciphertext"].as_str().unwrap().to_string())
    }

    fn opened(&mut self, step: &str, stream: &Value, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
        let args = json!({ "stream": stream, "ciphertext": hex(ciphertext) });
        let answer = self.call(&format!("stream_decrypt_{step}"), args)?;
        Ok(unhex(answer["plaintext"].as_str().unwrap()).unwrap())
    }

    fn opening(&mut self, header: &str) -> Value {
        self.for_item("stream_decrypt_start", json!({ "header": header }))
            .unwrap()["stream"]
            .clone()
    }
}

fn is_gone<T: std::fmt::Debug>(answer: &Result<T, String>) -> bool {
    matches!(answer, Err(error) if error.contains(NO_STREAM))
}

fn pattern(len: usize, first: u8) -> Vec<u8> {
    (0..len).map(|at| (at % 251) as u8 ^ first).collect()
}

#[test]
fn streams_of_one_key_side_by_side_each_have_a_header_and_open_in_their_order() {
    let mut bed = Bed::new("streams-side-by-side");
    let texts = [pattern(3 * CHUNK + 5, 1), pattern(2 * CHUNK, 2)];
    let streams = [
        bed.seal(json!({})),
        bed.seal(json!({ "total_plaintext_len": 2 * CHUNK })),
    ];
    assert_ne!(streams[0].1, streams[1].1);
    let mut bodies = [String::new(), String::new()];
    // in pieces that are no chunks, turn by turn
    for at in (0..texts[0].len()).step_by(3000) {
        for one in 0..2 {
            let piece = texts[one]
                .get(at..)
                .map_or(&[][..], |rest| &rest[..rest.len().min(3000)]);
            bodies[one] += &bed.sealed("update", &streams[one].0, piece).unwrap();
        }
    }
    for one in 0..2 {
        bodies[one] += &bed.sealed("finish", &streams[one].0, &[]).unwrap();
        assert!(is_gone(&bed.sealed("update", &streams[one].0, b"more")));
        assert!(is_gone(&bed.sealed("finish", &streams[one].0, &[])));
    }
    let opening = [bed.opening(&streams[0].1), bed.opening(&streams[1].1)];
    for one in [1, 0] {
        let body = unhex(&bodies[one]).unwrap();
        let (first, rest) = body.split_at(CHUNK + 100);
        let mut text = bed.opened("update", &opening[one], first).unwrap();
        assert_eq!(
            text,
            texts[one][..CHUNK],
            "a chunk is given once it is whole and another follows"
        );
        text.extend(bed.opened("finish", &opening[one], rest).unwrap());
        assert_eq!(text, texts[one]);
        assert!(is_gone(&bed.opened("update", &opening[one], rest)));
    }
}

#[test]
fn a_call_that_fails_ends_its_stream() {
    let mut bed = Bed::new("streams-fail");
    let total = json!({ "total_plaintext_len": 10 });
    let (longer, _) = bed.seal(total.clone());
    assert!(!is_gone(&bed.sealed("update", &longer, &[1; 11])));
    assert!(is_gone(&bed.sealed("update", &longer, &[1; 10])));
    let (shorter, _) = bed.seal(total);
    assert!(!is_gone(&bed.sealed("finish", &shorter, &[1; 9])));
    assert!(is_gone(&bed.sealed("finish", &shorter, &[1; 10])));
    let (unread, _) = bed.seal(json!({}));
    assert!(bed
        .call(
            "stream_encrypt_update",
            json!({ "stream": unread, "plaintext": "no hex" })
        )
        .is_err());
    assert!(is_gone(&bed.sealed("update", &unread, &[1])));
    let (turned, _) = bed.seal(json!({}));
    assert!(bed.opened("update", &turned, &[1]).unwrap_err().contains("not to open"));
    let (dropped, _) = bed.seal(json!({}));
    assert_eq!(
        bed.ok("stream_drop", json!({ "stream": dropped }))["dropped"],
        json!(true)
    );
    assert!(is_gone(&bed.sealed("finish", &dropped, &[1])));
    // a header is not taken to seal with
    let (_, header) = bed.seal(json!({}));
    let again = bed
        .for_item("stream_encrypt_start", json!({ "header": header }))
        .unwrap();
    assert_ne!(again["header"], json!(header));
}

#[test]
fn a_stream_cut_short_out_of_order_or_named_otherwise_is_refused() {
    let mut bed = Bed::new("streams-order");
    let text = pattern(2 * CHUNK + 9, 3);
    let (stream, header) = bed.seal(json!({}));
    let body = unhex(&bed.sealed("finish", &stream, &text).unwrap()).unwrap();
    let whole = CHUNK + 16;
    let swapped = [&body[whole..2 * whole], &body[..whole], &body[2 * whole..]].concat();
    let longer = [&body[..], &body[2 * whole..]].concat();
    for (wrong, why) in [
        (&body[..2 * whole], "cut"),
        (&swapped[..], "swapped"),
        (&longer[..], "longer"),
    ] {
        let opening = bed.opening(&header);
        assert!(bed.opened("finish", &opening, wrong).is_err(), "{why}");
        assert!(is_gone(&bed.opened("finish", &opening, &body)), "{why}");
    }
    let other = json!({ "header": header, "aad": hex(b"file 7, version 1") });
    let other = bed.for_item("stream_decrypt_start", other).unwrap()["stream"].clone();
    assert!(bed.opened("finish", &other, &body).is_err());

    // a range is read alone, whether it ends the stream told by who has its length
    let range = json!({ "header": header, "offset": 2 * CHUNK - 2, "len": 11 });
    let named = bed.ok("stream_range", range.clone());
    let at = |name: &str| usize::try_from(named[name].as_u64().unwrap()).unwrap() - 40;
    let mut read = range;
    let end = at("byte_offset_end").min(body.len());
    read["ciphertext"] = json!(hex(&body[at("byte_offset_start")..end]));
    assert!(bed.for_item("stream_decrypt_range", read.clone()).is_err());
    read["is_final"] = json!(true);
    let answer = bed.for_item("stream_decrypt_range", read).unwrap();
    assert_eq!(answer["plaintext"], json!(hex(&text[2 * CHUNK - 2..])));
}

#[test]
fn a_blob_is_sealed_whole_under_a_key_of_its_own_and_tells_its_length() {
    let mut bed = Bed::new("streams-whole");
    let key = json!("07".repeat(32));
    let text = json!(hex(&pattern(CHUNK + 42, 5)));
    let seal = json!({ "key": key, "plaintext": text, "chunk_size": CHUNK });
    let sealed = bed.ok("stream_encrypt", seal);
    let parsed = bed.ok("stream_header_parse", json!({ "header": sealed["header"] }));
    assert_eq!(parsed["chunk_count"], json!(2));
    assert_eq!(parsed["total_plaintext_len"], json!(CHUNK + 42));
    let range = bed.ok(
        "stream_range",
        json!({ "header": sealed["header"], "offset": CHUNK, "len": 42 }),
    );
    assert_eq!(range["is_final"], json!(true));
    let open = json!({ "key": key, "ciphertext": sealed["ciphertext"] });
    assert_eq!(bed.ok("stream_decrypt", open)["plaintext"], text);
}

#[test]
fn a_lock_and_a_forgotten_vault_key_end_the_streams_they_opened() {
    let mut bed = Bed::new("streams-lock");
    let own_key = json!({ "key": "07".repeat(32) });
    let (of_vault, _) = bed.seal(json!({}));
    let own = bed.ok("stream_encrypt_start", own_key)["stream"].clone();
    bed.ok("vault_key_forget", json!({ "vault_id": "v", "key_version": 1 }));
    assert!(is_gone(&bed.sealed("update", &of_vault, &[1])));
    bed.sealed("update", &own, &[1]).unwrap();
    bed.ok("lock", json!({}));
    assert!(is_gone(&bed.sealed("update", &own, &[1])));
}

#[test]
fn a_stream_left_half_way_gives_way_to_new_ones() {
    let mut bed = Bed::new("streams-left");
    let (left, _) = bed.seal(json!({}));
    let (used, _) = bed.seal(json!({}));
    for _ in 2..MAX_OPEN {
        bed.seal(json!({}));
    }
    bed.sealed("update", &left, &[1]).unwrap();
    bed.sealed("update", &used, &[1]).unwrap();
    bed.sealed("update", &left, &[1]).unwrap();
    for _ in 2..MAX_OPEN {
        bed.seal(json!({}));
    }
    bed.sealed("update", &used, &[1]).unwrap();
    bed.seal(json!({}));
    assert!(is_gone(&bed.sealed("update", &left, &[1])));
    bed.sealed("finish", &used, &[1]).unwrap();
}
