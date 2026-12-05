# Dev AIDE: the assisted IDE

> Archived 2026-11-26: built. P1a to P9 (Oct 24 to 28, 2026), the component template (Oct 29), P11 to P13 (the group
> server, Nov 14) and the finishing work of Nov 25 and 26 (P10's sim and composer, new component kinds, rebuild and
> DbForm conversion, the three-way data load and hosted roots, co-editing and the TypeScript checker, keymaps and
> legacy modes, Extend in my-site, and the index's speed), each recorded in §18. The guide is
> [docs/tools/Dev-AIDE.md](../../docs/tools/Dev-AIDE.md). What is left for v0.1.0 is in
> [Remaining-Work](../Remaining-Work.md#dev-aide) (hosted roots in the terminal, records with no whole primary key in
> the three-way load, the type check of XML's inline scripts, and nested `auto-parameters` in its Java functionality
> section), what comes after in [Future-Plans](../Future-Plans.md#dev-aide) (co-editing across a cluster, TypeScript
> in the framework, Projects and the widgets, a screen's actions Try, Smithy's scoped keys), and the checks still to
> run in [Testing-Needed](../Testing-Needed.md#dev-aide).

Nov 25, 2026 · Status: built P1a to P9 (Oct 24 to 28, 2026), the component template (Oct 29) and P11 to P13 (§21,
Nov 14). Each phase's as-built record, with how it differs from the design, is in §18; what is left, P10 included, is
the Remaining list at the end of §18. The text was corrected to what is built the same day: the paths after the crate
split (below), the default build (D16), the component sets (D1, §3.1), where the browser libraries are built (D4,
§5.1), the parts (§3.2, §3.5), the deny list (§4.1), the preferences (§16), CI (§18, §19) and the answered questions
(§20). Where a decision or a design changed, its original text stays, with a dated "Revised" or "As built" note after it.
The finishing work was built Nov 25 and 26: P10 and the Remaining list's other items, each recorded in §18 after the
template's record; what is still open is the Remaining list's "Open after the finishing work". The user guide is
[docs/tools/Dev-AIDE.md](../../docs/tools/Dev-AIDE.md).

Oct 24, 2026 · Design. Built the same day: P1a, P1b and P2 (§18); P3 to P9 on Oct 28, 2026. P10 is later. Nov 11,
2026: §21, the Dev AIDE with a group server (D20 to D22, F17 to F19, P11 to P13, questions 17 to 20), was added with
[Dogfood](../Dogfood.md), and built Nov 14 (P11 to P13). The first questions were answered the same day (§20: 1, 4 and
5, and the Projects point of 13), and D1, D7, D15 and D16 record what they decided. A review the same day, for users from
experienced coders to technical business users (who mostly extend entities and screens and let the agent do the
typing), added D17 to D19, amended D10 and D11, and re-phased the work around them (§18); its findings are recorded
where they apply. Dev AIDE (Assisted IDE) is an app of the
`/qapps` shell for changing and creating Moqui components while the server runs them: a workspace of the components'
repositories and directories with an editor, git and live reload; an artifact index with search and a browser; an
entity modeler; a service writer with a logic composer and ECA rule tools; a screen builder; a small task panel; and
the Assist agent with tools for all of it, for people and AI agents alike. It is a new component,
`runtime/components/dev/dev-aide`, that loads only on a `dev` instance, and the default build carries it (D16: a Dev
package as designed; since Nov 2, 2026 Maximal with the `devtools` feature).

The tools have been talked about since early OFBiz, and small prototypes made over the years; this plan expands the
user's notes of Oct 24, 2026 into a design grounded in what mr-moqui has built. Reviewed for it: the framework's
definition caches and what follows a file change, the component discovery, the Assist drawer, canvases, approvals and
tool registry (docs/ai/Assist.md, [LLM-A2A-Assist](LLM-A2A-Assist.md)), git hosting and revision management
(docs/interfaces/Git-Hosting.md, docs/data/Revision-Management.md), IronStone Projects' Code (`boss/plan/design-projects.md` §7 and its
screens), the vendored client libraries, the screen and XML Actions macros, the XSDs, the IronStone style guide
(`boss/plan/style-guide.md`), and Gitea's repository view and editor (`~/work/moquiwork/3p_other/gitea`, at fc49368).

Paths: `core/` is `crates/moqui-core/src/`, `entity/` is `crates/moqui-entity/src/entity/` (a `.rs` file; a
component's `entity/` holds its XML), `llm/` is `crates/moqui-llm/src/`, `devkit/` is `crates/moqui-devkit/src/`,
`collab/` is `crates/moqui-collab/src/`, `lib/` is `crates/moqui-lib/src/`, `fw/` is
`runtime/components/base/framework/`, `webroot/` is `runtime/components/base/webroot/screen/webroot/`, `boss/` is
`runtime/components/addon/mr-boss/`, `DA/` is `runtime/components/dev/dev-aide/`, and Gitea paths are relative to its
clone. Every other path is relative to this repository. `my-site` stands for a site's own component (D17). The crate
split (Oct 28 and 30, 2026, [Crate-Split](Crate-Split.md)) moved the entity facade, the agents, co-editing and
the development kit (the index, the reference rules, reload, the watcher, the schema digest, the type generator,
`screen_lint` and `lint_hazards`) out of `core/`; `core/devtools/` keeps the observed calls (`calls.rs`), the log
capture and the restart. The paths in this plan, the dated records of §18 included, were rewritten to the code's on
Nov 25, 2026.

The plan has the decisions (0), what it looks like (1), where it starts (2), the component (3), the workspace and its
repositories (4), the editor (5), live reload (6), the artifact index and browser (7), the entity modeler (8), the
service writer (9), ECA rules (10), the screen builder (11), data files and new components (12), Assist and agents
(13), tasks (14), security (15), data and configuration (16), the framework changes (17), the phases (18), tests (19),
the risks and open questions (20), and the Dev AIDE with a group server (21).

---

## 0. Decisions

| # | Decision | Why |
| --- | --- | --- |
| D1 | A component of its own, `runtime/components/dev/dev-aide`, kept in this repository. `runtime/components/dev` is a component directory as `runtime/components/addon` is: it holds the framework's dev components, tracked here as components/base's are (more will join the dev-aide), and any a user adds of their own. The conf's `component-list` names it as a `component-dir` with `purpose="dev"`, the dev-aide's `component.xml` says `purpose="dev"` too, and on any other purpose each component there is left out with a WARN line naming it. Revised Nov 13, 2026 ([Components-Dir](Components-Dir.md)): the conf's `component-list` has one `component-dir`, `components`, and `runtime/components/components.xml` lists its sets in load order: `base`, `addon`, `dev` with `purpose="dev"`, and `test` with `purpose="dev, test"`; the dev set's tracked components are demo, dev-aide, example and template. | Asked for (question 4). The tools write code the server runs (D15), so they must not reach production until the sandboxing is trusted; the second mark keeps a copy in `runtime/components/addon` out too. |
| D2 | Live artifacts first. The tools edit the files the running server loaded; every save reloads exactly what that file defines (its services, its screen, the ECA rule set of its kind, its entities relinked) and reports what it reloaded. Changes from outside (another editor, an agent in a terminal) reload the same way through a file watcher in the framework, on dev instances. | Asked for ("see updates instantly", "explicit artifact cache clears on save"). Today screens, scripts and templates follow their files, while services, entities and ECA rules need a restart (§2). |
| D3 | One source of truth per open file: its text buffer. The visual tools are views of a file tab that turn gestures into structural operations; each becomes a minimal text edit of the buffer through a lossless XML layer. Text and visual views switch at once, share one undo history and one Save, and a saved file keeps its comments, order and formatting, so its git diff is the change. | The notes ask for an easy switch between visual and text. Writing XML out of a model drops comments and reformats files, which makes every diff noise. |
| D4 | CodeMirror 6 is the editor: one vendored bundle (`webroot/libs/codemirror`, built by `refresh.mjs` as Tiptap is; since Nov 22, 2026 the script is `runtime/components/base/webroot/build/libs/refresh.mjs`, run by `./moq build-js`, and the built libraries are not committed, [JS-Build](JS-Build.md)) behind `m-code-editor` and `text-area editor-type="code"` in the framework. Not Monaco. | XML with schema completion, JavaScript and Markdown are first class; it is modular and a fraction of Monaco's size, needs no workers or `unsafe-eval`, works on touch, takes Quasar's dark mode, and has a merge view. Gitea's web editor is CodeMirror 6 now (`web_src/js/modules/codeeditor/`). |
| D5 | Working trees through the developer's own `git` command: status, diffs, staging by hunk, commits with their hooks and signing, branches, stashes, and fetch, pull and push with their credential helpers and SSH agent. The framework's gitoxide hosting stays for hosted repositories. | It does what the developer's terminal does, with the same config, hooks, signing and credentials; gitoxide has no push client; and it works in every package, Lite too. The IDEs do the same. |
| D6 | The repository screens are Gitea's shapes merged into an IDE: a repository bar, tabs (Code, Changes, Commits, Branches, Tags, Stashes, Settings), the file tree on the left, a directory shown as Gitea shows it, a file as an editor tab. A plain directory has the same layout with the version control disabled and a "Not a git repository" chip. | Asked for: a familiar layout, and one screen for both kinds of directory. |
| D7 | IronStone Projects' Code stays separate and different: it keeps to the safe repository features, which read, or write only refs, merges, reviews and settings through the hosting services and their access checks, and never edit or run code. The two share what is underneath (the framework's services for hosted repositories; `m-code-editor`, `m-file-tree`, `m-diff-view` and the CodeMirror bundle, none of which write files) and stay independent: neither depends on the other. What writes code stays in the dev-aide. | Confirmed with the user. Projects runs in production on hosted repositories through `org.moqui.git.GitServices`; the dev-aide edits working trees on dev instances (§4.10). |
| D8 | An artifact index in the framework (`core/devtools/`; since the crate split `devkit/index/`, with the observed calls in `core/devtools/calls.rs`): every definition with its file and line, the references between artifacts read from the XML and from script string literals, and on dev instances the calls observed on the artifact stack; kept in database tables shaped for the questions the app asks (question 11). It serves search, the browser, completion, go to definition, reference checks, the agents' tools, `moqui refs`, MCP and a later language server. | One index, so the browser, the editor and the agents agree; built from the definitions the runtime loaded. In tables, so the database does the filtering, sorting and searching, the index survives a restart, and how far it scales is a measurement, not a guess. |
| D9 | The Artifact Browser draws the current artifact in the center, what uses it in a column to its left, what it uses to its right (or above and below), each side's artifacts grouped by type in one card with one connector, and each expansion a new card in the next column. Absolutely positioned Quasar cards on a pan-and-zoom layer with one SVG layer for the connectors: no HTML canvas, no Mermaid, no graph layout library. | Asked for. Generations stay in their columns, so the layout is one sweep down each column. |
| D10 | The screen builder's canvas is the real render of the screen in a same-origin frame, each widget stamped with its source position and the file that wrote it, under an overlay that selects, edits, removes and inserts. Structure is edited as blocks: a Vue tree of block components over the vendored SortableJS (nested groups) with a `q-menu` palette, driven by the XSD digest, for the logic composer and the screen outline; Tiptap is a time-boxed spike only if the tree fails a named measure (§9.2). No GrapesJS, no Blockly. | What the builder shows is what users get, with data. Blocks suit structure, and a contenteditable document cannot host live forms and lists. The review flipped the engine: ProseMirror is a rich-text document model, an attribute-heavy tree with multi-slot containers fights its schema, its history goes unused (D3), and what it adds is modest in Vue over what is vendored. |
| D11 | Agents: a `dev` agent in the Assist drawer with dev tools (artifact and source reads, checks, proposed edits, sim runs, git) behind dev skills. Every agent write is one change set through `propose_edit`: its card shows the change as artifacts with Preview (the screen rendered from the proposed text, F14) and Accept all, and Review opens it hunk by hunk in the editor, an approval handed off to the editor as Edit in screen hands one to a screen's Save. `write_ui` gains the dev-only `screen-xml` dialect as the preview of a proposed screen file; `qvue-screen` is later. Agents outside the app edit files on disk, the watcher makes that live, and they read the index and the checks over MCP and `moqui refs` and `moqui check`, later LSP. | "Help both people and AI agents". It keeps the approval model of LLM-A2A-Assist D3 and builds the `screen-xml` dialect its D5 left to these tools. One write path, reviewed two ways: business users accept what they can see, coders accept hunks. |
| D12 | Try in sim. Running a service, or a snippet as a scratch inline service, defaults to the sim overlay of embedded Postgres: the result, its messages, the rows it would write and its log. A run can be saved as a `moqui test` spec feature with a `checkData` of those rows. | Code runs against real data while it is written, with nothing kept; specs come from real runs. |
| D13 | Tasks: a small panel over a task source (this instance's Mantle work efforts when Mantle is loaded, or another Moqui instance over REST, such as the team's Projects server), with configurable app paths that open a project or a task (IronStone Projects, Marble ERP, Simple Screens). | Asked for. A developer's tasks usually live on the team's server, not in the dev database. |
| D14 | Browser first. The IDE views are `.qvue` screens; the lists (repositories, artifacts, ECA rules, problems, tasks) are XML screens with a `tui` form, so `moqui tui --agent` reaches them too. An IDE view's terminal form is a different design, keyboard first, not the browser's page drawn in text: the Artifact Browser's is Miller columns (the `artifact-browser` component, `Artifacts/BrowseTui`), and the Workspace's (`WorkspaceTui.xml`) is a simpler one: Code, Changes and Commits, with the `code` component as its editor. The guided editors have terminal twins, XML screens that Entities/Edit, Services/Edit and Screens/Design hold in a `tui` text (`EditTui`, `DesignTui`): forms, lists and dialogs in place of the canvases, their edits staged in a per-user edit buffer and written only by Save, and the screen builder's preview the designed screen's own terminal form rendered from that buffer. The entity modeler's twin edits the seed data file's records as rows (Edit, Remove, Add row); in extension mode the screen builder's twin has the site's screen-extend as an outline of its own, whose elements take their properties, Remove and Move; and the service writer's twin edits nested parameters (Add child in a Map or a List, Edit and Remove by the parameter's path), which the browser's view does not yet. | An editor and its canvases need a browser; the lists cost nothing to keep in the terminal. |
| D15 | The dev-aide gives its users code execution as the server's OS user, by design: the main exception to the rule that no code comes in from outside and runs on the server, and so to phase 11's "no web eval endpoint even in development", for dev instances with the dev-aide loaded. Dev purpose only (D1), the `DEV_AIDE` permission, writes confined to the workspace roots, every write audited, agent writes only through approvals, the session token on every write. It is a sandboxing question: as the sandboxing improves and earns confidence, particular things may be allowed in particular contexts, each decided on its own (§15). | Answered question 1. Saying it plainly decides the controls. |
| D16 | A Dev package becomes `./moq build`'s default: Lite's features with `git` and `ssh` added, and `devtools` (what only development needs: the components/dev crates and the framework's file watcher), in a Cargo profile of its own with Lite's settings, `develop` (Cargo's `dev` is its debug profile, which the Debug package uses). `--lite` builds Lite as it is today. Debug has `devtools` too; Lite, Maximal and Enterprise do not (§3.3). Revised Nov 2, 2026 (d8d47e083): the default is Maximal with `devtools` (`./moq build` and `--release`, profile `release`, `target/release/moqui`; `default = ["maximal", "devtools"]` in `crates/moqui/Cargo.toml` and `crates/moqui-host/Cargo.toml`), and Debug is `maximal` with `devtools`. The Dev package and its `develop` profile are dropped: commented out in `scripts/moq/build.sh`, `.cargo/config.toml` and the crates' features, since the slightly faster builds were not worth the annoyance, and a release build without the dev tools was awkward where dev and production nodes mix. Lite and Enterprise have no `devtools`; `./moq build --lite -- --features devtools` adds them (docs/Build-Test.md, Packages). | Answered question 5. Lite has neither git nor ssh, which development wants (the dev-aide, the hosting, the SSH apps), and the packages a deployment uses should not carry dev tools. |
| D17 | Extension first. The conf and Settings name a *site component* (`site-component`); roots whose components the site does not own are *upstream*: shown, searchable, read-only with a lock chip, and every Save on them reads "Extend in my-site". Every gesture that adds something writes an extension in the site component: `extend-entity` for a field, relationship, index or seed data; a `screen-extend` file for a form field, a list column, a widget at a named anchor, an action, a subscreen or a transition override; a new SECA or EECA file for a rule on an upstream service or entity. A Settings toggle, "Allow editing upstream components", turns the lock off for framework developers, with a warning. The agent follows the same rule (§13.1), and `check` reports an in-place edit of an upstream component as a problem while the lock is on. | Added by the review. For a site, editing mr-mantle or mr-marble in place is a fork that every upgrade fights; the framework already has `extend-entity` and `screen-extend`, and the IronStone plans defer "custom fields on any entity" to these tools. |
| D18 | Two arrangements of one model. Guided: "Customize this screen" from any app page, Entities, Screens and Services as tools of their own (the artifact in its visual view, the file status strip, Save, Text one click away, Problems and the Assist drawer, nothing else), a site Home with "Your customizations" and one-click Publish (stage the site component's changes, commit with a message Assist drafts and the task trailer, push). Workspace: the full IDE, with Branches, Tags, Stashes and hunk staging under an Advanced toggle. The same buffers, operations, save pipeline and approvals serve both. | Added by the review. Business users start on an app screen and want "what did I customize, and ship it"; coders want the IDE. A layout choice, not a second implementation. |
| D19 | A local dev instance per developer is the primary case; a shared team dev server is a mode from the first version (`dev-aide shared="true"`): commits carry the logged-in user as author, network git commands on a non-loopback listener are off unless an admin enables them with a token, presence shows who edits what, and one working tree with last save wins by hash and Compare on conflict until co-editing (F15). | Decided with the user at the review. Business users rarely run a server themselves, and the identity and conflict questions are cheap to answer up front and costly to retrofit. |
| D20 | A group server is a **connection** of the dev instance (§21.2): one record with the server's address and the user's token, from which the addons repository, the task source, the task app's paths and the model gateway follow. A dev instance may have several (a team's server and moqui.org). | Added Nov 11, 2026 with [Dogfood](../Dogfood.md). docs/Run-Deploy.md lists four things a developer sets by hand, each with the same address and token. |
| D21 | The merge requests, reviews and checks of a working tree's hosted origin show in the Workspace (§21.4, §21.5), through the group server's REST as the connected user. The Dev AIDE opens, reads and comments; merging stays on the server's page (question 17). | A developer reviews where the code is open and runnable. The server's rules (rights, branch rules, required checks) are applied there, once. |
| D22 | Nothing in production runs code or has a working tree, on any app of a group server. Smithy may commit an edit of a text file made on its page, through the hosting services and their checks ([Dogfood](../Dogfood.md#57-editing-a-file-on-its-page)): the file is not loaded, reloaded or run there. What runs code is the dev-aide on a dev instance and a CI runner; a review agent on the server reads and comments, and is the hosting app's, not the dev-aide's. | The dev-aide loads on dev instances only (D1, D15), and a group server is a production instance with real data. The edit on a page was decided with the user, Nov 11, 2026; it is a commit as a push is, so D7's reason, no code execution in production, still holds. Whether Projects' Code takes the same edit is its plan's call. |

---

## 1. What it looks like

**Principles.**

- The running server knows the application: every entity, service, screen and rule as it loaded them, with their files
  and lines. The tools edit those artifacts, not only text, and the editor's completion, checks and navigation come
  from the same model.
- Save means live. One Save in every tool writes the file, reloads what it defines, checks it and shows its git status;
  a change made outside the app does the same through the watcher.
- Extend, do not fork (D17). An upstream component's artifacts are read and extended from the site component; the
  views show every definition as the server merged it, with its origin (the defining component, each extension,
  DbForm), and open the right file on edit. In-place edits of upstream files are the framework developer's exception,
  behind a toggle.
- The text is the truth (D3). Every visual tool is a view of a file's buffer; Text is one click away with the same undo,
  and nothing is reformatted.
- Errors teach: a check names the element, the XSD's documentation and the skill section that has the rule, so a person
  and a model fix it the same way (the pattern of `openui-lang`, docs/ai/Assist.md "Parsed once").
- Agents work as people do: they read, run in sim and propose; the user reviews and saves. Nothing an agent writes
  reaches disk without the user's click.
- Failure tolerant, as [AGENTS.md](../../AGENTS.md) asks: a file that does not parse keeps its previous definitions loaded
  and shows as a problem, and the index, the tree and the other reloads go on.
- Framework standard tools: Vue, Quasar and the `m-*` widgets. The one new library family is CodeMirror 6; Tiptap,
  SortableJS and the Vue compiler are vendored already.

**The app** is mounted under `apps` as `dev` ("Dev AIDE", menu index 97, beside System at 98 and Tools at 99).

| Menu | Path | Kind | What |
| --- | --- | --- | --- |
| Home | `dev/Home` | XML, tui | The site's customizations ("Site extensions: 14, 0 broken"), unpublished changes and Publish; repositories with changes, problems, the reload log, recent files; "No site component yet. Create one" when every root is upstream |
| Workspace | `dev/Workspace` | qvue, tui | The IDE (§4, §5): a repository or directory, its tree, editor tabs with text and visual views, changes and history. In the terminal (`WorkspaceTui.xml`): the tree, Go to file, Search, one file in the `code` editor with Save and its problems, Changes with the commit form, Commits, and Fetch, Pull, Push and branches in a Git menu; the rest opens in the browser |
| Repositories | `dev/Repositories` | XML, tui | Every root with branch, ahead and behind and changes; fetch and pull all; get or create a component (§4.7) |
| Artifacts | `dev/Artifacts` | XML, tui; qvue, tui | Search, an artifact's references as lists, the Customizations list (what the site extends or overrides, §7.2), and the browser canvas (§7, P9), in the terminal as Miller columns (§7.3); as built also Docs (`Doc`, an artifact's Markdown doc) and Export docs (`DocExport`), [Autodoc](Autodoc.md) (§7.5) |
| Entities | `dev/Entities` | XML, tui | Entities and view entities by package and component; each opens in the entity view (§8), in the terminal its twin `Entities/EditTui` (D14) |
| Services | `dev/Services` | XML, tui | Services by path with type, coverage and SECA count; each opens in the service view (§9), in the terminal its twin `Services/EditTui` (D14) |
| Screens | `dev/Screens` | qvue; tui | The screen tree with its mounts; each opens in the screen view (§11), in the terminal its twin `Screens/DesignTui`: the outline, properties and intents, and a preview (D14) |
| ECA Rules | `dev/Eca` | XML, tui | The active SECA, EECA, EmECA and gitECA rules (§10) |
| Data | `dev/Data` | XML, tui | Data files by component and type; load, check and export (§12) |
| Tasks | `dev/Tasks` | XML, tui | My tasks from the task source, opened in the project app (§14) |
| Settings | `dev/Settings` | XML | Roots, editor, git, task sources and apps |

This menu was replaced by the HEMP process of [Dev-HEMP §4](../Dev-HEMP.md#4-the-menu-by-process): Home became the
Overview, and Entities, Data, Screens, Services, ECA Rules and Customizations moved under Technical Design and
Implementation.

Every visual tool is a view of a file tab, and a file tab lives in either arrangement (D18). In the guided one,
Entities, Services and Screens are tools of their own: each opens the artifact in its visual view with the file status
strip (§4.8), Save, Text one click away, Problems inline and the Assist drawer, and nothing else, for example
`dev/Entities/Edit?artifact=moqui.example.Example`, which resolves the artifact to its file through the index. In the
Workspace the same tab opens among the others
(`dev/Workspace?component=example&path=entity/ExampleEntities.xml&view=entity&artifact=moqui.example.Example`; a
component names its root and its directory in it. As built the Workspace takes `rootId` (a root's id, its directory's
name made unique), `path` (relative to the root), `line`, `view` and `artifact`:
`dev/Workspace?rootId=<root>&path=runtime/components/dev/example/entity/ExampleEntities.xml&view=entity&artifact=moqui.example.Example`;
`Workspace.xml` declares the first four with the terminal form's own, and the client reads `artifact` from the query
too), so every tool has the same buffers, Save, git status, problems and
Assist context, and "Open in Workspace" moves between them. On any app page of a dev instance, "Customize this
screen" in the shell's page menu and the Assist drawer (§3.5) opens the screen builder on that screen with the page's
parameters, so the canvas shows the record the user was looking at.

**The workspace.**

```
┌ ≡ Dev AIDE › Workspace › mr-mantle                                  [Search ⌘K] [+] … [Account] [Assist] ┐
├────┬───────────────────────────────────────────────────────────────────────────────────────────────┬──────────┤
│ ▤  │ [▾ mr-mantle] [⎇ master ▾] ↑2 ↓0 · 3 changed            [Fetch] [Pull] [Push 2] [Commit…] │ Assist   │
│ ⌕  │ Code · Changes 3 · Commits · Branches · Tags · Stashes · Settings                             │ drawer   │
│ ±  ├────────────────┬──────────────────────────────────────────────────────────────┬───────────────┤          │
│ ◇  │ Files     ⌕ ⋯  │ service › mantle › order › OrderServices.xml  M   [Go to file] │ Outline       │          │
│ ☐  │ ▸ data         │ OrderServices.xml ● │ OrderEntities.xml │ Artifact: place#Order │ ▾ services    │          │
│    │ ▸ entity       │ [Text │ Service]  [Diff] [Blame] [History]       ✓ reloaded 9 ms │   place#Order │          │
│    │ ▾ service    M │ ┌──────────────────────────────────────────────────────────┐ │ Inspector     │          │
│    │   ▾ mantle   M │ │ CodeMirror: XML with schema and artifact completion,     │ │ <service>     │          │
│    │     ▸ order  M │ │ embedded JavaScript; gutter: changes, problems, folds    │ │ used by 7     │          │
│    │ ▸ screen       │ └──────────────────────────────────────────────────────────┘ │ [Browse]      │          │
│    │ ▸ test         │ Problems 2 · Output · Search · Try · Tasks                   │               │          │
│    │                │ Ln 120, Col 8 · XML · LF · UTF-8 · ⎇ master · 2 problems     │               │          │
└────┴────────────────┴──────────────────────────────────────────────────────────────┴───────────────┴──────────┘
```

The rail on the left switches the side panel: Files, Search, Changes, Artifacts, Tasks.

**A change, start to end.** On a site whose site component is `my-site` (D17), a user looking at an example in the
gallery's `ExampleDetail` (`runtime/components/dev/example/screen/Gallery/ExampleDetail.xml`, an upstream screen) opens
Assist from "Customize this screen" (the `dev` agent, picked by default on dev-aide pages) and asks: "Add a due date to
examples and show it after Ends."

1. The agent calls `artifact` to describe `entity:moqui.example.Example` (its fields, file, line and origin) and its
   references (the screens and services that use it), reads the entity's element and the form with `source`, and, as
   the `site-customizing` skill says, calls `propose_edit` with two extensions in `my-site`: an `extend-entity` with a
   `field` `dueDate` in `my-site/entity/MySiteEntities.xml`, and in
   `my-site/screen-extend/example/screen/Gallery/ExampleDetail.xml` a `form-single name="ExampleFacts"` merge with the
   field placed after `exampleEndDate` in the form's `field-layout` (F16). Each edit is checked before it is shown; an
   in-place edit of the example component would have come back as a problem.
2. The drawer's card reads "Assist proposes 2 changes in my-site: Entity `Example`: + field `dueDate` (Date). Screen
   `ExampleDetail`: + field `Due Date` after `Ends`" with Preview, Accept all, Review and Reject. Preview renders
   `ExampleDetail` with the proposed extension (F14) and the record on the page; a note says the data appears once the
   entity half is applied. The user changes the title to "Due" on the card (its rows have their titles and places
   editable, as a service call's arguments are), previews again and accepts. A coder picks Review instead: both files
   open with the proposal as an inline merge, Accept and Reject on each hunk, and saves.
3. Accept writes both files. The report: entity `moqui.example.Example` relinked (or "restart to apply", with the
   button, until F5 lands), table `EXAMPLE` gained column `DUE_DATE`, screen `ExampleDetail` reloaded, no problems. The
   page shows the new field; both files show M in my-site.
4. The approval resolves as executed and the run reads "the user accepted 2 of 2 changes and edited one (the title)",
   then answers.
5. Home shows "Unpublished changes: 2". Publish commits them with the message Assist drafts and the current task's
   trailer, and pushes. In the Workspace the same changes sit in Changes with their diffs.

With "Allow editing upstream components" on, a framework developer gets the same flow against the example component's
own files. The same change from an agent in a terminal: it edits the two files on disk; the watcher reloads the entity
and the screen within a second; `moqui check` (or the MCP `check` tool) reports the files clean, or warns that they are
upstream; the Workspace's Changes shows them for review and commit.

---

## 2. Where it starts

As built, checked Oct 24, 2026.

**What follows a file change today.**

| Artifact | Follows its file | Where |
| --- | --- | --- |
| Screens (`screen/`, `screen-extend/`) | Yes: a cached definition is used while every file it was read from keeps its modified time, checked at most every 2 s outside production. Only whole caches clear (`ScreenFacade::clear_named`) | `core/screen/cache.rs` |
| `.qvue`, `render-mode text` files, templates | Yes: kept by location and modified time | `core/script/template.rs` `location_text` |
| Script files at a `location` | Yes: read again when the file changes, at a check interval, never in production | `core/script/runtime/facades.rs` (`script_texts` since the oxide engine, Nov 8) |
| REST API files | New paths: the roots are read again on a miss | `core/service/rest.rs` |
| Services | No: a file is merged into the factory's registry once and not read again; `lint` replaces the whole registry | `core/service/define.rs` |
| Entities | No: the model is immutable after `EntityModel::load` | `entity/share.rs` |
| SECA, EmECA and gitECA rules | No: loaded once per factory | `core/service/eca_rules.rs` |
| EECA rules | No: read on first use | `entity/load_feed/eca.rs` |
| A changed entity's table | Once per entity, on first use, when its group has `runtime-add-missing`: a missing table created, missing columns added | `entity/meta.rs` `check_table_runtime` |

`runtime/conf/MoquiDevConf.xml` still carries Java's expiries for the `service.location` and `entity.definition`
caches; the service registry and the entity model do not read them. So on a dev instance today a change to a service,
entity or ECA file the server has read takes a restart. Inline actions are no part of the problem: their scripts are
kept by their XML text (`core/script/actions.rs`), so new text compiles anew.

**What the dev-aide builds on.**

| Piece | What it gives | Where |
| --- | --- | --- |
| Assist | The agent runtime, approvals with hand-offs (Edit in screen, the transition observer), screen sessions on the tui model, skills with sections, the drawer's page state and suggested prompts | docs/ai/Assist.md, plans/archive/LLM-A2A-Assist.md |
| Canvas dialects | `openui` and `vue-sfc` with its sandbox frame; a registry that takes the planned `screen-xml` dialect as it is (`devOnly`) | `llm/ui/`, `webroot/js/WebrootAssistCanvas.js` |
| Registration from a crate | `submit_tool!`, `submit_dialect!`, `submit_assist_prompts!` | `llm/tools/mod.rs`, `llm/ui/mod.rs`, `llm/assist/prompts.rs` |
| MCP server | Read tools and admin-exposed services for agents outside, as the user | docs/ai/MCP.md |
| Sim overlay | A call run against an overlay of the database, the rows it wrote, a fence against outside effects; embedded Postgres builds only | `entity/cache.rs` (`enter_sim`, `sim_changes`), the approval preview |
| Command line | `moqui types` (TypeScript of entities, services and `ec`), `moqui lint` (expression parses with oxc, Groovy idioms and hazards), `moqui test --coverage` (services no spec called), `moqui tui --snapshot` and `--agent` | `devkit/typegen/`, `devkit/screen_lint.rs`, `devkit/lint_hazards.rs`, `core/service/coverage.rs`, docs/ui/TUI.md |
| XML Actions to JavaScript | One generator function per action element: the exact translation a composer shows | `fw/template/XmlActions.js` |
| Screen macros | The qvt and tui renderers the builder stamps | `fw/template/screen/ScreenQvt.js`, `ScreenTui.js` |
| Element positions | Each `MNode` has its file, line and column; the reader is hand-written, no XML crate | `lib/node/` |
| Widget fragments | Cached as re-serialized text (`node.write_string()`), so their positions are lost | `core/screen/definition.rs` `XmlFragment` |
| Vendored libraries | Vue 3.5.44 and its compiler for QuickJS, Quasar 2.35.1, Tiptap 3.31.4 with ProseMirror and Yjs in one bundle, highlight.js, Marked, DOMPurify, Mermaid, Chart.js, SortableJS, xterm.js; no code editor | `webroot/libs/refresh.mjs` then; since Nov 22, 2026 `runtime/components/base/webroot/build/libs/refresh.mjs`, run by `./moq build-js`, the libraries not committed |
| Read-only code | `code-view` (highlight.js) and the `moqui-diff` table | `fw/xsd/mr-xml-screen.xsd`, docs/data/Revision-Management.md |
| Git hosting | Hosted `local`, `db` and `remote` repositories over gitoxide, merge requests, branch rules, gitECA rules; the `git` feature, which today's default package (Lite) leaves out | docs/interfaces/Git-Hosting.md, docs/Build-Test.md |
| Co-editing | Yjs rooms on the notification socket (`yrs`), `m-coedit` | `collab/`, `docs/ui/Qvt-Client.md` |
| XSDs | 12 schemas, 7,319 lines, with documentation; nothing reads them (13 since Nov 14, 2026, with `mr-git-ci.xsd`; the schema digest reads them all) | `fw/xsd/` |
| Terminal and script console | The browser Terminal UI runs the applications; the SSH admin shell provides `js` with `ec`, gated by `SSH_SHELL` and Tools-app authorization. The obsolete Groovy Shell screen is removed. | `docs/ui/TUI.md`; the shell is `crates/moqui-host/src/command/shell.rs` since Nov 11, 2026 (`ssh/shell.rs` then), the `moqui>` command line of SSH and the browser Terminal |

**The corpus** the index and the reload work on (components/base and component, measured Oct 24, 2026): 1,251 XML
files; about 1,270 entity and view-entity definitions in 41 entity files; about 2,300 services in 163 service files;
920 screen files and 32 `.qvue`; 117 ECA rules (73 SECA, 36 EECA, 1 EmECA, 7 gitECA). The framework's 217-entity model
loads in about 5 ms (Performance-Implementation), so relinking the whole model on a save is cheap.

---

## 3. The component

### 3.1 Loading only in dev

- **Conf.** `MoquiDefaultConf.xml`'s `component-list` gains `<component-dir location="components/dev" purpose="dev"/>`
  after `component`. `purpose` (new, a comma list of instance purposes, empty for all) is also taken on `component`
  elements and on `component.xml`'s root; the dev-aide's `component.xml` says `purpose="dev"`. As built since Nov 13,
  2026 ([Components-Dir](Components-Dir.md)): the default conf's `component-list` has one
  `<component-dir location="components"/>`, and `runtime/components/components.xml` lists the sets in load order,
  `base`, `addon`, `<component-dir location="dev" purpose="dev"/>` and
  `<component-dir location="test" purpose="dev, test"/>`; the instance's purpose is the conf attribute
  `instance@purpose` (Conf-Paths, Nov 18).
- **The purpose at discovery.** Discovery reads `instance@purpose` of the default and runtime confs merged with the
  environment's names applied (`core/context/component.rs`, `effective_instance_purpose`): `moqui_conf__instance__purpose`
  from `-D` or the environment, else `runtime/.env`, else the runtime conf. A component's own conf merges after
  discovery and cannot turn dev components on.
- **Left out.** On another purpose, each component in a purpose-restricted directory, and each whose `component.xml`
  names other purposes, is left out with a WARN: `Excluding component dev-aide (runtime/components/dev/dev-aide): it
  loads only when instance_purpose is dev; this instance is production`. A `component` element naming such a component
  is left out too: strict, until the sandboxing is trusted for a particular use (D15). As built
  (`core/context/component.rs`, `Discovery::allows`) the WARN names the mark that left it out: `Excluding component
  dev-aide (runtime/components/dev/dev-aide): it loads only when instance@purpose is dev (its component directory
  runtime/components/dev); this instance is production`. A component element leaves out a component whose
  `component.xml` names a purpose; the demo component names none, so a conf that names it (`MoquiDemoConf.xml`) loads it
  on a production demo server.
- **Dependencies.** A component that loads on every purpose may not depend on a dev-only one: discovery logs an error
  naming both and leaves the dependent out (the others go on). A dev component may depend on any.
- **The directory.** `runtime/components/dev` is a component directory as `runtime/components/addon` is. The framework's own
  dev components are tracked in this repository, as components/base's are: the dev-aide, the example component, the
  component template and (since Oct 29, 2026) demo, which locks a public demo server down, each named in `.gitignore`
  as an exception to `/runtime/components/dev/*`
  (`!/runtime/components/dev/dev-aide/`). A user's own dev
  components sit beside them in repositories of their own, which this repository ignores as it ignores
  `runtime/components/addon`. `./moq`'s component tasks take `--dev` to work there (`component-get --dev`,
  `component-create --dev`), and `git`, `git-status` and `git-pull` include its repositories.
- The startup log names the dev components loaded, and `moqui version` the dev crates linked (§3.3).

### 3.2 Its parts

```
runtime/components/dev/dev-aide/
  component.xml            name="dev-aide" purpose="dev"; depends on the framework only
  MoquiConf.xml            the apps mount and the dev-aide conf element (§16)
  Cargo.toml, src/         the crate (§3.3): workspace files, the git layer, agent tools and dialects
  entity/                  moqui.dev.* (§16)
  service/org/moqui/devaide/  WorkspaceServices, VcsServices, ArtifactServices, ModelServices, TryServices, TaskServices
  screen/DevAide.xml       the app root, its menu and shell providers; screen/DevAide/ the screens of §1
  screen/devstatic/        DevAide.js (the client of the views and their pure parts) and its CSS
  data/                    DevAideSecurityData.xml and DevAideAgentData.xml (seed): access, the dev agent and its policy
  skill/                   the dev skills (§13.1)
  prompt/dev.md            the dev agent's addendum
  template/                component and screen templates (§11.2, §12)
  test/                    specs (moqui test dev-aide) and node tests of DevAide.js
```

As built (Nov 25, 2026), where the parts differ from the sketch:

- `service/org/moqui/devaide/`: `WorkspaceServices`, `VcsServices`, `ArtifactServices`, `ChangeSetServices`,
  `DocServices`, `EntityServices`, `ScreenServices`, `ServiceWriterServices` (with Try), `TaskServices`,
  `HostingServices`, `LibraryServices` (component libraries), `LocalRunServices` and `WorktreeServices` (and
  `HostedRootServices` since Nov 25, 2026, §18); and two
  scripts of the terminal's guided editors, `GuidedEdit.js` (what each twin reads, and its edit, Save and Discard steps)
  and `GuidedOps.js` (the browser views' operation builders, ported).
- `screen/devstatic/`: eight JS files and no CSS: `DevAide.js` (the Workspace, its views registry and pure parts; it
  adds the styles as a `style` element), `DevAideBlocks.js`, `DevAideBrowser.js`, `DevAideEntity.js`, `DevAideGit.js`,
  `DevAideQvue.js`, `DevAideScreen.js` and `DevAideService.js`.
- `template/site` only: the App and REST API kinds come from `runtime/components/dev/template` (§18).
- `test/`: the specs, `test/client/` (page tests in headless Chromium; node is not a test dependency), `test/agent/`
  (the evaluation tasks and their recordings) and `test/vectors/`.

### 3.3 Build and the Dev package

- The crate holds what must be Rust: the workspace file operations with their confinement (§4.1), the git layer
  (§4.2), the agent tools and dialects (§13), and the service implementations they share. The general pieces (reload,
  index, lossless XML, schema digest, checks) are the framework's (§17), because `moqui check`, `moqui refs` and MCP
  need them without the dev-aide.
- **The packages** (D16; docs/Build-Test.md changes to this):

  | Package | `./moq` flag | Cargo profile | Binary | Features |
  | --- | --- | --- | --- | --- |
  | Dev | (none) | `develop` | `target/develop/moqui` | `dev`: Lite's, `git`, `ssh` and `devtools` |
  | Lite | `--lite` | `lite` | `target/lite/moqui` | `lite`, today's Default package as it is |
  | Debug | `--debug` | `dev` | `target/debug/moqui` | `maximal` and `devtools` |
  | Maximal | `--release` | `release` | `target/release/moqui` | `maximal` |
  | Enterprise | `--enterprise` | `enterprise` | `target/enterprise/moqui` | `enterprise` |

  The Browser build is as it was. Every task that runs moqui (`run`, `load`, `test`, `save-db`, `archive` and the rest)
  takes the same flags and uses the Dev binary without one. The package is named Dev wherever a name can be (`./moq`,
  the docs, the `dev` feature); only its Cargo profile is `develop`, as `dev` is Cargo's own debug profile.
- **Revised Nov 2, 2026** (d8d47e083, D16): the Dev package and its `develop` profile are dropped, commented out in
  `scripts/moq/build.sh` (`package_profile`, `package_features`), `.cargo/config.toml` and the `dev` features of
  `crates/moqui` and `crates/moqui-host`. The packages are now (docs/Build-Test.md, Packages):

  | Package | `./moq` flag | Cargo profile | Binary | Features |
  | --- | --- | --- | --- | --- |
  | Maximal | (none) or `--release` | `release` | `target/release/moqui` | `maximal` and `devtools` |
  | Lite | `--lite` | `lite` | `target/lite/moqui` | `lite` |
  | Debug | `--debug` | `dev` | `target/debug/moqui` | `maximal` and `devtools` |
  | Enterprise | `--enterprise` | `enterprise` | `target/enterprise/moqui` | `enterprise` |

  Plain `cargo` builds the crates' default, `maximal` and `devtools`. `./moq build --lite -- --features devtools` adds
  the dev tools to Lite.
- **`devtools`** (a new feature of `moqui-host`, forwarded by `crates/moqui` and the generated crate) is what only
  development needs: the components/dev crates, the framework's file watcher (§6.3) and later `moqui lsp`. The
  dev-aide's crate is a workspace member, as components/base's crates are, which `crates/moqui` links when `devtools` is
  on; a user's own dev crates are linked by the generated crate (`target/moqui-app`) as optional dependencies that
  `devtools` turns on. `./moq build --release -- --features devtools` adds it to another package, as `inbound-smtp` is
  added to a Lite build (as built, `./moq build --lite -- --features devtools`, since release has it). Plain `cargo`
  keeps every feature, `devtools` included.
- **What changes with it.** The default build has git hosting, `git://` locations and the SSH server, so specs that say
  `requires: ["git"]` run in a plain `./moq test`, and the dev conf's `ssh_port` (2222) opens the SSH server on
  127.0.0.1 with `./moq run`, as 8080 and 8443 open the web server (a second instance on the machine sets other
  ports). The first build takes longer (gitoxide and russh). The default binary moves from `target/lite/moqui` to
  `target/develop/moqui`, so the README's Quick Start, docs/Build-Test.md, `moq`'s help and completion, and any script
  that names the path change with it. Since Nov 2, 2026 the default binary is `target/release/moqui`.
- A linked native component whose component is not loaded contributes nothing (docs/dev/Native-Components.md). The agent
  tools registered with `submit_tool!` are not gated by component (`llm/tools/mod.rs` `registered` takes every
  linked one), so each needs the `dev.aide` capability (§13.2) and checks the component and purpose when called. A
  binary without `devtools` (Lite, Maximal, Enterprise; since Nov 2, 2026 Lite and Enterprise) still loads the
  component's screens on a dev instance; its services answer that they are not built into this host, as a missing
  feature's do, and Home says how to build them in.

### 3.4 Access

- Artifact group `DEV_AIDE_APP` (the root screen, `inheritAuthz`), ALWAYS ALL for `ADMIN`, as `TOOLS_APP` and
  `SYSTEM_APP` are seeded (`runtime/components/base/tools/data/ToolsSecurityData.xml`); user groups `DEV_AIDE_USERS`
  and `DEV_AIDE_EXTENDERS` with the same screen access, for developers and business users who are not admins.
- Three permissions, in tiers, which every dev-aide service and dev tool checks: `DEV_AIDE_VIEW` (browse, search, read
  files, Try in sim); `DEV_AIDE_EXTEND` (everything of VIEW, and writes only inside site components, additive DDL
  only, Publish to the site's remote); `DEV_AIDE` (everything: in-place edits of upstream components when the toggle
  is on, destructive DDL, every git command). `ADMIN` and `DEV_AIDE_USERS` get `DEV_AIDE`; `DEV_AIDE_EXTENDERS` get
  `DEV_AIDE_EXTEND`. An agent has the tier of its user (§13.2).
- All of it is seed data of the dev-aide, so it exists only where the component loads.

### 3.5 The app root and the shell

- `MoquiConf.xml` mounts `component://dev-aide/screen/DevAide.xml` under `apps` as `dev`.
- `shell-providers` of the root: a `palette-source` `artifacts` (Entities, Services, Screens, Rules; the shell runs it
  only for users who may open the app), palette actions (Go to file, Go to artifact, New component, Repositories),
  `keymap` keys (Go to file, Go to artifact, Search in files, Save; as `moqui.keymap` actions, so a user rebinds them),
  and `assist-prompt` rows (§13.4). As built (`DA/screen/DevAide.xml`, `shell-providers`): the `palette-source` is
  group `DevArtifacts` ("Artifacts", `org.moqui.devaide.ArtifactServices.search#Palette`); the palette actions are the
  Workspace, Home (publish site changes), Settings, Entities, Screens, Services, ECA Rules, Go to artifact and
  Customizations; two `page-action`s, "Customize this screen" (the dev agent) and "Open in screen builder" (§18, P4 and
  P6); and four `assist-prompt` rows. There are no `keymap` rows: Save, Go to file and the editor's keys are bound by
  the Workspace itself (`onKey`) and `m-code-editor`, so a user cannot rebind them yet. Since Nov 25, 2026 the
  Workspace's are `moqui.keymap` actions the `KEYMAP` preference rebinds, and the editor's keys `DEV_AIDE_EDITOR`'s
  (see §18).
- In dev, framework error pages and Monitor Logs lines that name a file and line link to the Workspace at that line when
  the dev-aide is loaded (`ec.factory.getComponentInfoList()` tells a screen).
- **Customize this screen** (D18): on a dev instance with the dev-aide loaded, for users with `DEV_AIDE_EXTEND` or
  above, the shell's page menu and the Assist drawer's header offer it on every app page. It opens the screen builder
  (§11.2) on the page's screen, in extension mode when the screen is upstream, with the page's parameters, so the
  canvas shows what the user was looking at; the drawer's suggested prompts on app pages come from the recipes of
  §13.1 ("Add a field to this form", "Add a column to this list", "Add a button here").

---

## 4. The workspace and its repositories

### 4.1 Roots

- A root is a directory the Workspace shows and may write. By default: the git repositories that hold the loaded
  components (found by looking up from each component directory for `.git`: this repository holds the framework, tools,
  webroot, example and dev-aide, and each component cloned with git into `runtime/components/addon` or
  `runtime/components/dev` is its own), each loaded component in no repository (a plain root), and `runtime/conf` when
  no repository holds it. Settings and the conf add roots and exclusions (§16).
- A root lists the components inside it, so the tree can be scoped to one component or show the whole repository.
- **The site component and upstream roots** (D17). The conf's `site-component` (or Settings) names the component the
  site owns; more than one may be named, the first is the default target. A root whose components the site does not
  own is *upstream*: shown, searchable and openable, read-only with a lock chip on its files and its tabs, and every
  Save on it reads "Extend in my-site" and writes the extension there (§8.1, §11.2). The repository that holds the
  framework is upstream like any other. "Allow editing upstream components" in Settings (users with `DEV_AIDE` only)
  turns the lock off with a warning that names the fork. With no site component, Home says "No site component yet.
  Create one" and New component (§12) offers the Site kind first.
- **Confinement.** Every path resolves against its root's canonical directory: no `..` after normalization, no absolute
  path, symlinks resolved and required to stay inside the root, writes under `.git/` refused (and `.git/` hidden), a
  deny list (`runtime/db`, `runtime/log`, `runtime/txlog`, `runtime/tmp`, `runtime/.env`, `runtime/cert`, `target`),
  text over 2 MB opened read only, binary files shown (images, PDFs) or downloaded, never edited.
- **As built** (`DA/src/confine.rs`, `DENIED_RUNTIME` and the constants after it): the deny list is the runtime's `db`,
  `log`, `txlog`, `tmp`, `.env` and any copy of it beside it (`.env.bak`, a name that starts `.env`), `cert`, `save`
  (the database's saved copies), `sftp`, `install` and `opensearch`, and a root's own top-level `target`. `runtime/conf`
  (a root of its own when no repository holds it) is read and written at the full tier only (`hidden_below_full`: the
  conf files hold the datasource passwords). `runtime/worktrees`, the agents' worktrees (§21.8), are reached only as
  roots of their own, never as files of the tree that holds the runtime.
- Files a `.gitignore` ignores are dimmed (a toggle hides them); `target/` and `node_modules/` stay collapsed.

### 4.2 The git layer

The crate runs the `git` on `PATH` (or the conf's `git-command`) for working trees, never through a shell:

| Kind | Commands |
| --- | --- |
| Read | `status --porcelain=v2 -z --branch`, `diff` (worktree, index, commits; `--no-ext-diff`), `log` (NUL-separated formats, by page, by path), `show`, `blame --porcelain` (incremental), `branch`, `tag`, `stash list`, `remote -v`, `ls-files`, `check-ignore`, `grep` |
| Write | `add`, `reset`, `restore`, `apply --cached` (a hunk's patch), `commit -F -` (amend, sign-off), `switch`, `branch`, `tag`, `merge` (fast-forward only by default), `cherry-pick`, `revert`, `stash`, `init` |
| Network | `fetch`, `pull --ff-only` (rebase as an option), `push` (the upstream, set on the first push), `clone` |

- Arguments are argv, paths after `--`; `-c core.quotepath=off -c color.ui=false`; `LC_ALL=C` for parsed output;
  `GIT_TERMINAL_PROMPT=0`; `GIT_OPTIONAL_LOCKS=0` for reads, so status polling never takes `index.lock` from the
  developer's terminal.
- One write at a time per repository (queued); reads in parallel. Reads time out after 15 s; network commands after
  300 s, with Cancel, their `--progress` lines streamed to the page as events.
- Credentials are git's own: its helpers and the SSH agent of the server's environment. Nothing prompts; an
  authentication failure shows git's message and the hint (a credential helper, an SSH key, or the command in a
  terminal).
- Hooks run: a pre-commit hook's output shows in Output, and "Skip hooks" is a checkbox, off.
- Commits carry the logged-in user as author (`GIT_AUTHOR_NAME` and `GIT_AUTHOR_EMAIL` from the user account) and the
  server's OS identity as committer (`user.name`, `user.email`), so a local instance commits as its developer and a
  shared one (D19) still names who made each commit; the audit row names the user too. The Workspace shows both
  identities and warns when the committer's is not set. In a container, the developer's git config and credentials are
  mounted or an HTTPS token is used.
- **Shared mode** (`dev-aide shared="true"`, §16; D19): fetch, pull, push and clone are off unless an admin enables them
  in Settings, with a deploy token for the site's remote or a per-user HTTPS token, kept encrypted
  (`DevAideCredential`); the tree and the tabs show who else has a file open ("being edited by Jane", presence over the
  notification socket, ahead of F15); a save by one user is announced to the others with the file and who saved it,
  and their clean tabs take the new text (§4.9); the startup WARN on a non-loopback listener (§15) becomes INFO.
- No `git` on `PATH`: every root shows as plain, with a notice saying why (failure tolerant).

### 4.3 The layout: Gitea merged with an IDE

Gitea's repository page is a header and tabs, then a row with the file tree toggle, the branch drop-down, the
breadcrumbs, Go to file (T) and Add file, the file tree on the left and the directory or file on the right
(`templates/repo/view.tmpl`, `view_content.tmpl`, `view_file_tree.tmpl`); its editor is that page with the file in
CodeMirror and a commit form under it (`templates/repo/editor/edit.tmpl`, `commit_form.tmpl`). The Workspace keeps those
places and puts an IDE in them:

- **The repository bar**: the root picker (repositories and plain directories, with their components, a lock on the
  upstream ones), the branch drop-down as Gitea's (branches and tags tabs, a filter, Create branch from the current),
  ahead and behind the upstream, the change count, Fetch, Pull, Push (with its count), Commit (Changes with the message
  focused) and Publish (D18: stage the site component's changes, commit with a message Assist drafts and the current
  task's trailer, push; the guided arrangement's one git action). Publish pushes to the current branch unless a
  **publish branch** is set (question 15): per repository in its Settings, or per user by an admin (the
  `DEV_AIDE_PUBLISH_BRANCH` preference, set on the User screen in System and not shown to the user), as a name or a
  pattern such as `publish/{user}`; then Publish pushes there and opens a merge request on the hosting side when the
  origin is a hosted repository (Projects, or a known host), else names the branch to merge (the merge request side is
  designed in §21.4). Off by default; an admin
  may require it for a user or a repository, which hides the plain push.
- **Tabs**: Code, Changes, Commits, Settings (remotes, `.gitignore`, the root's components, the publish branch and
  whether it is required, Open on the hosting site when the origin is a known host); Branches, Tags and Stashes under
  the Advanced toggle, in the git-depth phase (P8).
- **Code**: the rail (Files, Search, Changes, Artifacts, Tasks); the tree (`m-file-tree`: lazy, filtered, git status
  on files with roll-ups on folders; New file, New folder, Rename, Move, Delete, Copy path, History, Blame, Open in its
  view, Show in the Artifact Browser); a directory shown as Gitea shows it (breadcrumbs with Copy path, Go to file, Add
  file with New file, Upload and From template, the entries with their last commit's summary and date, the README
  below); a file as an editor tab (§5); the bottom panel (Problems, Output, Search, Try, Tasks); the right panel
  (Outline and Inspector: the element at the cursor, its documentation, its artifact's summary and use count with
  Browse); and the status bar (line and column, language, line ending, encoding, branch, problems, the last reload).
- **Tabs are typed**: file tabs with a view (Text, or the file kind's visual view of §8 to §11) and tool tabs (an
  Artifact Browser, a commit, a compare, a change set to review, search results). The open tabs of each root are kept
  in the browser.
- **Search in files**: `git grep` in a repository (its `.gitignore` respected), a walk of the directory in a plain root;
  text or a regular expression, case, a path filter; the results in the bottom panel, each opening its line. Replace
  across files is later (as built, `search#Files` only; §18's Remaining list). Replace across files was built Nov 25,
  2026 (`replace#Files`, see §18).
- The shell's app drawer is closed while the Workspace is the page (its menu button opens it), and the Workspace takes
  the window's height with no page scroll.
- Below 1024 px the Workspace reads only: the tree, a file, Changes as a list, the browser in vertical orientation.

### 4.4 Plain directories

The same layout: the repository bar has a folder chip, "my-app · Not a git repository", where the branch
drop-down was, and Fetch, Pull, Push and Commit disabled with that tooltip; Changes, Commits, Branches, Tags and Stashes
are shown disabled; the tree has no status marks; a directory's entries show their modified time; a file's chip says
"Not versioned". Settings offers Initialize a git repository here (with a confirm). With no history, a delete or a move
asks once more.

### 4.5 Changes and commit

- The changed files in groups: Conflicts (when there are), Staged, Changes, Untracked; each with stage, unstage,
  discard (confirm), open and diff.
- A file's diff in CodeMirror's merge view (side by side or inline); the working tree side is editable. Stage, Unstage
  and Discard on each hunk (a hunk is staged by `git apply --cached` of its patch) come with the git-depth phase (P8);
  the first version stages by file.
- The message: a summary and a body, the current task's trailer as a chip (§14), Amend, Sign off; Commit, and Commit and
  Push.

### 4.6 History, branches, tags, stashes, remotes and conflicts

The first version has the Commits tab, Switch and New branch; the rest of this section is the git-depth phase (P8),
since a terminal does it already and the users of D17 and D18 rarely need it.

- **Commits**: the branch's log or a path's (a file's History), by page; a commit's files and diffs (`m-diff-view`,
  the `moqui-diff` look, read only), Browse files at this commit, Revert, Cherry-pick onto the current branch, Copy id.
- **Branches**: local with upstream and ahead and behind, and remote; Switch (refused with git's message when local
  changes conflict, with Stash and switch), New, Rename, Delete (a second confirm to force), Merge into the current
  (fast-forward only unless a merge commit is chosen), Compare two refs (as Gitea's compare).
- **Tags**: New (lightweight or annotated), Delete, Push. **Stashes**: Stash (a message, untracked files), Apply, Pop,
  Drop. **Remotes** (Settings): add, set URL, remove, prune.
- **Conflicts** after a pull, merge, cherry-pick or stash pop: a file opens three ways (ours, the result, theirs) with
  Accept ours or theirs on each conflict and the result editable; Mark resolved stages it; Abort runs the operation's
  `--abort`.
- No rebase, `reset --hard` or force push in the first version, but `push --force-with-lease` after a confirm that names
  the remote branch (question 8).

### 4.7 Repositories

`dev/Repositories` lists every root as `./moq git-status` does: kind, path, components, branch, upstream, ahead and
behind, changes, last fetch. Fetch all and Pull all (fast-forward only) go root by root, and one that fails is reported
while the others go on; a pull ends with the reload's report and, when the index finds an anchor of a site extension
that the upstream no longer has (§5.6 "extension anchors"), "Extensions affected: 2", which opens Problems at them. From
here: Get a component (through `./moq component-get` from `addons.xml` and `myaddons.xml`, `--dev` for
`runtime/components/dev`, when the runtime has `moq`), New component (§12), and Clone a URL into
`runtime/components/addon/<name>` or `runtime/components/dev/<name>`. A component got or cloned is previewed as System ›
Components does ([Component-Deploy](Component-Deploy.md), Phase 2): when nothing in it waits for a restart,
Repositories offers **Load**, which loads it on the running server with its seed, seed-initial and install data;
otherwise it loads at the next restart, which a banner says with the reasons.

### 4.8 The file status in every tool

`m-dev-file-status` heads the editor and every visual view: the root and path (Copy), the status (M, A, D, U,
conflicted, ignored, Not versioned) and the branch with ahead and behind; its menu has Diff, History, Blame, Stage,
Discard and Commit.

### 4.9 Changes from outside

The framework's watcher (§6.3) passes changed paths to the dev-aide, which refreshes the tree and the status (300 ms
after the last) and tells the open tabs. A clean tab takes the new text and keeps its cursor and scroll. A tab with
edits shows "Changed on disk" with Compare, Reload (drops the edits) and Keep mine. Save checks the disk itself (§5.7),
so nothing is overwritten without being seen.

### 4.10 Projects' Code, reviewed

IronStone Projects' Code (`boss/plan/design-projects.md` §7, `boss/screen/Projects/Code/`, `ironstone.projects.CodeServices`)
hosts repositories for teams in production: Repositories, RepositoryDetail with Files, Commits, Branches, Tags,
Activity and Settings, Compare, CommitDetail, merge requests with reviews and line comments, Git access, all over
`org.moqui.git.GitServices` and `GitReviewServices`, and tied to work items, projects and client access. Its §7 says
searching code and editing files in the browser belong to "the coming developer tools".

| Part | Projects (hosted repositories) | Dev AIDE (working trees) | Where it lives |
| --- | --- | --- | --- |
| File tree | `RepositoryFiles`: one directory at a time | `m-file-tree`, with git status | framework widget; Projects may adopt it |
| File view | `code-view` | `m-code-editor` (read only or editing) | framework |
| Diff | the `moqui-diff` table | CodeMirror merge view, `m-diff-view` | framework |
| Log, branches, tags, compare | gitoxide, through `GitServices` | git command, through `VcsServices` | each its own; the same shapes |
| Merge requests, reviews, CI statuses, webhooks, branch rules | yes | no: links to Projects when the origin is a hosted repository. Since Nov 14, 2026 (§21, P11 to P13): a connected group server's merge requests, review threads and checks in the Workspace; merging, webhooks and branch rules stay the server's | Projects and the framework's hosting |
| Status, staging, commits, push and pull to remotes, stashes, conflicts | no | yes | dev-aide |
| Work items, clients | yes | the task panel (§14) | Projects; dev-aide reads a task source |

Confirmed with the user (D7): Projects' Code stays separate and different, with only the safe repository features. It
reads repositories, and writes only refs, merges, reviews and settings through the hosting services and their access
checks (`check#GitRepositoryAuthz`, the branch rules); it never edits or runs code. Moving it into the dev-aide would
also remove it from production, where Projects needs it, and its back end is not a working tree. So the two share what
is underneath (the framework's hosting services and the widgets) and stay independent, neither depending on the other,
and they link: a working tree whose origin is a hosted repository of a Projects server gets Open merge request there.
Editing a hosted repository's files in the browser (each save a commit through `git://`), the editing §7 left to the
developer tools, is a later root kind of the dev-aide (§18, P10), on dev instances only. Code search, read only, is a
safe feature by the same rule; whether Projects takes it back from "the coming developer tools" is its plan's call.
The hosted root kind was built Nov 25, 2026 (see §18).

Smithy (Nov 11, 2026; [Dogfood](../Dogfood.md#5-smithy)) is a third face of the same hosting services: a PASS app in
mr-pass for public accounts and anonymous readers, with groups, forks, issues and pipelines. It runs no code and has
no working tree (D22), and it keeps the same independence: it shares the framework's services and widgets with
Projects' Code and with the dev-aide, and depends on neither. It goes one step past Projects' Code: a text file is
edited on its page and saved as a commit, or as a merge request, through the hosting services (Dogfood §5.7), one
file at a time. Editing many files of a hosted repository with the IDE's tools stays the dev-aide's later root kind
(P10), on dev instances only. A working tree whose origin is a repository of a Smithy or a Projects server is served
the same way by §21.

---

## 5. The editor

### 5.1 CodeMirror 6

- **Not Monaco.** Monaco is several MB, needs web workers (and `worker-src blob:` in a policy), does poorly on touch and
  small screens and themes apart from Quasar. CodeMirror 6 is MIT and modular, under a megabyte minified with the
  languages here, with XML schema completion, nested languages, lint, a merge view with per-hunk controls and an
  accessible DOM, and no `unsafe-eval`. Gitea's editor uses it now (`web_src/js/modules/codeeditor/main.ts`, with the
  VS Code keymap and indentation markers), where it had Monaco before.
- **The bundle**: `webroot/libs/codemirror/codemirror.min.js`, an esbuild IIFE exposing `CodeMirror`, built by
  `refresh.mjs` from pinned packages, each published at least two weeks before it is pinned as the others are:
  `@codemirror/state`, `view`, `language`, `commands`, `search`, `autocomplete`, `lint`, `merge`, `lang-xml`,
  `lang-javascript`, `lang-markdown`, `lang-json`, `lang-css`, `lang-html`, `lang-vue`, `lang-sql`, `lang-yaml`,
  `lang-rust`, their `@lezer/*`, `@replit/codemirror-indentation-markers` and `@replit/codemirror-vscode-keymap`; with
  MANIFEST.json and NOTICES.md entries and the [License-Review](License-Review.md) gate (all MIT). It loads when
  the first editor mounts (`moqui.loadScript`), as Tiptap's does; other languages come later as a second bundle of
  legacy modes. Since Nov 22, 2026 ([JS-Build](JS-Build.md)) the script is
  `runtime/components/base/webroot/build/libs/refresh.mjs`, run by `./moq build-js` from committed locks and checked
  against `MANIFEST.json` by `./moq verify-js`; the built libraries under `webroot/libs/` are not committed.
- **The widget**: `m-code-editor` in a new `webroot/js/WebrootCode.js` (loaded on first use and registered with
  `qvt.registerLate`, with `m-file-tree` and `m-diff-view`): `modelValue`, `language` or `file-name`, `read-only`,
  `line-numbers`, `wrap`, `highlight-lines`, and the URLs of a schema digest, completion and checks; it emits
  `update:modelValue`, `save` and `cursor`, and gives the dev-aide its `EditorView`. In an XML screen,
  `text-area editor-type="code"` with a new `language` attribute puts it in a form (the SQL runner, Service Run's JSON,
  a script field). It follows the shell's dark mode and the user's font size and keymap (default or VS Code; Vim later).
  As built: the font size is fixed at 13 px (`WebrootCode.js`), and there is one keymap, CodeMirror's default with
  the common VS Code bindings: `@replit/codemirror-vscode-keymap` was left out in P1a (it carries no license text,
  §18). No Vim keymap, and no second bundle of legacy modes, yet. Editor settings (font size, tab size, wrap, white
  space, keymap and keys) were built Nov 25, 2026 (see §18).
- highlight.js stays for `code-view` and for code blocks in Markdown.

### 5.2 One buffer, many views

- A file tab holds one CodeMirror `EditorState`: the text and its history. A visual view reads the buffer's outline
  (Lezer's XML tree as elements with their names, attributes and spans, kept current as the text changes) and the
  server's data on the artifact. A gesture becomes operations of the lossless XML layer, which answer text edits; the
  view dispatches them as one transaction, one undo step, and reads the outline again.
- **The lossless XML layer** has one implementation, Rust in `lib/xml_edit/`, with its vectors in
  `crates/moqui-lib/testdata/xml-edit-vectors.json`; the agents' edits and the server's own use it directly, and a view
  applies an operation through it either in the browser through the WASM build of `moqui-lib` (a small module exposing
  `xml_edit`, loaded with the first visual view) or, until that module is built, by `POST xml-op` with the buffer's
  text and the operations, answered as replacement ranges the view dispatches as one transaction (a millisecond on a
  dev server). Lezer stays in the client for the outline, highlighting and cursor-to-element; it never writes.
  Operations: set, remove and rename an attribute; insert an element before, after, first in or last in another;
  remove; move; replace; set the text (a CDATA section kept); wrap and unwrap. New text follows the file: its
  indentation unit and line endings, and attributes on one line unless the siblings wrap theirs. Nothing else in the
  file changes.
- Undo is the buffer's: Mod+Z in a visual view undoes its last operation, and switching views keeps the history. A
  tab's unsaved text survives a reload of the page (IndexedDB, by root and path with its base hash, offered back when
  the file is opened). As built it is kept in `localStorage` (`DevAide.js`, `store`), not IndexedDB (§18); in
  IndexedDB since Nov 25, 2026 (see §18).

### 5.3 Moqui XML

- **The schema digest.** The server reads the framework's XSDs into a digest per root element (the elements, the
  children each takes, and each attribute's type, enumeration, default, whether it is required, and documentation),
  kept by the XSDs' hash. It feeds `lang-xml`'s `elements` (completion of elements, attributes and enumerated values),
  hovers, the checks, the composer's palette and the properties panels. An XSD construct the reader does not take is
  logged, and that element is left open (any child, any attribute).
- **The reference rules.** One table in the framework (`devkit/refs.rs`) says which attribute names which kind
  of artifact and how it resolves in its context: `entity-name` an entity; `field-name` under an `entity-find`, or in a
  form with a `map` or `auto-fields-entity`, a field of that entity; `service-call`'s `name` a service, and its
  `field-map` names its in-parameters; `location` a resource; a `link` or `default-response` `url` a screen path
  relative to the screen; a form's `transition` a transition of the screen; a relationship's `related`; a SECA's
  `service`, an EECA's `entity`; `extends`, `implements`; in a data file the element names (entities), the attributes
  (fields) and status and enumeration ids (rows). The expression sites (`condition`, `from`, `in-map`, `${}` in text)
  are the list `moqui lint --screens` parses (`devkit/screen_lint.rs`). The table drives value completion (from
  the index, and for status items and enumerations from the database), go to definition (F12, Mod+click), references
  (Shift+F12, the browser's lists), hover cards (an entity's fields, a service's parameters) and the reference checks.
  `lang-xml`'s own completion knows only the digest's elements, attributes and enumerated values; everything the table
  adds (a field under its `entity-find`, a service's parameters in its `field-map`, a screen path from the screen) is a
  custom completion source over the index, a work item of its own.
- **JavaScript inside**: `<script>` bodies and the expression sites are JavaScript within the XML (CodeMirror's mixed
  parsing): highlighted, completed (§5.4) and checked.

### 5.4 JavaScript

- Completion of `ec` from a JSON digest of the host API that the type generator writes beside `moqui-host.d.ts`
  (`devkit/typegen/`: the facades and methods with their documentation); of the names known at the cursor (in-parameters,
  names set before); of entity and service names inside the string arguments of `ec.entity.find`, `makeValue` and
  `ec.service.sync().name`; and of in-parameter names in a `.parameters({...})` object of a named service.
- Checks: the oxc parse `moqui lint` runs, and the hazards of `devkit/lint_hazards.rs`. A script file at a
  `location` is checked as the function body it runs as (`core/script/parse.rs` `file_function`). A TypeScript checker
  is later and optional (question 10): if the framework takes TypeScript for scripts generally, its tools are in the
  binary and the checker is the server's, run as the other server checks are; a browser worker over `moqui types`'
  declarations only otherwise.

### 5.5 Markdown and the rest

Markdown with fenced code in its languages and a preview beside it (`m-markdown`); a skill file's front matter checked
as the skill index reads it. JSON, CSS, HTML, SQL, YAML and Rust are highlighted and edited (Rust says rebuild needed).
A `.qvue` file has its template, script and style each in its language, the template checked with the vendored Vue
compiler as `core/screen/vue_check.rs` does. Any other text is plain.

### 5.6 Checks

- **Sources**: the schema digest (an unknown element or attribute, a missing required attribute, a value outside its
  enumeration); the reference rules (an unknown entity, field, service, parameter, screen path, transition, form or
  location); JavaScript parse errors at expression sites and in scripts, placed inside the attribute value; the
  framework's lints; Vue template compile errors; and the reload's own failures (a service that did not register, with
  `core/service/define.rs` `registration_failures`' text).
- Two rule classes of D17: **upstream edit** (a change to a file of an upstream component while the lock is on, with
  the extension that would do it: "add the field through extend-entity in my-site") and **extension anchors** (a
  `screen-extend` whose named form, container, section or transition the base screen no longer has, an
  `extend-entity` whose entity is gone, a SECA whose service is), run after every reload and after a pull (§4.7), and
  by `moqui check --extensions` in CI.
- The schema checks run in the browser as the user types; the server's run 500 ms after typing stops and on save, on
  the buffer's text (`POST check` with the text and its hash).
- Each problem names its rule, and where there is one, the skill section and the XSD's documentation, so the Problems
  panel and the agents read the same words (§13.1).
- The Problems panel lists the open files' problems and the last reload's, across roots; a click opens the place.

### 5.7 Save

- One Save for every tool (Mod+S, Save all; the visual views' Save is the same): `POST save` with the root, the path,
  the text and its base hash. The server checks the user, the root and the path, and the base hash against the file (a
  409 with the disk's text when they differ, which opens Compare); keeps the file's line endings, encoding (UTF-8, a
  BOM kept) and mode; writes a temporary file beside it and renames it over; writes an audit row; reloads (§6) and
  checks; and answers the report: the new hash, the file's git status, what was reloaded, any DDL run, the problems,
  and whether a restart or a rebuild is needed.
- The status bar and a toast show it ("Saved · service file reloaded: 14 services · 9 ms"). A reload that fails keeps
  the previous definitions loaded and shows as a problem.
- Create, rename, move and delete take the same checks and audit; moving an artifact's file offers to update the
  references the index finds (§7).
- Save is explicit in every view, Design included: the canvas previews the unsaved buffer through F14's overlay
  (§11.2), so a save is a decision, and the buffer's undo is the way back before it. Save all writes files by artifact
  kind (entities, then services, then ECA rules, then screens), as the reload API orders them (§6.2), so a screen never
  loads before its field.

---

## 6. Live reload

### 6.1 What a change reloads

| Change | Reload | Change in the framework |
| --- | --- | --- |
| Screen XML (`screen/`, `screen-extend/`) | Its cached definition dropped, with the resolved paths holding it, at once instead of at the next 2 s check; a `screen-extend` file drops the screen it extends | F6 (`ScreenFacade::forget`) |
| `.qvue`, `.qjs`, `.tui.json`, `render-mode text` files, templates | Their text cache entry dropped (kept by modified time already) | F6 (an entry drop) |
| Script files | Their script text dropped (read again on change already, at an interval) | F6 |
| Service files | The registry rebuilt from every service file, as `lint` replaces it today, so replaced and removed services, `implements` and `service-include` are all resolved by the same code as a boot (inline actions compile anew from their new text); a per-file merge only if the rebuild measures slow on the corpus of §2 | F3 |
| REST API files | The roots read again | F6 |
| SECA, EmECA and gitECA files | That kind's rule set built again from its files (81 rules today) | F4 |
| EECA files | The EECA rules built again | F4 |
| Entity files | First version: "restart to apply", with the restart button (§6.5); the restart's startup add-missing check makes the new columns. Later (F5, staged to the modeler's phase): the changed files read again, the model relinked and swapped in (requests in flight keep the one they have); derived definitions, data document and SQL caches and the entity caches of the changed entities dropped; the add-only table check of those entities run again | F5 (staged) |
| Data files | Nothing by itself; Load and Check (§12) | |
| Skill files | That file synced into the skill index | F6 |
| `MoquiConf.xml`, `component.xml`, the runtime conf | Restart needed | |
| `src/**/*.rs`, `Cargo.toml` | Rebuild needed (`./moq build`) | |
| webroot JavaScript and CSS | The open pages are told to reload | |

### 6.2 The reload API

`devkit/reload.rs` `reload_paths(paths) -> ReloadReport`: classifies each path by its place and root element,
groups the paths by kind and runs the kinds in dependency order (entities, services, ECA rules, screens and the rest),
each kind once (one relink for every changed entity file) and each independently (a failure is reported for its file
and the rest go on), and answers per file what it reloaded, added and removed, any DDL, the
problems, and restart or rebuild. The dev-aide's save and the watcher call it; the last 200 reports are kept for Home's
reload log and the agents (`check` with no file, §13.2).

### 6.3 The watcher

On a dev instance of a package with `devtools` (Dev and Debug, §3.3; since Nov 2, 2026 Maximal, the default, and
Debug), with `dev-reload` on (it is when `instance@purpose` is dev, unless turned off; `instance_purpose` until
Conf-Paths renamed it, Nov 18, 2026), a file watcher (the `notify`
crate: inotify, FSEvents, ReadDirectoryChangesW; through the license gate and `deny.toml`) watches every component
directory except `runtime/db`, `log`, `tmp` and `target`. It waits 300 ms after the last event (an editor's
write-and-rename is one change) and calls the reload for what changed. It is the framework's, so an agent or an editor
in a terminal gets live reload without the dev-aide; the dev-aide adds its tree and tab events.

### 6.4 In the browser

A reload sends `DevReload` notifications (`/notws`) to the users with the dev-aide open: the Workspace refreshes, an
open screen preview reloads in place, `moqui.componentCache` drops the screens whose files changed (a cached `max-age`
screen would otherwise stay), and the problems update.

### 6.5 Restart and rebuild

A part of the conf that the conf reload cannot apply live, a `component.xml` change, or a component that is not loaded
live needs a restart, and a Rust change a rebuild; a banner says which. Entity changes relink (F5), conf files reload
([Component-Deploy](Component-Deploy.md), Phase 1), and a new component can be loaded live (§4.7). **Restart**
is a button on the banner from the first version: the server re-executes itself with its arguments (a `DEV_AIDE`
transition, audited; under `./moq run` the same process comes back), `DevReload` tells the open pages to reconnect, and
the Workspace returns to its tabs from the browser's state. Sessions and the sim overlay are lost, which the confirm
says. It is the universal fallback that makes every phase shippable without the risky reloads.
**Rebuild** (`./moq build` run from the app, its output streamed, then the restart) is later (P10); the banner shows
the command until then. Built Nov 25, 2026 in a host session of the Terminal (`rebuild#Server`, see §18).

---

## 7. The artifact index and the Artifact Browser

### 7.1 The index

- **Artifacts**, each with an id, kind, name, component, file, line, a one-line summary and its **origin** (the
  defining component, each component whose `extend-entity`, `screen-extend` or form `extends` adds to it, with file
  and line, and the DbForm rows that change a form): entities, view entities and their extensions, and fields;
  services, with what they implement and include; screens with their transitions and forms; SECA, EECA, EmECA and
  gitECA rules; REST resources and methods; data documents, data feeds, service jobs, artifact groups, email templates
  and DbForm forms (rows of the database); scripts and templates (files); skills. Whether a component is upstream or
  the site's (D17) is a property of the component, so every view and the agent can say which side of the line an
  artifact and each of its extensions is on.
- **Ids**: `entity:mantle.order.OrderHeader`, `field:mantle.order.OrderHeader.statusId`,
  `service:mantle.order.OrderServices.place#Order`,
  `screen:component://mr-marble/screen/SimpleScreens/Order/OrderDetail.xml`, `transition:<screen>#<name>:<method>`,
  `form:<screen>#<name>`, `form-field:<screen>#<form>@<field>`, `subscreen:<screen>#<item>`,
  `ext:<screen>#<ext-action|ext-panel>:<name>`, `relationship:<entity>@<[title#]related entity>`,
  `index:<entity>@<name>`, `view-member:<view entity>@<entity alias>`, `record:<entity>:<pk values>`,
  `widget-template:<file>#<name>`, `seca:<file>#<key>` (and `eeca`, `emeca`, `giteca`; the key is the rule's `id`,
  else its `rule-name`, else its target and event), `rest:/mantle/orders`, `job:<jobName>`,
  `document:<dataDocumentId>`, `file:<root>/<path>`.
- **References**, each with its source position and how it refers (`entity-find`, `entity-auto create`, `service-call`,
  transition service, SECA `post-service`, `subscreens-item`, `link`, `member-entity`, relationship, script string,
  and the **extension anchors**: a `screen-extend`'s named form, container, section or transition, an
  `extend-entity`'s entity, a SECA's service, so a pull can report what an upgrade broke, §5.6):
  from the XML by the reference rules (§5.3); from scripts and inline `<script>`s by oxc, the string literals of the
  calls the rules name; from rows (a job's service, a data document's entities, an artifact group's members).
- **User paths.** So a reader can walk what a user clicks from an app root to a service (screen → subscreens → screen,
  `link` or response → transition, form → transition, transition → service) and check what feeds the service:
  - a `link`'s or response's `url` and a form's or ext item's `transition` that is no transition of its own screen (or
    names a subscreens item of it too: the subscreen comes first, as Moqui walks a path) is a `screen-path` reference
    (`../Assignments`, `EditTask`, `Sub/Screen/trans`, `/apps/a/B`, `//Commons/Party`), walked as Moqui walks a screen
    URL from the screen it is written in and resolved to `screen:<location>` or `transition:<screen>#<name>:<method>`:
    `.` and `~name=value` segments are dropped; `..` goes up to the parent screen, and when a screen has several
    parents (its directory's screen, the screens whose items name it) the path resolves only when the walk from them
    reaches one artifact; each segment is a subscreen (a `SubscreensItem` row, else a conf mount, else a
    `subscreens-item` of the screen or of a `screen-extend` of it, else the directory subscreen), entered through a
    `no-sub-path` item that holds it (the item's summary ends `, no-sub-path`), or a transition, which ends the path
    (the rest is extra path); `Name.<mode>` is the screen or transition `Name`; at a screen with `allow-extra-path`
    (its artifact's mark) a segment it has no child for ends the path there, the rest extra path, as Moqui's walk ends
    (a sparse `//...` search is as before); a transition of several methods is the one of the request's method, else
    the one of any method, else the first: `get` for a link, a response and a default item, `post` for a form; `/...` is walked from
    the webroot screen, and `//...` is searched for under it as Moqui's `findSubscreenPath` searches. An expression, a
    URL with a scheme, `.`, and a URL that is only a query or a fragment make none; a path that cannot be walked stays
    unresolved;
  - a `link`, response or form naming a transition of its own screen is a `transition` reference, and a subscreen of
    that name the file does not show (a directory subscreen, a conf mount, a row) comes before it: the reference
    resolves to the screen, and is walked again when the screens change;
  - a screen `Foo/Bar.xml` beside `Foo.xml` is a directory subscreen of it: a `subscreens-item` reference from
    `screen:<Foo.xml>` to the screen, read from `Bar.xml`, with origin `directory` (resolved while `Foo.xml` itself is
    there; an explicit item of the same name is the one Moqui uses);
  - the mounts of the merged conf (`screen-facade/screen/subscreens-item` of every `MoquiConf.xml`) are subscreen
    artifacts `subscreen:<screen>#<name>@conf` of the pseudo file `conf:screen-facade`, and the
    `moqui.screen.SubscreensItem` rows `subscreen:<screen>#<name>@row` of `db:moqui.screen.SubscreensItem`, each with
    its `subscreens-item` reference to the screen it mounts (a row of a user group is `@row:<userGroupId>`, an item of
    its own that a row of every user wins over); both are read at each build, so `/apps/...` and `..` from an app's
    root walk them. While the server runs, each conf reload that changes the screens (the watcher, `reload#Conf`,
    System › Conf, a pull, a component load, SIGHUP) reads the mounts again, and a `SubscreensItem` row written (the
    entity's screen configuration generation moved) reads the rows again at the next use of the index or the end of an
    update; when they changed, the paths are walked again as for a file. A project's index (a directory read on its
    own, `MemoryIndex::of_files`) reads the mounts of its components' own `MoquiConf.xml`s, merged in component order;
  - a screen's default subscreen (its `subscreens@default-item`, the conf's `default-subscreen`, a row's `makeDefault`)
    is a `screen-path` reference from the screen with `refType` `default-item`, and each `conditional-default` one
    with `refType` `conditional-default`: a path that ends at the screen goes on through it;
  - when an update changes the screens, subscreens items or transitions (their ids, summaries and marks differ before
    and after it: a transition's calls and field-maps, a screen's `allow-extra-path`), every `screen-path`, directory
    and same-screen `transition` reference of the other files, and every form field's binding by a path, is walked
    again (one read of each, lookups in memory), so a renamed or moved item, an item over a directory subscreen, or a
    transition's new service moves what goes through it; a build that read every file walked each as it read it;
  - each field of a form the user fills (not one with only a `header-field` or a `submit`) is a binding from the form
    to an in-parameter of each service the transition it posts to passes the request's parameters to: its
    `service-call` with no `in-map`, `in-map="true"` or `in-map="context"`, and each `service-call` of its actions with
    `in-map="true"` or `in-map="context"` (the transition's summary says them: `calls <service>`, `own in-map`,
    `request to <service>`; its marks list each call with its `field-map`s). The parameter is the field's name, or the
    `field-name` of a `field-map` whose `from` is the field's name (a call with an `in-map` of its own too).
    `sourceKind` is `form-field`, the field's `form-field:` id in `sourceId`. The binding is written by the path the
    form posts to (a transition of its own screen is a path of its name), `parameter:screen-path:<screen>#<path>@in.<field>`,
    and the resolver makes one row for each service the transition reached takes it in, each with its slot in
    `toPath` (`<id>#<k>`), and one naming the path while it reaches none; when the screens change the slots are
    walked again, added and removed;
  - what a service or form declares to be filled in from elsewhere is expanded into rows of its own file, with the
    origin it comes from (`auto-parameters`, `implements`, `auto-fields-entity`, `auto-fields-service`, `extends`), as
    Moqui fills it in: a service's parameters from its implemented services (first; a `required="disabled"` one left
    out, `required` set when the `implements` says) and its `auto-parameters` (the entity's fields by `include` and
    `exclude`; with no entity the implementing service's noun), merged by name as Moqui's `merge_param` merges, each
    setting only what it gives (a declared parameter's row then says the merged type and `required`); a form's fields
    from the form it extends (and the fields `screen-extend`s add to that form; a `DbForm` it extends is left out),
    its `auto-fields-entity` (`all`, `pk` or `nonpk`, `exclude`, no `lastUpdatedStamp`, a form-list without the very
    long text types) and `auto-fields-service` (`in`, `out` or `all`; an entity-auto name the noun's fields), its own
    fields winning (one with no widget, or an empty `default-field`, keeps the widget and binding of the field it
    merges into), each field with its binding. What each declares is kept in the artifact's marks
    (`DevArtifact.marks`), by definition (of a service defined twice, the file that sorts last); the expansions are
    made from the declarations alone, never from rows expanded before, and when an update changes an entity's fields,
    a service's parameters or a form's fields, every service and form that reads them, in turn, is expanded again, and
    its rows written again in its file when they differ (a write that fails is written again at the next update).
    Not yet (built Nov 25, 2026, see §18): a view entity's `alias-all` aliases and an alias's key and type (its fields
    are its `alias` elements, none a key); a declared parameter written before an `auto-parameters` element of its name
    is merged as if after it;
  - a transition's own `service-call` gives the transition parameters, expanded as above with origin `service-call`:
    each out-parameter of the service (`parameter:transition:<screen>#<name>:<method>@out.<name>`), and each
    in-parameter when the call passes the request's parameters (no `in-map` of its own) and the transition declares no
    `parameter` or `path-parameter` of its name (`@in.<name>`). A `required="disabled"` one is left out. A transition
    with only `actions` declares no out-parameters: what its actions put in the context is not a contract, so the
    schema has no element for it. When the service's parameters change, the transition is expanded again;
  - every artifact with parameters (a service, a screen, a transition, a REST method, a derived service) gives them as
    (direction `in`, `out` or `path`, name, type, `required`, default), and one function makes their rows
    (`crates/moqui-devkit/src/index/parameter.rs`): the id `parameter:<owner id>@<direction>.<name>`, the name
    `<owner name>@<direction>.<name>`, the summary `<direction> <type>, required=<true|false|disabled>[, default <v>]`
    and the parent (the owner, or the parameter a nested one is in);
  - an entity-auto name no file defines a service for is a derived service of the entity (`derived:entity-auto`) with
    the in and out parameters its runner takes;
  - `moqui check --extensions` warns of a form whose transition calls a service with a required in-parameter that has
    no default and that nothing the form posts gives (`reference.required`): no field, `field-map`, `parameter` of the
    transition or its screen, `hidden-parameters`, or the row ids of a `row-selection` it is in; a form with
    `pass-through-parameters`, one whose transition has a call with an `in-map` of its own, and a service the index
    knows no parameters of are not checked. An `in-map` expression or a parameter of the URL may still give it.
  - Not yet: the bindings of a REST method into its service, and artifact groups' members (built Nov 25, 2026, see §18).
- **Observed calls.** On a dev instance the artifact stack (`core/context/artifact.rs`) counts each pair of a frame
  and the frame pushed on it (screen, transition, service, entity): what static reading cannot see (a name made at run
  time) and what really runs. The counts are kept per thread and merged each second, so a push costs one map update,
  and the merged counts are written to `DevArtifactCall` rows each minute, so they survive a restart and join the
  reference lists; between flushes the memory holds at most 200,000 pairs, the oldest dropped first.
- **Stored in the database** (answered question 11). The index is rows: `moqui.devtools.DevArtifact` (one per
  artifact, with its origin and its file's hash), `DevArtifactRef` (one per reference, with its position and how it
  refers) and `DevArtifactCall`, framework entities in `fw/entity/DevToolsEntities.xml`, shaped for the questions the
  app asks, so the database does the filtering by kind and component, the sorting, paging and counting, and the text
  search (the dialect's own operators where it has them, `LIKE` on the name's segments elsewhere), and a restart keeps
  the index: a file whose hash is unchanged is not read again. Built in the background at startup on a dev instance,
  or at first use; kept current per file by the reload (§6), which replaces that file's rows in one transaction. A
  file that does not parse is logged, and its old rows stay, marked stale. How far it scales is measured, not assumed:
  the corpus of §2 and a synthetic one ten times its size, in P3; the target for the corpus is a first build in under
  2 s on the Dev package and a per-file update in milliseconds. A model-only boot (`moqui check` and `moqui refs`
  without `--server`) builds a small in-memory index of the loaded definitions instead, enough for the reference
  checks. As built the tables are five, with `DevArtifactProject` (§7.4) beside them: `DevArtifactFile` (each file's
  hash, and whether its rows are stale), `DevArtifact`, `DevArtifactRef`, `DevArtifactBinding` (one value flowing into
  or out of a call's parameter: a `service-call`'s `field-map` and the like, and a form field's binding into the
  services its transition calls, with the source of the value and the path it is written by) and `DevArtifactCall`.
- **API**: `find(text, kinds, components, limit)` (camel case and segment matching: `OrdHdr`, `place#Order`),
  `describe(id)`, `refs(id, direction, kinds)`, `at(file, offset)` (the artifact or reference at a position, for go to
  definition; a range query on the file's rows), `unresolved(file)` (for the checks); each an entity find, so a screen
  can also list the rows directly. `org.moqui.devaide.ArtifactServices`, the agents' `artifact` tool and `moqui refs`
  (§13.6) wrap it.

### 7.2 Search

`dev/Artifacts/Search` (a find with kind and component chips, results with summary and file), the shell palette's
Artifacts group, and Go to artifact in the Workspace. A result opens in its view, in Text at its line, or in the browser.

**Customizations** (`dev/Artifacts/Customizations`, XML with a `tui` form, and Home's summary): every artifact of the
site components that extends or overrides an upstream one, by kind and file, with its anchors' state ("Site
extensions: 14, 0 broken"), Open and Browse; the upgrade checklist after a pull (§4.7). Later, a DbForm row here offers
"Convert to site extension", which writes the equivalent `screen-extend` and removes the row through an approval
(built Nov 25, 2026, see §18).

### 7.3 The browser

```
                         ┌ used by ─────────────┐                      ┌ uses ────────────────┐
┌ used by ──────────┐    │ Screens          4   │                      │ Entities          6  │    ┌ uses ─────────┐
│ Screens       1   │────│ ◂ OrderList          │    ┌─────────────┐   │   OrderHeader      ▸ │────│ Entities    3 │
│ ◂ FindOrder       │    │ ◂ OrderDetail        │────│ service     │───│   OrderItem        ▸ │    │ Services    1 │
│ Transitions   2   │    │ Services         3   │    │ place#Order │   │ Services          4  │    └───────────────┘
└───────────────────┘    │ ◂ …                  │    │ mantle.order│   │   …                ▸ │
                         │ SECA rules       1   │    │ :412        │   │ SECA rules on it  2  │
                         └──────────────────────┘    └─────────────┘   └──────────────────────┘
```

The center is `place#Order`; its users are in the card to its left and its uses in the card to its right, one connector
each. `OrderList` was expanded, so its own users are a card further left, connected to its row; `OrderHeader` was
expanded to the right the same way.

- **The center**: the current artifact's card (kind, name, component, file and line, its summary) with Open, Open in
  Text, Try or Preview or Data, Copy name.
- **The sides**: one card left with everything that uses it, one card right with everything it uses, each a section
  per kind (Screens, Transitions, Services, Entities, SECA rules, EECA rules, Jobs, Data documents, REST, Scripts …).
  A row has the kind's icon, the short name (the full one in its tooltip), how it refers, its observed count, and on its
  outer side the expand button. Eight rows a section, then "+ n more" opens the section.
- **Generations**: expanding a row adds a card in the next column out, holding that row's own users (on the left) or
  uses (on the right), connected to the row. Expanding several rows of a card puts several cards in the next column,
  in the rows' order. Collapsing removes the card and what grew from it. An artifact already on the path from the
  center is marked as a cycle and not expanded again; the same artifact elsewhere lights up on hover.
- **Connectors**: one per card, from the row it came from to the card's near edge, a curve in one SVG layer beneath the
  cards; dashed when the link was only observed.
- **Layout**: a column's x by its generation; in a column the cards in their source rows' order, each at its source
  row's height and pushed down past the card above it, in one sweep; measured after render (ResizeObserver) and placed
  again. Vertical orientation swaps the axes (users above, uses below). A pure function with node tests.
- **Pan and zoom**: one CSS transform on the layer: drag the background, wheel or trackpad to pan, Ctrl+wheel or a pinch
  to zoom at the pointer, keys for both, Fit and Center.
- **Filters**: kinds, components, framework artifacts (hidden by default when the center is not the framework's),
  observed and static links.
- Any row becomes the center on a click (Back and Forward keep the trail). The same expansions are a List view for
  keyboards and screen readers, and `dev/Artifacts/Refs` gives them as an XML screen with a terminal form. The List
  view and `dev/Artifacts/Refs` ship with the index (P3); the canvas follows in P9.
- **In the terminal** the Browser is Miller columns, its twin `dev/Artifacts/BrowseTui` with the `artifact-browser`
  component (docs/ui/TUI.md, Components): Used by, the center and Uses across, stacked one at a time below 100
  columns. Enter on a row re-centers instead of expanding it, Backspace and `]` walk the trail, and a row already on
  the trail is marked `↺` in place of the cycle mark. `k` cycles the kinds, `h` hides the framework's artifacts, `x`
  the observed-only references, and the center's links have keys (`t` Text, `y` Try, `d` Data, `p` Preview, `r` Refs,
  `D` Doc). Its `browse` transition (`get#ArtifactBrowse`) groups and filters the references on the server, the Rust
  port of the canvas's sections (`dev-aide/src/browser.rs`).

### 7.4 Reading an allowed project's index on any instance

Remote tools need to read the artifact index of an allowed project on a server that is not a dev instance. Only the
reads do: rebuilding the index and every tool that writes or runs code stay on dev instances, as §15 has them.

- **Permission.** `AIDE_READ`, framework seed (`fw/data/DevToolsSecurityData.xml`, so it is on every instance), held
  by `ADMIN` and the `AIDE_READERS` group. The reads (`find#Artifacts` and every `get#Artifact*` of
  `org.moqui.dev.DevToolsServices`) and their REST resource are the artifact group `AIDE_READ_API` (view for
  `AIDE_READERS`, and for the dev-aide's groups by the dev-aide's seed); the dev-aide's `DEV_AIDE_APP` names only the
  others (the rebuild, the XML operations, the outline, the schema digest, restart).
- **Allowlist.** `moqui.devtools.DevArtifactProject` (`projectId`, `directory`, `projectLayout`, `allowed`,
  `description`), rows an admin keeps. A read names one by `projectId`; an id that is not there and a row whose
  `allowed` is not `Y` get the same error. The project is booted and read into memory as a `project` directory is
  (§13.6), on any instance.
- **Who reads what.** Off a dev instance, or for a user with `AIDE_READ` and no dev-aide tier, a read takes only
  `projectId`: no path of a request is read, and the server's own index (kept only on dev instances) is not answered.
  On a dev instance a dev-aide reader keeps `project` (a directory) and the server's own index as before, and may also
  name a `projectId`. Both `projectId` and `project` at once is an error.
- **No fallback.** A read that names a project answers only from that project's own index, also when its directory
  is the server's own runtime: a miss is a miss.
- **REST.** `/rest/s1/moqui/aide/projects/{projectId}/` `artifacts` (find), `artifact` (`artifactId`), `refs`, `at`,
  `extensions` and `bindings`, GET with the services' parameters, for an API key or any login.
- **Stamp.** Every read answers `indexStamp`: `hash` (of each file's location and content hash, sorted, so the same
  files give the same hash on any server; a file that does not parse counts too), `builtAt` (when a file was last read
  into the index, epoch ms; a removal does not move it) and `files`, so a caller can say what it read against. It is
  taken before the read, so a change during the read leaves it older than the answer.

### 7.5 Docs

Each artifact's Markdown doc, with Mermaid diagrams of what uses it and what it uses, an E-R diagram per entity package,
and Export docs into a repository, is Autodoc: [Autodoc](Autodoc.md), guide [docs/dev/Autodoc.md](../../docs/dev/Autodoc.md).
Mermaid is used there for diagrams in Markdown that a repository shows as well; D9's "no Mermaid" is about the
browser's canvas and still holds.

---

## 8. The entity modeler

### 8.1 The entity view

The view of an entity file's tab, one entity at a time, chosen from the file's outline or by the cursor:

- **Header**: name, package, group, origin (the defining component with a lock when it is upstream, and a chip per
  component whose `extend-entity` adds to it, the site's first), and its other attributes (cache, audit, use and the
  rest) from the digest in a panel. For an upstream entity the view is the merged definition and every edit lands in
  the site component's `extend-entity` (D17), which the strip names ("extending in my-site"); with the upstream toggle
  on, the edit goes to the file that defines the thing edited.
- **Fields**: a flat list of about 3 to 50 rows: name, type (the field types of the database conf, each database's SQL
  type in its tooltip), primary key, not null, default, encrypt, audit log, localization, create only, description,
  origin; edited in place; add after the selected row, drag to reorder, remove (with its uses from the index, "used in
  3 screens and 2 services"). A field another component adds through `extend-entity` names that component and its
  edits go to that file. **Add** asks for a kind before a type: Text, Number, Date or Date-time, Yes/No, Picklist (a
  new or an existing `EnumerationType`), Reference to entity (a `one` relationship, the related entity from the
  index), Status (a `StatusType` with its items and flow), or Other (the raw field types). Picklist and Status are
  composite operations in one undo step: the `...EnumId` or `statusId` field, its relationship, and the
  `EnumerationType` and `Enumeration` (or `StatusType`, `StatusItem` and `StatusFlowTransition`) rows in the site
  component's seed data file (§12), loaded on save. A new field ends with "Show it on a form", which opens in the
  builder (§11.2) the screens the index finds using the entity, with the hint that a form listing its fields needs the
  field added while an `auto-fields-entity` form shows it already. A label asked for in another language goes to the
  component's L10n messages.
- **Relationships**, outgoing and editable: type (`one`, `many`, `one-nofk`), the related entity (a search drop-down over
  the index), title, key maps (from the related entity's primary key unless given), fk name.
- **Incoming**, one read-only list: the entities whose relationships point here (from the index), with their
  relationship, type and key fields, each linked to that entity's view, and Browse for the rest.
- Indexes; master definitions; seed data; the EECA rules on the entity (edited in §10's view); Where used (a count with
  Browse); Data (the row count and first rows, a link to Tools' Data Grid).
- **The table**: its columns against the fields (missing columns, columns no field names, type differences), from the
  database's metadata.

### 8.2 Saving and the database

- Save writes the file (D3), relinks the model (F5; "restart to apply" with the button until it lands, §6.5) and runs
  the table check of the entity: a missing table is created and missing columns are added. On a dev instance the
  dev-aide runs it for the changed entities whatever the group's `runtime-add-missing`, and the report lists the DDL.
  This additive DDL is all the `DEV_AIDE_EXTEND` tier ever runs.
- What the check does not change is said: a removed field leaves its column, a type change leaves the column's type,
  a renamed field adds a column. Moqui keeps no migrations (`change-set` is tabled in `mr-entity-definition.xsd`), so
  for `DEV_AIDE` users the view offers what a developer would do by hand on a dev database, each with its SQL shown
  first and a confirm that has the table's name typed back: drop the column, change its type, rename the column keeping
  its data, drop and create the table losing its rows. A rename defaults to "add the new column and keep the old"; the
  destructive form is the second choice. They run through the SQL runner's path (`entity/info.rs` `run_sql`) and
  are audited. The extend tier sees none of them.

### 8.3 The view-entity editor

- **Members**: a member entity is picked with a search drop-down. Once there are members, the drop-down first offers
  the relationships of the member it joins from, as `member-relationship` by relationship name with its key maps
  implied, and then any entity. Join type (optional or not) and sub-select per member.
- **Aliases**: `alias-all` per member with its excludes; aliases with functions, `case` and complex aliases, the fields
  picked from the members.
- `entity-condition` with its `econdition`s and `date-filter`, and `order-by`, with field pickers.
- A diagram of the members as boxes and their joins as lines, on the browser's pan-and-zoom layer.
- Run: the SQL the view makes and its first 20 rows, read only.

---

## 9. The service writer

### 9.1 The service view

The view of a service file's tab, its services in the outline, one at a time:

- **Header**: verb and noun, type (inline, entity-auto, script, rust, the remote types, interface), location and method,
  authenticate, allow remote, transaction and timeout, semaphore, validate, description, implements and includes.
- **Parameters**: in and out, nested for Map and List types, each with name, type, required, default, allow-html, its
  validations and description; `auto-parameters` from an entity shown expanded, each implied parameter marked.
- **Implementation**: inline actions in the logic composer or as text; a script service's file opened as a second
  buffer in the view and saved with it; entity-auto shows its entity and verb; rust shows its location and opens the
  `.rs` file when it is under a root.
- The SECA rules on the service (edited in §10's view), and Add.
- Where used (the index) and coverage (the last `moqui test --coverage` report's call count, when there is one).

### 9.2 The logic composer

- **Blocks.** Each XML Actions element is one block, so the outline is the XML: containers (`if` with its `else-if` and
  `else`, `iterate`, `while`, an `entity-find` with its conditions) hold blocks, and the order is top to bottom as the
  actions run. An outline of synchronous steps, not a flow chart.
- **Sentences.** A block reads as a sentence with its main attributes as chips (a table per element in the client over
  the digest's attributes): "Find one Example where exampleId = exampleId → example", "Call
  mantle.order.OrderServices.place#Order with context → result", "If !example … else …", "For each item in
  orderItemList", "Set total = subtotal + tax", "Return error: Order not found". A chip opens a small editor (an
  expression in a one-line CodeMirror with completion, an entity or service in the search drop-down); Properties has
  every attribute with its documentation.
- **The palette** (`/`, or + between blocks) is grouped as the XSD groups the operations: Control (`iterate`, `message`,
  `return`, `break`, `continue`, `check-errors`), Environment (`set`, `filter-map-list`, `order-map-list`), Calls
  (`service-call`, `script`, `service-group`), Entity find (`entity-find`, `entity-find-one`, `entity-find-count`,
  `entity-find-related`, `entity-find-related-one`), Entity values (`entity-make-value`, `entity-create`,
  `entity-update`, `entity-delete`, `entity-set`, `entity-delete-by-condition`, `entity-delete-related`), Entity other
  (`entity-data`, `entity-sequenced-id-primary`, `entity-sequenced-id-secondary`), Conditions (`if`, `while`, `assert`)
  and `log`; with snippets ("find one by its key", "create from the parameters", "loop over a find").
- **Names**: those known before each block (in-parameters, and what blocks set: `set`'s field, `value-field`, `list`,
  `out-map`, the `iterate` entry) complete expressions and mark an unknown name.
- A `service-call` block lists the called service's in-parameters, the required ones marked, and adds them on a click.
  A `script` block shows its JavaScript, edited in a popup editor.
- **Generated JavaScript**: a read-only view of the script the framework runs for the actions
  (`fw/template/XmlActions.js`), with the element comments that `MOQUI_ACTIONS_DEBUG` writes.
- The composer edits XML Actions wherever they are: screen `actions`, `always-actions` and `pre-actions`, transition
  actions, ECA rule actions.
- **The engine** (D10): a Vue tree. Each block is a component drawn from the outline (§5.2) and the xml-actions
  digest; containers nest; SortableJS nested groups move blocks within and across containers with drop lines; the
  palette is a `q-menu` on `/` or the + between blocks; arrow keys move the selection and Alt+arrows the block; undo is
  the buffer's. Every change is an operation of §5.2 and the tree is read again from the outline after it, so the tree
  never holds state the text does not. The measures the engine must meet: 300 blocks drawn in under 100 ms, nested drag
  across three levels, a chip edit that round-trips through the vectors; if the Vue tree fails one, Tiptap (vendored)
  is a time-boxed spike against the same measures, and only then the engine.

### 9.3 Finding services

`dev/Services` (by path and component, with type, parameter count, SECA count and coverage), search over names,
descriptions and parameters (the index), the browser, and Go to artifact.

### 9.4 Try in sim

- The Try panel: a form of the in-parameters (values kept per service in the browser), Run in sim (the default) and Run
  for real (with a confirm), as the current user.
- In sim it runs on a thread of its own logged in as the user, as the approval preview does (`enter_sim`, the sim fence
  that refuses outside effects, `sim_changes`). At the extend tier and above it runs within the Try's own service
  frame (`run_in_sim_within`), so it has what `DEV_AIDE_APP` passes on (`inheritAuthz`), as a Run for real has; the
  view tier, which has no real run, has only the user's own grants. It runs for at most 30 s, and answers the out-parameters, messages and errors,
  the rows written (entity, create or update or delete, key, fields before and after), the call's log lines and its
  time. Sim needs embedded Postgres (`EntityFacade::sim_available`); without it Try offers Run for real only.
- **Save as spec** writes a feature into `test/<Service>.spec.js` of the service's component (made when missing):
  `call(name, parameters)`, a `then` comparing the out-parameters, and a `checkData` of the rows the sim wrote, for the
  developer to trim. Run spec runs `moqui test <component> --spec <Name>` and shows the result in the bottom panel.
- **Snippet**: a scratch inline service (XML Actions or JavaScript) run the same way, kept in the browser and saved only
  when asked (question 1).

### 9.5 Assist in the writer

The agent sees the service and the selection (§13.4); an answer's code blocks get Insert at cursor, Replace selection
and Propose as change (§13.3); the prompts include "Explain this service", "Write a spec from my last Try" and "Add
parameter validation".

---

## 10. ECA rules

- `dev/Eca` lists the active rules of each kind as the framework holds them, after an `id` replaced an earlier rule and
  the priorities sorted them (`core/service/eca_rules.rs`, `entity/load_feed/eca.rs`): SECA by service and
  `when`, EECA by entity and event, EmECA, and gitECA by event and repository and ref pattern; each with its file and
  line, priority, id, and its condition and actions in short. A rule replaced by a later one of its id shows under it,
  marked replaced. Filters: kind, component, service or entity pattern, event.
- **The ECA view** of an ECA file's tab: its rules as a list; a rule's form (its kind's attributes from the digest, the
  condition in an expression editor, the actions in the logic composer); Add (in this file when it is the site's, else
  in a new `service/<Name>.secas.xml` (or `.eecas.xml` under `entity/`) of the site component, D17, or another the
  user picks), Remove, Move.
- Save rebuilds that kind's rule set (§6). The service and entity views list their rules and link here.
- Later: a SECA's condition evaluated against the context of its service's last Try, an EECA's against a record, a
  gitECA rule against a push from the push log (`GitUpdate`). Built: the first two Oct 28, 2026, the push, fixtures
  and Save as spec on a rule Nov 25, 2026 (see §18).

---

## 11. The screen builder

### 11.1 The screen tree

- `dev/Screens` shows the screens as the screen facade mounts them: each root under `apps` (and webroot's others), and
  their subscreens by the three ways Moqui mounts one: a file in the directory of the parent's name, a
  `subscreens-item` in the parent, and a `screen-facade` mount in a component's `MoquiConf.xml` (as IronStone mounts its
  apps). A node shows its menu title, path, file, how and where it is mounted (with file and line), whether it is the
  default subscreen, render modes, `.qvue`, its terminal form's state (the TUI worklist of `moqui lint --screens`) and
  its authentication.
- **Actions**: Open in the screen view; New subscreen (from an archetype template, §11.2, as a file in the directory, or
  an item for a screen kept elsewhere; under an upstream parent the item goes in the site component's `screen-extend`
  of that parent, its `subscreens` merge, D17); Move (a directory mount moves the file and its directory; an item or a conf
  mount is edited; the references to the old path the index finds are offered for update); Remove (with its references
  first); Set default; Reorder the menu (`menu-index`).

### 11.2 The design canvas

- **The frame.** The screen renders in a same-origin frame of the Workspace, with its parameters set in a bar (required
  ones asked for, recent values offered, the page's own when opened by Customize this screen), at a width (390, 768,
  1280, full) and light or dark. Preview mode is the live screen; Design mode lays the overlay on it. The frame renders
  the tab's buffer, not the file: F14's overlay puts the unsaved text (or a proposed change set's) at the screen's
  location for that request, so Design shows every change before Save (§5.7).
- **Stamps.** A render that carries `X-Moqui-Aide: source`, from a `DEV_AIDE_EXTEND` or `DEV_AIDE` user on a dev
  instance, answers `frame-ancestors 'self'` in place of `'none'`, and `ScreenQvt.js` writes
  `data-m-src="<file>:<line>:<col>"` on each widget's root element, the file being the one that wrote the element: the
  base screen, a `screen-extend` (merged elements keep their own file), or `dbform:<formId>` for a field a DbForm adds.
  The positions come from the parse: on a dev instance the definition keeps each widget element's file, line and column
  in an attribute before its fragment is serialized, since `XmlFragment` keeps only re-serialized text (F10).
- **Extension mode** (D17). An upstream screen opens in it: the canvas is the merged render; elements the site's
  extensions wrote carry a badge, DbForm fields "from DbForm · group X", upstream elements a lock; the tab's buffer is
  the site's `screen-extend` file for the screen (`my-site/screen-extend/<path after ://>`, made on the first edit),
  so D3 holds. The selection's actions are the extension operations: Add field to this form and Add column (a form
  merge with the field's place in the layout, F16), Insert before or after (a `widgets-extend` at the nearest named
  sibling, or `prepend` and `append` inside a named container), Replace section, Override transition, Actions before or
  after. An **Extension points** list in the right panel names the base screen's anchors (named containers, forms,
  sections, transitions); an unnamed element says "cannot be anchored; nearest anchor is X" and offers the insert
  there, and, to a user who may edit upstream, "Add an anchor here", which names the element in the base screen's own
  file: anchors and extension points are added to the base screen by an edit of it, never generated (question 14), and
  the extension then follows. With the upstream toggle on, or on a site's own screen, Design edits the screen's file as
  below.
- **The overlay**: a hover outlines the element under the pointer and names it (`form-single ExampleFacts`, `field
  statusId`) with its origin; a click selects it (Properties); a double click edits its text or title in place. The
  selection has Edit, Remove, Insert before, Insert after and Insert inside (a container), a drag handle to move it
  (drop lines between siblings and in containers), Select parent (Esc) and Open in Text. A change is an operation on
  the buffer, the frame re-renders from the buffer in place keeping its scroll and the selection by source position,
  and Save writes it.
- **Insert by intent.** The menu is shaped by what is selected, and each intent writes the XSD elements (and in
  extension mode the extension that carries them): on a form-list, *Add column* (a field of the entity, a field over a
  relationship, a computed one; a `form-list-column` placed after the selected column) and *Add filter* (a field merged
  into the find form when the list's find uses `search-form-inputs`, else it says why not); on a form-single, *Add
  field* (an entity field, its title asked for, placed after the selection in the `field-layout`); on a detail
  screen, *Add section* (a related list over an incoming relationship from the index, a box, a tab) and *Add button*
  (a transition that calls a service picked from the index, or one the agent composes in the site component, and its
  link); on a list row, *Add row action*. Under them, **Insert, XML screens** offers the widgets the XSD takes at that
  place (`AllWidgets` in containers, the field widgets in a field, the standalone fields), with snippets: a form-single
  of an entity's or a service's fields, a form-list of an entity with its find, a container-box with header and body, a
  container-row of two columns, a link to a screen or a transition (pickers), a section with a condition, a
  dynamic-dialog, a button-menu, a status-bar, a number-card, a chart. A new screen starts from one of the style
  guide's archetypes (`boss/plan/style-guide.md` §3: Landing, List, Detail, 360, Task, Board, Calendar, Split, Settings,
  Wizard, Dialog, Report, Editor, Panel, Tree list), as the gallery shows them
  (`runtime/components/dev/example/screen/Gallery/`).
- **Forms**: a field's place on screen comes from the form's `field-layout` when it has one, so moving a field moves
  its `field-ref` (or a list's `form-list-column`), and adding a field to such a form adds its `field-ref` too; without
  a layout it is the order of the `field` elements. A form merge from a `screen-extend` does the same through F16's
  `after`.

### 11.3 Outline and properties

The Outline is the screen's widget tree as blocks, on the composer's engine (§9.2): drag to move, `/` to insert, Delete,
duplicate, keyboard moves; selecting a block selects the element on the canvas and in Text. Properties shows the
selected element's attributes from the digest with typed inputs (an enumeration a drop-down, a boolean a toggle, an
entity, service, field, transition or screen path a picker from the index) and their documentation, each checked as it
changes.

### 11.4 `.qvue` screens

The first version opens a `.qvue` screen in Text with the preview frame; the design mode below is P9. A `.qvue` screen
is the coder's form, and D17's site extensions are XML.

- A `.qvue` screen is two files: its XML (parameters, transitions, actions, `render-modes`, and the `render-mode text`
  naming the `.qvue`) and the `.qvue` (template, script, style). The screen view opens both, saved together.
- The template's elements and their offsets come from the vendored Vue compiler's parser
  (`webroot/libs/vue/compiler-dom.cjs.js`, which loads in a page too); for a stamped render the server parses the
  template with it and sends a copy with a `data-m-src` offset on each element (F10). Operations are text edits in the
  template block.
- **Insert, Vue**: Quasar components (`q-card`, `q-btn`, `q-input`, `q-select`, `q-table`, `q-tabs` …), the `m-*` widgets
  (`m-form`, `m-text-line`, `m-drop-down`, `m-date-time`, `m-display`, `m-chart`, `m-markdown`, `m-code-editor` …) and
  layout (`row`, `col`, gutters), each with snippets.
- The terminal form (`.tui.json` or a `tui` text) shows beside it, with the worklist's note when it is missing.

### 11.5 Text

Text (CodeMirror on the same buffer) sits beside Design or in its place; a selection follows between them.

### 11.6 Assist in the builder

One write path (D11): the agent's screens arrive as `propose_edit` change sets, previewed on this canvas from the
proposed text (F14) and opened here by "Open in the builder"; `write_ui` with `screen-xml` (§13.5) is the preview of
such a proposal on the drawer's canvas, and the agent's `screen` session sees a screen it is building as text (§13.2).

---

## 12. Data files and new components

- **Data files** open as XML whose element names complete to entities, attributes to the entity's fields, and status
  and enumeration values to rows. Actions: Load this file (the data loader, in process, with the file's own type),
  Load the changed records (only the records whose text changed since the last commit), Check against the database
  (which records differ, as `checkData` reports), Export records to this file (a find over an entity, as Tools' Data
  Export writes). The three-way compare of [Data](../proposals/Data.md) is the later version of Load changed (the Dev
  AIDE's part built Nov 25, 2026, see §18, with the template kinds and the optional remote below).
- **Seed data as rows**: a data file's records also show as a table per entity (the entity's fields as columns, from
  the model), where a row is added or edited in place and written back as its element; the Picklist and Status kinds of
  §8.1 write their rows this way, into `data/<Site>SeedData.xml` of the site component (`type="seed"`).
- **New components**: from `./moq component-create` when the runtime has `moq`, else from the dev-aide's templates:
  **Site** first (D17: a `component.xml` depending on the apps it extends, an `entity/<Site>Entities.xml` ready for
  `extend-entity`, `screen-extend/`, a seed data file, a `service/` directory with a `.secas.xml` ready, and a `test/`
  spec; it becomes the `site-component` when none is set), App (a root under `apps`, its menu, its artifact group and
  seed access, an entity file, a list and a detail screen from the archetypes), REST API, data only, native
  (`Cargo.toml` and `src/` with `submit_component!`, built by `./moq build`), theme, skill pack (skills and prompts for
  agents, no code), and dev tool (in `runtime/components/dev`, loaded only on dev instances: mock services, test data
  screens). Each starts a git repository with an optional remote. The new component loads after a restart, which the
  banner's button does (§6.5).

---

## 13. Assist and agents

### 13.1 The dev agent

- An `AgentDefinition` `dev` ("Dev Assist") seeded by the dev-aide: its addendum `component://dev-aide/prompt/dev.md`
  (`instructionsLocation`), no role group of its own (the user's permissions bound it, as built in P4), a tool policy
  with the dev tools and writes by approval only, `canvasDialects` `openui,screen-xml,qvue-screen`, `startPath` `/apps/dev`. The
  drawer starts with it on dev-aide pages; elsewhere the agent picker offers it to `DEV_AIDE` users.
- **Skills** in `DA/skill/`, in sections, with the front matter the skill index reads (`unlocks`, `surfaces`,
  `sections`, `screens`). Reference skills: `moqui-dev` (components, artifact kinds, conventions, how a save reloads; it
  unlocks `propose_edit`, as `openui-lang` unlocks `write_ui`), `site-customizing` (D17: "an edit to an upstream
  component is a fork; use extend-entity, screen-extend, seed data or DbForm", with each mechanism's limits word for
  word: what a form merge can place, what `widgets-extend` can anchor to, that a missing anchor is added to the base
  screen and never generated, what DbForm can and cannot change, when a restart is needed), `entity-xml`, `service-xml`, `xml-actions`, `screen-xml` (with the archetypes), `qvue-screens`,
  `eca-rules`, `data-files`, `moqui-specs` and `component-types`. Every rule a check quotes (§5.6, the upstream-edit
  and extension-anchor rules included) is in its section word for word, which a test checks, as for `openui-lang`.
- **Recipes**: procedure skills whose `screens` match app pages and dev-aide views, so the drawer offers them as
  prompts (§13.4) and the agent follows them step by step, extension first: "add a field and show it on its screens",
  "add a list column", "add a filter", "add a related section", "add a button that runs a service", "make a list and
  a detail for an entity", "add a picklist", "add a status flow", "write a spec from my last Try". Each names its
  steps (the extension, the seed data, the label, the spec), what to preview and what to ask the user. They are the
  business user's main interface and the evaluation tasks of §19 ("Add a due date to orders and show it after the ship
  date", against mr-marble's order screens and into my-site, is one).

### 13.2 Tools

| Tool | Class | What |
| --- | --- | --- |
| `artifact` | READ | `find`, `describe`, `refs` and `at` over the index (§7.1); `describe` gives the definition with its file and line |
| `source` | READ | A file's lines (a range, or an artifact's element), its outline and git status; the user's unsaved buffer when the page sent it |
| `check` | READ | §5.6's checks on a file or on proposed text, problems naming rule and skill section; with no file, the last reloads' problems |
| `propose_edit` | WRITE | A change set: edits by artifact (operations of §5.2 on an element an id or path names), by text (an exact old text and its new text, as coding agents edit), or new files; a `target` of `extend` (the default: the site component's extension) or `in-place`; each checked first, an in-place edit of an upstream component a problem while the lock is on (§5.6); an approval (§13.3). The one write path for every agent edit (D11) |
| `try_service` | READ in sim, WRITE for real | §9.4's run; a real run is an approval, as any service call |
| `vcs` | READ, WRITE, EXTERNAL | status, diff and log; commit with its message and files (the card shows them); push (the card names the remote and the commits) |
| `hosting` (§21.8, P13) | READ, EXTERNAL | On a connected group server: merge requests, review threads, commit statuses, a pipeline job's log and failed tests, an issue's text; open a merge request, comment and reply (the card shows the text and where it goes). Never approve or merge |
| `screen` | READ | The existing screen session: the agent sees a screen it is building as text, on the tui model, as it sees any screen |
| `write_ui` | READ | The existing tool, with the dev dialects (§13.5) |

- Classified as LLM-A2A-Assist 4.3 classifies tools; registered by the dev-aide crate with `submit_tool!` and the
  capability `dev.aide`, which a run has only on a dev instance with the dev-aide loaded for a user with
  `DEV_AIDE_VIEW` or above; each tool checks both again when called, and the writes check the user's tier (§3.4): an
  agent of a `DEV_AIDE_EXTEND` user proposes extensions and additive DDL only, and its `vcs` push is Publish to the
  site's remote. `artifact`, `source` and `check` are pinned in the dev agent's policy;
  `try_service` and `vcs` are add-on tools of the lazy catalog, so the conversation's tool list stays the same.

### 13.3 Change sets

- `propose_edit` makes an `AgentApproval` of a new target kind, `file`: the files, each with its base hash and patch,
  bound by the approval's hash (LLM-A2A-Assist 4.8). The card reads the change as artifacts, from the index and the
  patch: "Assist proposes 2 changes in my-site: Entity `Example`: + field `dueDate` (Date). Screen `ExampleDetail`: +
  field `Due` after `Ends`", each row with the few values a business user changes (a title, a place) editable as a
  service call's arguments are, then the files with their counts (+3 −0), and **Preview**, **Accept all**, **Review**
  and **Reject** with feedback. Preview renders the affected screen from the proposed text through F14's overlay on
  the drawer's canvas (the `screen-xml` dialect, §13.5), with the page's parameters; when a change set spans an entity
  and a screen the preview shows the layout and says the data appears after Accept.
- **Accept all** writes the files as proposed when each file's disk hash is still its base and no editor has unsaved
  edits in it; otherwise only Review is offered. The drawer asks the Workspace in its page before it posts the decision, and
  the server checks the hashes on the disk as it writes.
- **Review** is the hand-off, as Edit in screen hands a write to the user's own Save (`approval::handoff`): the
  Workspace opens the change set with each file in an inline merge view, Accept and Reject on each hunk and the text
  editable; Save accepted writes through the normal Save, and that save resolves the approval as executed with what the
  user did ("accepted 3 of 4 hunks; edited OrderServices.xml lines 120 to 131"), which the run reads. Leaving the review
  or rejecting ends it as a hand-off or a rejection ends.
- A file changed since the proposal gets the proposal merged three ways onto its buffer (the base, the user's, the
  agent's); a hunk that does not merge shows as a conflict in the review.

### 13.4 Page state and prompts

- The dev-aide pages add an `editor` part to the drawer's page state: root, path, language, view, unsaved, the element
  at the cursor (`<service verb="place" noun="Order">` at line 120), the selection (at most 2,000 characters), the
  problem count and the artifact id. The tail gives it one line, within its 1,200 characters (LLM-A2A-Assist 7.1).
- Suggested prompts: the recipes of §13.1 by the screens they match (on an app page "Add a field to this form", "Add a
  column to this list", "Add a button here"; in the entity view "Add a picklist"; in the service view "Write a spec
  from my last Try"), and `assist-prompt` rows for the rest: "Explain this artifact", "Where is this used?", "What
  does my site customize here?", "Fix the problems in this file".
- On dev-aide pages the code blocks of an answer get Copy, Insert at cursor, Replace selection and Propose as change,
  through a client registry the drawer gains (`moqui.assist.codeActions.register`).

### 13.5 The dev dialects

Both are `devOnly` in the dialect registry and offered on dev instances only (LLM-A2A-Assist D5 and 4.10). A program
is previewed in place through F14's request-scoped overlay: the proposed text stands at its real location (a new
screen's path under its mount, an existing screen's file, or a `screen-extend` over its base) for that render only, so
relative paths, subscreens and extensions resolve as they will after the save. Nothing is written for a preview.

- **`screen-xml`** (D11): the program is an XML screen file, or a `screen-extend`, as a `propose_edit` change set
  proposes it; the canvas is that proposal's Preview (§13.3). The server checks it (digest and references), as
  `write_ui` checks OpenUI, and renders it through the real macros as the user ∩ the agent into a merged qvt fragment
  for the canvas: the whole render under the read fence, with a time limit and the AT_LLM tarpit's counts against a
  preview that loops (question 9) (its actions and expressions; a write held and shown as "would post updateOrder"), `render-mode text` of client code and any script as placeholders, links shown
  and not followed. The fragment so holds only what the macros write, as any screen render does. Canvas actions are
  the card's: Accept all (a new screen file at its path and mount, or the change set of the existing file), Review, and
  Open in the builder (the proposal becomes the builder's buffer, unsaved).
- **`qvue-screen`** (P9; as built, §18): the program is an XML screen block and the SFC blocks of `vue-sfc` (`<template>`,
  `<script>`, `<style>`). The SFC previews in the existing sandbox frame (docs/ai/Assist.md "Vue SFC canvases"), its
  `$bridge` reads answered by the program's own read-only transitions under the read fence and its submits held as
  approvals. Accept writes the `.xml` (with `render-modes="qvue"` and the `render-mode text` naming the `.qvue`) and
  the `.qvue`.
  In a saved `.qvue` screen `$bridge` is a small framework mixin over `moqui.request` and the screen's own transitions
  (`mScreen.path`), so the component's code is the same in the canvas and in the screen (F12).

### 13.6 Agents outside the app

- **Files**: the watcher (§6.3) makes their edits live; `git` and the Workspace's Changes show what they changed. The
  framework ships a skill for coding agents (`fw/skill/moqui-coding-agent.md`, and the same text as a section an
  AGENTS.md can point at): how a save reloads and when a restart is needed, how to run `moqui check` and `moqui refs`,
  extension first (D17) and where a site's extensions go, how to run a spec. For these developers the differentiating
  pieces are, in order, the watcher, `moqui check`, `moqui refs`, the reload reports and MCP; LSP is later (built in
  P9, below).
- **MCP**: on a dev instance with the dev-aide loaded, the `mcp` agent's policy (seeded, dev only) takes `artifact`,
  `source` and `check` (READ, as the user, under the read fence) and `try_service` in sim; `propose_edit` only when an
  admin adds it, since an MCP client usually has the files.
- **Command line**: `moqui refs <id or name> [--in|--out] [--kind k]` and `moqui check [paths] [--extensions]
  [--json]` (§5.6's checks, as `path:line:col: error: message [rule, skill#section]`, the skill section also given as
  its file path and heading so an agent reads the rule with `cat`; `--json` one object per problem; exit 1 on an error
  and 0 otherwise, stable, so it runs as a git pre-commit or coding-agent hook; with no paths the files git shows as
  changed; `--extensions` the anchors of every site extension), on a model-only boot as `moqui types` boots;
  `--server URL` asks a running dev instance, with a login key kept as `moqui tui --server` keeps one.
- **LSP** (later, in packages with `devtools`): `moqui lsp` over stdio for editors and coding agents: diagnostics,
  completion, hover, definition, references, document and workspace symbols, from the same index and checks; a local
  boot or `--server`. Built Oct 28, 2026 (P9, §18: `crates/moqui-host/src/lsp.rs`), with no rename or code actions
  yet; rename and quick fixes (built Nov 25, 2026, see §18).
- **The terminal**: the dev-aide's XML screens have terminal forms, so `moqui tui --agent` and `agent-apps` reach search,
  references, ECA rules, problems and repositories.

---

## 14. Tasks

The first version keeps only the current task (the `DEV_AIDE_CURRENT_TASK.<root>` preference, set by hand or from a
task key typed in the commit form) and its trailer in Publish and Commit; the sources, the panel and the apps below are
the git-depth phase (P8), since a developer's tasks live in the team's tools already.

- **A task source** answers the user's tasks: `mantle` (this instance's `WorkEffort` tasks assigned to the user, when
  Mantle is loaded) or `moqui-rest` (another Moqui instance, such as the team's Projects server, over its REST API with
  a user name and an access token kept encrypted). The user picks one in Settings.
- **The panel** (the rail's Tasks, and `dev/Tasks`): my open tasks, those of the projects linked to the current
  repository first (`WorkEffortGitRepository`, when the source knows the repository), each with key, title, status and
  project. Actions: Open (in the configured app), Copy key, Use in commit (a `Task: PROJ-12` trailer, or `Fixes
  PROJ-12`, which Mantle's gitECA rules read when the commit reaches a repository a Projects server hosts or mirrors:
  docs/interfaces/Git-Hosting.md "Projects and tasks"), Branch (a local branch `PROJ-12-<words>`), Set current (sticky per
  repository: the commit message gets its trailer), and Quick create (title and project).
- **App paths** are conf (§16): a task app names its project, task and new task paths, with `{projectId}` and `{taskId}`,
  and a base URL when it is another instance. mr-marble's Project and Task screens are named the same way.

  | App | Project | Task |
  | --- | --- | --- |
  | IronStone Projects | `/qapps/Projects/Projects/ProjectDetail?workEffortId={projectId}` | `/qapps/Projects/WorkItems/WorkItemDetail?workEffortId={taskId}` |
  | MarbleERP | `/qapps/marble/Project/ProjectSummary?workEffortId={projectId}` | `/qapps/marble/Task/TaskSummary?workEffortId={taskId}` |

- With a group server connected (§21.6), its `moqui-rest` source is made by the connection, lists the issues of the
  current repository as well as the user's, and writes `Fixes #12` for a repository whose issues have numbers.
- Nothing more: planning, boards and time are the project app's.

---

## 15. Security

- **What it is.** A dev-aide user writes code that the server runs: services, scripts, screen actions, entities. That
  is code execution as the server's OS user, with the user's git credentials. The controls follow from it.
- **Where**: dev purpose only, twice marked (D1). A WARN at startup when a dev instance's HTTP listener is bound to a
  non-loopback address, naming the risk; INFO when the conf says `shared="true"` (D19), which also turns the network
  git commands off until an admin enables them with a token (§4.2). The one read on other instances is the index of a
  project an admin allowed, by its id, for `AIDE_READ` (§7.4).
- **Who**: the tiers of §3.4: `DEV_AIDE_VIEW` reads, `DEV_AIDE_EXTEND` writes inside site components with additive
  DDL, `DEV_AIDE` everything; `DEV_AIDE_APP` for the screens; granted in seed only to `ADMIN`, `DEV_AIDE_USERS` and
  `DEV_AIDE_EXTENDERS`; a header login (an API key, Basic) reads but never writes files or runs git (`tier::require`
  refuses a write from a Browser-origin request whose user or session came by a header; the terminal client and the
  agents are not such requests); every write is a transition with the session token. The extend tier is close to the
  full one in effect: a site service it writes runs any code, and a seed file it loads may hold any record (a
  `UserGroupMember` of `ADMIN` among them), so it is for trusted developers; what it keeps from them is editing
  upstream files, destructive DDL and git writes outside site components.
- **Configuration and code.** DbForm (per user group, rows in the database, in production, by admins in System) is
  configuration; the dev-aide writes code (files in components, versioned, on dev instances), and the site component
  (D17) is where a site's code goes. The views show both with their origin, so nobody wonders where a field came from.
- **What**: the confinement of §4.1; the git layer's argv rules (§4.2); text size limits; no symlink escapes.
- **Record**: a `DevAideAudit` row for every write (save, create, move, delete, DDL and SQL, git commands that write,
  real Try runs), with the agent's run and approval when an agent proposed it.
- **Agents**: writes only through approvals, decided only in an interactive session (LLM-A2A-Assist D3); push is
  EXTERNAL; MCP and A2A callers never write files unless an admin opts a tool in; the dev dialects' previews run under
  the read fence and draw no client code (§13.5); the `vue-sfc` sandbox rules hold for `qvue-screen`.
- **The rule and its exception** (answered question 1): no code comes in from outside and runs on the server; what runs
  ships in components. Phase 11 kept that even in development (no web eval endpoint). The dev-aide is the main
  exception, on dev instances only; Try's snippet is the nearest thing to a console, in sim by default.
- **A sandboxing question.** What keeps the exception to dev is how far the sandboxing can be trusted, not the tools.
  This plan leans on the layers there are: the read fence, the sim overlay and its fence, the `vue-sfc` frame, QuickJS
  runtimes with memory and time limits, and the locked-down template renderer. As they improve and earn confidence,
  particular things may be allowed in particular contexts (a purpose, a user, an agent); each such step is its own
  decision, naming the thing, the context and the layer that contains it.

---

## 16. Data and configuration

**Entities** (`moqui.dev`, in `DA/entity/`):

| Entity | Holds |
| --- | --- |
| `DevAideAudit` | A write: user, date, action (save, create, move, delete, ddl, sql, git command, try), root, path, hashes before and after, detail (JSON), agent run and approval |
| `DevAideRoot` | A root added in Settings, or the settings of a discovered one: location, label, read only, publish branch and whether it is required (question 15) |
| `DevAideTaskSource` | A user's `moqui-rest` task source: user, base URL, user name, access token (encrypted), project filter; `mantle` needs no row |
| `DevAideTaskApp` | A task app added in Settings, as the conf's `task-app` |
| `DevAideCredential` | Shared mode (D19): a deploy token for a root's remote, or a user's HTTPS token, encrypted, set by an admin |

Preferences: `DEV_AIDE_EDITOR` (font size, keymap, wrap, tab size, whitespace), `DEV_AIDE_UPSTREAM_EDITS` (D17's
toggle, `DEV_AIDE` users only; the conf's `allow-upstream-edits` is its default), `DEV_AIDE_ARRANGEMENT` (guided or
workspace, D18), `DEV_AIDE_PUBLISH_BRANCH` (question 15: an admin sets it on the User screen in System; it is not
shown in the user's own preferences), `DEV_AIDE_TASK_SOURCE`, `DEV_AIDE_CURRENT_TASK.<root>`. The browser keeps open
tabs, layout and unsaved text (IndexedDB) per user. File edits proposed by agents are `AgentApproval` rows (target
kind `file`); the index and the observed calls are the framework's `moqui.devtools` rows (§7.1), since the index is
the framework's (D8).

As built (Nov 25, 2026):

- **Entities**: also `DevAideSetting` (the site components and network git, P2) and `DevAideServer` (a group server
  connection, §21.2, P11); `DevAideCredential` has `serverId`, `useForGit` and `urlPrefix`, and `DevAideRoot` the
  hosted repository and a worktree's fields (§18).
- **Preferences**: `DEV_AIDE_UPSTREAM_EDITS`, `DEV_AIDE_PUBLISH_BRANCH` (read by `DA/src/vcs.rs`; the System User
  screen does not offer it yet, §18), `DEV_AIDE_TASK_SOURCE`, `DEV_AIDE_TASK_APP` (the task app, else the conf's
  first), `DEV_AIDE_CURRENT_TASK.<root>`, and `DEV_AIDE_HOSTED_ACCESS.<root>` (the user's rights on a root's hosted
  repository, §21.3). There is no `DEV_AIDE_EDITOR` (the editor has a fixed font size and the default keymap) and no
  `DEV_AIDE_ARRANGEMENT`: the arrangement is the page (the guided tools' pages or the Workspace), and the Workspace's
  Advanced toggle is kept in the browser. Since Nov 25, 2026 System › User offers `DEV_AIDE_PUBLISH_BRANCH`, and
  `DEV_AIDE_EDITOR` holds the editor settings (see §18).
- **The browser** keeps open tabs, the Advanced toggle and unsaved text in `localStorage` (`DevAide.js`), not
  IndexedDB; since Nov 25, 2026 unsaved text is in IndexedDB (see §18).
- **Conf**: `dev-reload` is `<dev-reload projects="3"/>` in `MoquiDefaultConf.xml`, its attributes `enabled` (true),
  `debounce-ms` (300) and `projects` (how many projects the dev tools' project cache keeps, §7.4 and §13.6) in
  `mr-moqui-conf.xsd`.

**Conf**: a `dev-aide` element (added to `mr-moqui-conf.xsd`) in the component's `MoquiConf.xml`, and `dev-reload` in the
framework's:

```xml
<dev-aide site-component="my-site" shared="false" allow-upstream-edits="false"
        git-command="git" git-read-timeout="15" git-network-timeout="300" git-write-timeout="120" max-edit-bytes="2097152">
    <root location="/home/me/work/notes" label="Notes"/>
    <exclude pattern="runtime/db/**"/>
    <task-app name="projects" title="IronStone Projects"
            project-path="/qapps/Projects/Projects/ProjectDetail?workEffortId={projectId}"
            task-path="/qapps/Projects/WorkItems/WorkItemDetail?workEffortId={taskId}"/>
    <task-app name="marble" title="MarbleERP" project-path="/qapps/marble/Project/ProjectSummary?workEffortId={projectId}"
            task-path="/qapps/marble/Task/TaskSummary?workEffortId={taskId}"/>
</dev-aide>
<dev-reload debounce-ms="300"/>   <!-- on when instance@purpose is dev; enabled="false" turns it off -->
```

The comment above said `instance_purpose`, the setting's name until Conf-Paths made it `instance@purpose` (Nov 18,
2026).

---

## 17. Framework changes

| # | Change | Where |
| --- | --- | --- |
| F1 | `purpose` on `component-dir`, `component` and `component.xml`; the effective purpose before discovery; the WARN per component left out; the dependency check; `components/dev` in the default `component-list` | `core/context/component.rs`, `core/context/factory.rs`, `fw/conf/MoquiDefaultConf.xml` and `runtime/components/components.xml` (since Nov 13, 2026), `mr-moqui-conf.xsd` |
| F2 | The Dev package as `./moq`'s default (feature `dev`, Cargo profile `develop`, `target/develop/moqui`) and `--lite` for Lite; the `devtools` feature (the dev crates, the watcher) in Dev and Debug; the dev-aide's crate a workspace member linked under `devtools`, a user's dev crates through the generated crate; `--dev` for the component tasks, `runtime/components/dev` in the git tasks; the docs and help that name the default package. Revised Nov 2, 2026 (D16): the default is Maximal with `devtools`, and the Dev package's feature and profile are commented out | `moq`, `.cargo/config.toml`, `Cargo.toml`, `crates/moqui-host/Cargo.toml`, `crates/moqui/Cargo.toml`, docs/Build-Test.md, README.md |
| F3 | Reload the service registry: rebuilt from every service file as `lint` replaces it, the changed file's new text included, and swapped in; a per-file merge (its services replaced or removed, includes and implements resolved again) only if the rebuild measures slow | `core/service/define.rs` |
| F4 | Rebuild the SECA, EmECA and gitECA rule sets, and the EECA rules | `core/service/eca_rules.rs`, `entity/load_feed/eca.rs` |
| F5 | Staged behind the restart (§6.5): the entity model swappable (an `Arc` behind a lock in place of `SharedModel`'s owned model), a relink from changed files, the caches of changed entities dropped, their table check run again; taken up in the modeler's phase (P5) when the restart proves tiresome | `entity/share.rs`, `facade.rs`, `derived.rs`, `meta.rs`, `moqui-db` model |
| F6 | `devkit/reload.rs`, and the dev watcher under `devtools`; `ScreenFacade::forget(location)`; single-entry drops of text, template and script caches; REST roots and skill sync on demand; `DevReload` notifications; restart from the app (a re-exec, §6.5) | `devkit/reload.rs`, `devkit/watch.rs`, `core/devtools/restart.rs`, `core/screen/cache.rs`, `core/script/`, `crates/moqui-host/src/` |
| F7 | The lossless XML layer and its vectors, Rust only; `xml_edit` exposed in the WASM build of `moqui-lib` for the views, and `POST xml-op` until then | `lib/xml_edit/`, `crates/moqui-lib/testdata/xml-edit-vectors.json`, `crates/moqui-browser` |
| F8 | The XSD digest and the reference rules, served to clients | `devkit/schema.rs`, `refs.rs` |
| F9 | The CodeMirror bundle; `WebrootCode.js` with `m-code-editor`, `m-file-tree` and `m-diff-view`; `text-area editor-type="code"` with `language` | `webroot/libs/refresh.mjs` (since Nov 22, 2026 `runtime/components/base/webroot/build/libs/refresh.mjs`, run by `./moq build-js`), `webroot/js/`, `fw/xsd/mr-xml-form.xsd`, the qvt macros |
| F10 | Source stamps: widget positions kept through `XmlFragment` on dev instances, with the file that wrote each element (the base screen, a `screen-extend`, a DbForm), `data-m-src` in `ScreenQvt.js` for a stamped render, a stamped `.qvue` template, `frame-ancestors 'self'` for those renders | `core/screen/definition.rs`, `fw/template/screen/ScreenQvt.js`, `core/screen/` |
| F11 | The artifact index and the observed calls, in the `moqui.devtools` tables (question 11) | `devkit/index/`, `core/context/artifact.rs`, `fw/entity/DevToolsEntities.xml` |
| F12 | Assist: approval target kind `file` with its hand-off to the editor and its card as artifacts with Preview (§13.3); the page state's `editor` part in the tail; `moqui.assist.codeActions`; the `$bridge` mixin for `.qvue` screens (P9). The shell: a page may keep the app drawer closed while it is the page; "Customize this screen" in the page menu and the drawer's header on dev instances (D18) | `llm/approval/`, `llm/assist/state.rs`, `webroot/js/WebrootAssist.js`, `WVQ` |
| F13 | `moqui refs` and `moqui check` (`--json`, `--extensions`, a stable exit code, the changed files by default) and the coding-agent skill; later `moqui lsp`, under `devtools` (built in P9) | `crates/moqui-host/src/`, `fw/skill/` |
| F14 | A request-scoped location overlay: a screen renders from unsaved or proposed text standing at its location for one request (the Preview of §13.3, the builder's buffer of §11.2, the dialects of §13.5), in P4; services from proposed text later | `core/context/resource.rs`, `core/screen/cache.rs` |
| F15 | Later: Yjs out of the Tiptap bundle into its own, for co-editing code with `y-codemirror.next` on the existing rooms | `webroot/libs/refresh.mjs` (since Nov 22, 2026 `runtime/components/base/webroot/build/libs/refresh.mjs`, run by `./moq build-js`), `collab/` |
| F16 | `screen-extend` strengthened (D17): `widgets-extend where="prepend|append"` inside a named container (the XSD's FUTURE); a form merge that places a merged field in the form's `field-layout`, and a merged `form-list-column`, by `after="fieldName"`; the order of several components' extensions of one screen stated (component load order, as entities); stamps carry the writing file (F10); a `moqui lint --screens` rule for unnamed containers in base screens, so upstream authors add anchors | `core/screen/definition.rs`, `core/screen/form.rs`, `fw/xsd/mr-xml-screen.xsd`, `devkit/screen_lint.rs` |
| F17 | §21.2: a dev instance signs in to a group server as an installed app does (`core/service/sso_app.rs`), with a loopback redirect URI, and after the server's own login where it has no identity provider; it gets a login key as the Desktop app gets a device key | `core/service/sso_app.rs`, `crates/moqui-host/src/sso.rs` |
| F18 | §21.3, §21.7: REST on the hosting side for what a client asks first: what the server offers, the repository of a clone URL with the caller's rights and its settings, and whether an author has signed a repository's agreement. The merge request, thread and pipeline resources are [Dogfood](../Dogfood.md#12-framework-changes) F9 | `runtime/components/base/tools/service/moqui.rest.xml`, `crates/moqui-git/src/service/hosting.rs` |
| F19 | §21.5, §21.7: `ci.xml` in the XSD digest and in `moqui check`; `moqui check --agreement` for a pre-commit hook | `crates/moqui-devkit/src/schema.rs`, `check.rs` |

---

## 18. Phases

Each phase ends with its check; nothing in a phase needs a later one. The order is the review's (D17 to D19): the
framework first, then the thinnest path from an app page to a published extension, with the agent, then the visual
tools, then the service writer, then git depth. The milestone after P4 is "add a field to an upstream entity through
my-site, show it on a list and a detail, see it live, publish", with the agent; after P6 the same by hand. P5 and P6
are independent of P4 and may run beside it.

- **P1a. Framework groundwork** (F1 to F4, F6, F8, F13, F16; F5 staged). The Dev package as the default build and
  `--lite`, landed first as its own commit with the README, docs/Build-Test.md and `moq`'s help, since D16 changes every
  contributor's workflow; dev-only loading; the reload API and watcher over what reloads today, the service registry
  rebuild and the ECA rule sets, restart from the app; the schema digest and reference rules; `screen-extend`
  strengthened; `moqui check` and `moqui refs`. **Check**: `./moq build` makes the Dev package (`moqui version` lists
  `git`, `ssh` and `devtools`) and `--lite` the Lite package as before; a boot as production leaves the dev-aide out
  with its WARN, and as dev loads it; on a dev instance a service and a SECA changed on disk take effect without a
  restart, an entity change shows "restart to apply" and the restart button brings the server back with the column
  made, and a file that does not parse keeps the old definitions with a problem; a `screen-extend` adds a column after
  a named one and a field into a layout; `moqui check --json` reports a reference error with its skill section and
  exit 1; the digest reads all 12 XSDs; a coding-agent session (Claude Code or the like) edits the example component
  with the watcher and `moqui check`, and what it needed goes into the coding-agent skill; the path confinement and
  the git command run on Windows. Revised Nov 2, 2026 (D16): `./moq build` makes Maximal with `devtools`, and there is
  no Dev package; the digest reads 13 XSDs since `mr-git-ci.xsd` (Nov 14). The Windows run of the confinement and the
  git layer has not been made (§19, and the Remaining list below).
- **P1b. Client groundwork** (F7, F9). The CodeMirror bundle and `m-code-editor`, `m-file-tree`, `m-diff-view`; the
  lossless XML layer in Rust with `xml-op` (or the WASM module) and its vectors. **Check**: the vectors pass; an
  `m-code-editor` in a form saves; a visual-view operation round-trips through `xml-op` without touching other text.
- **P2. The Workspace and the site component.** The component, access and tiers, app root and menu; roots with
  upstream read-only and the toggle; the site component and the Site template; the tree with status, editor tabs in
  Text, the save pipeline with its report, checks (digest, references, upstream edit) and the Problems panel; outside
  changes; plain directories; search in files; Go to file; the git layer's reads, stage by file, commit with the
  trailer, fetch, pull, push, Switch and New branch, Publish with the publish branch and merge request settings (per
  repository and per user); shared mode's author, token and presence. **Check**: a
  Chromium smoke edits a service file in a site component, saves, reads the report and calls the service's new
  behavior; a save on an upstream file is refused with "Extend in my-site" and allowed with the toggle; a plain
  directory shows the disabled version control; a save over a file changed on disk opens Compare; Publish commits and
  pushes to a local bare remote, and to the publish branch when an admin set one for the user; specs on scratch
  repositories with git isolated from the desktop (no askpass, no
  credential helper, no global config) show the author and committer identities.
- **P3. The index** (F11). The index in its tables with origin, extension anchors and the observed calls; Search, the
  palette group,
  Go to artifact, go to definition and references in the editor; the reference lists and `dev/Artifacts/Refs`; the
  Customizations list and Home's summary; the pull-time extension check and `moqui check --extensions`; the MCP tools
  `artifact`, `source` and `check`. **Check**: the corpus indexed in its target time and a synthetic corpus ten times
  its size measured, with the per-file update and the find times recorded; a restart keeps the index; references match
  a fixture set of known artifacts; a renamed form in a fixture base screen shows its site extension as broken after a reload; the MCP
  tools answer from the SDK client.
- **P4. Agents** (F12 but `$bridge`, F14 for screens). The dev agent, its skills and recipes, tools and policy; change
  sets with the card as artifacts, Preview through the overlay, Accept all and Review in the editor; the `screen-xml`
  dialect as a proposal's preview; the page state and prompts; code actions; "Customize this screen" reaching the
  drawer's recipes on app pages. **Check**: evaluation tasks on the scripted fake provider with recordings (add a field
  through my-site and show it, add a column, find where a service is used, write a spec from a Try), a smoke of a
  proposal previewed, partly accepted and saved, and `moqui test dev-aide --agents --live` (a key from the environment,
  nightly and before the phase closes): the recipes' tasks scored by `moqui check` clean, the spec passed and the diff
  confined to the expected files, against a pass rate, with passing runs recorded into the replay set.
- **P5. The entity modeler** (F5 if taken up). The entity view with origin and extension first, field kinds with
  Picklist and Status writing seed rows, saving with additive DDL and the restart, the destructive changes for the full
  tier on a typed confirm, the view-entity editor; the seed data row table. **Check**: specs for field and relationship
  edits that keep comments and order; adding a field to an upstream entity writes an `extend-entity` in my-site and
  adds its column; a Picklist writes its rows and the drop-down shows them; the extend tier never sees a destructive
  change.
- **P6. The screen builder** (F10). The screen tree and its moves; the stamped canvas with the writing file, Design
  from the buffer through the overlay, extension mode with the Extension points list, inserts by intent, properties
  and the outline on the Vue tree; "Customize this screen" opening the builder from an app page. **Check**: a smoke
  from an app page adds a column to an upstream list through a `screen-extend` and sees it on the canvas before and
  after Save; a field inserted into a form with a `field-layout` lands in the layout; an unnamed anchor is reported
  with its nearest named one.
- **P7. The service writer and ECA rules.** The service view; Try in sim and Save as spec; the ECA lists and view; the
  logic composer on the Vue tree, measured as §9.2 says, Tiptap a spike only on a miss. **Check**: the composer's
  operations round-trip through the vectors and meet the measures; a Try in sim lists its rows and its spec passes; a
  new SECA in my-site runs after its save.
- **P8. Git depth and tasks.** Hunk staging, Branches, Tags, Stashes, Compare, conflicts, blame, cherry-pick and
  revert, Remotes, Repositories; `push --force-with-lease` behind its confirm; the task sources and panel (§14).
  **Check**: specs on scratch repositories for each write; a smoke resolves a conflict after a pull.
- **P9. The rest of the canvases and LSP** (F13's LSP, F12's `$bridge`). The Artifact Browser canvas; `.qvue` design
  mode and the `qvue-screen` dialect; `moqui lsp`. **Check**: a smoke expands both sides two generations and flips
  orientation; an editor's LSP client gets diagnostics, completion and definition on the example component.
- **P10. Later.** F5 if not taken up in P5; F14 for services (a Try on proposed text); a trace of a Try in sim on the
  composer's blocks; co-editing code (F15); a TypeScript checker; hosted roots (`git://`, a commit per save); the
  three-way data load; the rebuild from the app; tests of ECA rules against recorded contexts; "Convert to site
  extension" for DbForm rows. Built Nov 25, 2026 but F15 and the TypeScript checker (see the records below).
- **P11. A group server: connect and merge requests** (§21.2 to §21.4, §21.6; F17, F18, and Dogfood's F5 and F9). The
  connection and what it sets; the hosted repository of a working tree; Publish and Push open a merge request;
  push-to-review; Fork; the merge request list and check out; the connection's task source. **Check**: on an instance
  that is its own group server over loopback, Connect makes the task source and the addons repository; Publish to a
  protected branch opens a merge request; a user who may not push proposes through `refs/for/main`; a merge request
  is checked out as a branch.
- **P12. Review and checks** (§21.4, §21.5, §21.7; F19). Review threads in the diff and the gutter, reply, resolve
  and a review; statuses on commits and branches; a job's log and its failed tests as links; `ci.xml` checked; the
  agreement warning and Sign. **Check**: a thread made on the server shows on its line and a reply reaches the server;
  a failed status shows on the commit; a failed test's link opens its file at the line; an unsigned author is warned
  and Sign makes a commit with only the signature.
- **P13. Agents and local runs** (§21.5, §21.8). The `hosting` tool; a worktree for an agent's session; Run locally.
  **Check**: the dev agent reads a failed job's log and proposes a change set; it is refused the diff of an unsigned
  merge request; two sessions edit two worktrees of one repository; Run locally runs a job's steps in a host session.

**Built so far** (Oct 24, 2026): P1a, P1b and P2, with these differences from the text above.

- **Watcher and restart.** The watcher starts with a `moqui` run's server, not a test's. The dev-aide hears reload
  reports from its first service call, as it has no tool factory: a binary without `devtools` still boots with its
  screens. The non-loopback WARN is the host's, and binding is the new `webapp_http_bind` (empty is every address;
  since Conf-Paths, Nov 18, 2026, the conf attribute `webapp-list/webapp[webroot]@http-bind`, read in
  `crates/moqui-host/src/lib.rs`).
- **Checks.** Schema problems are warnings, long term: the XSDs trail what the framework reads. References, expressions
  and parse failures are errors.
- **Editor.** `@replit/codemirror-vscode-keymap` is left out of the CodeMirror bundle: it carries no license text. The
  default keymap has the common VS Code bindings.
- **XML edits.** The lossless layer is reached through `apply#XmlOps` only; the WASM module is not built.
- **Settings.** The site components and network git are stored in `DevAideSetting` rows.
- **Not built yet:**
  - the System User screen field for `DEV_AIDE_PUBLISH_BRANCH`, which is a preference an admin can set;
  - opening a merge request on a hosted origin: Publish names the branch to merge (now §21.4, P11);
  - keeping the app drawer closed on the Workspace, which takes the window's height by CSS;
  - unsaved text is kept in `localStorage`, not IndexedDB.
  - (The first, third and fourth built Nov 25, 2026, see "The small leftovers of P2 and P11" below.)

**P3, the index** (Oct 28, 2026), with these differences:

- **Tables.** `DevArtifactFile` (each file's hash, and whether its rows are stale because it no longer parses) joins the
  three of §7.1. An extension is a reference: an `extend-entity`'s entity, a `screen-extend`'s base screen and each
  anchor it names, an ECA rule's service or entity, a DbForm's form are `extend` or `anchor` references, so an origin is
  the defining component and the incoming `extend` references, and a broken extension is an unresolved one. The search
  key is the short name's segments; a qualified name also matches the full name.
- **What is read.** Every component's entity, service, ECA, REST, screen, `screen-extend`, data (XML), script and skill
  files, and as rows service jobs, data documents, email templates and DbForm forms. A script's names come from the
  string literals of its service and entity calls by pattern, not by oxc. Below the file artifacts: an entity's
  relationships (`relationship:<entity>@<[title#]related>`, Moqui's relationship name, the related entity by its full
  name when the model knows it), indexes (`index:<entity>@<name>`, each `index-field` a field reference) and a view
  entity's members (`view-member:<view>@<alias>`, for `member-entity` and `member-relationship`); a form's fields
  (`form-field:<screen>#<form>@<field>`, whose references stay the form's), a screen's subscreens items
  (`subscreen:<screen>#<item>`) and `ext-action`s and `ext-panel`s (`ext:<screen>#<element>:<name>`); a
  `screen-extend`'s own transitions, forms, fields, items and parameters by its location, under it; a template
  directory's `widget-templates` files (`widget-template:<file>#<name>`, which `widget-template-include` resolves to);
  and the records of data files and of an entity's `seed-data` (`record:<entity>:<pk values>`, the values in primary
  key order, comma separated with `%` and `,` escaped, under the data file or entity), which needs the entity model, so
  the server's and a project's index read them and a model-less read does not; a record whose primary key is left to
  the loader or whose id is longer than 255 characters is not indexed. An ECA rule's key is its `id`, else its
  `rule-name`, else its target and event (`seca:<file>#<service>:<when>`, `eeca:<file>#<entity>:create+update`), with
  `:2`, `:3` from the second rule on the same one. A `service-include` is a `service:` artifact by the including file's
  name, summary `includes <service>`, with a `service-include` reference to the included service. A `link`, a response URL and a form's
  `transition` are references since: a transition of the same screen, else a screen path (§7.1). Parameters have IDs `parameter:<owner>@<in|out|path>.<dotted-name>`;
  their parent is the owner or enclosing parameter, and their summary records type and requiredness. Service in/out,
  screen and transition inputs, and REST path parameters are indexed. REST methods are `rest:<path>:<method>` under
  their resource; path variables appear as `{name}` and are indexed as each method’s `@path` parameters. Transitions are
  `transition:<screen>#<name>:<method>` (lowercase, default `any`). Unknown-method transition references reach every
  overload; explicit methods prefer their overload then `any`. Field maps reference the called service's input
  parameter; missing declarations remain unresolved. A service whose inputs are not written out in it has them since:
  an entity-auto name's derived service, and the parameters of `auto-parameters` and `implements` (§7.1). A
  parameter's name is its owner's with the
  direction (`a.B.save#Order@in.quantity`), so a find of `quantity` gives an entity's field first; refs of a service or a
  caller leave out the field maps, which refs of the parameter list. An observed call names a transition without its
  method and counts on its `any` overload, else its first. Service parameters are not copied to REST methods or transitions;
  what passes from a transition to its services (the request with no `in-map`, `in-map="true"` or `"context"`, and
  the field-maps) is read since, as form fields' bindings (§7.1); from a REST method to its service is a later gap
  (built Nov 25, 2026, see §18). Screen paths, relative and absolute, are walked since (§7.1); artifact group patterns
  are not indexed yet (built Nov 25, 2026, see §18). Screen anchors are every named widget outside a form, as `check
  --extensions` read them before.
- **When.** A `moqui run` server builds it in the background at start (`Artifact index built in …` in the log); a test's
  server builds it at first use, or with `rebuild#ArtifactIndex`. Each reload's files are read again through
  `on_reload`; a pull reloads the files it changed at once and answers the site's extensions it broke.
- **Measured** (release build, embedded Postgres, a developer laptop, `it::devaide::the_index_scales`): the corpus of this
  repository's components, 1,659 files, 20,652 artifacts and 30,563 references, builds in 1.4 s (reading 0.2 s, writing
  1.15 s); a per-file update of `OrderEntities.xml` (277 artifacts) takes 41 ms; a find 6 ms. The synthetic corpus ten
  times its size (16,590 files, 206,520 artifacts, 305,630 references) builds in 18.8 s, updates a file in 198 ms and
  finds in 157 ms: linear, with the write the cost. Rows go a hundred files to a transaction with the data loader's
  pipelining; a batch that fails is written again file by file.
- **Command line.** `moqui refs` and `moqui check --extensions` read the files into a memory index on the model-only boot
  (about 0.5 s for the corpus); `refs` takes ids, names and files, `--kind` over the index's kinds, and `--json`.
- **Editor and screens.** F12 and Mod+click go to a definition, Shift+F12 lists the references under the editor, and
  Ctrl+Shift+O goes to an artifact; `dev/Artifacts` has Search, References (the List view) and Customizations; Home shows
  "Site extensions: n, m broken"; the shell palette has an Artifacts group.
- **MCP.** `artifact`, `source` and `check` are tools of the dev-aide's crate with the `dev.aide` capability and
  `ToolSpec.mcp`; the MCP server lists them for a caller with a Dev AIDE permission (`it::mcp::the_dev_tools_over_mcp`,
  over HTTP rather than the Python SDK script).

**P4, agents** (Oct 28, 2026), with these differences:

- **The dev agent** (`DevAideAgentData.xml`): Dev Assist, `startPath` `/apps/dev`, `canvasDialects` `openui,screen-xml`,
  its policy pinning `artifact`, `source`, `check`, `propose_edit` and `try_service` (`vcs` stays in the lazy catalog).
  The `dev.aide` capability goes to a run of an agent whose policy pins a dev tool, for a Dev AIDE user on a dev instance,
  so the general Assist does not carry the dev tools. No role group: the user's own permissions bound it. The skills and
  the nine recipes (`skill/`, `skill/recipes/`) are for the dev agent only (`agents: [dev]`); the recipes reach the drawer
  through the prompts the skill index already offers for a page (`screens`), so the crate has no prompt provider of its
  own.
- **Change sets.** `propose_edit` takes files by XML operations, exact replacements or a whole text; every file is
  checked first, and an error (an upstream edit while the lock is on among them, rule `upstream.edit`, skill
  `site-customizing#Extend, do not fork`) comes back with nothing proposed. The approval is target kind `file`; Accept
  writes through the save pipeline (`workspace::save_text`, audited with the run and approval) after reapplying the
  change to the file as it is now, which is the three-way merge: the change's own operations or replacements on the new
  text, refused when they no longer apply. The card's editable values are the titles the proposal adds.
- **Preview** frames the app page with the proposal standing at its files' locations: a `moquiPreview` token
  (`approval:<id>` or `canvas:<artifactId>`), carried as `X-Moqui-Preview` by the frame's later requests, answered by
  F14's overlay under the read fence; the frame runs no drawer or heartbeat. The fence refuses a write (a 500 for that
  request) rather than showing "would post"; there is no separate time limit or tarpit count.
- **Review** opens the Workspace on the change set: each file in CodeMirror's unified merge view with Accept and Reject
  on each chunk; Save accepted saves the files, then `complete#Review` ends the hand-off, on a thread of its own so its
  decision commits before the run resumes.
- **`screen-xml`** is a dialect whose program's first line names its location and the page that shows it; the canvas is
  that page framed with the program in place. Open in the builder came with P6 (below).
- **Customize this screen** is a `page-action` shell provider in the drawer's header on every app page, opening Dev
  Assist with the recipes for the page; the shell's page menu has none (it has no page menu yet).
- **Try in sim** is the agents' `try_service` on `approval::preview::run_in_sim`; `moqui test` now starts the sim overlay
  as a server does. The Try panel and Save as spec are P7.
- **Evaluation**: four tasks in `test/agent/dev.agent.js` with hand-authored recordings, all passing on replay; a live
  run is `--llm-profile` (there is no `--live` flag), not yet run against a model. `moqui test dev-aide --agents` takes
  `--replay <dir>` (`--replay runtime/components/dev/dev-aide/test/agent/replay`) or `--llm-profile <model>`, and
  refuses a run with neither (`crates/moqui-host/src/test_cmd/agents.rs`). The Chromium smoke
  `a_dev_agent_change_set_is_previewed_reviewed_and_saved_in_chromium` covers the card, Preview, Review with a rejected
  chunk, and the approval's outcome.

**P5, the entity modeler** (Oct 28, 2026), with F5 taken up and the visual views' groundwork, with these differences:

- **The outline is the server's.** `moqui_lib::xml_edit::outline` reads the elements with the paths the operations take
  (comments, CDATA and processing instructions not counted), their attributes as values, lines and UTF-16 spans;
  `apply#XmlOps` answers it with the new text and `get#XmlOutline` is new, so one parser defines what a view edits. Lezer
  keeps highlighting. Both services, and the schema digest, are for any dev-aide permission (they read and write nothing).
- **Views.** A registry by the file's root element offers Text and the views; Text stays mounted beneath a view, so the
  two share one undo history (Mod+Z in a view), and `m-code-editor` keeps each tab's state by key across tab switches. A
  view may open companion buffers in any root (the site's entity file, its seed data file), made on their first save;
  Save writes them by kind with the tab. The guided arrangement is `dev/Entities/Edit?artifact=`: the Workspace's client
  with no tree or tabs, and Open in Workspace.
- **F5.** `SharedModel` holds an `Arc` behind a lock; each facade call takes the model once, so a find in flight keeps the
  one it started with. `EntityFacade::relink` reads every entity file again with the configuration kept as text, swaps
  the model in, drops what was read from the old one (definitions built at runtime and every cache kept by definition,
  the read shapes and their SQL, the views by member, the list and count caches, data documents, what is known of the
  tables, the EECA index) and runs the table check of the changed entities whatever the group's add-missing settings,
  answering its DDL. A component's `entity` directory that appeared since the start (a site's first entity file) is read
  from then on. The reload of an entity file relinks, clears the screen definitions (forms over the entity), and reports
  the DDL; a file that does not parse, or a model that does not link, keeps the old model with "restart to apply".
- **The destructive changes** are planned by the framework (`plan_ddl`: drop a column no field names, change a column's
  type, copy a renamed field's old column into its new one and drop the old, drop and create the table) and run by the
  dev-aide for the full tier only, after the table's name is typed back, statement by statement through `run_sql`, each
  audited (`DAA_DDL`). A type change on SQLite says to recreate the table.
- **The view.** Fields show the server's merged definition with the target element of the buffer over it, so an edit shows
  before Save (marked unsaved); an attribute of an upstream field becomes an override field of the site's
  `extend-entity`. Remove is offered for the target's own fields, with their uses from the index first; reorder is a
  drag. Picklist and Status write the field and its relationship as one operation list (one undo step) and the seed
  records into the site's seed data file, which Save loads (`load#SeedFile`, audited `DAA_LOAD`). "Show it on a form"
  lists the screens using the entity and opens them in the Workspace.
- **Since built** (Oct 28, 2026): the header's Attributes from the digest; a field's label in another language as a
  `LocalizedMessage` record in the site's seed data; a view entity's condition and order (econditions and order-bys of
  its own definition; an extension cannot change a view's condition); its Run with the SQL a find makes
  (`entity::info::view_sql`) and its first rows; a link to Tools' Data Grid; and a data file's Check against the database
  (the data check's messages), Load the changed records (those added or changed since the last commit, compared with
  `git show HEAD:`) and Export records (a find written as the file's elements, by full name, at most a thousand, into the
  buffer). The member diagram, with the pan-and-zoom layer, came with P9; the three-way data load is P10.

**P6, the screen builder** (Oct 28, 2026), with these differences:

- **Stamps (F10).** On a dev instance each widget element of a screen keeps its file, line and column as an `mq-src`
  attribute through the fragments (a `screen-extend`'s merged elements their own file; a form merge's fields theirs,
  the form keeping the base's), and the walker's generated code names a stamped element to `sri.stamp` before its macro
  runs; the form macros do so for each field's box and list cell. A render that asks (`moquiAide=source` or
  `X-Moqui-Aide: source`, a Dev AIDE user on a dev instance) writes the pending stamp on the first element tag written,
  as `data-m-src` (a `template` passed over), and answers `frame-ancestors 'self'`; MoquiLib carries `moquiAide` from a
  frame's URL on its requests as it does `moquiPreview`. Stamped: the containers, boxes, rows and columns, panels,
  dialogs, menus, trees, links, images, labels and the other widgets that write an element of their own, forms and their
  fields; a section writes none and is not. A DbForm's fields are stamped `dbform:<formId>` (see the later passes
  below), and a server-static template is built with stamping paused.
- **The canvas** renders the tab's buffers through F14: `put#CanvasBuffer` keeps a user's unsaved texts under a buffer
  id, and the frame's `buffer:<id>` token renders them (an empty buffer renders the files), under the read fence. A
  frame whose source changes no longer warns of the requests it cut off.
- **Extension mode** writes form merges (`form-list` and `form-single` of the form's name, the field with `after=`) and
  `widgets-extend` (after, before, or append inside a named container) into the site's `screen-extend` of the screen,
  a companion buffer made on its first save, with Replace section and Override transition (the base element copied in
  to change there) and Actions before and after (`actions-extend`); in place the field goes after the selected one with its `field-ref` in the
  `field-layout` or a `form-list-column` of its own. A site's first `screen-extend` file now drops the cached screen it
  extends (the screen facade's `forget`), as no source of the screen named the component's missing directory.
- **"Open in screen builder"** is a `page-action` with a `screen` (new: it opens that screen of the app with the page's
  path and query as `page`), in the Assist drawer's header beside "Customize this screen"; `dev/Screens/Design?page=`
  resolves a shell page under the apps root. The entity view's "Show it on a form" opens the screen in the builder.
- **The tree** is `dev/Screens`, a list a level at a time (Children goes down) with how each screen is mounted (the
  screen facade's new `mounted_by`: directory, item, conf mount, row), its menu index, default, modes and subscreens, and
  New subscreen from a gallery archetype; a list, so the terminal reaches it.
- **The Outline** is the block tree (`DevAideBlocks.js`, SortableJS nested groups, Alt+Up and Down, Delete), on the
  screen file's widgets in place or the `screen-extend`'s elements in extension mode; Properties edits the selected
  element's attributes from the schema digest.
- **Since built** (Oct 28, 2026): the tree's Set default and menu index (`update#Subscreen`: in the parent's file, a
  directory screen's own `default-menu-index`, or for an upstream parent the site's `screen-extend` of it), Move
  (`move#Screen`: the file and its directory, each file naming the old location saved naming the new one, those the user
  may not write listed) and Remove (`remove#Screen`: refused naming what references the screen, then confirmed), as forms
  of the tree's list; the intents Add filter (the column's field with a header find widget, refused with why when the
  list's find takes no `search-form-inputs`), Add section (a box, or a related list of an entity keyed by a field of the
  page), Add button (a transition calling a service and its link) and Add row action (a list column whose link passes the
  row's key); a double click edits a label's or link's text or a box's title in place (the screen's own file); "Add an
  anchor here" names an unnamed element in the base screen's file for a full-tier user with upstream editing on; a
  DbForm's fields are stamped `dbform:<formId>` and the canvas names the form and its groups; and the `screen-xml`
  canvas's "Open in the builder" hands its program to the builder as the unsaved text of its location (a browser draft
  the Workspace takes when it opens that file). A server-static template is built with stamping paused, as it is shared
  by every render: a server-static screen carries no stamps. The archetypes' gallery preview came with the catch-up
  before P8.

**P7, the service writer and ECA rules** (Oct 28, 2026), with these differences:

- **The framework** gains `service::info::service_detail` (the parameters nested with their checks, those
  `auto-parameters` imply marked, an entity-auto service's from its entity), `script::generated_source` (an actions
  block's JavaScript, each statement after its element) and `rule_list` (`devkit/eca.rs`: every SECA, EECA, EmECA and
  gitECA rule with its file and line, read in the loads' order with their replacement by id and their priorities, each
  replaced rule after the one that replaced it). The rule holders themselves are unchanged: the list reads the files.
  The service info of an entity-auto service is the definition a call makes for it.
- **The service view** has the header's settings, the parameters (Add and Remove on the declared ones), the
  implementation (inline actions in the composer; a script service's file opened in the Workspace, not a second buffer of
  the view), the SECA rules with Add (into the site's `service/<Site>.secas.xml`, a companion buffer), what uses it and the
  last spec run's calls (the coverage column of `dev/Services`, from Run spec here, not `moqui test --coverage`).
- **Try** runs in the sim as the user (`try#Service`), or for real behind a confirm, audited (`DAA_TRY`); the agent's
  `try_service` keeps its own code over the same `run_in_sim`. A Try answers its log lines too (since built: the host's log
  subscriber hands each line to `devtools::log_capture`, kept while a capture runs on its thread, at most 200). A snippet (`try#Snippet`) runs
  XML Actions or JavaScript in the sim, its `result` its last message. **Save as spec** appends a feature of `call`,
  `then` and `checkData` to `test/<Services file>.spec.js` of the service's component, or of the site's when the
  service is upstream; **Run spec** runs the file in process inside the sim (`testkit::run_spec`), so it writes nothing,
  rather than a `moqui test` child process.
- **The composer** is the block tree of P6 with a sentence table over the XML Actions elements (each chip an attribute
  the XSD gives the element, which a page test checks against the XSD), chips that edit one attribute (entity and
  service names from the index), the palette by §9.2's groups with snippets, the names known before each block warning on
  an unknown one, a service-call's in-parameters added as `field-map`s, a script's popup editor, and Generated. Measured
  in Chromium: 300 blocks drawn in about 10 ms; the nested drag's moves and a chip edit are in the shared vectors
  (`composer: ...` in `xml-edit-vectors.json`). Tiptap was not needed. It edits the actions of services and ECA rules, and
  (since built) in the screen view's Actions panel a screen's actions, always-actions, pre-actions and each transition's,
  or in extension mode each `actions-extend` of the site's `screen-extend`.
- **ECA**: `dev/Eca` lists the active rules with filters; the ECA view of a rules file lists its rules with a rule's
  attributes from the digest, its condition as an expression, its actions in the composer, and Add, Remove and Move.
  Since built: Try the condition (`eval#Condition`), a rule's condition against a context run in the sim, by default
  its service's last Try (its parameters and out-parameters, which the service view keeps in the browser), or any JSON
  object such as a record of an EECA's entity. Still to come: a gitECA rule against a push from the push log
  (built Nov 25, 2026, see §18).

**Catch-up before P8** (Oct 28, 2026): what P1 to P7 left, with these differences:

- **Data.** `dev/Data` lists the data files of the loaded components' `data` directories by component and type (the
  root's `type`, read from the file's head; `list#DataFiles`), each opening in the Workspace's data file view, which has
  Check, Load the changed records and Export. A list, so the terminal reaches it.
- **The archetypes' gallery preview** is a strip under the screen tree's New subscreen: each archetype a live render of
  the gallery's screen at 390 px, scaled to half, stamped (`moquiAide=source`) so it may be framed.
- **Shared mode** (D19). An admin stores a root's deploy token or a user's HTTPS token in Settings
  (`store#Credential`, encrypted, never answered back); fetch, pull, push and Publish then replace git's credential
  helpers with one that answers the token from the git process's environment (`-c credential.helper=` and a `!` helper,
  which git runs in its own shell on Windows too), so the token is in no argv. Presence: the Workspace tells
  `set#Presence` its open files of the root (on a change and each minute; an entry lasts two minutes), the others get
  `DevPresence` and show "being edited by" on the tab and the file status; a save sends `DevSaved` to the others, whose
  clean tabs take the text through the reload report as before, with a note naming who saved.

**Review before P8** (Oct 28, 2026; all of it taken up by P8 and P9, below). The menu of §1 had Repositories and
Tasks with no screen; Repositories (§4.7) was
assigned to no phase and goes with P8. The Workspace has no Settings tab (§4.3; a root's publish branch is in
`dev/Settings`), the file status strip no menu (§4.8), the git layer no progress or Cancel and a fixed 120 s write
timeout (§4.2), the Commits tab one page of 100, and the current task's preference is read but never written (§14):
P8 takes them up. F14 overlays screen definitions only, not the text a `<text location>` reads, which a `.qvue`'s
design mode needs (P9).

**P8, git depth and tasks** (Oct 28, 2026), with these differences:

- **The git layer.** A write's timeout is the conf's `git-write-timeout` (120 s). A network command the page names
  (`operationId`) runs with `--progress`, its lines sent to the user as `DevGitProgress` (at most four a second, the
  last always), and `cancel#GitOperation` stops it; `get#Status` says when a write waits for another
  (`writeQueued`) and which operation stopped at a conflict (`operation`: merge, cherry-pick or revert by git's own
  marker files, rebase, or `stash` for files unmerged with none of them, so no audit row is read for it).
- **Hunks** come from `git diff -U3` of the file (`patch.rs`): `get#Hunks` answers their ranges and the diff's hash, and
  `stage#Hunks`, `unstage#Hunks` and `discard#Hunks` apply the patch of the chosen ones (`apply --cached`, `--cached -R`,
  `-R`), each hunk's start moved by the ones left out, refused when the diff changed since it was read.
- **Writes**: branches (rename, delete with a forced second step, merge fast-forward only or with a merge commit,
  compare as Gitea's), tags (annotated when there is a message; the tagger is the server's identity, as a commit's
  committer is), stashes, revert and cherry-pick, each answering a conflict as `conflict: true` rather than an error;
  the conflict's sides (`get#ConflictSides`, the index's stages 1 to 3 and the work tree), `resolve#Conflict` through the
  save pipeline (refused while markers remain) and `git add`, and `abort#Operation` (a stash applied has no abort: git
  kept the stash); remotes; `push --force-with-lease` for the full tier with the remote branch typed back; a clone into
  `runtime/components/addon` or `runtime/components/dev`; blame, a commit's tree and a file at it.
- **The Workspace** (`DevAideGit.js`, loaded on first use). Settings is a tab (remotes with Open on the host, Prune,
  Set URL and Remove; the root's components; where Publish pushes; `.gitignore`), and the Advanced toggle (kept in the
  browser, not the `DEV_AIDE_ARRANGEMENT` preference) adds Branches (each local branch's upstream state and last commit,
  with Switch, Merge into the current, Compare, Rename and Delete with a second step to force; remote branches with
  Compare and Merge), Tags and Stashes. A diff in Changes lists its hunks as chips over the merge view, each with Stage,
  Unstage or Discard, rather than buttons on CodeMirror's own chunks, whose diff is not git's. A conflicted file opens
  the conflict view: ours, the result (the file with git's markers, editable) and theirs side by side, the result alone
  below 1024 px, Ours, Theirs and Both on each conflict, Mark resolved once no markers remain, and Abort; a banner says
  an operation stopped at conflicts. A Pull that cannot fast-forward offers to merge the upstream with a merge commit,
  since a merge refuses while anything is staged. The commit form keeps the task (Set current writes
  `DEV_AIDE_CURRENT_TASK.<root>` through `set#CurrentTask`) and Amend starts from the last message; Commits pages by
  100, takes a path (History, from the file's menu or the tree's), and a commit has Copy id, Browse files (its tree and
  a file read only), Branch here (`create#Branch` takes a `startPoint`), Tag here, Cherry-pick and Revert. The file
  status strip has a menu (Diff, History, Blame, Stage, Discard, Commit); Blame is a gutter of `m-code-editor` (its new
  `blame` prop). A network command shows its last progress line with Cancel; Force push, in the branch menu under
  Advanced, asks for the remote branch typed back.
- **Repositories** (`dev/Repositories`, menu index 3; the menu after it moved down one): each root's kind, components,
  branch and upstream, ahead and behind, changes and last fetch (the time of `FETCH_HEAD`); Fetch all and Pull all go
  root by root through the same services as the Workspace's, a failure a message for its root while the others go on,
  and a pull's broken extensions summed; Get a component runs `./moq component-get [--dev]` (from the names of
  `addons.xml` and `myaddons.xml` not here yet, when the runtime has `moq`), and Clone a URL is `clone#Repository`.
- **Tasks** (`dev/Tasks`, menu index 10, and the Workspace rail's Tasks). `mantle` reads this instance's
  `WorkEffortAndParty` (the user's party's `WetTask` assignments not complete, closed or cancelled) when Mantle is
  loaded; `moqui-rest` is a `DevAideTaskSource` row of the user's own (base URL, user name, access token encrypted,
  project filter) read through Mantle's REST API, `GET /rest/s1/mantle/my/tasks` (`get#MyTasks`, new in mr-mantle), with
  the token as `api_key`: the entity REST API does not serve `mantle.*` without a grant stock Mantle leaves off. The
  source is the user's `DEV_AIDE_TASK_SOURCE`, else `mantle` when loaded; the app is the user's `DEV_AIDE_TASK_APP`, else
  the first of the conf's `task-app` elements (IronStone Projects and MarbleERP in the component's conf) and the
  `DevAideTaskApp` rows. A task has Open (in the app), Copy key, Use in commit, Set current and Branch
  (`create#TaskBranch`: `KEY-first-words`, switched to, and made the root's current task); Quick create makes a task
  on this instance through Mantle's `create#Task`, assigned to the user (a remote source's tasks are made in its own
  app). A source that cannot be reached answers its error and no tasks. Projects linked to the repository are not put
  first yet: a working tree knows no hosted repository id (§21.3, P11).

**P9, the rest of the canvases and LSP** (Oct 28, 2026), with these differences:

- **`m-pan-zoom`** is the framework's (`WebrootCode.js`), its view arithmetic pure (`moqui.codeEditor.panZoom`: zoom at a
  point, fit a box never past 1, center on a point): a drag on the background, the wheel, Ctrl+wheel or a pinch, the
  arrow keys, + and - and 0 to fit; a drag that starts on a button, link or input is the control's.
- **The Artifact Browser** is `dev/Artifacts/Browse` (a `.qvue` page, `DevAideBrowser.js`), on the Workspace's
  transitions (`get#ArtifactDetail`, `get#Refs`; no new server call). The layout and the connectors are pure functions of
  `DevAide.js` shared with the member diagram: across, a column a generation; down, each generation as tall as its
  tallest card; in a column, cards in their parents' then their rows' order, each a little above its row and pushed past
  the one before. A card's sections are by kind, one row per artifact (its ways of referring joined, its observed calls
  summed), eight then "+ n more"; a connector is dashed when only observed; a row already on the path from the center is
  a cycle and does not expand; the same artifact elsewhere lights up on hover. Filters: kinds, framework artifacts (hidden
  unless the center is one), static and observed links. The center has Open in Text, Try (a service), Data (an entity),
  Preview (a screen, in the builder), the List view and Copy name. Refs and the Workspace's references panel open it.
  The canvas does not refit itself when a card is added; Fit does.
- **The member diagram** of a view entity (left from P5) is the Members section's default: each member a card one
  generation past the member it joins from, a connector labeled with its relationship or key maps, dashed when the join
  is optional; Table is the list as before.
- **`.qvue` design mode.** F14 reaches the text a `<text location template="false">` reads (`render_text_value` takes the
  overlay's text first), so the canvas buffer stands at a `.qvue`'s location; F10 stamps a `.qvue` template in a
  stamped render (`stamp::stamp_qvue`: each element of the `<template>` block but an inner `template` or `slot`,
  `data-m-src="<file>:<line>:<column>"`, comments, quoted values and `{{ }}` passed over) by a scan of the template
  rather than the Vue compiler, so no QuickJS runtime runs for it and its offsets are exact; a component that passes its
  attributes to its root shows the stamp there. The Design view (`DevAideQvue.js`, offered by the file's extension) frames
  the page of the `.qvue`'s sibling XML screen; a click selects an element by its stamp, and its edits are text edits of
  the tab's buffer by the same scan in the page (`pure.vueElements`): its opening tag edited, moved among its siblings,
  removed with its line, and a snippet inserted before, after or last inside it (Layout, Quasar and Moqui widgets); an
  outline lists the elements; the `.tui.json` beside it is shown, or the note that there is none. The XML half opens in
  its own screen view; the view does not yet open the two files as one tab (built Nov 25, 2026, see §18).
- **`$bridge` and `qvue-screen`.** In a saved `.qvue` screen `$bridge` is a global of the qapps app (`moqui.bridge`):
  `get(path, query, list)` reads a transition that answers JSON (a name alone is the current screen's), `submit(name,
  values)` posts to the screen's transition, the same calls as the sandbox's. The `qvue-screen` dialect
  (`llm::ui::qvue_screen`, development only, offered with `screen-xml` to a dev-aide user and in the dev agent's
  `canvasDialects`) takes one program: the header, the XML screen, then the SFC blocks of a `vue-sfc` program. The XML is
  checked as the editor checks it and must render its `.qvue`; the SFC is checked as a `vue-sfc` program is, and runs in
  the Vue SFC sandbox (the canvas, `m-assist-qvue-screen`, hands it the SFC), not in the page: it is code the agent
  wrote. Its reads go to the read proxy, which answers the screen's own page and transitions (and the reads it declared)
  inside the canvas's overlay of both files, under the read fence; its submits are its `<actions>`, held as approvals,
  each named as the transition it posts to in the saved screen. Accept is not on the canvas: the agent proposes both
  files with `propose_edit`, as the skill's Canvas section says.
- **`moqui lsp`** (`crates/moqui-host/src/lsp.rs`, on `lsp-server` and `lsp-types` under `devtools`): the model-only
  boot of `moqui check` and the memory index of `moqui refs`, which takes each open buffer's text as it changes
  (`MemoryIndex::update_text`, the names resolved again) and answers go to definition (`MemoryIndex::at`, as the
  database index's `at`); diagnostics are `check_text` of the buffer, each with its rule as its code and its skill
  section in its message; hover is the artifact's kind, name, file and summary and the element's or attribute's XSD
  documentation; completion is the digest's elements, attributes and enumerated values, and entity and service names
  from the index in their attributes; document symbols are `xml_edit::outline`'s elements, workspace symbols the
  index's `find`. Full text sync; no rename or code actions (both built Nov 25, 2026, see §18).
- **`--server URL`** (`devtools_remote.rs`) for `moqui check`, `moqui refs` and `moqui lsp`: the running instance's
  MCP tools `check` and `artifact`, stateless `tools/call`s with the login key `moqui tui --server` keeps (or
  `MOQUI_LOGIN_KEY`); a local file is the `component://` location of the nearest directory with a `component.xml`, and
  a location the file of this runtime's component of that name. `check --extensions` runs locally only. The
  coding-agent skill (`fw/skill/moqui-coding-agent.md`) has Language server and Remote sections.

**Review after P9** (Oct 28, 2026): an integration review of P1a to P9, against §3.4, §13.3 and §15 and at the seams
between the phases. Fixed:

- **Access.** A header login writes nothing (§15, above); the extend tier's git writes (stage, unstage, hunks, a branch,
  a task's branch, abort) are refused on upstream repositories as its commit and push were (`vcs::git_write_root`); the
  upstream lock is checked on the path a symlink leads to (`confine::Resolved::real`); search and Go to file in a plain
  root are confined as an open is; a stored git token goes to the host it was stored for only (`DevAideCredential.
  urlPrefix`, a `credential.<url>.helper`), and storing one names its https remote; git takes paths literally
  (`GIT_LITERAL_PATHSPECS`); a running operation is cancelled by its own user only; the view tier's task sources reach
  no internal address (the extend tier's may: a team's server is often on the local network, and http stays allowed on
  a dev instance); `update#Subscreen` and `create#SiteComponent` take only names that are safe in the XML they write.
  Smaller: a network command's audit row has its arguments (a force push's remote and branch); two saves of one file
  write their own temporary files; an expired member of a dev-aide group gets no notices; Fetch all and Pull all pass
  over a repository with no remote rather than count it failed.
- **Change sets.** Accept saves against the text it reapplied the change to, and a whole-text change whose file moved on
  since the proposal, or a new file made there since, is refused as a conflict (`FileChange::stale_over`).
- **Reload.** After a relink an `auto-parameters` service expands from the new model (the cache keyed by the definitions'
  generation too); a read shape kept by a find still on the old model is built again; a service reload that adds or
  removes services reads the SECA rules again (a rule on a service new in the same save ran only after the next secas
  change) and drops the screens' forms (`auto-fields-service`); a template or text file's reload drops the kept texts; a
  `screen-extend` that does not parse is left out with an error, not its base screen; the watcher takes changes a
  debounce after the last one however many other events come (the index build's file opens held it off); the reload
  listeners are called on a copy; the index's update and the observed calls' flush keep going past one file or row.
- **Renders.** Stamping and the log capture end on a panic (a Drop guard: the request pool reuses the thread); an overlay
  render neither reads nor keeps the `//` searches or the shell providers.
- **Client.** Save all stops at the tab's own conflict; a conflict's message is its words, not "[object Object]";
  companion buffers' drafts are kept in the browser and offered back, and switching roots says the drafts are kept;
  a view's save hook goes with it; the drafts are written half a second after typing, from the paths and texts only (the
  deep watch walked every outline per keystroke); the builder matches a stamp's file as well as its line; the browser
  drops an answer for a center left already; the service view's secas file is the server's; the `.qvue` scans count a
  column in characters, find the template block outside comments and end it at a `<script` or `<style` tag only, held
  to `crates/moqui-lib/testdata/qvue-element-vectors.json` by the server's unit test and the page test alike.
- **Host.** `moqui lsp` decodes a URI's `%xx` by bytes (a multi-byte character after a `%` panicked it); `--server` sends
  the login key over http to this machine only, reads an event-stream answer, and finds a `component.xml`'s name on any
  line.

Still open: there is no CI, so the Windows checks of P1a and §19 run nowhere; the restart's re-exec has no test; P4's
live-model run has not been run; the card's summary from a patch has no page test; the `.qvue` Design canvas renders
the `.qvue` buffer, not an unsaved sibling XML. Since then there is CI (`ci.xml` from Nov 14, 2026, `windows.yml` from
Nov 21), but not those checks (Nov 25): `ci.xml`'s pipelines run on Linux in the `moqui-build` image (on a push or a
merge request `cargo lint`, `cargo lint-min`, `scripts/check-packages.sh`, `./moq build-js` and
`./moq test-framework`; on master `./moq test-all`; nightly `./moq accept-all`; a tag the release archives), and
`.github/workflows/windows.yml` (a push to master and a pull request, on `windows-latest`) runs `cargo lint` and
`cargo test -p moqui-host --lib test_cmd::` only. The rest are in the Remaining list below. Since Nov 25, 2026 the
re-exec, the card and the Windows step have tests and the `.qvue` canvas renders both buffers (see the records
below).

**New components from the component template** (Oct 29, 2026), §12's App and REST API kinds, with these differences:

- **One template for both.** The App and REST API kinds come from `runtime/components/dev/template`, a component with
  placeholders (`@component@`, `@Title@`, `@Class@`, `@package@`, `@ID@`) and `disabled="true"` so it never loads, not
  from the dev-aide's `template/`. `./moq component-create` and Home's New component (`create#Component`,
  `src/template.rs`) copy it the same way, with a part (screens and REST API, screens only, REST API only) and `--dev`;
  a dev-aide test makes each part both ways and compares them file for file. The rules are in
  `runtime/components/dev/README.md`. The Site template stays the dev-aide's.
- **Not built:** the optional remote (git init only, as for a site), and the data only, native, theme, skill pack and
  dev tool kinds. (Both built Nov 25, 2026: "New components, rebuild and DbForm conversion" below.)

**The finishing work** (Nov 25, 2026): the items of the Remaining list below, P10 among them, built by area, each with
reviews of its own before it merged. The records follow in the Remaining list's order; the guide written from them is
[docs/tools/Dev-AIDE.md](../../docs/tools/Dev-AIDE.md). The upstream Maps work merged into master and the component
repositories the same day is not Dev AIDE work and has no record here.

**The small leftovers of P2 and P11, built** (Nov 25, 2026; 81f3410b3, reviewed in 3f88e2f71, f1027fa1b and
90b6c868e): `DEV_AIDE_PUBLISH_BRANCH` is a `UserPreferenceKey` enumeration (`DevAideSecurityData.xml`), so System ›
User offers it. The Workspace starts with the shell's app drawer closed and puts it back on leaving, unless the user
opened or closed it there (a watch of `leftOpen`); no preference is written. Unsaved drafts are in IndexedDB behind
`store`'s small API, now promises; drafts an earlier version left in `localStorage` move over once, taken only where
IndexedDB has none or an older one (each draft has its time); `pagehide` writes the dirty drafts to `localStorage` too,
as the browser may end the IndexedDB write, and a draft counts as written only once its write succeeded, so a failed
one is tried again. Assist's proposal hand-off stays in `localStorage`. Connect lists the server's identity providers
(its `/sso/appProviders`, kept with the offer) when `start#Connect` asks (`chooseSignIn`) or the server is not
connected, and signs in through the one chosen (`authFlowId`) or the server's own login. Connect sets the task app the
offer names (`tasks.app`) as it sets the source; Remove puts back the one chosen before. A merge request of a branch on
a fork's remote comes from the fork: the remote's URL is resolved on the server to `sourceRepositoryId`, and
`open#MergeRequest` sends `sourceRemote` only when a caller names one, so the server's rule (the branch's
`pushRemote`, then its remote) decides. The task panel has the hosted repository's open issues (the offer's
`tasks.issuesPath`), the tasks of its linked projects first; Use in commit writes `Fixes #12` where issues have
numbers; New issue files one (`create#RootIssue`); Branch names a branch for one. `get#Issue` reads the offer's
`tasks.issuePath` with `{repositoryId}` and `{id}`, a key `#12` asked by its number (`byNumber`), in place of Mantle's
`workEfforts/{id}`, which is ADMIN only. Task keys are one short line everywhere: the commit, `create#TaskBranch` and
`set#CurrentTask` refuse any other (`git::task_key_valid`), so an issue's id cannot add trailer lines of its own (a
forged `Signed-off-by`), and an issue or remote task with such an id is left out; Amend strips only the trailer the
commit gets again (the task's, or its `Fixes #n`). An issue's or repository's id is one path segment
(`client::path_segment` refuses an empty or all-dot one). mr-mantle (`service/mantle/work/GitIssues.js`):
`get#RepositoryIssues`, `get#RepositoryIssue` and `create#RepositoryIssue`, the REST
`gitRepositories/{repositoryId}/issues`, and the offer's `tasks.issuesPath`, `tasks.issuePath` and `tasks.app`. A
repository Smithy keeps is read through Smithy's issue operations and their rules alone (a confidential issue never
shown, only what Smithy's projection shows of one), and, as PASS has it, by a login key only when it is an installed
app's device key, a session a header login made held to the same; any other repository gives a caller with its update
right the tasks of its linked projects of general visibility, never a protected People task; a caller who may not view
the repository is told it is not found. Differences: the list is the offer's `tasks.issuesPath` (`tasks.issuePath`
reads one issue); the panel's issue form is New issue. Checked: `devaide_group` (the stub REST for any account and
`dev.viewer`, no admin: the issues, one issue by number and by id, `DEV_AIDE_TASK_APP` before and after Remove, a
forged branch key refused); page tests of the draft move (its timestamps, a failed write, no IndexedDB), the drawer's
watch and Amend's trailer; mr-mantle's `WorkRepositoryIssues.spec.js`.

**The index's gaps, LSP rename and code actions, built** (Nov 25, 2026; 84747a691, 348803e98, 3fd2a94d4, d7767437a,
3355208ca and 737ba748b in the index; 818e0500e, faa106a73, 28dd26a14, 92c073bfe and c1fb698ea in `moqui lsp`;
5de7d79a8, b4fd1f7bc and e5be1b3d0 in the runtime). The index (extraction version 9, then 10 and 11, each reading every
file again once): a view entity owns expansions, its `alias-all` giving a field for each member field (but
`lastUpdatedStamp`, the excluded ones and names already used, prefixed as moqui-db completes the view) and each
declared alias the key and type of the field it reads, its own type winning; a view's `member-relationship` is
followed (its member the related entity of the relationship of the member it joins from, matched as moqui-db's
`Relationship::matches`, auto-reverse relationships included). A parameter written before or after an
`auto-parameters` of its name is two declarations merged in the order written, as the runtime merges them; an
implemented service's `auto-parameters` with no `entity-name` read that service's own noun; of two implemented
services, a parameter the first gives only by its `auto-parameters` merges into that field. A REST method's service
gives the method its parameters as a transition's own `service-call` does, each path parameter bound into it.
`ArtifactGroupMember` rows are a row source: `artifact-group:<id>` artifacts with a reference to each member, `authz`
or `authz-inherit`, and a pattern member matched whole by moqui-lib's Java-compatible `CompiledRegex`, as
authorization matches it, compiled once per group, to each artifact it matches; an update that adds or removes an
artifact a pattern matches reads the members again. The expansions record what each row was made from (provenance),
which bounds a rename's name family (`MemoryIndex::name_family`, `resolve/family.rs`). A `cfg(test)` failure point in
`write_expanded`, kept by factory, and its test: an expansion's failed write is written again at the next update (§19's
missing test). `moqui lsp`: `textDocument/rename` (with `prepareRename`; `lsp_rename.rs`) of an entity field, a
service, a form field or a parameter, by the name under the cursor, answers a WorkspaceEdit of each definition, each
reference the index resolves, and what takes the name from it (a view alias's field, the excludes of an
`auto-parameters`, `auto-fields-entity`, `auto-fields-service` or `alias-all` naming it, a form's `field-ref`s, a
key-map that writes both sides, a data record's attribute of the field, a ServiceJob's `serviceName` or an
`ArtifactGroupMember`'s `artifactName`). It is refused, naming the place, for an unresolved reference, a name read by
another name (an `econdition` or `field-map` with no `from`, a key-map with no `related`, an implied key-map side), a
noun change of an entity-auto service or one whose `auto-parameters` read its noun, an edit in an upstream component
under the lock (with no site component in the conf, any rename over several components), and under `--server`. The
gate is a plain-text safety scan, strict by decision: every component of the runtime, every file the index has and
every open buffer, the old name as a token bounded by anything but an ASCII letter or digit, its upper snake form in
any case, and a service's name without its `#`, no markup parsed; only the rename's own edits and another entity's
field definition are passed over, and a file that cannot be read, is not UTF-8 or is over 16 MB refuses the rename.
So the rename of a common name practically always refuses, which the refusal and the coding-agent skill say.
`textDocument/codeAction` offers the nearest known names (an edit distance up to a third of the name) for
`reference.entity`, `reference.service`, `reference.field` and `reference.parameter`. The runtime now merges as Moqui
Java's `ServiceDefinition` does: with `implements`, own parameters merge into the implemented ones up to the first
`auto-parameters` and the rest after it, in order; with chained `implements` a name the implementing service writes
twice keeps its merge; an implemented service's noun-less `auto-parameters` read its own noun; an own parameter wins
over an implemented auto field. `define::merged_in_params` and `merged_out_params` give the merged parameters to the
client validation, the OpenAPI out schema, the artifact tool and `service_xml`. Differences: the extension mechanic
of the plan's "Extend in my-site" code action is not built; the code actions are the unknown-name fixes alone (built
Nov 26, 2026: "The last gaps" below).
Checked: `index::extract::tests`, `index::derive_tests`, `it::devaide`, `lsp_tests`, moqui-core `service::`.
Not built: an `auto-parameters` nested inside a `<parameter>` (a Map's fields from an entity) is a Java functionality
the runtime lacks; it is in Remaining-Work since the plan was archived.

**The missing tests, written** (Nov 25, 2026; 86b2125a7, 701b38872, 71f715818, 6ed84dd5b, 5fed4c940, 3c192ba72,
4a7323f35, 51010fad3, 0eace21ca, f8ac2d716, 799bf6636, b1ed5ebb0). The restart's re-exec: `it::server_restart` runs the
test binary as the child that calls `moqui_host::serve` on a seeded dev runtime, posts System › Conf › Changes'
`restartServer` and sees the same pid start again, a second "Listening on" and a sign-in answering (about 4 s). Under
load it found a signal race, fixed: `SERVING` stays set from the listener's open until the next boot, so a signal
during the shutdown is the shutdown's and the embedded postmaster is stopped; a second signal ends the process at once,
and a signal during a restart's or a seal's shutdown stops the process rather than being lost
(`operator::socket::on_signal`, `it::server_restart::a_signal_during_a_restart_stops_the_server`); the owner file
`moqui-owner.pid` records the pid, an image token with a random part and on Linux the pid namespace, so a new image
takes over a postmaster an earlier one left and one in another namespace is only adopted. The change set card's
summary from a patch: `test/vectors/change-card-vectors.json`, held by `propose_card_tests.rs` on the server and by
the page test `DevAideCard` on `m-assist-change-set`. A pty test of `open#TerminalSession`'s `input` (Unix only). A
header login's `open_merge_request`, `comment` and `reply` of the `hosting` tool each refused, with the threads and
merge requests read before and after unchanged. Windows: `windows.yml` runs `cargo test -p dev-aide --lib --
confine:: vcs:: git::` (drive, UNC and `\\?\` paths, case folding, git's output parsed, the credential helper answered
by git's own `credential fill`), with `git::cli_tests` running real git in a canonical `\\?\` root, strict when CI is
set; git tests keep away from a hook's `GIT_DIR`. The stale "Dev and Debug packages" wording in `moqui lsp`'s error and
help and the dev crates' comments and READMEs now names the packages that carry `devtools`. Not run: the first Windows
run, which comes with the next push to GitHub. The index fault hook is in the record above; the browser smokes are
below.

**Editor gaps, built** (Nov 25, 2026; 299ea3296, 2c7481adb, fef85afb2, 69096d6b7, 6897987be, d48a9c327, 09e023cd0,
1aff71479, c1a894a45, de3cd6435, dccbb42d1, 67e8971fb). Nested parameters in the browser's service view: rows from
the tab's buffer, nested by path, the implied ones (an `auto-parameters`, an interface) after them and not editable;
Edit and Remove on each declared one (Remove asks when it holds others) and Add child in a Map, List, Set, Collection
or Node, by the terminal twin's operations ported to `serviceOps`; a name its parent has, or a holder made a type that
holds none, is refused. A `.qvue` tab holds its XML screen as a companion buffer: Design, Text .qvue and Text .xml
(`m-dev-qvue-xml`), saved together, the `.qvue` after its XML, and Design posts both unsaved texts to
`put#CanvasBuffer` (`pure.canvasFiles`); a companion's draft is keyed by its tab too. A gitECA rule's condition against
a push: Try the condition's "Against a push" lists the hosted repositories the rule's `repository-pattern` takes, their
latest changes (`find#GitUpdates`) and a change's contexts, each marked when the rule would not run on it (its
sources, `ref-pattern`, `ref-type`, `default-branch-only`), from `ServiceWriterServices.get#PushContexts` (the extend
tier) over moqui-git's new `GitServices.get#GitUpdateEventContexts`, which builds them from the same parts as the live
events (`post_base`, `commits_by_ref`, `pre_base`, `receive_commits`). It lists only commits the caller reads by id, a
ref the change did not make none, at most 200 commits on bounded walks (`revwalk::new_commits_at_most`, which stops at
the last visible commit), marking the list short; and moqui-git's live `run_post_events` is failure tolerant: a commit
that cannot be read or a tag that does not parse is that one's error, recorded on the `GitUpdate`, and the other rules
run. Add a rule writes `event="post-receive"`. Editor settings: Settings › Editor and Editor keys, the user's
`DEV_AIDE_EDITOR` preference (JSON, a `UserPreferenceKey` enumeration; `src/editor.rs`, `get#`, `store#EditorSettings`
and `store#EditorKey` at the view tier): font size (8 to 32), tab size (1 to 8, or CodeMirror's), wrap, white space and
the keymap, and a key for each of the code editor's CodeMirror commands (find, toggleComment, completion, undo, redo,
foldAll, unfoldAll), keys compared as pressed, a key another command has refused; `m-code-editor` takes them through
`moqui.codeEditor.setSettings`, a compartment, and with no settings is CodeMirror's as before. The Workspace's own
commands are shell key map actions (`moqui.keymap.registerScope("dev-aide")`: `devGotoFile` Mod+P, `devGotoArtifact`
Mod+Shift+O, `devSearchFiles` Mod+Shift+F, `devSave` Mod+S), so the shell's `KEYMAP` preference rebinds them and its
? overlay lists them; Text takes `devSave`'s keys, `store#EditorKey` refuses their keys, and a `KEYMAP` change reaches
the text editor at the next page load. Replace across files: `WorkspaceServices.replace#Files` (`src/replace.rs`, the
extend tier) previews (at most 200 files and 2,000 matches, each with its hash and why it may not be written) and
replaces the files and matches chosen, each through the save pipeline, each file alone (one changed since its preview
or not writable refused and named); Search in files and Replace read a regular expression one way, the Rust regex
dialect over each file's whole text (multi-line, CRLF-aware), through one bounded scan (`replace::scan_files`: 20,000
files, 64 MiB, 10 s; a query of 4 KiB, a replacement of 64 KiB, a capped `git grep -F` for a text); a replace keeps the
file's own line endings (`Endings::AsGiven`), and the Workspace refuses a file with unsaved text in any open buffer.
Differences: the keymaps are "default" only until the Vim and VS Code ones (Wave 4, below); the plan's `keymap` shell
rows are the `moqui.keymap` scope the Workspace registers. Checked: `cargo test -p dev-aide --lib` (109),
`moqui test dev-aide --spec ReplaceFiles --spec EditorSettings --spec PushContexts --spec GuidedOps --spec
ServiceEditTui --spec GroupServers`, moqui-git `--lib` (334), the client page tests (67), WebrootCode.page.js.

**Agent and hosting gaps, built** (Nov 25, 2026; df3a194e3, f66acffcf, 5c6c75661, 1adf9d604, 72775fdc8, 05e7849c6,
ddca4b275, d92a465a2, c0a452b05, f7bdff237, f45f43076, f0118dbcf, 91c5da882). Scoped connection keys (question 18): a
REST resource's `key-scope` (`mr-rest-api.xsd`) declares the scoped keys it takes, for it and the resources below it
that name none (`git` on the git resource and hosting's offer, repository, merge requests and agreement; `git tasks
gateway` on `hosting/keyRevoke`; Mantle's `my/tasks` and a repository's issues `tasks`), and `create#UserScopedKey`
makes `git`, `tasks` and `gateway` keys; a scoped key ends only itself (`revoke#UserHeldKey`). Connect's app sign-in
asks the offer again with the key `/sso/appToken` gives, makes a git key (the token), a tasks key
(`DevAideServer.tasksKey`) and, where the server runs a gateway, a gateway key (`gatewayKey`, which
`apply#ServerSetup` writes into `.env`), then ends the account's key; a server that makes no git or tasks key keeps the
account's key as before, and a key made without the other is ended. Where the offer names an application (Smithy),
whose REST and issues take only an installed app's device key (mr-pass design-smithy §5.5, PASS's device-key rule),
the account key is kept as `appKey` and sent only under the application's `restBase` and for its issues: whether
Smithy should take scoped keys instead is the user's decision to make. A scoped key's login never becomes the web
session's: its request declines its session (no cookie, no token), and the session's identity is held for the request
as a shared device's is (`session::hold_for_scoped_key`), taken only for the login and ended when it fails. A
session's worktree ends with its conversation: Assist's drawer has `POST archive` (History's Archive and Restore,
refused with 409 while a run is active; no Delete, as a conversation's messages and approvals would go with it), a turn
in an archived conversation restores it first, and `DevAide.eecas.xml` hears an `AgentConversation` written into or out
of `AgcArchived`, or deleted, and registers `end#ConversationWorktrees` after the commit: a clean worktree is removed
(its branch stays), one with changes kept with `worktreeEndedDate` and its maker told once (`DevAideWorktreeKept`); a
restore clears the mark; while a run of the conversation is at work its worktrees stay, and the ServiceJob
`sweep#ConversationWorktrees` (every five minutes, `DevAideJobData.xml`) ends them later. Run locally in the job's
image (question 20): where Docker or Podman answers (`DOCKER_HOST`'s socket, Docker's, a rootless then a rootful
Podman's), `start#LocalRun` `where=image` runs the job through moqui-git's CI driver (`ci::driver::docker::start_local`,
a job's container as a pool makes it: no privilege, a read-only root, a tmpfs `/tmp`, never root, `keep-id` on Podman),
followed by `get#LocalRun` and ended by `stop#LocalRun`, each for the caller's own container. After three review
rounds found holes in mounting the live tree (a step planting a hook, `core.fsmonitor` or a nested repository that
host git later runs), a run works on a copy: the files git lists, copied to `runtime/tmp/dev-aide-image/<run>` (0700),
with no path through `.git` or a link out of the tree, a link copied as a link, directories (a submodule, a nested
repository) left out, refused over `local-run-copy-mb` (1024), mounted read-write, deleted when the run ends or is
stopped and swept at start; nothing comes back to the tree. It needs `TERMINAL_HOST`, a root the tier may write
(`git_write_root`) and not one that holds the runtime (`image_refusal`); its limits are `local-run-memory-mb` (4096),
`local-run-pids` (1024), `local-run-timeout-minutes` (60, a watchdog in the script too) and `local-run-limit` (2 a
user), the `dev-aide` conf element's with their XSD attributes; on a shared server (`shared="true"`) the container has
no network. Open on the server for the current file at its line, an open commit and a branch: the hosted repository
carries page templates from the offer (`application.pages` for a repository an application keeps, else `pages`),
checked at resolve to be the server's own pages, filled as encoded path parts; the framework's own offer has none, so
it shows for an application's repositories such as Smithy's. Confinement (DEVA-B02): the loaded runtime and
components are not build output where they sit under a root's `target` (a disposable test runtime), and `store#Root`
refuses a location that is build output of a root holding it, for every tier. Differences: a conversation's end is its
archive (moqui-llm has no delete); a run in the image works on a copy, never the tree, and its output is its log.
Checked: dev-aide lib (`sign_in_keys`, `repository_pages`, `copy_tree`, `image_refusal`, the watchdog, the engines'
sockets; the opt-in real-engine run on Docker and rootless Podman: no `.git` or ignored file copied, a step writing
`.git/hooks`, through a link to `/` or renaming a nested repository leaves the tree as it was), moqui-core `user_keys`,
moqui-git `ci::driver`, `assist::the_drawer_calls_over_http_on_postgres`, `devaide_group` (the keys scoped and taken
only where declared, a cookie from a scoped key's request opening nothing, Remove ending each key, the archived and
deleted sessions' worktrees, the sweep), `DevAide.spec.js`.

**New components, rebuild and DbForm conversion (P10b), built** (Nov 25, 2026; 1f934f29f, 016f8e79a, a6082e23a,
15680c794, bdf238635, 0833b59b9, e39a8adba). Template kinds: `runtime/components/dev/template/kinds/<kind>` for data
only (`data/10-seed` and `data/30-demo`), native (`Cargo.toml` with its own `[workspace]`, `src/` with
`submit_component!` and a `type="rust"` service granted by `@package@\.@Class@Services\..*`, linked by `./moq build`,
and Home noting the rebuild), theme (a `ScreenTheme` of the `/qapps` shell, its style sheet served by its
`MoquiConf.xml`), skill pack (a skill, a suggested prompt, retrieval cases) and dev tool (mock services and a test data
screen, `purpose="dev"`, always in `runtime/components/dev`), besides the App's parts; `./moq component-create --kind`
and `create#Component`'s `kind` make them the same way, compared file for file for every kind and part, and each
kind's own specs pass on a component made from it. `--git-remote` and `gitRemote` (also `create#SiteComponent`'s)
start the repository with that remote as origin, both checked against the same four forms (`REMOTE_FORMS`,
`TEMPLATE_REMOTE_FORMS`): https with no user part, http only to `127.0.0.1` or `[::1]`, `ssh://` or `git://`, or
`user@host:path`, never a credential, a local path, `file:` or `<transport>::`. A name whose package is the first
segment of another component's service directory or entity package, and a theme named as a webroot path, are refused
both ways. Rebuild: `rebuild#Server` (`src/rebuild.rs`, the full tier, audited `DAA_BUILD`) opens a host session of
the Terminal typed with `exec ./moq build` and the package's flag, so the session's end is the build's; `get#Rebuild`
says whether it is offered (where the runtime has `moq` beside it, on Unix only, since host sessions are) and follows
the user's last one; Home's and the Workspace's restart banners have Rebuild, say how it ended, and keep Restart.
Convert to site extension: Customizations lists the DbForms that change a screen form (`modifyXmlScreenForm`), each
with Convert; `get#DbFormConversion` shows the diff of the site's `screen-extend` form merge (built by
`moqui_core::screen::db_form_xml`), the rows that go and what is not carried, with a digest of the file, the text and
every field of every row; `convert#DbForm` (the full tier, the user's entity authorization, the DbForm's row locked)
deletes the rows and writes the file through the save pipeline in one transaction, audited `DAA_CONVERT`. Differences:
Accept on the dialog stands for the change set approval the plan named; a dated DbForm, one with responses or one that
changes no screen form is refused, and a delete other rows refuse comes back naming the DbForm. Checked: the
template's both-ways test for every kind, `Rebuild.spec.js`, `DbFormConvert.spec.js`, the host's integration test of a
conversion (the form rendered as before; a failed file write keeps the rows).

**Three-way data load and hosted roots (P10c), built** (Nov 25, 2026; 52b640ab5, e4692118a, a361f9868, 22810fc6e,
97e2545a9, 133f00f9d, 08b4befae). Load the changed records compares each record by entity and primary key in the base
(the text the last load of the file committed, a `DevDataLoadBaseline` row per root and file, else `HEAD`'s), the file
and the database (`src/data_load.rs`): unchanged, no write; changed or added with the database still the base's (or
no row), written; the database already the file's, applied; changed in both, or added where the database has another,
a conflict settled by Keep database or Take file; removed from the file, deleted only when chosen. `plan#DataLoad`
answers the plan with the fields that differ, shown before Load; `load#ChangedRecords` takes the choices and the
plan's `baseHash` and `fileHash` (checked again in its one ForceNew transaction), writes through `store#<entity>` (so
its SECA rules run), deletes the base's last record first, and moves the baseline only after the commit, not over an
element that did not read or a record passed over, nor over an unchosen removal or differing record. The baseline keeps
its load's time zone (`DevDataLoadBaseline.timeZone`, read in `l10n::with_time_zone`). A password or encrypted field is
never compared (a change to one alone is not picked up), and a record of an entity `export#Records` refuses the caller
only differs from its base; `check#DataFile` is a restricted check, an entity refused the caller not checked at all.
The terminal's data file menu has Load the changed records when nothing needs a choice. Hosted roots (§4.10): a
`DevAideRoot` of `rootKind` `hosted` (`gitRepositoryId`, `gitBranch`, `hostedByUserId`; id `hosted-<rootId>`,
location `git://<repositoryId>/<branch>`), read through `get#GitTree` and `get#GitBlob` as the user; Save
(`save#File`, its message asked, "Edit <path>" filled in) is `commit#GitFiles` as the user to the branch with the
root's task trailer and the blob the file was opened at, so the update right and the branch rules refuse it as a push,
and a branch moved past the file answers a conflict with its text for Compare; `create#File`, `create#Directory` (a
`.gitkeep`), `rename#Path` and `delete#Path` (a folder read whole at one commit, at most 2,000 paths) are each one
commit. `Context::resolve` refuses every path of a hosted root, so nothing else reaches the file system through it;
nothing is loaded or run; status, staging, stash, hunks and Replace across files are off. A hosted root is hidden,
everywhere, from a user who may not view its repository (`Context::of`). Repositories has Add hosted root
(`get#HostedRepositories`, the repositories the user may update) and Remove (`delete#HostedRoot`). Differences: the
base is per root and file, not per file and user (`loadedByUserId` names who loaded it); a record is a conflict when
the database changed it or deleted its row; `HostedRootServices` is a services file of its own. Checked:
`cargo test -p dev-aide --lib data_load hosted`, `moqui test dev-aide --spec DataLoad --spec HostedRoot` (across
`America/New_York` and `Asia/Tokyo`, a sensitive field right and wrong, an unchosen removal, an outsider's lists, the
2,000-path cap), moqui-core `l10n::tests::a_held_time_zone`, `devaide::an_entity_save_relinks_and_adds_its_column`.

**Sim and the composer (P10a), built** (Nov 25, 2026; ba99d00e5, ae5b97691, 1e1051958, b951c114d, b655c3d06,
cf13265c3, a98a93356, 6f272d86b, 4c9aa0a65). F14 for services: `ServiceOverlay::build` parses an overlay's service
files into definitions as a reload would (over a clone of the registry) and keeps the other files' texts (`.js`
scripts) by location; `overlay::with` holds it on one thread, where `define::find` and `read_module` take it first,
so the service tried, one the text defines anew and the services it calls in those files run as the text has them.
`try#Service` in the sim takes `files` (the Workspace's unsaved buffers) and `preview` (`buffer:<id>`,
`approval:<id>`), at the extend tier, never for a real run (`try_overlay.rs`); `get#ServiceView` takes `files` too;
the agent's `try_service` takes `changeSet` (one of the user's) or `files`, read through the session's worktree. While
an overlay holds the thread a screen keeps nothing built under it (forms, units, templates, lookups), and a buffer may
neither define a Rust or native service anew nor change one's type or function. The trace: `script::traced` runs each
actions block as a traced script (`options.trace`, `__moquiTrace`), answering each element's count, the values it set
(at most 200 characters, secret names and an entity's encrypted fields hidden, bounded before they convert) and the
element that failed, by source position; untraced output is byte for byte as before. ECA rules' actions run named
after their place in the rules file, so a trace and an error name a rule's actions. The composer marks its blocks run
(the count, the values on hover), not run or failed, and the Try panel names the failing block; a trace needs the
extend tier. ECA rules against recorded contexts (`eca_specs.rs`): `save#RuleFixture` keeps a context as
`test/fixtures/<name>.json` of the rules file's component or the site's, `list#RuleFixtures` lists them (through
`Context::resolve`), `try#Rule` runs a rule's trigger (a SECA's service call, an EECA's entity operation) in the sim,
traced, marking the rule's actions, and `save#RuleSpec` appends a feature into `test/<RulesFile>.spec.js` that runs the
trigger with the fixture and checks its messages and rows, by the service writer's helpers, the rows as JSON string
literals so a hostile value stays text; a gitECA rule's feature checks its condition alone (the testkit replays no
push), and an EmECA rule has none; a trigger the sim cannot hold is refused. An EECA reload reads a component's
`entity/` directory that appeared since the start (found by these specs). Differences: the screen view's Actions
panel has no Try, and so no marks: a screen's actions run inside a render, and a Try would be that render in the sim,
later; a `type="script"` service at an XML Actions file is not run by the runtime at all, so the overlay holds `.js`
texts only. Checked: moqui-core `script::trace` and `service::overlay`, `screen::tests::forms`, `ServiceWriter.spec.js`
(13), `DevAideService.page.js`, `eca_specs_tests`, `devaide::a_rules_fixture_becomes_a_spec_that_passes`, the agent
replays (6 of 6, two new tasks).

**Index performance** (Nov 25 and 26, 2026; 3b3f11874, eeb5440e7; the batched writes merged in 1880438e4, the parallel
ones in fe9195828): an artifact group's pattern runs only on the names of its kind that start with its literal prefix
(`CompiledRegex` gives it), sorted once per expansion: the group expansion went from 6 s to 0.2 s in a debug build with
the add-ons. A test snapshot's key has the index's extraction version (`EXTRACT_VERSION`), so a bump no longer restores
a stale snapshot that every spec server reads again.

The index's writes are batched through `EntityFacade::create_values` (41ec1d80b, 009e7177a, 67c5d12fa, dc29162e1,
fa0153eec, 7f01e2132, cbba8abe8, a9b554e3e; moqui-entity `entity/value/create_values.rs`): the values of one entity in
multi-row `INSERT ... VALUES` statements of up to 100 rows and 2,000 binds on Postgres, MySQL and SQLite (one row a
statement on any other), each row as `create` would insert it (field defaults, type conversion, the primary and foreign
keys, sealing and audit), a statement's rows under one look-up of the entity. The entity is resolved to its full name
first, so its ECA rules, authorization, the data feed, the caches and the lock notes see that name and not the caller's
short one; a statement's rows are checked before any is sealed or audited, outside the create frame as `create` checks
them; a row that needs a write of its own (an entity ECA rule on create, a sim, a transaction cache, dummy foreign keys)
goes through `create_value`. A batch deletes the rows of the files it replaces with one find per entity and writes each
entity's rows of all its files at once; of an id two files of a batch define, the later file's row is written; a batch
that fails is written again file by file, and a failing file is logged and skipped (the test fault point
`FAIL_FILE_WRITE`). A build reads the artifact ids again only after a write moved the index's generation or the file
rows' hashes changed (another server on the database), not on every build (294k rows, about 2.8 s).

A build's batches are then written on several connections at once (7fd31ad9d, 12a1c1db6, 0926f7662): up to
`dev-reload@index-writers` (3), at most one more than the pool's spare connections (what the request and service workers
leave, `moqui_core::service::spare_connections`) and at least one, read at each write. Each writer is a framework thread
with an execution context of its own (authorization off, the fence lifted), and each batch a force-new transaction. A
pass before the writes (`WritePlan`) keeps the later file's row of an id two changed files define, so two batches never
write one id; a file that takes an id from another changed file is written after the others, and an id whose owning file
failed is written from the other file once the batches are in. Measured with the add-ons in a debug build on a fresh
database: the first build about 39 s with a row to a statement, 18 s batched, and "Artifact index built in" 17.0 s to
10.5 s with three writers; `ArtifactBrowser.spec.js` 18.2 s to 11.7 s, under the 15 s rule. Differences: no multi-row
insert on H2, on which the framework runs no profile. Checked: moqui-entity `create_values_tests` (by a short name the
create ECA rule runs, a deny on the full name refuses, dummy foreign keys find an earlier row of the call), the index's
tests of a failing batch, an id two files of a batch define, an owner that fails and an id moved between files.

**Hosted roots' speed** (Nov 26, 2026; dfd9242cf, 63f981991, 0926f7662; merged in fe9195828): with the add-ons a commit
of 2,001 files to a hosted root took 10 s and the folder delete's listing 14 s, as Postgres read each `GitObject`
through the delta base foreign key's index, filtering the repository's objects (the table analyzed while the demo
repositories were its only rows). An object is now read by its primary key (one id an equality, with `repositoryId`),
and no index but the primary key leads with `repositoryId`: `GIT_OBJ_TYPE` (objectType, repositoryId, objectId) serves
the commit scan. The `DeltaBase` relationship is `one-nofk`, by the user's decision, since its foreign key's index would
have to lead with `repositoryId` (MySQL needs the referenced key's order), and `gc#GitRepositories` keeps the base of
every delta it keeps; its index `GIT_OBJ_DELTA_BASE` is dropped too, as nothing reads an object by `deltaBaseId`. A
database made before keeps its old indexes. The most files a hosted root's folder delete removes in its commit is the
conf's `dev-aide@hosted-max-deleted` (2,000), and `HostedRoot.spec.js` sets it to 20 and deletes a folder of 21 files
(0.05 s, from 25 to 36 s with the add-ons). With this and the index's writes every dev-aide spec runs under 15 s with
the add-ons. Checked: moqui-git `tests::an_object_is_read_by_its_primary_key`, `HostedRoot.spec.js`.

**Keymaps, legacy modes, co-editing and a TypeScript checker (P10d), built** (Nov 25 and 26, 2026; merged in 7bebf0254:
1aa004b84, 082d00d7d, 447010edc, ad84a037a, d7762650d, 55f457624, 3c9ea8dc5, 990be8f2d, f180ac93d, 265552fd0). The
testkit's `assert.deepEqual` keeps the pairs being compared, so one array met twice is no cycle, and the page specs'
JSON workaround is gone. The browser libraries: Yjs is its own library (`yjs/yjs.min.js`, with the awareness protocol)
out of Tiptap's, which reads it through esbuild alias shims, so a page has one copy; `codemirror/y-codemirror.min.js`
and `codemirror/vim.min.js` are built against the CodeMirror bundle, which exports its modules for them;
`codemirror/legacy-modes.min.js` holds the shell, Groovy, properties, TOML, Dockerfile and nginx modes, loaded the first
time such a file is shown (plain text until then); `typescript/` is TypeScript 6.0.3 (7.x is the native compiler, with
no JavaScript API).

Keymaps: `KEYMAPS` has `vscode`, VS Code's bindings where they differ from CodeMirror's, our own made from its commands
(Mod-L, a line above, a cursor above or below, the Mod-K chords, Mod-G, which is Ctrl-G on a Mac, Mod-H, F3, Mod-I,
Shift-Alt-Right, Alt-click), since `@replit/codemirror-vscode-keymap` 6.0.2 still carries no license text and is not
vendored; and `vim` (`@replit/codemirror-vim`, loaded when picked). A command the user rebound keeps only their keys;
Settings › Editor offers both.

F15, co-editing (`src/coedit.rs`, moqui-collab `src/text.rs`, `DevAideCoedit.js`): a text room per file,
`DevFile:<rootId>:<path>`, joined, changed and left through the same functions and socket frames as a wiki page's
document, seeded from the file's text (never from no text, so a clean tab never takes an empty one) and kept in memory
only, dropped with its last member. `get#CoeditAccess` answers a join as the user, in shared mode only, for a writer of
the file as Save allows it (the tier, the upstream lock, a read-only root), never a hosted, binary or too large file,
with the text and its hash. Each member's right is asked again each minute; one who may no longer write is told and
dropped, and a stale answer takes no update. A room is one server's: none of its frames go to the cluster, and a join is
refused (409) while the server has cluster peers. The bounds: an update at most `max-edit-bytes`, a room's state four
times that, `dev-aide@coedit-max-rooms` (20) rooms a user, and `dev-aide@coedit-max-total-bytes` (64 MiB) for every room
together, the user's rooms counted under the rooms' lock. A room's joined frame has a seed id, new each time it is
seeded, and the hash of the file it was seeded from (a tab that read another version is told); the provider (`rejoin:
false`) joins again with the same document after an error only while the seed is its first join's, else starts a new
session with a new document, three times a socket, so a room seeded again never merges an old copy; a 403 ends the
session for good. The awareness filter: the provider applies of a peer's awareness frame only the sender's own entry,
and builds each remote user anew from the peer frame's name and a `#rrggbb` color, reading only those fields, so no peer
forges another's caret or brings a claimed name or a style (a JSON `__proto__` key included); a whiteboard's presence
filter likewise takes only a peer's pointer (finite x and y, a tool), button and selected ids. Save stays each user's,
by hash (`DevSaved` names it), and a co-edited tab takes a save in its room as its new base. Undo and redo of a shared
text are Yjs': the Workspace's, a rebound key and Vim's `u`, Ctrl-R, `:undo` and `:redo`.

The TypeScript checker (question 10; `DevAideTsWorker.js`, `DevAideTypes.js`, `src/types.rs`): the framework takes no
TypeScript for scripts, so the check is the browser's. A worker runs the compiler with `checkJs` over the ES2023
declarations and the project's `moqui types` files that `get#TypeDeclarations` answers (moqui-host, moqui-globals,
entities, services and tools, made at most once a minute and sent again only when their hash changed, asked again during
checks at most once a minute), on a JavaScript file under a component's `script/`, wrapped as `file_function` runs it.
Syntax errors are errors, type errors warnings, and a name from the context information, in the editor's lint and
Problems. It is off by default (the editor setting `typeCheck`), loads nothing until the first script tab with it on
(the compiler is 3.6 MB), and its worker ends after five minutes unused. Differences: co-editing is one server's, not a
cluster's; the checker takes script files only, not the inline scripts of XML, and gives no completion. Checked:
moqui-collab `text_tests` (authorization, seeding, convergence, the bounds, the recheck), `CoeditAccess.spec.js`,
`DevAideCoedit.page.js` (two tabs on one fake room), `DevAideTypes.page.js` (a type error on the real compiler in a
worker), the license test.

**The last gaps** (Nov 26, 2026; merged in e4283a591: e5048186e, 6d0a4defa, ef77f04a9, ae278ce1c, bcf7a3e55; mr-boss
98ae0a85). `moqui help lsp` names rename and code actions. Extend in my-site (D17, P9;
`crates/moqui-host/src/lsp_extend.rs`): on the local index, with `dev-aide@site-component` in the conf and upstream
edits not allowed, an open file of an upstream component whose text differs from git's `HEAD` gets the `upstream.edit`
diagnostic, at each element the edit added. Where the whole edit is fields added to an entity or an `extend-entity`, a
field added to a `form-single` (with its layout ref) or a column to a `form-list`, the code action "Extend in <site>"
answers one `WorkspaceEdit` that puts the upstream file back as committed (`HEAD`'s bytes and line endings) and writes
an `extend-entity` in the site's entity file, or a form merge in the site's `screen-extend` with `after=`, placed as the
entity modeler and the screen builder place them. It is offered only to a client whose edits take `documentChanges` with
a create, and a created file is never written over; anything else in the change offers nothing, and under `--server`
there is no Extend. Git reads (`moqui_lib::git_read`): every dev-aide read command (status, show, diff, ls-files, log,
blame, the data load's and the local run's), `moqui lsp`'s read at `HEAD`, `moqui check`'s reads and the deploy's reads
of a clone run with no lazy fetch (`GIT_NO_LAZY_FETCH`, and every transport refused by name, for a git before 2.44), no
`core.fsmonitor` and no hooks, and (but for `moqui check`, a pre-commit hook) no inherited `GIT_DIR` and its kin, so
opening a file of a partial clone never runs its promisor remote's `ext::` command; writes and network commands keep the
repository's config. Task apps: Settings › Task apps adds and removes a `DevAideTaskApp` (now with `createdByUserId`).
`store#TaskApp` is the extend tier's, its paths checked as an offered app's are (`moqui_lib::string::local_path`: one
leading `/`, no backslash, white space or control character, with `{projectId}` or `{taskId}`); a row that replaces a
conf task app or has a base URL is the full tier's, and a row is changed or removed only by who added it or the full
tier. Open links carry `rel="noopener noreferrer"`. Projects' pages in the hosting offer: the offer's page templates may
name `{repositoryId}`, and IronStone Projects' Code (mr-boss) offers its pages for the repositories the framework's
hosting keeps, so Open on the server shows for them where mr-boss is loaded; every such link is labelled "Open on the
server". Checked: `lsp_tests` (a committed scratch repository; a planted promisor remote whose `ext::` command must not
run), moqui-lib `git_read_tests`, the dev-aide's `git_cli_tests`, `TaskApps.spec.js`, `GroupServers.spec.js`.

**Browser smokes** (Nov 25, 2026; 84e333ff4, with 0c7dec886 and 26a16bf00): three acceptance smokes in
`gate3_browser.rs`, each run alone: `a_group_server_merge_request_is_opened_reviewed_and_checked_in_chromium` (Connect
with a pasted token, a branch pushed and a merge request opened from the push's offer, Review with a reviewer's thread
on its line, a reply the server then has, a comment on another line, a failed status chip opening the commit's checks;
10.9 s), `an_assist_session_worktree_is_made_saved_in_and_ends_with_its_conversation_in_chromium` (a worktree from
Sessions with its note and banner, a file saved and committed there with the main tree and the running service
unchanged, the conversation archived from History removing the clean worktree; 7.4 s) and
`the_workspace_editor_features_save_replace_load_and_commit_in_chromium` (Add child saved nested, a `.qvue` tab's Text
.xml saved, Replace with one previewed file left out, Load the changed records with a conflict settled by Take file, a
hosted root's Save committed with its message; 16.5 s). They found two bugs, fixed: the commit's Checks dialog was
made before `DevAideGit.js` loaded, so a check chip opened nothing (now made once it has), and a `\'` in the Checks
dialog's and the ECA view's templates ended a string, so neither compiled; `DevAideTemplates.page.js` now compiles
every Dev AIDE component's template in the page.

**Remaining** (Nov 25, 2026): every open item of the records above and of §19 to §21, one a line, grouped by area;
the finishing work, P10 included, was begun Nov 25. Each line is struck, with the date, when a record above says it
is built; an item decided against says so.

*Small leftovers*
- ~~`DEV_AIDE_PUBLISH_BRANCH` as an enumerated preference key, so the System User screen offers it (P2, §16).~~ (built
  Nov 25, 2026)
- ~~The Workspace asks the shell to start with its app drawer closed (P2, §4.3, F12).~~ (built Nov 25, 2026)
- ~~Unsaved text in IndexedDB behind the same small API, with the `localStorage` drafts moved over once (P2, §5.2).~~
  (built Nov 25, 2026)
- ~~Connect's provider choice: Settings › Group servers lists the server's providers and passes `authFlowId` (P11).~~
  (built Nov 25, 2026)
- ~~The offer's task app set by Connect, as it sets the task source (P11).~~ (built Nov 25, 2026)
- ~~A merge request from a fork in the Merge requests form (`sourceRepositoryId`) (P11).~~ (built Nov 25, 2026)
- ~~The hosted repository's open issues in the task panel, through the offer's `tasks.issuePath` (§21.6, P11).~~ (built
  Nov 25, 2026)
- ~~Use in commit writes `Fixes #n` where issues have numbers, else the key (§21.6).~~ (built Nov 25, 2026)
- ~~Quick create files an issue in the repository's tracker, and Branch names a branch from an issue (§21.6).~~ (built
  Nov 25, 2026)
- ~~The projects linked to the repository first in the task panel (§21.3, P8).~~ (built Nov 25, 2026)

*Editor, agent and hosting gaps*
- ~~Nested service parameters in the browser's service view: Add child, Edit and Remove by the parameter's path (D14).~~
  (built Nov 25, 2026)
- ~~A `.qvue` tab with its XML: Design renders the unsaved sibling XML too, and one tab holds both files (P9).~~ (built
  Nov 25, 2026)
- ~~A gitECA rule's condition tried against a push from the push log, `GitUpdate` (§10, P7).~~ (built Nov 25, 2026)
- ~~A conversation's worktree removed when the conversation ends, if clean, else kept with a notice (P13).~~ (built Nov
  25, 2026)
- ~~Run locally in the job's image when Docker or Podman is there (question 20, P13).~~ (built Nov 25, 2026)
- ~~Scoped connection keys: a `tasks` scope, the app sign-in keeping `git`, `tasks` and `gateway` keys in place of the
  account's, the routes that take each, and Remove revoking all three (question 18).~~ (built Nov 25, 2026; for a server
  whose application is Smithy the account key is kept as `appKey`, below)
- ~~"Open on the server" for a file, a commit and a branch; only merge requests, statuses and remotes have it (§21.3).~~
  (built Nov 25, 2026)

*Index gaps, LSP rename and code actions*
- ~~A view entity's `alias-all` aliases, and an alias's key and type (§7.1).~~ (built Nov 25, 2026)
- ~~A parameter declared before `auto-parameters` merged in Moqui's order (§7.1).~~ (built Nov 25, 2026)
- ~~REST methods bound to their service's parameters (§7.1, P3).~~ (built Nov 25, 2026)
- ~~Artifact groups' members, their patterns resolved to the artifacts (§7.1, P3).~~ (built Nov 25, 2026)
- ~~`moqui lsp` rename through the index's references, refused where a reference is unresolved or upstream (P9).~~
  (built Nov 25, 2026)
- ~~`moqui lsp` code actions from the check rules that know a fix, and the coding-agent skill updated (P9).~~ (built Nov
  25, 2026)

*Tests*
- ~~The restart's re-exec: a new pid answers after `restart#Server` (§19).~~ (built Nov 25, 2026)
- ~~A page test of the change-set card's artifact summary from a patch (§19).~~ (built Nov 25, 2026)
- ~~A pty test of `open#TerminalSession` `input` (P13).~~ (built Nov 25, 2026)
- ~~A header-login test that the hosting tool's writes are refused (P13).~~ (built Nov 25, 2026)
- ~~An index fault hook, and the test that a failed expansion write is written again at the next update (§19).~~ (built
  Nov 25, 2026)
- ~~The dev-aide's `confine::`, `vcs::` and `git::` tests in `.github/workflows/windows.yml` (P1a, §19).~~ (built Nov
  25, 2026; its first run is below)
- ~~A browser smoke of group servers: Connect, a merge request, a review thread in the merge view with a reply (P11,
  P12).~~ (built Nov 25, 2026)
- ~~A browser smoke of an agent session in a worktree (P13).~~ (built Nov 25, 2026)

*Sim and the composer (P10)*
- ~~F14 for services: Try and `try_service` run the service as the tab's unsaved buffer or a proposal defines it.~~
  (built Nov 25, 2026)
- ~~A trace of a Try on the composer's blocks: run, not run or failed, with counts and values.~~ (built Nov 25, 2026)
- ~~ECA rules against recorded contexts, saved as fixtures, with Save as spec on a rule.~~ (built Nov 25, 2026)

*New components, rebuild, DbForm conversion (P10)*
- ~~The template's data only, native, theme, skill pack and dev tool kinds, each tested both ways (§12).~~ (built Nov
  25, 2026)
- ~~An optional remote when a component is created (§12).~~ (built Nov 25, 2026)
- ~~Rebuild from the app: `rebuild#Server` in a host session, then Restart (§6.5).~~ (built Nov 25, 2026)
- ~~Convert to site extension for a DbForm row on Customizations, one way (§7.2, question 16).~~ (built Nov 25, 2026)

*Three-way data load and hosted roots (P10)*
- ~~The three-way data load for Load the changed records, with a baseline per file and user (§12).~~ (built Nov 25,
  2026, the baseline per root and file)
- ~~Hosted roots: a hosted repository at a branch, each Save a commit through the hosting services (§4.10).~~ (built Nov
  25, 2026)

*Co-editing and a TypeScript checker (P10)*
- ~~F15: Yjs in its own library with `y-codemirror.next`, a text room per root and file on the `moqui-collab` rooms.~~
  (built Nov 26, 2026, one server's)
- ~~A TypeScript checker in a browser worker over the project's `moqui types` declarations (question 10).~~ (built Nov
  26, 2026, for script files)

*The editor*
- ~~Editor settings: font size, keymap, wrap, tab size and whitespace (`DEV_AIDE_EDITOR`, §5.1, §16).~~ (built Nov 25,
  2026)
- ~~`keymap` rows a user rebinds: Go to file, Go to artifact, Search in files and Save (§3.5).~~ (built Nov 25, 2026, as
  `moqui.keymap` actions the `KEYMAP` preference rebinds)
- ~~A Vim keymap (§5.1).~~ (built Nov 26, 2026, with a VS Code keymap of our own)
- ~~A second bundle of legacy language modes for the other languages (§5.1).~~ (built Nov 26, 2026: shell, Groovy,
  properties, TOML, Dockerfile and nginx)
- ~~Replace across files; Search in files has no replace service (§4.3).~~ (built Nov 25, 2026)

*Open after the finishing work* (Nov 26, 2026; in Remaining-Work and Future-Plans since the archive)
- An `auto-parameters` inside a `<parameter>` (a Map's fields from an entity), which the runtime does not expand: a
  Java functionality gap (Remaining-Work's Java functionality section).
- ~~`ArtifactBrowser.spec.js` takes about 19 s with the add-ons and a fresh database, over the 15 s rule.~~ (11.7 s
  since Nov 26, 2026: "Index performance" above)
- ~~The index's writes batched through `EntityFacade::create_values` (built on a branch, not merged; "Index
  performance" above).~~ (built Nov 26, 2026)
- A Try of a screen's actions from the screen view's Actions panel: a render in the sim with a trace, not a service
  call.
- ~~The quick fix "Extend in my-site" for an in-place edit of an upstream component (P9's code actions have only the
  unknown-name fixes).~~ (built Nov 26, 2026, for added fields and columns: "The last gaps" above)
- Whether Smithy takes the scoped keys, so Connect keeps no account key (`appKey`) for a Smithy server: the user's
  decision, under PASS's device-key rule (mr-pass design-smithy §5.5).
- ~~`moqui lsp`'s help (`crates/moqui-host/src/usage.rs`) names neither rename nor code actions.~~ (built Nov 26, 2026)
- Co-editing across a cluster: a file's room is one server's, and a join is refused while the server has cluster
  peers.
- The TypeScript checker for the inline scripts of XML (`<script>` in actions), and completion from its declarations.
- Hosted roots in the terminal twin: its Workspace saves a hosted root's file as a commit named "Edit <path>", with no
  message asked and none of the browser's hosted-root details.
- Records with no whole primary key in Load the changed records: not compared or written (Load this file loads them).

*Decided against* (Nov 25, 2026)
- The WASM build of `xml_edit` for the views (§5.2): decided; P5 made the server's outline (`get#XmlOutline`,
  `apply#XmlOps`) the one parser of what a view edits.
- "Customize this screen" in the shell's page menu (D18, F12): decided; the shell has no page menu, and the Assist
  drawer's header holds it (P4).
- A `screen-xml` preview that shows "would post" for a write, with its own time limit and tarpit count (question 9,
  §13.5): decided; P4 refuses the write under the read fence instead.

*Checks not run (in Testing-Needed since the archive)*
- The dev agent's live-model run, `--agents --llm-profile`, which costs API spend (P4, §19).
- A job's log and failed tests against a real CI run (P12).
- The first Windows run of the dev-aide's tests, which `windows.yml` runs since Nov 25, 2026, at the next push.
- Smithy's side of P11, checked by its REST contract only.
- The terminal twins walked by hand ([ui-review-dev-aide-authoring](../ui-review-dev-aide-authoring.md)).
- The desktop shell's library list with Yjs first (`libs.txt`), by `./moq test-clients desktop`.
- `create_values`' multi-row inserts against a live MySQL server.
- Co-editing in two browsers on one shared dev server (the page test runs two tabs on a fake room).

---

## 19. Tests

- **Framework, Rust**: discovery by purpose; each reload kind, including a failing file; the service registry rebuild;
  the `screen-extend` merges of F16 (prepend and append, a field into a layout, a column after another, two
  components' order); the restart re-exec; the model swap under concurrent finds (when F5 lands); the lossless XML
  vectors; the digest of every XSD; the reference rules on fixture files; the index's references, origins and
  extension anchors, its per-file replacement after a reload, and that a restart keeps it; the screen paths
  (`index::extract::tests`: items, directories, mounts, `no-sub-path`, `allow-extra-path`, modes, sparse search); a
  project's index with its components' conf mounts (`index::tests`); the expansions (`index::derive_tests`:
  `auto-parameters` and `implements` merged as Moqui merges them, `auto-fields` and `extends` with their bindings, a
  declared field with no widget, a path form bound to each service by its field-maps, a link to a `get` and a form to a
  `post` transition, a directory subscreen before a transition of its name, a service defined twice, the field order
  of an entity read again, readers of an entity by its short name, and `reference.required`); on a running server
  (`it::devaide::the_index_follows_reloads_and_extensions`: a conf reload's mount and a `SubscreensItem` row resolving
  `/apps/...` at once with no build, `allow-extra-path` turned on and off, a directory subscreen added beside a
  transition, two forms of a screen posting to one path; `it::devaide::the_index_rows_derive_entity_auto_services`: an
  entity's new field reaching a service's `auto-parameters` and a form's `auto-fields-service` in other files).
  Not tested: an expansion's write failing and written again at the next update, which needs a fault hook. Tested
  since Nov 25, 2026 (a `cfg(test)` failure point in `write_expanded`, §18).
- **Client, in the page** (`moqui test-client runtime/components/dev/dev-aide --offline`, headless Chromium; node is not
  a test dependency): the `xml-op` client (and the WASM module when built) against the vectors; the outline is the
  server's (`get#XmlOutline`, P5); the browser's layout; the composer's sentence table against the digest; the `.qvue`
  scan against the vectors the server's stamps are held to; the change set review's merge; the card's artifact summary
  from a patch.
- **dev-aide specs** (`moqui test dev-aide`): confinement (traversal, symlinks, `.git/`), the tiers (an extend user
  refused an upstream write and a destructive DDL, allowed an `extend-entity`), saves with a stale base, audit rows,
  git operations on scratch repositories with git isolated from the desktop (author and committer identities), Try in
  sim, Save as spec, a Picklist's seed rows.
- **Chromium smokes** in the `gate3_browser.rs` style, as §18 names them: acceptance tests
  ([Build-Test](../../docs/Build-Test.md#the-two-suites)), run when one is added or changed and by `./moq accept-all`;
  no screenshots.
- **Agents**: the evaluation tasks of P4 on recordings (`moqui test dev-aide --agents`, as built with
  `--replay runtime/components/dev/dev-aide/test/agent/replay`); the same with a live model
  (`--llm-profile`, a key from the environment; nightly and before P4 closes; scored by `moqui check` clean, the spec passed
  and the diff confined to the expected files, against a pass rate; passing runs recorded into the replay set), since
  the Assist runtime has only ever run against hand-authored recordings; and the MCP tools over HTTP
  (`it::mcp::the_dev_tools_over_mcp`, rather than the Python SDK script).
- **Platforms**: the path confinement and the git layer's specs run on Windows in CI from P1a. As built (Nov 25,
  2026): the Windows CI is `.github/workflows/windows.yml`, which runs `cargo lint` (so `cfg(windows)` code compiles)
  and `cargo test -p moqui-host --lib test_cmd::` only; the dev-aide's `confine::`, `vcs::` and `git::` tests have not
  run on Windows. `ci.xml`'s jobs are Linux only (§18, "Review after P9"). Since Nov 25, 2026 `windows.yml` runs
  them too (`cargo test -p dev-aide --lib -- confine:: vcs:: git::`), from the next push (§18).

---

## 20. Risks and open questions

1. **Eval in development.** Phase 11 decided against a web eval endpoint even in development. The dev-aide is code
   execution on dev instances by design (D15), and Try's snippet is close to a console. Proposed: accept it for dev
   purpose with `DEV_AIDE`, keep no separate console endpoint, and run snippets in sim by default.
   - Answered Oct 24, 2026: yes. It is the main exception to the rule that no code comes in and runs on the server. It
     is mostly a sandboxing concern, and as the sandboxing improves and earns confidence the rule will likely be relaxed
     for particular things in particular contexts (D15, §15).
2. **The entity model swap** (F5) touches about 20 places that borrow the model and some 30 signatures that take
   `&EntityModel`; a relink must keep finds in flight on the old model. Proposed: an `Arc` swap taken once per facade
   call; if it proves wide, the first version relinks only on the dev-aide's explicit save and says "restart for the
   rest".
   - Reviewed Oct 24, 2026: restart from the app (§6.5) is the first version for entity changes; F5 is staged to the
     modeler's phase (P5) and taken up when the restart proves tiresome in use.
3. **Tiptap for blocks** (D10) is unproven for nested, attribute-heavy trees; P7's spike decides, with SortableJS and a
   Vue tree as the fallback on the same operations.
   - Reviewed Oct 24, 2026: flipped. The Vue tree over SortableJS is the engine and Tiptap the time-boxed spike, both
     against the measures of §9.2 (D10).
4. **Where the dev-aide lives**: this repository (proposed: it moves with the framework's internals) or its own
   repository fetched with `./moq component-get`.
   - Answered Oct 24, 2026: this repository. `runtime/components/dev` is to the framework's dev components what
     components/base is to its others (more will come), and a component directory as `runtime/components/addon` is, for a
     user's own (D1, §3.1).
5. **Production binaries**: whether Maximal links the dev crates by default (proposed: no).
   - Answered Oct 24, 2026: Lite has neither git nor ssh, so a new Dev package becomes `./moq`'s default: Lite with git,
     ssh and the dev tools; `--lite` builds today's Lite (D16, §3.3).
   - Revised Nov 2, 2026 (d8d47e083): the Dev package is dropped and Maximal links the dev crates by default
     (`devtools`, `target/release/moqui`); a deployment that wants none builds Lite or Enterprise (D16, §3.3).
6. **Team dev servers**: several developers on one dev instance get conflicts by hash and Compare in the first version;
   co-editing waits for F15.
   - Decided Oct 24, 2026: a mode from the first version (D19): the author from the logged-in user, network commands
     behind an admin's token, presence and announced saves; one working tree with Compare on conflict; co-editing F15.
7. **Tasks**: whether `moqui-rest` against a team server is enough, or GitHub and Gitea issues are wanted as sources too.
   - Reviewed Oct 24, 2026: deferred with the panel to P8 (§14); the first version keeps the current task's trailer.
   - Reviewed Nov 11, 2026, with [Dogfood](../Dogfood.md): the project's own issues move from GitHub to work items on
     moqui.org, which a `moqui-rest` source reads (§21.6), so GitHub and Gitea sources are not planned.
8. **Git operations**: whether rebase, reset and force push belong in the first version (proposed: only
   `--force-with-lease` behind a confirm).
   - Reviewed Oct 24, 2026: none in the first version; `--force-with-lease` behind its confirm with the git-depth phase
     (P8).
9. **Agent previews**: `screen-xml` runs agent-written server actions under the read fence and a time limit as the user
   ∩ the agent; that reads what the agent's `data` tool can read already, but a preview's loop costs CPU until its
   limit. Proposed: the limit plus the AT_LLM tarpit's counts.
   - Answered Oct 24, 2026: agreed (§13.5).
10. **JavaScript types**: completion from the `ec` digest and names may be enough; a TypeScript worker over
    `moqui types` costs a few MB. Proposed: later and optional.
    - Answered Oct 24, 2026: later. The framework may take TypeScript for scripts generally, which would put the
      TypeScript tools in the binary; a checker would then be the server's, not a browser worker (§5.4).
11. **Scale**: the index for the corpus of §2 should be tens of MB; a much larger set of components needs measuring.
    - Answered Oct 24, 2026: how far it scales is to be tested, not assumed. The index lives in database tables shaped
      for what the app asks, so the bulk of the indexing, sorting and searching is the database's (D8, §7.1); P3
      measures the corpus and a synthetic one ten times its size.
12. **Platforms**: Windows paths, line endings and the git command's quirks need a pass before anyone uses it there.
    - Reviewed Oct 24, 2026: in P1a's check and CI, not later.
13. **IronStone Projects**: whether Projects adopts `m-file-tree`, `m-code-editor` and `m-diff-view` in its Code screens
    is its own plan's decision (`boss/plan/design-projects.md` §7); this plan only puts them in the framework.
    - Confirmed Oct 24, 2026: Projects' Code stays separate and different, with only the safe repository features; the
      two share what is underneath and stay independent (D7, §4.10).
14. **Anchors in upstream screens** (D17, F16). `screen-extend` needs named forms, containers, sections and
    transitions, and many upstream screens leave containers unnamed. F16's lint asks upstream authors to name them;
    whether the framework should also give stable generated names (by path and position, which an upgrade may move) is
    open. Proposed: names by lint, no generated anchors, and the builder's "nearest anchor is X".
    - Answered Oct 24, 2026: agreed, no generated anchors. Anchors, and extension points in general, are added to the
      base screen as an edit of the base screen; the builder offers "Add an anchor here" to users who may edit
      upstream (§11.2), and the `site-customizing` skill says the same (§13.1).
15. **Review before Publish on a shared server** (D18, D19). The extend tier's Publish pushes to the site's remote.
    Whether a shared server should publish to a branch per user and open a merge request on the hosting side (Projects,
    or any host) rather than to the shared branch is open. Proposed: a `publish-branch` setting per root, off by
    default, in P2.
    - Answered Oct 24, 2026: agreed; a publish branch is a safeguard worth knowing about. The automatic branch and
      merge request are off by default and enabled, or required, per user by an admin (a preference set on the User
      screen in System, not shown to the user) or per repository in its settings (§4.3, §16); in P2.
16. **DbForm and the site component.** Whether sites keep using DbForm for production-time form changes beside the
    site component's files, and whether "Convert to site extension" (§7.2) should also run the other way for a change
    that must reach production without a deploy. Proposed: both stay, the views show the origin, the converter is one
    way.
    - Answered Oct 24, 2026: agreed.
17. **Merging from the Workspace** (§21.4, D21). The server's page shows the branch rules, the required checks and the
    merge methods, and a merge is one click there. Proposed: the Dev AIDE links to it and does not merge.
    - Answered Nov 14, 2026, as proposed (P11 to P13): the Workspace opens, checks out and reviews merge requests and
      does not merge, and the `hosting` tool answers `not_offered` for approve and merge.
18. **The connection's token** (§21.2, §21.9). It is a login key of the user, with all of the user's rights on the
    group server. A token limited to git, tasks and the gateway would be safer on a shared dev-aide server. Proposed:
    later, with scoped tokens on the hosting side; until then a shared server's users each connect as themselves.
    - Partly answered. Nov 14, 2026 (P12, a49770031): keys have a scope (`UserLoginKey.scope`), and `gateway` is a
      key for the LLM gateway alone that Connect writes (`create#UserScopedKey`; nothing else takes it). Nov 16, 2026
      (85f2033be, SEC-PFS-61): `git`, an access token (`ACCESS_TOKEN_SCOPE`, `core/user/login.rs`), which git over
      HTTP and the git REST take. The connection itself still holds the account's login key from the app sign-in; a
      `tasks` scope, and the connection keeping scoped keys in place of the account's, are in the Remaining list
      (§18).
    - Answered Nov 25, 2026: a `tasks` scope, a REST resource's `key-scope`, and Connect keeping `git`, `tasks` and
      `gateway` keys in place of the account's, but the account key kept as `appKey` for a Smithy server, which takes
      only an installed app's device key (§18).
19. **Worktrees and live reload** (§21.8). A second working tree of a component cannot be loaded beside the first, so
    an agent's worktree is edited, checked and committed but not run live. Proposed: accept it; a session that needs
    the running server works in the main tree.
    - Answered Nov 14, 2026, as proposed (P13): a worktree is a root of its own, never loaded, and the Workspace's
      Sessions tab and a banner say so.
20. **Run locally** (§21.5) runs a job's steps on the developer's machine, not in the job's image. Proposed: say so on
    the run, and add a run in a local container when the `docker` driver of Dogfood F8 is there.
    - Answered Nov 14, 2026, as proposed (P13): the checks dialog says the run is not in the job's image. The run in a
      local container is in the Remaining list (§18).
    - Answered Nov 25, 2026: Run locally offers "in the job's image" where Docker or Podman answers, through
      moqui-git's CI driver, on a copy of the working tree's files deleted after (§18).

---

## 21. Dev AIDE with a group server

Nov 11, 2026 · Design, added with [Dogfood](../Dogfood.md). Built Nov 14, 2026: P11 to P13, whose records close this
section; what is left of it is in the Remaining list at the end of §18. The decisions are D20 to D22 (§0), the framework
changes F17 to F19 (§17), the phases P11 to P13 (§18) and the questions 17 to 20 (§20). This section is last so that
the numbers of the sections before it, which other documents cite, stay as they are.

### 21.1 The group server

A **group server** is a production instance that a team's dev instances share. It hosts the components' repositories,
the work items and the LLM gateway with the team's model keys. The guide is docs/Run-Deploy.md, "Dev instances with a
dev group server"; this plan had only the shared dev-aide server (D19), which is a dev instance and a client of the
group server as a laptop is. There are two kinds, and to the Dev AIDE they are one:

| | A team's group server | A public one |
| --- | --- | --- |
| Example | `team.example.com`, a dev shop's | moqui.org |
| Apps | BOSS Projects, with its Code screens | Smithy in mr-pass, and Projects for the maintainers |
| Accounts | internal | public accounts, and internal ones |
| Repositories | by `repositoryId`, linked to projects | by path, `group/repo`, with forks |
| Issues | work items | work items, shown publicly with numbers |

What the Dev AIDE has for it today, and what this section adds:

| The group server gives | Today | With §21 |
| --- | --- | --- |
| Repositories | `git` to its URL, with git's own credentials; `component-get` through a hand-written `myaddons.xml` | The connection writes the repository entry; a working tree knows its hosted repository (§21.3) |
| Merge requests and reviews | none: Publish names the branch to merge | Opened, listed, checked out and reviewed in the Workspace (§21.4) |
| Checks | none | Statuses, logs and failed tests; Run locally (§21.5) |
| Work items | a `moqui-rest` task source, set by hand | Made by the connection, with the repository's issues (§21.6) |
| The contributor agreement | none | A warning and Sign (§21.7) |
| The LLM gateway | the endpoint's properties, set by hand | Offered by the connection |
| Agents | the dev agent's `vcs` tool | A `hosting` tool, and worktrees (§21.8) |

Nothing of the group server itself is in the dev-aide (D22): it is production, and the dev-aide does not load there.

### 21.2 Connect

- **A connection** (D20) is a `DevAideServer` row: a label, the base URL, what the server offers (asked of it: F18),
  and the user's token, kept as the network git tokens are (`DevAideCredential`, encrypted, sent only to the host it
  was stored for). On a local instance it is the developer's; on a shared server each user has their own, and an admin
  may add one for the server's deploy token (§4.2, shared mode).
- **Signing in.** Connect opens the group server in the browser, the user signs in and confirms, and the dev instance
  gets a login key: the installed-app handoff the Desktop and Mobile apps use, with a loopback redirect (F17). Pasting
  an access token made on the server's Git access page works too, and works today. Since Nov 25, 2026 the app sign-in
  keeps a key for each of git, tasks and the gateway in place of the account's (question 18, §18).
- **What Connect sets**, each shown and confirmed:
  - the repository entry of `myaddons.xml` for the server's git URL, and whether it is the default repository;
  - the task source (`moqui-rest`) and the task app's paths (§14);
  - the model endpoint: the gateway's URL, the token and an alias, as the lines for `runtime/.env`;
  - git's credential for that host: git's own helpers by default (D5), or the stored token, as shared mode does.
- **Settings › Group servers** lists the connections with their state (reachable, the token valid, what is offered),
  Reconnect and Remove. Removing one removes what it set, after a confirm.
- A dev instance may connect to several servers: a team's and moqui.org.

### 21.3 The hosted repository of a working tree

P8 left this open: "a working tree knows no hosted repository id".

- A remote's URL that belongs to a connection (its `/git/` URL, its page URL, or its SSH host and port) is resolved
  on the server (F18): the repository's id and path, its default branch, the caller's rights (view, create, update,
  delete), whether it is a fork and of what, its merge request settings, and whether its agreement is on.
- It is kept on the root (`DevAideRoot`) and asked again on a fetch.
- It gives: the projects linked to the repository first in the task panel (P8's item); "Open on the server" for a
  file, a commit and a branch; and the push right known before a push, so the bar offers Push or Propose. The task
  panel's projects and Open on the server were built Nov 25, 2026 (see §18).

### 21.4 Merge requests

- **Opening one.** Publish and Push open a merge request when the publish branch says so (§4.3) or the branch rule
  requires one: the branch is pushed, and the request is made through the server's REST with a title from the commit,
  a description Assist drafts, and the current task. This is P2's "Not built yet" item.
- **Propose.** A user who may view and not push pushes `HEAD:refs/for/<branch>`, and the server opens the merge
  request (Dogfood F5). The bar shows Propose in place of Push.
- **Fork.** On Repositories and in the bar: the server makes the fork in the user's namespace, the Dev AIDE adds it as
  a remote and pushes there.
- **The list**, a tab of a root that has a hosted repository: mine, those asking for my review, and all open, each
  with its state, checks and approvals.
- **Check out.** `git fetch <remote> refs/merge-requests/<n>/head` into a local branch, in the main tree or in a
  worktree (§21.8).
- **Review.** The Changes of a merge request in the merge view (`m-diff-view`), with the server's threads on their
  lines; reply, resolve, a new comment on a line, and a review (approve, comment, request changes). When the merge
  request's branch is checked out, open threads mark the gutter of the editor. A comment is an EXTERNAL write, made on
  the server as the user.
- **Merging** stays on the server's page (question 17).

### 21.5 Checks

- **Statuses.** The combined state of a commit's statuses is a chip on each commit of Commits, on each branch of
  Branches, and in the bar for the upstream's head, from the status REST that exists. A chip opens the checks.
- **Runs.** A pipeline job's log shows in Output and follows a running job. The tests that failed are listed with
  their files and lines, which open in the editor as the Terminal's file and line links do. Re-run, for a user who may.
- **Run locally** runs one job's steps of the working tree's `ci.xml` in a host session of the Terminal
  ([Terminal-Fancy](Terminal-Fancy.md)), under that session's permission. It is the developer's machine, not the
  job's image (question 20). The run in the job's image was built Nov 25, 2026 (see §18).
- **`ci.xml`** is edited with the schema's completion and checked by `moqui check` (F19).

### 21.6 Issues

- The connection's task source lists the user's work items and, with §21.3, the open issues of the current
  repository.
- Use in commit writes `Fixes #12` where the repository's issues have numbers, or the work item's key.
- Quick create files an issue in the repository's tracker. Branch names a branch for it.
- Other sources are not planned (question 7).

### 21.7 The contributor agreement

For a repository whose agreement is on (docs/dev/Contributions.md; Dogfood §10):

- Changes and Commit warn when the commit's author has not signed, as the server reports it (F18).
- **Sign** opens the repository's `AUTHORS.md` with the line to add under both lists, and commits it alone, by the
  user. An agent has no tool for it: a person signs. The same signature can be made on the file's page on the server
  (Dogfood §10), with no clone.
- `moqui check --agreement` does the same check for a pre-commit hook and for coding agents in a terminal (F19).

### 21.8 Agents

- **The `hosting` tool** (§13.2), an add-on of the lazy catalog as `vcs` is. It reads merge requests, review threads,
  statuses, a job's log and failed tests, and an issue. It opens a merge request and writes comments, each an
  approval card. It never approves or merges.
- **What it is for**: "fix the failing check" (the log and the failed tests, then a change set through
  `propose_edit`) and "address the review" (the threads, then a change set and drafted replies).
- **Unsigned merge requests.** The tool gives the description of an unsigned merge request and refuses its diff and
  commits, as the server's tools do (Dogfood §10).
- **Worktrees.** An agent's session may work in a git worktree of a repository, on a branch of its own, so sessions
  do not share uncommitted changes ([Terminal-Fancy](Terminal-Fancy.md) §15 names it). The worktree shows as a
  temporary root, "worktree of X". It is not loaded (question 19): its files are checked by `moqui check` and
  committed, and merged or proposed from there.
- **Review agents on the server** are the hosting app's (D22).

### 21.9 Security

- The Dev AIDE calls the group server as the connected user, and the server decides everything: a right the user
  lacks there is not gained here.
- A connection's token is a login key with the user's rights (question 18). It is encrypted, never in an argv, and
  sent only to its host. Since Nov 25, 2026 it is scoped keys, but for a Smithy server's `appKey` (see §18).
- The extend tier (§3.4) opens merge requests for site components only, as its Publish pushes only there.
- A header login reads and never connects, writes or comments (§15).
- Comments, merge requests and forks made by an agent are EXTERNAL approvals in an interactive session.

### 21.10 Tests

- Specs with the instance as its own group server over loopback: the connection, the resolve, opening a merge
  request, push-to-review against a scratch hosted repository, threads and statuses read and written.
- The `hosting` tool's classes and refusals, and the tier's limits.
- A browser smoke for a review thread in the merge view, as P8's smokes are.
- Signing in through the browser handoff has its test with F17.



**P11, built** (Nov 14, 2026): F17 (`/sso/appLogin` takes any loopback redirect, `webapp-list/webapp[webroot]@app-loopback-redirect`, and
with no `authFlowId` the server's own login after a sign-out), F18 (`/rest/s1/moqui/hosting/offer|repository|agreement`;
`git-server offer-service` and `agreement-check-service`), Dogfood F9 (the hosting REST in `moqui.rest.xml`,
`org.moqui.git.GitRestServices`, merge requests and runs by number, `git-server rest-write-check-service` with
`GitKeptByApplication`). Dev AIDE: `DevAideServer`, `DevAideCredential.serverId`/`useForGit`, Settings › Group servers
(Connect by the app sign-in or a pasted token; the myaddons.xml repository, task source, gateway `.env` lines and git
credential it sets, which Remove takes back), the hosted repository on `DevAideRoot` with each user's rights in a
preference, the Merge requests tab with Check out, Propose (`refs/for/<branch>` with push options), Fork through the
application's REST, Push and Publish that open a merge request. A repository an application keeps (`keptBy`) goes
through that application's REST, the rest through the framework's. Differences: the framework REST has no fork (the
application's rule) and no threads (Mantle's); the rights are per user, not on the root; `myaddons.xml` and `.env` are
the full tier's and not on a shared server. Checked: `devaide_group` (the instance as its own group server), moqui-git
`service::rest`, `sso_app`, `dev-aide`, `GroupServers.spec.js`. Not built: the provider choice in Connect, a merge
request from a fork in the UI, the offer's task app, issues in the panel, a browser smoke; Smithy's side is checked
by its REST contract only. (All but Smithy's side built Nov 25, 2026, see §18.)

**P12, built** (Nov 14, 2026): review threads through the framework's REST (`git/{id}/mergeRequests/{n}/threads`,
`.../threads/{threadId}/resolve`: `find#ReviewThreads`, `create#ReviewComment`, `resolve#ReviewThread`, answered by
`git-server review-thread-service`, interface `handle#GitReviewThread`, an application's such as Mantle's; the offer's
`rest.reviewThreads`), and through Smithy's operations for a repository it keeps (`changes`' `threadList`, `comments`,
`threads/{id}/resolve`, `reviews`). Dev AIDE (`hosting/threads.rs`, `checks.rs`, `agreement.rs`): the Merge requests
tab's Review (the changes in `m-diff-view` from the server's blobs, threads by file and line, reply, resolve and
reopen, a comment on a line, a review); open threads of the checked-out merge request (`mr/<n>`, or an open one's
source branch) in the editor's gutter; check chips on Commits and Branches, a commit's checks (statuses, runs, jobs), a
job's log followed while it runs, its failed tests as links to the working tree's file and line, Re-run and Retry; the
agreement warning in Changes and Sign (`AUTHORS.md` under both lists, committed alone; refused while the file has
changes, from a header login, and to agents). F19: `ci.xml` is checked by `moqui check` against `mr-git-ci.xsd`;
`moqui check --agreement` asks the group server (`MOQUI_GROUP_SERVER`, `MOQUI_GROUP_TOKEN`) and fails a commit by an
author who has not signed unless it stages only `AUTHORS.md`. With the P11 review's fixes: the REST names no keeper of
a repository the caller may not view, a hidden merge request is its author's and answers as a missing number, the
keeper allows only an explicit true, a page of merge requests is at most 200; Connect writes a key for the gateway
alone (`UserLoginKey.scope`, `create#UserScopedKey`), keeps the developer's `.env` lines (encrypted) and
`myaddons.xml` entries, and Remove restores them and ends its keys on the server (`revoke#UserHeldKey`); the app
sign-in keeps a signed-in browser signed in and asks for its password, names the loopback port, is never framed, and
takes only `127.0.0.1` or `[::1]` (this replaces P11's sign-out and any loopback host); Check out never forces a branch
and warns that the code runs here; a server's links, fork URL and addons template are checked to be its own; the
hosted state of a shared root is per user. Differences: the gutter marks use the editor's blame gutter (a thread per
line, its comments as the title); a comment on a line is made from the review panel by its line number, not by
clicking the merge view; the framework's threads need the application's service (with none, no threads); a re-run of
a repository an application keeps goes through the framework's REST, which the application may refuse. Checked:
moqui-git `service::rest`, moqui-core `sso_app` and `user_keys`, moqui-devkit `a_ci_file` and `an_unsigned`, dev-aide
`hosting`, `devaide_group` (the instance as its own group server, with a stub application for threads and the
agreement), `GroupServers.spec.js`. Not built: a browser smoke of a thread in the merge view; a job's log and failed
tests against a real run; an `LlmApiClient` for a scoped key while the gateway's `require-client` is on; Run locally and
the hosting tool (P13; the smoke built Nov 25, 2026, see §18). Since the same day (d590f81cb): a key made for the
gateway alone counts as its own client under `require-client` (`llm/gateway.rs`, `LoginKeyKind::Scoped`), so the scoped
key Connect writes needs no `LlmApiClient`.

**P13, built** (Nov 14, 2026): the `hosting` tool (`src/agent/hosting.rs`, lazy as `vcs` is) reads `merge_requests`,
`merge_request` (`get#MergeRequest`), `changes` (the files, or one file at its base and head), `threads`, `checks`,
`job` (the log's last 20,000 characters and the failed tests) and `issue` (`get#Issue`: the offer's `tasks.issuePath`,
else Mantle's `workEfforts/{id}`), and writes `open_merge_request`, `comment` and `reply`, each an EXTERNAL approval
whose card names the server, repository, merge request, file and line and shows the text; approve, merge, re-run,
retry, resolve, close, sign, push and fork answer `not_offered`. It runs HostingServices as the user; the server's
answers reach the model as `<untrusted from="group-server">`; a merge request's diff is refused ("the authors have not
signed") when a commit author is known, required and unsigned (`get#MergeRequestChanges` `checkAuthors`) or the
application says `diffRefused`. Its reads run under the read fence with a remote permit for the hosted server's
origin, the client lifting the fence for that GET alone after `check_remote`; `need_hosted` does not resolve under a
fence. Worktrees (`src/worktree.rs`): `create#`, `remove#` (refused with uncommitted changes unless `discardChanges`;
the branch stays) and `get#Worktrees`, under `runtime/worktrees`, a `DevAideRoot` with `worktreeOf`, `conversationId`,
`worktreeBranch`, `worktreeUserId`, mirroring its main tree's components and never reloaded; a conversation's tools
are rooted in its worktree (`agent::session_context`); the Workspace's Sessions tab and a banner say a worktree is not
loaded (question 19 as proposed). Run locally (`src/local_run.rs`): `get#LocalJobs` and `start#LocalRun` read `ci.xml`
with `moqui_git::ci::file::parse` and `ci::plan::plan`, write a script under `runtime/tmp/dev-aide-run` (the job's and
CI's variables, each secret's variable unset, each step `sh -c`, stopping at a failure unless continue-on-error) and
open a host session with it typed in (`open#TerminalSession` `input`); the checks dialog shows the combination, steps,
variables and unset secrets first and says it is not the job's image (question 20 as proposed). Checked: dev-aide
`local_run::`, `worktree::`, `hosting::`; `devaide_group` (the tool's reads under the fence, the unsigned diff refused,
approve and merge not offered, the comment card, refused in a sim and posted after, two sessions' worktrees isolated
with the removal rules, a matrix job's local jobs); `DevAide.spec.js`; cargo lint, lint-min. Not built: a pty test of
`input`, a header-login test of the tool's writes, a local container run (Dogfood F8), ending a worktree with its
conversation, a browser smoke. (All built Nov 25, 2026, see §18.)
