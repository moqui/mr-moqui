# Performance: the latest numbers, and the next round

Status 2026-12-05: the plan for Round 61 onward. No benchmark has run since Round 60 (2026-11-10). Since then the tree
has gained about 3,500 commits, quickjs-oxide moved to ad56ffec (upstream v0.5.0 merged into the fork), jemalloc's
background threads went on for Linux, and the conf settings took their XML paths. Every number here is the latest
recorded and cites its round; §6 is the baseline that refreshes them. Every open item in §7 was read against the code
of 2026-12-05 (mr-moqui 1fa5797f, the fork ad56ffec); its `file:line` is that tree's. Paths with no crate are under
`crates/moqui-core/src/`.

This file replaces [Profiling2](archive/Profiling2.md) (the standing numbers, how to measure, Rounds 50 to 60) and
[Profiling3](archive/Profiling3.md) (a second reading and the plan, its items W, S, M and D), archived 2026-12-05.
They stay the record, as do the logs they replaced: [Profiling](archive/Profiling.md) (Rounds 1 to 49),
[TX-Cache](archive/TX-Cache.md), [Script-Engine-Oxide](archive/Script-Engine-Oxide.md) and
[Script-Engine-Zipp-Ideas](archive/Script-Engine-Zipp-Ideas.md).

Citations:
- "R*n*" is a round: 1 to 49 in archive/Profiling.md, 50 to 60 in archive/Profiling2.md, 61 on here.
- "TX D*n*", "G*n*" and "F*n*" are TX-Cache's decisions, gaps and framework items.
- W*n*, S*n*, M*n* and D*n* are Profiling3's ids. An item carried from it keeps its id, so a code comment that cites
  the archive and this file name the same thing. New items continue the numbering (W18 on, M9 on), and a new part of
  a built item is primed (S3a′).

## 1. In short

- **A business transaction's time is its database round trips.** At 200 µs to Postgres each costs 300 to 470 µs
  whatever runs between them. R54 named them: the largest single item was the data feed's `SAVEPOINT` probe, 20 of
  place#Order's 66, now sent behind (46). What is left is reads, locking reads and repeats of a shape, which S1's
  candidates take (§7.3).
- **A service call's cost is the call, not its body.** Profiling3's weeding and the coarse crossings took noop#Inline
  from 8.0 µs and 84 allocations to 7.0 and 61 (R55), then ×0.73 with spans that wait (R60). What is left is in §7.2:
  parameters cloned into the frame, SECA lookups through a process-wide lock, the telemetry record.
- **Bare names cost what a global does** once read four times (R58: 1000 adds to a bare name 310 → 13.9 µs). The
  engine, the interpreter loop included, is not where a transaction's time goes: 1% of its samples (R47).
- **A list render is crossings and URLs.** A row is about 840 thousand instructions and 65 host calls (R53, Entities
  html). R59 sized the lever: one crossing a row (S4a) cannot reach its target alone, as 63% of a Links render is
  script between host calls; row templates the host fills (S4b) can.
- **What is not measured:** the process's memory beyond the script heap (M7), a clean `perf` profile of a render since
  output streams (M5), anything since the fork's v0.5.0 merge, and the speed rows on threads in a quiet window.

## 2. Headline numbers

The latest recorded. The R61 column is for the baseline (§6). "Old" marks a row not run since the round named, with
much changed under it; every script row predates the fork's v0.5.0 merge (V8 v7 instructions ×0.745 in the fork's
Sweep, the log-scan row +5%, ee664c00).

