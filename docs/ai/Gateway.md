# The LLM gateway and the LLM embedder

Moqui passes model calls of internal tools and scripts through to its configured models at `/llm/v1`, an
OpenAI-compatible API: the callers use their own keys, Moqui adds the central key, checks the quotas and logs the usage
as it does for its agents. The same configured models make embeddings for semantic search and the skill retrieval (the
LLM embedder). The design is [plans/archive/LLM-A2A-Assist.md](../../plans/archive/LLM-A2A-Assist.md) (4.17, 4.2, D10, 4.19). As of Oct
22, 2026 (13.13 built).

The code: `crates/moqui-llm/src/gateway/mod.rs` (routes, auth, aliases, admission, the pass-through),
`crates/moqui-ml-api` (OpenAI's API as the built-in engine's models speak it, which the helper's serve mode shares
([Candle-Vulkan](../../plans/archive/Candle-Vulkan.md) §6): the allowlists and the reading of requests, the writing of answers
and streams, the reading of tool calls from a model's text), `crates/moqui-llm/src/embed.rs` (embeddings and
`LlmEmbedder`), the host adapter
`crates/moqui-host/src/llm/gateway.rs`, and the embedder choice in `crates/moqui-host/src/search.rs`. Tests: the unit
tests in both core files, and `crates/moqui-host/tests/it/gateway.rs` (over HTTP on embedded Postgres against a fake
model server on loopback, and the official OpenAI Python client, below).

## Turning it on

The gateway is off by default; while it is off everything under `/llm/v1` answers 404.

```xml
<llm-facade>
    <gateway enabled="false" require-client="true" timeout-seconds="300">
        <alias name="fast" model="local-qwen"/>
        <alias name="default" feature="assist"/>
    </gateway>
</llm-facade>
```

