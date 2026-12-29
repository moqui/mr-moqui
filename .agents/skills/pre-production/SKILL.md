---
name: pre-production
description: The validation of mr-moqui before a release or a production deploy: the release audit and release test reports (./moq release-audit, release-test), the lints of the whole tree, the whole regression suite, every acceptance test, the client apps, optional load tests, the release build and archive, and the upgrade's conf check. Use only when preparing a release or a deploy, or when the user asks.
---

# Before a release or a production deploy

The list and its detail are in [Build-Test, Before a release](../../../docs/Build-Test.md#before-a-release). Each step
runs on the result of the one before; a failure stops the release until it is fixed.

Two commands do most of it and write the reports the release is judged on, in the current directory:
`./moq release-audit` (`release-audit-<version>.md`: advisories, AUTHORS signatures, versions, licenses, release
notes, and the entity compatibility of step 4) and `./moq release-test` (`release-test-<version>.md`: steps 2 to 6 and
8 to 9 below, with the security proofs first; `--prior-binary <file>` for step 4's old writers). release-test runs the
acceptance suite: ask the user before each run. Steps 1, 7 and 10, and the soak tests of step 6, stay by hand.

1. **The tree.** Clean working trees, every repository at the release's commits: `./moq git-status`, and
   `./moq component-get` for the components `addons.xml` names. Its libraries were updated for this release
   ([SECURITY.md](../../../SECURITY.md#vulnerable-dependencies)): `cargo update`, and `./moq outdated-js` with
   `./moq update-js --all`, in commits of their own before the rest of this list.
2. **The lints**: `cargo lint`, `cargo lint-min`, `scripts/check-packages.sh`.
3. **The regression suite**: `./moq test-all`, and `./moq test-limits` (on macOS its server listens on the machine's own
   network address and closes every connection from another; it stops with an error when it cannot show that).
4. **Mixed versions** ([Build-Test, Entity compatibility](../../../docs/Build-Test.md#entity-compatibility)):
   `./moq compat-check` (the model against each release frozen in `compatibility/<version>/`; "no snapshot yet" passes
   only until a release is tagged) and `./moq old-writers --prior <the prior release's moqui>` (release-test fails
   without it once `compatibility/` holds an earlier release). At the release, after `./moq release-version` and before
   the tags, freeze its model once with `./moq compat-check --freeze <version>` in the release tree (after
   `./moq component-get`: the apps set is the add-ons `addons.xml` names) and commit `compatibility/<version>/`.
5. **The acceptance suite**: `./moq accept-all --junit <dir>` (every component's `test/acceptance/`, and the Rust
   ignored and opt-in tests). In release-test the import evidence of §9 fails rather than skips when it lacks its Java
   checkout (`../moqui`), the Docker Java source of `scripts/data-model/java.py` or the prior release's binary
   (`MOQUI_PRIOR_RELEASE_BINARY`). Keep the JUnit directory for the record. A test that fails on two runs in a row is fixed
   or deleted.
6. **The client apps that ship**: the desktop and mobile tests (their READMEs), `scripts/check-android.sh`, and the
   soak tests the plans name for a release.
7. **Load (optional)**: the components' load scripts (`./moq test-load <component> --script <Name>`) against a release
   build with production-like data, compared with the last release's results ([Load-Runner](../../../docs/tools/Load-Runner.md)).
8. **The build**: `./moq build --release`, `./moq archive --ml-helper-downloads`, `moqui embedded checksum`, as CI's
   `release` pipeline does. A release's ML helper has candle's Vulkan: on Linux and Windows a `glslc` must
   be installed (release-test refuses to start without one). The helpers' downloads (`moqui-ml-helper-<version>-<os>-
   <arch>-<kind>` with their `.sha256`) are built on each system they are for, the CUDA ones with `--ml-helper cuda`
   ([Build-Test, The ML helpers](../../../docs/Build-Test.md#the-ml-helpers)). Before the tag, move the two mr-moqui
   revisions in `helpers/mr-gpl-helper/Cargo.toml` to the commit being released and build it alone, so that its own
   source builds what is shipped; then tag it with the add-ons. `./moq release-archives` refuses a component or helper
   that is not a clean clone at the tag, and with `--sign` signs `SHA256SUMS`. Once it is published at each address of
   `docs/release-homes`, `./moq release-archives --check-homes` checks every file there
   ([Build-Test, Release archives](../../../docs/Build-Test.md#release-archives)).
9. **The source release**: produce the offline source archive from the clean release tag. Verify the unpacked artifact in the network-disabled release job with `./moq build --offline --release` and `./moq test-framework`.
10. **The upgrade**: boot the target runtime's conf once (a retired `default-property`, a `${}` in an attribute or a
   renamed attribute refuses the start, naming each and its replacement), check its names with `moqui conf env`, and
   write any setting the release renamed or added into its upgrade notes
   ([Run-Deploy](../../../docs/Run-Deploy.md#settings-and-the-environment)). Renamed so far (`RETIRED_ATTRIBUTES` in
   `conf_env.rs`): `pass-authority@grpc-host` and `telemetry/receiver@grpc-bind` to
   `webapp-list/webapp[webroot]@grpc-listen-bind`, `pass-authority@grpc-port` and `telemetry/receiver@grpc-port` to
   `webapp-list/webapp[webroot]@grpc-listen-port`, `ssh-server@login-dialog` to `ssh-server@access` (`true` is `open`,
   `false` is `login`, plans/archive/Runtime-Config.md §3.4); check the runtime's conf files, `.env` and the service
   environment.
   The listener switches (plans/archive/Runtime-Config.md §3.2; `RETIRED_VALUES` in `conf_env.rs`): `off` or an empty
   `http-listen-port`, `https-listen-port` or `grpc-listen-port`, and an empty `ssh-server@port`,
   `smtp-server@listen-port` or `media-server@port`, refuse the start naming the switch to set; a port alone, or
   `xmpp-server@domain` alone, no longer turns a listener on, so write each listener's `enabled` (the boot's upgrade
   warning names any that was set without it); `http-listen-port` no longer follows `http-port`; XMPP switched on
   listens on 5222 and 5223 unless they are written empty.
   The new defaults (plans/archive/Runtime-Config.md §3.9): a server opens HTTPS (8443) and SSH (2222, every address, access
   `open`) and nothing else; plain HTTP and the dedicated gRPC port are off. A proxy or load balancer that speaks plain
   HTTP needs `http-listen-enabled` true (the boot warns when `trusted-proxies` or `client-ip-header` is set with HTTP
   off and its switch never written); a health check on 8080 moves to `https://...:8443/health` (`curl -k` by IP
   address); a gRPC client of 4317 moves to the HTTPS port, or `grpc-listen-enabled` true; SSH is firewalled, set to
   `access` `login` or `key`, kept on `127.0.0.1` or turned off (the boot says when the new default made it public, and
   Needs attention while it is open to the network); with `https-enabled` false, generated URLs are https on the HTTPS
   listener's port while plain HTTP is off.

Report what ran, what passed, and each failure with its output; a step skipped is named as skipped.
