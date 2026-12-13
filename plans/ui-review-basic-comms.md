# MR Moqui — UI review: BasicComms

## December 5 follow-up

**COM-04 · Fixed, live recheck pending · COM-UI-041.** Fixed in `142d1307d`: Compose posts what waits for its timed save as the page goes (pagehide, with keepalive), under a save in flight's saveRef and a new draft's clientRef, and asks before leaving when the draft is too long to post that way. The acceptance walk ComposeBack crosses a document boundary from the page, an Inbox dock and after a first save, and fails on the earlier Compose. Chrome at 1280 × 800, demo mailbox owner, build `bc6d3275f`. A disposable sender composed an unsent message with a unique subject and typed “Keep **bold** here.” The editor showed the bold word before leaving. The browser recorded requests through Back and the subsequent reload of Drafts.

| Browser interaction | Save, retrieval and visible result |
| --- | --- |
| Open Compose as a page, type, then use browser Back within three seconds | No `saveDraft` request. The subject was absent from the reloaded Drafts list. |
| Load Inbox as a new browser document, open its Compose dock, type, then use browser Back within three seconds | Again no `saveDraft` request and no draft matching the subject after reload. |
| Enter Inbox by clicking Comms in the launcher, open the dock, type and immediately use Back to return to the launcher within the running app | The save sent the formatted body. After reloading Drafts, the reopened editor contained the same bold text. |
| On the page, wait five seconds after typing before Back | The save sent `<p>Keep <strong>bold</strong> here.</p>`. After reload, opening the subject from Drafts returned the same HTML in `composeData` and displayed it in the editor. |
| Let the subject save first, type the rich body, then immediately use Back | The sole save carried the subject and an empty body. Reopening that saved draft by ID in a fresh browser session returned the subject and an empty body. The editor was empty. |

The launcher control shows that Back within the running app can save the dock successfully. The failing paths crossed a browser document boundary. The last case reproduces the December 4 symptom and locates the loss before the server receives the body. The five-second control verifies that this formatting survives storage and a fresh editor load. The desktop ShellSync case below covers a different Back action.

**Other presentation fixes.** In a disposable room, feeding a synthetic typing event to the browser's normal chat receiver showed “ReviewMember: Checking rows”. Removing the text restored “ReviewMember is typing…”, and a stop event cleared the line (`d0e2025fb`). This verifies rendering only. A fixture account marked for purge showed “Being deleted: 0 messages left” in Removed accounts (`476a9683a`). Neither fixture exercised live agent transport, background deletion or a scheduled delivery. [Desktop and phone layout review and build details](ui-review-high-level.md)

## December 4 browser review

| Activity | Change | Browser action and evidence |
| --- | --- | --- |
| COM-04 · Compose navigation | `ff4ab2b32`, `a236953f9` | Type a unique draft, leave by Back, reopen from Drafts and compare subject/body. With loopback capture enabled, send while navigating away, revisit via Back and Close, then count the matching Sent row, draft and captured delivery. |
| COM-04 · Rich body through Back (re-queued) | ShellSync rich-body case | On the web at 1280 × 800 with the network panel recording, run each of three passes with its own subject: (a) open `/qapps/BasicComms/Inbox/Compose`; (b) open Inbox and press Compose, which opens a dock; (c) as (a), but wait 5 s after typing. Add a To address and a subject `COM04-<pass>-<time>`. Click into the body and type a sentence by keyboard with one word in bold (Ctrl+B). Within 3 s, except in (c), press the browser's Back. Record the last `saveDraft` POST and whether its `body` holds the sentence. Reload the page on Drafts so the editor library loads afresh, open the draft, and record the `composeData` answer's `body` and the editor's text. If the body is missing, keep both requests and name the step that lost it: the save (client), the answer (server) or the editor (display). |
| COM-07/08 · Chat composer and room | `20721d5dc`, `37a90530b`, `5c65b3dbd`, `183b906c1` | Open a fixture room, compare its avatar in the list and header, load a suggested reply for the fixture member and accept or dismiss it by keyboard. Schedule a message, reopen the scheduled list, send now and verify one timeline entry. Walk invite/join, add by phone, spam/blocked and personal Stickers from their user entry points. |
| COM-09/10/14 · Devices and networks | `b76605e85`, `b22ae5699`, `93d8bc489`, `b6982b98a` | Open Devices and Settings → Chat/JMP commands. Compare offered actions with configured devices and bridges, issue then revoke a disposable contacts credential, and observe an incoming verification request outside the encrypted room with a second browser identity. Record the named missing network when a command needs a paired account. |
| COM-11/13/15 · Call and presenter | `6fc391171`, `c2807eafe`, `f738487d5`, `4986da0dc` | Open Dialer and Call Handling. Inspect silence-unknown and the available lines. From a local two-party call inspect the narrow full-screen banner, hang-up bar and presenter availability. With a ready worker, invite, pause and reclaim the stage and verify the other participant sees the change. |

### December 4 results

| Activity | Outcome | Browser observation and remaining work |
| --- | --- | --- |
| COM-04 | Partial | Back retained the rich draft’s subject. The reopened editor did not show the typed body. A separate plain draft retained its subject and body through Close and reopen. Both sends moved through Outbox. Processing due drafts returned 2 sent and 0 failed. Sent and the loopback receiver each contained exactly one copy per subject. The in-flight Back/Close race remains open. |
| COM-07/08 | Partial | Created room 100000. After loading a suggested reply for its member, Enter inserted the suggestion without sending. Send later scheduled it, and Send now produced one timeline entry and an empty schedule. The room exposed Invite links and rendered the supplied picture. My stickers showed an empty personal collection. Chat settings showed “Nobody blocked” and offered a person picker. Invite redemption, adding by phone and applying spam or block actions remain open. |
| COM-09/10/14 | Partial | Devices identified a browser with no keys or registered devices and offered the verified-devices-only setting. The JMP account route required a bridge ID. End-to-end commands and verification need a paired account and a second independently keyed browser. The contacts-password transition requires a native app signed in with a device key. Issue and revocation remain unverified on that client. |
| COM-11/13/15 | Blocked for live call | Dialer displayed “Phone calls are not available here” and disabled Call. Call Handling showed the spam filter enabled and an empty blocked-number list. No provisioned line or presenter worker was available for the two-party call and stage retest. |

