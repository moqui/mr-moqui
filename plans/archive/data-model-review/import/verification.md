# Grant conversion and clean import verification

The [baseline](../baseline/README.md) pins the original model and catalog inputs. The
[rehearsal](README.md) gives the commands for rebuilding the disposable source and targets.
The conclusions here cover the five selected tables in the [inventory](../../../../scripts/data-model/inventory.tsv).
Production conversion, other domains, external content and cutover remain separate work.

## Source and identities

Java loaded 8,275 seed, initial and install records, 31 Example demo records and seven synthetic records
through its loader. It reported an unavailable Elastic cluster during startup. Search was offline and
the proof read only PostgreSQL. After adding the large history and audit rows, the frozen database held
208,677 rows across 574 tables. The Java entity without SQL storage had no physical table.
The original source dump's SHA-256 is in the [release run record](restart.json). The dump stays private.

The [grant validator](../grant_seeds.py) matched 1,783 declarations to 1,733 installed period IDs across
51 files. Two test fixtures are counted separately. An edit to a date preserves its ID. A new period uses
a new ID, including a return after a gap. The upper bound of each effective period is exclusive.
The PostgreSQL contention test checks competing first grants, date edits, touching periods, reversals,
overlap in a transaction and long permission names. Security tests exercise the stored row on ID-only
changes to privileged memberships and sealed permissions, including ending and deleting them.
Revocation checks run after the commit. Deleting and recreating a membership must not restore its previous
location-sharing rights.

## Recovery

1. The import deliberately stopped after committing 2,048 login rows. All 2,048 corresponding journal entries
   were still pending. The first target then resumed without creating duplicate logins.
2. A missing group rejected two memberships and one permission. One audit record waited for its membership.
   The other audit record, the factor, the matching permission seed and all 200,017 login records proceeded.
3. Supplying the missing group and retrying reconciled all previously failed or blocked records.
   The independent target used the same key map, its own checkpoints and the complete reference data.
4. Each target reconciled 200,024 identities, including one existing seed, and excluded 41 rows within the
   five tables. The journal held 400,048 successful outcomes, 82 explicit exclusions and zero unresolved
   rows. Both targets agreed with the source projections and with each other after two seed reloads each.
5. The checks included original keys and business identities, a deleted subject with no live grant, history
   stamps including a null, the encrypted factor under its new key, no login password column, the three single
   primary keys, both group foreign keys and no unvalidated constraints. The first new membership and grant
   IDs were each 900011. The first new login ID was 2000001.

**What the proof's mapper does not cover.** The mapper (`crates/moqui-tools/src/etl/snapshot/proof.rs`) is written
for this synthetic snapshot: it assigns fixed IDs to the grant rows it knows by their start times, resolves audit
history only for the one start time the fixture uses, and gives the deleted subject a placeholder. It proves resume,
journaling, reconciliation and the writer's checks, not a general mapping. The synthetic source also has no
overlapping Java periods of one group and subject, which Java's date key allowed and the new grant writer refuses. A
production mapping must look the period up by the whole former key and merge or flag overlapping legacy periods
before it writes them.

The [release timings](restart.json) include process startup, database startup and shutdown for each command.
Concurrent tests affected elapsed time. The journal size is its final SQLite file size. The proof measures
recovery behavior on the synthetic snapshot and does not estimate a production cutover window.

## PostgreSQL workloads

Both fresh PostgreSQL 18.6 runs matched every [baseline](../baseline/workloads/measurements.json) projection
hash, call count, row count and sample count. The arrows compare the baseline with the [first run](measurements.json).
The [second run](measurements-repeat.json) used another fresh database. The [method](../baseline/workloads/README.md)
covers SQL only. It excludes application logic, network time and commit time. Read times are milliseconds per
workload across 20 cold and 40 warm samples. Cold starts with empty database buffers and may use the OS cache.

| Read | Calls | Rows | Cold median | Cold p95 | Warm median | Warm p95 |
|---|---:|---:|---:|---:|---:|---:|
| Authorization | 1 | 2000 | 0.8815 → 0.7185 | 0.998 → 0.757 | 0.4175 → 0.1255 | 0.642 → 0.136 |
| Quote pricing | 1 | 100 | 0.7975 → 0.7925 | 0.942 → 0.865 | 0.076 → 0.06 | 0.1 → 0.092 |
| Organization list | 1 | 50 | 1.1115 → 1.0665 | 1.256 → 1.317 | 0.171 → 0.1585 | 0.251 → 0.224 |
| Approval inbox | 2 | 200, 50 | 2.605 → 2.4385 | 3.004 → 2.567 | 1.0945 → 0.966 | 1.464 → 1.104 |
| Delivery recovery | 1 | 50 | 0.801 → 0.743 | 0.938 → 0.8 | 0.1665 → 0.148 | 0.27 → 0.163 |

