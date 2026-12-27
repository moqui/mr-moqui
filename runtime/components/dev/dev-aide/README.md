# Dev AIDE

The assisted IDE of mr-moqui, at `/qapps/dev` on a dev instance: the Workspace (roots, the editor, git, live reload),
the artifact index and Browser, the entity modeler, the service writer and ECA rules, the screen builder, tasks and
group servers, and Dev Assist. How to use it is in the guide,
[docs/tools/Dev-AIDE.md](../../../../docs/tools/Dev-AIDE.md); the design and its build record are in
[plans/archive/design-dev-aide.md](../../../../plans/archive/design-dev-aide.md).

It gives its users code execution as the server's OS user, so it loads only when `instance@purpose` is dev
(`runtime/components/dev` is a dev-only component directory, and its `component.xml` says `purpose="dev"`). Its Rust
crate is linked into the builds with the `devtools` feature: Maximal (the default) and Debug, and Lite built with
`--features devtools`. Run it with `./moq run` on a dev runtime and open `https://localhost:8443/qapps/dev`.

What is here:

- `src/`: the crate: the workspace files and their confinement (`confine.rs`), the git layer (`git.rs`, `vcs.rs`), the
  views' services, the data load, hosted roots, Run locally, the container runs it shares with agents' specs
  (`container_run/`), worktrees, the group server client (`hosting/`), the
  dev agent's tools (`agent/`), and the HEMP services (`hemp/`, `HempServices.xml`: reading a component's `hemp/` set,
  the story editor's operations, a drag's place in an ordered list (`hemp/place/`), the activity clipboard, links, Rename and
  Move, the Existing System's overlaps and
  gaps, and each activity's derived state in `hemp/state.rs`, which the story rows and the Overview share; Technical
  Design's data statements with Add to data model, data mapping, process outlines and system interfaces, and the
  built-for link written with its tag in one change set, `hemp/built.rs`; the pins of the links to activities,
  `hemp/pins.rs`, the links that are changed since, `hemp/changed.rs`, and the last results of a test scenario's
  steps, `hemp/results.rs`; and over `HempArtifactServices.xml` the graphic
  designs, the deployment and migration plans and the pages of the end user documentation, `hemp/graphic.rs`,
  `hemp/deployment.rs`, `hemp/documentation.rs`; plans/archive/Dev-HEMP.md §3.3, §3.4, §3.6, §5,
  §7.1, §7.3, §7.4).
