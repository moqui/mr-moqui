# Data model comparison inputs

Reproduce [Step 1](../../Data-Model-Review.md#9-next-steps) at the pinned [revisions](revisions.txt), before changing
the model. Run from the MR root with the sibling Java checkout, the maximal release build, Python 3.10+ and Docker.
The revision list records an existing edit to Java's moqui-cups PrintServices.xml. It is outside the entity inputs.
The release binary, raw exports, databases and logs stay under the ignored `target/data-model/` on the capture machine.

1. Run `bash plans/data-model-review/baseline/revisions.sh` and compare the output with the revision list. The prefix
   `java-runtime:` identifies repositories relative to the sibling Java runtime.
   The first digest is the binary itself. When testing older writers, retain a copy of the binary and its original
   component files. A rebuilt binary can differ in digest even at the same revision.
2. Follow [Merged model baseline](model/README.md) for the three linked JSON files and SQL type dictionaries.
3. Run `python3 plans/data-model-review/baseline/catalog.py`. The first line is the new capture directory.
   The runner uses a disposable Docker server on loopback per component set and dialect. It loads seed, seed-initial
   and install with foreign keys enabled, then stops the server. A load error makes the command fail after saving
   the observed catalogs. Check each runtime's `load.log` before using them.
4. Run `python3 plans/data-model-review/baseline/verify.py MODEL_DIR CATALOG_DIR` on the two output directories.
   This checks the pinned hashes and compares tables, model columns and ordered primary keys, allowing only the
   missing localization table recorded below. It excludes the non-SQL logging fixture and PostgreSQL search schema.
   The [catalog hashes](catalog.sha256) include search tables. A matching hash reproduces the original state,
   including its defects.
5. Repeat the [five SQL workloads](workloads/README.md) on the application set with embedded PostgreSQL.

## Physical catalogs

Each sorted TSV contains columns, constraints and indexes. PostgreSQL records the schema, table, ordinal or name,
and the column or full definition, followed by type, required flag and default for columns. MySQL records each
key part with its ordinal, including index uniqueness and foreign key targets. See [the queries](catalog.py).
Each set has a transactional database and a separate content database with nine tables.

| Docker image | Configuration | Framework tables | Application set tables |
|---|---|---:|---:|
| postgres:18 | postgres | 653 | 1,519 |
| mysql:8 | mysql8 | 652 | 1,518 |
| mariadb:11.4 | mysql | 652 | 1,518 |

The counts above are transactional model tables. The image digests from Docker are

```text
postgres@sha256:edb0c08dc33befd0262ab3b5cf1c4f3f8cfd8b09e88c05b45adee29d6761ddb6
mysql@sha256:76f0358884cb92d9a086d24e5671c38048d3fef40f2588703d73eb55392d6b69
mariadb@sha256:250e1609e93c0e6aecf64bfbab2d84d5e89d2481540fe77447ff6c855c3b1873
```

## Differences already present

- PostgreSQL loaded 4,637 framework records and 21,203 with applications. The application catalog lacks the
  declared `SMITHY_GROUP_PARTY(siteId, partyId)` index. The table itself has the same name.
- **MySQL and MariaDB loads are partial.** Both reject `LocalizedEntityField` with error 1071. Three 255-character
  columns and a 63-character locale at four bytes per character exceed InnoDB's 3,072-byte key limit.
  Error 1406 affects `ARTIFACT_NAME` and `PK_TEXT` during framework loads and also `EFFECTS_NOTE` and
  `IDEMPOTENCY_NOTE` with applications. Other files then fail foreign key checks. Both report 3,038 loaded
  records for the framework and 10,606 with applications.
- In both application MySQL catalogs, `UserInvitationParty` covers `ORGANIZATION_PARTY_ID`. The relationship for
  `PARTY_ID` lacks its own constraint. MariaDB also reports error 1005 for that duplicate name.
