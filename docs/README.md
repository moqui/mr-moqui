# docs

Reference guides for built features. The guides most people start with are at the top, after
[Moq your apps](dev/Customizing.md), on making MR Moqui and its applications your own; the rest are by tier and area. Designs, status and reviews are in [`plans/`](../plans/README.md). The security policy is
[SECURITY.md](../SECURITY.md) at the repository root.

| Guide | What it covers |
|---|---|
| [Build-Test.md](Build-Test.md) | Building from source, native code and C libraries, Windows, the build packages and their features, the `./moq` tasks, the Rust tests and the component specs of `moqui test` |
| [Run-Deploy.md](Run-Deploy.md) | Running and deploying: the runtime and conf, data and databases, HTTPS, one server, containers, clusters, PASS servers with a BOSS server, and dev instances with a group server |
| [Signed-Builds.md](Signed-Builds.md) | Signing and distributing a build of your own, under your name and app id: `./moq signing`, Android and Google Play, macOS, updates, a release of your own; and what the project itself signs, which is nothing for production |
| [Downloads.md](Downloads.md) | A release's development builds: the server for Linux x86-64 and macOS, the desktop app's Flatpak and dmg, the Android APK, the ML helper and the source; what to know before using them, and what to build from source instead |
| [Privacy.md](Privacy.md) | What the desktop and mobile apps keep and send where: the user's server, the device, Google (Firebase, the WebView, Chromium), a UnifiedPush distributor; their permissions; removing the data |

## data: Data and Resources

Entities, data files, search, resources and content.

| Guide | What it covers |
|---|---|
| [Revision-Management.md](data/Revision-Management.md) | Versions of `dbresource://` files and `git://` locations behind the resource API |
| [Uploads.md](data/Uploads.md) | Files a user sends in parts, which go on after an interruption: the services, a target of your own, where the parts are, the limits |
| [Vector-Search.md](data/Vector-Search.md) | Finding by meaning on Postgres with `pgvector`: the extension in the embedded Postgres, embeddings of search documents, the `vector` entity field, its fill job and the `nearest` find |
| [Custom-Fields.md](data/Custom-Fields.md) | The `json` entity field and `custom-fields="true"`: named values in one column, finds of one key, updates that merge, the audit log and the indexes |
| [Barcodes.md](data/Barcodes.md) | `ec.resource` barcode SVGs and the GS1 check digit and element string helpers |

## logic: Logic and Services

Services, scripts, ECA rules and jobs.

| Guide | What it covers |
|---|---|
| [Entity-Watch.md](logic/Entity-Watch.md) | Entity Watch: the records open browser tabs show, what is told when one changes, and its settings |
| [Services.md](logic/Services.md) | Service calls from scripts: errors, transactions, and calls that may fail without failing the caller |

## ui: User Interface

Screens, forms, templates and the clients.

| Guide | What it covers |
|---|---|
| [Screen-Output.md](ui/Screen-Output.md) | A screen's response kept whole or sent as it renders: the `stream-threshold`, what streams, headers and failures after the head, list rows read from a cursor as they are written, templates that write as they render |
| [Qvt-Client.md](ui/Qvt-Client.md) | The client of the `qvt` render mode and the `/qapps` shell: page shell, screen loading, the `m-*` widgets |
| [Semantic-Find.md](ui/Semantic-Find.md) | Ctrl+F by meaning: `MoquiFind.js`, `/find/rank`, `ec.search.rankTexts`, and the embedding model it needs |
| [Desktop-Client.md](ui/Desktop-Client.md) | The desktop app as a client of a server: accounts, device modes and `<client-conf>`, the offline store, the outbox, the bundled Comms screens, crypto and calls |
| [Mobile-Client.md](ui/Mobile-Client.md) | The Android app as a client of a server: what differs from the desktop client |
| [TUI.md](ui/TUI.md) | The terminal UI: `moqui tui`, the `tui` render mode, the apps over SSH, and agents driving it |
| [Terminal.md](ui/Terminal.md) | The browser terminal: sessions in tabs and splits that outlive the page, the `moqui>` command line and shells on the server on a dev instance, floating terminals, attention from agents, the apps and the edge node |
| [Db-Forms.md](ui/Db-Forms.md) | Forms kept in the database: dated fields and options read as of a date, drafts, successor fields, and dependencies as `visible-when` and `require-when` |
| [Themes.md](ui/Themes.md) | Merchant themes on the locked renderer: the package, `ec.resource.theme` validate and render, typed settings, the markup, URL and CSS checks, and the budgets |

