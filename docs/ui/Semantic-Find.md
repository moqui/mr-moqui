# Semantic find

Ctrl+F (Cmd+F on a Mac) on a page that turns it on opens a find bar that finds sentences by meaning. The browser's find
matches only the exact words typed. This find also finds a sentence that means what was typed but has other words, or
has the same words in other places. It highlights the exact text of each match and scrolls to it.

## Where it is on

The `/qapps` shell loads `MoquiFind.js` for a signed-in user only where an embedding model is set up
(`ec.search.hasEmbedder()`, `QvtConfig.js` `findByMeaning`); elsewhere Ctrl+F stays the browser's own find. A page that
turns it on attaches it to its text when `moqui.find` is there: BOSS's Knowledge reader attaches it to the page it shows.

**Permission.** The search embedder must be local unless `search-facade/semantic` explicitly sets
`allow-remote="true"`. That permission includes scheduled indexing of stored documents.

**What goes to the model.** The embedder is whatever `search-facade semantic` names (below), which may be a remote
endpoint. The find sends it the sentences of the text it is attached to (a Knowledge page the user reads) and what the user
types; BOSS's Knowledge search (the framework's `search#WikiPages` with `retrieval: hybrid`) sends it the words of each
search. Set up a local model, or an endpoint you trust with that text, before turning semantic search on.

## Turn it on in an app

Include the script and attach it to the element that holds the text:

```html
<script defer src="/js/MoquiFind.js"></script>
<script>
  document.addEventListener("DOMContentLoaded", () => moqui.find.attach({ root: "#content" }));
</script>
```

| Option | Default | What it does |
|---|---|---|
| `root` | the body | The element, or a selector, whose text is searched. One given that is not on the page when the key is pressed is no text: nothing is sent and Ctrl+F stays the browser's |
| `ignore` | none | A selector of elements whose text is not searched |
| `url` | `/find/rank` | The transition that ranks the sentences |
| `keys` | `Mod+F` | The key that opens the bar. `Mod` is Ctrl, or Cmd on a Mac |
| `limit` | 10 | Matches shown |
| `token` | `moqui.sessionToken` | A function that gives the CSRF token |

`attach` returns `{open(query), close(), search(query), detach()}`.

## Use the bar

| Key | What it does |
|---|---|
| Ctrl+F | Opens the bar. Selected text becomes the query |
| Typing | Searches after a 300 ms pause |
| Enter, Shift+Enter | Next and previous match |
| Esc | Closes the bar |
| Ctrl+F in the bar | Opens the browser's own find |

The list under the input shows the matches, best first. Click one to go to it.

## How it works

1. `MoquiFind.js` cuts the text of `root` into sentences. A sentence ends at `.`, `!` or `?` before a space, at a block
   element or a `br`, and at a line break where line breaks show (a `pre`). Script, style, form fields, hidden elements
   and the bar are left out. Each sentence keeps a DOM Range over its exact text.
2. When the bar opens, the script posts the sentences with an empty query. The server embeds them and keeps the
   vectors in memory, so a search then embeds only the query.
3. A search posts `{query, texts, limit}` to `/find/rank` (`webroot/find.xml`). The transition calls
   `org.moqui.search.SearchServices.rank#Texts`, which calls `ec.search.rankTexts` (`crates/moqui-core/src/search/rank.rs`).
4. A sentence's score is 0.8 × its cosine to the query plus 0.2 × the share of the query's words it has. A sentence
   with all the words typed is ahead of one that only means the same.
5. With no embedding model the transition answers 503. The bar then finds the sentences that have half or more of the
   words of three letters or more, the ones with more of them first, and says that it finds by words.

## Configure the model

The ranking uses the search facade's embedder, the model bound to the `embed` feature. A small model is enough.

### The built-in model

The server runs Qwen3-Embedding-0.6B itself, on the built-in engine's `local` endpoint
([Built-in models](../ai/Built-In-Models.md)), with no other service to run. Download its files once (about 1.2 GB,
Apache-2.0) into the runtime's `models/`:

```sh
moqui models fetch qwen3-embedding-0.6b
```

Then bind the feature to it and turn the semantic search on:

```xml
<llm-facade>
    <model id="embed" endpoint="local" name="qwen3-embedding-0.6b"/>
    <bind feature="embed" model="embed"/>
</llm-facade>
<search-facade>
    <semantic enabled="true" embedder="llm" dimensions="1024"
            query-prefix="Instruct: Given a web search query, retrieve relevant passages that answer the query&#10;Query:"
            document-prefix=""/>
</search-facade>
```

The model's `name` is its id in the framework's model catalog. Its vectors have 1024 dimensions, the setting's
default. The query prefix is the instruction the model was trained with (the catalog entry has it), and a document has
none; the newline in it is `&#10;` in XML. A binding row (System › LLM and Agents › Models) does the same as the conf
above. Until the files are downloaded the embedder answers that the model is not downloaded, the bar finds by words,
and System's home lists the feature under "Needs attention". With `ml@download="auto"` the server fetches the files
itself at the first use.

### An external server

Any OpenAI-compatible embeddings endpoint works the same way, such as `llama-server` from llama.cpp with
Qwen3-Embedding-0.6B in GGUF:

```sh
llama-server -m Qwen3-Embedding-0.6B-Q8_0.gguf --embedding --pooling last -c 8192 -ub 8192 -b 8192 --port 18291
```

```xml
<llm-facade>
    <endpoint id="embed" url="http://127.0.0.1:18291" local="true"/>
    <model id="embed" endpoint="embed" name="qwen3-embedding"/>
    <bind feature="embed" model="embed"/>
</llm-facade>
```

with the same `search-facade` settings. `query-prefix` and `document-prefix` are the instructions the model was
trained with. Use the ones of your model, and its dimensions. Without them a model ranks worse: in a test page of 107
sentences, the sentence wanted was first with the prefixes and fifth without them for Qwen3-Embedding-0.6B. See
[the LLM embedder](../ai/Gateway.md#the-llm-embedder).

`semantic enabled="true"` on the Postgres backend also tries `CREATE EXTENSION vector`. Without pgvector, stored
semantic search stays off and a warning says so; the find still works, because it stores nothing.
Stored vectors, the job that fills them and the `vector` entity field are in
[Vector-Search.md](../data/Vector-Search.md).

## Test

`moqui test-client webroot --offline` runs `test/client/MoquiFind.spec.js`: the sentence cutting, the ranges, the word
find, and the bar over a stub of `/find/rank`. `cargo test -p moqui-core --lib search::rank` tests the ranking and the
vector cache.
