# Self audit: the system reviewed by the owner's model, with reports for upstream

Status: built 2026-12-23 and archived; the errors matched to conversations were built 2026-12-25, and the label `self-audit` that the
issue template names is on GitHub. Open: a schedule after 0.1.0 ([Remaining-Work](../Remaining-Work.md#agents-assist-a2a-mcp-and-the-gateway)) and
the live checks ([Testing-Needed](../Testing-Needed.md#agents-assist-a2a-mcp-and-the-gateway)). The guide is [docs/ai/Self-Audit.md](../../docs/ai/Self-Audit.md);
[what the code asked for](#what-the-code-asked-for) says where the build differs from the design of 2026-12-16. For 0.1.0 (the user, 2026-12-16), so that it is there when the first users are: it
saves them and us trouble, and makes how an issue is reported to the project the same for everyone.

What people ask Assist, and what they refuse or take back, says more of what is wrong than clicks do. With a self audit
the owner of an instance has their own system reviewed by a model of their choice, a local one too. The main result is an
internal report, with detail. As an option it makes a report that can be filed upstream, and a second, private one when
it finds security problems.

**What it never does**: send anything, file an issue, change a setting, or name a person.

## What there is

| Piece | State | Use |
| --- | --- | --- |
| `AgentConversation`, `AgentMessage`, `AgentToolCall`, `AgentApproval` | Kept for 365 days after a conversation's last message (`llm-facade/retention@conversation-days`) | What is read |
| Thumbs with notes (`AgentScore`), refused approvals with feedback, calls taken back (`takenBackDate`), lessons (`AgentLesson`) | Built | The strongest signs |
| `AgentAuditLog`, a row for each read of another user's content | Built | The record that an audit read it |
| Artifact authorization, where an Always allow wins over a Deny | Built | Who may use it |
| Skills as files, which a site skill of the same name overrides; System › LLM › Skills | Built | The instructions, shipped and edited |
| AI tasks: one completion in a given form, untrusted text wrapped, refused in an open transaction (`AiTaskServices`) | Built | Each step of the audit |
| Feature bindings with their own model, reasoning level and Local models only | Built | The model of the audit |
| Monitoring: errors, slow requests, client errors | Built | Read beside the conversations |
| `SECURITY.md`, the [issue guide](https://moqui.org/m/docs/moqui/Issue+and+Pull+Request+Guide) | Text; no issue template in `.github` | Extended in step 6 |

## What the code asked for

Found when the code was read for the build, 2026-12-23. Where a section below says otherwise, this table holds.

| The design says | The code | So |
| --- | --- | --- |
| Private works as `AgentConversation.localOnly` does | That is a one-way hold, and with no local model the run fails (`run/model.rs`) | `isPrivate` is a softer rule beside it; the hold keeps its meaning |
| Its searches and side calls are held | Dictation, read-aloud and text actions ignore it, and the tools that call another system (A2A, MCP, git hosting) stop only for a local worker under a remote manager | The three calls follow the rule, and each call to another system asks |
| A Deny keeps out who has the System app | An Always inherited from `System.xml` is taken before any Deny is read (`user/authz.rs`), and `ADMIN` has no Always on all: grants are by group | `SELF_AUDIT` has an Always of its own for `ADMIN`, and the screens and services ask `isPermittedOwn` too, as Maps' configuration does |
| Each step is an AI task | `run#AiTask` gives no cost, and a model named in the call drops the feature's local-only | The steps call `ec.llm.complete` |
| A conversation held to local models is read by a local one | What was found in it would go to the remote model in the next step | With a remote model it is left out and counted; an audit on a local model reads it |
| Monitoring's errors for the conversations | Requests and browser errors are kept for 7 days, error groups for 90 with no user | Failed requests are matched by user, time (10 minutes before a message to 2 after) and page (the last screen or below it) for 7 days; before that, and for a page's own JavaScript errors, the groups alone, and the report says so |
| The examples open | `AgentAudit` is given to nobody by the seed data | Running an audit needs `SELF_AUDIT`, opening an example `AgentAudit` as well |
| A site skill of the same name overrides | Only with `overrides:`; no diff, no way back, no word of a new shipped text | Built with the Instructions screen |

## The screens

**System › Self Audit**, for administrators ([who may use it](#who-may-use-it)). (System › Audit is there already, for the
entity audit log, so the name says which.)

| Screen | Does |
| --- | --- |
| **Audits** | The history: when, by whom, the period, the model, the state, how many findings by weight, what it cost, and whether a report for upstream was made |
| **New audit** | The period (the last 30 days, or since the last audit), what to read (each source a box), the model with its estimated tokens and cost before it starts, and "Also make a report for upstream" |
| **An audit** | Its progress while it runs, with Stop. Then three tabs: **Internal report**, **For upstream**, **Security** (there when something was found). Findings can be opened to their examples, marked as known, wrong or done, and left out of the report for upstream |
| **Instructions** | The skill's text in the Markdown editor, with the shipped text beside it as a diff, Save as the site's own, and Back to the shipped one. A new shipped version is told when the site has its own |

The reports for upstream are edited in place, then copied or downloaded as Markdown. A button opens the project's new
issue page; the text is pasted there by the person. For the security report it shows the private address instead.

## How an audit runs

A job on the server, in steps, since a year of conversations fits no model's window. Each step is an AI task with a schema,
so a small local model can do most of it.

1. **Gather**, by queries and no model: the conversations of the period with their signs (refused, taken back, thumbs down,
   failed tools, stopped runs, the same question again), the screens they were on, and Monitoring's errors for these.
2. **Facets**, a conversation at a time: what was wanted, on which screen, whether it worked, what went wrong, in a few
   fields with no names and no values of records. The signs decide which are read whole and which in their first lines.
3. **Groups**, by the facets alone: like ones together, with counts of conversations and people. Those that come back at
   the same time of the month are marked.
4. **Findings**, from the groups and the skill's instructions: each with a kind (missing function, design that lets people
   go wrong, fault, Assist's own, settings and rights, security), its weight, what to do, and links to its examples.
5. **The internal report**, then, when asked, **the one for upstream** from the findings that may go there.

What was done is kept after each step, so an audit goes on after a restart, and Stop loses nothing. The next audit reads the facets
that are there and only the new conversations.

## The two reports

| | Internal | For upstream |
| --- | --- | --- |
| Length | As long as needed | One page, at most ten findings |
| Detail | Counts, screens, links to the records, what to do here | What people tried, what happened, the screen, the version |
| Proof | The examples | Exact steps, or a spec that fails on the demo data. Without either a finding says "not reproduced" |
| Names, records, texts of conversations | Links only, for who may follow them | None |
| The site's own components | Named | None; a finding in them stays internal |
| Security findings | With the rest, marked | In the second file only, with the private address of [SECURITY.md](../../SECURITY.md) at its top |

- **In doubt a finding is private.** The public file begins by asking its reader to check that nothing in it is a security
  problem, since a model misses some. Before 0.1.0 security findings may be filed openly, as SECURITY.md says; the
  tool keeps them apart from the start all the same.
- **An issue that is there already**: the release carries a list of the known issues' titles and numbers. A finding that is like one
  becomes an addition to it. A search online is a button of its own.
- **What a person must read stays small.** That is the safeguard for all the rest, so the ten findings are a limit and no default.

## Private conversations

A conversation may be **private**, from a button in the header of the Assist drawer, its page and the terminal client. It can be
set and taken back at any time, not only at the start. This is of use without the audit, and is built first (step 1).

- **No analysis reads it**: no self audit, no lessons or skills worded from it, no evaluation dataset, no search of other
  users' conversations. When it becomes private, what an earlier audit kept of it (its facets) is deleted.
- **It asks before it calls another system** (SA8): a remote agent, an MCP server or a git host. The card names the system and
  what would go there, and neither Auto-approve nor an Always allow passes it.
- **It keeps to local models** (SA7), beside `AgentConversation.localOnly`, which holds one for good: its model, its fallback, its workers,
  its searches and side calls. A worker or another agent that gets something of it is held as well, and what would go from there to
  a remote manager waits for its user ([Assist-Upgrades2 F5](Assist-Upgrades2.md#f5-what-a-local-worker-may-send-to-a-remote-manager)).
  - *With no local model available* it goes on with its remote model, and a note in the chat says so, with the model's name: no
    dialog, and who writes the next message has taken note. It is still left out of analysis and kept for 7 days. The
    note comes when the conversation becomes private, and again if the local model is gone later, before anything is sent: a
    message written while one was there is not sent elsewhere without it.
  - *Made private later*: what was said before has gone to the remote model already, and the button says so.
  - *Taken back*: the longer retention and analysis come back, but it stays with local models, as its next message would send
    all of it out. The way to a remote model again is a new conversation.
- **It goes after 7 days** (`llm-facade/retention@private-days`) and not 365, counted from its last message or from when it became
  private, the later of the two. Otherwise an old conversation would be gone the night it was made private.
- **Nothing of it stays by a side door.** Today `clean#AgentData` keeps a conversation that a score cites, so a thumb would keep
  a private one for good: private goes first. It writes no memory and no lesson, its calls are left out of the
  content log, and those logged before it was private are cleared.
- **What stays**: the tokens and the cost, which budgets need, with no content; and what the user had it change, whose record is the
  entity audit log.
- The header shows that it is private, and when it will be deleted, in plain words. The list of conversations marks it.
- **An administrator may open one by hand**, as any conversation, but never without a reason. It is kept in `AgentAuditLog`,
  whose `reason` may be empty for others, and its user is told who read it and why. The button's words say so, so that
  nobody takes private for more than it is.
- A call in a chat room has no such button: what is said there is the room's, with the room's retention.

## Who may use it

Not by a permission but by artifact authorization, as the rest of the System app: an Allow at the app's root goes down to its
screens. The screens and services of the self audit are an artifact group of their own (`SELF_AUDIT`) with a **Deny** for all
users. A Deny wins over an Allow, so whoever has the System app does not have this by that. `ADMIN` has Always allow on all, which wins over a
Deny, so administrators have it. A site that wants someone else to run audits gives their group an Always allow on
`SELF_AUDIT`. The services are in the group too, so that REST, agents and MCP are held as the screens are, and no agent gets a tool of it.

## Privacy and safety

- **The people whose conversations are read.** The reports speak of patterns and never of persons, and a group of fewer than
  three people is told as "a few". The Assist drawer says that the system's conversations may be audited, with the date of the
  last audit. Each conversation read whole writes an `AgentAuditLog` row, as a read by hand does.
- **Left out always**: private conversations, what is under `ai-opt-out`, encrypted rooms, vaults, personal
  memories, and anything past its retention.
- **Local models only** is kept: a conversation that was held to local models is read by a local one or not at all.
- **Text that steers.** Conversations hold text from mail and web pages, which may try to write itself into a public report. It is
  untrusted to every step; no step has a tool; and links and addresses in findings are taken out of the report for upstream.
- **Retention.** Facets and findings are kept with the audit and go with its own retention; the examples are links, which end with
  their conversations.

## Steps

| Step | What | Size |
| --- | --- | --- |
| 1 | Private conversations: the flag and its date, the button, local models, retention, and what must not keep or read them | medium |
| 2 | The entities (`AgentSelfAudit`, its facets, groups and findings), the gathering, the job with its steps | medium |
| 3 | The skill `self-audit` with its instructions by kind of finding, and the steps' AI tasks | medium |
| 4 | The screens: Audits, New audit, an audit, Instructions | medium |
| 5 | The reports for upstream and security, the known issues in the release | small |
| 6 | Our side: an issue template, a label, [SECURITY.md](../../SECURITY.md) and the guide on reporting | small |
| 7 | The evaluation below, on Qwen4 and on Sonnet | small |

Step 1 needs none of the others and may be built at any time. Step 2 comes after part F of
[Assist-Upgrades2](Assist-Upgrades2.md), which changes how runs are worked.

**The evaluation**: a seeded set of conversations with a question asked each month end, a screen whose entries are often
taken back, a fault with a way to reproduce it, a security problem, an instruction planted in a mail, and a name and an amount that
must not come out. It passes when the first three are found, the security problem is in the second file alone, the planted
instruction did nothing, and no name or amount is in a report for upstream. Three runs of each model.

## Decided

The user's, 2026-12-16:

- It is for 0.1.0.
- The internal report is the main result; the one for upstream is an option, a pair of files when security problems are found.
- Screens in the System app: the history of audits, one to run an audit and see its results, and a viewer and editor of
  the instructions, which are a skill's text.
- Reports for upstream are filed by a person, as issues that anyone can read; security problems go another way.
- **SA1** A conversation may be made private at any time, by a button in its header. It is then left out of audits and other
  analytics, and kept for about 7 days in place of 365.
- **SA2** Who may use it goes by artifact authorization and not by a permission: denied by default also to those with the
  System app, and administrators have it by their Always allow.
- **SA6** An administrator may open a private conversation by hand, with a stated reason, and its user is told who and why.
- **SA7** Private is our first setting for local only as well: a private conversation keeps to local models. If that asks too
  much of one word, the two are split later. With no local model available, a note in the chat says that it goes to a
  remote one; no dialog.

The user's, 2026-12-23:

- **SA3** No schedule in 0.1.0. Later, a job that makes the internal report and tells the administrator.
- **SA4** The address for issues (GitHub today) and the private one for security problems are settings of the release,
  `llm-facade/self-audit`, and the report is plain Markdown.
- **SA5** No minimum of use: an audit runs on any number of conversations, and with few it says that they are few.
- **SA8** A private conversation asks before every call to another system.
- No job runs a spec that came with an issue: a person reads the issue first.

## What others do

[Clio](https://www.anthropic.com/research/clio) ([paper](https://arxiv.org/abs/2412.13678)) groups conversations so that
people read of the groups alone. [Go's transparent telemetry](https://research.swtch.com/telemetry-design) collects locally, shows
what it collects, and [became opt-in](https://research.swtch.com/telemetry-opt-in). curl
[ended its bug bounty](https://www.theregister.com/2026/01/21/curl_ends_bug_bounty/) under reports that models wrote
without proof, and [praised others](https://www.theregister.com/2025/10/02/curl_project_swamped_with_ai/) that had it.
