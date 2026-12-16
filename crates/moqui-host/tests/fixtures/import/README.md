# Import evidence fixtures

The drivers and fixtures of the import evidence, the acceptance tests `import_evidence` and `clean_import_restart` in
`crates/moqui-host/tests/it/` (opt-in: `./moq accept-all` and `./moq release-test` run them; alone,
`cargo test -p moqui-host --test it import_evidence:: -- --ignored --nocapture --test-threads=1`). They use the tools in
[scripts/data-model](../../../../../scripts/data-model/README.md) and run from the repository root.

- `AssignmentRestart.py` loads one fixture of synthetic Java rows (chosen by flag: `--people`, `--orders`, `--audit`
  and the others; none for the work and asset assignments) into the empty Java schema, imports it interrupted and
  resumed on one target and straight on another, compares the two, seeds them twice and checks the fixture's own
  results. The `*-v1.sql` files are those rows; `audience-backfill.sql` and `audience-proof.sql` are the event audience
  backfill and its proof, the backfill's vocabulary the same as `moqui-tools`' `etl/snapshot/notes.rs`.
- `CleanImportRestart.py` is §9 step 3, the clean import of 200,017 login rows from the Java source of `java.py`.
- `rehearsal-v1.sql` holds the rows `Rehearsal.py` imports in the full rehearsal's test on the empty schema.

What each fixture proves is in the archived
[import README](../../../../../plans/archive/data-model-review/import/README.md).
