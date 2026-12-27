---
name: hemp-review
title: Review this implementation against its design
description: Use when an implementation should be compared with the HEMP design or story it came from, found by the trace, and the differences listed.
kind: procedure
screens: [/apps/dev/Review, /apps/dev/Implementation]
requires: [moqui-dev]
agents: [dev]
surfaces: [drawer, chat, tui]
aliases: [hemp, review, implementation review, compare, design review, trace, qa, test scenario]
risk: reversible
---
Each role reviews what was built from the artifact it made: the UI Designer a screen against its outline, the System
Architect services, interfaces and data against the technical designs and their mapping, the Business Analyst the
activities of the story. The book: `book/The-Story-of-HEMP.md` (its sixth activity),
`book/User-Interface-Design.md#design-review-and-testing`, `book/Implementation.md#implementation-review` and
`book/Implementation.md#high-level-test-scenario` (`source` `component://dev-aide/book/<chapter>`).

## Steps
1. `artifact` trace: from the code (`toward: "requirements"`) to the design items and activities it was built for, or
   from a design item or activity (`toward: "implementation"`) to what was built for it. With nothing found say so:
   the code names no design (no tag), or the design names no code yet; that is a finding too. An edge with `changed`
   is changed since: its activity was reworded after the design was made from it, so check that the design still says
   what the activity says. Still fits, which confirms it, is the user's.
2. `source` both sides: the design item (outline element, process outline, interface, data statement) and the code
   element (screen and form, transition, service, entity), by `artifact` id or by `outline: true` and then `from` and
   `to`, so a large file is read in parts.
3. Compare, for the role asked (all of them when none is):
   - outline: each section and element has its place on the screen, its fields are shown or recorded, its
     interaction and response are the transition's and the screen it goes to;
   - data mapping: each field reads and writes the entity field its `maps` link names; each data statement's
     `implements` field exists;
   - graphic design (`hemp/graphic-design/<Name>.xml`): each style rule holds in the style sheet or theme it is linked to
     and on the screens of the outlines it `styles`;
   - process outline and interface: the service's steps, trigger, parameters and fields are the design's;
   - story: each activity has what does it (its designs implemented), conditions and alternate flows included;
   - scenario (`hemp/scenario/<Story>.xml`): each step has its feature in the spec Save as spec made
     (`test/acceptance/<Story>.spec.js`), with the step's tag above it, written and no longer ignored;
   - documentation: the page a story or outline `documents` says what the screen does now, under the story's headings;
   - deployment plan (`hemp/deployment/<Name>.xml`): each migration item's service or data file writes the entities and
     fields it `maps`, and nothing in the plan is a secret;
   - the story's review (`hemp/review/<Story>.xml`): an activity of the newest round marked supported whose code your
     comparison finds missing or different.
4. List the differences, each with the design item's reference and the code's `file:line`: missing, different, and
   built but in no design. Change nothing yourself: a difference is fixed in the earliest artifact it affects, by the
   role that owns it (a developer does not change a design alone), so propose a change set only after the user says
   which side to change. The review's marks (functionally supported, accepted) are the user's, on Review › Implementation
   Review.
