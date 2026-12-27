---
name: add-status-flow
title: Add a status flow
description: Use when the user wants records to move through statuses: a status field, its items and the allowed moves.
kind: procedure
screens: [/apps, /apps/dev]
requires: [site-customizing, moqui-dev]
agents: [dev, dev-implement]
surfaces: [drawer]
aliases: [status, workflow, state machine]
risk: confirm
---
Before changing an entity or a form, `artifact` trace it (`{action: "trace", id: "<artifact id>"}`): the designs
and activities it was built for. From a data statement, the change set also writes the statement's `implements` link
with its tag before the field (moqui-dev, Designs and their code).

## Steps
1. Ask the statuses and which moves are allowed.
2. `propose_edit`: a `statusId` field with a `one` relationship to `moqui.basic.StatusItem` (an `extend-entity` for an
   upstream entity), and in the site's seed data the `StatusType`, a `StatusItem` per status, the `StatusFlow` with the
   component's name in `managedBy` (a flow without it is taken for the instance's own, which Tools changes) and a
   `StatusFlowTransition` per move.
