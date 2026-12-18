# Testing needed

Testing that is still open, in one place. Each item says what has not been checked and links to where the detail is.
**Checks to run** need something the regression and acceptance suites do not have: a live model or provider, a real
account, server or device, another operating system or browser, a deployment, or a person's eyes. They can be picked up
by anyone with that platform at hand; record the run, its date and the platform in the linked plan or guide, and remove
the row. **Tests to write** are missing automated tests that an open item names.

Testing that another open plan already lists as needed stays in that plan: the Dogfood pipeline and deploy runs on a
second machine ([Dogfood](Dogfood.md)), the live Qwen 3.8 and 8B evaluation runs and the Constitution's published
anchors ([LLM-A2A-Assist2](archive/LLM-A2A-Assist2.md#3-the-constitution)), the sealed start's TPM reboot `SealedStart` and the stored
secrets' live checks ([Sealed-Secrets](archive/Sealed-Secrets.md)), relevance and cover density on a real corpus
([Performance](Performance.md)), the screen walks of the `ui-review-*` plans, and the browser terminal hand checks
([Mobile-Desktop-Exit-Checks](Mobile-Desktop-Exit-Checks.md#the-browser-terminal-the-apps-and-the-edge-node)). Open work that is not testing is in
[Remaining-Work](Remaining-Work.md) (for v0.1.0), [Comms-Messaging2](archive/Comms-Messaging2.md) and
[Future-Plans](Future-Plans.md) (after it).

## Checks to run, for v0.1.0

### Agents, Assist, A2A, MCP and the gateway

Most checks ran on the scripted fake provider, fixtures or loopback servers. One live model has been run, recorded below.
Plan [LLM-A2A-Assist2](archive/LLM-A2A-Assist2.md) (the design is the archived [LLM-A2A-Assist](archive/LLM-A2A-Assist.md)); guides [Assist](../docs/ai/Assist.md), [Constitution](../docs/ai/Constitution.md).

| Area | Item | Source |
|---|---|---|
| Live models | Four live models, Dec 10, 2026 (the dev conf's `claude-haiku`, `claude-sonnet`, `claude-opus`, `claude-fable`: Claude Haiku, Sonnet and Opus 5.5 and Fable 5.2; the key in `runtime/.env`), 3 runs a task, side by side with `moqui test --agents --compare`. **Nav** (`tools`, 26 tasks): Sonnet pass@1 0.85 (pass^3 0.81, $0.014 a task run), Opus 0.91 (0.88, $0.029), Fable 0.82 (0.77, $0.054); Haiku 0.96 on Nov 30 (`baseline-claude-haiku.json`; these tasks were written against its runs). **Dev** (`dev-aide`, 11 tasks): Haiku 0.55 (0.27, $0.023), Sonnet 0.73 (0.64, $0.055), Sonnet at `--reasoning high` 0.76 (0.55, $0.083), Opus 0.88 (0.82, $0.147), Fable 0.94 (0.91, $0.278; run after the interview task's split check was dropped, the 0 the others share: without that task Opus is 0.97 and Fable 1.00). **Analysis** (mr-boss `analysis`, 9 tasks): Haiku 0.89 (0.78, $0.008), Sonnet, Opus and Fable 1.00 ($0.029, $0.062, $0.172). Baselines of the three are written (`baseline-claude-sonnet`, `-opus`, `-fable`). A whole HEMP requirement through Dev Assist on Opus, by the drawer API: interview, analysis, outlines, data design, entity, services, screens and spec in 7 runs (117 tool calls, the context to 193k, $5.89); the spec passed 4 of 4 at once and `check --hemp` was clean after one round. Every model fails the interview task in part on offering a split into detailed stories, which a short story does not need (to decide). Compaction under preserved thinking (`claude-opus-64k`, `claude-fable-64k`, the dev tasks): replaying reasoning after a compacted history was a 400 on both, fixed (8ce00897b); no 400 since through 6 and 21 compactions. The Claude Console's usage and cost agree with the local counts: Fable 13,939,416 tokens in, 255,271 out and $29.87 against the runs' 13,905,081, 254,735 and $29.83; Opus 44,322,295 in, 550,084 out and $34.15 against 44,294,767, 549,725 and $34.14 (the eval runs, the HEMP session and the first Marble §6.5 session on the dev server; the Console did not yet have the later Chrome session, 3,418,936 in and 39,413 out, $2.36), within 0.25% on tokens and 0.2% on cost. Every uncached prompt token was billed as a 5-minute cache write (1.25 times input): the runs before the profiles' `price-cache-write` (aec9ac4a8) priced them as input, $3.44 low on Fable and $2.24 on Opus; the dev server's `LlmCall.cost` since then carries it. Not run: live embeddings, transcription and text actions (the Qwen 3.8 27B and 8B suites are in the archived LLM-A2A-Assist §8, 13.3 and 13.7). Assist settings and `discover` were driven live in the drawer (test-client scratch specs) and the terminal pane (`tui --agent --serve`). The provider stream fixtures (`llm/provider/testdata/`) are hand-written from the documented formats; replace them with recorded streams | 13.1, 13.3, 13.7, 13.13, 13.14 |
| MCP prompts and resources in Claude Code | On a development server with a login key ([Connect-Claude, Claude Code](../docs/ai/Connect-Claude.md#claude-code)): the `@`-mention of `moqui://` resources typed by hand in an interactive session (a skill and one of its sections, the Constitution and a rule, a wiki page and an older `?version`, a drive file's text, a spreadsheet's rows and a picture, a report's panel list, a panel's CSV and its PNG), each attached as Claude Code shows it; Claude reading a resource it is asked about in a headless run (`claude -p`); a slash command with arguments (`/mcp__moqui__<skill>` with a value filled into the skill's text) and one with a required argument left out. Run so far, Dec 11, 2026: a slash command with no arguments, headless (`/mcp__moqui__case-summary`), and the MCP conformance suite's prompts and resources checks (35 passed); the resources' tests read over HTTP with authorization on | [MCP, Prompts and Resources](../docs/ai/MCP.md#prompts), [MCP-Resources-Prompts-Apps](archive/MCP-Resources-Prompts-Apps.md) |
| Constitution | The opt-in live-model evaluation of the rules (revised and renumbered Nov 28, 2026): conflicts found and cited by rule, `hold` acknowledged only by rule id or title, `note` said once and then followed, the materiality test (no conflict raised for remote effects, no moral commentary on routine work) and the `dev` notes, in en, es and zh. And the Grok anchors the 37 references name, published with headers that let the reference dialog frame them | [Assist2 §3](archive/LLM-A2A-Assist2.md#3-the-constitution), [Constitution](../docs/ai/Constitution.md) |
| Assist presenter | AP1 to AP3 ([Assist-Presenter](archive/Assist-Presenter.md)) are checked by regression tests, the worker's integration test against a local Chrome, and the acceptance walk `PresenterFlow` (basic-comms: a child worker, a scripted model, the browser stage on a member's and a guest's page, requests, an ask, Pause, Stop presentation, Present again, a size change, End; run once alone, Dec 2, Linux). Not yet: a director's mention in the room and a write approved in the room with its reload, through a live model; a host's Remove and the worker killed in a call; the worker on Linux under its own user (systemd) and in the container quadlet, a remote worker the node dials; and on two nodes of a cluster, a request, an approval and an End made on the node that does not hold the worker's link | [Assist-Presenter §4](archive/Assist-Presenter.md#4-tests) |
| Assist's screenshots | Checked on Linux with one server. Still to see: the server's browser on macOS and Windows, the Desktop app's own picture on each, and two nodes behind `calls/presenter@server-url` (the picture asked on one and answered by the other) | [Assist-Upgrades](archive/Assist-Upgrades.md) H |
| Assist's new texts | A native reader's check, in Spanish and in Chinese, of the labels of modes, plans, Auto-approve, pictures, acts in the page, the terminal and calls (2026-12-16, about 240 each in mr-l10n's `EsWebrootDelta.xml` and `ZhWebrootDelta.xml`) | [Assist-Upgrades](archive/Assist-Upgrades.md) |
| Chinese | A native reader's check of the Constitution's Chinese title 共同准则 (kept Dec 2 over Voice's 宪章: rules people share, not a legal charter) and of the drawer's zh labels (AS22) | [Assist2 §3](archive/LLM-A2A-Assist2.md#3-the-constitution) |
| Assist in calls | With people on separate browsers and a phone leg, on the built-in Qwen3 speech models: Assist turned on, the phone's own prompt (three tones, then `calls/assist@prompt-audio` or the spoken text), a director's request by their assistant's name answered aloud, "Yes?" to the name alone, a member switched on as a director, a guest and an aside ignored; then the same call on a cluster of two machines, legs on both, heard on one member (`CallCaptions.assistNodeId`, the `call-assist` forward). The acceptance test and the regression tests ran on one machine with synthesized speech | [Machine-Learning M7](archive/Machine-Learning.md#3-phases), [Assist, Assist in calls](../docs/ai/Assist.md#assist-in-calls) |
| Built-in engine on an AMD GPU | candle's Vulkan in the default helper on a discrete AMD card (and an APU, 8 to 16 compute units): the real Qwen3 ASR and TTS tests and M0b's `asr`, `tts` and `legs` at 0.6B and 1.7B (`MOQUI_ML_TEST_DEVICE=vulkan`, `MOQUI_ML_ASR_MODEL`/`MOQUI_ML_TTS_MODEL`): real-time factors, first audio, memory, and whether TTS keeps up live there. Only this machine's NVIDIA cards (through Vulkan) and the Ryzen's 2-unit integrated GPU were measured; the user plans to run it on AMD cards they have | [Candle-Vulkan](Candle-Vulkan.md) V7; [ML-Helper](archive/ML-Helper.md) H3 |
| Built-in engine, Vulkan end to end | With the default helper built with Vulkan and `ml@helper auto` on a machine with a discrete GPU and no CUDA helper: `qwen3-asr` and `qwen3-tts` resolve to the 1.7B on Vulkan, and M6 and Assist in a call through it keep up; covered here only by unit tests and an in-process session test | [Candle-Vulkan](Candle-Vulkan.md) V6 |
| Linux's candle work on the Mac | The Linux checks of the Metal work's pin ran on 2026-12-14 with pin b014f5c1: `scripts/check-packages.sh`, moqui-ml's lib tests on `cuda` (254) and `vulkan` (253, after a Vulkan storage declared its whole size), and Qwen4's `agrees_on_gpu` and `long_context_on_gpu` on each with ISTA-DASLab's GSQ-RCO IQ3_S ([Qwen4-Local](Qwen4-Local.md) §7, On Linux). That pin changed code a Mac build compiles too: the grid types' and IQ4's CPU dot products now pick a vector form (AVX2 only; arm64 keeps the portable loop, checked to compile for aarch64 Android, not run). On the Mac with the new pin: candle-core's `quantized_tests` on the CPU and Metal, and Qwen4's `agrees_on_gpu` on Metal with GSQ-RCO IQ3_S | [Qwen4-Local](Qwen4-Local.md) §7; [Candle-Upstream](Candle-Upstream.md) B, D |
| Qwen4's vision off CUDA | Checked on 2026-12-16 on two CUDA GPUs: against llama.cpp part by part, 20 questions on 8 pictures, and Assist through a server. Still to see: Metal on the Mac (the tower, and images in the decoder, whose angles have no Metal kernel and take plain operations), the decoder with images on Vulkan, a machine with one GPU for daily use (the first image moves experts to RAM), and a tower on the CPU beside the decoder (about 26 s a 1080p image) | [Qwen4-Local](Qwen4-Local.md) §8 |
| arm64 CPU kernels on phones | The fork's arm64 work ([Candle-Upstream](Candle-Upstream.md) A and C) passes on an M1 Pro (DotProd, no I8MM; 2026-12-13, with its speeds in the plan). Still to run: on an I8MM phone, and on one without DotProd (Cortex-A53, A72 or A73; or qemu `-cpu cortex-a72`): build with the NDK (`CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-C target-cpu=generic"`, `cargo test -p candle-core --release --no-run`), push the test binaries with adb and run `quantized::neon` of the library's and `quantized_tests`, `quantized_dotprod_fallback`, `matmul_tests` and `tensor_tests` there; record `grep -o 'asimddp\|i8mm' /proc/cpuinfo`. Speed before (fork 9d9d518f, mr-moqui 36b0bafcf) and after: `bench_qmatmul_prefill_cpu` (ignored test) and `vec_dot_bench`. A phone's real-model timings go through the app's on-device speech, since those tests find models by the build machine's path | [Candle-Upstream](Candle-Upstream.md) A, C |
| Mapped GGUF weights off Linux x86-64 | Mapping a GGUF instead of copying it ([Candle-Upstream](Candle-Upstream.md) B) was measured on Linux x86-64 and on an M1 Pro, its CPU and Metal. Still to see: under a real cgroup v2 limit (a container), a loaded-but-uncalled CPU model and Qwen4's CPU experts are charged as the code computes (`memory_less_mapped`), and a second load is refused when it should be; on Windows, loads read instead of mapping, and Remove and re-download of a loaded model work; on an Android phone, the speech models map and the app's memory drops (`hardware::memory()` has no Android branch yet) | [Candle-Upstream](Candle-Upstream.md) B |

### Mail

Guides [Mail-Inbound](../docs/interfaces/Mail-Inbound.md), [Mail-OAuth](../docs/interfaces/Mail-OAuth.md).

| Area | Item | Source |
|---|---|---|
| Sync | Not yet run against a real account (a Gmail app password) | M5d, `moqui-mail/src/sync.rs` |
| OAuth | Not yet run against real Google and Microsoft clients (the Testing 7-day limit and Google verification) | M5e, docs/interfaces/Mail-OAuth.md |

### Monitoring

Guide [Monitoring](../docs/tools/Monitoring.md).

| Area | Item | Source |
|---|---|---|
| Overhead | No per-milestone overhead baselines were captured; production-scale concurrency, cardinality, long retention and rollup load, storage growth and a multi-host soak are not measured. The per-batch export timing (`monitor_performance.rs`, now protobuf with gzip) has not been re-run against a live collector | [Monitoring, Overhead](archive/Monitoring.md#overhead) |
| Export | No real collector has received a gzipped request yet (the Docker test `collector_forwards_json_and_raw_protobuf_for_every_signal` would show it) | `telemetry/otlp.rs` |

### Tools, git and the shop

| Area | Item | Source |
|---|---|---|
| MySQL jobs | The MySQL and MariaDB job runner paths (lock wait timeout and retries, stage progress, `sys.innodb_lock_waits` and `INNODB_LOCK_WAITS`, `KILL QUERY` cancel by connection id) have never run against a server; the host tests run on Postgres only | `crates/moqui-tools/src/jobs.rs`, `crates/moqui-host/tests/it/database_jobs.rs`, [Database](../docs/tools/Database.md) |
| Calc workbooks | Real-world workbooks opened in Calc mode and saved again: files from Excel and LibreOffice with charts, images, conditional formatting, merged cells and pivot tables (the fork's xlsx tests read upstream's three workbooks; what an import leaves out is in its notes, `load_from_xlsx_bytes_with_notes`). Record which files and what was lost | [IronCalc-DB](archive/IronCalc-DB.md#open-questions), [Calc mode](../docs/tools/Database.md#calc-mode) |
| Git push mirrors | No mirror has pushed to GitHub, and an SSH mirror has pushed to no real server (the tests push over HTTPS to a local server) | `crates/moqui-git/src/mirror.rs`, [Git-Hosting](../docs/interfaces/Git-Hosting.md#push-mirrors) |
| Shop payments | Before production, an Authorize.Net sandbox check of the stored-credential indicators and renewals (F106, F115) | mr-pass `plan/impl-shop.md` |
| Mantle | Not called by `moqui test mr-mantle` because they need a network: the three Google services (`GooglePartyServices`) and `create#ContactRequestReCaptcha` | [ConvertProcess](archive/ConvertProcess.md), [MantleFlowTests](archive/MantleFlowTests.md) |

### Java import

The whole rehearsal passed on a real Java database (the mantle-usl demo and test data, 37,376 rows:
[verification](archive/data-model-review/import/verification.md#the-whole-rehearsal-on-a-real-java-database-december-16)); guides
[Database](../docs/tools/Database.md#offline-snapshot-import) and [Moqui-Java-Migration](../docs/dev/Moqui-Java-Migration.md).
That run was before the changes of [Data-Model-Review2](archive/Data-Model-Review2.md). Since them the steps' fixtures pass, and the
whole rehearsal on the empty Java schema, which has no rows (December 18, 2026).

| Area | Item | Source |
|---|---|---|
| The demo database again | Before the test release: the December 16 rehearsal repeated on the model as it is now, with the same Java database (demo data and mantle-usl's tests), and its reconciliation compared with that run's | [verification](archive/data-model-review/import/verification.md#the-whole-rehearsal-on-a-real-java-database-december-16) |
| Real production data, by the community | With the test release before 0.1.0 (binaries on GitHub, for current Moqui users to review): a few sites each rehearse the import of a copy of their production database (`./moq import-rehearsal --settings FILE`), which reads the source and never writes it, and send back what they found. The rehearsal is a script of the repository, so a site needs a checkout of the release's version beside its binary. Wanted back: `report.md` (times, space, rows held for review by reason, the two targets' comparison, the reconciliation, and the site's own tables and columns), read by the site before it is shared, as it has ledger, invoice and payment totals, organization ids and table names; never the dump, the targets, the journals or the settings, which hold the site's data and keys. What a site finds may still change the model: it freezes at 0.1.0, and databases made before that are not upgraded | [Database, The import rehearsal](../docs/tools/Database.md#the-import-rehearsal), [Moqui-Java-Migration](../docs/dev/Moqui-Java-Migration.md) |
| Volume | `./moq import-rehearsal` on a copy of a production Java database past 200,000 rows in its large tables: elapsed time, peak space, restart time and the reconciliation, against the demo run's 134 s | [verification](archive/data-model-review/import/verification.md) |

### Dev AIDE

Plan [design-dev-aide](archive/design-dev-aide.md) (archived 2026-11-26); guide [Dev-AIDE](../docs/tools/Dev-AIDE.md). Every dev-aide spec
runs under 15 s with the add-ons since 2026-11-26.

| Area | Item | Source |
|---|---|---|
| Dev agent | The live-model run of the dev agent's evaluation tasks, `moqui test dev-aide --agents --llm-profile <profile>`: it costs API spend, so it runs only with the user's OK (the replays pass) | [§19](archive/design-dev-aide.md#19-tests), P4 |
| Windows | The first result of the dev-aide's `confine::`, `vcs::` and `git::` tests in `.github/workflows/windows.yml`, at the next push | [§19](archive/design-dev-aide.md#19-tests), P1a |
| CI | A job's log and failed tests in the Workspace against a real CI run | [§21.5](archive/design-dev-aide.md#215-checks), P12 |
| Terminal twins | The terminal twins walked by hand | [ui-review-dev-aide-authoring](ui-review-dev-aide-authoring.md) |
| MySQL | `EntityFacade::create_values`' multi-row inserts against a live MySQL server | moqui-entity `entity/value/create_values.rs` |
| Co-editing | One file co-edited in two browsers on one shared dev server: carets, a revoked writer, a room seeded again (the page test runs two tabs on a fake room) | `DevAideCoedit.page.js`, [§18](archive/design-dev-aide.md#18-phases) |
| Smithy | Smithy's side of P11, checked by its REST contract only | mr-mantle `test/smithy/SmithyDevAide.spec.js` |

### Browsers, terminals and screens

| Area | Item | Source |
|---|---|---|
| Zoom | Real 200% browser zoom of the framework apps, left pending by the UI review | [UI-Refinement, Coverage ledger](archive/UI-Refinement.md#coverage-ledger) |
| Terminal | The browser terminal's keys and paste in Chrome, Firefox and Safari; the mouse (clicks, the wheel and drag to copy in kitty and GNOME Terminal over SSH, in local mode, and OSC 52 in the browser terminal in Chrome and Firefox); F-keys, Alt and paste in xterm, kitty, GNOME Terminal, tmux and the Linux console | [Screen-TUI-Impl](archive/Screen-TUI-Impl.md) §5 Phase 4 findings, §7 |
| Terminal OS accounts | Host sessions as people's own OS accounts (`terminal@run-as="person"`) on a real shared Linux server: accounts from NSS (LDAP, SSSD), the site's own sudo policy, and the root-owned binary through an upgrade. `scripts/test-runas-docker.sh` proved local accounts in an Ubuntu 26.04 container, Nov 28, 2026; on the server, the opt-in `termws::a_host_session_runs_as_another_account` with `MOQUI_RUNAS_TEST_ACCOUNT` and `MOQUI_RUNAS_TEST_EXEC` | [Terminal-Fancy2](archive/Terminal-Fancy2.md#46-tf6-os-accounts-per-person-and-agent-codes-run-as), [Run-Deploy](../docs/Run-Deploy.md#host-sessions-as-peoples-own-accounts) |
| Wasm host | The WebSocket check is `cargo test -p moqui-host --test it -- wasm_browser`, against that test's `/notws` mock, not moqui-host. A live-host mode needs the package served from moqui-host's origin, a signed-in session, and checks of what the real `/notws` does (the mock's `echo:`, `drop` and `Ack` replies are its own) | [Wasm, Status](archive/Wasm.md) |

### Maps

Plan [Maps](archive/Maps.md) (archived 2026-11-26); guide [Maps](../docs/tools/Maps.md).

| Area | Item | Source |
|---|---|---|
| Geo data | The full Canadian, Dutch and British GeoNames sets (`CA_full`, `NL_full`, `GB_full`, the last about 1.8 million rows) have never been imported or measured | [§6.3](archive/Maps.md#63-extend-the-basic-geo-model), "Every country" |
| Offline maps | On a real Android phone with a real network loss (Wi-Fi or cellular dropping, not `adb reverse`): a download with only-on-Wi-Fi, a resume after a cut mid-download, `PackageDownloadWorker` in the background and after the app is killed, `FlushWorker` sending a place saved offline with the app in the background; shared-device mode wiping packages at sign-out | [Maps-Offline](archive/Maps-Offline.md), `scripts/android-maps-offline.sh` (the emulator walk) |
| Offline maps | A large package of a real region (hundreds of MB, near the 2 GiB member bound) from a real Protomaps extract and real Overture imports: build and download time, storage, range reads while browsing, address search over a large `overture-addresses.json` on a phone; the desktop client's flow by hand on Linux, Windows and macOS | [Maps-Offline](archive/Maps-Offline.md) |
| Overture | The memory of `OvertureRegionImport` and `OvertureAddressLookup`, run only on macOS where the status map reports none: run them on Linux | [Maps-Overture §6](archive/Maps-Overture.md#6-tests), [§8.3](archive/Maps-Overture.md#83-tests) |

### Comms on a phone

The messaging app's checks on a real Android phone, from the archived plan
[Comms-Messaging §18.4](archive/Comms-Messaging.md#184-checks-on-a-real-phone), where each phase's entry says what it
built. A browser at phone width or the emulator cannot show them. The checks that need a live SMS number or provider
are in the next section. Guides [Mobile-Client](../docs/ui/Mobile-Client.md) and
[Comms](../docs/tools/Comms.md); the walk helpers are in the [android-checks skill](../.agents/skills/android-checks/SKILL.md).

| Area | Item | Source |
|---|---|---|
| Notifications | (The emulator's cases passed by a local ntfy server, Mobile-Desktop-Exit-Checks Results.) The soak cases of §7.6 on a Pixel and a Samsung: 500 messages each with the app open, in the background, swiped away, in Doze and after a reboot, all shown, 95% within 3 s and all within 30 s. An hour offline gives one notification per room with its count (the count: Remaining-Work). UnifiedPush with a real distributor on a phone with no Google Play. The battery check against a maker's own task killer (it finds only Android's optimization) | §7.6, phase 2 |
| Calls | The rows of §8.2 between two phones and between a phone and the desktop app: a ring on every device within 2 s, audio within 1 s of Answer; Move to this device, desktop to phone and back, with no gap | §8.2, §8.5, phase 4 |
| Calls, audio | A voice call on the earpiece with the screen off at the ear; a video call on the speaker; a Bluetooth and a wired headset taking the call at once and giving it back; a Bluetooth headset connected at the call's start; the audio button's choices; Chromium WebRTC's own audio routing against Telecom's | phase 4 |
| Calls, background | Home during a voice call for minutes with the screen off on a phone; the screen at the ear after the app goes to the back and comes back (the proximity sensor); switching account mid-call ends the native call with the page | phase 4 |
| Calls, second call | A second call ringing by push over the lock screen during one; a car's or watch's hold and mute, what a car or watch shows of a call, and a second call shown answered there once the first is held | phase 4 |
| Calls, network | Wi-Fi to mobile data and back on a phone's real radios during a call, with no drop and no user action | §8.2, phase 5 |
| Dialer and contacts | The calling account turned on in Calling accounts; a number dialed in the phone's dialer and from Contacts with MR Moqui is filled in on the app's Dialer and placed on Call, also with the app closed and the phone locked; the pick of an account when two can call; `*67`; an emergency number stays on the SIM; what a car or watch shows of the cancelled Telecom call. Names from the phone's contacts on phone rooms and in the new-chat search, the permission's question at the first search, and names after allowing contacts in Android's settings | §9, phase 9 |
| New device | First sign-in on a new phone: the crypto device made when Chat opens (and how long the module takes to load), Set up this device in an encrypted room, the recovery key typed and pasted; on another new phone, Verify with the desktop by emoji; older messages readable after each. My devices at the phone's width, with the keyboard up and in dark mode. A direct chat started from the phone with a person who has a device is encrypted, with one who has none is plain | §6.5, phase 12 |
| Send later and reminders | A long press on Send opens Send later (and vibrates); a message scheduled in a plain room arrives at its time with the app closed; one scheduled in an encrypted room goes at its time with the app open, and when the app next opens if it was closed (marked sent late); a reminder's notification at its time with the app closed and during do not disturb (held, then shown). The reminder's body shows and a tap opens the room at the message (Comms-Messaging2 MG2) | phase 15; [Comms-Messaging2](archive/Comms-Messaging2.md) MG2 |
| Contacts sync | The MR Moqui account offered only on a server with mr-mantle; turning it on asks the password again (reauth), then the contacts permissions after their reason; a contact made and changed in Android's Contacts under the account shows on the server; one changed on the server (and its photo) shows on the phone within a minute by the `contactsChanged` push, and at the hourly sync with no push service; a shared book's contact cannot be edited on the phone; a call and a text from a synced contact show its name and photo; sign-out removes the account and its password stops working; turning off removes the contacts; a revoked password shows on the row; a debug and a release build side by side keep separate accounts; whether a display photo written by the sync adapter marks the contact dirty | [Comms-Messaging2](archive/Comms-Messaging2.md) §4, MG7 |
| Phone role and carrier calls | The phone APK on a phone (the emulator's part passed: `scripts/android-phone.sh`): Android's role dialog on 8–9; a call ringing in during a call (the emulator's network never delivers one); the speaker against the earpiece, Bluetooth and wired; the call bar and its tap; dual SIM chosen per call and the default from Recents; a conference after Merge on a carrier that allows one (its parts, hold, Swap, End), and the shell Dialer's long 1 calling the SIM's voicemail with nothing typed and typing a 1 otherwise, on a real touch screen | [Comms-Messaging2](archive/Comms-Messaging2.md) §3, MG10 and the close-out |
| Emergency calls | A carrier test number (where one exists) from the Dialer on a provider line and from the keypad goes at once with no server; an emergency callback cannot be declined; the screen stays on | [Comms-Messaging2](archive/Comms-Messaging2.md) §3, MG10 |
| Emergency fallbacks | The phone APK installed but not the default phone app: a carrier test number (or the local emergency number where testing is allowed) from the shell's Dialer and from the keypad opens the phone's own emergency dialer with the number, and the Dialer says so; after an emergency call, the centre's callback within 30 minutes rings normally with Silence unknown on and a Blocked prefix covering it, and can only be answered; after 30 minutes the lists apply again; a dual-SIM phone set to ask every time shows the SIM choice on the call screen for a call from Contacts or a `tel:` link | [Comms-Messaging2](archive/Comms-Messaging2.md) §3, MG10 |
| Screening and Recents | With a provider number: Recents merge SIM, provider and Moqui calls by time with More, one person for a provider and a SIM call of one number, missed calls marked seen on the server too (the SIM's part, the Blocked number and prefix, silence unknown and a desktop block passed on the emulator) | [Comms-Messaging2](archive/Comms-Messaging2.md) §3, MG10 |
| SIM texts | The phone APK on a phone with a carrier (the emulator's SMS part passed: `scripts/android-phone.sh`): an MMS each way, a group MMS (3 people), a long text sent as MMS, a picture scaled under the carrier's limit; the SIM's own number on Android 12, 13 and 15 with only the role (empty on the API 36 emulator); a dual-SIM phone replying on the thread's SIM, each message's SIM label and the composer's SIM choice; a failed MMS download and its Retry, Download by hand with "Picture messages on mobile data" off, and the acknowledgements the carrier's MMSC takes; pictures sent from a phone-only thread and a picture shared from another app (its preview, the 60 s card); the import of a large history; a desktop send by the 15-minute job without a push | [Comms-Messaging2](archive/Comms-Messaging2.md) §2, MG12 and the close-out |
| SIM sync | `phoneUnreachable` after `chat@sim-send-wait-hours`; read on the desktop clearing the phone's SIM notification and marking read only the texts up to the read, over a real push service (built in the close-out; the emulator walk had none). The rest passed on the emulator (`scripts/android-phone.sh`) | [Comms-Messaging2](archive/Comms-Messaging2.md) §2, MG11 |
| Notification faces | A message notification shows the sender's initials on the person and a direct room's shortcut; an outside sender (GroupMe) with an https avatar shows it after the background fetch, the notification shown again silently; a sign-out removes the cached faces | [Comms-Messaging2](archive/Comms-Messaging2.md) MG2 |
| A chat Reply from the shade | On Android 15 and later, a reply sent from a chat notification's Reply takes the notification away about a second later, and a newer message that came meanwhile stays shown (`ChatNotifications.afterReply`; the walk needs a push service: `scripts/android-comms.sh` with `MOQUI_WALK_NTFY` and the ntfy app on the emulator) | [Comms-Messaging2](archive/Comms-Messaging2.md), the close-out |
| Calling account state | The notification check's calling-account row on Android 11, 13 and 15: `on`, and `disabled` after turning it off in Calling accounts; on 13 the Fix's reason dialog, then the phone numbers permission, then the real state | [Comms-Messaging2](archive/Comms-Messaging2.md) MG2 |
| Disappearing and view-once | A view-once photo and video opened in the app: a screenshot and the recents thumbnail are blank while it is open and work again after it closes; a notification of a message in a room with a timer shows no text; a 30-second message gone on the phone and the desktop at the same time, and from the phone's offline store after it slept past its time | phase 16 |
| Invite links | The join page in a phone's browser: Sign in and back to the page, Join, Ask to join with a note; Share from the invite dialog; the desktop's QR code scanned by the phone's camera; "Open in the MR Moqui app" opening the page in the app's account, with one account and with two | phase 17 |
| Events | Add to calendar opens the phone's calendar app filled in (time, zone, place; `CalendarIntent.kt`); an event's reminder at its time; an `.ics` from the web imported into the phone's calendar, then imported again after a change, updating the same entry | phase 19 |
| Location and stickers | The location permission's question at the first Use my current location, its fix and accuracy indoors and out, Deny and then Enter it; Open in maps hands `geo:` to the maps app (with a label, and an address only); the sticker sheet at the phone's width | phase 20 |
| Screen security, codes, photos | A screenshot and a screen recording blocked in an encrypted room, allowed after it closes; Everywhere covers the splash and the account list after a restart, and the recents thumbnail is blank; together with a view-once photo open. A text with a code: Copy code in the notification puts it on the clipboard (the keyboard hides it as sensitive), the lock screen shows "A code from …", and delete after 24 h removes it. A photo from the camera sent compressed (its size, and its GPS gone) and as the original; a photo into a phone room fitted under the MMS limit | phase 21 |
| People across networks | The network sheet in the composer and the person card at the phone's width: a person with Moqui chat and SMS has one card, the network button moves a draft to SMS and says it is not encrypted, and a start opens the encrypted direct room | phase 22 |

### Comms with live providers

The adapters built against fake providers, from the archived [Comms-Messaging](archive/Comms-Messaging.md) (its §9,
§18.4 and phases 10, 13, 14 and 18), and the call network checks that need a real network. Each needs an account, a
number or a media host; RCS also needs a vetted brand and a carrier launch. For v0.1.0 (decided 2026-11-30,
[Comms-Messaging2 §7](archive/Comms-Messaging2.md#7-decisions)).

| Area | Item | Source |
|---|---|---|
| SMS providers | On a real number with each provider, Telnyx, Twilio and Sinch (none is tested live): a text, an MMS, a group text (Telnyx 8 recipients, Twilio 9, Sinch none), a call in and out on the trunk, voicemail in the number's room, a text with the app closed shown as a notification and answered from it. A group MMS between three real phones: one room, a reply all of them get, each one's receipt. Stickers as MMS (PNG, GIF and an animated WebP). Twilio Lookup v2's line type for the spam filter. Only the user starts a test that calls or texts a real number; porting the number and 10DLC are the user's steps | [Comms-Messaging §9](archive/Comms-Messaging.md#9-the-users-own-phone-number), §18.4 phases 9, 11 and 20; [SMS](../docs/interfaces/SMS.md) |
| JMP live (J6) | A real JMP number with its JID on a hosted XMPP server, the `sms-jmp-client` bridge: sign-in, texts and receipts each way, MMS in and out (the account's upload), a group text's form, a text from the person's own phone, the bot's commands, Jingle calls in and out with DTMF and voicemail, catch-up after a restart, a refused send. Captures scrubbed before they become fixtures; no account details in the repository | [JMP-Chat2](JMP-Chat2.md#5-jc3-the-live-run-j0-for-j6) JC3 |
| JMP live (federation) | The same checks with JMP pointed at the number's JID on a public Moqui server (`sms-jmp`, J3 to J5), in one process and behind an edge node; and a JMP number's SIP account as a trunk (J1): registration, a call each way, TLS and SRTP on the Bandwidth host, the source addresses of calls in, the codecs, then `'jmp'` in `Voice.js` `VERIFIED_PROFILES`. Only the user starts a test that calls a real number | [JMP-Chat2](JMP-Chat2.md#7-jc5-later) JC5 |
| Text members | A text member of a room on Telnyx and on Twilio: the welcome text, a message each way with the sender's name, a photo, two text members' replies reaching each other, HELP and STOP | Comms-Messaging §18.4 phase 18 |
| RCS several numbers and read receipts | An RCS reply lands in the person's own number's room; the fallback goes from the room's number (Twilio `FallbackFrom`, Sinch `SMS_SENDER`); a STOP on one number blocks all. Sinch RCS `read_message_event`: accepted on RCS, which shape (`event.read_message_event` or `event.app_event.read_message_event`), and the phone shows Read | [Comms-Messaging2](archive/Comms-Messaging2.md) MG1; [RCS](../docs/interfaces/RCS.md) |
| Business RCS | Twilio and Sinch, built against fakes only: a brand agent's messages each way, the fallback text and a reply to it, suggestion chips and rich cards and carousels, read receipts and typing in, the RCS labels, and the facts the guide lists as not confirmed. Needs a vetted brand and a carrier launch with the provider | Comms-Messaging phases 10 and 13; [RCS, Not confirmed](../docs/interfaces/RCS.md#not-confirmed) |
| iMessage | The bluebubbles adapter (Maximal build) with a real Mac running BlueBubbles Server 1.9.10 or later (Private API on, SIP off) and a real iPhone: connect in Settings › Chat with the Mac's https address; in a direct chat and a group, a text, a photo and a tapback each way, a reply, an edit and an unsend each way, delivered and read on a sent message, the owner's own message and tapback from the iPhone shown once, the room's iMessage label and banner, System › Chat Bridges' health line with webhooks on (`channels@webhooks-enabled`, `public-url`) and off (catch-up only); the emoji-tapback text, macOS 26 `any;` guids and `message/query`'s `after` boundary | [Comms-Messaging2](archive/Comms-Messaging2.md) §5, MG8; [iMessage, Not confirmed](../docs/interfaces/iMessage.md) |
| GroupMe | The adapter against GroupMe itself, built against a fake: the push channel and its catch-up, groups, Topics and direct messages, likes, pictures, `@all`, and the facts the guide lists as not confirmed | Comms-Messaging phase 14; [GroupMe, Not confirmed](../docs/interfaces/GroupMe.md#not-confirmed) |
| Call network suite | The browser network suite's first run (`scripts/call-network.sh`, as root); the estimate's reaction to a sudden drop (EDGE, the bandwidth step: 2.3 s and a 1.8 s freeze against 2 s and 1 s); video under 200 ms of jitter; TURN over TLS on 443 live; a recorded cellular trace in the suite; the direct path's profiles with a page per namespace; the picture-in-picture window in the desktop client's CEF | Comms-Messaging §8.4, phases 4 and 5 |

### Chat Mesh on radios

Mesh (CM0 to CM11 and CM13 to CM16, Dec 2026) was built against MeshCore's companion protocol and firmware v1.18.0's
MIT sources with a fake radio, and a radio running Meshtastic against a fake moqui-gpl-helper; nothing has run on a
radio. The reference radios: a RAK4631 USB companion for the server, a SeeedStudio T1000-E (Bluetooth) carried by a
person, a Heltec V3 or V4 Wi-Fi companion. The screens' walk is the acceptance test `MeshWalk` (basic-comms). Plan
[Chat-Mesh](archive/Chat-Mesh.md), archived (its "CM0 results on paper" lists what paper could not settle); guides
[Chat-Mesh](../docs/interfaces/Chat-Mesh.md), [Chat-Commands](../docs/tools/Chat-Commands.md).

| Area | Item | Source |
|---|---|---|
| Facts (CM0) | Every fixture of `moqui-mesh` against frames recorded from a radio; whether opening the serial port resets ESP32 boards (DTR/RTS); the Bluetooth MTU in practice; real suggested timeouts and hop counts; whether the stock app's sender timestamps only rise; the clock across a reboot without an RTC; the 16-symbol preamble and the radio's own airtime count; what a build without key export answers | Chat-Mesh CM0 |
| Codec and server (CM2, CM3) | `cargo run -p moqui-mesh --example meshcore` lists a real radio's contacts and sends; with the server's internet off, from the stock MeshCore app: link a radio by its code, post to a room, receive a room's message, a channel mapped to a room both ways, a stranger answered once a day when on | Chat-Mesh CM2, CM3 |
| Airtime (CM4) | A flood of room messages stays within the radio's budget and arrives as a digest, measured by the radio's own airtime count | Chat-Mesh CM4 |
| Admin over a mesh (CM6) | From a handheld on a trusted link: each of §4.6's seven checks refused when it alone is missing, `unlock` with a TOTP code and with the trusted mark, a confirmed `service` call and an `assist` write, `lock all`, the audit rows and the notices | Chat-Mesh CM6; [Chat-Commands, Admin over a mesh](../docs/tools/Chat-Commands.md) |
| Custody, health, positions (CM8) | A replaced radio given the kept key keeps its address; a USB radio unplugged raises the readiness check and clears on reconnect; a handheld's GPS advert filed for a sharing user | Chat-Mesh CM8 |
| The desktop's radio (CM9) | A serial and a Wi-Fi companion on the desktop: link by code over real hops, a message sent with no IP arrives once and is not doubled when IP returns, polling misses nothing, key export and import on a real build; two desktops with no server in range, the message filed once | Chat-Mesh CM9 |
| The phone's radio (CM10) | USB with each chip (CDC-ACM on RAK4631 and ESP32-S3, CP210x, CH340/CH9102): listed, permission at Save, both ways, unplug and replug, the attach intent; Bluetooth with a T1000-E: scan (and a radio paired to another app), the PIN prompt, the MTU in logcat (≥ 179), a 160-byte message each way, out of range and back, permissions on Android 12+ and 8 to 11, the key refused over Bluetooth; the background service on (hours under Doze, Back keeps the app) and off (Home closes the radio), its type allowed on Android 14 and 15; the PIN pairing prompt and an unpaired radio refused in the background, pairing after Bluetooth is turned off and on (classic pairing from a saved address?), the USB permission asked again after a replug, each attach-filter id on its radio, a too-small MTU refused; the CM10 exit check over USB and over Bluetooth; `scripts/android-smoke.sh` on a release APK for the R8 keep rules | Chat-Mesh CM10; [Mobile-Client, The mesh radio](../docs/ui/Mobile-Client.md) |
| A radio running Meshtastic (CM11b) | moqui-gpl-helper installed and found (its version on the Mesh section), and not installed (the row's message); a radio on serial and on TCP: the hello, the link up and down, its region and preset and utilisation figures (and how fresh `air_util_tx` is), a PKC message's key against the sender's own, linking from the stock Meshtastic app by a code, a line posting as its user and one without PKC (firmware before 2.5, or a shared-key DM) taken by no one, a channel mapped by name both ways with the node's long name, a delivered, a relayed and a failed send, the 9th send waiting, the radio's DM refusal to a node with no key, the helper killed and started again; EU_868's frequency and the preset figures for the airtime | Chat-Mesh §4.9, CM11b; [Chat-Mesh, a radio running Meshtastic](../docs/interfaces/Chat-Mesh.md#a-radio-running-meshtastic) |
| Addresses, clock, positions (CM15, CM16) | The server's changed LAN addresses reaching an app's radio unasked and the app reaching it there; the app saying network versus server down; a node with no NTP (systemd-timesyncd off) leaving its MeshCore radio's clock alone until "set it anyway"; an app radio's position out on a real advert and cleared when turned off (and a position the stock app set left alone); the per-radio gauges on a real radio | Chat-Mesh CM15, CM16 |
| The LAN path on a phone and across a site | The Android app on the server's Wi-Fi finding it by DNS-SD under its multicast lock (`LanMulticast.kt`), with no remembered or announced address; an address entered in Local network addresses reaching the server over a routed network with no multicast, on the desktop and the phone | Chat-Mesh §4.8; [Mobile-Client](../docs/ui/Mobile-Client.md#reaching-the-server-on-the-lan), [Desktop-Client](../docs/ui/Desktop-Client.md#reaching-the-server-on-the-lan) |
| A week offline | A site with the server's internet off for a week: rooms, direct messages, commands and the outbox over the mesh, the radio's health | Chat-Mesh §5 |

### Desktop and mobile apps, for v0.1.0

The installed bundles on KDE ran on 2026-12-06, with what is still open on Linux listed above the
[results](Mobile-Desktop-Exit-Checks.md#results).

The exit checks of MD1 to MD6 (the archived [Mobile-Desktop](archive/Mobile-Desktop.md)), run by hand on installed apps
and a phone. On 2026-12-03 a development run on a Mac (client mode, against a local server) ran the checks an agent can
drive, with the fixes they found; each still needs the installed bundle on a clean machine, and the rows say what is
left. Each check, its setup and what to record is in
[Mobile-Desktop-Exit-Checks](Mobile-Desktop-Exit-Checks.md), where the results are recorded. Guides
[Desktop-Client](../docs/ui/Desktop-Client.md), [Mobile-Client](../docs/ui/Mobile-Client.md); open work in
[Remaining-Work](Remaining-Work.md#desktop-and-mobile-apps).

| Area | Item | Source |
|---|---|---|
| Desktop, the node (MD1, MD2) | On a clean macOS and Linux machine, from the bundles, in process and as the sidecar: first run, no port, pairing with an edge node and with an all-in-one node, mail across a sleep, a call with media on the edge, mail and call links, a large download, PDF on the app's CEF, backup and restore, an upgrade that keeps the data, quit and crash, startup and memory; then Linux from the `.deb` and the AppImage (14 checks) | [Exit-Checks, MD1 and MD2](Mobile-Desktop-Exit-Checks.md#md1-and-md2-the-node-on-this-computer) |
| Desktop, the client (MD3) | Against a remote server with BOSS: the shell offline, a second factor and SSO, revocation, key renewal, a newer server, account switching, links and downloads, capability boundaries, camera and microphone, calls in the main window (10 checks). The Mac dev runs passed MD3-1, MD3-2 without SSO, MD3-3, MD3-4 (renewal at a start, one device listed after the grace), MD3-5, MD3-6 with a second server, MD3-7, MD3-8 and MD3-9 (after the fix of a freeze at a call's first `getUserMedia`, 2026-12-10), and MD3-10 in part (a call from Chrome rang without a click, answered with audio both ways); left: SSO, the old key refused after a renewal on a Mac, a call's notification with the app hidden to the tray, an encrypted video call, a call's screen in an app window, the network off and an account switch in a call | [Exit-Checks, MD3](Mobile-Desktop-Exit-Checks.md#md3-the-client-of-a-remote-server) |
| Desktop, offline data (MD4) | Personal and shared sign-in, an offline restart, queued sends, a reopened draft, Discard, sign-out by mode, the outbox moved from an MD3 build, an encrypted room offline, the mirror's bounds, the store cap (10 checks). The Mac dev run passed MD4-1, -2, -5, -6 and -8, and MD4-3 but for a chat message's files (Remaining-Work) and a mail's send (no SMTP on the server); MD4-4 passed in part on 2026-12-10 (reopened offline, changed and queued; its send refused for want of an SMTP server for the account); left: MD4-4's send through an SMTP receiver, the outbox moved from an MD3 build (MD4-7), the mirror's bounds on a fresh store (MD4-9: the mirror bounds what it reads, not what an earlier run kept) and the store cap with mail and chat past it (MD4-10) | [Exit-Checks, MD4](Mobile-Desktop-Exit-Checks.md#md4-offline-data-and-bundled-comms) |
| Desktop, sync (MD5) | Through a relay that drops answers: lost answers, a restart mid-queue, duplicate events, revocation, one bad item, a draft conflict, a thread state conflict, a resumable upload across a restart, the feeds after a long offline (9 checks) | [Exit-Checks, MD5](Mobile-Desktop-Exit-Checks.md#md5-reliable-synchronization) |
| Android (MD6) | On a phone (Android 14+, WebView 141+) with a Firebase project, from a release build: install from the APK and the AAB, SSO sign-in, the rings by FCM (a ring on a locked phone and in Doze, an answer on another device ending the ring), two-way audio, Bluetooth and speaker routing, a real Wi-Fi to cellular handover in a call, startup, memory and battery on a phone. The emulator (API 36, WebView 157, UnifiedPush by ntfy, a debug build; `scripts/android-md6.sh`) passed checks 2 to 7 and 9 to 13 but for these, with the fixes they found; MD5-5 fails (a refused queued send is retried, Remaining-Work). MT5 confirms the mobile host from them | [Exit-Checks, MD6](Mobile-Desktop-Exit-Checks.md#md6-the-android-app) |
| Speech on the device (M9) | Android: on a real arm64-v8a phone, the speech download (asked, unmetered only), dictation and read-aloud offline, recording the RTF, first audio and memory, and the model unloaded when idle and in the background; only the 6 GB x86_64 emulator (no AVX2) was measured. The desktop: dictation and read-aloud from the installed bundles on clean macOS and Windows machines (only Linux in development was measured) | [Machine-Learning M9](archive/Machine-Learning.md#3-phases), [Mobile-Client](../docs/ui/Mobile-Client.md), [Desktop-Client](../docs/ui/Desktop-Client.md) |

### Apps

| Area | Item | Source |
|---|---|---|
| Maintenance | The full regression suites and the acceptance run: the screen sweeps MaintenanceTui and MaintenanceServerStatic, MaintenanceAccessWalk, MaintenancePhoneWalk and each phase's walks | mr-boss `plan/impl-maintenance.md` |
| People | The design §14.3 review walks (PeopleReviewWalk, PeopleNavigationWalk, PeoplePhoneWalk), written and not yet run | mr-boss `plan/impl-people.md` |
| Marble ERP | Acceptance work after the migration: wiki fixtures, exhaustive role and organization isolation, CSRF, every mounted QVT interaction, physical checks and scanners | [MarbleERPMigration, Limits](archive/MarbleERPMigration.md#limits) |

### Security review remainders

The parts of the security review's last findings that need a device, a build or a tool this machine lacks (closed 2026-11-27; [Security-Review, What is left](archive/Security-Review.md#what-is-left)).

| Item | Source |
|---|---|
| The desktop's lock (SEC-CLI-104; its Android half, Gradle dependency verification, is checked) | [-Medium](archive/Security-Review-Medium.md), [-Low](archive/Security-Review-Low.md) |
| With cargo-deny installed: a run over the whole graph (`--all-features`, no target filter), to see whether the licenses check passes on the feature-gated crates (SEC-DAT-13) | [-Medium](archive/Security-Review-Medium.md), [-Low](archive/Security-Review-Low.md) |
| Real UDP phones and a PBX against the dialog-aware SIP target, once it is built (SEC-COM-84, [Remaining-Work](Remaining-Work.md#sessions-notifications-and-security)) | [-Medium](archive/Security-Review-Medium.md), [-Low](archive/Security-Review-Low.md) |

### Build and release

Guide [Build-Test, Offline source release](../docs/Build-Test.md#offline-source-release).

| Item | Source |
|---|---|
| `./moq trust-dev-cert --system --untrust` on Debian or Ubuntu now runs `update-ca-certificates --fresh`, so the removed root's `/etc/ssl/certs` links go too (they stayed dangling in the 2026-11-25 run). Checked only by a moq test with a stubbed store: run it on a real one and see that no `mr-moqui` link is left | [Install-DevCA, Linux verification](archive/Install-DevCA.md#linux-verification) |
| The release pipeline's `offline-source` job (`ci.xml`) needs its `linux-offline` pool: a runner with rootless Podman or Docker and the `localhost/moqui-build` image built with Chromium. The same check ran by hand on 2026-11-24 (`scripts/test-source-archive.sh`, Linux x86-64): the offline build and the Rust and moq tests passed, and the specs but for the Assist canvas frame in Chromium 156, fixed Dec 2 and checked in that image's Chromium (Assist2 AS15), so what is left is provisioning the pool and one tagged run | [JS-Build, Linux checks](archive/JS-Build.md#linux-checks); [Build-Test, Offline source release](../docs/Build-Test.md#offline-source-release) |
| A `cuda` build run with a CUDA toolkit no newer than the driver, without the PTX wrapper used here (this machine's toolkit 13.3 is newer than its 13.2 driver) | [Build-Test, A CUDA build](../docs/Build-Test.md#a-cuda-build) |
| On Debian, the names of the ML helpers' dependencies proposed in [Debian-Packaging](Debian-Packaging.md) §6.3: `libcuda1`, `libcudart12`, `libcublas12`, `libcublaslt12`, `libcurand10` for the CUDA helper and `vulkan-icd` for the Vulkan one (written on Ubuntu, unconfirmed) | [ML-Helper](archive/ML-Helper.md) H-5 |

### Load and failure

| Item | Source |
|---|---|
| The opt-in acceptance scenarios the high-level review proposed and nobody wrote: sustained load; prolonged delivery failures; one of two members killed mid-job, timing how long until the job runs elsewhere; TURN and SIP connection floods; downloads, requests and agents saturating together; endpoint slots on two nodes; transitions calling AI tasks under load; a purge of millions of `ServiceJobRun` rows; 25 messages of 20 MiB through mail sync | [High-Level-Review, Verification follow-ups](archive/High-Level-Review.md#verification-follow-ups) |

### Stored secrets

Plan [Sealed-Secrets](archive/Sealed-Secrets.md) (archived 2026-12-03); threat model
[Attack-Surface-Data](../docs/security/Attack-Surface-Data.md#threat-model-stored-secrets). The TPM reboot
`SealedStart` is under [Vaults and managed instances](#vaults-and-managed-instances).

| Area | Item | Source |
|---|---|---|
| Memory on Linux | `PR_SET_DUMPABLE=0` and the root key's `mlock` are compiled by CI and never run here (macOS): on a Linux host, check `/proc/<pid>/status` (`VmLck`), that another process of the user cannot `ptrace` or read `/proc/<pid>/mem`, and that a crash leaves no core | `seal/memory.rs`, S5 |
| Cluster rotation | A keyring rotation on two live members: the version stays pending until both have loaded it, an emergency stops the old version verifying on the other member at once (the `keyring-reload` notice), and `rotate-root` is refused while the other member is live. The tests simulate the second member in one process | `seal/keyring.rs`, S3 |
| DKIM roll | `roll#DkimKey` next, the TXT record published at a real DNS provider, switch, and a receiving provider (Gmail, Outlook) passing DKIM under the new selector | `moqui-mail/src/auth.rs`, S14 |
| SSH host key roll | `moqui operator ssh-host-key next`, the fingerprint added to an OpenSSH client's `known_hosts`, switch and rebind: the client connects with no warning | `operator/commands.rs`, S14 |
| Incident runbook | A tabletop run of [Incident-Response](../docs/security/Incident-Response.md) on a scratch server: seal, `revoke#AllAccess`, the access report for a window, `rotate all --emergency`, the alerts reaching an outside channel | S15 |
| Outside review | A reviewer outside the project reads what the [review packet](../docs/security/Review-Packet.md) lists; the result is published in `docs/security/` | S10 |

### Vaults and managed instances

Plan [Vault-Instances](archive/Vault-Instances.md) (archived 2026-11-25); guides [Vaults](../docs/security/Vaults.md),
[Run-Deploy, Managed instances](../docs/Run-Deploy.md#managed-instances). Run here on 2026-11-25 (Ubuntu 26.04,
rootless Podman 5.7, Docker 29.7): the real-engine tests on both engines, `ManagedSealedStart`, `InstanceDeploy` against
a `./moq run` manager, the Android checks with the emulator smoke, and the desktop's lock watchers compiled for Linux
and Windows.

| Area | Item | Source |
|---|---|---|
| Sealed start | `SealedStart` (a TPM2 host and a reboot): on a spare machine or a VM with a TPM (swtpm under QEMU), MR Moqui installed under `systemd/moqui.service` and sealed with `--method tpm`. The user `moqui` runs as needs `systemd-creds` to reach the TPM: libtss2's libraries (`systemd-analyze has-tpm2` lists them; libtss2-rc was missing here) and `/dev/tpmrm0`, the tss group's | `test/acceptance/client/SealedStart.spec.js`, [Sealed-Secrets](archive/Sealed-Secrets.md) S3 |
| Desktop, macOS | The vault on the installed, signed bundle: the idle lock, ⌃⌘Q and sleep (V5-2), the Keychain entry removed when device memory is forgotten (a dev run could not remove one an earlier build made, V5-7), rollback memory (V5-8). A dev run with the Keychain passed V5-1 to V5-4, V5-6 and V5-7 on 2026-12-03, after two fixes (a vault screen's own loads, a page that came back) | [Mobile-Desktop-Exit-Checks, V5](Mobile-Desktop-Exit-Checks.md#v5-the-vault-in-the-apps) |
| Desktop, Windows | The vault locks on the session's lock (Win+L) and on sleep in the installed app: compiled for x86_64-pc-windows-msvc with cargo-xwin, never run | `moqui-desktop` `src/client/screen_lock.rs`; [Mobile-Desktop-Exit-Checks, V5](Mobile-Desktop-Exit-Checks.md#v5-the-vault-in-the-apps) |
| Desktop, Linux | The vault locks on the screen lock and on suspend in the installed app under GNOME, Wayland and X11 (logind's `Lock`, `LockedHint` and `PrepareForSleep`, the screen saver's `ActiveChanged`); KDE passed on both, 2026-12-06 ([V5 results](Mobile-Desktop-Exit-Checks.md#v5-results)) | same |
| Android | The vault on a real phone: device memory behind a real fingerprint sensor and a maker's BiometricPrompt (the emulator's run of V5-2, V5-5, V5-6 and V5-7 is `scripts/android-vault.sh`, by its fake sensor) | [Mobile-Desktop-Exit-Checks, V5](Mobile-Desktop-Exit-Checks.md#v5-the-vault-in-the-apps) |
| A manager behind a firewall | A managed instance's link to a manager reached through the manager's edge node, by a passthrough host name, on deployed nodes; covered by a unit test of the passthrough here | `edge_link/down.rs`, [Run-Deploy, The manager link](../docs/Run-Deploy.md#the-manager-link) |
| `InstanceDeploy` again | The walk on a Podman host (`--param podmanSocket=...`, the spec's header): its specs changed with the statuses of deployments and instances on December 18, 2026, and were skipped here for want of a host | [Data-Model-Review2](archive/Data-Model-Review2.md) |
| Hosts | Managed instances on a second machine's Docker or Podman over HTTPS with a client key, and over SSH; here only this machine's sockets were used | [Run-Deploy, Managed instances](../docs/Run-Deploy.md#managed-instances) |
| Ubuntu 26.04 hosts | Rootless Podman cannot stop a network's pasta process (its AppArmor profile for pasta refuses Podman's signal), so every container removal there answers 500; the driver takes a removal as done when the container is gone, but the pasta processes may stay. Check that a profile allowing `signal (receive) peer=podman` ends them, and file it upstream | [Build-Test](../docs/Build-Test.md) |
- Live location on a real Android phone: the confirmation, Not now, the notification's Stop, a removed location permission, sign-out while sharing, Android 14's dismissed notification, and the XMPP opt-in with a real XMPP client (the emulator walk covers the start, the notification and Stop; on the emulator Not now and sign-out end the share, and a removed permission ends the app's process, so the share stays listed for its audience until its end: issue #242).

### Edge node and deployment topologies

None has been run. Each needs a served Maximal build with a publicly trusted certificate and real DNS, and is done
once by hand, as Edge-Node's E4 two-runtime check was. From [Edge-Node2](archive/Edge-Node2.md#21-checks-on-a-deployed-edge-node) (archived 2026-12-04, E13 to E19
built); guides [Run-Deploy](../docs/Run-Deploy.md) and the confs under `runtime/conf/`.

| Area | Item | Source |
|---|---|---|
| PASS | mr-pass's two-runtime check (RemoteHttp) with the authority on the edge link; an all-in-one node's own sites beside its paired node's with `edge:` | [§2.1](archive/Edge-Node2.md#21-checks-on-a-deployed-edge-node) E4 |
| Mail | Mail out DKIM-signed and passing DMARC at a large provider: with the MTA in moqui (MTA-STS, reverse DNS), and with Postfix and Rspamd beside the edge node | [§2.1](archive/Edge-Node2.md#21-checks-on-a-deployed-edge-node) E5a, E5b |
| SMS | A Telnyx round trip: a text in while the local node is away, an MMS out served by the edge node | [§2.1](archive/Edge-Node2.md#21-checks-on-a-deployed-edge-node) E6 |
| Calls | A call between an outside browser and an office browser over the internet, through the edge node's media address and TURN (a real `turn_public_host` in DNS), and over TURN on TLS alone; captions through the edge node, with a transcription provider | [§2.1](archive/Edge-Node2.md#21-checks-on-a-deployed-edge-node) E7, E10 |
| Phones | A real trunk and desk phones, with real SRV records; the voicemail fallback's forward end to end | [§2.1](archive/Edge-Node2.md#21-checks-on-a-deployed-edge-node) E8, E10 |
| XMPP | An XMPP client (Conversations) through the tunnel ports | [§2.1](archive/Edge-Node2.md#21-checks-on-a-deployed-edge-node) E9 |
| Wizard | The whole wizard in one sitting, pairing through the EdgeUrl and Connect screens included; behind a front, its MX at the front's name and its SPF of the edge members' mail addresses passing at a large provider | [§2.1](archive/Edge-Node2.md#21-checks-on-a-deployed-edge-node) E10, E19 |
| All-in-one | A real local node paired with a served all-in-one server, with the server's own mail, chat, calls, SIP and XMPP beside the node's | [§2.1](archive/Edge-Node2.md#21-checks-on-a-deployed-edge-node) E12 |
| Shell | A shell through the edge node in both web access modes, across a dropped link; the desktop app's pairing checks | [Mobile-Desktop-Exit-Checks](Mobile-Desktop-Exit-Checks.md) |
| Certificates | Real issuance from System › Certificates, Let's Encrypt staging then production, for an edge node's terminate host and for a local node's passthrough name through the tunnel, and their renewal by the job; the set-up check through a home router | [§2.1](archive/Edge-Node2.md#21-checks-on-a-deployed-edge-node) E15 |
| Full stack | With real DNS: an mr-pass site through a front node over two edge members with a local cluster as its authority (the acceptance test serves a plain screen site), mail through the front's port 25 with the SPF, MX certificate and MTA-STS of [Mail-Inbound](../docs/interfaces/Mail-Inbound.md), each tier's node stopped in turn; a front's port 25 to a local cluster's members (no test); two front nodes as a front cluster (no test) | [§2.1](archive/Edge-Node2.md#21-checks-on-a-deployed-edge-node) E19 |

### Services and ports

The listener registry and its switches ([Runtime-Config](archive/Runtime-Config.md), archived 2026-11-28); guide
[Run-Deploy](../docs/Run-Deploy.md).

| Area | Item | Source |
|---|---|---|
| Acceptance | `edge_domains_comms::two_local_nodes_comms_stay_apart` was changed in RC11-b (its expected TURN secret now reads the pairing's key fingerprint) and has not run since | [RC11 follow-ups](archive/Runtime-Config.md#rc11-follow-ups) |
| Linux | The CLI tests that run only on Linux, `crates/moqui/tests/cli/serve.rs` and `skeleton.rs`, have not run since RC1 and RC7 changed the listener flags and defaults | [§3.9](archive/Runtime-Config.md#39-defaults) |
| Cluster | `allMembers` and the member listener summary on a cluster of separate machines: a change made on each member, a member that refuses one, Home's summary; Services and ports' cluster layout (its check and dialogs) in a browser, so far tested only through the screen's actions with stubbed answers | [§3.6](archive/Runtime-Config.md#36-services-authorization-and-the-ways-back) |
| Edge | On a deployed edge node and local node: call media, TURN, SIP, mail and XMPP turned on and off on the edge node reaching the local node within a Ping, and a TURN `auth-secret` change reaching it | [RC11 follow-ups](archive/Runtime-Config.md#rc11-follow-ups) |
| SIP | A SIP listener opened by the retry while a real trunk is registered and a call is up | [RC11 follow-ups](archive/Runtime-Config.md#rc11-follow-ups) |
| Podman | The image's health check on `https://127.0.0.1:8443/health` with 8443 and 2222 published | [§3.9](archive/Runtime-Config.md#39-defaults) |

### A public server: claude.ai and Claude Code routines

These need an MR Moqui server on the internet with a publicly trusted certificate: claude.ai's connectors and a Claude
Code routine's cloud session reach `/mcp` from Anthropic's addresses, never a development machine. The plan is to stage
one on demo.moqui.org, replacing the Moqui Java demo there, and to use it as the test server while we move from Moqui
Java to MR Moqui: a Maximal build with `llm-facade/mcp` `server-enabled` and `oauth-enabled`, `public-url` set to its
https base, `oauth-redirect-hosts` at its default (`claude.ai`), and its firewall open to [Anthropic's outbound
addresses](https://platform.claude.com/docs/en/api/ip-addresses#outbound-ip-addresses). Run so far: the OAuth
endpoints, the consent page and the MCP calls over HTTP in the tests (`V10OAuth`, `crates/moqui-host/tests/it/mcp.rs`,
`remote_member.rs`), and Claude Code against a development server with a login key. Dec 11, 2026, on a development
server: the chat agent answered a mention in a room on Claude Haiku (the dev conf's `claude-haiku`, the key in
`runtime/.env`), the message handed to it after its commit; and a webhook remote member on loopback (push
`allow-http`, `allow-hosts` 127.0.0.1) was woken by a mention, its wake carrying the turn, and headless Claude Code as
the member read the room with `chat_get_timeline` and answered in the thread with `chat_reply`, both over MCP with the
member's login key. Guides [Connect-Claude](../docs/ai/Connect-Claude.md),
[MCP](../docs/ai/MCP.md).

| Area | Item | Source |
|---|---|---|
| Server | The demo.moqui.org deployment itself: the server, its certificate and DNS, the settings above, a user in `AGENT_MCP_USERS` for each tester, and the demo data a tester may change | [Run-Deploy](../docs/Run-Deploy.md) |
| claude.ai connector | Settings › Connectors › Add custom connector with `https://<host>/mcp`: Claude registers (DCR, or a Client ID Metadata Document: the live CIMD fetch has never run), the consent page signs in (a sign-in older than five minutes confirms by password, then a TOTP or a code sent by email or SMS), **Ask before changes** and **Read only**; a read, a `chat_post` and a `screen` save approved through the link in the chat; Read only lists no write and no `present`; the access token's refresh after 60 minutes; a revoke in the user's devices ending it; an organization owner's connector for everyone | [Connect-Claude, claude.ai](../docs/ai/Connect-Claude.md#claudeai-custom-connectors), [MCP, OAuth](../docs/ai/MCP.md#oauth) |
| Duet, Cowork and the apps | The same connector from Claude Duet and Cowork and the desktop and mobile apps: which of them show the URL elicitation (approval) link, and what a write does where none is shown (Cowork and scheduled runs are documented to lack it) | [Connect-Claude](../docs/ai/Connect-Claude.md) |
| Static header connector | A custom connector with a static `Authorization: Bearer <login key>` header instead of OAuth (all plans; on Team and Enterprise the owner's one key is everyone's) | [Connect-Claude](../docs/ai/Connect-Claude.md) |
| Routine as a room member | A Claude Code routine with an API trigger as a room's remote member: the `.mcp.json` committed in its repository with `Authorization: Bearer ${MOQUI_MCP_KEY}` and the key on its own cloud environment (whether the variable fills the header in a routine's session); the account's own connectors removed from it; its saved prompt reading the `<routine-fire-payload>`; a mention waking it, `chat_get_timeline` and `chat_reply` with the turn token, with the agent's Allow writes off, its writes refused and `screen` reading pages; with it on, a write auto-bound to its one open turn as a card a moderator of the room approves (the card saying so) and a plain member cannot | [Connect-Claude, A Claude Code routine](../docs/ai/Connect-Claude.md#a-claude-code-routine-as-a-room-member), [Assist, Remote members](../docs/ai/Assist.md#remote-members) |
| Routine fires | The fire API's answers as the wake sees them: a 429 or 503 tried again after its `Retry-After`, a timeout not sent again (no second session) and the room told; the 30 fires an hour per routine; a follow-up to a turn still waiting for its first reply folded into it, and one after a reply firing a new session | [Assist, Remote members](../docs/ai/Assist.md#remote-members) (`routine_may_retry`) |
| MCP App panels | The report chart (`ui://moqui/report-chart`) and the record card (`ui://moqui/record-card`) on claude.ai and Claude Desktop: a `report_run_query` answer and a `screen` answer show their panels, the host takes the page with no `_meta.ui.domain` and its CSP, the chart follows the light and dark themes and the panel's size (growing and shrinking), Refresh runs the query again (its call under Read only too), Open in Moqui opens the page; the harness spec `McpAppPanel` plays the host here | [MCP, Apps](../docs/ai/MCP.md#apps) |
| Presenter from claude.ai | `present` through the connector in a call on the server: a host's Claude starts the presenter, shows screens, and a press approved in the chat and as a card in the call's room | [Connect-Claude, Presenting](../docs/ai/Connect-Claude.md#presenting-a-screen-in-a-call) |

## Tests to write

| Area | Item | Source |
|---|---|---|
| Assist in the page | An acceptance walk over an app's real screens: the outline, a pointer, a go, and the acts (a menu, a dialog, a find, a page, a form filled and left to the user), on the scripted model; now only on the gallery's List screen and on fixtures | [Assist-Upgrades](archive/Assist-Upgrades.md) G |
| Assist drawer | Chromium smokes for the 13.14 drawer extras (they have node tests only) | docs/ai/Assist.md |
| Assist canvas | A canvas `Lookup` against real option transitions in the Chromium smoke | 13.6, 13.8 |
| Assist2 second batch | A Chromium smoke of a reply's record chip (a `search` hit of a palette record, the chip linking to its page, an invented one shown as its label) and of "Let Assist save it" (the hand-off card's button, the note when the form was edited, the run saving the proposed values); and a `moqui tui --server` walk of a decision: the 403, the password (and code) prompt, the decision going through with the ticket | [Assist2](archive/LLM-A2A-Assist2.md#2-phases) AS16, AS17, AS18 |
| Assist2 third batch | Chromium smokes at 1920 and 390 px of the localized drawer, Translate's language picker, the history's chips, rename, export and attach, the phone's View page pill, and the canvas's tabs, Page mode and Wide border; and a live-model check of the lessons proposed from a failed then successful write and a repeated Adjust | [Assist2](archive/LLM-A2A-Assist2.md#2-phases) AS22 to AS30 |
| Workers | A live-model check of a manager with three workers at once ([Assist, Workers](../docs/ai/Assist.md#workers)): does it give tasks when that helps, go on with its own work, and wait or answer sensibly while they work; a worker's approval in the manager's conversation; the shares of a budget that is small; and a worker on a local model under a manager elsewhere, whose prompt asks it for answers the user can judge at a glance. Then the evals of [Assist-Upgrades2](Assist-Upgrades2.md#commits-and-checks): on the local model with one, two and three workers, and the mixed models | [Assist-Upgrades2](Assist-Upgrades2.md#f-concurrent-workers) F |
| Assist2 screens | A browser walk of what AS1 to AS10 added, light, dark and 390 px: the Constitution's groups, Hold and Note badges and legend in System › Constitution › Rules, the drawer's Rules pane and BOSS's screen; the Edit tab's Group and level dialog, Groups box and Application notes; System › LLM › Agents (list, New agent, the detail form with its user and group searches), A2A Tasks with a push, a gateway client's Make a key and the key shown once; a model's reported context after a probe against a real llama.cpp or LM Studio server; the drawer's Summarize earlier messages and its Undo | [Assist2](archive/LLM-A2A-Assist2.md#2-phases) |
| Monitoring git sync | A test of the gitECA path end to end (a push over HTTP or SSH, including a pull that deletes) | `report/git_sync.rs` |
| Monitoring alerts | A test that drives a state write failing after a real delivery (the retry check stands in for it) | `report/alert.rs` |
| Data grid | A client test of the grid's filter operators and its Record link (the server's operators are tested; the `.qvue` has no page test) | `tools/screen/Tools/Data/Grid.qvue` |
| Chat | A Chromium smoke of an agent's card in the room view (`m-chat-assist-card` in `BasicComms/Chat.qvue`): an approval decided by another member, a question's options, a form question answered by the asker and shown answered to the others | [Assist2](archive/LLM-A2A-Assist2.md#2-phases) AS11; 13.9 |
| Shell | The 390 px header check (`gate3_browser` tray test) runs without theme plugins: mr-marble's `ActiveOrgNav.qvue` adds a button and its organization's pseudoId as a label, which a long id can still push past a phone's width | framework gaps 2026-10-19 |
| Co-editing | Co-editing across servers has no test: `cluster::publish` giving a message its `message_id` (without one a peer refuses `collab-update` posts) is checked only by a unit test of the post. A two-server test of a co-edited document should edit on one and see it on the other | `notws/collab.rs`, `cluster/mod.rs` |
| Edge node | A served test of two pairings' SIP on one edge node (E16's acceptance covers web, mail, chat, PASS and delegate, `edge_domains_comms` XMPP and TURN; two pairings' numbers and realms are unit tested in `sip::owners`); a served test of the chat media path's 409 on an all-in-one node (it needs a delivered file on one side; unit tested in `chat_bridge_edge_tests`) | [Edge-Node2 §2.3](archive/Edge-Node2.md#23-test-gaps) |
| Edge node | Mantle's own `handle#Call` through the host: loading mr-mantle in a host test is too slow for a regression test | [Edge-Node2 §2.3](archive/Edge-Node2.md#23-test-gaps) |
| BOSS walks | Projects and Commons have no golden-path client walk in the regression suite (one per app) | [Test-Reduction, Order of work](archive/Test-Reduction.md#order-of-work) |

## Checks to run, after v0.1.0

### Comms

The tests use fakes, loopback and headless Chromium; these need a deployment, a provider's consent or real devices
([Comms-Framework §7.4](archive/Comms-Framework.md#74-built) "Left for later"). TURN on a real host, the UDP-blocked
path, captions through an edge node and the Recordings player with real media are under [Edge node and deployment
topologies](#edge-node-and-deployment-topologies) and in [ui-review-basic-comms](ui-review-basic-comms.md). The messaging app's checks on a phone and with live providers are
for v0.1.0, under [Comms on a phone](#comms-on-a-phone) and [Comms with live providers](#comms-with-live-providers).

| Area | Item | Source |
|---|---|---|
| Phone | Telnyx OPTIONS pings, simultaneous ring and `Privacy: id`; an emergency call | [Comms-Framework §7.4](archive/Comms-Framework.md#74-built) |
| Network | Hairpin NAT; cascading media nodes between two hosts | same |
| Clients | Element against the key endpoints; the XMPP apps Monal, Dino and Gajim (Conversations through the tunnel is
under [Edge node and deployment topologies](#edge-node-and-deployment-topologies)); the XEP-0479 compliance tester; a push reaching an app server; Firefox and Safari for encrypted chat and calls | same |
| Media | What headless Chromium cannot drive: screen share and the active speaker, a recorded greeting (its microphone is a steady tone), QR verification (a camera) | same |

### Desktop and mobile apps

Screen share from the apps ([Comms-Whiteboard](archive/Comms-Whiteboard.md) MD and MM; guides
[Desktop-Client, Screen share](../docs/ui/Desktop-Client.md#screen-share),
[Mobile-Client, Sharing the screen](../docs/ui/Mobile-Client.md#sharing-the-screen-in-a-call)). Built and unit tested here; no run of the
installed apps has shared a screen yet.

| Area | Item | Source |
|---|---|---|
| Desktop, Linux | Share a window of another application and a whole screen into a call from `./moq desktop dev` on Wayland (the portal's picker over PipeWire) and on X11; a browser leg sees it; the annotation overlay shows over a shared screen on X11 with one monitor and is absent on Wayland | `src/capture.rs` |
| Desktop, macOS | (Until `2296f7b52` the app froze at a page's first capture request on macOS, as it did at a call's camera: no share had run there.) The first share asks for Screen & System Audio Recording; the app's list shows the displays and the other applications' windows; a picked window is shared through the patched runtime's one grant (and a second `getUserMedia` without a new pick is refused); the overlay covers the picked window or screen and its strokes are in a recording | `src/capture.rs`, `patches/tauri-runtime-cef` |
| Desktop, Windows | Chromium's picker shares a window and a screen; the overlay with one monitor | `src/capture.rs` |
| Android, a phone | The system's consent dialog each share (Android 14+'s "Share one app" or "entire screen"), and Cancel shares nothing; a browser in a group call sees the phone's screen within 2 s of consent; Stop in the call, Stop sharing in the notification, leaving the call and the call's end each end the projection and its notification; a rotation keeps the share. Each passes on the emulator, where the second browser of a group call can miss 2 s waiting for a later keyframe (issue #256) | `crates/moqui-mobile/src/screen.rs`, `ScreenShare.kt` |
| Android, encoders | On a phone with a hardware VP8 encoder it is the one picked, and its keyframe and bitrate requests take effect; on one without, the platform's software encoder keeps 15 fps at 1280 px | `ScreenShare.kt` |
| Android, network | The share over a phone's mobile network to a public media server (UDP), and with UDP blocked over ICE-TCP; the bitrate follows a constrained uplink down | `src/screen.rs` |
| Android, screen security | A room with Block screenshots opened during a share, by its own switch, is black to the others (FLAG_SECURE in the projection through `moqui.chat.screen.set` is checked on the emulator) | `ScreenSecurity.kt` |
| Android, encrypted call | In an end-to-end encrypted call, an older app build (one that joins encrypted calls but cannot seal its screen) is refused the share with its message; the rest (two browsers decrypt within 2 s, a third joining, recording and captions refused) is checked on the emulator | `src/screen.rs`, `WebrootCallKeys.js` |

### Web tabs and the tools

What [Autofill-Tools](archive/Autofill-Tools.md) (archived 2026-12-04) left for a person, macOS, Windows, GNOME and real
sites and phones. Linux on KDE Plasma (Wayland, the app under XWayland) and an Android emulator were checked on
2026-12-04 ([§9 items 19 to 21](archive/Autofill-Tools.md#9-at0-findings)): the spike's checks, web tab isolation, the
tools walk in each mode, the client mode, the global keys from a virtual keyboard, the AppImage without a sandbox, and
on the emulator `scripts/android-autofill.sh` (autofill, save, share, the Credential Manager provider, a desktop passkey
used on the phone).

| Area | Item | Source |
|---|---|---|
| GNOME on Wayland | The app's global keys (`Ctrl+Alt+Shift+V`, `+M`, `+F`) with a Wayland window in front, and the quick viewer and the call mini window on top of it: the keys are X11 grabs under XWayland, which KDE passes and GNOME may not; if not, the portal's global shortcuts (Future-Plans) | [§7.5](archive/Autofill-Tools.md#7-open-points), [§9 item 19](archive/Autofill-Tools.md#9-at0-findings) |
| macOS, the global key | A person presses the registered key with another application in front: a press and a release reach the app (the spike could not send a key to the OS) | §9 item 7 |
| Quick access | On an installed app, each mode (in process, sidecar, client), with an account that has a second factor: the viewer from the tray and from its key with a browser in front, the node's sign-in once, unlock, device memory, a single-secret vault's password, search, copy (gone from the clipboard after 30 s), Show while held, codes, Open in Vault, the idle close, the lock on the computer's lock; its window black in a screen share | [§3.7](archive/Autofill-Tools.md#37-one-time-codes-and-the-quick-viewer), AT1 |
| Call controls | On an installed app, in the node modes and the client (a Mac dev run in the client mode, 2026-12-10, saw the mini window show with another application in front, with Mute, Leave and its time running): in a call with someone in a browser, another application in front: the mini window shows (not taking the focus), its time runs, Mute and Leave work, the name brings the window back, closed it stays away until the app was in front; `⌘⌥⇧M`/`Ctrl+Alt+Shift+M` mutes and unmutes; with Push to talk, the key and Hold to talk are heard only while held (the other side hears the end of a word), Space in the call's view talks but types in the chat's field, and the hint shows when speaking with it up; an encrypted call the same. Linux: a key's release (push-to-talk) on KDE, and GNOME | [§3.9](archive/Autofill-Tools.md#39-calls-the-mini-controls-and-push-to-talk), AT2 |
| Web tabs, a person | On an installed app, each mode: a link of the app to another site opens a tab, the setting sends it to the system browser; a new and a private tab (nothing in the history, no cookie after closing), back, forward, reload, bookmarks, history search and Clear, Print, zoom, Open in the system browser; a download asks where; a site asking for the camera or location is refused and the strip says so; an expired or self-signed certificate stops the page; ◧ with a call going on (the call stays, its panel goes to its floating window), a count's badge opens the column on its tab; in the client, each account's tabs in its own profile; on Linux the installed `.deb` (setuid `chrome-sandbox`) opens a tab | [§3.1 to §3.3](archive/Autofill-Tools.md#31-web-tabs-in-the-desktop-app), AT3 |
| Tools walk, Windows | `node crates/moqui-desktop/acceptance/tools-walk.mjs` against `./moq desktop dev` (node in process, `MOQUI_DESKTOP_DEVTOOLS_PORT=9333`; a sidecar with `MOQUI_WALK_NODE`): 90 checks; over the DevTools port, `typeof window.ipc` is `undefined` in a tab, its isolated world and a cross-site frame; the app's page covered by a tab stays `visible` at full rate (the Linux switch is off on Windows); and, on any OS, by hand: a card on a real https checkout, a real site with an https sign-in, a sign-in in a same-site frame, and 🔑 with the vault locked (Quick access opens) | [§3.6](archive/Autofill-Tools.md#36-fill-in-a-tab), [§9 item 19](archive/Autofill-Tools.md#9-at0-findings) |
| macOS helper in a signed build | `./moq desktop build` on macOS with `APPLE_SIGNING_IDENTITY` and notarization: the build's check passes (every `Helper*.app` is the app's own, `crates/moqui-desktop/cef-helper`), the bundled `moqui-ml-helper` (an externalBin since ML-Helper H-5) is signed and starts under the hardened runtime (its hello, on Metal), `codesign --verify --deep --strict` and `spctl -a` accept the app, the installed app opens a web tab, and over the DevTools port the tab, its isolated world and a cross-site frame have no `window.ipc` (checked only in a dev run, SEC-CLI-132) | [§9](archive/Autofill-Tools.md#9-at0-findings), AT3 |
| Web tabs, the leftovers, a person | On an installed app, each mode: ⌘F/Ctrl+F in a tab and in the chrome finds and counts, Escape closes it; a site asking for the camera, the microphone or the location is asked in the chrome (Allow this time, Allow on this site, Block), an Allow goes on to the OS's own prompt and works, a remembered answer is applied, Forget asks again, a private tab keeps nothing; a location refusal reaching the page and Forget asking again (both failed in CEF 154: Autofill-Tools §9 item 16), and after each CEF update whether an http or https site's HTTP Basic sign-in reaches the chrome (CEF 154 never called the runtime for it); the app's keys chosen in the chrome's settings work from another application at once and after a restart; in the client mode signing out closes that account's tabs, and a removed account's `account-<id>` and `web-<id>` profiles go at the next start, while an app window's storage now survives a restart | [§3.1](archive/Autofill-Tools.md#31-web-tabs-in-the-desktop-app), AT3, AT4, AT6 |
| A card in a payment frame | On an installed app, a real https checkout whose card form is a payment provider's frame (an out-of-process frame of another site): both sites named, the second pick fills it | [§3.4](archive/Autofill-Tools.md#34-the-fill-core-and-its-rules), AT6 |
| Capture, a person | On an installed app, each mode: Keep the article of a real page with images (they show in Knowledge as the page's files), a screenshot and a PDF of a long page in Files, a recent page and a search as the place, a new page under one; Share to a chat room (an encrypted room too) puts the page in its draft; Ask Assist about this page with a model configured: the agent reads it and does not follow instructions in it; in the client mode, quick create of a task from the page opens in an app window | [§3.10](archive/Autofill-Tools.md#310-capture-and-the-commons-tools), [§3.11](archive/Autofill-Tools.md#311-assist), AT5 |
| Operational fill | A member with the reveal role of an operational vault (and another without it): its sign-in listed by its name, Reveal and fill a matching site (VeReveal and VeItemFill recorded), refused on another site, a copy in the quick viewer; the member without the role sees none of its items | [§3.4](archive/Autofill-Tools.md#34-the-fill-core-and-its-rules), AT4 |
| A code from a text | A real text with a code to a room of the user's (SMS through a bridge), then a page's one-time-code field: 🔑 offers it beside the vault's code and fills it | [§3.7](archive/Autofill-Tools.md#37-one-time-codes-and-the-quick-viewer), AT4 |
| Android on a real phone (AT7) | Android 11 or later: a sign-in in Firefox and in an app with a sign-in form (the app must be visible to the service: see Future-Plans), "Add this app to …", then filled; another app claiming a bank's web domain gets nothing of the bank's; the code hidden in the keyboard's clipboard preview; Android 10 has no service; Mute and Unmute on a call's notification follow the page's microphone, none with push-to-talk | [§3.12](archive/Autofill-Tools.md#312-android), [§9 item 20](archive/Autofill-Tools.md#9-at0-findings) |
| Passkeys on real sites (AT8) | On an installed desktop app and a phone: make a passkey on a site that offers them (webauthn.io, a real account) in a web tab, sign out and in with it on the desktop and on the phone through the provider; one in a vault shared with another user (its use recorded); its request refused in a frame | [§3.13](archive/Autofill-Tools.md#313-passkeys), [§9 item 21](archive/Autofill-Tools.md#9-at0-findings) |

## Related documents

[Remaining-Work](Remaining-Work.md) (open work for v0.1.0), [Future-Plans](Future-Plans.md) (after it),
[Build-Test](../docs/Build-Test.md) (the suites and how to run them). The index is [README](README.md).
