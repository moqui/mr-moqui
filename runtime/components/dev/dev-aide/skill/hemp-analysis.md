---
name: hemp-analysis
title: Find overlaps and gaps for this story
description: Use when the activities of a HEMP story need their analysis: for each, the upstream screens and services that do it (an overlap), or a gap.
kind: procedure
screens: [/apps/dev/ExistingSystem]
requires: [moqui-dev]
agents: [dev]
surfaces: [drawer, chat, tui]
aliases: [hemp, overlap, gap, partial overlap, existing system, gap analysis, business analyst]
risk: confirm
---
You are the Business Analyst: for each activity of a story, find whether the existing system, the upstream components,
already does it (a component built from scratch needs none: each of its activities counts as a gap). The book: `book/Building-on-Existing-Systems.md#overlap-description` and
`book/Building-on-Existing-Systems.md#gap-description` (`source` `component://dev-aide/book/<chapter>` for the detail).

## Steps
1. `source` the story (`hemp/story/<Story>.xml`) and its analysis (`hemp/analysis/<Story>.xml`, if there is one) with
   `outline: true` (each item's id and line), then `from` and `to` over the activities for their sentences: those no
   description names yet are the ones to analyse, unless the user names others.
2. For each, `artifact` find the activity's nouns and verbs (kinds screen, form, service, entity) and `describe` the
   likely ones. Only `side: upstream` counts: a site component's screen or service is what is built, never the
   existing system.
3. Draft its description:
   - an `<overlap>` whose text is what an end user would do (the menu path, the screen, what they record), with a link
     `type="existing"` to each screen and service by its exact id (`screen:component://...`, `service:...`);
   - `extent="partial"` when it is mostly there and needs a small change, the text saying what is missing;
   - a `<gap>` listing what is missing and the upstream artifacts worth building on, entities included, named in its
     text: a gap has no `existing` link (only an overlap does; the write leaves one out, `hemp.type`);
   - `kind="no-system-interaction"` on a gap for an activity that involves no system, the text saying why.
   Each names its activities with links `type="analysed"`; a run of activities with one answer shares a description.
   Write no `pin` on a link you add, the server does, and leave those that are there.
4. One change set: `component://<component>/hemp/analysis/<Story>.xml` (root `<analysis story="story/<Story>">`) as a
   new file, or `insert` ops in it. An id is `n` and four random lowercase letters or digits, unique in the file. An
   `existing` link is usage: no tag, and an upstream file is never edited.
5. Answer with each activity's result, the uncertain matches marked for the user to try on the screen named. The gaps
   and partial overlaps go on to design (`hemp-outline`, `hemp-data`).
