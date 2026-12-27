# MR Moqui — UI review: Dev AIDE HEMP

**December 6, 2026 · Workflow review at `ac88b896c`.** All 17 activities have live observations. B02–B05 cover requirements, design, delivery and the Overview. The tables give each exercised branch and the work still open, including provider-backed Assist proposals. The [initial layout review](#hemp-b01--overview-and-application-navigation) records the design decision. The [Overview and change-diagnostics review](#hemp-b05--overview-book-and-change-diagnostics) records the implemented behavior.

## 1. Purpose, scope and sources

Follow one activity from the expert user's account of the work to the design, the running screen, and the user's acceptance. A second reviewer should be able to start at that screen, find the activity it serves, and explain its current state. The book, story prose, board, diagram and terminal lists are ways people read and discuss the same work. [Dev-HEMP plan and phase record](archive/Dev-HEMP.md#11-phases) · [Dev AIDE guide](../docs/tools/Dev-AIDE.md#the-menu) · [HEMP book](../runtime/components/dev/dev-aide/book/README.md)

This review owns the HEMP menu and content, its edit and read flows, the diagram/list twins, and the HEMP actions in existing tools. Follow a handoff far enough to identify the artifact that arrived and its effect. The Workspace review covers repository setup, editor recovery, restart/rebuild and the Publish transport. The Authoring review covers the modeler, screen builder, service writer and general Artifact Browser controls. Earlier results for Home and the editors apply to the branches recorded there. [Workspace review](ui-review-dev-aide-workspace.md) · [Authoring review](ui-review-dev-aide-authoring.md)

## 2. Review method and refinement criteria

Use the common review protocol. Record the build, component and root, actor and grant, viewport, theme, input method and evidence location for each batch. Use Material at 1920 × 1080 in light and dark. Sample 1280 px and 390 px where the layout changes, especially the Overview, story row actions and board. Use keyboard navigation and the actual terminal for the list, picker, trace and board-reading branches. Sample Standard on ordinary XML forms and the offered print output on Story View. [Common review protocol](ui-review-shared-gallery.md#common-review-protocol) · [UI review guide](../docs/dev/UI-Review.md)

- **Fixtures.** Read the shipped example's Work Planning and Management story and Group Tasks by Milestone outline for a known starting point. In a disposable dev runtime, prepare a writable site repository with a mounted parent screen, an upstream fixture with a detailed story, entity and service, and a loaded component with no HEMP set. For the component-picker check, give the site's worktree copy of the summary story a distinctive sentence. Keep one activity with a gap for the build-and-review sequence and a second with an upstream overlap. Record their full references and the starting Git revisions. Use a separate copy for broken links and competing saves. [Example set](../runtime/components/dev/example/hemp) · [Dev AIDE's own set](../runtime/components/dev/dev-aide/hemp)
- **Actors.** Use a viewer with DEV_AIDE_VIEW and a site extender with DEV_AIDE_EXTEND. Reserve a full-tier developer for site setup and Git operations over the fixture remotes. A second named extender can accept work in the review round. Repeat one valid site edit as the viewer and one upstream edit as the extender. Inspect the explanation and the files after refusal. Expert User, Business Analyst and the other book roles describe the work. The Dev AIDE tier controls writes. [Loading and access](../docs/tools/Dev-AIDE.md#loading-and-access)
- **What to judge.** Can the reviewer tell whose component, which story and which activity a dialog will change? After a picker, a save, a refusal or a return from Book, check the selected item, filters and keyboard focus. State, role and write access need readable labels at both widths. Compare the visible result with the saved file and its consumer after reopening.
- **Order.** Read the example and create the site story first (01–04). Analyse its activities before building the outline, board and model (05–09). Trace the design before recording acceptance, generating the scenario and reading delivery history (10–13). Exercise Assist on a copy of that work (14). Use independent copies for the story warnings (15) and changed Git targets (16). The first-site and worktree checks (17) can supply the initial fixtures.

## 3. Screen and surface inventory

Paths below are relative to `/qapps/dev/` and correspond to XML files under the linked screen directory. A child named without a parent path is relative to the route in the first column. Open a dialog or helper from the named control so its component, root and item parameters come from a real selection. Activity numbers refer to HEMP-01 through HEMP-17. [Dev AIDE screen tree](../runtime/components/dev/dev-aide/screen/DevAide) · [Menu and screen-specific Assist prompts](../runtime/components/dev/dev-aide/screen/DevAide.xml)

| Route | Children and surfaces | Activity |
| --- | --- | --- |
| `Overview` (Phases) | Six phase panels with summary links, roles, artifacts and counts. Expand on a phone. Shared component picker, Boards, book, site setup, Publish, index notice and restart banner. | 01, 05, 13, 17 |
| `Overview?view=relationships` | Focus picker and neighbour links, joint and dashed connections, selected artifact or book section. `focus` names the artifact. | 01 |
| `Overview?view=coverage` | Story, activity and outline totals, state breakdown and six measures with links to the owning screens. | 01, 05 |
| `Overview?view=diagram`, `OverviewList` | Full book diagram with pan, zoom, role legend, About and List. Terminal grouped list and its `OverviewList/Publish` dialog. | 01, 05, 13, 17 |
| `Requirements`, `ExistingSystem`, `UiDesign`, `TechnicalDesign`, `Implementation`, `Review`, `Boards` | The six process phases open their own `Summary`. Boards opens `List` and also offers `Summary`. Follow the activity, roles, artifact rows and About from the selected component. | 01 |
| `Book` | Contents, chapter and section links, figures, search results and missing chapter. Also reached through contextual help and Open in Book. | 01 |
| `Requirements/Actors` | Actor rows, glossary and each actor's activities. | 02 |
| `Requirements/BusinessCase`, `Requirements/Statements`, `Requirements/Experience` | Each has its own `Links` child for Activities. Business Case and Experience each have Read and Edit views. Statements tracks open and incorporated ideas. | 02, 04, 15 |
| `Requirements/Stories` | `Find` (default), `Edit` and `View`. Story tree, clipboard, time flow, prose, numbered outline, Print and the row's Trace action. | 02, 03, 04, 07, 10, 15, 17 |
| `Requirements/Stories/Edit` | `AddActivity` (Add below or Alternate flow), `Detail`, `Objectives` and `Commits`. Enter each from the activity it describes. | 02, 03, 04, 13 |
| `ExistingSystem/Analysis` | Overlaps and Gaps, selected activities, description and upstream artifact picker. | 05 |
| `UiDesign/Outlines`, `UiDesign/Flow` | Section, element and field rows, activity/form/target/mapping pickers, wireframe images, sketch, prototype and Finish. Derived Screen Flow Diagram and its terminal transition list. Outline elements also have Trace. | 06, 07, 08, 10 |
| `Boards/List`, `Boards/Board` | New board, sketch and story flow, preview, Text, file-mode canvas, shape links and conflict actions. `Boards/BoardTui` is the reading surface loaded by `Board.tui.json`. | 07 |
| `TechnicalDesign/DataStatements` | `Links` for Activities and `Built` for Data model, including Add to data model. | 08 |
| `TechnicalDesign/ProcessOutlines` | `Links` for Activities and `Built` for Built as. | 09 |
| `TechnicalDesign/SystemInterfaces`, `TechnicalDesign/DataMapping` | The interface has `Links`, `Built` and `Maps`. Data Mapping groups outline and interface fields by entity. | 08, 09 |
| `Artifacts/Trace` | Trace lists the full chain by distance from the selected item, with candidates, removed items, link problems and a notice if the result was truncated. Reached through `Artifacts/Browse` and its `Artifacts/BrowseTui` companion. Search and Refs also expose indexed HEMP items. | 10 |
| `Review/Implementation` | Story, current and earlier rounds, support marks, notes, acceptance and filters. | 11 |
| `Review/TestScenarios` | `Links` for a step's activities, Save as spec, and the component's specs by suite. Low Level (Task) Test Scenario opens the same page with specs first. | 12 |

### Handoffs to existing screens

| Route or entry | HEMP-specific action and check | Activity |
| --- | --- | --- |
| `TechnicalDesign/DataModel` (default `List`), `TechnicalDesign/InitialData` | Open the relocated tools from Technical Design. Check Designed by on the generated field in the modeler's `Edit` and `EditTui`. | 01, 08, 10 |
| `Implementation/Screens` (default `Tree`), `Implementation/Services` (default `List`), `Implementation/Rules` | Open Screen, Service & API and ECA Rule from Implementation. Check Designed by on the screen in `Design` and `DesignTui`, and on the service in `Edit` and `EditTui`. | 01, 06, 09, 10 |
| Tools → Schema → Entity and Service → Service Detail, and the shell's Open in screen builder action | Use **Edit in Dev AIDE** for the fixture entity and service. Check that each handoff preserves the selected artifact. Use the page action on the fixture screen and compare the builder's file with the outline's target. | 06, 08, 09 |
| `Artifacts/Search`, `Artifacts/Refs`, `Artifacts/Browse`, `Artifacts/BrowseTui` | Filter Search by a HEMP kind. Follow Trace from a story row, an outline element and a Designed by entry. From the Browser, open the full Trace list. | 10 |
| `Workspace`, `WorkspaceTui` | Text opens the HEMP file in its own root. Check Problems and Reloads after a save, References after Pull, and the activity choices in the browser Workspace Publish dialog. | 13, 15, 16, 17 |
| `Repositories`, `Settings`, `Implementation/Customizations` | Create site component, Site components, Pull all and the Site extensions summary are the setup and recovery handoffs. | 08, 16, 17 |
| Assist drawer on the HEMP screens | Suggested prompts select a role skill with the current artifact in context. Compare a suggestion with a skill chip that fills the composer. | 14 |

The HEMP header, link picker and technical dialogs are shared across these routes. The Overview and board editor have their own browser templates. [Shared HEMP templates](../runtime/components/dev/dev-aide/template) · [Browser Overview](../runtime/components/dev/dev-aide/screen/DevAide/Overview.qvue) · [Board editor](../runtime/components/dev/dev-aide/screen/DevAide/Boards/Board.qvue)

## 4. End-to-end activities

### HEMP-01 — Find the work from the Overview and the book

As a viewer, open Dev AIDE, pick the populated site and open a counted artifact from its card. Then find the same destination from the phase Summary. Compare the diagram and list with a hand count including a detailed upstream story, then open Overview with the empty fixture's component parameter and follow its starting guidance. The picker normally offers components with HEMP sets. On a populated fixture, compare the indexing notice during startup with the counts after the index is ready.

On Phases, find all six phases at laptop width. On a phone, expand Requirements, open Process Story and repeat with Implementation Review in Review. Use the persistent Boards, Book and Full artifact diagram links. On Relationships, start on Screen Outline and compare its two joint inputs and four outputs with the full diagram. Follow a dashed edge, change focus with the picker, visit an isolated book-only artifact and return with Back. On Coverage, reconcile each measure with its owning screen. Include an empty component, a zero numerator with a positive total, an unbuilt index and a site with upstream counts. Switch components on each tab and reopen a copied focus URL. Check keyboard operation, active tab, contrast and horizontal overflow at both widths.

From the diagram on the phone and directly in the terminal, use the list's group, maker and coverage text to find the same artifact. Open each phase Summary and check its destinations, including a book-only artifact. From an artifact's help, open the named section in Book, find a figure, search for a phrase, try a search with no hits and reopen the original item. Use keyboard input to open a card and its About link separately. Check the diagram's role abbreviations against the legend and the solid and dashed arrows against the book's artifact diagram. Graphic Design, End User Documentation and Deployment and Migration Plan should lead to their book sections. Find Implementation Review and Boards from the menu. Try an unknown Book chapter and recover through Contents.

### HEMP-02 — Connect an expert user's account to the business objective

As the site extender, define an actor, create a Process Story from Find, and give its first activity an actor, condition and action. Create a Business Case narrative and objective, a Requirement Statement and an Idea to Incorporate, then an Experience Story paragraph. Use each Activities picker to select the same sentence. Open Objectives from the activity and read back the association.

Give a general objective a detailed objective with its own priority. Open Read on Business Case and Experience and compare the hierarchy, narrative and paragraph order with Edit. Link the idea to its activity, change it from Open to Incorporated, and check the Overview's open-idea count. Inspect the actor's glossary entry and the saved references. Try deleting the actor while the story uses it, then rename the actor and reopen the story. Check a picker with no matches and cancel it before choosing the intended activity.

### HEMP-03 — Edit a story and read it back in sequence

Add a row below the first, introduce a paragraph and an alternate flow, and change row order. Filter by actor and text, then clear the filters. Select rows to copy and paste, cut and paste, and make a detailed story. Link a separate high-level activity to the upstream story. Read the expanded prose and numbered outline and inspect Print for actor, order and nesting.

Try a detail link that closes a cycle. Delete and restore a row and confirm its original content and reference. In Find, check a shared detail already shown elsewhere in the tree and a detail in an unloaded component. Follow a valid cross-component detail to its read-only story. In a time flow add a named period, assign an activity and inspect the period column beside the built-in periods.

### HEMP-04 — Keep references through a move and recover a stale edit

With two sessions on the same site story, save a change in one and submit the older row from the other. Reopen and recover the intended edit against the current text. Compare Copy to and Move to on separate linked rows in writable stories. Check that a copy has a fresh ID and a move retains its ID when available. For a transfer to a second writable component, check that an actor it lacked appears in its glossary. Reopen the clipboard as the other user to check whose selection it shows.

Rename the destination story. From the original objective, statement or experience paragraph, follow the moved activity and inspect its current reference, the rewritten links and the old-name alias. Check the source and destination files together after a refused move to a read-only root.

### HEMP-05 — Show which work the existing system supports

Pick the site story in Overlaps and Gaps. Link an overlap to an indexed upstream screen or service. Describe a second activity as a gap and a third as a partial overlap. Include a no-system-interaction activity. Apply one description to two rows, change its membership, then delete and restore it. Try to select a site service as an overlap's upstream target.

Compare each row with the story's state filter and the Overview counts. For a high-level activity check that the least advanced detail determines its state. On the separate fixture remove an upstream target and check the broken overlap once the index is ready. Also compare a component with no analysis (its activities count as gaps) with a “not analysed” row in a component that already has analysis.

### HEMP-06 — Take a gap from outline to a finished screen

Create two outlines. On the first add a section, form element and field, link the element to the gap, and give a navigation element a target in the second outline. Follow the labelled transition in Flow and its terminal list. Attach two wireframe images for different screen states. Reopen each, remove one and check the remaining image and wireframe count. Use Create screen with a writable parent and an archetype. Confirm the builder opens on the generated subscreen, inspect its tagged form and role-play the prototype with sample data.

Before and after Finish, compare the outline, saved links and the story state. With this as the activity's only design, the prototype qualifies as a Functional Wireframe and Finish advances the implemented state. From the element's Form dialog, link a form or transition and remove the link. Check the element reference and tag at the target after each action. Reopen the finished outline through Open in screen builder and compare it with the shell's page action on the running screen. On a disposable copy with the generated file missing, check that the outline identifies the missing screen and offers Create screen again.

### HEMP-07 — Sketch a layout and discuss a derived flow on a board

From Boards → Boards, use Draw sketch on an outline with ordered sections. Follow a shape back to its element. Save the sketch, add an element to the outline and use Add what it lacks. Save again and check the list preview, linked labels and sketch-only coverage on an outline without an image or prototype. From New board, record an interview note. Use Link to on that shape for a story activity and on another for an implementation artifact. Add an image, save and reopen. Follow each shape's Open link, then use Refs on the activity to find the board through its `hemp-drawn` reference. After an outside edit to the drawing, check that the list drops its stale preview until the next Save.

From Story View and from Screen Flow Diagram, use Open as board. Annotate outside a generated frame, change the source and regenerate. Check the updated frame, surviving annotation and source story. Open the saved board in the terminal and read its texts, targets and browser link. In two browser sessions, make competing saves and exercise Download yours and Open theirs. Compare both scenes and the saved file.

### HEMP-08 — Turn a data statement into a field and find its uses

As the architect working in the site, add a statement on a story-flow row and find it again by data concept. From Data model, add a field to an upstream entity through a site extension. Check the modeler opens on the entity, the extension and statement name one another, and the upstream file retains its original bytes. Compare the extension with the Site extensions summary in Implementation → Customization. From Tools → Schema → Entity use Edit in Dev AIDE and follow Designed by back to the statement. Map an outline field and a system interface field to that entity field. From Data Mapping, find both uses under the entity and return to the owning designs. Inspect one missing field and one unloaded package for their distinct explanations.

### HEMP-09 — Describe a process and an interface, then find what was built

Create a Process Outline with a trigger and two steps. Reorder the steps and link its activity. Create a System Interface with format, transport, fields and an activity. Use Built as to link a site service or named ECA rule for the process and a service or REST path for the interface. Compare each saved link with the tag at its target and the field's Maps to usage link. Reopen the service through Tools → Service → Service Detail → Edit in Dev AIDE and follow Designed by from the service editor. Remove one built-for link and verify its tag is removed with it. Try linking to an upstream target the actor cannot write and inspect both files after refusal.

### HEMP-10 — Answer why a screen exists and what a requirement produced

Start at the generated screen's Designed by entry and follow the outline element to its activity and objective. Reverse the journey from the activity in Artifact Search using the Activity kind filter. From the story row and from its outline element, use Trace and check which item the Browser centers. Open Trace from the Browser and read from the farthest requirement through the center to the farthest implementation. Open an intermediate row in the Browser and verify its component, ID and link type. On a bounded result, use the truncation notice and a row to continue. Compare with Refs and the terminal Browser's column headings.

Try an ambiguous name and a stale exact ID. Then inspect a removed item, an unloaded component, a missing target and a missing built-for tag on the separate fixture. Verify the candidate or diagnostic names enough of the item and file to resume the trace.

### HEMP-11 — Hand a reviewed implementation to its expert user

Start a round for the site story and find the activities from its detailed stories. As the analyst mark one functionally supported with a note, a second not supported and a third not applicable. As a second authorized person accept an eligible item. Read back who marked and who accepted it, when, and the starting revision. Filter on mark, acceptance and text. Save a note alone and check the original attribution. Try accepting an unsupported item, return an eligible decision to Undecided, and change a supported mark after acceptance to verify acceptance clears. Start another round, compare the newest state with the story row, and read the earlier round with its original marks.

### HEMP-12 — Carry a scenario into an acceptance spec

Create a High Level Test Scenario from the story, follow a step's activity, edit and reorder the steps and delete/restore one. Save as spec and open the generated acceptance file. Compare step order at first generation, scenario and step tags, and the ignored feature skeletons. Add a step and save again after editing a fixture feature by hand. Check the hand edit survives and the new feature occurs once. Try an unrelated same-name spec and inspect its original contents after refusal. Follow the Overview's Low Level card and distinguish the listed regression specs from the generated acceptance scenario.

### HEMP-13 — Find the activities delivered by a commit

Use a disposable site root with unpublished changes, its local Git remote and two known activities. From Overview, inspect Publish's suggested activities, unmatched files and selection. Publish the chosen changes to that fixture. Inspect the commit message for one full `Activity:` trailer per selected item. From each story row open Commits and compare the repository, short ID, subject and author. Include a row with no matching commit and a commit made outside Dev AIDE with a valid trailer.

Make fresh fixture changes for the list's Publish form and for browser Workspace → Publish. In Workspace, enter a summary, review Activities delivered, deselect one suggestion, and compare the resulting trailers with the checked set. Include a task closing line alongside the activity trailers and verify the matching commit still appears on the story. Compare the review mark and derived state before and after delivery.

### HEMP-14 — Ask Assist to draft a HEMP change for human review

On a disposable story, inspect the interview/check-story suggestions and the role skill they select. Compare the suggested prompt with the role chip that inserts a skill name into the composer. Check Interview on Statements, Analysis on Overlaps and Gaps, Outline and Review on Screen Outline, Data on Data Statements, and Review on Process Outlines, System Interfaces and Implementation Review.

With a configured dev agent, ask for an outline for a specific gap. Follow the proposed element's activity link back to that gap. Check that the proposal names the selected component and activity, inspect the diff, decline it and verify the files, then approve a fresh proposal and reopen the outline. For a Data proposal that adds a field, inspect its link and implementation tag together before approval. For a review prompt, compare the suggested differences with the current round and verify the user's marks. Record the provider prerequisite separately if only the prompt and skill selection can be inspected.

### HEMP-15 — Repair a story from its save warnings

Start from Edit in a disposable site story. Save an activity without an actor and use a system-specific verb such as “submits”. Read the saved-with-problems message, open Text in Workspace and locate each problem's file and line. Look for the book rule from the verb warning and record whether the reviewer can reach it directly. Correct the actor and action, save, and reopen both the story row and Reloads.

Try an idea marked Incorporated with no activity, then link the activity and verify the warning clears. In a separate copy, compare a duplicate ID error with a prose warning and inspect which revision reached disk. In the terminal, use Workspace's Check action and follow a Problems row to the line before correcting it. [Story checks](archive/Dev-HEMP.md#8-story-checks)

### HEMP-16 — Keep a design trace usable after a source change or pull

Use a site service linked from a Process Outline and a board shape. In an editor connected to `moqui lsp`, rename the service and inspect the proposed edits before applying them. Reopen Built as and the board link in Dev AIDE. Both should resolve to the renamed service, whose tag still names the same design.

On a separate fixture, remove a referenced target using Workspace Save and locate the affected link in Problems. Repeat from the original revision with an incoming fast-forward on a local remote. In browser Workspace use Pull → **HEMP links broken** → Show, open the listed source at its line, and repair the link. Compare the terminal Pull message on a fresh copy and the count from Repositories → Pull all in a runtime containing only fixture remotes. Reopen Trace to verify the repaired target. Workspace owns Git synchronization in DEVW-07. [How changes report broken links](archive/Dev-HEMP.md#35-finding-one-from-the-other-h31-h32)

### HEMP-17 — Find the first story and select the right working copy

Start on an instance with no configured site. From the Overview's **Create one in Repositories** link, use the site fixture setup from DEVW-01. Verify the site selected in Settings, open Requirements → Process Story → Find, and locate the template's empty Summary story. Save its first activity and compare its Text file and the site's Overview counts. With a fixture change waiting for restart, locate the restart or rebuild banner on the diagram and list. DEVW-02 and DEVA-14 cover completing that lifecycle. [Site template story](../runtime/components/dev/dev-aide/template/site/hemp/story/Summary.xml)

In the story picker, switch between the loaded component and its worktree copy. Use their distinct sentences to verify which root Edit, Text and Copy to use. Switch to an upstream story as the extender and check the read-only reason. Use the same valid edit as viewer and extender on the site, then inspect both copies. A phase Summary counts the loaded component. Record the root when comparing its counts with worktree rows.

## 5. Existing checks and future verification

| Existing check | What it can corroborate | What the live review still needs |
| --- | --- | --- |
| [HempOps](../runtime/components/dev/dev-aide/test/HempOps.spec.js) | Row operations, pickers, conflict handling, built-for changes, review rounds and spec generation on fixture files. | Recover the selected row after a dialog or refusal. Follow the actual builder/modeler handoff and read back the review as a second person. |
| [HempIndex](../runtime/components/dev/dev-aide/test/HempIndex.spec.js) and [ArtifactBrowser](../runtime/components/dev/dev-aide/test/ArtifactBrowser.spec.js) | Indexed references, trace candidates and Browser sections. | Navigate from code to an activity and back in both Browser views. Read the location of a broken link. |
| [HempBoards](../runtime/components/dev/dev-aide/test/HempBoards.spec.js) | Sketch and story flow data, board links, saves and conflicts. | Inspect actual shapes, links, regenerated frames, conflict recovery and the terminal handoff. |
| [Book](../runtime/components/dev/dev-aide/test/Book.spec.js) and [client page checks](../runtime/components/dev/dev-aide/test/client/pages) | Book links, figures and search, Overview layout data and Browser behavior. | Open contextual help, read the figure on a phone and compare diagram/list counts for the selected component. |
| [Story and link diagnostics](../crates/moqui-devkit/src/hemp/check_tests.rs) and [Overview counts](../runtime/components/dev/dev-aide/src/overview_tests.rs) | Story rules, missing targets and tags, aliases, counts across components and the unbuilt index. | Locate and repair the reported row through Text. Compare the map and list before and after the index is ready. |
| [Language-server rename checks](../crates/moqui-host/src/lsp_tests.rs) | Field renames update HEMP references and respect the upstream editing lock. | Follow the renamed target from Built as and the board. Verify a later broken target can be found and repaired from the pull notice. |
| [Dev agent replay fixtures](../runtime/components/dev/dev-aide/test/agent/replay/dev) | Recorded interview, outline and built-for proposals. | Observe the selected skill and approval flow with the actual provider and actor. |

For later fixes, choose a focused regression for the failed behavior. Full story walks belong in acceptance. Inspecting the generated scenario file is sufficient for HEMP-12. Follow the repository's test policy when a regression or acceptance spec changes. [Verification policy](ui-review-shared-gallery.md#verification-policy-for-later-execution)

## 6. Coverage, findings and running record

| Activity | First live evidence to retain | Status |
| --- | --- | --- |
| HEMP-01 | Browser phases, focus, coverage and book. Terminal list and story agree on the site/upstream split. Coverage → Screen opens the global tree. | Exercised · finding · B05 |
| HEMP-02 | Actor, objectives, statement, idea and experience link to one sentence. Read and Edit retain the hierarchy and paragraph order. | Exercised / partial · B02 |
| HEMP-03 | Edited, copied and transferred rows, added a detail and read it expanded and numbered. Print retained hierarchy and sequence, and time flow used the named period. | Exercised / partial · B02 |
| HEMP-04 | Stale save refused, intended change recovered, destination row and glossary inspected after cross-component copy. | Exercised / partial · B02 |
| HEMP-05 | Gap, partial overlap, no system interaction, named upstream screen and restored description. | Exercised / partial · B02 |
| HEMP-06 | Two outlines, form, field, target, images, generated screen, Preview and Finish. | Exercised / partial · B03 |
| HEMP-07 | Saved a sketch, refreshed Flow while retaining an annotation, and recovered both editors’ scenes after a conflict. | Exercised / partial · B03 |
| HEMP-08 | Statement → upstream entity extension → two mapped consumers → owning interface. Save warning disagreed with the saved field. | Exercised / partial · B03 |
| HEMP-09 | Process steps, interface fields, Built as, unlink and re-link. Success and missing-tag warning appeared together. | Exercised / partial · B03 |
| HEMP-10 | Outline element → Browser → Trace → story activity. Terminal displayed the renamed service on its board. | Exercised / partial · B03, B05 |
| HEMP-11 | Detailed activities, two identities, mark/accept history, note, filters, clearing acceptance and new round. | Exercised / partial · B04 |
| HEMP-12 | Edited and restored steps, generated and extended a spec, refused a name collision. Step-to-activity navigation was missing (HEMP-UI-004, since implemented). | Exercised · finding implemented, recheck · B04 |
| HEMP-13 | Overview, list and Workspace published to a local remote. Verified trailers in commits and activity history. | Exercised / partial · B04 |
| HEMP-14 | Read 11 screen suggestions and inspected the selected skill in the composer. | Exercised / partial · provider required for proposed edits · B04 |
| HEMP-15 | Story warnings named file and line. Workspace stored a duplicate ID. Terminal Check missed two warnings reported by the CLI. | Exercised / partial · B02 |
| HEMP-16 | Examined and applied an LSP rename. Workspace Save, local fast-forward pulls, their diagnostics and repair on a disposable root. | Exercised · see channel-specific outcomes · B05 |
| HEMP-17 | Created a site, found its Summary, compared the first activity with Overview, selected another working copy and checked read-only cues. | Exercised / partial · B04 |

**Findings.** B01 records the two implemented Overview improvements. B02–B05 record six HEMP findings (003–008), all implemented on December 6 at the commits named with each; each awaits a live recheck. The companion checks record one Workspace and one authoring finding, which stay open in their own reviews. Retain the IDs when rechecking each affected activity.

**Batch record.** December 6, 2026 · Source inventory and activity design at `104a293a6`. The second source pass added HEMP-15–17 and the handoffs to existing tools. All 17 activities were pending at that point. For each later batch, record the build, identities, fixture revisions, modes, observed branch outcomes and remaining checks. Link the receipts under `mr-moqui-info/ui-review/`.


### HEMP-B01 — Overview and application navigation

December 6, 2026. Material light in Chrome 158.0.8127.107, demo administrator, fresh loopback runtime with the framework, webroot, tools, basic-comms, dev-aide and example. The setup spec ClientFixtures reported 20 passed, 0 failed. The checkout was at `686778124` and used the existing release binary identified in the receipt. The fixture had no configured site and its artifact index was building. Counts below describe that snapshot.

| Branch | Observed result | Still open |
| --- | --- | --- |
| HEMP-01 · Component and entry points | The dev-aide diagram's Process Story card opened Find in that component. Its 7 stories and 104 activities agreed with the Requirements summary. From the example component, List → Screen Outline reached “Screen Outlines of example”. Requirements → About Requirements opened the Gathering Requirements chapter. | Site/upstream count split, empty component, book search and error recovery, keyboard, dark theme and TUI. |
| HEMP-01 · Phase navigation | All six process sections opened Summary. Each explained the phase and offered artifact links. Boards opened its list directly with New board, Draw sketch and Open a story as a board. The empty set displayed “No boards yet”. The server also logged a missing-directory error from `list#Directory` for `hemp/board`; recheck the empty-set path in HEMP-07. | Compare default destinations with a returning author on a writable site. |
| HEMP-03 · Reading a story | Find → View opened The Story of HEMP as prose with its detailed stories expanded. The selected component and read-only reason remained visible. | Authoring, alternate flows, print and restoration. |

| Finding | Evidence and recommendation | Status |
| --- | --- | --- |
| HEMP-UI-001 · P2 · HEMP-01 | At the initial zoom, **7 of 23** cards fit entirely inside the 1424 × 692 diagram pane at 1440 × 900. At 1920 × 1080, **12 of 23** fit. Screen Outline was below the laptop pane. List provided a working route. Give all six phases a visible entry point before the first pan and retain the book diagram as a reference. | Implemented · rechecked on laptop |
| HEMP-UI-002 · P3 · HEMP-01 | At 390 × 844, the list fit the width but reached **2,757 px** in height. The first Process Story link began at **y=577** below the introduction, setup, picker and index/state messages. Put the component and six expandable phase headings first and open the selected phase in place. | Implemented · rechecked on phone |

**Application structure.** Keep the six book phases in menu order. Give each phase a direct work destination alongside its explanatory Summary, as Boards already does. For example, offer Overlaps and Gaps and Implementation Review directly to returning users. Preserve the component/root on each route, the read-only explanation and the existing About-to-chapter link. Keep Workspace, Repositories, Artifacts, Tasks and Settings together as tools accessible from any phase. Boards serves multiple phases and deserves a persistent entry from both story and design work.

Several artifact names share a screen. On the example map, both Gap Description and Overlap Description opened the same Analysis URL. Functional Wireframe and Screen Outline both opened Outlines. Keep the book's vocabulary and let the chosen card select the relevant rows or panel. Expose Implementation Review on the landing page alongside the test scenarios. In the current diagram the Review destination is accessible through the menu and its Summary.

**Overview proposals.** Each image uses the dev-aide counts above in a 1440 × 900 viewport. These are static layout studies.

| Layout | Best use | Tradeoff |
| --- | --- | --- |
| **Phase grid · recommended default** | All six phase panels end by y=732. The user can open a named artifact or read a coverage line without panning. The same order can become an accordion on a phone. | The exact dependency arrows require another view. |
| **Relationship focus** | Selecting Screen Outline keeps its two inputs and four outputs legible, including the book's dashed connections. Offer the full book diagram here. | It takes another selection to understand a different artifact. |
| **Coverage worklist** | Compare one measurable question per phase and open the owning screen. For example, 83 of 104 gap activities appear in an outline, and 0 of 7 stories have a high level scenario. | Counts say little about how an unfamiliar artifact relates to its neighbors. |

Full-size screenshots, all three layouts and the measured card bounds are in the sibling evidence repository under `ui-review/2026-12-06-dev-aide-hemp/`. The other 15 activities remain pending. No product changes were made in this batch.

### Overview implementation check

The approved phase grid is the landing view. Relationships and Coverage are companion tabs, and Full artifact diagram
opens the original interactive map. All six panels fit at 1440 × 900. At 390 × 844 all six phase headings were visible
before scrolling, and Enter expanded Requirements in place. In the dev-aide fixture, Screen Outline had two joint
inputs and four outputs. Following Data Mapping and returning with Back restored Screen Outline. Coverage showed
7 stories, 104 activities and 25 outlines, and its Data Mapping link preserved the component. The full diagram showed
23 cards and opened the grouped list. The empty framework component showed zero totals and no progress bars.

At the end of B01, the site/upstream split, role checks, terminal and broader workflows were still open. B02–B05 record their subsequent coverage.

### HEMP-B02 — Requirements, story editing and analysis

On the December 6 build `ac88b896c`, the requirements reviewer used the writable `review-req` and `review-destination` fixture components, separate sessions, and the upstream example. Sessions used review.extender and review.peer. The fixtures started at `2fadb93` and `7b5638d` respectively. The application was served on loopback port 18561. The run used Material in Chrome. Evidence is under `mr-moqui-info/ui-review/2026-12-06-dev-aide-hemp-workflows/requirements/`.

| Activity | What happened | Still to verify |
| --- | --- | --- |
| 02 | Created Coordinator, Review Handoff and a conditioned first activity. Linked the business objective, statement, incorporated idea and experience paragraph. The objective backlink named the same sentence. Business Case Read retained distinct general and detailed priorities. Experience Read retained paragraph order. The transferred rows showed the renamed Handoff Owner. | Cancellation after a no-match picker and the protected actor-delete branch. |
| 03–04 | Added a paragraph and alternate flow, generated a detailed story, read the expanded numbered hierarchy and saw the custom Handoff hour in time flow. Two-session stale submission produced a refusal. Reloading allowed the intended edit against the current revision. Copy and move produced destination rows. A cross-component copy saved Courier and its description in the destination glossary as well as the activity. Print opened an HTML print view whose numbered parent and detail rows retained the actors and reading order. | Cycle and unavailable-detail recovery, second-user clipboard isolation, rename aliases across every consumer and rollback of a refused transfer. |
| 05 | Restored a deleted gap description, set a second row to partial overlap and a third to no system interaction. The upstream picker linked Dev AIDE Overview to the analysis. | Least-advanced detail across divergent states, site-target refusal and the broken-overlap state after an upstream removal. |
| 15 | Saving an actorless row beginning with “submits” produced both warnings at line 7. Text opened the correct XML. Marking an unlinked idea Incorporated produced a line-4 warning with the corrective action. The same idea subsequently showed the linked sentence. In Workspace, a duplicate activity ID reached disk and Save returned a duplicate-ID error at line 5 naming line 2. Background Check cleared the error from Problems. Removing the duplicate produced a clean save. | Book-rule link and Reloads after prose repair. Terminal Check produced no Problems row to follow (B05). |

**HEMP-UI-003 · P2 · Cross-file save diagnostics.** Copying Courier warned that the actor was undefined in the destination. The saved destination activity names Courier and its glossary contains the copied description. The same disagreement occurs when linking services and extending an entity in B03. Validate the completed set of changed files before showing a missing-target or missing-tag warning. The two warning screenshots and the corresponding file checks distinguish these messages from the genuine actorless-row warning. **Implemented** in `8146e7e11`: a change set's HEMP checks run once all of its files are written, and a link one file broke is reported only if the index still holds it broken. The host test `a_hemp_change_set_is_checked_once_it_is_written` covers Copy to, Built as, Add to data model and Move to. Live recheck pending.

### HEMP-B03 — Design, boards and trace

The design reviewer used a writable Git copy of `example`, starting at `9907357` with the framework entity available upstream, Material at 1920 × 1080 and the demo administrator on port 18562. Authoring actions landed in the fixture copy. Evidence is under `mr-moqui-info/ui-review/2026-12-06-dev-aide-hemp-workflows/design/`.

| Activity | What happened | Still to verify |
| --- | --- | --- |
| 06 | Created Review Intake and Review Resolution. Resolve intake appeared as the named Flow transition. Added a form, field and activity link. The two wireframe files opened with matching “Empty” and “Populated” contents. Removed one, generated a Gallery subscreen, opened its live Preview and used Finish. The saved outline and form both name the generated implementation. Temporarily moving the generated file made the outline explain its disappearance and offer Create screen again. Restored the file. | State advancement when this is the only design, and form-link removal. |
| 07 | Opened the derived flow as a board. Saved the Review Intake sketch, added Owner note to the outline, used Add what it lacks, and read the new name in the saved preview. Boards showed an empty-state action for an interview board. An empty board directory also produced a server-side missing-directory error on this fixture. An external change cleared the stale sketch thumbnail. After renaming a flow target, regenerating the frame updated its label and preserved the outside annotation. Two editors drew different shapes on IntakeInterview. The second save offered Download yours and Open theirs. The downloaded and saved scenes each retained their distinct shape, and Open theirs cleared the conflict. | Attachment from the free board, following its link through Refs, and regeneration of a story-derived frame. |
| 08 | Entered the new Task statement from an activity and found it by concept. Add to data model opened the modeler with a site extension of `moqui.basic.Enumeration`. Mapped the outline and interface fields to `intakeReviewNote`. Data Mapping showed the uses and reopened Intake exchange. The save announced both a successful extension and a missing field. With two temporary mappings the list distinguished a removed column in a loaded entity (“not in the model”) from an unverifiable field in an unloaded package. | Upstream byte comparison and the Tools → Schema entry. |
| 09 | Edited and reordered two process steps, created a JSON/HTTPS interface, linked their activities and linked each design to a site service. Unlink followed by re-link repeated the warning below. | ECA and REST targets, the upstream write refusal and navigation back from Tools → Service Detail. |
| 10 | Trace on Record intake opened the Browser on the outline element. Trace listed its activity, and selecting the activity recentered the Browser. After the repair in B05, Trace found ReconcileTasks from the renamed service and named the old exact ID in its no-match message. | Continuation of truncated results, ambiguous names and further unloaded-artifact navigation. |

**HEMP-UI-003, reproduced on design writes.** Link with its tag reported that the process link was saved into `service/example/ExampleServices.xml` and that the service had no tag naming the process. Both the outline link and the service tag were present immediately afterwards, and a fresh HEMP check found no missing tag. Unlinking and re-linking reproduced the warning. The interface link and the extension field showed the same symptom. See `process-built-warning.png`, `modeler-extension.png` and `mapping-uses.png`.

**HEMP-UI-008 · P3 · Empty Boards logs an error.** On a new site, Boards offers the correct creation actions. When the optional `hemp/board` directory does not yet exist, opening that page also logs an error from `WorkspaceServices.list#Directory`. This occurred in B01 and B03. Handle the absent directory as an empty board set so a normal first visit leaves a clean server log. **Implemented** in `b9a304000`: `list#Directory` takes `missingOk`, which Boards uses. Live recheck pending.

### HEMP-B04 — Review, delivery and site setup

The delivery reviewer started with no site, created `delivery-site`, restarted the disposable runtime and used a local Git remote on port 18563. The named extender and a second authorized reviewer worked on the same detailed story. The view-only and upstream checks used separate contexts. Evidence is under `mr-moqui-info/ui-review/2026-12-06-dev-aide-hemp-workflows/delivery/`.

| Activity | What happened | Still to verify |
| --- | --- | --- |
| 11 | The first round named its starting revision and included the detail story. The extender marked three activities with distinct outcomes. The second reviewer accepted a supported item. A note-only edit, return to Undecided, filtering and changing a mark after acceptance were exercised. The second round retained the earlier marks and attribution. | A separate expert-user identity with only the intended grants, and an explicit unsupported-item acceptance refusal. |
| 12 | Reordered steps, deleted and restored one, then generated an acceptance spec with three ignored features. Saving again after a fourth step kept the earlier features and the handwritten fixture assertion. The fourth feature appeared once in the saved file. An unrelated existing filename was refused. The generated file opened in Workspace. The Low Level entry explained which specs are regression and which acceptance. | See HEMP-UI-004 for the link from the step to the story row. |
| 13 | Overview, grouped-list Publish and Workspace each reached the local remote. Commits `c8ecb09` and `d0edf8a` carried the two selected activity trailers. Workspace commit `58328fe` carried the one retained activity and task DLV-17. History also found a fixture commit made outside Dev AIDE with a closing line and an activity trailer. | Zero-match history and a before/after comparison of the unchanged review mark. |
| 14 | Eleven prompts were inspected across story, statement, analysis, outline, data, process, interface and implementation review screens. The Interview chip populated the composer. | The fixture had no configured review provider. Proposal content, decline, approval, tags and effects on marks remain unverified. |
| 17 | Settings named the new site. The empty Summary accepted its first activity as an extender. Text opened the site file, and Coverage showed one story and one activity. The diagram and list showed the restart banner. The viewer saw the site as read only, the extender saw the upstream reason, and the story picker opened the alternate worktree. | Compare Copy to and Text from the alternate worktree after the same valid edit. |

**HEMP-UI-004 · P2 · Scenario steps.** A step’s Tests cell names the activity and the Activities dialog offers Link and Remove. Neither opens the referenced story row. A reviewer has to leave the scenario and find the sentence again. Add a link to the referenced story and activity on the step while keeping membership editing available. **Implemented** in `2123be393`: a step that tests one activity links its Tests cell to the story editor narrowed to that activity (`onlyActivity`), and each Activities dialog row has Open. Live recheck pending.

### HEMP-B05 — Overview, book and change diagnostics

The Overview and Workspace checks used a disposable `review-hub` site, the upstream `example` story, and named view and extend accounts. Browser checks used Material in Chrome 158. Standard HTML also rendered the selected site’s Actor Definitions and Requirement Statements forms with their empty-state guidance. The terminal used the grouped Overview and Workspace at 132 × 44. The rename and incoming changes used a separate fixture Git root and a file-only remote. The evidence directory is `mr-moqui-info/ui-review/2026-12-06-dev-aide-hemp-workflows/overview/`.

| Activity | Observed result |
| --- | --- |
| 01 · Phases and layout | One site Summary activity linked to an upstream detail with ten activities. Phases, Requirements, the full diagram and the grouped terminal list agreed on two stories and eleven activities. Terminal Find opened the upstream story as read only. All six phase summaries opened. At 1920 × 1080, 1280 × 800 and 390 × 844, all six headings fit the opening viewport in light and dark themes. At phone width the sixth began at y=598 and all three tabs fit horizontally. Muted artifact counts sampled at 6.19:1 in light and 6.29:1 in dark. |
| 01 · Relationships and full diagram | The component picker worked in all three tabs. Arrow keys and Enter switched views. Following the dashed relationship from Screen Outline to Screen Flow Diagram updated focus. Back and the copied URL restored the selected view and focus. Screen Outline showed two joint inputs and four outputs. The full diagram retained 23 cards, 36 arrows including nine dashed, one AND join and five maker roles. Keyboard actions from Process Story opened its artifact or book chapter. |
| 01 · Coverage and book | The six rows showed 0/11 activities linked to an objective, 0/11 without analysis, 5/11 gap activities covered by an outline, four unmapped fields, 0/1 finished screens and 0/2 stories with a scenario. The empty framework component offered a first story. After indexing, the site displayed zero entities/extensions and zero data files, and Search found the upstream detail. Five Coverage links opened in the visible component context. The Screen link opened the global builder (DEVA-UI-004). Three book-only cards opened their sections. The HEMP figure rendered, “role playing” found seven lines, and a no-match search and unavailable chapter offered a way back. Terminal book search also returned matching lines. |
| 15 · Terminal warnings | The local terminal’s File → Check on `hemp/story/ReviewWarning.xml` reported “No problems”. On the same saved bytes, `moqui check --hemp` reported an actorless activity and the system-specific verb “submits”, both at line 2. The browser story editor had already shown warnings for this combination in B02. |
| 16 · Rename | Inspected the LSP rename preview and applied four edits in three files. The service definition, its caller, process link (line 3) and board link (line 12) changed from `reconcileHempFixture#Tasks` to `auditHempFixture#Tasks`. Built as and the terminal board showed the new service. Its HEMP tag still named ReconcileTasks. |
| 16 · Save, pull and repair | Removing the target through browser Workspace Save reloaded the service and briefly showed two warnings. A background Check cleared them within 1.5 seconds. Neither row named or opened the referring file. Restored the target, then fast-forwarded to an incoming removal. Browser Pull reported two broken HEMP links. Show opened the board at line 12 and listed the process at line 3. A fresh local terminal Pull named the same two files and lines. Repositories → Pull all counted two and skipped the fixture root without a remote. After restoring the service, Trace again reached ReconcileTasks. |

**HEMP-UI-005 · P3 · View-only Publish.** With one changed site file, the viewer could open Publish 1. The confirmation explained that offering activities required the extend tier and still offered Publish. The reviewer cancelled. Gate the entry point on the publish capability and show the read-only reason there. This check establishes the misleading affordance only. **Implemented** in `dd3c67c4e`: below the extend tier the Overview, its list and the Publish dialog show the reason instead of Publish. Live recheck pending.

**HEMP-UI-006 · P2 · Background Check clears Workspace save diagnostics.** The Save response returned two broken-link warnings. Problems showed line 12 and line 3 with no source filename or link. The subsequent Check returned zero problems, and both rows disappeared within 1.5 seconds while the sources still referenced the missing service. The same sequence erased a duplicate-ID error on a saved story. Preserve applicable save diagnostics across background checks and offer the same file-and-line navigation as Pull → Show. See `overview/workspace-save.json`. **Implemented** in `242ce688d`: `check#File` runs the HEMP checks; a save's problems about other files stay beside the lint's until the next save; and a Problems row names its file and opens it at the line. Live recheck pending.

**HEMP-UI-007 · P2 · Terminal Check misses HEMP diagnostics.** File → Check reported a clean story on the same file for which the CLI identified two warnings. Include the HEMP checks for a story file and let the reviewer select a warning to open its line. **Implemented** in `242ce688d`, with HEMP-UI-006. The terminal's Problems rows name another file and their line opens it. Live recheck pending.

**Companion findings.** Repositories can give the site badge to the wrong root when tracking-branch and site ownership differ. Coverage → Screen loses the visible component context in the global screen builder. Repository operations and authoring handoffs have separate receipts. [Workspace review](ui-review-dev-aide-workspace.md#december-6-companion-check--hemp-delivery) · [Authoring review](ui-review-dev-aide-authoring.md#december-6-companion-check--hemp-design-handoffs)

## 7. Decisions

- Count a handoff when the reviewer opens the intended item and checks its identity in the receiving tool. Keep general Workspace, Git and guided-editor findings with their owning review.
- Use the same activity reference across analysis, design, trace, review and delivery so disagreement between surfaces can be reproduced. Preserve its pre-review state until the trace has been examined.
- Keep source inspection, live results and attempted branches with missing prerequisites distinct in the ledger. Record each result against the build on which it was observed.