## interfaces: System Interfaces

What other systems, devices and clients reach, and what Moqui calls.

| Guide | What it covers |
|---|---|
| [Web-Scripts.md](interfaces/Web-Scripts.md) | Servlets, filters, listeners and lifecycle actions in JavaScript, and the outbound REST client |
| [Git-Hosting.md](interfaces/Git-Hosting.md) | Hosted git repositories over HTTPS and SSH, merge requests, gitECA rules, LFS |
| [Pipelines.md](interfaces/Pipelines.md) | CI for hosted repositories: `ci.xml`, runs and statuses, trust and secrets, runner pools on Docker and Podman, `moqui ci-run` |
| [Sync.md](interfaces/Sync.md) | CalDAV, CardDAV, WebDAV and SFTP for phones and desktop apps, with app passwords |
| [Mail-Inbound.md](interfaces/Mail-Inbound.md) | Hosted and shared mail accounts through the SMTP listener behind an edge gateway |
| [Call-Recording.md](interfaces/Call-Recording.md) | Recording a call: turning it on, the notice to every leg, the files and who may play them |
| [Mail-OAuth.md](interfaces/Mail-OAuth.md) | Mail accounts that sign in to Google and Microsoft with OAuth |
| [WebRTC.md](interfaces/WebRTC.md) | Calls: the media port and the SFU, signaling on the notification socket, guests by link, the cluster |
| [TURN.md](interfaces/TURN.md) | ICE-TCP and the embedded TURN server for browsers behind NAT and firewalls; coturn instead |
| [SIP.md](interfaces/SIP.md) | Phone calls through SIP trunks: the settings, provider profiles (Telnyx), fraud controls, emergency readiness |
| [Chat-Keys.md](interfaces/Chat-Keys.md) | Browsers' crypto devices for end-to-end encryption: devices, keys and Olm to-device messages with Matrix's payloads, who reaches whom, revocation, the browser API |
| [Voicemail.md](interfaces/Voicemail.md) | Voicemail on the SIP engine: when a call goes there, the greeting and recording, phone access with a PIN and its limits, notices, transcription, the prompts an admin supplies |
| [Chat-Bridges.md](interfaces/Chat-Bridges.md) | Chat actors and the bridge layer: the adapter contract, input stored before it is acknowledged, durable delivery with leases and idempotency keys, the C1 migration |
| [SMS.md](interfaces/SMS.md) | SMS and MMS on Telnyx: setup and 10DLC, the number pair's room shared with calls and voicemail, signed webhooks, the checks before a send, opt-out, the system's texts |
| [RCS.md](interfaces/RCS.md) | Business RCS on Twilio and Sinch (not yet tested with the provider): the brand's agent, the fallback to SMS and MMS, the path of each message, replies to a fallback text, the system's number kept on SMS |
| [Chat-Mesh.md](interfaces/Chat-Mesh.md) | Mesh radios in Chat (not yet checked with a radio): a MeshCore radio as a bridge, channels mapped to rooms, a person's radio linked with a code and the line it sends (rooms, follow, `!` commands), fitting, delivery and its schedule, strangers |
| [Mesh-Helper.md](interfaces/Mesh-Helper.md) | The JSON lines between mr-moqui and a helper process that drives a radio (the first, a radio running Meshtastic through moqui-gpl-helper): framing, versions, commands, events, errors, the GPL boundary |
| [Media-Helper.md](interfaces/Media-Helper.md) | The JSON lines between mr-moqui and the media helper (FFmpeg in moqui-gpl-helper), and the server's side: photos, copies without metadata, derived pictures, versions that a browser plays. Jobs and their directories, presets, probe, thumbnail, transcode, compose, waveform, pcm, progress, errors, the supervisor both helpers share |
| [Books.md](interfaces/Books.md) | Reading an EPUB: its package, one clean member at a time and the search in it, the `book:` addresses, what is refused and how positions (EPUB CFI) stay, what a reader's page does, the limits; how a PDF is read in the browser |
| [Ml-Helper.md](interfaces/Ml-Helper.md) | The frames between the server and the built-in machine learning engine's helper process (moqui-ml-helper): framing, the hello and its version, configure, sessions and their calls, cancels, samples as raw payloads, errors, the server's supervision, restarts and idle exit |
| [GroupMe.md](interfaces/GroupMe.md) | A person's GroupMe account in Chat (not yet tested with GroupMe): connecting it in Settings or by an administrator, which groups, the push channel and its catch-up, likes, `@all`, pictures, the limits |
| [iMessage.md](interfaces/iMessage.md) | A person's iMessage in Chat through BlueBubbles Server on their Mac (not yet tested with a Mac): connecting it in Settings or by an administrator, the webhook and its catch-up, tapbacks, edits, unsend, the Mac's health, the limits |
| [SIM.md](interfaces/SIM.md) | The phone APK's SIM texts on the server (not yet tested with a phone): the per-user sync, the phone's `/qapps` calls and their item fields, the rooms, sends through the phone and its `simSend` push, the limits |
| [XMPP.md](interfaces/XMPP.md) | XMPP apps on Moqui chat: the listeners and WebSocket, sign-in with app passwords (SCRAM-PLUS, SASL2, FAST), rooms as MUC, history, PEP and OMEMO, uploads, what is served |

