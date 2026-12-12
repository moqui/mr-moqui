# moqui-ml-api

OpenAI's API for the built-in engine's models, implemented once for the server's gateway
([Gateway](../../docs/ai/Gateway.md), `crates/moqui-llm/src/gateway`) and the helper's serve mode
([Candle-Vulkan](../../plans/Candle-Vulkan.md) §6): requests read into engine-neutral structs, the engine's events
written back as the API's answers, and tool calls read out of a model's text. No candle, Burn or gemm, no framework
crate and no transport: the caller parses HTTP, keeps its own keys, quotas and logs, and runs the engine.

- `src/request.rs`: a Chat Completions, Responses, embeddings or speech body checked against its allowlist into a
  `Request` (`prepare`), and the output limit asked for and set.
- `src/chat.rs`: a chat request read into an `Ask` (the messages a chat script takes, tools, tool choice, response
  schema, sampling) within the bounds (`MAX_MESSAGES`, `MAX_PROMPT_CHARS`, `MAX_TOOLS`, ...), and the local protocol's
  chat body (`body`).
- `src/answer.rs`: the engine's `Event`s shaped into the reply (`Shaper`) and written as Chat Completions' message or
  chunks and Responses' output or events (`chat_whole`, `ChatChunks`, `ResponseEvents`).
- `src/audio.rs`: a transcription form's parts (the caller parses the form) and a speech request checked, the audio's
  type by its bytes, and a transcript written as OpenAI's JSON or text.
- `src/embeddings.rs`, `src/rerank.rs`, `src/models.rs`: embeddings read and written, rerank in the shape llama.cpp's
  server and vLLM serve, the model list.
- `src/tool_text.rs`: `ToolText`, a chat model's text read into text, reasoning and tool calls per template family as
  it streams (`<tool_call>` JSON, Qwen's XML, Llama 3's JSON).
- `src/script.rs`: a chat script's `generate` read as the reply: its tokens through `ToolText` for the model's tool
  format (`ScriptText`), the calls' ids, its answer's usage and finish (`Generated`, `finish_of`); the server's local
  protocol (moqui-llm `local::chat`) and the helper's serve mode both read it so.
- Refusals are `ApiError`s: a status and OpenAI's `{"error": {...}}`.

## Test

```sh
cargo test -p moqui-ml-api
cargo test -p moqui-llm --lib gateway   # the gateway on it, end to end on the fake engine
```

`scripts/check-packages.sh` holds its tree to no candle, Burn or gemm and no framework crate.