- `service/org/moqui/devaide/`: the services, and `GuidedEdit.js` and `GuidedOps.js` for the terminal's guided editors.
- `screen/DevAide/`: the screens, their menu the HEMP process
  ([plans/archive/Dev-HEMP.md §4](../../../../plans/archive/Dev-HEMP.md#4-the-menu-by-process)): Overview (the default), Requirements
  (Business Case, Process Story, Actor Definition, Requirement Statement, Experience Story: `screen/DevAide/Requirements/`
  over the HEMP services, with `template/HempParts.xml`, `template/HempTransitions.xml` and
  `service/org/moqui/devaide/HempScreens.js`), Existing System (Overlaps and Gaps), User Interface Design, Technical Design (Data Statement, Data Model, Data Mapping, Initial Data, Process Outline, System Interface:
  `screen/DevAide/TechnicalDesign/` with `template/HempTechnical.xml`), Implementation (Screen, Service &
  API, ECA Rule, Customization, End User Documentation, Deployment and Migration Plan), Review (Implementation Review, Test Scenario: `screen/DevAide/Review/`) and Boards (the component's boards and layout sketches and the board editor,
  `screen/DevAide/Boards/` over `service/org/moqui/devaide/Boards.js` and `BoardServices.xml`), then Workspace, Repositories, Artifacts, Tasks and Settings, then
  Book. A phase's page (`template/HempParts.xml`) and the Overview read `service/org/moqui/devaide/Hemp.js`; the
  Overview offers Phases, Relationships, Coverage and the full book diagram (`Overview.qvue`). Its terminal list
  (`OverviewList.xml`) and browser views use the same counts from
  `src/overview.rs`.
  `screen/devstatic/`: the browser client of the Workspace and its views.
- `book/`: the HEMP book, a Markdown file per chapter with its figures ([book/README.md](book/README.md)), which the
  Book screen shows (`screen/DevAide/Book.xml`, read through `service/org/moqui/devaide/Book.js`).
- `hemp/`: Dev AIDE's own HEMP set ([plans/archive/Dev-HEMP.md H22](../../../../plans/archive/Dev-HEMP.md#0-decisions)): a
  summary story of developing a site (`story/DevelopSite.xml`) with a detailed story for each activity, among them the
  HEMP process (`story/HempProcess.xml`, the book's chapter 2), the roles, business case and requirements, an outline of
  each task area's screens, process outlines of the services more than one screen uses (`process/`), the group server
  and task source interfaces, and the data statements; the screens, services, entities and Rust modules carry `hemp:`
  tags. Check it with
  `moqui check --hemp runtime/components/dev/dev-aide`.
- `entity/`, `data/` (access, the dev agent, the worktree sweep job), `skill/` (the dev agent's skills and recipes,
  and its HEMP role skills `hemp-*.md`, [plans/archive/Dev-HEMP.md §10](../../../../plans/archive/Dev-HEMP.md#10-agents)),
  `template/site` (the Site template; the other kinds are `runtime/components/dev/template`).
- **Libraries** in Screen and Service & API lists the active edit component's exports. Use on this screen stages the qvt
  declaration in the same buffer as other edits; for a server library, copy the module call into an action. A
  full-tier editor of the component can search npm, choose a release and target, review the lock, notices and bundle
  sizes, and apply them. The dev instance needs the
  [build prerequisites](../../../../docs/Build-Test.md#add-a-component-library).

## Tests

See [the two suites](../../../../docs/Build-Test.md#the-two-suites). The regression suite:

- `./moq test dev-aide`: the screens, the Workspace's terminal form on a scratch root, the docs, the terminal's guided
  editors against a throw-away root, the HEMP operations on a throw-away root and one render of the story editor (`HempOps`), the Boards' Draw sketch and
  story flow as data, a board's save and its conflict, and one render of the list and of the board editor's terminal
  form (`HempBoards`), the last results of a scenario's steps (`SpecResults`), the three-way data load, a hosted root on a scratch repository, Replace, the
  editor settings, the task apps added in Settings, the rule fixtures, the push contexts, the book's links (the
  sections the skills name among them) and the Book screen, and that each transition names its HTTP method and a GET writes
  nothing (`TransitionMethods`).
- `cargo test -p dev-aide`: confinement, the git parsers, the Overview's counts on fixture sets, the Browser's sections and its
  sides by flow (`--lib browser`), the edit buffers, the data load, the
  local runs, the worktrees, and the HEMP operations on texts (`cargo test -p dev-aide --lib hemp`). The opt-in runs on a real engine
  (`MOQUI_CI_DOCKER_SOCKET=/run/user/1000/podman/podman.sock cargo test -p dev-aide --lib in_a_real -- --ignored`) need
  Podman or Docker, for an agent's runs the image of `podman/build.sh --agent-image`, and for its specs a built `moqui`
  (`MOQUI_AGENT_MOQUI=$PWD/target/debug/moqui`). `in_a_real_engine_this_checkout_is_built` builds this checkout as an agent does, with
  the image of `--agent-image --rust`: six minutes and 17 GB of the engine's disk, which it gives back.
- `moqui test-client runtime/components/dev/dev-aide --offline`: the client in headless Chromium. `test/vectors/` are
  the visual views' operations, which the page tests make and the crate's tests apply
  (`MOQUI_REGENERATE_VECTORS=1 cargo test -p dev-aide` writes their outlines and texts again).
- `cargo test -p moqui-host --test it devaide`: saves, the lock and tiers, git and Publish on scratch repositories, an
  entity save's relink, a docs export; `devaide_group` runs the instance as its own group server (Connect, the scoped
  keys, merge requests, review threads, statuses, the agreement, the `hosting` tool, worktrees, local jobs); `landing`
  has an agent's worktrees from their making to their landing, and a clean build from the card with its containers stood in for.

The Chromium smokes are acceptance tests (`./moq accept-all`), each run alone with
`cargo test -p moqui-host --test gate3_browser <name>`: `the_workspace`, `the_artifact_browser`, `the_entity_modeler`,
`the_screen_builder`, `the_service_writer`, `a_dev_agent_change_set`, `a_group_server_merge_request`,
`an_assist_session_worktree` and `the_workspace_editor_features`. The dev agent's evaluation tasks run with
`moqui test dev-aide --agents --replay runtime/components/dev/dev-aide/test/agent/replay`. The labelled acts that say whether a model
may judge in Auto-approve are in `test/agent/auto-approve/`
([Build-Test](../../../../docs/Build-Test.md#the-judge-of-auto-approve)).