## ai: Agents and Models

| Guide | What it covers |
|---|---|
| [Assist.md](ai/Assist.md) | The Assist drawer and its server: the agent runtime, tools, approvals, skills and canvases |
| [Self-Audit.md](ai/Self-Audit.md) | Self audits: the system reviewed from what people ask Assist, its findings and the reports for the project |
| [Guarded-Accounts.md](ai/Guarded-Accounts.md) | Accounts no model works for or listens around (`GUARDED_ACCOUNT`), and the embeddings of a server that has one |
| [Outside-Answers.md](ai/Outside-Answers.md) | Questions of people from outside, answered by a model from published articles: switching it on, where the model may be, the limits |
| [Constitution.md](ai/Constitution.md) | The Constitution: shared guidance for people and agent runs, its sources, editing, prompt section and references |
| [A2A.md](ai/A2A.md) | The agent-to-agent server and client (A2A 1.0) |
| [MCP.md](ai/MCP.md) | The MCP tool server for AI agents and coding assistants, and the MCP client |
| [Connect-Claude.md](ai/Connect-Claude.md) | Connecting Claude Code, the Claude API and the Agent SDK to the MCP server: an account per agent, keys, approvals |
| [Gateway.md](ai/Gateway.md) | The OpenAI-compatible LLM gateway at `/llm/v1`, and the LLM embedder |
| [Built-In-Models.md](ai/Built-In-Models.md) | The built-in engine's model catalog (`ml/catalog.json`), the model store, sessions, the `ml` settings and hardware detection |
| [Agent-Code.md](ai/Agent-Code.md) | Agent Code: coding agents on conversations, the command pipeline, the `/agentws` socket and the settings |

## tools: The Framework Apps

