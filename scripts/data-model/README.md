# Data model scripts

The tools for importing a Moqui Java database and for checking an older release's writers, kept from the
[data model review](../../plans/archive/Data-Model-Review.md). Run them from the repository root; each refuses a
`moqui` binary that is not this checkout's (`binary.py`). Guides: [Database tools, Offline snapshot
import](../../docs/tools/Database.md#offline-snapshot-import), [Moqui-Java-Migration](../../docs/dev/Moqui-Java-Migration.md)
and [Build-Test, Entity compatibility](../../docs/Build-Test.md#entity-compatibility).

| File | What it is | Run by |
|---|---|---|
| `Rehearsal.py` | The whole import rehearsal: every set of the registry into two clean targets, one interrupted and resumed, compared and reconciled | `./moq import-rehearsal` |
| `JavaSchema.py` | The empty Java schema from a Java checkout's entity definitions (`target/data-model/java`) | `Rehearsal.py --empty-schema`, the import evidence |
| `compatibility.py` | The older writers' check: a prior release's binary writes beside this one on one database | `./moq old-writers`, `./moq release-test` |
| `java.py` | A disposable Java Moqui source in a PostgreSQL container: `init`, `seed`, `fixtures`, `freeze`, `inventory`, `query`, `stop` | by hand; the clean import test |
| `dispositions.py`, `inventory.tsv` | Each Java table's disposition and reason, and the inventory `java.py inventory` writes with it | `Rehearsal.py`; a moqui-tools test reads `dispositions.py` |
| `binary.py`, `postgres_single.py` | Shared: the binary's check, and statements on a runtime's embedded PostgreSQL in single-user mode | the scripts here and the import evidence's drivers |

The import evidence's drivers and fixtures are in
[crates/moqui-host/tests/fixtures/import](../../crates/moqui-host/tests/fixtures/import/README.md).

## A Java source

`java.py` needs Linux or macOS with Docker, PostgreSQL 18's image, Python 3, Java 21 and the sibling Java checkout
(`../moqui`) with its built `moqui.war` and PostgreSQL JDBC driver. It makes a new private directory at
`target/data-model/java`; keep an earlier source elsewhere before running `init` again. Its settings, logs and dump
are private: never commit them.

```sh
python3 scripts/data-model/java.py init
python3 scripts/data-model/java.py seed
python3 scripts/data-model/java.py fixtures
python3 scripts/data-model/java.py freeze
python3 scripts/data-model/java.py inventory
diff -u scripts/data-model/inventory.tsv target/data-model/java/inventory.tsv
python3 scripts/data-model/java.py stop
```
