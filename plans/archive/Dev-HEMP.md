# Dev AIDE by HEMP

2026-11-18, design; reviewed for implementation 2026-12-05. Status: built and archived. Every phase, P0 to P7, was done on
2026-12-05; what they put off (§11, Later) was decided on 2026-12-25 (H35 to H41) and built by 2026-12-27: [§13](#13-what-was-put-off-as-it-was-built)
says how, and where it departs from the text before it. The guide is [Dev-AIDE](../../docs/tools/Dev-AIDE.md). This plan makes HEMP the structure of
[Dev AIDE](design-dev-aide.md): its terms, its process as the menu, Coarchy's screens adapted for the
requirements work, and a diagram-like overview of a site. It adds to the Dev AIDE design and changes its menu (this
document's §4; the design's menu is the table in its §1); the decisions D1 to D22 cited here are that design's. The
storage, the Coarchy scope, the overview and the place of agents were decided with the user on 2026-11-18 (H3, §5,
H8, H9, H13), and the book in the component after the first draft, also that day (H14, §9). The first draft's eight
open questions were answered that day too (H15 to H22). The boards were added on 2026-11-21 (H23 to H26). The review
of 2026-12-05 checked every citation against the tree and against Coarchy, and added how requirements, designs and
code are found from one another (H27 to H34, §3.1 to §3.6).

It uses the whiteboard of [Comms-Whiteboard](Comms-Whiteboard.md), which is built (its MW1 on 2026-11-21,
the plan archived 2026-11-25). The Boards are an optional tool here (H23 to H26, §7.6): layout sketches beside a
Screen Outline, design and interview boards, a story or the Screen Flow Diagram opened on a board, and the book's
figures. A story is edited as lanes of its own rows (H35), not on a
bound board as [Comms-Whiteboard §7](Comms-Whiteboard.md#7-process-editing-on-a-board) set out.

Sources. HEMP: "HEMP: An agile approach to analysis and design", David E. Jones, revision 1.0, 2013
(`~/Dropbox/Business/MyBooks/hemp/HempTheBookv1.0.pdf`; "p." is its printed page) and its back-cover artifact diagram
(`diagrams/NewHempArtifactDiagram.pdf` there). Coarchy: a Moqui Java component written around HEMP,
`github.com/coarchy/coarchy`, read at `1f0d3b7` (2024-08-05, branch `coarchy`) in a clone beside this repository
(`../coarchy`).

Paths: `DA/` is `runtime/components/dev/dev-aide/`, `fw/` is `runtime/components/base/framework/`, `coarchy/` is the
Coarchy clone, and `my-site` stands for a site's own component (D17). Every other path is relative to this repository.
Code is cited by function or section name where it has one, since line numbers move.

---

## 0. Decisions

| # | Decision | Why |
| --- | --- | --- |
| H1 | The book's names are the UI's names, spelled as the artifact diagram spells them: Process Story, activity, Actor Definition, Requirement Statement, Idea to Incorporate, Experience Story, Business Case, Overlap Description, Gap Description, Screen Outline, Functional Wireframe, Screen Flow Diagram, Data Statement, Data Model, Data Mapping, Initial Data, Process Outline, System Interface, Screen, Service & API, High Level Test Scenario, Low Level (Task) Test Scenario. The roles are Expert User, Business Analyst, UI Designer, System Architect, Software Developer and QA Technician. The diagram's Graphic Design, End User Documentation and Deployment and Migration Plan are later (§11). Dev AIDE adds two the book does not name: the Implementation Review (the record of its sixth activity) and the Board (H23). | Asked for. One vocabulary across the book, the screens, the files and the agents' skills. |
| H2 | Names already taken keep their meaning: "spec" is a `moqui test` spec, "project" is `moqui.devtools.DevArtifactProject` and a task source's projects, "site" is the site component (D17). A HEMP set belongs to a **component**, and the overview is of a component, the site's by default. HEMP's "artifact" and the index's "artifact" become one thing (H5). | "Project" has two meanings here already; a third would mislead. |
| H3 | HEMP artifacts are XML files under `<component>/hemp/` with a schema (§3), written through Dev AIDE's save pipeline and the lossless XML layer, so a save is a minimal text edit and the git diff is the change (D3). No `moqui.dev` entity holds requirements or designs. | Decided with the user. Git is what a team shares: a dev instance's database is its own, a developer's or a shared team server's (D19), so rows would not travel with the code. Git gives the history, the diff between two revisions and the review that the book's chapter 8 asks of a tool, and agents read the files as source. Amended 2026-12-05: D19 has a shared mode, so "one developer's" was only the primary case. |
| H4 | An activity has a stable id in its story file (H28). Order is the order in the file. A paragraph break is an element of its own. A high-level activity names its detailed story, to any depth, and a save that would make a loop is refused. | Coarchy orders by a `sequenceNum` that its arrow moves, inserts and paragraph breaks renumber without the story (a move can renumber another story of the organization), writes a break as an empty activity, and guards against a loop only by offering as an existing substory a story that has none of its own (§2.2). |
| H5 | Every HEMP artifact and every link between two of them, or between one and an implementation artifact, is in the artifact index: file kinds, artifact kinds, and the links as references. A link is written in the HEMP file §3.3 names for it, and the index answers the other direction. What was built from a design also carries a tag naming it (H30), and a check holds the two equal. | Search, References, the Browser and the agents' `artifact` tool then work on requirements and designs with no second store. The book wants incoming links shown automatically. Amended 2026-12-05 (was "written once"): the tag was decided with the user, so that code says what it was built for with no tool at hand. |
| H6 | The menu is the HEMP process: Overview, Requirements, Existing System, User Interface Design, Technical Design, Implementation, Review, then Boards, then the tools (Workspace, Repositories, Artifacts, Tasks, Settings), then Book. Entities becomes Technical Design › Data Model, Data becomes Initial Data, Screens becomes Implementation › Screen, Services becomes Service & API, and ECA Rules goes under Implementation. A menu title is the book's name, singular; a path is the screen's file, plural where it lists (`Implementation/Screens`). | Asked for. In the book the physical data model is design, and screens and services are implementation. |
| H7 | The list-shaped HEMP screens are XML screens, form-lists and dialogs as Coarchy's Full Edit is, whose services apply one operation per submit to the file. They work in the browser and the terminal with no `.qvue`. Two screens have a `.qvue`: the Overview, with a list as its twin, and the board editor (`Boards/Board.qvue` with a `.tui.json` twin, as `BasicComms/Boards/Board.qvue` has), since no XML widget draws a board. | Practices-App-Dev allows a `.qvue` only where XML widgets cannot express the page, and Coarchy's screens port most directly this way. Amended 2026-12-05: the board editor was missing. |
| H8 | The Overview is the book's artifact diagram drawn for one component: its group boxes, a card per artifact type with its count and coverage in its role's colour, and the book's arrows, dashed where the book dashes them. Fixed coordinates on `m-pan-zoom` with one SVG layer for the connectors: no layout library and no Mermaid (as D9 decided for the Artifact Browser). | Decided with the user. The diagram does not change shape, so nothing has to lay it out. |
| H9 | The trace of one item is the Artifact Browser, which learns the HEMP kinds: an activity in the centre, what it came from on one side, and the outlines, data statements, entities, screens and services it led to on the other. The sides are the links' flow (§3.3: toward requirements, toward implementation), not the direction a link is written in, which is how the Browser groups today. | Decided with the user. The Browser draws this from the index's references. Amended 2026-12-05: an objective's link and an outline element's link both arrive at an activity, from opposite sides of the process. |
| H10 | An activity's state is derived, not typed in: not analysed, overlap, partial overlap, gap or no system interaction; then designed and implemented; then, recorded in a review file, functionally supported, not supported or not applicable, and accepted. §3.6 defines each. Coarchy's `implementationId` (already being done, to be started now, to be done at some point) is a phase: an activity may carry a `phase` for trimming scope. | After the analysis the book's story "becomes an overview of what is supported in the existing system and what is not" (p. 44). |
| H11 | The existing system of a gap/overlap analysis is the upstream components (D17). An Overlap Description links activities to upstream screens and services; a gap is designed, and built as an extension in the site component. | Dev AIDE is extension first, which is the book's "reuse the existing system" path (p. 43). |
| H12 | Not taken from Coarchy: organizations as tenants and their entity filter (the component is the scope), invitations, premium gates, credits and Stripe, the public site with its templates, newsletter and blog, agreements, users assigned to actors, task emails, the search documents, the vendor side of product evaluations and their reports, tags on value statements, cloning an organization, hiding a story, copy-on-write of an activity a finished evaluation uses (git has the history), text import into a story, and the paste history. | They serve its hosted, multi-tenant business. A component in git replaces the organization. |
| H13 | Agents come after the screens (P7): skills per HEMP role for the `dev` agent, every write a change set through `propose_edit` (D11). | Decided with the user. The files and their rules have to exist before a skill can be held to them. |
| H14 | The whole book is in the Dev AIDE component as Markdown, a file per chapter (`DA/book/`), as a re-release of the 2013 book under this repository's CC0 terms: corrected, improved, and adapted so that each chapter says how its step is done on the screens. Its release is the MR Moqui version it ships with, 0.1.0 first. It is the reference, the guide to the HEMP screens, the online help of the HEMP screens, and what the role skills cite. The appendix's examples are also a working HEMP set in the example component. | Asked for: Coarchy shows excerpts, and the book is short (about 21,000 words), so the whole of it explains the process better than a selection. Text that ships with the component is there for the help and for the agents, on any dev instance. The terms, the corrections, the adaptation to the screens and the version were decided by the author, 2026-11-18. |
| H15 | The schema, `mr-hemp.xsd`, is with the framework's XSDs, and the HEMP extractor is in the framework's index beside the entity, service and screen extractors. What the index has to learn for it is listed in §3.5 and is P0's. | Answered question 1. The index is one, and `moqui refs`, MCP and the Browser then read HEMP artifacts with no new mechanism. Amended 2026-12-05: today a `hemp/` file is of no kind the index reads and is dropped from the reload report. |
| H16 | The Overview replaces Home. Home's panels move: the restart banner and Publish to the Overview's header, the "Site extensions" box to Implementation › Customizations, the create-component dialogs to Repositories, the reload log to the Workspace. | Answered question 2. One landing page. |
| H17 | The time flow is a story of its own kind: one file whose activities are grouped under periods. Daily, weekly, monthly, quarterly and yearly are built in and sort in that order; a time flow may declare named periods of its own ("Fiscal period close", "Payroll run"), which sort where it places them. It is in the story list beside the summary story and uses the story editor with a period column. | Answered question 3. The book keeps time-triggered activities in a separate flow by period (p. 39), and one place shows everything that happens at month end. |
| H18 | The site component owns the summary story. Its high-level activities link to detailed stories in itself and in other components, upstream ones included, and the site's Overview follows those links: a card's count includes what the story reaches in other components, with the split shown ("41 activities, 12 upstream"), and its list is by component with upstream items read-only. | Answered question 4. A site is built from several components, and its requirements are one story. |
| H19 | mr-boss Insights may import a HEMP story once as a flow map (actors as lanes, activities as steps), a copy edited on its own from then. It is a later step in mr-boss, not a phase here, and nothing in production reads `hemp/` files. | Answered question 5. Flow maps run in production for the people doing the work; a HEMP story is a requirement in a dev instance's files. |
| H20 | A Functional Wireframe is a prototype: a draft screen made from its outline in the screen builder, with sample data, reviewed by role playing before it is finished. An image may also be attached to an outline, kept beside it and named for it (`outline/Pack.png` with `outline/Pack.xml`, `Pack-2.png` for a second state). | Answered question 6. The book lets a partly functional prototype stand in for a wireframe (p. 50), and here a real screen is quick to make. The image is for a wireframe drawn elsewhere. |
| H21 | A commit names the activities it delivers in trailers, one a line (`Activity: my-site:story/FulfilOrder#a7k2`, the component always written), which Publish offers from what changed (§3.5). A story row lists its commits from every root's git history, whoever made them: Publish, an agent or a terminal. The dev agent's skill and the pre-commit skill say to add the trailer. Nothing is recorded outside git, and nothing changes on a task source. Commits are a list on the row: they are not walked by the trace and never change a state. | Answered question 7. Tasks often live on another server; git is in every root. Amended 2026-12-05: the reference's form (H27), several trailers, and what a squash on a forge can lose. |
| H22 | Dev AIDE's own `hemp/` set is the first real one: the book's chapter 2 as its summary story, its screens as the design. Other existing plans stay as prose; HEMP sets are for new work. *Amended 2026-12-22:* a set may also describe what is already built. Dev AIDE's covers all of its screens, under a new summary story (`DevelopSite`) that has the HEMP process as an activity, and framework, tools, basic-comms, webroot, agent-code and demo have sets, as have the application components mr-mantle, mr-marble, mr-boss and mr-pass (§9); the plans themselves stay as prose. | Answered question 8. Chapter 2 is already a process story, and the tool is tested on itself. |
| H23 | A drawn HEMP artifact is a board: an Excalidraw `.excalidraw` file in `hemp/`, its images in a directory named for it beside it, edited with `m-whiteboard` in file mode ([Comms-Whiteboard §4.2](Comms-Whiteboard.md#42-m-whiteboard)) and saved whole through the save pipeline like any file, so the audit, the lock and the git diff are the ones every save has. A board in file mode is one person's at a time: a shared dev server's co-editing (D19, the design's F15) is of text files. The Boards screen lists a component's boards. | Asked for, 2026-11-21: the whiteboard is built first and HEMP uses it. A board in git is a readable diff by element, and the same file opens in a wiki space. |
| H24 | A board's element may link to a HEMP artifact with a `hemp:` link (`hemp:my-site:story/FulfilOrder#a7k2`, `hemp:my-site:outline/Pack#e3m9`) or to an implementation artifact with an `artifact:` link (`artifact:entity:mantle.order.OrderHeader`), both in the forms of H27. The index reads a board's links as references of the type `hemp-drawn`, so the Trace and References show the boards an item is on, and a link to something gone is a broken link (§8). | Proposed 2026-11-21, settled 2026-12-05 with H27. One store of links (H5); a board is part of the design, not a picture beside it. |
| H25 | A Board is an optional tool for prototyping and talking about layouts: a **layout sketch** beside the outline (`outline/Pack.excalidraw`, `Pack-2.excalidraw` for a second state), drawn freehand with the wireframe library or started by Draw sketch from the outline's sections and elements, each shape linked to its element. Draw sketch gives the board a skeleton, which the browser turns into shapes; the file exists from the board's first Save. Once the general idea of a screen is known, the Functional Wireframe, the prototype screen of H20, is the recommended form. A sketch is not the Functional Wireframe and does not count in its coverage; it stays as the record of how the layout was worked out. | Asked for, 2026-11-21. A sketch is quicker while a layout is still open, and easier to show others; a prototype with sample data is what role playing walks through (p. 55). Amended 2026-12-05: the whiteboard never sizes shapes on the server. Amended 2026-12-16: but for the shapes an agent draws with a board's tools, where there may be no browser to measure the text: the server sizes those ([Assist-Upgrades2](Assist-Upgrades2.md#j4-whiteboards) J4, E13). Draw sketch stays as it is, a skeleton the browser turns into shapes. |
| H26 | A derived diagram stays derived: the Screen Flow Diagram and a story's flow are Mermaid made from the files. Open as board puts one on a board as a Mermaid frame that keeps its source ([Comms-Whiteboard §4.5](Comms-Whiteboard.md#45-mermaid-on-a-board)) for a session to mark up, saved under `board/`; Regenerate replaces the frame from the files. Editing a story's activities on a board, workflow-like, waits for process editing ([Comms-Whiteboard §7](Comms-Whiteboard.md#7-process-editing-on-a-board)), which needs a plan of its own, and whose bound board will be `story/<Name>.excalidraw` beside the story; until then a story is edited in its rows, and a board of it is a copy. The Overview stays as H8 decided. | Asked for, 2026-11-21. The files are the truth; process editing is a significant piece of work that the BOSS editors share. |
| H27 | One form of reference everywhere: `<component>:<dir>/<Name>#<id>` for a HEMP item, the path under `hemp/` with the component in front (`my-site:story/FulfilOrder#a7k2`), and an implementation artifact by its index id, whole (`service:mysite.PackServices.pack#Shipment`). A HEMP item's index id is its reference with its kind in front (§3.1). | Decided with the user, 2026-12-05. The first draft wrote a link four ways and never said how another component is named. |
| H28 | Every item a link can name has an id, not only an activity: a letter for its kind and four random characters, unique in its file, never a counter. A duplicate is an error. A deleted item leaves a tombstone. A file's name is its artifact's identity; Rename and Move rewrite every link and tag and leave an alias (§3.2). | Decided with the user, 2026-12-05. Two branches that each add `a6` merge cleanly in git, and every link to `#a6` then names one of two activities. |
| H29 | The links are a registry (§3.3): for each, its reference type (all prefixed `hemp-`), what it is from and to, the file it is written in, its flow, whether a tag mirrors it and whether a state counts it. The schema, the extractor, the coverage lines and the trace are made from it. | Proposed 2026-12-05, settled with the user 2026-12-25. The first draft listed twelve types in a parenthesis, with none for an experience paragraph, a requirement statement or the Screen Flow, and `implements` is already a service interface's reference type. |
| H30 | What is built from a design carries a tag: a comment that is `hemp:` and the reference of the design item, in the screen, form, service, ECA rule, entity, field, data file, spec or code file made for it, when that file is in a component the user can write. The HEMP file still holds the link; the check holds the two equal. Usage links (a field's Data Mapping, an overlap's upstream screen) are in the HEMP file only (§3.4). | Decided with the user, 2026-12-05: tags in every implementation artifact, for the built-for links. Rust, `.qvue` and client JavaScript are not in the index, and a file read with no tool at hand should say what it is for. |
| H31 | From code to its requirements and from a requirement to its code is one query, with no server: `moqui refs <name> --hemp`, the `artifact` tool's `trace`, and the Browser's Trace, all walking the registry's flow in one direction. `moqui check --hemp` reports a broken link or tag, a link without its tag and a tag without its link (§3.5). | Proposed 2026-12-05, settled with the user 2026-12-25. The index answered "what references X" one step at a time and only for resolved references; a requirement is three or four steps from a screen. |
| H32 | A change that breaks a link says so where it is made: a save's problems and a pull's answer list the HEMP links it broke, and the language server's rename rewrites the HEMP links that name the renamed artifact instead of refusing the rename; a tag needs no edit, as it names a HEMP item and stays with its element (§3.5). | Proposed 2026-12-05, settled with the user 2026-12-25. Renaming a service in an editor nulls the link silently today, and from the renamed service "no requirements" looks the same as "lost". |
| H33 | Two directories of §3 are renamed so that they do not echo the component's own: `hemp/data-statement/` (was `data/`) and `hemp/scenario/` (was `test/`). | Proposed 2026-12-05, settled with the user 2026-12-25. `my-site:data/Party` read as a data file, and the index has a `data` kind. |
| H34 | The story editor takes the behaviour of Coarchy's current editor (its "Edit", `EditProcessStoryV3`), in form-lists: edit in the row, add in the last row and below a row, select rows to Cut, Copy, Copy to, Move to and Delete, paste below a row, and restore a deleted activity (its tombstone, H28); with the Full Edit's filters on actor and text. Drag to reorder, which Coarchy's editor has in a `.qvue`, stays later (§5). The Existing System screen takes Coarchy's product evaluation as its precedent: Full Gap, Partial Overlap and Full Overlap for each activity, the product being the upstream components (H11). | Proposed 2026-12-05, settled with the user 2026-12-25. The first draft described the two older editors; Coarchy's own gap and overlap record went unnoticed. |
| H35 | A story is edited on a board as a **lanes view** of its own rows: `view-lanes`, a view of any form-list beside `view-board` and `view-tree`, with a lane per actor, the steps in the story's order and arrows drawn from it. Positions come from the story, so there is no `story/<Name>.excalidraw` and no bound board. A note on an interview board becomes an activity with Make activity. Replaces the last part of H26 and §7.6's "Later". | Decided with the user, 2026-12-25. A story is an ordered list with an actor on each row; Excalidraw reports no single edits, and a graph library's ports and routing serve free graphs. |
| H36 | BOSS Insights flow maps, BOSS Manufacturing routings and status flows use the same view. In Tools only an instance's own status flows change; a shipped one is viewed and copied (`StatusFlow.managedBy` names the component that keeps a flow, empty for an own one). | Decided with the user, 2026-12-25. Four models show the view is general; code relies on the shipped flows, and a data load writes them back. |
| H37 | A link made from an activity (`designs`, `analysed`, `tests`, `reviews`) carries a **pin**, a short hash of the activity's actors, condition and action. When the activity's text no longer matches, the item is "changed since", with the old text found in the story file's git history and the new beside it; Still fits renews the pin. The activity's state does not change. | Decided with the user, 2026-12-25. A commit id would be lost in a rebase or a squash, and names a file, not an activity. |
| H38 | Graphic Design (`graphic-design/<Name>.xml`) and the Deployment and Migration Plan (`deployment/<Name>.xml`) are file kinds with a screen each. End User Documentation is the Markdown of a component's `docs/`, linked from stories and outlines (`documents`) and tagged as code is. | Decided with the user, 2026-12-25. The documentation is there already; a second list of it would drift. |
| H39 | A scenario step shows the last result of the spec feature its tag is above, from local runs (kept in `runtime/tmp/spec-results/`) and agents' runs (kept with the hash of the tree they tested), with its date and whether the files have changed since. A result never changes a state. | Decided with the user, 2026-12-25. |
| H40 | The server packages carry each component's `hemp/` by default (the small fallback runtime inside the default binary does not). Amends H19 and §9: an application may read the loaded components' stories in production, and Insights makes a flow map from one. | Decided with the user, 2026-12-25. The sets are documentation of what is built, of use beyond Dev AIDE. |
| H41 | Every ordered HEMP list is reordered by drag, through the framework's `view-tree`, beside the arrows. | Decided with the user, 2026-12-25. The tree view already drags, moves by key and keeps the edits in the row, so no `.qvue` is needed. |

---

## 1. HEMP in one page

**The process.** The book states it as a process story (chapter 2, p. 19 to 24). Its six high-level activities, as
written:

1. "Business Analyst and Expert User gather and document requirements."
2. "Business Analyst documents overlaps and gaps with an existing system."
3. "UI Designer designs screens and reports."
4. "System Architect models data and defines system interfaces."
5. "Software Developer implements user and system interface designs."
6. "System Architect, UI Designer, Business Analyst, and Expert User review implementation."

**The artifacts.** The diagram groups them and draws which feeds which:

| Group | Artifacts | Fed by |
| --- | --- | --- |
| Requirements | Business Case, Requirement Statement, Experience Story, Process Story, Actor Definition | Business Case, Requirement Statement and Experience Story feed the Process Story; the story feeds the Actor Definition |
| between | Gap Description, Overlap Description | Process Story |
| Design, user interface | Screen Outline, Functional Wireframe, Screen Flow Diagram, Graphic Design | Process Story with the Gap Description feeds the Screen Outline; the outline feeds the other three |
| Design, technical | Data Statement, Data Model, Data Mapping, Initial Data, Process Outline, System Interface | Process Story with the Gap Description feeds the Data Statement, Process Outline and System Interface; statements feed the model and the initial data; outlines, interfaces and the model feed the mapping |
| Implementation | Screen, Service & API | The user interface designs feed the Screen; System Interface and Data Mapping feed Service & API |
| Test Definition | High Level Test Scenario, Low Level (Task) Test Scenario | Process Story feeds the high level; it, Data Mapping and Initial Data feed the low level |
| Business Implementation | End User Documentation, Deployment and Migration Plan | no arrows |

The diagram does not draw the activity or the Idea to Incorporate: an activity is a sentence of a story, and an idea
is kept with the Requirement Statements. The primary roles colour the cards: Business Analyst, UI Designer, System
Architect, Software Developer. The Expert User and the QA Technician have no colour on the diagram.

**What a tool must hold to.**

- A requirement is who, what and when; a design is how and where (p. 7). "A business activity is an actor performing
  an action."
- Each sentence of a story is one activity, an active verb phrase with its actor. The system being built is never an
  actor ("Company automatically ..."). The verbs are "record" and "review", not "submit", "enter" or "display"
  (p. 27 to 30, 39). There is no "why" in a story; that is the Business Case.
- A story is a hierarchy: a summary story of high-level activities, each the title of a detailed story (p. 19, 38).
  Conditions and alternate flows stay next to the primary flow; time-triggered activities go in a time flow (p. 39).
- Links, both ways: story and business case; activity and its overlap or gap; outline element and activity; data
  statement and data model; a screen's, interface's or process's fields and the data model (p. 36, 44 to 49, 63).
- Whoever made an artifact reviews the result against it (p. 21 to 24). A change goes back to the earliest artifact
  it affects and forward again; developers do not change designs alone (p. 56, 68).
- The tool the book asks for (chapter 8): a hierarchy of documents, links to sections, history with who and a diff
  between revisions, comments, and one code repository. A component in git with Dev AIDE over it is that.

---

## 2. Where we start

### 2.1 Dev AIDE

- Its menu is by artifact type and the developer's loop: Home, Workspace, Repositories, Artifacts, Entities,
  Services, Screens, ECA Rules, Data, Tasks, Settings (the `subscreens` of `DA/screen/DevAide.xml`), with palette and
  page actions that name those paths (its `shell-providers` block). Nothing is arranged by lifecycle. It has no
  story, actor, requirement or design concept. HEMP is named only in plans (`plans/README.md`,
  `plans/Future-Plans.md`, Comms-Whiteboard) and in the whiteboard's client spec, which already tests a `hemp:` link
  (`runtime/components/base/webroot/test/client/WebrootWhiteboard.spec.js`, `hemp:story/1`).
- Its eight entities (`DA/entity/DevAideEntities.xml`) hold roots, settings, servers, credentials, task sources, the
  data load baseline and the audit. It depends on the framework only; Mantle is used only by a `mantle` task source.
- Every service is Rust and checks the tier first (`tier::require`, `DA/src/tier.rs`; the tiers are View, Extend and
  Full). Files are written through one save pipeline (`save_file`, `save_text` and `save_text_with` in
  `DA/src/workspace.rs`) that confines the path to a root (`Context::resolve`), applies the upstream lock
  (`Context::may_write`; editing upstream is a preference of a Full-tier user, `Context::upstream_edits`), audits,
  reloads and reports problems (`after_write`). Structural edits go through the lossless XML layer
  (`crates/moqui-lib/src/xml_edit/`), which the guided editors use (`DA/service/org/moqui/devaide/GuidedOps.js`).
- The artifact index is in the framework: the extractor in `crates/moqui-devkit/src/index/` (`extract.rs`; a file's
  kind is `ArtifactKind`, decided by `kind_of` in `crates/moqui-devkit/src/reload.rs` from its top directory, and
  `file_kind` says which kinds the index reads) and the tables `DevArtifactFile`, `DevArtifact` and `DevArtifactRef`
  (`fw/entity/DevToolsEntities.xml`). An artifact's id is `<kind>:<name>`, a part of a file by `#`, `@` or `.`
  (`form:<screen location>#<name>`, `field:<entity>.<field>`); a reference has a type, a line and whether it
  resolved. `moqui refs` builds the same index from the files with no server. The Browser groups an artifact's
  references by direction and the other side's kind (`DA/src/browser.rs`).
- What the index does not do today, which §3.5 changes: it reads no `hemp/` file (`kind_of` gives `Other`, which the
  reload report drops, so a save would not reach it); it reads no Rust, `.qvue` or webroot JavaScript, and a
  `type="rust"` service has no reference to its function; a spec is one `script:` artifact with no features; an
  incoming list holds only resolved references and only an artifact's direct children; unresolved references are
  reported only for extensions (`check::extension_problems`); neither `moqui refs` nor the `artifact` tool filters by
  reference type.
- For a diagram: `m-pan-zoom` (`panZoomLayer` in `runtime/components/base/webroot/screen/webroot/js/WebrootCode.js`)
  with a slot for an SVG layer, and the card layout the Browser and the entity member diagram share
  (`pure.browserLayout` and `pure.connectorPath` in `DA/screen/devstatic/DevAide.js`). Mermaid is vendored and drawn
  by `markdown-view`.
- The drawing tool is the whiteboard, built with [Comms-Whiteboard](Comms-Whiteboard.md): `m-whiteboard` on
  Excalidraw (`runtime/components/base/webroot/screen/webroot/js/WebrootWhiteboard.js`) with file mode (`scene`,
  `save-url`, `files-url`), skeletons that the browser turns into shapes, element links with `link-schemes` (a link
  of a declared scheme is shown as a chip and handed to the screen), the wireframe and flowchart libraries, and
  Mermaid frames. Its users are basic-comms' board screen (`BasicComms/Boards/Board.qvue`) and the call stage. Dev
  AIDE has nothing for boards yet: no `excalidraw` file kind in the index, and nothing opens a `hemp:` link.
- A new site component is made from `DA/template/site/`. The agent's skills and recipes are in `DA/skill/`.
- The regression budget is 30 seconds of server specs and 2 of client specs (`DA/test/budget`).

### 2.2 Coarchy

Read at `1f0d3b7`; its files are cited by name, and its services are in `coarchy/service/coarchy/CoarchyServices.xml`.

- Fifteen entities of its own (`coarchy/entity/CoarchyEntities.xml`). The ones this plan adapts: `ProcessStory`,
  `ProcessStoryActivity` (order, the substory of a step, and from and thru dates), `Activity` (condition, action,
  `implementationId`), `Actor` with `ActivityActor`, and `ValueStatement` with `ValueStatementActivity`; each has an
  `organizationId`, which a tenant entity filter reads. A clipboard of four entities holds a user's copied
  activities. The rest are tags on value statements, users assigned to actors and an organization's activation.
  Checklists are Mantle work efforts; the vision is three `PartyContent` rows.
- Six more for product evaluations (`coarchy/entity/ProductEntities.xml`): an organization evaluates a product
  against its stories, and a response for each activity is Full Gap, Partial Overlap or Full Overlap with a rating
  and comments (`ProductEvaluationResponse`). That is HEMP's gap and overlap analysis, and the precedent for §7.1.
- Twenty-four authoring screens under `coarchy/screen/coarchy/cointernal/` (§5 lists them), and ten more for product
  evaluations. A sentence is rendered as condition in italics, actors in bold, then the action
  (`coarchy/template/ActivityStyled.html.ftl`); an empty action is the paragraph break.
- Three story editors. "Edit" is `Process/EditProcessStoryV3.xml` with `coarchy/template/EditProcessStory.qvue`,
  which the list and the views open: rows edited in place, an add row at the bottom, drag to reorder, rows selected
  to cut, copy and delete, a clipboard with its history, Copy to and Move to another story or organization, and
  deleted activities listed and restored. "Full Edit" is `Process/EditProcessStory.xml`, form-lists with the filters
  on actor and text, arrows to reorder and the implementation status; `Process/ProcessStory.xml` is an older copy of
  it, out of the menu, sharing its transitions.
- Defects an adaptation must not carry:
  - The renumbering queries of the arrow moves (`activityMoveUp`, `activityMoveDown`), of `insert#Activity` and of
    the paragraph breaks (`new#Paragraph`, `insertParagraphBreak`, the new editor's `newParagraph`) do not filter by
    story, so they renumber the organization's other stories. `create#ActivityPublic`, `move#Activities`,
    `paste#Activities` and the new editor's drag do filter.
  - Deleting an activity ends its row in the story and its value links by date and keeps the activity; restoring it
    brings back the row and not the value links.
  - A story that has substories cannot be picked as another story's substory, which is its only guard against a
    loop. Depth is otherwise unlimited (the services and templates recurse).
  - Two of the three editors duplicate each other.
- The rest is a hosted business: tenancy, invitations, credits, Stripe, a public site (H12).
- It includes parts of the book: `coarchy/screen/coarchy-com/c/HempExcerpts.html`, about 8,400 words, an introduction
  and excerpts that begin with "Requirements versus designs", as one public page linked from its home page.

### 2.3 What exists elsewhere

mr-boss Insights has flow maps that cite Coarchy's stories
(`runtime/components/addon/mr-boss/plan/design-insights.md`, FlowMap and ProcessStory): lanes and steps that open
worklists in a running business. They document operations for the people doing them and stay as they are; Dev AIDE
cannot depend on mr-boss, and its stories are requirements for building. A flow map may later be made from a story,
once, as a copy (H19).

### 2.4 Found in planning the implementation (2026-12-05)

The schema is `fw/xsd/mr-hemp.xsd` and the link registry `crates/moqui-devkit/src/hemp/registry.rs`, with the reference
form of §3.1 in `crates/moqui-devkit/src/hemp/mod.rs`; later code reads those, not this document's tables. Reading the
tree for the implementation also found:

- **Tags need edits the XML layer lacks.** `Op::Insert` refuses a position before the root, a `Locator` names only
  elements, `comments.rs` only reads, and `Remove` and `Move` leave an element's leading comment behind. P0 adds a
  comment before the root, setting or replacing an element's `hemp:` tag, and Remove and Move that carry an element's
  leading comments.
- **A reference query is answered in more places than three**: `MemoryIndex::refs` and its `RefTable`, the rows
  (`index::refs`, `refs_of_ids`), another project's `ProjectIndex` (a memory index), the autodoc's `DocIndex`
  (`MemorySource`, `DbSource`), the `artifact` tool's `Source` (`DA/src/agent/artifact.rs`), and `moqui refs --server`.
  The type filter and the trace are written once against a `DocIndex`-like trait, and the tool and the CLI call it.
- **Lookups are fuzzy**: `named` falls back to the best match of `find`. The trace and `--hemp` look up exactly and
  offer candidates only.
- The `artifact` tool's `refs` takes 200 with a count and no `truncated`, which it gains.
- **The language server renames only fields, services, form fields and parameters** (`rename_target` in
  `crates/moqui-host/src/lsp_rename.rs`). H32's rewrite is for those: the `hemp-maps` links and a service's links, with
  `safety_scan` accepting the HEMP files and boards it rewrote; their tags need no edit (a tag names a HEMP item and
  stays with its element). Screens and entities have no rename there;
  HEMP's own Rename and Move (P2) cover HEMP files.
- `moqui check` collects only `.xml` files: `--hemp` also collects boards and the tagged `.rs`, `.qvue`, `.fancy` and
  `.js` files.
- `kind_of` makes a `.js` file anywhere a script, so `hemp/` is matched first. `hemp/supporting/` and the image
  directories stay unread.
- The rows' `apply` lets the later of two definitions of one id win. A HEMP duplicate is refused by the extractor
  before any row is written.
- Summaries are not cut today (only `description()`, at 160 characters); an activity's is cut to 255.
- The HEMP root names (`actors`, `requirements`, `analysis`) are generic, so the schema check applies the HEMP roots
  only to files under `hemp/`.
- §4's list of what names the old paths also needs `webroot/test/acceptance/client/ThemeLayout.spec.js`,
  `crates/moqui-tui/src/components/artifact_browser_tests.rs`, `DA/screen/DevAide/{Entities,Services}/EditTui.xml`,
  `Screens/DesignTui.xml`, `DevAideBrowser.js`, `test/client/pages/DevAide.page.js`, the recipes `add-picklist`,
  `add-status-flow`, `list-and-detail` and `spec-from-try`, and `test/agent/dev.agent.js`.
- The one-operation-per-submit services follow `edit_file` in `DA/src/screens.rs` (read, apply through the XML layer,
  `save_text`), not the guided editors, which stage edits in buffers (`DA/src/buffers.rs`) until Save.
- The book's figures as boards are made in P4 with the Boards screen, so that they are drawn and exported with the
  tool; until then the chapters show SVGs converted from the original OmniGraffle sheets ("New Artifact Flow" and
  "Group Milestone Wireframe" in `diagrams/HempArtifactAndExampleDiagrams.graffle`). (Amended 2026-12-05: so it was
  built; §11's P0 row, which names the figures as boards, is P4's for them.)

---

## 3. The files

A component's HEMP set is its `hemp/` directory. One schema, `mr-hemp.xsd`, in the framework's XSDs
(`fw/xsd/`, with a `<system>` entry in `framework-catalog.xml` and an entry for each root element in `ROOTS`,
`crates/moqui-devkit/src/schema.rs`), covers its XML files (H15). Boards are Excalidraw JSON; images and
`supporting/` are any file.

| Path | Artifact | Holds | Links written here (§3.3) |
| --- | --- | --- | --- |
| `business-case.xml` | Business Case | Narrative sections (Coarchy's Origin Story, Mission and Vision); general objectives with detailed objectives, each with a priority | objective to activities |
| `actors.xml` | Actor Definition | Name, nature (person, system, organization), description | |
| `requirements.xml` | Requirement Statement, Idea to Incorporate | Statements; ideas, open or incorporated | statement to the activities that meet it; idea to the activities that incorporate it |
| `story/<Name>.xml` | Process Story | Activities (id, actors, optional condition, action, optional phase), breaks, alternate flows, supporting documents. One story of the kind `time-flow` groups its activities under periods (H17) | activity to actors; high-level activity to its detailed story |
| `experience/<Actor>.xml` | Experience Story | Prose in paragraphs | paragraph to activities |
| `analysis/<Story>.xml` | Overlap Description, Gap Description | For an activity or a run of them: overlap, partial overlap, gap or no system interaction, and the instructions or the gap | to activities; an overlap to the upstream screens and services |
| `outline/<Screen>.xml` | Screen Outline, Functional Wireframe, Data Mapping | Sections, elements, what each shows, the interaction and the response; the prototype screen (the Functional Wireframe), and any attached image (H20) | element to activities; a response to its target outline; field to entity field; outline to the prototype and then the Screen it became; optionally an element to its form or transition |
| `outline/<Screen>.excalidraw` | layout sketch (optional) | A board for working out and showing a layout (H25), `<Screen>-2.excalidraw` for a second state; images in `outline/<Screen>/`. It is reached through its outline; nothing links to it | shape to outline element |
| `data-statement/<Concept>.xml` | Data Statement | Statements of one data concept | to activities; to the entity, field, relationship or data file made for it |
| `process/<Name>.xml` | Process Outline | Trigger and steps | to activities; to the service or ECA rule it became |
| `interface/<Name>.xml` | System Interface | Format, transport, fields and their mapping | to activities; field to entity field; to the service or REST path it became |
| `scenario/<Story>.xml` | High Level Test Scenario | Steps in the story's order | step to activities; to the spec it became |
| `review/<Story>.xml` | Implementation Review | Per activity: functionally supported, not supported or not applicable, and accepted, by whom and when; the commit the review started from | item to its activity |
| `board/<Name>.excalidraw` | Board | An interview or design session's board, a story or the screen flow opened as a board (H26); images in `board/<Name>/` | element to any HEMP item or implementation artifact |
| `supporting/` | supporting documents | Forms, example reports, field lists, named by path from a story (`<supporting file="supporting/PackSlip.pdf"/>`); checked to exist, not artifacts | |

A story file:

```xml
<process-story title="Fulfil Order" xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-hemp.xsd">
    <activity id="a2xp" actors="Customer"><action>places an order</action></activity>
    <activity id="a5hd" actors="Company"><action>automatically reserves inventory for the order</action></activity>
    <activity id="a7k2" actors="Packer" detail="story/PackShipment">
        <condition>When all items of the order are picked</condition>
        <action>packs the shipment</action>
    </activity>
    <alternate after="a7k2">
        <activity id="a8wn" actors="Packer">
            <condition>If an item is damaged</condition><action>records the damaged quantity</action>
        </activity>
    </alternate>
    <break/>
    <activity id="a4tc" actors="Carrier" phase="later"><action>collects the shipment</action></activity>
    <activity id="a9m4" actors="Clerk" removed="true"><action>checks the address</action></activity>
</process-story>
```

- It reads "*When all items of the order are picked,* **Packer** packs the shipment.", as Coarchy renders it.
- The file is `story/FulfilOrder.xml`: the name is the story's identity and `title` is what is shown (§3.2).
- `detail` names the story of a high-level activity, in this component or another (`mantle-usl:story/PackShipment`).
  The story list is the tree those make, from the site component's summary story (H18).
- Upstream components' `hemp/` files are read as theirs are: shown, searchable and locked (D17). A site story may
  link to an upstream activity.

An outline, with its links, and the screen made from it, with its tag:

```xml
<screen-outline title="Pack" xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-hemp.xsd">
    <link type="implements" artifact="screen:component://my-site/screen/MySite/Pack.xml"/>
    <section id="s6vb" title="Shipment">
        <element id="e3m9" kind="form" label="Packed quantities">
            <link type="designs" ref="story/FulfilOrder#a7k2"/>
            <link type="implements" artifact="form:component://my-site/screen/MySite/Pack.xml#PackForm"/>
            <field id="f2rd" label="Quantity"><link type="maps" artifact="field:mantle.shipment.ShipmentItem.quantity"/></field>
        </element>
    </section>
</screen-outline>
```

```xml
<!-- hemp: my-site:outline/Pack -->
<screen xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-xml-screen.xsd">
    ...
    <!-- hemp: my-site:outline/Pack#e3m9 -->
    <form-single name="PackForm" transition="packShipment">
```

### 3.1 References (H27)

- **A HEMP item** is `<component>:<dir>/<Name>#<id>`: `my-site:story/FulfilOrder#a7k2`, `my-site:outline/Pack#e3m9`,
  `my-site:actors#Packer`, and a whole file without the id (`my-site:story/FulfilOrder`). `<dir>/<Name>` is the path
  under `hemp/` without `.xml`; the three single files have no directory.
- **Inside a `hemp/*.xml` file** the component may be left out for an item of the same component
  (`story/FulfilOrder#a7k2`). **Everywhere else** (a board, a tag, a commit trailer, a document) it is always
  written, so a board or a file copied to another component never resolves to that component's story of the same
  name.
- **Its index id** is the reference with its kind in front: `activity:my-site:story/FulfilOrder#a7k2`,
  `story:my-site:story/FulfilOrder`, `outline-element:my-site:outline/Pack#e3m9`. There is no second spelling by
  location; the file is the artifact row's path.
- **An implementation artifact** is named by its index id, whole and never abbreviated:
  `screen:component://my-site/screen/MySite/Pack.xml`, `form:component://my-site/screen/MySite/Pack.xml#PackForm`,
  `service:mysite.PackServices.pack#Shipment`, `field:mantle.order.OrderHeader.statusId`. So
  `grep -r OrderHeader runtime/components/*/*/hemp` finds every design that names the entity, with no tool.
- **On a board**: `hemp:<reference>` for a HEMP item and `artifact:<index id>` for an implementation artifact, the
  two schemes the Boards screen declares in `link-schemes` (H24).
- **What a link may name.**
  - A site's extension of an upstream screen: its `screen-extend:` artifact and that file's forms, never an `anchor:`
    of the base screen. The trace reaches it from the base screen through the extension's own `extend` reference.
  - An extended field: `field:<entity>.<field>` or the entity, never the `extend-entity:` artifact, which has no
    children in the index. (Amended 2026-12-05, in P4: a data statement that Add to data model maps to an upstream
    entity with no field names the site's `extend-entity:`, the registry's one target in a file the user can write,
    which carries the tag; the upstream entity's own file is never tagged. With a field it names the field.)
  - An ECA rule only when it has an `id`: an unnamed rule's key is its target and an ordinal, and removing the rule
    before it moves the link to its neighbour.
  - Never a `job:`, `document:`, `email:` or `dbform:`: they are rows, in the database index only, so the server
    would resolve the link and `moqui check` call it broken. Name the service or the data file.
  - A form or a transition, not a form field: a field's id is a grandchild with the form in it, the most fragile
    there is, and Data Mapping already ties an outline's field to its entity field.

### 3.2 Ids and names (H28)

Every item that a link can name has an id:

| Kind | In | Id |
| --- | --- | --- |
| `story`, `outline`, `data-concept`, `process-outline`, `interface`, `scenario`, `review`, `experience`, `analysis`, `board` | a file of its directory | the file's name |
| `business-case`, `requirements` | the single file | none: there is one |
| `actor` | `actors.xml` | its name without spaces (`BusinessAnalyst`), as a story's file name is its title's |
| `activity` | a story | `a` and four characters |
| `objective` | `business-case.xml` | `o` |
| `requirement`, `idea` | `requirements.xml` | `r`, `i` |
| `paragraph` | an experience story | `p` |
| `overlap`, `gap` | an analysis | `n` |
| `outline-section`, `outline-element`, `outline-field` | an outline | `s`, `e`, `f` |
| `data-statement` | a data concept | `d` |
| `process-step` | a process outline | `t` |
| `interface-field` | an interface | `f` |
| `scenario-step` | a scenario | `c` |
| `review-item` | a review | `v` |

- **Random, not counted.** The four characters are random lowercase letters and digits, unique in the file, made by
  the operation that adds the item. There is no counter in the file: two branches that each add an activity get
  different ids and merge.
- **A duplicate id is an error**, in the extractor and in the check, never "the first one wins" (which is what the
  index does with two rows of one id).
- **A deleted item leaves a tombstone**: the item marked `removed="true"`, its content kept
  (`<activity id="a9m4" actors="Clerk" removed="true"><action>checks the address</action></activity>`), so Restore in
  the story editor is undoing it, dropping the mark (H34). The index keeps it as an artifact marked removed and reads
  none of its content (no actor, detail or link of it is a reference, and the checks pass it by); a review, a board
  and an old commit's trailer then resolve to "removed". A Restore meets the save's checks as any edit does (a loop of
  detailed stories is refused, an actor since undefined is reported). (Amended 2026-12-05, in P2: the tombstone first
  dropped the content.)
- **A file's name is its identity**; `title` is what is shown and may change freely. A file named for another
  artifact (`analysis/<Story>`, `scenario/<Story>`, `review/<Story>`, `experience/<Actor>`) also names it in an
  attribute, and is renamed with it.
- **Rename and Move are operations.** Renaming a file or an actor, moving an activity to another story (Move to, or
  splitting a run of activities into a detailed story) rewrites every link and tag the index knows, in one change
  set. A moved item keeps its id when the target file has no such id, and records where it was
  (`was="story/Old#a7k2"`, a list after a second move); a copy never does.
- **An alias** (`was`) is read only when no item has the id itself. A link that resolves through one is a warning
  that names the new reference. It is what an upstream rename leaves a site whose links the upstream could not
  rewrite, and what keeps an old trailer true.
- Copy gives the copies new ids and no links; Cut and Move keep the id and its links.

### 3.3 The link registry (H29)

A link is written under the item it is from: `actors` and `detail` are attributes of an activity; every other link is
a `<link type="..."/>` element with `ref` (a HEMP item), `artifact` (an index id) or `file` (a file of the component
that the index does not otherwise read). Its reference type in the index is `hemp-` and the type. No HEMP element
has a `location` attribute, which the index reads as an untyped reference in any XML file.

**Flow** is which way the link points along the process: toward requirements (from a later artifact back to what it
came from) or toward implementation. The trace follows one flow (§3.5). **Tag** says whether a tag in the target
mirrors the link (§3.4). **State** is what the link counts for (§3.6).

| Reference type | From | To | Written in | Flow | Tag | State |
| --- | --- | --- | --- | --- | --- | --- |
| `hemp-actor` | activity | actor | story | none: an actor is a hub | | |
| `hemp-detail` | high-level activity | story, any component | story | detail | | the least of the detail's |
| `hemp-objective` | objective | activity | business case | requirements | | |
| `hemp-requires` | requirement statement | activity | requirements | requirements | | |
| `hemp-incorporates` | idea | activity | requirements | requirements | | |
| `hemp-experience` | paragraph | activity | experience story | requirements | | |
| `hemp-analysed` | overlap or gap | activity | analysis | requirements | | analysed |
| `hemp-existing` | overlap | an upstream screen or service | analysis | implementation | no | overlap |
| `hemp-designs` | outline element, process outline, interface, data statement | activity | the design's file | requirements | | designed, but not by a data statement alone |
| `hemp-target` | an outline element's response | outline | outline | none: the Screen Flow | | |
| `hemp-maps` | outline field, interface field | entity field | outline, interface | implementation | no | |
| `hemp-prototype` | outline | the screen while it is the Functional Wireframe | outline | implementation | yes | the wireframe's coverage |
| `hemp-implements` | outline | screen or `screen-extend` | outline | implementation | yes | implemented |
| `hemp-implements` | process outline | service or ECA rule | process outline | implementation | yes | implemented |
| `hemp-implements` | interface | service or REST path | interface | implementation | yes | implemented |
| `hemp-implements` | data statement | entity, field, relationship or data file | data concept | implementation | yes | the statement's coverage |
| `hemp-implements`, optional | outline element | form or transition | outline | implementation | yes | never |
| `hemp-code`, optional | any design item | a Rust, `.qvue`, JavaScript or template (`.fancy`, an XML include) file of the component | the design's file | implementation | yes | never |
| `hemp-spec` | scenario | spec file | scenario | implementation | yes | |
| `hemp-tests` | scenario step | activity | scenario | requirements | | |
| `hemp-reviews` | review item | activity | review | requirements | | supported, accepted |
| `hemp-drawn` | board element | HEMP item or artifact | board | none | | |
| `hemp-tag` | the artifact or file a tag is in | the design item the tag names | the implementation file | requirements | it is the tag | |

- A design link names something that exists. A design written before its code has no implementation link yet, which
  the Overview counts as not implemented; it is not a broken link.
- Create screen writes `hemp-prototype`; finishing the screen changes its type to `hemp-implements`. An activity is
  not implemented while its screen is a prototype.
- The optional links are for finding, never for counting: an outline that names only its screen is as complete as
  one that names a form for each element.

### 3.4 Tags in code (H30)

- **Form.** A comment that is nothing but `hemp:` and one or more references, each with its component.
  - XML (a screen, form, transition, service, ECA rule, entity, field, data file): `<!-- hemp: my-site:outline/Pack -->`
    directly before the element. The lossless layer already reads a comment before an element as that element's
    (`crates/moqui-lib/src/xml_edit/comments.rs`).
  - Rust, JavaScript: `// hemp: my-site:process/ReserveInventory` on a line of its own, above the function.
  - `.qvue`: the HTML comment in its template or the line comment in its script.
  - A template (added 2026-12-22): `<#-- hemp: my-site:outline/Papers -->` in a `.fancy`, `<!-- hemp: ... -->` before the
    root of an XML include, each on a line of its own.
  - A spec: the line comment above a `feature(`, naming the scenario step it covers
    (`// hemp: my-site:scenario/FulfilOrder#c5jx`). (Amended 2026-12-05, in P5: no step links the spec, so the
    scenario's `spec` link covers its steps' tags; the registry declares it on the `spec` row, `covers_items`, the only
    link that does.)
- **Where one is required.** On the target of every link whose Tag column says yes, when the target's file is in a
  component the user can write. Never in a locked upstream file: an overlap's screen and a mapped upstream field are
  usage, and their link is in the HEMP file only.
- **The index reads tags.** In a file it already reads, a tag is a `hemp-tag` reference from the tagged element's
  artifact. In a file it does not (Rust in a component's `src/`, `.qvue`, client JavaScript, templates other than widget templates) a line scan finds the
  tags, and a file with one becomes a `file:` artifact with those references, by line. Because the index has them,
  Rename and Move rewrite tags as they rewrite links.
- **Rust outside a component** (`crates/`) is in no component, so a `code` link names it by its crate:
  `<link type="code" file="crate://moqui-host/src/smtp.rs"/>`, a `.rs` file under the crate's `src/`. In the framework's
  checkout the index reads the crates' tagged files as `file:crate://...` artifacts, so the check, the trace, `moqui
  refs` and the Artifact Browser treat them as a component's Rust, and a tag there with no link back is told too. A
  package has no crates: there the link is not verifiable, not broken. The tests beside the code are not read.
  (Amended 2026-12-22: these tags had no link on the HEMP side.)
- **A script the index reads as an artifact** (JavaScript in `service/`) is linked with `code` by its path in the
  component too (`file="service/demo/PublicText.js"`), and carries the tag. (Amended 2026-12-22.)
- **Both sides in one change set.** Create screen, Add to data model, Save as spec, and Link to in the entity,
  service and screen editors write the link and the tag together; so does an agent's change set (D11).

### 3.5 Finding one from the other (H31, H32)

All of this works on files with no server: `moqui refs` builds its own index from every loaded component's files,
`hemp/` included, in about half a second.

**From code to its requirements.** `moqui refs <artifact, file or location> --hemp`:

1. the artifact and everything under it (a screen's forms and their fields; the trace walks descendants itself,
   since the index's own incoming query stops at direct children);
2. their tags and the built-for links that name them, which give the design items (outline, element, statement,
   process outline, interface, scenario);
3. those items' activities (`hemp-designs`, `hemp-tests`);
4. each activity's story, the high-level activities above it (`hemp-detail`, backwards), and what points at it from
   the requirements (objectives, requirement statements, ideas, experience paragraphs), with its state.

From a base screen it also starts from the site's extensions of it.

**From a requirement or design to its code.** The same command on a HEMP reference walks the other flow: an
objective's activities, a story's detailed stories, an activity's analysis and designs, their prototypes and
implementations, the tagged files by `file:line`, the scenarios and their specs, and the reviews. The commits that
name an activity are listed with it, not walked.

**Rules of the walk.**

- One flow only, and never through an actor, a board or a sibling: followed both ways, the links reach the whole set
  from any item.
- Ids are exact. A name that is not an id is looked up once, to offer candidates; the trace of a stale id is "no
  such artifact", never the trace of the nearest match.
- The reference type is part of the query, so a much-used entity's HEMP links are not cut off by a row limit, and
  the answer says its counts and whether it was truncated.
- A link whose target is not loaded is "not verifiable", not broken.
- Every walker keeps a visited set: a loop of `detail` links can arrive by a merge or a pull as well as by a save.

**Where it is asked.**

- `moqui refs <name> --hemp`, and `moqui refs <name> --type <reference type or prefix>` for one step.
- The agent `artifact` tool: a `refType` argument and a `trace` action, over MCP as its other actions are.
- The Browser's Trace (H9, P6), grouped by flow.
- "Designed by" on the entity, service and screen editors: the design items that name the artifact, with Trace.
- By hand: the tag in the file, and `grep` for the artifact's name under `hemp/`.

The trace and the type filter are written once, over the three places the index answers a reference query (the
memory index, the rows, and another project's index), as the autodoc's `DocIndex` is.

**The check.** `moqui check --hemp`, in Problems on a save, and in the pre-commit checks:

| Rule | Is |
| --- | --- |
| `hemp.broken` | a link or a tag to nothing; with "moved to ...?" when the same change added an artifact of the kind and short name |
| `hemp.untagged` | a built-for link whose target, in a writable component, has no tag naming the item |
| `hemp.unlinked` | a tag naming an item that has no link to the tagged artifact (for a file the index reads); amended 2026-12-05, in P5: a scenario step's tag is linked by its scenario's `spec` link (`covers_items` on that registry row), and no other link covers an item |
| `hemp.duplicate-id` | two items of one id in a file: an error |
| `hemp.loop` | a loop of detailed stories: an error, and the save that would make one is refused |
| `hemp.alias` | a link or tag that resolves through `was`, naming the new reference |
| `hemp.unverifiable` | a link into a component that is not loaded |

The others are warnings, with the story checks of §8.

**A change that breaks a link says so (H32).**

- A save: when it removes or renames an artifact that HEMP links name, its problems list those links. The index
  already works out what a save removed and added (`apply` in `crates/moqui-devkit/src/index/mod.rs`); today it
  unresolves the references silently.
- A pull: its answer lists them beside the extensions it affected.
- The language server's rename rewrites the HEMP links that name the renamed artifact. Without this it would refuse:
  it expects an attribute's value to be the old short name, and its scan of every text file would find the name in a
  `hemp/` file or a board. A tag needs no edit: it names a HEMP item, not the artifact it is on, and stays with its
  element, so the index reads it from the renamed artifact.

**Commits (H21).**

- The trailer is `Activity: <reference>`, one a line, several allowed; Dev AIDE's `with_trailers` (`DA/src/git.rs`)
  writes them with the task's line, each once, and a closing keyword (`Fixes #12`) in a paragraph of its own (§12).
- It is read from the message's body by matching the whole line, in every root: not with git's trailer parsing,
  which gives nothing when a `Fixes #12` line (no colon) is in the same paragraph (tested in P5, §12), and not
  with `--grep`, where `#a7k` matches `#a7k2`.
- Publish offers activities from what changed: for each changed hunk the nearest artifact by line, and from it the
  trace toward requirements; the tags of changed files the index does not read; and a changed HEMP file's own
  activities. It says "no activity for N files" for the rest, with a picker.
- A squash or a rebase on a forge can drop or indent the lines. Commits are a list on a story row and nothing
  depends on them.

**What the index learns (P0, H15).**

- File kinds for a HEMP XML file and a board (`ArtifactKind`, `kind_of`, `file_kind`), with `hemp/supporting/` and
  the image directories left unread, and both kinds kept in the reload report so that a save updates the index.
- The extractor for each root element, and for a board's JSON (its elements' links, skipping the deleted elements
  Excalidraw keeps in the file).
- One new kind of reference target, an artifact by its exact id, used by every HEMP link: resolved by the id, then
  by an alias. The existing kinds resolve loosely (a screen by another component's screen of the same path, an
  entity by the first of a short name), which is wrong for a design link.
- A waiting link resolves when its target appears, without a rebuild (`names_of` in `index/resolve.rs` gives an
  added artifact's id and aliases).
- Tags, in the files the index reads and by the line scan in those it does not.
- An activity's sentence is cut to the summary column's 255 characters.
- `EXTRACT_VERSION` is raised, so every file is read again once.
- The Search screen's kind list and `DevArtifactFile.fileKind`'s description gain the new kinds.
- HEMP's own services read a component's `hemp/` directly for their lists, counts and the loop check (a worktree
  root is never indexed) and use the index for the join to implementation.

### 3.6 Derived state (H10)

| State | Is |
| --- | --- |
| not analysed | no analysis names the activity |
| overlap, partial overlap, gap, no system interaction | what its analysis says; "overlap, broken" when a screen or service the overlap names is gone |
| designed | a gap or partial overlap that an outline element, a process outline or an interface designs. A data statement alone does not design an activity |
| implemented | designed, and each outline, process outline or interface that designs it has a resolved `hemp-implements`. A prototype is not an implementation |
| functionally supported, not supported, not applicable | the Business Analyst's mark in the review file |
| accepted | the Expert User's mark there |
| of a high-level activity | the least advanced of its detailed story's activities; unknown when that component is not loaded |

A component built from scratch has no analysis, and every activity counts as a gap (§7.1). The optional links, the
tags and the commits never change a state.

Amended 2026-12-05, in P3 (`States` in `DA/src/hemp/state.rs`, the one rule `get#HempStory`, `get#HempAnalysis` and the
Overview read): "least advanced" is the order unknown, not analysed, overlap broken, not supported, gap, partial
overlap, designed, implemented, overlap, no system interaction, not applicable, functionally supported, accepted (an
overlap and an activity with no system interaction need nothing built, so they stand with an implemented one). Of
several analysis items naming one activity, the partial overlap, then the gap, then the overlap, then no system
interaction (the Overview's rule, moved there). "Broken" is an overlap, full or partial, of the kind taken, that names a
screen or service the index does not have; while the index is not built nothing is verified. The newest review item of
an activity decides over the analysis: not supported, else accepted when the Expert User accepted (`accepted` an
xs:boolean, "true" or "1"), else functionally supported or not applicable. "Newest" is by file order: there is one
review file per story (`review/<Story>.xml`), its rounds and items in the order written, so the later item of an
activity is its newer mark. A high-level activity whose detailed story is in a component not loaded, or is not there,
is unknown; one whose detailed story has no live activity keeps its own state. The walk's visited set is the path of
detailed stories from the activity asked about, so a story two activities detail is the same story to both, and the
activity that closes a loop keeps its own state; a story's state that no loop cut is kept, so each story is walked
once. The state reads every loaded set, so an item of any component
may name an activity; the Overview's overlap and gap cards count each activity's own analysis by the same rule, and its
list adds the counts by state.

Amended 2026-12-05, in P5: "newest" is not file order across files. A round of a high-level story's review has an item
for each activity of its detailed stories, so one activity can have items in two review files, and the files are read
by name. The newest item of an activity is the one of the round with the greatest `started` (ISO-8601, compared as
text), and of two rounds that started together the later in file order.

---

## 4. The menu by process

| Menu | Screen (`/qapps/dev/...`) | From | Modes |
| --- | --- | --- | --- |
| **Overview** (default) | `Overview` | new (§6); Home's restart banner and Publish in its header (H16) | `.qvue`, list twin |
| **Requirements** | `Requirements/BusinessCase` | Coarchy Vision, ValueStatements, ViewValueStatements | XML |
| | `Requirements/Stories` (Find, Edit, View) | Coarchy FindProcessStory, EditProcessStoryV3 and EditProcessStory, ViewProcessStory, ViewProcessStoryOutline | XML |
| | `Requirements/Actors` | Coarchy Actor, ViewActors | XML |
| | `Requirements/Statements` | new: Requirement Statements and Ideas to Incorporate | XML |
| | `Requirements/Experience` | new: Experience Stories | XML |
| **Existing System** | `ExistingSystem` | Coarchy's product evaluation as precedent: overlaps and gaps (§7.1) | XML |
| **User Interface Design** | `UiDesign/Outlines` | new: Screen Outlines (§7.2) | XML |
| | `UiDesign/Flow` | new: Screen Flow Diagram, derived; Open as board (H26) | XML, Mermaid |
| **Technical Design** | `TechnicalDesign/DataStatements` | new (§7.3) | XML |
| | `TechnicalDesign/DataModel` | Dev AIDE Entities | as today |
| | `TechnicalDesign/DataMapping` | new: the outlines' and interfaces' mappings by entity | XML |
| | `TechnicalDesign/InitialData` | Dev AIDE Data | as today |
| | `TechnicalDesign/ProcessOutlines`, `SystemInterfaces` | new (§7.4) | XML |
| **Implementation** | `Implementation/Screens` | Dev AIDE Screens | as today |
| | `Implementation/Services` ("Service & API") | Dev AIDE Services | as today |
| | `Implementation/Rules` | Dev AIDE ECA Rules | as today |
| | `Implementation/Customizations` | Artifacts › Customizations, with Home's "Site extensions" box as its summary | as today |
| **Review** | `Review/Implementation` | new, with a mark from Coarchy's Checklist (§7.5) | XML |
| | `Review/TestScenarios` | new (§7.5): the scenarios, and the component's specs below them | XML |
| **Boards** | `Boards` | new: the component's boards (§7.6) | XML list; the board in `Boards/Board.qvue` (H7) |
| Workspace, Repositories, Artifacts, Tasks, Settings | unchanged paths, but for Artifacts › Customizations, which moved | Home's create-component dialogs move to Repositories and its reload log to the Workspace; Home is removed (H16) | as today |
| **Book** | `Book` | new: the HEMP book (§9) | XML, `markdown-view` |

- The existing screens' files moved with their paths (`DA/screen/DevAide/TechnicalDesign/DataModel.xml` and its
  directory were `Entities`, `Implementation/Screens.xml` was `Screens`, and so on); only their paths, menu titles and
  places in the tree changed. They could not stay where they were and be mounted with `subscreens-item`: the engine
  mounts every `.xml` in a screen's directory as a subscreen by its file name (`load_subscreens` in
  `crates/moqui-core/src/screen/definition.rs`), so a file left in `DA/screen/DevAide/` would have kept its old path
  and its menu entry. Nothing has been released, so no old path is kept. (Amended 2026-12-05, in P1.)
- What names the old paths and changes with them:
  - in Dev AIDE: the palette and page actions and the header comment of `DA/screen/DevAide.xml`, the specs under
    `DA/test/`, the skills and recipes in `DA/skill/`, the guided editors' links,
    `DA/src/{browser,entities,services,repos}.rs` and `DA/screen/devstatic/DevAide*.js`;
  - elsewhere in the code: Tools' "Edit in Dev AIDE" links
    (`runtime/components/base/tools/screen/Tools/Schema/Entity.xml`, `Tools/Service/ServiceDetail.xml`), the Assist
    canvas (`WebrootAssistCanvas.js`, `/qapps/dev/Screens/Design`), `webroot/test/client/WebrootVue.qvt.spec.js`
    (`/qapps/dev/Home`), `crates/moqui-tui/tests/artifact_browser.rs` and
    `crates/moqui-host/tests/gate3_browser.rs`;
  - in documents: `docs/tools/Dev-AIDE.md`, `docs/security/Attack-Surface-Dev.md`,
    `plans/ui-review-dev-aide-authoring.md` and `plans/ui-review-dev-aide-workspace.md` (their path inventories).
- Every HEMP screen has a component picker, the site component by default, and shows the file it edits with Text one
  click away (D18).
- The phase screens' own pages are short: what the phase is in the book's words, who does it, and its artifacts with
  counts. A user new to HEMP reads the process from the menu.
- The Low Level (Task) Test Scenario has no screen of its own: its card opens `Review/TestScenarios` at the specs.

---

## 5. Coarchy's screens in Dev AIDE

| Coarchy (`coarchy/screen/coarchy/cointernal/`) | Dev AIDE | What changes |
| --- | --- | --- |
| `Home.xml`: links and a feed | Overview | The map replaces the links; the feed is dropped (git has the history) |
| `Vision.xml` | Business Case, narrative | Three sections of one file |
| `ValueStatements.xml`, `ViewValueStatements.xml` | Business Case, objectives and the read view | General objectives with detailed ones under them, which is new; Priority kept as a value of its own (Coarchy's is the order); connected activities both ways; value type and tags dropped |
| `Actor.xml`, `ViewActors.xml` | Actors and the read view (the glossary, then each actor's activities) | Nature added; assigned users dropped; delete refused while an activity names the actor, as in Coarchy |
| `Process/FindProcessStory.xml` | Stories › Find | The tree of summary and detailed stories to any depth (Coarchy's shows three levels) |
| `Process/EditProcessStoryV3.xml` with `coarchy/template/EditProcessStory.qvue`; `Process/EditProcessStory.xml` and `Process/ProcessStory.xml` | Stories › Edit, one editor (H34) | Sentence rows edited in the row; add in the last row; Add below; Paragraph; Move up and down; select rows to Cut, Copy, Copy to, Move to and Delete; Restore of a deleted activity; filters on actor, text and state; each row shows its state (H10) and its commits (H21) |
| `Process/EditProcessStory/UpdateActivity.xml` | the row's own edit | No dialog |
| `Process/ViewProcessStory.xml`, `Process/ViewProcessStoryOutline.xml` | Stories › View, as prose and as a numbered outline | High-level activities in bold (Coarchy links them), detailed stories below with show and hide; print, which Coarchy has only for actors and values |
| `Process/EditProcessStory/InsertActivity.xml`, `PasteActivity.xml`, `CopyActivitiesTo.xml`, `MoveActivitiesTo.xml` | Activity clipboard | Per user, in memory as the edit buffers are (`DA/src/buffers.rs`), where Coarchy keeps five entries in the database; between stories and components; pasted copies get new ids and a moved activity keeps its id and links (§3.2); an actor the target lacks is added to its `actors.xml`, as Coarchy adds one |
| `Process/EditProcessStory/CreateOrSelectSubstory.xml` | Detailed story dialog | Any story may be picked; the loop check of H4 |
| `Process/EditProcessStory/ManageValues.xml` | Objectives of an activity | The same dialog; it writes `business-case.xml` |
| `Products/EditProductEval/*` (the evaluation's stories, statements and responses) | Existing System | §7.1: the product is the upstream components; the response for each activity; no vendor, invitation, rating or report |
| `Checklist.xml` | Review › Implementation | §7.5: one of its marks |
| `coarchy/screen/settings/` (organizations, billing), `coarchy/screen/coarchy-com/` (public site), `coarchy/screen/vendor/` (the vendor's side of an evaluation) | none | H12 |

- The services are Rust under `org.moqui.devaide` (`HempServices.xml`, `DA/src/hemp/`), with the tier check first:
  reading needs View; writing needs Extend for a site component, and for any other the Full tier with the user's
  upstream editing on.
- One operation per submit (H7): the service reads the file, applies the operation through the XML layer and saves
  through the pipeline, so the audit, the lock, the problems and the reload log are the ones every save has.
- Reordering is Move up and down in both modes. Coarchy's current editor drags, in a `.qvue`; here drag in the
  browser is a later `.qvue` only if the arrows prove slow, since the editor is first a form-list that the terminal
  shares (H7).

---

## 6. Overview and trace

**Browser Overview (amended after HEMP-B01).** Phases is the landing tab, with six phase panels that expand on a
phone. Relationships follows one artifact through the map below. Coverage shows one measure per phase and opens its
owning screen. All three retain the selected component and link to the full artifact diagram. The review includes
the three tabs and the reference views
([HEMP UI review](../ui-review-dev-aide-hemp.md#hemp-01--find-the-work-from-the-overview-and-the-book)).

**The map.** One page for one component, in the diagram's arrangement: Requirements top left, the gap and overlap
cards to its right, Design below right, Implementation below left, Business Implementation under it, Test Definition
at the bottom, and the role legend top right. Each card is an artifact type: its name, a count, one coverage line,
and its role's colour with the role named in the legend (colour is not the only sign). Selecting a card opens its
screen.

| Card | Count | Coverage line |
| --- | --- | --- |
| Business Case | objectives | activities linked to an objective |
| Requirement Statement | statements | ideas not yet incorporated |
| Experience Story | stories | |
| Process Story | stories, activities | activities without an actor definition |
| Actor Definition | actors | |
| Overlap Description, Gap Description | activities of each | activities not analysed |
| Screen Outline | outlines | gap activities that an outline element names |
| Functional Wireframe | outlines with a prototype or an image | outlines with only a layout sketch |
| Screen Flow Diagram | derived | |
| Data Statement | statements | statements with something made for them in the model |
| Data Model | the component's entities and extensions | |
| Data Mapping | fields mapped | outline and interface fields without a mapping |
| Initial Data | data files | |
| Process Outline, System Interface | of each | those with a Service |
| Screen | outlines with a finished Screen | |
| Service & API | the component's services | |
| High Level Test Scenario | scenarios | stories with one |
| Low Level (Task) Test Scenario | the component's regression specs | |
| Graphic Design, End User Documentation, Deployment and Migration Plan | shown dimmed | later (§11) |

Amended 2026-12-05: the Low Level (Task) Test Scenario card counts the component's regression specs and has no
coverage line. Its line was "specs a scenario names", but a scenario's spec is written into the acceptance suite
(§7.5, amended in P5), so no regression spec is ever named and the line always read 0.

- An attached image counts as a Functional Wireframe because it is one, drawn elsewhere; a layout sketch is a working
  drawing on the way to one (H25).
- The Implementation Review and the Boards have no card, as the diagram has none: a review shows as the states of the
  Process Story card's list, and the boards are their own menu.
- The arrows are the book's, with its dashes. An arrow carries nothing of its own; the coverage lines say how far
  each step has been taken.
- The header has the component picker, the site's restart banner and Publish. For the site component the counts
  follow its summary story's links into other components, each with its split, and a card's list is by component
  (H18); for any other component they are its own.
- The counts come from one service call (§3.5: the component's `hemp/` files, and the index for what they link to). A
  component with no `hemp/` shows zeros in every view and "Start with a Process Story".
- The cards' positions are constants in the page's script, tested as the Browser's layout is. In the terminal, and
  from the diagram's List link, the same data is a list: a heading per group, a row per card with its count, coverage
  and link, in the process's order.

**The trace.** From a story row, an outline element, a card's list, or "Designed by" on an entity, service or screen
editor, Trace opens the Artifact Browser on that item. For an activity: its story, objectives and actors on one
side; its overlap or gap, outline elements, data statements, and through them the screens, entities and services on
the other, and the boards it is drawn on (H24). The sides are the flow of §3.3, and the walk is §3.5's. The Browser's
kind filter gains the HEMP kinds. Its terminal form, Miller columns, needs nothing new but its sides' titles and a
group's heading, which the answer gives. Any other artifact keeps its sides by direction, with the design items naming
it in a Designed by group and its boards; Trace in the Browser lists the whole trace both ways by step
(`Artifacts/Trace`). Amended in P6: the sides are the trace's one step each way and, further, toward implementation
every implementation artifact it reaches and toward requirements every requirement-side item and high-level activity
above, both within the side's limit, which a side cut at it says; the items and file the center is in go toward
requirements, and what the trace reached only as a neighbour's part is in the Trace list alone.

---

## 7. Design, implementation and review screens

### 7.1 Existing System

The story's activities in order, each with its analysis: overlap, partial overlap, gap, or no system interaction
with the reason (p. 44). An overlap names the upstream screens and services, picked from the index's search, and
holds the instructions an end user would follow. A run of activities can share one description. The story editor
shows the result on every row. A component built from scratch skips this screen, and every activity counts as a gap.

Coarchy's product evaluation is the same record for another purpose: Full Gap, Partial Overlap or Full Overlap for
each activity of the stories chosen, answered by a vendor or the organization. Here the product is the upstream
components (H11), the answer is the Business Analyst's, and it names what overlaps.

### 7.2 Screen Outlines

An outline is the screen's sections, their elements (label, link, button, form, table, field), and under each what
it shows, the interaction and the system's response with its target screen (p. 48). An element names the activities
it is based on. A field names its entity field: the Data Mapping. "Create screen" hands the outline to the screen
builder as a new subscreen and records the screen on the outline as its prototype, with the tag in the screen
(§3.4); from then the outline shows whether its screen still exists. That screen is first the Functional Wireframe
(H20): a draft from a gallery archetype with sample data, walked through by role playing, the Expert User as each
actor (p. 55), and then finished in place, when Finish makes the link an implementation. The builder records the
form or transition it makes for an element on that element.

Before that, while a layout is still open, a **layout sketch** can help work it out and show it to others (H25).
It is optional. **Draw sketch** on an outline opens a new board with a skeleton the service builds from the outline:
a frame per section in the outline's order, a shape from the wireframe library per element (a button, a field, a
form, a table) labelled with the element's label, and each shape linked to its element
(`hemp:my-site:outline/Pack#e3m9`); the browser turns the skeleton into shapes, and the first Save writes
`outline/<Screen>.excalidraw`. Or the UI Designer starts a blank one and links shapes as they go. The outline row
shows the sketch's preview and opens it. Draw sketch on an outline that has one offers to add the elements it lacks,
never to redraw it. Once the general idea is settled, Create screen makes the Functional Wireframe, the recommended
form, and the sketch stays beside it as the record of the discussion. An image can still be attached to an outline
for a layout drawn elsewhere. Shared sections have outlines of their own.

The Screen Flow Diagram is drawn from the outlines' targets, one per component, as Mermaid; Open as board puts it on
a board for a design review (H26).

### 7.3 Data Statements, Data Model, Data Mapping

A statement is a sentence of two data concepts and a verb: "Party has zero to many Contact Mechanisms." (p. 60).
The screen lists them by story flow, as they are written, and by data concept, as they are mapped. A statement names
what was made for it in the model: an entity, a field or a relationship. "Add to data model" opens the entity modeler
on that entity, an `extend-entity` in the site component when the entity is upstream (D17), and writes the link with
its tag. Data Mapping is a read view by entity: every outline and interface field that maps to it.

### 7.4 Process Outlines and System Interfaces

A process outline is a trigger (a time or a user action) and steps in pseudo code; a system interface is the format,
transport and field mapping of one system-to-system interaction of the story (p. 65). Each names its activities, and
the service it became once there is one; a process outline may name an ECA rule (one with an `id`), and an interface
a REST path. A process that a job runs names the job's service.

### 7.5 Review

**Implementation Review** is the book's sixth activity. Starting one for a story writes `review/<Story>.xml` with an
item for each activity, detailed stories included, and the commit it started from. The Business Analyst marks an
item functionally supported, not supported, or not applicable; the Expert User then accepts it or not. Each mark
records the user and the date. A later round is added to the same file.

Coarchy's checklist is a different thing with the same shape: people carrying out a process, one task for each
activity of one story, resolved in order. From it comes one mark, "Condition not met", which is "not applicable"
here. Its forced sequence, assignments and emails are not taken.

**High Level Test Scenario.** "Create scenario" writes `scenario/<Story>.xml` with a step per activity. A scenario
can be saved as a spec skeleton through the service writer's Save as spec, which records the spec on the scenario
and writes the scenario's tag in the spec, and each step's above the feature made for it (§3.4). The component's
specs are its Low Level (Task) Test Scenarios, listed below the scenarios.

Amended 2026-12-05, in P5: Save as spec writes the scenario's spec into the acceptance suite,
`test/acceptance/<Story>.spec.js`, run with `./moq accept <component> --spec <Story>`: AGENTS.md puts complete scenarios
there, and a High Level Test Scenario walks a story end to end. Its features are ignored until written, so the spec
fails nothing. The component's regression specs stay its Low Level (Task) Test Scenarios, which the Overview's card
counts; the specs list below the scenarios shows both suites, each labelled.

### 7.6 Boards

The Boards screen lists the component's boards, `board/` and the outlines' layout sketches, with their previews and
the artifacts their elements link to; New board, and Open in each row. A board opens in `m-whiteboard` in file mode
(H23) with the wireframe and flowchart libraries, and with `hemp:` and `artifact:` links (H24): selecting a linked
element shows the artifact's name and Open, and Link to on an element picks an artifact by the index's search.
(Amended 2026-12-05, in P4: a board's preview is kept in the runtime's cache, `runtime/tmp/dev-aide/board-previews/`,
never in the repository, made by each Save; a board changed outside its editor shows none until its next Save.)

- **Interview boards.** A requirements session with the Expert User is drawn on a board; the analyst writes the
  activities in the story editor and links the board's notes to them (Link to).
- **A story as a board.** Open as board on a story makes a Mermaid frame of its activities in order, a lane per
  actor, each node's id its activity's id, and each node's shapes linked to its activity after the conversion (H26).
  Regenerate replaces the frame after the story changes; marks outside the frame stay. It is a copy for discussion,
  saved under `board/`: the story itself is edited in its rows and lanes, below.
- **A story edited as lanes** (H35, decided 2026-12-25; it was "later, on a bound board"). The story editor's rows have a
  lanes view: a lane per actor, activities moved between lanes and in order, alternate flows dotted beside the activity
  they follow, and a high-level activity that opens its detailed story, each change an operation on the story file as the
  rows' are (H7). The same view serves the BOSS flow maps and routings and the status flows (H36). **Make activity** on a
  board turns a selected note into an activity of a story and links the note to it.
- **In a meeting.** A session over a Comms call shares the board's area of the tab ([Comms-Whiteboard
  §3.2](Comms-Whiteboard.md#32-browser-upgrades), Element Capture). The Expert User drawing on it too needs
  the board co-edited. A shared dev server (D19) co-edits text files (the design's F15), and the whiteboard co-edits
  a wiki page's board; a board file co-edited on a shared dev server would join the two and is not planned here.
  Until then the board to draw on together is a wiki page's, on an instance both reach, and it is saved into `board/`
  afterwards (the file is the same).
- **The terminal.** A board has no drawing there: the terminal shows its name, its text elements and its links, with
  the board's browser link. Everything a board links to is reachable from the terminal's own screens.
- **Checks** (§8): a `hemp:` or `artifact:` link to something that is gone, as any other link.

---

## 8. Story checks

Checks of a HEMP file run in the save pipeline and show in Problems, as an XML file's do, and in
`moqui check --hemp` with the link rules of §3.5:

- an actor that `actors.xml` does not define;
- "System" as an actor, and an activity with no actor;
- an action that starts with a verb the book replaces (submit, enter, display);
- a detailed story that does not exist, or a loop;
- a link to an activity, screen, entity or service that is gone, from a HEMP file, a tag or a board's element (H24);
- a built-for link without its tag, and a tag without its link (H30);
- two items of one id in a file;
- an idea marked incorporated that names no activity.

They are warnings, except the loop, which refuses the save, and the duplicate id. What needs judgement (a passive
sentence, a "why" in a story, a design idea in a requirement) is the agents' (§10).

---

## 9. The book

**What is included.** All of the book, a file per chapter, in `DA/book/`:

| File | Chapter | Helps with |
| --- | --- | --- |
| `README.md` | Title, author, the re-release note with its terms and its version, what has changed since revision 1.0, contents, the back-cover artifact diagram, and a table from each artifact to its section and its Dev AIDE screen | The Book screen's first page |
| `Preface.md` | Preface: audience, about the author, about the book | |
| `The-Same-Thing-Every-Night.md` | 1: requirements versus designs, why bother, planning for failure and change, scaling complexity, agile methodologies, diagrams | The Overview; the idea every screen rests on |
| `The-Story-of-HEMP.md` | 2: the process as a process story | The Overview and each phase page |
| `Gathering-Requirements.md` | 3: business process story, requirement statement and idea to incorporate, actor definition and experience story, business case, writing and reviewing | Requirements |
| `Building-on-Existing-Systems.md` | 4: overlap description, gap description | Existing System |
| `User-Interface-Design.md` | 5: screen outline, wireframe and prototype, screen flow and menu structure, graphic design, design review and testing | User Interface Design |
| `Technical-Design.md` | 6: data statement, data model, data mapping, initial and test data, automated process outline, system interface design | Technical Design |
| `Implementation.md` | 7: software development, quality assurance, business implementation, packaged software, ongoing development | Implementation, Review |
| `Tools-and-Systems.md` | 8: what a tool should offer | |
| `Case-Studies.md` | 9: four projects and their lessons | |
| `Examples.md` | Appendix: a story, actor definitions, an experience story, data statements, a data model, a screen outline, a wireframe, a screen data mapping | Every file kind of §3 |

- It is a re-release. The 2013 book is "© 2013 David E. Jones, All Rights Reserved"; these files are released by
  the author under the repository's terms, CC0 1.0 (`LICENSE.md`), and `README.md` says so and names the original
  (revision 1.0, its ISBN). No exception is needed in `LICENSE.md`.
- The printed edition stays for sale on Amazon as it is, and `README.md` names it only as the original. The book's
  website is no longer online, so its address in the front matter is taken out in the first correction. Nothing
  outside this repository has to change for the re-release.
- The first commit is revision 1.0 exactly: the same words, headings and emphasis, converted from `HempTheBook.html`
  beside the PDF and checked word for word against the PDF's text. Chapter 2's high-level activities stay bold, which
  is how a story marks them. Every change after it is a commit of its own, so git shows what differs from the book.
- Corrections and improvements are then made in the chapters as the work shows them: errors of spelling and
  wording; chapter 8's tools; the test scenarios, which only the diagram names; what building P0 to P7 teaches
  about the method. `README.md` keeps a short list of what has changed since revision 1.0.
- The chapters are adapted to the package, so the book and the screens are one thing. Each artifact's section
  keeps the method and then says how it is done here: the screen, the file under `hemp/`, the links to write, the
  tag in what is built, the checks that run and what the Overview shows for it. The names are the screens' (H1).
  Where the plan departs from the 2013 text (ids on every item, derived state, the review file, the upstream
  components as the existing system, tags in the code) the chapter says what Dev AIDE does.
- It names menus, screens and buttons and links to them. It has no screenshots, which go stale; its figures are the
  artifact diagram, the wireframe and file examples.
- Its release is the repository's. The book has no revision number of its own: `README.md` says it is released with
  MR Moqui and points to the repository's version (`Cargo.toml`, `[workspace.package]`, 0.1.0 now), and the Book
  screen shows the running version, as the component does (`version="${moqui_version}"` in `DA/component.xml`). What
  changed between releases is the repository's history of `DA/book/`.
- The figures are the wireframe (`diagrams/GroupMilestoneWireframe1.png`) and the artifact diagram, both redrawn as
  boards (`DA/book/figures/*.excalidraw`, with the SVG each exports beside it, which the chapters show); the cover
  image is left out. The wireframe figure's board is also the example set's layout sketch beside its outline, linked to the
  outline's elements (H25), with the prototype screen as its Functional Wireframe.
- Section headings keep the book's names, so a link to a section is stable: `Gathering-Requirements.md#business-case`.
- Chapter 8 names the products of 2013. It is rewritten first: what a tool should offer stays, and the tool it
  describes is Dev AIDE over a component in git, with the Workspace, the Artifact Browser, Tasks and the group
  server in the places the old products had, and the trace of §3.5 where the book asks for links shown both ways.

Each chapter is adapted in the phase that builds its screens, in the same commits:

| Phase | Adapted |
| --- | --- |
| P0 | The first commit of revision 1.0 as it was; then `README.md`, the Preface's "About the Book", chapter 8, and the appendix's examples shown as `hemp/` files |
| P1 | Chapter 2 with the menu and the Overview; chapter 1 where it speaks of tools and diagrams |
| P2 | Chapter 3 |
| P3 | Chapter 4 |
| P4 | Chapters 5 and 6 |
| P5 | Chapter 7: review, quality assurance and the test scenarios |
| P6 | Nothing: the trace is described in chapter 8 from P0 |
| P7 | The roles in chapters 2 to 7, where an agent's skill can do or draft a step |

**The Book screen.** `Book` takes the chapter as its extra path and shows it with `markdown-view`, as
`Artifacts/Doc` shows a doc (`allow-extra-path` and its `markdown-view` in `DA/screen/DevAide/Artifacts/Doc.xml`), so
the chapters' relative links and the terminal work. It has the contents beside the text, and Search finds text in
the chapters.

**Help on the screens.**

- Each phase page opens with the book's high-level activity for it and links its chapter.
- Each HEMP screen has one help link named for its artifact ("About Process Stories") that opens that section of the
  book in a dialog, with Open in Book. The Overview's cards have the same link.
- A story check's problem (§8) links the rule it comes from: the verbs to "Writing and reviewing: the how".

**The examples as files.** The appendix's examples, the book's own project management story, are written as a
`hemp/` set in `runtime/components/dev/example`: the story, actors, an experience story, data statements, a screen
outline and its data mapping, with the links and the tags of §3. A new user opens a complete set; the specs of P0 to
P6 use it as their fixture; the site template gets only an empty first story.

**Dev AIDE's own set.** `DA/hemp/` holds Dev AIDE's requirements and designs (H22). Its summary story is chapter 2
of the book, each high-level activity linked to the detailed story its chapter tells, with the screens of §4 to §7
as the outlines. It is written as the screens are built, each phase with the tool the phase before delivered, and
its Rust carries the tags of §3.4.

**Amended 2026-12-22: sets for what is built.** Dev AIDE's set now covers the Workspace, git, tasks, the editors, group
servers, worktrees and Dev Assist as well, with `DevelopSite` as its summary story; chapter 2 (`HempProcess`) is
unchanged and is the detail of one of its activities. framework, tools, basic-comms, webroot, agent-code and demo have
sets of the same kind. They follow these rules:
- They say what is built, never what is planned. There are no analysis files and no Implementation Reviews: the marks
  are the Business Analyst's and the Expert User's.
- A story is in the component that has its actor's screens. The framework's set holds what works through services, jobs
  and protocols, and the data statements. Links point from an application to the framework, never back.
- One outline describes a task area: its list, detail, dialogs and terminal twin.
- The base components' files carry the tags too, but not `.qvue` files, from which the desktop client's precompiled copy
  is made.
- An interface whose protocol is written in `crates/` links the services beside it with `implements` and the crate file
  with `code` (§3.4), which is for finding: it does not make the interface's activities implemented.
- The server packages and the desktop app carry `hemp/` (H40). The framework level, the small runtime inside every binary,
  leaves it out.

The applications have sets too, each in its own repository: mr-mantle, mr-marble, mr-boss and mr-pass. For them:
- mr-mantle's set is the library of business processes. Its stories and actors are those of a common company, in the
  words of the entity definitions, and may tell the few steps people do outside the software. Its process outlines, data
  statements and interfaces state only what Mantle does.
- An application's outlines design Mantle's activities directly. It has stories only for what is its own: how a record
  is opened and worked on, a home and its queues, what someone without an account does on a public page.
- Links go down only: from Marble, BOSS and PASS to Mantle and the framework's sets, never to one another.
- A screen that several apps of BOSS mount is outlined once, and the apps' outlines point to it.

**Outside the app.** The book is the guide to the HEMP screens: `docs/README.md` links `DA/book/README.md`, and no
separate HEMP guide or second copy is kept in `docs/`.

---

## 10. Agents

P7 adds skills to the `dev` agent (`DA/skill/`), one per role, each holding to the rules of §1 and the checks of §8.
A skill is short, as the others are, and names the chapter sections of `DA/book/` it works from; the agent reads a
section with its `source` tool when it needs the detail or an example. Every write is a change set (D11), and a
change set that builds something from a design writes its link and its tag together (§3.4).

| Skill | Role | Does |
| --- | --- | --- |
| Interview | Business Analyst | Asks the Expert User what the organization does, writes the activities, parks crosscutting ideas as Ideas to Incorporate, proposes splits into detailed stories |
| Analysis | Business Analyst | For each activity, searches the upstream components through the index and proposes an overlap or a gap |
| Outline | UI Designer | Drafts Screen Outlines from the gap activities, each element linked. It does not make a layout sketch: a board's shapes are made in the browser, so it tells the user to use Draw sketch, and never writes a board's JSON |
| Data | System Architect | Writes Data Statements from activities and outline fields, proposes their mapping and the model's extensions |
| Review | each role | Compares an implementation with the artifact it came from, found by the trace, and lists the differences |

The QA Technician has no skill of its own in P7: the scenarios and their specs are the Review skill's and the
existing spec recipes'.

The existing recipes then start from a design: "add a field and show it" from a data statement and an outline
element. Before changing an artifact the agent asks the `artifact` tool for its trace (§3.5), so it knows the
activity and the design it is changing. The Assist prompts on HEMP screens name the artifact open, as the artifact
prompts do today. (Amended 2026-12-05, in P7: each also loads its role's skill by its `@name`, so the task runs
with its skill; the skill's own chip, which the drawer orders by its most specific screen, only fills the composer with
the name.)

---

## 11. Phases

| Phase | Delivers | Check |
| --- | --- | --- |
| P0 | The `hemp/` layout and schema with its ids and links (§3 to §3.3); what the index learns (§3.5): the file kinds, the extractor, the exact reference target, tags, boards and `hemp-drawn`; `moqui refs --hemp` and `--type`; `moqui check --hemp`; a save's report of the links it broke; an empty first story in `DA/template/site/`; the book in `DA/book/` with the Book screen (§9) and its figures as boards; the appendix's examples as a `hemp/` set in the example component | An index spec on the example set: from a screen to its activity and from the activity to the screen, through the memory index and through the rows; a link without its tag and a tag without its link are each reported; a duplicate id is refused; a link through an alias resolves with its warning. The book's first commit matches the PDF's text, and every link from `README.md` resolves |
| P1 | The menu by process with the existing tools under their phases; the Overview with its counts and its list twin | One render of the Overview in each mode; the layout's client check merged into an existing spec; old paths gone from specs, skills and docs (§4's list) |
| P2 | Requirements: Actors, Stories (Find, Edit, View, detailed stories across components, the time flow, clipboard, Restore), Statements, Business Case, Experience; Rename and Move with their aliases; the story checks | Specs of the operations (insert, move, move to another story, rename, detail, paste, delete and restore) against a fixture file, each with the links and tags it must rewrite; one render of the editor |
| P3 | Existing System; the derived state on story rows and the Overview; the language server's rename over HEMP links and tags (the first links to implementation artifacts are an overlap's) | A spec of the derived state (§3.6), a prototype and an optional link not counting; a rename that rewrites a link |
| P4 | Screen Outlines with Create screen, the prototype as the Functional Wireframe and attached images; Draw sketch and layout sketches; the Boards screen with links and Open as board for a story and the Screen Flow (§7.6); Data Statements with Add to data model; Data Mapping; Process Outlines; System Interfaces; the links and tags these write; "Designed by" on the entity, service and screen editors | Links and tags indexed, a board's links among them; the two hand-offs open the right tool on the right artifact and leave both sides written; Draw sketch's skeleton from the example outline, checked as data, not as a render |
| P5 | Implementation Review; High Level Test Scenario and its spec skeleton with its tags; the `Activity` trailers in Publish and commits on story rows | A review file written and read back; a generated spec that parses; trailers read from a message that also has a `Fixes` line |
| P6 | The trace in the Artifact Browser: the HEMP kinds, grouped by flow | The Browser spec extended, not a second render |
| P7 | The role skills | Agent evals with replays, as `DA/test/agent/` has |
| Later, decided 2026-12-25 | The lanes view and its editors (H35, H36); pins and "changed since" (H37); Graphic Design, End User Documentation and the Deployment and Migration Plan (H38); spec results on scenario steps (H39); `hemp/` in the packages and a story made a flow map (H40); drag to reorder (H41) | Focused specs of each rule: a move in the file it changed, a pin that a rename keeps and an edit breaks, a result older than its spec, a story over a flow map's limits refused |

The whiteboard is built: P4 uses its file type for the book's figures, and its file mode, skeletons, links and libraries
for the Boards.

**Status.** Every phase is done (2026-12-05): P0, P1, P2, P3, P4, P5, P6 and P7, each with its part of Dev AIDE's
own set in `DA/hemp/` (P6 the Browser's outline) and its chapters. Where the build departed from this plan, the
plan was amended
where it says so:

- The book's figures were drawn as boards in P4, with the Boards screen, not in P0; the chapters showed converted SVGs
  until then (§2.4, amended).
- A board's preview is kept in the runtime's cache (`runtime/tmp/dev-aide/board-previews/`), never in the repository,
  and a board changed outside its editor shows none until its next Save (§7.6, amended in P4).
- A tombstone keeps its item's content, so Restore is undoing the delete (§3.2, amended in P2).
- The derived state's order puts an overlap and no system interaction beside implemented, and says which of several
  analysis items and review items decides (§3.6, amended in P3).
- The existing screens moved with their paths and no old path is kept (§4, amended in P1); a data statement mapped to an
  upstream entity with no field names the site's `extend-entity:` (§3.1, amended in P4).
- P7's role skills are `DA/skill/hemp-interview.md`, `hemp-analysis.md`, `hemp-outline.md`, `hemp-data.md` and
  `hemp-review.md`, and `moqui-dev.md` says how a `hemp/` file is written; the Assist prompts of the HEMP screens load
  their role's skill by its `@name`, so the task runs with its skill (§10, amended in P7); the drawer's skill chips
  put the most specific `screens` first, so the role skill's own chip comes before the recipes of every app page. The evals of the interview and the outline skills replay hand-authored model replies, as the
  other dev agent tasks do (`DA/test/agent/replay/README.md`), with a third of `hemp-data` writing a built-for link with
  its tag; a live model's run of them is what tests the skills' wording. `hemp-review` follows P5's files: a story's
  scenario and its spec's features, and its review's newest round, whose marks stay the user's (§7.5).
- The Browser's sides are the trace's one step each way, with the implementation artifacts reached through the designs
  and the requirements and high-level activities above, and a Designed by group for any other artifact; the terminal's
  Miller columns take their titles and a group's heading from the answer, and Trace is a list screen of its own (§6,
  amended in P6).

**Rules for every phase.**

- Every screen works in the browser and the terminal; a `.qvue` only for the Overview and the board editor (H7). A
  board is drawn only in the browser; its terminal form is §7.6's.
- Run the specs of what was touched. The component stays inside its budget (`DA/test/budget`); a screen is rendered
  at most once in each mode across the regression suite, in a second mode only where it has its own qvt or tui
  template, and no spec walks the HEMP menu.
- From P2, each phase adds its part of Dev AIDE's own set in `DA/hemp/` (H22), written with the screens built so far.
- The book follows the code: a commit that changes a HEMP screen, file or term changes its chapter. A spec checks
  that every screen the book links to exists.
- The pre-commit skill before each commit.

**Documents that follow the code.** Each describes what is built, so each changes in the phase that builds it:

| Document | Changes | Phase |
| --- | --- | --- |
| `docs/tools/Dev-AIDE.md` | The artifact index and the command line (`moqui refs --hemp`, `moqui check --hemp`); then the menu and each phase's screens | P0, then P1 on |
| `DA/README.md` | The `hemp/` and `book/` directories; the menu | P0, P1 |
| `docs/dev/Practices-App-Dev.md` | A component's directories gain `hemp/` (and Dev AIDE's `book/`); the tag in what is built from a design | P0 |
| `AGENTS.md`, "Before you start" | Find the designs and requirements of what you change (`moqui refs <file> --hemp`), and keep the tag with the link | P0 |
| `.agents/skills/pre-commit/SKILL.md` | `moqui check --hemp` for a component with a `hemp/` set; the `Activity` trailer | P0, P5 |
| `fw/skill/moqui-coding-agent.md`, `DA/skill/moqui-dev.md` | The trace before a change; link and tag in one change set; the trailer | P0, P5 |
| `docs/ai/Assist.md`, `docs/ai/MCP.md` | The `artifact` tool's `refType` and `trace` | P0 |
| `docs/security/Attack-Surface-Dev.md` | Each phase's new routes; the old paths | every phase |
| `docs/Build-Test.md` | `moqui check --hemp` among the checks | P0 |
| `docs/README.md` | The link to the book | P0 |
| the archived design's menu table (`design-dev-aide.md` §1) | A note that this plan replaced it | P1 |

---

## 12. Open questions

None. The first draft's eight were answered as H15 to H22, and the four those left (a time flow's periods, what the
site's Overview shows of other components, where a wireframe image is kept, and commits made outside Dev AIDE) are in H17,
H18, H20 and H21. H24's links on boards are settled by H27. The proposals of 2026-12-05 (H29, H31 to H34) were settled on
2026-12-25 as they are built. What that review left open:

- **A board's text in search.** Settled 2026-12-25 as proposed: the index holds a board's name and its links, and Search does
  not look inside a board. The Workspace's file search finds the text, since a board is a JSON text file.
- **A spec's results on its scenario.** Decided 2026-12-25: H39.
- **Rust in `crates/`.** Closed 2026-12-22: a `code` link names a crate's file as `crate://<crate>/src/<path>` (§3.4).
- **Git's trailer parsing** beside a `Fixes` line: tested in P5 (§3.5) with git 2.54. `git interpret-trailers --parse`
  and `git log --format=%(trailers:key=Activity)` give nothing for a message whose last paragraph is `Fixes #12` and two
  `Activity:` lines: git takes a paragraph as trailers only when every line is `Key: value`, or when a quarter are and
  one is a trailer git knows (`Signed-off-by:`), and `Fixes #12` has no colon. With the `Fixes` line in a paragraph of
  its own, or with a `Signed-off-by:` among them, both give the activities; an indented line is never one. So Dev AIDE
  reads whole lines (`activity_lines`), and `with_trailers` writes a closing keyword in a paragraph of its own, which
  keeps its own commits readable by git's parsing too (`DA/src/activity/commits_tests.rs`). Closed.

---

## 13. What was put off, as it was built

Built on 2026-12-26 and 27, each part reviewed by somebody who had not written it. The sections before this one stay as they were
written; where they differ, this one and the guide hold.

| Decision | Built | Changes to the text above |
| --- | --- | --- |
| H35, stories as lanes | `view-lanes` is a view of any form-list ([Qvt-Client](../../docs/ui/Qvt-Client.md), [TUI](../../docs/ui/TUI.md)), with a page of the gallery. The story editor has it: a lane for each first actor, alternate flows dotted, a card moved by the mouse, by touch or by keys, changes sent one after another. Boards has **Make activity**. | §7.6, Later: done. H26: no story is edited on a bound board |
| H36, its other users | BOSS flow maps, routings (released operations are read only) and status flows in Tools and in two settings pages of BOSS. `StatusFlow.managedBy` names the component that keeps a flow. | H19: a flow map stores no style or name of an arrow; an arrow may carry a condition |
| H37, pins | A `designs`, `analysed`, `tests`, `reviews` or `serves` link has a `pin`: the first 8 hex digits of the hash of the activity's actors, condition and action. The rule `hemp.changed` warns; `moqui check --hemp --pin` pins links that have none, `--repin <reference>` confirms one. A link without a pin is no finding. A rename or a move renews the pins that matched before it. The 13 sets of these repositories have all of theirs, 9,079 links. | §3.3 the attribute; §3.5 the rule and the options, and the index keeps each link's pin; §3.6 Changed since is a mark beside the state and never changes it; §6 and §7 the mark, its dialog with both texts, the filters and the counts |
| H38, three artifacts | Graphic Design, the Deployment and Migration Plan and End User Documentation, each with a screen, counts on the Overview and one of each in the example component. The rule `hemp.secret` warns of what looks like a secret in a plan. | §3.1 to §3.3 the two file kinds, their items and the links `styles`, `serves` and `documents`; §4 the menu has the three screens; §6 the three cards are no longer dimmed. Dev AIDE's own guide is in no component's `docs/`, so its stories name no page |
| H39, spec results | A run keeps each feature's last result in `runtime/tmp/spec-results/`, an agent's run on `DevAideSpecRun`. A scenario's step, the Implementation Review and the Overview show it with its date, "older than the spec" and "an agent's copy". | A result never changes a state |
| H40, `hemp/` in the packages | The archive, the `production` level and the desktop package carry the sets. The reader moved to `moqui_devkit::hemp::story`; `org.moqui.hemp.StoryServices` list and read the stories of the loaded components for who holds `HEMP_STORY_VIEW`. Insights has **New from a process story**. | §9 and H19 as H40 says |
| H41, drag | Every ordered list: stories, outlines, process outlines, interfaces, scenarios, style rules and plan steps, over `place#HempItem` and `view-tree` with `max-level`. The arrows stay. | Experience, objectives, requirements and data statements have no order, so nothing to drag |

The sets of the thirteen components were checked to have no warning, and their links pinned, at the end. What was left for later is in
[Future-Plans](../Future-Plans.md#dev-aide), what is still to be tried by hand in [Testing-Needed](../Testing-Needed.md#dev-aide).