| Guide | What it covers |
|---|---|
| [Comms.md](tools/Comms.md) | BasicComms: the Inbox, Compose, chat and the mail settings, and how an app adds to them |
| [Chat-Commands.md](tools/Chat-Commands.md) | Commands in a user's chat room with the node: registered commands and how a component adds one, the `moqui>` command line's commands and their gates, `assist`, sender verification, cutting and `more` |
| [Component-Deploy.md](tools/Component-Deploy.md) | Viewing the merged conf with each value's file and editing a conf file (System › Conf), reloading the conf on a running server (SIGHUP, the dev watcher), what changes live and what waits for a restart, and loading or deploying a component from git without a restart (System › Components) |
| [Database.md](tools/Database.md) | The Tools app's Data, SQL, Schema, ETL and Database sections: the data grid, SQL runs, schema plans and jobs, ETL mappings, external databases, the conf settings and the permissions |
| [Dev-AIDE.md](tools/Dev-AIDE.md) | The Dev AIDE on a dev instance: the tiers and the site component, the guided tools and the Workspace with git, live reload and Rebuild, the artifact index and Customizations, the entity modeler and the three-way data load, the service writer with Try in sim and ECA rules, the screen builder, new components, Dev Assist's change sets and worktrees, tasks and group servers, hosted roots, the terminal twins, and `moqui check`, `refs` and `lsp` |
| [HEMP](../runtime/components/dev/dev-aide/book/README.md) | The HEMP book, the guide to analysis and design with Dev AIDE: requirements versus designs, process stories, overlaps and gaps, screen outlines, data statements and the rest of the artifacts, and the examples as a component's `hemp/` files; Dev AIDE shows it at `/qapps/dev/Book` |
| [Gate.md](tools/Gate.md) | The app gate, `./moq gate`: one app at a commit on a copy of production-scale data, its web vitals on mobile and desktop, image budget, service times, jobs, script heap, load, new server errors and asks ledgers, each a PASS or FAIL row against `scripts/gate/standard.json` |
| [Load-Runner.md](tools/Load-Runner.md) | Load scripts of virtual users over HTTP or this server's services: writing one, running it from Tools › Load or `moqui test-load`, reading and comparing results, and what a run may reach |
| [Maps.md](tools/Maps.md) | The Maps app: Browse, saved views, preferences and Configuration (providers, profiles, layers, outside requests), and the local-map dialog an app opens beside an address, with its record adapters and the thin-wrapper rule |
| [Monitoring.md](tools/Monitoring.md) | Telemetry, OTLP in and out, Monitor (a section of System) and the Dashboards app, and reports |

## security

