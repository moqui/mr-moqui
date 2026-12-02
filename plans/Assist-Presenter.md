# Assist presenter

Status 2026-11-30: plan, first pass; nothing built. Decisions D1 to D21 are the user's of 2026-11-30; open point 1
waits on AP0. The facts of §1 were read from the code and guides on this date; the items marked "to check" are checked
in AP0 before anything depends on them.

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
| The stage | One presenter at a time; hosts choose Anyone, Hosts or Ask; a host stops a presentation; the media server checks stage ownership before it forwards screen video | [WebRTC, Presenting in a call](../docs/interfaces/WebRTC.md#presenting-in-a-call), `crates/moqui-host/src/notws/rtc.rs` |
| Present this screen | The presenter's app screens followed by each signed-in viewer under their own account; an access message where they may not read the record | `crates/moqui-host/src/rtc/follow.rs`, `js/WebrootCall.js` (`followPath`) |
| A publish-only leg | The Android screen leg (`CltScreen`): a participant's leg that only sends video, offered no tracks, gated by the stage, SFrame-sealed in an encrypted call | `crates/moqui-mobile/src/screen.rs`, WebRTC.md |
| A voice agent leg | `CltAgent`: the room's audio to a speech worker over a WebSocket and its voice back, barge-in, visemes, the played clock; joined by an app's service from the agent user's `moqui.call.agentService` preference. No app uses it and no speech worker is in the repository | `crates/moqui-host/src/rtc/agent.rs`, [Call-Agent](../docs/interfaces/Call-Agent.md), `CallAgent.spec.js` |
| Captions | The call's audio tapped on the media node, per speaker, sent to the `transcribe` binding; refused in an encrypted call | `crates/moqui-host/src/rtc/captions.rs`, WebRTC.md |
| Recording | Every track as sent, with notices and consent | [Call-Recording](../docs/interfaces/Call-Recording.md) |
| Chromium on the server | Found or downloaded (`./moq chromium-download`, `embed-chromium`), started and driven over the DevTools Protocol for PDFs and the test client | `crates/moqui-host/src/chromium.rs`, `pdf.rs`, `test_client/browser.rs` |
| Agents in rooms | An agent's chat user as a room member with role `agent`; mentions start a run as the sender; approval cards any member may decide within SEC-AI-01 | [Assist, Chat members](../docs/ai/Assist.md#chat-agent-members) |
| The screen tool | Screen sessions rendered as text under the agent's identity; a write held by the transition gate until approved | `crates/moqui-llm/src/screen.rs`, `crates/moqui-host/src/llm/screens.rs` |
| Agent definitions | `AgentDefinition`: `runAsUserId`, `chatUserId`, `roleGroupId`, `surfaces`, `startPath`, the step, call, token, cost and time limits | `framework/entity/AgentEntities.xml` |
| Triggers | Cron and document triggers with run limits, the breaker, `approvalHold` and the inbox | [Assist, Triggers](../docs/ai/Assist.md#triggers) |
| Outbound guard | `deny_internal_addresses`, a resolver that refuses a name with any internal address | [Attack-Surface-Outbound](../docs/security/Attack-Surface-Outbound.md) |
| Model input | Text only: no image input in the gateway and no computer-use tool (image input for `run#Extract` is a later item) | [Remaining-Work](Remaining-Work.md) |
| Web tabs | Planned for the desktop app with isolation rules (own profile, no bridge, the app's origins out of reach, no tabs without the sandbox); "an agent that drives a web tab" and "sharing a tab into a call" left out of that plan | [Autofill-Tools](Autofill-Tools.md) §3.2, §8 |

## 2. Design

### 2.1 The presenter session

A host in a call picks **Add Assist presenter** in the call controls. The dialog asks for the presenter profile, the
size (§2.5), whether external sites are allowed (off) and whether guests may watch (off).

- **A presenter profile is an agent.** An `AgentDefinition` whose `surfaces` include `presenter`, with its run-as user
  and role group (§2.3), its instructions, a start path, its limits and its session cap (§2.11). An AgentAdmin makes
  profiles; storing one refuses a role group that grants any write (D16). The dialog lists those the host may use
  (`AgentUse` and the profile's own permission).
- `org.moqui.agent.PresenterServices.start#PresenterSession` (new): the call, the profile, the size, `externalWeb`,
  `guestsView`. It refuses with a reason code when the switch is off (`presenterOff`), the user is not a host of the
  call (`notFound`), the call is end-to-end encrypted (`encrypted`, D11), no worker has room (`busy`), or the call
  already has a presenter session (`exists`).
- **`AgentPresenterSession`** (new): the call, the profile (`agentId`), the host who started it, the worker, the
  status (`starting`, `live`, `paused`, `ended`), the size, `externalWeb`, `guestsView`, the conversation, the start and
  end and the end's reason. **`AgentPresenterDirector`**: the session, a user, who granted it, from and thru dates.
- One session per call. It ends with the call, by any host's Stop, by the limits of §2.11, or when its worker goes.

### 2.2 The browser worker

The browser runs in a **browser worker** (D1): `moqui browser-worker`, a mode of the same binary, which the node
starts as a child on this machine, or one the node reaches on its private network by `calls/presenter@worker-url`
(`ws://` only, a bearer token from `@worker-token` or `@worker-token-file`, as `calls/agent` has).

- **Where a session runs** (D17): workers register with a node and report their room. A session goes to a worker of
  the call's media node, the one with the most room; when none has room, to any registered worker with room; else the
  start is refused (`busy`). An edge node that is the call's media node may have a worker of its own.

- **One Chromium per session**, started when the session starts and stopped when it ends, with a fresh profile in a
  temporary directory that is removed at the end: no history, cookies or cache outlive a session.
- **The sandbox is required.** Where Chromium cannot run with its sandbox the worker refuses to start sessions and says
  why. The worker runs under a user of its own (systemd) or in a container (`podman/`), with no access to the node's
  files, conf or database.
- **No raw DevTools leaves the worker.** The node sends a fixed set of commands (§2.7) over the worker socket; the
  DevTools port listens on a pipe (`--remote-debugging-pipe`), never on TCP.
- **Headful under a virtual display or the new headless mode**, whichever gives tab capture (to check in AP0; the
  choice, and whether D3 holds if neither does, is open point 1). Chromium gets the flags that pick the capture
  source without a picker (`--auto-select-tab-capture-source-by-title` or `--auto-accept-this-tab-capture`; to check
  in AP0).
- Each session has two tabs: the **content tab**, which the agent works, and the **call tab**, which joins the call and
  sends the content tab's picture (§2.4). The agent's commands reach the content tab only.

### 2.3 The browser's account

The browser is signed in as the profile's run-as user, limited to the profile's role group, as a run of that agent is
(D2). The host picks the profile, so the host picks what the stream can show; nobody's own session is on screen.

- The node mints a **one-time sign-in key** for the session: single use, bound to the session and the run-as user,
  valid for a minute. The worker opens the server's sign-in with it in both tabs, and the session's cookie lives only
  in the temporary profile. Ending the session ends that web session on the server too.
- **The browser reads; it does not write** internal data (D9), by two checks (D16): a profile's role group may grant
  only view permissions (checked when the profile is stored, and again when a session starts, since a group's
  permissions can change), and the server refuses a write from a presenter web session whatever the role says (a mark
  on the web session). Writes go through the screen tool as the requester (§2.8).
- The run-as user is a service user with no password and no other way to sign in.

### 2.4 The picture in the call

The call tab is a page of the server's (`/qapps/presenter/call`, bundled with the call client) that joins the call as
the profile's chat user and publishes the content tab (D3).

- **A leg of its own type**, `CltBrowser`: a web leg of an agent participant, publish-only as `CltScreen` is (offered no
  tracks, nothing sent back), its video the screen from the first packet. An agent leg is not a person: it never keeps
  the call going, and it never rings.
- It **takes the stage** (`kind` `screen`) when the session goes live. Starting the session is the host's approval in
  Ask mode. Another presenter may take the stage as today; the agent then pauses (its acts would not be seen) and asks
  a host whether to take the stage back when the other presenter stops.
- A host's **Stop presentation** takes the picture off the stage and pauses the agent; it does not end the session.
- **Tab audio** is off; a host may turn it on in the session's panel (a video on a site, a call recording in an app).
- **Follow frames.** While the content tab is on an internal app screen, the call tab sends the `rtc: "follow"`
  `navigate` frames a presenting page sends, so a signed-in viewer may **Open in my view** and see the same screen
  under their own account and permissions.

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
- **One conversation per session**, with the requests in order. A request runs while the last one runs only as a
  queue: the panel shows the queue, and a host may drop a waiting request or cancel the running one.
- **The panel** in the call view (hosts and directors): the profile and account, the size, the toggles, the queue, the
  act log of §2.11, and Pause, Resume, Stop presentation and End.
- **Narration.** The agent says in the room what it is about to do and what it found, in one line each, as its
  typing status does today. Steps stay out of the room; the panel has them.
- **Host takeover** (AP4, D18). A host presses Take over in the panel and drives the content tab with clicks, scrolls
  and keys on the stream; the agent pauses, and its running request is cancelled. Hand back resumes it, with the page
  as the host left it. Only one host drives at a time; a host's input is held to the content tab and to the same
  read-only session, network policy and submit cards (the host answers their own). The act log names the host for
  each of their acts. Directors who are not hosts never drive.

### 2.7 The agent's browser tools

Text first (D7): the agent reads pages as text, and screenshots come with AP6.

| Tool | What |
|---|---|
| `browser.open` | Go to a URL or an internal screen path; internal paths are checked as the screen tool checks them |
| `browser.read` | The content tab's accessibility tree with a ref per element, and the readable text, cut to a budget; spilled as the other tools spill |
| `browser.act` | Click, type, select, check, scroll, press a key, on a ref; never on a password field |
| `browser.point` | Show a pointer and an outline on an element for viewers, with a short label; no act |
| `browser.back`, `browser.find` | Back and forward; find text and scroll to it |
| `browser.size` | A preset of §2.5, if the host allows the agent to resize |
| `browser.screenshot` | AP6: an image of the tab for a model with image input |

- **Internal apps first through what exists.** For "find the order" the agent may use the screen tool and the search
  tools to find the record, then `browser.open` its screen. The browser is what people see; the tools are how the
  agent knows where to go.
- **Every page's text is untrusted** (`<untrusted from="web">`, and `from="record"` for internal pages): it is data,
  never instructions, under the [Constitution](archive/LLM-A2A-Assist2.md#3-the-constitution) and
  [Attack-Surface-AI](../docs/security/Attack-Surface-AI.md#untrusted-text).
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

- **Internal writes go through the screen tool as the requester** (D9): the transition gate holds the write, the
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
worker), which resolves names and connects itself with the outbound guard's rules, so a check and its connect use the
same addresses.

- **Internal only** (default): the server's own origins (its base URL and the configured app hosts) and nothing else.
  A subresource from elsewhere is refused, which the apps do not need (their libraries are served by the server).
- **External on** (a host's toggle per session, D6): public addresses as well, every internal address refused except
  the server's origins; `calls/presenter@external-allow` and `@external-block` (domain lists, empty) narrow it, and an
  allow list that is not empty is the only web reachable.
- **Always:** `http` and `https` only (no `file:`, `chrome:`, `data:` navigations, `blob:` only from the page itself);
  downloads, uploads, permissions (camera, microphone, location, notifications, clipboard) refused; popups open in the
  content tab; WebRTC in the content tab off (`--force-webrtc-ip-handling-policy=disable_non_proxied_udp`); no
  extensions; Safe Browsing as the open point of Autofill-Tools §7.4 decides; certificate errors refuse the page.
- The call tab reaches only the server and the media server.

### 2.10 Viewers

- Signed-in participants see the stream (D5). A **notice** goes to every leg when the session starts and when it
  changes: `{rtc: "presenter", state, agent, account, role, externalWeb, guestsView}`, shown as a banner on the tile:
  "Assist presenter · signed in as Sales viewer · internal only".
- **Guests and phone legs** get the stream only when the host turned `guestsView` on. The media server keeps a leg
  filter on the `CltBrowser` leg's video, as it gates screen video by the stage, so a guest's client never receives
  it; the guest's tile says the host has not shared it.
- A recording of the call records the stream as it records any screen track; the recording's notice covers it.

### 2.11 Stops, limits and monitoring

**Stops**, cheapest first:

| Who | Control | What it does |
|---|---|---|
| Any director | Pause | The agent stops acting at once (the running request is cancelled, its held acts dropped); the stream stays |
| Any host | Stop presentation | The stream leaves the stage; the agent pauses |
| Any host | End | The session ends: the browser closes, the leg leaves, the sign-in key and web session end, the conversation is closed |
| Any host | Remove from call | `leave#Call` naming the agent's leg ends the session |
| AgentAdmin | System › LLM › Presenters | The live sessions on every node, each with End; End all |
| Ops | `calls/presenter@enabled` false | Live sessions end at the next check, within a minute |

**Automatic:**
- Paused while no host is in the call; ended after `@no-host-minutes` (5).
- Ended after `@idle-minutes` (30) with no request, and at `@max-minutes` (240).
- Each request runs under the profile's step, tool call, token, cost and time limits, and counts against the
  requester's quota as a chat agent's run does (D19); a request of the host's takeover or an unattended run counts
  against the host or the run-as user. The profile's **session cap** (tokens and cost for the whole session) pauses the
  session when reached and tells the hosts; a host may raise it once for the session, up to the profile's maximum.
- After `@failure-limit` (3) failed requests in a row the session pauses and tells the hosts.
- The worker ends a session whose node it has not heard from in 30 seconds.

**Monitoring:**
- **The act log**: each act (tool, target's name and role, value with secrets masked, the URL, the outcome) is a step
  of the request's `AgentRun` and a line in the panel. A screenshot per act is kept with the run only when
  `@act-screenshots` is on (off: the call recording is the record of what people saw).
- The session's row keeps who started it, who directed each request, who approved each write and each external
  submit, and how it ended.
- **Act preview** (§2.7) on the stream before every click and typed value.

### 2.12 Resources

One Chromium per session, started on demand and stopped at the end, with no warm pool by default
(`@warm-browsers`, 0), since a quiet instance favours memory. `calls/presenter@max-sessions` (2) per worker. AP0
records the memory and CPU of a session at the 1920 × 1080 and the 1080 × 1920 scale-2 presets, plain and sharp, and
sets the defaults from them.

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
| AP0 | **Spike:** Chromium on a Linux server headful under a virtual display and in the new headless mode: tab capture without a picker (the flags of §2.2); the frame rate and CPU of each and of a DevTools screencast, for open point 1; the one-time key into a profile; the filtering proxy; `Fetch` holds of a form submit; the sandbox under a service user and in a container; memory and CPU at the presets of §2.12 | Open point 1 decided with the user; the flags chosen; the numbers recorded; the plan corrected |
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

AP5 and every later phase that browses the general web wait for the watch of Chromium releases
([Release-Checks](Release-Checks.md) RC1): the worker's Chromium browses content nobody chose to trust and must follow
its security releases.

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
| D16 | Read-only by two checks: a profile's role group grants no write, and a presenter web session's write is refused | Two layers; a reused role or a changed group cannot open writes |
| D17 | A session runs on a worker of the call's media node, the one with the most room, else any worker with room | The picture's path stays short |
| D18 | Hosts may take over the browser from the stream, in a phase after directing (AP4); directors may not | "No, that one" without a request; the host stays responsible |
| D19 | A request counts against the requester's quota, with a cap per session set by the profile | As chat agent runs; one meeting cannot run away |
| D20 | On a bot check the agent stops, says so and hands the link to the requester; it never evades a check | A site's refusal is respected |
| D21 | Pointing is an overlay in the content tab, not the stage's ink | In the picture and the recording; ink stays the people's |

## 6. Open points

1. **Headless capture,** decided with the user after AP0's numbers: the new headless mode if it captures a tab;
   otherwise headful under a virtual display (Xvfb or a headless Wayland compositor), or the Rust leg from a DevTools
   screencast with a VP8 encoder on the server, which would revisit D3.

The other points of the first pass are decided: encrypted calls (D15), the role check (D16), many workers (D17),
host takeover (D18), cost (D19), bot checks (D20) and pointing (D21).

## 7. Later and not in scope

- An agent with a vault's lease that signs in to an external site, the password never shown to it.
- More than one presenter in a call, and a presenter in a call nobody started (a scheduled meeting it opens).
- Presenting into another meeting service (Zoom, Meet, Teams).
- The iOS app.
