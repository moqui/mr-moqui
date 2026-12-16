# Data model comparison inputs

Reproduce [Step 1](../../Data-Model-Review.md#9-next-steps) at the pinned [revisions](revisions.txt), before changing
the model. These scripts came after the pinned MR revision, so run them from this checkout against a worktree of the
pin: each reads the checkout in the current directory.

```sh
scripts="$PWD/plans/archive/data-model-review/baseline"   # in this checkout
git worktree add ../mr-baseline <MR revision from revisions.txt>   # and each component at its pinned revision
cd ../mr-baseline && ./moq build   # the maximal release build, target/release/moqui
```

Then run the commands below in the worktree's root, with `$scripts` in place of `plans/archive/data-model-review/baseline`,
the sibling Java checkout, Python 3.10+ and Docker. The revision list records an existing edit to Java's moqui-cups
PrintServices.xml. It is outside the entity inputs. The release binary, raw exports, databases and logs stay under the
ignored `target/data-model/` of the worktree. The recorded results are in [results.md](results.md).

1. Run `bash plans/archive/data-model-review/baseline/revisions.sh` and compare the output with the revision list. The prefix
   `java-runtime:` identifies repositories relative to the sibling Java runtime.
   The first digest is the binary itself. When testing older writers, retain a copy of the binary and its original
   component files. A rebuilt binary can differ in digest even at the same revision.
2. Follow [Merged model baseline](model/README.md) for the three linked JSON files and SQL type dictionaries.
3. Run `python3 plans/archive/data-model-review/baseline/catalog.py`. The first line is the new capture directory.
   The runner uses a disposable Docker server on loopback per component set and dialect. It loads seed, seed-initial
   and install with foreign keys enabled, then stops the server. A load error makes the command fail after saving
   the observed catalogs. Check each runtime's `load.log` before using them.
4. Run `python3 plans/archive/data-model-review/baseline/verify.py MODEL_DIR CATALOG_DIR` on the two output directories.
   This checks the pinned hashes and compares tables, model columns and ordered primary keys, allowing only the
   missing localization table recorded in [results.md](results.md). It excludes the non-SQL logging fixture and PostgreSQL search schema.
   The [catalog hashes](catalog.sha256) include search tables. A matching hash reproduces the original state,
   including its defects.
5. Repeat the [five SQL workloads](workloads/README.md) on the application set with embedded PostgreSQL.

## Physical catalogs

Each sorted TSV contains columns, constraints and indexes. PostgreSQL records the schema, table, ordinal or name,
and the column or full definition, followed by type, required flag and default for columns. MySQL records each
key part with its ordinal, including index uniqueness and foreign key targets. See [the queries](catalog.py).
Each set has a transactional database and a separate content database with nine tables.
The images are pinned by digest in [catalog.py](catalog.py).