| Guide | What it covers |
|---|---|
| [Attack-Surface.md](security/Attack-Surface.md) | The index of the attack surface map: how to read it, the lock-down options, the demo server, what is confirmed absent, and the table of its files |
| `Attack-Surface-*.md` | The map, one file for each area: [Web](security/Attack-Surface-Web.md) (authentication and the controls every request passes), [Routes](security/Attack-Surface-Routes.md) (host routes, the screen tree, token routes, REST), [Admin](security/Attack-Surface-Admin.md), [Tools](security/Attack-Surface-Tools.md), [AI](security/Attack-Surface-AI.md), [Git](security/Attack-Surface-Git.md), [Mail](security/Attack-Surface-Mail.md), [Files](security/Attack-Surface-Files.md) (DAV, SFTP), [SSH](security/Attack-Surface-SSH.md), [Comms](security/Attack-Surface-Comms.md) (calls, SIP, XMPP, chat bridges), [Cluster-Edge](security/Attack-Surface-Cluster-Edge.md), [Clients](security/Attack-Surface-Clients.md), [Data](security/Attack-Surface-Data.md) (the database and the threat model for stored secrets), [Outbound](security/Attack-Surface-Outbound.md), [Process](security/Attack-Surface-Process.md), [Scripts](security/Attack-Surface-Scripts.md) (what a script reaches, who can author code, parsers), [Dev](security/Attack-Surface-Dev.md) (the development tools), and the applications: [Apps-BOSS](../runtime/components/addon/mr-boss/docs/security/Attack-Surface-Apps-BOSS.md), [Apps-HOME](../runtime/components/addon/mr-home/docs/security/Attack-Surface-Apps-HOME.md), [Apps-Marble](../runtime/components/addon/mr-marble/docs/security/Attack-Surface-Apps-Marble.md), [Apps-PASS](../runtime/components/addon/mr-pass/docs/security/Attack-Surface-Apps-PASS.md) (with [Commerce](../runtime/components/addon/mr-pass/docs/security/Attack-Surface-Apps-PASS-Commerce.md) and [Forum-Smithy](../runtime/components/addon/mr-pass/docs/security/Attack-Surface-Apps-PASS-Forum-Smithy.md)) and [Apps-THREE](../runtime/components/addon/mr-three/docs/security/Attack-Surface-Apps-THREE.md) |
| [Shared-Devices.md](security/Shared-Devices.md) | A browser registered as a device for one route group, with no person signed in |
| [Sign-In-Pathways.md](security/Sign-In-Pathways.md) | Every way to sign in or be known to the server: what it proves, its second factor, its limit on tries and its switch |
| [Factor-Recovery.md](security/Factor-Recovery.md) | Replacing a lost second factor: how an administrator verifies the person, how a customer waits, what stops an attacker, and the settings |
| [Account-Notices.md](security/Account-Notices.md) | What the owner of an account is told about its sign-in: suspicious attempts, changed details, credentials that end soon; to which addresses and how often |
| [Credentials.md](security/Credentials.md) | The life of every credential: how it is made, shown and stored, how long it lives, who ends it, and which command ends which |
| [Access-Context.md](security/Access-Context.md) | What an access decision looks at besides the user and the grants (address, limits, sign-in age, place), the threshold and the result of each, and what is not used |
| [Recent-Auth.md](security/Recent-Auth.md) | Actions that need a sign-in a moment ago: what counts as one, and the check a sensitive action uses |
| [Incident-Response.md](security/Incident-Response.md) | The runbook for a suspected compromise: what to have ready (who decides, offline copies, alerts outside the server), then contain (`moqui operator seal`, `revoke#AllAccess`), preserve, scope, rotate by what was compromised, recover, notify and learn |
| [Review-Packet.md](security/Review-Packet.md) | For an outside reviewer of the stored-secret protection: what to read in order (the threat model, the seal, the crypto primitives, field encryption), what to look for, and how to run the tests |
| [Crypto-Inventory.md](security/Crypto-Inventory.md) | Every file of the repository that uses cryptography, and what for, held to the code by a test |
| [Key-Policy.md](security/Key-Policy.md) | How each key is made, kept, used, replaced and ended, and the inventory of keys, certificates and algorithms with what each may be used for |
| [Browser-Features.md](security/Browser-Features.md) | The security features of a browser that the pages rely on, and what happens without each |
| [Data-Classes.md](security/Data-Classes.md) | The framework's data by how much protection it needs, and what each class gets |
| [Logs.md](security/Logs.md) | Every log and table of events: what is in it, where it is kept, who reads it and for how long |
| [External-Systems.md](security/External-Systems.md) | Every pool and outside system: its limit, its timeouts, its tries, and what is left when it is down |
| [Third-Party-Components.md](security/Third-Party-Components.md) | The dependencies that are the riskiest, why, and what holds each in |
| [Vaults.md](security/Vaults.md) | Secrets under keys the server does not hold: personal keys and fingerprints, vaults of both locks, members and rotation, deliveries, `moqui vault`, and the vault crypto (formats, wraps, signatures, leases, shares) |
| [proofs/README.md](security/proofs/README.md) | The project's own reading of the framework against OWASP ASVS 5.0.0, requirement by requirement at levels 1 to 3: what it meets by default, what the deployment or the application must meet, what is a gap, and the tests to check it with |
| [proofs/Certifier-Guide.md](security/proofs/Certifier-Guide.md) | How a builder or a certifier checks a deployment with the proofs: the account and parameters a run takes, the opt-in proofs, reading `proofs.md`, the settings each Configuration row asks for, and what the proofs do not cover |
| [proofs/Cross-References.md](security/proofs/Cross-References.md) | The OWASP Top 10, the API and LLM Top 10s, NIST SP 800-63B and the CWE Top 25, each item mapped to the ASVS rows of the matrix with their status and proofs |
| [proofs/clients/README.md](security/proofs/clients/README.md) | The desktop and mobile apps against OWASP MASVS v2.1.0, control by control: each app's status and evidence, the weaknesses weighed, and the proofs |
| [Proof-Tests.md](security/Proof-Tests.md) | The named HTTP security proofs and how to run them with `moqui test-client` |

