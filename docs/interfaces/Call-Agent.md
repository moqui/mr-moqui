# Voice agents in calls

A voice agent is a chat room member with the `CmrAgent` role that can take part in the room's calls. Its voice comes
from a speech worker on this machine or its private network. The media node connects the call to the worker over a
WebSocket, the agent bridge.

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
5. The media node (`crates/moqui-host/src/rtc/agent.rs`) connects to the worker and runs the leg.
6. The worker's events go to `eventService`. That service answers with `send#AgentLeg` (`say`, `clear`).
7. The agent leaves with `leave#AgentLeg`, when the worker goes, or when the call ends. The call ends when the last
   person leaves. An agent leg is not a person.

All three services are internal (`allow-remote="false"`).

## Settings

| Setting | Use |
| --- | --- |
| `calls/agent@url` | The worker's URL. Only `ws://`. |
| `calls/agent@token` | The bearer token, sent as `Authorization: Bearer <token>`. |
| `calls/agent@token-file` | A file with the token, used when `calls/agent@token` is empty. `~/` is the home directory. |
| `calls/agent@services` | A comma list of the services an agent's `moqui.call.agentService` preference may name. Empty: no agent is asked to join. |

The URL and the token are settings only. A request never names them.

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

## Events

`eventList` names the events that go to `eventService`, in order, as `{callSessionId, callLegId, event}`. The default
is `session.ready`, `session.error`, `turn.final`, `barge`, `ignored`, `say.first_audio`, `say.done`, `say.error`.
The service always gets `{type: "agent.ended", reason}` at the end. The reason is `stopped`, `roomClosed`,
`workerClosed`, `workerRefused`, `unreachable`, `refused`, `notConfigured`, `badUrl` or `tokenUnreadable`.

`roomEventList` names the events that every leg gets as `{rtc: "agent", leg, event}`. The default is `say.visemes`,
`clear`, `barge`, `vad.start`, `vad.end`. The times `from_ms` and `cues[i][0]` are moved to the leg's played clock.

## The played clock

The played clock counts the agent's audio sent into the call, 20 ms per frame. It stops while the agent is silent.
While the agent speaks, every leg gets `{rtc: "agent", leg, clock: {playedMs, queuedMs}}` every 200 ms, and once more
when it stops.

## In the browser

| API | Use |
| --- | --- |
| `moqui.call.onAgent(fn)` | `fn(frame)` for each agent frame of the current call. Answers a function that stops it. |
| `moqui.call.agentPlayedMs(legId)` | Where the agent's audio is now on its played clock. Subtract the audio delay. |
| `moqui.call.setAgentFace(fn)` | `fn(el, {legId, userId, name})` draws the agent in its call tile and in the voice view. It answers a function that takes the drawing down. |
| `moqui.call.state.agents` | The agent legs' clocks, by leg. |

The call view's participants have `agent: true` for an agent, and its legs have `type: "agent"`.