| Table | Rows | Insert ms | WAL bytes | Index bytes | Index growth |
|---|---:|---:|---:|---:|---:|
| `user_group_member` | 10001 | 49.372 → 86.753 | 2583015 → 4607485 | 696320 → 1769472 | 663552 → 1703936 |
| `product_price` | 10000 | 158.736 → 148.891 | 8496525 → 8496525 | 1212416 → 1212416 | 1122304 → 1122304 |
| `invoice` | 10000 | 266.773 → 201.357 | 14947636 → 14947636 | 2097152 → 2097152 | 1925120 → 1925120 |
| `people_approval` | 10000 | 62.299 → 59.207 | 4485798 → 4485798 | 745472 → 745472 | 704512 → 704512 |
| `notification_message` | 10000 | 25.343 → 22.736 | 2784471 → 2784471 | 466944 → 466944 | 450560 → 450560 |
| `notification_message_user` | 10000 | 61.782 → 60.478 | 3799638 → 3799638 | 1105920 → 1105920 | 1073152 → 1073152 |
| `message_delivery` | 10000 | 98.612 → 93.22 | 8084149 → 8084149 | 1933312 → 1933312 | 1851392 → 1851392 |

Each insert adds 10,000 rows. Index growth is in bytes. Only the authorization plan changed. A bitmap scan
using `ugm_user_period` replaced the sequential scan. Warm median time for 2,000 memberships fell from
0.4175 ms to 0.1255 and 0.1215 ms. The cost of keeping the period primary key, unique business key and
user lookup index is visible on writes. The membership batch took 86.753 and 94.422 ms, up from 49.372 ms.
Both runs generated 78% more write-ahead log bytes and used 2.54 times the prior index space.

The organization list's cold p95 rose from 1.256 to 1.317 and 1.321 ms. Its plan was unchanged.
Delivery recovery's warm p95 varied from 0.163 to 0.272 ms against 0.270 ms originally. The other six
tables had identical WAL and index sizes to baseline. These samples cannot establish the cause of small
timing differences on unchanged plans.

## The whole rehearsal on a real Java database (December 16)

Step 9's rehearsal (`./moq import-rehearsal`, [Database.md](../../../../docs/tools/Database.md#the-import-rehearsal)) ran
against a Java Moqui database built from `../moqui` (framework `bcc4aca6`, mantle-udm `f53aba9`, mantle-usl `3fa07c6`,
SimpleScreens, PopCommerce, MarbleERP, HiveMind) on PostgreSQL 18: its seed and demo data, then mantle-usl's own test
suite run against it to make real orders, invoices, payments, shipments and postings (19 orders, 22 invoices, 24
payments, 16 shipments, 89 ledger transactions; 37,376 rows in 270 tables), in UTC with Java's default entity
crypt key. Every one of the 45 sets ran into two MR targets with every component, one target interrupted after each
set's first page and resumed, the other straight. Result: PASS, report `target/import-rehearsal/20261216-112812`.

| Measure | Value |
|---|---:|
| Whole rehearsal | 134 s |
| Restart time, all resumed runs / the longest set | 30.0 s / 3.6 s |
| Peak space, source copy, key maps and both targets | 727 MB |
| Tables changed by the import, alike on both targets (every column and stamp; sealed fields by presence) | 208 |

Reconciliation against the source: every active grant has a target row; payments match (24, USD 52,649.14);
invoices 21 of 22 and Retail's ledger 82 of 84 transactions, the difference being the one invoice held for review
(`invoice_direction_conflict`) with its application and posting. What is left for review is the source's own facts
and the operator's decisions: 32 prices (24 store-wide, 8 with parties; their 33 order lines import with the price
empty and the Java id kept in the journal), 6 BOMs and their lines with no quantity unit, 2 work efforts with no
internal owner and their 6 parties, that invoice, 1 grant of the sealed `GROOVY_SHELL_WEB` permission, 5 contacts
(overlapping an installed period or a consent to review), 3 gateway configurations whose Java logins differ from the
target's installed ones, 1 sync artifact of a Java-only group, and the audit history waiting on those rows.
