# moqui-release

The release tools, run by `./moq` (scripts/moq/release.sh), in a binary of their own that is not linked into `moqui`:

- `audit`: `./moq release-audit` writes `release-audit-<version>.md`: advisories, repositories, AUTHORS signatures
  (the `## Git History Authors` block of each AUTHORS.md), versions, licenses and release notes.
- `test-report`: the report of `./moq release-test`, `release-test-<version>.md`, from its results directory (the
  steps' `suites.tsv`, logs, JUnit and `proofs.json`).
- `version`: `./moq release-version` sets a version in every place the audit checks.
- `tag`: `./moq release-tag` tags `v<version>` and the release branch in each repository of the release.
- `mirror-sets`: `./moq mirror-sets` writes the generated lists of each component's `git-mirrors.xml`, the repositories
  to mirror, from the locks, and checks them ([Build-Test, Mirror sets](../../docs/Build-Test.md#mirror-sets)). It asks
  the npm registry and the git servers, through curl; its tests use no network.
- `notices`: the third-party notices of one binary of the workspace (`--package`, its `--features` and `--target`):
  the crates `cargo tree -e normal,no-proc-macro` lists for that build (after `cargo fetch --locked`), each one's
  licence and notice files (a git crate's workspace's too, the deeper files of a few crates, and ggml's notice for
  candle's ported code), each text once with the crates it covers. `./moq
  archive --ml-helper-downloads` puts the ML helpers' in their downloads as `THIRD-PARTY-NOTICES.txt`
  ([Build-Test, The ML helpers](../../docs/Build-Test.md#the-ml-helpers)).
- `torrent`: `<file>.torrent` beside each file given, a BitTorrent v1 and v2 hybrid with the `--web-seed` addresses, for
  `./moq release-archives --sign` ([Build-Test, Release archives](../../docs/Build-Test.md#release-archives)). Its tests
  hold it to the bytes libtorrent makes.

What each checks and when to run them: [Build-Test, Before a release](../../docs/Build-Test.md#before-a-release) and
[Releasing](../../docs/Build-Test.md#releasing); the AUTHORS rules: [Contributions](../../docs/dev/Contributions.md#at-a-release).

## Test

```sh
cargo test -p moqui-release
```

The tests make their git repositories under `target/moqui-release-tests/`, with git's user configuration left out.
