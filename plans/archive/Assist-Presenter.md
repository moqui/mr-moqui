# Assist presenter

> Archived 2026-12-02: AP0 run, AP1 to AP3 built and finished (§3, "Finished Dec 2"), with the acceptance walk
> `PresenterFlow` and a security pass (SEC-AI-103 to SEC-AI-109 in
> [Attack-Surface-AI](../../docs/security/Attack-Surface-AI.md#the-presenter)). AP4 to AP10 and what AP2 left (tab audio,
> placement on the media node's worker, sharp capture, a warm pool) are in
> [Future-Plans](../Future-Plans.md#assist-presenter); the checks in a live call in
> [Testing-Needed](../Testing-Needed.md#agents-assist-a2a-mcp-and-the-gateway). Guide
> [Assist, Presenter in a call](../../docs/ai/Assist.md#presenter-in-a-call).

Status 2026-12-02: plan, checked against the code (Dec 2); AP0 run (§2.12), open point 1 decided; AP1 to AP3 built and
finished (Dec 2) with regression tests and the acceptance walk; AP4 on not built (Future-Plans). Decisions D1 to D21 are the user's of
2026-11-30, D22 and D23 of 2026-12-02 (D22 revises D16), D24 to D27 from the check; open point 1 is decided by AP0. The facts of §1 were read from the
code on Dec 2; the items marked "to check" are checked in AP0 before anything depends on them.

The goal: a host adds Assist to a call as a presenter. Assist runs a browser on the server, shows it on the call's
stage, and works it on the requests of the people the host lets direct it: open the sales dashboard, filter it to the
west region, show the order the customer is asking about, find the vendor's price list on their site. The browser
reaches the internal applications under an account and role the host picks, and the general web only when the host
turns it on. The people in the call watch it work, and any host can pause it, stop it or take it off the stage at once.

Later phases add spoken requests, the same browser run unattended by triggers, the browser in the host's desktop app,
and, as research, general control of a desktop or a phone, where screen share is the people's monitor and never the
agent's control channel.

Sections: [1 what is there](#1-what-is-there) · [2 design](#2-design)
([2.1 session](#21-the-presenter-session), [2.2 worker](#22-the-browser-worker),
[2.3 sign-in](#23-the-browsers-account), [2.4 picture](#24-the-picture-in-the-call),
[2.5 sizes](#25-sizes), [2.6 directing](#26-directing), [2.7 tools](#27-the-agents-browser-tools),
[2.8 writes](#28-writes), [2.9 network](#29-the-network-policy), [2.10 viewers](#210-viewers),
[2.11 stops](#211-stops-limits-and-monitoring), [2.12 resources](#212-resources),
[2.13 voice](#213-voice), [2.14 unattended](#214-unattended-runs),
[2.15 desktop app](#215-the-browser-in-the-hosts-desktop-app),
[2.16 desktop and phone control](#216-general-control-of-a-desktop-or-a-phone)) · [3 phases](#3-phases) ·
[4 tests](#4-tests) · [5 decisions](#5-decisions) · [6 open points](#6-open-points) ·
[7 later and not in scope](#7-later-and-not-in-scope)

## 1. What is there

| Area | Now | Where |
|---|---|---|
| The stage | One presenter at a time, kept as JSON in `CallSession.stageState` and changed only by `CallStage.js` `change()`; hosts choose Anyone, Hosts or Ask (`CsmAnyone`, `CsmHosts`, `CsmAsk`); a host stops a presentation. `change()` acts only for the socket's own leg (a host approves a queued ask, never grants the stage to a leg that did not ask); Hosts mode refuses a non-host; changing the mode ends a non-host's stage; a leg's page rebinding ends its `screen` stage. Nothing outside the stage is told of a stop. The SFU gates video by `Room.screen_leg` (`Sfu::set_presentation`, `propagate`, `published_tracks`) | [WebRTC, Presenting in a call](../../docs/interfaces/WebRTC.md#presenting-in-a-call), `CallStage.js`, `notws/rtc.rs` `change_stage`, `crates/moqui-rtc/src/sfu/mod.rs` |
| Present this screen | Stage kind `follow`: the presenter page's `rtc: "follow"` frames, resolved by `rtc/follow.rs` and sent only to member pages, each loading the screen under its own account. Follow frames are accepted only while the kind is `follow` (`notws/rtc.rs` `may_present`, `presents`; `driver.rs`; `WebrootCall.js` `followSend`, `followFrame`), and in a `follow` stage the SFU sends the presenter's video only to guests (`guest_screen_only`). A `screen` stage sends video to everyone and takes no follow frames. Followers have Stop following and Follow again; there is no "Open in my view" | `crates/moqui-host/src/rtc/follow.rs`, `WebrootCall.js` (`queueFollow`, `followFrame`) |
| A publish-only leg | The Android screen leg (`CltScreen`): a participant's leg that only sends video, offered no tracks, gated by the stage, SFrame-sealed in an encrypted call. Its publish-only mode is `screen_of` (the page leg it shares for) through `bindLeg`, `boundScreenOf` and `join_as`; a leg with no page leg needs a flag of its own | `crates/moqui-mobile/src/screen.rs`, `Calls.js` `addScreenLeg`, `moqui-rtc` `peer.rs`, WebRTC.md |
| A voice agent leg | `CltAgent`: the room's audio to a speech worker over a WebSocket and its voice back, barge-in, visemes, the played clock; joined by an app's service from the agent user's `moqui.call.agentService` preference (`joinAgent`: refused in an encrypted call, the user a `CmrAgent` member of the room; it does not check a revoked participant). The node dials the worker (`calls/agent@url`, `@token`, `@token-file`). Agents are never rung and `answeredLegCount` leaves agent and screen legs out. No app uses it and no speech worker is in the repository | `crates/moqui-host/src/rtc/agent.rs`, [Call-Agent](../../docs/interfaces/Call-Agent.md), `CallAgent.spec.js` |
| Leg types | Seed data, no Rust enum: `CltWeb`, `CltGuest`, `CltSipDevice`, `CltPstn`, `CltScreen`, `CltAgent`. About twenty places branch on them in `Calls.js`, and others in `CallStage.js`, `CallRecordings.js` (`WEB_LEGS`: any other leg is treated as a phone leg), `CallCaptions.js`, `Voice.js`, `CallTransfers.js` and `WebrootCall.js` | `framework/entity/CallEntities.xml` |
| Room notices | A frame kept per call and sent to every leg that joins later, guests included (`Command::RoomNotice`, `NoticeKind`): captions and recording use it | `crates/moqui-host/src/rtc/mod.rs`, `driver.rs` |
| Hosts and removal | A host is a `CprHost` participant (the starter, the link owner joining their meeting). `leave#Call` acts only on the caller's own legs; a host removes a participant with `remove#Participant` (revoked, each leg left with `CerRemoved`) | `Calls.js` `leave`, `removeParticipant` |
| Media nodes | `CallMediaNode` rows, each node registering every 20 seconds, stale after 60; a call takes the first live node that is not draining; with cascading a leg's media is on its signaling node | `Calls.js` `registerNode`, `liveMediaNodes`, `start` |
| Captions | The call's audio tapped on the media node, per speaker, sent to the `transcribe` binding; refused in an encrypted call by `CallCaptions.js` (`serverReadable`, reason `encrypted`); an encrypted call's mode is set at its start and never lowered (`Calls.js` `isE2ee`) | `crates/moqui-host/src/rtc/captions.rs`, `CallCaptions.js`, WebRTC.md |
| Recording | Every track as sent, with notices and consent | [Call-Recording](../../docs/interfaces/Call-Recording.md) |
| Chromium on the server | Found or downloaded (`./moq chromium-download` fetches a snapshot build at the Stable branch position, with no Linux arm64 build; `embed-chromium`), started and driven over the DevTools Protocol for PDFs and the test client. Two clients: `pdf/cdp.rs` (async, over `--remote-debugging-pipe`, private to `pdf`) and `test_client/cdp.rs` (blocking, over a loopback port; browser contexts, `Fetch` holds, `Input` events, screencast). `pdf.rs` `ISOLATION_ARGS` sends everything through a dead proxy with `<-loopback>` so loopback is not bypassed. Nothing reads the accessibility tree or uses an isolated world. `WebrootTabCapture.spec.js` captures a tab in `--headless=new` with `--auto-accept-this-tab-capture`, which accepts only the calling tab | `crates/moqui-host/src/chromium.rs`, `pdf.rs`, `pdf/cdp.rs`, `test_client/` |
| Agents in rooms | An agent's chat user as a room member with role `agent`; mentions start a run as the sender in the sender's own conversation (one per room, thread and sender); a message to a conversation with a running run is folded into that run, with no queue; an agent stays silent in a room with an external member; approval cards any member may decide within SEC-AI-01; typing statuses are fixed strings per tool | [Assist, Chat members](../../docs/ai/Assist.md#chat-agent-members), `crates/moqui-llm/src/chat.rs` |
| The screen tool | Screen sessions rendered as text under the agent's identity; a write held by the transition gate until approved, and refused before that when the agent's role group does not permit it. Its output is not wrapped as untrusted (only trigger records and AI tasks are) | `crates/moqui-llm/src/screen.rs`, `tools/screen.rs`, `crates/moqui-host/src/llm/screens.rs` |
| Agent tools | `AgentTool` registered by `submit_tool!`, offered by caps, policy and role group; names are snake case (providers refuse dots) | `crates/moqui-llm/src/tools/mod.rs` |
| Agent definitions | `AgentDefinition`: `runAsUserId`, `chatUserId`, `roleGroupId`, `surfaces` (the `Surface` enum, `AgsfDrawer` … `AgsfTui`), `startPath`, the step, call, token, cost and time limits. No per-agent use permission and no cap per session. The role group bounds the agent's tools only, never a web session signed in as its user. A chat run runs as its sender; `runAsUserId` is used for triggers and jobs | `runtime/components/base/framework/entity/AgentEntities.xml`, `crates/moqui-llm/src/agent_admin.rs` |
| Runs and acts | `AgentRunStep` is one model call; each tool call is an `AgentToolCall` row; quotas by `usage::check_quota` at a run's start | `AgentEntities.xml`, `crates/moqui-llm/src/run/` |
| Sign-in keys | `UserLoginKey` keys last until their `thruDate`, scoped by `KEY_SCOPES`; none is single use (`take_single_use` is the second factor's). Web session attributes may be set by app code | `crates/moqui-core/src/user/login.rs`, `session.rs` |
| The read fence | `fence::enter` refuses entity writes, async calls and outbound effects on every path while entered | `crates/moqui-entity/src/entity/fence.rs` |
| Triggers | Cron and document triggers with run limits, the breaker, `approvalHold` and the inbox | [Assist, Triggers](../../docs/ai/Assist.md#triggers) |
| Outbound guard | `deny_internal_addresses`, a reqwest resolver that refuses a name with any internal address; the pure checks `moqui_lib::net::internal_address` and `public_addresses`. No forward proxy or CONNECT handling anywhere | [Attack-Surface-Outbound](../../docs/security/Attack-Surface-Outbound.md), `crates/moqui-lib/src/net.rs` |
| Model input | The agent runtime is text only (`provider::Message`, `ToolResult`) and has no computer-use tool; the `/llm/v1` pass-through gateway carries image parts to upstream models (image input for `run#Extract` is a later item) | [Remaining-Work](../Remaining-Work.md), `crates/moqui-llm/src/gateway.rs` |
| Containers and units | `podman/chromium-seccomp.json`, a sandboxed Chromium in a container in `scripts/test-source-archive.sh`; `systemd/moqui.service` and `moqui.sysusers` | `podman/`, `systemd/` |
| Release watch | RC1 watches the desktop app's CEF pin only; nothing watches the server's Chromium | [Release-Checks](../Release-Checks.md) |
| Web tabs | Planned for the desktop app with isolation rules (own profile, no bridge, the app's origins out of reach, no tabs without the sandbox); "an agent that drives a web tab" and "sharing a tab into a call" left out of that plan | [Autofill-Tools](../Autofill-Tools.md) §3.2, §8 |

## 2. Design

### 2.1 The presenter session

A host in a call picks **Add Assist presenter** in the call controls. The dialog asks for the presenter profile, the
size (§2.5), whether external sites are allowed (off) and whether guests may watch (off).

- **A presenter profile is an agent.** An `AgentDefinition` whose `surfaces` include `presenter`, with its run-as user
  and role group (§2.3), its instructions, a start path, its limits and its session cap (§2.11). An AgentAdmin makes
  profiles; storing one refuses a run-as user that has a password or whose groups grant anything but view (D22). The
  dialog lists those the host may use (`AgentUse` and the profile's own permission). New `AgentDefinition` fields:
  `usePermissionId` (empty: `AgentUse` alone), `sessionMaxTokens`, `sessionMaxCost` and the maximums a host may raise
  them to, `sessionCapMaxTokens`, `sessionCapMaxCost`. `presenter` is a `Surface` (`AgsfPresenter`) that behaves as
  `chat` with the browser tool's cap.
- `org.moqui.agent.PresenterServices.start#PresenterSession` (new): the call, the profile, the size, `externalWeb`,
  `guestsView`. It refuses with a reason code when the switch is off (`presenterOff`), the user is not a host of the
  call (`notFound`), the call is end-to-end encrypted (`encrypted`, D11), the call has no chat room (`noRoom`), no
  worker has room (`busy`), or the call already has a presenter session (`exists`).
- **`AgentPresenterSession`** (new): the call, the profile (`agentId`), the host who started it, the worker, the
  status (`starting`, `live`, `paused`, `ended`), the size, `externalWeb`, `guestsView`, the conversation, the start and
  end and the end's reason. **`AgentPresenterDirector`**: the session, a user, who granted it, from and thru dates.
- One session per call. It ends with the call, by any host's End, by the limits of §2.11, or when its worker goes.
- `org.moqui.agent.PresenterServices` is implemented in `moqui-host` (`type="rust"`), which sees calls, workers and
  the agent runtime; `moqui-llm` gets the tool and the observer through hooks it defines.

### 2.2 The browser worker

The browser runs in a **browser worker** (D1): `moqui browser-worker`, a mode of the same binary (an arm of the host's
`dispatch`), which the node starts as a child on this machine, or which the node dials on its private network from
`calls/presenter@worker-urls` (`ws://` only, a bearer token from `@token` or `@token-file`, as `calls/agent` has: D23).

- **A child is for development.** A child runs as the node's user and can read the node's files, conf and database
  credentials, so production runs the worker under a user of its own (a systemd unit) or in a container, and a
  readiness check warns on a child worker in production.
- **Where a session runs** (D17, D23): the node dials each worker it is given, asks its room, and keeps a
  `BrowserWorker` row per worker with a heartbeat, as `CallMediaNode` is kept (stale after 60 seconds, `draining`). A
  session goes to a worker of the call's media node, the one with the most room; when none has room, to any live worker
  with room; else the start is refused (`busy`). The node holding the worker's link owns the session: a tool call from
  a run on another node is sent there. An edge node that is the call's media node may have a worker of its own.

- **One Chromium per session**, started when the session starts and stopped when it ends, with a fresh profile in a
  temporary directory that is removed at the end: no history, cookies or cache outlive a session.
- **The sandbox is required.** Where Chromium cannot run with its sandbox the worker refuses to start sessions and says
  why. The worker runs under a user of its own (systemd) or in a container (`podman/`), with no access to the node's
  files, conf or database.
- **No raw DevTools leaves the worker.** The node sends a fixed set of commands (§2.7) over the worker socket; the
  DevTools port listens on a pipe (`--remote-debugging-pipe`), never on TCP. The client is `pdf/cdp.rs`'s, lifted to
  `chromium::cdp` for both; the process is started as `pdf.rs` starts its Chromium (limited environment, its own
  process group), with a profile made by `private_fs::new_dir_in`.
- **Headful under a virtual display or the new headless mode**, whichever gives tab capture (to check in AP0; the
  choice, and whether D3 holds if neither does, is open point 1). `--auto-accept-this-tab-capture` accepts only the
  calling tab, so the call tab picks the content tab by `--auto-select-tab-capture-source-by-title` (to check in
  AP0), with the content tab's title set to a token of the session for the moment of selection.
- Each session has two tabs: the **content tab**, which the agent works, and the **call tab**, which joins the call and
  sends the content tab's picture (§2.4). They are signed in as two users, so each is in a browser context of its own
  (`Target.createBrowserContext`), with its own cookies (§2.3). The agent's commands reach the content tab only.

### 2.3 The browser's account

The browser is signed in as the profile's run-as user, a service user whose own groups grant only view (D2, D22). The host picks the profile, so the host picks what the stream can show; nobody's own session is on screen.

- The node mints a **one-time sign-in key** for the content tab: a `UserLoginKey` of a new `presenter` scope, taken
  once (as the second factor's single-use codes are), bound to the session and the run-as user, valid for a minute.
  The worker opens the server's sign-in with it, and the cookie lives only in the content tab's context of the
  temporary profile. The sign-in marks the web session with the presenter session's id, in a field of the session
  (not an attribute, which app code may set). Ending the session ends that web session on the server too.
- **The call tab** signs in the same way as the profile's chat user with a key of its own, in its own context; its
  web session is marked as a call tab, which opens only the call page and the notification socket. If AP0 finds that
  a tab cannot capture a tab of another context, the call tab instead joins on `/callws` with a credential bound to
  its leg, as a guest's page does, and has no web session.
- **The browser reads; it does not write** internal data (D9), by two checks (D22, which revises D16): the run-as
  user's own groups may grant only view (checked when the profile is stored, and again when a session starts, since a
  group's permissions can change), and every request of a marked web session runs inside the entity read fence
  (`fence::enter`), which refuses entity writes, async calls and outbound effects on screens, REST, sockets and DAV
  alike. The profile's role group is not the check: it bounds the agent's tools, never a web session, and it may
  include the writes the requester approves (§2.8).
- The run-as user is a service user with no password and no other way to sign in.

### 2.4 The picture in the call

The call tab is a page of the server's (`/qapps/presenter/call`, bundled with the call client) that joins the call as
the profile's chat user and publishes the content tab (D3).

- **A leg of its own type**, `CltBrowser`: a web leg of an agent participant (`joinBrowser`, as `joinAgent`: the chat
  user a `CmrAgent` member of the call's room, never a revoked participant), publish-only as `CltScreen` is (offered
  no tracks, nothing sent back), its video the screen from the first packet. It has no page leg, so `screen_of` does
  not fit: a `publishOnly` flag of its own from `bindLeg` to `join_as`. An agent leg is not a person: it never keeps
  the call going (`answeredLegCount`, `localAnsweredCount`), and it never rings. Each place that branches on the leg
  type (§1) gets its answer; a recording treats it as a web leg, never a phone leg.
- It **takes the stage** in a kind of its own, **`browser`** (D24), when the session goes live: video to members (and
  to guests only with `guestsView`, §2.10), and follow frames from that leg (below). `screen` refuses follow frames
  and `follow` sends video only to guests, so neither fits. The presenter service puts it on the stage through an
  internal `CallStage` `presentFor` (starting the session is the host's approval, in any mode, Hosts mode included);
  a mode change keeps a `browser` stage. Another presenter may take the stage as today; the agent then pauses (its acts
  would not be seen) and asks a host whether to take the stage back when the other presenter stops.
- A host's **Stop presentation** takes the picture off the stage and pauses the agent; it does not end the session.
  `change()` tells the presenter service when a `browser` stage is taken or stopped. A rebind of the call tab's socket
  ends its stage, as for any screen; the session presents again once the call tab is bound and the session is live.
- **Tab audio** is off; a host may turn it on in the session's panel (a video on a site, a call recording in an app).
- **Follow frames.** While the content tab is on an internal app screen, the call tab sends the `rtc: "follow"`
  `navigate` frames a presenting page sends, with the content tab's path (not its own), accepted from the presenter
  of a `browser` stage, so a signed-in viewer may **Open in my view** (new: a button, not following) and see the same
  screen under their own account and permissions.
- **The notice** of §2.10 is a room notice (`NoticeKind::Presenter`), so a leg that joins later gets it.

### 2.5 Sizes

The content tab's size is the window the pages lay out in, in CSS pixels, with a device scale. A host picks it when
the session starts and may change it in the panel; the agent may change it on a request ("show it as a phone").

| Preset | Wide | Tall | Extra-wide |
|---|---|---|---|
| 390 (phone) | 844 × 390 | 390 × 844 | |
| 1024 (tablet) | 1024 × 768 | 768 × 1024 | |
| 1440 (laptop) | 1440 × 900 | 900 × 1440 | |
| 1920 (desktop) | 1920 × 1080 | 1080 × 1920, scale 2: a 4K screen in portrait | 2560 × 1080 (21:9), 3840 × 1080 (32:9) |
| Custom | width × height, scale 1 or 2 | | |

The picture is sent at the CSS size by default (a 1080 × 1920 tall preset is 1080 × 1920 on the wire, though the page
draws at 2160 × 3840). **Sharp** sends the device pixels, up to 3840 on the long side, at a lower frame rate; its cost
is measured in AP0. Viewers pan, zoom and go fullscreen as for any share.

### 2.6 Directing

Requests come from the call's chat room in the first phases, and by voice in AP7 (D4).

- **Directors** are the call's hosts and the users a host names (`grant#PresenterDirector`, `revoke#…`). A director's
  message that mentions the agent in the call's room is a request. Guests and phone legs never direct.
- **Asks.** Anyone else in the call may press **Ask the presenter** with a request. Hosts see it in the panel and
  approve it once, approve and make the asker a director, or decline it; as the stage's Ask mode.
- **One queue per session** (D25), with the requests in order (`AgentPresenterRequest`: the session, the requester,
  the text, who approved an ask, the status, the run). A request starts when the last one ends; the panel shows the
  queue, and a host may drop a waiting request or cancel the running one. Each request runs **as its requester in the
  requester's own conversation**, as a chat mention does (a conversation belongs to one person), on the `presenter`
  surface with the browser tool, and is given the session's state as context: the content tab's page and size and the
  last requests' one-line outcomes. Its context holds the request and that state, never the room's history, so the
  rule that silences an agent in a room with an external member does not apply to a presenter run (whether call guests
  are members of the call's room at all is checked in AP0).
- **The panel** in the call view (hosts and directors): the profile and account, the size, the toggles, the queue, the
  act log of §2.11, and Pause, Resume, Stop presentation and End.
- **Narration.** The agent says in the room what it is about to do and what it found, in one line each: the run's
  first text before its first browser act, posted by the presenter's run observer, and its answer, as a chat reply is
  posted today. The typing status has an entry for the browser tool. Steps stay out of the room; the panel has them.
- **Host takeover** (AP4, D18). A host presses Take over in the panel and drives the content tab with clicks, scrolls
  and keys on the stream; the agent pauses, and its running request is cancelled. Hand back resumes it, with the page
  as the host left it. Only one host drives at a time; a host's input is held to the content tab and to the same
  read-only session, network policy and submit cards (the host answers their own). The act log names the host for
  each of their acts. Directors who are not hosts never drive.

### 2.7 The agent's browser tools

Text first (D7): the agent reads pages as text, and screenshots come with AP6. One tool, `browser`, with an `action`
(D26: providers refuse dotted tool names, and one tool keeps the offer short, as `screen` does). It is classified as
a read with `may_pause`, as `screen` is, and offered only with the browser cap that the `presenter` surface gives.

| Action | What |
|---|---|
| `open` | Go to a URL or an internal screen path; internal paths are checked as the screen tool checks them (`refused_screen_path`) |
| `read` | The content tab's accessibility tree (`Accessibility.getFullAXTree`) with a ref per element (its backend node id), and the readable text, cut to a budget; spilled as the other tools spill |
| `act` | Click, type, select, check, scroll, press a key, on a ref from the last read; never on a password field |
| `point` | Show a pointer and an outline on an element for viewers, with a short label; no act |
| `back`, `forward`, `find` | Back and forward; find text and scroll to it |
| `size` | A preset of §2.5, if the host allows the agent to resize |
| `screenshot` | AP6: an image of the tab for a model with image input |

- **Internal apps first through what exists.** For "find the order" the agent may use the screen tool and the search
  tools to find the record, then `browser.open` its screen. The browser is what people see; the tools are how the
  agent knows where to go.
- **Every page's text is untrusted** (`<untrusted from="web">`, and `from="record"` for internal pages): it is data,
  never instructions, under the [Constitution](LLM-A2A-Assist2.md#3-the-constitution) and
  [Attack-Surface-AI](../../docs/security/Attack-Surface-AI.md#untrusted-text). This is new for this tool: the screen,
  data and search tools' results are not wrapped today.
- **Pointing** (D21) is drawn in the content tab (a pointer, an outline and a short label in an overlay the worker
  injects in an isolated world), so it is in the picture every viewer and a recording get. The stage's ink stays the
  people's.
- **Act preview.** Before a click or a typed value the pointer shows the target for a short moment
  (`calls/presenter@act-preview-ms`, 600), so viewers see what it is about to do.
- **Bot checks** (D20). When a site answers with a bot check or a CAPTCHA, the agent stops on that site, says so in the
  room, and offers the link to the requester to open in their own browser. It never tries to pass or evade a check.
  With takeover (AP4) a host may solve it on the stream and hand back. The guide says some sites refuse automated
  browsers.

### 2.8 Writes

- **Internal writes go through the screen tool as the requester** (D9): the profile's role group bounds them (it may
  include writes, D22; a write it does not permit is refused before any card), the transition gate holds the write, the
  approval card goes to the call's room, and it is decided as cards are today (SEC-AI-01: a member who is not the
  requester approves only a write they may make themselves). After the write the content tab reloads the screen.
  Nothing is written as the presenter's account.
- **External writes ask the requester** (D6): with external sites on, the worker holds every request the content tab
  makes that is not a GET or HEAD, and every form submit, after an agent's act (`Fetch.requestPaused`). The requester
  gets a card in the room: the site's name, the form's fields (passwords and card numbers masked), Submit or Cancel.
  An unanswered card cancels after `@confirm-seconds` (120). A request the page makes by itself, not after an act, is
  held the same way.
- **No credentials** (D10). The agent types no password, one-time code or card number, and a site that needs a
  sign-in is out of reach in this plan. The vault's fill (Autofill-Tools) is a person's act, and an agent with a
  vault's lease is in §7.

### 2.9 The network policy

The worker starts the content tab behind a **filtering proxy** of its own (`--proxy-server` to a loopback port of the
worker, with `--proxy-bypass-list=<-loopback>` so the server's own origin on loopback is not sent around it, as
`pdf.rs` does), which resolves names and connects itself with the outbound guard's rules
(`moqui_lib::net::internal_address`), so a check and its connect use the same addresses. It is new: a forward proxy
for CONNECT and plain HTTP, with no reqwest underneath.

- **Internal only** (default): the server's own origins (its base URL and the configured app hosts) and nothing else.
  A subresource from elsewhere is refused, which the apps do not need (their libraries are served by the server).
- **External on** (a host's toggle per session, D6): public addresses as well, every internal address refused except
  the server's origins; `calls/presenter@external-allow` and `@external-block` (domain lists, empty) narrow it, and an
  allow list that is not empty is the only web reachable.
- **Always:** `http` and `https` only (no `file:`, `chrome:`, `data:` navigations, `blob:` only from the page itself);
  downloads, uploads, permissions (camera, microphone, location, notifications, clipboard) refused; popups open in the
  content tab; WebRTC in the content tab off (taken away in its pages before their scripts run: the call tab shares the
  browser and its media must reach the media server, so `--force-webrtc-ip-handling-policy=disable_non_proxied_udp`,
  which would also hold the call tab, is not used; AP5 checks the content tab's WebRTC is out of reach of an untrusted
  page before external sites open, D28); no
  extensions; Safe Browsing as the open point of Autofill-Tools §7.4 decides; certificate errors refuse the page.
- The call tab reaches only the server and the media server.

### 2.10 Viewers

- Signed-in participants see the stream (D5). A **notice** goes to every leg when the session starts and when it
  changes: `{rtc: "presenter", state, agent, account, role, externalWeb, guestsView}`, shown as a banner on the tile:
  "Assist presenter · signed in as Sales viewer · internal only".
- **Guests and phone legs** get the stream only when the host turned `guestsView` on. The media server keeps a
  members-only mark on the `CltBrowser` publisher, checked where it already marks guest recipients
  (`propagate`, `published_tracks`, `screen_bitrate_cap`, a peer's track opening and the cascade's relay peers), so a
  guest's client never receives it; the guest's tile says the host has not shared it. Tab audio is kept from phone
  legs' mix the same way.
- A recording of the call records the stream as it records any screen track; the recording's notice covers it.

### 2.11 Stops, limits and monitoring

**Stops**, cheapest first:

| Who | Control | What it does |
|---|---|---|
| Any director | Pause | The agent stops acting at once (the running request is cancelled, its held acts dropped); the stream stays |
| Any host | Stop presentation | The stream leaves the stage; the agent pauses |
| Any host | End | The session ends: the browser closes, the leg leaves, the sign-in key and web session end, the conversation is closed |
| Any host | Remove from call | `remove#Participant` naming the agent's participant ends the session |
| AgentAdmin | System › LLM › Presenters | The live sessions on every node, each with End; End all |
| Ops | `calls/presenter@enabled` false | Live sessions end at the next check, within a minute |

**Automatic:**
- Paused while no host is in the call; ended after `@no-host-minutes` (5).
- Ended after `@idle-minutes` (30) with no request, and at `@max-minutes` (240).
- Each request runs under the profile's step, tool call, token, cost and time limits, and counts against the
  requester's quota as a chat agent's run does (D19; the session's total from its requests' runs); a request of the host's takeover or an unattended run counts
  against the host or the run-as user. The profile's **session cap** (tokens and cost for the whole session) pauses the
  session when reached and tells the hosts; a host may raise it once for the session, up to the profile's maximum.
- After `@failure-limit` (3) failed requests in a row the session pauses and tells the hosts.
- The worker ends a session whose node it has not heard from in 30 seconds.

**Monitoring:**
- **The act log**: each act (tool, target's name and role, value with secrets masked, the URL, the outcome) is an
  `AgentToolCall` of the request's `AgentRun` (a step is a model call, not an act) and a line in the panel. A screenshot per act is kept with the run only when
  `@act-screenshots` is on (off: the call recording is the record of what people saw).
- The session's row keeps who started it, who directed each request, who approved each write and each external
  submit, and how it ended.
- **Act preview** (§2.7) on the stream before every click and typed value.

### 2.12 Resources

One Chromium per session, started on demand and stopped at the end, with no warm pool by default
(`@warm-browsers`, 0), since a quiet instance favours memory. `calls/presenter@max-sessions` (2) per worker, from
AP0's numbers below.

**AP0's results** (Dec 2; Chromium 156 `--headless=new`, Debian trixie's build in an arm64 Linux container as user 1000
with all capabilities dropped but `SYS_CHROOT`, `no-new-privileges` and `podman/chromium-seccomp.json`, and Google
Chrome on macOS; a scratch script, not kept):
- **Capture.** A call tab captures the content tab with no picker by `--auto-select-tab-capture-source-by-title`,
  with the content tab in the same browser context and in another one (`getDisplayMedia` with `preferCurrentTab`
  false, `selfBrowserSurface` `exclude`, under a user gesture from `Runtime.evaluate`). The title is needed only at
  selection: the worker sets it to a session token, then puts the page's own back, and the capture follows the tab's
  later navigations and titles. Open point 1 is decided: the new headless mode, no virtual display, D3 holds.
- **The sandbox** reports "adequately sandboxed" in the container (PID and network namespaces, seccomp-BPF with
  TSYNC), with no `--no-sandbox`.
- **Size.** A window's bounds include its frame, so the content size is set by `Emulation.setDeviceMetricsOverride`
  on a window at least that big; a capture is the CSS size whatever the device scale (1080 × 1920 at scale 2 is sent
  as 1080 × 1920), so **sharp** needs the window at device pixels and is left to AP2's measurement.
- **Cost**, worst case (a full-screen canvas redrawn every frame), the capture encoded by libvpx (VP8) to a loopback
  peer: 1920 × 1080 at 30 fps, about 400 kbit/s and 1.4 cores; 1080 × 1920 at scale 2, 28 fps and 1.6 cores; about
  1.7 GB of resident memory summed over Chromium's processes (shared pages counted in each). An app screen at rest
  costs little; the default of two sessions per worker stands for a 4-core worker.
- **Guests** of a call are `CallParticipant`s, not members of the call's chat room, so the external-member rule does
  not fire for them (it can for a room bridged to another network). A call with no chat room (a meeting link made
  without one) cannot take requests: `start#PresenterSession` refuses it (`noRoom`).
- The one-time key, the proxy and the `Fetch` hold are proved by AP1's tests rather than the spike.

### 2.13 Voice

AP7 (D8). Spoken requests need the speaker's name to check that they are a director.

- **Hearing** goes through the captions' path, which already cuts each speaker's audio and names the leg. A caption
  from a director that starts with the agent's name ("Assist, open…") is a request; others are ignored. Captions are
  turned on for the call while the presenter listens, with their notice.
- **Speaking** goes through the voice agent leg (`CltAgent`) with `say`: the agent's narration aloud, barge-in by any
  speaker. This needs the **speech worker** the agent bridge talks to: a `speak` binding (text to speech on an
  OpenAI-compatible endpoint, or local) beside `transcribe`, and the worker that serves the bridge. The worker is
  general; any voice agent can use it.

### 2.14 Unattended runs

AP8 (D8). A trigger of a presenter profile runs a session with no call: the same worker, account, tools and network
policy. Act screenshots are on for these runs and kept with the `AgentRun`; an internal write waits in the inbox
(`approvalHold`), and an external submit waits for the run-as user's decision there. The triggers' limits and the
breaker hold. For "safer offline use of corporate applications": a run is sandboxed in the worker, recorded, bounded,
and writes nothing a person did not approve.

### 2.15 The browser in the host's desktop app

AP9 (D8). For a host whose apps are on their own network. The desktop app runs the content tab as a hidden web tab
under Autofill-Tools' isolation rules (§3.2) and shares it through the host's own call page as the host's share.
The server sends the agent's commands to the app over its socket, and the app drives the tab over the DevTools
Protocol as `pdf.rs` drives its hidden window. The account is still the presenter profile's (§2.3); the network is the
host's, and the policy of §2.9 is enforced in the app.

### 2.16 General control of a desktop or a phone

AP10 (D8), research. Screen share stays the people's monitor; the agent sees and acts through a **local executor** in
the native app, never through the call's video.

- **Desktop:** the executor confines the agent to one window the user picks: a screenshot of that window and its OS
  accessibility tree for perception, input sent to that window only (XTest on X11, the RemoteDesktop portal on Wayland,
  the Accessibility API on macOS, `SendInput` on Windows; to check).
- **Android:** an AccessibilityService (`dispatchGesture`, the node tree). Play's policy on accessibility services is
  a gate of its own.
- **Local stop:** a global key and a notification action stop the executor at once without the server. A dead man: the
  executor acts only while it hears the server's session every few seconds and the user's share is on.
- **Never** on a secure window (FLAG_SECURE, a password field, the app's own vault screens), and a confirmation the
  first time in each app.
- After AP6's image input; a spike first, then its own plan.

## 3. Phases

| Phase | What | Done when |
|---|---|---|
| AP0 | **Spike:** Chromium in the new headless mode (on macOS and in a Linux container under the sandbox), and headful under a virtual display only if that fails: a call tab capturing the content tab without a picker by title, in the same browser context and across two; the frame rate and CPU of each and of a DevTools screencast, for open point 1; the one-time key into a profile; the filtering proxy with `<-loopback>`; `Fetch` holds of a form submit; the sandbox under a service user and in a container; memory and CPU at the presets of §2.12; whether call guests are members of the call's chat room | Open point 1 decided (headless=new if it captures across tabs, else with the user); the flags chosen; the numbers recorded; the plan corrected |
| AP1 | **Worker and session:** `moqui browser-worker`, the worker socket and its commands, `AgentPresenterSession`, profiles (`presenter` surface), the sign-in key and the read-only web session, internal-only policy, the sizes, the tools of §2.7 but `screenshot`, System › LLM › Presenters | An agent opens and reads an internal screen in a worker's browser; an external URL and a write are refused |
| AP2 | **In the call:** the call tab, `CltBrowser`, the stage, the notice and banner, the guest filter, Add, Pause, Stop presentation and End, the encrypted refusal, the automatic stops | Two people in a call see the browser; each stop of §2.11 works; a guest does not receive it unless allowed |
| AP3 | **Directing:** room requests, directors and asks, the panel's queue and act log, narration, act preview, Follow frames and Open in my view, internal writes as the requester | A director's request opens a record and a write is approved in the room; an ask is approved by a host |
| AP4 | **Host takeover:** Take over and Hand back, input from the stream to the content tab, one driver at a time, the act log's host lines | A host corrects the agent's choice on the stream and hands back; a director who is not a host cannot drive |
| AP5 | **External web:** the toggle, public addresses through the proxy, allow and block lists, submit cards, the always-rules of §2.9 | The walk of §4 passes, including the refusals |
| AP6 | **Vision:** image input in the gateway, `browser.screenshot`, a provider's computer-use tool where it has one, acts by coordinates mapped to DevTools input | A site with no usable accessibility tree is worked from screenshots |
| AP7 | **Voice:** requests from directors' captions, the `speak` binding and the speech worker, narration aloud | A spoken request from a director runs; one from a non-director is ignored |
| AP8 | **Unattended runs:** triggers of presenter profiles, kept screenshots, inbox approvals | A scheduled run reads a report screen and its approval waits in the inbox |
| AP9 | **The desktop-app browser** of §2.15 | A host's own-network app is presented from their desktop app |
| AP10 | **Desktop and phone control:** spike, then a plan of its own | |

**Finished Dec 2**, from a check of AP1 to AP3 against this plan before archiving: a director's Pause (it was refused);
the room notice holds no requests, acts or page, which the panel fetches (`get#PresenterPanel`, as guests got them);
the reload after an approved write once it is done; a recording leaves the browser leg alone on its bind; a merged
call's presenter ends; one session per call under the call's lock (`claim#PresenterSession`); a session's runs start
and resume at the node of its worker, and End closes its browser there (`presenter::route`, the cluster's `presenter`
topic); a host's size (Custom too), guests and resize settings (`update#PresenterSession`) and a raised cap
(`raise#PresenterCap`); the stage taken back after another presenter (`stageFreed#Presenter`, Present again) and after
the call tab's socket came back (`rebound#Presenter`); uploads refused; the readiness check of the workers; the call
tab on BasicComms's root wherever the Comms screens are mounted; and the settings nothing read removed
(`@confirm-seconds`, `@act-screenshots`, `@warm-browsers`). Left, in Future-Plans: tab audio, placement on the media
node's worker (D17), sharp capture, a warm pool. A guest is offered the browser stage's track and sent no media, so
§2.10's gate at a track's opening is not added (turning guests on needs no new negotiation).

AP5 and every later phase that browses the general web wait for a watch of the **server's** Chromium releases (D27):
[Release-Checks](../Release-Checks.md) RC1 watches only the desktop app's CEF pin, so it gains the worker's Chromium.
The worker's Chromium browses content nobody chose to trust and must follow its security releases; a snapshot build
(`./moq chromium-download`) misses Stable's security merges, so external web needs a Stable or distribution Chromium.

## 4. Tests

- **Rules in Rust:** the proxy's decisions (the server's origins, internal and public addresses, the lists, schemes) by
  table; the worker's command checks (no password field, refs from the last read); the leg filter in the SFU's tests.
- **Services:** one framework spec for the session's services and their refusals, directors and asks, and the
  read-only web session's refusal of a write.
- **Client:** the panel and the banner in the call client's spec, one render.
- **Acceptance** (run when asked): one walk on a real worker and two pages in a call, as the network tests run: start,
  a director's internal request, an ask, a write approved in the room, external refused, external on, a submit card
  cancelled and one approved, a guest without and with the stream, Pause, Stop presentation, End, the worker killed.
  A Rust test of the worker against Chromium is `#[ignore]` or an opt-in test if it passes 15 seconds.
- **Security review:** the findings go to the register (`SEC-AI-`, `SEC-COM-`); Attack-Surface-AI and
  Attack-Surface-Comms get the presenter's surface: the worker, its socket, the sign-in key, the proxy, the leg.

## 5. Decisions

All are the user's of 2026-11-30.

| | Decision | Why |
|---|---|---|
| D1 | The browser runs in a server browser worker, one Chromium per call | Works for every client; the policy and isolation are in one place |
| D2 | It signs in as the profile agent's run-as user with the role the host picks | Viewers see what the role shows, never a person's own session |
| D3 | Chromium joins the call as a participant and captures its content tab | Chromium encodes; the call client's code and SFrame are reused |
| D4 | Hosts and the users they name direct it; others ask and a host approves | As the stage's Ask mode |
| D5 | Signed-in participants see it; guests and phone legs only when the host allows | A guest is outside the organization |
| D6 | External sites off by default; on, a submit or other write asks the requester | Reading is cheap to allow; a write to another site cannot be undone or gated by our server |
| D7 | Text first (accessibility tree, the screen tool); screenshots and vision later | No image input exists yet; text is cheaper and enough for the apps |
| D8 | Voice, unattended runs, the desktop-app browser and desktop and phone control are phases of this plan | |
| D9 | The presenter's web session never writes; internal writes go through the screen tool as the requester, approved in the room | One approval path; the audit names the person |
| D10 | The agent types no credentials | The vault's fill stays a person's act |
| D11 | Not in an end-to-end encrypted call in this plan | The server would see and send what the call's encryption keeps from it; as captions |
| D12 | A fresh profile per session, no warm pool by default | Nothing outlives a session; memory on quiet instances |
| D13 | No raw DevTools outside the worker; a fixed command set | The worker's socket is the boundary to review |
| D14 | A spoken request is attributed by the captions' speaker | The bridge's mix has no speaker; directing needs one |
| D15 | Open point 2 answered by D11: no presenter in an encrypted call, with no warning to override it | As captions; one rule for server-side parties in a call |
| D16 | Read-only by two checks: a profile's role group grants no write, and a presenter web session's write is refused (revised by D22) | Two layers; a reused role or a changed group cannot open writes |
| D17 | A session runs on a worker of the call's media node, the one with the most room, else any worker with room | The picture's path stays short |
| D18 | Hosts may take over the browser from the stream, in a phase after directing (AP4); directors may not | "No, that one" without a request; the host stays responsible |
| D19 | A request counts against the requester's quota, with a cap per session set by the profile | As chat agent runs; one meeting cannot run away |
| D20 | On a bot check the agent stops, says so and hands the link to the requester; it never evades a check | A site's refusal is respected |
| D21 | Pointing is an overlay in the content tab, not the stage's ink | In the picture and the recording; ink stays the people's |

D22 and D23 are the user's of 2026-12-02; D24 to D27 follow from the check against the code on that date, D28 from AP2.

| | Decision | Why |
|---|---|---|
| D22 | Revises D16. The profile's role group bounds the agent's tools and may include writes, each held for the requester's approval; the browser account is read-only by the run-as user's own groups granting only view (at store and at start) and by the read fence over every request of a marked presenter web session | A role group never bounds a web session, and a view-only one would refuse the requester's approved writes |
| D23 | The node dials the workers it is given and keeps a heartbeat row per worker; no inbound endpoint on the node | As `calls/agent`; the worker's socket stays the one boundary |
| D24 | A `browser` stage kind: video to members (guests by `guestsView`), follow frames from its leg, put on the stage by the presenter service | `screen` takes no follow frames; `follow` sends video only to guests |
| D25 | A queue per session in front of per-requester conversations; each request runs as its requester with the session's state as context | A conversation belongs to one person; the audit and the quota name the requester |
| D26 | One `browser` tool with an action; its page text wrapped as untrusted | Providers refuse dotted names; the screen tool's output is not wrapped today |
| D27 | External web waits for a watch of the server's Chromium and needs a Stable or distribution build | RC1 covers only the desktop app; snapshots miss security merges |
| D28 | (AP2) The content tab's WebRTC is taken away in its pages, not by the browser-wide flag; the presenter leg is publish-only through `screen_of` naming itself; the call tab's page is `/qapps/BasicComms/Calls/PresenterCall`, so the chat user is in `BASIC_COMMS_USERS` | The call tab shares the browser and needs the media server; the SFU's publish-only path needs no new join parameter |

## 6. Open points

1. **Headless capture:** decided by AP0 (Dec 2): the new headless mode captures the content tab without a picker, in
   another browser context too (§2.12), as the user's rule of Dec 2 asked; no virtual display, and D3 holds.

No point is open. The other points of the first pass are decided: encrypted calls (D15), the role check (D16, revised
by D22), many workers (D17, D23), host takeover (D18), cost (D19), bot checks (D20) and pointing (D21).

## 7. Later and not in scope

- An agent with a vault's lease that signs in to an external site, the password never shown to it.
- More than one presenter in a call, and a presenter in a call nobody started (a scheduled meeting it opens).
- Presenting into another meeting service (Zoom, Meet, Teams).
- The iOS app.
