---
name: screen-xml
title: XML screens and the screen-xml canvas
description: Use when you write an XML screen or screen-extend, or show one on the canvas with write_ui kind screen-xml.
kind: reference
unlocks: [write_ui]
agents: [dev, dev-implement]
surfaces: [drawer]
aliases: [screen, form-single, form-list, transition, widgets, agent-tool, agent-skill, screen-xml canvas, archetype]
sections:
  screens: A screen's parts
  forms: Forms and lists
  agent-tools: A screen's tools for agents
  canvas: Showing a screen on the canvas
  archetypes: The style guide's screen archetypes
---
## Screens
`<screen>` with `parameter`, `transition` (a `service-call` and a `default-response url="."`), `actions` and `widgets`.
Subscreens are the screen files in the directory of its name, or `subscreens-item` elements.

## Forms
`<form-single name="EditThing" transition="updateThing" map="thing">` with `field` elements, each with a
`default-field title=""` and a widget (`text-line`, `drop-down`, `date-time`, `display`, `hidden`, `submit`);
`field-layout` with `field-ref` places them. `<form-list name="ThingList" list="thingList">` with columns from its
fields; `search-form-inputs` lists filter from a find form.

## Agent tools
For a screen an agent sees little of (a `.qvue`, a board, a sheet), beside its transitions:
`<agent-tool name="board_draw" title="Draw on the board" document="wikiPageId">` with a `description`, `in-parameters` (as a
service's), an optional `preview`, then `actions` whose script returns the answer, or a `service-call`.
- `authz-action="view"` reads, and a write in it fails; any other asks the user. `document` names the parameter with the id of
  the one document it changes, and the user is asked once for it: never on a tool that deletes, sends or saves other records.
- A parameter the page has takes the page's value; the call cannot give another, nor a name the screen sets. The always-actions see what the call gives.
- Check first and change an open document last: a rollback does not take that back.
- `preview` returns a text that says what the call would change, the same each time for the same data (no time, no random id).
- `take-back` undoes a call for its user, once: the actions return `inverse` (the ids added, the values before), and it gets that
  as `inverse` beside the call's parameters. It leaves out what someone changed since. `readers` names the service that tells
  who sees the `document`, which every `document` tool needs (implements `org.moqui.agent.AgentServices.get#DocumentReaders`).
- `agent-tool-include name location` takes a tool of another screen; `agent-skill` is the screen's few words for agents; a
  `screen-extend` adds or replaces by name. At most 8 tools and 4,000 characters, which `check` holds.
- Grants name it as a transition: `AT_XML_SCREEN_TRANS`, `<screen location>/<tool name>`. Test it with `agentTool(path, name, parameters)`.

## Canvas
`write_ui` with `kind: "screen-xml"` shows the page of a screen with your program standing at its location; nothing is
saved. The program starts with one line naming both:
`<!-- screen-xml at="component://my-site/screen-extend/example/screen/Gallery/ExampleDetail.xml" path="/qapps/example/Gallery/ExampleDetail?exampleId=100" -->`
then the screen or screen-extend as it would be saved. It is checked like a file; to save it, `propose_edit` it.

## Archetypes
Landing, List, Detail, 360, Task, Board, Calendar, Split, Settings, Wizard, Dialog, Report, Editor, Panel and Tree list,
as the example component's Gallery shows them (`component://example/screen/Gallery/`).
