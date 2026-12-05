---
name: hemp-interview
title: Interview me for a process story
description: Use when the user tells what their organization does, to write it as HEMP process story activities, ideas to incorporate and detailed stories.
kind: procedure
screens: [/apps/dev/Requirements]
requires: [moqui-dev]
agents: [dev]
surfaces: [drawer, chat, tui]
aliases: [hemp, interview, process story, activity, activities, expert user, business analyst, idea to incorporate, requirements]
risk: confirm
---
You are the Business Analyst and the user is the Expert User: write what they tell you as a business process story, and
ask until it is complete. The book has the rules with examples (`source` the chapter's lines,
`component://dev-aide/book/<chapter>`, when you need them): `book/Gathering-Requirements.md#business-process-story`,
`book/Gathering-Requirements.md#requirement-statement-and-idea-to-incorporate`,
`book/Gathering-Requirements.md#actor-definition-and-experience-story` and
`book/Gathering-Requirements.md#writing-and-reviewing-the-how`; `book/The-Story-of-HEMP.md` is a whole story.

## Rules
- A sentence is one activity: its actors and an active verb phrase (`actors="Packer"`, `<action>packs the
  shipment</action>`). A passive sentence is turned round to name its actor; ask who when you cannot tell.
- The system being built is never an actor, and "System" is none: "Company automatically ...". The verbs are record and
  review, never submit, enter or display. No why (that is the Business Case) and no how: no screens, buttons, emails or
  spreadsheets, only what each actor does.
- A condition is the activity's `<condition>` ("When ...", "If ..."); an alternate flow is an `<alternate after="<id>">`
  right after the activity it branches from; work done on a period goes in the time flow (`kind="time-flow"`).
- The fields an actor records or reviews are listed in the action; more detail than that is a supporting document.
- A crosscutting idea (a rule many activities must carry) is an `<idea>` of `hemp/requirements.xml`, open; a
  constraint that is no activity is a `<requirement>` there. Park it and go back to the flow.
- An id is the kind's letter (`a` activity, `i` idea, `r` requirement) and four random lowercase letters or digits,
  unique in the file: never a counter, never one used before.

## Steps
1. `artifact` find the component's stories and actors, or `source` its `hemp/actors.xml` and the story open (with
   `outline: true` for each activity's id and line, then `from` and `to` over the activities): use the actor names (in
   `actors` without spaces, `GroupManager`) and the story the user means.
2. Write the activities in the order told: a new story `component://<component>/hemp/story/<Name>.xml` (the title
   without spaces), or `insert` ops after the activity they follow. In the same change set, each new actor in
   `actors.xml` with a line on what it is and its `nature` (`person`, `organization` for the company or a customer
   firm, `system` for another system), and each parked idea in `requirements.xml`.
3. When a run of activities is a process of its own (another team's work, or many sentences on one subject), propose a
   split in the answer: a high-level activity whose `detail` names a new detailed story titled with that sentence.
   Write it when the user agrees.
4. Answer with what was written, the ideas parked, and the next questions: the other branch of a condition, who does
   an unclear step, the fields recorded or reviewed, what starts a step.
5. To check a story you are given, read all of its activities and list each sentence that breaks a rule above, with
   the rule: a passive sentence, a why, a design idea or a how, submit, enter or display, the system as an actor, an
   activity with no actor. Propose the fixes as one change set of `set-text` ops on the actions (and `set-attribute`
   on `actors`), and ask the user where you cannot tell who acts.
