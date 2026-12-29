# How to write a fast bulk import

This page tells how to import many rows from a file (for example an uploaded SQLite file) in a short time. It gives
the measured costs, the APIs to use, a short example, and the rules for batches, background jobs, progress and
transaction time.

Contents: [1 where the time goes](#1-where-the-time-goes) · [2 the apis](#2-the-apis) · [3 example](#3-example) ·
[4 batches](#4-batches) · [5 background jobs](#5-background-jobs) · [6 progress](#6-progress) ·
[7 transaction time](#7-transaction-time) · [8 measure](#8-measure) · [9 checklist](#9-checklist)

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
| The whole import (18 batches) | 107.6 s | 77–80 s | Both |

What is left after these changes:

- **One find for each row.** A batch of 300 rows runs about 19,000 SQL statements. Each takes 0.1–0.5 ms. Most are
  finds that ask if a record is already there.
- **Writes are not the problem.** The transaction cache holds the writes of a transaction and sends them at commit.
  The data feed rows are written in groups at commit too.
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
- Limits: `maxRows` (1,000,000 rows in all the queries), `maxBytes` (1 GiB for each file), `maxResultBytes` (256 MiB
  for the rows of all the queries), `timeoutSeconds` (60). A `LIKE` or `GLOB` pattern may have 1,000 bytes.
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

## 7. Transaction time

- The default transaction timeout is 60 s. A data load gives each file 600 s ([Run-Deploy](../Run-Deploy.md)).
- A service can set its own limit with `transaction-timeout="600"`, and a call with `transactionTimeout(seconds)`.
- 600 s is a limit, not a target. Keep each batch to a few seconds. Then the import holds no locks for long and its
  status stays current.
- A script outside a transaction has its own limit (`script-timeout`, see
  [JS-Service-Scripts](JS-Service-Scripts.md)).

## 8. Measure

Turn on the statement statistics and run one batch:

```sh
moqui_conf__entity_facade__query_stats=true ./moq test my-component --spec ImportProfile
```

In the spec, call `ec.entity.clearQueryStats()` before the batch. After it, read
`ec.entity.getQueryStatsList("-totalTime", "", "")`. Add up `hitCount` and `totalTime` (µs) by statement verb and
entity. The statement with the most hits is usually a find for each row that one find for the batch can replace.

## 9. Checklist

- [ ] The file is read with `readSqlite` (or another native reader), with only the columns the import uses.
- [ ] A kept file is read by its location, not as bytes in the script.
- [ ] Each batch has its own transaction and can run again.
- [ ] Each lookup is one find for the batch.
- [ ] The import runs on a worker (`ec.service.async()`) and writes its progress after each batch.
- [ ] The kept file is removed when the job ends.
- [ ] One batch is measured with the statement statistics.
