---
name: building
description: How to build mr-moqui without wasting the build cache or the machine: one toolchain, incremental builds, a target directory per worktree filled from a warm one, and one build at a time for parallel agents. Use before building or working in a worktree.
---

# Building

- Building: use one consistent compiler version to preserve cached artifacts; prefer incremental development builds over optimized release builds for iteration; avoid unnecessary cache clearing.
- Worktrees: keep build caches separate to avoid cross-worktree lock contention and artifact churn; concurrent builds still compete for CPU and memory, so measure build performance without competing builds.
- A new worktree: before its first build run `./moq reuse-build` there (or `./moq reuse-build <checkout>` to take from
  one with a newer build). It clones the third-party crates in under a minute, and the build compiles the workspace's
  own only ([Build-Test, Several checkouts](../../../docs/Build-Test.md#several-checkouts-on-one-machine)).
- Parallel agents: one Rust build on the machine at a time. Put `./moq one-build` before every command that compiles
  (`./moq one-build cargo test -p moqui-core --lib -- user::`, `./moq one-build cargo lint`, `./moq one-build ./moq
  build`): it waits for the build before it, and a test's run holds no lock. When several agents change Rust, have
  them commit, merge their branches in one warm worktree, and build, lint and test there once. Delete a worktree's
  `target/` when its work is merged.
- Let that one build use every core: set no `-j` or `CARGO_BUILD_JOBS`. Look at the free memory first (`free -g`), and cap the jobs
  only when it is short: a compiler of a large crate takes 3 to 5 GB.
- What still costs: each worktree compiles the whole workspace, and sccache cannot share incremental workspace crates across paths. Build Rust only when the change touches `.rs` files; otherwise run specs on an already built `moqui` binary. Run only the specs for the change, and build a release binary once, at the end.
- A second worktree never shares this one's `target/` (`CARGO_TARGET_DIR`): workspace crates are fingerprinted by their
  path within the workspace, so both trees write the same artifact names, and cargo reports the other tree's binary
  as fresh without rebuilding. Give each worktree its own target directory, or copy a built binary aside before
  switching trees.
- Worktree agents build with `MOQ_GPL_HELPER=0` (no GPL helper clone or build) unless their work is on the helper
  itself; when it is, `./moq build` clones it from the main checkout's `helpers/mr-gpl-helper` ([Build-Test, The GPL
  helper](../../../docs/Build-Test.md#the-gpl-helper)). With `MOQ_ML_HELPER=0` too (no ML helper build) unless their
  work runs local models: `./moq build`, and `run`, `test` and the other tasks when they build moqui, build
  `moqui-ml-helper` beside moqui otherwise ([Build-Test, The ML
  helpers](../../../docs/Build-Test.md#the-ml-helpers)).
- Rust is built only when `.rs`, `Cargo.toml` or `Cargo.lock` changed; specs and screens run on the binary already
  built (`--nobuild`). After a Rust change, build before a spec run, or it tests the old code.

- Build browser libraries with `./moq build-js` using Node 22.13 or later and npm. After changing a JS lock, build source or patch, run `./moq verify-js` to reproduce the full manifest.