- `moqui_conf__llm_facade__gateway__enabled=true` turns it on. `timeout-seconds` is how long one call may take in all.
- **Aliases** are the model names callers use: `model` names a model of the registry (System › LLM › Models), `feature`
  a feature whose binding (with its fallback and its reasoning level) the alias follows. `LlmModelAlias` rows (`alias`,
  `modelId` or `featureId`) replace a conf alias of the same name, and `disabled="Y"` turns one off. A conf that lists
  aliases replaces the earlier conf's. A script's `ec.llm` calls take them too, also with the gateway off
  ([From a service's script](#from-a-services-script)). A request whose `model` is not an alias the caller may use is 404
  `model_not_found`; nothing is sent.
- A caller needs the `LlmGatewayUse` permission and, for its credential, an `LlmApiClient` row (System › LLM › Gateway,
  `store#LlmApiClient`) that names it (`loginKey`, kept as the hash a `UserLoginKey` is stored under, or
  `appPasswordId`), of the same user, not disabled, with `gateway` in `scopes`. An app password, made for `ai`
  (or before app passwords had a scope), always needs one; an account's login key needs one with `require-client` (the default). The row of the credential with
  the gateway scope is the one used (rows for A2A or MCP are not); `store#LlmApiClient` refuses a second gateway row
  for a credential, and two found are refused as ambiguous. The client's `allowedAliases` (empty for all) narrow the
  aliases, and its `dailyTokens`, `dailyCost` and `requestsPerMinute` apply on top of the user's own limits (a client
  cannot raise what its user may use). `lastUsedDate` is noted at most once a minute.

A key for the gateway alone (`create#UserScopedKey`, `UserLoginKey.scope` `gateway`; `/rest/s1/moqui/hosting/gatewayKey`)
opens the gateway as its user's login key does, and nothing else: a dev instance's Connect writes one into its `.env`
in place of the account's key (docs/Run-Deploy.md). It is its own client: `require-client` does not ask an
`LlmApiClient` of it, since its user made it for the gateway, it opens nothing else, and the user's `LlmGatewayUse` and
quota still apply (an admin could not make a row for it anyway, without the key). An `LlmApiClient` that names it
(`loginKey`) still applies its aliases and limits; revoking the key (`revoke#UserDeviceKey`) or the permission ends it.
`require-client` stays for the account's own key, which opens everything.

### Serving one model from several helpers

Pair the machines in [Helpers](../interfaces/Ml-Helper.md#pairing-with-a-managing-server) and configure
the same catalog model on each. Point the gateway alias or feature at the discovered model (`mh-` and
the catalog ID for short names). Keep that binding when adding or disabling machines. The manager
authenticates to a member with its inference key. Clients keep their usual gateway credentials.

Use the same context length on all copies where possible. Discovery sets the registered model's
context window when it first creates the model. After adding or resizing a copy, check that
the registered window fits the smallest enabled copy. A retry can reach any eligible member.

Lower numerical priorities run first among members with room. A stable `prompt_cache_key` keeps
a conversation on a preferred machine, weighted by the pool settings and scoped to the caller.
A busy machine can yield to one with capacity. A transient failure before the response starts can
move to another eligible member within the call deadline. A started stream is never replayed on
another machine. **Calls** records each attempt's helper, response, timing and token counts.

Every registered or provisioned helper starts remote. Mark a helper local only after deciding that
it may receive Local Only data. That filter applies before affinity and retries. A pool without an
eligible local member cannot serve a Local Only request. Existing manual endpoints retain their
own locality flag.

## Calling it

Any OpenAI client works with `base_url` `https://<host>/llm/v1` and the key as its API key:

```python
client = openai.OpenAI(base_url='https://erp.example.com/llm/v1', api_key='<login key or app password>')
client.chat.completions.create(model='fast', messages=[{'role': 'user', 'content': 'hi'}], stream=True)
```

| Path | |
| --- | --- |
| `GET /models`, `GET /models/{alias}` | The aliases the caller may use whose model can take a call; a chat model on the built-in engine with its `context_length` once known |
| `POST /chat/completions` | Whole or streamed, to a `chat-completions` endpoint, or answered in the server's own process by a chat model on the built-in engine ([Chat on the built-in engine](#chat-on-the-built-in-engine)) |
| `POST /responses` | Whole or streamed (the event names kept), to a `responses` endpoint, with `store: false`, or by a chat model on the built-in engine |
| `POST /embeddings` | To the `/v1/embeddings` of a `chat-completions` or `responses` endpoint, or answered in the server's own process by a model on the built-in engine's `local` endpoint ([Machine-Learning](../../plans/archive/Machine-Learning.md) §2.2), with the same list, usage row and quotas; text input only, `dimensions` only as the model's own size, `encoding_format` `float` or `base64`. At most 2,048 inputs (OpenAI's own limit) on either; on the built-in engine each input at most 32 Ki characters (or tokens) and 1 Mi in all, an endpoint's model held to its own server's limits (400 `invalid_value`) |
| `POST /audio/transcriptions` | Speech to text, OpenAI's `multipart/form-data` form ([Audio](#audio)), to the `/v1/audio/transcriptions` of a `chat-completions` or `responses` endpoint or to a model on the built-in engine |
| `POST /images/generations` | An image from a prompt, OpenAI's JSON ([Images](#images)), by such an endpoint's `/v1/images/generations` or a model on the built-in engine |
| `POST /images/edits` | A change to images, OpenAI's form ([Images](#images)), by such an endpoint's `/v1/images/edits` or a model on the built-in engine that takes images |
| `POST /audio/speech` | Text to speech, OpenAI's JSON, audio back ([Audio](#audio)), to the `/v1/audio/speech` of such an endpoint or to a model on the built-in engine |

- **Auth**: `Authorization: Bearer <login key>` or `Bearer <app password>` (what OpenAI clients send), or HTTP Basic
  with an app password (or a login key as the password, never the account password); only over TLS, a believed proxy's
  https, or from a client on this machine (behind a believed proxy, the client it names). Missing or bad credentials are 401 `invalid_api_key` with `WWW-Authenticate`; a refused login
  counts for web protection.
- **What passes**: only the request fields of the API's allowlist (Chat Completions: `messages`, `stream`,
  `stream_options.include_usage`, `temperature`, `top_p`, `n`, `stop`, `max_tokens`, `max_completion_tokens`,
  `presence_penalty`, `frequency_penalty`, `logit_bias`, `logprobs`, `top_logprobs`, `seed`, `response_format`, `tools`,
  `tool_choice`, `parallel_tool_calls`, `reasoning_effort`, `prompt_cache_key`, `user`; Responses: `input`,
  `instructions`, `stream`, `temperature`, `top_p`, `max_output_tokens`, `tools`, `tool_choice`, `parallel_tool_calls`,
  `text`, `reasoning`, `truncation`, `include` (only `reasoning.encrypted_content`), `store` (only false),
  `prompt_cache_key`, `user`; embeddings: `input`,
  `encoding_format`, `dimensions`, `user`). Any other field is 400 `unsupported_parameter` naming it, so a caller
  cannot change the base URL, reach another API, or use stored responses (`previous_response_id`). `n` must be 1 (more
  choices are more calls), and `max_tokens`, `max_completion_tokens` and `max_output_tokens` are clamped to the model's
  `max-output`. The caller's headers are not sent on.