| Area | Latest | Round | R61 |
|---|---|---|---|
| Entity (old) | PK find 19.7 µs (28 allocations), cache hit 0.82 µs, list of 100 rows 232 µs; create, update, delete in one transaction 27, 30, 22 µs | R4 | |
| Service (old) | create in its own transaction 60 µs; update and delete 33 and 24 µs | R4, R11 | |
| Service call from script | noop#Inline 7.02 µs, 61 allocations, then ×0.73; call#Nested 14.6 µs; call#Context (30 names) 230 µs; `echo#Data` 8.40 µs | R55, R59, R60, R52 | |
| Find from actions | entity-find-one, cached 3.12 µs (Rust's hit 0.82) | R59 | |
| Bare names | 1000 adds to a bare name 13.9 µs; iterate 100 context maps with if and set 79 µs; loop#Actions 125 µs | R58 | |
| Templates | fancy trusted 32.2 µs, locked down 25.8 µs; Plain.qvt 25.0 µs; body#Large (5 KB) 11.5 µs | R55 | |
| Threads | cached PK find 1.06M calls/s on one thread, 956k on eight (M1 Pro); noop#Inline 27 µs a call on one thread and 5.7 on 16, List html 1,667 to 418 µs (a busy machine) | R7, R54 | |
| Data load (old) | 10.2 µs a record embedded, 11.0 at 200 µs; CSV 9.0 µs; `./moq load` of 8,740 records 4.34 s | R6 | |
| External Postgres (old) | a statement waits 1 round trip, a service in its own transaction 2; 100 rows iterated wait 3 | R5 | |
| Transaction cache | on by default for XML-actions and script services (D3); waited round trips ×0.89 over the eight mr-mantle specs with it on | R57, R60 | |
| Mantle operations, in process | CPU 55 to 60% of wall time on a local socket; place#Order 9.5 ms, 5.5 ms CPU, 413 bare-name reads, 25 service calls, 73 entity operations (before the probe fix) | R54 | |
| Mantle operations, 200 µs | place#Order 16.9 ms (46 round trips), approve#Order 13.0, change#InvoiceState 18.2, create#Payment 18.0, apply#Settlement 43.2, pack#Shipment 35.8 (§3) | R60 | |
| Order to cash over HTTP | 32 users: 3,360 requests at 122 a second, p50 1,057 ms (8 request workers) and 1,044 (16); no errors after mr-mantle's `FOR NO KEY UPDATE` | R60 | |
| Screen renders | Entities (1,482 rows) html 92 ms, qvt 153, tui 80; Cache List html 9.0 ms (Moqui Java 7.6 warm) | R53 | |
| Script runtime | a thread's engine start 1.41 ms, 6,166 allocations; a new runtime 734 KiB reserved | R51 | |
| Script heap | test-apps' largest process 57 to 62 MB of the gate's 73, with the half-second idle release; mr-mantle 54 MB | R52 | |
| Process memory (old) | 480 MB on glibc; 603 falling to 502 MB on jemalloc | R37 | |
| Startup (old) | first start 5.63 s, restart 268 ms | R9 | |
| Definitions and XML (old) | entity model 5.3 ms, service definitions 8.7 ms, 112 µs a screen; MNode parse 76 µs a file | R4, R8 | |

## 3. Where the time goes

### The cost ladder

One of each, on the Linux machine, one thread, from the rounds named:

| One of these | Costs | Proof |
|---|---|---|
| a step of a script loop over a local | 9 ns | R52 |
| a bare name, from its fourth access | a cached global site: 1000 adds 13.9 µs | R58 |
| a bare name, its first three accesses | about 190 ns each way, through the hook | R52 |
| a host call, the fork's own floor | about 30 ns, 560 instructions (`docs/embedding.md`) | fork |
| a host getter or small host method | 0.24 to 0.33 µs, 2 to 5 allocations | R52 |
| a host call in a list render, on average | 0.56 µs in its body, 0.2 µs converting | R53 |
| an expression evaluated from Rust | 0.44 to 0.76 µs | R52 |
| an entity cache hit in Rust | 0.82 µs, 12 allocations | R4 |
| the same find from XML actions | 3.12 µs | R59 |
| a service call with an empty body | 7.02 µs, 61 allocations, then ×0.73 | R55, R60 |
| a `service-call` from actions, on top of the service | about 7 µs | R59: call#Nested 14.6 |
| a statement to a local Postgres | 20 µs on the socket, 29 to 34 over TCP | R4, R5 |
| a commit on a disk | 250 to 300 µs | R5 |
| a statement to a Postgres 200 µs away | about 300 µs | TX |
| a script runtime's start | 1.41 ms | R51 |

### A business transaction

The nine Mantle operations 200 µs from Postgres (`tools/mantle-ops/` on `moqui-pg18`, census medians over two runs,
`rounds/r60/mantle-200us.md`), beside R48's run, which was before the feed probe went behind its savepoint (R54):

| Operation | R48 ms | R60 ms | R48 round trips | R60 round trips |
|---|---:|---:|---:|---:|
| `place#Order` | 21.4 | 16.9 | 66 | 46 |
| `approve#Order` | 16.1 | 13.0 | 54 | 38 |
| `add#OrderProductQuantity` | 16.4 | 13.4 | 52 | 37 |
| `change#InvoiceState` | 24.4 | 18.2 | 80 | 57.5 |
| `create#Payment` | 24.0 | 18.0 | 77 | 50 |
| `apply#Settlement` | 48.6 | 43.2 | 120 | 100.5 |
| `pack#Shipment` | 43.4 | 35.8 | 117 | 84.5 |
| `get#PaymentFinanceDetail` | 12.9 | 13.4 | 27.5 | 27.5 |
| `approve#Payable` | 28.7 | 25.1 | 84 | 66.5 |

R57's census of place#Order's 46: 32 reads, 8 locking reads, a count and the commit. 46 statements repeat a shape,
10 of them with other parameters (a find in a loop), and 20 waited reads follow another read. Reads of reference-like
tables are 12% of the operations' round trips, most already through the entity cache. The largest shapes are Mantle's
own: `order_header`, `order_part`, `entity_audit_log` for status history.

### A list render

Tools Entities in html, 1,482 rows of three links, at the end of R53: 92.5 ms and 1,248 M instructions a request,
about 840 thousand instructions, 62 µs and 65 host calls a row. By the render profile, 43% the interpreter between
host calls, 39% host method bodies, 14% argument and result conversions. By the honest sampler, host calls first
(`makeUrlByType` 5.5% of html and 9% of tui, `startFormListRow`, `getFieldValueTexts`, `getUrlWithParams`), then the
builtins of the escapes (`RegExp.test`, `String`), and tui's stringify replacer (`$plain`, 8%). The last clean `perf`
profile is R53's base; output has streamed since (0a1f1a41), so M5 is the next base.

## 4. How to measure

### The speed tests

In `crates/moqui-host/tests/`, each `test = false` and `#[ignore]` (`crates/moqui-host/Cargo.toml:384` to `432`), so a
plain `cargo test` neither links nor runs them. Run one with:

```
CARGO_PROFILE_RELEASE_DEBUG=1 cargo test --release -p moqui-host --test <name> -- --ignored --nocapture
```

The release profile is in `.cargo/config.toml` (one codegen unit for the three engine crates, R50).

| Test | What | Switches |
|---|---|---|
| `entity_speed` | finds, writes, 1, 2, 4 and 8 threads | `ENTITY_SPEED_THREADS`, `_THREADS_ONLY`, `_CALLS`, `_BATCHES` |
| `service_speed` | `Tools/Database/SpeedTest.xml`'s calls | `SERVICE_SPEED_CALLS`, `_BATCHES` |
| `tx_cache_speed` | rows S1 to S5, F1 and F3 to F5, N1 to N4, cache off against on; an `rt` column of waited round trips | `TX_CACHE_SPEED_ROW`, `_CALLS`, `_BATCHES` |
| `data_load_speed` | XML, CSV, JSON, nested records, the seed data | `DATA_LOAD_SPEED_RECORDS`, `_BATCHES` |
| `xml_speed`, `definition_speed` | MNode over the runtime's XML; entity, service and screen definitions (no database) | `XML_SPEED_BATCHES`, `DEFINITION_SPEED_BATCHES` |
| `startup_speed` | a start and a restart | `STARTUP_SPEED_COMPONENTS`, `_LOAD`, `_LOG`, `_BATCHES` |
| `js_speed` | expressions, scripts, actions, services (`body#Large`, `call#Context`, `loop#Calls`), templates, screens, a new thread's first script; `JS_SPEED_ONLY=threads` the thread rows | `JS_SPEED_ONLY`, `_ROW`, `_CALLS`, `_BATCHES`, `_DUMP`, `_PEEK`, `_THREADS`; the `ic-stats` feature adds the inline-cache report after each section |

- `js_speed` needs `embedded-postgres`, which the default features include.
- `search_bench` and `monitor_performance` are opt-in benches of their own (search indexing and queries, the
  telemetry pipeline; `MONITOR_SPEED_EXPORT=true`).
- **The harness's columns** (`tests/speed/mod.rs`): the median, allocations, bytes, bytes kept, SQL statements and
  waited round trips. Allocation counts are exact from run to run, the steady measure on a busy machine. `js kept` is
  what the thread's script runtime reserves at the end of a batch less its start.
- **External Postgres:**
  - `SPEED_PG_HOST` (with `SPEED_PG_PORT`, `_USER`, `_PASSWORD`, `_SSLMODE`, `_SSLROOTCERT`, `_DATABASE`) makes a
    database there and drops it at the end. The role needs `CREATEDB`.
  - For a delay, run `tc qdisc add dev eth0 root netem delay 200us` in a container started with `--cap-add NET_ADMIN`,
    and connect to its bridge address, not a published port (R5).
  - `tests/it/pg_external.rs` (`PG_EXTERNAL_URL`) checks timeouts, cancel and TLS.

### Instruments in the server

| Instrument | Set by | What it writes | Where |
|---|---|---|---|
| Render profile | `MOQUI_RENDER_PROFILE=<file>` | a JSON line per screen render: the total and each phase's count, inclusive and exclusive time, the thread's CPU time, waited round trips, bare-name and entity-field reads and writes, artifacts by type | `telemetry/profile.rs` |
| Operation profile | `MOQUI_OP_PROFILE=<file>` | the same for each outermost service call outside a render (M1) | `telemetry/profile.rs` |
| Script sampler | `MOQUI_JS_SAMPLE=<file>` | folded stacks under each render's path from a 1 ms ticker; a native's samples are its own | `script/oxide/sampler.rs` |
| Unit dump | `MOQUI_UNIT_DUMP=<dir>` | each screen unit's generated source and each mode runtime | `screen/generate.rs` |
| Script statistics | `MOQUI_SCRIPT_STATS_FILE=<file>` | a JSON line per `moqui test` process: scripts by kind, runtimes started, live and restarted, the heap's peak by runtime | `moqui-host/src/test_cmd/mod.rs` |
| Script heap log | `MOQUI_SCRIPT_HEAP_LOG=<file>` | a line per spec with the main thread's runtimes' arenas, code and caches | `moqui-devkit/src/testkit/run.rs` |
| Census | `MOQUI_TX_CACHE_CENSUS_FILE=<file>` | a line per transaction with `micros` and its statements by shape (kind, count, waited, rows, `repeats`, `repeats_other_params`, `read_after_read`) | `moqui-entity` `entity/cache/stats.rs`, `transaction/shapes.rs` |
| Strict and census modes | `MOQUI_TX_CACHE_STRICT=true`, `MOQUI_TX_CACHE_EVERYWHERE=true` | an early flush in a holding frame is an error (TX D1); every frame holds | `moqui-entity` `transaction/manager.rs` |
| Engine counters | the `ic-stats` feature | inline-cache hits and misses by kind, sites past a function's 255th (M6) | `script::engine_counters` |

The first four read only the process's environment. The script statistics, the heap log and the `MOQUI_TX_CACHE_*`
switches also take `-D` and `runtime/.env`.

**Settings that matter to a timing** (conf attributes since [Conf-Paths](archive/Conf-Paths.md), set for one run with
`-Dmoqui_conf__...` or in `.env`, [Run-Deploy](../docs/Run-Deploy.md#settings-and-the-environment)):
- `transaction-facade@use-transaction-cache` (was `entity_tx_cache`): the transaction cache anywhere;
  `-Dmoqui_conf__transaction_facade__use_transaction_cache=false` turns it off, as the Mantle operations' "off" runs
  did.
- `service-facade@tx-cache` (was `service_tx_cache`, default true since R60) and `screen-facade@tx-cache` (was
  `screen_tx_cache`).
- The screen tarpit (`AT_XML_SCREEN`, 120 hits a minute in the demo data) answers a timing loop with error pages:
  `<artifact-execution type="AT_XML_SCREEN" tarpit-enabled="false"/>`. `MoquiLoadTestConf` and `MoquiDevConf` turn it
  off already; a production start refuses with it off.
- The pools: `tools@request-pool-max` 16 and `tools@worker-pool-max` 22 (`MoquiDefaultConf.xml:442`), database pools
  of 90 (D6).
- A service worker idle half a second, with two others idle, lets its runtime go (`IDLE_RUNTIME`, `KEEP_WARM`,
  `service/pool.rs:1160`).

### Tools outside the server

- samply: `samply record --save-only --unstable-presymbolicate`, with `perf_event_paranoid` at 1 or less (it returns to
  4 after a reboot: R54's M5 waited on it).
- heaptrack: `heaptrack_print X.zst --flamegraph-cost-type allocations -F stacks.txt`.
- Instruction counts: `perf stat -e instructions:u` with one batch and with six.
- A frame-pointer profile: `RUSTFLAGS="-C force-frame-pointers=yes" CARGO_TARGET_DIR=target/fp`, then
  `perf record -F 999 -g` on one row (R15). DWARF unwinding did not resolve the script runtime's frames (R49).
- `strace -ff`, the server's `log_statement = all` (R16), and macOS `sample <pid>` for lock waits.
- [LoadRunner](archive/LoadRunner.md) ([Load-Runner](../docs/tools/Load-Runner.md)): whole flows over HTTP, WebSocket
  and SSH, `moqui test-load --compare`, the order to cash walk on this server and Moqui Java.

### The bench repository

[moqui/quickjs-oxide-bench](https://github.com/moqui/quickjs-oxide-bench), checked out as `../quickjs-oxide-bench`. A
round's text results go in its `rounds/rNN/`, binaries and traces in its `work/rNN/` (git ignores it). Not `/tmp`, and
not under mr-moqui's `target/`, which `cargo clean` removes.
- `tools/mantle-ops/` (`run.sh`, `table.py`): the eight mr-mantle specs with the operation profile and the census
  shapes on, on the embedded Postgres or on `moqui-pg18`; each of the nine operations' wall and CPU time, round trips
  by statement kind, the shapes most waited for. It stands for Profiling3 M3's `mantle_speed`, which was not built.
- `tools/mantle-pg/` (`setup.sh`, `run.sh`, `table.py`, `teardown.sh`): the nine operations against `moqui-pg18` 200 µs
  away.
- `tools/js-speed-table.py`: compares js_speed runs.
- `rounds/r53/`: `screen_bench.py` (screens over HTTP as john.doe, 3 × 100, `perf stat` of the server), `table.py`,
  `compare_bodies.py`, `profile_table.py`, `inclusive.py`, `samples_table.py`; `rounds/r33/layers.py` splits a `perf`
  profile by layer.
- The fork's Sweep: build a base from the fork's `main` (`work/base-<sha>`), then `tools/run-sweep.sh` in a quiet
  window. The gates: each of the eight V8 v7 programs at most ×1.02 of the base's instructions, `run_at` under 16384
  bytes. `tools/gates.sh <worktree>` runs upstream's CI steps, GC stress included.
- Merging in the fork: a branch merges `--no-ff` into `main` with the Sweep's numbers in the message; the user pushes
  the fork, then mr-moqui's pin moves and `cargo update -p quickjs-oxide` runs ([Build-Test](../docs/Build-Test.md)).
  No upstream issues or pull requests without asking.

### Rules learned

- Prove locally (the rows, a profile, the touched tests), then commit. The Sweep, the Mantle runs and the full suites
  are for an acceptance.
- Nothing else builds while a timing runs. Run two of each and compare them at the better one.
- Wall times of interpreter rows move about 10% with where `run_at` lands in its cache line (R52), and small pages up
  to 20% between builds (R53): read instructions for them.
- A round's changes can go behind a temporary environment switch of the round, so one release build measures each
  (`rounds/r33/run-variants.sh`); take the switch out before the round's last commit.
- Under low load memory matters more than the last millisecond; under high load, speed does.
- The rows are small and run on one thread. A cost that grows with a body's size, the caller's context or the thread
  count shows only in the M3 rows (`body#Large`, `call#Context`, `loop#Calls`), the thread rows and the Mantle runs.

## 5. The theory

From Profiling3 §3, still what the numbers say:
- **A JIT does not fit.** The interpreter's loop is 1% of a transaction's samples and 12 to 24% of a list render's. A
  JIT cannot remove a host call, a conversion, a lookup by name or a copy, which are the rest; it would need `unsafe`
  in an engine that forbids it, and warm code in runtimes let go after half a second idle.
- **The generators are ours.** The program is generated from a definition, which already says what a JIT would learn:
  which widget a cell is, which attributes are constants, which names a body reads, which service a call names.
  Specialize where a definition is compiled.
- **Three patterns:** resolve once per definition (a handle, a prepared script, a rule list, a parameter plan); the
  host drives plain work and calls the script for expressions (R52's native `<set>`: ×0.16 to ×0.20); a write-back
  cache in place of a crossing per access (tracked lists, R58's bound names).
- **The order of what matters.** A transaction: statements, the service call's own work, names and crossings in the
  body, the interpreter. A render: crossings per row, the host bodies they reach (URLs, row frames), the macro
  runtime's script, the interpreter.
- **Memory and speed meet at the worker.** A runtime belongs to a thread, and a thread waits through its round trips.
  With 16 request workers and a database 200 µs away, place#Order holds a worker 17 ms: about 950 a second at most,
  however many cores. More workers cost a runtime each (1.5 to 5 MB, R49); fewer round trips help both.

## 6. Round 61: the baseline

Nothing here has run. A release build at HEAD (fork ad56ffec), the machine quiet, results in the bench repository's
`rounds/r61/` and `work/r61/`; then fill §2's R61 column and refresh §3.

1. Every speed test of §4, two runs each, compared at the better: `entity_speed` (with its threads),
   `service_speed`, `tx_cache_speed`, `data_load_speed`, `xml_speed`, `definition_speed`, `startup_speed` and
   `js_speed` in full. js_speed against R59 and R60's tables tells what the fork's v0.5.0 merge did to the rows.
2. js_speed's thread rows (`JS_SPEED_ONLY=threads`) and `entity_speed`'s, in the quiet window R54 lacked (M4).
3. `screen_bench.py` over R53's five screens (Entities with `pageSize=3000`, Cache List, Cache Elements of
   `l10n.message`, Artifact Stats with `levels=3`, the System dashboard) in html, qvt and tui, with `perf stat`, then a
   `perf record` of Entities and Cache Elements in html and qvt with the render profile off, split by `layers.py`
   (M5). `compare_bodies.py` against R53's outputs.
4. `tools/mantle-ops/` in process (embedded Postgres) and on `moqui-pg18` at 200 µs: the nine operations' time, CPU
   and round trips by kind, against R54 and R60.
5. LoadRunner's order to cash on mr-marble at 10 and 32 users, against R60.
6. `MOQUI_SCRIPT_STATS_FILE` over `./moq test-apps`: the script heap's peaks against the gate of 73 MB (R52).
7. The process's resident size idle after start, and after the order to cash run, on jemalloc with its background
   threads (e69e6122), against R37. M7 then says what it is made of.

## 7. Open work, read against the code

Each item: what the code does now, and the row or gate that proves a change. None is measured unless it says so.

### 7.1 Measure

- **M5. A clean render profile.** Open: R54 waited on `perf_event_paranoid`. §6 step 3.
- **M7. A process memory census.** Open: no `tikv-jemalloc-ctl` or `mallctl` anywhere; the process shows only resident
  and peak size from `/proc` (`context/resources.rs`, the `process.memory.usage` gauge). jemalloc is the allocator
  (`crates/moqui/src/main.rs:24`) with background threads on Linux glibc since e69e6122; no decay is set. Read
  allocated, active, resident and retained, and a heap profile at idle and after 50 page loads, by subsystem:
  definitions, caches, code images and shared atoms, the script heaps, thread stacks, search.
- **M8. Moqui Java on the same flows.** LoadRunner runs order to cash on both servers (`--compare`); what is missing is
  M1's and M2's counts beside it, so a difference can be put on round trips or on CPU.
- **M9. The generated-actions cache's misses.** New. Bodies a definition owns are prepared on it (W1), but the cache
  of 4,096 texts and 32 MiB (`script/actions.rs:37`, a `BoundedMap` that drops the oldest quarter when full) still
  serves the rest (W19), and nothing counts its evictions or regenerations. Count them in the script statistics.

### 7.2 Weeding: the call's own work

- **W3. Parameters cloned into the service's frame.** Open. `run_inline` and `run_script` push a frame and clone each
  cleaned parameter into it (`service/call.rs:1610`, `1640`); a list or map clone is deep. They cannot simply move:
  `call_with` reads `cleaned` again after the body (the rollback registration, the commit copy, the post-service SECA,
  `run.finish`, the callbacks, the post-commit SECA; `call.rs:718` to `776`), and `ServiceFrame::push` borrows it. A
  frame that shares the values (an `Arc` per large value, or the frame lending them back at the end) is the design to
  settle. Rows: `call#Context`, `body#Large`.
- **W5, remainder; W18. SECA rules held by the call.** W5 took the allocation out (`plain_name`, a stack buffer), but
  each phase still looks twice (`has_rules`, then `run_seca_rules`), and each look goes through `eca_rules::current()`
  (`service/eca_rules.rs:118`) to `factory.extension()` (`context/factory.rs:779`): the factory's extensions mutex, a
  read lock and an `Arc` clone, about seven lock pairs a call. Take the rule set once a call, or keep it on the
  definition with a generation for reloads. Rows: noop#Inline; the thread rows (it is a process-wide lock).
- **W6, remainder.** The artifact statistics are 16 sharded locks keyed by foldhash (`telemetry/mod.rs:98`, `1121`),
  but the shard maps and `artifact_types` (`telemetry/mod.rs:368`, read on every pop) are std's SipHash maps.
- **W10, remainder.** The hot maps are on foldhash (`ValueMap`, the tracked values, `BoundedMap`, the engine's keys).
  About 280 lines naming a std `HashMap` or `HashSet` in moqui-core, 125 in moqui-entity and 26 in moqui-lib still take
  the default hasher; per D2 they move as they are touched, the hot paths first.
- **W19. Bodies still found by their text.** New. SECA conditions (`eval_condition_group`, `service/seca.rs:91`), stored
  ECA actions (`run_stored_actions`), screen statics (`screen/statics.rs:1439`), options' actions
  (`screen/sri/options.rs:169`) and the servlet's before-request actions run through `run_actions`, which hashes the
  whole XML text under one process-wide mutex. Prepare each on the definition that owns it, as W1 did for services,
  SECA actions and screens.
- **The telemetry record.** R60 made an unsampled span under an open root a record, made an SDK span only when the
  trace is kept (`telemetry/sdk.rs:237` `start_span`, `764` `materialize`). The record still holds a name `String`, a
  tracer and tracestate clone and its attributes, and `is_recording()` is true for it, so the artifact push still sets
  its attributes (`context/artifact.rs:150`). A record that keeps the artifact's interned name and builds attributes
  only at `materialize` would take most of that. Row: noop#Inline's allocations.

### 7.3 Round trips

- **S1, the rest.** The transaction cache by default (D3), the dbresource paths through the entity cache and the feed
  probe behind its savepoint are built (R57, R54, R60). Not started (nothing in the code):
  - **A find in a loop:** when a frame holds and a find by key misses for a key that came from a row of a list the
    frame read, read that key for the list's other rows in one statement (`= ANY`), into the frame's rows by key
    (TX D2). The census's `repeats_other_params` says what it would save: 10 of place#Order's 46.
  - **Reads sent together:** a find's row left on the wire until the script first reads it, so two finds wait once.
    A null check is a read, and errors move to the first read. 20 of place#Order's waited reads follow a read.
  - **A locking read and its write as one statement,** where a row read `for-update` is then updated.

  Gate: mantle-ops' round-trip column, and the nine operations at 200 µs.
- **F1.** Open. The email's message id is stored after the message (`notify/message.rs:1028`, a find then an update or
  create).
- **F2.** Changed: the job pass reads every lock in one `IN` query (`service/jobs.rs:410` `read_locks`, HL-020), and
  a run's end is one frame (`finish_records`, `jobs.rs:1718`). The claim, `holds_lock` and `create_run` are still
  frames of their own.
- **F3.** Open. Session start and login are two cache frames (`user/session.rs:2490`, `user/login.rs:2574`).
- **F5.** Open. `insert_touches` re-reads each touch that is not the primary and walks each alone
  (`moqui-entity/src/entity/load_feed/feed.rs:397`).
- **G5.** Open (G3, the old row on a held update's touch, is built). A held create of a row already in the database
  is caught only when a find loads that row (`entity/cache/hold.rs:391`). `save#DataGridChanges` is now a Rust service
  in a force-new frame of entity-auto calls, which the default leaves read-through, so it meets G5 only in census
  mode.
- **Not on the cache yet:** the alert rule's finish (`moqui-report/src/alert.rs:1271`, a locking read then a write a
  row); agent run events (`moqui-llm/src/run/events.rs:315`, an insert per event then the run); the `HttpSession`
  flush (`user/session.rs:2961`, a load and a merged write a session); the feed receiver's delete per pending row
  (`search/feed.rs:683`).
- **The cap and the batch.** Open. The hold's cap counts writes (`HOLD_CAP` 10,000, `entity/cache/tx.rs:193`), not
  bytes; the commit batch merges writes to the same row (`entity/cache/batch.rs:60`) and does not regroup creates of
  different rows across other writes.

### 7.4 Crossings and plans

- **S3a′. A definition handle at the call site.** `callXml` is one crossing (S3a) but resolves the service by name on
  every call (`script/host/service.rs:425` `call_xml`). Keep the definition at the site after its first run. Rows:
  call#Nested, loop#Calls.
- **S3b′. `entity-find` as one crossing.** `entity-find-one` with literal options is one `findOneXml` (S3b);
  `entity-find`, `entity-find-count` and the related finds are still `find().condition()...list()`
  (`runtime/components/base/framework/template/XmlActions.js:529`). Rows: a list find from actions, loop#Actions.
- **S3c. Action plans.** Open. `script/actions_set.rs` runs only bodies made entirely of simple `<set>`s. One parsed
  form of a body (set, if, iterate, the finds, service-call, return, messages, script), with *simple* expressions
  evaluated in Rust and the rest as compiled functions, fed to the script generator and to a native executor chosen
  per body. Its risk: a plan that enters the engine for every condition loses to one script for the body. Rows:
  iterate with if and set, loop#Actions, mantle-ops. S2 (built) left less for it: measure first.
- **S4a. The link's work once a column.** Open. `make_url_by_type` (`screen/urls.rs:857`) memoizes only the url-type.
  Per link it still evaluates the `parameter-map` as a nested script (`urls.rs:900`), reads each `<parameter>`, and
  `build_url_inline` runs `resolve_names_at` (`urls.rs:539`): a new `UrlInstance`, the screens' and the transition's
  parameters and the service's in-parameter names (a new `Vec` each call, `urls.rs:625`), each read from the context.
  `open_form_list` (`screen/sri/forms.rs:227`) prepares nothing per column. R53 found the map passed from script flat
  (§9); the gain is in resolving the names and parameters once a column.
- **S4b. Rows as templates with typed holes.** Not started. At generation, the mode's macros emit a row template:
  literal text, a field's value by kind with its format and escape, a URL by its plan, a condition on a field, and
  script parts for expressions. Rust fills it per row and enters the engine only for a script part. The markup stays
  in ScreenHtml.js, ScreenQvt.js and ScreenTui.js. Gate: `compare_bodies.py` and `JS_SPEED_DUMP`, whitespace between
  tags normalized for html and qvt (D5). Targets: Entities html 92 ms to 15; List html, 100 rows 8.3 ms to under 2.
- **W11. A form-list row copied.** Open. `form_map_frame` clones the fields and then puts the original in as
  `_formMap` (`screen/sri/forms.rs:211`); `form_list_row_frame` copies the held row out of the list (`forms.rs:644`);
  sub-rows do the same (`forms.rs:498`). `startFormListRow` takes the list's info map as a `Value`
  (`script/host/sri.rs:245`), converted whole on every row, where `list_id` reads only `id`. Goes with S4a.
- **W20. html starts each row twice.** New. A list that is not multi writes the hidden row forms in a first pass over
  the rows, each in a `startFormListRow` frame (`template/screen/ScreenHtml.js:1456`), then the table's rows
  (`ScreenHtml.js:1570`); a tree view adds a third pass (`ScreenHtml.js:1393`). W11's copies happen in each. Write the
  row form from the main pass, or build the hidden cells without a row frame.
- **The writes outside buffered rows.** A list buffers its rows only when every widget is a display, display-entity,
  link, hidden, ignored, label, image or set (`ScreenSupport.js:735`); one other widget turns it off for the list. The
  hidden row forms, the header form, the first, second and last rows, the header and `th` cells and the footer write
  one `sri.write` a piece. tui has no row buffer.
- **tui's `$plain`.** Open. `$scrub` is `JSON.stringify(value, $plain)` (`ScreenTui.js:36`, `47`): one replacer call a
  key and value, 8% of a tui list.

### 7.5 The engine

- **S5a. The host call's floor.** Open. About 560 instructions a call (the fork's `docs/embedding.md`), with no leaf
  registration in the fork (`core/src/embed.rs` `new_host_function`); mr-moqui's `leaf` means "runs without the lend",
  another thing. Target 200. Rows: 100 cache gets, 100 `nowTimestamp`.
- **S5b. A string argument read where it lies.** Open. `sri.write` takes its text through `Scope::arg_text`, which
  makes an owned `String` (`script/oxide/bind.rs:723`); the fork reads text in place only for an object's own
  properties (`visit_plain_own_text`). Fewer writes since R53's buffered rows, but still one copy each.
- **S5c. Inline-cache coverage.** Open. Only a function's first 255 property sites are cached (`FIELD_NO_SITE`, the
  fork's `core/src/vm/ic.rs:74`; unchanged by v0.5.0). M6's counters say whether generated units reach it.
- **S2′. Global sites after a bind.** New. R58's bound names are own properties of the global object, a dictionary in
  the fork; each define and delete bumps the global generation (the fork's `core/src/shape.rs:884`), so every global
  site (`ec`, `Object`) misses once after each bind and each unbind. This is the risk Profiling3's S2 named. An
  embedder generation of its own fixes it if M6 shows the misses.
- **S5d. A changed mark for tracked objects.** Open. A flush compares each tracked value in place
  (`script/oxide/tracked.rs` `flush_values`). Row: 10 noop calls with `itemList` tracked.
- **S5e. A profile-guided build.** Not tried. One experiment: the release binary built with a profile from js_speed and
  `screen_bench.py`, timed on both, with the build's cost.
- **S5f. Entity fields.** Open. A field read makes the name's text, clones the target, takes a lock and makes a new
  string (`script/oxide/names.rs:174`, `script/host/entities.rs:1490`). The write-back idea of R58 fits; M1's
  entity-field counts say whether it matters.
- **S5g. String payloads off malloc.** Open. A string's payload is a boxed slice (the fork's `core/src/heap/string.rs`).
  Only if M5 still shows the allocator near 10% of a render.
- **walk itemList's read side.** Open. `to_init` (`script/oxide/convert.rs:241`) makes each map's keys again, and the
  fork's `object_from` defines each property with a full descriptor. One shape per key list, as `JSON.parse` does,
  or reusing the previous map's keys when a list's maps share them.
- **Bare-name writes convert.** Open (R11). A write through the hook converts at once (`tracked.rs:243`); R58's
  bindings hide it after a name's fourth access, until a releasing flush.

### 7.6 Database and driver

- **MySQL:** no idle check before a quiet connection's use (Postgres has `check_quiet`); no deferred or multi-row
  writes in the commit batch, which sends one statement at a time on MySQL and SQLite (`moqui-drivers/src/mysql.rs`,
  `moqui-entity/src/driver.rs:120`). `create_values` writes multi-row inserts on both since 2026-11-25; the batch does
  not use it. The TLS roots are done.
- **Binary parameters** for integers, timestamps and numerics: only a `bytea` value is sent binary
  (`moqui-drivers/src/postgres.rs` `encode_param`).
- **A deferred statement with a bytes parameter** still prepares with a wait (`postgres.rs:529`); every other cold
  deferred statement goes out with its Parse (R18).
- **Poolers:** untested. Transaction pooling needs PgBouncer 1.21+ with `max_prepared_statements`.
- **SCRAM-SHA-256-PLUS** channel binding: hardening only (`moqui-drivers/src/pgwire.rs:619`).
- **Nested data records** go through an `MNode` per top-level element; only an element with no children takes
  `parse_flat` (`moqui-entity/src/entity/load_feed/xml.rs:143`).
- **Reads before write** in a load, for an entity that cannot upsert (audit-logged, status flows, feed entities, ECA
  rules; `entity/value.rs:1551` `upsert_fits`): a round trip each.
- **`./moq load` end to end:** its writes are well under 0.5 s of about 4.3 s (R7); the rest is not profiled.

### 7.7 Threads, startup and memory

- **Cached finds past two threads.** Open. Each lookup takes the slot map's read lock (`entity/cache.rs:2489`
  `read_meta`, `facade.rs:473`), as do the SQL shape and l10n caches; there is no per-thread memo of definition
  lookups (R7). The thread rows of §6 say how far it scales now.
- **S6.** W13 is built (a stack of idle waiters, the most recent woken first, `service/idle.rs`); the pools are 16 and
  22 (D6). After the baseline: `perf c2c` on what stops scaling, and the pool sizes from LoadRunner's flows.
- **A runtime's start** is 1.41 ms (R51). The fork's planned heap snapshots (its `docs/planned.md` §4) would make it a
  copy, and a cheaper start lets an idle runtime go sooner.
- **Startup:** a feed probe goes out with its savepoint and release (R54). Tables are checked and created one at a
  time on one connection (`moqui-entity` `meta.rs:548`, `743`); initdb runs on every first start (no template
  cluster); feed documents are indexed twice on a first start (`search/mod.rs:1421` starts the indexing without
  dropping the pending feed rows the load queued).
- **jemalloc's decay** for a quiet instance, now that background threads return memory while idle: after M7.

### 7.8 Carried from Profiling2, read more briefly

Smaller items of Profiling2 §4 and §5. Each was looked for in the code; none has a row of its own yet.
- **Early flushes and census failures** (TX §Census 2 and 5): the services whose view reads of their own writes flush,
  and `pack#Shipment`; under census mode `Units store#UnitConversion`, the `BasicCommsEncrypted` poll and Chat search.
  Not run since Census 9. AssetServices' `no-tx-cache` services are gone: no service declares `no-tx-cache` now. A
  census run (`MOQUI_TX_CACHE_EVERYWHERE=true` over the suites) after §6 says which are left.
- **The cache's later rounds** (TX §Later rounds): append-only entities always to the commit batch, and REST calls'
  own transactions. Not built.
- **The fork's tier 2 leftovers:** `JSON.parse` still parses UTF-16 throughout (the fork's `core/src/builtins/json.rs`),
  with no in-place Latin-1 scan or key plans; the regexp's lazy loops are still split loops, and zipp's failed-run skip
  is not done (v0.5.0 added a search planner and possessive class repeats); the value heap does not compact.
- **The dispatch loop** (Profiling2 tier 3): upstream v0.5.0 brought call plans, in which a read-only method forwarder
  can finish without a frame, and fused branches (the fork's `docs/performance/execution.md`). The fused pairs,
  frameless leaf calls, `typeof x === "lit"` and `x == null` ideas are to be read again against them, after M5.
- **The code store** (F1 step 3): the process store's byte cap, and when a text counts as one-off.
- **A short compile** (an expression from new text ×2.24, R31): not measured since F4.
- **Allocation leftovers** (R15 to R30): `Value::clone` in the maps built to call services, OpenTelemetry attribute-set
  hashing (W6 memoized the artifact attributes per thread), span names copied, a data-feed touch's two `String`s,
  script object keys and strings one copy each (R18). Read them again in §6's profiles before working on any.
- **Tests:** day-keyed snapshots on a rebuilt binary, and why `test-apps` once kept a binary older than its sources
  (R30).

## 8. Order

1. **The baseline,** §6, with M5. One round (R61).
2. **The small certain work:** W3, W18, W19 with M9, W20, W11, the telemetry record. Each on its rows.
3. **S4a, then S4b:** the render's lever (R59).
4. **S1's candidates,** each sized by the census's counts first.
5. **M7,** and what it shows.
6. **S3a′, S3b′, then S3c,** sized by what is left.
7. **S5** as the measurements say: S2′ and S5c from M6, S5g from M5, S5e at any time.

Each item is proved locally on its rows and tests, then committed; the Sweep, the Mantle runs and the full suites are
for an acceptance.

## 9. Not to do, and measured and dropped

Not to do:
- **A JIT, or another engine for its JIT** (§5). Look again only if `run_at` passes 40% of a workload that matters.
- **A new expression language.** S3c's simple expressions are a subset of JavaScript evaluated two ways.
- **Hot Mantle services rewritten in Rust** before the operation profile says where their time goes.
- **A generational collector:** collection is 3 to 5% of a render.

Measured and dropped (do not retry):

| Idea | What it showed | Proof |
|---|---|---|
| Hold deferred writes until 8 KB is buffered | 0 to 14% slower | R5 |
| COPY through a staging table | saves nothing; direct COPY saves 40% only for rows known to be new | R7 |
| Write an entity's whole column list to batch seed rows | clears the fields a record leaves out | R-Next 3 |
| A statement cache of 100 | re-prepares; it is 256 | R6 |
| `indexOf` in place of a regex in the screen macros | slower | R12 |
| Rust services taking their parameters by value | moves the copy only | R18 |
| A QuickJS context per nesting depth | little saved | R28 |
| Snapshots of the helpers | not possible in QuickJS | R10 |
| Chunked (paged) arenas | objects occupy 40 of 46 chunks; 10 to 15% back for an indirection on every access | R44 |
| A runtime's start slack given back (`shrink_to_fit`) | measured, dropped | R45 |
| Inline small strings | 2% at most: seven inline bytes would take 14% of a qvt render's short concatenations | R46 |
| A smaller static code cache (2 MiB, 1 MiB of source) | more transient compiles; peak 116 → 141 MB at 1 MiB | R49 |
| An idle release after 2 s or 10 s | releases almost nothing in the suites | R49 |
| zipp itself as the engine | one host channel, no re-entry, no shared code, 2 to 6.6 times QuickJS's memory | Zipp §1 |
| `codegen-units = 1` plus thin LTO | ×0.988 on the screen rows over one codegen unit alone; a rebuild after a moqui-core edit 12% slower | R50 |
| `ROPE_MIN` 128 or 256 (from 64) | neutral to worse on every row | R50 |
| zipp's regex engine, WTF-8 strings, its object layout, a thread that frees large payloads, a `"prefix"+int` cache | not taken | Zipp §4 |
| Java's `knownLocked` shortcut; Java's stale view reads | not kept, by design | TX D4 |
| `UrlInstance` getters and `sri.isAnchorLink` as leaves (no lend) | instructions flat on every screen | R53 |
| A link's `parameter-map` evaluated in the unit and passed to `makeUrlByType` | flat: the nested script costs what the inline code does | R53 |

"R-Next 3" is archive/Profiling.md's Next steps, item 3; "Zipp" is archive/Script-Engine-Zipp-Ideas.md.

## 10. Decisions

In force (the user, 2026-11-10, with Round 60's results; the full text is in
[Profiling3 §9](archive/Profiling3.md#9-decisions-and-open-questions)):
- **D1.** `ec.resource.expand` localizes, `expandNoL10n` does not; a `<set value>` and Java's other GString texts expand
  with no localization (R55, W14).
- **D2.** foldhash for our maps, the hot paths first, the rest as they are touched.
- **D3.** The transaction cache on by default for XML-actions and script services with no transaction attribute,
  called with no cache option and no new transaction (`service/call.rs:792` `base_transaction`,
  `service-facade@tx-cache`); Rust, native and entity-auto services and force-new calls keep their definition's.
- **D4.** Anything of high value to mr-moqui is fair for the fork; upstream taking it is a plus, not the test. No
  upstream issue or pull request without asking.
- **D5.** Row templates need not be byte-equal to today's output; whitespace is kept where it is content.
- **D6.** The pool sizes are tuned as load testing goes on: 16 request and 22 service workers, database pools of 90
  since R60.

Open:
- **Q1. A joined frame turned to holding.** With D3 on, an XML or script service that joins a frame with the cache off
  turns that frame to holding for the rest of its life (`moqui-entity/src/transaction/manager.rs:1221`, as Java's
  `initTransactionCache`), which is TX's G9 for every default service, not only those marked `cache`. The comment on
  `base_transaction` (`service/call.rs:786`) says a joined transaction keeps its own mode. Both suites pass with it so
  (R60). To decide: the comment fixed to say what happens, or a default-cache call that joins leaves the frame's mode
  as it is, and only an explicit `cache` turns it.

## 11. Behaviour changes

[Profiling2 §7](archive/Profiling2.md#7-behaviour-changes-to-know) is the list of what callers see differently from
the transaction cache, the Postgres driver, services, data and resources, and the script engine, up to R60. Add to it
here what a round from R61 changes.

## 12. Known flaky tests

Each fails under a full run's load and passes alone, unless it says otherwise.
- `service::coverage::tests::calls_are_counted_only_between_enable_and_finish` (`service/coverage.rs`): a process-wide
  recorder (R29).
- `tarpit_locks_and_check_views_are_read_once_until_a_lock_is_written` (`user/authz_tests.rs`): a process-static
  authorization generation (R22, R25, R28).
- moqui-host's `xmpp_clients_sign_in_chat_with_the_web_page_the_archive_upload_publish_and_resume`
  (`tests/it/xmpp.rs`): "not in time" (R29).
- moqui-host's `a_call_on_two_nodes_carries_media_both_ways_and_changes_a_layer_at_the_leg_node`
  (`tests/it/rtc/cascade.rs`): the leg node past its start timeout (R60).
- moqui-git's `mirror_fetches_and_opted_in_writes_raise_events` (`src/server/tests.rs`) and
  `the_tree_refs_compare_and_merge_methods_through_services` (`src/server/hosting_tests.rs`): timing (R48, R49).
- moqui-host's `the_index_follows_reloads_and_extensions` (`tests/it/devaide.rs`): a restart re-read 9 files (R53;
  again at the fork's v0.5.0 move).
- mr-boss's `WorkCenters` load of a released operation: intermittent (R22 to R49).
- mr-mantle's `SupportAssignment` round robin: fails alone too ("Customer Service is not set up for Assignment Spec
  Org"), from the Customer Service P5 work of 2026-11-05; a look outside performance (R48).
- Contacts, Consent and CustomerServiceAccess (state from earlier specs), ShopCart and SupportAccess
  (`record#Attempt`'s rate limit), `ProductsMethods` (its budget): R23, R25.
- mr-boss's `Resources` team planner on a Sunday evening in the Americas: the spec's `monday()` is the next day's week
  (R50).
- `AccountingCollections` and `SupportCases` after 23:00 local time; the day-keyed snapshots (R30) likely fix them
  (R28).

## 13. Sources

- **[archive/Profiling2.md](archive/Profiling2.md):** Rounds 50 to 60, the earlier headline numbers, the behaviour
  changes, and its own sources (the archived logs).
- **[archive/Profiling3.md](archive/Profiling3.md):** the second reading of 2026-11-10, Profiling3's items in full,
  the decisions' text, and its sources (the Mantle census of R48, the action bodies' sizes).
- **quickjs-oxide-bench** (`../quickjs-oxide-bench`): `rounds/r53` to `rounds/r60` (the screens, the Mantle operations
  in process and at 200 µs, the weeding tables, the load runs); `rounds/upstream-0.5` (the v0.5.0 merge's probes);
  `sweeps/upstream-0.5-final`.
- **The fork** (`../quickjs-oxide` at ad56ffec): `docs/embedding.md` (the host call's steps), `docs/heap.md`,
  `docs/performance/execution.md`, `docs/planned.md`.
- **[MantleUSL-Performance-Audit](MantleUSL-Performance-Audit.md)** and
  **[MantleUSL-Execution-Benchmark-Plan](MantleUSL-Execution-Benchmark-Plan.md):** the loop counts and the execution
  methods S3c draws on.
- **[Performance](Performance.md)** (the targets) and **[Performance-Summary](Performance-Summary.md)** (the digest).
- **This file's reading of the code** (2026-12-05, mr-moqui 1fa5797f): §7's `file:line`s, the conf and instrument
  names of §4, and the items new here (W18 to W20, M9, S2′, S3a′, S3b′, Q1).
