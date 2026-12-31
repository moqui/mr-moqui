# Voice agents in calls

A voice agent is a chat room member with the `CmrAgent` role that can take part in the room's calls. Its voice comes
from a speech worker: the built-in one in the media node's own process (`local:`, on the server's speech models), or an
external one on this machine or its private network over a WebSocket. The media node connects the call to the worker,
the agent bridge; the messages and events are the same either way.

## Flow

1. A person starts a call in a room with an agent member (`start#Call`). Agents are never rung. A room whose only
   other member is an agent that takes calls (`takesCalls` in `get#Room`: the agent user has the preference of step 2)
   still shows the voice and video call buttons.
2. When the agent user has the `moqui.call.agentService` UserPreference and the service it names is one of
   `calls/agent@services`, that service is called after the commit, with `callSessionId`, `agentUserId`,
   `startedByUserId` and `video`. A preference naming any other service is ignored (logged): a user sets their own
   preferences, and a room owner may make a member an agent.
3. That service applies the app's own rules. To join, it calls `org.moqui.call.CallAgentServices.join#AgentLeg`.
4. `join#AgentLeg` makes an answered leg of type `CltAgent` and sends `startAgent` to the call's media node.
5. The media node (`crates/moqui-host/src/rtc/agent.rs`) connects to the worker, or starts the built-in one, and runs
   the leg.
6. The worker's events go to `eventService`, called as internal work, so the conf says which services it may be:
   `calls/agent@event-services` or `calls/agent@services`. `join#AgentLeg` refuses another (`eventServiceRefused`), and
   the media node checks it again. That service answers with `send#AgentLeg` (`say`, `clear`).
7. The agent leaves with `leave#AgentLeg`, when the worker goes, or when the call ends. The call ends when the last
   person leaves. An agent leg is not a person.

No agent joins a call that a [guarded account](../ai/Guarded-Accounts.md), or a member of its room who is one, is in
(`guardedInCall`), and an agent that is in leaves when one joins.

All three services are internal (`allow-remote="false"`).

## Settings

