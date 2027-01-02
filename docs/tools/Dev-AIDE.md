# Dev AIDE

The Dev AIDE (assisted IDE) is the `/qapps` app for changing and creating Moqui components while the server runs them:
a workspace of the components' repositories with an editor, git and live reload; an artifact index with search and a
browser; an entity modeler; a service writer with a logic composer and ECA rule tools; a screen builder; a task panel;
and Dev Assist, the dev agent, with tools for all of it. It is at `/qapps/dev` (menu Dev AIDE) on a dev instance. The
design and its build record are in [plans/archive/design-dev-aide.md](../../plans/archive/design-dev-aide.md).

The code: the component `runtime/components/dev/dev-aide` (its crate in `src/`, services in
`service/org/moqui/devaide/`, screens in `screen/DevAide/`, the browser client in `screen/devstatic/`, the dev agent's
skills in `skill/`), and the framework's development kit in `crates/moqui-devkit/src/` (the artifact index, the
reference rules, reload, the watcher, the schema digest). The command-line tools are in `crates/moqui-host/src/`
(`devtools_cmd.rs`, `lsp.rs`). What it may reach, and how each write is checked, is in
[Attack-Surface-Dev](../security/Attack-Surface-Dev.md#dev-aide).

## Loading and access

The Dev AIDE gives its users code execution as the server's OS user, so it loads only on a dev instance
(`instance@purpose` dev). `runtime/components/components.xml` lists `runtime/components/dev` as a set with
`purpose="dev"`, and the component's own `component.xml` says `purpose="dev"`; on any other purpose each is left out
with a WARN naming the mark that left it out. The dev conf keeps a dev server on 127.0.0.1 (open
`https://localhost:8443`); leave it there unless it is a team dev server (below), which sets its own address
(`moqui_conf__webapp_list__webapp__WEBROOT__http_bind`).

Its Rust crate is in the builds with the `devtools` feature: Maximal (the default `./moq build`) and Debug, and Lite
built with `./moq build --lite -- --features devtools` ([Build-Test, Packages](../Build-Test.md#packages)). In another
build the screens load and the services answer that they are not built in.

**Tiers.** Every Dev AIDE service and dev tool checks one of three permissions (`data/DevAideSecurityData.xml`):

| Permission | Who has it | What it allows |
| --- | --- | --- |
| `DEV_AIDE_VIEW` | | Browse, search and read files; Try in sim of saved services |
| `DEV_AIDE_EXTEND` | `DEV_AIDE_EXTENDERS` | Everything of view, and writes inside the site components only, additive DDL only, Publish to the site's remote, Try over unsaved text and its trace |
| `DEV_AIDE` | `ADMIN`, `DEV_AIDE_USERS` | Everything: upstream edits with the toggle on, destructive DDL, every git command, the conf, Rebuild, Convert |

An agent works with its user's tier. A request signed in by a header (an API key) reads, and never writes, connects
or comments.

**Developed here.** Every repository the instance finds is one it develops: its components are written in place by
the full tier, with no switch to turn on, no fork in `moqui check`, opened in place by the screen and entity views,
shown "developed here" in the lists, and side `developed` in the agent's `project`. Nothing is set up first. Settings ›
Roots › Developed here unticked for a root makes its components *upstream* (below), for a customized instance that takes
an app's releases as they come. The conf's `dev-aide@developed-default="false"` makes every root upstream until it is
ticked, and is how a shared server (`dev-aide@shared`) starts. The extend tier writes only in the site components and in
roots ticked where they were not: neither the default nor saving a root's row with the box as the default has it widens it. A component developed here counts as the instance's own work as a
site component does: the Overview opens on one when no site component is set, follows its stories' detail links into
other components and counts none of its parts upstream, and a set may be started in one. They are not site components: an
extension of another, upstream component still goes to the site component.

**The site component.** Settings › Site components names the components the site owns, the first the default target of
an extension (the conf's `dev-aide@site-component`). An *upstream* component, one in a root not developed here, is
shown, searchable and read only, with a lock chip, and every gesture that adds something to it writes an extension in the
site component: an `extend-entity` for a field or relationship, a `screen-extend` for a form field, a list column or a widget
at a named anchor, a new SECA or EECA file for a rule on an upstream service or entity. When there is none the Overview
says "No site component yet", and Repositories has Create site component. Settings › Upstream components › Allow editing
upstream components turns the lock off for the full tier, for working on the framework or an app itself; while it is on,
`moqui check` still reports an in-place edit of an upstream component as a problem.

## The menu

The menu is the HEMP process of [the book](../../runtime/components/dev/dev-aide/book/README.md) in the component
([Dev-HEMP §4](../../plans/archive/Dev-HEMP.md#4-the-menu-by-process)), then the tools, then the Book:

| Menu | Path (`/qapps/dev/...`) | What |
| --- | --- | --- |
| **Overview** (the default) | `Overview` | Six process phases, artifact relationships and coverage for one component. Links to the full book diagram, Boards and Book. Component picker, Publish and restart controls. The terminal opens the grouped list in `OverviewList`. |
| **Requirements** | `Requirements` | Its page (`Summary`), Business Case (`Requirements/BusinessCase`), Process Story (`Requirements/Stories`: Find, Edit, View), Actor Definition (`Requirements/Actors`), Requirement Statement (`Requirements/Statements`, with the Ideas to Incorporate) and Experience Story (`Requirements/Experience`) |
| **Existing System** | `ExistingSystem` | Its page (`Summary`) and Overlaps and Gaps (`ExistingSystem/Analysis`): a story's activities with their Overlap and Gap Descriptions and state ([Existing System](#existing-system)) |
| **User Interface Design** | `UiDesign` | Its page (`Summary`), Screen Outline (`UiDesign/Outlines`: the outlines with Create screen, Finish and attached images), Screen Flow Diagram (`UiDesign/Flow`) and Graphic Design (`UiDesign/GraphicDesign`: style rules and mockups) ([User Interface Design](#user-interface-design)) |
| **Technical Design** | `TechnicalDesign` | Its page (`Summary`), Data Statement (`TechnicalDesign/DataStatements`), Data Model (`TechnicalDesign/DataModel`, the entity modeler), Data Mapping (`TechnicalDesign/DataMapping`), Initial Data (`TechnicalDesign/InitialData`, the data files), Process Outline (`TechnicalDesign/ProcessOutlines`) and System Interface (`TechnicalDesign/SystemInterfaces`) ([Technical Design](#technical-design)) |
| **Implementation** | `Implementation` | Its page (`Summary`), Screen (`Implementation/Screens`, the screen builder), Service & API (`Implementation/Services`, the service writer), ECA Rule (`Implementation/Rules`), Customization (`Implementation/Customizations`), End User Documentation (`Implementation/Documentation`) and Deployment and Migration Plan (`Implementation/Deployment`) ([Business Implementation](#business-implementation)) |
| **Review** | `Review` | Its page (`Summary`), Implementation Review (`Review/Implementation`) and Test Scenario (`Review/TestScenarios`: the High Level Test Scenarios, and the component's specs below them) ([Review](#review)) |
| **Boards** | `Boards` | Its page (`Summary`), the component's boards and layout sketches (`Boards/List`) and the board editor (`Boards/Board`) ([Boards](#boards)) |
| Workspace, Repositories, Artifacts, Tasks, Settings | `Workspace`, `Repositories`, `Artifacts`, `Tasks`, `Settings` | The tools |
| **Book** | `Book` | The HEMP book, a chapter a page, in English, Chinese or both (`?lang=`) |

The Book shows a chapter in English, in Chinese or both, a paragraph of each (`?lang=en`, `?lang=zh` or `?lang=both`;
with none, both for a user whose locale is Chinese and English for everyone else): each chapter has its Chinese text beside it, `book/<chapter>.zh.md`, and the English file is the one the book is
and the dev agent's skills read. The two are kept block for block alike; a block the two share word for word is printed
once in the both view. `book/TRANSLATION.md` has the conventions and the glossary (`./moq test dev-aide --spec Book`
checks them). To the right of the chapter, On this page lists that chapter's headings below its title, and choosing
one scrolls the page to it. On a wide page the chapter list and On this page stay in view while the chapter scrolls.

A phase's page quotes the high-level activity chapter 2 of the book gives it, says who does it, lists its artifacts
(each linking its screen where Dev AIDE has one, with its count and coverage line for the component picked, the
Overview's; a worktree's set counts as its component) and links its chapter in the Book (About). The phases and their
artifacts are one table,
`service/org/moqui/devaide/Hemp.js`, which the pages and the Overview read.

Dev AIDE and the framework's components have HEMP sets of their own, each in the component's `hemp/`: what is built
there, why, and for whom, linked both ways to the screens, services and entities by their tags. Pick a component in the
Overview to see its set, start from its summary story, and check it with `moqui check --hemp <component directory>`.

| Component | Summary story | What the set describes |
| --- | --- | --- |
| `dev-aide` | `DevelopSite`, with the HEMP process (`HempProcess`, the book's chapter 2) as one of its activities | Dev AIDE's screens and services |
| `framework` | `RunApplications` | What the server does through services, jobs and protocols, the interfaces to other systems, and the data statements of the entities; its only screens are those of its emails, so its activities are designed in the other sets too |
| `tools` | `AdministerAndObserve` | System, Tools, Dashboards and Maps |
| `basic-comms` | `Communicate` | Comms |
| `webroot` | `UseApplications` | Sign-in, the page around the applications, the Assist drawer, the terminal |
| `agent-code`, `demo` | `CodeWithAgents`, `TryDemo` | What is built of Agent Code; what a public demo takes away |
| `mr-mantle` | `RunOrganization` | The business processes of a common company with their actors, and what the services, rules and entities do for them |
| `mr-marble`, `mr-boss` | `RunBusiness`, `RunSuite` | The screens of Marble ERP and of BOSS's apps, which design Mantle's activities |
| `mr-pass` | `UsePublicSite` | The public pages for visitors, members, customers and suppliers |

A story of an application may link to the framework's and to Mantle's; those never link up to an application's, and Marble,
BOSS and PASS do not link to one another. An activity of business in general belongs in Mantle's set.

The packages for a server carry the sets ([Run-Deploy](../Run-Deploy.md)), and an application may read the process
stories in them there, without Dev AIDE: `org.moqui.hemp.StoryServices` `find#Stories` and `get#Story`, for a user with the
permission `HEMP_STORY_VIEW`. Insights makes a flow map from one (**Maps**, **New from a process story**). Such a map is a
copy: it names the story, and nothing here links to it or changes it. A story that a map can be made of has at most 12
actors who come first in an activity and 100 activities; tell more in detailed stories.

### The Overview

**Phases** opens with six panels in menu order. Each links to the phase summary and its working screens, including
Implementation Review. Review's says what the last runs of the test scenarios' steps came to, when there is one ([The
results of the specs](#the-results-of-the-specs)). A panel expands in place on a phone. **Relationships** (`?view=relationships`) opens on Screen
Outline. Select an input or output to follow a connection, or use Focus to jump to any artifact. The view reads the
same arrows, dashes and joint inputs as the full diagram. **Coverage** (`?view=coverage`) shows the component totals,
activity states and one measure for each phase, with links to their owning screens. Progress bars show a proportion
when the total is positive. Counts that depend on the index show their pending state.

**Full artifact diagram** (`?view=diagram`) draws the book's artifact diagram on a pan-and-zoom layer: Requirements top
left, the Gap and Overlap Descriptions to its right, Design below right, Implementation below left, Business
Implementation under it, Test Definition at the bottom and the role legend top right, with the book's arrows, dashed
where the book dashes them. Each card is in its role's colours and carries the role's short form, which the legend
spells out; it shows the artifact's count and one coverage line, and opens the artifact's screen. Its List link opens
`OverviewList.xml`, the list twin the terminal shows: a heading per group and a row per card with its count, coverage,
split by component, maker and About. See the [Overview design](../../plans/archive/Dev-HEMP.md#6-overview-and-trace).

Every view reads one answer, the `overview` transition of `Overview.xml`: the counts, `Hemp.js`'s phases (with each
phase's roles) and the diagram's groups, and the activity states' colours, which the Overlaps and Gaps chips share. In
`screen/devstatic/DevAide.js`, `pure.hempMap` holds the diagram's fixed places (checked by the client spec), and
`pure.hempConnections` (one hop of its arrows, through the AND gate) and `pure.hempMeasures` (a measure a phase) are
Relationships' and Coverage's, tested with the url helper `pure.overviewUrl` in `test/client/pages/DevAide.page.js`.
The diagram's own script, `m-pan-zoom`, loads only when the diagram is shown.

The counts are one call, `OverviewServices.get#HempOverview` (`src/overview.rs`, view tier), for the component picked
(the site component by default; the picker offers the components with a `hemp/` set). It reads the component's `hemp/`
files directly, so a worktree's set is counted as it is on disk, and asks the artifact index only what is built:
whether a design's `implements`, `prototype` and `spec` links name an artifact that is there, and how many entities and
extensions, services, data files and specs the component has. For a site component the counts follow its stories'
`detail` links into other components, upstream ones included, counting there only the stories reached and the items
that name their activities, and every card says so ("41 activities, 12 upstream", and the split by component in the
list). The overlap and gap cards count each activity's own analysis by the rule of the derived state
([Existing System](#existing-system)): a component with no analysis counts every activity as a gap, and an activity
that several analysis items name counts as the partial overlap, else the gap, else the overlap. The list also gives the
counted activities by their derived state ("3 gap, 2 designed, 1 overlap"), the state a story's rows show. One with no
`hemp/` set shows zeros and "start with a Process Story". While the index is being built, the designs' links count as
written and the index's own counts wait. A card with links that are [changed since](#changed-since) says how many
beside its count ("3 links changed since"; the Process Story's, the activities with such a link), and Coverage and the
list the total with the reviews'.

| Card | Count | Coverage line |
| --- | --- | --- |
| Business Case | objectives | activities linked to an objective |
| Requirement Statement | statements | ideas not yet incorporated |
| Experience Story | stories | |
| Process Story | stories and activities | activities without an actor definition |
| Actor Definition | actors | |
| Overlap Description, Gap Description | the activities of each (a partial overlap is an overlap) | activities not analysed |
| Screen Outline | outlines | gap activities (a gap or a partial overlap) an outline element names |
| Functional Wireframe | outlines with a prototype the index has, or an image beside them | outlines with only a layout sketch |
| Screen Flow Diagram | its transitions, the outlines' `target` links | |
| Graphic Design | graphic designs and style rules | outlines a graphic design is for |
| Data Statement | statements | statements with something made for them in the model |
| Data Model | the component's entities and extensions (index) | |
| Data Mapping | outline and interface fields mapped | fields without a mapping |
| Initial Data | the component's data files (index) | |
| Process Outline, System Interface | of each | those with a service |
| Screen | outlines with a finished screen | |
| Service & API | the component's services (index) | |
| End User Documentation | pages a story or an outline links (`documents`), each page once | stories and outlines with a page |
| Deployment and Migration Plan | plans and cut-over steps | migration items with a service or a data file the index has |
| High Level Test Scenario | scenarios | stories with one, and what the last runs of the steps came to ([The results of the specs](#the-results-of-the-specs)) |
| Low Level (Task) Test Scenario | the component's regression specs, `test/` and `test/client/` (index) | |

### Requirements

The Requirements screens ([Dev-HEMP §5](../../plans/archive/Dev-HEMP.md#5-coarchys-screens-in-dev-aide); how each is used is
chapter 3 of [the book](../../runtime/components/dev/dev-aide/book/Gathering-Requirements.md)) are XML screens, form-lists
and dialogs, the same in the browser and the terminal, over `HempServices` (`src/hemp/`): one operation a submit, each
through the save pipeline, so a write has the audit, the lock, the problems and the reload log every save has. Each has
the component picker (the site component by default; `get#HempComponents`), the file it edits with Text (the Workspace
at that file), read only and why for an upstream set the user may not write, and one help link named for its artifact
that opens its section of the book in a dialog with Open in Book (`template/HempParts.xml` HempHead and HempLinks,
`template/HempTransitions.xml` for the pickers and the link writes, `service/org/moqui/devaide/HempScreens.js` for what
the screens make of the answers).

- **Process Story › Find**: the tree of the component's summary and detailed stories to any depth, across components
  (`get#HempStoryTree`), a story not there, not loaded, shown above or in a loop marked; New story (a story or a time
  flow).
- **Process Story › Edit**, the story editor: the rows of `get#HempStory`, each activity's actors, condition, action and
  phase edited in its row and saved with no dialog, a new one in the last row (a sentence typed whole in its action,
  with no actor picked, gives the actors and the condition too, and a message names the actors: `Boards.js` `wordsOf`),
  and the pages that document it (their links are made in Documentation); Move up and down; in a row's More, Add below
  and Alternate flow (`Edit/AddActivity`), Paragraph below, Paste below, the detailed story (`Edit/Detail`, any story of
  any component or a new one; a loop is refused, the refusal naming it) and the objectives the activity serves
  (`Edit/Objectives`, `set#HempActivityObjectives`); the selected rows Cut, Copy, Copy to, Move to (another story or
  component), Make a detailed story (`split#HempActivities`; its title is the high-level activity, done by the actors of
  the activities, or by those of them it begins with where it is a sentence) and Delete; the clipboard's contents; the
  deleted activities with Restore; filters on actor and text (and the state and the links changed since, where there are
  any); a time flow's period column, Add period and Remove period; a Commits column with the commits that deliver each
  activity (`Edit/Commits`, `VcsServices.get#ActivityCommits`): every root's commits whose message has the line
  `Activity: <the activity>`, whoever made them, read by whole line from at most 2000 commits of each root's HEAD, once
  per HEAD. A commit is a list on the row: the trace never walks it and it changes no state. Every write passes the
  story's hash as read, so a story saved by another first is refused ("changed since it was read; reload") and the page
  shows it again. Rename, in the story's More (`move#HempFile`), gives the file a new name and rewrites every link and
  tag that names the story or its activities, in the HEMP files and boards of the sets in scope and in the tags of what
  was built, in one change set; the story keeps its old name as its alias (`was`), so a link not rewritten resolves with
  a warning. Move to and Make a detailed story rewrite the links of the activities they move the same way.

  The rows have two more views beside the list, with the filters off to move anything. The **tree** has the activities of a
  period under it and those of an alternate flow under the activity they follow; a row is dragged to its place, or moved
  with Alt and an arrow key ([A drag's place](#a-drags-place)). The **lanes** (`view-lanes`,
  [Qvt-Client](../ui/Qvt-Client.md)) have a lane for each first actor, those of other components too, and each activity as a
  step with its number and action (a link to its detailed story), its condition, the actors it is done with, its state and
  the mark Changed since; a period, a paragraph break or a supporting document is a line across the lanes. The arrows follow
  from the order of the story (`leads` of `get#HempStory`), dotted into and out of an alternate flow, so none is drawn or
  removed by hand. A step moved to another lane gets that actor as its first, in the same change as its new place; its
  other actors stay, and an actor who was one of them is named once. Another first actor changes what the activity says, so
  the links made from it are marked Changed since. A lane keeps its place while the page is open, also with no step left in
  it. Add an activity in a lane opens the dialog of a new one with that actor, and the lanes stay where they are after it.
- **Process Story › View**: the story as prose, a high-level activity in bold linking its detailed story, the detailed
  stories to any depth below with Show and Hide; or as a numbered outline (2.1, 2.1.3); or as the editor's lanes, read
  only (`mode=lanes`); Print is the screen in `html-print`.
- **Actor Definition**: `actors.xml` edited in rows (nature, description), New actor, Rename (`rename#HempActor`),
  Delete (refused while an activity names the actor) and Restore. A name that differs from another actor's by capitals
  and spaces only is refused, and so is System (`check_actor_name` in `src/hemp/items.rs`). Read as a glossary, then
  each actor's activities.
- **Requirement Statement**: `requirements.xml`, statements and ideas (open or incorporated) edited in rows, New, Delete,
  Restore, and each item's Activities (`requires`, `incorporates`) linked by a picker of the stories' activities.
- **Business Case**: `business-case.xml`, its title and description, the narratives (any titled section, Markdown), the
  objectives general and detailed with their priority, each objective's Activities, and Read.
- **Experience Story**: the actors' experience stories, New experience story, and an actor's paragraphs edited in rows,
  added in the last row or below one, each with its Activities (`experience`); Read.

### A drag's place

Every ordered list of a HEMP file is dragged into order: a story's rows, an outline's sections, elements and fields, the
steps of a process outline, a test scenario and a deployment plan, a plan's environments and migration items, the fields of a
system interface and the style rules of a graphic design. They are views of a form-list (`view-tree`, `max-level="1"` where
the list is flat), and all post to `place#HempItem` (`src/hemp/place/`): the file with its hash as read, the item, what it
goes under (`parentId`) and the row it goes after (`previousSiblingId`). The arrows (Move up, Move down) use the same code for one
place. Move to, on a row of an outline's elements and fields, puts it first in another section or element, without a drag.

- Only the item changes its place. Its lines move as they are written, with the comment and the tag above it, and an activity
  with the alternate flow that follows it; ids, links, pins, line ends and deleted items stay. Only a row that goes to
  another level is indented anew. An item put back gives the file's bytes again, as Dev AIDE writes a file. In a file
  written by hand nothing is lost, but the text can differ: items that share a line, or a list written on one line, get
  lines of their own, an element written empty with two tags gets one, a comment that stands alone or a deleted item can be
  on the other side of the item, and a second alternate flow of one activity becomes part of the first. A step taken out of
  the alternate flow of a deleted activity does not go back into it.
- A place that means nothing is refused, with where the item may go: an element in a section, a field in an element, a period
  among periods, a cut-over step among steps. An element that is a heading of the list Fields goes after the one above it, in
  that one's section; put before all others it is the first of its own, and a message says so when it was that already. A
  list read before someone's save is refused as any write is. A deleted item is restored before it moves. An item dropped
  where it is writes nothing.
- A paragraph break has no id. It is known by its number among the story's breaks (one in an alternate flow by its number
  there), which stays when an activity is moved past it, so several quick moves beside one are saved as they show. A period
  and a supporting document are known by their place. So in the lanes, wait for the first move to be saved when a second one
  goes beside a supporting document that the first went past: it could be saved beside another row.
- The row before is always the one that the page shows. A page leaves deleted rows out, so an item put after the row that is
  shown before it stays where it is, also in another lane, whatever is hidden between them.
- The lanes show no levels, so they name only the row before, and what the step goes under follows from that: after an activity
  it is after its alternate flow too; between two rows of an alternate flow it joins that flow, and after the last of them the
  primary flow goes on; after a period's heading it is the first of the period. The rules are in the service's description.
- With a filter on, a story's rows are not dragged: the row before on the page is not the one before in the file.

### Existing System

Existing System › Overlaps and Gaps (`ExistingSystem/Analysis.xml`, [Dev-HEMP §7.1](../../plans/archive/Dev-HEMP.md#71-existing-system);
the method is chapter 4 of the book, which its About opens) records how the existing system, the upstream components,
supports each activity of a story. Pick the component (the site component by default) and the story; its live
activities are listed in order, each with its state and the descriptions that name it. Select rows and Describe the
selected for an overlap, a partial overlap, a gap or no system interaction with its text; a description's row has
Edit (kind, text, the activities it covers), Upstream (the screens and services that do an overlap, picked from the
artifact index's search by their exact ids, at most 20 a search; only the upstream components', since a site
component's artifact is left out of the search and refused by the services), Delete (a tombstone) and Restore. An
upstream set is read only: its actions are shown disabled with the reason. The descriptions are `hemp/analysis/<Story>.xml`, made by the first one with the story it is named for, each
an `<overlap>` (`extent="partial"`) or `<gap>` (`kind="no-system-interaction"`) with `analysed` links to its activities
and an overlap's `existing` links. The services are in `HempServices.xml` (`src/hemp/analysis.rs`):
`get#HempAnalysis` (view tier), `create#HempAnalysisItem` and `update#HempAnalysisItem` (extend tier for a site
component, as every HEMP write); a delete is `delete#HempItem`, an upstream artifact `add#HempLink` and `remove#HempLink`
of the type `existing`. Each write takes the file's `hash` as read and is refused when the file changed since.

An activity's **derived state** ([Dev-HEMP §3.6](../../plans/archive/Dev-HEMP.md#36-derived-state-h10)) is one function,
`States` in `src/hemp/state.rs`, which `get#HempStory` (each activity row's `state` and `stateText`, and its `state`
filter), `get#HempAnalysis` and the Overview read. From least to most advanced: unknown (a high-level activity whose
detailed story is in a component not loaded, or not there), not analysed, overlap broken (an overlap whose upstream
screen or service is gone from the index), not supported, gap, partial overlap, designed (a gap or partial overlap that
an outline element, a process outline or an interface designs; a data statement alone does not), implemented (each of
those designs has an `implements` link to something the index has; a prototype does not count), overlap, no system
interaction, not applicable, functionally supported and accepted (the newest review item's marks). A component no
analysis names has every activity a gap. A high-level activity has the least state of its detailed story's activities.
The optional links (an element's form, `code` files), the tags and the commits never change a state; while the index is
not built, nothing built can be verified and a link counts as written.

### Changed since

An activity is reworded after a design, a test or a review was made from it. Nothing is broken, and the derived state
stays, but someone should read the two again. So each `designs`, `analysed`, `tests`, `reviews` and `serves` link keeps a **pin**:
the first 8 hex digits of a hash of what its activity said when the link was made or last confirmed (its actors,
condition and action; [The command line](#the-command-line), `hemp.changed`). A link whose activity has another pin now
is **changed since**. It is a mark beside the state, never one, and a link with no pin is reported nowhere.

- **The mark.** Changed since, an icon and the words, with how many links where there may be several: on an activity's row
  in the story editor and in Overlaps and Gaps, on an outline and its elements, a process outline, a system interface, a
  data statement, an activity of the statements' story flow (for a statement made from it), an overlap or gap description, a
  cut-over step of a deployment plan, a scenario and its steps, and an item of a review's current round. The
  Trace and the Browser's cards mark what they reached by such a link. The story editor and the Implementation Review
  filter by it. The Overview and the phase pages count it.
- **Its dialog** (`Changed.xml` below each of those screens, `template/HempParts.xml` HempChanged;
  `get#HempChangedLinks`) shows for each activity the sentence as it was above the sentence as it is, and below them what
  was made from it. The words that differ are struck out in the old sentence and bold in the new one; in the terminal
  they are in square brackets. The old sentence comes from the git history of the story's file, merged branches
  included: the newest version that has the link's pin, from at most 60 versions, followed through the earlier references
  (`was`) of the activity and its file, a rename not committed yet too. The day shown is that version's. The history is
  read when the dialog opens, never for a list. A worktree reads its own branch. In a root with no git, or where no
  version read says it, the dialog says so and shows the sentence as it is.
- **Still fits** (`confirm#HempLinks`) writes the pin of the sentence the dialog showed, and is refused when the activity was
  reworded again meanwhile. All still fit confirms every link shown that the user may write, in one change set.
- **Who writes pins.** Every HEMP write goes through `src/hemp/changes.rs`, which gives a new link its pin (`src/hemp/pins.rs`),
  whatever pin the line was written with: one copied from another link, which stays, has that one's. Only a link that the
  same change set takes from one place and writes at another keeps the pin it had to the same activity, so an old change
  is not confirmed unseen: its item has a new id or goes to another file, or its file is written anew under another name.
  An agent's proposal gets its pins by the same
  rule when it is offered, before it is approved. For links written by hand, and for a set that had none, there is `moqui
  check --hemp --pin`.
- **A rename.** Rename, Move, Move to and Make a detailed story renew the pins that matched before, in the same change set
  and in every set the user may write, since they change the names in a sentence and not what it says; one that did not
  match stays changed since. A sentence that a user edits renews none. An actor renamed in another repository or on
  another branch marks the links to its activities when it is pulled or merged: `moqui check --hemp --repin
  my-site:actors#Packer` renews those that its rename alone changed.
- **An earlier reference.** A link that still names its activity, or its activity's story, by an earlier reference (`was`;
  `hemp.alias` in the check) counts for the derived state, the Overview and this mark as one to where the activity is now
  (`src/hemp/present.rs`).
- **A review's earlier rounds** are records of what was reviewed then: their links are not compared, and get no pin.

### User Interface Design

User Interface Design › Screen Outline (`UiDesign/Outlines.xml`, [Dev-HEMP §7.2](../../plans/archive/Dev-HEMP.md#72-screen-outlines);
the method is chapter 5 of the book, which About Screen Outlines opens) lists a component's outlines,
`hemp/outline/<Screen>.xml`, each with its counts and the state of its screen: no screen yet, prototype (the
Functional Wireframe), finished, or missing (its link names a screen file that is not there). New outline makes one from
a title. An outline picked is edited below the list: its sections, elements (label, link, button, form, table or field,
with what it shows, the interaction and the response) and fields, each added, edited, moved up and down, dragged to
another place (an element to another section, a field to another element, [A drag's place](#a-drags-place)), deleted (a
tombstone) and restored; an element's Activities (`designs` links, picked from the stories' sentences), Goes to (a
`target` link to another outline) and Form (Link element, below); a field's Data mapping (`maps` links to entity
fields, picked from the artifact index by their exact ids). The links are `add#HempLink` and `remove#HempLink`, which the
link registry validates.

- **Create screen** (`create#HempOutlineScreen`) makes the outline's screen in the component picked among those the user
  may write (the outline's own by default), as a subscreen of a screen file of it (`screen/MySite.xml` makes
  `screen/MySite/<Name>.xml`) or of another component's, which the field offers after them
  (`component://mr-boss/screen/Sales.xml` makes `screen/Sales/<Name>.xml`, which the component's `screen-extend` of the
  parent, in the same change set, mounts), refused where the parent has a subscreen of that name from another place,
  from a gallery archetype (`screens::archetype_text`, the one `create#Subscreen` uses) with a box for each section and
  a form for each form or table element. One change set writes the screen with its tag before the root, each form with
  its element's tag, and the outline's `prototype` link and the forms' `implements` links, each link and its tag planned
  by the shared built-for helper (`src/hemp/built.rs`, `plan`) over the texts the operation holds; a failed write puts
  back what was written. It is refused while the outline's screen is there; a link to one that is gone is replaced. The
  page then opens the screen builder (`Implementation/Screens/Design`) on the new file.
- **Finish** (`finish#HempOutlineScreen`) makes the `prototype` link `implements`, refused unless the screen is there.
- **Link element** (`link#HempOutlineElement`, `unlink#HempOutlineElement`) records a form or transition of the outline's
  screen (read from the screen's file, by the index's ids) on an element: its optional `implements` link and the
  element's reference added to (or taken from) that part's tag, in one change set (`built::plan` and `plan_removal`).
- **Attached wireframes**: `upload#HempOutlineImage` keeps a PNG, JPEG, GIF, WebP or SVG image beside the outline
  (`<Screen>.png`, then `<Screen>-2.png`), checked by its first bytes and at most `dev-aide@max-edit-bytes`. It is not
  written through the save pipeline, which writes text: it has the root's confinement, the upstream lock and an audit
  row as a save has, and the file is created exclusively, so two uploads never write one over the other; nothing
  reloads or checks an image. `remove#HempOutlineImage` takes one away.
  The page's `image` transition sends one inline with `Content-Security-Policy: default-src 'none'; ...; sandbox` and
  `nosniff`, as the Book's figures. A rename (`move#HempFile`) takes the images and the layout sketches beside the outline
  along. A name that ends in `-2`, or any `-` and a number, is refused for an outline and a graphic design: it is
  how an image of another one is named. A rename is refused where an image has the new name already; an image that
  cannot be moved stays where it is, and the answer's `skipped` names it.

Screen Flow Diagram (`UiDesign/Flow.xml`, `get#HempScreenFlow`) is derived: a node for each outline of the component and
an arrow for each live element's `target`, labelled with the element, drawn by `markdown-view`'s Mermaid; a target in
another component ends at a node named with it. The terminal lists the transitions. Open as board opens
`Boards/Board?path=board/ScreenFlow.excalidraw&frame=flow` on the component, whose frame is the same Mermaid with each
node's `hemp:` link to its outline (`links` and `labels` by node id, and `title`, in `get#HempScreenFlow`'s answer); it
is disabled with the reason for a set the user may not write. The services are in
`HempServices.xml` (`src/hemp/outline/`); each write takes the outline's `hash` as read.

**Graphic Design** (`UiDesign/GraphicDesign.xml`, [Dev-HEMP](../../plans/archive/Dev-HEMP.md)) is how the finished screens look:
`hemp/graphic-design/<Name>.xml`, and the mockups beside it. The list gives each design the outlines it is for, its
style rules and mockups counted and what was made from it, and below it the outlines no design is for. A design has:

- **Outlines**: the screen outlines it is for (`styles`, a link with no tag, not pinned: a reworded activity changes
  what a screen does, not its look).
- **Mockups**: pictures of a finished screen, kept, sent and removed by the same code as an outline's wireframes
  (`src/hemp/outline/images.rs`; `upload#HempMockup`, `get#HempMockup`, `remove#HempMockup`). A picture of what is where
  belongs beside the outline, one of how it looks here.
- **Style rules** (`g....`): what the rule is of (Color, Type, Spacing), the rule and why, edited in rows, moved,
  deleted and restored.
- **Built as**, of the design and of each rule: the theme's data file (its `ScreenTheme` records, `implements`), and the style
  sheet or another file (`code`), each with its tag.

The services are in `HempArtifactServices.xml` (`src/hemp/graphic.rs`, and `src/hemp/sections.rs`, which the deployment
plans share).

**Designed by.** The entity, service and screen editors, in the browser (`m-dev-designed-by` in
`screen/devstatic/DevAide.js`, through the Workspace's `designedBy` transition) and in the terminal
(`template/HempParts.xml` `HempDesignedBy` in their `EditTui.xml` and `DesignTui.xml`), list the design items that name
the artifact or one of its descendants: `get#HempDesignedBy` (`src/hemp/designed.rs`, view tier) asks the index for the `hemp-`
links to it and its descendants (a screen's forms and their fields, walked level by level, at most 4 levels and 2000 ids) and the tags in them, and answers each design item once with how it names the artifact
and Trace, the Artifact Browser on it; 50 at most, nothing while the index is not built.

### Technical Design

Technical Design's screens ([Dev-HEMP §7.3, §7.4](../../plans/archive/Dev-HEMP.md#73-data-statements-data-model-data-mapping);
the method is chapter 6 of the book, which each screen's About opens) keep the System Architect's designs in the
component's `hemp/` set. Each has the component picker (the site component by default), and an upstream set is read
only, its actions shown disabled with the reason.

- **Data Statement** (`TechnicalDesign/DataStatements.xml`): the data concepts (`hemp/data-statement/<Concept>.xml`, New
  data concept) and their statements, each a sentence of two data concepts and a verb with an id `d....`. By story flow,
  the component's activities in the order its stories tell them (summary story first, detailed stories under their
  high-level activities) with the statements of each, and Add a statement on an activity's row; by data concept, a
  concept's statements edited in rows, their Activities (`designs`), Delete (a tombstone) and Restore, and the Data model
  dialog: what was made for the statement (`implements`), and **Add to data model**, which makes the entity, the field,
  or for an upstream entity an `extend-entity` with the field in the component's entities file (the entity modeler's
  rule for where an edit goes), writes the link and its tag in one change set, and opens the entity modeler on it (a
  new entity has no primary key yet: the message says to add its field there).
- **Data Mapping** (`TechnicalDesign/DataMapping.xml`): by entity, every screen outline and system interface field that
  maps (`maps`) to one of its fields, read from the HEMP files of the sets in scope (at most 500, an entity to narrow
  them), each opening its outline or interface, a field the index no longer has marked "not in the model", and one
  whose package is not loaded "not verifiable: package ... is not loaded" (nothing to check it against).
- **Process Outline** (`TechnicalDesign/ProcessOutlines.xml`): `hemp/process/<Name>.xml`, a trigger and steps in pseudo
  code (`t....`), edited in rows, moved, deleted and restored, with Activities and Built as: the service, or an ECA rule
  with an `id`, it became (a process a job runs names the job's service).
- **System Interface** (`TechnicalDesign/SystemInterfaces.xml`): `hemp/interface/<Name>.xml`, a format, a transport and
  fields (`f....`) each with its Maps to (the entity fields it carries, a usage link with no tag), with Activities and
  Built as: the service or REST path it became.

A **built-for link** (`implements`, `prototype`, `spec`, `code`, `documents`) is written with its tag in the target in one change set
by `src/hemp/built.rs` (`link#HempBuilt`, `unlink#HempBuilt`; Add to data model calls it too): `<!-- hemp: <component>:<ref> -->`
before the element of the artifact in an XML file (the root for a screen or a data file), a `// hemp:` line in Rust or
JavaScript (`.mjs` too), `/* hemp: ... */` in a style sheet (`<!-- -->` in a `.qvue`, an XML include or a Markdown page, `<#-- -->` in
a `.fancy` template). A `documents` link names a page of the component's `docs/`. A `code` link names a file of the component by its path (`src/pack.rs`,
`service/demo/PublicText.js`) or a Rust file of the framework's crates (`crate://moqui-host/src/smtp.rs`). It is refused
for a usage type (`maps`, `existing`, written by `add#HempLink` with no tag), an ECA rule with no `id`, a row (a job, a
document), and a target in a file the user may not write: an upstream file is never tagged. Taking a link out takes its tag,
and a tag left behind, whose link or whose design is gone, goes alone. The services are in
`HempServices.xml` (`src/hemp/statements.rs`, `mapping.rs`, `process.rs`, `built.rs`); each write takes the design
file's `hash` as read and is refused when it changed since.

### Business Implementation

Two of the Implementation menu's screens keep what the people who use and run the system need. Both have the component
picker, and an upstream set is read only.

- **End User Documentation** (`Implementation/Documentation.xml`): the Markdown pages of the component's `docs/` (not
  `docs/plans/`), each with the stories, outlines and activities it documents, and below them the live stories and the
  outlines with no page. A page says what it documents in its tag, `<!-- hemp: <component>:<ref> -->` below its
  title, and the design names the page with a `documents` link; Documents, in a page's row, writes and removes both in one
  change set, for a design of another repository too (from a worktree only for those of its own). A design whose page is not
  there has none, here and in the Overview, and the page's row says that it is not there. The other Markdown files (a
  README, a plan) and a page's code samples have no tags, for the index as for a rename or a delete in a worktree.
  **Add page** (`create#HempPage`) makes a page from a story or an outline, its headings the story's
  activities or the outline's sections with nothing written under them, or links one that is there. A page's title
  opens it in the Workspace. A story's `documents` link is not pinned: `hemp.changed` would mark a page for each word of a story, and
  the page is of the whole story.
- **Deployment and Migration Plan** (`Implementation/Deployment.xml`): `hemp/deployment/<Name>.xml`, what is done once to put
  the system into use. Its **environments** (`e....`: name, what for, notes), its **migration items** (`m....`: from what, how, how it
  is checked, Maps to the entities and fields it goes to, Built as the service or data file that moves it) and its **cut-over
  steps** (`c....`) in the order of the day, each with who does it (the component's actors) and the activity it serves
  (`serves`, pinned). A step is done on one day by hand, so nothing is built for it and it changes no activity's state.
  A plan names where a secret is kept, never the secret: a save whose text looks like one is warned of (`hemp.secret`).

The services are in `HempArtifactServices.xml` (`src/hemp/documentation.rs`, `src/hemp/deployment.rs`). Each write takes the
file's `hash` as read and is refused when it changed since.

### Review

Review's screens ([Dev-HEMP §7.5](../../plans/archive/Dev-HEMP.md#75-review); the method is chapter 7 of the book, which each
screen's About opens) keep the record of the review and the test scenarios in the component's `hemp/` set, with the
component picker. On an upstream set this user may not write, the head says it is read only and why, the buttons that
open a form (Start a round; Create scenario, Save as spec, Edit, New step) are shown disabled with that reason, and the
row actions (Save, Accept, Not accepted, Undecided, Activities' writes, Move, Delete, Restore) are left out, the mark,
the note and a step's text shown read only.

- **Implementation Review** (`Review/Implementation.xml`): a story's review, `hemp/review/<Story>.xml`, named for it.
  **Start a round** (`start#HempReviewRound`) adds a `<round>` (the file made on first use) started now, by the user, from
  the HEAD commit of the story's root, with an item (`v....`) for each live activity of the story and of its detailed
  stories (each story walked once; another component's activity written with its component), each with its `reviews`
  link. The current round's items show the activity's sentence and derived state, the Business Analyst's mark
  (`mark#HempReviewItem`: functionally supported, not supported, or not applicable, Coarchy's checklist's "Condition not
  met") with a note, and the Expert User's acceptance (`accept#HempReviewItem`, only of an item marked supported or not
  applicable), each with who and when; filters by mark, acceptance and text; the earlier rounds below, newest first.
  Marks go on the newest round's items only, and an activity's state follows its newest item (a new round's unmarked item
  leaves it to the analysis and the design). There are no roles: any user with the extend tier may mark, and the file
  says who. `support` not given leaves the mark as it is, and an explicit empty value takes it off (the row's drop-down
  posts its value, so an unmarked row saved with a note stays unmarked); the same mark given again changes nothing, so a
  note saved alone keeps who marked it and when. Any change of the mark, supported to not applicable as well, takes the
  acceptance off: what is accepted is the mark that was handed off.
- **Test Scenario** (`Review/TestScenarios.xml`): the High Level Test Scenarios, `hemp/scenario/<Story>.xml`. **Create
  scenario** (`create#HempScenario`) makes one from a story with a step (`c....`) for each live activity, its text the
  sentence and its `tests` link to it; steps are edited in rows, added with the activity they test, moved, deleted and
  restored, their activities changed in the Activities dialog (`Review/TestScenarios/Links.xml`). **Save as spec**
  (`save#HempScenarioSpec`) writes `test/acceptance/<Story>.spec.js`, in the scenario's component's acceptance suite (a
  scenario walks a story end to end, a complete scenario), in the service writer's form: a header saying what it is and
  how to run it (`./moq accept <component> --spec <Story>`), `spec({})` with the scenario's tag line above it, and a `feature` for each
  live step with the step's tag line above it, `ignore: "not written yet"` and an `expect` of `true`, so the spec parses,
  runs, and is reported ignored, never failed, until its tests are written; the scenario's `spec` link and the tags are one
  change set (`src/hemp/built.rs`). Saved again, it adds a feature for each step the spec has no tag of yet and leaves the
  rest; a spec of that name that is not the scenario's is refused. Below the scenarios, the component's specs from its
  `test/` directory, each with its suite (regression, acceptance, proofs) and the scenarios that name it: the regression
  specs are its Low Level (Task) Test Scenarios, and the scenarios' own specs are among the acceptance ones; `?at=specs`, where the Overview's Low Level card opens it, puts them first.

#### The results of the specs

A scenario's step shows what the last run of its features came to: **passed**, **failed** with the first line of the
failure, **ignored** or **not run** with the reason, in words beside an icon and a color. The scenario counts its steps by
result. An item of the Implementation Review lists the steps that test its activity, and the Overview has the count of all,
in its Review panel and on the High Level Test Scenario card. The same is in the terminal (the Overview's in its list).

**A result never changes a state.** An activity's derived state comes from its analysis, its designs, what is built and the
marks of its review. A result is shown beside them and is written in no HEMP file. It is another mark than
[Changed since](#changed-since) too, which is about the words of the activity.

- **The join.** A step has the features with its tag above them (`// hemp: my-site:scenario/FulfilOrder#c5jx`) in the specs
  that its scenario names. Save as spec writes the tags. A feature of another spec has its tag by hand, and one that tests
  several steps names them all in it. A result is joined by the feature's name, so the features of one spec that have a step's
  tag need names of their own. **Feature** opens the spec at the feature.
- **Where results come from.** The runs of `./moq test`, `./moq test-client` and `./moq accept` in this runtime
  ([Build-Test, The last results](../Build-Test.md#the-last-results)), the `run_specs` of agents and the clean builds of a landing
  (`moqui.dev.DevAideSpecRun`, kept for 30 days). A run by a `moqui` that the agent built is evidence of nothing and is not
  shown.
- **Which one shows.** The newest result that is about these files. A local one is when the spec file has the text that ran;
  an agent's when the tree it was given (the framework and the components that its specs need) is as the server has it now, by
  the hash that a landing compares too. The pages remember the server's for five seconds, or until a file is saved. When there is
  none, the newest of the others shows with what differs: "older than the spec" for a local run of another text, "an agent's
  copy" for an agent's run on other files. A local result does not know the other files it ran on: its date says how old it
  is.
- **How the run ended.** A spec that did not load, or whose server did not start, makes every step of it "not run" with that
  reason, whatever a run before said. When `setupSpec` failed its failure is the reason; when `cleanupSpec` did, the features
  keep what they came to with that failure's line. A spec that does not parse as it is now has its steps "not run" too. What a run did
  not get to, as a feature that `--feature` left out or all that comes after a run was cut off, keeps its own last result, with
  that one's date.
- **Several features.** A step is what the worst of them is: failed, then not run, then ignored, then passed. A feature with
  `where` rows is what its worst row is. The date and the note are those of the one that decides: of failures the newest of
  this text, and when all passed the oldest. Rows that passed in a run of some features only
  (`--feature`, an agent's `feature`) are not counted for a feature that has rows, while one that failed is: after a local run
  of the whole spec, which knows them all, later runs of some count as they are. A row that was added since and never ran is
  not known: run the whole spec again.
- **Whose.** Everyone sees the results about these files. An agent's result on another copy shows only to its own user.
- **A worktree** picked as the component's root shows no results: they are of the server's own files.
- **Running them.** The page shows the command that runs the scenario's specs. It has no button: the service writer's Run spec
  runs a spec in the sim on this server's own data and refuses what acts outside the database (a file written, a mail, a
  call to another server), so a spec that walks a whole story on the test data can fail there for that alone. What it runs
  is kept nowhere.

(`src/hemp/results.rs`)

#### Their services

The services are in `HempServices.xml` (`src/hemp/review.rs`, `src/hemp/scenario.rs`); each write takes the file's
`hash` as read and is refused when it changed since. A review item or a step is deleted to its tombstone, marks and
links kept, by `delete#HempItem`.

### Boards

A board ([Dev-HEMP §7.6](../../plans/archive/Dev-HEMP.md#76-boards), H23 to H26) is an Excalidraw drawing kept with a
component's designs: `hemp/board/<Name>.excalidraw`, or an outline's layout sketch `hemp/outline/<Screen>.excalidraw`
(`<Screen>-2.excalidraw` for a second state). An image put on a board is written in the directory named for it
(`board/<Name>/`, `outline/<Screen>/`) by its file id (`<id>.png`, a hash of its bytes), within `board@max-image-bytes`,
`board@max-images` and `board@max-total-image-bytes`. The preview the list shows is not in the repository: each Save
exports a small SVG (no fonts inlined, no images, at most 256 KB, else it is skipped and the Save says so) that is kept
in the runtime's cache, `runtime/tmp/dev-aide/board-previews/<component>/<root>/<dir>/<Name>.svg`, with the board's
hash and modified time it was made from; a board changed since (a pull, an edit in the Workspace) shows none until its
next Save.

- **Boards › Boards** (`Boards/List.xml`): the component picker, the boards with their previews, what their shapes
  link to (the index's `hemp-drawn` references; a set the index does not read shows them when the board opens), Open and
  Text; New board (a name: `board/<Name>.excalidraw`), Draw sketch (an outline of the component) and
  Open a story as a board (a story: `board/<Story>Flow.excalidraw`). Each opens the editor on a board its first Save
  makes. An upstream set is read only, its actions disabled with why.
- **Boards › Board** (`Boards/Board.xml` with `Board.qvue`): `m-whiteboard` in file mode with the wireframe and
  flowchart libraries. Save writes the scene through `save#File` with the hash the board was read at, so the audit, the
  lock, the checks (`hemp.board`, the links a save breaks) and the git diff are a save's, and a board is one person's at
  a time: a Save after someone else's is refused and shown with Download yours and Open theirs, never written over. An
  element's link is `hemp:<component>:<path>#<id>` or `artifact:<index id>`; selecting a linked shape shows what it
  names with Open (a story or activity in the story editor, an outline in UI Design or the Workspace, an artifact in
  the Artifact Browser), and Link to sets the selected shape's link from the artifact index's search, a HEMP item's
  row as `hemp:` and any other as `artifact:`. **Make activity** (`make#HempActivities`) turns the selected notes, shapes
  with a text or texts on their own, into activities of a story of the board's component, below a row that is picked. They
  go in the order of the board, from top to bottom and those side by side from left to right, each with what its words
  say: the condition they begin with ("If an item is damaged,"), the actors they name next and the action, all to change in the
  dialog. The condition ends at the first comma that an actor's name follows, else at the first comma. Each note is linked to
  its activity, and a note with a link already is named and left as it is. The board, as it is in the editor, and the story are one change set (`add#HempActivities`): when someone saved
  either of them since, neither is written: the board's conflict is shown as a Save's, and a story is read again with what
  was typed kept. In the terminal (`Boards/BoardTui.xml`) a board shows its name, its texts and its links
  with what each names, and its link for the browser.
- **Draw sketch** (`draw#HempSketch`, `draw=sketch` on the editor): a skeleton from the outline, a frame per section in
  order and a wireframe-library shape per element (button, field, form with its fields, table with its fields as
  columns, link, label) labelled with the element's label and linked to it, which the browser turns into shapes. On an
  outline with a sketch, Add what it lacks adds a shape for each element no shape links to, to the right, and draws
  nothing again.
- **Open as board** (`get#HempBoardFrame`, `frame=story:<reference>` on the editor): the story's flow as Mermaid, a lane
  per actor, each node's id its activity's id (dotted across a paragraph break and to an alternate flow), converted in
  the browser into a frame whose shapes are linked to their activities by node id; Regenerate the flow replaces the
  frame from the story, leaving the marks outside it. `frame=flow` is the Screen Flow Diagram's, which UI Design's Flow
  screen opens with Open as board: `HempServices.get#HempScreenFlow`'s Mermaid, with links and labels by node id.

- **Dev Assist** reads the open board (`board_read`, a tool of the screen) and draws on it by a change set: in `propose_edit` the
  file of a board (`.excalidraw`) takes `board`, with the `items`, `links` and `frame` or the `changes` of
  [Comms' board tools](../ai/Assist.md#whiteboards), and the server makes the file's text (`make#HempBoardText`). A board's
  JSON is refused from an agent, and the card says in words what is drawn. An open editor shows it once the board is opened
  again.

The services are `service/org/moqui/devaide/BoardServices.xml` over `Boards.js`, in JavaScript over the Workspace and
HEMP services. The book's figures are boards too (`book/figures/*.excalidraw`, beside the SVGs the chapters show), and
the example component's outline has its wireframe as its layout sketch.

## The guided tools and the Workspace

The same buffers, Save, checks and approvals serve two arrangements.

**Guided**, for extending an application:

- The **Overview**'s header has **Publish** for each root with unpublished site changes (stage the site component's
  changes, commit with a message Assist drafts, the current task's trailer and the activities it delivers, push) and
  the restart a change waits for. Publish first offers the activities of what changed (`get#PublishActivities`), all
  checked, each with why: for each changed hunk the nearest artifact by line and the trace from it toward
  requirements (its parent's when it has none), an activity changed in a story file as itself, and for a file the index
  has nothing of its `hemp:` tags; "No activity for N files" names the rest. Each one left checked goes in the commit
  as a trailer, `Activity: my-site:story/FulfilOrder#a7k2`, one a line; the Workspace's Publish and the terminal's
  dialog (`OverviewList/Publish`) offer the same. Publish takes the extend tier: a viewer sees that there are
  unpublished site changes and why there is no Publish. Implementation › Customization has the site's customizations
  ("Site extensions: n, m broken"), the Workspace the reload log, and Repositories Create site component and Create
  component.
- On any app page of a dev instance, the Assist drawer's header has **Customize this screen** (Dev Assist with the
  recipes for the page) and **Open in screen builder** (the builder on that page's screen, with its parameters).
- Technical Design › **Data Model**, Implementation › **Service & API** and Implementation › **Screen** list their
  artifacts; each opens in its visual view alone (`dev/TechnicalDesign/DataModel/Edit?artifact=moqui.example.Example`,
  `dev/Implementation/Services/Edit`, `dev/Implementation/Screens/Design?page=`), with the file status strip, Save, Text
  a click away, Problems inline and the Assist drawer. Open in Workspace moves the tab there.

**The Workspace** (`dev/Workspace`) is the full IDE. It takes `rootId` (a root's id), `path` (relative to the root),
`line`, `view` and `artifact`, so a link opens a file at its line in a view. The shell's app drawer is closed while it
is the page.

- The **roots** are the repositories and directories of the loaded components, and any directory added in
  Repositories or Settings › Add a directory, by its full path. The server's process has to reach it: one it has no right
  to, or that the desktop app's sandbox keeps from it, is refused with what the system says. A root that is not a git repository has the same layout with version control off and a "Not a git
  repository" chip. A root may be read only (Settings › Roots): no file of it is saved, made, moved or deleted from
  here, a change of it is not discarded, and git goes on (stage, commit, switch a branch, pull and push, which change
  files too).
- A root's **AGENTS.md** at its top is followed by the agents of Dev Assist as the repository owner's instructions when
  Settings › Roots says AGENTS.md Followed. An administrator sets it: Followed, Information, or As found, the default,
  which follows a repository of the loaded components (the instance found it itself) and not a root added in Settings,
  whether it is developed here or not. A worktree has its main tree's. Followed now, beside it, names the branch whose text
  that is. See [Dev Assist](#dev-assist).
- The rail switches the side panel: **Files** (the tree with each file's git status), **Search**, **Tasks** and
  **Reloads** (the reload log: what each save or outside edit reloaded, and its problems).
  Drag the divider beside the tree, or focus it and press Left or Right. Double-click it or press Enter to
  reset the width. The tabs set the minimum width and the editor keeps at least 480 px. If the panes
  stack, the divider disappears until the preferred width can be used or adjusted again.
- **Tabs**: a file opens in Text (CodeMirror, with schema completion, artifact completion and checks) or in its file
  kind's visual view (Entity, Service, Screen, Rules, Design for a `.qvue`). Text and the view are one buffer with one
  undo history (Mod+Z in a view undoes its last operation) and one Save. A view may hold companion buffers (an entity's
  site extension and seed data file, a `.qvue` screen's XML) that its tab saves with it.
- **Save** writes the file, reloads what it defines, checks it, and reports what it reloaded and its problems. A file
  changed on disk since it was opened opens Compare: keep mine, or take the disk's. Unsaved text is kept in the browser
  (IndexedDB) by user, root and path and offered back when the file is opened again. Conf (a file of `runtime/conf`, a
  `MoquiConf.xml`) asks for a [recent sign-in](../security/Recent-Auth.md) first, as System › Conf does; an agent's change
  set with conf in it asks who approves it.
- **Go to file** (Mod+P), **Go to artifact** (Mod+Shift+O) and **Search in files** (Mod+Shift+F). In the editor F12 or
  Mod+click goes to a definition and Shift+F12 lists the references.
- **Search in files** takes text or a regular expression (the Rust `regex` dialect, over each file's whole text, so
  `\n` matches across lines), case and a path filter; it is `git grep` for a text in a repository and a bounded scan
  otherwise. **Replace** takes a replacement (`$1`, `${name}`) and shows a preview of each file's matches with its line
  before and after; choose the files and the matches, then Replace writes each file as Save writes it, keeping its line
  endings. A file changed since its preview, one you may not write, or one with unsaved text in an open buffer is
  refused and named, and the others are written.
- **Problems** lists the checks of the open files: schema problems are warnings, references, expressions and parse
  failures errors, each naming its rule and the skill section that has the rule. A save of a HEMP file or board adds
  the `moqui check --hemp` rules for that file ([The command line](#the-command-line)): its text's, and once the
  index is built its own links and tags and the detail loops through its story over the index's rows. A save of a
  story whose detail links would make a loop of detailed stories is refused before it is written, naming the loop
  (`A → B → A`); a worktree's save, whose files the index does not hold, is checked after it is written. A save (or a
  pull, beside the extensions it affected: `hempLinksAffected`, `brokenHempLinks`) that removes, renames or makes a
  tombstone of what HEMP links elsewhere name lists each of those links as `hemp.broken`, at its file and line; one
  the watcher saw waits for that file's next save. The editor's check as you type and the terminal's File → Check run
  the same HEMP rules on the text, its links over the rows only while the text is the saved file's. A save's problems
  about other files stay in Problems beside the check's until the next save; each row names its file, and choosing it
  (in the terminal, its line) opens that file at the line. An operation that writes several files (Copy to, Built as,
  Add to data model) is checked once all of them are written.

### The Workspace with git

The git commands are the developer's own `git` (`dev-aide@git-command`), with its config, hooks, signing and
credential helpers. A read (status, a diff, a file at a commit, the log, blame) runs nothing a repository names: no
lazy fetch from a partial clone's remote, no `core.fsmonitor`, no hooks, and no filter, textconv, external diff or merge driver (Git LFS works as ever). In a repository with a clean filter of its own, a file that the filter applies to and that nobody wrote since git did shows no change; of one that was touched it is not known (`M?` in Changes), its diff is of the file as it lies there, and it is staged or discarded whole, not by hunk; writes and network commands keep the
repository's config. Where git has no name and email set (`user.name`, `user.email`), it refuses a commit, a merge, a
cherry-pick and a revert, yours or an agent's: the answer says what became of the work and gives the `git config` commands
that set them, for the account the server runs as or for that repository alone. Dev AIDE makes none up and sets none. The
tabs of a git root:

- **Changes**: the staged and unstaged files with their diffs; Stage, Unstage and Discard by file or by hunk (the hunks
  as chips over the merge view); the commit form with the current task's trailer, Amend, Skip hooks, and Commit and
  Push.
- **Commits**: a page of 100 at a time, or a file's History; a commit has Copy id, Browse files, Branch here, Tag here,
  Cherry-pick and Revert, and check chips when the repository is on a group server.
- The bar has the branch (Switch, New branch), ahead and behind, **Fetch**, **Pull** (offering a merge commit when it
  cannot fast-forward) and **Push**, each network command with its progress line and Cancel. A pull that removed what
  the site extends says how many extensions it affected, with Customizations; one that broke HEMP links or tags says
  how many, with the first three, and Show lists each in References at its file and line (the terminal lists the
  first five).
- **Advanced** adds **Branches** (Switch, Merge into the current, Compare, Rename, Delete; Force push with lease, the
  remote branch typed back, for the full tier), **Tags** and **Stashes**.
- **Conflicts**: a merge, cherry-pick, revert or stash that stops at conflicts shows a banner; a conflicted file opens
  ours, the result and theirs side by side, with Ours, Theirs and Both on each conflict, Mark resolved once no markers
  remain, and Abort.
- **Settings** (a tab of the root): remotes (Open on the server, Prune, Set URL, Remove, Add remote), the root's components,
  where Publish pushes, and `.gitignore`. A root's **publish branch** (Settings › Roots, or per user the
  `DEV_AIDE_PUBLISH_BRANCH` preference an admin sets on System › User) makes Publish push to a branch of its own and
  open a merge request, optionally required.
- **Merge requests** and **Sessions**: below, with group servers and Dev Assist.

**Repositories** (`dev/Repositories`) lists every root with its kind (a site's marked "(site)"), components, branch and
the branch it tracks, ahead and behind, changes and last fetch; **Fetch all** and **Pull all** go root by root, a failure a message for its root while
the others go on, and Pull all says how many extensions and HEMP links the pulls broke (`moqui check --hemp` lists
the links). **Get a component** runs `./moq component-get` (where the runtime has `moq`), **Clone a URL** clones
into `runtime/components/addon`, `dev` or `test`, and a component that needs no restart is offered **Load now**. **Add a directory** makes a root of any directory
the server reaches, for the full tier (an administrator's for one outside the runtime and the roots there are); one that is
no git repository has the kind plain, and Fetch all and Pull all pass it over. **Remove** on its row takes an added
directory out of the roots, and leaves its files.

## Live reload, restart and rebuild

On a dev instance a Save reloads exactly what the file defines: its services (the service registry rebuilt), its
screen, the ECA rule set of its kind, its REST API or skill, and its entities (the model relinked, the missing columns
added: no restart). A file that does not parse keeps its previous definitions loaded and shows as a problem. A change
from outside the app (another editor, an agent in a terminal) reloads the same way through the framework's file watcher
(`dev-reload`, `enabled` and `debounce-ms` in the conf), so the open tabs take it. It watches each directory of the
components on Linux and Windows, and each component's tree as one recursive watch on macOS, where FSEvents holds a
descriptor on every ancestor of each watched path: a watch per directory held thousands, and the server could no longer
start a helper.

Some changes wait for a restart: a part of the conf not applied live, a `component.xml`, a component not loaded live, a
Rust change. The Overview's and the Workspace's banner then has **Restart** (`restart#Server`, for `DEV_AIDE` or
`ADMIN`): the server runs itself again with its arguments, the open pages reconnect and the Workspace comes back to its
tabs. Sessions and the sim overlay are lost. A Rust change (a native component, a new one included) needs a build first:
**Rebuild** (`rebuild#Server`, the full tier, on Unix where the runtime has `moq` beside it) opens a host session of the
[Terminal](../ui/Terminal.md) typed with `exec ./moq build` for the package this server runs; the banner follows it,
says how it ended, and offers Restart when it succeeded. The Terminal decides who may open a host session
(`TERMINAL_HOST`).

## The artifact index

The framework keeps an index of every artifact the loaded components define, with its file and line, and the
references between them read from the XML and from the string literals of scripts, and on a dev instance the calls
observed on the artifact stack (`moqui.devtools` tables). It holds entities and their fields, relationships, indexes,
view members and aliases (`alias-all` included); services and their parameters (`auto-parameters` and `implements`
merged as the runtime merges them); screens, subscreens, transitions, forms and form fields; REST methods with their
service's parameters; ECA rules; data records and seed data; artifact groups with their members (a pattern resolved to
the artifacts it matches, as authorization matches it); and what each extension extends. A `moqui run` server builds
it in the background at start, and each reload or pull updates the files it changed.

- **Search** (`dev/Artifacts/Search`, the shell palette's Artifacts group, Go to artifact) finds by name, short name or
  segment; a result opens in its view, in Text at its line, or in the Browser.
- **References** (`dev/Artifacts/Refs`) lists what uses an artifact and what it uses, as a list.
- **Browser** (`dev/Artifacts/Browse`) draws an artifact in the center, what uses it in a column to its left and what
  it uses to its right, grouped by kind in cards; a row expands into the next column. Filters: kinds, framework
  artifacts, static and observed links; the center has Open in Text, Try, Data, Preview, the List view and Copy name.
  It pans and zooms (drag, wheel, pinch, the arrow keys, + and - and 0 to fit).
  - **The trace** ([plans/archive/Dev-HEMP.md H9, §6](../../plans/archive/Dev-HEMP.md#6-overview-and-trace)). A HEMP item or file in the
    center has its sides by the links' flow (§3.3), not by the direction a link is written in: toward requirements
    what it came from (an activity's story, objectives, requirement statements, ideas, experience paragraphs and
    actors, the items and file it is in, and further every requirement and high-level activity above it) and toward
    implementation what it led to (its overlap or gap, outline elements, data statements, process outlines,
    interfaces, scenario steps and reviews with their files, and through them every screen, entity and service the
    trace reaches; what a link that is [changed since](#changed-since) joins is marked), with the boards it is drawn on in a card under the center. The sides are the trace's one step each
    way and those further reaches (`moqui_devkit::hemp::trace`, at most 200 artifacts each, a side cut at that saying
    so in its heading); what the trace reached only as a neighbour's part (an element's fields) is left to Trace. A
    link to nothing is a row marked broken or not verifiable and a deleted item one marked removed; a row expands
    along the same flow, asking for that side only. Any other artifact keeps what uses it and what it uses, its HEMP links moved to a Designed by
    card under its users (the design items naming it or a part of it, as the editors' Designed by lists them) and its
    boards. The kind filter offers the HEMP kinds once such a card shows. **Trace** (on a HEMP item, or an artifact a
    design names) opens `dev/Artifacts/Trace`: the whole trace both ways as one list by step, the farthest requirement
    first and the farthest implementation last, then the links to nothing and the files with no tag. It looks the
    artifact up by its exact id, and offers candidates for any other name. A story row and an
    outline element open the Browser on the item with their Trace link. The services are `get#ArtifactFlow` (the
    Workspace's `artifactFlow` transition) and `get#ArtifactTrace` (`src/browser/flow.rs`, view tier).
- **Docs** (`dev/Artifacts/Doc`) is the Markdown doc of an artifact, package or tree as the server has it now, and
  **Export docs** writes a tree of them into a repository, as `moqui autodoc` does ([Autodoc](../dev/Autodoc.md)).
- **Customization** (Implementation › Customization, `dev/Implementation/Customizations`) is every extension the site
  components make, by kind and file, with its anchors' state (OK or Broken); a pull that breaks one says so. **DbForm
  changes** lists the DbForms that change a screen form. **Convert** (the full tier) shows the form merge it writes into
  the site's `screen-extend` of that screen, the DbForm's rows that go and what is not carried (user groups, the print
  layout); Accept writes the file and deletes the rows in one transaction, one way only. A dated DbForm, one with
  responses, or one that changes no screen form stays a DbForm.

## Entities and data files

The **entity view** shows an entity as the server merged it, each field with its origin (the defining component, each
extension, a DbForm). Edits of an upstream entity go into the site's `extend-entity`. **Add field** by kind, refused for
a name the entity has already, its own or an extension's; Picklist and Status write the field, its relationship and
their seed records (into the site's seed data file, loaded on Save). The view has the relationships, the incoming ones,
indexes, a view entity's members (a diagram, or a table) and aliases with its condition, order and Run (the SQL a find
makes and its first rows), the table against the fields, a label in another language, and a Doc tab. Saving relinks the
model and adds the columns. The full tier also has the changes the table check never makes (drop a column, change a
type, copy a renamed field, recreate the table), each after the table's name is typed back and audited.

**Initial Data** (Technical Design › Initial Data, `dev/TechnicalDesign/InitialData`) lists the data files of the loaded
components by component and type. A data file opens with its records as tables per entity (Edit, Remove, Add row) and
the actions:

- **Load this file**: the data loader, with the file's own type.
- **Check against the database**: which records differ. It is a restricted check: a password or encrypted field is
  not compared, and an entity you may not read through the Dev AIDE is not checked.
- **Export records**: a find over an entity written into the file, at most a thousand records.
- **Load the changed records** compares each record by entity and key three ways: the base (the text the last load of
  this file committed, else the last commit's), the file and the database. Unchanged in the file: nothing. Changed or
  added, with the database still the base's: written. The database already the file's: applied. Changed in both, or
  added where the database has another: a **conflict**, settled per record by Keep database or Take file. Removed from
  the file: deleted only when you choose. The plan shows before anything is written; Load writes it in one transaction
  through `store#<entity>` (its SECA rules run), and only then moves the base. A record passed over, a removal or a
  difference nothing was chosen for keeps the old base, so the next load offers it again. A record with **no key** (a
  sequenced id the load makes) has no row to compare: it is told apart by its values, so one added or edited in the
  file is offered with Keep database or Take file, which adds it as a new row as Load this file would; one removed
  from the file is listed, and left in the database, since its row cannot be found. A change to a password or
  encrypted field alone is not picked up. The base keeps the time zone of its load, so a user in another zone does
  not see a time stamp as changed.

## Services and ECA rules

The **service view** has the header's settings, the **Parameters** (nested: Edit and Remove on each, Add child in a
Map, List, Set, Collection or Node; the parameters `auto-parameters` or an interface add shown after them, not
editable), the implementation (inline actions in the composer; a script service's file opens in the Workspace), its
SECA rules with Add a SECA rule in the site, what uses it, the last spec run's calls, and a Doc tab.

The **logic composer** edits XML Actions as blocks: each element a sentence whose chips edit one attribute (entity and
service names completed from the index), containers nesting their blocks, a palette on `/` or the + between blocks,
Alt+arrows to move a block, and Generated, the JavaScript the framework runs for them. It edits services' and ECA
rules' actions, and in the screen view's Actions panel a screen's and its transitions' actions.

**Try** runs the service with a form of its in-parameters (the values and the last result are kept in the browser, each
user's own):

- **Try in sim** (the default) runs it as you against an overlay of the database (embedded Postgres) under a fence
  against outside effects, and answers its out-parameters, messages, the rows it would write (before and after), its
  log lines and its time, keeping nothing. At the extend tier it runs the service as the Workspace's unsaved service and
  script buffers define it, a service they define anew included, and asks for a **trace**: the composer then marks each
  block run (its count as a badge, the values it set on hover), not run, or failed, and the Try panel names the failing
  block. A buffer may not define a Rust or native service anew or change one's type.
- **Run for real** runs the saved service behind a confirm, audited.
- **Snippet** runs XML Actions or JavaScript in the sim as a scratch service.
- **Save as spec** appends a feature to `test/<Services file>.spec.js` of the service's component (or the site's for an
  upstream service): the call, its out-parameters, and a `checkData` of the rows the sim wrote, for you to trim. **Run
  spec** runs the file inside the sim.

**ECA Rule** (Implementation › ECA Rule, `dev/Implementation/Rules`) lists the active SECA, EECA, EmECA and gitECA rules
with their files, in load order, a replaced rule under the one that replaced it. A rules file opens in the **ECA view**:
its rules with their attributes, condition and actions (in the composer); Add a rule, Remove, Move. **Try the
condition** runs a rule's condition in the sim against a context: its service's last Try, any JSON object (a record of
an EECA's entity), or for a gitECA rule **Against a push**: the hosted repositories its `repository-pattern` takes,
their latest changes from the push log, and a change's contexts as its events had them, each marked when the rule would
not run on it. A context is kept with **Save as fixture** (`test/fixtures/<name>.json` of the rules file's component, or
the site's). **Run the trigger in sim** runs the rule's service call or entity operation with it and marks the rule's
actions; **Save as spec** writes a feature into `test/<RulesFile>.spec.js` that runs the trigger with the fixture and
checks the messages and rows it made (a gitECA rule's condition only, as a spec replays no push; an EmECA rule has
none).

## The screen builder

**Screen** (Implementation › Screen, `dev/Implementation/Screens`) is the screen tree as the screen facade mounts it, a
level at a time, each screen with how it is mounted, its menu index, default and modes; Set default and menu index, Move
(each file naming the old location saved naming the new one), Remove (refused naming what references it), and New
subscreen from a gallery archetype, with a live preview of each. Under an upstream screen a new subscreen is the site's,
mounted by its `screen-extend`. A name that the parent, upstream or the component's own, has a subscreen of from another
place is refused.

A screen opens on the **design canvas**: its real render in a frame, from the tab's unsaved buffers, each widget stamped
with its source. A click selects the element; the Outline (the block tree) and Properties (from the schema digest) edit
it. An upstream screen opens in **extension mode**: every edit goes into the site's `screen-extend` of it, the file the
render reads (`screen-extend/<component>/screen/<path>`, or `screen-extend/<path>` where only that is there): form
merges with `after=`, widgets after, before or inside a named container, Replace section, Override transition, Actions
before and after. Such a file opened itself is shown on the screen it extends; one whose short path fits screens of
several components is refused, naming them. The Extension points list names its anchors; an unnamed anchor is reported
with the nearest named one, and a full-tier user with upstream editing on gets Add an anchor here. The intents: Add
column, Add field (placed in the form's `field-layout` or columns), Add filter, Add section, Add button (a transition
calling a service and its link) and Add row action. A double click edits a label's or link's text in place.

A **`.qvue` screen** is one tab of its two files: Design (the page framed, rendered from both unsaved buffers, an
element selected by its stamp and edited, moved, removed or inserted beside), Text .qvue and Text .xml, saved together.

## New components

Repositories' **Create component**, and `./moq component-create`, make a component from the template
`runtime/components/dev/template` the same way ([the component template](../../runtime/components/dev/README.md)):

| Kind | `--kind` | What it holds |
| --- | --- | --- |
| App | `app` (the default) | Screens and a REST API (`--screens`, `--rest` for one alone), entities, services, security, demo data and specs |
| Data only | `data` | Seed and demo data |
| Native | `native` | `Cargo.toml` and `src/` with `submit_component!` and a Rust service, built by `./moq build` |
| Theme | `theme` | A theme of the `/qapps` shell and its style sheet |
| Skill pack | `skills` | A skill, a suggested prompt and retrieval cases for agents |
| Dev tool | `dev-tool` | Mock services and a test data screen, `purpose="dev"`, in `runtime/components/dev` |

A **Git remote** (`--git-remote`) starts the repository with that remote as origin: https with no user part, ssh,
`git://` or `user@host:path`, never a credential or a local path. A name whose package is another component's (`org`,
`moqui`, `mantle`), or a theme named as a webroot path, is refused. **Depends on** (`--depends`) names the components it
uses, each of which must be loaded here; only a component of the dev set may name one that loads only on dev.

**Load it now**, ticked by default, loads the new component at once, with no restart: its tables, conf, services,
screens and skills, then its seed, seed-initial and install data, which say who may open its screens. The page then links
to its app. Its demo data is loaded with Technical Design › Initial Data or System › Components › Load Data. A native
component is left for the restart after its Rebuild, which loads its data too. When a load fails, the component stays as
it was made and the message says why.

Repositories' Create site component makes the site component (`extend-entity`, `screen-extend`, seed data
and SECA files ready), names it in Settings and loads it the same way. **New component** in the Overview's header, over the
Workspace's files and on System › Components opens the Create component dialog.

One service call does it all, for a page of a site's own (a user's session with the full tier, on a dev instance):

```js
ec.service.sync().name('org.moqui.devaide.WorkspaceServices.create#Component')
    .parameters({componentName: 'my-shop', kind: 'app', load: true}).call()
// out: location, componentName, loaded, report, and restartReasons when it was not loaded
```

**Found, not loaded** on Repositories lists the components in a component directory that are not loaded, such as those
got, cloned, or made at the command line, with why one cannot be loaded now and what loads first. **Load** and **At Next
Start** are for a user in `ADMIN`, signed in within five minutes, since the code may be anyone's
([Component-Deploy](Component-Deploy.md#loading-a-component)).

Dev AIDE and the component template are in the dev set: a server made with `./moq archive`, or an image, has them only with
`--with-dev`, and loads Dev AIDE only with `instance@purpose` `dev`.

## Dev Assist

Dev Assist is the `dev` agent of the Assist drawer, picked by default on Dev AIDE pages, with its skills and recipes
(`skill/`, `skill/recipes/`: add a field and show it, a list column, a filter, a picklist, a status flow, a related
section, a button that calls a service, a list and detail, a spec from a Try). A recipe that changes a screen, form
or entity asks for its trace first, and one that starts from a design (a data statement and an outline element for a
field, a Screen Outline for a list and detail) writes the design's link with its tag in the same change set.

Development work takes more turns and context than app use: the agent's row sets 200 turns, an hour a run and a
window of 128k tokens (`maxSteps`, `maxRunSeconds`, `minContextWindow`), and a model with a smaller window is flagged
in the context meter ([Assist, Turns and the window](../ai/Assist.md#turns-and-the-window)). A large change may need
far more than 128k. An agent administrator finds the models under Settings › Dev Assist's models: the bindings of the
features, and Dev Assist's page with the model it would run on now.

**A repository's AGENTS.md** (`src/agent/agents_file.rs`). Dev Assist and its workers, each agent that is offered
`source`, `check` or `propose_edit`, are told the `AGENTS.md` at the top of each root their session reads, once in a
conversation, in a note after its first message that stays in the history. A root whose AGENTS.md is followed (Settings ›
Roots, [the Workspace](#the-guided-tools-and-the-workspace)) is told as "Instructions of repository <root>": its text as
committed at the head of the root's main tree (never a working tree's, which an agent may have written), in a
`<repository-instructions root="…">` block that no text of the file can close, cut at `agents-file-max-chars` (16,000,
for all followed roots together, shared out alike) with where to read on; or, when the model's window is under
`agents-file-min-window` (100,000 tokens), a line naming it to read before changing files; a later step on a model of the
other kind is told it again its way. While the main tree holds a merge request that was checked out (its branch
`mr/<number>`, or the ref `refs/moqui/merge-requests/<number>/<commit>` that Check out keeps, with commits the default branch
has not), the text followed is the default branch's, and the merge request's own is named as information. A Fetch and a Check
out ask the server of the merge requests kept and delete the refs of those that went into the default branch, and of those
that were closed or went into another branch once no branch here holds them. After a squash or a rebase the default branch
has none of the merge request's own commits: delete the local `mr/<number>` then, for the owner's text to be followed in a
branch made from it. The same is so of a repository developed in a branch that is not its default: with `main` the default
and work in `develop`, a merge request that went into `develop` has commits `main` has not, so `main`'s text is followed until
`main` has them. Where `develop` is the branch the owner keeps, make it the default branch on the server. Settings › Roots
says beside AGENTS.md (Followed now) which branch's text is followed and why. Another root's is
a line that it is information by the repository's authors, which `source` then answers marked untrusted, each page and grep of it.
An `AGENTS.md` of a folder below a root's top is named in the answer of the first `source` read of a file under it in a
conversation, by the same rule, and in what `propose_edit` wrote in such a folder; that it was named is kept in a row
(`DevAideAgentsFileNamed`), so it holds after a restart and on any node, and is swept with its conversation.

**The role skills** (`skill/hemp-*.md`, [plans/archive/Dev-HEMP.md §10](../../plans/archive/Dev-HEMP.md#10-agents)) do or draft the
HEMP steps, each citing the sections of the [book](../../runtime/components/dev/dev-aide/book/README.md) it works from,
which the agent reads with `source`, and each writing only through `propose_edit` change sets:

| Skill | Role | Does |
| --- | --- | --- |
| `hemp-interview` | Business Analyst | Writes what the Expert User tells as activities by the book's rules, parks crosscutting ideas as Ideas to Incorporate, proposes splits into detailed stories, asks what is missing; on a story it is given, finds what the save's checks cannot (a passive sentence, a why, a design idea) |
| `hemp-analysis` | Business Analyst | For each activity not analysed, searches the upstream components through the index and proposes an overlap naming their screens and services, or a gap |
| `hemp-outline` | UI Designer | Drafts Screen Outlines from the gap activities, each element linked to its activities; never writes a board, and says to use Draw sketch for a layout sketch. From an attached **drawing** (a photo of a whiteboard, a paper sketch, a mockup) it says what it reads, outlines what an activity needs, and asks about the rest; it needs a model that reads images |
| `hemp-data` | System Architect | Writes Data Statements from the activities and the outlines' fields, proposes their mapping and the model's extensions, each statement's link with its tag |
| `hemp-review` | each role | Compares an implementation with the design or story it came from, found by the trace, and lists the differences; the review's marks stay the user's |

On the HEMP screens the drawer offers prompts that name the artifact open and load the role's skill: Check this story
and What comes next in this story? (Process Story), Incorporate the open ideas (Requirement Statement), Analyse this
story (Existing System), Outline the gaps of this story and Review this outline's screen (Screen Outline), Write data
statements (Data Statement), the review of a process outline's or an interface's service, and Review what was built
for this story (Review). The evaluation tasks of the interview, outline and data skills are in
`test/agent/dev.agent.js` with the others ([Tests](#tests)); the drawing's is in `test/agent/hemp-drawing.agent.js`, run when asked
with a model that sees.

Its tools ([Assist, Development tools](../ai/Assist.md#development-tools)):

- `artifact`, `source` and `check` read the index, a file or element, and the checks of a file or of proposed text (an
  XML file's schema, references and expressions; a JavaScript file's syntax). An `artifact` answer names the site
  components of Settings (`siteComponents`), so the agent puts an extension there without asking. `source` also lists
  the roots and a folder's files, and `grep` finds lines in a file or in a folder's files (as Search in files does); a
  long answer comes in parts that fit the model's result cap. Plain Assist has none of these tools, and its `discover`
  names Dev Assist for them.
- **`propose_edit`** is the one write: a **change set** of files (XML operations, exact replacements, a whole text, or the
  file deleted, whose text the card shows), each checked before it is shown. Its card in the drawer reads as artifacts ("Entity `Example`: + field `dueDate`",
  "service update#Order: its script changed"): of an XML file each part that differs, of another file its count of lines,
  with titles you may reword, and **Preview** (the app page rendered with the proposal in place, under a read fence),
  **Accept all**, **Review** and **Reject**. Review opens the change set in the Workspace, each file a merge of the
  disk's text and the proposal with Accept and Reject on each chunk; Save accepted saves them. An upstream edit while
  the lock is on comes back as a problem with nothing proposed.
- **`preview`** takes three pictures of an app page: light, dark and 390 px wide, each from the page's top to its end (a
  long page is cut where its picture would have to be made smaller). With `files`, as `propose_edit` takes them, it shows the proposal in place, as the card's Preview does,
  and writes nothing; else the files as saved. The agent looks at a screen whose layout it changed before it says it is done,
  and the pictures show in the step. The server's own browser opens the page as you under a read fence, with what may not go
  to AI covered, so it needs a model that reads images and what [Assist, Screenshots](../ai/Assist.md#screenshots) says. It
  works in Plan and is never judged. A proposal that does not parse or compile comes back with its problems, and one whose page
  would call a service that acts outside the database as it is drawn is refused with its name. It shows neither an open dialog nor what you typed.
- **`try_service`** runs a service in the sim, as it is saved, as a change set of yours defines it, or as files it
  names. As proposed, its code reads only the components' files and the sim's rows, with no encrypted value: no `.env`, conf secret,
  environment or SQL text, and few of the framework's Rust services
  ([Attack-Surface-Dev](../security/Attack-Surface-Dev.md#tiers-as-the-services-check-them)). What needs those is tried once it is written.
- **`run_specs`** runs a component's regression specs (`test/`, not acceptance, load or agent specs; at most
  five a call) as `moqui test <component> --spec ...` does, in a scratch database of the run's own, and answers each
  feature's result and each failure's text. A spec of `test/client/` runs as
  `moqui test-client <component> --serve --spec ...` does, in a browser against a server of its own; the picture of a page
  that a feature failed on goes with the answer (four at most) and shows in the step, with what the page said beside the
  failure. A dev instance only.
  - **What it tests** is the conversation's own tree, as its files are saved: its worktree where it has one, the main tree
    else. The answer names it (`worktree of mr-mantle, 3 files changed`; committed on its branch or not, what differs from
    where it left the main tree, compared by content and not by git's index), so a result is never read as another tree's. An add-on the conversation has no worktree of
    runs as its main tree has it, and the answer says so. The specs run on the server's own `moqui`: when the tree changes
    Rust code (`crates/`, a component's `src/`, a Cargo file) or a file built into `moqui` (the framework's `template/`,
    `MoquiDefaultConf.xml`) the answer warns that they say nothing of it, unless the agent [built a `moqui` for
    that tree](#builds-of-rust): then they run on that one, and the answer says so. What is later than the server's `moqui` in the main tree counts too, so also what has landed since, in a new worktree.
  - **Where**: in [a container](#the-container-for-agents), several at once; one past the count waits, which its line
    says. Where there is none (no engine, no image, turned off; for browser specs an image with no Chromium) the same tree is
    put together in a folder under `runtime/tmp` and runs on this machine, one run at a time, for five minutes at most; a
    conversation with no worktree runs the server's own tree there. The answer says where and why.
  - **With no container a worktree's changes are asked for**, since nobody judged them and they run as the server's user:
    the card says why there is no container, names each changed file and shows what the first twenty change (not
    the text of one named as a secret's), and what runs is
    those very files or nothing. Auto-approve judges it, and Plan refuses it. In a container, and with no change, it runs
    without asking in every mode.
  - A run in which no feature ran (none matched `feature`, or each was skipped) is no pass: the answer says that nothing was
    tested.
  - Over [MCP](../ai/MCP.md) a key or grant that only reads cannot call it, since a call may ask for an approval.
  - What a run prints is the model's as untrusted text. Stop ends it with its server, database and browser, as it ends when
    this server does; the server's `moqui_conf__` settings, and the defaults of its start (`moqui_conf_default__`), never
    reach it.
  - Each run in which a feature ran to its end is kept for 30 days with the hash of the tree it tested and what came of each feature
    (`moqui.dev.DevAideSpecRun`), which the steps of a test scenario show ([The results of the specs](#the-results-of-the-specs)), but not one on
    the server's own tree. The hash is of the files' content, committed or not, and leaves out the spec files (`*.spec.js`) of the other
    components, which the run never runs; their libraries and fixtures stay in it, as a spec may load them. It leaves out the
    review files (`hemp/review/`) of every component too, which hold only marks and notes and which no spec reads; the other `hemp/`
    files stay in it. A run before a commit of exactly what it tested, before an edit of another component's spec or before a mark in
    a review counts on the landing's card. (A run kept by a server from before the review files were left out has another hash:
    it is an agent's copy, until the specs run again.)
- **`container`** runs one command line of the agent's (`bash -c`) in [a container](#the-container-for-agents): a search, a formatter, a
  script, `moqui check`, or a server started in the background and asked with `curl` in the same line. `terminal` stays for your
  own sessions and for what must run on this machine.
  - **Each call starts anew** on the conversation's tree, its worktree where it has one, at `/workspace` or in the folder of
    `root`. Nothing of it stays, so it needs no approval in any mode. There is no network and no `.git`. A `moqui` it runs is the server's own,
    and the answer warns when the tree changes Rust code, or the one [built from the tree](#builds-of-rust).
  - **It builds Rust**: a line with `cargo check`, `cargo test -p <crate> <name>` or `cargo lint` is a
    [build](#builds-of-rust), with its own limits; `build: true` says so for a script that runs cargo. Of a long answer the errors
    come first.
  - **The answer** is the exit code, the end of what it printed, with the whole as the result's artifact (`data` reads it by lines
    or by text), and the files it changed. All that the command wrote is untrusted text to the model.
  - **`keep`** names by globs the changed files that come back (`src/**/*.js`, `data/*.xml`), for a formatter, golden files or generated
    code. They come back as one change set with `propose_edit`'s checks and card, under [the rules of an edit](../ai/Assist.md#auto-approve): in the worktree
    Manual asks and Auto-approve lets it through; in the main tree it is judged; Plan refuses `keep`. The other changed files are
    named and dropped; those that git ignores are only counted.
  - **What never comes back**, whatever `keep` says: a link, a part of `.git`, a file that git ignores, a change of permissions, what is
    no text, a name that would be taken for another file's, a file in a main tree when the conversation has a worktree, and a file that changed here meanwhile. The answer names
    each with why. Nothing comes back of a command that was stopped, nor more than 200 files, 4 MB of them, and
    `generated-max-bytes` (16 MiB) of generated files at once. A file that the head of the repository's main tree marks
    generated (`linguist-generated` in a committed `.gitattributes`; a worktree's own counts for nothing) comes back up to
    `generated-max-bytes`, where another stops at `max-edit-bytes`: make one again with its generator, never by an edit.
  - It needs the extend tier on a dev instance, and is off where the container is, which its answer says.
- `vcs` (git reads and writes, each write an approval, a push's naming the work items in its commits' messages with the words before
  them and the time after; the server is told that an agent pushed (`-o moqui-agent`), so those words move no task of an MR Moqui server; a site extender's push is Publish, whose `activities` name the
  activities its commit delivers as `Activity:` lines, checked as Publish's own picker's are; `worktree`, `merge_main` and
  `land` for [work in a worktree](#work-in-a-worktree)) and **`hosting`**: a
  connected group server's merge requests, review threads, checks, a job's log and failed tests, and an issue, as
  untrusted data; it opens a merge request, comments and replies only by your approval, never approves, merges,
  re-runs, resolves or signs, and is refused the diff of a merge request whose authors have not signed.

**Plan** (a mode of Dev Assist, [Assist, Modes](../ai/Assist.md#modes)): it looks, tries services in the sim and runs
specs, changes nothing, and ends with a plan you approve or send back with what to change. Approved, it does the steps,
each change still asking. `propose_edit`, a real `try_service` run, the git and group
server writes and what `terminal` types are refused until then; `terminal` may read a session when you let it. Its
plan is kept in a `.md` file, which it writes without asking: in `plans/assist/` of the site component or the project you
develop that it is about (the framework's checkout too), or `plan/assist/` when that has no `plans/` folder, never over a
file that was there before. Name another place in a `plan/` or `plans/` folder if you want it there. You can read it, edit
it and commit it as any file, and a plan you did not decide on in time is there when you say "go on with the plan".
The plan's card has the plan to read, edit and approve, and links to its file in the Workspace (`dev/Workspace?location=`
with a `component://` location or a path opens any file). Shift+Tab in the message, `/plan` or the chip under it turn
Plan on ([Assist, The drawer](../ai/Assist.md#the-drawer)).
When its work is complete Dev Assist deletes the file, with its last change set where it can, unless you ask it to keep
it; a plan partly done keeps its file.

**Auto-approve** (a mode of Dev Assist, [Assist, Auto-approve](../ai/Assist.md#auto-approve)) is there when the server has it on
(`moqui_conf__llm_facade__auto_approve__enabled=true`; off by default, on in the development conf). A classifier lets safe
changes you asked for through, asks you about the others and denies what looks harmful. Every change set in a main tree is judged, specs and
docs too, and so is every line typed in a terminal, each by itself. **In a conversation's worktree** its edits, deletions and
commits on the branch made with the worktree run without asking and without the classifier, since nothing there is live; a commit that
runs a git hook is judged, as is a command in a terminal, with the files nobody judged named, and Manual still asks for each. A commit
that you did not approve yourself is not signed. So have it work in a worktree for what you want done alone ([Work in a worktree](#work-in-a-worktree)); what lands from one asks. Opening or ending a shell, a push, what goes to the group
server, deletions, and files that decide security (conf, `.env`, permissions, agent definitions, `AUTHORS.md`, CI) always ask.
Any model may be the judge; the dialog, the mode's menu and System › LLM › Models say which one it is and how it did in our test.
A step it let through has an "auto" mark with the reason; one it denied has **Allow once**. Say what you want done and what
not: it goes by your own words, and not by what you paste. It is a convenience: it misses some acts that go too far, so commit
before you turn it on, and review what it let through with `git diff`.

In the thread each call is a line that says what it works on: the file and lines `source` reads, what `terminal` types or
waits for, the command of `container`, the component and specs of `run_specs`, the files of a change set
([Assist, Tool lines](../ai/Assist.md#tool-lines)). A short result ends it (`180 lines`, `32 passed`), and under
`run_specs` the last feature's result shows while the specs run, as a command's last line does under `container`.

Dev AIDE's own writes (a file, a git command that changes a repository, a call of a group server) never run under an
agent's fence or in a sim: `try_service` refuses them, and the writes refuse themselves.

Agents outside the app edit files on disk, the watcher makes that live, and they read the index and the checks through
`moqui check`, `moqui refs`, `moqui lsp` and the MCP tools `artifact`, `source` and `check` ([MCP](../ai/MCP.md)); the
coding-agent skill (`runtime/components/base/framework/skill/moqui-coding-agent.md`) says how.

### Workers

Dev Assist may give work to three other agents, up to three tasks at once, and goes on meanwhile ([Assist, Workers](../ai/Assist.md#workers)). Each
has a card under its answer, with its state and what it spent.

| Agent | For | Uses |
| --- | --- | --- |
| `dev-explore` | One question each: where a thing is, how it works, what uses it | `artifact`, `source`, `check`, `vcs` (status, log, diff), and `data` for the rest of a long result alone |
| `dev-review` | Finished work, read with fresh eyes: its faults, the worst first | Those, with `run_specs`, and `container` with no `keep` |
| `dev-implement` | One piece of work, in a worktree of its own, up to a commit | `artifact`, `source`, `check`, `propose_edit`, `try_service`, `run_specs`, `container`, `vcs` and `skill`; no `terminal`, `hosting`, push, `page`, `screen` or `browser` |

- **Two only read.** The rules of their tool policies say so, and not their prompts: the last rule offers nothing but the tools above, also of tools
  that are added later. So they work in Plan too, where an exploration belongs. `dev-implement`'s last rule is the same; it writes, so Plan gives it
  nothing, and in Manual each of its writes asks.
- **A worker's task ends with the roots** it reads, each with the folders at its top, so that it names a file as the tools do
  (`mr-moqui-base:crates/…`). A name that leads nowhere is answered with the roots that have its whole path (a root or a component
  that is not there, or a path alone), or, in a root that has no such file, with the others that have a file at that path;
  an unknown root or component with those there are.
- **They read your conversation's tree**: its worktree where it has one, with what is not committed, else the main tree. They write nothing there. A worktree that is removed while
  a worker reads it is gone for that worker: it says so, and reads no other tree in its place.
- **The reviewer gets your request and the change**, and nothing that the agent which made it thinks of it. The server adds the change to its task from the
  tree: the lines themselves, or only the files where they come to more than 24,000 characters, which it then reads one at a time. With no
  worktree it is the files that this conversation's change sets wrote in the main trees; whatever else is not committed there, yours or another session's,
  is named with no line of it, and the call's line says how many. The text of a file with a secret's name, or that git ignores, is left out, and what looks
  like a secret in another is `[redacted]`. With nothing changed no reviewer starts. Leave the files alone until the review is in.
- **An answer has a form**: what was found, each fact with `file:line`, and what was not looked at. The specs that a reviewer ran count on the card
  of a landing as your conversation's, and it says that the reviewer ran them.
- **When**: separate questions, a wide search, separate pieces of work, a review of finished work; not for one file. Ask for it in words ("have it reviewed") or leave it to the agent; its
  skill `dev-delegate` has the practice.
- **Their models**: with none set they run on the model of your conversation. System › LLM › Models has a feature for each (`dev-explore`,
  `dev-review`), so a local or a small model may do the searching and a strong one the review: `<bind feature="dev-explore" model="qwen4"
  reasoning="low"/>`. One that keeps to local models under a remote Dev Assist has its answer wait for you
  ([Assist, Workers](../ai/Assist.md#workers)).
- **Their rules** are yours to change and to reorder (System › LLM › Tools › Policies); a load of the seed leaves them as they are. They are
  seed-initial, so an instance that had Dev AIDE before them loads them once, `./moq load -l
  runtime/components/dev/dev-aide/data/DevAideWorkerData.xml`; until then the two have no tool.

**Workers that write** (`dev-implement`, or an agent of your own whose rules let it write; `src/agent/workers.rs`):

1. `delegate_task` takes `paths`, the files or components the worker changes; it needs them. A task holds them, each as its
   repository and its path there whatever name it was given by, until its work is taken or dropped; another with one of them,
   or one inside or around it, is refused: a check against a bad split, not a lock.
2. Your worktree of each repository they are in is made if you have none, and must have nothing uncommitted. The worker's own
   worktree begins at its last commit, on the branch `agent/<conversation>-<task>`, before its run begins. Making them asks
   nobody, so where git would run a program of this machine as it fills a worktree of that repository (a hook, a filter or a
   monitor, by its settings, read in the main tree as `vcs worktree` reads them) the task is refused (`runs_here`); make your
   worktree with `vcs worktree`, which asks, and do that work yourself.
3. The worker edits, runs specs and commits there alone, as you do in yours: in Auto-approve that runs unjudged. Any other
   tree, a push, `land`, `worktree`, `take` and `drop` are refused it; its `merge_main` merges your head. Its answer names its
   commits and the specs it ran, with the tree they ran on.
4. You read a task's change with `vcs` `diff` and `task`, then `take` it: one merge commit in your worktree, which asks
   nobody in Auto-approve. Tasks are taken one after another; one that conflicts is refused with nothing changed: send it back
   (`task_send`, to merge your head) or make that part yourself and `drop` it. When all are in, run the specs of the whole and
   have it reviewed; you are asked once, when your worktree lands in the main tree. That card names each task taken and the
   specs its worker ran on its own tree, which is not what lands.
5. A taken task's worktree is removed with its branch; `drop` removes one and keeps its branch. One with changes in no commit is
   kept and named. A worker's worktree is ended by its task, or with your conversation (then as a session's), never by the
   sweep of its own conversation, which is never archived.
6. One that keeps to local models under a Dev Assist elsewhere gets no such task, as it would write nothing.

Their evaluations (`test/agent/workers.agent.js`, `review.agent.js`, `explorers.agent.js`, `implement.agent.js`; [Build-Test](../Build-Test.md#agent-evaluation)) plant a change in a
worktree of this repository. One that is killed (`kill -9`) leaves its scratch runtime under `runtime/tmp/mt-<pid>-...` with that worktree and a running
Postgres, and the branch `agent/scratch-<pid>-...` in this repository. The next `moqui test` of any component removes all four.

`vcs` with `diff` and no path, or with `against` `main`, answers what the conversation's work changes, committed or not, for any of them and for Dev Assist
itself.

### Work in a worktree

**Sessions** (a Workspace tab) makes a git **worktree** of a root for an Assist conversation, on a branch of its own
under `runtime/worktrees`, so two sessions do not share uncommitted changes; that conversation's file and git tools work
in it, and `run_specs` and `container` run on it. A worktree is not loaded: its files are checked and committed there, not run live, which its banner says. When
the conversation is archived (Assist's History › Archive) or deleted, a clean worktree is removed (its branch stays) and
one with changes is kept, with a notice; a conversation whose run is still at work keeps its worktree until a sweep job
ends it. One whose directory is gone stops the conversation's dev tools, which never work in the main tree in its place:
go on in a new conversation.

Dev Assist makes one itself with `vcs` action `worktree`, always on a new branch (`agent/<conversation>`, with a number when that is
there): free in Auto-approve, where it offers one for work of any size, asked for in Manual, refused in Plan. A conversation may have
one of each of several roots. `merge_main` merges the main tree's branch into the worktree, where a conflict stays until the agent
has solved and committed it. Where git has no name and email for a commit, a merge or a landing, the work stays in the
worktree and the agent passes on to you [how to set them](#the-workspace-with-git).

**Landing** (`land`, full tier) merges the branches of all the conversation's worktrees into the branch their main trees are on,
each with a merge commit, and never pushes. You are asked each time, in Auto-approve too, and Plan refuses it. Every repository is
looked at first, with no file touched, and where one cannot land none does:

- work in a worktree that is in no commit, files that git was told not to look at (`assume-unchanged`) among it;
- a conflict (worked out with `git merge-tree`, git 2.38 or later), which the agent solves in the worktree with `merge_main`;
- a file that the landing changes and that is not as it was committed in the main tree, one that git ignores among them, also in a
  folder whose place a file takes; a merge or rebase that is not finished, or no branch. What else is changed or staged there stays
  as it is, and the card names it;
- more than 1,000 files that decide security or run here: a card names each.

The card shows, what decides first:

- the branch, where it lands, and the commits; how many files are not shown whole, with the `git diff` that shows all;
- the specs that ran on **exactly the files that land**, how many and those that failed first. A run before a later edit, or of
  specs whose tree holds nothing of what lands, is counted apart and not shown, and one whose tree had only a part says what it
  ran without. None is shown when the main tree has commits that the worktree has not. A line says when Rust code changed, which the
  specs ran without;
- what goes live: an entity file changes the database, which taking the landing back does not undo; services, rules, screens and
  scripts run from then on; Rust code once moqui is built again;
- the hooks and filters that git runs on this machine as the files come in, one the landing brings among them, and the hooks for a merge
  commit (`pre-merge-commit`, `prepare-commit-msg`, `commit-msg`) that the repository has and that are **not run**;
- every file with its change, each opened by itself: first those that decide security or what runs, then those this machine
  runs once landed, then the others. Those that decide are the files of [the list that always asks](../ai/Assist.md#auto-approve),
  but a file of data goes by the rows it would load before and after, read as the loader reads them: one is marked when those that
  decide who may do what are others, load for another type or cannot be read, and when it calls other services as it loads, wherever the file is. The words of documents and of a
  test's code do not count. Every file with a mark is
  named and shows a part of its change, the short ones whole: one file at most 800 lines, the card 400,000 characters, and
  what is cut stands beside its name. The text of a file named as a secret's is not shown, and a character that shows nothing, or hides
  others, is shown by its number.

**A clean build.** A spec run on a `moqui` that the agent built is its word, as its commands could change that binary. **Build
clean and run the specs**, on the card in the drawer while it waits for you, has the server build `moqui` from what would land,
itself (`cargo build -p moqui --bin moqui` in a container of the kind and limits of an agent's build, with no network), with a
volume made for that build alone as its `target`, which no command of an agent's ever had and which is removed when the build
ends, by a failure or Stop too. Then it runs on that `moqui` the specs that the card names, each group once. A whole build takes
some minutes and some 17 GB of disk while it runs, so it goes on in the background, one at a time for you and no more at once on
the server than `agent-build-slots`, waiting its turn among the builds. The card shows what it does, then what came of it, and its specs read again: each run is kept as
one of a clean build, which the card counts and marks (`on a clean build of the server's own`) with the Rust that lands, and its
line on Rust code is then of the other runs alone. Where a file that `moqui` is built from changes meanwhile, that run is not kept
and nothing more runs; a run whose tree is not what lands is not counted, as any run. A run's tree has only the components its
specs need, so each run keeps the hash of the whole tree its `moqui` was built from too: when Rust code of another component is
another since, the run still counts as a run, and the card says that it is of an earlier state of the Rust code. Where no container runs for agents (no engine or image, no Rust in
the image, `agent-container` off) the button says why and does nothing. It is the full tier's, as landing is. The terminal client
has no such button.

In the terminal client the same stands as lines in the approval's box, whose Approve works once they were scrolled through. The card
in a chat room names the files with no line of them, as everyone in the room sees it: the person who asked opens the conversation in
Assist and approves it there. It is never approved over a mesh.

The commits and the tree you were shown are held: a commit made meanwhile on either side ends that approval, and the agent asks again.
The merge commit is made of that tree beside the working tree, and signed as git is set up, as you approved it. Only then git brings
the main tree forward to it: a signature that fails, an edit of yours in its way or a commit made or taken back meanwhile changes
nothing. Where a folder cannot be written, git stops there: no commit has landed, the files it had written by then are changed,
and the answer names them. Then the files are reloaded and the artifact index is brought up to date as after a pull. The worktree stays, as the conversation goes on.
With two repositories each merge is checked before the first is made; should the second fail all the same (its signature, an edit made meanwhile), the
first stays and the answer says what is left. Each landing is in the audit (`DAA_GIT`, `land`).

### The container for agents

What an agent's specs and commands run in (`run_specs`, `container`), where Podman or Docker answers on this machine.

- **The tree.** Each run has a whole checkout of its own at `/workspace`: the files git lists (tracked, and untracked but
  not ignored) of mr-moqui and of the components it needs, with the session's worktrees in place of their main trees, and
  the built browser libraries. So `runtime/.env`, the database, the certificates and every `.git` are never in it, nor an
  untracked file with a secret's name (the run's notes name each); the files of `runtime/conf` are as they were committed. The components are those
  the one asked for declares with `depends-on`, or all that are loaded when it declares none; a command of `container` has them all.
- **What it is kept to.** No network, ever; a read-only root; no capability; a user that is not root; the `agent-run-*`
  limits of the [settings](#settings). Runs past `agent-run-limit` wait in line. What a run leaves is compared with the tree
  the server made, and its container and tree are deleted at its end; a job every five minutes removes what a stopped
  server left. A container shares this machine's kernel: it is a good wall against mistakes and against a text that steers
  the agent, not against a kernel exploit.
- **The engine.** The one `DOCKER_HOST` names, then a rootless Podman, then Docker: the first that holds the image. Docker's
  daemon is root, and the container's user is a real one of this machine, so the wall is thinner there.
- **The image**, `localhost/moqui-agent`, is made on this machine and never pulled:

  ```sh
  podman/build.sh --agent-image --chromium                    # without --chromium: no browser specs
  podman/build.sh --agent-image --chromium --engine docker    # for Docker, where Podman is installed too
  ```

  `--rust` adds what [builds](#builds-of-rust) need. It is on this system's own release (on an older one than Debian 13 or Ubuntu 24.04, on those), since the server's own
  `moqui` is mounted in it, read only, and needs a glibc as new as the one it was built with: make it again after an upgrade
  of the system. On macOS and Windows the server's `moqui` does not run there, so the image is `moqui-build`, when its
  `moqui` is of the server's version. A server that runs as root has none of this: a container never does.
- **Settings** shows whether it is on, whether Rust is built there, or what to do; **Check the image** starts the server's `moqui` in it, as the first run
  does.

- **In the desktop app's Flatpak** the engine, `git` and `cargo` are the computer's, once you have allowed the app's
  Developer tools outside its sandbox ([Downloads](../Downloads.md#the-desktop-app-on-linux)).

### Builds of Rust

With the image of `podman/build.sh --agent-image --chromium --rust` an agent builds and tests the Rust of its tree with
`container`: the same container, with no network, and besides the tree

- **the toolchain** of `rust-toolchain.toml`, as it was when the image was made. A tree that asks for another is refused, with the command that makes
  the image again;
- **your crates**: `registry` and `git` of cargo's home (`CARGO_HOME`, or `~/.cargo`), read only, and nothing else of it, with
  cargo offline. A crate that is not there fails, and the answer says what to do: `cargo fetch` on this machine, by you or as a `terminal`
  line you approve, with `--manifest-path <worktree>/Cargo.toml` for a worktree's. Start it in the main tree, as the answer says: cargo reads the
  `.cargo/config.toml` of the folder it starts in, and an agent may have named a program in its worktree's;
- **a build slot**: a volume of the container engine as `target`, so the next build makes only what changed. It is yours alone for that
  repository: your conversations, their worktrees and the main tree share it, one build at a time. A second one of yours has another while there
  is room for it. There are `agent-build-slots` of them; the one longest unused makes place for another person's.

A whole build of the framework takes minutes the first time (four on eight CPUs, two more for a check), and a check after a change
in `moqui-core` some ten seconds. A slot takes about 17 GB after `cargo build -p moqui` and a check, 21 GB with `cargo lint`, on the
disk where the engine keeps its volumes (`/var/lib/docker`, or `~/.local/share/containers` for a rootless Podman), and the Rust of the image 1 GB.
A build past `agent-build-target-mb`, or two million files, or that leaves the disk too little, is stopped and its slot emptied; the five-minute job empties those that are too large or were not built
in for 14 days, and `./moq tidy-cargo` all of them. A server's job removes only what that server made for its runtime: the slots of a
deleted checkout stay until you remove them (`docker volume rm`; the label `moqui.devaide.runtime-dir` says whose a volume was).

Once a build has left a `moqui` (`cargo build -p moqui`), `run_specs` and `container` run that one in place of the server's, as long as no
file it is built from changes: the server knows it by the hash of those files, which it takes itself before the build, and drops it when the
command changed one of them, put back or not. It runs in a container and never on this machine. **It is no evidence for you**: the agent's
commands could put anything there, so the card of a landing names a pass on it as not counted, beside the note that the Rust which lands was not
tested by the server. A clean build from the landing's card tests it, or build and test it yourself, or with CI.

Builds wait in a line of their own, so a long one does not hold up specs, and have the `agent-build-*` limits of the
[settings](#settings). Their memory is this machine's: 32 GB with both slots in use, unless you lower it. Where less is free a build has what there is but for 1 GB, with a job of
cargo's for each 2 GB, so one runs on a laptop of 16 GB too, slower: the first build took twelve minutes with 6 GB. It needs 6 GB, and says so where that is not there. Settings shows what holds
on this machine now. Agents' containers have a quarter of everyone's share of the processors when others want them, and are ended first when the
machine runs out of memory.

## Tasks

**Tasks** (`dev/Tasks`, and the Workspace rail's Tasks) lists your open tasks from a task source: `mantle` (this
instance's Mantle work efforts assigned to you, when Mantle is loaded) or another Moqui instance over REST (Another
instance's tasks: a base URL, your user name and an access token there, kept encrypted); Tasks from and Open in pick
the source and the task app (IronStone Projects and MarbleERP by the conf's `task-app` elements, those a group server
offers, and those added in Settings › **Task apps**: a title, and a project's and a task's path on this server with
`{projectId}` and `{taskId}`; the extend tier adds one, and who added it or the full tier removes it). A task has Open (in the task app), Copy key, Use in commit, **Set current** (the root's commit
messages get its trailer) and **Branch** (`KEY-first-words`). Quick create makes a task on this instance through
Mantle. A task key is one short line; one that is not is refused.

## Group servers

A **group server** is a production instance a team's dev instances share: it hosts the repositories, the work items and
the LLM gateway (a team's BOSS Projects server, or moqui.org's Smithy). Its setup is in
[Run-Deploy](../Run-Deploy.md#dev-instances-with-a-dev-group-server).

**Connect** (Settings › Group servers): give its address, choose how to sign in (the server's identity providers, or its
own login), sign in and confirm there, and the dev instance gets keys back through the installed-app handoff with a
loopback redirect. It keeps a key for git alone, one for tasks alone and, where the server runs a gateway, one for the
gateway, never the account's key (for a Smithy server, whose REST takes an installed app's key, that key is kept and
sent only to Smithy's REST). **Paste an access token** made on the server works too. Connect then shows what it sets,
each confirmed: the `myaddons.xml` repository for the server's git URL, the task source and the task app, the gateway's
`.env` lines, and git's credential for that host. **Remove** takes back only what it set and ends its keys.

Each working tree whose remote is on a connected server then knows its hosted repository (its rights, default branch,
fork, merge request settings, agreement), and the Workspace has:

- **Merge requests** (a tab): mine, asking for my review, and all open, each with its state and checks; **Check out**
  (into a local branch; it names the commit you confirm, warns that the code runs here, and is refused when the merge
  request has moved on since); **New merge request** (from a fork's remote when the branch is there); **Review**: the
  changes in the merge view with the server's threads on their lines, Reply, Resolve, a comment on a line, and a review
  (approve, comment, request changes) of the commit in its title. Open threads of the checked-out merge request mark the
  editor's gutter. Merging stays on the server's page.
- **Push** and **Publish** open a merge request when the branch rule or the publish branch asks; **Propose** pushes to
  review (`refs/for/<branch>`) when you may view and not push; **Fork** makes your fork where the server makes forks.
- **Checks**: chips on Commits and Branches; a commit's checks (statuses, runs, jobs), a job's log followed while it
  runs, its failed tests as links to the file and line, Re-run and Retry.
- **Run locally** runs one job of the working tree's `ci.xml` here: in a host session of the Terminal (its steps and
  variables, not its image or secrets; the dialog shows them first), or, where Podman or Docker answers on this
  machine (the one that holds the job's image, a rootless Podman before Docker), **in the job's image** on a copy of the working tree's files (no `.git`, links not followed out of the tree),
  deleted when the run ends; nothing comes back to the tree, and the run's output is its log in the dialog. A run in
  the image needs `TERMINAL_HOST` and a root you may write that does not hold the runtime, has the conf's memory,
  process and time limits, and has no network on a shared dev server.
- **Open on the server** for the current file at its line, a commit and a branch, where the server offers those pages:
  the pages of the application that keeps the repository (Smithy's), or for a repository the framework's hosting keeps
  those an application has for it (IronStone Projects' Code, where mr-boss is loaded). The framework has no pages of
  its own, so on a server with no such application the button is not shown. The same label opens a merge request, a
  status and a remote on their server.
- **The contributor agreement**: where it is on, Changes warns when the commit's author has not signed, and **Sign**
  commits the line in `AUTHORS.md` alone, as you.
- **Issues** in the task panel: the hosted repository's open issues, the tasks of its linked projects first; Use in
  commit writes `Fixes #12` where issues have numbers; **New issue** files one; Branch names a branch for one.

The server decides everything as you: a right you lack there is not gained here. The REST it answers is the
framework's ([Git-Hosting, REST](../interfaces/Git-Hosting.md#rest)) or that of the application that keeps the
repository (Smithy).

## Hosted roots

Repositories › **Add hosted root** adds a repository of this server's git hosting at a branch as a root with no working
tree. Its tree and files are read as you, so the repository's view right decides what you see, and a user who may not
view it does not see the root at all. Each **Save** (its commit message asked; in the terminal a field beside Save), New file, New folder, move and delete is
one commit to the branch as you, which the repository's update right and branch rules allow or refuse as they would a
push; a branch moved past the file answers with Compare. Nothing of it is loaded or run, and status, staging, stashes
and Replace across files are off. Remove takes the root away (who added it, or the full tier).

## A shared dev server

With `dev-aide shared="true"`, one dev instance serves a team:

- commits carry the signed-in user as their author (on a dev instance of one developer, `shared` off, a commit's author
  is the repository's git identity, `user.name` and `user.email`: the developer's, which the release audit's
  `AUTHORS.md` check knows, where the signed-in user may be a demo account);
- fetch, pull and push are off until an admin turns on Settings › Shared dev server › Network git commands; Settings ›
  Git tokens then stores a root's deploy token or a user's own token, encrypted, given to git only for the host it was
  stored for;
- **presence**: a tab shows who else has the file open ("being edited by"), and a save by another user tells the open
  tabs, whose clean ones take the new text;
- Save is single-writer by hash: a file saved by another since you opened it opens Compare;
- **co-editing**: the users with one file open that they may write edit it together, each seeing the others' carets
  and selections by name and the "co-editing with" chip. The file's room is seeded from the file when its first editor
  opens it, kept in memory only and dropped when the last tab closes; undo is your own edits only. Save is still each
  user's, by hash: a save by one moves the others' base, so the next save of the shared text is no conflict. A room is
  one server's: on a server with cluster peers nothing is co-edited. The bounds are `dev-aide@coedit-max-rooms` (files
  a user co-edits at once, 20) and `dev-aide@coedit-max-total-bytes` (every room's state together, 64 MiB).

## Editor settings and keymaps

Settings › **Editor** sets, for you only (the `DEV_AIDE_EDITOR` preference): the font size, the tab size (and indent;
empty is CodeMirror's), wrap, white space shown, the keymap (CodeMirror's, VS Code's or Vim, whose library loads when
you pick it) and **Check script types**, off by default: a script file under a component's `script/` is checked by
TypeScript in a worker of the browser against the project's `moqui types` declarations, as the function body it runs
as, its problems in the editor and Problems (the compiler, 3.6 MB, loads on the first script tab). The shell, Groovy,
properties, TOML, Dockerfile and nginx files are highlighted by a second bundle of languages, loaded when one opens.
Settings › **Editor keys** has a row for each of the
code editor's commands (find, toggle comment, completion, undo, redo, fold all, unfold all) with its default and your
keys, in CodeMirror's form (`Mod-Shift-f`; Mod is Ctrl, or Cmd on a Mac); empty sets the default back, and a key another
command has is refused. The Workspace's own keys (Go to file, Go to artifact, Search in files, Save) are the shell's key
map actions `devGotoFile`, `devGotoArtifact`, `devSearchFiles` and `devSave`: the shell's `?` lists them, and the
`KEYMAP` preference rebinds them (`{"dev-aide": {"devGotoFile": "Mod+E"}}`), in Text from the next page load.

## In the terminal

The Overview (as its list twin), the phases' pages and the lists (Repositories, Search, References, Customization, Data Model, Service &
API, Screen, ECA Rule, Initial Data, Tasks) are XML screens with terminal forms, so `moqui tui` and the browser Terminal
reach them, and `moqui tui --agent` lets a coding agent drive them. The canvases have terminal twins of their own,
keyboard first:

- **WorkspaceTui** (`dev/Workspace` in the terminal): the tree, Go to file, Search, one file in the `code` editor with
  Save, its problems and References and Browse for the artifacts it defines, Changes with the commit form, Commits with
  Cherry-pick and Revert, Reloads (the reload log), and a Git menu (Fetch, Pull, Push, branches); merge requests, review
  and blame open in the browser.
- **BrowseTui** (Artifacts › Browser): Miller columns, where Enter re-centers on a row, Backspace and `]` walk the
  trail, `k`, `h` and `x` filter ([TUI, components](../ui/TUI.md#components)). A HEMP item's columns are Toward
  requirements and Toward implementation, the boards it is drawn on last under "drawn on"; any other artifact's
  Designed by group follows what uses it; `T` opens the Trace list.
- **EditTui** of the Data Model and Service & API, and **DesignTui** of Screen: forms, lists and dialogs in place of the
  canvases. Their edits are staged in your edit buffer, one per artifact, kept two hours since the last edit, and the
  header says how many wait; **Save** (Ctrl+S) writes them in kind order (entities, services, ECA rules, screens, data)
  with the diff, and "Save mine over it" or "Take the disk's" when a file changed on disk; Discard drops them. The
  entity twin edits the site seed file's records as rows; the service twin has Try, the settings, nested parameters,
  the actions read only and the SECA rules; the screen twin has the outline, the selected element's properties and
  intents, an extension mode of its own, and a **Preview**, the designed screen's own terminal form rendered from the
  buffer. A data file's menu has Load the changed records when nothing needs a choice; conflicts go to the browser.

## The command line

These need a build with `devtools`. Each reads the files into a memory index on a boot for the artifacts only: no
database, and nothing of the project's conf runs or is opened (its seal, secrets, tool factories and `.env` settings), so
one may check a checkout that somebody else wrote. A spec run (`moqui test`, Dev AIDE's own) is not so: it starts the
runtime of that tree with all that its conf names, so run one only where you would start the server. Each takes
`--server URL` to ask a running dev instance instead (its MCP tools, with the login key `moqui tui --server` keeps, or
`MOQUI_LOGIN_KEY`) and `--project DIR` or `--java DIR` for another Moqui project.

- **`moqui check [paths]`** checks Moqui XML files (with no paths, those git shows as changed): schema, references,
  expressions and a screen's tools for agents, each problem as `path:line:col: severity: message [rule, skill#section]`;
  `--json` prints one object a line; `--extensions` checks every site extension against what it extends, and the budget
  of an extended screen's agent tools. It exits 1 on an error, so it runs as a git or agent hook. `moqui check
  --agreement` asks the group server (`MOQUI_GROUP_SERVER`, `MOQUI_GROUP_TOKEN`) whether the commit's author has signed.
- **`moqui check --hemp [paths]`** checks the HEMP sets ([Dev-HEMP §3.5](../../plans/archive/Dev-HEMP.md#35-finding-one-from-the-other-h31-h32))
  of the components the paths are in or hold; with no paths, every component with a `hemp/` set and those of the files
  git shows as changed; a path that does not exist or is in no loaded component is an error. It reads every loaded
  component into memory (no `--server`), runs the XML checks of the HEMP files, and reports by rule
  (`moqui_devkit::hemp::check`):
  - `hemp.broken`: a link or tag (in a HEMP file, a board or code) to nothing, or to an item removed, with "moved to
    ...?" when an artifact of the kind and short name is there; an actor `actors.xml` does not define; a detailed
    story that does not exist; a target that is no reference.
  - `hemp.unverifiable`: a link into a component that is not loaded, by one rule the trace shares
    (`moqui_devkit::hemp::owner::target_loaded`): an entity, field, relationship or service is owned by its package
    (`mantle.order` for `entity:mantle.order.OrderHeader`, its fields and `service:mantle.order.OrderServices.place#Order`),
    a REST path by its first segment, and a name that tells neither is not verifiable. One warning a file for each
    component or package, with the count of the others. A link to a file of the framework's crates is one where there
    is no checkout.
  - `hemp.alias`: a link or tag resolved through an item's `was`, naming the reference it has now.
  - `hemp.changed`: the activity of a `designs`, `analysed`, `tests`, `reviews` or `serves` link says something else than
    when the link was made or last confirmed. The link's `pin` (`pin="1a2b3c4d"`, `moqui_devkit::hemp::pin`) is the first 8 hex
    digits of a hash of the activity's actors, condition and action; its spacing, a final period, an actor's component,
    its phase and its place in the story are not in it. The warning is a mark, never a state: read the activity, and
    confirm the link when it still fits. A link with no pin is not reported, nor is one of a review's round before its
    last: it records what was reviewed then.
  - `hemp.kind`: a target of a kind the link's type does not point to (`designs` to an actor); `hemp.type`: a link type
    not allowed from its item, its target in the wrong attribute (`ref`, `artifact`, `file`), or a `pin` on a type that
    takes none.
  - `hemp.untagged`: a built-for link (the registry's Tag yes: `implements`, `prototype`, `code`, `spec`, `documents`)
    whose target is in a writable component and has no tag naming the item. Writable are the site components, every component while
    the upstream lock is off (D17): in Dev AIDE its settings and the user's lock, on the command line the conf's
    `dev-aide@developed-default` (every component, unless it is false or the server is shared),
    `dev-aide@site-component` and `dev-aide@allow-upstream-edits`; with no site component set, the command line takes
    every loaded component but the framework's own `base` set.
  - `hemp.unlinked`: a tag in a file the index reads, or in a page of the documentation (not a component's other files
    read only for their tags, its style sheets among them), naming an item with no link to the tagged artifact. The one exception is a scenario's steps: its `spec` link covers each step's tag
    above the feature made for it (`covers_items` on the registry's `spec` row).
  - `hemp.idea` (an idea marked incorporated with no `incorporates` link), `hemp.story.no-actor`,
    `hemp.story.system-actor` and `hemp.story.verb` (an action starting with submit, enter or display), `hemp.board`
    (a board that does not read).
  - `hemp.secret`: a deployment plan has what looks like a password, a key or a token (`moqui_devkit::hemp::secret`): an
    address with a password in it, a named secret with its value (`password: ...`, `pwd = ...`), a private key, a word with
    the shape of a known token (an AWS key id, a GitHub or GitLab token), or a long run of letters and digits. A dated file
    or database name, a commit's id, an image's digest, and the address or the path where a secret is kept are none. The
    warning names the item and what it looks like, never the text. A plan says where a secret is kept, not what it is.
  - Errors, which fail it: `hemp.duplicate-id` (two items of one id in a file) and `hemp.loop` (a loop of detailed
    stories, at each story's `detail` on it; a save that would make one is refused). Everything else is a warning.

  In the framework's checkout, with no paths or a path at or in `crates/`, it checks the tags in `crates/*/src/**/*.rs`
  too (not tests: `*_tests.rs`, `tests.rs`, `tests/`, `testdata/`) by the same rules.
- **`moqui check --hemp --pin [paths]`** checks nothing: it writes a pin on each link of those components that takes one
  and has none. It never changes a pin that is there, so a second run writes nothing. **`moqui check --hemp --repin
  <reference>`** confirms links that `hemp.changed` reports, once someone read the activities again: a design, an
  analysis, a scenario or a review, or an item of one (`my-site:outline/Pack#e3m9`), confirms its own changed links, and
  an activity (`my-site:story/FulfilOrder#a7k2`) every changed link to it in the components loaded. An actor that was
  renamed (`my-site:actors#Packer`) renews the links that its rename alone changed: those whose pin is of the sentence
  with an earlier id of the actor (`was`) that no other actor has now, one renamed actor at a time. Give `--repin` again for another. Both write the `pin` attribute alone, a file once, print what they wrote by file, and leave a component
  that the upstream lock keeps read only as it is.
- **`moqui refs <name>`** lists what uses an artifact (`--in`, the default) or what it uses (`--out`), `--kind` to keep
  one kind of the other side, `--type` one reference type or a prefix (`hemp-` for every HEMP link), `--json`.
- **`moqui refs <name> --hemp`** is the HEMP trace ([plans/archive/Dev-HEMP.md §3.5](../../plans/archive/Dev-HEMP.md#35-finding-one-from-the-other-h31-h32)):
  from code to the designs, activities, stories and requirements it was built for, or from a HEMP item (an activity, a
  story, an outline element) to the screens, forms, services and tagged files built for it. The name is looked up
  exactly: an artifact id, a HEMP reference with its component (`example:story/GroupManagerReviewsGroupTasks#a3wcn`), or
  a file or `component://` location, which starts from every artifact it defines; any other name prints candidates and
  exits 1. It goes toward implementation from a HEMP item or file and toward requirements from anything else
  (`--toward requirements|implementation` says which), holds at most `--limit` artifacts (500) and says when it was
  truncated. It prints the artifacts grouped by step (requirements; stories and activities; designs; implementation and
  tagged files, each `file:line: id`), then the removed items, the links through an earlier reference (`was`), the links
  whose activity changed since, and the broken and not verifiable links; `--json` prints the trace. With `--server` it asks the `artifact` tool's `trace`
  over the server's rows; the service is `org.moqui.dev.DevToolsServices.get#HempTrace` (also `GET
  /rest/s1/moqui/aide/projects/{projectId}/trace`), which reads the rows, a project, or with `components` a memory
  index of those loaded components' files, and names each file by its `component://` location.
- **`moqui surface <component>`** compares what a component offers its callers with the six sorted files of one fact a
  line in its `test/surface/`, and grades a change of them ([The surface lock](#the-surface-lock)). With `--check` or
  no flag it writes nothing and exits 1 when a file is missing or differs from the code; only `--write` writes the
  files, and for a component's own that needs the owner's approval of the difference; `--grade DIR` lists each fact
  that differs from the files in DIR with its grade and exits 1 on a significant one; `--out DIR` compares or writes
  there instead.
- **`moqui lsp`** is a language server over stdio: diagnostics, go to definition and references, hover, completion,
  document and workspace symbols. **Rename** of an entity field, a service, a form field or a parameter edits every
  definition and resolved reference and what takes the name from it (aliases, `auto-parameters`, form fields, key
  maps, data records), and rewrites the HEMP links that name the renamed artifact by its index id: a `<link
  artifact="...">` in a `hemp/` file (an outline's or interface's `maps`, a process outline's `implements`, an
  overlap's `existing`) and a board element's `artifact:` link, found by the index's `hemp-` references and edited in
  that value alone. A tag names a design item, not the artifact it is on, so it needs no edit and stays before the
  renamed element. The rename is refused, naming the place, where a reference does not resolve, something reads the
  name under another, an edit would land in an upstream component under the lock, or under `--server`. Its last gate is
  a strict plain-text scan of every component for the old name (HEMP files and boards included: the name in a
  description or a board's text refuses it), so renaming a common name practically always refuses.
  **Code actions** offer the nearest known names for an unknown entity, service, field or parameter, and **Extend in
  my-site** for an in-place edit of an upstream component while the lock is on: the open text against the file at git's
  `HEAD` is reported as `upstream.edit`, and where the edit is mechanical (fields added to an upstream entity, a field
  added to an upstream form with its layout ref, a column added to an upstream list with a column of its own, each
  after another field) the quick fix is one edit that puts the upstream file back as committed and writes the fields
  as the entity modeler and the screen builder do: an `extend-entity` in the site component's entity file, or a form
  merge with `after=` in its `screen-extend` of the screen, the file made when there is none (offered to a client whose
  edits take `documentChanges` with a `create`, the open file's edit naming its version). The site component is the
  first of the conf's `dev-aide@site-component`; with none there nothing is upstream and nothing is offered (Settings ›
  Site components is the database's, which the command line does not read).

### The surface lock

`moqui surface` (`moqui_devkit::surface`) reads the component's model on a model-only boot: the artifact index says
which component defines each entity, field, relationship, index, service, screen and ECA rule (a field an
`extend-entity` adds is the extending component's, marked `extends=Y`), and the entity model, the service registry
(with `auto-parameters` expanded), the screen definitions (with the forms typegen assembles), the `*.rest.xml` files
and the XML data files give the rest. It leaves out what changes without changing behavior: descriptions, file paths,
line numbers and usage counts. A value is escaped (`%20` for a space, `%3D` for `=`), so each line splits on spaces
into the words that name the fact (its key) and its `name=value` attributes.

| File | One line for each |
| --- | --- |
| `entities.txt` | entity, field (type, pk, not-null, default, encrypt, `extends`), relationship (type, keys, short alias), index, view member and alias, entity ECA rule |
| `services.txt` | service (type, authenticate, transaction, read-only), in parameter (type, required, default, allow-html; a nested one by its dotted path), out parameter, service ECA rule |
| `screens.txt` | screen (title, authentication, render modes, standalone), parameter, subscreens item, transition by name and method (service, response), form and form field (widget and its `type`) |
| `rest.txt` | REST path and method: the service or the entity operation, and `require-authentication` |
| `authz.txt` | artifact group, member and authorization of the component's data files, demo and test data left out |
| `seed.txt` | enumeration, status item, status flow, status flow transition and `*Type` record of its `seed` and `seed-initial` data |

**Grading** compares the old and the new file of a kind by key: a fact only in the new file was added, one only in
the old was removed, and one in both with other attributes was changed. A rename is a removal and an addition.

| Change | Grade |
| --- | --- |
| A new entity, field (not pk, not not-null), relationship, index, service, optional in parameter, out parameter, screen, transition, form, form field, REST method, enumeration, status or status flow transition | Minor: needs a reason |
| A required in parameter or a not-null field made optional | Minor |
| A new required in parameter with no default, a new pk or not-null field | Significant |
| Anything removed or renamed; a type, default, authentication, transition service or method changed | Significant |
| Any change in `authz.txt` | Significant |

A significant change needs the owner's approval of the merge request; a branch rule's `protectedPaths` with
`test/surface/*` holds the merge until it is given ([Git-Hosting, Branch rules](../interfaces/Git-Hosting.md#branch-rules)).
A CI job runs `moqui surface <component> --check`, so the committed files match the code.

## Settings

The `dev-aide` conf element (the component's `MoquiConf.xml`; Settings stores some of them over these):

| Attribute | Default | What |
| --- | --- | --- |
| `site-component` | | The site components, comma separated |
| `developed-default` | | Whether a root with no choice of its own in Settings › Roots is developed here: empty is yes, and no on a shared server |
| `allow-upstream-edits` | false | The default of Allow editing upstream components (`DEV_AIDE_UPSTREAM_EDITS`) |
| `shared` | false | A shared dev server |
| `git-command` | git | The git command |
| `git-read-timeout-seconds`, `git-network-timeout-seconds`, `git-write-timeout-seconds` | 15, 300, 120 | Seconds |
| `max-edit-bytes` | 2097152 | The largest file the editor and Replace write |
| `generated-max-bytes` | 16777216 | The largest file that git marks generated (`linguist-generated`), which its generator writes whole: a command in an agent's container brings it back, and a change set writes it |
| `local-run-memory-mb`, `local-run-pids` | 4096, 1024 | Each run in a job's image |
| `local-run-timeout-minutes` | 60 | After which a run in the image is stopped |
| `local-run-limit` | 2 | Runs in the image a user may have going |
| `local-run-copy-mb` | 1024 | The most the copy of a working tree may hold |
| `agent-container` | | Whether agents' specs and commands run [in a container](#the-container-for-agents): true, false, or empty: on, but off on a shared dev server |
| `agent-image` | localhost/moqui-agent:latest | Its image |
| `agent-run-memory-mb`, `agent-run-cpus`, `agent-run-pids` | 4096, 4, 1024 | Each agent's run; `/tmp` is in the memory and may take half of it |
| `agent-run-timeout-minutes` | 10 | After which it is stopped |
| `agent-run-disk-mb` | 4096 | The most its tree may take on the disk with what it writes there, and the least that must stay free there: past either it is stopped |
| `agent-run-limit` | 4 | Agents' runs at once on the server; the others wait in line |
| `agent-build-memory-mb`, `agent-build-cpus`, `agent-build-pids` | 16384, 8, 4096 | The most of each [build of Rust](#builds-of-rust) of an agent's, which has less memory where less is free; `/tmp` is in the memory and may take half of it |
| `agent-build-timeout-minutes` | 60 | After which a build is stopped; the next goes on from what it made |
| `agent-build-slots` | 2 | Builds at once on the server, and the volumes kept for their `target`; 0 for none |
| `agent-build-target-mb` | 81920 | The most one of those volumes may take: the debug build of every crate's tests (`cargo test --workspace`) takes some 43 GB by itself, and `./moq test-framework` or `test-apps` adds its build of `moqui` and the specs' scratch runtimes |
| `hosted-max-deleted` | 2000 | The most files a delete of a hosted root's folder removes in its one commit; a folder with more is refused |
| `agents-file-max-chars` | 16000 | The most characters of the followed roots' [AGENTS.md](#dev-assist) in an agent's conversation, all together, shared out alike; each is cut at its share, with where to read on |
| `agents-file-min-window` | 100000 | Below this model window, in tokens, a followed AGENTS.md is only named |

The framework's `dev-reload` element (`MoquiDefaultConf.xml`) has the dev tools' own: `index-writers` (3), the
connections the artifact index writes a build's rows on at once, a hundred files to a transaction, at most one more
than the pool's connections the request and service workers leave.

Its `task-app` elements name the task apps' project and task paths; Settings › Task apps adds more (`DevAideTaskApp`
rows). The preferences: `DEV_AIDE_EDITOR`,
`DEV_AIDE_UPSTREAM_EDITS`, `DEV_AIDE_PUBLISH_BRANCH` (an admin's, on System › User), `DEV_AIDE_TASK_SOURCE`,
`DEV_AIDE_TASK_APP` and `DEV_AIDE_CURRENT_TASK.<root>`.

## Tests

The regression suite is `./moq test dev-aide`, `cargo test -p dev-aide`,
`moqui test-client runtime/components/dev/dev-aide --offline` and `cargo test -p moqui-host --test it devaide`
(`devaide_group` runs the instance as its own group server); the component's
[README](../../runtime/components/dev/dev-aide/README.md#tests) says what each covers. The Chromium smokes in `gate3_browser.rs` are acceptance tests
([Build-Test, the two suites](../Build-Test.md#the-two-suites)). The dev agent's evaluation tasks run with
`moqui test dev-aide --agents --replay runtime/components/dev/dev-aide/test/agent/replay`, or against a model with
`--llm-profile`.
