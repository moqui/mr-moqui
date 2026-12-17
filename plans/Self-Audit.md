# Self audit: the system reviewed by the owner's model, with reports for upstream

Status 2026-12-16: a plan, nothing built. For 0.1.0 (the user, 2026-12-16), so that it is there when the first users are: it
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
| The permission `AgentAudit`, and `AgentAuditLog` for each read of another user's content | Built | Who may run it, and the record that it read |
| Skills as files, which a site skill of the same name overrides; System › LLM › Skills | Built | The instructions, shipped and edited |
| AI tasks: one completion in a given form, untrusted text wrapped, refused in an open transaction (`AiTaskServices`) | Built | Each step of the audit |
| Feature bindings with their own model, reasoning level and Local models only | Built | The model of the audit |
| Monitoring: errors, slow requests, client errors | Built | Read beside the conversations |
| `SECURITY.md`, the [issue guide](https://moqui.org/m/docs/moqui/Issue+and+Pull+Request+Guide) | Text; no issue template in `.github` | Extended in step 5 |

## The screens

**System › Self Audit**, for `AgentAudit`. (System › Audit is there already, for the entity audit log, so the name says
which.)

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
| Security findings | With the rest, marked | In the second file only, with the private address of [SECURITY.md](../SECURITY.md) at its top |

- **In doubt a finding is private.** The public file begins by asking its reader to check that nothing in it is a security
  problem, since a model misses some. Before 0.1.0 security findings may be filed openly, as SECURITY.md says; the
  tool keeps them apart from the start all the same.
- **An issue that is there already**: the release carries a list of the known issues' titles and numbers. A finding that is like one
  becomes an addition to it. A search online is a button of its own.
- **What a person must read stays small.** That is the safeguard for all the rest, so the ten findings are a limit and no default.

## Privacy and safety

- **The people whose conversations are read.** The reports speak of patterns and never of persons, and a group of fewer than
  three people is told as "a few". The Assist drawer says that the system's conversations may be audited, with the date of the
  last audit. Each conversation read whole writes an `AgentAuditLog` row, as a read by hand does.
- **Left out always**: conversations of who opted out (SA1), what is under `ai-opt-out`, encrypted rooms, vaults, personal
  memories, and anything past its retention.
- **Local models only** is kept: a conversation that was held to local models is read by a local one or not at all.
- **Text that steers.** Conversations hold text from mail and web pages, which may try to write itself into a public report. It is
  untrusted to every step; no step has a tool; and links and addresses in findings are taken out of the report for upstream.
- **Retention.** Facets and findings are kept with the audit and go with its own retention; the examples are links, which end with
  their conversations.

## Steps

| Step | What | Size |
| --- | --- | --- |
| 1 | The entities (`AgentSelfAudit`, its facets, groups and findings), the gathering, the job with its steps | medium |
| 2 | The skill `self-audit` with its instructions by kind of finding, and the steps' AI tasks | medium |
| 3 | The screens: Audits, New audit, an audit, Instructions | medium |
| 4 | The reports for upstream and security, the known issues in the release | small |
| 5 | Our side: an issue template, a label, [SECURITY.md](../SECURITY.md) and the guide on reporting, and a job that runs a spec that came with an issue in a container before anybody reads the rest | small |
| 6 | The evaluation below, on Qwen4 and on Sonnet | small |

Step 1 comes after part F of [Assist-Upgrades2](Assist-Upgrades2.md), which changes how runs are worked; the rest may
go on beside it.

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

## To decide

- **SA1** May a user leave their conversations out? Proposed: yes, by a setting in the Assist drawer, which an administrator may
  not see the reason of but sees the count of. In a household or a company of three, "a few" hides little.
- **SA2** Who may run it: `AgentAudit` as proposed, or a permission of its own, since an audit reads all and not one conversation.
- **SA3** On a schedule: proposed for later, as a job that makes the internal report and tells the administrator.
- **SA4** Where issues go: GitHub today. The tools are meant not to depend on it, so the address is one setting of the
  release, and the report is plain Markdown.
- **SA5** A minimum of use, below which an audit says that there is too little to see a pattern. Proposed: 20 conversations.

## What others do

[Clio](https://www.anthropic.com/research/clio) ([paper](https://arxiv.org/abs/2412.13678)) groups conversations so that
people read of the groups alone. [Go's transparent telemetry](https://research.swtch.com/telemetry-design) collects locally, shows
what it collects, and [became opt-in](https://research.swtch.com/telemetry-opt-in). curl
[ended its bug bounty](https://www.theregister.com/2026/01/21/curl_ends_bug_bounty/) under reports that models wrote
without proof, and [praised others](https://www.theregister.com/2025/10/02/curl_project_swamped_with_ai/) that had it.
