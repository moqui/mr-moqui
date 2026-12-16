# Entity lint baselines

Run `moqui lint --entities --baseline crates/moqui-devkit/entity-lint-baseline/apps.json` with the application set
or select `framework.json` for a runtime with only base and dev components. Match the component list in
the file. A failed reference scan or different component list is an error. Violations already present
before conversion are recorded by rule and subject. New violations fail the command. Review suggestions
separately. When removing a violation, remove its entry too so its return fails a later check.

For a new component set, write a candidate file with `moqui lint --entities --write-baseline FILE` and
review its entries before use. Never regenerate the existing baseline to clear failures.

Use `moqui lint --entities --snapshot FILE` on the old release's component set and
`moqui lint --entities --compare FILE` on the proposed upgrade to check mixed writers. `./moq compat-check` does both
for the framework and the application sets against the snapshots each release freezes in `compatibility/<version>/`
(`--freeze <version>` at the release; [Build-Test, Entity compatibility](../../../docs/Build-Test.md#entity-compatibility)),
in `./moq release-test`, `./moq release-audit` and CI; until 0.1.0's is frozen it reports "no snapshot yet".
The compatibility report compares storage definitions. Use the schema tools for actual catalog differences.
The [old-writer check](../../../scripts/data-model/compatibility.py) runs a prior release beside this one:
`./moq old-writers --prior <its moqui>` (`--old-ref v<version>`), which has the old release write and load its seed data
into the upgraded database, on a temporary runtime under `target/data-model` and a disposable embedded PostgreSQL
database. These baselines are the data model review's
([archived](../../../plans/archive/Data-Model-Review.md)): what is left in them is kept on purpose.
