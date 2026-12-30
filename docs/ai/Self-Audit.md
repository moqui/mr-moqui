# Self audit

A self audit has the system reviewed by a model of its owner's choice, from what people ask [Assist](Assist.md), what they refuse
and what they take back. It says what is missing, what misleads, what breaks, and what a setting would mend. The main result is an
internal report. As an option it writes one for the project that makes the software, and a separate one of security problems.

It sends nothing, files no issue, changes no setting and names no person. The design and why it is so:
[plans/archive/Self-Audit.md](../../plans/archive/Self-Audit.md).

## Running one

System › Self Audit, for administrators ([who may use it](#who-may-use-it)):

| Screen | |
| --- | --- |
| Audits | The audits so far: period, model, state, findings by weight, cost |
| New Audit | The period, what is read beside the conversations (lessons, Monitoring's errors) and the model. Estimate says how many conversations it would read and about what it would cost; only then can it start |
| An audit | How far it is, with Stop and Go on; its findings; the reports for the project |
| A finding | What is wrong, what to do, its examples, what you say of it, and its words for the project |
| Instructions | The text it works by, the shipped one or the site's own |

One runs at a time. It stops before a call that would go over its cost limit (the double of the estimate, unless you set it), and goes
on from there with a higher one. The model is the one you pick, else the one bound to the feature `self-audit`
(`llm-facade/bind`). With a model that is not on this server, what is read goes to its provider, and the screen says so.

## What it reads

Conversations with Assist whose last message is in the period, and with them what tools failed, what people refused and why, what they took
back, and thumbs down with their notes, and the requests of their page that failed. A conversation with such a sign is read whole and any other in its first lines.
What was made of one (its facet: what was wanted, where, whether it worked, what went wrong) is kept, and the next audit reads it
again only when the conversation has new messages, a sign it had not, or the instructions changed.

Left out always, and counted in the report by reason:

- [private conversations](Assist.md#private-conversations);
- those that keep to local models, unless the audit's own model is local;
- those of an encrypted chat room, and those of an outside agent;
- what `ai-opt-out` keeps from agents, as it is not in a conversation, and personal memories.

Whether a conversation may be read is asked when it is gathered and again right before it is read. One that becomes private takes
its facet along.

With Monitoring's errors chosen, two things are read:

- The requests that failed for a person near what they asked, with that conversation, as a sign of trouble in it: the same user, from
  10 minutes before to 2 minutes after one of their messages, on the path of their screen or below it. They come from the request
  spans, which are kept `telemetry@span-retention-days` (7), so in older conversations none are found. Only the screen a
  conversation was last on is known: an error on an earlier one is not matched.
- The error groups of the period, for the system as a whole. They are kept longer and with no user, so they are not tied to a
  conversation. Errors of a page's own JavaScript are only here.

## How it runs

The job `advance_SelfAudits_frequent` works through five steps (`SelfAudit.js`): gather (queries, no model), facets (a call for each
conversation), groups (like ones together), findings, and the report. Each call is one checkpoint, so an audit goes on after a restart
with at most one call made again, and Stop loses nothing. A conversation that cannot be read is logged and left out; five in a
row end the audit as failed, with the rest still to be read when it goes on.

The job has no user, so an audit counts against nobody's daily quota. Its calls are in the usage under the feature `self-audit`, and
the content log keeps no text of them.

## The findings

A finding has a kind (missing function, design that misleads, fault, the assistant itself, settings and rights, security), a weight,
what to do, and how many conversations of how many people it comes from. Fewer than three people are "a few". One that comes back at the end of the
month is marked: it is often a report or a job that is missing.

Say of a finding that it is known, wrong or done. The next audits are told, and do not find a known or wrong one as new.

## The reports for the project

"Make a report for the project" writes at most ten findings in one page, and the security findings in a text of their own. You read them,
change what you like, save, then copy or download them and file them yourself: the first as an issue, which anyone can read, the
second by mail to the private list in [SECURITY.md](../../SECURITY.md). Where that is, is a setting of the release
(`llm-facade/self-audit@issue-url`, `@security-address`; [Run-Deploy](../Run-Deploy.md#settings-and-the-environment)).

A finding stays internal, and says why, when

- its component is not known, or not one of the project's (`runtime/components/base/framework/docs/Upstream.json`);
- its text holds the name, login or address of a person in its examples, the ID of a record, a long number or an amount;
- you keep it out, or marked it as wrong or done.

Links and addresses are taken out of the text. These checks are code and not the model's judgement, but they cannot know a customer's
name in a sentence: read the report before you file it. Without steps that you entered, a finding says that it was not reproduced.
One that is like an issue the release knows of names it, to be added there.

## The instructions

The shipped text is the skill `skill/self-audit.md` of the framework component. "Save as the site's own" keeps yours as a site skill that overrides
it, for every audit that starts later, and "Back to the shipped text" retires it. When a newer release brings another shipped text,
the screen says so and shows both as a diff. A person's own skill of that name is never used.

## Who may use it

The artifact group `SELF_AUDIT` (screens and services): denied to all users, with an Always for `ADMIN`. A grant of the System app
does not give it. To let others run audits, give their group an Always on `SELF_AUDIT`. No agent can use it.

To open an example a person also needs the permission `AgentAudit`, which `ADMIN` has, as for any conversation of another user. Each conversation
read whole is in the audit log (`AgentAuditLog`), with who started the audit.

People see in the drawer, at the lock of [private conversations](Assist.md#private-conversations), that conversations may be audited and when
that last happened.

## Retention

An audit is deleted `llm-facade/self-audit@days` (365) after it started, with its findings and reports. A facet goes with its conversation.
