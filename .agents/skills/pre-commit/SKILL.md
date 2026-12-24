---
name: pre-commit
description: The focused checks to run before a commit, a merge or a follow-up fix in mr-moqui or a component repository, chosen by what changed (Rust, framework artifacts, conf, an application, docs), and the one full run of the suites and lints at the end of a batch or work session. Use before every commit, and at the end of a batch.
---

# Before a commit

A commit, a merge and a follow-up fix get focused checks: the specs and crate tests of what they touched, never a full
suite. The whole suites and lints run once, at the end of a batch or work session ([The full run](#the-full-run)). The
table and its detail are in [Build-Test, Validation](../../../docs/Build-Test.md#validation); this is the procedure.

1. **See what changed, in every repository.** mr-moqui and each component repository under
   `runtime/components/<set>/` are separate repositories (`./moq git-status`). Classify the changes: Rust in a workspace
   crate, feature-gated code or `Cargo.toml`, a crate outside the workspace, a golden's source, the framework's
   components or conf or `moq`/`scripts`, an application, an acceptance test, docs.
2. **Run each row that applies** (a check named twice runs once; ten to twelve specs are plenty for one commit):
   - Rust: `cargo test -p <crate> <module>` for each crate touched.
   - `Cargo.toml` or `Cargo.lock`: also `./moq update-app-locks`, and `./moq deny-apps` for a dependency of the mobile
     or desktop app.
   - The desktop, mobile or client-tauri crate: its own tests of what you changed (`./moq test-clients desktop --
     <filter>`).
   - A golden's source (`moqui-host.d.ts`, a proto, the bundled screens): rewrite it by its variable, read the diff.
   - The framework's components: the specs of what you touched (`./moq test <component> --spec ...`, `./moq test-client
     <component> --serve --spec ...`). The conf or its XSDs: `cargo test -p moqui-devkit --lib runtime_conf`. `moq` or
     `scripts/moq/`: `scripts/moq-test.sh`.
   - An application: the specs of what you touched, `moqui lint --screens` for a changed screen, and `moqui lint
     --scripts` for changed JavaScript (no error, no new warning).
   - A component with a `hemp/` set, when its HEMP files or what they link or tag changed: `moqui check --hemp
     <component dir>` (`./moq run check --hemp ...`); its errors (a duplicate id, a detail loop) fail it.
   - An acceptance test you added or changed: that test alone (`./moq accept <component> --spec Name`). Its
     component's whole acceptance suite only with the user's permission; no other acceptance test, no load test, no
     `./moq test-all` unless the user asks.
   - JS lockfiles, build inputs, fonts or patches: `./moq verify-js`, plus focused browser specs for the affected consumers.
   - Docs only: no build; check the links.
3. **Read the results** ([Reading the results](../../../docs/Build-Test.md#reading-the-results)):
   - `cargo test` stops at the first failing binary: `cargo test -p <crate> --no-fail-fast` to see them all.
   - A test that fails only in the full run: run it alone, twice. Passing alone is flakiness under load (report it);
     failing alone is a regression.
   - A spec that fails only after other specs: bisect on the run's prefix, fix the spec that left the rows.
   - After a Rust change, `--nobuild` tests the old binary (`no service named ...`): build first.
4. **Format only your files** (`rustfmt --edition 2021 --config-path rustfmt.toml <file>`, Prettier for JS and XML),
   then read `git diff -U0` for hunks that are not yours and put them back.
5. **Commit in each repository that changed**, one topic a commit, the message saying what changed and why (and any
   behaviour a caller sees change). A commit that delivers a HEMP activity ends with its trailer, one a line with the
   component: `Activity: my-site:story/FulfilOrder#a7k2`. Fix a failure before committing; if one is unrelated and
   fails alone on the committed tree too, say so in the report rather than hide it.

## The full run

Once, at the end of a batch or work session: after a plan's last phase, the last of a list of fixes, or the last merge
of several agents' work. It goes by time, not by topic, and covers every commit since the last one in every repository,
however unrelated ([Build-Test, The full run](../../../docs/Build-Test.md#the-full-run)). After a small task on its
own (a commit or two), start none: say in the report that its commits have not been in a full run yet.

1. **Commit and merge first**, the work of the other agents and worktrees too. One agent runs it for all of them; the
   others, and every agent you brief, run focused tests only. Look for a run already going (`ps`).
2. **Run what applies** to all that changed since the last one, each once:
   - Rust: `cargo lint`, `cargo lint-min` (it builds the host's whole graph with no default features and is what
     catches an item only a feature uses), then `./moq test-framework`.
   - Feature gates, features or dependencies: also `scripts/check-packages.sh`.
   - The framework's components, the conf or its XSDs, `moq`, `scripts/`: `./moq test-framework`.
   - Rust or framework components that applications use: `./moq test-apps` too.
   - The desktop, mobile or client-tauri crate: `./moq test-clients`, and `scripts/check-android.sh` for Android.
   - Applications: `./moq test-apps`.
3. **Fix what it finds** in follow-up commits, each rechecked with the failed test or lint and the specs of the fix, and
   for Rust with `cargo clippy -p <crate> --all-targets`. A second full run needs a reason, such as a very large merge
   after the first with no more work to follow; tell the user the reason before starting it.
4. **Report** what ran, on which commit of each repository, and what failed.