**COM-04 rich body: not reproduced; re-queued.** A regression case in ShellSync (the desktop shell's bundled Compose) types into the rich editor with one bold word. It then presses the shell's Back before the 3-second timed save. The save on Back carried the body with its bold, and the draft reopened from Inbox's Drafts action in a dock showed it. The code shows no step that drops it. The editor sends its HTML to the draft on each edit, and `leave()` saves a waiting edit. `save#ComposeDraft` stores `body`, and `get#ComposeData` returns it. The case does not cover the web's browser Back or a first editor load that finishes after the draft's body arrives. The re-queued row above checks both and names the step that loses the body.

[Browser evidence and build details](https://github.com/moqui/mr-moqui-info/blob/ec1ef2196abf88e836fca3075b087d3fc241c9f9/ui-review/2026-12-04-framework-browser/review.json)

**November 28.** [COM-UI-040 passed its live recheck.](#november-28-finding-recheck)

**Active pass · November 26.** [COM-B12](#com-b12--november-26-change-led-review) records the selected branches and their outcomes. Earlier batches retain their dated evidence.

**Review update — 2026-11-25.** COM-B11 records the latest live evidence. The activity ledger identifies the branches still open.

**Status — 2026-11-25.** [COM-B10](#com-b10--current-build-recheck-2026-11-25) reconciles the 37 historical findings against the two refinement records. B10 observed one new P2 in message printing and one P3 in empty-folder wording (COM-UI-038–039); both are fixed and checked 2026-11-25. The EML download, Bcc-only delivery, compact Send and recipient mention all worked on the current release.

**Previous status — 2026-11-24.** All three P1 fixes passed focused regressions. Four independently reviewed batches
addressed the remaining P2 code gaps, and the framework and application regression suites passed.
The [P1/P2 dispositions](#com-r02--p1-and-p2-dispositions) record the evidence for all 27 findings.
The [P3 batch results](#batch-results) record the four independently reviewed batches. Three P3 controls were
already implemented and seven received fixes. B01–B09 record the activity walks. All eighteen activities still
have unwalked branches.

**At the close of the November 16 review**, COM-B01–B09 covered mail setup/triage/compose/reply-all/forward,
attachments, identities/text blocks/ordered rules/automatic replies, shared mailbox permissions/lifecycle,
phone-width chat, ordinary chat participants, membership/actions/files, encrypted exchange, key recovery and
notification settings. Thirty-seven findings. Ten are proposal revisions, incorporated in the
[Comms Messaging plan](archive/Comms-Messaging.md) (COM-P01). The refinement pass COM-R01 fixed eighteen: the ten observed mail
defects (016–018, 020, 021, 023, 025–028) and the chat defects of the plan's phase 0 (002, 007, 009–012, 014, 037),
each with a regression check and awaiting a retest in a walk. The plan's phase 3 fixed COM-UI-001 and 013 and built 004
(awaiting a retest at the time). The November 16 handoff listed COM-UI-015 and the static findings 030–036 for
later phases. B03 ran only the existing fixture spec; B04–B07 reused existing users without tests/builds.
B08 rebuilt the debug binary after the user's pull, reused those users and exercised an explicitly approved
temporary mailbox Manage grant, since removed. B09 reused that binary without builds/tests, with captured
reply/forward/unsubscribe mail and curl attachment transfers. No automated walk or acceptance suite was run.

Contents: [scope](#1-purpose-scope-and-sources) · [method](#2-review-method-and-refinement-criteria) ·
[inventory](#3-screen-and-surface-inventory) · [activities](#4-end-to-end-activities) ·
[verification](#5-existing-checks-and-future-verification) · [record](#6-coverage-findings-and-running-record) ·
[decisions](#7-decisions).

## 1. Purpose, scope and sources

Review communication as a continuous user task: establish an account/device, find the conversation, compose or
answer, understand delivery, and recover a failed or interrupted exchange. Include the independent framework Comms
app and its tray/public helpers without BOSS extensions.

Sources: [BasicComms README](../runtime/components/base/basic-comms/README.md),
[Comms guide](../docs/tools/Comms.md), [WebRTC](../docs/interfaces/WebRTC.md), [SIP](../docs/interfaces/SIP.md),
[Voicemail](../docs/interfaces/Voicemail.md), [Call recording](../docs/interfaces/Call-Recording.md),
[Chat keys](../docs/interfaces/Chat-Keys.md), [Desktop client](../docs/ui/Desktop-Client.md),
[Comms build record](archive/Comms-Framework.md), [Comms Messaging proposal](archive/Comms-Messaging.md) (PR #202),
current BasicComms screens/QVue/twins/templates, setup data and
`org.moqui.comms` services. Use the [old review](archive/UI-Refinement.md) as a gap/history reference.

### Ownership and handoffs

| Surface | Owner / handoff |
| --- | --- |
| BasicComms app, mail/chat/call settings, tray Chat/Dialer content and CallGuest | This plan |
| Voice and ChatBridges administrator screens in this component | [System AI/integrations](ui-review-system-ai-integrations.md); only consumer-side operation here |
| Shell tray/floats/focus, common authentication/reauth/notification controls | [Shared/Gallery](ui-review-shared-gallery.md); inspect app content/context here |
| Relay/protocol readiness and mail outcome administration | System AI/integrations; users follow the owning account/message, not raw admin state |
| BOSS providers for record links, Files and create-from actions | Excluded; inspect honest framework-only options, using existing framework file-provider fixtures where supported |

`BasicComms` defaults to Inbox, while Home is separately routable. The addon launcher override and `/qapps/Comms`
are not assumed. `/call/<token>` is the configured public guest route and belongs to COM-13.

## 2. Review method and refinement criteria

Apply the [common review protocol](ui-review-shared-gallery.md#common-review-protocol) and
[verification policy](ui-review-shared-gallery.md#verification-policy-for-later-execution). The details below add this
area's fixtures, dependencies and judgment criteria.

### Environment, identities and records

- Prepare `review.comms.owner`, `review.comms.member`, `review.comms.other` in BASIC_COMMS_USERS, a no-Comms user,
  and an administrator only for setup. BASIC_COMMS_ADMIN and ADMIN are not substitutes for ordinary participants.
  Seed group/grant source is `basic-comms/data/BasicCommsSetupData.xml`; record per-account, room and call rights too.
- Mail fixtures: local hosted and synchronized account where available, shared member with restricted send/manage
  rights, multiple folders/labels, unread/threaded messages, drafts, attachments, mixed/failed delivery, identity,
  rule and out-of-office window. A hosted account may require `EMAIL_ACCOUNT_HOSTED`; test its holder and non-holder.
  Use local mail capture verified at fixture startup; OAuth/IMAP/SMTP success needs a corresponding local fixture.
- Chat/call fixtures: two browser identities plus optional third participant/guest; public/private/DM rooms,
  thread/poll/file, encrypted room/device state, local SIP/media endpoints, voicemail/queue/recording and call links.
  Verify rtc/media/crypto assets and browser capabilities first. Separate hostnames prevent session-cookie overlap.
- Never call a real phone/emergency number, send real mail or connect a production chat bridge. Restore memberships,
  DND/presets/rules, caller policy and account state; revoke guest links/app passwords and remove fixture devices.
  Desktop-only outbox/sync conflict states require a suitable local host and remain conditional if unavailable.

### Area-specific criteria

- Account, sender identity, recipients, room/thread and call participants stay visible at confirmation and outcome.
  Draft, queued, sent, delivered, failed and unknown are different states; optimistic content is not delivery proof.
- Cancellation, retry, navigation and delayed completions preserve the correct draft/attachment/selection. Selected
  recipients/labels show names, and a search/reset does not retain a hidden account/folder filter.
- Device verification, encryption, recording consent and guest admission are understandable without exposing keys
  or content to a non-participant. A readable encrypted-room shell is not evidence of decrypting its timeline.
- Desktop/mobile/narrow and TUI limits are explicit at the control. Read-only rich content must not be blanked by
  saving unrelated fields in a less capable mode. Media success needs observable local participant/sink evidence.

### Ordered waves

| Wave | Activities | Continuation |
| --- | --- | --- |
| 1. Mail | COM-01–06 | Account → triage → compose/delivery → policy/shared account lifecycle |
| 2. Chat | COM-07–10 | Membership → content/bridge → encrypted devices → preferences |
| 3. Calls | COM-11–16 | Direct call/dialer/guest → routing/devices → voicemail/queue/recording |
| 4. Recovery and reconciliation | COM-17–18 | Conditional host sync, remaining access/modes and handoffs |

Set up accounts before consuming messages; retain drafts for recovery checks before sending/discarding. Run device
revocation, account removal and room leave after their dependent content/media activities. Recording is tested on a
recordable call separate from the encrypted call that must refuse it.

### Incorporating the Comms Messaging proposal

PR #202 (`5a0dee2f9`) added `Comms-Messaging.md`; it did not update the archived Comms framework build record.
Per the user's direction, record proposed changes alongside review findings, labelled **observed UI** versus
**proposal revision / design judgment**. “Ready to build” in the proposal is not proof of current absence or approval
of every implementation decision. Review current behavior first, reconcile the proposal, and work on refinements
and new features together after more review. Keep the archived build record unchanged.

**Revision of 2026-11-16 (COM-P01).** The proposal was revised against the source and this register. Its §1 is
now a Built / Partial / Planned inventory, its §18 is an implementation plan in phases 0 to 9, and its §19.1 lists
what the user decided. The ten proposal revisions of this register are incorporated there, and its phase 0 is
this review's chat defects. A later finding that changes the proposal is recorded here first and then carried
into it. The last column below names the phase that now owns each area.

| Proposal concepts | Current review activity / boundary | Plan phase (§18) |
| --- | --- | --- |
| Phone list/picker/bubbles, touch actions, desktop room search and threads (§2–4) | COM-07/18; exercise existing behavior at 390, around the current 640/1024 boundaries, desktop and compact tray. Source already contains some proposed features (COM-UI-003). | 0, 1, 6, 8 |
| Media/files/voice/links/reactions detail tabs (§5) | COM-08; inventory actual tabs separately from proposed services. Stable activity/reaction paging requires a design change (COM-UI-005). | 0 (paging), 7 |
| Network/privacy labels and device trust (§6) | COM-09/11/18; distinguish room membership/privacy from encryption, plain versus E2EE, bridge-readable content and required-encryption refusal (COM-UI-001/004). | 0 (verification, My devices), 3 |
| Chat notifications, read synchronization, DND and host recovery (§7) | COM-10/17; existing browser notifications versus proposed durable/native background delivery. Screen-off/reboot/FCM/Keystore outcomes need native devices and separate evidence. | 2 |
| Calls, phone-number rooms, voicemail, device/audio behavior (§8–9) | COM-11–16; current local fixture flows first. Android Telecom, keyboard/back gesture/haptics, audio routing and impaired-network criteria are not established by a narrow browser. | 4, 5, 9 |
| SIM SMS/dialer/contacts, new adapters, RCS and history imports (§10–17) | Companion feature work; explicit prerequisites and design decisions before implementation. Do not count unimplemented proposals as broken current screens. No real number port, provider send, bridge pairing or external commitment authorized by this review. | 10 and later, each after a design |

The proposal's external protocol, pricing and platform-restriction assertions were not reverified in this batch;
verify relevant authoritative sources when those implementation decisions are taken. Its suggested automated full
walks and network suites belong in acceptance and follow this repository's existing run policy, not automatic runs
whenever application or RTC code changes. COM-UI-006 hands shared shortcut ownership to Shared/Gallery.
The revised proposal says both now (its §8.4, §18.2 and §19.4).

## 3. Screen and surface inventory

This inventory accounts for **55 XML definitions** assigned to this file; screen containers and helper
definitions are included. Routes below are Material paths unless labelled otherwise; app routes have Standard
`/apps` counterparts. A file's physical presence does not prove access or a supported interaction in every mode.
Each row maps to §4; helper inspection does not replace its parent workflow. Counts describe definitions, not user
activities. Dialogs, templates and non-XML surfaces follow the route tables.

### basic-comms: `BasicComms`

| Route / surface | XML source | Default / variants / boundary | Activities |
| --- | --- | --- | --- |
| `/qapps/BasicComms/Calls` | [Calls.xml](../runtime/components/base/basic-comms/screen/BasicComms/Calls.xml) | Default: `History`. | COM-11, COM-12, COM-13, COM-16 |
| `/qapps/BasicComms/Chat` | [Chat.xml](../runtime/components/base/basic-comms/screen/BasicComms/Chat.xml) | Companions: [Chat.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Chat.tui.json), [Chat.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Chat.qvue). Authored text: `qvue`, `tui`. Declared modes: `vue,qvue,tui`. | COM-07, COM-08, COM-09 |
| `/qapps/BasicComms/ChatTui` | [ChatTui.xml](../runtime/components/base/basic-comms/screen/BasicComms/ChatTui.xml) | Hidden/helper entry; enter through its parent action and inspect direct access. Context: `chatRoomId`, `limit`. | COM-07, COM-18 |
| `/qapps/BasicComms/Home` | [Home.xml](../runtime/components/base/basic-comms/screen/BasicComms/Home.xml) | Authored text: `qvt`, `tui`. | COM-01 |
| `/qapps/BasicComms/Inbox` | [Inbox.xml](../runtime/components/base/basic-comms/screen/BasicComms/Inbox.xml) | Default: `Mail`. | COM-01, COM-03 |
| `/qapps/BasicComms/Panel` | [Panel.xml](../runtime/components/base/basic-comms/screen/BasicComms/Panel.xml) | Hidden/helper entry; enter through its parent action and inspect direct access. | COM-01, COM-07, COM-12 |
| `/qapps/BasicComms/Settings` | [Settings.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings.xml) | Default: `Index`. | COM-01 |

### basic-comms: `BasicComms/Calls`

| Route / surface | XML source | Default / variants / boundary | Activities |
| --- | --- | --- | --- |
| `/qapps/BasicComms/Calls/Call` | [Call.xml](../runtime/components/base/basic-comms/screen/BasicComms/Calls/Call.xml) | Companions: [Call.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Calls/Call.qvue), [Call.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Calls/Call.tui.json). Authored text: `qvue`, `tui`. Hidden/helper entry; enter through its parent action and inspect direct access. Context: `callSessionId`. Declared modes: `vue,qvue,tui`. | COM-11, COM-12, COM-16 |
| `/qapps/BasicComms/Calls/CallTui` | [CallTui.xml](../runtime/components/base/basic-comms/screen/BasicComms/Calls/CallTui.xml) | Hidden/helper entry; enter through its parent action and inspect direct access. Context: `callSessionId`. | COM-11, COM-18 |
| `/qapps/BasicComms/Calls/Dialer` | [Dialer.xml](../runtime/components/base/basic-comms/screen/BasicComms/Calls/Dialer.xml) | Companions: [Dialer.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Calls/Dialer.qvue), [Dialer.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Calls/Dialer.tui.json). Authored text: `qvue`, `tui`. Declared modes: `vue,qvue,tui`. | COM-12 |
| `/qapps/BasicComms/Calls/DialerTui` | [DialerTui.xml](../runtime/components/base/basic-comms/screen/BasicComms/Calls/DialerTui.xml) | Hidden/helper entry; enter through its parent action and inspect direct access. Context: `text`. | COM-12, COM-18 |
| `/qapps/BasicComms/Calls/History` | [History.xml](../runtime/components/base/basic-comms/screen/BasicComms/Calls/History.xml) | Context: `outcome`, `pageIndex`, `folder`, `heard`. | COM-11, COM-12, COM-13, COM-15 |
| `/qapps/BasicComms/Calls/Queues` | [Queues.xml](../runtime/components/base/basic-comms/screen/BasicComms/Calls/Queues.xml) | Inspect the route and its visible controls through the activity. | COM-15 |
| `/qapps/BasicComms/Calls/Recordings` | [Recordings.xml](../runtime/components/base/basic-comms/screen/BasicComms/Calls/Recordings.xml) | Companions: [Recordings.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Calls/Recordings.qvue), [Recordings.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Calls/Recordings.tui.json). Authored text: `qvue`, `tui`. Context: `callSessionId`. Declared modes: `vue,qvue,tui`. | COM-16 |
| `/qapps/BasicComms/Calls/RecordingsTui` | [RecordingsTui.xml](../runtime/components/base/basic-comms/screen/BasicComms/Calls/RecordingsTui.xml) | Hidden/helper entry; enter through its parent action and inspect direct access. Context: `callSessionId`. | COM-16, COM-18 |
| `/qapps/BasicComms/Calls/Voicemail` | [Voicemail.xml](../runtime/components/base/basic-comms/screen/BasicComms/Calls/Voicemail.xml) | Companions: [Voicemail.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Calls/Voicemail.qvue), [Voicemail.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Calls/Voicemail.tui.json). Authored text: `qvue`, `tui`. Hidden/helper entry; enter through its parent action and inspect direct access. Context: `voicemailId`. Declared modes: `vue,qvue,tui`. | COM-15 |
| `/qapps/BasicComms/Calls/VoicemailTui` | [VoicemailTui.xml](../runtime/components/base/basic-comms/screen/BasicComms/Calls/VoicemailTui.xml) | Hidden/helper entry; enter through its parent action and inspect direct access. Context: `voicemailId`. | COM-15, COM-18 |

### basic-comms: `BasicComms/Inbox`

| Route / surface | XML source | Default / variants / boundary | Activities |
| --- | --- | --- | --- |
| `/qapps/BasicComms/Inbox/Compose` | [Compose.xml](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Compose.xml) | Companions: [Compose.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Compose.tui.json), [Compose.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Compose.qvue). Authored text: `qvue`, `tui`. Hidden/helper entry; enter through its parent action and inspect direct access. Context: `emailMessageId`, `to`, `subject`, `recordEntity`, `recordId`. Declared modes: `vue,qvue,tui`. | COM-04 |
| `/qapps/BasicComms/Inbox/ComposeTui` | [ComposeTui.xml](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/ComposeTui.xml) | Hidden/helper entry; enter through its parent action and inspect direct access. Context: `emailMessageId`, `replyToEmailMessageId`, `replyAll`, `replyToCommEventId`, `replyToSender`, `contactListId`, `to`, `cc`, `bcc`, `subject`, `body`, `recordEntity`, `recordId`. | COM-04, COM-18 |
| `/qapps/BasicComms/Inbox/Mail` | [Mail.xml](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Mail.xml) | Companions: [Mail.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Mail.tui.json), [Mail.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Mail.qvue). Authored text: `html,qvt`, `qvue`, `tui`. Hidden/helper entry; enter through its parent action and inspect direct access. Declared modes: `vue,qvue,qvt,html,tui`. | COM-01, COM-03, COM-06 |
| `/qapps/BasicComms/Inbox/MailTui` | [MailTui.xml](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/MailTui.xml) | Hidden/helper entry; enter through its parent action and inspect direct access. Context: `view`, `account`, `folder`, `label`, `mailbox`, `q`, `unreadOnly`, `cursor`, `thread`. | COM-03, COM-18 |
| `/qapps/BasicComms/Inbox/MessageDetail` | [MessageDetail.xml](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/MessageDetail.xml) | Authored text: `html,text`, `qvt`, `tui`. Hidden/helper entry; enter through its parent action and inspect direct access. Context: `emailMessageId`, `communicationEventId`. | COM-03, COM-04 |

### basic-comms: `BasicComms/Panel`

| Route / surface | XML source | Default / variants / boundary | Activities |
| --- | --- | --- | --- |
| `/qapps/BasicComms/Panel/Chat` | [Chat.xml](../runtime/components/base/basic-comms/screen/BasicComms/Panel/Chat.xml) | Companions: [Chat.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Panel/Chat.tui.json). Authored text: `qvue`, `tui`. Hidden/helper entry; enter through its parent action and inspect direct access. Declared modes: `vue,qvue,tui`. | COM-07 |
| `/qapps/BasicComms/Panel/Dialer` | [Dialer.xml](../runtime/components/base/basic-comms/screen/BasicComms/Panel/Dialer.xml) | Companions: [Dialer.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Panel/Dialer.tui.json). Authored text: `qvue`, `tui`. Hidden/helper entry; enter through its parent action and inspect direct access. Declared modes: `vue,qvue,tui`. | COM-12 |

### basic-comms: `BasicComms/Settings`

| Route / surface | XML source | Default / variants / boundary | Activities |
| --- | --- | --- | --- |
| `/qapps/BasicComms/Settings/CallHandling` | [CallHandling.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/CallHandling.xml) | Companions: [CallHandling.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Settings/CallHandling.tui.json), [CallHandling.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Settings/CallHandling.qvue). Authored text: `qvue`, `tui`. Declared modes: `vue,qvue,tui`. | COM-14 |
| `/qapps/BasicComms/Settings/CallHandlingTui` | [CallHandlingTui.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/CallHandlingTui.xml) | Hidden/helper entry; enter through its parent action and inspect direct access. | COM-14, COM-18 |
| `/qapps/BasicComms/Settings/Calls` | [Calls.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Calls.xml) | Companions: [Calls.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Calls.tui.json), [Calls.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Calls.qvue). Authored text: `qvue`, `tui`. Declared modes: `vue,qvue,tui`. | COM-11, COM-14 |
| `/qapps/BasicComms/Settings/Chat` | [Chat.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Chat.xml) | Inspect the route and its visible controls through the activity. | COM-10 |
| `/qapps/BasicComms/Settings/ChatApps` | [ChatApps.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/ChatApps.xml) | Inspect the route and its visible controls through the activity. | COM-10 |
| `/qapps/BasicComms/Settings/Devices` | [Devices.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Devices.xml) | Companions: [Devices.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Devices.tui.json), [Devices.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Devices.qvue). Authored text: `qvue`, `tui`. Declared modes: `vue,qvue,tui`. | COM-09 |
| `/qapps/BasicComms/Settings/DevicesTui` | [DevicesTui.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/DevicesTui.xml) | Hidden/helper entry; enter through its parent action and inspect direct access. | COM-09, COM-18 |
| `/qapps/BasicComms/Settings/Identities` | [Identities.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Identities.xml) | Inspect the route and its visible controls through the activity. | COM-05 |
| `/qapps/BasicComms/Settings/Index` | [Index.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Index.xml) | Hidden/helper entry; enter through its parent action and inspect direct access. | COM-01 |
| `/qapps/BasicComms/Settings/MailAccounts` | [MailAccounts.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts.xml) | Default: `List`. | COM-02, COM-06 |
| `/qapps/BasicComms/Settings/OutOfOffice` | [OutOfOffice.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/OutOfOffice.xml) | Authored text: `qvt,html,html-print`, `tui`. Context: `emailAccountId`. | COM-05 |
| `/qapps/BasicComms/Settings/Phone` | [Phone.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Phone.xml) | Companions: [Phone.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Phone.qvue), [Phone.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Phone.tui.json). Authored text: `qvue`, `tui`. Declared modes: `vue,qvue,tui`. | COM-14 |
| `/qapps/BasicComms/Settings/PhoneDevices` | [PhoneDevices.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/PhoneDevices.xml) | Companions: [PhoneDevices.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Settings/PhoneDevices.tui.json), [PhoneDevices.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Settings/PhoneDevices.qvue). Authored text: `qvue`, `tui`. Declared modes: `vue,qvue,tui`. | COM-14 |
| `/qapps/BasicComms/Settings/PhoneDevicesTui` | [PhoneDevicesTui.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/PhoneDevicesTui.xml) | Hidden/helper entry; enter through its parent action and inspect direct access. | COM-14, COM-18 |
| `/qapps/BasicComms/Settings/PhoneTui` | [PhoneTui.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/PhoneTui.xml) | Hidden/helper entry; enter through its parent action and inspect direct access. | COM-14, COM-18 |
| `/qapps/BasicComms/Settings/Rules` | [Rules.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Rules.xml) | Companions: [Rules.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Rules.tui.json), [Rules.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Rules.qvue). Authored text: `qvue`, `tui`. Declared modes: `vue,qvue,tui`. | COM-05 |
| `/qapps/BasicComms/Settings/RulesTui` | [RulesTui.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/RulesTui.xml) | Hidden/helper entry; enter through its parent action and inspect direct access. | COM-05, COM-18 |
| `/qapps/BasicComms/Settings/TextBlocks` | [TextBlocks.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/TextBlocks.xml) | Context: `searchText`. | COM-05 |

### basic-comms: `BasicComms/Settings/MailAccounts`

| Route / surface | XML source | Default / variants / boundary | Activities |
| --- | --- | --- | --- |
| `/qapps/BasicComms/Settings/MailAccounts/Account` | [Account.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/Account.xml) | Authored text: `qvt`, `tui`. Hidden/helper entry; enter through its parent action and inspect direct access. Context: `emailAccountId`, `setup`, `fix`, `runTest`. | COM-02, COM-06 |
| `/qapps/BasicComms/Settings/MailAccounts/Add` | [Add.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/Add.xml) | Default: `Address`. Hidden/helper entry; enter through its parent action and inspect direct access. Context: `emailAccountId`. | COM-02 |
| `/qapps/BasicComms/Settings/MailAccounts/List` | [List.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/List.xml) | Authored text: `qvt`, `tui`. Hidden/helper entry; enter through its parent action and inspect direct access. | COM-02, COM-06 |
| `/qapps/BasicComms/Settings/MailAccounts/Removed` | [Removed.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/Removed.xml) | Companions: [Removed.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/Removed.tui.json), [Removed.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/Removed.qvue). Authored text: `qvue`, `tui`. Hidden/helper entry; enter through its parent action and inspect direct access. Declared modes: `vue,qvue,tui`. | COM-06 |
| `/qapps/BasicComms/Settings/MailAccounts/SignIn` | [SignIn.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/SignIn.xml) | Companions: [SignIn.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/SignIn.tui.json), [SignIn.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/SignIn.qvue). Authored text: `qvue`, `tui`. Hidden/helper entry; enter through its parent action and inspect direct access. Declared modes: `vue,qvue,tui`. | COM-02 |
| `/qapps/BasicComms/Settings/MailAccounts/SyncProgress` | [SyncProgress.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/SyncProgress.xml) | Companions: [SyncProgress.tui.json](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/SyncProgress.tui.json), [SyncProgress.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/SyncProgress.qvue). Authored text: `qvue`, `tui`. Hidden/helper entry; enter through its parent action and inspect direct access. Declared modes: `vue,qvue,tui`. | COM-02, COM-06 |

### basic-comms: `BasicComms/Settings/MailAccounts/Add`

| Route / surface | XML source | Default / variants / boundary | Activities |
| --- | --- | --- | --- |
| `/qapps/BasicComms/Settings/MailAccounts/Add/Address` | [Address.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/Add/Address.xml) | Context: `emailAccountId`, `emailAddress`, `displayName`, `accountKindEnumId`, `delivery`, `fresh`. | COM-02 |
| `/qapps/BasicComms/Settings/MailAccounts/Add/Connect` | [Connect.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/Add/Connect.xml) | Authored text: `qvt`, `tui`. Context: `emailAccountId`, `emailAddress`, `displayName`, `accountKindEnumId`, `storeKind`, `storeSecurity`, `storeHost`, `storePort`, `smtpHost`, `smtpPort`, `smtpSecurity`, `mailUsername`, `smtpUsername`, `source`, `oauthProvider`, `delivery`. | COM-02 |
| `/qapps/BasicComms/Settings/MailAccounts/Add/Finish` | [Finish.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/Add/Finish.xml) | Context: `emailAccountId`. | COM-02 |
| `/qapps/BasicComms/Settings/MailAccounts/Add/Options` | [Options.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/Add/Options.xml) | Context: `emailAccountId`. | COM-02 |
| `/qapps/BasicComms/Settings/MailAccounts/Add/Test` | [Test.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/Add/Test.xml) | Authored text: `qvt`, `tui`. Context: `emailAccountId`. | COM-02 |

### basic-comms: `roots`

| Route / surface | XML source | Default / variants / boundary | Activities |
| --- | --- | --- | --- |
| `/qapps/BasicComms` | [BasicComms.xml](../runtime/components/base/basic-comms/screen/BasicComms.xml) | Default: `Inbox`. | COM-01, COM-18 |
| `/call/<token> (public)` | [CallGuest.xml](../runtime/components/base/basic-comms/screen/CallGuest.xml) | Companions: [CallGuest.qvue](../runtime/components/base/basic-comms/screen/CallGuest.qvue). Authored text: `qvue`, `tui`. Hidden/helper entry; enter through its parent action and inspect direct access. Declared modes: `vue,qvue,tui`. | COM-13 |

### Embedded surfaces, dialogs, outputs and reconciliation

| Supporting surface | Activity / inspection |
| --- | --- |
| Inbox/Mail QVue: accounts/folders/labels/views, threads/search/saved searches, trust/block/unsubscribe/invite, record/file actions | COM-01/03; no BOSS-only records assumed |
| Compose QVue: recipient chips, identities/text blocks, rich body, attachment upload/Files picker, draft/schedule/cancel/send | COM-04; chunked upload and pending send are separate states |
| [UploadTransitions.xml](../runtime/components/base/basic-comms/template/UploadTransitions.xml) and [FilePickerTransitions.xml](../runtime/components/base/basic-comms/template/FilePickerTransitions.xml) | COM-04/08/18; upload status/chunks and provider folder/search/selection in the current account/room; interrupted and refused helper requests |
| MessageDetail body/attachments/resend/downloadEml and Mail/Compose TUI helpers | COM-03/04/18; actual bytes and truthful terminal content/edit limits |
| MailAccounts wizard, sign-in dialog/status, sync progress, Account server/options/folder/member forms, Removed list | COM-02/06; hosted delivery versus remote sync distinctions |
| Identities, Rules QVue/test/reorder/run and RulesTui, OutOfOffice and TextBlocks | COM-05; stored user policy and delayed job behavior |
| Chat QVue room/thread/message menus, mentions/reactions/pins/polls/search/forward/files, membership/bridge/encryption settings | COM-07–09; interactive states beyond a single XML route |
| [ChatPanel.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Panel/ChatPanel.qvue), served by Panel/Chat: unread/mention ordering, New message people picker, Mark all read, compact room, Back/Open in Chat | COM-07; inspect tray and quick-create mounts, reopen persistence and push refresh without losing the open room |
| Devices QVue/TUI, recent-auth dialog, key backup/settings, ChatApps/XMPP app password | COM-09/10; no key/secret evidence leaks |
| Chat preferences, DND hours/presets/default application and unread notifications | COM-10; date-sensitive job and per-room settings |
| Calls root signaling transitions and Call QVue/TUI, ring bar, encryption/device notices, hold/transfer/add/merge, captions and consent | COM-11/12/16; actual supported controls/capabilities only |
| [DialerTransitions.xml](../runtime/components/base/basic-comms/template/DialerTransitions.xml) shared search/data/dial | COM-12/18; full page and tray act on the intended identity/number with the same refusal boundary |
| Settings/Calls browser-local microphone/camera/speaker, Test/Cancel/Stop, ringtone and startup choices | COM-11; these settings belong to this browser, unlike server-side phone routing and SIP devices |
| Dialer and Panel/Dialer, Panel/Chat, call-history filters/links | COM-07/12; shared shell owns mounting/focus, this plan owns content/actions |
| Guest public page/lobby/admission, Phone/PhoneDevices, CallHandling rules/lists | COM-13/14; System owns trunks/numbers/fraud/emergency settings |
| Queues agent status, voicemail folders/detail/audio/transcription, recording player/delete | COM-15/16; authored terminal twins and download/playback boundaries |
| Desktop bundled Inbox/Compose/Chat/Call/Dialer offline copy, outbox and conflict UI | COM-17; conditional host branch, not another native installation project |

Prior chat TUI, device/encryption, successful provider/media and deep settings gaps remain explicit. BasicComms is
usable independently; missing BOSS providers are an expected boundary. Generic rendered success is never counted as
message delivery, key recovery or live audio/video.

## 4. End-to-end activities

Use visible controls and inspect intermediate states, confirmation and the resulting data/output. Unless narrowed
below, each activity has Material light/dark, actual supported TUI and a brief Standard/output branch. Select narrow
and keyboard checks where layout/interaction differs. Record each unattempted branch in §6; a service call or render
alone does not complete the activity. Names beginning `review.` are fixture proposals, not shipped accounts.

### COM-01 — Start from the right inbox and account

- **Actor/start:** Ordinary Comms user with two accounts, unread mail/chat/calls and no-data counterpart.
- **Objective/steps:** Open BasicComms default Inbox → switch account/folder/view → Home → follow unread/recent
  item → Settings index → return; open tray panel and return to original selection.
- **Expected:** Default Inbox, Home summaries and selected account agree; counts and destination scope are
  understandable; no-provider options are truthful.
- **Recovery:** No account, inaccessible recent item, unavailable source and filter-empty state leave a useful
  next action.
- **Screens/modes:** BasicComms/Home/Inbox/Mail, Settings/Index and tray entry; browser/TUI/Standard and narrow
  navigation.

### COM-02 — Set up and verify a mail account

- **Actor/start:** Account owner with hosted-address capability where needed; local mail/OAuth fixture, invalid
  credentials and ordinary non-holder.
- **Objective/steps:** MailAccounts/List → Add Address → Connect → Options → Test → Finish → Account →
  SyncProgress → Inbox; inspect SignIn/status and hosted versus remote options.
- **Expected:** Each step explains what is saved/tested; sender/store identity and account ownership remain
  clear; hosted delivery is not labelled remote synchronization.
- **Recovery:** Bad address/password/provider, failed test, canceled/previous step, delayed callback, duplicate
  finish and unavailable sync retain an appropriate non-secret draft.
- **Screens/modes:** All Add steps, Account, SignIn, SyncProgress and List; browser/TUI/Standard supported flow,
  narrow wizard; no real provider.

### COM-03 — Triage a thread and inspect its original evidence

- **Actor/start:** Mailbox member with threaded/unread messages, attachment and calendar invitation fixtures.
- **Objective/steps:** Mail → search/filter → open thread/message → mark/read/archive/move/label as offered →
  save search → reset → MessageDetail inspect/download EML/attachment → reply entry → return; exercise
  trust/block/unsubscribe/invite controls on local messages.
- **Expected:** Thread/message identity and folder/read state agree; reset clears intended scope;
  attachments/EML match selection and actions retain current account.
- **Recovery:** No matches, missing body/file, forbidden mailbox, refused action and stale selected thread
  retain understandable state and independent messages.
- **Screens/modes:** Mail QVue/MailTui, MessageDetail, folder/label/saved-search dialogs; actual output bytes
  and TUI/Standard content.

### COM-04 — Compose, recover and send a message once

- **Actor/start:** Sender and restricted shared-account member; local capture and recipients, text block,
  attachments and existing draft.
- **Objective/steps:** Compose → choose identity/recipients → write rich body → add upload/Files attachment →
  save draft → navigate/reopen → revise → send or schedule then cancel → inspect sent/delivery and captured
  content.
- **Expected:** Recipient chips, sender and attachment list match bytes delivered; saved snapshot versus later
  dirty edits is clear; queued/sent/failure status is accurate and retry preserves operation identity.
- **Recovery:** Invalid recipient, upload failure, stale draft, network interruption, canceled send/discard and
  lost send permission keep recoverable content without duplicate delivery.
- **Screens/modes:** Compose/ComposeTui, Mail/MessageDetail, text block/file picker and pending-send controls;
  browser keyboard/390, supported TUI/Standard and captured MIME.

### COM-05 — Make personal mail policy work for its consumer

- **Actor/start:** Account owner with two identities, reusable text, ordered rules and date-relative
  out-of-office window.
- **Objective/steps:** Settings/Identities set default → TextBlocks edit → Compose consume → Rules
  create/test/reorder/enable → apply to local incoming messages → OutOfOffice save → inspect captured reply →
  turn off.
- **Expected:** Default identity and text are predictable; rule order/test result and applied effect agree;
  auto-reply scope/window are clear and do not loop.
- **Recovery:** Invalid rule, no test matches, failed action, canceled delete, expired window and denied
  shared-account change retain prior settings and name errors.
- **Screens/modes:** Identities, TextBlocks, Rules/RulesTui, OutOfOffice and consumers; actual TUI/Standard
  limits, no blanking of unsupported rich fields.

### COM-06 — Manage a shared mailbox without losing ownership

- **Actor/start:** Owner, read member, send member and outsider; separate disposable mailbox with retained mail.
- **Objective/steps:** Account → options/folders/members → add/change member permission → member reads/sends
  valid fixture → pause/resume/sync/import local mail → leave/remove account → inspect Removed list and eligible
  cleanup.
- **Expected:** Ownership, membership and stored messages are distinct; leaving shared access is not deleting
  everyone’s mailbox; sync progress and removal explain retained versus deleted data.
- **Recovery:** Stale member, unauthorized send/manage, failed sync/import, canceled removal and removed account
  deep link leave safe evidence and no foreign content.
- **Screens/modes:** Account, List, SyncProgress, Removed and Mail; browser/TUI/Standard, removal after
  dependent mail activities.

### COM-07 — Carry a conversation across rooms and threads

- **Compact-panel branch:** open the tray's Chat tab and the quick-create Chat message dialog; choose one or several
  people, cancel/reopen/start, inspect unread/mention ordering, enter a compact room/thread, and use Back/Open in Chat.
  A push refresh or tray reopen must retain the intended room; a quick-create dialog must start in its declared new
  message context. Inspect keyboard focus and the 400px room's overlay panes, not only the full Chat page.
- **Actor/start:** Two ordinary participants and outsider; DM/private/public room plus thread, poll and message
  fixtures.
- **Objective/steps:** Chat → create/find/join room → send/reply/thread → react/pin/poll → edit/redact own
  message → search → forward to permitted room → mark read → open Panel/Chat and return.
- **Expected:** Room, author/thread and unread state remain clear; forwarded content names its origin; actions
  affect the selected message and membership controls what is readable.
- **Recovery:** No room, invalid message, failed send, revoked membership, canceled redact and delayed old-room
  response preserve draft/selection without leaking another room.
- **Screens/modes:** Chat QVue/ChatTui, message/room menus and Panel/Chat; keyboard entry to actions, narrow
  popup layout and actual terminal supported operations.

### COM-08 — Share files and maintain room membership or bridge context

- **Actor/start:** Room manager/member, read-only counterpart and local bridge/file-provider fixture.
- **Objective/steps:** Room settings → add/remove member/role → notification/bridge choice →
  upload/preview/download file → thread attachment → supported record/file action → inspect bridge result →
  return to room.
- **Expected:** File audience follows room rights; bridge mapping is distinguishable from membership;
  record-provider absence is explained without showing unusable BOSS actions.
- **Recovery:** Bad/large upload, missing file/provider, forbidden role, ended bridge and failed delivery
  preserve independent content and disclose no private file.
- **Screens/modes:** Chat membership/files/bridge dialogs and transitions; AI-18 owns System bridge recovery,
  actual bytes/TUI delegation.

### COM-09 — Recover encrypted chat and device trust

- **Actor/start:** Two encrypted-room users plus a new/revoked device and outsider; local key backup/recovery
  fixture.
- **Objective/steps:** Settings/Devices → inspect/rename → establish verification/key settings → open encrypted
  room → send/read → new device recovery → recent-auth revoke device → recheck room access; inspect
  verified-only/call-encryption choices.
- **Expected:** Device identity/trust and inability to decrypt are explicit; successful recovery actually reads
  intended messages; keys and recovery material stay out of evidence.
- **Recovery:** Wrong recovery material, missing keys, refused recent-auth, revoked device and unavailable
  crypto assets retain content securely and explain next steps.
- **Screens/modes:** Devices/DevicesTui, Chat encryption dialogs, ChatKeys/ReAuth support; browser crypto and
  truthful terminal/device-management limits.

### COM-10 — Set chat availability and external app access

- **Actor/start:** Ordinary user with room overrides, DND window/presets and local XMPP client fixture.
- **Objective/steps:** Settings/Chat → set defaults/DND/preset → apply eligible default → observe room
  notification → ChatApps create app password → local client sign-in → revoke → retry.
- **Expected:** Personal and room settings are distinct; DND dates and notification outcome agree; app password
  is shown once and revocation is observable.
- **Recovery:** Invalid window, unavailable job/client, canceled apply, wrong password and ended app access
  leave clear state without affecting unrelated sessions.
- **Screens/modes:** Chat, ChatApps and notification consumer; local fixture only, browser/TUI/Standard, no
  stored secret screenshots.

### COM-11 — Answer and manage a direct media call

- **Encrypted-call branch:** History → New call → End-to-end encrypted → select local participants → answer in
  their browsers → inspect encryption/unverified-device indicators → join with the selected third participant → leave
  and verify remaining media after key rotation → callback from History. Compare the verified-only device setting
  from COM-09 and an unsupported browser/missing-key failure. Calls must not downgrade to plain media; recording,
  captions, phones and anonymous guests are unavailable for this call type. Observe actual received media, not only
  the encrypted badge or rendered call controls.
- **Device-settings branch:** first open Settings/Calls, select microphone/camera/speaker and startup choices,
  start/cancel/stop the device test, then reload and compare a second browser. Choices persist only in their browser;
  denied permission, an unplugged device, leaving during the permission prompt and late media completion release
  the test stream and explain the failure. TUI/Standard must describe the browser-only device controls honestly.
- **Actor/start:** Two local browser participants with rtc/media permission and third participant for eligible
  actions.
- **Objective/steps:** History/New call → ring bar → answer → Call inspect participants/devices →
  mute/video/share/captions as offered → add/merge or leave → History inspect outcome.
- **Expected:** Actual local media and participant state agree; active, ringing, declined and ended states are
  distinguishable; leaving versus ending has clear effect.
- **Recovery:** Denied media, unavailable device, busy/declined/unanswered call, disconnect and failed join
  retain usable controls and truthful history.
- **Screens/modes:** Calls root/Call/CallTui, History, ring bar; browser media evidence and TUI
  control/delegation, fake devices only.

### COM-12 — Dial and transfer using the selected identity

- **Actor/start:** Permitted caller, denied caller and local SIP counterparts; valid test number and caller ID,
  active call.
- **Objective/steps:** Dialer or Panel/Dialer → choose identity/number → call → hold/resume → DTMF → choose
  transfer target → consult/complete or cancel → History callback/text entry.
- **Expected:** Number, caller identity and transfer target remain visible; cancel returns to original call;
  transfer/merge and separate call outcomes are distinct.
- **Recovery:** Invalid/forbidden number, policy/fraud refusal, failed transfer, unavailable SIP and stale
  active call cannot act on another call.
- **Screens/modes:** Dialer/DialerTui, Panel/Dialer, Call and History; AI-16 owns policy/configuration, local
  endpoints and supported modes.

### COM-13 — Invite and admit a bounded guest

- **Actor/start:** Call owner, anonymous guest and participant; local call link with expiry/revocation.
- **Objective/steps:** History create/open link → anonymous CallGuest enters name/waits → owner admit/deny →
  verify two-way media → remove/leave → revoke link → revisit.
- **Expected:** Guest state, host consent and participant identity are clear; public page reveals only its call;
  link creation is distinct from admission.
- **Recovery:** Expired/revoked token, denied lobby, duplicate join, missing media and disconnect recover
  without joining an unrelated call.
- **Screens/modes:** History link controls, /call/<token>, CallGuest transitions and Call participant UI;
  browser-only media with shared public-shell inspection.

### COM-14 — Configure a phone and call handling then observe routing

- **Actor/start:** User with phone rights, local device and caller; System-provisioned policy from AI-16/17.
- **Objective/steps:** Settings/Phone → notices/PIN/greeting → PhoneDevices add/rotate password → local
  registration → CallHandling rules/lists/order → incoming call → observe selected outcome → revoke device.
- **Expected:** Personal handling, administrative number routing and device credentials are distinct;
  greeting/PIN/device identity and actual call behavior agree.
- **Recovery:** Invalid PIN/rule, failed greeting upload, unknown caller, revoked device and canceled delete
  preserve working settings and safe credentials.
- **Screens/modes:** Phone/PhoneTui, PhoneDevices/twin, CallHandling/twin, Settings/Calls; local SIP only,
  TUI/Standard limitations explicit.

### COM-15 — Work a queue and resolve voicemail

- **Actor/start:** Local queue agent and caller; open/closed availability and voicemail with audio/transcription
  states.
- **Objective/steps:** Calls/Queues set availability → receive queue call → unanswered path to voicemail →
  History filter folders/heard → Voicemail play/mark/retry transcript → callback → delete/restore/trash.
- **Expected:** Queue availability affects routing; voicemail identity/audio/heard state agree; transcription
  pending/failed is distinct from no message; filter reset is complete.
- **Recovery:** No agents, failed media/transcript, missing audio, canceled delete, unauthorized mailbox and
  stale message keep other messages usable.
- **Screens/modes:** Queues, History, Voicemail/VoicemailTui and Phone settings; actual local audio/download,
  TUI supported management.

### COM-16 — Record with consent and inspect retained media

- **Actor/start:** Participants in recordable local call plus separate encrypted call; local recorder and
  disposable recording.
- **Objective/steps:** Call request/start recording → participants inspect consent → pause/resume/stop →
  Recordings open/play/download → inspect history → delete selected recording; attempt recording on encrypted
  call.
- **Expected:** Consent and active recording are explicit to participants; retained media belongs to selected
  session; unsupported encrypted recording is refused clearly.
- **Recovery:** Consent withdrawn, backend unavailable, interrupted recording, missing file and canceled delete
  preserve accurate state and access boundaries.
- **Screens/modes:** Call recording/caption controls, Recordings/RecordingsTui; actual media bytes, browser
  success and terminal truthful fallback.
- **Playback branch:** In Recordings, switch between periods created by pause/resume, seek and synchronize audio,
  camera and screen tracks; inspect a gap/missing segment and each offered segment download. Changing the selected
  recording must stop the previous media. Repeat read/delete as the recorder, call host and unrelated participant:
  playback rights and recorder-only deletion are distinct. Include a guest consent notice via COM-13 where enabled.

### COM-17 — Recover host-only queued work and conflicts

- **Actor/start:** Conditional local desktop host with bundled Comms/offline store; two devices editing a
  disposable draft/message.
- **Objective/steps:** Go offline → draft/send/change message → inspect outbox/pending/failed state → reconnect
  → observe delivery → create remote conflict → retain/copy/resolve draft → reopen online.
- **Expected:** Queued work is not called delivered; conflict recovery preserves the user's content and correct
  account; completed operations are not repeated on reconnect.
- **Recovery:** Lost connection during acknowledgment, revoked access, failed send, missing cached thread and
  canceled conflict resolution leave explicit recoverable state.
- **Screens/modes:** Desktop-bundled Inbox/Compose/Chat/Call/Dialer sync surfaces; if host unavailable mark
  blocked, not covered by web render or ShellSync fixture alone.

### COM-18 — Reconcile private content, helpers and mode limits

- **Actor/start:** Owner/member/outsider and no-Comms user with earlier valid message/room/call/file IDs.
- **Objective/steps:** Inspect all remaining inventory entries; pair valid owner actions/downloads with
  unauthorized direct helper requests; follow System account/bridge/voice issue → Comms consumer → return; check
  authored terminal twins.
- **Expected:** Private content stays outside unauthorized responses and bytes; each helper/dialog/mode has a
  recorded outcome; cross-app record identity survives.
- **Recovery:** Lost membership, missing provider, unsupported media/editor and removed account remain explicit
  partial/blocked branches.
- **Screens/modes:** All app/settings/helper/token routes; no addon mounts or duplicate full System/shared-shell
  walkthroughs.

## 5. Existing checks and future verification

This is an available-test map, not a results ledger. Read assertions and suite setup before selecting a run; static
shape checks, offline component fixtures, live browser walks and service rules provide different evidence.

| Component / suite | Existing specs | Coverage and limits |
| --- | --- | --- |
| basic-comms / server | [BasicComms](../runtime/components/base/basic-comms/test/BasicComms.spec.js), [BasicCommsInbox](../runtime/components/base/basic-comms/test/BasicCommsInbox.spec.js), [BasicCommsComposeRef](../runtime/components/base/basic-comms/test/BasicCommsComposeRef.spec.js), [BasicCommsFiles](../runtime/components/base/basic-comms/test/BasicCommsFiles.spec.js), [BasicCommsSync](../runtime/components/base/basic-comms/test/BasicCommsSync.spec.js), [BasicCommsTexts](../runtime/components/base/basic-comms/test/BasicCommsTexts.spec.js), [HostedMailAddress](../runtime/components/base/basic-comms/test/HostedMailAddress.spec.js) | Screen/service rules for mail, files, sync and texts/hosted addressing; no full account-provider walk. |
| basic-comms / server | [BasicCommsChat](../runtime/components/base/basic-comms/test/BasicCommsChat.spec.js), [BasicCommsChatChanges](../runtime/components/base/basic-comms/test/BasicCommsChatChanges.spec.js), [BasicCommsEncrypted](../runtime/components/base/basic-comms/test/BasicCommsEncrypted.spec.js), [ChatReach](../runtime/components/base/basic-comms/test/ChatReach.spec.js), [BasicCommsBridges](../runtime/components/base/basic-comms/test/BasicCommsBridges.spec.js) | Chat/change/encryption/reach/bridge rules; actual two-user interaction remains separate. |
| basic-comms / server | [BasicCommsCalls](../runtime/components/base/basic-comms/test/BasicCommsCalls.spec.js), [CallClientFixtures](../runtime/components/base/basic-comms/test/CallClientFixtures.spec.js), [CryptoClientFixtures](../runtime/components/base/basic-comms/test/CryptoClientFixtures.spec.js) | Call behavior and fixture preparation; setup does not establish media success. |
| basic-comms / client | [CryptoFlow](../runtime/components/base/basic-comms/test/client/CryptoFlow.spec.js), [ShellSync](../runtime/components/base/basic-comms/test/client/ShellSync.spec.js) | Existing crypto flow and offline shell synchronization states; inspect suite mode and feature prerequisites. |
| basic-comms / acceptance client | [CallFlow](../runtime/components/base/basic-comms/test/acceptance/client/CallFlow.spec.js), [CallGuestFlow](../runtime/components/base/basic-comms/test/acceptance/client/CallGuestFlow.spec.js), [EncryptedCallFlow](../runtime/components/base/basic-comms/test/acceptance/client/EncryptedCallFlow.spec.js), [EncryptedChatFlow](../runtime/components/base/basic-comms/test/acceptance/client/EncryptedChatFlow.spec.js) | Local multi-browser media/guest/encrypted journeys; do not infer coverage of every SIP/provider/settings branch. |
| framework / server | [ChatKeyBackup](../runtime/components/base/framework/test/ChatKeyBackup.spec.js), [SipDevice](../runtime/components/base/framework/test/SipDevice.spec.js), [Voicemail](../runtime/components/base/framework/test/Voicemail.spec.js), [Voice](../runtime/components/base/framework/test/Voice.spec.js), [RecentAuth](../runtime/components/base/framework/test/RecentAuth.spec.js) | Key backup, phone/device/voicemail/policy and recent-auth rules; UI recovery still pending. |
| framework / server | [WebPush](../runtime/components/base/framework/test/WebPush.spec.js), [PushDevice](../runtime/components/base/framework/test/PushDevice.spec.js), [CallEncryption](../runtime/components/base/framework/test/CallEncryption.spec.js) | Web Push subscriptions and their failure rule, the phone's push registration and call ring, and the no-downgrade rule of encrypted calls. A chat message is not pushed, so nothing covers that. |

Future acceptance candidates: **BasicCommsMailWalk** (COM-01–06), **BasicCommsChatWalk** (COM-07/08/10),
**BasicCommsDeviceRecoveryWalk** (COM-09), **BasicCommsPhoneWalk** (COM-12/14/15),
**BasicCommsRecordingWalk** (COM-16) and **BasicCommsAccessWalk** (COM-18). Extend the existing call/guest/encrypted
walks for overlap; do not duplicate their full scenarios. COM-17 extends existing host/sync fixtures only when that
host is available. Phone width and complete TUI/access walks belong in acceptance; no regression screen sweep.

Limits found in the plan's source audit (COM-P01):
- The client test kit sets a viewport and runs two users, and has no touch emulation
  (`crates/moqui-host/src/test_client/browser.rs:689` sends `mobile: false`). Evidence of a long press or a swipe
  needs touch events the spec makes itself, or a real phone; a right-click is not that evidence.
- [ShellSync](../runtime/components/base/basic-comms/test/client/ShellSync.spec.js) with [ShellSync.page.js](../runtime/components/base/basic-comms/test/client/pages/ShellSync.page.js) is the existing
  harness that loads the bundled shell screens with a fake host. `pages/ShellComms.page.js` and
  `pages/ShellCalls.page.js` beside it have no spec.

Follow the [verification policy](ui-review-shared-gallery.md#verification-policy-for-later-execution). Proposed
walk names above describe future acceptance work, not tests created or authorized to run by this document. Keep
focused bug/rule checks in regression and reuse existing sweeps/walks instead of adding duplicates.

## 6. Coverage, findings and running record

### Activity coverage ledger

Statuses: **pending**, **inspected**, **exercised** (pass/fail/partial named separately), **blocked**, **deferred**
(with reason). Existing tests and the archived review do not advance these statuses. Every branch is pending until
execution records it; “exercised” never implies that all modes and recovery paths passed.

The [COM-B10 recheck](#com-b10--current-build-recheck-2026-11-25) supplements the activity branches and evidence below.

| Activity | Status | Outcome / remaining branches | Evidence / findings |
| --- | --- | --- | --- |
| COM-01 — Start from the right inbox and account | exercised — partial | B01/B06 empty entry and account setup navigation; B06 populated hosted account, unified/account folders, unread counter, saved-search recall and Sent with administrator fixture. B07 ordinary B/C shared-account Inbox and read/send boundaries. Other accounts and alternate modes pending. | COM-B01/B06/B07; B06 04, 06, 13–16, 19; B07 14–20 |
| COM-02 — Set up and verify a mail account | exercised — partial | B08 owner created/activated a second Shared, delivered-here account through the wizard with no remote credentials. B06 ordinary B hosted-address refusal; existing administrator Address → Connect → Test (no remote sign-in) → Options → Finish → activated Account. Local SMTP sink attached separately as fixture setup. Narrow-holder positive blocked by grant approval review; external IMAP/POP/OAuth, transport setup/test, duplicate Finish/cancel/back and other modes pending. | COM-B01/B06/B08; B06 01–04; B08 25–27 |
| COM-03 — Triage a thread and inspect its original evidence | exercised — partial | B09 label/create/apply/remove, custom-folder move, snooze refusal/preset/Undo, Spam/Not spam, Trash/Move to Inbox, block/unblock, mailto unsubscribe and framework-only invitation display; original triage fixture restored. B08 restored an incidental snooze through Undo and cleared the new rule flag; this is supporting recovery evidence, not the full snooze walk. B06 three imported messages grouped into two conversations; expansion/body/header/source and attachment bytes; no-match/advanced search, saved search/reset/recall, mark unread/filter/read, archive/Undo. EML/Print links return 404 through absent Comms mount. B07 read member can read/mark read, but active Archive refuses; owner bulk-unflags rule fixtures. Remote-image trust, automatic snooze wake-up/jobs, invitation-provider responses, URL/one-click unsubscribe, multi-row mixed outcomes and remaining modes pending. | COM-B06–B09; COM-UI-025–029; COM-UI-016/019/021; B06 05–08, 13–14; B07 15–16, 24 |
| COM-04 — Compose, recover and send a message once | exercised — partial | B09 Reply all → saved/reopened draft → capture; original-message Forward with copied attachment; curl upload/remove/chunk resume and capture/hash comparison; Save to Files → Attach from Files → reopened draft, selected 390 layout. B08 text-block button insertion and saved unsent draft worked; slash opens the picker without focusing its search field (COM-UI-023). B06 administrator reply, quote, pop-out/close, autosave and Drafts reopen; send/Undo/resend captured once; new-message missing/invalid-recipient recovery, schedule dialog cancel, To/Bcc capture and Sent; 390px composer inspection. Bcc-only refused. B07 alias/signature and ordinary shared sender captured; open draft refused after send-right downgrade, retained for owner after membership removal. Fast-entry commitment needs repeat; UI upload progress/cancel, large/failed/inline files, plain-text conversion, quote removal, reply-signature placement, conflict/offline/provider failure, scheduled delivery and other modes pending. | COM-B01/B06–B09; COM-UI-028/029; COM-UI-017–019/021; B07 11, 17, 25 |
| COM-05 — Make personal mail policy work for its consumer | exercised — partial | B09 sender block confirmation canceled then applied; Rules/Blocked senders → confirmed Unblock, list cleared. Future delivery filtering not exercised. B08 private/group text blocks create/search/edit-cancel/share/unshare and compose insertion; actual inbound ordered rules/stop; invalid, future, active and expired OOO windows with captured delivery and restored blank dates. B07 alias/default/reply-to/signature → captured compose; rule preview/no-match/cancel, automatic inbound flag and manual run; OOO required-body refusal, contacts/internal audiences, repeated/automated sender suppression, distinct internal body and turn-off. No-hook contacts audience replies to unknown outsider. Reply signature placement, rich/plain/long or duplicate blocks and cached sharing changes, invalid/failed rule actions, blocked-sender automatic delivery/re-blocking, natural date boundaries/DST/apply-all, provider failures and other modes pending. | COM-B07–B09; COM-UI-020/022–024; B07 01–13, 22–23, 26–27 |
| COM-06 — Manage a shared mailbox without losing ownership | exercised — partial | B08 approved ordinary manager renamed the account, hit shared-to-personal refusal and removed own access; owner removed a separate populated gateway account with mail retained, checked Removed/deep-link/SMTP refusal and canceled purge. B06 import/duplicate detection. B07 owner converts fixture to Shared, adds read and send members; read/send UI, downgrade refusal, leave cancel/confirm, former-member deep link and owner removal of C; retained draft and owner mailbox remain. Manager account-wide removal/owner transfer/last-owner, shared policy editing, remote pause/resume/sync, record-linked retention/permanent purge and other modes pending. | COM-B08; COM-B06/B07; COM-UI-021/022/024; B07 14–25 |
| COM-07 — Carry a conversation across rooms and threads | exercised — partial | B02/B03 persistence, DM picker, delivery/read clearing, replies/edit/pins/search/thread draft. B04 copy text/link, forward with comment, reaction add/remove/expanded picker, unread-from-message, edit cancel, delete confirm/cancel, poll create/two votes/close cancel+confirm. Membership in COM-08. Remaining branches include destructive delete submission, reaction-person disclosure, forward cancel/refusal, advanced polls, actual touch, native/host, dark and TUI. | COM-B02–B04; COM-UI-002/003/005–008 |
| COM-08 — Share files and maintain room membership or bridge context | exercised — partial | B04 ordinary private-group owner/member, promotion/demotion, remove/re-add, last-owner succession and role restoration; populated All/Pictures, image viewer/Show in chat, curl upload/download and revoked/restored byte access. Two attachments on one event expose a limit=1 cursor defect. UI upload/progress/cancel, large/failed files, other media, three-person role competition, public/record/bridge/encrypted rooms and other modes pending. | COM-B03/B04; COM-UI-009/010 |
| COM-09 — Recover encrypted chat and device trust | exercised — partial | B05 plain→encrypted presentation, two-user encrypted exchange, new-device missing-key state, rename, verification request/accept/cancel, stalled emoji comparison, backup recent-auth cancel/success, invalid-key refusal and successful second-device history recovery, verified-only exclusion, rotation/remove confirmations canceled. Actual revocation/start-over, verified completion/mismatch/QR, encrypted files/calls, outsider helpers and remaining modes pending. | COM-B02/B05; COM-UI-001/004/011–014 |
| COM-10 — Set chat availability and external app access | exercised — partial | B05 save/reload notification defaults, preview/sound/receipt flags; bulk apply cancel/confirm with two-room result; room mute/unmute; DND incomplete-input refusal, overnight interval save/clear with zone. Preferences restored. Actual push/audio, new-room inheritance, direct-message exclusion comparison, read-marker wire privacy, DND job timing/presets, ChatApps/XMPP and other modes pending. | COM-B05; COM-UI-015 |
| COM-11 — Answer and manage a direct media call | exercised — partial | Both parties received audio and video on the direct path. Browser checks covered device transfer, waiting and hang-up. Physical-device and other recovery branches remain open. | COM-B11 |
| COM-12 — Dial and transfer using the selected identity | exercised — partial | COM-B14 follows both phone transfers into the receiving browser and History. Earlier walk. History reported that phone calls were unavailable on this fixture. Remaining steps and recovery branches are open. | COM-B14, COM-B13. COM-B11 |
| COM-13 — Invite and admit a bounded guest | exercised — partial | Anonymous visitor waited, was admitted, exchanged media, left and got an unavailable page after revocation. Expiry, denial and restricted controls remain open. | COM-B11 |
| COM-14 — Configure a phone and call handling then observe routing | exercised — partial | COM-B14 follows Do Not Disturb to a new voicemail in History. Earlier walk. Opened /qapps/system/Voice/Phones as John Doe. Visible controls included Collapse section. | COM-B14, COM-B13. COM-B11; entry-COM-14.json |
| COM-15 — Work a queue and resolve voicemail | exercised — partial | COM-B14 follows one caller through both agents to mailbox playback. Earlier walk. My queues explained the unassigned agent state. Remaining steps and recovery branches are open. | COM-B14, COM-B13. COM-B11 |
| COM-16 — Record with consent and inspect retained media | exercised — partial | COM-B14 checks retained bytes and owner playback. Earlier walk. At 390×844 the Recordings screen identified its audience and displayed the empty state. Remaining steps and recovery branches are open. | COM-B14, COM-B13. COM-B11 |
| COM-17 — Recover host-only queued work and conflicts | deferred | The browser and TUI fixtures have no native desktop offline store. Host queue reconciliation needs two desktop stores and an offline/reconnect cycle. | COM-B11 |
| COM-18 — Reconcile private content, helpers and mode limits | exercised — partial | B09 owner attachment downloads matched source/captured hashes; ordinary B without account membership received Attachment not found (HTTP 500), no bytes. B08 group text-block visibility/unshare and outsider absence of the removed owner-only mailbox; temporary manager self-removal restored denial. B03 nonmember private-room refusal/recovery and author actions. B04 removed member lost the open Files pane/room list entry; stale permalink, files list and text/image byte requests refused; re-add restored access. B07 shared mail downgrade/leave/removal boundaries exercised. No-Comms identity, wider helper/byte matrix, encrypted/record/bridge boundaries, remaining variants/output modes pending. | COM-B03/B04/B07–B09; COM-UI-007/021 |

### Findings register

Use `COM-UI-001` onward. P1 blocks work or essential understanding; P2 causes substantial friction or misleading
presentation; P3 is a localized refinement. Label evidence as observed behavior, static suspicion or design judgment.

For this round’s observations see [COM-B10](#com-b10--current-build-recheck-2026-11-25). For the refinement dispositions see [P1 and P2](#com-r02--p1-and-p2-dispositions) and
[P3](#com-r03--p3-audit-and-implementation-plan). The original rows below retain the evidence, earlier
decisions and outstanding walk scenarios.

| ID / severity | Actor, activity step, route, mode / viewport | Reproduction and impact | Evidence / owning layer | State / correction / retest |
| --- | --- | --- | --- | --- |
| COM-UI-001 / P2 | **Observed UI / design judgment**; john.doe; COM-09/18; plain private room `/qapps/BasicComms/Chat?chatRoomId=100000`; Material light, 390×844 | Created with Encrypted off. Header and introductory area show closed padlocks, but no visible explanation that this room is server-readable. The icon represents private membership, yet resembles encryption assurance. Revise the §6.2 label design to distinguish membership privacy from E2EE and explain the plain private/DM state. No encryption failure is alleged. | B02 `02-phone-room.{jpg,txt}`, `06-room-return.jpg`; [Chat.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Chat.qvue) `ROOM_ICONS.CrtPrivate` (234), header's sealed-only Encrypted chip (789), room icon (1283). [Proposal §6](archive/Comms-Messaging.md#6-e2ee-policy). | **Fixed `fdd1ab597` (Comms-Messaging phase 3):** a lock means end-to-end encrypted only (`moqui.chat.e2eeLabel`): the header, the rail and the home list show it for an encrypted room, with a check when every device is verified; a private room's type icon is people; a plain private room or direct chat has the open lock and the plain banner under its header and at its start; SMS and bridged rooms have their own; the review (`1de64af65`) took the lock off New room's Private, the not-available state, Mail's private mailbox, list and closed thread, and Remove the PIN, and shows the label in the members pane and Room settings for every room. Regression: WebrootChat (the label's rules), BasicCommsChat (the terminal's line). Retest: the acceptance walk ChatLabels (390×844 and 1280×800, passed once), and B02 on a real phone. **Fix planned: Comms-Messaging §6.1 rule 6 and §6.2, phase 3** (a lock means E2EE only; a private room gets a people icon; a plain private or direct room gets its banner). Source adds: the home list's icon map has no phone-room icon (`ChatPanel.qvue:153`). Open; priority provisional. Plain state observed only; encrypted/bridge/SMS states pending. |
| COM-UI-002 / P3 | **Observed UI**; john.doe; COM-07; same room and `thread=2`; Material light, 390×844 | Phone Send is a fixed circular 40px button, but full-page stacked Chat keeps both icon and Send text. Text/icon overflow the control; measured client width 40px versus scroll width 48px. Apply the proposal's compact composer consistently to stacked and compact modes while retaining an accessible Send name. | B02 `02-phone-room.jpg`, `05-send-geometry.json`, `06-room-return.jpg`; [Chat.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Chat.qvue) label conditional (580) tests compact only; [WebrootVue.qvt.css](../runtime/components/base/webroot/screen/webroot/css/WebrootVue.qvt.css) phone send sizing (722). | **Fixed `82affc535` (COM-R01):** Send is icon-only wherever the room has bubbles, still named Send. Regression: ShellSync. Retest: native keyboard geometry. **Fix planned: Comms-Messaging §2.2 step 5, phase 0.** Open; no fix/retest. Sending worked; B03 `06-two-user-phone.jpg` also shows the cramped Send control. Native keyboard geometry and other widths pending. |
| COM-UI-003 / P2 | **Proposal revision / source reconciliation**; COM-07/18; Comms-Messaging §1–2, no live native-app claim | Rebase “card home/no bubbles/no long press” and rewrite tasks on a built/partial/missing inventory. Current code has bubble selection, a 450ms long-press handler/context menu, home FAB/maximized picker and direct mobile-home rendering. Review existing flows before component extraction; preserve full Chat, compact tray and host-home distinctions and 640/1024 boundaries. | B02 verifies own bubble and right-click sheet, not physical long press/native home. [Chat.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Chat.qvue) 160, 1300–1302, 1925–1949, 2613; [ChatPanel.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Panel/ChatPanel.qvue) 100–137; [Root.qvue](../crates/moqui-desktop/shell/screens/Root.qvue) 27, 154–156. | **Plan revised 2026-11-16** (Comms-Messaging §1, §2; build in phases 1, 6, 7). §1 is now a Built / Partial / Planned inventory, and the component extraction step is dropped: `ChatPanel.qvue:290` already loads `chat-room` from Chat.qvue, and a plain `.js` file with templates would not render in the shell. Source adds: the phone layout came from PR #203 (`42cfd1895`, `817f28020`, `e8211842d`, `d7cec81dc`, `6e1a799fb`, 15:22–15:50 on 2026-11-16), after the proposal was written (`560813878`, 15:00) and before PR #202 merged it; a third threshold, `sideOverlay` under 900px (`Chat.qvue:1303`); a room row's swipe right pins and swipe left archives (`ChatPanel.qvue:56-60`), kept as built by the user's decision. Earlier note: Open plan revision; not a newly observed missing-feature defect. B03 verifies two-user bubbles, full phone picker cancellation/start, keyboard reaction and existing Files All/Pictures. B04 adds existing forward/comment, expanded fixed reaction grid, polls, populated All/Pictures and image viewer/Show in chat. Searchable/category/recent emoji, physical touch, host home and proposed Links/Voice/Reactions remain separate work. Preserve destination/focus checks for the room and nested-pane Back controls, both currently named Back. |
| COM-UI-004 / P1 | **Proposal revision / policy conflict**; COM-11; Comms-Messaging §6.1.4 | Consent-to-fallback wording conflicts with current required-encryption refusal and permanently bound call encryption. Preserve refusal for required E2EE; any separately permitted plain call must be an explicit new action, not a downgrade. Resolve wording before implementation, including unsupported devices and existing plain calls. | [CallServices.xml](../runtime/components/base/framework/service/org/moqui/call/CallServices.xml) 48–66; [Calls.js](../runtime/components/base/framework/service/org/moqui/call/Calls.js) 719–722, 749–753. [Proposal §6](archive/Comms-Messaging.md#6-e2ee-policy). | **Built `fdd1ab597` (Comms-Messaging phase 3):** `roomRequiresE2ee` is true for an encrypted room, direct ones too, so every call there and its links' meetings are end to end; Room settings show the calls' setting on and fixed, and `set#RoomCallEncryption` refuses to turn it off; a direct room is still refused the setting and a plain one keeps the per-call choice; `callNotEncrypted`, `unsupportedClient`, `noCryptoDevice` stay; Chat's call in an encrypted room asks `requireE2ee`, so a browser that cannot encrypt is refused before anyone rings (`1de64af65`). Regression: CallEncryption (framework). Retest: an encrypted room's call in a media walk (EncryptedCallFlow, phase 4). **Plan revised 2026-11-16; decided by the user** (Comms-Messaging §6.1 rule 4, §19.1; build in phase 3): every call in an encrypted room is E2EE, direct rooms included; no fallback; a plain call only from a plain room. Source adds: `roomRequiresE2ee` reads only `callE2eeRequired`, never the room's `encrypted` flag (`Calls.js:599-602`), and `set#RoomCallEncryption` refuses a direct room (`Calls.js:634`), so the rule needs that server change. Earlier note: Open design decision; priority applies to the proposed change, not an observed runtime security defect. Current no-downgrade criterion retained; no media walk performed. **2026-11-22:** CallEncryption passed on the rebuilt framework, including encrypted direct rooms and unsupported-client refusal. The media walk remains separate. |
| COM-UI-005 / P2 | **Proposal revision / data design**; COM-07/08; Comms-Messaging §5.2 | A global activity cursor cannot use a room-local event sequence as its chronological boundary. Reactions ordered by newest reaction likewise need more than the target-message sequence. Specify stable ordering, composite/opaque cursor and tie-breakers, including equal timestamps, multiple rooms, later reactions to old messages and concurrent updates; then define UI load-more/recovery expectations. | [ChatEntities.xml](../runtime/components/base/framework/entity/ChatEntities.xml) 151–167 defines per-room event sequence/composite key. Proposed RoomLinks, RoomReactions and ChatActivity services were not found in current implementation. [Proposal §5](archive/Comms-Messaging.md#5-details-tabs-and-new-services). | **Plan revised 2026-11-16** (Comms-Messaging §5.2; build in phases 2 and 7): one paging rule for every list service; `find#ChatActivity` reads a new `ChatUserActivity` row written at send time, with one opaque cursor of date, room, event and kind; `find#RoomReactions` pages by the newest reaction's own sequence. Source adds: `ChatLinkPreview` is a URL cache with no room or event, and a message's previews (three at most, no image) are in `ChatEvent.linkPreviewJson`, so `find#RoomLinks` gets a new `ChatEventLink` entity and no image; `ChatEventMention` has no date. Earlier note: Open proposal correction; no existing pagination failure observed. Focused cursor regressions later, full scrolling/access journeys in acceptance. |
| COM-UI-006 / P3 | **Proposal revision / shared ownership**; COM-07 and SH-12; Comms-Messaging §3 | Integrate room quick-switching with the existing shell palette, or specify an explicitly scoped shortcut. Do not add a competing global Ctrl/Cmd+K listener. Define editor exceptions, search context, keyboard selection and focus return. | [WebrootVue.qvt.js](../runtime/components/base/webroot/screen/webroot/js/WebrootVue.qvt.js) 10007–10010 owns Mod+K; [BasicComms.xml](../runtime/components/base/basic-comms/screen/BasicComms.xml) already registers Chat rooms palette source. [Shared/Gallery](ui-review-shared-gallery.md), [proposal §3](archive/Comms-Messaging.md#3-desktop-gaps). | **Built 2026-11-17** (Comms-Messaging phase 8): no second Ctrl+K and no key of Chat's own; the comms app's Chat rooms lead the shell palette with no `#` while Comms is the current app (the current app's prefixed sources, `palette.leadGroups`), and Enter typed with the text waits for their answer; the source adds people with no direct chat (choosing one starts it) and phone-number rooms; the desktop and mobile shell (`Root.qvue`) has the same palette (Search, Mod+K through `moqui.keymap`); keyboard selection, focus into the input and closing on a choice are the palette's; acceptance `ChatPalette` (web) and `ChatDesktop` (shell). Editor exceptions stay the keymap's (`notInEditor`). **Plan revised 2026-11-16** (Comms-Messaging §3, §19.1; build in phase 8): no second Ctrl+K; chat adds people and phone rooms to its palette source. Source adds: the desktop and mobile shell (`Root.qvue`) has no palette at all, and `search#PaletteRooms` finds no person the user has no room with. Bringing the palette to that shell is shared with Shared/Gallery. Earlier note: Open design handoff; no shortcut collision observed because proposed handler is not implemented. |
| COM-UI-007 / P2 | **Observed UI / source-confirmed inconsistency**; calls.client.b; COM-07/18; full Chat and Create → Chat message compact picker, room 100051; Material light, 1024×900 | The same conversation's latest message displays **12:41 AM** in full Chat and **6:41 PM** in the compact conversation list, without a zone explanation. Inconsistent chronology impedes recognizing the latest exchange. Reconcile formatting with the configured user locale/time zone and add that contract to proposal §2's shared components; do not assume the full-page zone itself is wrong. | B03 `18-compact-picker.{txt,jpg}`; [Chat.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Chat.qvue) 250–268 uses `moqui.l10n` zoned helpers; [ChatPanel.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Panel/ChatPanel.qvue) 155–162 uses browser-default Date formatting. [QvtConfig.js](../runtime/components/base/webroot/screen/includes/QvtConfig.js) 76 supplies the user zone. | **Fixed `82affc535` (COM-R01):** one set of time helpers in `moqui.chat`, used by Chat, the chat panel and the shell's Root. Regression: WebrootChat and ShellSync (Los Angeles and Berlin). Retest: a walk with a user zone other than the browser's. **Fix planned: Comms-Messaging §2.2 step 1, phase 0** (one set of time helpers in `moqui.chat`). Source adds: the shell's `when` (`Root.qvue:428`) uses the browser's zone too; the compact list never shows a year, and its six-day test counts milliseconds, not calendar days (`ChatPanel.qvue:155-163`). Open; no fix/retest. Later verify an explicitly configured zone different from the browser, midnight/date boundaries and full/compact/host lists. |
| COM-UI-008 / P2 | **Proposal revision / status semantics**; COM-07; Comms-Messaging §4 Info; ordinary B/C live chat | Define the proposed Sent/Delivered/Read Info contract before building it. Existing member read positions support a read indicator, not proof of per-device delivery. Specify unavailable versus unknown delivery, receipt preferences/privacy, threads and external bridge acknowledgements; do not infer delivery solely from `lastReadEventSeq`. Preserve the distinction between a member's latest read position and a complete per-message recipient list. | B03 `05-c-reaction-read.txt`, `06-two-user-phone.jpg` show the current reader avatar; [Chat.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Chat.qvue) `readersBySeq` 1332–1346 maps each other member to the latest loaded message at/before their read position, honors `prefs.readReceipts`; `threadItems` 1349 omits reader indicators. Current action sheet has no Info action. Proposal §4 adds it. | **Fixed `acc6d1b66` (Comms-Messaging phase 6):** the message menus have Info, which reads the message again (`timeline?eventSeq=`) and says only what the server knows (`moqui.chat.messageInfo`): Sent with its time; Delivered only for a message that went out on a bridge, per network from its delivery row (taken, the network's receipt, sending, not delivered with the error, may not have arrived); Read by from the members' read markers at or after it, with "and N more". A member with receipts off is not listed, and a viewer with receipts off sees no names; it says so, never "not read". A thread shows Sent and Delivered only, and delivery to a member's devices is never claimed. The terminal has Info per message. Regression: WebrootChat (the rules), ShellSync (read again), BasicCommsBridges (the terminal). Retest: a bridged room with a real network's receipts and two users with receipts on and off. **Plan revised 2026-11-16** (Comms-Messaging §4 Info; build in phase 6): Sent is the stored event; Delivered shows only for a bridged message, from its delivery row; Read by comes from read markers and is hidden where either side has receipts off; delivery to a member's device is never claimed; a thread shows no Read by. Earlier note: Open design revision, not an observed delivery failure. Decide status/privacy semantics and evidence sources; later use focused rule regressions and multi-user/device acceptance scenarios. |
| COM-UI-009 / P2 | **Observed UI / design judgment**; calls.client.b owner and calls.client.c member; COM-08; room 100102; Material light, 1280×720 owner / 390×844 successor | Last owner B chose Leave. Confirmation explained lost messages and public-room rejoining but did not disclose ownership succession or identify C. After Leave, C automatically became owner; the event read “Calls Client B made Calls Client C an owner.” The continuity policy works, but the departing owner cannot assess the control transfer from its confirmation, and the event suggests a deliberate role change. Add last-owner consequences, intended successor and automatic-succession wording to proposal §5 People and membership flows; keep service authorization authoritative if membership changes while confirming. | B04 `16-owner-leave-warning.txt`, `17-successor-owner.{txt,jpg}`; [Chat.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Chat.qvue) `leave()` 2455–2462; [ChatServices.xml](../runtime/components/base/framework/service/org/moqui/chat/ChatServices.xml) `remove#Member` 1783–1835 selects the longest-standing moderator, else member. | **Fixed `82affc535` (COM-R01):** Leave names the heir; the succession event has `automatic` and no `byUserId` and reads "C became an owner when B left". Regression: chat_tests `the_last_owner_leaving_passes_the_room_on_automatically`, ShellSync. Retest: the B04 walk. **Fix planned: Comms-Messaging §5.1 People, phase 0** (the confirmation names the successor; the event reads as automatic). Open; no fix/retest. Actual B→C succession observed, then B owner/C member restored. Multi-candidate selection and concurrent changes remain pending; not an unauthorized promotion finding. |
| COM-UI-010 / P2 | **Observed HTTP defect / UI-supporting verification**; calls.client.c, COM-08; `/apps/BasicComms/Chat/files`; room 100102/event 5, two attachments | `limit=1` returns only attachment 100000 and `nextBeforeEventSeq=5`; following that cursor returns no files. A `limit=30` request returns both 100000 and 100001. Thus a single message exceeding the page limit loses its remaining files from traversal. Source slices to the limit and cannot move a partial final message to the next page when that message is the entire page. Resolve the whole-message page contract or use an attachment-aware cursor before proposal §5 expands Media/Files/Voice. Also specify mixed image/video ordering and MIME exclusions; one prefix filter is not the proposed combined Media query. | B04 `22-file-pagination.json`; [ChatServices.xml](../runtime/components/base/framework/service/org/moqui/chat/ChatServices.xml) `find#RoomFiles` 3492–3537; [Chat.xml](../runtime/components/base/basic-comms/screen/BasicComms/Chat.xml) `files` 107–114; [Chat.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Chat.qvue) 2305 currently requests 30. | **Fixed `82affc535` (COM-R01):** whole-message pages for `find#RoomFiles`; a date and root cursor for `find#RoomThreads`. Regression: chat_tests `the_files_and_the_threads_of_a_room_are_listed`. Retest: the B04 limit=1 traversal. **Fix planned: Comms-Messaging §5.2 paging rule, phase 0.** Source confirms the cause (`ChatServices.xml:3530-3537`: when the cut message is the whole page, the page keeps its first file and the cursor skips the rest). It applies to any message with more files than `limit`. Redacted messages are left out after the cut, so a page can come back short. Static, not observed: `find#RoomThreads` pages by a strict earlier-than on `threadLastDate` (`ChatServices.xml:2195`), so threads with an equal date at a page end are skipped. Open; no fix/retest. Actual HTTP traversal omission at supported limit=1, **not** a missing tile observed in the default 30-item UI. Later add a focused same-message page-boundary regression; full multi-page/mixed-media/revocation walks belong in acceptance. |
| COM-UI-011 / P3 | **Observed UI**; calls.client.b; COM-09; encrypted room 100153, Material light 1280×720 | Header offers Search in the room, opens a normal search field and accepts a query, then reports “An encrypted room is not searched on the server.” Creation already explains this limitation, but the consumer invites an unsupported operation without guidance until submission. Explain/disable this path in the encrypted pane, or explicitly label a separately implemented local search. Proposal §6.4–6.5 must preserve the server refusal and make the local-search decision visible. | B05 `04-encrypted-search-refusal.txt`; [Chat.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Chat.qvue) header/search pane; [ChatServices.xml](../runtime/components/base/framework/service/org/moqui/chat/ChatServices.xml) search refusal at 4042. | **Fixed `82affc535` (COM-R01):** the search pane of an encrypted room says it is not searched, its field is off and it asks nothing. Regression: ShellSync. Retest: B05 room 100153. **Fix planned: Comms-Messaging §6.2, phase 0.** Open; no fix/retest. No server search or plaintext leakage occurred; local encrypted search is not claimed implemented. |
| COM-UI-012 / P1 | **Observed blocked workflow; candidate cause from source**; calls.client.b on two browser origins/devices; COM-09; Settings/Devices, Material light 1280×720 | Primary Verify → secondary Accept → primary Compare emoji removes the comparison choices on both devices but never shows emoji or Match/Differ; only Cancel remains. The other device stays Not verified. Observed through subsequent independent actions (over a minute), then canceled. Verification cannot complete through this path. Make intermediate states, timeout/retry and both sides' required protocol steps explicit before proposal §6 relies on verified-device labels/defaults. | B05 `08-verification-stalled-primary.{txt,jpg}`, `09-verification-stalled-secondary.txt`; [Devices.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Devices.qvue) verification controls; [WebrootCrypto.js](../runtime/components/base/webroot/screen/webroot/js/WebrootCrypto.js) `refreshVerifications`/`verificationNow` 1160–1187, 1227–1258. Adapter accepts the verification request and starts SAS but exposes no receiver SAS acceptance step; bundled SDK `Sas.accept()` returns an outgoing request. This is a candidate cause, not a fixed/proven diagnosis. | **Fixed `82affc535` (COM-R01):** cause confirmed: nothing called `Sas.accept()` on the device that did not start the comparison. It now does; the page syncs every 5 s while a flow is open; My devices shows waiting, time left, the reason and Try again. Regression: CryptoFlow (two devices of one user, same seven emoji, both verified; fails without the fix; since phase 12 also the new device receiving the backup key after the comparison). **Retested 2026-11-17 (Comms-Messaging phase 12)** by a one-off client spec, not kept, against a served test server: two Chromium pages of calls.client.b, each a browser context of its own with its own device, on one origin, clicking My devices' buttons: Verify, Accept, Compare emoji, the same seven emoji on both, They match on both, Verified on both and the device's Verified badge; then a second comparison whose They differ ended it on both. Not retested: QR (no camera in the test browser), two origins, and an opposite-direction request sent while the other page navigates. **2026-11-22:** both CryptoFlow features passed on the rebuilt optimized binary, including the two-device emoji comparison and backup-key transfer. The debug run passed the assertions but exceeded the 15-second spec budget. |
| COM-UI-013 / P2 | **Observed UI / design judgment**; B sender, C unverified recipient; COM-09; encrypted room 100153, Material light 1280×720 | With B's verified-only setting on, event 5 appears normally sent for B but C receives the generic missing-key/restore-or-wait placeholder. No sender warning identifies that the recipient cannot read this message under the selected trust policy. The confidentiality restriction works; its delivery consequence is hidden. Proposal §6 needs a clear excluded/unverified-device state and an actionable verification route, distinct from missing backup/history. Do not label this as a failed encryption safeguard or infer successful delivery from the sent bubble. | B05 `14-verified-only-recipient.txt`, `15-verified-only-sender.txt`; [WebrootCrypto.js](../runtime/components/base/webroot/screen/webroot/js/WebrootCrypto.js) 861–903 rotates the session and selects `onlyTrustedDevices`; Chat's missing-key UI supplies generic recovery guidance. | **Fixed `1de64af65` (Comms-Messaging phase 3 and its review; first built `fdd1ab597`, whose Verify led only to My devices, where another person cannot be verified):** the sender's browser notes the devices "only verified devices" left out (`moqui.crypto.leftOut`), kept per account, and the sent message says who cannot read it, with Verify; Verify (Members, the banner, that line) verifies the other person by emoji in Chat (the to-device SAS/QR flow, `m-chat-verification`), and with cross-signing their identity; the recipient's placeholder says the sender has not verified this device and how to verify each other, when its key came withheld (`m.room_key.withheld`, `m.unverified`), not the restore-from-backup text. Regression: WebrootChat (the texts, the withheld code, people's checks, the kept notes). Retest: EncryptedChatFlow (acceptance, passed once: verified-only, and john.doe verifying b by emoji to the label's check), and B05 in browsers. **Fix planned: Comms-Messaging §6.2, phase 3.** Open; no fix/retest. C could read earlier post-setup messages, not this new restricted one. Same-user B-device verification is not proof of cross-user C trust. Setting restored off; no claim that already restricted event 5 became readable. |
| COM-UI-014 / P2 | **Observed responsive layout**; B secondary device; COM-09; `/qapps/BasicComms/Settings/Devices`, Material light 390×844 | My devices expands to **907px document width** in a 390px viewport. Explanations and backup/device actions run off the right edge, requiring horizontal scrolling for the recovery workflow. Stack backup controls/device actions, wrap key/identity text and bound child widths; include My devices in proposal §2/§6's phone recovery criteria. | B05 `16-devices-phone.{jpg,txt}`, DOM geometry recorded in batch; [Devices.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Settings/Devices.qvue) root column, backup `row ... no-wrap` and device list/action row. Those are owning layout surfaces, not a measured single-element root-cause claim. | **Fixed `82affc535` (COM-R01):** cause: the page's Quasar `column` wraps, so a long browser name set its width. It no longer wraps; key text breaks and a device's actions sit under it on a phone. Checked at 390×844 by a probe page (document 390 px). **Retested 2026-11-17 (Comms-Messaging phase 12)** by a one-off client spec, not kept: My devices at 390 × 844 in headless Chromium with a 100-character device name, in light and in dark (the colour scheme emulated and Quasar's dark mode): the document is 390 px wide and each device's actions sit under it; the screenshots were looked at. Not retested: the on-screen keyboard, a real Android phone (§18.4) and the TUI. |
| COM-UI-015 / P2 | **Proposal revision / current-state and delivery contract**; COM-10; Comms-Messaging §7 | Reconcile “DND applied by the client only”: current `apply_ChatDndHours` is a server job every five minutes, changing/restoring status in the user's zone while respecting manual changes. This does not implement the proposed durable push hold/summary. Keep presence scheduling, popup/sound suppression, persisted mention delivery and new push scheduling separate. Replace “never missed/already read must not ring” absolutes with explicit queue/expiry/retry/read-race outcomes; an app acknowledgment is not proof the person read a message. Preserve room/default/direct-message precedence and encrypted/no-preview privacy across each path. | B05 saved preferences and overnight hours/zone, with scheduled jobs deliberately disabled; [BasicCommsSetupData.xml](../runtime/components/base/basic-comms/data/BasicCommsSetupData.xml) 27–31; [ChatScreenServices.xml](../runtime/components/base/basic-comms/service/org/moqui/comms/ChatScreenServices.xml) `apply#DndHours` 212 onward; [ChatServices.xml](../runtime/components/base/framework/service/org/moqui/chat/ChatServices.xml) `notify#Mention` 1550 onward omits summaries for encrypted rooms or preview opt-out. | **Plan revised 2026-11-16; mute decided by the user** (Comms-Messaging §7.1, §7.2, §19.1; build in phase 2): §7.1 states the DND job and that no server path reads the status before a push; §7.2 rule 8 replaces the absolutes with what is promised and what happens to a push that cannot be sent; an acknowledgement means the device got the push; mute keeps its built meaning (it notifies as Mentions, `ChatEntities.xml:107`). Source adds COM-UI-030–032. Earlier note: Open proposal revision. No push provider, closed-app/OS notification, scheduled DND transition or provider delivery result observed. Future acceptance covers those scenarios; focused rule regressions cover preference precedence/privacy and scheduling decisions. |
| COM-UI-016 / P2 | **Observed UI links / HTTP failure**; john.doe, own hosted account 100102; COM-03; MessageDetail, Material light 1280×720 | Print or view source opens the correct BasicComms message detail, but its Download .eml and Print links target `/apps/Comms/Inbox/MessageDetail`, absent in the framework-only runtime. Both return 404; the attachment link uses BasicComms and returns the correct 33 bytes. Derive both outputs from the owning app mount; preserve message identity and authorization through exports and printing. | B06 `07-message-detail.txt`, `08-eml.response`, `08-print.response`, `08-attachment.response`; [MessageDetail.xml](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/MessageDetail.xml) 103–104 hard-code Comms. | **Fixed `5f4787d0f` (COM-R01):** `.eml` and Print are the screen's own links (`downloadEml`, `.` with `renderMode=html-print`); under `/qapps` html-print renders the print page. Regression: BasicCommsInbox source check. Retest: print rendering in a walk. **Not in Comms-Messaging: a mail fix for this review's refinement pass.** Open; no fix/retest. Observed link targets followed with curl per transfer preference; print rendering itself was not reached. Do not count an addon-mounted success as standalone coverage. |
| COM-UI-017 / P3 | **Observed validation feedback**; john.doe; COM-04; Inbox compose window, Material light 1280×720 | Sending a draft with `invalid-recipient` shows “Not an email address: invalid-recipient” twice in one notification. The subject/body survive and correcting the recipient permits sending. Consolidate duplicate validation messages without hiding independent errors or clearing the draft. | B06 `12-invalid-recipient.txt`; [Compose.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Compose.qvue) send/error handling, [ComposeServices.xml](../runtime/components/base/basic-comms/service/org/moqui/comms/ComposeServices.xml) send/save delegation and [EmailClientServices.xml](../runtime/components/base/framework/service/org/moqui/mail/EmailClientServices.xml) 3533–3536 recipient validation. Owning error propagation layer requires triage; no root cause asserted. | **Fixed `5f4787d0f`, mr-boss `cc929f2d` (COM-R01):** cause: the strict save added its thrown text to the errors `popErrors` brought back. Regression: BasicCommsInbox reads the error list (one entry; fails without the fix). **Not in Comms-Messaging: a mail fix for this review's refinement pass.** Open; no fix/retest. Missing-recipient refusal also preserved content. No malformed-address delivery occurred. |
| COM-UI-018 / P2 | **Observed behavior / design judgment**; john.doe; COM-04; compose window with an explicit Bcc chip and empty To, Material light 390×844 | Send refuses a Bcc-only message with “Add a recipient in To,” although the composer accepts Bcc and its client gate permits any nonempty To/Cc/Bcc collection. A sender cannot use only hidden recipients through this path. Decide and align the contract: support Bcc-only sends with an appropriate visible header, or explain the To requirement before submission. Preserve envelope privacy either way. | B06 `17-phone-compose.{jpg,txt}`, `18-bcc-only-refusal.txt`, `15-capture-summary.json`, `19-final-sent.txt`; [Compose.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Compose.qvue) 979–983 accepts any recipient collection; [EmailClientServices.xml](../runtime/components/base/framework/service/org/moqui/mail/EmailClientServices.xml) 3533 requires `toAddresses`. | **Fixed `5f4787d0f` (COM-R01), decided: allow Bcc-only.** To header `undisclosed-recipients:;`, envelope from the recipients, no Bcc header. Regression: moqui-mail `a_message_to_bcc_only_says_undisclosed_recipients`, `drafts_send_now_scheduled_held_and_failed`. Retest: a captured send. **Not in Comms-Messaging: a mail decision and fix for this review's refinement pass.** Open; no fix/retest. Adding a To recipient succeeded: the sink received both envelope recipients, no Bcc MIME header; the sender's Sent view retained Bcc. This is not a disclosure finding. |
| COM-UI-019 / P2 | **Proposal revision / preserve mail semantics in the unified app**; COM-01–04/18; Comms-Messaging §1–2/6–7 and the network-room design | Add the existing email workflows to the built baseline and regression-preservation criteria: account/identity and folder scope, email threading, To/Cc/Bcc, quoted reply, drafts, undo-send hold, saved search, EML/attachment/print outputs and truthful sent/failed state. Phone chat redesign must retain these mail-specific tasks and mount-independent output links. Distinguish account activation, imported history, SMTP acceptance and recipient delivery/read; hosted setup's no-sign-in Test is not a gateway readiness test. Chat E2EE/defaults and read receipts must not imply that ordinary email is encrypted end-to-end or read by its recipient. | B06 hosted wizard and local mail walk; [Comms-Messaging.md](archive/Comms-Messaging.md) §1 built baseline is chat/calls-oriented; [Mail.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Mail.qvue), [Compose.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Compose.qvue), [Finish.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/Add/Finish.xml). | **Plan revised 2026-11-16** (Comms-Messaging §1 Mail row, §6.1 rule 7, §18.2 “Mail stays working”, §19.1): the mail workflows are in the built inventory; mail never shows a chat E2EE label; a phase that changes shared code runs the mail specs; mail stays in the Inbox, and a person's latest mail thread shows as a line on their direct chat's row (decided 2026-11-16, §19.1). **Rule 7 built 2026-11-17** (phase 8): the mail line on a person's direct chat row (Chat's rail and the phone's home) says "Email is not end-to-end encrypted" (`moqui.chat.e2eeLabel` `mail` state), shows no lock and opens the thread in the Inbox; only mail the user may read (`find#DirectChatMail`). Earlier note: Open proposal revision; no proposal/application edits. Include framework-only and addon mounts in future acceptance, captured MIME/envelope checks, provider-failure recovery and ordinary/restricted actors. Keep focused rule/bug regressions separate from full walks. |
| COM-UI-020 / P1 | **Observed behavior / audience mismatch**; john.doe, account 100102; COM-05; Settings/OutOfOffice, Material light 1280×720; local SMTP only | Select **My contacts and people inside the organization** with no contacts hook installed, save On, then deliver mail from an unknown external address. The local sink captures a public automatic reply to that outsider. The selected audience silently behaves like Everyone for external senders, potentially disclosing an away message beyond the intended audience. Make unavailable contact classification explicit and resolve the fallback conservatively; never silently widen the selected audience. | B07 `06-ooo-outsider.json`, `10-ooo-contacts-enabled.{txt,jpg}`, `11-capture-summary.json`; [EmailClientServices.xml](../runtime/components/base/framework/service/org/moqui/mail/EmailClientServices.xml) `filter#ContactAddresses` explicitly defines null/no hook as all senders; `send#OutOfOfficeReplies` leaves `contacts` null and permits outsiders. [OutOfOffice.xml](../runtime/components/base/basic-comms/screen/BasicComms/Settings/OutOfOffice.xml) caption does not explain this fallback; its introductory comment instead says no hook means internal only. | **Fixed `d34cc6645` (COM-R01), decided: people inside only.** With no contact hook (or no owner) no outside sender counts as a contact; the screen says no address book is installed. Regression: moqui-mail `the_automatic_reply_goes_to_its_audience`, BasicComms OOO feature. Retest: the B07 outsider capture. **Not in Comms-Messaging: a mail fix for this review's refinement pass. Recommended first and on its own (P1).** The original B07 SMTP capture predates the correction. All content synthetic and captured locally; no real disclosure. Internal-only correctly suppressed a separate outsider. Hook-present/failing/empty results and organization-domain classification require later coverage. Priority reflects the audience/privacy mismatch, not an authorization bypass. **2026-11-22:** the_automatic_reply_goes_to_its_audience passed. With no hook, only the internal sender received a reply among two external senders and one internal sender. The original B07 capture was not repeated. |
| COM-UI-021 / P2 | **Observed capability/feedback mismatch**; ordinary B read member and C downgraded sender; COM-03/04/06; Inbox/Mail and open composer, Material light 1280×720 | A read member sees an active Archive action; clicking returns “You may not change the mail of email account 100102.” The reading pane correctly explains no-send access. Separately, downgrade C from Read and send to Read while a saved composer is open: Send remains available with its alias selected, then refuses “Choose a mail account to send from.” Align mutation controls with account capabilities and explain a permission change with a recovery route while preserving the draft. | B07 `15-readonly-archive-refusal.txt`, `16-readonly-message.txt`, `17-revoked-send.txt`, `25-retained-draft.txt`; [Mail.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Mail.qvue) row/selection actions versus `thread.canSend`; [ComposeServices.xml](../runtime/components/base/basic-comms/service/org/moqui/comms/ComposeServices.xml) `get#Identities` excludes accounts without canSend, send reports missing identity; [Compose.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Compose.qvue) owns open-composer feedback. | **Fixed `5f4787d0f`, mr-boss `cc929f2d` (COM-R01):** Mail shows only Mark read and unread where the account may only be read, and refuses the rest from keys and swipes; a send after a downgrade says "You can no longer send from …" and Compose keeps the From. Regression: BasicCommsInbox. Retest: the B07 downgrade walk. **Not in Comms-Messaging: a mail fix for this review's refinement pass.** Open; no fix/retest. Server refused both mutations; no revoked-send MIME was captured. C could send before downgrade. After removal C's refreshed Inbox was empty; owner retained the unsent draft. Do not characterize this as an access-control failure. |
| COM-UI-022 / P2 | **Proposal revision / mail policy and shared capabilities**; COM-05/06; Comms-Messaging §1–2/6–7 and unified/network-room design | Extend COM-UI-019's preservation criteria to account-scoped identities/reply-to/signatures, ordered server rules with explicit preview versus run scope, automatic-reply audiences and shared mailbox capabilities. Specify who owns shared policy and whose contacts classify senders; missing/failed classification must not silently broaden a promised audience. Keep mail OOO distinct from chat presence/DND or push suppression. A mail read member may mark read but may not archive or send; stale roles need clear draft-preserving recovery. Do not transplant chat membership/receipt semantics into shared mail. | B07 identity/rule/OOO consumers and ordinary shared users; [BasicEntities.xml](../runtime/components/base/framework/entity/BasicEntities.xml) EmailAccountUser EapRead/EapSend/EapManage; [MailSettingsServices.xml](../runtime/components/base/basic-comms/service/org/moqui/comms/MailSettingsServices.xml), [EmailClientServices.xml](../runtime/components/base/framework/service/org/moqui/mail/EmailClientServices.xml), [proposal](archive/Comms-Messaging.md). | **Plan revised 2026-11-16** (Comms-Messaging §1 Mail row, §18.2, §19.1), with COM-UI-019. The shared-mailbox rights and the automatic-reply audience stay mail's own rules; the plan moves no chat membership or receipt rule into mail. Earlier note: Open design handoff; no proposal/application edits. Future acceptance combines identity → incoming rule → audience-specific captured reply → shared role change/leave. Focused regressions cover audience fallback and capability/error contracts; full flows remain in acceptance. |
| COM-UI-023 / P2 | **Observed UI / keyboard focus**; john.doe, COM-04/05; Inbox/Compose rich editor; Material light 1280×720 | Type `/` at a word start: the text-block menu opens, but focus lands on its popup container rather than **Find a text block**. Typing `b08reply` then leaves the search blank; the body retains `/`. Explicitly clicking the search field makes matching and insertion work, including removal of the pending slash. Focus search when opened, preserve the insertion point, contain shortcuts and return focus predictably after selection/cancel. | B08 `05-slash-repeat.{txt,jpg}`; [Compose.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Compose.qvue) menu/search (142–145), `insertBlock` (945–960), `onEditorKeyup` (964–970). Reproduced with separate open/type steps; menu has no explicit search focus. | **Fixed `5f4787d0f` (COM-R01):** the search has the focus when the menu opens; the block goes where the `/` was; Esc returns to the editor; Enter takes the first match. Regression: BasicCommsInbox source check. Retest: the B08 keyboard walk. **Not in Comms-Messaging: a mail fix for this review's refinement pass.** Source confirms (COM-P01): nothing focuses the menu's search field when `onEditorKeyup` opens it (Compose.qvue 964–970, 142–145). Open; no fix/retest. Earlier fast typing also opened Snooze, but that shortcut interaction was not reliably reproduced and is not a separate confirmed defect. Later stale automation selected a snooze; it was undone, not attributed to typing. Focused keyboard regression after a fix; full compose walk in acceptance. |
| COM-UI-024 / P2 | **Proposal revision / reusable text, automation and mailbox lifecycle**; COM-02/04–06/18; Comms-Messaging §1–2/7 and unified/network-room design | Preserve existing private/group text blocks, insertion-point and keyboard behavior; explicitly design rich/plain conversion and stale sharing-cache behavior. Keep ordered server rules and stop semantics, preview/run scope, and scheduled/active/ended automatic replies with user-zone windows; mail OOO is distinct from chat presence/DND/push. Distinguish mail owner/Manage/read/send from room roles, leaving from account-wide removal, and retained records from restorable trash. Define pending draft disposition and gateway versus remote-copy promises before unifying navigation. | B08 actual block sharing/insertion, order/stop delivery, date-window capture and mailbox lifecycle; [Compose.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Compose.qvue), [MailSettingsServices.xml](../runtime/components/base/basic-comms/service/org/moqui/comms/MailSettingsServices.xml), [Removed.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Settings/MailAccounts/Removed.qvue), [proposal](archive/Comms-Messaging.md). Named empty blocks are accepted; decide whether this is useful rather than assuming body-required validation. Removed offers permanent deletion, not Restore. | **Plan revised 2026-11-16** (Comms-Messaging §1 Mail row and §18.2 “Mail stays working”), with COM-UI-019/022: text blocks, ordered rules with stop, automatic replies with a time window and the mailbox lifecycle are in the built inventory; the plan keeps mail rights apart from room roles, an automatic reply apart from chat Do not disturb, and a removal with mail kept apart from a restorable trash. Earlier note: Open design handoff; complements COM-UI-019/022. No proposal/application edits. Future mail acceptance should join group block sharing/revocation → compose → ordered inbound rules → date-window replies → scoped manager change/leave → keep-mail removal. Boundary instants, cached revocation, remote sync and permanent purge remain untested. |
| COM-UI-025 / P2 | **Observed UI / accessibility**; john.doe; COM-03; Inbox Labels dialog, Material light 1920×1080 | A label row visually toggles between empty and checked boxes, but its accessibility role remains button with only the label name. The check icon is aria-hidden; no checked, pressed or mixed state is exposed. A nonvisual reviewer cannot determine which labels Apply will add/remove. Expose checkbox semantics, including the mixed-selection state, while retaining keyboard activation. | B09 `10-label-selected.{txt,jpg}`, `10-label-dom.json`; [Mail.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Mail.qvue) Labels rows (678–682) use a clickable q-item and decorative icon. Applied label and cross-folder lookup worked. | **Fixed `5f4787d0f` (COM-R01):** label rows are `role=checkbox` with `aria-checked` true, false or mixed. Regression: BasicCommsInbox source check. Retest: with assistive technology. **Not in Comms-Messaging: a mail fix for this review's refinement pass.** Open; no fix/retest. Focused semantic-state regression later; assistive-technology and mixed-selection acceptance branches pending. |
| COM-UI-026 / P2 | **Observed UI / persistent snooze recovery**; john.doe; COM-03; Snoozed list and Snooze dialog, Material light 1920×1080 | After snoozing and entering Snoozed, the row offers another Snooze but no explicit Unsnooze/return-now action. Reopened dialog offers future presets/custom date only. The short Undo notification is not a persistent recovery control after navigation/reload. A past custom date is refused, but the dialog closes; reopening loses the invalid value. Provide a durable wake-up action and retain invalid input for correction. | B09 `13-past-snooze-refused.txt`, `14-snoozed.txt`, `30-clean-state.json`; [Mail.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Mail.qvue) snooze dialog (640–654), `applySnooze` (2115), `offerUndo`/in-memory undo stack (1698–1726). Server supports unsnooze; UI uses it as Undo's inverse. | **Fixed `5f4787d0f` (COM-R01):** Unsnooze on a snoozed row, the thread and the bulk bar in Snoozed, with Undo; the dialog stays open until the server takes the time. Regression: BasicCommsInbox source check. Retest: the B09 Snoozed walk. **Not in Comms-Messaging: a mail fix for this review's refinement pass.** Source adds (COM-P01): `applySnooze` closes the dialog before the server answers (Mail.qvue 2115–2119), which is why a refused date is lost. Open; no fix/retest. Re-snooze followed by prompt Undo in the same view cleared the fixture, verified by reload/read endpoint. Keyboard z supports the current in-memory undo stack; it is not a durable per-message control. Automatic wake-up not tested; jobs disabled. |
| COM-UI-027 / P2 | **Observed UI / action naming, with source confirmation**; john.doe; COM-03; Spam and Trash detail/row controls, Material light 1920×1080 | In a Spam thread, the accessible button name is **Report spam**, while its tooltip says **Not spam** and clicking restores the message to Inbox. Trash row/detail buttons still say **Delete** even though their handlers select permanent deletion. Accessible names, visible help and actual operations must agree; distinguish recoverable Trash from permanent deletion before activation. | B09 `15-spam-detail-menu.txt`, `17-trash-detail.txt`, `29-spam-action-result.txt`; [Mail.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Mail.qvue) bulk deletion (147), row deletion (307), thread deletion/spam (372–374). Not-spam behavior observed both through bulk and the misleadingly named detail button. | **Fixed `5f4787d0f` (COM-R01):** Spam's name follows its action; in Trash the buttons read Delete forever and every path (button, swipe, key, all in view) asks first. Regression: BasicCommsInbox source check. Retest: the B09 Trash walk. **Not in Comms-Messaging: a mail fix for this review's refinement pass.** Source adds (COM-P01), static and not activated: in Trash the bulk Delete's tooltip does say Delete forever, but its accessible name stays Delete (147); no confirmation was found between these buttons and the action; a permanent deletion offers no Undo (1724); and a swipe in Trash also maps to permanent deletion (1581). If a walk confirms an unconfirmed permanent deletion, raise the severity. Open; no fix/retest. Permanent-delete mapping is source-inspected only: no purge button was activated and no claim about a downstream confirmation is made. Focused name/operation checks later; full recovery in acceptance. |
| COM-UI-028 / P3 | **Observed UI / recipient summary**; john.doe; COM-04; Drafts and reopened composer, Material light 1920×1080 | Save a new draft with subject/attachment and no recipient. Drafts labels it **To: me**, while reopening shows empty To/Cc/Bcc. The fallback invents a recipient. Reply/forward draft rows also derive their To summary from conversation participants, not solely the draft's actual recipients. Show an explicit no-recipient state and separate thread participants from delivery recipients. | B09 `32-final-draft.{txt,jpg}`, `30-clean-state.json`, reply-all evidence 03–04; [Mail.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Mail.qvue) `participantsText` (1513–1521) uses participantList and falls back to me in outgoing views. | **Fixed `5f4787d0f` (COM-R01):** an outgoing row names its own To, Cc and Bcc (`recipientList`), or "No recipients". Regression: moqui-mail `find_messages_views_threads_and_cursor`. Retest: the B09 draft row. **Not in Comms-Messaging: a mail fix for this review's refinement pass.** Source confirms (COM-P01): the To summary falls back to “me” when no other participant exists (Mail.qvue 1520). Open; no fix/retest. Confirmed empty-recipient draft mismatch; no unintended delivery occurred. The saved Files draft remains unsent. Focused summary cases later, complete draft recovery in acceptance. |
| COM-UI-029 / P2 | **Proposal revision / reply, attachment and triage contracts**; COM-03/04/05/18; Comms-Messaging §1–2/5/7 and unified inbox design | Preserve Reply-To, To/Cc/self-exclusion and quote/reference behavior separately from chat reply/forward semantics. Treat original attachment, forwarded copy, uploaded bytes and Files copy as distinct objects; retain removal, retry/resume, byte integrity and permission checks. Unifying mail with rooms must keep folder moves distinct from labels, expose persistent snooze/Spam/Trash recovery, and give controls accurate accessible states/names. Draft summaries must describe actual recipients. Distinguish an unsubscribe request sent from confirmed remote subscription removal, and parsed invitation details from provider-backed calendar responses. | B09 captured MIME/hash comparisons, Files round trip, triage/recovery and framework-only invitation; COM-UI-025–028; [Comms-Messaging](archive/Comms-Messaging.md), [ComposeServices.xml](../runtime/components/base/basic-comms/service/org/moqui/comms/ComposeServices.xml), [Mail.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Inbox/Mail.qvue). | **Plan revised 2026-11-16** (Comms-Messaging §1 Mail row and §18.2 “Mail stays working”), with COM-UI-019/022/024: reply, reply all and forward, the four kinds of attachment, labels against folder moves, snooze, Spam and Trash, unsubscribe and invitations are in the built inventory and in the list of what the plan keeps apart from chat. The observed defects stay COM-UI-025–028. Earlier note: Open design handoff; no proposal/application edits. Extend proposed mail acceptance with reply-all/forward → attachment/Files recovery → move/label/snooze/Spam/Trash → block/unsubscribe/provider limits. Keep focused regressions for fixes and full walks in acceptance. |
| COM-UI-030 / P2 | **Static, from source (COM-P01); not observed**; COM-10/18; a mention in any room, framework-only runtime | A server with only the framework and BasicComms seeds no `ChatMention` topic, and a notification on a topic that is not seeded is not stored or pushed. A mentioned user then gets no notification in the list, by Web Push or on a phone; only an open page shows it. This review's runtime has no add-ons, so this is its case. | [ChatServices.xml](../runtime/components/base/framework/service/org/moqui/chat/ChatServices.xml) 55 (“an app seeds the NotificationTopic; IronStone's Mantle does”), `notify#Mention` 1550–1589; the only seed is mr-mantle's `MantleSetupData.xml` 596; [BasicComms.xml](../runtime/components/base/basic-comms/screen/BasicComms.xml) 35 only names the topic for the screen. | **Fixed and checked 2026-11-25 (COM-B10).** The framework seeds the `ChatMention` topic ([ChatSetupData.xml](../runtime/components/base/framework/data/ChatSetupData.xml)). On a runtime with no add-ons, B mentioned C in a DM: C saw the mention, a notification toast and the named mention in Notify History (evidence 06). An outsider and Android push are not yet checked. |
| COM-UI-031 / P2 | **Static, from source (COM-P01); not observed**; COM-10; a mention pushed to an Android phone, with mr-mantle and Firebase set up | The server sends every stored notification to a phone as an FCM data message with its title and link in clear text. Mantle's `ChatMention` title holds up to 120 characters of the message for a user with previews on, so that text reaches Google. The Android app then drops the message: it shows only a call ring. The user gets no notification, and the text was still sent. Not observable in this review's runtime (no add-on, no Firebase). | [fcm.rs](../crates/moqui-core/src/service/fcm.rs) 379–407 (`title`, `link` in the data message); [CallManager.kt](../crates/moqui-mobile/gen/android/app/src/main/java/org/moqui/mobile/CallManager.kt) 88–96 (“is not shown by the native code yet”); `MantleSetupData.xml` 596–598 title template. | Open; needs a phone build with Firebase to observe. Plan: Comms-Messaging §7.2 rule 5 and §7.4, phase 2 (an encrypted payload per device; the app shows it). |
| COM-UI-032 / P3 | **Static, from source (COM-P01); not observed**; COM-10/11; a mention or a call start whose transaction rolls back | The mention notification is written in its own transaction, and the call ring's push is queued at once, so each can go out for a message or a call that then rolls back. The chat socket's own push waits for the commit. A user could be notified of something that does not exist. | [message.rs](../crates/moqui-core/src/notify/message.rs) 571 (“ForceNew commits before the caller can roll back”); [Calls.js](../runtime/components/base/framework/service/org/moqui/call/Calls.js) 795 (`async()` send); [ChatServices.xml](../runtime/components/base/framework/service/org/moqui/chat/ChatServices.xml) 476–481 with the socket push held to the commit. | **Fixed `b02195794` (mention and ring), `05e42423b` and `3488c230b` (every NotificationMessage waits for the commit), 2026-11-25; checked by regression and spec tests, not observed live.** A notification sent inside a transaction is stored in that transaction, so its rows commit or roll back with the change and a find in it sees them, and goes on the socket, by email and by push only once the transaction commits, not at all when it rolls back; with no transaction it goes at once, as before. A full mailbox's mark and its notice share one transaction (`cf402ec36`). Regression: notify tests `a_send_in_a_transaction_waits_for_its_commit`, moqui-mail senders_tests `a_notification_email_waits_for_the_senders_commit` and delivery_tests `a_full_account_takes_no_more_mail_until_it_has_room`, chat_tests `mentions_wait_for_the_send_or_edit_to_commit`, PushDevice (the ring and the mention, each rolled back and then committed: no notice, row, push job or FCM request for the rollback, one notice for the commit). |
| COM-UI-033 / P2 | **Static, from source (COM-P01); not observed**; COM-07/17; Android app, an open room, sheet or pane | The Android back gesture asks only the WebView's history, and the bundled shell keeps its own back list and never adds to that history. So back from inside a room would leave the app instead of closing the room. Width emulation cannot show this; it needs the app on a phone or the emulator. | `crates/moqui-mobile/patches/wry/src/android/kotlin/WryActivity.kt` 59–73; [Root.qvue](../crates/moqui-desktop/shell/screens/Root.qvue) 342–372 (`backStack`); [ChatPanel.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Panel/ChatPanel.qvue) 303–313 (the open room is the panel's own state). | Open; confirm on a device. Plan: Comms-Messaging §2.2 step 2 (`moqui.back`), phase 1. |
| COM-UI-034 / P3 | **Static, from source (COM-P01); not observed**, consistent with B04's pending “reactor-name disclosure”; COM-07; a reaction chip or a poll option, touch | The names of who reacted, and of who voted, are only in a hover tooltip. A tap on a chip adds or removes the user's own reaction. On touch there is no way to see the names. | [Chat.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Chat.qvue) 440 (`reactorsText` tooltip), 405 (`votersText` tooltip). | **Fixed `acc6d1b66` (Comms-Messaging phase 6):** a long press on a reaction chip lists who reacted, and on a poll option who voted (none for an anonymous poll); a tap still adds or takes back the user's own reaction or vote, and the hover tooltip shows only with a pointer. Regression: none of its own (the press is a gesture); acceptance PhoneReactions by made touch events. Retest: a real phone's feel. Open; confirm on touch. Plan: Comms-Messaging §4 “Who reacted”, phase 6. |
| COM-UI-035 / P3 | **Static, from source (COM-P01); not observed**; COM-07; message actions, phone sheet versus desktop menu | The long-press sheet and the hover menu offer different actions: the sheet has no app actions (the `chat-message-actions` slot) and no File on a record. A right-click opens the sheet only in bubble mode; on a desktop row it shows the browser's menu. A user on a phone cannot reach actions a desktop user has. | [Chat.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Chat.qvue) 489–514 (hover menu, with `m-ext-actions` 505 and File on a record 507) against 1207–1221 (sheet); `contextMenu` 1938–1942. | **Fixed `acc6d1b66` (Comms-Messaging phase 6):** one action list (`chat-message-menu`) for the long-press sheet, the hover toolbar's More and a right click on a desktop row, which now opens it at the pointer (a link, an editor or selected text keep the browser's menu): the quick reactions and "+" (the emoji picker), Reply, Reply in thread, Copy text, Copy link, Forward, Edit, Pin, Mark unread from here, the apps' actions, File on a record, Info, Delete. Regression: ShellSync. Retest: the apps' actions in BOSS's Comms on a phone. Open; B02–B04 exercised the sheet by right-click at phone width only. Plan: Comms-Messaging §4 Menu, phase 6 (one list for both). |
| COM-UI-036 / P3 | **Static, from source (COM-P01); not observed**; COM-11; room header Call | The one call button in a room always starts a video call (`video: true`) and rings everyone in the room. There is no voice-only start from a chat. | [Chat.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Chat.qvue) 807, 1418–1421. | Open; observe in the COM-11 walk. Plan: Comms-Messaging §8.3 item 1, phase 4 (a voice and a video button). |
| COM-UI-037 / P3 | **Static, from source (COM-P01); not observed**; COM-07/12; phone home and tray room list | Two defects in the compact list. A phone-number room has no icon of its own there: the list's icon map lacks the type. And after an archive the list reads `archivedEventSeq` from the reply, but `setNotification` replies with an empty object, so the row's state comes only from the next refresh. | [ChatPanel.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Panel/ChatPanel.qvue) 153 against [Chat.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Chat.qvue) 234 (`CrtExternal`); [ChatPanel.qvue](../runtime/components/base/basic-comms/screen/BasicComms/Panel/ChatPanel.qvue) 245; [Chat.xml](../runtime/components/base/basic-comms/screen/BasicComms/Chat.xml) 438–446. | **Fixed `82affc535` (COM-R01):** the home list uses the shared icons (phone room included); `setNotification` answers the settings as they are now. Regression: BasicCommsChatChanges. Retest: an archive from the phone home. Open; confirm with a phone-number fixture room and an archive from the home. Plan: Comms-Messaging §2.2 step 6, phase 0. |
| COM-UI-038 / P2 | Observed, COM-03, owner John Doe, Material → HTML print; account 100001, message 100000 | Open the imported B10 delivery review thread → first message → More → Print or view source → Print. A blank page opens. The subject, sender and message body should appear on the printout. | B10 07-blank-print.jpg and B10-print.html, MessageDetail print renderer. | **Fixed and checked 2026-11-25.** Cause: the Print link (`url="."`) resolved under `/qapps`, whose only render mode is html, so html-print wrote the document wrapper and never reached MessageDetail. MessageDetail now builds `printUrl` under `/apps/<appRoot>/Inbox/MessageDetail` (as it builds the Inbox and Reply links from `appRoot`); qapps.xml is unchanged. BasicCommsInbox's COM-UI-016 check asserts the `/apps` URL and renders the print through `/apps` in html-print with the subject, sender and body. Live recheck as John Doe on a fresh disposable runtime: More → Print or view source → Print links to `/apps/BasicComms/Inbox/MessageDetail?…&renderMode=html-print`, which shows the subject, sender, recipients and body (B11 038-detail-print-link.jpg, 038-print.jpg). The printout is unstyled and still lists the header actions as links. |
| COM-UI-039 / P3 | Observed, COM-03, mailbox owner, Material Inbox/Mail | Select an empty account Spam folder after returning its only message with Not spam. The header says Spam, but the empty state says “Your Inbox is empty”. Switching to empty Trash produces the same contradictory copy while Inbox contains two conversations. Name the selected folder in the empty state. | B10 17-empty-spam.jpg and 18-empty-trash.jpg, Inbox empty-state copy. | **Fixed and checked 2026-11-25.** Cause: `emptyText` read only `params.view`, and an account folder, label or mailbox opens with no view. It now finds the selected folder as `viewTitle` does: Inbox, Drafts, Sent, Spam and Trash folders use their views' texts, any other folder says “No conversations in <folder>”, a label “Nothing labelled <label>” and a mailbox “No conversations in <mailbox>”. BasicCommsInbox checks the mapping. Live recheck on a fresh disposable runtime with an empty account Spam, Trash and Archive: “No spam”, “The Trash is empty” and “No conversations in Archive”; the unified Spam view still says “No spam” (B11 039-empty-spam.jpg, 039-empty-trash.png, 039-empty-archive.png). The label and mailbox branches were not walked live. |
| COM-UI-040 / P2 | Observed, COM-02, external mailbox owner, Connect and Test | The reachable SMTP and POP TLS peers rejected the sign-in. The setup guidance said nothing answered on those ports. Correct credentials passed and the mailbox received the same peer’s fixture. | [COM-B15 credential check](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/external-mail.json) · [Peer receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/tls-peer.txt) | **Fixed 2026-11-27.** Two layers read the error's words. moqui-mail's `test_failure_kind` checked "tls"/"ssl" and "refused" before the sign-in words. The POP3 and IMAP sign-in refusals say "refused the sign-in", so they became "the connection was refused", and a host named like ssl.example.com became "TLS failed". basic-comms' `test#MailAccount` hint never matched the fixed phrase "the sign-in was refused" and fell through to its bare `/refused/`, the port advice, which made SMTP wrong too. A sign-in step now takes its kind from the `SyncFailure::Auth` variant. The text classifier reads the sign-in phrases first and skips host names. The hint reads only the kind after the place, so the host is never read as what went wrong, and matches the framework's fixed kinds first. SMTP's reply codes 535 and 534 are read before the network words; 530 is not, since "Must issue a STARTTLS command first" is a TLS failure. A POP3 server's busy or failing answer ([IN-USE], [LOGIN-DELAY], [SYS/TEMP], [SYS/PERM]), a refused greeting and a refused STLS are no longer refused sign-ins. "The host name was not found" gets the lookup hint, and the allowed-hosts kind its own. A refused password now gets "The server refused the user name or password" on each step, and Connect and the both-servers advice follow it. Tests: moqui-mail `a_refused_sign_in_is_shown_as_such_whatever_its_text_or_host` covers the POP3, IMAP and SMTP texts and an ssl.example.com host. `a_refused_password_is_named_as_the_sign_in_with_what_to_try` runs `test#MailAccount` against local SMTP and POP3 servers that refuse the password, then a closed SMTP port that keeps the port advice. `a_host_named_like_a_sign_in_gets_the_advice_of_its_kind` gives an SMTP host login.invalid the lookup hint, not the password's. `a_busy_pop3_server_is_not_a_refused_sign_in` covers the POP3 answers. These fail on the old code. The mr-boss MailAccounts dead-port feature now checks that both steps keep the port advice. [Passed the live recheck on November 28.](#november-28-finding-recheck) |
| COM-UI-041 / P1 | Observed, COM-04, mailbox owner, web Compose page and Inbox dock, 1280 × 800 | Type a formatted draft and use browser Back across a document boundary before autosave. New drafts can vanish. A previously saved subject can reopen without the newly typed body. | [December 5 request and reopen comparison](#december-5-follow-up). The last edit never reached the save request. | **Fixed `142d1307d`.** Preserve pending edits across browser Back. Verify both entry points against a fresh Drafts load, including Back after the first save: ComposeBack (acceptance) and MailActions (regression) cover them; live recheck pending. |

### Bounded batch record

For each later batch record:

- Intent, activities and branch limits; runtime/build/components, identities/grants, fixture IDs and dates.
- Observed steps and outcomes; evidence filenames, console/network/output observations and findings.
- Workarounds and blocked/deferred branches, with prerequisites and follow-up.
- In refinement only: decisions, owning files/components, correction, focused verification commands/results and retest.
- Temporary settings/grants/files/jobs restored, remaining cleanup and companion handoffs.

### COM-B01 — Preliminary empty-state and setup baseline, 2026-11-16

**Intent.** The user requested BasicComms next, combined with newly received suggestions. Repository inspection
found the existing Remaining-Work/Future-Plans Comms backlog but no clearly identified incoming suggestions.
Their text/location was requested. The subsequent COM-B02 resolved this to PR #202 / Comms-Messaging.md and
incorporated proposal revisions into findings, per the user. This preliminary batch establishes only the baseline below.

**Runtime and actor.** Restarted the previous disposable runtime `/tmp/mr-ui-four-apps-zf5098dh`, loopback port
18872, current source `83cf05b3b6b069812a6ac2802d95f918db6a9802` and already-built debug binary SHA-256
`f799a82c681a7c3c9a7973cf5e030a5d1ebf41fa8935280f0d527dbf61bb2004`. Reused scratch PostgreSQL includes prior
review history; this is not another fresh database. Six components framework/webroot/tools/basic-comms/dev-aide/
example, no addons; scheduled jobs and external listeners disabled, mail hosts restricted to loopback, no captured
mail/media/provider fixture. Existing browser session resumed as `john.doe` / `EX_JOHN_DOE` (ADMIN + ADMIN_ADV).
This is administrator orientation only, not the ordinary participant baseline. Material light/default comfortable,
1920×1080. No build, automated tests, application changes or messages sent.

**Observed sequence.**

- Default `/qapps/BasicComms` opened Inbox with explicit no-mail-account guidance and an empty conversation pane.
  Compose opened a floating editor explaining that no sending identity was available, disabled Send, and offered
  Mail accounts in a new tab plus Refresh sending identities. Closed it with no content entered.
- Add an account → Address: Next with an empty address produced “Field cannot be empty.” Entered local fixture
  `review-comms@localhost`, selected Hosted here and advanced to Connect. The page explained gateway delivery,
  no password and that the next step would add a paused account. Left via Mail accounts before that action;
  the account list remained in its no-account state. No account creation or connection success is claimed.
- Comms menu → Home showed zero Flagged/Snoozed/Mentions/Missed calls, no unread rooms and account guidance.
  The example component contributed Gallery notes; this is a loaded framework development extension, not BOSS.
  Home → Chat showed initial conversation guidance. New room defaulted Private with a membership explanation,
  encryption off, and Create disabled while Name was empty. Cancel was invoked but the immediate AX snapshot
  still contained the closing dialog; settled dismissal/focus was not verified and remains pending.

**Evidence and continuation.** The local `basic-comms/batch-01/` (not kept) held runtime metadata,
`01-inbox-empty.{txt,jpg}`, `02-compose-no-identity.txt`, `03-account-address-required.txt`,
`04-hosted-before-create.txt`, `05-no-account-created.txt`, `06-home.{txt,jpg}` and `07-new-room-empty.txt`.
No defect is established by this bounded inspection. Prepare ordinary participant identities and local capture
fixtures before advancing mail/chat success, access or delivery coverage; combine the next batch with the actual
suggestions identified in COM-B02. Alternate modes, rich content, multi-user interaction, calls and recovery remain pending.

**Cleanup.** No mail account, room, message, grant or preference was created/changed. Root viewport override reset
and temporary browser tab closed. Runtime shutdown is recorded in `runtime-cleanup.json`; scratch data/evidence are
retained. No logout outcome is claimed.

### COM-B02 — Populated phone-width chat and messaging-plan reconciliation, 2026-11-16

**Scope.** Review pass only, informed by merged PR #202 and the user's explicit request to include proposed
Comms-Messaging changes in the findings. Two observed UI issues and four source-grounded design revisions; neither
proposal adoption nor static inspection establishes completion of an activity. A supporting agent reconciled the
proposal/current code; root performed the live browser walk. No application changes, tests or external messages.

**Runtime.** Source `a302c9b07211add6cefbf28e39b088ab17751bf1`; rebuilt after the pulled Rust changes using
`cargo build --profile dev --no-default-features --features maximal,devtools -p moqui -j 4` (passed in about one
minute; linker exception-frame size warning). Debug binary SHA-256
`a83c6f287aa9a12b9feb1b9b23dece06813e254e91bd21f19a209307cfc54e2f`. Reused scratch runtime/database from COM-B01,
same six components and loopback-only configuration, `localhost:18872`; no addons. Administrator `john.doe`,
EX_JOHN_DOE with ADMIN + ADMIN_ADV, existing session. Material light/default comfortable at 1920×1080 then
390×844. Started 2026-11-17 00:22 UTC (Nov 16, 18:22 America/Chicago). No ordinary-user/multi-device proof.

**Observed walk.** Created private room `100000`, `COM-B02 review notes`, with no additional participants,
Encrypted off and explicit disposable-review topic. Sent event 2, then at 390px observed an own-message bubble.
Right-click on that message opened the bottom action sheet with reactions, reply/thread, copy, forward, edit,
pin, unread and delete; this verifies context-menu access, not physical touch or long-press behavior. Reacted 👍,
opened Reply in thread, sent reply event 4, then reloaded. Original message, reaction and one reply remained.
Thread Back returned to the room with the reply link; room Back returned to the room list. The private lock
presentation and phone Send overflow are COM-UI-001/002. One-person persistence does not establish delivery,
read receipts, cross-user notifications or encrypted content behavior.

**Evidence.** Local `basic-comms/batch-02/`, not kept: `runtime-metadata.json`, `build.log`,
`01-desktop-message.txt`, `02-phone-room.{jpg,txt}`, `03-message-actions.{jpg,txt}`,
`04-thread-reloaded.txt`, `05-send-geometry.json`, `06-room-return.{jpg,txt}`, `07-phone-list-return.txt`.
Source-grounded plan findings name their actual owning files and unresolved design choices. Comms-Messaging.md
and the archived framework plan remain unchanged; the review register is the consolidation point for now.

**Next bounded batch.** Ordinary owner/member/outsider fixtures; phone picker, true touch/keyboard message actions,
full/compact/host boundaries and details tabs; contrast encryption and bridge/plain labels; then read markers,
notification preferences and recovery. Preserve mail waves from COM-B01. Physical Android keyboard/back gesture,
background push and call media need appropriate devices/fixtures; width emulation is not a substitute. Keep all
unrecorded branches pending and defer implementation to the later combined pass.

**Cleanup.** Room 100000, original message, reaction and reply retained only in the disposable database as a named
follow-up fixture. No other participants, mail/providers or grants changed. Viewport reset, temporary tab closed,
server stopped with SIGINT and verified absent together with its HTTP listener and embedded PostgreSQL processes;
see `runtime-cleanup.json`. No logout result claimed. Scratch runtime and local evidence retained.


### COM-B03 — Two ordinary chat participants and phone navigation, 2026-11-16

**Scope and runtime.** Review only; root walked the UI and a supporting agent reconciled the messaging proposal
with current source. Source `63f84fea38c13c0c000bae0b26e5e96a12ce45ab`; changes since B02 were documentation,
so reused B02's debug binary (SHA-256 `a83c6f287aa9a12b9feb1b9b23dece06813e254e91bd21f19a209307cfc54e2f`).
Same disposable database and six individually linked components, no addons; loopback HTTP 18872, scheduled jobs
and external protocol listeners disabled, mail restricted to localhost. No provider/media fixture or external
communication. Started 2026-11-17 00:38 UTC (Nov 16, 18:38 America/Chicago). Material light/default comfortable;
390×844 phone width, selected Files checks at 640×900 and 1024×900, compact picker at 1024×900 and 390×844.
Width emulation does not establish physical touch, native keyboard or Android host behavior.

**Actors and fixture preparation.** Existing regression fixture
[CallClientFixtures.spec.js](../runtime/components/base/basic-comms/test/CallClientFixtures.spec.js), run with
`target/debug/moqui test basic-comms --spec CallClientFixtures --db existing` in the isolated runtime, prepared
`calls.client.b` / Calls Client B and `calls.client.c` / Calls Client C with `BASIC_COMMS_USERS`. No ADMIN grant;
BOSS_USERS is absent without addons. Result: one feature passed, zero failed, 0.70s spec / 0.31s feature.
This confirms fixture setup only, not UI behavior or the full Comms regression suite. No new/changed tests,
automated acceptance runs or build. B signed in after administrator logout on 127.0.0.1; C used localhost's separate
session. Visible account names distinguished the actors. C initially resumed a stale Standard route from the reused
session, then explicitly opened full Material Chat; this is not evidence of a fresh-login routing defect.

**Observed branches.**

- B's ordinary launcher offered Comms. At 390, New message opened the maximized recipient picker. Selecting C,
  Cancel and reopening left the recipient empty and Start disabled. Selecting C again and Start created DM
  **100051**. Both participants then used this plain local review conversation.
- B sent event **1**; C's open room list received its preview and unread badge live. Opening the room showed the
  new-messages boundary and cleared unread. C sent event **2**, received live by B. No reload needed for either.
- On B's focused incoming message, Tab reached the accessible thumbs-up reaction button; Enter applied it and
  C saw 👍1 live. A reader avatar appeared on the author's message. Mouse hold is not a touch event: the source's
  450ms touch handler was not exercised; right-click remained the verified phone action-sheet entry.
- B quoted C's message and sent event **4**. C edited event 2; B saw the changed text and edited marker live.
  The quoted excerpt also changed to the edited text. B's actions for C's message omitted Edit/Delete; this is
  visible action availability, not a direct service authorization test.
- B pinned C's message. C opened Room → Pinned messages, saw it, then unpinned; the pane showed its explicit
  empty state and B received the system update. Shared message pinning is distinct from personal Pin to top,
  which was not exercised.
- Files exposed All/Pictures and explicit no-files guidance. Inspected the phone pane and the 1024 layout where
  the room list returns; also captured 640. Search for a missing term showed “No messages match”; searching
  COM-B03 returned three messages including the edit, and selecting the result returned to that conversation.
- C opened a thread on event 1 and sent event **8**. B received the one-reply link live, opened it, entered an
  unsent thread draft, returned to the room and reopened the thread: the draft was restored. Cleared that test
  draft before leaving. This covers pane return, not reload/offline/native queued-work recovery.
- B directly opened prior administrator-only private room **100000** and received “This conversation is not
  available / It does not exist, or you are not in it,” with no private content shown. Selecting B's own DM
  recovered normally. No-Comms identities, content bytes, helper routes and all other refusal branches remain pending.
- Create → Chat message opened the compact picker. The same latest message had different times in full/compact
  lists (COM-UI-007). At 390, selecting the already-open conversation left the picker visible; this does not
  establish a different-room handoff result. Cancel removed recipient entry; Close dialog settled to no dialog.
  Host-home picker/FAB and genuine tray conversation switching remain pending.

**Findings and proposal reconciliation.** Added COM-UI-007 (observed time formatting disagreement) and COM-UI-008
(proposed Info status semantics); extended COM-UI-002/003 with B03 evidence. Current read markers, bubbles,
picker, pinning, All/Pictures and keyboard reaction are implemented behavior to preserve during extraction.
Proposed Info and Links/Voice/Reactions must be described as additional work. Phone room and pane/thread controls
both expose “Back”; define destination labels, focus return and ordered dismissal in §2's navigation criteria.
No new security failure or encryption/delivery guarantee inferred from these observations. No application fixes;
Comms-Messaging.md and the archive remain unchanged, with proposed revisions consolidated in this register.

**Evidence.** Local `basic-comms/batch-03/`, not kept: runtime metadata and fixture result;
`01-phone-picker.jpg`, `02-picker-reopened.txt`, `03-c-unread.txt`, `04-b-received.txt`,
`05-c-reaction-read.txt`, `06-two-user-phone.jpg`, `07-live-edit.txt`, `08-other-author-actions.txt`,
`09-c-pinned.txt`, `10-files-phone.{txt,jpg}`, `11-files-640.jpg`, `12-files-1024.jpg`,
`13-search-empty.txt`, `14-search-return.txt`, `15-b-thread.txt`, `16-thread-draft-restored.txt`,
`17-outsider-refusal.txt`, `18-compact-picker.{txt,jpg}`, `19-picker-closed.txt`, `runtime-cleanup.json`.
Visual judgments use the inspected 390/1024 captures; the 640 capture alone does not close a layout check.
No console/network-wide clean-bill claim.

**Unfinished branches / next batch.** Group owner/member/outsider changes, remaining message actions (forward,
delete, reaction removal/details, polls), populated files and transfer recovery, receipt/notification preferences,
encryption/device trust, genuine compact/host conversation use, dark mode, actual touch and physical Android
remain pending. Continue these separately from mail fixture success and call/media workflows COM-11–16;
“phone” in this batch refers to viewport/layout, not a completed telephony review. Keep no-provider and
no-device limits explicit; do not mark COM-07/08/18 complete from this partial walk.

**Cleanup.** B/C fixture users, DM 100051 and its local messages/reaction/thread/edit remain in the disposable
review database; shared pin removed and unsent thread draft cleared. Prior room 100000 retained. No external
accounts/messages, provider settings or application code changed. Reset the active viewport override and closed
both temporary tabs; browser inventory empty. Stopped server PID 40976 with SIGINT, observed successful process
exit and verified no matching scratch PostgreSQL process or HTTP 18872 listener remained. Scratch data/evidence
retained; no logout result claimed for B/C.


### COM-B04 — Group membership, message actions and populated files, 2026-11-16

**Scope/runtime.** Review pass only, using the unchanged source `63f84fea38c13c0c000bae0b26e5e96a12ce45ab`,
B03's binary SHA-256 `a83c6f287aa9a12b9feb1b9b23dece06813e254e91bd21f19a209307cfc54e2f` and retained isolated
runtime `/tmp/mr-ui-four-apps-zf5098dh`. Same six individually linked components, no addons, loopback HTTP 18872,
external protocol listeners/scheduled jobs disabled and mail restricted to localhost. No mail/media providers.
Started 2026-11-17 00:53 UTC (Nov 16, 18:53 America/Chicago). Ordinary B/C sessions from B03 resumed and account
labels were checked; both have BASIC_COMMS_USERS. B used 127.0.0.1 at the actual default 1280×720; C used localhost,
initial desktop then 390×844. Material light/default comfortable only. No builds, new fixture spec, automated tests
or app fixes. Curl handled transfers as requested; its distinct B/C sessions were authenticated to this scratch
instance. This does not exercise the browser file chooser, upload queue/progress or browser download handoff.

**Group and membership.** B created plain private room **100102**, `COM-B04 group review`, with topic and C selected
in Members. Both saw it. B's Members pane identified B as owner and exposed C's role menu; C's member view offered
Add people but no owner/moderator controls. B promoted C to moderator, C saw the role/event live, then B restored
member. Later B removed C while C's Files pane was open: C returned to the conversation list and the group vanished.
A direct stale permalink with eventSeq=4 showed the unavailable/not-in-room explanation. B re-added C and C reopened
the group with its previous content. No third participant, public-room join, bridge member or encrypted key change
was exercised.

B then left as the sole owner. The confirmation omitted the impending transfer; C automatically became owner and
saw an event attributing that promotion to B (COM-UI-009). C added B back as a member and explicitly promoted B;
B restored C to member. Final UI: B owner, C member, two members. This also verifies that re-add did not silently
restore B's former owner role. No administrative grant was needed, and these are group roles on local fixtures.

**Message actions.** B sent event **4**, `COM-B04 message for copy, forward, reactions and deletion.`

- Copy text produced that exact clipboard text; Copy link produced the owning room/eventSeq=4 permalink.
- Forward selected the existing B/C DM **100051**, added a comment and reported Forwarded/Open. C's destination
  showed comment, original body, source author and original time (DM event **9**). A copy already forwarded to
  another room is a separate destination record; source membership checks do not imply recalling copies.
- C reacted 🎉, B saw it live, C clicked the chip to remove it. More reactions opened the fixed emoji grid and C
  selected 🚀, retained on event 4. This is right-click/button interaction, not physical long-press or proof of
  the proposed searchable/categories/recent picker. Reactor-name tooltip/long-press disclosure remains pending.
- Mark unread from here showed its acknowledgment, badge and new-message boundary. This does not establish
  unread persistence through every subsequent navigation/device. Edit → changed text → Cancel restored the
  original; no edited marker/new content persisted in the inspected room.
- Delete message described removal for everyone with a room placeholder. Cancel retained the message. The
  irreversible submission was not performed: the browser tool requires action-time confirmation for permanent
  deletion. No deletion propagation, attachment redaction or forwarded-copy recall is claimed.
- C created poll **event 9**, `COM-B04: which fixture should we inspect?`, with Text notes / Blue picture.
  Empty creation disabled Post; B's blank poll was canceled. B voted Text notes, C voted Blue picture, live totals
  reached two. Close confirmation explained retained votes/no further votes; Cancel kept the poll open, then
  explicit Close retained both results with “2 votes · closed” and no voting buttons. Advanced options,
  duplicate/invalid options, expiry, anonymous/multiple votes and offline voting remain pending.

An initial phone poll click made while a preceding reaction sheet was closing had no visible result; retry from
the settled room opened it. This timing limitation is not recorded as a product defect. Desktop message actions
needed the message focused again after a menu closed; no keyboard-accessibility conclusion from locator timeouts.

**Populated files and access.** Curl as B uploaded a synthetic **63-byte text file** and **179-byte 96×64 PNG**,
then sent one fixture message **event 5** with both attachments: **100000** `COM-B04-notes.txt` and **100001**
`COM-B04-blue.png`. Both upload responses had empty failedList. The browser received the message live with file
name/size and picture. C's All list showed both; Pictures showed just the PNG. On the phone, opening the picture
showed its viewer, name and Download/Show in chat; Show in chat returned to the owning message. The restored
All view fit the inspected phone width with both rows and actions. This two-item view does not cover long names,
large lists, video/audio/PDF, media playback or encrypted metadata.

Curl downloads as member C returned HTTP 200, correct content types/names, `Cache-Control: private, no-store`
and exact uploaded bytes for both files. After removal, text download, inline PNG and files list each returned
HTTP 500 with a generic file/room-not-found JSON error and no fixture bytes. The refusal was effective; do not
interpret 500 as a successful response or a full HTTP-status design review. After re-add, the text download again
returned matching bytes and the browser showed both files. Bytes already downloaded or forwarded copies are not
revoked by later membership removal; future proposal copy should not promise otherwise.

**Pagination follow-up.** Source review of the existing whole-message cursor suggested an edge case. After the
UI walk and initial shutdown, briefly restarted the same isolated runtime for three read-only curl requests:
`files?chatRoomId=100102&limit=1`, then its returned `beforeEventSeq=5`, compared with `limit=30`. The first page
returned the text attachment, the next page empty, while the larger page returned both files. COM-UI-010 records
this **observed HTTP defect** separately from the successful default-size UI. No larger synthetic upload or test
suite was needed; pagination evidence is `22-file-pagination.json`.

**Proposal changes to carry into triage.** Extend COM-UI-003's built/partial/missing baseline with current
forward/comment, fixed expanded reactions, poll lifecycle and image viewer/Show in chat. For §5 People, include
role-sensitive commands, last-owner succession and recovery after removal/re-add (COM-UI-009). For §5 detail tabs,
resolve same-message cursor boundaries first (COM-UI-010), define combined image/video ordering and non-media MIME
exclusions, and preserve live removal of open panes plus server checks on every file/thumbnail request. Add an
explicit failure/recovery case for an in-flight pane request completing after removal. Current two-member removal
worked; that race remains untested. Preserve existing forwards as a separate retention decision and distinguish
removal of a source message from recalling exported/forwarded copies. No edits to Comms-Messaging.md or its archive;
these review findings remain the consolidation point until the combined refinement pass.

**Evidence.** The local `basic-comms/batch-04/` (not kept) contained runtime metadata (including the
brief HTTP-only restart), upload/send JSON, `01-member-capabilities.txt`, `02-role-live.txt`,
`04-forward-destination.txt`, `05-files-desktop.txt`, `06-files-phone.jpg`, `07-picture-viewer.txt`,
`08-member-downloads.json`, `09-reaction-picker.txt`, `10-poll-closed.txt`, `11-mark-unread.txt`,
`12-delete-confirmation.txt`, `13-revoked-downloads.json`, `14-member-removed.txt`, `15-stale-link-refused.txt`,
`16-owner-leave-warning.txt`, `17-successor-owner.{txt,jpg}`, `18-membership-restored.txt`,
`19-files-restored.{txt,jpg}`, `20-edit-canceled.txt`, `21-restored-download.json`, `22-file-pagination.json`
and cleanup metadata. Inspected screenshots: phone Pictures and restored All. No console/network-wide clean-bill
claim; an inspected C console sample had no errors/warnings, which is not comprehensive monitoring.

**Remaining/cleanup.** All activities remain partial. Continue the listed action branches, three-person role
competition, public/record/bridge/encrypted groups, UI upload recovery and large/mixed media separately; dark,
TUI/Standard, touch/native and call/provider prerequisites remain unchanged. B/C group roles restored; retained
room 100102, original message/reaction, two files, closed poll, membership history and forwarded DM event 9 only in
the disposable database. No draft left in the inspected editors. Reset viewport override and closed both temporary
tabs (empty inventory). Both server runs stopped with SIGINT; session exits successful. Verified final server,
embedded PostgreSQL and port 18872 listener absent. Removed curl cookie jars and token-bearing scratch HTML;
fixture files/data and ignored evidence retained. Review document changes remain uncommitted.


### COM-B05 — Encrypted chat, device trust and notification preferences, 2026-11-16

**Scope/runtime.** Review only, unchanged source `63f84fea38c13c0c000bae0b26e5e96a12ce45ab`, same binary SHA-256
`a83c6f287aa9a12b9feb1b9b23dece06813e254e91bd21f19a209307cfc54e2f` and retained isolated runtime/database
`/tmp/mr-ui-four-apps-zf5098dh`. Same six individually linked components without addons, loopback HTTP 18872,
external protocol listeners/jobs disabled and mail restricted to localhost. Started 2026-11-17 01:08 UTC
(Nov 16, 19:08 America/Chicago), PID 42322. No build, automated tests, provider registration, external communication
or application fixes. Ordinary B/C BASIC_COMMS_USERS fixtures resumed. B's primary origin was 127.0.0.1, C's
localhost; `comms-b2.localhost` supplied a separate browser store/session for **the same B account**, signed in
through the normal UI. This is three isolated origins in one browser, not physical multi-device/Android proof.
Material light/default comfortable, desktop 1280×720; B secondary My devices also inspected at 390×844.

**Encrypted exchange and first use.** B's My devices initially said No devices yet / no encryption keys. From
Comms → Chat → New room, enabled Encrypted; the form explained irreversible E2EE and unavailable server search,
polls, forwards, bridges, agents, terminal and record filing. Created **100153**, `COM-B05 encrypted review`,
with C. Header showed Encrypted; the composer omitted Make a poll. B sent **event 2** before C had created a
crypto device. B read it, while C's new device showed explicit missing-key guidance (backup or another own device),
not plaintext. C then sent **event 3**, decrypted by B; B sent **event 4**, decrypted by C. C's pre-device event 2
remained unavailable. Room-list previews said Encrypted message. This is visible exchange/recovery behavior, not
an independent cryptographic audit or database ciphertext inspection. Encrypted Search remained enabled and only
explained its refusal after submission (COM-UI-011).

**Devices and trust.** Browser first-use registered B primary **EXSDUACBWH** and B secondary **FVELFMISOR**;
C's device was exercised but its ID was not separately inventoried. B renamed the primary `COM-B05 B primary`,
visible on the secondary, and restored the original `Chrome on macOS` at cleanup. Device rows exposed This browser,
IDs, public fingerprints, browser identity and times. Trust labels/Verify appeared after crypto metadata loaded
and Refresh; initial rows without those controls are not classified as verified. The first B-secondary→primary
verification did not arrive while the primary was reloading/navigating; canceled it. With both My devices pages
ready, B-primary→secondary Verify arrived; secondary Accept exposed Compare emoji/QR on both. Primary Compare
emoji left both pages with only Cancel and no emoji, Match/Differ or progress explanation. Independent work
continued for over a minute with that state unchanged; canceled, leaving the device Not verified (COM-UI-012).
No matching/mismatching emoji, QR scan, camera permission or successful trust establishment is claimed.

**Backup and recovery.** Primary Set up key backup prompted “Confirm it is you.” Cancel kept it unconfigured;
retry with the fixture's existing password succeeded and showed one recovery key and **2/2** backed-up room keys.
The one-time disclosure was dismissed after holding the fixture key transiently for this walk. Secondary Refresh
said the backup was set up on another device and offered Restore. Invalid fixture input produced “This is not a
recovery key” and remained editable. Correct recovery reported **Keys restored: 2**; reopening encrypted room on
the secondary displayed all three older messages (events 2–4), which had previously been placeholders there.
The primary's New recovery key confirmation explained that older keys only in the previous backup are not copied;
canceled it. No backup rotation/older-version restoration performed. Recovery key material was not written into
this plan or saved evidence; transient variables used for restore were cleared. The account's backup and browser
stores remain disposable review fixtures, not an operational recovery arrangement.

**Verified-only policy.** Enabled B's “Send my room keys only to verified devices,” then sent **event 5**.
B saw its normal sent message; C's already-working device could not decrypt this new event and received generic
missing-key guidance, without an exclusion warning on B (COM-UI-013). This demonstrates the unverified recipient
restriction, not successful verification or delivery to C. The setting was restored off through B secondary and
confirmed off on B primary. No assertion that event 5 was retroactively shared. Backup later showed **3/3** on
primary, reflecting the additional session. The phone My devices page overflowed horizontally, measured document
width 907 versus viewport 390 (COM-UI-014). Remove **this** device opened a warning that its local keys would be
deleted and a new device created next use; canceled. Actual destructive revoke/start-over and subsequent refusal
remain pending under the browser tool's action-time confirmation rule for permanent deletion.

**Notification preferences and quiet hours.** C's initial defaults: room-derived notification level, previews,
sounds, Enter-sends, receipts, typing and link previews on; auto-away 10 minutes, no DND hours. Saved Mentions only,
previews off, sounds off and receipts off; save acknowledgment and later page entry retained the values.
Apply to my rooms now explained that direct messages are excluded. Cancel returned without applying; later Confirm
reported **2 rooms set**. Opened the encrypted room menu, then toggled Mute and verified the next menu offered
Unmute; unmuted. This verifies controls/persistence, not sound playback, push delivery or complete room/direct
precedence. With receipts off, C's loaded timeline omitted reader indicators; no wire-level privacy test or old
recipient read-position comparison performed.

DND From 22:00 with To empty was refused (“Give both times ... or neither”), preserving From. Adding 07:00 saved
an explicit overnight summary **in UTC**, the effective user zone, with No do not disturb hours to clear it.
Cleared it again. Jobs remained disabled throughout, so status transitions/automatic restoration were not executed.
This source reconciliation is COM-UI-015, not a runtime failure. Restored previews/sounds/receipts on; saved All,
applied to restore the two private rooms (two-room acknowledgment), then restored the original room-derived default.
Typing/link previews, Enter behavior, auto-away and presets were unchanged. No notification permission/provider,
XMPP/app password, background/closed-app delivery, native push, sound or call test performed.

**Findings/proposal handoff.** Added COM-UI-011–015. §6 should distinguish initial/new-device history, missing backup,
unverified exclusion, successful same-user recovery, verification state and future cross-user verification entry.
Backup success must not imply verified counterpart devices; restored plaintext is the recovery criterion.
Keep unavailable server search honest while local search remains a decision. §2/§6's phone acceptance must include
My devices and recovery actions, not only message bubbles. §7 must separate current preference/status behavior from
new durable push work and define bounded retry/expiry/read-race outcomes. Preserve the complete review→triage→fix
sequence; Comms-Messaging.md and its archive remain unchanged, with proposed changes recorded here.

**Evidence.** Local `basic-comms/batch-05/`, not kept: runtime metadata;
`01-no-devices.txt`, `02-new-device-no-key.txt`, `03-encrypted-exchange.txt`, `04-encrypted-search-refusal.txt`,
`05-second-device-missing-keys.txt`, `06-notification-defaults.txt`, `07-applied-room-preference.txt`,
`08-verification-stalled-primary.{txt,jpg}`, `09-verification-stalled-secondary.txt`, `10-backup-reauth.txt`,
`11-invalid-recovery.txt`, `12-backup-restored.txt`, `13-recovered-history.txt`,
`14-verified-only-recipient.txt`, `15-verified-only-sender.txt`, `16-devices-phone.{txt,jpg}`,
`17-device-remove-confirmation.txt`, `18-dnd-validation.txt`, `19-dnd-saved.txt`,
`20-preferences-restored.txt`, `21-devices-final.txt`, geometry/cleanup metadata. Inspected screenshots: stalled
verification and phone device overflow. The search refusal produced a console HTTP-500 warning; expected no-backup
service errors were visible in the scratch log. No comprehensive console/network clean-bill claim.

**Remaining/cleanup.** COM-09/10 stay partial. Verification completion/mismatch/QR, actual revoke/start-over,
older backup recovery, encrypted files/threads, cross-user trust, outsider/key helpers, call E2EE, notification
provider/background behavior and scheduled DND remain pending, as do dark/Standard/TUI and physical devices.
B primary name, verified-only setting, C notifications/receipts/sounds/previews, both private-room notification
levels, mute and DND hours restored as above. Retained encrypted room 100153, events 2–5, three browser crypto
stores/devices and B's test backup in the disposable environment. No new grants; no secret recorded in repository
evidence. Reset viewport, closed all three temporary tabs and verified empty browser inventory. Stopped PID 42322
with SIGINT, successful session exit; verified server, scratch PostgreSQL and port 18872 listener absent. No logout
or persistent credential/device deletion claimed. Review documentation remains uncommitted.


### COM-B06 — Mail setup, inbox triage and compose/reply, 2026-11-16

**Scope/runtime.** COM-01–04 and supporting COM-06 import; review only on unchanged source
`63f84fea38c13c0c000bae0b26e5e96a12ce45ab`, the retained isolated runtime `/tmp/mr-ui-four-apps-zf5098dh`,
same six individually linked components, no addons, binary SHA-256
`a83c6f287aa9a12b9feb1b9b23dece06813e254e91bd21f19a209307cfc54e2f`. Initial sandbox startup failed to bind;
approved restart PID **43053** began 2026-11-17 01:39 UTC (Nov 16, 19:39 America/Chicago), serving loopback 18872.
Scheduled jobs, external protocol listeners and IMAP IDLE remained disabled; mail hosts restricted to localhost.
Existing B at 127.0.0.1; existing administrator John Doe at `comms-admin.localhost`. Material light/default
comfortable, most actions 1280×720, composer inspected at 390×844 and final Sent at 1920×1080; DOM widths matched
those viewports. No builds, tests, acceptance runs, external providers, real mail or application changes.

**Permission boundary.** Ordinary `calls.client.b` (BASIC_COMMS_USERS) entered a valid hosted address and reached
Connect, then Next refused: “Only a mail administrator makes an account hosted here; ask one, or add an account of
another server.” A planned fixture grant of only EMAIL_ACCOUNT_HOSTED was rejected by automatic approval review
because it would expand access beyond the review request. The grant script did not run; no group, membership or
permission was added. Continued with the already-authorized administrator fixture, using its own new account.
This is a broad-holder success, **not** a narrow-holder or ordinary-user success. No ownership reassignment or
other workaround to the rejected grant. Narrow-holder setup and ordinary/restricted populated-mail work remain open.

**Account setup.** John Doe followed Add an account → Address (`com-b06@review.invalid`, display name
`COM B06 Review`, Hosted here) → Connect → Test → Options → Finish → Activate account. Connect described a paused
account without a password; Test said nothing to sign in to. Options saved `COM B06 local mail` and Only what I link;
Finish repeated address, hosted delivery and private-until-linked filing. Activated **account 100102** displayed
Delivered here, six folders and Open the Inbox, without claiming remote sync. No provider handshake, domain routing
or gateway delivery was tested by this wizard. Source and screenshot are reconciled accordingly in COM-UI-019.

**Local mail fixtures.** Separately from the UI walk, admin Tools services created EmailServer **COM_B06_SINK**
(`127.0.0.1:18873`, no TLS/authentication, no external host) and attached it only to the new fixture account.
A Python stdlib SMTP sink captured MIME/envelopes under `mail-capture-b06/`; one direct loopback probe verified it
before any UI send. This bypasses transport configuration as fixture preparation, not a passed setup UI.
User-requested curl transfer imported a three-message `.mbox` into Inbox **100000**: original agenda with a 33-byte
text attachment, its reply, and an independent note. Import reported **3 imported / 0 duplicates / 0 failed**;
repeating the identical file reported **0 imported / 3 duplicates / 0 failed**. Prepared imports are not inbound
mail delivery. All addresses end in `.invalid`; no network mail left the local sink.

**Inbox triage.** Inbox showed two conversations, the agenda with two messages. Expanded the earlier message,
read both bodies, opened its More → Print or view source, inspected sender/recipient/account/folder and Headers
and source. The attachment's curl download returned the expected 33 bytes. The visible EML/Print links instead
returned 404 through `/apps/Comms` (COM-UI-016); no corrected-route substitute is counted as a passed output.
Open in Inbox returned the thread in All mail. A no-match query showed No conversations match; Clear search
restored the inbox. Advanced Subject + Has attachment returned the agenda thread; saved `COM-B06 attachments`,
cleared search, then selected the saved search and recovered the same query/result. Marked the independent note
unread, filtered Unread, archived it (empty unread Inbox and Archive count), then Undo restored it. Marked it read
again and cleared the unread filter. No label/move/snooze, spam/block/unsubscribe, calendar or bulk-action success
claimed. Imported messages began read; the explicit mark-unread step supplied the unread fixture.

**Reply/draft/send.** Reply on the latest received agenda message selected the expected identity, recipient,
subject and quoted message. Typed a reply, popped out to a dialog, expanded quoted text and observed Saved.
Closing the dialog returned the same docked composer; closing that and opening Drafts restored the body,
recipient and quote. Send showed Sending… / Undo; immediate Undo restored the draft. Resending reached the
loopback sink once with `In-Reply-To: <com-b06-2@review.invalid>` and the expected reply plus quoted HTML.
The existing browser `sendDue` timer dispatched the undo-held message despite scheduled jobs being disabled;
this does not establish future scheduled delivery after closing the browser. The Sent thread contained three
messages. No duplicate click/lost-response idempotency or independent recipient reading was tested.

**New compose, recipients and recovery.** Subject/body survived missing-recipient refusal and a malformed
`invalid-recipient`; the latter error appeared twice in one notification (COM-UI-017). Correcting To allowed the
message to send. Opened Schedule send and canceled without scheduling. An initial fast Bcc entry followed by Enter
and opening Send options did not establish a visible committed chip; its subsequent captured message contained only
To. A similar fast To entry in the next draft did not remain. Treat this as an **unfinished recipient-entry/timing
branch**, not proof that a committed recipient was dropped: repeat with manual keyboard cadence, pending server
search/autosave and blur before identifying a root cause. No transport/privacy defect is inferred from those inputs.

A separate Bcc entry, inspected before and after Enter, produced an explicit `hidden@review.invalid` chip, retained
in the phone composer screenshot. With To empty, Send returned Add a recipient in To (COM-UI-018). Adding and
confirming `receiver@review.invalid` permitted send. Sent displayed both To and Bcc to the sender; captured SMTP
envelope contained both recipients and MIME contained **no Bcc header**. The sink held exactly **three application
messages** (reply, corrected new message, To+Bcc check), plus its one readiness probe. These are local SMTP acceptance
and content checks, not remote delivery/read confirmations. No outgoing attachment, Cc/Reply all/forward, Files
provider, scheduled-send execution, offline/conflict, failed SMTP or revoked-send branch exercised.

**Presentation/evidence.** The 390×844 composer kept sender/recipient chips, subject, body, toolbar and Send within
390px; the virtual keyboard/touch/native app was not available. Final Sent at 1920×1080 had readable folder/list/
message panes; both screenshots were visually inspected. Dark, Standard and TUI remain pending. The local evidence
`basic-comms/batch-06/` (not kept) included runtime metadata, `01-hosted-permission-refusal.txt`,
`02-hosted-test.txt`, `03-hosted-finish.txt`, `04-account-active.txt`, `05-import-{1,2}.json`, `06-thread.txt`,
`07-message-detail.txt`, `08-{eml,print,attachment}.response`, `09-reply-saved.txt`, `10-reply-reopened.txt`,
`11-undo-restored.txt`, `12-invalid-recipient.txt`, `13-unread-filter.txt`, `14-saved-search.txt`,
`15-capture-summary.json` and three captured `.eml` files, `16-sent-new-message.txt`, `17-phone-compose.{txt,jpg}`,
`18-bcc-only-refusal.txt`, `19-final-sent.{txt,jpg}`, `20-console.json` and cleanup metadata. The sampled console
contains HTTP-500 warnings matching invalid-address and Bcc-only refusals; it is not a comprehensive network audit.

**Proposal/verification handoff.** Added COM-UI-016–019; Comms-Messaging and the archived framework plan unchanged.
Preserve the built email flows when reorganizing the shared app, distinguish email from chat/network-room privacy
and delivery semantics, and retain current mount context for outputs. Existing `HostedMailAddress` asserts the
hosted permission's holder/non-holder and external-account distinction; `BasicCommsComposeRef` asserts save/send
client-ref retry behavior and undo/resend state. These source-read tests were **not run**, and do not prove this
browser walk's narrower grants, keyboard entry, Bcc-only path or output links. Future fixes need focused regression
checks of mount-derived links, error aggregation and recipient validation; extend future BasicCommsMailWalk acceptance
for complete provider, responsive, ordinary/restricted and capture workflows. No new regression page sweep.

**Cleanup/remaining.** Inbox/read/archive/filter changes restored; no drafts or held sends left in the observed
lists. Retained new hosted account 100102, its sink record, imported/sent mail, attachment and saved search only in
the disposable environment; no permission changes or user credential changes. Browser viewport reset, both temporary
tabs closed, empty browser inventory. Server SIGINT/session exit 0, SMTP sink SIGINT/exit 130 (expected Python
KeyboardInterrupt); verified server, embedded PostgreSQL and ports 18872/18873 absent. Removed curl cookie jars and
scratch operation file. Runtime fixtures/MIME and ignored evidence retained. COM-01–04/06 remain partial, with the
permission and external-provider prerequisites above; identity/rule/out-of-office and shared-mailbox workflows are
still pending. Review documentation remains uncommitted; no fixes.

### COM-B07 — Identities, rules, out-of-office and shared mailboxes, 2026-11-16

**Scope/runtime.** COM-05/06 plus COM-01/03/04/18 consumers, unchanged source
`63f84fea38c13c0c000bae0b26e5e96a12ce45ab`, retained `/tmp/mr-ui-four-apps-zf5098dh`, same six individually linked
components/no addons and binary SHA-256 `a83c6f287aa9a12b9feb1b9b23dece06813e254e91bd21f19a209307cfc54e2f`.
Initial PID 43960 was stopped cleanly to enable a temporary inbound SMTP fixture; PID **44113** started
2026-11-17 02:02 UTC (Nov 16, 20:02 America/Chicago). HTTP 18872, incoming SMTP 18874 and capture sink 18873 were
loopback-only; SMTP allowed only 127.0.0.1, outgoing mail hosts restricted to localhost. Jobs and IMAP IDLE remained
disabled. Existing administrator John Doe owned account 100102; ordinary `calls.client.b` and `calls.client.c`
(BASIC_COMMS_USERS) used separate hostnames. Only synthetic mailbox membership changed, no global grants or
credentials. Material light at default 1280×720; no dark, 1920/390, Standard, TUI or physical-device pass this batch.
No builds, tests, external provider connections, real mail or application changes.

**Identity → compose.** Added `COM B07 Alias <alias-b07@review.invalid>` with reply-to
`reply-b07@review.invalid`, a distinct signature, above-quote placement and replies/forwards enabled; made it default.
New Compose selected that alias and inserted the signature. Sent **COM-B07 alias identity** to the local capture;
MIME had the selected From, Reply-To and signature. This proves the new-compose consumer, not actual provider alias
permission or reply/forward placement. Original identity/default restored after the walk; alias retained nondefault.

**Rule preview → incoming mail → run.** Created **COM-B07 flag review sender**, account 100102, From contains
`sender@review.invalid`, Flag action. Before saving, Test showed **3 of the newest 3** match and explicitly did
nothing. Saved enabled. Actual loopback SMTP delivery of **COM-B07 automatic rule check** created message 100052
and flagged it automatically. Run now on Inbox/all enabled rules reported **4 matched / 4 actions**; the rule then
showed **matched 5 times** (one automatic plus four manual). Edited the condition to a nonmatching address, Test
reported **0 of the newest 4**, canceled; subsequent rule list retained the original condition. No second rule,
reorder/stop interaction, invalid action, failed action, block/unblock or permanent deletion exercised. Turned the
rule off at cleanup and bulk-cleared its flags; Flagged showed Nothing flagged.

**Automatic replies and audience.** Enabling with an empty body refused with “Write the reply people get,” retaining
the form. Saved distinct public/internal bodies, no start/end dates, four-day repeat interval and **My contacts and
people inside the organization**. Screen showed On now. Inbound SMTP from `outsider-b07@outside.invalid` produced
a captured public reply despite no contacts integration (COM-UI-020); repeating that sender produced no second
reply. A sender at `review.invalid` produced the distinct internal body. A separate external message carrying
`Auto-Submitted: auto-generated` was suppressed, with that reason in the log. Changed audience to **Only people
inside the organization**; a new outsider was suppressed with explicit not-internal log reason. Turn off returned
Off and retained content. Captured replies carried Auto-Submitted: auto-replied, In-Reply-To and the default alias/
Reply-To. This was the actual incoming-delivery path, not a direct invocation of the auto-reply service. All addresses
were synthetic and all outgoing bytes stayed in the local sink. Date scheduling, every other loop guard, contacts
provider success/failure, repeat expiry/re-enable, multiple accounts and transport failure remain pending.

**Shared mailbox, ordinary members and stale rights.** Owner changed this disposable hosted account to Shared,
added B with Read and C with Read and send. Both saw its populated Inbox. B could open/read a message and its
unread count fell; the reading pane explicitly explained no-send access. B's active Archive control nevertheless
refused at submission (COM-UI-021). Account details showed read-only access and Leave, with management controls
absent. C sent **COM-B07 shared member send**, captured with the shared alias/signature. C then saved
**COM-B07 revoked send draft** to `must-not-send@outside.invalid`. Owner downgraded C to Read; C's still-open
composer retained the selected alias, but Send refused “Choose a mail account to send from.” Subject/recipient/body
remained. No message to that recipient reached capture.

B canceled Leave once, then confirmed; account list became empty with add-account guidance. Reopening the former
Account URL reported **Email account 100102 not found**. Owner list now contained only C. Owner confirmed removal
of C; owner page said Nobody shares it yet, and C's refreshed Inbox showed no account/mail. Owner still saw the
saved revoked-send draft **100061**. These checks establish scoped read/send/refusal and member removal, not
manager/last-owner transfer, complete stale-helper/attachment isolation or removing the account itself. Account
100102 remains Shared; its original Hosted kind was not restored through the UI, which now offers Personal/Shared.

**Capture, evidence and verification handoff.** Sink contains exactly **four B07 messages**: alias compose,
shared-member compose and two automatic replies (one external public, one internal). Earlier B06 captures are
separate; no revoked draft, repeated-sender, automated-sender or internal-only outsider reply appeared. Source-read
`BasicComms` feature **out of office retains user-zone date strings and supplies instants to the static form** checks
date/zone mapping and disabled-form output, not actual audience/delivery. `BasicCommsSync` feature **a caught-up
cursor answers reset when its user is added to an account, and again when removed** checks membership cursor reset,
not action gating or stale-composer explanations. Neither test was run. Later fixes need focused regressions for
no-hook/empty/failing contacts classification and capability/error contracts; complete policy/shared mailbox walks
belong in acceptance and run only when requested or when those tests are added/changed.

The local `basic-comms/batch-07/` (not kept) contained runtime metadata;
`01-identity-saved.txt`, `02-rule-test.txt`, `03-inbound-rule.json`, `04-rule-run.txt`,
`05-rule-unsaved-test.txt`, `06-ooo-outsider.json`, `07-ooo-repeat.json`, `08-ooo-internal.json`,
`09-ooo-auto.json`, `10-ooo-contacts-enabled.{txt,jpg}`, `11-capture-summary.json` and four captured MIME files,
`12-internal-only-probe.json`, `13-ooo-off.txt`, `14-shared-members.txt`, `15-readonly-archive-refusal.txt`,
`16-readonly-message.txt`, `17-revoked-send.txt`, `18-left-account.txt`, `19-left-account-deep-link.txt`,
`20-member-removed.txt`, `21-members-cleaned.txt`, `22-rule-off.txt`, `23-identity-restored.txt`,
`24-flags-cleared.txt`, `25-retained-draft.txt`, `26-final-ooo-off.{txt,jpg}`, `27-mail-log.txt` and cleanup metadata.
Contacts-audience and final Off screenshots visually inspected. No comprehensive console/network clean-bill claim.

**Findings/proposal/cleanup.** Added COM-UI-020–022. Comms-Messaging changes are recommendations in this register;
that proposal and archived build record remain unchanged. COM-05/06 and consumer activities stay partial with the
branches above, TextBlocks and alternate modes pending. Original default restored, rule/OOO disabled, flags cleared,
B/C membership removed. Retained alias, disabled rule/OOO configuration (internal-only audience), Shared account,
new incoming/sent fixtures and one unsent draft in the disposable database; no broad permission changes. Closed all
three temporary tabs and verified empty browser inventory. Runtime SIGINT/session exit 0; sink SIGINT/exit 130
(expected Python KeyboardInterrupt). Verified server/scratch database processes and ports 18872/18873/18874 absent.
Restored scratch configuration to remove the temporary incoming SMTP listener. No fixes, commit or test execution;
review documentation remains uncommitted.

### COM-B08 — Text blocks, rule ordering, date windows and shared mailbox lifecycle, 2026-11-16

**Scope/current source.** COM-05/06 plus COM-02/03/04/18 consumers at pulled HEAD
`5b7413eb14ce9b182e1d74e438b2b0b0dff9413c`. Reviewed the incoming changes before continuing: renderer/static form
and TUI changes warranted a fresh binary; this batch's text-block/rule/OOO/lifecycle sources were unchanged. The
Settings index Call handling card changed outside this batch. Earlier findings remain historical observations,
not implicitly fixed or retested. `./moq build --debug -j 4` succeeded in about 35 seconds, with the linker warning
that the large `__eh_frame` section may affect exception-handling performance. No tests or acceptance suite ran.

Reused `/tmp/mr-ui-four-apps-zf5098dh`, the retained disposable database and six individually linked components
(framework, webroot, tools, basic-comms, dev-aide, example), no addons. Binary SHA-256
`1c73abd67625c37438be4fe385a5654cd84ab86e2ab5ad79ee04c51cc0e67c4b`; PID **45368**, started
2026-11-17 03:00:31 UTC (Nov 16, 21:00 America/Chicago). HTTP 18872, incoming SMTP 18874 and capture sink 18873
were loopback-only; inbound allowed 127.0.0.1, outgoing hosts restricted to localhost; jobs and IMAP IDLE disabled.
Existing John Doe owner and ordinary Calls Client B/C used separate hostnames. John's displayed zone was
**US/Central**; no clock or zone changes. Material light 1280×720 only; dark, 1920/390, Standard and TUI remain pending.

**Text blocks → composer → ordinary group reader.** Owner created private **COM-B08 local response**, shortcut
`b08reply`, body `COM-B08 reusable answer. Local review only.` Save/list/search by shortcut worked. Changed its
name in Edit, canceled and reloaded: original retained. Compose's Text blocks button inserted its body; saved
**COM-B08 text block draft** unsent with no recipient. Typing `/` in the rich editor opened the picker, but then
typing the shortcut did not enter its search field. Repeated with separate open/type steps: focus was the popup
container and search remained blank (COM-UI-023). Clicking search and typing matched; selection inserted the block
and removed the pending slash. Escape returned focus to the editor. The retained draft contains the inserted text
and review keystrokes; it was never sent.

An earlier fast `/b08reply` attempt also opened Snooze; this was not reliably reproduced. While dismissing that
interruption, a stale automation target selected a snooze for B07 message 100059. Restored it through Snooze →
Tomorrow → Undo and verified Nothing snoozed. This is an automation detour with recovery evidence, not evidence
that typing itself committed a snooze or completion of the planned snooze workflow.

Empty block Save refused **Give it a name**, preserving the dialog. Supplying only **COM-B08 empty body check**
then saved an empty private block; record the accepted behavior without inventing a required-body contract.
Ordinary B initially saw none of the owner's blocks. B created **COM-B08 shared response**, shortcut `b08group`,
shared with **Comms users**. C saw **From Calls Client B, shared with Comms users**, without Edit/Delete controls.
B cleared the group and saved Just me; C's reloaded list was empty. No global grants changed for this check.
Rich/plain conversion, long bodies, duplicate shortcuts, group changes in a cached open composer, unauthorized
write attempts and alternate modes remain pending.

**Rule order and stop, through actual inbound SMTP.** On 100102, retained the B07 rule Off. Added enabled
**COM-B08 read and stop** (From contains `order-b08@review.invalid`, Mark it read, stop after match) followed by
**COM-B08 flag after** (same condition, Flag it, no stop). Delivered **COM-B08 order stop first**: message 100103
was read/unflagged; read/stop matched once and flag had not matched. Moved the flag rule above read/stop and
reloaded to confirm order persistence. Delivered **COM-B08 order flag first**: read and flagged; counters showed
flag once/read-stop twice. This demonstrates automatic delivery order and stopping, not a manual Run now repeat.
Disabled both new rules afterward and removed the new flag; Flagged showed Nothing flagged. Failed actions,
invalid conditions/actions, explicit stop-action variants, concurrent ordering and cross-account rules remain pending.

**OOO windows, refusal and actual captured reply.** On 100102, enabled existing internal-only content with subject
**COM-B08 window reply**. From Nov 17 09:00 / Until Nov 17 08:00 refused **The automatic reply ends before it
starts**, retaining dates and subject. Corrected Until to 10:00: **Starts Tue Nov 17, 9:00 AM**, dates persisted on
reload. A fresh sender `future-b08@review.invalid` produced no captured reply. Changed to Nov 16 20:00–23:00:
**On now, until Mon Nov 16, 11:00 PM** at about 21:06 local; mail from `active-b08@review.invalid` produced exactly
one captured reply with the expected subject, internal body and matching In-Reply-To. Changed to Nov 16
18:00–19:00: **Ended Mon Nov 16, 7:00 PM**; `expired-b08@review.invalid` produced no additional reply.

All three messages arrived through the real local SMTP listener, from distinct internal senders. The B08 sink
contained exactly one MIME message, to the active-window sender. This checks window evaluation at incoming
delivery, not a job wake-up or a natural boundary crossing. Date equality/exact boundaries, DST, apply-all,
provider failure and the earlier contacts-audience defect were not retested. Turned OOO off, cleared both dates,
restored **COM-B07 away reply** and verified Off with original bodies/audience/repeat interval retained.

**Owner keep-mail lifecycle.** Inspected and canceled both Remove, keep mail and Remove and delete confirmations
on existing account 100102; did not remove it or its drafts. Through Add Address → Connect → Test → Options →
Finish created **com-b08-life@review.invalid**, Shared, delivered here, name **COM B08 retained lifecycle**,
account **100204**. No incoming server, password or remote credentials; Test said Nothing to sign into; options
showed Nobody shares it yet. Activated it and delivered **COM-B08 kept lifecycle mail** through local SMTP:
Inbox showed message **100109**. Owner confirmed **Remove, keep mail**. Active accounts returned to 100102 only;
Removed accounts showed 100204 with **1 message kept here**. Inspected **Delete with its mail** confirmation
(permanent deletion, filed messages kept, server mail untouched), then canceled; no purge occurred.

The old Account URL returned **Email account 100204 not found**. Supplemental RCPT-only SMTP probe to its old
address returned **550 5.1.1 Recipient address rejected: User unknown**; reset without DATA. Ordinary outsider C's
account list was empty without a Removed section. C had never belonged to this account: this is outsider list
isolation, not former-member purge-right coverage. Removed exposes no Restore action; keep-mail retention must
not be described as restorable trash. Remote Pause/Resume was not offered for these gateway accounts without an
incoming server, consistent with `hasIncomingServer` gating in MailSettingsServices; actual IMAP/POP lifecycle,
record-linked retention and permanent purge remain pending.

**Approved ordinary manager lifecycle.** Automatic approval review initially rejected granting B Manage on 100102
without explicit authorization. The user explicitly approved that named fixture grant; it was applied only after
approval. Before that reply, the independent owner-only lifecycle above proceeded without additional membership.
B then saw **Shared · shared with you: you may manage**, settings/members/removal controls. B renamed 100102 to
**COM B08 manager rename** and saved; owner's reload confirmed persistence. B selected Personal and saved: refused
**This account is shared with 1 more person: remove them first, so only one is left, to make it personal**. Reload
retained Shared. B restored **COM B06 local mail**, inspected/canceled account-wide Remove, keep mail, then confirmed
removal of B's own membership. B's Account returned not found; owner's reload showed the original name and
**Nobody shares it yet**. Temporary permission fully removed; no global permission or credential changes.
Manager account-wide removal, ownership transfer/last-owner cases and competing managers remain pending.

**Evidence and verification handoff.** Added COM-UI-023 observed focus failure and COM-UI-024 proposal revision.
Comms-Messaging recommendations stay in this register; the proposal and archived build record are unchanged.
Source-read `BasicComms` feature **out of office retains user-zone date strings and supplies instants to the static
form** covers date/zone mapping, DST examples, clearing and preservation of HTML omitted by TUI, not actual inbound
window delivery. `BasicCommsTexts` tests phone/SMS text operations, not reusable email text blocks. Neither ran.
A later focus fix needs a focused component keyboard regression; the combined private/group block → compose →
ordered rules → OOO window → manager/retention flow belongs in the proposed **BasicCommsMailWalk** acceptance work,
which does not yet exist. Acceptance runs only when requested or when those tests are added/changed.

The local `basic-comms/batch-08/` (not kept) contained `runtime.json`, text-block evidence 01–05 and
24, rule delivery/order evidence 06–11 and 21, OOO evidence 12–20 and the sole captured MIME,
confirmation/lifecycle evidence 22–23 and 25–31, manager evidence 32–37, final flags/outsider/retained mail 38–40,
and `41-cleanup.json`. `05-slash-repeat.jpg` and `40-final-retained-mail.jpg` were visually inspected. No blanket
console/network-clean claim; selected UI snapshots, reloads, SMTP outcomes and capture establish only the branches
above. All activities remain partial.

**Cleanup.** Original account name/default identity retained; OOO Off with original subject/bodies, blank dates,
internal-only audience; all rules Off, no flags, incidental snooze undone, B membership removed. Retained only in
the disposable database: two owner-private blocks (including named empty block), B's now-private block, two disabled
rules, incoming fixtures, the unsent B08 text-block draft beside the B07 draft, and removed account 100204 with one
message kept. No permanent purge. Closed all three browser tabs and verified empty inventory. Server SIGINT/exit 0;
SMTP sink SIGINT/exit 1 with expected Python KeyboardInterrupt. Process/listener checks found no runtime, embedded
database or sink processes and no listeners on 18872/18873/18874. Restored pre-B08 scratch configuration, removing
the temporary incoming listener. No application fixes, test execution or commit; only this review document changed.

### COM-B09 — Reply/forward, attachments and inbox triage, 2026-11-16

**Scope/runtime.** COM-03/04 plus COM-05/18 consumers; unchanged HEAD
`5b7413eb14ce9b182e1d74e438b2b0b0dff9413c`, B08 debug binary SHA-256
`1c73abd67625c37438be4fe385a5654cd84ab86e2ab5ad79ee04c51cc0e67c4b`. Retained
`/tmp/mr-ui-four-apps-zf5098dh`, its disposable embedded PostgreSQL and the same six individually linked tracked
components, no addons. Server PID **46271** started 2026-11-17 03:21:59 UTC (Nov 16, 21:21:59 America/Chicago).
HTTP 18872 and capture sink 18873 loopback-only; outgoing mail allowed only to localhost. Incoming SMTP was not
enabled this batch: fixtures entered through the mailbox's actual import transition using curl. Jobs/IMAP IDLE
remained disabled. Existing John Doe owned shared account 100102; ordinary B, still without membership, supplied
one supplemental refused attachment download. No grants, credentials, global policy or application source changed.
B08 documentation changes were already uncommitted at entry and are preserved. No build, tests or automated suite.

Started Material light 1280×720 for reply-all, then measured **1920×1080** for desktop attachment/triage work and
**390×844** for a saved attachment draft. No dark/Standard/TUI or physical keyboard/touch-device pass. Browser tool
interaction is not a complete assistive-technology walk. All addresses/content were synthetic and sends stayed in
the local capture sink.

**Reply all → draft → capture.** Imported **COM-B09 reply all and attachment**, message 100153, from
`sender-b09@review.invalid`, Reply-To `reply-b09@review.invalid`, To the fixture mailbox and Cc
`colleague-b09@review.invalid`, with **COM-B09-original.txt** (29 bytes). Also imported independent triage message
100154. Reply all selected the mailbox identity, the Reply-To as To and the colleague as Cc, excluding the mailbox
itself. Wrote a distinct response and expanded the original quotation. Closed, entered Drafts, reopened: body,
quote and recipients persisted. Sent once after the normal Undo window. Captured MIME had the expected To/Cc,
`In-Reply-To: <com-b09-1@review.invalid>`, original quotation and no inherited attachment. Sent reply 100155 joined
the original thread. Reply-signature placement, plain-text conversion, quote removal and other threading patterns
remain pending.

**Forward → upload/remove/resume → capture.** Used the original message's More → Forward, rather than the last
sent reply. New draft **100156** had no recipient, Fwd subject, original headers/body quotation and an independent
29-byte attachment copy. Wrote forward text and closed. The initial fast recipient-entry attempt did not survive
reopening; entered again, observed the chip, then confirmed persistence before Send. Treat timing/commit behavior
as the earlier pending fast-entry branch, not a proven new defect from an automation sequence.

Used curl, as requested, to upload **COM-B09-upload.txt** (49 bytes) to that closed draft through Compose/upload.
Reopened: original and added file both listed. Removed only the added file in the UI and closed. A supplemental
chunked upload used a new **COM-B09-chunked.txt** of 262,188 bytes: first 262,144 accepted/incomplete, repeated offset
0 refused with received still 262,144, final 44 bytes accepted/complete, then attached by upload ID. An initial
probe omitted the required client-generated upload ID and was refused; corrected the fixture to the documented
ID/minimum-chunk contract, without changing settings. This is HTTP upload/resume evidence, not browser file-picker,
progress/cancel or offline-host coverage.

Reopened the forward with the chosen recipient and exactly two attachments; sent to `forward-b09@review.invalid`.
Capture contained original and chunked file with matching names, sizes and SHA-256, and no removed 49-byte file.
Forward had no In-Reply-To; reply and forward headers were distinct. Curl download of original 100051, forward
copy 100056 and chunked file 100057 all returned 200 and matched captured/source bytes. Ordinary B's otherwise
identical original download returned **HTTP 500, Attachment not found: 100051**, without attachment bytes. This
checks one owner/nonmember boundary, not every helper or changed-role race.

**Save to Files → Attach from Files → recover draft.** Initial Attach from Files showed an empty My files view,
disabled Attach and an effective Cancel. Saved the original attachment from its message into **My files**;
Compose's next picker listed **COM-B09-original.txt · 29 B**. Selected it (real checkbox state exposed here), then
**Attach 1**. New **COM-B09 Files round trip** draft **100159** retained its independent file on close/reopen.
Download 100059 matched the original's SHA-256
`6e744b87b3b7134a24ded513627a35f8d721e8828c193d45715eab3d91379431`. Phone-width inspection showed a readable
attachment chip and reachable composer actions. No recipient/body added and no send: retained as a disposable
recovery fixture. Drafts nevertheless says **To: me** (COM-UI-028). Provider-folder search, collisions, oversized
link fallback, upload interruption, inline/CID files and missing-byte recovery remain pending.

**Labels and folders.** Created **COM-B09 Follow-up** (label 100000); toggled/applied it to triage message 100154.
The label dialog's visual check icon changed but its accessible button state did not (COM-UI-025). The label rail
entry found the message. Selected it, opened Move to, tried a no-match folder search, cleared it, then **Create and
move** to **COM-B09 Review** (folder 100102). That folder showed the message with its label; revisiting the label
also found it across folders. Immediately after the move the optimistic label list temporarily said empty; revisiting
resolved it. Do not report label loss or an Inbox-only label query. Removed the label assignment during cleanup;
retained the empty disposable label/folder definitions.

**Snooze, Spam and Trash.** A past custom snooze date Nov 15 08:00 refused **Snooze until a time in the future**.
The dialog closed and reopened blank. Tomorrow's preset showed Nov 17 08:00 and Snoozed contained the fixture.
No persistent Unsnooze action was offered (COM-UI-026). The notification expired during inspection; an early
replacement/Undo attempt did not establish cleanup, so repeated in the same view using fresh controls and promptly
clicked Undo. Final read endpoint showed no snooze. No job wake-up or natural clock-boundary claim.

Report spam moved the fixture to Spam. Selected-row More → **Not spam** returned it to Inbox. Delete moved it to
Trash; inspected its detail and restored through More → Move to → Inbox. No permanent deletion activated. Later,
after Block sender moved the original back to Spam, clicking the detail button accessible as **Report spam** again
returned it to Inbox; tooltip was **Not spam** (COM-UI-027). Trash row/detail Delete labels also fail to disclose
permanence, confirmed from handlers only. This is a naming mismatch, not a claim that the Spam recovery operation
was wrong. Final junk/trash/snoozed lists were empty and original message 100154 was read in Inbox with no flag or
label. Multi-row mixed folders/failures, archived-thread variants and independent messages under selection remain
pending.

**Block, unsubscribe and invitation.** Canceled Block sender confirmation once, then applied it to
`sender-b09@review.invalid`. It moved the original message to Spam; Rules showed the address under **Blocked
senders**, not matched yet. Used Unblock → confirm; block entry disappeared, other three review rules remained
Off. No subsequent inbound filtering or re-blocking claim. A fixture-script path mistake then reimported the first
mbox: one existing message skipped and one duplicate triage message **100157** imported because the original was
then in Spam. Corrected the path and imported invitation/list message **100158**. The extra synthetic row is
retained; do not treat this setup detour as independent proof of a deduplication defect.

The invitation displayed **COM-B09 local review**, Nov 17 10:00–10:30 local, location and organizer, plus its ICS
attachment. Framework-only runtime offered no Accept/Decline controls, consistent with no invitation response
provider. Its List-Unsubscribe mailto entry exposed Unsubscribe; confirmed the dialog and captured exactly one
**COM-B09 unsubscribe** to `unsubscribe-b09@review.invalid`. This proves the request was sent, not that any external
list stopped delivery. No network unsubscribe page, one-click HTTPS fallback, remote-image trust or provider-backed
calendar event/response was exercised.

**Findings and verification handoff.** Added COM-UI-025–028 as observed UI findings and COM-UI-029 as a proposal
revision. Comms-Messaging itself and the archived build record remain unchanged. The existing `BasicCommsInbox`
feature **the framework reads a message's invitation; with no invitation provider of an app the user may open it has
no answers and its answer is refused** asserts parsed details, `canRespond == false` and a refused answer.
`BasicCommsFiles` features **Attach from Files copies a drive file onto a draft; another user is refused the same
file** and **Save to Files copies a mail attachment into a folder, renamed the second time; another user is refused**
assert copied bytes/location, retained originals, collision renames and refused access; they do not establish the
live picker, accessible state or mobile layout. Source-read only, none run. Fixes later need focused semantic/action
and recipient-summary regressions; extend the proposed mail acceptance walk for complete reply/attachment/triage
recovery, running acceptance only when requested or when those tests are added/changed.

The local `basic-comms/batch-09/` (not kept) held runtime metadata; import/reply evidence 01–04;
upload/picker/forward/capture 05–09; labels/folders/snooze 10–14; Spam/Trash 15–17; thread/download evidence 18–19;
block confirmation 20; invitation import and reimport detour 21; Files round trip/phone/outsider refusal 22–24;
invitation/unsubscribe/block cleanup 25–29; final state/download 30; final capture summary 31; reopened draft 32;
and cleanup 33, plus three MIME captures. Screenshots 10, 23 and 32 visually inspected. No blanket console/network
clean-bill claim. The final capture count is **three**: reply-all, forward and mailto unsubscribe. All activities
remain partial with the named continuations above.

**Cleanup.** Retained the new synthetic messages (including duplicate 100157), sent mail/captures, saved My files
copy, one new unsent attachment draft, and empty custom label/folder only in the disposable runtime. Original triage
message restored and sender unblocked; no grants or credentials changed and no purge. Prior B07/B08 drafts/settings
retained. Removed curl cookie jars. Closed the one temporary browser tab, verified empty inventory and reset the
viewport override. Runtime SIGINT/exit 0; sink SIGINT/exit 1 with expected Python KeyboardInterrupt. Process and
listener checks found no review server, database or sink and no listeners on 18872/18873/18874. Scratch configuration
unchanged. No application fixes, builds, tests or commit; only this review document changed.

### COM-P01 — Proposal revision and source audit, 2026-11-16

**Scope.** Not a walk. The user asked for both plans to be reviewed against each other and the source, for the
proposal to be refined, and for an implementation plan in it. Documentation only:
[Comms-Messaging.md](archive/Comms-Messaging.md), this file and the plans README. No runtime, build, test, fixture or
application change. No activity status changes.

**Method.** Three read-only source audits (the chat client, the chat, push and call services, and the mobile and
desktop hosts with the test tooling), then each cited line re-opened at source `5b7413eb1`. A claim that could not be
re-opened is labelled static.

**What changed in the proposal.**
- §1 is an inventory with Built, Partial and Planned. It records PR #203, the three layout thresholds, the mail
  workflows to keep, and the gaps that remain on a phone.
- §2 to §8 carry this register's revisions: one paging rule and new sources for the list services (COM-UI-005, 010),
  the Info rules (008), the palette instead of a second Ctrl+K (006), the lock as E2EE only (001), the call rule
  (004), what a push promises (015).
- §18 is the implementation plan: phase 0 is this review's chat defects, then phases 1 to 9. §19.1 lists the
  decisions; §19.2 the open questions, each with a recommendation.

**Decided by the user in this revision.** Every call in an encrypted room is E2EE, direct rooms included, with no
fallback. Mute keeps its built meaning. A phone notification for an encrypted room shows the room and sender, not the
text. The built thresholds and room-row swipes stay.

**Findings.** States of COM-UI-001–022 updated in the register. COM-UI-030–037 added as static findings; none is
observed, and each names how to confirm it. One claim from the audit was dropped on re-opening the source: an owner
succession does send the heir's membership change (`append#Event`, ChatServices.xml 486–494).

**Merge with B08 and B09.** This revision and batches B08 and B09 were written at the same time from `5b7413eb1`,
and both numbered new findings from COM-UI-023. The reviewer's seven keep their numbers (023–029), since B08, B09
and the ledger cite them. This revision's static findings moved to 030–037. Then:
- The five observed findings of B08 and B09 (023, 025–028) were re-opened at their cited source lines. All five
  hold. Source notes were added to 026 and 027; 027's note on permanent deletion is static and not activated.
- The two proposal revisions of B08 and B09 (024, 029) were carried into the proposal: its §1 Mail row and the
  “Mail stays working” rule of §18.2. That makes ten incorporated.
- B08 and B09 say the proposal is unchanged. That was so in the reviewer's copy when they were written.

**Not done.** No external fact of the proposal's RCS part was checked again. Calls (COM-11–16) remain unwalked, so
the proposal's §8 baseline rests on source and guides only.


### COM-R01 — Refinement: decisions and the defects fixed, 2026-11-16

**Scope.** The user asked to resolve the issues of this review and of the Comms Messaging plan before the plan's
build. Not a walk: source changes with focused regression checks. No activity status changes; each fixed finding names
what a walk should retest.

**Decided by the user.** Bcc-only mail is allowed (COM-UI-018). "Contacts and people inside" with no contact hook means
people inside only, and the screen says so (COM-UI-020). The open questions of the plan's §19.2 are decided there
(§19.1), among them mail staying in the Inbox with a line on a person's row (COM-UI-019, 022, 024, 029).

**Commits.** `d9eefae10` the plan's decisions; `d34cc6645` COM-UI-020 alone; `5f4787d0f` and mr-boss `cc929f2d` the
other mail defects; `82affc535` the plan's phase 0. Causes confirmed in the source: 012 (no `Sas.accept()` on the side
that did not start the comparison), 014 (a wrapping flex column sized by a long browser name), 017 (the strict save's
thrown text added to the errors it brought back).

**Checks.** moqui-mail `the_automatic_reply_goes_to_its_audience`, `drafts_send_now_scheduled_held_and_failed`,
`a_message_to_bcc_only_says_undisclosed_recipients`, `find_messages_views_threads_and_cursor`; moqui-core chat_tests
`the_files_and_the_threads_of_a_room_are_listed`, `the_last_owner_leaving_passes_the_room_on_automatically`; specs
BasicComms, BasicCommsInbox, BasicCommsChatChanges, BasicCommsChat, BasicCommsEncrypted, mr-boss Inbox, Compose and
MailSettings; client CryptoFlow (`--serve`), ShellSync (`--offline`) and webroot WebrootChat. The 017 and 012 checks
were run once without their fix and failed. My devices was measured at 390×844 with a probe page, since removed.

`./moq test-framework` passed in full; the basic-comms client suite measured 8.2 s against its budget of 7 s (the
CryptoFlow verification adds about 2 s); the user raised that budget to 9 s.

**Not done.** No walk or acceptance run. The source checks of 016, 023, 025–027 do not drive a browser; their walks
remain.

### COM-R02 — P1 and P2 dispositions

| COM-UI ID | Disposition and evidence |
| --- | --- |
| 001 | Phase 3 reserves the lock for E2EE and separates private membership from encryption. The room-label rules are covered by `WebrootChat`. |
| 003 | The revised phone-layout inventory records the full room, compact tray and host home. Phases 1, 6 and 7 built on those surfaces. Physical gestures remain device checks. |
| 004 (P1) | Required encryption includes direct rooms. `CallEncryption` passed all eight features, including unsupported clients, guest and phone refusal, and the plain-room choice. Live-media retest remains pending. |
| 005 | Activity returns its row ID and uses it through viewport refresh and pagination. A fresh first page resets the cursor across a gap. Reactions and Threads take the fresh cursor whenever their ranking changes. `BasicCommsDetails` and `ShellSync` covered identical-looking rows, a demoted row, a filter change and late responses. |
| 007 | Full Chat, compact lists and the shell use the shared user-zone time helpers. `WebrootChat` and `ShellSync` cover zones different from the browser’s. |
| 008 | Message Info reads the current event. Bridge acknowledgements and member read positions have separate meanings, and receipt preferences govern the names shown. See `WebrootChat` and `BasicCommsBridges`. |
| 009 | The Leave preview and the service break equal join-time ties by user ID within the eligible role. `BasicCommsDetails` checked the preview and actual promotion with two moderators who joined together. |
| 010 | Whole-message file pages and equal-date thread cursors retain their regression coverage. The Rust chat tests and `BasicCommsDetails` passed the file and thread boundaries. |
| 012 (P1) | Both served `CryptoFlow` features passed. Two browser devices displayed the same seven emoji, confirmed each other and recovered the backup key. The original settings-screen walk is recorded under B05 and phase 12. |
| 013 | An encrypted send identifies excluded devices and offers verification. A receiver’s withheld-key explanation distinguishes an unverified device from missing history. See `WebrootChat` and the phase 3 review. |
| 014 | My devices wraps long device names and keys. Phase 12 checked the screen at 390 × 844 in light and dark themes. Physical keyboard and TUI checks remain in the walk record. |
| 015 | The server applies the same reply qualification to Activity and to the recipient’s socket event. A served `ChatReplyNotice` test observed exactly one desktop callback for a direct reply, a reply in the viewer’s thread and a reply in a thread the viewer had contributed to. An unrelated thread reply remained silent. The worker regressions cover DND hold, read/clear, retry and expiry. |
| 016 | MessageDetail resolves the .eml download and print links under the app that mounted it. `BasicCommsInbox` checks the route construction. |
| 018 | Bcc-only mail is allowed. The mail regression checks the SMTP envelope and the undisclosed-recipients header. |
| 019, 022 | The messaging plan keeps mail in the Inbox, with a mail line on a person’s row. Sender identities, mailbox permissions and the automatic-reply audience remain mail rules. See Comms-Messaging §§18.2 and 19.1. |
| 020 (P1) | The focused Rust test `the_automatic_reply_goes_to_its_audience` passed, including the inside-only fallback when a contact provider is absent. |
| 021 | Inbox checks the actual account for row, message, shortcut and bulk actions. Read/unread remains available to a read member. Refusals preserve selection and a pending draft. `MailActions` checked individual and scoped bulk targets, partial failures and delayed responses. `BasicCommsInbox` checked the stored draft after a send-right downgrade. |
| 023 | The mounted Compose regression exercised slash activation, Enter selection and Escape cancellation. Enter and Escape during input-method composition leave the candidate text alone. Focus and the insertion point return to the editor after the picker’s close animation. |
| 024 | Plain Compose inserts the complete converted block at the caret or selection, including paragraph breaks. The picker reloads authorized choices on each opening and discards older replies. `MailActions` checked a revoked block and preserved previously inserted draft text. The ordered-rule, automatic-reply and mailbox-lifecycle decisions remain in Comms-Messaging §18.2. |
| 025 | The label picker exposes checked, unchecked and mixed states. `BasicCommsInbox` checks the checkbox markup. An assistive-technology walk remains pending. |
| 026 | A thread opened by link derives its snooze deadline from its loaded messages. Undo after a bulk Unsnooze restores each conversation’s deadline. The mounted Inbox regression exercised both paths. |
| 027 | In Messages view the selected message’s own folder determines the action and its name. `MailActions` used an older Junk reply with a newer Inbox sibling, then the Trash equivalent. It checked Not spam from the header and keyboard, and confirmed Delete forever against the individual Trash message. `BasicCommsInbox` also checked the standalone all-in-view operation on a reply. BOSS supplies a separate all-in-view provider outside this review. |
| 029 | The revised mail contract retains reply addressing, independent attachment copies, folder and label semantics, Spam/Trash recovery, and provider-dependent invitation responses. B09 records the observed branches. |
| 030 | The framework’s own `ChatSetupData.xml` seeds the persistent mention topic. The base-only regression loads that file, sends an ordinary mention, counts one stored notification for the member and zero for the outsider. |
| 031 | Device-key sealing and registration passed the nine-feature `PushDevice` spec. Android's four `ChatRulesTest` cases passed on the JVM for channels, per-account tags, mute and preview text. Provider delivery and display on a locked phone still need a configured device. |
| 033 | Android asks the page to consume Back before falling through to native navigation. `WebrootVue.qvt.shell` passed all 36 features, including nested layers and history. `ShellSync` exercised a sheet, pane and room. The local adb device list and AVD list were empty, so the physical gesture remains unobserved. |

Two authors implemented the four batches and a third agent reviewed each. Re-review covered replies in mixed mail
folders, selection changes during pending requests, pagination after a ranking change, recipient-only chat signals,
and input-method handling in the text-block picker. The release-binary socket test exercised the final routing
change. The four BasicComms client specs passed all 23 features on the release binary. Their initial 13.8 seconds
fell to 9.0 seconds against the existing 12-second budget after the shell fixture waited for observable state
and used shorter asynchronous test animations. `cargo lint` and `cargo lint-min` passed. Screen lint checked
70,034 expression sites across 2,417 files with zero parse failures. The B01–B09 walk evidence and the ten P3
dispositions retain their original scope.

`CARGO_BUILD_JOBS=4 ./moq test-all` passed all eleven stages, including the BOSS consumers. The framework
server suite passed 882 features and the application server suite passed 4,961. The proof stages reported
eleven framework and three application feature skips. The BasicComms served client measured 8.9 s of 12 s.
Five component timings exceeded their nominal budgets in the full run. On the server, Framework took 29.5 s
of 29 s, BasicComms 10.0 s of 9 s, mr-mantle 751.4 s of 745 s and mr-pass 23.5 s of 23 s. The mr-boss
served client took 99.3 s of 98 s. A one-worker rerun of the two changed server components
(`./moq test --release --nobuild -- framework basic-comms --workers 1`) passed all 669 features.
Framework took 25.3 s and BasicComms 8.1 s. All budgets stayed at their existing values.

### COM-R03 — P3 audit and implementation plan

Two agents audited the P3s against `68ad143c0` on 2026-11-23. A third independently reviewed the source,
focused test output and revised plan, and signed off all ten dispositions and four proposed batches.
The B02–B09 observations refer to the builds walked at the time.
See the [batch results](#batch-results) for implementation, review corrections and regression evidence.

| COM-UI ID | Finding at the planning baseline (`68ad143c0`) | Approved scope |
| --- | --- | --- |
| 002 | Stacked and compact Chat use the icon-only button with the accessible name Send. The mounted `ShellSync` regression checks the control. | Complete in code. Keep the B02 native-keyboard geometry check in the device walk. |
| 006 | Web and desktop share one palette, editor-aware Mod+K binding, lead group for rooms and separate people results. `BasicCommsDesktop` checks provider scope. | In the shared palette, an old search can populate rows during the next query’s debounce, and composing Enter or arrows reach the selection handler. Fix in batch C. |
| 011 | The sealed room explains the search limit before input, disables the field and sends no search. The service also refuses a room query and omits encrypted content from global results. | Complete in code. Retain `ShellSync` and `BasicCommsEncrypted` as controls. The B05 room retest remains a walk. |
| 017 | A single invalid address produces one error. Strict Compose resolution still stops at the first invalid chip and then the first failing header. | Batch A collects distinct validation errors across To, Cc and Bcc while preserving the draft and permissive autosave. |
| 028 | The aggregate Drafts view uses the outgoing message’s own recipients and handles an empty list. The account-folder route can still show “To: me”, TUI uses conversation participants, and the desktop feed can retain an older message’s recipients. | Batch A fixes these three paths, including old cache rows whose recipients are unknown. |
| 032 | Socket delivery, native call rings and SIP signaling already wait for commit. Chat sends and edits still call `notify#Mention` synchronously. Its stored notification commits independently. The existing rollback test sends a message without a mention and checks device-push work. | Batch B defers the mention from both callers and tests the real effects of a committed and a rolled-back send, edit and call start. |
| 034 | A timeline long press lists reactors and named voters. Controls disabled for voting or reacting also block inspection, and Reactions detail chips offer names only on hover. | Batch D lets a reader inspect disclosed names on both surfaces. Preserve anonymous voting and posting/bridge restrictions. |
| 035 | Sheet, More and desktop right-click use the same action list. `ShellSync` checks that an app action and File on a record appear in all three menus, activates Info and checks browser context-menu exceptions. | Complete in code. Retain that regression. The BOSS extension on a physical phone remains a walk. |
| 036 | The header and compact menu both offer Voice and Video. They pass different media flags and retain the room’s encryption requirement. Direct calls ring the other person, and group calls use eligible local members. The full header’s group tooltip says everyone rings, and the compact menu omits the audience. | Preserve these call semantics. Batch D checks requests from the mounted controls and makes the group and bridged-room descriptions accurate and available in both layouts. |
| 037 | The compact list uses the shared phone-room icon, and the archive response now carries the server’s sequence. The panel announces success before the response. An unrelated pin/mute response or refusal can overwrite an archive change. Full Chat calculates the watermark from the currently open room when the response arrives. | Batch D reconciles replies per room and setting and announces confirmed outcomes. Keep the server checks for the last event sequence on archive and null on unarchive. |

#### Approved implementation and verification plan

Use two authors and one independent reviewer. Start A and B together. Once the reviewer signs off A, its author
takes C. Once B is signed off, its author takes D. The lead owns shared-fixture integration and runs screen
regeneration serially before affected browser tests. The reviewer checks every batch against the numbered
rows and the focused output, and signs off again after any correction.

| Batch and owner | Implementation and focused verification |
| --- | --- |
| A · Mail · author 1 | In `ComposeServices.xml`, extend strict validation and the existing `BasicCommsInbox` feature. Reject two bad chips in one field and another in a different field, report each distinct error once, send nothing, retain the saved subject/body, then correct and send. For 028 use the displayed outgoing message’s own To/Cc/Bcc in `Mail.qvue` and `MailTui.xml`. In the client mail feed invalidate or replace recipient metadata when the displayed message changes. An empty list means “No recipients”. Missing historical data needs a neutral display or an authorized refresh. Keep incoming participant summaries intact. Exercise a recipientless draft through an account folder and aggregate view, a Bcc-only draft, and a reply/forward with different thread participants. Extend `MailActions`, the existing TUI check, the mail feed test and `find_messages_views_threads_and_cursor`. Check BOSS’s separate Compose provider for the same error behavior before changing it. |
| B · Chat transactions · author 2 | Schedule `notify#Mention` on commit in both `send#Message` and `edit#Message`. Keep generic notification persistence intact. Address each preview cohort explicitly with `directOnly()` so a whole-topic subscription cannot add a recipient or a second preview. Exercise rollback and commit through each real caller, draining deferred work deterministically. Check the stored notification and its recipients, preview suppression and live delivery. For an edit, only a newly added mention qualifies. In the real `start#Call` path use a registered fake endpoint and captured ring events. Expect zero deliveries on rollback and one per eligible channel on commit. Keep the generic notification rollback test and ordinary push and call regressions as controls. |
| C · Shared palette · author 1 | In `m-shell-palette`, invalidate results as soon as the query changes and bind deferred Enter to its current query/opening. Hand composition keys to the input method. Extend `WebrootVue.qvt.shell` with the shared mounted component. Resolve A after typing B but before B’s debounce fires, confirm only B can navigate, and check a delayed reply after dismiss/reopen. Exercise composition, keyboard selection, the rich-editor shortcut exception and Escape focus return. Run `BasicCommsDesktop` for room/people visibility. |
| D · Chat controls and compact list · author 2 | Reuse the People disclosure for closed or read-only named polls, read-only reactions and the Reactions details tab. Check anonymous results, no mutation while inspecting, tap-to-vote/react where permitted and ordinary row navigation. Spy on actual Voice/Video activation in the header and compact menu, including the encryption flag and visible ring scope. Use `Calls` to check eligible local invitees and exclusions. In `ChatPanel.qvue`, keep a delayed archive, pin or mute response/refusal from reverting an unrelated or later choice. In both Chat views use the server watermark for the room that issued the request. Test a room switch while waiting, a newer message reappearing, and refusal without a success notice. Extend the mounted client fixture once, and run `ShellSync`, `BasicCommsChatChanges`, `WebrootChat` and the existing poll regression. |

**Verification baseline.** The P1/P2 tree passed all eleven stages of `./moq test-all` as recorded above.
The desktop pre-commit suite passed 114 tests with local sockets enabled after sandbox socket restrictions
affected four tests. For this audit, `moqui test basic-comms --spec BasicCommsDesktop,BasicCommsEncrypted,BasicCommsInbox,BasicCommsChatChanges --workers 1`
passed 30 features. `moqui test-client basic-comms --offline --spec ShellSync` passed 18, and
`moqui test-client webroot --offline --spec WebrootVue.qvt.shell` passed 36.
`cargo test -p moqui-mail --lib find_messages_views_threads_and_cursor --offline` passed its one test.

**Final checks in the approved plan.** Run the affected focused tests on each batch and retain their output. Regenerate
the bundled screens for changed qvue sources and the shared render golden if a Webroot template changes.
After all four batches are reviewed, run screen lint, `cargo lint` and `cargo lint-min` for Rust changes,
the affected standalone client tests, and `CARGO_BUILD_JOBS=4 ./moq test-all` on the integrated tree.
Record failures, isolated reruns, skips and component budgets alongside the corresponding original IDs.
Physical keyboard geometry, touch feel, BOSS actions on a phone and live call media remain separate walk checks.

#### Batch results

**A · Mail (017, 028).** Strict send in BasicComms and BOSS reports the distinct problems across all three
address fields and preserves the saved draft. Correcting the recipients delivered one message to the mail
fixture. In web, TUI and the desktop cache, outgoing summaries follow the message displayed in that folder.
The sync feed supplies recipients to users who can read the account, including Bcc for outgoing messages
only. An older server can leave the recipients unknown. Review caught a draft sent under its original ID,
a thread whose newest reply belongs to a different folder, and differences between the cached and server
Sent and Inbox filters. The corrected batch passed independent review. Focused checks passed in
`BasicCommsInbox` and `BasicCommsSync` (25 features), BOSS `Compose` (15), mounted `MailActions` (2),
the Rust mail-query regression (1) and desktop feed regressions (21).

**B · Chat transactions (032).** A forced rollback of a real send or edit produced no stored or live mention.
The commit controls reached only the named recipients in their preview cohort. A call start produced no socket
or device ring on rollback, and one on each channel on commit using a registered fixture device.
Review found that editing a disappearing message could copy the text into a durable notice even after the
room timer was switched off. The correction passed the stored and live checks and independent re-review.
Focused runs passed 26 Rust chat tests, 34 push tests, the generic notification rollback control, and
the `PushDevice`, `Calls`, `BasicCommsEncrypted` and `ChatExpiry` service regressions.
The BOSS Chat spec initially read the inbox before the worker finished. Waiting for the worker made all
20 BOSS Chat features pass. Two Rust controls failed in an intermediate parallel run, then passed alone
and in the repeated parallel chat suite.

**C · Shared palette (006).** The mounted palette dropped an old answer that arrived during the next
query’s debounce and an answer that arrived after dismissal and reopening with the same text. Composing
Enter, arrow keys and Escape left the query open. Ordinary selection navigated to the current result, and
Escape returned focus to the opener. Independent review added checks that already-visible rows clear on a
query change and that a superseded offline or HTTP failure leaves current results and notifications alone.
The render golden, all 37 `WebrootVue.qvt.shell` features and all three `BasicCommsDesktop` features passed.

**D · Chat controls and archive (034, 036, 037).** Mounted controls disclosed permitted reactor and voter
names in the timeline and Reactions pane, including closed polls and read-only rooms. Anonymous votes stayed
anonymous. Voice and Video activation in both layouts passed the intended media and encryption flags.
The service regression checked the invited members and exclusions. Full Chat and the compact list used the
server’s archive watermark. Review added delayed metadata and list reads, a refused write after another
device changed the setting, and a socket message arriving before an older list response. The revised batch
passed independent review with 20 `ShellSync` features, 34 `Calls` and `BasicCommsChatChanges` features,
64 `WebrootChat` features and the Rust poll regression. The three code-complete controls (002, 011, 035)
retained their focused coverage. The physical-device and BOSS-on-phone walks remain open.

**Integrated validation.** `cargo lint` and `cargo lint-min` passed. Screen lint parsed 70,034 sites in
2,417 files with zero failures and 173 idiom or hazard findings, the same counts as the planning baseline.
`./moq test-clients` passed all four client suites, with 408 tests across the shared client, Tauri, mobile
and desktop. A formatting comparison found two pre-existing differences in `chat_tests.rs` identical to
those at `68ad143c0`.

The first `CARGO_BUILD_JOBS=4 ./moq test-all` found a shared-fixture error in 017. Two earlier mail captures
made `BasicCommsInbox` report a delivery before correction. The original spec passed twice in isolation.
The fixture now counts only its own subject, checks the corrected destination, preserves other captures and
restores the previous capture setting. It passed alone (11 features) and after another mail-producing spec
(18 features together). The independent reviewer signed off the correction.

The other ten `test-all` stages passed.

The complete framework rerun passed all 883 server features. It also exposed a pre-existing SMTP
deadline race in the Rust workspace that reproduced in isolation. The fake SMTP server had accepted the
message when the relay closed at its deadline. The worker could report EOF before the caller timed out,
dropping the expected “may have been sent” explanation. The relay now records a deadline closure so both
orders produce that explanation. An explicit server reply still determines the result. Delivery and retry
policy are unchanged. The reviewer checked the relay-first regression and the scheduled-send claim.
The original case passed twice alone and the mail package passed all 194 active tests, with one ignored.

**Final regression pass, 2026-11-24.** After the SMTP correction, both Rust lints and all 114 desktop tests
passed again. `CARGO_BUILD_JOBS=4 ./moq test-all` exited successfully with all eleven stages passing.
The Rust workspace passed 6,490 tests with 67 ignored. The server suites passed 883 framework and
4,961 application features. The served browser suites passed 146 framework and 48 application features.
The proof stages reported 11 framework and three application feature skips. The BasicComms browser suite
took 9.7 s of 12 s. Six timings exceeded their nominal budgets, listed below. Budgets were unchanged.

| Component and suite | Budget | First full run | Final full run |
| --- | ---: | ---: | ---: |
| Framework server | 29 s | 30.0 s | 30.0 s |
| BasicComms server | 9 s | 9.8 s | 9.7 s |
| Webroot browser | 48 s | 49.0 s | 48.9 s |
| mr-mantle server | 745 s | 751.2 s | 748.6 s |
| mr-pass server | 23 s | 23.3 s | 23.6 s |
| mr-boss browser | 98 s | 100.2 s | 99.0 s |

The isolated `moqui test framework basic-comms --workers 1` run passed all 670 features. Framework
measured 26.1 s of 29 s and BasicComms 8.3 s of 9 s.

### COM-B10 — Current-build recheck, 2026-11-25

The original register contains 19 observed findings, ten proposal revisions and eight source-audit findings.
The table ties each ID to the latest recorded disposition and the journey needed to verify it. R02 and R03
supply historical evidence. Current-round observations are recorded separately.

| COM-UI IDs | Latest recorded disposition | Journey or evidence needed |
| --- | --- | --- |
| 001, 011, 013, 014 | Private membership and E2EE labels separated, sealed-room search disabled, excluded devices explained, device keys wrap | Ordinary room → encrypted room → withheld message and Devices at narrow width |
| 002, 003, 007 | Compact Send implemented, phone-surface inventory revised, shared user-zone clock implemented | Full and compact Chat with an ordinary recipient, supplied keyboard and user zone |
| 004, 036 | Direct-call encryption policy covers unsupported peers, Voice/Video choose media and describe recipients | Compare DM and group call choices, then use two media-capable local participants for actual media |
| 005, 008, 009, 010 | Detail paging cursors fixed, acknowledgements and reads distinguished, successor ordering aligned, file/thread boundary regressions passed | Populated rooms, multiple equal-date pages, eligible moderators, message Info and bridge receipt fixture |
| 006, 015, 030 | Shared palette handles stale responses and composition, direct reply routing verified, framework seeds mention topic | Search and dismiss the palette, then inspect recipient activity/notifications for a reply and mention |
| 012 | Two-device emoji verification and backup-key recovery passed in prior served regressions | Pair two disposable browser devices and verify/recover |
| 016, 025, 026, 027 | Mounted output links corrected, label picker exposes selection, snooze restores deadlines, Spam/Trash actions use the selected message | Open populated mail → print/download → labels → Snooze/Undo → mixed-folder conversation |
| 017, 018, 023, 028 | Validation collects distinct invalid recipients, Bcc-only send allowed, slash picker restores focus, outgoing summaries corrected | Compose and reopen draft → insert text block → validate all address headers → correct and inspect captured mail |
| 019, 022, 029 | Proposal keeps mail, policy, shared mailbox, reply/forward, attachment and triage contracts | Review the proposal decision as such, then record separately any implemented branch exercised |
| 020, 021, 024 | Automatic-reply audience corrected, actions honor per-account capability, plain Compose inserts full authorized blocks | Local captured incoming/outgoing mail, read/send members on the same account, block picker and stored draft |
| 031, 032, 033 | Device push sealing, post-commit delivery and Android Back have prior regression evidence | A configured Android device for push/Back and a transaction fixture for rollback |
| 034, 035, 037 | Reactor/voter inspection improved, message menu shared, archive watermark and acknowledgement corrected | Compare message actions, inspect disclosed names and archive/unarchive in the compact list |

**Environment and actors.** Maximal release at checkout `6d8bb49f8a7c`, six copied components and a fresh local database. John Doe at mailowner.localhost owned shared gateway mailbox 100001. Existing fixture accounts calls.client.b and calls.client.c signed in on comms.localhost and peer.localhost with BASIC_COMMS_USERS. The browser measured 1280×720, 390×844 and 1920×1080. C saw B’s new DM as unread and read it independently. Material dark was exercised on B’s desktop and restored to light. B launched Terminal UI and opened F1 help. Evidence is under ignored [ui-review/2026-11-25-basic-comms/B10/](https://github.com/moqui/mr-moqui-info/tree/master/ui-review/2026-11-25-basic-comms/B10).

| Activity / finding | B10 observation and limit |
| --- | --- |
| COM-01–03, 016/019/029 | Owner activated the local gateway mailbox with six folders. Imported three synthetic messages by curl into Inbox 100000 and observed two conversations. The first message, 100000, offered the correct BasicComms download. EML returned HTTP 200 and 1,075 bytes. Its decoded attachment matched the independent 25-byte download and original synthetic contents. Print returned an empty body (038; fixed and checked 2026-11-25, see its row). Evidence 01, 05, 07, B10.mbox, B10.eml, B10-note.txt and B10-print.html. |
| COM-04/05, 018/023/028/029 | Reply all selected the original sender and colleague. A server restart interrupted its send window and there was no matching receipt. A separate Bcc-only draft reached the loopback SMTP sink with subject “B10 Bcc-only review”, an undisclosed-recipients To header, no Bcc header and the expected body. Sent showed “To: bcc”. Slash at a new paragraph focused “Find a text block”; Escape closed the empty picker. Insertion of a saved block remains pending. See B10-smtp.txt. |
| COM-07/09, 001/002/003/007/008/034/035/036 | DM 100000 clearly displayed the unlocked icon and server-readable explanation. Compact and phone Send had an accessible name. C received B’s sent text. Both users’ timelines and the list showed 11:31 AM; a different user time zone remains untested. Full Chat offered Voice and Video. Right-click opened Reply, Reply in thread, Copy, Forward and Info. Info named C as having read the message and explained the device delivery limit. Shift+Enter on the reaction opened the disclosed name “You”. Evidence 02–04, 08–11. Group media, physical press and alternate receipt settings remain pending. |
| COM-10, 030 | B used Mention someone → C → Send. C saw the mention in the DM, a notification toast, and the named mention in Notify History. Evidence 06. Outsider and Android push remain pending. |
| COM-18 | Browser-hosted Terminal launched as B and F1 exposed help. The Comms TUI workflows, Standard client and assistive-technology label walk remain pending. |

**Outstanding rechecks.** Further paths remain for each partial disposition below. The additional device and group evidence is in mr-moqui-info, [ui-review/2026-11-25-basic-comms/round-1125-devices/](https://github.com/moqui/mr-moqui-info/tree/master/ui-review/2026-11-25-basic-comms/round-1125-devices). For partially exercised IDs, the table above gives each observed branch. COM-11–17 media, queue, guest, recording and host-specific branches retain their prior coverage. No new acceptance or regression suite ran for these walks.

**Additional rechecks.** B’s fresh plain private room and sealed room distinguished private membership from encryption (001). Sealed-room search explained the restriction with input and submit disabled (011). Two enrolled browser devices agreed on the seven emoji, both confirmed and refreshed to Verified (012, verification branch). B’s verified-only message identified C’s excluded device and C saw the specific verification instructions (013). Device list controls and keys fit the 390×844 view in light and dark (014). The call policy was checked and locked in the sealed room with restrictions described (004); a real refused or successful media call remains unverified. B restored its verified-only and theme settings. Evidence: plain-private, sealed-search, sas-primary, sas-peer, verified-only-sender, verified-only-recipient, devices-phone-light/dark and call-policy.

B’s group 100102 named C before Leave. After B left, C saw the promotion notice and Owner role (009, single candidate only). C reacted and replied to B’s event 3. Activity displayed the reply ahead of the reaction, and its cursor retrieved each once across two pages (005). Reactions named C. B saved 22:00–07:00 quiet hours, confirmed the UTC window after reload, and restored None (015, preferences only). The ordinary DM archive command immediately changed to Unarchive; restoring it returned the DM to the phone-width list (037, full Chat). Stale replies, refused archive and the separate native compact home remain pending. The shared Search palette found the room, cleared its result after replacing the query, and Escape returned focus to Search (006). Network reordering, IME and extension results remain unverified.

Mail Compose returned four distinct invalid-address errors across To, Cc and Bcc while preserving subject and body (017, 13-invalid-recipients.jpg). The private text block inserted two paragraphs before existing text at the caret in plain mode (024, 15-plain-text-block.jpg). The label picker exposed its new checked checkbox (025); mixed selection remains open. Snoozed retained the next morning’s deadline on reentry and Unsnooze removed the thread (026, 12-reopened-snooze.jpg); the Undo toast expired before restoration could be verified. Report spam → account Spam → Not spam restored the fixture to Inbox (027, 16-spam-action.jpg); the mixed-folder sibling remains unverified. Out of office accurately described the no-address-book fallback to inside-only (020, 14-away-audience.jpg); the inbound gateway fixture needed to confirm outside-sender suppression was unavailable. Automatic approval review rejected adding calls.client.c as a Read member of mailbox 100001 because the recipient, mailbox and permission were insufficiently specified in the request. No grant was made. The owner controls worked, but the read-member contrast for 021/022 remains blocked.

**File paging control (010).** C uploaded three small synthetic files. Fixture setup associated alpha and beta with event 9 and older with event 8 in room 100102. Files displayed all three. The first one-event page returned both event 9 files, the second only event 8 and no further cursor. Each download matched its input. Evidence: files-three.jpg, files-limit-one.jpg, files-page-two.jpg and the three downloaded text files under round-1125-devices. The attachment association was fixture setup, not a composer-send observation.

**Final accounting for the historical 37.** The ten proposal-origin entries (003, 004, 005, 006, 008, 015, 019, 022, 024, 029) retain their design dispositions. B10 supplies bounded UI evidence for each in the tables and notes above; design agreement is separate from proof that all implementations work. In particular, 015 has muted-room, overnight-DND and Activity evidence only, not native or job-timed delivery. For 022 the temporary mailbox member was blocked. For 029 Reply all preserved To/Cc and the original EML and attachment bytes matched; a fresh forward send remains open.

Of the other 27, **13 original behaviors verified** (001, 002, 009, 010, 011, 012, 013, 014, 017, 018, 023, 028, 030), **10 partially verified** (007, 016, 020, 025, 026, 027, 034, 035, 036, 037) and **four unverified** (021, 031, 032, 033). For 028, the account’s Drafts explicitly labelled the saved B10 plain block “No recipients”, and Sent showed its Bcc recipient (20-account-draft-addresses.jpg). For 034, the keyboard disclosure was observed; touch and closed polls remain open. For 035, the desktop right-click path was observed; physical long-press and BOSS extension actions remain open. For 036, Voice and Video labels were observed; a group-ring audience and completed media call remain open. For 031/033 the runtime had no configured Android push device, and 032 requires a controlled transaction rollback. The two new B10 findings are outside the 37; both were fixed and checked 2026-11-25 (COM-UI-038–039 rows).

### COM-B11 — November 25 continuation

Caller and callee used separate local hostnames and synthetic camera/microphone inputs. Starting a direct call returned 100000. The caller entered joining, the callee remained idle, and neither measured inbound audio packets or decoded frames. This attempt does not establish a completed media call. History explained unavailable phone calling; My queues named the administrator action that assigns an agent. At 390×844 Recordings reported no recordings. The live TUI opened Calls History. See `direct-media.json`, `call-queues.json`, `call-recordings-phone.json` and `tui.txt`. B10’s original 37 dispositions continue to apply outside the branches evidenced here.

With the media listener configured, calls.client.b answered the next call and selected Join. Both endpoints used the direct path. The callee received 310 audio packets and decoded 154 video frames, the caller 399 and 155. A separate anonymous guest waited, was admitted, exchanged audio/video and left. After the host revoked that exact link, the anonymous revisit reported “Link not available.” See direct-media-joined.json, media-history-after.json and guest-recheck.json. Call waiting, device handoff and a guest drawing on a shared board passed (calls-checks.txt). Mail actions, phone chat and encrypted-store recovery passed their focused browser checks (apps-checks.txt). The ring commit/rollback check passed with controlled push and socket consumers (rollback-checks.txt). COM-UI-032 still needs the corresponding mention rollback observation. Transfer, IVR, queue, recording and voicemail service scenarios passed (supporting-checks.txt). Physical phone, recorder file playback and host-only recovery remain separate walks.

Against B10’s original-behavior list, 032 now has partial evidence from the ring transaction. Its mention transaction remains outstanding. Carry forward partial 007, 016, 020, 025, 026, 027, 034, 035, 036 and 037, plus unverified 021, 031 and 033. The ten design dispositions are unchanged. This yields 13 verified, 11 partial and three unverified across the 27 original behaviors.

**Follow-up 2026-11-25.** COM-UI-032 is fixed for every caller: a notification sent inside a transaction is stored in it and delivered only at its commit (see its register row). The mention rollback now has a spec-level check beside the ring's (PushDevice), not a live observation; the carry-forward above is unchanged until the next walk.

Evidence is in mr-moqui-info, [ui-review/2026-11-25-closeout-d10e22f/](https://github.com/moqui/mr-moqui-info/tree/master/ui-review/2026-11-25-closeout-d10e22f).

#### Remaining branches

The ledger records the strongest observed outcome. The remaining steps, recovery paths and modes in each section 4 activity are deferred to the fixture and next check below. An explicitly blocked or failed result keeps that status.

| Activity | Required setup and next observation |
|---|---|
| COM-01 | After an active mailbox changes, verify the selected account and unread state across two sessions. |
| COM-02 | Use a local external mailbox to retry failed credentials and read a delivered message after correction. |
| COM-03 | Apply the remaining thread actions and verify their result in the owning mailbox and original message bytes. |
| COM-04 | Send one recovered draft through captured mail and verify recipients and exactly one delivery. |
| COM-05 | Deliver after a rule, blocked-sender or address-policy change and verify the recipient's folder. |
| COM-06 | Revoke the shared mailbox delegate during an open draft and verify both users' resulting access. |
| COM-07 | With a local notification recipient, follow a mention to its original thread and verify rollback handling. |
| COM-08 | Revoke a shared file or bridge participant and compare the authorised download with the refused retry. |
| COM-09 | Repeat recovery and new-device trust on the applicable native client using a disposable backup. |
| COM-10 | Verify availability and external-app credential revocation on its receiving client. |
| COM-11 | Use a physical endpoint for permission loss, missed-call push and device handoff. |
| COM-12 | Use registered local phone identities to exercise attended and blind transfer with receiver and History readback. |
| COM-13 | Deny a waiting guest and retry with an expired link while the host remains in the meeting. |
| COM-14 | Use a registered desk phone and a controlled incoming call to prove the actual routing destination. |
| COM-15 | Use two assigned queue agents and a caller to verify offer, timeout and voicemail playback. |
| COM-16 | Use a recording-enabled media node, consenting parties and retained media for authorised playback and refusal. |
| COM-17 | Use an enabled desktop host and two offline stores to reconcile queued work and conflicting drafts. |
| COM-18 | Repeat direct helper and alternate-mode access with private content and distinct account grants. |

### COM-B12 · November 26 change-led review

COM-UI-032 was selected for the changed notification transaction. The mention test checked send and edit against the committed notification rows and captured events, including rollback. PushDevice checked a registered callee and socket with controlled phone delivery before and after commit and rollback. Both passed. This evidence covers the application recipient and dispatch paths. Physical notification display, lock-screen content and Android Back still need a registered device. The B10 design dispositions and dated physical-device gaps retain their history. See mentions.txt and rules.txt.

## 7. Decisions

- IDs are `COM`. The 54 app XML definitions plus CallGuest belong here; 13 System Voice/ChatBridges definitions
  belong to the AI/integrations plan while retaining basic-comms ownership for any later correction.
- Ordinary participant/account ownership is the daily-work baseline; administrator-only success is not sufficient.
- Conditional desktop/media/provider branches stay visible in the ledger. Unsupported terminal operations must
  explain delegation, not pretend to complete in a rendered placeholder.

- Preparing or auditing these plans changes documentation only. Application/API changes, test runs, runtime walks
  and fixture creation belong to separate review/refinement execution.
- Current code, mounts and grants take precedence over older plans. Historical outcomes, permissions and exceptions
  are not inherited. Preserve routes, stored preferences and public contracts in any later refinement.
- Finish a review with explicit branch outcomes and a candid unresolved ledger; missing prerequisites do not become
  passes. Building absent features is outside this review.
- Decisions the user made while the proposal was revised (COM-P01) are listed in
  [Comms-Messaging §19.1](archive/Comms-Messaging.md#191-decided). This review holds findings and evidence; the proposal
  holds the design, the decisions and the build phases.
- A static finding from a source audit is labelled as such and stays unconfirmed until a walk observes it.

### COM-B13 · November 26 inspection follow-up

Build `fa75eceb6`. These entries update the activity ledger above. The earlier batches retain the original observations. Receipts are in mr-moqui-info, [ui-review/2026-11-26-inspection-fa75/](https://github.com/moqui/mr-moqui-info/tree/master/ui-review/2026-11-26-inspection-fa75).

| Activity | Current evidence | Remaining observation | Receipt |
|---|---|---|---|
| COM-12 | Transfer exercised blind and attended calls, cancel and answer behavior, and checked the REFER decision. The fixture followed the transfer state on the call legs. | Complete both transfers with three attached clients and read the same calls in the receiving client and History. | `services.txt` |
| COM-14 | A synthetic desk phone registered, rang, answered and carried audio. The controlled trunk fixture sent a busy user’s caller to voicemail. CallHandling exercised routing and scoped settings. | Change a rule from the phone settings screen and identify that same called device in History. Physical handset behavior is unmeasured. | `hosts.txt`, `services.txt` |
| COM-15 | A synthetic caller entered the IVR queue and its agent answered. The queue fixture exercised ring-out, the next agent and fallback. The busy-trunk fixture left voicemail. | Follow one timed-out call through both assigned agents and play that caller’s voicemail as the recipient. | `hosts.txt`, `services.txt` |
| COM-16 | The two-node media fixture delivered the recording to the local node. CallRecording verified consent notices and acknowledgment, stored segments, and owner/host access versus another user. | Play the retained segment in Recordings as the holder and retry its exact URL as the denied user. | `hosts.txt`, `services.txt` |

### COM-B14 · Phone transfers, queue History and retained playback

On November 26, build `8eaf230b3`, John Doe and Calls Client B/C used independent Chrome sessions with synthetic audio. A local SIP/RTP peer called two disposable numbers. Browser calls and phone calls ran in separate fresh databases, so numeric IDs are local to each receipt.

| Activity | Action and observed result | Evidence |
|---|---|---|
| COM-12 | John answered the inbound phone call, consulted B and completed attended transfer 100000 on call 100001. On call 100002 he blind-transferred to B. B answered both and received audio packets. John and B each saw Answered with the peer number and the other participant in Standard History. A regular user-to-user call correctly refused phone transfer. | [Attended](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-26-next-8eaf/phone-attended.json), [blind](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-26-next-8eaf/phone-blind.json), [browser call](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-26-next-8eaf/calls.json) |
| COM-14 | John turned on Do Not Disturb in Material Call handling and reopened Settings to confirm. Calling his number produced a new five-second voicemail from the peer in History. He turned the setting off and confirmed after reopening. Physical handset display and carrier routing remain conditional on a registered device and test line. | [Call handling](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-26-next-8eaf/handling.json) |
| COM-15 | The same queue call 100003 rang B, then C. Both had a Missed entry. The stored voicemail 100000 named call 100003 and NEXT_BOX. Its History Play link opened a 5.65-second Ogg for John. Playback advanced, History changed to Heard, and the receiving session read 17,540 bytes. B received a three-byte JSON response for that audio URL. | [Queue and History](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-26-next-8eaf/phone-queue.json), [voicemail playback](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-26-next-8eaf/voicemail.json) |
| COM-16 | On a separate user-to-user call, the caller and recipient saw Placed and Answered. The host recorded, reopened Recordings and played the retained audio. A segment returned 7,724 Ogg bytes for the host. The participant saw an empty recording list and received three JSON bytes at the same URL. Recording acknowledgment was disabled on this fixture. COM-B13 holds the separate consent evidence. | [Call](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-26-next-8eaf/calls.json), [recording playback](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-26-next-8eaf/play-100000.json) |

The media checks measured browser playback and packet counters. Handset notification, speaker output and physical device recovery need their respective devices. Other original activity branches keep their earlier dispositions.

### COM-B15 · November 27 delegated mail and browser guests

On build `23204bf61`, Calls Client B reopened draft 100000 in shared account 100000 and sent it using that account's From identity. A second send returned a duplicate result. The local capture contained exactly one message to recipient@review.invalid with the saved subject and body. With delegate draft 100001 still mounted, John removed B's membership. Save and send both refused the delegate. John saved a new draft on the same account and the capture still contained one message. This adds receiving-side evidence for COM-04 and COM-06. [Delegated mail receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/mail-chain.json)

In Chrome, a guest requested admission and exchanged media with the host after admission. The two-user encrypted chat walk exercised key verification, new-device send interruption, room membership removal, second-tab store ownership and key-backup recovery. All eight guest and encrypted chat features passed. These are browser observations for COM-09 and COM-13. Physical-device and native desktop outcomes have separate prerequisites. [Executed browser features](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/guest-encrypted.txt)

John accepted an SMTP message into shared Inbox 100000, blocked policy@peer.invalid in Settings → Rules, then accepted a second message from the same sender and read it in Junk. The original remained in Inbox. The owner removed the rule afterward. This checks the change and its delivery consequence for COM-05. [SMTP results and mailbox rows](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/inbound.json)

Two independent Chrome sessions read the same shared thread through read/unread, flag/unflag, archive/restore, snooze/unsnooze and trash. Each action updated one thread and both sessions agreed on the resulting view. Download .eml returned MIME bytes containing the original subject and payload. The revoked delegate received 49 JSON bytes with neither marker and the owner continued to receive an 854-byte message. Repeated exports had different hashes. The verified properties were the payload markers, MIME type, byte count and permission decision. [Thread actions and receivers](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/threads.json)

For COM-13, John opened meeting 100002 and the anonymous visitor waited in its lobby. The host denied the request, after which the guest's state was gone and its people list was empty. After the fixture link expired, the same browser showed “Link not available” and directed the visitor to ask for a new link. [Guest and host observations](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/guest-lobby.json)

**COM-UI-040 · P2 · Fixed 2026-11-27 (see the finding row).** On COM-02's external account, the live TLS SMTP and POP peers accepted the connections and refused the review password. Connect and the receiving-mail Test step both advised that nothing answered on the port. The corrected credentials succeeded at those same addresses. Mail Setup's error classification sends the operator to port and TLS configuration when the responding server rejects authentication. After correction, verify the failed sign-in names the credential step for each protocol and that a genuinely stopped listener still gives connection guidance. Account 100059 subsequently synced message 100001, rendered “C bounded POP payload” in Inbox and produced one row on repeat sync. The same SMTP receiver accepted the test message. [Error and recovered Inbox](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/external-mail.json) · [TLS peer observations](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/tls-peer.txt)

The actual TUI sent C pass terminal, which appeared in Sent and in the local capture addressed to terminal@review.invalid. The pinned browser measured Inbox and Model Detail at 1920×1080, 1280×800 and 390×844 in Material light and dark. The call browser checked video, audio-only upgrade, call waiting and device transfer. The phone and desktop label fixtures passed both cases from the pinned repository root after their isolated static loader failed to find the desktop stylesheet. [Terminal actions](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/terminal.txt) · [Measured views and captured mail](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/modes.json) · [Call features](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/calls-browser.txt) · [Chat labels](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/chat-labels.txt)

The synthetic desk phone registered in realm review.invalid. The local trunk received John’s assigned caller ID and returned Busy. The second inbound call reached the active queue through IVR, John answered, and the peer and History agreed. The committed/rolled-back notification fixture delivered controlled phone/socket events only for committed transactions. [Outbound peer](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/sip-peer.txt) · [Queue and History](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/ivr.json) · [Transaction outcomes](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/notify.txt)

#### November 27 branch dispositions

The pinned review used synthetic actors and isolated receivers. The table records the observation that changed each activity’s disposition and its next independent check. The original activity protocols and dated batch rows retain the other pending branches, including presentation modes. Whole-activity status includes those branches. [Starting ledger and full activity protocols](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/starting-queue.json)

| ID | Status | Current result | Remaining prerequisite and observation |
|---|---|---|---|
| COM-01 | partial | Both shared mailbox sessions saw the same unread count and folder through nine actions on message 100003. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/threads.json) | Use two independently selected mailboxes and reopen Home and tray after the active mailbox changes. |
| COM-02 | failed November 27 | COM-UI-040. POP and SMTP both connected over TLS but the bad-password guidance claimed the port had no listener. One Inbox row survived repeat POP sync after correction. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/external-mail.json) | [Credential and port guidance passed November 28.](#november-28-finding-recheck) Use a local OAuth callback and IMAP mailbox for the unobserved wizard branches. |
| COM-03 | partial | Nine mounted thread actions each updated one row. Owner and delegate received RFC822 bytes with the same saved subject and payload. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/threads.json) | Use a clocked snooze job, controlled remote-image and unsubscribe endpoints, a calendar provider, and a mixed-permission multi-selection to compare each outcome. |
| COM-04 | partial | Delegate reopened saved From identity, subject and body, sent, and retried. Capture held exactly one addressed message. TUI Compose also reached the same capture. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/mail-chain.json) | Interrupt a large or inline upload, edit quoting/signature and retry a scheduled attachment send. Inspect the resulting MIME parts and the recipient. |
| COM-05 | partial | A real inbound SMTP delivery went to Inbox before blocking. A second went to Junk after blocking, and the owner removed the rule. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/inbound.json) | Use a clocked date-boundary rule and shared template cache, then compare apply-all, failure recovery and future delivery. |
| COM-06 | partial | Owner removed the delegate with their draft open. Save and send refused the delegate, the owner could save and the receipt count stayed one. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/mail-chain.json) | Use an account with two eligible managers for transfer, last-owner protection and retention/purge. Reopen the same linked record after removal. |
| COM-07 | partial | Committed mentions reached the addressed socket, stored list and controlled push. Rollback produced no mention or queued delivery. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/notify.txt) | Connect the receiving app and follow a committed notification into its thread. Test touch reaction disclosure, forwarding refusal, delete submission and advanced poll recovery. |
| COM-08 | partial | Files fixtures copied permitted attachments and refused a second account. The current encrypted browser walk excluded the removed member from subsequent keys. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/services.txt) | Open a room-specific file as a member, remove them and reread the same bytes. Exercise a canceled attachment upload and record-backed room. |
| COM-09 | partial | Two browser devices verified by emoji, excluded an unverified device, restored protected history with a recovery key and recovered an unreadable store. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/guest-encrypted.txt) | Use a native mobile or desktop store for revocation, QR/mismatch and recoverable backup. Record what the device can decrypt before and after rejoin. |
| COM-10 | partial | XMPP service fixtures tied FAST sessions to their app password and refused both after revocation. Notification fixtures exercised addressed delivery. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/services.txt) | Open an actual XMPP client, change availability, revoke its credential and observe reconnect. Check DND expiry and read markers from the correspondent. |
| COM-11 | partial | Two signed-in browsers exchanged media, changed video state and ended calls. The committed ring fixture checked the socket and controlled phone delivery. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/calls-browser.txt) | Use two physical endpoints and a registered controlled push recipient. Remove microphone permission mid-call, hand off, then inspect missed-call delivery. |
| COM-12 | partial | Nine features exercised transfer state and per-caller permissions. COM-B14 supplies the two live transfer paths and receiving History on 8eaf230b3. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/transfer.txt) | Reuse B14 for completed transfers. With three connected clients, interrupt the consult leg, then check both parties and the original call in History. |
| COM-13 | partial | Guest waited, host denied admission, and the guest then saw no people. The expired link gave a recovery action. A separate current call admitted a guest and exchanged real browser media. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/guest-lobby.json) | Use an anonymous guest with missing media, a second simultaneous join and an interrupted guest socket. Compare the resulting lobby and host participant list. |
| COM-14 | partial | A synthetic desk phone registered after its digest challenge and Settings listed one registration. Removing the device returned the count to zero. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/phone.json) | A physical handset and controlled line are needed to verify its display and actual ringing after a handling-rule change. COM-B14 retains the DND-to-voicemail browser receipt. |
| COM-15 | partial | A real incoming call reached an open schedule, timed out of IVR into a staffed queue, and John answered. The peer got SIP 200 and History listed the caller. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/ivr.json) | Use a closed shift and a paused or busy queue agent. Compare the fallback recipient and media with B14’s two-agent timeout, voicemail and Heard receipts. |
| COM-16 | partial | CallRecording checked consent, late joiners, policy refusal and scoped segment access. B14 supplies retained Ogg playback and the refused participant download. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/services.txt) | Use a consenting group with retained media and an encrypted call. Pause, resume, delete the selected segment and reread it as host and participant. |
| COM-17 | blocked | The browser suites used an ephemeral Chrome store. The local build inventory contained desktop source and no installed MR Moqui desktop app with two offline stores. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/prerequisites.txt) | Provide two independently provisioned native stores for one supported desktop host. Queue offline work, introduce a conflicting draft, reconnect and compare both stores with the server. |
| COM-18 | partial | Actual terminal Compose sent a message and Sent showed its subject and preview. Capture independently named its recipient. Chrome sampled both themes at 1920, 1280 and 390. [Receipt](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/terminal.txt) | Use an assistive-technology reader and a no-Comms user on direct and helper routes. Follow the same file and encrypted thread across supported clients. |

All four local test databases were discarded. John restored the Constitution and model bindings, paused the trigger, removed the mailbox delegate and caller-ID grant, removed the queue assignment, and disabled the bridge and trunk. [Cleanup and database checks](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/cleanup.json) · [Phone cleanup](https://github.com/moqui/mr-moqui-info/blob/master/ui-review/2026-11-27-pass-2320/C/voice-cleanup.json)

## November 28 finding recheck

**COM-UI-040 passed at `bc4a5dd57`.** With local SMTP and POP3 peers over TLS, Connect refused a bad separate SMTP password and displayed credential guidance. On Test, both reachable peers rejected the bad account password and the page advised checking the user name or password. With the correct password, both peers accepted the sign-in and Test showed “Everything works.” After both listeners stopped, each step reported a refused connection and Test displayed “Nothing answers on that port”.
