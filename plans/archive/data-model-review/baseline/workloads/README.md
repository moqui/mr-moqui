# PostgreSQL workloads before the key changes

[measurements.json](measurements.json) records the database part of five [review workloads](../../../Data-Model-Review.md#9-next-steps).
Use the [original revisions](../revisions.txt) with their application components: run from the root of a worktree of
them ([the baseline](../README.md)), which is the checkout measured, as a regular user on Linux with Python 3 and a
release binary built with embedded PostgreSQL.

```sh
python3 plans/archive/data-model-review/baseline/workloads/measure.py
```

Pass `--binary PATH` for a saved build. Each run creates a fresh directory in `target/data-model/workloads/`,
links the checkout's component sets, copies the runtime conf and runs `moqui load` with the default seed,
seed-initial and install data. The embedded server uses the runtime's own socket and stops after loading.
The directory retains the database, `load.log`, full plans from the last warm sample in `plans.json` and new
`measurements.json`. Keep these private. Compare runs on the same hardware with similar background activity; the
recorded run's hardware is in [results.md](../results.md).

## What the reads cover

The runner executes the SQL equivalents of specific entity finds on Moqui tables. The observation date is
2025-01-01 UTC. The paths below are relative to `runtime/components/addon/mr-mantle/service/mantle/` except
for the Rust session lookup.

| Workload | Source | Checked result |
|---|---|---|
| Authorization | `crates/moqui-core/src/user/authz.rs`, `load_user_groups` | 2,000 memberships for one user, one active at the boundary. |
| Quote pricing | `product/PriceResolver.js`, line 210 | 100 candidate prices for one product, type and currency, one current price of 9,900. |
| Organization list | `account/Portal.js`, lines 225–233 | Latest 50 issued invoices of one seller for two customers. |
| Approval inbox | `humanres/Approvals.js`, `waitingFor` | Latest 200 notices for one user and the 50 pending requests among them. |
| Delivery recovery | `party/MessageDeliveries.js`, `runDeliveries` | Oldest 50 due queued or retrying messages. Uncertain and future messages stay out. |

Each run checks the selected records and compares hashes of sorted result projections and total table counts
with the saved run. Keep the fixtures and business results comparable when adapting a query to a new schema.
Inspect the saved access paths for scans and joins before attributing a timing change to an index.

## Reading the measurements

- Each table receives one batch of 10,000 deterministic rows with physical indexes and constraints active.
  The write figures measure SQL execution, write-ahead log bytes reported by the plan, total index bytes and
  growth from the loaded catalog. Execution excludes commit time. The runner analyzes each table after inserting.
- Each workload starts 20 standalone PostgreSQL processes in sequence. Each process runs the workload three
  times. Cold means the first pass with empty PostgreSQL buffers. The operating system may cache files.
  Warm means the next two passes. Timings sum planning and execution across the query calls in one pass,
  using `EXPLAIN (ANALYZE, TIMING OFF, BUFFERS, WAL)`. The p95 uses the nearest rank.
- Calls and rows cover those SQL reads only. The measurements exclude process startup, network transfer,
  Moqui caches, application rules, price modifiers, authorization decisions and sending messages.
  Repeat the measurements before drawing conclusions from small timing differences.
