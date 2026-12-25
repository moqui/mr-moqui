# Order and Task screens, and custom fields, before the release

Status 2026-12-25: built and merged, but for answers to a notice by mail, which are past 0.1.0 ([Future-Plans](../Future-Plans.md#answering-a-work-items-notice-by-mail)); archived. What each batch did is in [Batches](#batches); small points left are in
[Future-Plans](../Future-Plans.md#small-points-left-by-the-order-and-task-work), the gateway checks that need real accounts in [Testing-Needed](../Testing-Needed.md). Approved 2026-12-23.

## Settled before building

These win over the text below. O2, T1 and T3 were confirmed by the user on 2026-12-23.

**Lanes and files.** Framework: `crates/`, `runtime/components/base/`, and in mr-mantle only the `custom-fields` attribute on entities.
Orders: `mantle/order` services, the order screens and templates, the Customer Service, Sales and Commerce services behind them, and the
order grants. Tasks: work item and Projects screens, `Chatter.*` and `ChatterServices.xml`, `mantle/work` services, the timeline and
note audiences. A lane that needs a change in another's file asks the coordinator, or keeps it to a few lines and reports it.

**Orders**

- O1. Editable means placed, processing or held. Every edit checks the order's status, the line's shipped, billed and returned
  quantities and the revision again inside the service, whatever the screen showed.
- O2. An edit never authorizes, captures or voids a payment by itself. When the total no longer matches what is authorized, the alert band
  says by how much and offers the action.
- O3. An app shows amounts, margins and party details only as its own read allows today; the shared read never widens what an app shows.
- O4. The order desk reach is for sales orders of the user's own organizations. It is not a Sales read: no list, count, search result or
  link of Sales opens because of it.
- O5. A held order that was approved or sent before the hold still counts as approved: it changes, and is cancelled, only by a proposal,
  so a hold is no way round one. The same holds for each part of an order approved part by part.
- O6. Releasing a hold never authorizes a payment again that was authorized before it (the user, 2026-12-23). One not authorized yet
  is, as when the order is placed.
- O7. Releasing a hold sends no message twice (the user, 2026-12-23). The order confirmation goes out again only when what it tells the
  customer (lines, prices, delivery, totals) has changed since the last one sent, and goes out if none was sent yet. The notices that an
  order was placed or approved follow the same rule. A person can still resend a confirmation.
- O8. A copy of an order cancelled as a whole has the quantities it was ordered with (the user, 2026-12-23), since it is copied to
  order again. A copy of any other order leaves out the lines cancelled whole.
- O9. The credit check counts a customer's other open orders whether they are held or not, as it did (the user, 2026-12-23).
- O10. The order desk may also request changes to an approved order, resend a confirmation and open a case, and never approves (the
  user, 2026-12-23). It releases the manual holds of the orders it may edit; credit and other holds stay with their approvers.
- O11. A Commerce store manager reads the orders of their own stores, with amounts and payments, and edits none (the user, 2026-12-23).
- O12. A new card is typed in only through the vault of the payment processor: the number and the security code go from the browser to the
  processor and are never sent to or stored on the server, which keeps the vault's reference and the masked card. Where the gateway
  that the order uses has no vault set up, the choice is there but disabled and says why (the user, 2026-12-23).
  Staff may type a number that a customer reads to them; the guide says plainly that their computers then fall under the card
  industry's rules (the user, 2026-12-23). No sandbox has been used: the checks are in [Testing-Needed](../Testing-Needed.md), most
  likely for the first sites that use a gateway, and PayTrace's card entry is off until one has checked it.
- O13. An approved order keeps its ship-to address, its facility and its lines in Marble's order screen and over REST too; they change by
  a proposal. Purchasing may still switch a line of an approved order to drop shipping, which moves it to another facility (the user,
  2026-12-23).
- O14. Marble masks a financial account's code but for the account's owner and a holder of `PAYMENT_NUMBER_VIEW`: on the account's edit
  screen, in the account list's optional column, and on the statement, payment detail and check stub printouts (the user, 2026-12-23).
- O15. An approved sales order is not taken back to Placed in Marble or over REST either; it changes by a proposal, as in BOSS. A purchase
  order still is, on both ways by the same rule (the user, 2026-12-23).
- O16. A check's stub has the account's code masked for all. Whoever may edit a financial account may give it to another owner, without
  `PAYMENT_NUMBER_VIEW`; an owner it was given to needs that permission to see the code whole (the user, 2026-12-23).
- O17. A proposed change of an approved sales order passes the seller's approval rules (discount, price floor, amount, free line, override)
  as the order did, for what the change alters: the rule's own approver decides, and a rule met stops the one-step apply. A cancelled line or a lower quantity at the same price asks nobody (the user, 2026-12-24).
  Who wrote the change decides it only where the rule allows self-approval, as for the order itself; the rules judge the order's real total after the change (2026-12-24).
- O18. Money that a payment gateway has taken is refunded, not cancelled: no void or cancel of such a payment by anyone, nor by cancelling its
  invoice, which first releases approvals not yet taken. A payment recorded by hand is still voided (2026-12-24, told to the user).
- O19. Cancelling an order releases the card authorizations it leaves (the user, 2026-12-24), as does cancelling a part whose
  authorization nothing else on the order needs. The cancel never waits for the gateway or fails by it; what is not released stays an alert
  for Accounting. This is the one exception to O2. On a **completed** order an authorization is not released, unless the order was paid another
  way and is **fully paid** (the user, 2026-12-24). Paid means a card payment captured, though the processor has not settled it yet, or a check or other
  payment received and recorded, though it is not cleared or reconciled yet; one only promised or authorized does not count. Read so: everything
  shipped is billed, and every invoice of the order is covered by such payments, other than the one released. This holds too for a partly shipped order that ends completed when the rest is cancelled or rejected: its left
  authorization is released once the order is paid so, by the daily job if not at once, and stands with the alert until then. The daily job, which also finds
  orders cancelled before this rule, asks the gateway first and releases only what is still only authorized; any other answer leaves it to Accounting (the user, 2026-12-24).

**Custom fields**

- F1. The column is `customFields` (`CUSTOM_FIELDS`). A key matches `[a-z][A-Za-z0-9]{0,59}`; anything else is refused before SQL is made.
- F2. Values as stored: text, list key, user and party ids as strings; a multiple list as an array of strings; whole numbers as
  numbers within 2^53; decimals as strings in one canonical form, since MySQL and SQLite would make a JSON decimal a double; dates
  `YYYY-MM-DD`; date-times in UTC at one fixed width, so they sort as text; yes or no as `Y` and `N`.
- F3. An absent key is null, and setting null removes the key. An update of `customFields` with a map changes only the keys in the map
  (a JSON merge patch), in one statement in the database. Replacing the whole document is not offered.
- F4. The entity layer checks key names and types; the definitions (options, limits, required, groups, screens) are checked by the
  services. A path that reads or writes `customFields` without the services (entity REST, auto services, export, agents' reads) applies
  the group limits too, or leaves the column out.
- F5. A failed index on a custom field logs an error naming the field and leaves finds working without it.
- F6. A write may name the type of a key as a find does (`"weight:number-decimal"`): the value is checked against the type and stored in
  its one form. The services always write that way, from the definition.
- F7. A copy of a record as the same kind (clone, from a template, split, the next of a recurring one, a renewal) carries its custom fields.
  A record made from one of another kind (an invoice from an order, a task from a request) does not: carrying values
  between kinds is for later ([Future-Plans](../Future-Plans.md#custom-fields)). Batch 11 brings the copies in line.
- F8. A bulk delete, update or purge is refused when a map given as its condition names a field the entity does not have (the user,
  2026-12-23), so a mistyped name cannot take every row. Finds, counts and lists drop such a name, as before. Moqui Java drops it
  everywhere.
- F9. An app's settings administrator may limit a field of their app's screens to groups that the app offers, and never lifts or widens
  a limit that a general administrator set (the user, 2026-12-23).
- F10. A general administrator (`CUSTOM_FIELD_ADMIN`) sees the values of every limited field. An app's administrator sees them only as a
  member of one of its groups (the user, 2026-12-23). Changing a value stays with those who may change the field.

**Tasks**

- T1. Completing is refused with open sub-items or an open blocker; the message names them. Cancelling is refused with open sub-items
  only, since a blocker is no reason to keep what will not be done.
- T2. The closing rules hold for tasks and project items, not for production runs, maintenance work orders or other work with its own
  status services.
- T3. A private note stays private to those who may read private notes, and to its author. Its existence is not shown to others: no count,
  notice, search hit, activity line or export row.
- T4. A command by email or commit has the rights of the person it is from, never more. One refused changes nothing and says why to
  the sender only.
- T5. Every way of changing a work item goes through the same services, so history, notices and rules are the same for each.
- T6. A refused completion names an item only to who may open it, and tells staff the number of the others. Someone outside the
  organization (a public tracker, a client) gets a general text with neither names nor numbers.
- T7. Completing an item completes its duplicates by the ordinary services, with their rules. A duplicate that repeats, or that the user
  may not change, stays open, and the message says so to who may see it.
- T8. The audit log keeps the id of the transaction that wrote each row, and the history groups by it.
- T9. A task shows priority, assignee, milestone, due date and estimate always, its other facts when they have a value, and all of them
  with a Show all switch on the page (the user, 2026-12-23).
- T10. A deleted task's logged time moves only to a task of the same project (the user, 2026-12-23).
- T11. Workflow by type and role (2026-12-24, recommended in the design; the user may change them): a project's manager passes the role limits
  of a move, nobody passes the flow; the roles on a field rule are those it leaves out; new statuses are open ones only; flows are shared by
  all organizations; a person makes an item in a first status of its flow, an import in any; the Default flow gets no roles or field rules.
- T12. Commands (2026-12-24, recommended in the design; the user may change them; what is said of mail is for after 0.1.0): one refused line of a mail refuses all its commands and keeps
  the comment; no answer when all went well; each organization has its reply account; commits log time only where an organization turns it
  on, and for who pushed their own commit; a mirror's commit completes items but makes no move kept for a role and logs no time; a private note is answered
  on the page and not by mail, and no mail is deleted; a word may name several items.
- F11. Custom fields on BOSS's screens (2026-12-24): an employee's fields belong to the employment, not the person (the user agreed); recommended, and the user may change them: fields of an
  approved order or issued invoice still change, as the company's own notes; client contacts see none; "one screen" is one record in one app.
- F12. Accounting fills in the custom fields of the customers it sees without the right to edit the customer's record (the user, 2026-12-24): who has
  `RECEIVABLE_EDIT` for an organization of the customer, and of a limited field only its groups. Name and contact information stay with who edits the record.

## Context

Two of the most used BOSS record screens need work before 0.1.0:

- **Order** (`mr-boss/screen/Shared/OrderDetail.xml`, mounted by Customer Service, Sales, Commerce, Purchasing, Warehouse and others).
  Boxes are stacked with little use of a wide window, and Customer Service's version is nearly read only. The aim is the functionality
  and information of Marble's order screen in BOSS's simpler design: common things on the page, the rest one click away in a dialog.
- **Task** (`mr-boss/screen/Shared/WorkItemDetail.xml` and the Projects screens around it). Facts are shown twice and the record is
  split over seven tabs. The aim is Redmine's features and page structure, with our widgets.

Custom fields came up as a Redmine feature. They are built once in the framework, for every main entity.

**Decided by the user (2026-12-23)**

1. Placed, processing and held orders are edited directly by users with the order edit permission. Approved orders, and lines shipped
   or billed, still change only through a change proposal.
2. Customer Service users with the right permission may edit the order and its lines, hold, release and cancel, add payments and promo
   codes, and take new orders.
3. Tasks get private notes, email and commit commands, workflow by type and role, and custom fields.
4. Custom fields are a JSON column on each main entity, indexed where the database can. A field may be tied to a screen, else it is
   shared. General admins manage shared fields; app admins manage fields for screens they have access to.

Decision 3 reverses two Projects design choices (`mr-boss/plan/design-projects.md` §16: two flows for all types; no custom fields in the
first release). That document is updated with the work.

Component paths are under `runtime/components/addon/` unless they start with `crates/` or `base/`.

## Part A: Order screen

### A.1 Gaps against Marble

| Area | Marble has | BOSS today | Plan |
|---|---|---|---|
| Parties, ship-to, method, dates, instructions, gift, terms | shown and edited | Sales shows some, Customer Service none | Customer and delivery box, Edit dialogs |
| Several parts per order | a block per part | Sales reads only the first part | Lines grouped by part, a delivery block per part |
| Lines after placing | add, edit in row, delete, close line, quick items | Sales: drafts only; Customer Service: none | Direct edit until approved, else Propose change on the line |
| Line details | list price, price source and history, reservations and lots, billed, returned | Sales: shipped and billed only | Line dialog |
| Totals by kind | not shown | Sales: tax only | Totals under the lines, from `get#OrderTotals` |
| Payments | add, update, authorize, gateway history | Sales: id, status, amount | Payments box and dialogs |
| Promo codes | add, remove | none | With the totals |
| Place, approve, hold, cancel, clone | yes | Sales only | Every sales-direction app, by permission |
| Shipments and tracking | list | tracking in Customer Service only | One Shipments box with tracking and links |
| Returns, cases, changes, child orders | returns, changes, child orders | split between apps | Linked records box with counts |
| Notes, files, emails, history, audit | boxes and a dialog | Sales: Chatter and Files; Customer Service: neither | Activity (Chatter), Files box, Audit dialog |
| Create invoice, create shipment, print | buttons | not in the sales-direction apps | More menu, by permission |

Left out on purpose: Un-approve and Uncomplete (they would go around the change proposal), the older in-place recurrence schedule, and
the legacy quote statuses.

### A.2 Layout

One body for the sales-direction contexts (Customer Service, Sales orders, Commerce) replaces three separate ones.

- **Header** (`m-record-header`): order id, name and customer; `status-bar`; a facts line (placed, customer PO, store or channel, ship
  by, owner, total, paid and shipped state); one primary action by status (Place, Approve, else the app's own, such as New case); More.
- **Alert band**, only when needed: open holds with Release, approval state, address or payment warnings.
- **From 1440 px, two columns.** Main (`row-col lg="8"`): Items with totals at the foot, Shipments, Activity. Side (`lg="4"`): Customer
  and delivery, Payments, Linked records, Files.
- **Below 1440 px**, one column: Items, Customer and delivery, Payments, Shipments, Linked records, Activity, Files. Lists use their
  `mobile` columns on a phone.
- The number cards go; the facts line carries what they said.
- **In dialogs:** Edit order, Edit delivery (address, method with rates, dates, instructions, gift), Line, Quick items, Payment, Gateway
  history, Hold, Propose change, Audit, Resend confirmation, Return.

The quote context, Purchasing, Warehouse, Accounting, Manufacturing and Maintenance keep their contents and actions. They take the same
header with a `status-bar`, and two columns where they have side boxes.

### A.3 Services and access

- **One read.** New `mr-mantle/service/mantle/order/OrderRecords.js` with `mantle.order.OrderRecordServices.get#OrderRecord`: facts,
  parts, lines, totals, holds, approval, payments, shipments with tracking, invoices, returns, changes, confirmations, counts and `can`.
  It is assembled from `SalesOrders.js` `getOrder`, `mr-boss/service/ironstone/customerservice/Orders.js` `orderDetail` and
  `StoreOperations.js` `getStoreOrder`. Each app's own access check runs first (`CustomerService.js` `recordOf`, `SalesAccess.js`
  `orderOf`, `StoreOperations.js` `storeOrder`). Amounts stay withheld as they are today.
- **Edits.** `SalesOrders.js` `storeLine` and `deleteLine` accept an editable order as well as a draft: placed, processing or held
  (`OrderNotes.js` `editableStatusIds`), at the revision read, never a line shipped, billed or returned. New guarded verbs beside them for
  header and part, payment and promo code wrap `update#OrderHeader`, `update#OrderPart`, `set#OrderBillingShippingInfo`,
  `store#OrderPartAddress`, `add#OrderPartPayment` and `add#`/`remove#OrderPromoCode`. An edit of commercial terms moves the order's
  revision, so an approval given before it no longer counts.
- **Payments.** An order editor adds, changes and authorizes. Capture, void and refund stay with Accounting (`PAYMENT_EDIT`).
- **Proposals from the line.** Propose change opens with the order and line filled in. Where the organization's policy allows
  self-approval and the user holds the permissions, one dialog saves, approves and applies.
- **Customer Service access.** The order desk and administrator groups get `SALES_ORDER_EDIT`. `SalesAccess.js` gains an order desk reach
  (`SALES_ORDER_EDIT` with `ORDER_CHANGE_APPLY`) over sales orders of the user's own organizations, for reading, editing and
  `create#SalesOrder`; it opens no quotes, forecasts or Sales screens. Other agents keep today's read and propose. Grants go in
  `BossSetupData05PurchasingAndCustomerService.xml`, `BossSetupServiceGrantsData.xml`, `BossSetupData08CapabilityRegistry.xml` and
  `BossSetupZRoleRegistry.xml`.

### A.4 Order list

Customer Service › Orders gains New order (Sales' `NewSalesOrderForm`), Copy as new order, saved lists with counts (Held, To approve, To
ship, Late), and the peek pane that the work item list already has.

## Part B: Custom fields (framework)

### B.1 Database support

A new entity field type `json`, following the way `text-fts` and `vector` vary by database (`crates/moqui-db/src/sql/statement.rs`,
`condition.rs`, `sql/vector.rs`; types in `base/framework/conf/MoquiDefaultConf.xml`).

| | Postgres | MySQL 8 | MariaDB, MySQL 5.7 | SQLite (browser build) |
|---|---|---|---|---|
| Column | `JSONB` | `JSON` | `JSON` | `TEXT` |
| Equality on any key | GIN index (`jsonb_path_ops`, `@>`) | no index | no index | no index |
| Range, sort, or equality on a chosen key | expression index | functional index | generated column and index | expression index |

**So GIN is Postgres only.** MySQL and SQLite have no index over a whole JSON document. There, a field marked *indexed* gets an index of
its own, made online; an unmarked field still works in finds, by scanning. On Postgres the same mark serves ranges and sorting, which
GIN does not.

General methods in the entity facade, with the SQL chosen by the dialect:

- A key of a json field is named `customFields.severity` in conditions, order-by, select and view-entity aliases, with its type.
- An update merges only the changed keys in the database, so two people changing different fields do not undo each other.
- The audit log writes one row per changed key, so history reads as it does for ordinary fields.
- Keys are checked against a fixed pattern and never pasted into SQL unchecked; values are always bound.

An entity attribute `custom-fields="true"` adds the `customFields` column and its index. It goes on Mantle's entities that have a
`<master>`, except `PaymentMethod` (card data), `ContactMech` and `AcctgTrans` (posted), and on `Request`, `Requirement`, `Agreement`,
`SalesOpportunity`, `OrderItem` and `InvoiceItem`. No migration, as nothing is released yet.

### B.2 Definitions

New `moqui.entity.CustomField` with its options, screens and record types: entity, key, label, help, type (text, long text, whole number,
decimal, date, date and time, yes or no, list, multiple list, user, party, link), required, default, limits, order, shown in lists,
filter, indexed, and the groups that may see or change it.

- **Screens:** none means shared, shown wherever the entity's custom fields are. Otherwise it is only on the app screens named (such as
  `Projects/WorkItems/WorkItemDetail`).
- **Record types:** optional, such as only Bug Fix items.
- A key is unique per entity across apps. Its type is fixed once it has values, and ending a field keeps its values.
- Labels, options and defaults are data, never expressions (`${` is refused, as `DbFormFieldDependency` does).
- Group limits are enforced by the read and save services, exports, REST and what agents read, not only by the form.

Services in `org.moqui.impl.CustomFieldServices`: `find#`, `store#`, `end#CustomField`, `get#CustomFieldValues`, `store#CustomFieldValues`.

### B.3 On screens

- **Forms and lists:** an `auto-fields-custom` element adds the user's custom fields to a form-single, or to a form-list as optional
  columns and filters. It uses the merge that already adds `DbForm` fields for each render (`crates/moqui-core/src/screen/form.rs`,
  `db_form.rs`). A form with no custom fields defined stays assembled once, as now.
- **Record pages:** a `custom-fields` widget shows the values, with an Edit dialog. It renders in `qvt`, static `qvt`, `html` and `tui`.
- **Used on** BOSS's record, edit and main list screens of the entities above, and in the work item CSV import and export.

### B.4 Administration

One framework screen, *Custom fields*, mounted three ways:

- **System app and BOSS Admin › Settings:** all fields. Only a holder of the new `CUSTOM_FIELD_ADMIN` permission makes or changes shared ones.
- **Each BOSS app's Settings:** that app's screen fields only, for its settings administrator. The screens offered are those the user
  can open (`mr-boss/service/ironstone/shared/AppAccess.js`), and the service checks this again on save. Shared fields show read only.

Not in this work: custom fields in Insights datasets and full-text search, and showing them on Marble's screens. All can follow on the
same column.

## Part C: Task screens

### C.1 Page layout

- **Header:** path, key with copy, type icon, title edited in place, `status-bar`; "Added by … , updated …"; actions Edit, Log time,
  Start timer and More (Assign to me joins the assignee field, Watch joins People).
- **From 1440 px.** Main column (`lg="8"`), in Redmine's order: attribute grid in two or three columns, Description, Sub-items, Links,
  Files, Activity. Side column (`lg="4"`): People and followers, Time, Development, Requests and requirements, Labels, Linked records.
- **Below 1440 px**, one column, with the side boxes before Activity.
- **Each fact appears once.** The facts row and the Details list become the grid, with status, priority, assignee, milestone, release,
  sprint, component, start, due, % done, estimate, remaining, spent, points and custom fields. Fields are edited in place. Empty
  sections shrink to their Add button.
- **The tabs go.** Activity filters by All, Comments, Changes, Time and Commits, remembers the choice, and has the comment box on top.
- **Edit** is one 900 px dialog with all fields, a note and time, saved in one transaction by a new `update#WorkItem` instead of one call
  per field. It checks for others' changes since the form was opened.

The file also serves Commons, Customer Service, Manufacturing, Maintenance, People, Sales and Insights. Their contents and actions stay,
as do the peek pane and the client view.

### C.2 Gaps against Redmine

| Area | To add |
|---|---|
| History | Record title, description (with a diff), type, priority, start, due, visibility, assignees, labels, links and plan items. Today only status, resolution, parent and the hour and point fields are kept |
| Notifications | Tell followers, assignees and the reporter of changes, by each user's choice and never of their own. Followers get none today |
| Comments | Quote, link to one comment, reactions, files with a comment |
| Private notes | A `RecPrivate` audience beside today's `RecInternal`, with permissions to read and write. Kept out of search, email, notices and agents for others |
| Closing rules | Refuse to complete an item with open sub-items or open blockers; completing one completes its duplicates |
| New item | A full form: description, start, estimate, parent, labels, component, watchers, files, custom fields; Create and add another; a description template per type |
| Copy | Choose sub-items, people, files and a link to the original |
| Delete | With logged time, move the time to another item first |
| People | Add and remove assignees, team and followers on the page |
| Links and sub-items | Search instead of typing a key; edit sub-items in place; unlink a sub-item |
| Time | The full Log time dialog: person, times, work type, billable, remaining |
| List filters | Component, resolution, reporter, team, created, updated, closed, start, estimate, % done; operators is, is not, any, none, contains |
| List columns and grouping | More columns, group by with totals, three sort levels, page size |
| Bulk edit | One form for all fields with a note, adding type, component, start, estimate and copy; a row menu |
| Project | Components in settings, whose lead becomes the default assignee; a full Activity page over `get#ProjectActivity` |

Kept as designed: a sub-item tree stays in one project, a parent keeps its own dates and priority, and Chatter is the discussion. Not
planned: Atom feeds, PDF of a list (print instead), forums and news.

### C.3 Workflow by type and role

- Settings › Workflows can add flows and statuses. A project maps each type to a flow; a type with none uses the project's flow, as now.
- Each move may be limited to project roles, the reporter or the assignee.
- A new `mantle.work.effort.WorkFieldRule` makes a field required or read only by flow, status, type and role, custom fields included.
- `set#TaskStatus`, `update#Task`, bulk edit, import, CalDAV, email and commits all obey the rules; forms read them to show marks.

### C.4 Email and commit commands

- A reply to a work item email adds a comment. Leading `Field: value` lines set status, assignee, priority, due, estimate and the rest,
  for an authenticated sender with those rights. A reply to a private note stays private. It extends the rule in
  `mr-mantle/service/mantle/request/RequestServices.xml`.
- Commit keywords, the status they set and `@2h` time logging are set per organization, in `mr-mantle/service/mantle/work/GitServices.xml`.

### C.5 Two faults found on the way

Found by reading the code, not by running it. Each gets a test that fails first.

- Removing an inward link (Blocks, Duplicated by) posts the other item's id, so access is checked on the wrong item and the user lands
  there (`WorkItemDetail.xml`, `WorkItemLinks`).
- Clone gives a project item a plain sequence id instead of `<KEY>-<n>`: `clone#Task` in `mr-boss/service/ironstone/commons/TaskServices.xml`
  passes no `idPrefix`.

## Order of work

Three lanes in worktrees on `/mnt/bigdisk/worktrees`, one agent per batch and a fresh reviewer per batch. Each batch merges to master in
the repositories it changed.

| Lane | Batches |
|---|---|
| Framework | 1. `json` type, conditions, merge, indexes, audit. 2. Definitions, services, form merge, widget, System screen |
| Orders | 3. `OrderRecords.js`, edits, payments, access and grants. 4. Shared body and dialogs for Customer Service, Sales, Commerce. 5. The other contexts, order list |
| Tasks | 6. History, notices, closing rules, private notes, the two faults. 7. Task page and Edit. 8. New item, copy, list, bulk, project screens. 9. Workflow by type and role. 10. Email and commit commands |
| Last | 11. Custom fields on BOSS screens, per-app Settings, import and export. Needs 2, 4, 7 and 8 |

If time runs short before the release, 10 and then 9 can wait without holding up the rest. Batch 1 should not wait: it settles columns
that are costly to add after 0.1.0.

Each batch also updates its documents: `mr-boss/plan/style-guide.md` §3.3 and `design-crosscut.md` §3.6 (lines no longer take the full
width with Chatter as a tab), `design-projects.md` §5, §12 and §16, `design-customer-service.md` §4, `mr-boss/docs/screen/`, a new
`docs/data/Custom-Fields.md`, `docs/ui/Qvt-Client.md`, the XSDs, the JS API reference and typegen, and the HEMP outlines `OrderRecord`,
`WorkItemRecord`, `WorkItemList` and `WorkItemSettings` with their tags.

## Verification

- **While working:** the specs of what changed: `CustomerServiceOrders`, `SalesOrders`, `SalesOrderChanges`, `CommerceOrders`,
  `WorkItemDetail`, `WorkItems` (`./moq test mr-boss --spec Name`), and Mantle's order and task specs.
- **New regression specs**, one per rule:
  - a placed order is edited and an approved one refused; a shipped or billed line refused; an old revision refused
  - an order desk user edits their organization's order and is refused another's; an agent may only propose
  - a private note is hidden from a member without the right in the timeline, search and notices
  - each closing rule, each workflow rule, and an email command refused without the right
  - an app admin is refused a shared field, and a screen they cannot open
- **Database:** SQL goldens for each dialect; entity tests on Postgres and in the browser build's SQLite. MySQL 8 and MariaDB have no
  automatic run, so finds, merges and indexes are checked by hand against containers and noted in `plans/Testing-Needed.md`.
- **On screen:** a built server with the demo data. Pictures at 1920, 1440, 1280, 1024 with the Assist drawer open, and 390, for both
  screens in each app that mounts them, plus the terminal render, following `docs/dev/UI-Review.md`.
- **Before each commit:** the pre-commit skill's focused checks, with `moqui lint --screens` clean. **At the end:** one
  [full run](../../docs/Build-Test.md#the-full-run): the lints, `./moq test-framework` and `./moq test-apps`.
- **Permission asked first:** running any whole acceptance suite, and raising a test budget. mr-boss's budgets were set close to what was
  measured, so some raise is likely.
- **Acceptance walks to write**, each run alone: a phone order taken, changed, approved and returned; an item from new to closed with
  sub-items, time and a commit.

## Batches

| Batch | Lane | State |
|---|---|---|
| 1 | Framework | merged 2026-12-23 |
| 2 | Framework | merged 2026-12-23 |
| 3 | Orders | merged 2026-12-23 |
| 4 | Orders | the page built for Customer Service, Sales and Commerce; merged 2026-12-24 |
| 5 | Orders | merged 2026-12-24: the other apps' pages, Customer Service's list, New order and Copy; approval rules on changes, charges, moving lines, an order's payments settled over its invoices, Purchasing, the quote, the lists of Sales, Purchasing and Commerce, translations; a daily settling job and small points follow |
| 6 | Tasks | merged 2026-12-23 |
| 7 | Tasks | merged 2026-12-23 |
| 8 | Tasks | merged 2026-12-24, a list's view that sends only its own rows too |
| 9 | Tasks | merged 2026-12-24: each item's own flow, flows for each type, moves by role, field rules, and their settings |
| 10 | Tasks | commit commands merged 2026-12-24 (words, time, an agent's changes); answers by mail are past 0.1.0 (the user, 2026-12-24; [Future-Plans](../Future-Plans.md#answering-a-work-items-notice-by-mail)) |
| 11 | Last | pages, lists, new forms and Settings merged 2026-12-24; tasks, import, orders and the demo fields merged the same day |
| 12 | Quantity | merged 2026-12-23 |
| 13 | Quantity: billing a line sold by the box; three older billing faults | merged 2026-12-23 |
| 14 | Payments: a lost answer of a capture, void or refund, and one authorization a payment | merged 2026-12-24 |
| 15 | Orders: a new card through the processor's vault (O12) | merged 2026-12-24: each entry has a customer record of its own at the gateway; PayTrace's fields stay off in production until they have a host name of their own; sandbox checks in Testing-Needed |
| 16 | Security: encrypted fields (a card's number, an account's code and PIN) left out of service answers | the application part and Marble's account codes (O14) merged 2026-12-23; the framework part and O16 merged 2026-12-24 |
| 17 | Quantity: what the reviews of 13 found that master has too: supplier returns without the line's discount, order discounts on returns, deadlocks | merged 2026-12-24, with one order of locks for an order's records; one follow-up on a cancel beside a capture is in work |
| 18 | Orders: an approved order changes only by a proposal in Marble and over REST too (O13) | merged 2026-12-24, with Un-approve (O15) |

Batch 12 was added on 2026-12-23 at the user's request, from the review of batch 3: cancelling part of an order line lowers its
`quantity` as it raises `quantityCancelled`, and some modules subtract the cancelled quantity again. Every use in Mantle and the
applications is checked and the wrong ones fixed, each with a test. The order services themselves are fixed in batch 3.
