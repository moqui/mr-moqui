---
name: moqui-dev
title: Changing Moqui components with the dev tools
description: Use when you change or extend a Moqui component's files with propose_edit, or need how a save reloads.
kind: guide
unlocks: [propose_edit]
agents: [dev, dev-implement]
surfaces: [drawer, chat, tui]
aliases: [propose_edit, change set, component, dev assist, artifact, reload]
sections:
  components: Components, the site component and upstream components
  artifacts: The kinds of artifact files and where they live
  change-sets: How propose_edit takes a change set
  designs-and-their-code: The trace before a change, a design's link with its tag, and the hemp/ files' ids
  reloading: What a save reloads, and when a restart is needed
---
The dev tools change the files of the components this dev instance runs. The user accepts each change set you propose.

## Components
A component is a directory with `component.xml`. The site component (Settings names it; Repositories creates one) holds what
this site adds and changes. A root developed here (every one, unless Settings unticks it, and those ticked on a shared server) is the app (or framework) this instance is built to
change: its files are changed in place, as the site's are. Every other component is upstream: the framework, the apps,
the libraries. The `artifact` and `source` tools say `side: site`, `side: developed` or `side: upstream` for each
artifact and file; a developed file is changed in place (`target: in-place`), an upstream one is extended. An `artifact`
answer names the
site components (`siteComponents`, the first is the default): an extension goes there, without asking the user. With
none (`siteNote`), tell the user to name one in Settings or create one in Repositories.

Read files with `source`, not on the Workspace screen: `file` is `component://<component>/<path>` or `root:path`
(`mr-moqui-base:plans/README.md`; with no `file` it lists the roots). A long file comes in parts: `more` gives the next
`from`. `grep` gives only the lines with a text (`context` the lines around them). A folder lists its files, and with
`grep` searches them.

## Artifacts
- `entity/*.xml`: entities and view entities; `extend-entity` adds fields, relationships and indexes to another's.
- `entity/*.eecas.xml`: EECA rules. `service/**.xml`: services, by their path (`service/a/B.xml` is `a.B.verb#Noun`).
- `service/*.secas.xml`: SECA rules; `service/*.rest.xml`: REST resources.
- `screen/**.xml`: screens, mounted by their directory; `screen-extend/<component>/screen/<path>.xml`: an extension of
  that screen of another component.
- `data/*.xml`: data files (`type="seed"` loads with every load; `demo` only with demo data).

## Change sets
`propose_edit` takes `summary` and `files`, each `{file, ops | edits | text}`:
- `ops`: XML operations of the lossless layer: `{op: "insert", at: "entities/extend-entity", position: "last", xml: "<field .../>"}`,
  `set-attribute`, `remove-attribute`, `rename-attribute`, `remove`, `move`, `replace`, `set-text`, `wrap`, `unwrap`.
  `at` is a selector of element names with `[attr=value]` (`services/service[verb=run]`) or a path of child indexes.
  Nothing else in the file changes, so its diff is the change.
- `edits`: exact replacements `{old, new}`; `old` must be in the file once (give more of it when it is not).
- `text`: the whole text, for a new file.
Name a file as `component://<component>/<path>`. Each file is checked before the card shows; a problem comes back with
its rule and skill section and nothing is proposed.

## Designs and their code
Before changing a screen, form, service or entity of a component with a `hemp/` set, ask `artifact` for its `trace`
(`{action: "trace", id: "<artifact id>"}` or `file`): the designs, activities and stories it was built for; from a
HEMP item (`<component>:story/<Name>#<id>`) the trace lists what is built for it. A design names its code with a link
(`<link type="implements" artifact="..."/>` in the `hemp/` file) and the code names the design with a tag directly
before the element (the `set-tag` op: `{op: "set-tag", at: "screen/widgets/form-list[name=Tasks]", refs:
["my-site:outline/Tasks#e3m9"]}`). Write the link and the tag in one change set. A commit that delivers an activity
names it in a trailer, one a line with the component: `Activity: my-site:story/FulfilOrder#a7k2`. As a site
extender, Publish with the `vcs` tool's `push` and its `activities` to put those trailers in the commit.

The requirements and designs are XML files under `hemp/` (`story/`, `actors.xml`, `requirements.xml`, `analysis/`,
`outline/`, `graphic-design/`, `data-statement/`, `process/`, `interface/`, `deployment/`), changed with `propose_edit` as
any file; the `hemp-*` skills say how for each role and which section of the book (`component://dev-aide/book/`, read with `source`) has the rules.
A new file's root names `xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-hemp.xsd"`. An item a link can name has
an id: its kind's letter (`a` activity, `o` objective, `r` requirement, `i` idea, `p` paragraph, `n` overlap or gap,
`s` section, `e` element or environment, `f` field, `d` data statement, `t` process step, `c` scenario or cut-over step,
`v` review item, `g` style rule, `m` migration item) and four random lowercase letters or digits, unique in its file,
never a counter and never one already used. In a `hemp/` file a link to an item of the same component leaves the component out
(`ref="story/FulfilOrder#a7k2"`). An item is never removed: a delete marks it `removed="true"` and keeps its content.

A page of end user documentation is a Markdown file of the component's `docs/`. The story or outline names it
(`<link type="documents" file="docs/Packing.md"/>`), and the page names them in a tag on the line below its title
(`<!-- hemp: my-site:story/FulfilOrder -->`): one change set, as for code. When you change what a screen or a story
does, `trace` shows the page to change with it.
A deployment plan (`hemp/deployment/<Name>.xml`: `<environment>`, `<migration>`, `<step>`) says where a password, key or
token is kept, never what it is, even when the user gives it to you.

To see what a service change does before or after you propose it, `try_service` it on the proposed text: `files`
takes the same list as `propose_edit` (nothing is proposed), and `changeSet` takes the approval id of a change set you
proposed. It runs in the sim only: the service, and the services it calls, as the proposed service and script files
define them, and nothing is kept.

## Reloading
A service, SECA, EECA, screen, screen-extend, REST or skill file is live a moment after it is saved. So is an entity
file: the entity model is linked again and the table check adds the new tables and columns (the reload report lists the
DDL); only when a file does not parse does it say "restart to apply", with the problem. A data file is loaded, not
reloaded: the entity view's Save loads its seed records, and Load this file in the Workspace loads any data file.
