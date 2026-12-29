# Vector Search

Finding by meaning with stored embeddings on Postgres and `pgvector`: the extension in the embedded Postgres, the
embeddings of search documents, and the `vector` entity field with its `nearest` find. The embedding model is the
built-in engine's (Qwen3-Embedding-0.6B by default, [Built-In-Models.md](../ai/Built-In-Models.md)) or any embedder the
conf names. Everything on this page is off until a conf turns it on, and absent where `pgvector` is not installed.

| Part | Where it stores vectors | Turned on by |
|---|---|---|
| Search documents | The search store's document tables (`search-facade`) | `<semantic enabled="true" .../>` |
| Entity fields | Columns beside the entity's own table | A field of `type="vector"` and an `embedding-profile` |
| Ctrl+F by meaning | Nowhere: texts are ranked in memory | [Semantic-Find.md](../ui/Semantic-Find.md) |

## pgvector

Vector search needs Postgres with the `pgvector` extension, version 0.8 or later (filtered nearest searches use its
iterative index scans). On MySQL, SQLite and a Postgres without the extension the features on this page are absent:
searches are lexical, a `nearest` find is an error that says so, and `ec.entity.vectorStatus` answers not available so
a screen can hide the action. There is no in-memory substitute.

**Embedded Postgres.** `./moq build` builds `pgvector` (the version `PGVECTOR_VERSION` in `.cargo/config.toml` pins,
at the commit `scripts/pg-payload.sh` pins) against the embedded Postgres archive and embeds it in the binary; the
embedded install unpacks it over the Postgres install, marked as a trusted extension, so the server's role, which is no
superuser, can create it. It needs a C compiler and `make` on the build machine (`nmake` 14 or later and MSVC's
`INCLUDE`/`LIB` on Windows; `scripts/pg-payload.sh` finds `nmake` in the Visual Studio install when it is not on `PATH`,
and loads `vcvars64.bat` when `INCLUDE` is unset), and `git` to fetch the source once.

| Setting | Effect |
|---|---|
| `MOQUI_PGVECTOR=0` | Build without it. The embedded Postgres then has no vector search |
| `MOQUI_PGVECTOR_ARCHIVE` | The built archive to embed (one built elsewhere), or where to build it |
| `MOQUI_PGVECTOR_SRC` | A source directory or `tar.gz` to build from, with no network |
| `scripts/pg-payload.sh pgvector` | Build the archive now; `pgvector-path` prints where it is kept |

The archive is for the platform it was built on. A source release carries the pinned source, and an offline build
builds it from there. A failed `pgvector` build is a warning, and the server is built without vector search.

**An external Postgres.** Install the extension's package for the server's Postgres version (for example
`postgresql-18-pgvector`). The framework runs `CREATE EXTENSION IF NOT EXISTS vector` itself when the database offers
the extension, which needs a role allowed to create it; otherwise an administrator runs it once per database.

`pgvector` is under the PostgreSQL License, which permits embedding and redistribution with its notice.

## Embedders

Search uses local models by default. Set `allow-remote="true"` on `search-facade/semantic` only if the provider
may receive user queries, ranked text and the contents of every indexed document type. This includes scheduled
and manual embedding jobs. A blocked remote model leaves lexical search available. Entity profiles have their
own independent permission.

An embedder turns text into a vector. A conf names one by `embedder`:

| `embedder` | What it is |
|---|---|
| `llm` | The model bound to the `llm-facade`'s `embed` feature: the built-in engine's model, or a gateway endpoint |
| `llm:<model id>` | A named `llm-facade` model |
| `hash` | A development embedder with no model: words hashed into buckets. For tests only |

Queries and documents are embedded differently where the model wants it: a query gets the model's query instruction
(for Qwen3, an instruction line before the text), a document does not. `query-prefix` and `document-prefix` replace
them. Text longer than `max-chars` (2000 by default) is cut off there: one vector per row or document, no chunks.

`dimensions` must be what the embedder returns, unless `shorten="true"`: then the vector is cut to `dimensions` and
normalized again, which is how a model trained for it (Qwen3 is) gives 256 or 512 dimensions for large tables at some
cost in quality. `representation` is `halfvec` (16-bit floats, the default, indexed up to 4000 dimensions) or `vector`
(32-bit, indexed up to 2000).

The framework stamps derived vectors with the model signature, document prefix and text limit. The signature
includes the built-in model revision when available. Entity fields also record the ordered list of source fields.
A change to any of these inputs excludes old vectors from matching and queues them for the next fill.
Applications manage the meaning and compatibility of the vectors they supply.

## Search documents

```xml
<search-facade>
    <semantic enabled="true" embedder="llm" dimensions="1024" representation="halfvec"/>
</search-facade>
```

