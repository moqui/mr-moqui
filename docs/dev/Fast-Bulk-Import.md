# How to write a fast bulk import

This page tells how to import many rows from a file (for example an uploaded SQLite file) in a short time. It gives
the measured costs, the APIs to use, a short example, and the rules for batches, background jobs, progress and
transaction time.

Contents: [1 where the time goes](#1-where-the-time-goes) · [2 the apis](#2-the-apis) · [3 example](#3-example) ·
[4 batches](#4-batches) · [5 background jobs](#5-background-jobs) · [6 progress](#6-progress) ·
[7 the commit](#7-the-commit) · [8 transaction time](#8-transaction-time) · [9 measure](#9-measure) ·
[10 checklist](#10-checklist)

## 1. Where the time goes

These numbers come from one import of an uploaded SQLite file (18 MB, with a write-ahead log). The file has 12,800
rows in its main table. The import keeps 5,365 of them, in 18 batches of 300. Each kept row writes about 10 records.
A release build ran it on one desktop computer.

| Part | Before | After | What changed |
|---|---|---|---|
| Read the file and count the rows of its 20 tables | 5,151 ms | 102 ms | `ec.resource.readSqlite` in place of a file reader written in JavaScript |
| Read the rows to import, at upload | 2,635 ms | 326 ms | The same |
| Read the rows to import, in each batch | 2,500–2,800 ms | about 250 ms | The same |
| HTTP GETs of remote image locations, all batches | 10,316 | 0 | `getLocationReference` of an `http(s)` location sends no GET until it is read |
| The whole import (18 batches) | 107.6 s | 77–80 s | The three changes above |
| SQL statements of the whole import | 346,107 | 195,470 | One find for each batch in place of one find for each row ([4 batches](#4-batches)) |
| The whole import | 77.3 s | 50.2 s | The same |
| The data feed at commit, all batches | about 29 s | about 4 s | The framework reads the related rows of all the writes of a commit together ([7 commit](#7-the-commit)) |
| The whole import | 50.2 s | 24.3 s | The data feed change and `transaction="cache"` on the batch service |

What is left after these changes (about 1.35 s for each batch):

- **The script itself** takes about 0.7 s of each batch. About 0.2 s of it reads the file again.
- **The inserts** take about 0.4 s of each batch. A batch writes about 1,500 records, 1,150 audit log rows and the
  data feed rows. The database does this work.
- **The data feed** takes about 0.2 s of each commit. See [7 the commit](#7-the-commit).
- **Parsing in JavaScript is slow and big.** A file reader written in JavaScript took about 2.5 s for each pass over
  the file. It also hit the script heap limit (64 MiB) when two passes held their rows at the same time.

## 2. The APIs

| API | Use it to |
|---|---|
| `ec.resource.readSqlite(source, options)` | Read rows from a SQLite file with SQL, in native code ([JS-Core-API](JS-Core-API.md#ecresource)) |
| `ec.service.sync().name(...).requireNewTransaction(true).call()` | Run one batch in a transaction of its own |
| `ec.service.async().name(...).call()` | Start the import on a service worker and answer the request at once |
| `ec.entity.find(...).condition(field, "in", list)` | Get the records of a whole batch with one find |
| `ec.entity.getQueryStatsList(...)`, `ec.entity.clearQueryStats()` | Count the SQL statements of a batch and their time |

`readSqlite` details:

- `source` is a location, a `Uint8Array`, an uploaded file or a stream. `options.wal` is the write-ahead log, in the
  same forms. Use a location for a file you keep on the server: then its bytes do not go into the script heap.
- `options.queries` is `{key: sql}` or `{key: {sql, params}}`. The result is
  `{tables: [{name, type, sql}], userVersion, results: {key: rows}}`. A row is an object by column name.
- Values: INTEGER is a number (an integer past 2^53 is its digits as a string). REAL is a number. TEXT is a string.
  BLOB is a `Uint8Array`. NULL is `null`.
- The file is copied to a new private directory under `runtime/tmp/private`. It is read there, and the copy is
  removed when the call ends. The source file does not change.
- Only statements that read can run. A statement that writes, attaches a database or sets a pragma value is refused.
- Limits: `maxRows` (1,000,000 rows in all the queries), `maxBytes` (1 GiB for each file), `timeoutSeconds` (60).
- A file that is not a SQLite database gives the error "the file is not a SQLite database".

Select only the columns you use. Each column of each row becomes a script value, so `SELECT *` costs more. To read a
file from an older version of its app, ask for the columns first:

```js
const shape = ec.resource.readSqlite(location, { queries: { columns:
    "SELECT m.name AS t, p.name AS c FROM sqlite_schema m JOIN pragma_table_info(m.name) p WHERE m.type = 'table'" } })
```

## 3. Example

The service below reads one batch of an uploaded file of orders. It writes each order that is not there yet.

```js
// the rows of the file, 300 from `from`; the file was kept at `location` when it was uploaded
const read = ec.resource.readSqlite(location, { wal: walLocation, queries: {
    orders: { sql: "SELECT id, customer, total, placed FROM orders ORDER BY id LIMIT ? OFFSET ?", params: [300, from] }
} })
const rows = read.results.orders
// one find for the whole batch, not one for each row
const ids = rows.map(row => "IMP_" + row.id)
const have = new Set(ec.entity.find("example.Order").condition("orderId", "in", ids).selectField("orderId").list()
    .map(order => order.orderId))
for (const row of rows) {
    if (have.has("IMP_" + row.id)) continue
    ec.entity.makeValue("example.Order").setAll({ orderId: "IMP_" + row.id, customerName: row.customer,
        grandTotal: row.total, placedDate: row.placed }).create()
}
next = rows.length < 300 ? null : from + 300
```

## 4. Batches

- Put each batch in its own transaction: call the batch service with `requireNewTransaction(true)`. A failure then
  rolls back one batch, not the whole import, and each commit stays small.
- Keep a batch small enough to end well inside its transaction time. 300 rows that write about 10 records each take
  3–6 s.
- Make a batch safe to run again. Find the records that are already there and skip them. Then a failed import can
  start again from the last batch that committed.
- Get the lookups of a batch with one find each (`condition(field, "in", ids)`). Keep the results in a `Map` or a
  `Set` for the batch. Do not run one find for each row.
- Do the work that needs all the rows (for example lists that point to rows of earlier batches) in the last batch.
- Give the batch service `transaction="cache"`. The transaction cache holds the writes and sends them as multi-row
  inserts. A find in the batch sees the held writes. In the measured import, this cut each batch from 1.65 s to
  1.35 s.

## 5. Background jobs

A request must not wait for an import of many thousand rows. Do this:

1. In the request, check the file and read only what you show at once (for example the row counts).
2. Keep the file at a server location, for example `runtime://tmp/import/<userId>/data.db`.
3. Write a status (see [6 progress](#6-progress)) with the state `queued`.
4. Start the job: `ec.service.async().name("example.ImportServices.run#Import").call()`.
5. The job calls the batch service for each batch, then removes the kept file.

`ec.service.async()` checks the caller's authorization when it queues the call. The worker runs the service as the
caller's user (`authUsername`), with authorization off, so the job writes as the user who started it. The job service
itself can use `transaction="ignore"`: each batch has its own transaction.

## 6. Progress

- After each batch, write the status: `{state, total, done, counts, error, startedDate, updatedDate, endedDate}`.
  A small JSON file at the job's location is enough (`getLocationReference(location).putText(JSON.stringify(status))`).
- Give the page a service that reads the status. The page asks again while the state is `queued` or `running`.
- At the end, set the state to `done` or `failed` with the error text. Remove the kept file in both cases.
- Do not start a second import while one is `running` and its `updatedDate` is recent.

## 7. The commit

At commit, two framework parts add work for each written record. Know what they cost.

**The data feed.** A write of an entity that a data document uses adds a `DataFeedPending` row at commit. For a write
of the document's primary entity, the framework takes the document id from the written values. For a write of a
related entity, it must find the primary records: it reads the written row again, then follows the relationships back
to the primary entity.

- The framework does this for all the writes of a commit together. It reads the rows of each entity with one query for
  each 200 keys. It follows each relationship step with one query for each 200 keys. A key that one document reads
  serves all the other documents of the commit.
- Before this change, it ran these queries for each write. In the measured import, that was about 29 s of 50 s.
- You do not have to change your import for this. But many documents on the entities you write still cost one query
  for each relationship step of each document, in each commit. Bigger batches share these queries over more rows.
- A data load can turn the feed off (`disableDataFeed`). Do not do that for an import that users must find with
  search: the records then are not indexed.

**The audit log.** A field with `enable-audit-log` adds an `EntityAuditLog` row for each write that sets it. In the
measured import, that was about 20,800 rows, more than one for each record.

- The only documented way to turn the audit log off is the data loader option `disableAuditLog`. A service or a script
  has no way to do it.
- Keep the audit log for an import of user data. Its rows record the first value of each audited field, who set it
  and when. The history screens and tools read these rows.

## 8. Transaction time

- The default transaction timeout is 60 s. A data load gives each file 600 s ([Run-Deploy](../Run-Deploy.md)).
- A service can set its own limit with `transaction-timeout="600"`, and a call with `transactionTimeout(seconds)`.
- 600 s is a limit, not a target. Keep each batch to a few seconds. Then the import holds no locks for long and its
  status stays current.
- A script outside a transaction has its own limit (`script-timeout`, see
  [JS-Service-Scripts](JS-Service-Scripts.md)).

## 9. Measure

Turn on the statement statistics and run one batch:

```sh
moqui_conf__entity_facade__query_stats=true ./moq test my-component --spec ImportProfile
```

In the spec, call `ec.entity.clearQueryStats()` before the batch. After it, read
`ec.entity.getQueryStatsList("-totalTime", "", "")`. Add up `hitCount` and `totalTime` (µs) by statement verb and
entity. The statement with the most hits is usually a find for each row that one find for the batch can replace.

## 10. Checklist

- [ ] The file is read with `readSqlite` (or another native reader), with only the columns the import uses.
- [ ] A kept file is read by its location, not as bytes in the script.
- [ ] Each batch has its own transaction and can run again.
- [ ] Each lookup is one find for the batch.
- [ ] The batch service has `transaction="cache"`.
- [ ] The import runs on a worker (`ec.service.async()`) and writes its progress after each batch.
- [ ] The kept file is removed when the job ends.
- [ ] One batch is measured with the statement statistics.