- **Images** and other media: a content part is inline (a `data:` URL or base64) on every endpoint: an address, under
  whatever name the part has it, or a provider's `file_id` is 400 `unsupported_content`, since nothing is fetched for a
  caller; an address in the conversation's text, a tool's arguments or its result is text. An image is refused with the
  same code for a model whose `vision` verdict is no ([Models](Assist.md#models)), and for one on the built-in engine that does
  not see now, saying why; with no verdict it goes to any other, and the model's server answers for it. The links and files an earlier answer cites (`annotations`) go back as they were. The quota's reserve counts an image by its width and height as the model's rule does, not by its base64, and
  the content log keeps its type, size and hash.
- **The upstream body** is those fields with the model's `api-config` merged over them and, for a reasoning level the
  request asks for (`reasoning_effort`, `reasoning.effort`; `minimal` is low, `xhigh` max) or the alias's feature binds,
  the model's patch for that level (`provider::apply_model_patches`, the agents' own, which cannot change the messages,
  input or tools; the stream settings are the gateway's own); `model` becomes the provider's name and the endpoint's key and headers are added.
  The central key never reaches the caller.
- **No tools run here.** Function tool definitions pass through to the model and its tool calls come back to the caller,
  who runs them; any other tool type (hosted search, file search, code interpreter, MCP) is 400 `unsupported_tool`.
- **Streams**: a Chat Completions stream is sent upstream with `stream_options.include_usage`, so its usage is known;
  the usage chunk reaches the caller only when it asked for it. A stream is read through the provider pump and written
  on as it comes, each write taken within the endpoint's `idle-timeout` and the call's deadline: a caller that goes
  away or stops reading is gone, the upstream request is dropped (and with it the endpoint slot it held), and the call
  is logged as canceled. A stream the model server cuts, or that fails or times out, ends with an error frame
  (`data: {"error": ...}`), not `[DONE]`. An error the server tells in its stream ends it the same way: the caller gets
  the gateway's own words for its kind, as for an error with a status, and the server's own are in the log and the
  `LlmCall`.
- **Whole calls** a caller leaves are canceled too: the gateway stops waiting, logs the call as canceled and drops the
  upstream request. Every upstream request (a stream, a whole call, an embedding) is sent abortably
  (`RestClient::open_abortable`): within moments of a cancel its connection is closed, before the response headers or
  in the body, so the model server stops working on it, and the endpoint slot it held is given back then. A one-slot
  local server (llama.cpp) takes the next call at once instead of after the abandoned one's answer or `timeout-seconds`.
- **Errors** are in the OpenAI shape `{"error": {"message", "type", "param", "code"}}`, with generic messages: the model
  server's detail (which may name its internal URL) is logged and kept in `LlmCall.errorText`. A model server's refusal
  of a request is its status (400, 409, 413, 422), its rate limit 429 with its `Retry-After`, a refusal of the central
  key, a failure or a bad response 502, a timeout 504. `/llm/v1` is exempt from the webapp's `request-timeout`: the
  gateway's own `timeout-seconds` bounds a call and answers 504 in this shape.

## Chat on the built-in engine

A chat model on the `local` endpoint ([Built-In-Models](Built-In-Models.md), plans/archive/Machine-Learning.md §2.11)
answers
`/chat/completions` and `/responses` in the server's own process, as the audio routes do (§2.6): a desktop in client
mode, an agent, another node or another server uses this server's small models with its own key, client and quotas.
The keys, `require-client`, the aliases (a request names an alias, never a model's file), the allowlists, admission and
the `LlmCall` row are the other routes'. The code is `crates/moqui-llm/src/gateway/local_chat.rs` (the model, the
call and its log) on `crates/moqui-ml-api` (`chat`: the request read and the engine's body; `answer`: the events written
as the API's answer; `tool_text`: the calls read from the model's text).

A helper's serve mode answers the same routes from the same reading ([Ml-Helper, Serve
mode](../interfaces/Ml-Helper.md#serve-mode)), so the built-in models of a helper on another machine are an endpoint of
the `chat-completions` protocol here, which the gateway passes calls through to as any model server's ([Ml-Helper, A
server on a remote helper](../interfaces/Ml-Helper.md#a-server-on-a-remote-helper)). To such a model (one with
`prompt-cache-key="true"`) a client's `prompt_cache_key`, or its absence, goes as `sha256:` and a hash of the caller's
user, its client and that key, as the engine's chat here namespaces its cache by the caller: one caller's key never
meets another's, nor the server's own conversation ids, on the helper. To any other model it goes as the client sent it.

**The request** is read into the local protocol's chat (the messages, tools and options a chat script takes) and sent
through the protocol's own open, so the endpoint's slot, the engine's permits and the call's deadline and cancel apply:

| Chat Completions | Responses | To the engine |
| --- | --- | --- |
| `messages`: `system`, `developer`, `user`, `assistant` (its `tool_calls`), `tool` | `instructions`, then `input`: a text, or `message`, `function_call` and `function_call_output` items (`reasoning` items left out) | Hugging Face's messages, with the images of a user's message or a tool's result (`image_url`, `input_image`, as `data:` URLs) for a model that sees ([Built-In-Models, Images](Built-In-Models.md#images)): a `developer` message is a system one, a call's arguments the object they hold, a tool result named by its call. Any other content part (audio, a file, an image in another message or for a model that does not see) is 400 `unsupported_content` |
| `tools`, `tool_choice` | the same, flat | the tools (names of 1 to 64 `A-Z a-z 0-9 _ -`), offered to the template only for `auto` with no response format; none for `none`; `required` or a named function holds the reply to `{"name", "arguments"}` of the tool(s) by the script's grammar, read back as the call, and the template is not given the tools (their call format, such as `<tool_call>` tags, is not what the grammar holds to): the system message tells the function(s) and the JSON to answer instead |
| `response_format` (`json_schema`, `json_object`) | `text.format` | `schema`: the whole reply is held to it (so with no required call no tool is offered) |
| `max_tokens`, `max_completion_tokens` | `max_output_tokens` | `max_tokens`: the request's, else the model's `max-output`, else 1024; at most the model's context (the engine's once a call has asked it, else the model's `context-window`, else 32,768) |
| `temperature`, `top_p`, `seed`, `stop` (at most 4) | `temperature`, `top_p` | the same |
| `reasoning_effort` | `reasoning.effort` | the level's options of the model's `<reasoning>` (Qwen4's `reasoning_effort`, under the body's own fields), which say whether it thinks, else `enable_thinking` (Qwen3) at medium or more; with no effort the model's `api-config` `enable_thinking`, else the alias feature's level. An effort OpenAI has no name for is 400 `invalid_value` |
| `parallel_tool_calls` false | the same | only the reply's first call is kept |

`presence_penalty`, `frequency_penalty`, `logit_bias` and Responses' `truncation` are taken and not applied;
`logprobs` and `top_logprobs` are 400 (the engine gives none).

**The key/value cache is kept per conversation.** The chat script keeps a conversation's computed prompt and reply,
and reuses them for the next request that carries all of that conversation's messages: its next turn computes only
the new messages, which shows in `cached_tokens` and in the time to the first token. The caches are kept in the
caller's namespace (its user and client, and the request's `prompt_cache_key`, 1 to 128 of `A-Z a-z 0-9 _ - . : @ /
+ =` else 400, or its `user`), several conversations in each. A request reuses a kept cache only when its prompt
starts with all of that conversation's messages, then the generation prompt's tokens, and the reply's only when all
of the reply follows. Another conversation that starts the same way (the same system message and first question)
and guesses at what was said next reuses nothing of it, so nothing tells one end user of a proxy what another wrote
or was told. A `prompt_cache_key` or `user` keeps a proxy's end users in namespaces of their own, as with OpenAI;
without one they share the namespace, never a conversation's cache.

