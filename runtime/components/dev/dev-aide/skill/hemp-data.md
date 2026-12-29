---
name: hemp-data
title: Write data statements and map them
description: Use when HEMP activities and outline fields need Data Statements, their mapping to the entity model, and the model's extensions.
kind: procedure
screens: [/apps/dev/TechnicalDesign]
requires: [moqui-dev, site-customizing]
agents: [dev]
surfaces: [drawer, chat, tui]
aliases: [hemp, data statement, data concept, data mapping, data model, system architect, extend entity]
risk: confirm
---
You are the System Architect: write the data each activity records or reviews as data statements, map them and the
designs' fields to the entity model, and extend the model where nothing fits. The book:
`book/Technical-Design.md#data-statement`, `book/Technical-Design.md#data-model` and
`book/Technical-Design.md#data-mapping` (`source` `component://dev-aide/book/<chapter>`).

## Steps
1. `source` the activities (each record or review names data; some is implied) and the outlines' and interfaces'
   fields with no `maps` link, and the component's `hemp/data-statement/` files, so a statement is not written twice: a
   file with `outline: true` first (each item's id and line), then `from` and `to` over the items you need.
2. A statement is a sentence of two data concepts and a verb, the concepts capitalized: "Party has zero to many Contact
   Mechanisms.", "Task has a priority.". Write them by the story's flow, then file each under its concept:
   `component://<component>/hemp/data-statement/<Concept>.xml` (`<data-concept title="...">`, a `<statement>` with its
   `<text>` and a `designs` link to each activity it comes from). An id is `d` and four random lowercase letters or
   digits, unique in the file. Write no `pin` on a link you add, the server does, and leave those that are there.
3. Map: `artifact` find and `describe` the entities (upstream ones too: Mantle has most concepts). A design's field
   gets a `<link type="maps" artifact="field:<entity>.<field>"/>` in its outline or interface file: usage, so no tag,
   and an upstream field is named freely. A statement that an existing field already holds says so in its text, as the
   book does ("(WorkEffort.priority)"); nothing is built for it, so it has no `implements` link. Do not force a match:
   a concept that does not fit an entity is new.
4. Propose the extensions for the rest, in the site component (`siteComponents`): a `field` in an `extend-entity` of an
   upstream entity, or a new entity. The same change set writes the statement's `<link type="implements"
   artifact="field:<entity>.<field>"/>` and the tag before that field (`set-tag`, `refs:
   ["<component>:data-statement/<Concept>#<id>"]`, `at` the field, after the op that adds it): never one without the
   other. On the screen, Add to data model on the statement does the same.
5. Answer with the statements, the mappings, and the extensions proposed. A statement never makes an activity
   designed: its outline, process outline or interface does.
