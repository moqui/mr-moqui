---
name: spec-from-try
title: Write a spec from my last Try
description: Use when the user wants a spec of a service from what it did when run in the sim.
kind: procedure
screens: [/apps/dev]
requires: [moqui-specs, moqui-dev]
agents: [dev, dev-implement]
surfaces: [drawer]
aliases: [spec, test, try, checkData]
risk: reversible
---
From a High Level Test Scenario, `artifact` trace its step first; the feature carries the step's tag on the line
above it (`// hemp: <component>:scenario/<Story>#<id>`), and the same change set writes the scenario's `spec` link
with the file's tag (moqui-dev, Designs and their code).

## Steps
1. `try_service` the service with the parameters (the user's last Try's, or ask them).
2. Write a feature that calls it with those parameters, checks the out-parameters, and `checkData` of the rows the sim
   wrote (trimmed to the fields that matter). An id the sim made is negative (`-1`) and a real run makes another: take
   it from the out-parameters (`out.exampleId`), never the sim's value.
3. `propose_edit` it into `component://<component>/test/<Service>.spec.js` (append a feature when the file is there).
4. Tell the user the service view's Try panel does the same by hand: Save as spec after a Try in sim, then Run spec runs
   the file in the sim, so it writes nothing. For an ECA rule, the ECA view's Try the condition saves a context as a
   fixture and Save as spec writes a feature that runs the rule's trigger with it.