**Bounds**: at most 2,048 messages and 1 MiB of prompt text, 128 tools, a tool or a schema at most 64 KiB of JSON and
16 deep (as are a call's arguments sent back, whose JSON counts in the prompt text), with no object of more than 64
required properties (the most the grammar holds) and at most 500,000 parts in its grammar, 4 stop strings of at most
256 characters; each is a 400 `invalid_request_error` naming the parameter. A
prompt over the model's context is 400 `context_length_exceeded`.

**Special tokens.** The chat script makes an added token's text (`<|im_end|>`, Qwen's `<tool_call>`, `<think>`) in
the messages ordinary text, so it is never read as the token: in system, user and tool messages, in the tools' names,
descriptions and schemas and in call arguments, as for every caller, and for the gateway in all of the assistant's
messages too (`neutral_assistant`), since its caller writes them.

**The answer** is the facade's events in the API's shape: Chat Completions' `chat.completion` (`message.content`,
`tool_calls` with JSON-text `arguments`, `finish_reason`, `usage`) or its `chat.completion.chunk` stream (the role
first, `content` deltas, `tool_calls` deltas with the call's `index`, `id` and name first and its `arguments` after,
the finish, the usage chunk when `stream_options.include_usage` asks for it, and then `"usage": null` on the other
chunks, `[DONE]`); Responses' `response` (output
items `reasoning`, `message`, `function_call`) or its events (`response.created` to `response.completed`, each with
its `event:` name and `sequence_number`). `model` is the model's name on the engine.

- **Reasoning** (Qwen3's `<think>`) is `reasoning_content` on the message and in the deltas (as llama.cpp, vLLM and
  DeepSeek give it) and a `reasoning` item in Responses; its tokens are `completion_tokens_details.reasoning_tokens`.
