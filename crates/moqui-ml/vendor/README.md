# Vendored crates of moqui-ml

## tinyasr

TinyASR's runtime, speech to text with no dependencies, which `src/speech/recognizer.rs` calls. `tinyasr/src` and
`tinyasr/LICENSE` are the files of <https://github.com/dkaraush/tinyasr> at the commit `tinyasr/Cargo.toml` names,
unchanged; the manifest is ours (no static library, no release profile).

It is copied because neither way to depend on it works yet:

- The release on crates.io (0.1.0) is from before the project moved from GPL-3.0 to Apache-2.0
  (its commit `ded454fb8`, 2026-12-29).
- Its git repository holds the models of every language, 1.3 GB, which cargo would clone on each machine.

Go back to crates.io once a release from after the change is out. To take a newer commit, copy its `src` and `LICENSE`
over these, change the commit in `Cargo.toml`, read what changed, and run the model's tests
([README](../README.md#tests)). Never edit the copy: a fix goes upstream.

Four of its commits from before the licence change are by three outside contributors, and the repository records no
consent of theirs ([ML-Helper-Initial](../../../plans/ML-Helper-Initial.md#small-speech-models-for-a-weak-cpu)).
