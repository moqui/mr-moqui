# Entity lint

Run `moqui lint --entities --baseline plans/data-model-review/lint/apps.json` with the application set
or select `framework.json` for a runtime with only base and dev components. Match the component list in
the file. A failed reference scan or different component list is an error. Violations already present
before conversion are recorded by rule and subject. New violations fail the command. Review suggestions
separately. When removing a violation, remove its entry too so its return fails a later check.

For a new component set, write a candidate file with `moqui lint --entities --write-baseline FILE` and
review its entries before use. Never regenerate the existing baseline to clear failures.

Use `moqui lint --entities --snapshot FILE` on the old release's component set and
`moqui lint --entities --compare FILE` on the proposed upgrade to check mixed writers.
The compatibility report compares storage definitions. Use the schema tools for actual catalog differences.
Run the [old-writer exercise](../compatibility.py) from the repository root with
`python3 plans/data-model-review/compatibility.py --old target/data-model/bin/moqui --new target/debug/moqui`.
It uses a temporary runtime under `target/data-model` and a disposable embedded PostgreSQL database.
