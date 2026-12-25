# Plans

Design, status and review documents for MR Moqui. User guides for built features are in [`../docs/`](../docs/), not here.
In a development runtime the framework's demo data makes this folder the Knowledge space *Plans: MR Moqui*, with each
component's `plan/` folder a space of its own ([Folder spaces](../docs/data/Revision-Management.md#folder-spaces)).

**Start here**
- [Remaining-Work.md](Remaining-Work.md): what is still open, in one place, grouped by domain (agents, mail, git, screens, apps, tests and the rest), each item linking to its detail.
- [Testing-Needed.md](Testing-Needed.md): testing still open: live, platform, device and real-service checks anyone with that platform can run, and missing tests that open items name.
- [Future-Plans.md](Future-Plans.md): the plans for after v0.1.0 (Comms' next steps first), and a digest of the unbuilt proposals.
- [Performance-Summary.md](Performance-Summary.md): digest of the performance plan, the recorded numbers and the Mantle USL audit.

**Data model**
- The data model review is built through Step 9: [Data-Model-Review](archive/Data-Model-Review.md) (December 12 to 16,
  2026) is archived with its [domain files](archive/data-model-review/README.md), baseline and import records, after a
  whole import rehearsal on a real Java database. What is open is in [Remaining-Work](Remaining-Work.md#data-model-before-010)
  (what to settle before 0.1.0), [Future-Plans](Future-Plans.md#data-model) and
  [Testing-Needed](Testing-Needed.md#java-import); the rule for changes after 0.1.0 is in
  [Build-Test](../docs/Build-Test.md#changing-the-model-after-010), the import and compatibility scripts in
  [scripts/data-model](../scripts/data-model/README.md).
- [Data-Model-Review2](archive/Data-Model-Review2.md) is the follow-up of 2026-12-18, built and archived the same day: 25 points
  (PostgreSQL types and collation, indexes, extensions, due dates, log tables) and [what a sweep found
  unbuilt](archive/Data-Model-Review2-Sweep.md). The [relationship review](archive/Relationships-Review.md)
  records the [foreign key decisions](archive/Relationship-Changes.tsv) and the
  [rules for new references](../docs/dev/Practices-App-Dev.md#relationships-and-foreign-keys).

**Under way for 0.1.0**
- [Entity-Watch.md](Entity-Watch.md): a registry of the records each open screen shows, change notices pushed to the tabs that show
  them, who else has a record open, and editing one form together, approved 2026-12-24 and built; then agents and the terminal
  (P9 to P13), of which the `watch` tool is built.

**Three reviews of December 14 and 15**
- [Big-Reviews1.md](Big-Reviews1.md) is the pass after the data model: the significant findings of the
  [redundancy](proposals/Redundancy-Review.md), [gotcha](proposals/Gotcha-Review.md) and
  [easy wins](proposals/Easy-Wins-Review.md) reviews, read again in the code of 2026-12-16 and put in six steps: faults,
  access, one answer to one question, what the framework settles before 0.1.0, consolidations, and built capabilities no
  app uses. The evidence is in [big-reviews1/](big-reviews1/). Decided 2026-12-16, all for 0.1.0 and before
  [Security-Review2](Security-Review2.md).
- [Security-Review2.md](Security-Review2.md) is the last security review before 0.1.0, under way: its scripted runs and its reading
  are done, every finding above Low is fixed and the organization filter rules are built (2026-12-24); pass P7, the open
  Low findings and the final pin are left.
- [Proofs-Complete.md](Proofs-Complete.md) completes the security proofs (OWASP ASVS levels 1 to 3 and the clients), after
  [Proofs-Initial](Proofs-Initial.md); its first section is what is left; [Factor-Recovery](Factor-Recovery.md) is its design for a
  lost second factor, approved and built 2026-12-23.
- [HEMP-Code-Findings.md](HEMP-Code-Findings.md) lists the code faults, open decisions and outdated texts of Mantle, Marble,
  BOSS and PASS found by reading while their HEMP sets were written (2026-12-22); none is fixed or run yet.

**UI review plans**

Full screen inventories, user workflows, verification maps and running records for the framework apps, without
addons, including shared helpers and generated email/report outputs. The
[November 27 coordinated review](ui-review-shared-gallery.md#november-27-coordinated-framework-pass) covers all ten
ledgers on the pinned build, with Location-Sharing and Maps-Offline excluded. The
[November 26 change-led queue](ui-review-shared-gallery.md#november-26-change-led-review) preserves the preceding
results. The [shared review protocol](ui-review-shared-gallery.md#common-review-protocol) applies to the whole set.

- [Shared shell and Gallery](ui-review-shared-gallery.md): authentication, navigation, preferences, shared controls,
  Assist, tray, terminal and the screen archetypes.
- [Dashboards](ui-review-dashboards.md): datasets, analysis, dashboards, CalcGrid, alerts, report delivery and playlists.
- System: [administration](ui-review-system.md), [monitoring and recovery](ui-review-system-monitoring.md), and
  [AI and integrations](ui-review-system-ai-integrations.md), including the Voice and Chat Bridges mounts.
- [Maps](ui-review-maps.md) covers Browse, saved state, local data and providers, Configuration and consumer handoffs.
- [Tools](ui-review-tools.md): data, SQL, schema, database maintenance, ETL, services and load testing.
- [BasicComms](ui-review-basic-comms.md): mail, chat, devices, calls, guests, voicemail and recordings.
- Dev AIDE: [workspace and collaboration](ui-review-dev-aide-workspace.md) and
  [artifact authoring](ui-review-dev-aide-authoring.md), including the guided terminal editors.

**Phase 13: LLM, A2A and Assist**
- [Document Reading](archive/Document-Reading.md) and the [legacy format review](archive/Document-Legacy-Review.md)
  are archived. See [Assist](../docs/ai/Assist.md#reading-documents) for selecting files and checking citations,
  and the [service reference](../docs/dev/JS-Framework-Services.md#documentservices) for sources and formats.
- [Self-Audit](archive/Self-Audit.md), built and archived 2026-12-23: the owner of an instance has it reviewed by a model of
  their choice, from what people ask Assist and take back, and a conversation can be private. The guide is
  [Self-Audit](../docs/ai/Self-Audit.md); its live checks are in [Testing-Needed](Testing-Needed.md#agents-assist-a2a-mcp-and-the-gateway).
- The MCP server's prompts (procedure skills as Claude Code slash commands), resources (`moqui://` skills, the
  Constitution, wiki pages, drive files and report panels) and MCP Apps (the `ui://` report chart and record card) are
  built: [MCP-Resources-Prompts-Apps](archive/MCP-Resources-Prompts-Apps.md) (MP1 to MA2, Dec 11, 2026) is archived,
  its live checks in [Testing-Needed](Testing-Needed.md).
- [Assist-Upgrades2](archive/Assist-Upgrades2.md), built and archived 2026-12-18: tools that a screen defines for agents
  (whiteboards, sheets, calendars, dashboards, chat); Dev Assist's commands, specs and Rust builds in a container on the
  session's worktree, with landing; workers that explore, review and write, each in its own worktree; a large local model
  that makes room on the GPU; Auto-approve's judge; AGENTS.md given to Dev's agents. What it leaves is in Remaining-Work,
  Future-Plans and Testing-Needed. The first, [Assist-Upgrades](archive/Assist-Upgrades.md), is archived (2026-12-16).
- [agent-code/](agent-code/README.md): the features and UI of T3 Code (a coding-agent workbench) on the agent runtime
  (design, Nov 22, 2026, not built): T3's threads, runs, turn items, projects, worktrees, checkpoints, providers and
  scheduled tasks mapped onto `AgentConversation`, `AgentRun` and the other agent entities; provider adapters for
  Claude Code, Codex and ACP agents that mirror every harness event; the `/qapps/code` screens; web, desktop, mobile and server surfaces; phases P0 to P10.

**Reference** (long-lived, kept current)
- [Parity-Mapping.md](Parity-Mapping.md): every Rust module mapped to the Java, Groovy, XML and FreeMarker it was ported from, and the reverse index; what is excluded on purpose; the cross-cutting threads a review carries.
- [Parity-Diffs.md](Parity-Diffs.md): the deliberate behaviour differences from Java inside ported features, each with its rationale and the code comment that records it. Companion to the mapping.

**Next phase: performance** (digested in Performance-Summary)
- [Performance.md](Performance.md): the target (100,000 durable commits or reads per second), one-node and maximum-scale setups, startup budget, capacity limits.
- [Performance-Implementation.md](Performance-Implementation.md): outcomes and recorded before/after numbers for schema inspection, macro compilation reuse, definition loading and build feedback.
- [Profiling4.md](Profiling4.md): where performance stands and the next round (2026-12-05): the latest recorded numbers with an empty column for Round 61's baseline, how to measure (the speed tests, the profiles, the census, the sampler, the conf settings that matter to a timing, the bench repository's tools), the theory (a transaction's time is its round trips, a service call's its own repeated work, a render's its crossings; no JIT), the baseline to run first, and every open item read against the code of 2026-12-05 with its lines: round trips, the call's own work, crossings and row templates, the engine, the driver, threads, startup and memory. It replaces Profiling2 and Profiling3, archived.
- [App-Startup.md](App-Startup.md): the plan to open an app as fast as a native phone app (PWA and mobile app): targets, the causes of a 5 s cold start, and the steps with their checks, and a prototype that measures them ([proto/app-startup](proto/app-startup/README.md); content in 44 to 60 ms from the caches). Decisions D1 to D3 are proposed, D1 and D3 with their security cost in the review (SEC-CLI-128, SEC-CLI-129). Plan and prototype.
- [MantleUSL-Performance-Audit.md](MantleUSL-Performance-Audit.md): static review of mr-mantle for avoidable work amplification.
- [MantleUSL-Execution-Benchmark-Plan.md](MantleUSL-Execution-Benchmark-Plan.md): Stages A–E, the correctness gate, and the execution-method comparison. The audit and this plan cite `../experiments/mantle-execution/README.md`, which lives on a separate experiment branch, not in this repository.

**Dev tools**
- [Dev-HEMP.md](Dev-HEMP.md): Dev AIDE structured by HEMP (design of 2026-11-18, reviewed for implementation
  2026-12-05; P0 to P7 built 2026-12-05; HEMP sets written for Dev AIDE and the framework's components 2026-12-22): the book's terms, the menu by its process (Requirements,
  Existing System, User Interface Design, Technical Design, Implementation, Review), HEMP artifacts as XML files in a
  component's `hemp/` directory and in the artifact index, Coarchy's process story, actor, value and gap and overlap
  screens adapted, an overview of a site drawn as the HEMP artifact diagram with an item's trace in the Artifact
  Browser, the HEMP book re-released under CC0 as Markdown in the component, adapted to the screens as their guide and
  online help and versioned with the repository, and role skills for the dev agent. Requirements,
  designs and code are found from one another (its §3.1 to §3.6): one form of reference, an id on every item, a
  registry of the links, a `hemp:` tag in what is built from a design, `moqui refs --hemp` for the trace either way
  and `moqui check --hemp` for a broken or one-sided link. It uses the whiteboard of
  [Comms-Whiteboard](archive/Comms-Whiteboard.md), which is built: optional layout sketches, interview and design
  boards in `hemp/` whose elements link to artifacts, and stories and the screen flow opened on a board; editing
  stories on a board waits for the whiteboard plan's process editing.

**Security**
- [Proofs-Initial.md](Proofs-Initial.md): the plan for a public library of security proofs filed under OWASP ASVS 5.0.0 requirements, with the Top 10, CWE and NIST SP 800-63B as cross-references: what a proof is, the standards and their licenses (ids and links only, no standard's text), a responsibility matrix for the framework and PASS at levels 1 and 2 (framework, configuration, application, gap), proofs as a third kind of test in `test/proofs` that a certifier runs against their own deployment, and the phases. Plan; nothing built.

**Project infrastructure**
- [Dogfood.md](Dogfood.md): the Moqui project's own infrastructure on mr-moqui at moqui.org, in place of GitHub (repositories, issues, pull requests), Discourse, Google Groups and the `moqui-site` web site: Smithy, a git hosting app in mr-pass with groups, public and private repositories, forks, issues as Mantle work items and merge requests, over the framework's git hosting; the forum inside it and the mailing lists as categories; CI with pipelines in the repository and runners started through a container API; the GitHub push mirror and importer; the contributor agreement as a check; and the phases to cutover. General, so a dev shop runs the same as its group server. DG0 to DG8 and DG10 built (Nov 13–14, 2026), DG11 the Forgejo-compatible API, DG12 Smithy's page gaps, DG13 the framework's gaps, DG14 the walks and DG9 G the generic public group server (Dec 4); open: DG9 H (rehearsals on staging, deferred to a Linux host) and C (moqui.org's cutover), the user's; the static runner is in Future-Plans.

**Spreadsheets**
- Database-driven spreadsheets on the IronCalc engine in the server (Calc mode of Tools › Data › Grid and CalcGrid in
  Dashboards under access profiles) are built: [IronCalc-DB](archive/IronCalc-DB.md) (Phases 0 to 4, Nov 13, 2026)
  and [IronCalc-DB2](archive/IronCalc-DB2.md) (CG1 to CG7 for the first release, Nov 28), both archived; what is
  after them is in [Future-Plans](Future-Plans.md#ironcalc-and-calcgrid). Guide
  [Calc mode](../docs/tools/Database.md#calc-mode).

**Maps**

**3D**
- [IronStone THREE](../runtime/components/addon/mr-three/plan/concept.md) (`mr-three`, Three-d Hosted-Roleplay Enterprise Ensuite): the 3D add-on on the three.js ecosystem, kept in its own component: 3D previews and later editors inside the business apps, and a game-like village UI laid over the qvt UI, with each division a building (a PASS front office open to the world, the BOSS back office behind a lock and privacy glass), a world grant for internal and external users, decorations that show real state, avatars, meeting rooms on the existing calls and distance audio. Its [technical design](../runtime/components/addon/mr-three/plan/design-technical.md) lists what the framework must gain, kept small and reusable (a socket for a component's own messages, a shell layer, model media types, changes to calls); the [world design](../runtime/components/addon/mr-three/plan/design-world.md) is a skeleton. Plan; nothing built.

**Media and machine learning**
- [Image-Generation.md](Image-Generation.md): images on the built-in engine (Z-Image-Turbo, then FLUX.2 klein 4B) through a
  service, a script API, Assist, the gateway and a page, and short videos (FastWan2.2 5B) as a job, from Assist and a
  page.
- [Candle-Vulkan.md](Candle-Vulkan.md): Vulkan on candle for AMD, Intel and NVIDIA GPUs, in the default helper (plan,
  2026-12-12; V0 to V7): our own backend in the fork on llama.cpp's Vulkan shaders, until level with llama.cpp's Vulkan;
  Burn out of the packages and the default checks, then out of the code; `glslc` at build time, skipped with a warning;
  the helper on another machine as a download, serving OpenAI's API (§6, RH1 to RH5). V0's baselines measured, the
  user's decisions made (VK1 to VK6); V1 next.
- Burn's engine beside candle is removed: [ML-Burn-Engine](archive/ML-Burn-Engine.md) (B1 to B5 and BE1 to BE10,
  2026-12-07 to 2026-12-09) is archived, with `ec.ml` on Burn's Flex, Vulkan, CUDA and Metal measured against candle,
  and the commit that last had it (2026-12-13, once candle had Vulkan); the tensor facade and the helper protocol's
  engine name are kept for another engine.
- Media is built: [Media](archive/Media.md) (M0a to M4, 2026-12-05 to 2026-12-10) is archived, with HEIC and HEIF read
  by a pure-Rust decoder in the image module, FFmpeg in the GPL helper's `media` subcommand (`moqui-gpl-helper`) behind
  a typed protocol and presets, media jobs and variants, call recordings exported as audio and video, and previews,
  playback variants and phone audio for business media; the packages carry the helper and the source release its
  source (D30). Its checks ran on macOS arm64 and Linux x86-64; what is after it (aarch64, Windows, hardware video, the
  codec-patent read, M10's streaming) is in [Future-Plans](Future-Plans.md#media).
- The built-in engine's helper binaries are built: [ML-Helper](archive/ML-Helper.md) (H-0 to H-7, 2026-12-09 to
  2026-12-10) is archived, with the engine in a CPU helper and optional candle CUDA and Burn Vulkan ones (Burn since
  removed), the 1.7B speech models as the GPU default, GPU memory in admission, a cheaper end of a live turn and the
  gateway's cache key; what is after it is in [Future-Plans](Future-Plans.md#machine-learning).
- [Mistral 5 Nano on the built-in engine](NemoChonk.md#where-to-resume) covers the Vulkan and CPU split, matched llama.cpp benchmarks, MTP and seeded Assist comparisons.
- [Qwen4-Local.md](Qwen4-Local.md): Qwen4-35B-A3B on the built-in engine, on CUDA and the CPU (built; next steps in its §6), and
  [Qwen4-Metal.md](Qwen4-Metal.md): the same on a 32 GB Mac's GPU (built 2026-12-12; what is open at its end).
- The built-in ML engine is built: [Machine-Learning](archive/Machine-Learning.md) (M0b to M11, 2026-12-05 to
  2026-12-09) is archived, with `moqui-ml` and `ec.ml` on candle, the Qwen3 embedder, reranker, speech to text and
  text to speech, the speech worker, Assist in calls, transcripts, speech on the desktop and Android, and small chat
  models through the gateway; what is after it is in [Future-Plans](Future-Plans.md#machine-learning). Guide
  [Built-in models](../docs/ai/Built-In-Models.md).

**Comms as a messaging app**
- [JMP-Chat2.md](JMP-Chat2.md): a JMP (jmp.chat) number after [JMP-Chat](archive/JMP-Chat.md) (plan, Dec 2, 2026): the XMPP client adapter (J6) ready for a live account (self-service for a JID elsewhere, files out by the account's HTTP upload, texts from the person's own phone, catch-up across a restart, refused sends failing their deliveries, the bot's commands over the session), Jingle calls over that session (STUN, DTMF, the ring timeout), and the live run on a real number; phases JC0 to JC5.

**Desktop and mobile apps**
- [Release-Checks.md](Release-Checks.md): learning of a new release without going to look (plan, Nov 30, 2026, nothing built; short, to expand before it is built; it came out of the archived [Autofill-Tools](archive/Autofill-Tools.md)): the project's scheduled watch of Chromium and CEF against the desktop app's pin, a release feed per product with a security mark, the apps' update check with a warning on web tabs when behind a security release, a server's check off by default with a check by hand, shown as System "Needs attention" readiness checks with one notification per release, and installed components checked against their git remote's version tags or a release feed; nothing installs by itself; phases RC1 to RC3.

**Deployment**
- [Mobile-Desktop-Exit-Checks.md](Mobile-Desktop-Exit-Checks.md): the hand checks on installed apps and a phone that close MD1 to MD6 of the archived [Mobile-Desktop](archive/Mobile-Desktop.md) (the node, the client, offline data, sync, the Android app), the browser terminal's and the vault's; none of the MD checks has run, and their results are recorded there.
- [Debian-Packaging.md](Debian-Packaging.md): what Debian inclusion takes (the crates and web libraries not yet in Debian, measured against sid), a server package on Debian's `postgresql-18` binaries with the FHS layout and the existing unit, the ITP, sponsorship, NEW and the tools (lintian, debsign, sbuild, dh-cargo), and the desktop app's options (Flathub, Debian's Chromium, WebKitGTK). Research and plan; nothing built.

**[proposals/](proposals/)**: unbuilt, no code in the workspace; each is digested in Future-Plans.
- [Messaging.md](proposals/Messaging.md): runtime-reflective FlatBuffers request/response and document subscriptions (1286 lines, 0 of 6 phases).
- [Data.md](proposals/Data.md): load types by ownership and sensitivity, three-way code/DB merge, dev export (not fully verified).
- [Usability.md](proposals/Usability.md): cross-platform hosts: desktop, embedded/POS, browser-local WASM, mobile.
- [Bevy-Game.md](proposals/Bevy-Game.md): mr-game, a separate native 3D client on Bevy with web screens in the game through an embedded browser, AR and XR later (second pass; decisions in §13, open questions in §14).

**[archive/](archive/)**: built, resolved or superseded, kept as reference. Each has a note under its title saying where its live part went. Archived documents use the component names of their time (`mantle-udm`, `mantle-usl`, `SimpleScreens`, `MarbleERP` and their forks, `ironstone-boss`); the current names are in [Moqui-Java-Migration](../docs/dev/Moqui-Java-Migration.md#component-and-repository-renames).
- Designs: [Architecture-Proposal](archive/Architecture-Proposal.md), [Crate-Layout](archive/Crate-Layout.md), [ContextObjects](archive/ContextObjects.md), [SearchFacade](archive/SearchFacade.md), [QvtServerStatic](archive/QvtServerStatic.md), [EmbeddedPostgres](archive/EmbeddedPostgres.md), [PostgresBackup](archive/PostgresBackup.md), [Cluster](archive/Cluster.md), [Ssh](archive/Ssh.md), [Sso](archive/Sso.md), [Office-Image-Print](archive/Office-Image-Print.md), [TypeGeneration](archive/TypeGeneration.md), [Wasm](archive/Wasm.md), [Native-Components](archive/Native-Components.md), [TestHarness](archive/TestHarness.md), [ClientTestHarness](archive/ClientTestHarness.md), [NodeDependency](archive/NodeDependency.md), [Screen-TUI-Revue](archive/Screen-TUI-Revue.md), [Autodoc](archive/Autodoc.md) (Markdown docs of the artifacts with Mermaid diagrams, the Dev AIDE's Docs and `moqui autodoc`), [Component-Deploy](archive/Component-Deploy.md) (component hot-deploy from a directory or git, and live conf reload), [Monitor-Settings](archive/Monitor-Settings.md) (Monitor › Settings, timed overrides of log levels and telemetry settings), [Crate-Split](archive/Crate-Split.md) (`moqui-core` split along hook seams into the tool crates above it and `moqui-entity` below, and `moqui-drivers` out of the host; the seam rules, "Adding a crate" and the rebuild timings).
- Build records: [Autofill-Tools](archive/Autofill-Tools.md) (browsing inside the desktop app with the Moqui tools
  around the page: web tabs in the app's Chromium in every node mode, isolated from the app's pages, with the app's
  own chrome, the side panel and find, permissions per site; the vault's fills checked against the site's name in a
  tab and its frames, one-time codes, the quick viewer under the vault's locking rules, identity, contact and card
  fills; a call's mini window and push-to-talk; a page kept in Knowledge, Files, a task, a chat or Assist; the Android
  autofill service, sign-ins saved when the OS asks, files and links shared, and the app as a Credential Manager
  provider; passkeys in the vault, made in a desktop tab and used on the phone; AT0 to AT8 built 2026-12-03 and 04 on
  macOS, checked on Linux and an Android emulator, archived 2026-12-04; AT9's extension and the rest in
  [Future-Plans](Future-Plans.md#desktop-and-mobile-apps), the release warning in Release-Checks RC3, the checks in
  [Testing-Needed](Testing-Needed.md#web-tabs-and-the-tools); guides [Desktop-Client](../docs/ui/Desktop-Client.md),
  [Mobile-Client](../docs/ui/Mobile-Client.md), [Vaults](../docs/security/Vaults.md)), [Comms-Messaging2](archive/Comms-Messaging2.md) (what the Comms messaging plan left: the phases'
  follow-ups (RCS on several numbers, RCS only, read receipts and rich sends; reminders and faces on Android; moving a
  call on the direct path; the shell palette's finds; requests to verify in the shell), the phone APK with the phone's
  SIM texts (`sim-sms`: the default texting app, MMS by its own PDU code, the threads synced to the server as rooms)
  and the default phone app (`sim-dialer`: carrier calls on its own screen, screening, the line per call, one call
  log, emergency calls always to the carrier), the Android contacts sync on CardDAV with photos, and the iMessage
  adapter on BlueBubbles; MG1 to MG12 built 2026-12-02 and 03, the close-out of what the designs named 12-04, archived
  2026-12-04; what it left in [Future-Plans](Future-Plans.md#comms), the checks in
  [Testing-Needed](Testing-Needed.md#comms-on-a-phone); guides [SIM](../docs/interfaces/SIM.md),
  [iMessage](../docs/interfaces/iMessage.md), [Sync](../docs/interfaces/Sync.md),
  [Mobile-Client](../docs/ui/Mobile-Client.md)), [Chat-Mesh](archive/Chat-Mesh.md) (Mesh, chat over a radio mesh without an IP network: a companion
  radio on a server, a desktop app or a phone over USB, TCP or Bluetooth, MeshCore as one more chat bridge and a radio
  running Meshtastic through moqui-gpl-helper; rooms and direct messages from the mesh's own apps and handhelds,
  registered addresses, outbound policy and an airtime budget, commands over chat and admin commands over a mesh with a
  second-factor unlock, the apps' own radio as a second path for the outbox, LAN-only operation, positions, radio key
  custody and health, rooms that relay between networks; CM0 to CM11 and CM13 to CM16 built without radios 2026-12-01
  and 02, Reticulum not pursued, archived 2026-12-03; what it left in [Future-Plans](Future-Plans.md#comms), the radio
  checks in [Testing-Needed](Testing-Needed.md#chat-mesh-on-radios); guides
  [Chat-Mesh](../docs/interfaces/Chat-Mesh.md), [Chat-Commands](../docs/tools/Chat-Commands.md)),
  [Sealed-Secrets](archive/Sealed-Secrets.md) (keys kept as Vault keeps them: a server starts sealed and unseals with a
  TPM, a KMS, transit, a passphrase or Shamir shares, so no usable key is on disk; the `v2` field format with associated
  data, a key for each field and a blind index; a versioned keyring with rotation of every key and the rewrap; separate
  keyrings for the inner and outer zones; one sign-in core with canonical usernames; unsafe production starts refused;
  the surface report, the secret access map and decrypt log, and the incident runbook with its alerts; S0 to S15 built
  2026-11-14 to 30, closed out and archived 2026-12-03; the outside review and the tabletop run in Remaining-Work, the
  rest in [Future-Plans](Future-Plans.md#stored-secrets), the checks in
  [Testing-Needed](Testing-Needed.md#stored-secrets); guides [Run-Deploy, Sealed start](../docs/Run-Deploy.md),
  [threat model](../docs/security/Attack-Surface-Data.md#threat-model-stored-secrets),
  [Incident-Response](../docs/security/Incident-Response.md)),
  [Assist-Presenter](archive/Assist-Presenter.md) (Assist as a presenter in a call: a server browser
  worker the node dials runs a Chromium per call, signed in as a presenter profile's view-only user under the read
  fence, shown on a `browser` stage by a call tab that captures it, directed from the call's room by hosts and the
  people they name, with the host's panel, the automatic stops, a session's work at the node of its worker, the
  acceptance walk `PresenterFlow` and a security pass; AP0 run and AP1 to AP3 built and finished 2026-12-02, archived
  2026-12-02; AP4 to AP10 in [Future-Plans](Future-Plans.md#assist-presenter), the live checks in
  [Testing-Needed](Testing-Needed.md#agents-assist-a2a-mcp-and-the-gateway); guide
  [Assist](../docs/ai/Assist.md#presenter-in-a-call)), [JMP-Chat](archive/JMP-Chat.md) (a JMP number on this server: the SIP trunk profile, XMPP federation in one process and behind an edge node, the `sms-jmp` bridge, Jingle calls through Cheogram, the `sms-jmp-client` adapter for a JID elsewhere, the account commands and trunk presets; J1 to J7 built 2026-12-02 against hand-written stanzas, archived 2026-12-02; the open work and live run in [JMP-Chat2](JMP-Chat2.md), the federation leftovers in [Future-Plans](Future-Plans.md#comms)), [Mobile-Desktop](archive/Mobile-Desktop.md) (the desktop app, Tauri 3 on CEF, with a node in process with no port or as a sidecar, linked to an edge node or an all-in-one node, or a client of a remote server with offline data, bundled Comms and reliable sync; and the Android app on that client, with the incoming call on a locked phone; MD1 to MD6 built 2026-11-04, archived 2026-11-30; the exit checks in [Mobile-Desktop-Exit-Checks](Mobile-Desktop-Exit-Checks.md), what it left in [Remaining-Work](Remaining-Work.md#desktop-and-mobile-apps) and [Future-Plans](Future-Plans.md#desktop-and-mobile-apps); guides [Desktop-Client](../docs/ui/Desktop-Client.md), [Mobile-Client](../docs/ui/Mobile-Client.md)), [Runtime-Config](archive/Runtime-Config.md) (services and ports turned on and off while the server runs, from System Home's dialog, Conf › Services and ports, the operator socket or the conf, with no listener setting waiting for a restart: the listener registry and one reconcile, an `enabled` switch and a written port on every listener, the services carried on the web listeners switched per request, SSH's access modes, the cluster port opened only with a cluster, `allMembers`, and HTTPS (8443) and SSH (2222) as the only ports open by default; RC0 to RC11 built 2026-11-27 and 28, archived 2026-11-28; what it left in [Future-Plans](Future-Plans.md#services-and-ports) and [Testing-Needed](Testing-Needed.md#services-and-ports); guide [Run-Deploy](../docs/Run-Deploy.md)), [LLM-A2A-Assist2](archive/LLM-A2A-Assist2.md) (the agent runtime's second plan: the Constitution's groups and levels in its views and editors, the agents editor, did-you-mean for screen paths, the reported context length, the gateway key, A2A tasks and CORS, Summarize, agent cards in rooms and their form questions, agent security granularity, retention, the interrupted upstream call, the canvas in Chromium 156, record chips, Let Assist save it, terminal decisions over `--server`, the Mantle and Marble skills; then the drawer's labels, Translate's language, the history's filters, rename, export and attach, the phone's View page pill, the canvas's modes, Vue SFC refused for agents that read untrusted content, lessons from what happened, reactions as feedback, manager and worker agents, the sales notes from the app's screens and a compact Constitution for small windows; AS1 to AS32 built 2026-11-28 to 12-02, archived 2026-12-02; A2A, MCP, remote clients and the gateway in [Future-Plans](Future-Plans.md#agents-a2a-mcp-remote-clients-and-the-gateway), checks in [Testing-Needed](Testing-Needed.md#agents-assist-a2a-mcp-and-the-gateway); guides [Assist](../docs/ai/Assist.md), [Constitution](../docs/ai/Constitution.md)), [LLM-A2A-Assist](archive/LLM-A2A-Assist.md) (Phase 13: the agent runtime and its providers, durable runs, screen sessions on the tui model, approvals, lazy tools, skills, the OpenUI and Vue SFC canvases, the window and small models, chat members, triggers and AI tasks, the A2A and MCP servers and clients, the gateway and embeddings, memory and lessons, the TUI pane and the Constitution; 13.1 to 13.15 built 2026-10-21 to 11-07, the Constitution revised 11-28, archived 2026-11-28; the next plan [LLM-A2A-Assist2](archive/LLM-A2A-Assist2.md); guides [Assist](../docs/ai/Assist.md), [Constitution](../docs/ai/Constitution.md)), [Terminal-Fancy2](archive/Terminal-Fancy2.md) (the browser terminal's next batch: one long press on a phone, the screen as text on the server, sessions driven by services, `moqui term` and the dev tools' `terminal` tool with approvals, mirrored viewers and read-only sharing, asciicast recording, host sessions as people's own OS accounts by a sudo-gated `term-exec`, the `thread` kind for Agent Code, and the call, screen and record-panel floats; TF1 to TF8 built and run live 2026-11-28; guide [Terminal](../docs/ui/Terminal.md)), [Maps-Offline](archive/Maps-Offline.md) (region packages for the Android app and the desktop client, built and kept by the app's host, browsed with no network; OF1 to OF4, archived 2026-11-27), [Location-Sharing](archive/Location-Sharing.md) (explicitly shared live location with users, groups, XMPP contacts or a record's guest link, the Android app through a visible foreground service; LL0 to LL7, archived 2026-11-27), [Maps](archive/Maps.md) (the framework Maps app in Tools on OpenLayers: the local-map dialog and `map-view`, OpenFreeMap and self-hosted PMTiles by range through ResourceFacade (stage R), the Geo data importer and postal lookup, geocoders, overlays and places, Mantle and BOSS adapters, OGC services, COG rasters and projections, the Z/X/Y tile endpoint and large overlays as tiles; P0–P4 built 2026-11-25 and 26, the leftovers 11-26; offline packages and live location moved to their own plans, the rest in Remaining-Work, Future-Plans and Testing-Needed; guide [Maps](../docs/tools/Maps.md)), [Maps-Overture](archive/Maps-Overture.md) (Overture Places, Buildings and Addresses: the `moqui-maps` crate's own GeoParquet reader, pinned releases, license review and rollback, the local address geocoder; O1 and O2 built 2026-11-26), [design-dev-aide](archive/design-dev-aide.md) (Dev AIDE, the assisted IDE at `/qapps/dev`: the workspace with git, the editor, live reload, the artifact index and browser, the entity modeler, service writer, ECA rules and screen builder, tasks and the dev agent, and the Dev AIDE as a client of a group server; P1a to P9 built 2026-10-24 to 28, the component template 10-29, P11 to P13 11-14, and the finishing work 11-25 and 26: P10's sim and composer, component kinds, rebuild and DbForm conversion, the three-way data load and hosted roots, co-editing, the TypeScript checker, keymaps and legacy modes, Extend in my-site and the index's speed; open items in [Remaining-Work](Remaining-Work.md#dev-aide) and [Future-Plans](Future-Plans.md#dev-aide); guide [Dev-AIDE](../docs/tools/Dev-AIDE.md)), [Vault-Instances](archive/Vault-Instances.md) (vaults whose key the server does not hold: personal vaults that only a client opens, single-secret or shared-key, and operational vaults used on the server under a lease a member approves or an environment's machine access, with recovery keys split across holders; and instance management on Docker and Podman, with secrets as files, the manager link, deploys with the gate and approval, Monitor's fleet, rotation and the managed sealed start; V0–V5 and M1–M6 built 2026-11-15 to 20, run and finished 2026-11-25; guides [Vaults](../docs/security/Vaults.md) and [Run-Deploy](../docs/Run-Deploy.md#managed-instances)), [Install-DevCA](archive/Install-DevCA.md) (dev over HTTPS only on 8443, a name-constrained dev CA trusted once per user by `./moq trust-dev-cert` for every checkout, two localhost leaves so BoringSSL gRPC clients accept them, the shared `~/.mr-moqui` runtime with `moqui install` and `--installed`; built 2026-11-21 and 22, verified on macOS and on Linux 2026-11-25), [Comms-Messaging](archive/Comms-Messaging.md) (Comms chat as one messaging app: the phone layout, notifications with encrypted pushes, E2EE labels and E2EE by default, calls that survive bad networks, reactions and details tabs, the user's own number with group texts and the phone's dialer, business RCS on Twilio and Sinch, block and spam, GroupMe, scheduled send, disappearing and view-once messages, invite links, text members of a room, events, stickers and location, screen security and people across networks; phases 0 to 22 built 2026-11-16 to 18, archived 2026-11-29; its next plan [Comms-Messaging2](archive/Comms-Messaging2.md), checks in [Testing-Needed](Testing-Needed.md#comms-on-a-phone); guide [Comms](../docs/tools/Comms.md)), [Comms-Whiteboard](archive/Comms-Whiteboard.md) (Excalidraw boards as a wiki page type co-edited over the `yrs` rooms, room and meeting boards, the presentation stage with share modes, drauu annotation, presenting a screen by follow, the desktop app's screen share and Android's native screen leg with SFrame; built 2026-11-21 to 24; its MM record [MM-Spike](archive/MM-Spike.md); the design in docs/tools/Comms.md "How boards are built"), [Conf-Paths](archive/Conf-Paths.md) (settings by XML path in place of `default-property`, overridden from the environment by names built from the path; built 2026-11-18), [Monitoring](archive/Monitoring.md) (the monitoring, diagnosis and recovery requirements and the OpenTelemetry design: the telemetry pipeline and indexes, OTLP in and out, the Monitor and Dashboards apps, M1–M7 built 2026-10-26 to 28, then browser RUM and replay, day partitions, gRPC, business operations, regressions and incidents, and recovery, built 2026-10-30; server-JS profiling, tenant isolation and public links in Future-Plans; guide [Monitoring](../docs/tools/Monitoring.md)), [Edge-Node2](archive/Edge-Node2.md) (domains, pools, edge clusters and the front: example confs per topology, root screens by host name, ACME certificates from System › Certificates, several local nodes on one edge node, pools of cluster members balanced with sticky sessions, failover to a standby, a cluster of edge nodes, the front node and the full stack; E13 to E19 built 2026-11-13 and 14, the close-out 2026-12-03 and 04, archived 2026-12-04; the deployed checks in [Testing-Needed](Testing-Needed.md#edge-node-and-deployment-topologies), E11 and the later items in [Future-Plans](Future-Plans.md#edge-node); guide [Run-Deploy](../docs/Run-Deploy.md)), [Edge-Node](archive/Edge-Node.md) (a cloud edge node in front of a local node behind a firewall: the link, web access, delegate, queue and replicate, mr-pass on gRPC, mail, chat webhooks, calls, SIP and XMPP at the edge, the attach wizard and the all-in-one node, E0–E10 and E12; the next plan [Edge-Node2](archive/Edge-Node2.md)), [Comms-Framework](archive/Comms-Framework.md) (Comms moved from mr-boss to the framework component `basic-comms`, with app extensions, chat bridges, SIP and PSTN voice, voicemail, SFU conferencing, encrypted chat and calls, SMS and XMPP, each embedded in the moqui binary; built 2026-10-30 to 11-12, decisions in §8, its "Left for later" worked on 2026-11-12, the next steps in Future-Plans; guide [Comms](../docs/tools/Comms.md)), [LoadRunner](archive/LoadRunner.md) (the general load runner in place of the Service Load Runner screen: load scripts on the `moqui test-client` harness run from Tools › Load, `moqui test-load` or a client spec, over HTTP, WebSocket and SSH or services in process, results kept as files and compared, the order to cash walk on Java and MR Moqui; L1 to L7, built 2026-11-10 to 12; guide [Load-Runner](../docs/tools/Load-Runner.md)), [Admin-Screens-Down](archive/Admin-Screens-Down.md) (the generic IronStone Admin and Insights screens moved into System and Dashboards, BOSS mounting them; phases A0 to A6 and I0 to I4, the finishing phase and the leftovers, built 2026-11-11 and 12), [Tools-Fancy](archive/Tools-Fancy.md) (the System and Tools homes, Monitor as a section of System, the navigation catalog and `nav-card`, then the gaps against Java filled, Threads' Moqui-level stacks, menu groups, sparklines, meters and certificate expiry; built 2026-11-10 and 11; open items in [Remaining-Work](Remaining-Work.md#system-and-tools-apps)), [Profiling](archive/Profiling.md) (Rounds 1 to 49 of the speed work, 2026-10 to 2026-11-08), [Profiling2](archive/Profiling2.md) (Rounds 50 to 60, 2026-11-08 to 10: tiers 0 to 2, shared atoms, native sets, full screen renders, the instruments, weeding, round trips named, context names bound, the coarse crossings, load flows and the transaction cache by default; archived 2026-12-05 into [Profiling4](Profiling4.md)), [Profiling3](archive/Profiling3.md) (the second reading of 2026-11-10 and its items W1 to W17, S1 to S6, M1 to M8 and decisions D1 to D6; archived 2026-12-05, the open items carried to Profiling4 with their ids), [TX-Cache](archive/TX-Cache.md) (the transaction cache, Phases 0 to 6, Censuses 1 to 9), [Script-Engine-Oxide](archive/Script-Engine-Oxide.md) (quickjs-oxide in and rquickjs out, Phases 0 to 4, built 2026-11-08), [Script-Engine-Zipp-Ideas](archive/Script-Engine-Zipp-Ideas.md) (ideas from zipp.org, carried into Profiling2), [Tools-Database](archive/Tools-Database.md) (the Tools app around database administration, the data grid on entities, SQL and files, and ETL mappings; built 2026-11-05; guide [Database](../docs/tools/Database.md)), [Implementation-Phases](archive/Implementation-Phases.md) (phases and gates), [Screen-TUI-Impl](archive/Screen-TUI-Impl.md) (the `tui` render mode and the terminal client, Phases 1 to 5, built by 2026-10-21; guide [TUI](../docs/ui/TUI.md)), [ConvertProcess](archive/ConvertProcess.md) (the Mantle Groovy conversion), [MantleFlowTests](archive/MantleFlowTests.md) (mr-mantle spec status), [MarbleERPMigration](archive/MarbleERPMigration.md), [Test-Reduction](archive/Test-Reduction.md) (the regression and acceptance suites, the budgets and the cut that took test-all from 37 to under 8 minutes, built 2026-11-04), [Components-Dir](archive/Components-Dir.md) (`runtime/components/` with `base`, `addon`, `dev` and `test` sets that `components/components.xml` lists, the layout in one place in the code, `/files/component/<name>/` for offline client specs, `acceptance/` moved to `test/acceptance/`, and `./moq archive` without tests or the dev set by default; built 2026-11-13), [JS-Build](archive/JS-Build.md) (npm as a build dependency: the browser libraries built by `./moq build-js` from committed locks and checked against `MANIFEST.json`, not committed; the `*-js` tasks, the `clean`, `clean-dev` and `clean-all` defaults, optional font packs, a source release that builds offline, and component libraries for QuickJS and qvt with `add-js` in Dev AIDE; built 2026-11-22 and 23, reviewed and fixed 2026-11-24; guide [Build-Test](../docs/Build-Test.md)).
- [Layout-Print](archive/Layout-Print.md) (space above and below the page, floating tools and drawer, named layouts kept
  offline, and native printing of shipment documents and labels in place of QZ Tray; built 2026-12-20, archived 2026-12-25;
  the checks on real printers in [Testing-Needed](Testing-Needed.md#desktop-and-mobile-apps-for-v010)).
- [Order-Task-Screens](archive/Order-Task-Screens.md) (the Order and Task screens of BOSS against Marble and Redmine, custom fields on the main
  entities, and the billing, returns and card work found on the way; approved 2026-12-23, archived 2026-12-25).
- Reviews: [Security-Review](archive/Security-Review.md) (the first security review's findings register, 778 findings over three rounds, the security proofs' and BOSS's readings and the clients' batches, 2026-11-15 to 27: the method, coverage, what was found sound, every finding with its status and fix; the Medium findings in full in [Security-Review-Medium](archive/Security-Review-Medium.md), the Low and Info in [Security-Review-Low](archive/Security-Review-Low.md); closed 2026-11-27, what it left in Remaining-Work and Testing-Needed), [Whiteboard and install follow-up](archive/FollowUp-Whiteboard-Install.md) (meeting boards, presentation and follow, per-user installs and trust stores, closed 2026-11-22), [UI-Refinement](archive/UI-Refinement.md) (the activity-based review of the framework apps, shared controls and web TUI: findings UI-001 to UI-107 all fixed, Nov 4 to 12, 2026; the coverage it left and the screens built after it are in Remaining-Work; guide [UI-Review](../docs/dev/UI-Review.md)), [High-Level-Review](archive/High-Level-Review.md) (the high-level Rust review: 44 findings of cache coherence, lost or repeated work, deadlines, admission and work amplification, all fixed by 2026-11-12), [Integration-Review](archive/Integration-Review.md) (all 21 findings resolved), [License-Review](archive/License-Review.md) (still the license gate that `deny.toml` cites), [MimoReview](archive/MimoReview.md), [SonnetReview](archive/SonnetReview.md), [SonnetRecommendations](archive/SonnetRecommendations.md), [Code-Quality-Review](archive/Code-Quality-Review.md), [EntityService-Parity-Review](archive/EntityService-Parity-Review.md), [ScreenWeb-Parity-Review](archive/ScreenWeb-Parity-Review.md) (the screen, macro and web parts; every finding fixed, recorded or dropped by 2026-10-21), [Markdown-PDF-Review](archive/Markdown-PDF-Review.md) (pdfrs, Typst and Markdown through Chromium for print; PDF stays on Chromium), [MySQL-Issues](archive/MySQL-Issues.md) (a full load on MySQL 8.4 and MariaDB 11.4: utf8mb4, long text as `TEXT`, the network bounds; resolved 2026-11-04), [Rust-Practices-Review](archive/Rust-Practices-Review.md) (every crate against [Practices-Rust](../docs/dev/Practices-Rust.md): unwraps, borrows over Rc/Arc, idiom; first pass completed 2026-10-30, its Left lists the start for a later pass).

## Conventions

- **Lifecycle.** A document starts in `proposals/` when it has no code (and gets a paragraph in Future-Plans), moves to the root when it is active or next (its first paragraph is a dated status line), and goes to `archive/` when it is built, resolved or superseded. Archiving does not delete anything: the design or review stays whole as the record of what was decided and compared. What is left goes to Remaining-Work when it is for v0.1.0, else to Future-Plans; testing still needed goes to Testing-Needed.
- **Archiving a document.** `git mv` it; add `> Archived <date>: ...` under the title saying its state and where the live part went; grep the repository for its path (Markdown links, plain `plans/...` text, and `//!` doc comments under `crates/`) and fix each; move anything still open into Remaining-Work (for v0.1.0) or Future-Plans (after it), and checks not yet run into Testing-Needed, with a link back; move a parity review's accepted differences into Parity-Diffs and leave a pointer in the review; update this README.
- **Summaries.** Remaining-Work is the one list of open work for the first release, and Testing-Needed of open testing (live and platform checks, and tests to write); Future-Plans holds the open items for after v0.1.0 (an archived plan's next steps move there) and digests the proposals; Performance-Summary digests the performance set. A summary links to the detail and does not restate it.
- **Reviews going forward.** Name a parity review `<Area>-Parity-Review.md` and any other `<Area>-Review.md`. Keep the shape of the entity and service review: a summary with counts, a phase table per area with `ID | Rust location | Java location | Divergence | Severity | Intentional?`, a `####` section per open finding, a "checked and found equivalent" list, and an `## Accepted differences` table that moves to Parity-Diffs at archive time with its IDs.
- **UI reviews.** Use `ui-review-<area>.md`: scope/sources, method, screen/surface inventory, end-to-end activities,
  verification, coverage/findings/batch record and decisions. The inventory maps every surface to an activity;
  available tests and historical results do not establish completed review coverage.
- **User guides** for built features go in `../docs/`, not here. A plan may link to its guide.
- **Names.** Kebab-Case file names, no dates in names; dates go in the status line.