| Setting | Use |
| --- | --- |
| `calls/agent@url` | The worker: `local:` for the built-in worker ([below](#the-built-in-worker)), with options as a query (`local:?hear=barge&voice=ryan`), or an external worker's `ws://` URL. |
| `calls/agent@token` | The bearer token of an external worker, sent as `Authorization: Bearer <token>`. |
| `calls/agent@local-legs` | The most agent legs on the built-in worker one node runs at once (default 1); a further one is refused `busy`. |
| `calls/agent@token-file` | A file with the token, used when `calls/agent@token` is empty. `~/` is the home directory. |
| `calls/agent@services` | A comma list of the services an agent's `moqui.call.agentService` preference may name. Empty: no agent is asked to join. |
| `calls/agent@event-services` | A comma list of the services `join#AgentLeg` may name as `eventService`, besides those of `calls/agent@services`. Empty: only those. |

The URL and the token are settings only. A request never names them.

With an edge or all-in-one node as the media node of a local node's calls, the event service runs on the local node, so
it must be one of the `delegate` elements of `edge` in the conf of both nodes, and `_EDGE_` must be granted it (an
`EDGE_DELEGATE` artifact group member). The media node starts no agent for another one, and never runs it itself.

## The agent bridge

| Direction | Message |
| --- | --- |
| to the worker | `{"type": "session.start", "in_rate": 16000, "out_rate": 24000, ...sessionOptions}` |
| to the worker | Binary, every 20 ms: one byte (leg 0), then PCM16 LE mono at 16 kHz. It is the room's audio less the agent's own. |
| to the worker | JSON from `send#AgentLeg` (for example `say {id, text, opts}`, `clear`), and `session.end` at the end. |
| from the worker | Binary: one byte, then PCM16 LE mono at 24 kHz, in 20 ms frames. It may come faster than real time. |
| from the worker | JSON events, `{"type": ...}`. |

The media node holds the worker's audio and keeps at most 3 frames (60 ms) queued in the call. A worker `clear` event
drops all held and queued audio (barge-in).

The call's captions never transcribe an agent's leg. A `say`'s text is the leg's caption when the say's first audio
plays on the leg's played clock ([WebRTC, Captions](WebRTC.md#captions)); a say cleared before it plays has none.

## Events

`eventList` names the events that go to `eventService`, in order, as `{callSessionId, callLegId, event}`. The default
is `session.ready`, `session.error`, `turn.final`, `barge`, `ignored`, `say.first_audio`, `say.done`, `say.error`.
The service always gets `{type: "agent.ended", reason}` at the end. The reason is `stopped`, `roomClosed`,
`workerClosed`, `workerRefused`, `unreachable`, `refused`, `notConfigured`, `badUrl`, `tokenUnreadable` or
`notBuiltIn` (`local:` in a build without the agent runtime). An event service the media node does not take gets none:
the agent leaves the call, and the media node logs the service.

`roomEventList` names the events that every leg gets as `{rtc: "agent", leg, event}`. The default is `say.visemes`,
`clear`, `barge`, `vad.start`, `vad.end`, `live.began`, `live.ended`. The times `from_ms` and `cues[i][0]` are moved to the leg's played clock.

## The played clock

The played clock counts the agent's audio sent into the call, 20 ms per frame. It stops while the agent is silent.
While the agent speaks, every leg gets `{rtc: "agent", leg, clock: {playedMs, queuedMs}}` every 200 ms, and once more
when it stops.

## The built-in worker

`calls/agent@url` `local:` runs the worker in the media node's process (`crates/moqui-host/src/rtc/worker/`,
plans/archive/Machine-Learning.md §2.7), over a pair of channels instead of a socket, with no token. It needs two models
bound in the LLM facade ([Built-in models](../ai/Built-In-Models.md#the-built-in-speech-worker)): `speak`, and with
`hear` `turns` also `transcribe-live` (else `transcribe`), in the media node's own facade (an edge node's own
bindings, not its local node's). A session whose models are not bound answers `session.error` (`notConfigured`), and
the leg ends with `workerRefused`; so does one past `calls/agent@local-legs` (`busy`), and one whose principal's quota
is spent (`quotaExceeded`).

**Metering.** `join#AgentLeg` names the leg's principal to the media node: its `principalUserId` when given (Assist in
calls names the host who turned it on), else the agent user, else the call's host. Its
`api` quota is checked when the session starts and before each say (`say.error` `quotaExceeded`) and each turn
(`ignored` `failed`, `error` `quotaExceeded`), and each sentence spoken and each turn heard is kept as an `LlmCall`
(`clientId` `call-agent:<callSessionId>`, its use estimated, no price on the built-in engine). A turn the session's end
cuts is not kept. An edge or all-in-one node counts what it speaks and hears for a paired node's call against no user,
since that node's users are not its own. `calls/agent@local-legs` bounds these legs together with the node's own, on
the built-in worker alone: the legs of an external `ws://` worker have no bound here, so set one in the worker.

**Options** are the URL's query, with the fields of `session.start` (`join#AgentLeg`'s `sessionOptions`) over them:

| Option | Use |
| --- | --- |
| `hear` | `turns` (the default): voice activity, turns and speech to text. `barge`: voice activity for barge-in only, no speech to text (Assist in calls, which hears through captions). `live`: as `barge`, and [live conversations](#live-conversations) with one person at a time. |
| `language` | An ISO 639-1 code for speech to text and for speaking; empty lets the models tell. |
| `voice` | The voice says speak in (the Qwen3 model's speakers: `ryan`, `aiden`, ...); empty is the model's default. |
| `speed` | The speaking speed, 1.0 the model's own. |

A `say`'s `opts` (`voice`, `language`, `speed`) are over these for that say.

**Hearing.** The room's audio (less the agent's) goes through the level gate captions use (−50 dBov, 20 ms frames). A
turn starts at the first speech and is announced once it has 300 ms of speech (a click is not a turn); it ends after
600 ms of silence, or at 30 s. Its audio starts 200 ms before the frame that opened the gate (`voice::PRE_ROLL`): a soft
first sound, such as the "p" of a name said first, is quieter than the gate and would be lost. Each announced turn is streamed to speech to text about 100 ms at a time and finished at
its end (on an endpoint model, which has no stream, the turn is sent whole at its end). Speech announced while the agent
talks (a say queued or speaking, or its audio still playing) is barge-in.

**Speaking.** Says are spoken in the order they come, each sentence by sentence, as 20 ms frames of 24 kHz audio.
Before each sentence a say waits while more than 10 s of its audio is sent and not yet played, so the media node, which
holds 60 s, never drops any. A barge-in or a `clear` from the app stops the say being spoken and drops every say queued
before it; the worker sends `clear`, which is what stops playback on the server. A barge-in after a say's audio was all
made but while it still plays names that say in `barge`'s `id`: its `say.done` came already with `interrupted` false,
and the `barge` is the report that its end was not heard.

**Events.** `start_ms` and `end_ms` (of `vad.*`, `turn.final`, `ignored` and `barge`) are on the heard clock (the
frames the bridge sent since the session started, 20 ms each), and are not moved; `from_ms` and the cues' times are on the worker's out clock (its frames sent, 20 ms each), which the
bridge moves to the leg's played clock for the room's events.

| Event | Fields |
| --- | --- |
| `session.ready` | `hear`, `transcribe` and `speak` (the models, as `endpoint (model)`; `transcribe` null with `hear` `barge` or `live`) |
| `session.error` | `error` (`notConfigured`, `invalid`, `busy`, `quotaExceeded`, `failed` when its hearing or speaking broke), `message` |
| `vad.start` | `start_ms` |
| `vad.end` | `start_ms`, `end_ms` (the end of the speech, before the pause) |
| `turn.final` | `text`, `language`, `start_ms`, `end_ms`, `took_ms` (from the turn's end to its text) |
| `ignored` | `reason` (`noText`: no words heard; `failed`, with `error` and `message`), `start_ms`, `end_ms` |
| `barge` | `id` (the say it cut: being spoken, or spoken and still playing; else null), `start_ms` |
| `clear` | none |
| `say.first_audio` | `id`, `from_ms`, `latency_ms` (from the say's arrival), and `text` for words of the worker's own (`live`) |
| `say.visemes` | `id`, `from_ms`, `cues`: `[[ms, shape], ...]`, every 200 ms of audio and at the say's end. The shapes come from the audio's energy (the models give no phoneme timings): `X` at rest, `B` nearly closed, `C` open, `D` wide open. A cue is given where the shape changes. |
| `say.done` | `id`, `interrupted` (stopped or dropped by a barge-in or a clear), `audio_ms` (the audio sent) |
| `say.error` | `id`, `error`, `message`: a sentence was not spoken; the rest of the say is not, and no `say.done` follows |

The session's end (`session.end`, the leg leaving, the call ending) cancels the model calls at their next step. On a
CPU, Qwen3-TTS-0.6B speaks slower than real time; the built-in worker then holds a say's first sentence back at its
start until enough is made for the rest of the say to play without a gap (its measured speed against the say's
estimated length, at most its bound of audio ahead, so a very long say may still pause between sentences), and later
sentences follow on. `say.first_audio`'s `latency_ms` grows by that lead. A barge or a clear drops what is held. A GPU keeps up with no lead: an RTX 5070 Ti (CUDA, bf16) for two legs, Apple's M1 Pro for about one
([Built-in models, Performance](../ai/Built-In-Models.md#performance)).

### Live conversations

With `hear` `live` the built-in worker talks through the model bound to `live`, beside `speak`
([Assist, Talking in a call](../ai/Assist.md#talking-in-a-call)). An external worker is refused it (`notBuiltIn`): what it asks
for would be taken as a person's request. A session with no such model answers `notConfigured`.

| Direction | Message |
| --- | --- |
| to the worker | `live.open {leg, name, speaker, text}`: talk with the person of `leg`, who said their assistant's name and then `text`. The media node adds `n`, counting them. From then on it sends that leg's voice alone, first what it said just before (one binary message whose first byte is 1). |
| to the worker | `live.told {leg, text, say, over}`: what came of a request. `text` is for the voice; `say` is said when no conversation with the leg is open. `over` is true for the last of it. |
| from the worker | `live.began {leg}`, `live.ended {leg, n, reason}`: every leg gets them (`roomEventList`'s default). The media node sends everyone's audio again after an end whose `n` is the last `live.open`'s. |
| from the worker | `live.ask {leg, kind, text}`: goes to `hear#CallAssist` with `askKind` (`task`, `interrupt` or `cancel`), and to no event service. |

## Assist in calls

Assist's voice in a call is an agent leg of this kind ([Assist, Assist in calls](../ai/Assist.md#assist-in-calls),
plans/archive/Machine-Learning.md §2.8). `start#CallAssist` joins Assist's chat user (`_AGENT_ASSIST_`) with
`sessionOptions` `{hear: "barge"}`, so the worker hears the call only for barge-in while the captions hear each leg,
no `eventList`, and the host as `principalUserId` (`{hear: "live"}` where a host lets it talk). A director's request is answered by their own Assist's run, whose
text is sent to the leg as `say`s a sentence or two at a time as the model writes it, plain: Markdown's marks are taken
off. One run's says go to the leg at a time: a second director's wait until the first run is done or waits on its
director. The name said alone is answered with a `say` of "Yes?" in the same order: said next when no answer is in the
middle of being said (before a run that has not begun, or while a run waits on its director), and skipped while one is,
so it never comes between an answer's sentences. `say` ids:

| Say | Id |
| --- | --- |
| A run's answer | `<runId>-<n>`, `n` counting from 1 in the run |
| "Yes?" to the name alone | `<millis>-name`, the server's clock in milliseconds |

When the leg leaves the call, however it does, Assist is off in the call (`note#AssistLeft`). `calls/agent@url` must
be set (`local:` for the built-in worker); an external worker gets the same messages.

## In the browser

| API | Use |
| --- | --- |
| `moqui.call.onAgent(fn)` | `fn(frame)` for each agent frame of the current call. Answers a function that stops it. |
| `moqui.call.agentPlayedMs(legId)` | Where the agent's audio is now on its played clock. Subtract the audio delay. |
| `moqui.call.setAgentFace(fn)` | `fn(el, {legId, userId, name})` draws the agent in its call tile and in the voice view. It answers a function that takes the drawing down. |
| `moqui.call.state.agents` | The agent legs' clocks, by leg. |

The call view's participants have `agent: true` for an agent, and its legs have `type: "agent"`.
