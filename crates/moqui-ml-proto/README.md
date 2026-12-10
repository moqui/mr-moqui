# moqui-ml-proto

The protocol between the server and a helper process that hosts the built-in machine learning engine
([ML-Helper](../../plans/archive/ML-Helper.md) §2.1, H-3): one engine per helper, many sessions over its standard input
and output. No candle: the server links it without the engine, the helper
([moqui-ml-helper](../moqui-ml-helper/README.md)) with it, and [moqui-ml](../moqui-ml/README.md)'s `wire` module
converts the engine's own types to and from these. The protocol's page is
[Ml-Helper](../../docs/interfaces/Ml-Helper.md).

- `src/frame.rs`: frames of an 8-byte prefix (the header's and the payload's lengths, little-endian u32), a JSON header
  of at most 16 MiB and a raw payload of at most 64 MiB; read and written over `std::io::Read` and `Write`, or fed as
  bytes arrive (`FrameDecoder`). A frame over a limit is refused before it is written or read; a stream that ends
  inside a frame is an error.
- `src/types.rs`: mirrors of `moqui_ml::session`'s requests, responses, chunks and errors (said as the engine says
  them), and of the engine's settings (its defaults), model spec (made from a catalog entry) and open bounds; the mode,
  need, file loads, device names and memory are [moqui-ml-meta](../moqui-ml-meta/README.md)'s. Numbers cross finite: a
  NaN as 0, an infinity as the largest finite number of its sign (JSON has neither). A helper's engine and devices are
  open names: one this side does not know reads and is kept as it came. `session_engine` is the rule of which engine a
  session runs on (`ml@engine` `auto`: its device's; plans/archive/ML-Helper.md H7), which both sides apply.
- `src/message.rs`: the envelope (a call id, a session id, a body), the bodies (the hello and its answer, configure with
  the directories the helper may reach, open, call, chunk, done, failed, cancel, close, fit, unload, status, log, error,
  shutdown), and the version agreement. The server reads the hello's `protocol` first (`read_hello`; its place is the
  same in every version) and refuses a helper of another version for that, however the rest of its hello has changed.
  Samples (PCM in, speech frames and embeddings out) cross as the payload, little-endian f32 or i16; past 64 MiB as a
  new file (never through a link) in a directory under the runtime that the receiver reads, held to that directory, and
  removes whether it reads the message or refuses it; the sender removes one whose frame it did not get written.

## Test

```sh
cargo test -p moqui-ml-proto
cargo test -p moqui-ml --lib wire   # the conversions, round trips against the engine's own types
```