With this, on a search store that has `pgvector`, the seeded job `embed_PendingDocuments_frequent` embeds documents as
they are indexed or changed (`org.moqui.search.SearchServices.embed#PendingDocuments`; `get#EmbeddingBacklog` says how
many wait and the current stamp). With `allow-remote` and a model outside this server, documents wait and searches go by words
while the server has a [guarded account](../ai/Guarded-Accounts.md). A changed `dimensions` or `representation` changes the vector column in place and the
documents are embedded again.

`search#DataDocuments` takes `retrieval`: `lexical` (the default) finds by the words of `queryString`; `hybrid` also
finds by meaning and fuses the two rankings. `hybrid` falls back to lexical when semantic search is off or the request
has `orderByFields`, so a caller may always ask for it. `retrievalText` is the text to find by meaning when
`queryString` has query syntax in it. Chat message search and drive file search take a `retrieval` parameter of their
own and pass it on; the command palette's wiki page results and the help article search of support requests ask for
`hybrid`.

## The vector entity field

```xml
<entity entity-name="Product" package="mantle.product">
    <field name="productId" type="id" is-pk="true"/>
    <field name="productName" type="text-medium"/>
    <field name="description" type="text-long"/>
    <!-- the framework fills it from these fields -->
    <field name="embedding" type="vector" embed-from="productName,description"/>
    <!-- the application fills it -->
    <field name="imageVector" type="vector" embed-profile="images"/>
</entity>
```

| Attribute | Meaning |
|---|---|
| `type="vector"` | The entity says only that; the size and model are the profile's |
| `embed-from` | Fields of this entity whose text the framework embeds, joined by a line break. Without it the application sets the vector |
| `embed-profile` | The `embedding-profile` of the conf to use; `default` when not given |
| `vector-index` | `hnsw` (the default) or `none` for a small table that is scanned |

A vector field is not a field of the entity's values. No select reads it, no create, update or store writes it, and it
is not in entity caches, forms, exports, the entity REST API, the audit log or data documents. It is reached only
through the fill job, `setVector` and `nearest`. It is for a plain entity, not a view entity.

**Columns.** On Postgres with `pgvector`, the table check that adds missing columns also adds four columns per vector
field beside the table's own: the vector (`<COLUMN>`, the profile's type such as `halfvec(1024)`), the stamp it was
made under (`<COLUMN>_MODEL`), the row's `lastUpdatedStamp` when it was made (`<COLUMN>_AT`) and a hash of the embedded
text (`<COLUMN>_HASH`); and an HNSW index, an index on the stamp, and for a framework-filled field a partial index on
the rows that wait. The framework marks the columns it creates with PostgreSQL column comments. It refuses
overlapping names and leaves unrecognized columns untouched.

The framework checks column names for overlap and marks all four columns with ownership comments. A partial
set, missing comments or a change between application and framework ownership requires explicit migration.
Inspect those columns before migrating. The framework leaves them in place.

When the profile's `dimensions` or `representation` changes, the framework can rebuild its own `embed-from`
columns and queue every row again. For application-supplied vectors the existing values stay in place.
The field reports that it needs explicit migration and refuses reads and writes through the vector API.
Restore the previous profile to regain access, or create a separate field with the new profile, repopulate it
from the application's source, verify the results and switch consumers before retiring the old one.

**Profiles.** The conf says how vectors are made:

```xml
<entity-facade>
    <embedding-profile name="default" embedder="llm" dimensions="1024"/>
    <embedding-profile name="large-table" embedder="llm" dimensions="512" shorten="true"/>
    <embedding-profile name="hosted" embedder="llm:some-model" dimensions="1536" allow-remote="true"/>
</entity-facade>
```

| Attribute | Default | Meaning |
|---|---|---|
| `name` | | What a field's `embed-profile` names |
| `embedder` | The `search-facade` embedder | See Embedders |
| `dimensions` | 1024 | The vector's length |
| `representation` | `halfvec` | Or `vector` |
| `distance` | `cosine` | The only one for now |
| `shorten` | `false` | Cut the model's vector to `dimensions` |
| `allow-remote` | `false` | Let this profile send row text to an embedder that is not on this server |
| `max-chars` | 2000 | Where a row's text is cut off |
| `query-prefix`, `document-prefix` | The model's | Text put before a query or a row's text |

With no `default` profile in the conf there is one of 1024 dimensions, `halfvec`, with the search facade's embedder.
Entity vectors use local embedders only: a profile whose embedder calls out of the server (a gateway endpoint) is
refused at start, with an error in the log, unless it says `allow-remote="true"`, because a row's text would leave the
server. Even then nothing is sent while the server has a [guarded account](../ai/Guarded-Accounts.md): the rows wait, and a find
or a write by text is an error that says so. A profile that is not well formed stops startup. A changed profile takes a restart.

