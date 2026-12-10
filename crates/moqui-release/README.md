# moqui-release

The release tools, run by `./moq` (scripts/moq/release.sh), in a binary of their own that is not linked into `moqui`:

- `audit`: `./moq release-audit` writes `release-audit-<version>.md`: advisories, repositories, AUTHORS signatures
  (the `## Git History Authors` block of each AUTHORS.md), versions, licenses and release notes.
- `test-report`: the report of `./moq release-test`, `release-test-<version>.md`, from its results directory (the
  steps' `suites.tsv`, logs, JUnit and `proofs.json`).
- `version`: `./moq release-version` sets a version in every place the audit checks.
- `tag`: `./moq release-tag` tags `v<version>` and the release branch in each repository of the release.

What each checks and when to run them: [Build-Test, Before a release](../../docs/Build-Test.md#before-a-release) and
[Releasing](../../docs/Build-Test.md#releasing); the AUTHORS rules: [Contributions](../../docs/dev/Contributions.md#at-a-release).

## Test

```sh
cargo test -p moqui-release
```

The tests make their git repositories under `target/moqui-release-tests/`, with git's user configuration left out.
