---
name: moqui-specs
title: Component specs
description: Use when you write or run a spec of a component's services or screens with moqui test.
kind: reference
agents: [dev, dev-implement]
surfaces: [drawer, chat, tui]
aliases: [spec, test, checkData, moqui test]
sections:
  specs: A spec file
---
## Specs
`test/<Name>.spec.js` of the component: `spec({ setupSpec() { login("john.doe") } })` then `feature("what it does",
{ expect() { const out = ec.service.sync().name("a.B.run#Thing").parameters({...}).call(); out.result == "x" } })`;
each expression line is checked. `checkData(xml)` is a call inside `expect`, not a member of the feature: it compares
records with the database and gives back what did not match, so
``const errors = checkData(`<entity-facade-xml><moqui.example.Example exampleId="${out.exampleId}" exampleName="A"/></entity-facade-xml>`)``
then `errors.length == 0`. A feature that writes rows removes them in its `cleanup()`. Run it with `run_specs`
(`component`, `specs` by name), which runs the saved files of this conversation's tree (its worktree where it has one) in
a scratch database and answers the tree, each feature and each failure's text; on a command line it is
`./moq test <component> --spec <Name>`. Propose a spec before you run it.
A browser spec in `test/client/` runs with `run_specs` too (on a command line
`./moq test-client <component> --serve --spec <Name>`), and the picture of a page it failed on comes with the answer.
