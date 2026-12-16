# Merged model baseline

Run at the MR root with Python 3.10+, the release binary and the checkouts from
[revisions.txt](../revisions.txt). Choose a new output directory on each run so the
reference exports survive a comparison. The command opens no database.

```sh
model="$scripts/model"   # this checkout's scripts, run in the pinned worktree (../README.md)
out=target/data-model/model/replay
python3 "$model/export.py" --out "$out"
(cd "$out" && sha256sum --check "$model/SHA256SUMS")
```

Pass `--binary PATH` or `--java PATH` to change the defaults of `target/release/moqui`
and `../moqui`. The tracked checksums cover these three generated JSON files.

| File | Components | Tables | Views | Fields on tables | Declared indexes |
|---|---|---:|---:|---:|---:|
| framework.json | MR base and dev | 663 | 63 | 7,442 | 437 |
| apps.json | MR base, addon, dev and test | 1,529 | 424 | 18,240 | 1,097 |
| java.json | Java framework, base and add-on components | 575 | 331 | 4,941 | 108 |

The exporter runs `moqui autodoc` and [a custom template](Entity.fancy) against the linked
model. Each file contains `entities` by full name, `sourceFiles` with SHA-256 hashes of the
entity XML, and `dialects` for postgres, mysql8 and mysql. The exporter checks the entity
and view names against both the source files and the facade. It also checks ordered keys,
index fields, relationship targets and SQL type coverage.

The model keeps ordered fields, column names, primary keys, declared indexes, explicit
relationships and their key mappings, extension locations and expanded view field names.
For example, only the MR apps export adds Mantle's `partyId` to `moqui.security.UserAccount`.
The dialect dictionaries resolve type overrides against the default SQL types. Column
replacements precede identifier folding. Use the [catalog capture](../catalog.py) for
actual SQL constraints and generated indexes.

Java's legacy configuration includes properties MR rejects. The exporter stages its
component descriptors and entity directories, then uses MR's `autodoc --java` with
MR-specific file loads removed from a temporary boot configuration. This captures the
Java sources as linked by MR. SQL mappings come from Java's own default configuration.
The Java PostgreSQL snapshot in Step 3 checks the real source data separately.