**The fill job.** The seeded job `embed_PendingVectors_frequent` runs
`org.moqui.EntityServices.embed#PendingVectors` every two minutes: for each framework-filled field that is available,
the rows never embedded or written since their vector was made, then the rows embedded under another stamp. A row
whose text is the same as when it was embedded costs no model call; a row with no text is stored without a vector and
is left out of nearest finds; a row the model fails on is marked and tried again when it is next written. The job
touches none of the row's own fields, its `lastUpdatedStamp`, the audit log or the caches, each batch commits by
itself, and no row is locked while the model works. Between a write and the job's next run a row is found by its old
vector. `get#VectorFields` lists the fields with their status and how many rows wait.

**Application-filled fields.** `ec.entity.setVector(entityName, pk, fieldName, value)` sets the vector of one row:
`value` is an array of numbers of the profile's length, text to embed with the profile's embedder, or `null` to clear
it. It needs update authorization on the entity, runs in the caller's transaction, returns whether the row was there,
and is refused on a field that has `embed-from`.

## Nearest finds

A `nearest` part makes an entity find answer the rows nearest to a text or a vector, nearest first, among the rows the
find's conditions and the caller's authorization filters allow.

```xml
<entity-find entity-name="mantle.product.Product" list="productList">
    <econdition field-name="productTypeEnumId" value="PtAsset"/>
    <nearest field="embedding" text-from="queryText" limit="20" min-score="0.5" score-list="scoreList"/>
</entity-find>
```

```js
const find = ec.entity.find("mantle.product.Product")
    .condition("productTypeEnumId", "PtAsset")
    .nearest("embedding", {text: queryText, limit: 20, minScore: 0.5});
const productList = find.list();
const scoreList = find.nearestScores();   // cosine similarity of each row, in the rows' order
```

```rust
let (rows, scores) = facade
    .find("mantle.product.Product")?
    .eq("productTypeEnumId", Value::string("PtAsset"))
    .nearest(NearestQuery {
        field: "embedding".to_string(),
        input: NearestInput::Text(query),
        limit: Some(20),
        min_score: Some(0.5),
    })
    .nearest_list()?;
```

| Option | Meaning |
|---|---|
| `text` / `text-from` | Text the profile embeds as a query. Empty text answers no rows |
| `vector` / `vector-from` | A vector of the profile's length, in place of text |
| `limit` | The most rows: 10 when not given, 1000 at most |
| `minScore` / `min-score` | The least cosine similarity a row may have (1 is the same direction) |
| `score-list` | In XML actions, the name of a list that gets the scores |

In a script `nearest(field, text)` and `nearest(field, [numbers])` are the short forms. A nearest find has its own
order and limit, so it refuses `orderBy`, `offset`, distinct, having, `forUpdate`, a cached find, `count`, `one`, an
iterator, and in XML actions `search-form-inputs`, `limit-range` and `limit-view`. It reads the database directly:
rows a transaction cache holds unwritten are not seen, and it cannot run in a simulation.

On a framework-filled field only rows embedded under the current stamp are compared, so a model change never mixes
vectors of two models. On an application-filled field every row that has a vector is.

**Whether it can be used.** `ec.entity.vectorStatus(entityName, fieldName)` answers
`{available, reason, profile, dimensions, frameworkFilled, embedsText}`: a screen shows a "similar" action only when
`available` (and `embedsText`, for a find by text). `ec.entity.vectorFields()` lists every vector field that way. The
reasons are a database that is not Postgres, no `pgvector`, a profile that is not in the conf, and a column that could
not be made. A `nearest` find or `setVector` on a field that is not available is an error with the same reason.

## Script functions

| Function | Does |
|---|---|
| `ec.entity.vectorStatus(entityName, fieldName)` | The status of one field |
| `ec.entity.vectorFields()` | The status of every vector field |
| `ec.entity.setVector(entityName, pk, fieldName, value)` | Set or clear an application-filled vector |
| `ec.entity.embedPendingVectors({entityName, fieldName, limit})` | One round of the fill job; what the service calls |
| `ec.entity.vectorBacklog({entityName, fieldName})` | How many rows wait |
| `find.nearest(fieldName, options)` | The nearest part of a find |
| `find.nearestScores()` | The scores of the last `list()` of a nearest find |

## Limits

- One vector per row. Long text is cut at `max-chars`; there are no chunks.
- Cosine distance only.
- A stale row is found by its old vector until the job has embedded it again.
- `vector-index` changed from `hnsw` to `none` leaves the existing index in place.
- A gateway model replaced under the same name may have no revision information. Rename the model or change
  `document-prefix` to queue a fresh fill.
- The new script functions are not on the allow-list of the screen preview's host paths.

## Verify with a local model

With the local ML helper built, the catalog files for Qwen3-Embedding-0.6B in
`runtime/models/qwen3-embedding-0.6b` and pgvector embedded, run the three opt-in measurements with

```sh
cargo test -p moqui-host --test it -- qwen_search_ --ignored --nocapture --test-threads=1
```

Set `MOQUI_ML_HELPER` to the helper executable when it lives outside the build directory. Each test uses
a temporary database and reports the loaded model, device allocation, fill times and query rankings.
The four examples catch a missing semantic branch. Use representative data before choosing dimensions.
