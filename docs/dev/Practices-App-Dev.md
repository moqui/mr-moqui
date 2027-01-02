# MR Moqui application development practices

A guide for agents and people building business applications on MR Moqui: the IronStone BOSS apps (Projects, Products
and those that follow) over Mantle, and apps like them. It covers how the artifacts are organized and the practices
that keep an app's code and screens good. The reference guides for each tool (entities, services, screens, forms, the
facades) are separate; they are being ported from the Moqui Java documentation and extended.

Most of these practices come from reviews of the Products app (`runtime/components/addon/mr-boss/plan/impl-products.md`,
section "R — Review" and findings F43–F46), of Accounting P0–P3 (`impl-accounting.md` "R — Review", F61 on) and of
Accounting P4–P5 (`impl-accounting.md` "R2 — Review"),
measured against the Projects app, which is the reference implementation of the screen archetypes. They cover code
quality, organization and UI quality, not individual bugs.

Contents: [1 tools and artifacts](#1-tools-and-artifacts) · [2 references](#2-references) ·
[3 where logic goes](#3-where-logic-goes) · [4 services and scripts](#4-services-and-scripts) ·
[5 screens](#5-screens) · [6 vue single-file screens](#6-vue-single-file-screens-qvue) · [7 tests](#7-tests) ·
[8 formatting and mechanical changes](#8-formatting-and-mechanical-changes) · [9 checklist](#9-checklist-before-calling-a-phase-done)

## 1. Tools and artifacts

### The layers

| Layer | Repository and directory | What belongs there |
| --- | --- | --- |
| Framework | mr-moqui: `crates/*`, `runtime/components/base/{framework,webroot,tools}`, `runtime/components/dev/{example,dev-aide,template}` | The facades, the screen renderers (`framework/template/screen/Screen*.js`), the browser client (`webroot/screen/webroot/js/WebrootVue.qvt*.js`), the XSDs (`framework/xsd`). No business data model. |
| Mantle | mr-mantle: `runtime/components/addon/mr-mantle` | The business data model (entities, seed data) and the business services. It stands alone: no Mantle service, script, data file or spec names a BOSS group, service, screen or setting. It checks Moqui permissions itself (for example `PRODUCT_CATALOG_EDIT`, `PRICE_VIEW`). |
| Apps | mr-boss: `runtime/components/addon/mr-boss` | The apps: screens, the app's access check, screen context (options, names, capabilities), settings forms, app-specific services. |

Each component is its own git repository. Commit in each repository that a change touches, with its own message.

### A component's directories

| Path | Contents |
| --- | --- |
| `component.xml`, `MoquiConf.xml` | The component and its conf: screen mounts (`screen-facade`), tool factories, its own settings element ([Conf settings](#conf-settings)). |
| `entity/*.xml`, `entity/<domain>/*.xml` | Entity definitions, view entities and extensions (`extend-entity`). Mantle groups these by domain, with separate `*Entities.xml`, `*Views.xml` and `*Extensions.xml` files. |
| `data/` | XML data files, in name order in each directory, followed by its subdirectories in name order, depth first. Seed, initial settings, install and demo data (`type="seed"`, `"seed-initial"`, `"install"`, `"demo"`): enumerations, status flows, security (`ArtifactGroup`, `ArtifactAuthz`, `UserGroupPermission`), demo records the walks use. |
| `service/<package path>/*.xml` | Service definitions: verb and noun, parameters, `<description>`, and the implementation, inline XML Actions in `<actions>` (§4). SECAs in `*.secas.xml`, EECAs in `entity/*.eecas.xml`. |
| `service/<package path>/*.js` | Script modules for logic too involved for XML Actions: one module per area (`Prices.js`, `Methods.js`), plus a shared library (`ProductsLib.js`). |
| `screen/<App>.xml`, `screen/<App>/**/*.xml` | XML Screens: the app root, its sections and subscreens. `screen/Shared/*.xml` holds screens mounted in several apps. |
| `screen/**/*.qvue` | Vue single-file screens and widgets for the browser (§6), each beside an XML screen. |
| `screen-extend/` | Extensions of another component's screens. |
| `template/*.xml` | Shared screen parts: `transition-include` files (`CatalogChoiceTransitions.xml`, `FilePickerTransitions.xml`), section includes; `*.fancy` text templates. |
| `build/js-build.json`, `build/<project>/` | Browser libraries from npm: the locked projects and the build script that `./moq build-js` runs. Its output is under `screen/`, ignored by git apart from its `MANIFEST.json` ([Build-Test, Browser libraries of a component](../Build-Test.md#browser-libraries-of-a-component)). |
| `git-mirrors.xml` | Lists of git repositories that an administrator can add as read-only mirrors, such as what the component is built from ([Git-Hosting, Mirror sets](../interfaces/Git-Hosting.md#mirror-sets)). |
| `test/*.spec.js` | Server specs, run by `moqui test` inside the server's script engine. |
| `test/client/*.spec.js`, `test/client/suite.js` | Client specs (HTTP, WebSocket, headless Chromium), run by `moqui test-client`; `suite.js` orders them and names the server specs that load their fixtures. |
| `plan/`, `docs/` | In mr-boss: research, design and implementation plans per app, the style guide; reference notes for built apps. |
| `hemp/` | The component's HEMP set (plans/archive/Dev-HEMP.md §3, the book in `runtime/components/dev/dev-aide/book/`): stories, actors, requirements, screen outlines, graphic designs, data statements, deployment plans and the other designs as XML in `mr-hemp.xsd`, each item with an id and its links. What is built from a design carries a tag naming it, a comment on its own line directly before the element (`<!-- hemp: my-site:outline/Pack#e3m9 -->`, `// hemp: ...` in Rust, `.qvue` and client JavaScript, `/* hemp: ... */` in a style sheet, below the title of a page of the component's `docs/`), written with the design's link to it in the same change. `moqui refs <file> --hemp` traces code to its designs and activities, and a design to its code. `runtime/components/dev/example/hemp/` is a complete set, with its prototype screen. |

### Entity lifecycle

- Mark a retired entity or field `deprecated="true"`. It leaves the model in the next release
  ([Build-Test](../Build-Test.md#changing-the-model-after-010)). Keep existing reads, writes and exports working. For
  discovery, use `ec.entity.getAllEntityNames(null, true)` and `<auto-fields-entity exclude-deprecated="true">`.
  Application forms keep all fields by default. The opt-in exclusion keeps primary keys.
- Use `runtime="true"` for state that only exists while the system runs, such as leases and sessions. It needs
  no migration. Its keys must still work across versions during a rolling upgrade. Pending deliveries, scheduled
  work and durable user history need migration.
- Use `rebuilt="true"` only when the entire table can be reconstructed from another source. This exempts the
  table from migration and key checks. Use one mark at most out of `runtime` and `rebuilt`. The marks never drop
  tables or skip backup data. In the framework, rebuild the four DevArtifact tables together from component files
  with the devkit's full index rebuild. Recreate WikiPageLink from page text with `WikiServices.index#WikiPageLinks`
  for each page. Reimport OverturePlace and OvertureAddress with the OvertureImport job for each region, theme
  and source release.

### Relationships and foreign keys

Choose the relationship by the role the field plays and how long the rows live. Trace the writer, including seed
data and imports, and the service that deletes or purges the parent. Decide on foreign keys before the first release
that writes the table ([changing the model after 0.1.0](../Build-Test.md#changing-the-model-after-010)).

- Use `one` when a row requires its parent for as long as the reference is set. Examples include a price's vendor,
  an employment's pay detail and a quantity's unit. An optional reference may be null. A key checks existence.
  The service still checks the organization, date, type and access, and requires all parts of a key when applicable.
- Use `one-nofk` to navigate a known reference that may legitimately be missing. Examples include the user who acted,
  a copy of a parent's scope, a previous version and records with independent retention. A log must survive a purge.
  A job or message written in a separate transaction may precede the commit of its parent, and a foreign key can
  block waiting for that parent. Avoid foreign keys on logs or between databases. Fetch content separately.
  Check reverse lookups and dependent deletes even for a relationship with no foreign key.
- Map the complete target key in order. For example, a putaway destination uses both `facilityId` and
  `toLocationSeqId`, the latter mapped to `locationSeqId`. Give different roles distinct titles and unique short
  aliases. Put a relationship to an optional component's entity in an extension supplied with that component.
- Leave external codes, labels, generic entity-name and record-id pairs, and references without an identifiable
  target unlinked. Describe the value on the field where its meaning is unclear. A matching field name alone
  does not establish a target.

Load parents before children, including enumeration types before the rows that use them. Check both database
catalogs and the load logs, since a failed file need not stop the load. Run `moqui lint --entities` on the framework
alone and with the applications. Check the [indexes](#indexes) before adding one or removing a foreign key.

### Indexes

The table check makes an entity's `index` elements and an index for each `one` relationship, except one that the primary
key, a declared index or another relationship's index already covers by starting with the same fields in the same order.
Do not declare an index for a foreign key alone. A unique index is settled before a release: one added later fails on
rows older members write. Besides `index-field`, an index can have:

| | Use it for | Databases |
|---|---|---|
| `unique="true"` `nulls-equal="true"` | A unique key with a field that may be empty, where two rows with it empty are the same. By default each empty value is different | Postgres 15 and later; elsewhere the service keeps the rule |
| `econdition` (`is-null`, `is-not-null`, `equals`, `not-equals` with a literal) | A partial index, for a find or a unique rule over few of the rows. A find uses it only when its own conditions imply it: `date-filter` does not imply `thruDate` `is-null` | Postgres; elsewhere over every row and not unique |
| `include-field` | A field a frequent find selects beside the key | Postgres |
| `index-field` `descending="true"` | A list by one field ascending and another descending | All |
| `method="brin"` | A large table read by a range of the date its rows are written in | Postgres; elsewhere btree |

On Postgres `id` and `id-long` columns have the `C` collation, so they compare and sort by character code whatever the
database's locale, and a find by a prefix uses their index. Text fields sort as the database's locale does.

### Languages and render modes

- **Services are XML Actions first.** A service's implementation is inline XML Actions in its definition; JavaScript is
  for logic XML Actions do not express well (§4).
- **Scripts are JavaScript** (quickjs-oxide, a QuickJS-compatible engine), not Groovy. XML action expressions, `<script>` bodies, conditions, `${}`
  template text and service scripts are all JavaScript. Groovy's `?:` and `?.` habits do not all carry over: use `||` or
  `??`. `moqui lint --groovy <dir>` reports Groovy left in a component; `moqui lint --screens` reports idioms and hazards
  in screen expressions.
- **A service script module** is a file whose last expression is its value, by convention `;({execute: run})`. A service
  calls it with `ec.resource.script(location).execute(op, context)`. A module whose top level only declares (functions,
  constants of literals or tables of them, other modules by `ec.resource.script("...")`) gives the same value for the
  rest of the outermost script run (the request, job or call on the thread), made once; any other top level (a `let`,
  a loop, a call, a change to a table) is evaluated afresh in its own scope on each load. So module-level state lasts at
  most the run, never into the next request; a cache kept in a module constant lasts the whole run, and a per-call cache
  belongs in the call (§4).
- **Screens render** in `qvt` (the browser: Vue 3 and Quasar), `tui` (the terminal, as a JSON node document; see
  [TUI](../ui/TUI.md) "For screen authors"), `html` and `html-print` (print and PDF). Every screen must work in `qvt` and
  `tui`. A `render-mode` text for one mode needs its twin for the other.
- **Decimals are not JavaScript numbers.** A `BigDecimal` from an entity or service supports `add`, `subtract`,
  `multiply`, `divide`, `compare`, `eq`, `isZero` and `toNumber`; `toDecimal(x)` makes one. String concatenation calls
  `valueOf` and throws: write `String(quantity)`.

### Commands

| Command | Use |
| --- | --- |
| `./moq run` | Start the server on the dev conf. |
| `./moq test <component> [--spec S] [--feature F]` | Server specs on a fresh database ([Testing](../Build-Test.md#component-specs)). |
| `./moq test-client <component> --serve -- --spec S` | Client specs against a started server ([JS-Test-Client](JS-Test-Client.md)). |
| `./moq test-apps` | The regression suite of every app component, once at the end of a batch or work session ([The full run](../Build-Test.md#the-full-run)). |
| `./moq accept <component> [--spec S]` | The acceptance suite (`test/acceptance/`), only when asked or when you add or change an acceptance test. |
| `target/release/moqui lint --screens [report-file]` | Screen expression lint. The argument is the report's **output** file, not a screen to check: passing a screen path overwrites that screen. |
| `moqui lint [service-file]`, `moqui lint --groovy <dir>` | Service expression lint; leftover Groovy. |
| `moqui tui`, `moqui tui --server` | The terminal UI, to see a screen's `tui` rendering. |

## 2. References

- **Style guide:** `runtime/components/addon/mr-boss/plan/style-guide.md`. The shell (§2), the screen archetypes (§3: landing,
  list, detail, 360, task, board, wizard, report, settings and more), the widget guide (§4), color and status display
  (§5), states and feedback (§6), devices and breakpoints (§7), and the checklist for a new XML element (§8.1).
- **Archetype gallery:** `runtime/components/dev/example/screen/Gallery*.xml` and its `.qvue` files, at
  `/qapps/gallery` once signed in on a dev instance. One screen per archetype; its README lists them.
- **Reference implementation:** the Projects app, `runtime/components/addon/mr-boss/screen/Projects/`. For record headers
  and actions see `Projects/Projects/ProjectDetail.xml` (the `m-record-header` block); for a landing see
  `Projects/Home.xml`.
- **Design documents:** `plan/design-doc-guide.md` (what a design contains), `plan/design-crosscut.md` (shared
  screens, cross-app contracts, posting rules), and the per-app `design-*.md`, `impl-*.md` and `research-*.md`.
  `plan/initial-design.md` holds the decided app set.
- **Products notes:** `runtime/components/addon/mr-boss/docs/ProductsSharedScreens.md` (shared mounts and the shared
  context) and `ProductsImplementation.md`.
- **Framework guides in `docs/`:** [Services](../logic/Services.md) (errors, transactions, probe calls), [Testing](../Build-Test.md#component-specs),
  [JS-Test-Client](JS-Test-Client.md), [TUI](../ui/TUI.md), [Moqui-Java-Migration](Moqui-Java-Migration.md) (with the
  deliberate differences listed in [Parity-Diffs](../../plans/Parity-Diffs.md)), [Native-Components](Native-Components.md),
  [Web-Scripts](../interfaces/Web-Scripts.md).
- **Schemas:** `runtime/components/base/framework/xsd/mr-xml-screen.xsd`, `mr-xml-form.xsd`, `mr-service-definition.xsd`,
  `mr-entity-definition.xsd`. Their documentation elements describe MR Moqui's behavior where it differs.
- **Building:** [.agents/skills/building/SKILL.md](../../.agents/skills/building/SKILL.md), and the rules in
  [AGENTS.md](../../AGENTS.md) (failure tolerance, no Node dependency).

## 3. Where logic goes

- **Use Mantle before adding to it.** Mantle was ported from Moqui Java's mantle-usl, much of it used in production
  for years (`/moqui/runtime/components/addon/mantle-usl` in a Java checkout is the original). Before writing a service, find
  the one that already does it and use it, or extend it with a parameter: payments are created, changed and posted
  through `create#`/`update#Payment` and `post#Payment` (so their SECAs run), applied through the `apply#*` services,
  refunded through `create#RefundPayment`; gateway operations go through the `*#SinglePayment` services and their
  gateway interfaces; invoices print over `get#InvoicePrintInfo` and send through an `EmailTemplate`. Accounting P4–P5
  first rebuilt each of these beside Mantle, with its own entities and guards, and the review removed the copies.
- **Business rules lean to Mantle.** A rule about the records (validation, effective dating, rounding, policy, totals)
  is a Mantle service in the package of the records it changes, with its own rule test in Mantle, passing under
  `./moq test mr-mantle` alone; an app's specs do not test it again. The app keeps its access check, its screen context and its settings forms. Products'
  review moved catalog settings writers, bulk price changes, stock totals and cost subtotals from BOSS scripts into
  Mantle (`CatalogSettings.js`, `PriceChanges.js`, `get#ProductStockTotals`).
- **No pass-throughs.** A BOSS service that only renames a Mantle service adds nothing. A screen calls the Mantle
  service after the app's access check (for example in `always-actions` after `get#SharedContext`).
- **Check access in services, from permissions.** The check runs where the data is read or written, so it holds for
  imports, exports, search, shared mounts and direct requests. Derive capabilities from Moqui permissions
  (`ec.user.hasPermission`, `UserGroupPermission` rows in setup data), not from a map of BOSS group names, and not
  from `ec.user.isInGroup` in a service, the palette or a record link. Grant permissions to groups in data.
- **Identify each membership or permission period.** Set a stable literal `userGroupMemberId` or `userGroupPermissionId`
  in XML data. Reuse that id for a seed override and give a later period a new id. Normal creates allocate an id.
  Supply `fromDate`. A period starts at that instant and stops just before `thruDate`, with an empty end left open.
  End the selected row by its id. Keep the group and user or permission fixed. For an immediate grant before a
  scheduled one, set the new period's end to the next start. The framework's `admin/Identity.js` helper
  `grantWindow(periods, fromDate, thruDate)` takes rows of one group and one user or permission and dates in epoch
  milliseconds. It returns null when the requested start is already covered. `moqui lint --entities` reports a data
  row with no id (`grant-period-without-id`). A script that reads a period for update and then writes it calls
  `ec.entity.lockGrantPeriods(entityName, userGroupId, subjectId)` before the read, so it locks in the writers' order.
- **A seed value fits its field's type**: 40 characters for `id`, 63 for `text-short`, 255 for `text-medium` and `id-long`.
  PostgreSQL holds the longer texts unbounded, so a longer value loads there and on MySQL stops its file, then every file
  that names its rows. `moqui lint --entities` refuses one (`seed-text-too-long`). Split a long pattern over two rows, or
  give the field `text-long`.
- **Reads come from view permissions.** Do not make an app's read capability "holds any of its permissions": another
  app's group is given an edit permission for its own work (Projects' managers hold `RECEIVABLE_EDIT` to bill), and it
  then opens this app's lists, search and links. Give each kind of record a view permission
  (`RECEIVABLE_VIEW`, `PAYABLE_VIEW`), let an edit permission alone open nothing, and spec what a neighboring app's
  group can reach.
- **Restricted values stay on the server.** A service leaves out of its answer what the user may not read (costs,
  supplier prices, margins); nothing is fetched and then hidden by the screen. Declare a service's out-parameters:
  an XML-action or script service returns only the declared ones, read by name
  ([JS-Service-Scripts](JS-Service-Scripts.md#results)).
- **Compare reason codes, not message text.** A policy that refuses returns a code (`denied(reason, message)` in
  `mantle/product/PricePolicy.js`), and callers test the code. Matching on an error's wording breaks when the wording
  changes. A new policy module starts with codes, as Accounting's `AccountingPolicy.js` does through
  `mantle/ledger/EntityLib.js` (`denied`, `reasonCode`). A page's client reads the code in the answer's `reasonCodes`; its
  texts have none ([Services](../logic/Services.md#a-refusals-code-in-an-answer)).
- **Shared screens** (`screen/Shared/*.xml`) take `appRoot` and compute capabilities on the server through the app's
  shared-context service; the mounting app's context adds tabs and filters, never authority (design-crosscut §1.1).
  `sharedLinks` gives the paths to other shared screens under the current app.
- **One route per screen.** Do not keep hidden alias routes for an old path. When a screen moves, change the links and
  specs.

## 4. Services and scripts

References: [JS-Service-Scripts](JS-Service-Scripts.md) (what a service body sees and returns),
[JS-XML-Actions](JS-XML-Actions.md) (actions and expressions as JavaScript), [JS-Core-API](JS-Core-API.md) (`ec.*`),
[JS-Globals](JS-Globals.md) (decimals, dates, the helper objects) and
[JS-Framework-Services](JS-Framework-Services.md) (the services the framework ships).

### Definitions

- Give each service a `<description>`: what it does and what it refuses.
- Share parameter lists through an interface: a `type="interface"` service (`define#MethodParameters`) and
  `<implements service="..."/>` in each service that uses it. Products had service files of thousands of lines of
  copied parameter unions before this. An interface holds the in-parameters its services share; each service declares
  its own out-parameters. An interface that lists every service's outputs is the copied union again, and copying the
  interface into a second file to reuse it is a copy too: implement the first.
- Undeclared in-parameters are dropped before the service runs. A screen that passes `context` passes only what the
  service declares.

### Service implementations

- **Inline XML Actions** in the service definition: `entity-find`, `entity-find-one`, `entity-find-count`,
  `entity-make-value`, `entity-create`/`update`/`delete`, `service-call`, `set`, `if`, `iterate`, `return`, `message`.
  A Mantle service that checks its own permission and organization scope reads and writes with `disable-authz="true"`
  on these actions (and on `service-call`), as its script would with `.disableAuthz()`. A short JavaScript expression in
  a `set from` or a condition is fine.
- **A script module** only for logic that XML Actions do not express well: paging over several kinds of record,
  allocation planning, a posting preview, hashing, CSV, date arithmetic. Accounting P4–P5 first had nearly every
  service as a one-line `<script>` into a module of 1,000 to 1,600 lines, most of it entity and service calls.
- **No authorization by caller.** A service does not read `ec.artifactExecution.getStackNameString()` to decide whether
  its caller may write; it checks permissions. Status rules are `StatusFlowTransition` data that `update#` checks.
- **A change reason is the audit row's.** Pass `<field>_changeReason` with an entity-auto `create#`, `update#` or
  `store#` (implicit or declared) and the audit row of that field (`enable-audit-log`) records it; no `changeReason`
  field of the app's own. A dated policy is the exception (the next point). A message staged until someone commits it is `SmsgStaged` (the framework's, with Consuming
  and Cancelled), so no consume job takes it.
- **A dated policy has one form.** A sequenced id; `organizationPartyId` and any narrower scope as fields; `fromDate`,
  `thruDate`, `changeReason` (`text-long`) and `createdByUserId` (`create-only="true"`, filled by the engine: do not set
  it). A change ends the row in effect and starts the next. Its reason is kept on the row that starts; to end a row,
  write `thruDate` with `thruDate_changeReason` and leave `changeReason` alone. Audit every field of a row that may be
  changed in place (a draft, a correction), since the audit log alone says who changed it. Choose the row with
  `EntityLib.rowInEffect(rows, date, rank)`. A save keeps a setting it is not given and clears only one given empty
  (`EntityLib.keepUnsent(p, row, fields)`), since a form need not show every setting. A setting that is a list or names a
  record is a typed field, not a `PartySetting` or `WorkEffortSetting` value.
- **An entity whose row lets someone in says so.** Where a row signs someone in, grants something or has something done
  as a user (a link's or an invitation's token hash, a one-use code, a member of a shared thing, an approval, a
  `runAsUserId`), its definition has `generic-access="read"`: the generic tools read it and only its services write it.
  `none` keeps its reads from them too, for a session, a PIN or a key. The entity lint refuses a credential field in an
  entity that says neither; `any` says that it was looked at and lets nobody in. A record of such an entity is not
  written nested in another's: its service writes it.
- **The audit log holds deletes too.** A delete of a record writes a row for each audited field it held (the value as
  `oldValueText`, `changeOperation` `delete`), so a history read from the audit log sees a record end; the rows of one
  write share a `changeId` and a `changedDate`, and the rows of one transaction, whatever records they are of, a
  `changedInTransactionId`: group by it for what one save changed (it is empty on a row a data load brought without one).
  It counts the server's transactions, so a service that shows history to a user gives a number for each group, not the id.
  Read who changed a record's children (a budget's items) from its rows rather than keeping a field for it.
- **Audit identity.** On an association with a sequenced period id, mark each public business identifier
  `audit-identity="true"` to keep its value on the audit rows of a change. Use `enable-audit-log` separately
  for the fields whose changes trigger those rows. Each audit row carries the original entity name and named
  key fields in `originalKeyJson` (`format` of `named-v1`, `entity`, `fields`) and, when declared,
  `businessIdentityJson` (`format` of `business-v1`, `fields`). Values use the same plain text as the
  positional key columns, with null for an empty business field and epoch milliseconds for a timestamp.
  A delete takes the business values from the stored row. Keep historical positions for earlier rows and
  manual writers. Before translating an audit row's key in a migration, call
  `moqui_core::entity::audit_identity::preserve_original_key` to retain the original name and positions
  (`positional-v1`, `entity`, `primary`, `secondary`, `rest`) without guessing the names of deleted fields.
  Use the business rows for effective dates and the shared change id for attribution.
- **Entity filters hold writes too.** A user's write is held to the `EntityFilter` rows of the grant that authorizes it,
  as their finds are ([Attack-Surface-Data](../security/Attack-Surface-Data.md)). With `write-filters="refuse"` in the
  conf, the default, an update or a delete of a row the filters leave out is the error of a row that is not there, and a
  create, or a change of a field a filter reads, that leaves a row outside them is an authorization error; with `log` each
  goes on, and with both the log has the warning `Write outside the entity filters`. Write services for `refuse`:
  - Write the organization (or the owner) in the create itself, not in an update after it, and leave no row of a filtered
    entity without one unless its filter says so.
  - `ec.artifactExecution.disableAuthz()` in a service does not hold for the services it calls: a `create#`, `update#` or
    `delete#` call checks the user again. A service whose own check allows a write the user's filters do not puts
    `.disableAuthz()` (`disable-authz="true"`) on that one call, after the check, with a comment naming the check.
  - A filter whose `filterMap` lists the rows of the user by id needs a `writeMap`, since a new row cannot be in the
    list. It says what the user may create: the organization, the owner, the kind of record and the permission, never
    any row. With no `writeMap` such a create is refused.
  - A script that catches the error of a write must not take "does not exist" for a row that was deleted: it may be one
    the user does not see.
- **A part is held as its header is.** Give an entity whose records belong to another record a `filter-through` mark on
  the relationship to it, not a filter with a list of ids, so every filter set that holds the header holds the part:
  `<relationship type="one" related="mantle.shipment.Shipment" filter-through="all"/>`.
  - Mark the nearest record whose key the entity has; it may be a part itself. `all` when the record must be held in each
    relationship so marked, `any` when one of them is enough (a reservation: the asset or the order).
  - A record that names no parent is found by nobody a filter set holds; `filter-empty="shared"` is for one all may read.
    On an entity with a filter of its own, `emptyMeans` says it for the fields of the `filterMap`.
  - A filter on the entity itself replaces the marks in its set. One with no `filterMap` says the set has no rule for it.
  - Create the header before its parts, with its organization, and move a part to another header only as a user who sees
    both.
  - On a view, an optional member held by a mark that the user does not see reads as one that is not there, so a condition
    such as "has no invoice" finds a record whose invoice is hidden, and a sum over an optional member leaves out what is
    hidden. Where that matters, the service checks and reads with authorization off. A filter on the member's own entity
    leaves the main row out with a member outside it.
  - No filter reaches the records inside a member that is itself a view (a summary joined to its record). Join it by the key of a
    record the filters hold, and give it the organization too when it is joined by a product, a party or another shared record.
  - A sum that decides a quantity or a limit (what is left to ship, bill or return, a customer's credit) is read with
    authorization off after the service's own check, so a row the user does not see never makes it wrong.
  - A `filterMap` whose script reads entities does so with authorization off: what it reads may be held by the map itself.
  - Rows held by the people or things joined to them take a map with `_exists`, which the database answers row by row, rather than
    a list of their ids: `({_exists: "mantle.work.effort.WorkEffortParty", _on: {workEffortId: "workEffortId"}, _where: {partyId: me}})`.
    `_on` and `_where` are both needed (`_where: {}` for any record), and an index of the named entity begins with the
    fields of `_on`. With `_not: true` beside them it holds the rows that no such record names.
    An empty list in `_where` finds no record, so with `_not` it holds every row: a list that may be empty, such as the user's
    organizations, does not belong there, or the map answers for the empty list first.
  - On MySQL a sorted page of a very large table can take a few hundred milliseconds under a mark or `_exists`, as MySQL joins and
    sorts before it takes the page, and on any database a count of all under `any` takes seconds once a million records count.
    For such a table prefer a filter on a field of its own.
  - A set for one more kind of user names the set it is like in `includeFilterSetId` and has only the filters that differ.
    Its filter on an entity replaces the included one, unless it is `someRecordsOnly`: then both count.
- **Writing as the system.** A service that has checked its caller and must write what the caller may not (a page
  space with `restrictUpdate`) uses `ec.artifactExecution.runAsSystem(() => ...)`: no user, authorization off, the
  same transaction. Only a service's own code may call it ([The system
  scope](../security/Attack-Surface-Web.md#the-system-scope)); never grant the user a row for the write. Records written
  inside have no user, so pass the acting user where the write takes one (`update#WikiPage` `historyUserId`).
- **No EECA guarding an entity that only its own module writes**, and no EECA or SECA on a hot path (every `Payment` or
  `AcctgTrans` write, a framework entity, `service=".*"`) without a narrow `<condition>`.
- **Nothing for tests in production files.** Test entities, services, SECAs and scripts under `test/` are not loaded by
  `entity/` or `service/` files; a spec makes its own data and faults.
- Sequenced ids (`entity-sequenced-id-primary`, the `create#` services, `value.setSequencedIdPrimary()` or
  `ec.entity.sequencedIdPrimary(entityName)` where the id is needed before the create), not `ec.user.randomString`;
  status and kind fields are `StatusItem` or `Enumeration` ids with relationships, not free text. A random id is kept
  only for a public record, one the public sees by its id in a URL (a forum post, an attachment, a poll, a paging
  cursor), whose id should neither be guessed nor show volume, and for a secret one, whose id works as a credential (an
  invitation, an export, a token in a link). Every other record is sequenced, and is reached by its id only through a
  scope check. The forum's are sorted in ForumCore.js (`id`, `seqId`).

### Heavy work: scripts or Rust

The script engine interprets its bytecode, with no JIT, by design ([Build-Test](../Build-Test.md#native-code-and-c-libraries)).
A typical service or screen spends its time in entity finds, service calls, the conversions between script and
framework values, and rendering, not in its own loops, so XML Actions and scripts stay the default. Heavy work goes
to Rust:

| Work | Where |
| --- | --- |
| Finds, service calls, conditions; screen and template logic; per-request work over tens to hundreds of records | XML Actions, or a script module where they do not express it well |
| Work many apps repeat: serializing, sorting, filtering, grouping and totaling lists, escaping, formatting, parsing | The framework's helpers: `JSON.stringify` and `JSON.parse`, `orderMapList`, `filterMapList`, `CollectionUtilities`, `StringUtilities`. A missing one is a framework API to add, not a loop in each app |
| Loops over thousands of rows or more; numeric work (MRP, costing, scheduling, allocation); reading or writing formats such as EDI, CSV or binary files; work that runs hot across many requests | A native service in Rust ([Native-Components](Native-Components.md)) |

- **Keep the loop on one side.** Every call between a script and the framework converts its values. A helper that
  takes the whole list and loops in Rust is fast; one called once per element can be slower than plain JavaScript.
- **A timing decides.** A script is a file the server loads; a Rust service is compiled into the binary, so it needs
  `./moq build`, a new binary for the set of components, and a license and advisory check of any crates it adds. Move
  the part a timing shows is hot, not a whole service by default.

### Script modules

- One module per area, with named functions and an explicit table of operations. An unknown operation throws:

  ```js
  const operations = {context, stock, projection, policy, storeFacility, storeTracking}
  if (!operations[op]) throw new Error("Unknown stock operation " + op)
  return operations[op](parameters)
  ```

- **Use the script library, never a copy.** The helpers every module wants (`blank`, `text`/`textOrNull`, `dec`,
  `toMillis`, `nowMillis`, `dayText`, `yes`, `likeText`, `find`/`one`/`rows`/`rowsIn`, `enumText`, `statusText`,
  `refusal`, `page`, `call`, `probe`) are the framework's `ScriptLib.js`, imported by destructuring, under the file's
  own name where it differs: `const {blank, textOrNull: text} = ec.resource.script("component://framework/service/org/moqui/ScriptLib.js")`
  ([JS-Globals, The script library](JS-Globals.md#the-script-library)). Do not define a local `blank`, `text` or `ms`:
  `moqui lint --scripts` refuses a new copy (`script-lib-copy`). Use `checkedFind`, `checkedOne`, `checkedOneWith`,
  `checkedRows` or `checkedRowsIn` for reads under the caller's authorization and filters. The older entity helpers
  bypass authorization. Both `call` and `probe` check service authorization. The library's `denied(text)`
  returns the error for the caller to throw; Mantle's `EntityLib.denied(reason, message)` throws by itself, so never
  trade one for the other without changing the calls.
  Copies drift: Products had three versions of the empty-value check and two date conversions with different results.
- Read the list of a page with `checkedFind` (or an `entity-find` with no `disable-authz`): only then is an open page told at once of a
  new row, and else up to two minutes later ([Entity-Watch, Lists](../logic/Entity-Watch.md#lists)). In a service that runs with the
  authorization off, Mantle's `EntityLib.withoutAuthz()` gives such a read back its caller's rights (`asCaller`). First compare the filter
  of the user's groups with the condition of the list: it hides rows without a word where the list goes by a parent (a campaign, an order)
  or shows a parent organization's records and the filter goes by the row's own organization, or where the view has Party as a member. Such
  a list keeps its find and its own check. So does a find that decides, posts or sums. In mr-boss add the list to `test/HeldLists.spec.js`.
- Put an app's own shared helpers in one library module (`ProductsLib.js`: `forCall`, `blankToNull`, `enumOptions`),
  not a copy in each file.
- Per-call state (the app route, cached access, record reads) lives in an object made for the call
  (`lib.forCall(appRoot)`), not in module variables.
- Write code people read: real names for variables and functions, short lines. Products' first scripts averaged
  150–300 characters a line with one-letter names; the review rewrote them as named functions and ran Prettier (§8).
- Separate authorizing a write from building a screen's context. A write that builds the whole screen context to
  check access does every read twice.

### Queries

- Put conditions, ordering, `limit`/`offset` and `count()` in the entity find. Do not list a whole table and filter
  it in JavaScript.
- Read names and related rows for a list in one `in` query (`rowsIn`), not one `one()` per row. Check the visibility
  of many records in one call, not one call per row.
- Use `.selectField(...)` and `.distinct(true)` when only a few values are needed.
- Cap lists that could grow without bound (a dropdown of every product capped at 200 is not a dropdown; use a
  server-search choice, §5) and paginate long lists.
- **Search ignoring case, in the query, before the limit:**
  `makeCondition(field, "like", "%" + term + "%").ignoreCase()` on the record's names as well as its id. Filtering in
  JavaScript after `limit` finds nothing past the first page, and a plain `like` misses "Cash" for "cash".
- `makeCondition` takes three arguments for a value: `(field, "equals", value)`. With two, the second is read as the
  operator. And `not-equals "Y"` leaves out rows where the field is null; add an `is-null` alternative when null means
  "not Y".
- **Files through `ec.resource`, never their storage entities.** `DbResource*`, `ContentBlob*`, `GitObject`, `GitRef`
  and `GitLfsObject` are the `content` group, in a database of its own
  ([Run-Deploy](../Run-Deploy.md#content-database)): no view-entity, relationship with a foreign key, or find may join
  them to an application's entities. Keep a file's location on the row (`contentLocation`) and read and write the file
  with `ec.resource.getLocationReference(location)`. A test fails when a service, screen or script names them.

### Failure tolerance and errors

- As [AGENTS.md](../../AGENTS.md) says: when one independent item fails (a row, a facility, a record of a list), log an
  error naming it and go on with the rest. Wrap each item in `try`/`catch`.
- A call whose failure the caller expects and gets past runs as a probe, in its own transaction, with
  `ec.message.pushErrors()`/`popErrors()` around it ([Services](../logic/Services.md) "A probe call"). Clearing the errors
  does not clear the transaction's rollback mark.
- Two people may have the same record open. What a save does about it depends on what it writes:
  - **A form that saves many fields** sends back what it read: the row's `lastUpdatedStamp`, or the service's
    `expectedRevision` where the record has a revision. A changed row is refused with `REVISION_CHANGED` and a message to
    open it again. Compare under a lock, or two people saving at once both pass: for one row, after the caller's right to
    it is checked, Mantle's `EntityLib.lockRevision(entity, key, expected, label)` reads it for update and compares.
    An edit service that jobs and other services call too takes the stamp as an optional parameter and calls
    `EntityLib.asRead(entity, key, lastUpdatedStamp, label)`, which checks nothing when there is none.
  - **An edit of one field** (a board, a grid cell, a quick action) writes that field only, with no check: the last one
    wins, and nothing else on the row is lost.
  - **A decision on what was reviewed** (an approval, an acceptance, an issue, a release) names the revision it is of, and
    the row keeps it (`decidedRevision`, `acknowledgedRevision`). It is no edit check: it says what was decided on.
  - **A dated row** (a policy, a price, a rate) is ended and another made, so an older edit is still there to read.
- A check that decides a write (a code not yet used, a limit, a balance, stock left) holds when two calls make it at once:
  read the row it is about with `forNoKeyUpdate` (`for-no-key-update="true"`; `forUpdate` where a key changes), check,
  then write, in one transaction; or write with the check as the update's condition and look at the count. For a sum over
  many rows lock the one they belong to (the customer, the promotion). `parallel` in a spec proves it. An entity-auto
  update holds the row of a `statusId` it checks.
- `optimistic-lock="true"` on an entity makes the check for every writer: an update of the row that does not carry the
  `lastUpdatedStamp` it read is refused ([Services](../logic/Services.md)). Use it where each writer reads the row first
  and losing an edit costs money (`Invoice`, `Payment`, `BankReconciliation`); a service, a job and an import that
  update the row by its key alone must then read it first. On an entity that many services write a field of, leave it out
  and check in the edit's service.

### Conf settings

A setting an operator sets per deployment is an attribute of a conf element, with its default written literally there;
there is no `default-property` and no `${name}` in a conf attribute (the boot refuses both). Its name everywhere else is
its selector, `chat@view-once-days` or `chat/stickers@max-bytes`, and the environment sets it by the name built from the
same path, `moqui_conf__chat__view_once_days` ([Run-Deploy](../Run-Deploy.md#settings-and-the-environment)).

- **A component's setting** goes on the component's own top-level element in its `MoquiConf.xml`, named for the
  component and holding every setting of it, with the defaults and a comment saying what each does: mr-pass's `pass`,
  mr-mantle's `mantle`, basic-comms' `comms`. Another component that reads it gets null when that one is absent. Group a
  set of related settings as a child element (`chat/stickers`), not as prefixes on one element's attributes.
- **A framework setting** goes on the framework element it belongs to in `MoquiDefaultConf.xml` (a new element when no
  existing one fits), with its attribute in `mr-moqui-conf.xsd` and its element in the conf schema
  (`crates/moqui-core/src/context/conf_schema.rs`: its reload class, its key when it repeats, a secret's mark), and a
  merge rule in `conf.rs` for a new top-level element or a new child.
- **Reading it:** a script reads `ec.factory.getConfValue('chat@view-once-days')` (null for a secret; a secret is named
  to a host function such as `RestClient.addPropertyHeader`); Rust reads `conf_env::setting("...")` or the factory's
  `conf_setting`. A spec sets one with `setConf` or `withConf`, never `setProperty`. `System.getProperty` is for process
  properties that are not configuration: a test run's switch, the state the server sets as it runs.

### Readiness, refresh and settings registrations

A component shows in System › Operations › Health, the System home's attention list, the support summary and the
settings index (and in an app that shows those screens, such as IronStone Admin) by seed rows of three framework
entities, read by `org.moqui.admin.ReadinessServices`
([JS-Framework-Services](JS-Framework-Services.md#administration-orgmoquiadmin); the rules a hand-made request meets
are in [Attack-Surface](../security/Attack-Surface-Admin.md)). The fields are described in
`runtime/components/base/framework/entity/ServerEntities.xml`; the framework's own rows are in
`framework/data/AdminConfigurationData.xml`.

- **A readiness provider** (`moqui.server.ReadinessProvider`): a key, an owner, a title, a group, the permission a
  reader needs and a service. The service takes `providerKey` and the scope parameters the row names
  (`scopeParameters`, such as `organizationPartyId`), changes nothing, and returns `checks`: each `{checkKey, title,
  state (ready, warning, failed or unavailable), reasonCode, message}` and, where it applies, `subject` (whom or what
  it is for, in words), `scope` (the scope parameters that narrow a request to it), `watermark` and `coverage` (a data
  source's freshness, with the row's `expectedFrequencyMinutes` and `maxLagMinutes`). It checks the caller's permission
  and scope itself and refuses with a reason code (`PERMISSION_DENIED`, `RECORD_UNAVAILABLE`), which leaves the
  provider out for that caller; any other failure shows it as not checked. A row whose registration names a scope is
  an organization's or a store's check: Health shows it, the System home does not. Set `expensive="Y"` for work
  such as validating a whole catalog. Normal reads run lightweight providers (unset or `N`). The **Run extended
  checks** dialog calls `get#Readiness` with `expensiveOnly: true` for just the expensive providers, with the same
  filters and permissions. Results are calculated on request.
- **A place is a key, never a path.** A row's `fixRoute` and `fixId`, a check's own `fixRoute`, `fixId` and
  `fixParameters`, and a settings entry's `destinationRoute` name a route the application showing them resolves
  ([Mounting the administration screens](../../runtime/components/base/tools/README.md#mounting-the-administration-screens)):
  the framework's keys are in `tools/template/AdminMount.js`, an app's own are in its mount (mr-boss `Admin.js`
  `mountRoutes`). A key with no route where it is shown is no link.
- **A refresh operation** (`moqui.server.RefreshOperation`): a key, the permission that runs it, the provider whose
  source it refreshes and a service, called with `refreshKey`, `operationKey`, `reason` and the scope parameters the
  row names.
- **A settings entry** (`moqui.server.SettingsEntry`): a key, a title, a group, `destinationRoute` and
  `screenLocation`, the screen whose authorization decides who is shown the entry (the caller's own grants, counted
  down the component's screen directory), with an optional `viewPermission` and the `providerKey` of what it
  configures. An app that shows a framework settings screen under its own root seeds the entry again, under the same
  key, with its own `screenLocation`.
- **The registration adds no right.** A registered service is called as the user, and the registry's own grant is not
  inheritable: outside an app's screens a caller needs a grant of the service itself, which the component's setup
  data gives to the groups that should read it.

### Values

- **No hard-coded defaults** for currency (`'USD'`), units (`'OTH_ea'`), languages (`'es'`) or purposes. Take them
  from the organization's settings, then the user's preferences, else leave the choice empty for the user.
- **Dates in the user's zone:** `ec.l10n.format(date, pattern)`, not `toISOString()` and a `UTC` label. This holds in
  specs too: a day computed with `toISOString().slice(0, 10)` is tomorrow's from evening on in the Americas, and a
  spec that locks "yesterday" that way fails every evening.
- **Display values come from the service.** A row for a screen carries its display text: dates as text in the user's
  zone (Accounting's `AccountingPolicy.display` adds a `<field>Text` for each date and stamp), names for ids, status
  names. JSON drops date types, and a screen that loads a script module to format dates evaluates the whole module on
  every render.
- **Amounts round to their currency** (`ec.l10n.roundCurrency`), not a fixed `setScale(6)`.
- **Changes by effective date:** a policy, price or setting change starts a dated row and ends the one in effect;
  history stays readable.

## 5. Screens

References: [JS-Screen-Scripts](JS-Screen-Scripts.md) (actions, transitions and widget expressions) and
[JS-Templates-Macros](JS-Templates-Macros.md) (render modes and `sri`).

### Structure

- **Element order** follows the XSD: `parameter`, `always-actions`, `transition`/`transition-include` (and
  `agent-skill`, `agent-tool`, `agent-tool-include`), `subscreens`,
  `pre-actions`, `condition`, `actions`, `widgets`, `fail-widgets`. In a form-list: the fields, then `columns`
  (including `columns type="mobile"`), then `view-board` and the other views.
- **`always-actions` stay small:** the shared-context check and what every subscreen needs. A subscreen rendered on
  its own (a standalone tab render, a TUI tab) runs its parents' `always-actions` but not their `actions`, so data a
  tab needs from its parent goes in `always-actions`; everything else goes in the tab's own `actions`. A screen path
  rendered with a trailing `/` renders the default subscreen's widgets, not the parent's.
- **A detail screen reads its record in `actions`, not `always-actions`.** `always-actions` also run for each request
  to a transition, so a read there runs on every drop-down keystroke of the screen's `choices`. Read it with
  `transaction="force-new" ignore-error="true"`, set `recordFound`, and show a "Not available" state that links back
  to the list (ProjectDetail), instead of failing the page.
- **Do not repeat the access check** in every transition and section. Check once in `always-actions` and read
  `sharedMountContext.capabilities` where a widget depends on a capability.
- **A server-static screen sends only what its template reads.** Its `GET {screen}/actions` holds the context names
  the compiled template reads, and a form-list's rows its fields and what the template reads; a name kept is sent
  whole, so keep a value the browser must not see out of a map the template reads. A name the template reads by a
  computed name, or a client component reads by itself, goes in the actions element's `client-context`
  ([JS-Screen-Scripts](JS-Screen-Scripts.md#server-static-screens)).
- **Shared transitions** go in a `transition-include` file (`template/CatalogChoiceTransitions.xml`), not copied into
  each screen. A `transition-include` copies **one** transition by its name: a template with several needs one include
  per transition, and a form whose `transition` is not on its own screen posts to nothing. Shared widgets go in a
  `section-include` of the same file (`template/AccountingParts.xml`: the organization picker, a list's find form,
  report options).
- **Screens that differ only by record kind share one template.** Accounting's invoice and bill screens were 5-line
  diffs of each other; now each route screen sets the kind in its actions and includes
  `template/AccountingDocuments.xml`'s sections. Look for such pairs in the diff before calling a phase done.
- **Declare only the parameters a screen reads.** A transition's response adds every declared parameter of its target
  that is in the context, so a copied block of parameters carries stale values to other screens (Accounting's
  delete of a draft went back to a list filtered by the deleted id). A response then needs no `parameter` list beyond
  what the target lacks.
- **A link or a form in a row** (a `form-list`'s, a `section-iterate`'s, also in a row's dialog) posts the row's values of the parameters its screen declares, and
  the transition has them. The answer `url="."` keeps the page as it was opened all the same: a parameter that the transition left
  as posted and the response does not name has the page's own value, or none, also when the link names it (`parameter`,
  `parameter-map`), which is for the transition. Name it in the response (`<parameter name="taskId"/>`) where the link or
  form is to open the row's record, or a preview of what was typed; what the transition sets, or sets to null, is what the page then
  has. The answer of another screen's transition opens that screen for what is posted, as ever, and so does the answer to a form of the
  page itself, in no row: the page is then opened for what was typed.
  A page opened by a saved find (`?formListFindId=`) stays opened by it: the address keeps the find, not the find's values, so a find that
  is changed later goes on to apply.
- **What an app's page is opened for is a parameter of its root**, not a preference or a session attribute: one organization or
  household of several, which two tabs may have open at once. Declare it on the app root, settle and check it in the root's
  always-actions, and say `required-on-write` when a write must name it; forms, links, requests and Clear carry it
  ([Qvt-Client, Page parameters](../ui/Qvt-Client.md#page-parameters)). A `.qvue` screen sends requests with `moqui.request`, or its own
  `fetch` with `moqui.tabHeaders()`, and takes `moqui.withPageParameters(url)` for a download or an image, and `moqui.askOutside(url, open)` to open another site from a script. The check that the user may have
  the value is the root's and the services', as for any parameter: the header is only a request's word.
- **A form's `map` falls back to the context.** A field missing or empty in the map takes the context's value, so an
  empty map does not keep a form blank, and an Edit form that `extends` an Add form in a list row reads the row's
  values. Do not keep a page variable named like a field of a form on the page unless the form should show it.
- **The screen context holds data, not functions.** A `set` of an arrow function fails when the context is
  converted; compute the values instead.
- **A transition with no actions is a link.** The form that targets it renders as a GET link form (`m-form-link`),
  which does not post a row-selection's checked rows. A row-selection action that opens another screen with the
  selection needs at least one action in its transition (Products' `bulkPrice` normalizes the id list).
- **The ticked rows of a `list-mode` row-selection are one comma separated text**, for one row and for all of them. Split it
  (`typeof ids === 'string' ? ids.split(',') : Array.from(ids || [])`) or hand it to a `List` parameter of a service, which does;
  `Array.from(ids)` alone takes it a letter at a time. A spec posts the text, not an array.
- **A bulk action's field has a name of its own**, not that of a `parameter` its list is filtered by: `url="."` answers with the
  screen's parameters as they were posted, so "Assign to" posted as `assigneePartyId` then shows that assignee's rows alone. Post
  `toAssigneePartyId` and hand it on in the transition (`moqui lint --screens` fails the other).
- **A transition names the HTTP method it takes**; any other is a 405 before its actions run (OWASP ASVS 3.5.3 and 4.1.4;
  mr-boss's `InProcessProofs`, mr-pass's `SourceRules`, and the `TransitionMethods` of mr-marble, dev-aide and the example refuse one that
  names none). A `get` one takes a HEAD too. One that names none takes GET, HEAD and POST; only `any` takes PUT, PATCH and
  DELETE, which the REST transitions dispatch by. Choose it by who calls it, not by its name:

  | The transition | Declare | Because |
  |---|---|---|
  | Changes something | `method="post"` | Forms, `hidden-form` links, `editable`, boards, calendars and trees send a POST, and a link to it is a form |
  | Only reads, for a drop-down (`dynamic-options`), a link, an image, a `dynamic-dialog`, a tui `source` or a `moqui.request` with no method | `method="get" read-only="true"` | Those send a GET. An `m-drop-down` of a `.qvue` posts unless it has `options-method="get"` |
  | Only reads, for a `form-list`, a `default-transition`, a `dynamic-transition` or an `editable-load` | `method="post"` | They post in every client, whatever the transition declares |
  | Only reads, for a `form-single` or a `hidden-form` link | `method="post"` | The browser client sends a GET to a `get` one, with the fields in its address and without the session's token, but the `html` render and the terminal always post: there it would be a 405 |
  | Only reads, and both a link and a form call it | `method="any" read-only="true"`, with a comment that says so | The one use of `any` |
  | Has no actions | `method="get"` | It is a link |

  A page's own actions write nothing either, whatever its parameters, and start no work that a link on another site must not
  (a test that signs in to a server, a run of many calls): the button's POST, or the step before, does it. What a page shows once
  (a new link, a code, a test's result) is made by the POST and kept in the session until the page reads it (mr-boss's
  `template/ShownOnce.js`, basic-comms' `template/MailTest.js`). In a spec, `render(path, parameters, null)` is a GET: give
  `"post"` for a transition that acts, above all where the test expects a refusal, which a 405 would seem to be. The
  framework's `TransitionMethods` checks the framework's own screens, and names the few that write on a GET. A component's own
  spec reads its screens with the same reader (`component://framework/test/TransitionReader.js`; mr-marble's
  `test/TransitionMethods.spec.js` is one).
- **A save that need not load the page again**: `background-submit="true"` on the form-single, with the transition's answer left at
  `url="."`. The page stays, with other forms' edits and the place on it. Only when all of these hold, since nothing draws what else
  changed: no title, header, status, list, total, history or other form of the page (its parent screens included) shows what is saved;
  the save does not change which fields, choices or buttons there are; the service stores the values as typed (no default for an empty
  one, no rounding); and the form posts no version of its record or key of the operation (`lastUpdatedStamp`, `expectedRevision`,
  `operationKey`), which the next save would send again. Settings and preferences are the usual case. When what changes is in one
  `dynamic-container`, name it in `background-reload-id`: it loads, and not the page.
- **After a save that is answered with its page, only what changed is drawn** ([Qvt-Client](../ui/Qvt-Client.md), Pages updated in
  place): what is typed elsewhere, open boxes, comments being written and the place on the page stay. Every screen does so with nothing set,
  but for a server-static one. The transition's answer stays `url="."`. What a screen has to do for it:
  - What a save ends (the row that was chosen, a preview, a scan, a review) goes from the address with it: name its parameter in the
    response with `from="null"`. One that the answer does not name stays.
  - A part that a section may come before (a message, a list with its first row) needs an `id` on its box or container, or it is made anew
    then, with what is typed in it.
  - A `.qvue` panel that shows something the saves change has a `shellRefresh()` method that reads its data again. One that posts by
    itself calls `moqui.inPlace.reload(this)`.
  - A list with fields in its rows whose rows are not values of one entity names its `key-fields`, by which typed text finds its row again.
  - A picture or file that a save replaces has an address that changes with it (`&v=<its id>`).
- **Opt out with `update-in-place="false"`** on the `screen`, with the reason in a comment, where the page must be made anew after each
  save: it shows something once (a new token, a code, an invitation link, the results of a run), or it cannot be made the same as when it is
  loaded anew. It is for the whole page, so not for one part that could have an `id`. What is shown once has the class `m-shown-once` either way.
- **Check a new page with saves once**: do each kind of save it has, with half a comment typed and a box open, which must stay, and
  compare it with a fresh load of it in another tab: its text, the values in its fields and what its forms would post
  (`moqui.watch.forms()`, the `fields` of each). Save twice in a row with each form that posts a version or an operation key, and in a
  list that is one form after a row has left it.
- **Open a dialog after a reload** with the `_openDialog=<dialog id>` parameter, for "edit this row" links that reload
  the page with the row selected, and for a "Review" transition whose answer (`url="."` with `_openDialog` in its
  `parameter-map`) hands back what to review: both clients open it, a server-static screen too.
- **Links:** `target-window="_blank"`, not `target`. Other screens of the app through `sharedLinks`, not literal
  paths. A link, form or drop-down that names a transition its screen does not have is drawn disabled or
  without choices, and no error says so: a screen that takes in a section of another file (`section-include`, a form's
  `extends`) needs the section's transitions too. mr-boss's and mr-marble's `LinkTargets` spec finds one, with the
  framework's reader (`component://framework/test/LinkReader.js`).
- A form-single posts its own fields only. On a page with a `required` parameter (its screen's or that of a screen over it, as a tab has)
  each form whose answer shows the page again has the parameter as a `hidden` field; without it the transition runs without the record and
  the page is not found. It is not needed where an `always-actions` sets the parameter, nor in a form-list, whose forms post the parameters
  of the page's URL too. In a row of a list whose rows have a value of the same name, the field and a posting link take the page's by
  another name (`pageWorkEffortId`). mr-boss's and mr-marble's `LinkTargets` spec finds a form that does not send it.
- An `always-actions` runs before each transition too, so a value it sets takes the place of one posted by that name: a form's choice that
  has the name of the page's own parameter is posted by another name (Marble's EditAgreement: `signerPartyId`).
- **A `conditional-default` reads only parameters and permissions**, never a value an app root's `always-actions` set
  (`appRoot`): the browser shell's menu walk chooses the default subscreen before any actions run. A link to such a screen
  names the tab (`Customer360/ServiceOverview`) or carries the parameter.

### Tools for agents

A screen whose content is a component of its own (`.qvue`, a `tui` template) shows an agent little: give it tools
([JS-Screen-Scripts](JS-Screen-Scripts.md#tools-for-agents)).

- **Read first.** Start with one tool that reads the content as text with its ids, and then the few that change it. A
  list, a form or a button needs none.
- **The logic is a service or a script module** that the screen's own transitions use too, so a tool and a button do the
  same, with the same checks.
- **`document` only for one open or versioned document**, since the user is asked once for it. A save to other records, a
  deletion, a message and an invitation are tools that ask each time.
- **The card is the user's only look at a write.** Give the tool a `title` that says what it does, a `preview` where the sim
  cannot show the change, and for a document `readers`, the service of its kind that tells who sees it
  ([Assist](../ai/Assist.md#screen-tools)).
- **A change of a document can be taken back**: return the `inverse` and write the `take-back`, which leaves out what
  someone changed since.
- **Say how to work here in `agent-skill`**, in a few sentences: the agent reads them with the tools when it comes to the
  screen, each time a conversation does ([Assist, Screen tools](../ai/Assist.md#screen-tools)). What is longer goes in a
  skill file that it names. All of it, with the tools' descriptions and parameters, is held to 8 tools and 4,000 characters.
- **Say what is shown now** with `<m-screen-context :state="{selected: ids.length, range, unsaved}"></m-screen-context>` in
  the component: up to 20 short values by name, which an agent has with each message. Never a secret or a content that is
  opted out of AI.
- **Screens on one contract share the tools** by `agent-tool-include`, each only those it can serve.
- **Test** what each answers and refuses with `agentTool` ([JS-Testkit](JS-Testkit.md#agenttool)), in the component of
  the screen.

### A framework screen under an app's root

An app shows a framework screen (System's administration screens, the Dashboards screens) under its own root instead
of copying it, as IronStone Admin and Insights do. The two contracts are
[Mounting the administration screens](../../runtime/components/base/tools/README.md#mounting-the-administration-screens)
and [Mounting the report screens](../tools/Monitoring.md#mounting-the-report-screens); the record of the two moves,
with the findings behind these rules, is [plans/archive/Admin-Screens-Down.md](../../plans/archive/Admin-Screens-Down.md).

- **Three ways**, chosen by what the app's authorization rows name, what the framework screen has and what the app
  adds:
  - **By location:** a `subscreens-item` of the app's area names the framework file, and the app has no file. Only when
    no grant of the app names the screen or a transition of it, the screen has no transition that is the instance
    administrator's alone, and the app adds nothing.
  - **A thin wrapper** at the app's own location: `include-screen share-scope="true"` and one `transition-include` for
    each transition the app offers. A transition that is not taken in does not exist on the app's route. This is the
    way when a grant of the app names the screen or its transitions, and when the framework screen has transitions
    the app must not offer.
  - **A screen of the app's own**, with its own `actions` and transitions, around the framework screen's named
    sections and forms (`section-include`, `form extends`). This is the way when the app adds something inside the
    screen: an organization as a filter or a scope, a column, a box, a check before an action.
- **A grant names the app's own screen, never a framework location.** A grant on a framework location opens it under
  the framework's own app too, past that app's check. An app's inheritable always-allow on its area skips every check
  below it (transition, service, entity), so a transition the app must not offer is kept off its route, not refused
  on it.
- **Mount context is data, never authority.** The app's root sets the map (`adminMount`; `reportLinks` and
  `reportPolicy`; `mountPolicy`, the [parts and words](../ui/Qvt-Client.md#parts-and-words-of-a-mounted-screen) of screens of
  basic-comms and of other apps) in its `always-actions`, so that transitions read it too, and the framework's own roots set it to
  null, so a request parameter never supplies one. It says where links go and which values of the app's policy apply.
  What a value allows is enforced by the transition, which reads the map and never a parameter, or by the service it
  calls; a list of what is offered gives no right. A service's context is its own: a module function an app calls
  from a service sees no mount, so the service passes it what it needs (a range, fixed variables).
- **What the engine does** that an author of such a screen meets:
  - A form nested in a field of an extended form is the other screen's and is not found: override that field with a
    form of the app's own. A field of an extended form-list is replaced whole by a field of the same name, and
    `section-include` reaches a section nested in another.
  - Two paginated lists on one page share `pageIndex`. Show the second in place of the first, by a parameter, not
    beside it.
  - A link carries every parameter its target declares that is in the linking screen's context (a page index, a range
    of dates, a find value), and a screen mounted by location declares all of its parameters on the app's route. An
    empty value in the link's own parameters leaves one out: a list that links another screen's record sends its own
    find values empty, as a link that leaves a mode does. A menu entry or tab carries them too, but one for a screen
    other than the one shown leaves out the list's page, page size and sort (`pageIndex`, `pageSize`, `pageNoLimit`,
    `orderByField`).
  - A screen path that names the app's root (`//Admin/...`) does not resolve where a spec renders with the app's root
    file as the root. A mount's routes are relative to a screen of an area, which holds under any root.

### The archetypes

Follow the style guide's archetype for each screen, as the Projects app does. In particular:

- **Record header** on detail and 360 screens (style-guide §3.3, §3.4), as in `Projects/Projects/ProjectDetail.xml`:
  `m-record-header` holding `m-record-title` (a key chip, an h5 name and a caption of facts),
  `m-record-status` (a `status-bar` or a state chip), `m-record-foot` (tags, links) and `m-record-actions`. Readers
  see the same header with fewer actions, not a separate label stack. Actions with no facts beside them stand in the
  status-bar's column (`m-record-status m-status-with-actions`), not in a foot of their own.
- **A record on one page**, without tabs: `m-record-body` holding `m-record-columns` with `m-record-main`,
  `m-record-side` (the side boxes) and `m-record-last`, in the order a phone shows them. The side boxes are a column at
  the right when the page itself, not the window, has 1100px. Its facts are `m-field-text` rows in the groups of an
  `m-fact-grid`, as many groups beside each other as fit; `m-fact-wide` is a line under them.
- **One primary action**, chosen by status (Approve, Publish, Activate; New when there is no record yet):
  `btn-type="primary"` on a link, `type="primary"` on a `container-dialog`. The other actions go in a `button-menu`
  "More" with `icon="more_horiz"`.
- **An action the user lacks the authority for is shown disabled, not hidden** (`disable-condition` with a
  `disable-message` in the user's words, on a `link` or a `container-dialog`), so they see it exists and can ask for it:
  "Exchange rates are maintained by a finance administrator of every organization" on Currencies' Add exchange rate. A
  screen's actions read the authority from the service (a `may*` or capability flag), never decide it, and the service
  still refuses. Keep hidden (`condition`) what makes no sense in the record's state, row actions and More-menu items that
  would crowd every row or the menu, phone and terminal-only compact screens, and links into an app the user does not have.
- **Ends and deletes** use `btn-type="danger"` and a `confirmation` that names the record. Activate, publish and generate
  confirm too.
- **Action keys** (`shortcut="h"` on a `link`, a dialog or a `submit`) are for apps whose users work from the keyboard:
  one letter an action, the same letter for the same action on every screen of the app, never a key the clients keep
  (`moqui lint --screens` reports one). The browser shows the key in the button and the terminal on its key line
  ([TUI, Keys](../ui/TUI.md#keys)). A `status-bar`'s status moves take theirs in `shortcuts="OrderApproved:a,
  OrderCompleted:F"`, and ask in the browser when changed by the key. A dialog with a key on a page whose cursor starts in a field for scans
  or codes has a `confirmation` on its `submit`, as the letters and the Enter of a code can open and send it. An entry row is a `form-single` with `focus-field` posting to a transition that answers `url="."`:
  the cursor comes back to that field after each save, in both clients.
- **Landing** screens use `number-card`s in a `dashboard`, each linking to a filtered list, shortcut buttons with one
  primary, and an empty state that offers the first steps (Create, Import). The screens an app home features are
  `nav-card`s in a `dashboard`: an icon, a title, one line of text and up to three child `link`s.
- **Tabs** use `subscreens-panel type="tab"` (or `subscreens-menu type="tab"` with `subscreens-active` inside a tab)
  with an explicit `menu-index` on each item, in the design's order.
- **Do not wrap one button in a box.** A box whose body is a single dialog button belongs in the header's actions or
  in the `box-toolbar` of the box it acts on (Add component on the Draft changes box).
- **Hide empty boxes** with a section condition, and show an empty state where the user needs to know why there is
  nothing ("This product has no manufacturing method yet. Start one with New method.").
- **"Not available"** states link back to the list.

### Lists

- **Phone columns on every list** a phone sees: `columns type="mobile"` with two columns. The first holds the record
  link and its name; the second the amount or state and the row actions. Products' first pass gave many lists only an
  ID and a state, so phone users could not see a product's name or a price's amount.
- **The first column is the record link.**
- **Names, not IDs:** `display-entity` (`mantle.party.PartyDetail` with `text="PartyNameTemplate"`,
  `moqui.basic.Enumeration`, `moqui.basic.Uom`, `moqui.basic.StatusItem`), or a `*Name`/`*Text` the service returns.
- **Amounts** with `currency-unit-field`; quantities with `display format="#,##0.###"`. A column whose `default-field`
  shows a number (a currency, or a number format) is right-aligned by default, so write no `align`; write
  `align="right"` only where the number is shown in a `conditional-field`.
- **Write no default.** A list with no `transition` draws no row form (`skip-form` unset), and one with a transition
  draws it; its find fields are in the Find Options dialog (`header-dialog` true); a drop-down in a `header-field`
  offers an empty choice (`allow-empty`). Write `skip-form="false"`, `header-dialog="false"` or `allow-empty="false"`
  only to change that. These differ from Moqui Java (Big-Reviews1 4.3, [Parity-Diffs](../../plans/Parity-Diffs.md));
  the XSD documents each rule, and `moqui lint --screens` warns of a value that says nothing.
- **States as chips:** a `status-chip` element, never a `render-mode` with a hand-written `q-chip`: `<status-chip
  text="${stateText}" color="${stateColor}"/>` for a state the service names and colors, `<status-chip
  status-id="${statusId}"/>` for a StatusItem, whose description and `statusColor` it reads. It writes every mode: the
  chip in the browser, the colored text in the terminal and the text in print, CSV, XLSX and text exports. Colors are
  the status color map (style-guide §5.2): waiting on us `warning`, under way `primary`, in transit `info`, finished well
  `positive`, rejected or written off `negative`, cancelled or closed with nothing left to do `grey-7`. A status's color
  is seeded on its StatusItem (`statusColor`), not kept in an app's map; a `color` at the call is for a state that is
  not a StatusItem, or a status that means something else in that app. Where a `render-mode` is still needed, a `tui`
  text must be JSON produced by `JSON.stringify({t: "text", text: ...})`, never JSON with `${}` pasted into it.
- **A record's key before its name** in the header card is the filled chip: `<status-chip id="InvoiceKey"
  text="${invoiceId}" look="filled" style="q-mr-sm text-mono"/>`, grey in the browser and strong in the terminal, with no
  color. The value of a `${}` is never translated, so an id is shown as it is.
- **These chips stay by hand**, as each is more than one text in a color. The terminal and html say what the chip leaves
  to its place on the page (Capacity's "over", ProductionCosts, EmployeeAdvances, Employee360's employment and badge,
  Supplier360's approval); a caption or an icon follows the chip in its cell (the two Downtime lists, the built-in models,
  Portfolio); or the chip holds something else (CommitDetail's short id with the full one as its title, WorkItemDetail's
  running time, the Inbox message's status as HTML, a project's key beside its color). Several chips in one cell are by
  hand too. A chip left out when its text is empty (`${loadText ? '<q-chip ...>' : ''}`) is no such reason: `status-chip`
  writes nothing for an empty text, so one still written that way is work left.
- **Row actions in the row** (style-guide §4.4): inline `container-dialog`s for the common actions (Schedule, Correct,
  End), and a "More" menu for the rest; not a box of per-row forms below the list.
- **Bulk actions** are `row-selection` actions on the list, not a separate screen where the user types IDs.
- `paginate` long lists; `select-columns` on main lists.
- **Pagination comes from the service.** A list a service pages returns its `<list>PageIndex`, `PageSize`,
  `PageMaxIndex`, `PageRangeLow` and `PageRangeHigh` (`ProductsLib.page`, Accounting's `find#Records`). A short,
  bounded list (a preview's findings, an audit trail, a document's lines) is `paginate="false"`. Never set the page
  fields by hand to fake one page: Accounting P2 had sixty such lines. The keys are named for the list the form-list
  shows (`list="slipRows"` reads `slipRowsCount` and `slipRowsPageMaxIndex`), not for the service's out-parameter it was
  copied from; `moqui lint --screens` fails a paged list whose screen sets another list's keys. A list the service cuts at
  a limit says so ("Showing the first 500"), and a list drawn with more than `screen-facade@list-warn-rows` (500) rows and
  no page keys is logged as a warning.
- **A row action's dialog id carries the row's key** (`EditLine_${acctgTransEntrySeqId}`); a fixed id repeats on
  every row.
- **Columns by width.** The browser leaves out a list's lowest-priority columns as the window narrows and puts them back as
  it widens, within the columns the user chose and never a column the list is filtered by ([Qvt-Client, Lists by
  width](../ui/Qvt-Client.md#lists-by-width)). Order the columns by importance and let the default decide: the first column
  stays; links (a party, a product), buttons, numbers, statuses and the first column of names next; then short columns (ids,
  dates, codes); long text goes first. Where that is wrong for a list, give its field a `priority` (1 kept longest).
- **Text wraps; tokens do not.** A long name in a cell wraps to a second line; an id, a date, an amount and a status word keep
  their line. Give a field's widget the style `m-clip` only for a free text whose whole value belongs to the record (a long
  description, a note in a dense list): it keeps to one line, whole on hover or a tap. `m-wrap` lets a field that would keep its
  line wrap.

### Inputs

- **Choose records with server-search drop-downs:** `drop-down` with `dynamic-options transition="choices"`, through
  the shared choices transition, which also returns the label of the selected value. A server search from no letters
  is the default (`server-search` true, `min-length` 0); write `server-search="false"` for options loaded once and
  filtered in the client. Opening a picker chooses nothing. A hand-written `m-drop-down` in a `.qvue` searches from
  `:server-min-length` (0 unset). No text inputs for IDs, and no drop-downs that load every record. The choices service is a table of
  named sources, like an operations table: each finds its authorized rows, searches its fields in the query (§4), and
  reads a selected value outside the page on its own; an unknown choice throws. For the label of a field's current value the
  page (qvt, html and tui, and their clients) asks with that value as `term` and as `selected`, takes the option whose value
  it is, and shows the bare value when none is: a source finds a row by its value or adds the selected one. Give the field's
  value as `selected` in the `parameter-map` too, for the searches after that. A spec calls every choice once with a selected
  value that is not in the page.
- **Closed lists** (languages, currencies, units, types) are drop-downs from the server's options.
- **Wording:** dialog titles and buttons in the user's words, saying what they do ("Edit category membership",
  "Review price changes"), not form names. Hints go in `tooltip`, not in the field title ("Through", not "Through
  (exclusive)"). Option labels are words, not code tokens (`financialType`). Titles in sentence case.
- **No implementation words in the UI:** "phase", "later", "scheduled", "placeholder". An area that is not built is
  left out of the menu, and its page says what it is not yet, in the user's terms.
- Group related fields with `field-layout`, `field-row` and `field-row-big`; a wide dialog uses two columns.

### Words inside an expression

The words that an expression of a text shows are localized too, each by a `LocalizedMessage` row of its own:
`text="${ready ? 'Ready' : 'Not ready'}"` needs the rows `Ready` and `Not ready`, and
`Order ${orderId}${late ? ' (late)' : ''}` the rows of the whole text and of ` (late)`, its outer space included. This
covers a branch of `?:`, a side of `||` or `??`, the right side of `&&`, a part joined with `+`, and a value of a literal
map or list read by a key (`({d: 'Day', w: 'Week'})[unit]`). It applies wherever a text is localized and then expanded: a
screen's texts, a `<message>`, a service's `<return message>` and `ec.resource.expand`. What is compared, passed to a call
or in a template literal with a `${}` of its own is not localized, nor is a URL, a parameter's `value`, a `visible-when`'s
`value` or a style. A sentence of 256 characters or more has no row, so it stays English with the words in it: write a shorter one.
Whole sentences translate better than pieces: prefer `${late ? 'Order is late' : 'Order is on time'}`
to words joined to a shared rest.

### Screens an agent can tell apart

An agent finds a screen by its title. Where several titles are easily taken for each other, such as Metrics and
Artifacts, give each screen a `description`: what it is for, in a phrase of at most 120 characters. The agent's search
shows it beside the title when it finds more than one screen. People do not see it, and it is not localized.

```xml
<screen default-menu-title="Metrics" description="Pick one metric by name and chart it over time">
```

### Text that AI may not read

Assist reads and works the page the user has open and renders screens of its own. Mark with `ai-opt-out="true"` what no model may have,
on the field, the `section` or the `screen` ([Assist, AI opt-out](../ai/Assist.md#ai-opt-out)); in a `.qvue` put
`data-ai-opt-out="section"` on the element. The mark holds for the dialogs and menus made in it.

- **A secret shown as text always has it**: a token, a key, a password or codes made just now, a pairing code, the key of an
  authenticator. Put the value alone in a section, so that the words beside it can still be read:

  ```xml
  <section name="NewTokenShown" ai-opt-out="true"><widgets><label type="pre" text="${newToken}"/></widgets></section>
  ```

- Show such a secret on the page after the redirect (`ec.web.sessionAttributes`, removed as it is read), not in a message:
  an agent that makes the request reads its messages.
- A secret the user types goes in a `password` widget, or its field has the mark.

Assist acts on the lists and forms of XML screens by itself. In a `.qvue` it does no act on a control with a handler of the
screen's, as it cannot tell a toggle from a save. `data-ai-act="view"` on the element around a control says that it only changes what
is shown and never sends anything, `data-ai-act="view opens"` that so does all it opens
([Assist, Acts in the page](../ai/Assist.md#acts-in-the-page)). A dialog or a find is one it may use only when the screen it
loads reads alone: put what writes in a transition, not in the actions of a screen.

### Hygiene

- The XML declaration, the component's full license header (copy it from a neighboring file; a one-line "See
  LICENSE.md" is not it) and a final newline in every file; one element per line; 4-space indentation. A rewrite of a
  placeholder keeps its header and its section's `menu-image`.
- Lint every changed screen (`moqui lint --screens` with a report file) and keep its idiom count from growing.

## 6. Vue single-file screens (`.qvue`)

- Use one only when the XML widgets cannot express the screen (the variant builder's matrix, a board or calendar
  beyond `view-board`/`view-calendar`, a flow beyond `view-lanes`). Prefer extending a widget (style-guide §8.1) when several screens need it.
- A `.qvue` sits beside an XML screen that declares `render-modes` and `server-static`, and keeps its transitions,
  parameters and authorization in that XML. It has a `tui` twin: a `<Name>.tui.json` beside it (usually one `component` node
  registered by name, as the gallery's `Board.tui.json`), or a separate XML screen (`VariantBuilderTui.xml`).
- Use the `m-*` inputs and the shell's feedback (`moqui.notifyMessages`, a `$q.dialog` confirm) so it looks and
  behaves like the XML screens: one primary button at a time, a count in the confirmation of a bulk action, result
  boxes only when there are results.
- The gallery's `Board.qvue`, `Calendar.qvue` and `QuickTask.qvue` (`runtime/components/dev/example/screen/Gallery/`)
  are the patterns.

## 7. Tests

There are two suites ([The two suites](../Build-Test.md#the-two-suites), the
[testing skill](../../.agents/skills/testing/SKILL.md)): the **regression suite** (`test/`), small rule tests, of which
the specs of what you touched run while working and before a commit, and the **acceptance suite** (`test/acceptance/`),
complete scenarios run on a schedule, before a release or when asked. Say which suite a new test goes in, and why.
Regression tests check rules, not pages: write one for a business rule you add or change (its result and its refusals)
and for a bug you fix. What to run before a commit, by what changed, is the
[pre-commit skill](../../.agents/skills/pre-commit/SKILL.md). The whole regression suite, `./moq test-apps`, with the Rust
checks when a change reached a crate, is [the full run](../Build-Test.md#the-full-run): once at the end of a batch or
work session, for all of its commits.

### Server specs (`test/*.spec.js`)

- Each expression statement **directly** in `then` or `expect` is a condition. A comparison inside an `if`, a loop or
  a helper function is not checked. Products' first shots specs had their page checks in `if` blocks, and those
  checks never ran (F46). Use `assert(condition, message)` for a nested check, or compute a problem string and compare
  it at the top level.
- **No full walks.** No regression spec walks every screen of an app or of all apps, or renders every screen in every mode; these
  have been deleted before and keep coming back. Rendering as such is the framework's (its goldens and `moqui lint
  --screens`); a sweep is an acceptance test, one per app per mode. A screen is rendered at most once in each mode
  across the regression suite, and that one render carries all of its
  checks (content, access, a value that must not show). Render a screen in a second mode only where the modes differ,
  that is, where it has its own qvt or tui template (`.qvue`, `.tui.json`, a `render-mode` section); say which
  template the check covers. A screen whose content depends on data needs a check text present whatever the data.
- **A widget that fails renders its error into the output**, not into `errorMessages`: a check of status 200 and no
  error messages passes a broken page. Check the output for `Error rendering` and `Exception in render`, and check
  a text the page shows. List rows are in the html render; a qvt render needs `withStaticData()` and the app root with
  `lastStandalone: "-2"`, and a chip that has only qvt and tui texts is in neither html nor print.
- **Access is checked per rule, not per service or route.** An access rule gets one holder and one non-holder on one
  verb of the rule, and another organization's record refused, in the app's one access spec (about seven features,
  with authorization on; no `where:` doubling of authorization on and off). An access or isolation walk over every
  route and group is an acceptance test. **The negative case must fail for the permission:** use the same parameters as a
  positive case that succeeds, or compare a reason code. A helper that counts any error as a refusal passes on a
  validation error (Accounting's `store#DraftEntry` without its fields was "refused" for everyone).
- A spec of a control's absence also checks its presence for a user who has it: Accounting checked that readers do
  not see "New batch", a button that was named "New journal batch".
- Spec helpers an app's specs share (sign in as a user, the demo record ids) go in one place, not a copy in each spec;
  four copies of Accounting's demo ids disagreed about an account.
- A spec line that begins with `(` or `[` continues the line before it (no semicolons): compute the value in `when`
  and compare it in `then`.
- A Mantle spec creates its own data and does not depend on BOSS.
- Run the specs of the screens and services you touched while working and before a commit (`./moq test <component> --spec
  ...`), and `./moq test-apps` once, in the full run at the end of a batch or work session. Run an acceptance test only
  when the user asks, or when you add or change one.
- **Keep a spec fast.** A regression spec runs in well under a second as a rule; one over 15 seconds fails the run,
  and a component over 1.5 times its budget (`test/budget`) fails it too
  ([The regression budget](../Build-Test.md#the-regression-budget)). Cut duplicates or move the scenario to
  acceptance rather than raise the budget, which needs the user's agreement.
- **A test earns its place by the regression it catches.** Do not add a feature that repeats another with a different
  user, mode or flag (`where: both` doubling, every role of a group) unless that difference is the rule under test.

### Client specs (`test/client/*.spec.js`)

- **No screenshot specs.** A spec asserts what a page shows; it does not save images that no one compares or looks at.
  To look at a screen, take a screenshot while working (the browser tools, or `page.screenshot` in a spec run by hand)
  and do not keep it in the suite. A failed browser feature still writes its own `failed-*.png` for debugging.
  A phone-width (390 px) check is an acceptance test; a theme is checked only where a feature depends on it.
- Open the browser pages in `setupSpec`, one per user and width. Module variables are not shared between cases.
- **Walks.** An app's golden-path walk is a journey (`test/journeys/`, [Build-Test](../Build-Test.md#journeys)); until one is
  approved, the regression suite keeps one client walk per app (`test/client/`), kept current. Every other
  walk is an acceptance test (`test/acceptance/client/`): a plan's "usable when" scenario, server side through the screens'
  transitions or in a browser, a phone-width check, an access or isolation walk. A walk has a user with only the
  needed grants, every click a user makes, and an assertion of the result.
- Click what the user clicks. A menu item that holds a dialog or link is a `q-item` around a button: click the button
  (`.q-menu button, .q-menu a`), not the `q-item`, which does nothing (F43 was this test mistake). Scope a header
  menu to its own actions container: a 360 screen has more than one "More".
- Find rows by the record they show (a link with the record's id), not by position.
- Do not run client specs while editing the screens they cover: the run loads the spec files at its start and the
  screens as they change.
- A client failure that also fails at the commit before your change (for example a PDF without Chromium) is recorded
  as such, not "fixed" by changing the test.

## 8. Formatting and mechanical changes

- **JavaScript** (service scripts and specs) is formatted with Prettier, used as a one-off tool, not a dependency, with
  the repository's `.prettierrc.json`: `{"semi": false, "tabWidth": 4, "printWidth": 130, "bracketSpacing": false,
  "trailingComma": "none", "arrowParens": "avoid", "singleQuote": false}` with `--parser babel`. Prettier finds the
  file from the formatted file's directory; Prettier run with its defaults (width 80, `{ a }`, trailing commas) is the
  wrong style, as Accounting P1–P3's scripts and specs were. Spec conditions are found by syntax, so formatting a spec
  is safe. After formatting a service script, check that its module value is still the last expression.
- **XML:** only `XMLLINT_INDENT="    " xmllint --format`, then confirm with a canonical comparison (`xmllint --c14n` of
  both versions with blank text removed) that only whitespace changed before replacing the file. Another formatter
  writes `" />` and reorders attributes.
- **Scripted edits** assert that each old text is present exactly once before replacing it; a replacement that matched
  nothing looks like a passing change. Re-indent a moved block to its new depth.
- Commit per phase and per repository, with the tests run named in the record (`plan/impl-<app>.md`).

## 9. Checklist before calling a phase done

- Business rules in Mantle with Mantle specs; the app keeps access, context and settings; no pass-throughs.
- Access checked in services from permissions; restricted values left out of answers; out-parameters declared.
- Scripts: one module per area, named functions, the shared library, bounded queries, failure tolerance per item.
- No hard-coded currency, unit or language; dates in the user's zone; amounts rounded to their currency.
- Screens follow their archetype: record header, one primary, More menu, danger and confirmation on ends.
- Every list has phone columns with name and amount or state, names not IDs, amounts with currency, states as chips.
- Records chosen with server-search drop-downs; no typed IDs.
- Empty boxes hidden, empty states explained, user wording in titles and buttons.
- `tui` texts built with `JSON.stringify`.
- Every detail screen has the record header and a not-available state; every ending, bulk or irreversible action
  confirms, naming the record or the count.
- Screens that differ by record kind share a template; each screen declares only the parameters it reads.
- Mantle's services used or extended, not rebuilt beside them; service implementations in inline XML Actions, script
  modules only for complex logic; no caller-name guards, no self-guarding EECAs, nothing for tests in production files.
- The phase's regression tests for the rules it added pass, with the specs of what it touched, and `moqui lint
  --screens` has no new idiom sites. `./moq test-apps` and the budgets are the full run's, after the plan's last phase. The plan's "usable when" scenarios are acceptance tests to write, named in the
  plan; running them is not part of done.
- A mechanical pass over the changed files:
  - `isInGroup(` in a service or script;
  - `PageRangeHigh` set in a screen;
  - `toISOString` in a script or spec;
  - `getStackNameString`, `ec.user.randomString` for an id, `ec.context.putAll(ec.resource.script(`, and a
    `component://.../test/` location in a `service/` or `entity/` file;
  - `like` without `ignoreCase`, and a `limit` before a JavaScript filter;
  - a form whose `transition` is not on its screen;
  - more than one `type="primary"`/`btn-type="primary"` on a screen at a time;
  - `" />` and the one-line license header in XML, and a long `parameter-map` or expression that could be named once
    in `actions` (report options, a record's link parameters);
  - Prettier with the repository's config shows no change.
- The design and implementation records updated: what was built, the commits, the findings, and what is left for later.
- What the phase made reachable is recorded in the attack surface map, in the application's file:
  [Attack-Surface-Apps-BOSS](../../runtime/components/addon/mr-boss/docs/security/Attack-Surface-Apps-BOSS.md) for mr-boss and the Mantle services staff reach,
  [Attack-Surface-Apps-PASS](../../runtime/components/addon/mr-pass/docs/security/Attack-Surface-Apps-PASS.md) and its two companion files (Commerce, and
  Forum and Smithy) for mr-pass and the Mantle services its operations reach. A framework hook the phase added goes in that area's framework file
  ([index](../security/Attack-Surface.md#the-files)), never in the index.
  Commands in a record name no machine's paths (`/Applications/...`, `/tmp/...`): point to [Build-Test](../Build-Test.md) for
  the Chromium setting, and to a report file of the reader's choosing.