## dev: Developing on MR Moqui

| Guide | What it covers |
|---|---|
| [Customizing.md](dev/Customizing.md) | Moq your apps: making the applications your own from a component beside them, from a setting to a fork, with an example and what to do at each upgrade |
| [Practices-App-Dev.md](dev/Practices-App-Dev.md) | Practices for building applications: entities, services, screens, `.qvue` files and specs |
| [UI-Review.md](dev/UI-Review.md) | Activity-based UI review: isolated environments, visual and interaction criteria, evidence, refinement and verification |
| [Practices-Rust.md](dev/Practices-Rust.md) | Practices for Rust: crates, organization, tests and idiom |
| [Autodoc.md](dev/Autodoc.md) | Markdown docs of the artifacts with Mermaid diagrams: the Dev AIDE's Docs and Export docs, `moqui autodoc`, the templates |
| [Native-Components.md](dev/Native-Components.md) | A component with Rust code: linked services, tools, resource schemes and template renderers |
| [JS-Core-API.md](dev/JS-Core-API.md) | The server `ec.*` JavaScript API: every facade and the objects it returns, the differences from Moqui Java, what is not available |
| [JS-Globals.md](dev/JS-Globals.md) | What a script has besides `ec`: bare names, decimals and dates, `compare`, the helper objects (`StringUtilities` and the rest), `MNode`, `EdiHandler`, `SftpClient` |
| [JS-Service-Scripts.md](dev/JS-Service-Scripts.md) | JavaScript in a service: implementation types, what the body sees, how results are returned, script modules, errors, transactions, parameter types |
| [JS-XML-Actions.md](dev/JS-XML-Actions.md) | XML actions, expressions and conditions as JavaScript: each action element, names, truth and comparison, Groovy that does not carry over, rule actions |
| [JS-Screen-Scripts.md](dev/JS-Screen-Scripts.md) | The JavaScript of a screen: actions, transitions and widget expressions on the server, server-static screens, the browser `ec` |
| [JS-ML.md](dev/JS-ML.md) | The model script API `ec.ml`: PyTorch's names on candle, tensors, `F` and `nn`, weights, generating, audio, tokens, libraries, memory and errors |
| [Fast-Bulk-Import.md](dev/Fast-Bulk-Import.md) | How to write a fast bulk import: the measured costs, `ec.resource.readSqlite`, batches in their own transactions, background jobs, progress and transaction time |
| [JS-Framework-Services.md](dev/JS-Framework-Services.md) | The services the framework ships, by group, with their main parameters; the implicit entity-auto services; where the complete list is |
| [JS-Fancy-Templates.md](dev/JS-Fancy-Templates.md) | The Fancy template dialect: syntax, escaping, trusted and locked templates, renderers by extension, porting from FreeMarker |
| [JS-Templates-Macros.md](dev/JS-Templates-Macros.md) | How screens render: the render modes and their macro modules, the macro model, the `sri` object, writing a macro or a render mode |
| [JS-Testkit.md](dev/JS-Testkit.md) | The server spec API of `moqui test`: `spec`, `feature`, conditions, `assert`, the helpers, the capture tools, agent specs, porting a Spock spec |
| [JS-Test-Client.md](dev/JS-Test-Client.md) | Testing a running server from outside with `moqui test-client`: HTTP, WebSocket, Chromium and load |
| [JS-Test-Load.md](dev/JS-Test-Load.md) | The load script API of `moqui test-load` and Tools › Load: `plan`, `scenario`, steps, rates and stages |
| [JS-Types-Tooling.md](dev/JS-Types-Tooling.md) | `moqui types` and the generated declarations, `moqui check`, `moqui lint`, `moqui lsp`, service coverage, converting Groovy |
| [Moqui-Java-Migration.md](dev/Moqui-Java-Migration.md) | Moving a Moqui Java deployment or component to MR Moqui |
| [Contributions.md](dev/Contributions.md) | Pull requests and AUTHORS.md: checking a signature, merging, and an unsigned pull request's ideas without its code |