- **Finish**: `stop`, `tool_calls` (a call, a required one too), `length` (Responses: `incomplete` with
  `max_output_tokens`); a prompt over the context (the engine's `context_overflow`) is the error 400
  `context_length_exceeded`, before anything streams; `content_filter` does not occur.
- **Errors**: a model the engine cannot run now (not built in, not downloaded) is 503 `model_not_available`; a model on
  the local endpoint that is not a chat model 400 `unsupported_model`; the engine's other refusals and failures as a
  model server's (400, 502, 504). A stream starts with its first piece, so a call refused first is an error with its
  status (the `LlmCall` row's `httpStatus` too); one that fails after ends with Chat Completions' error frame
  (`data: {"error": ...}`, no `[DONE]`) or Responses' `error` event (`type`, `code`, `message`, `param`,
  `sequence_number`) and `response.failed`.
- **Use**: the reserve is the prompt's estimate and the call's `max_tokens`; the row's usage is the script's (the
  prompt, the cached part, the reply and its reasoning), estimated (`usageEstimated`) when the caller stopped the
  reply and the script did not report it. A context overflow ran nothing, so it is logged with no usage and counts
  against no quota.
- **Loading**: the model's info (its tool format and context) is asked by the call itself, within the endpoint's slot
  and the engine's permit, so concurrent cold calls load the model within those bounds; a model whose session does not
  open is not asked again for 30 seconds (its call answers why).

```sh
curl https://erp.example.com/llm/v1/chat/completions -H "Authorization: Bearer $KEY" -H 'Content-Type: application/json' \
  -d '{"model": "small", "messages": [{"role": "user", "content": "Title this: the deploy failed on disk space"}]}'
```

## Audio

The two audio routes serve endpoint models and models on the built-in engine alike ([Machine-Learning](../../plans/archive/Machine-Learning.md)
§2.6), so a desktop in client mode, an agent, another node or another server uses this server's speech with its own key,
client and quotas. The code is `prepare_transcription`, `check_audio` and the audio half of `Upstream` in
`crates/moqui-llm/src/gateway/mod.rs`, on `crates/moqui-ml-api`'s `audio` (the form's parts and the speech request
checked, the audio's type by its bytes, the transcript written).

The apps' shell (`moqui.speech`, [Desktop-Client](../ui/Desktop-Client.md#speech-on-this-computer)) asks these routes
for the aliases `transcribe` and `speak` when the device has no model of its own, with the account's device key as the
bearer: a server that offers its speech to the apps names them, for example `<alias name="transcribe"
feature="transcribe"/>` and `<alias name="speak" feature="speak"/>`. With `require-client` on (the default) a device's
key is refused unless an `LlmApiClient` with the gateway scope names it. The apps' client config says so beforehand
(`/qapps/clientConfig` `server.features.speech`: `gateway` is true only when the gateway is on, the user has
`LlmGatewayUse` and the key passes `require-client`, which it carries as `requireClient`), so the shell goes past a
server that would refuse the key without asking it; a refusal it meets anyway (no such alias) sends it to the next way
(the browser's, where allowed) for the rest of the session.

**`POST /audio/transcriptions`** takes a `multipart/form-data` body: `file` (the audio), `model` (an alias), and
optionally `language` (a tag such as `en` or `pt-BR`), `prompt`, `response_format` (`json`, the default, `text` or
`verbose_json`), `temperature` (0 to 1) and `timestamp_granularities[]` (`segment`, `word`). Any other part is 400
`unsupported_parameter`; `srt` and `vtt` are 400 `unsupported_value`.

- **Limits**: the file at most the assist `max-audio-bytes` (10 MiB by default; 413 `file_too_large`), within the
  gateway's 16 MiB body; at most 16 parts (counted before the form is parsed), each text field at most 4 KiB and all
  of them 16 KiB; a body that does not follow its boundary is 400 `invalid_multipart`. The form is read in memory with
  the framework's multipart reader, a piece at a time.
- **Types**: the file's type is found from its first bytes only (the part's `Content-Type` is kept in the log, not
  believed); a file with no audio signature is refused. A model on the built-in engine reads WAV and Ogg Opus (decoded to 16 kHz, at most 10 minutes); any other type is 400
  `invalid_value` naming them. A model on an endpoint is sent the types OpenAI takes (FLAC, MP3, MP4/M4A, Ogg, WAV,
  WebM); a file of another type is refused here rather than sent.
- **On an endpoint** the gateway builds its own form: the provider's model name, `response_format` `json` (or
  `verbose_json` when asked, with its granularities), `language`, `prompt`, `temperature`, and the file named
  `audio.<ext>` (never the caller's name), with the central key; the model's `api-config` is not applied (it is a
  chat model's). The server's JSON is passed back as it is (its `verbose_json` segments included); `text` is its
  `text` as `text/plain`. Its `usage` of type `tokens` is logged as the call's use.
- **On the built-in engine** the answer is `{"text", "usage": {"type": "duration", "seconds"}}`, or with
  `verbose_json` the language, duration, segments and (with `word`) the words. `prompt` and `temperature` are taken
  and ignored there (the engine has neither).

```sh
curl https://erp.example.com/llm/v1/audio/transcriptions -H "Authorization: Bearer $KEY" \
  -F model=stt -F language=en -F file=@note.wav
```

**`POST /audio/speech`** takes JSON: `model`, `input` (the text, at most 4,000 characters), and optionally `voice`
(a name of 1 to 64 letters, digits, `.`, `_` or `-`; else the model's `api-config` voice), held to `speak#Text`'s
limits (`speak::MAX_TEXT_CHARS`, `speak::plain_voice`), `response_format` and
`speed` (0.25 to 4). Any other field (`stream`, `instructions`) is 400 `unsupported_parameter`. The answer is the audio
itself with its content type; an error is JSON in the OpenAI shape.

- **Formats**: `wav` (the default, where OpenAI's is mp3), `pcm` (24 kHz mono 16-bit little-endian, no header) and
  `opus` (Ogg Opus); `mp3`, `aac` and `flac` only for a model on an endpoint (on the built-in engine they are 400
  `unsupported_value`).
- **On the built-in engine** the speech goes through the speak routing `speak#Text` shares (`speak::speak_with`);
  `pcm` is written to the caller as the model speaks it (a chunked body, about 80 ms a
  piece), each piece within the endpoint's `idle-timeout`; `wav` and `opus` are made whole and sent once the call is
  logged.
- **On an endpoint** the body is the speech keys of the model's `api-config` (`voice`, `speed`, `instructions`,
  `sample_rate`; a chat model's keys are not sent) with the request's fields over them, `response_format` (`wav` when
  none was asked for) and the provider's model name; the server's audio is passed on as it comes, with its `audio/*`
  content type. An answer that is JSON or text is a failure (502).
- **A body that fails part way** (the engine or the server fails, or the server's audio ends short of its
  `Content-Length`) is aborted: a chunked body is left without its last chunk (an HTTP/2 stream is reset), so a client
  never takes it as whole audio. The call is logged with its error.

```sh
curl https://erp.example.com/llm/v1/audio/speech -H "Authorization: Bearer $KEY" -H 'Content-Type: application/json' \
  -d '{"model": "tts", "input": "Your order has shipped.", "response_format": "wav"}' -o spoken.wav
```

**Use.** Audio calls are admitted and logged as the others ([Limits and usage](#limits-and-usage)), one `LlmCall` of
source `gateway` each. Their use is estimated (`usageEstimated="Y"`) unless the server reports tokens: a transcription
at a token a kilobyte of audio (as the server's own transcriptions are) plus its prompt in, its text out; a speech call
its text in and, out, a token a kilobyte of its 24 kHz 16-bit samples on the built-in engine (whatever the format
sent) or about 3 tokens a character of its text (divided by `speed`) on an endpoint, which is also its reserve. The content log keeps
a transcription's fields and the file's type and size, never the audio.

## Images

**`POST /images/generations`** takes JSON: `model` (an alias), `prompt` (at most 4,000 characters), and optionally `size`
(`WIDTHxHEIGHT`, each side 256 to 2048 in steps of 16, or `auto`), `seed` (an extension: 0 to 4294967295), `n` (1 only),
`response_format` (`b64_json` only) and `output_format` (`png` only). Any other field is 400 `unsupported_parameter`.
Besides `LlmGatewayUse` the user needs the `ImageGenerate` permission (403 `permission_denied`).

The answer is `{"created", "data": [{"b64_json", "seed"}], "size", "output_format", "usage"}`. The PNG says that a model
made it, with the model's name and the seed, and never the prompt
([Making images](Built-In-Models.md#making-images)). An endpoint's image is read and written again, so that it says the
same and carries nothing else of the endpoint's. There is no content filter.

- **On an endpoint** the body is the provider's model name, `prompt`, `n` and `size`. Two keys of the model's `api-config`
  add to it: `send_response_format` true for a model that answers a URL unless asked for the image (a URL is refused), and
  `send_seed` true for a server that takes one.
- **Use** is a token for each 16 by 16 pixels out (4,096 for 1024x1024), or what the endpoint reports, and the prompt in.

```sh
curl https://erp.example.com/llm/v1/images/generations -H "Authorization: Bearer $KEY" -H 'Content-Type: application/json' \
  -d '{"model": "image", "prompt": "A red fox in fresh snow, morning light", "size": "1024x1024"}' \
  | jq -r '.data[0].b64_json' | base64 -d > fox.png
```

**`POST /images/edits`** takes `multipart/form-data`: the same fields as text parts, and one to four files named `image` or
`image[]`: PNG, JPEG, GIF or WebP, 20 MB each and 23 MB together. The first is changed as `prompt` says, the others show
what to put in it. A `mask` is refused: say in the prompt what to change. With no `size` the image has the first one's
shape on the built-in engine. A model that takes no images, or fewer, answers 400 naming `image`. The answer, the
permission and the use are as above, with each image given counted in the input, at most 4,096 tokens each. The files go to
the model or the endpoint as they were sent, with whatever they say of the place or the camera.

```sh
curl https://erp.example.com/llm/v1/images/edits -H "Authorization: Bearer $KEY" \
  -F model=image -F image=@fox.png --form-string prompt='Make it night, with a lit street lamp' \
  | jq -r '.data[0].b64_json' | base64 -d > fox-night.png
```

## From a service's script

A script of this server that wants one answer of an alias calls `org.moqui.llm.ModelGatewayServices.call#Model` with `alias`
and `messages`, outside a transaction. It takes the gateway's aliases and OpenAI's shape of a message, and nothing else of the gateway:
[`ec.llm`](../dev/JS-Core-API.md#ecllm) makes the call in this process, with no request to `/llm/v1`, no key and no `LlmApiClient`, and the
gateway need not be on. So it is a call of the user the script runs as: their quota (scope `api`), their row in the log of calls
(source `api`), and for a user no model works for a refusal ([Guarded accounts](Guarded-Accounts.md)). To ask another server's
gateway, make its endpoint and model here and an alias for it.

- `messages` are `{role, content}` of `system`, `developer`, `user` and `assistant`, each a text or a list of text parts. The
  first two go to the model as its instructions, wherever they stand. A picture, a tool's result or another role is refused.
- `responseSchema` is a JSON schema. The model is asked once more for an answer that does not follow it, and `parsed` is the
  answer's JSON. The bounds in it (`minimum`, `maxLength`, `maxItems` and their opposites) are checked on the answer alone.
  Without a schema `parsed` is empty.
- `maxTokens` limits the answer and the reasoning before it. `finish` is `length` when it was cut. `timeoutMs` is for the whole
  call, 60 seconds by default.
- `reasoning` is `none`, `low`, `medium`, `high` or `max`, each as the model's `<reasoning>` for it says. Without it an alias of a
  feature has the level of its binding, and an alias of a model has `low`, which is `ec.llm`'s default. `/llm/v1` differs: there a
  request that names no level to an alias of a model leaves it to the model's own default. Give `none` for a short
  classification that needs no reasoning.
- A temperature is the model's own setting, `temperature`. An Anthropic endpoint and most models of the built-in engine take it from
  the model's `api-config` instead, and a model on a Responses endpoint is sent none while it reasons.
- `idempotencyKey` keeps the answer for a day in this server's memory and gives it again, with `cached`, to the same user for the
  same alias, key and request. The key with another request is refused, and two calls at the same time may both run.
- The answer has `model` (its id), `content`, `usage` (`inputTokens`, `cachedInputTokens`, `outputTokens`, `cost`) and `callIds`, the
  `LlmCall` rows.

An error starts with its code: `MODEL_ALIAS_UNBOUND` (no such alias, or its model can take no call), `MODEL_UNAVAILABLE` (model
calls are off, the quota is used up, or the call ended without an answer: the text says which), `MODEL_SCHEMA_MISMATCH`,
`MODEL_INVALID_REQUEST` or `MODEL_REFUSED`. `check#ModelReadiness` says which of the `requiredAliases` an app needs have no model,
and sends nothing.

`ec.llm.complete` takes an `alias` too. Use it where the codes and the kept answer are not needed: it has more options, such
as `localOnly` and `logContent`.

## Limits and usage

Before a call: the user's quota for the `gateway` scope (`LlmQuota`, else the conf's daily limits) and the client's
daily tokens and cost (counted from its `LlmCall` rows), each with the most the call may use: its prompt estimated from
its text by the model's calibration and its output limit (the request's, clamped, else the model's `max-output`), at
the model's prices; over either is 429 `insufficient_quota` with `Retry-After` until the day or month ends. A token
quota counts the prompt read from the provider's cache as a tenth of its tokens, as its price is, and the rest whole. Then the
host's room for one more open call (below; 503 or 429 `too_many_open_calls`), and only then the requests per minute of
the user's `LlmQuota` (the smallest of its rows) and of the client (429 `rate_limit_exceeded` with the seconds until a
request of the last minute ages out) and the AT_LLM tarpit (`gateway:<alias>`, 120 a minute per user in the seed data),
so a call the host has no room for counts against neither. A chat on the built-in engine is read after all of these, so
one refused for its messages (400) counts as a request. Requests per minute are counted per node in memory, so a
cluster of n nodes lets up to n times the limit through; the quotas are counted from the database.

A call runs on a thread of the host's own, not a request worker, counted with the A2A server's waits and streams (256 on
a node, 16 of one user; one more is 503 or 429). The endpoint's `max-concurrent` and the model's `max-concurrency` limit
it as they limit an agent's calls. Each upstream request is one `LlmCall` row of source `gateway` with the user, the
client (`clientId`), the alias's feature, the tokens and the cost, and the content only with `content-log`; the daily
rollup and the usage screens count it as any call. When the model's usage did not come (a stream cut or left before
its usage chunk, or a call that was sent and whose caller left, or whose time ran out, before an answer began), the
tokens are estimated (the prompt from its text, the output from what was passed on) and the row says
`usageEstimated="Y"`; the quotas count them as any usage. A call that was not sent (its caller left while it waited for
a slot, or no connection was made) and one the server answered with an error count nothing. An agent's own call that is
stopped or breaks off is counted the same way.

## Admin screens

System › LLM › Gateway (AgentAdmin): **Clients** lists the `LlmApiClient` rows with their user, their credential's kind
(an app password's id, or "login key"; a key is never shown), scopes, aliases, limits and last use, and makes a client
from one of a user's app passwords or login keys (`store#LlmApiClient`, which checks that the credential is the user's
and refuses a second gateway client for it); **Client** edits its scopes, aliases and limits, sets a new login key or
makes one, and shows its recent calls. Making or changing a client asks for a recent sign-in. **Make a key** (`make#LlmApiClientKey`, a client with the `gateway` scope) asks
for a recent sign-in, then makes a key of the client's user that opens the gateway alone (`UserLoginKey.scope`
`gateway`, "LLM gateway client" and the client in the user's devices), keeps only its hash on the client, shows the key
once on the next page, and ends the key made there before. A key of another account than yours signs in as it, so it
needs `ADMIN_LOGIN_AS` and an account holding nothing you lack (as Login as), and is logged to `moqui.monitor.audit`; **Aliases** lists, adds, edits and deletes the `LlmModelAlias` rows (the conf's aliases are in
the conf).

## The LLM embedder

`LlmEmbedder` (`moqui_llm::embed`) implements the search facade's `Embedder` over a configured model's
`/v1/embeddings` (LM Studio, Ollama, llama.cpp, vLLM, OpenAI) or a model on the built-in engine (the `local` protocol,
one engine call a batch), at most 64 texts a request, each request an `LlmCall` of
source `embed`. A call made for a user (a page's semantic find, a search query) is refused for an `EXTERNAL_USER`
or a [guarded account](Guarded-Accounts.md), counts against the user's `api` quota and counts one AT_LLM tarpit hit `embed:<modelId>` (120 a minute); the search
worker's calls have no user. While there is a guarded account every call to a model outside this server is refused, the
gateway's `/embeddings` with it (403 `model_not_allowed`). It keeps the vectors of the batches that succeeded by text, so a batch that failed is sent again without
them. When the server does not answer (a timeout, a network or server error), its breaker skips it for 60 seconds:
calls are refused at once, the skill retrieval ranks by words, and the search worker does not try a failed batch again
a text at a time. A query (`embed_quick`) waits at most 8 seconds. Its name is fixed when it is made: a call whose
binding now goes to another model (a changed binding, its fallback) is refused, so vectors of two models never mix
under one name. Nothing is sent unless it is configured:

- `<search-facade><semantic enabled="true" embedder="llm" dimensions="768"/></search-facade>` makes it the search
  facade's embedder, over the model bound to the `embed` feature (`embedder="llm:<modelId>"` names a model instead).
  The vectors must have the `dimensions` the store keeps; a model that shortens its vectors takes
  `<api-config>{"dimensions": 768}</api-config>`. Its model name, stored with each vector, is `llm:<modelId>/<provider
  model>`, taken at startup.
- The skill retrieval's semantic branch uses the search facade's embedder, else the `embed` feature's model when the
  `llm-facade` (or an `LlmFeatureBinding` row) binds it, so skills are found by meaning without pgvector. A skill found
  only by meaning is never a strong match.

## Checking it with the OpenAI Python client

```sh
python3 -m venv /tmp/openai-venv && /tmp/openai-venv/bin/pip install openai
OPENAI_PYTHON=/tmp/openai-venv/bin/python LANG=en_US.UTF-8 cargo test -p moqui-host --test it gateway
```

Without `OPENAI_PYTHON` the host test prints a `SKIPPED:` line for the client check and runs the rest. The script,
`crates/moqui-host/tests/fixtures/gateway/openai_client.py`, lists and retrieves models, makes whole and streamed chat
completions (the usage chunk, a tool call), whole and streamed Responses calls and embeddings, and checks that the
client raises `NotFoundError`, `AuthenticationError`, `BadRequestError` and `RateLimitError` where it should. It was
run with openai 3.36.1.

## Not built

- Chat Completions to a model on a Responses or Anthropic Messages endpoint (and Responses to a Chat Completions one):
  the gateway passes each API through to its own protocol only, so such an alias is 400 `unsupported_model`.
- The legacy `/completions`, files, batches, images, audio translations, streamed transcriptions and the
  stored-response APIs.
