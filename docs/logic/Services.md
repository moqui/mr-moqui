# Service calls: errors and transactions

What a script calling services needs to know about errors, and the pattern for a call that may fail without failing
the caller. What a service's own JavaScript sees and returns is in
[JS-Service-Scripts](../dev/JS-Service-Scripts.md); the services the framework ships are in
[JS-Framework-Services](../dev/JS-Framework-Services.md); the call builders are in
[JS-Core-API](../dev/JS-Core-API.md#ecservice).

## An error marks the transaction

A service call that ends with an error in `ec.message` (an `addError`, a parameter that fails validation, a script that
throws, or an error left by a service it called) rolls back the transaction it ran in, as Java's `callSingle` does: one
it began is rolled back, and one it joined (the caller's, as `transaction="use-or-begin"`, the default, joins) is marked
rollback-only (`service/call.rs`).

## What the client sees of a failure

A service whose body fails (a script that throws, an error from Rust) puts the failure's message in `ec.message`, and so
in the JSON answer of a transition, the errors saved for the next page and a toast: the message text only
(`context::client_text`), never the script's stack, the generated line, the service it ran in or the Rust source location
(`Rust: crates/...rs:line:col`). Those are in the server log, with the service's name (`Service ... failed: ...`). The
same holds for a service a script calls that is not there, the error answer of a transition that fails, and the error
page's message.

Taking the messages back does not take the mark back. After

```js
ec.message.pushErrors()
ec.service.sync().name('my.Services.check#Thing').parameters({thingId}).call()   // adds an error
ec.message.clearErrors()
ec.message.popErrors()
```

the caller has no error, but its transaction is still rollback-only: each later service call in it is refused with
"Transaction marked for rollback, not running service ...", recorded as a fault (a web answer of 500: what marked
it is not known), and what it wrote is rolled back at the end. The same holds
for a Rust caller that takes the errors back (`service::shell::call_tolerant`).

## The status of an answer with errors

A web answer sent with errors in `ec.message` (`ec.web.sendJsonResponse`, a transition's JSON answer by its response URL,
`sendTextResponse`, a `/rest/s1` service call) tells a refusal from a fault by its status (`web::error_status`, MD5-5):

- **400, a refusal.** Every error was added by a service or script that decided the request may not go (`addError`,
  `addValidationError`, a parameter that fails validation), or was thrown with a client kind (`moquiErrorKind` of
  `NotFound`, `Conflict`, `Unprocessable`, `Validation`, `BadRequest`, `MethodNotAllowed`), or with the refusal mark
  `moquiRefusal: true` and no kind of its own (Mantle's `EntityLib.denied()`, so a portal's catch that maps a refusal
  without a kind by its reason code still does; a helper that clears the errors it throws marks its throw with
  `ec.message.errorMark()`, taken before the clear, which keeps their class); an entity-auto status change the status flow does not allow; a tool this package leaves out). A body
  that throws after it recorded refusals is refusing only when its throw restates them: each of them is a whole line
  of it, its whitespace collapsed, a validation error also as `errorsString` writes it (`if (ec.message.hasError())
  throw new Error(ec.message.errorsString)`). This holds for a service's body and for a transition's own script. A
  rollback-only transaction is a refusal only when the body recorded refusals and no fault before it. The same request
  would be refused again, so a client does not retry it: a chat send the outbox holds shows "Not sent" with Retry and
  Delete (`WebrootChat.js` and `moqui-client` `classify`).
- **500, a fault.** Something failed: a service body that threw, a database error, a timeout, a commit that failed, a
  transaction marked rollback-only with no refusal recorded (the deadline, a statement error the body caught, a fault
  taken back), a throw after a refusal that does not restate it, a remote service's 5xx, 408, 429, 401 or 403 (this
  server's own credentials, not the client's). `service/call.rs` `record_failure` records these with
  `MessageFacade::add_fault`; code that catches an error and records it uses `add_caught` (`service::util::add_caught`),
  which keeps a client kind a refusal and anything else a fault, and a script `ec.message.addError(text,
  ec.message.errorClass(err))` (or `addFault`, `isFault`). A client tries it again. The errors are the message text only, as above.
- **401 or 403.** A caught sign-in or authorization refusal recorded as an error keeps its class
  (`ErrorClass::AuthenticationRequired`, `Unauthorized`), so the answer is 401 or 403, never a retried 500. An outbox
  holds a 401 (the session) until a sign-in, and fails a 403 that carries the application's reason (no permission,
  which a sign-in does not change). A delegated call's sign-in or authorization refusal is the local node's `_EDGE_`'s,
  its configuration: a fault on the edge node (`edge::delegate::as_edge`). `sync_checked` with `throwOnError` keeps a
  sign-in or a permission refusal as its kind, and `ec.message.errorMark()` marks a helper's cleared sign-in or
  permission refusal with its kind as well as `moquiRefusal`. A screen request with no user that is refused
  authorization is a 401, as a REST path's is; a shared device refused for now (its address, its display account) a
  503 with `Retry-After`. A framework script refuses a caller without the right with
  `throw ec.resource.script("component://framework/service/org/moqui/Refusals.js").denied("PERMISSION_DENIED: ...")`
  (a 403; `refused` for a 400), which keeps the reason code in `error.reason`; a plain `new Error("PERMISSION_DENIED...")`
  is a fault, and `moqui lint --scripts` reports one.

The framework's own authorization failure is told apart from an application's refusal of kind `Unauthorized` by the
artifact it refused (`Error::denied`, a `DeniedArtifact`), not by its kind; a thrown error carries it across a script
as `moquiDenied` (`{artifactType, name, action}`) beside its `moquiErrorKind`. Only that failure, as Java's
`ArtifactAuthorizationException`, rolls back the call it fails without being recorded and passes a caller's
ignore-error; only it makes a request with no user a 401. An application's `Unauthorized`, thrown or recorded, is
recorded as any refusal: a 403, and the caller goes on.

Otherwise 401 and 403 are sign-in and authorization errors of their kind, as before. A transition
that wants another status says so (`ec.web.sendJsonError(409, ...)`, `ec.web.response.setStatus`). Java answers 500 for
any error here, while its REST API answers 400; MR Moqui answers a refusal 400 in both.

### A refusal's code in an answer

A service writes a refusal as `CODE: words` (`STATUS_FLOW_MISSING: A request does not move from ...`). The code is for
programs, the words are for people. So a page's transition, in the browser and in the terminal, answers the words, and
a JSON answer has the codes in a field of its own, `reasonCodes`: a list with each code once
(`web/refusal_codes.rs`).

A refusal that names the field it is about (`VALUE_INVALID[title]: Write a title`) is shown at that field of the form that was sent,
in the browser and in the terminal. Its words are a line of `errors` as any refusal's are, and `fieldRefusals` has them again with the field:
`[{field: 'title', message: 'Write a title'}]`. The browser shows it once: at the field where the form shows errors at one of that name, else
with the other messages (a hidden field, one that another field's value hides, a single checkbox, a formatted text in the plain editor,
a name that the form does not have). In the html mode, where the form goes to the next page, it is one of `ec.web.savedValidationErrors`.

- **What is changed:** `errors` (also when the page's script wrote it), `validationErrors`, the `danger` ones of
  `messageInfos` and `messages`, the answer for an error the transition threw, `sendJsonError`, `sendError`,
  `sendTextResponse`'s errors, what the next page shows after a redirect (`ec.web.savedErrors`), and the box of errors that a page
  shows in place of its content or above it. Each line of a text is read by itself.
- **`Error: ` in front of a line** is what a script's throw puts there, once for each script it went through. It comes off,
  before a code or without one. Other names stay (`TypeError: ...`): those are faults of a program, and somebody has to
  be able to report them.
- **A thrown error is told once.** A service that stops on an error of a service it called throws the same text again, and
  both are recorded. Of `errors` (its items too, when it is a list) and of the saved errors, a line goes when it says the
  same as one before it and one of the two was thrown. Equal lines that nobody threw stay: they may be two rows of a list.
  So do two refusals in the same words whose codes name different fields (`VALUE_INVALID[fromDate]`,
  `VALUE_INVALID[thruDate]`). A validation error that a thrown `errorsString` has written out is told once too, and with its
  field in `validationErrors`.
- **What keeps the text as it is:** `ec.message`, what a script catches, the log, REST (`/rest`), an agent's screens and
  tools, a screen rendered as JSON (the terminal), CSV or text that shows a refusal in place of its content, and any other field a
  page's script writes.
- **What is a code** (`service/optional.rs` `coded_line`): capitals, digits and underscores with an underscore among them, or
  one of a short list of single words (`FAILED`, `FORBIDDEN`, `OVERDUE`), then a colon and words; also with the field it is about
  (`VALUE_INVALID[title]: ...`). `USD: ...`, `SKU: ...` and a database's own codes are not. A new code has an underscore. A text that
  starts with a record's id and a colon may be taken for one: begin it with a word (`Work item ${id}: ...`).

A page's own code tests `reasonCodes`, never the words:
`if ((json.reasonCodes || []).includes('ROOM_GONE')) this.openAgain()`.

## A probe call

A call whose failure the caller expects and gets past (one item of many, a check the screen only shows, a refresh that
may fail) runs in a transaction of its own:

```js
ec.message.pushErrors()
let info = null
try {
    info = ec.service.sync().name('org.moqui.resource.FileServices.get#ResourceInfo').parameters({driveId, path})
            .requireNewTransaction(true).call()
    if (ec.message.hasError()) { ec.logger.info(`${path} not read: ${ec.message.errorsString}`); info = null }
} finally {
    ec.message.clearErrors()
    ec.message.popErrors()
}
```

The caller's transaction waits while the probe runs and is untouched by its failure. The probe takes a second database
connection and does not see what the caller wrote and has not committed (a record made earlier in the same transaction
is not there for it), so a probe about the caller's own new work cannot be made this way.

## A check that answers instead

A service whose job is to be asked, such as an access or visibility check, answers with an out-parameter and adds no
error, so a caller asks it in its own transaction, sees its own new work, and has no mark to fear:

| Service | Answer |
|---|---|
| `mantle.party.CommunicationServices.get#RecordLinkInfo` with `checkOnly` | `recordVisible`, `recordTypeKnown` false for an entity with no `RecordLinkType` row, and `notVisibleReason` for a log |
| `org.moqui.chat.ChatServices.check#RecordVisible` | `recordVisible` from the theme's `STRT_RECORD_VISIBLE_SERVICE` hook, and `recordTypeKnown` where the hook says it |
| `org.moqui.resource.FileServices.get#DriveAccess`, `check#RecordPaths` | `level`; `visible` of each path |
| `org.moqui.resource.WikiServices.get#WikiPageAccess` | `canView`, `canUpdate`, `canAdmin` |

Write such a service the same way: every refusal an answer, nothing in `ec.message`, and only services that add no error
either on the paths it takes (`get#RecordLinkInfo` with `checkOnly` calls `setup#UserOrganizationInfo`,
`get#UserMailboxAccess`, `check#CalendarAccess` with a list and no permission, and `get#WikiPageAccess`, none of which
adds one there). A hook such as `STRT_RECORD_VISIBLE_SERVICE` is called in the caller's transaction for this reason: it
must see records the caller made, so it must answer with `checkOnly` and not fail.

## A service that only services call

`internal="true"` on a service says that only the body of another service calls it: one that checks nothing its caller has
to check, such as whether the user may change the record it is given. Any other call is refused with a 403, an
administrator's too: a screen's or its transition's, a REST path's, Tools › Service Run's, a job's, and a script's outside a
service. It is never an agent's or MCP tool. `org.moqui.impl.CustomFieldServices.store#CustomFieldValues`
([Custom-Fields](../data/Custom-Fields.md#the-values-of-a-record)) is one. (`allow-remote="false"` refuses nothing: nothing
reads it.)

## Reading a parameter's declaration

`ec.service.getServiceDefinition(name)` gives each `inParameterInfoMap` and `outParameterInfoMap` entry a `parameterNode`,
the declared `<parameter>` element as Java's `ParameterInfo` holds it: its attributes, `<description>`, nested
parameters and validations (`first('matches')`, `children()`). `getInParameter(name)` returns the same node. The
transition metadata of `ec.screen.getTransitionInfo` gives each `parameterMap` entry a `hasDefault`, true when the
transition's `<parameter>` sets a `from` or a `value`.

## Transaction cache

A service marked `transaction="cache"` (or `force-cache`, a frame of its own) holds the writes of its transaction in
memory and sends them to the database at the commit, in one batch: each row's writes merged where that is safe, the
statements sent without waiting (an entity's creates joined into multi-row inserts on Postgres) and, on Postgres,
the `COMMIT` sent behind them, one wait for it all (an update that must change a row is checked by the server, so it
fails the transaction rather than holding the `COMMIT` back).
While it holds them its finds see them, and ordinary reads reuse rows the transaction has already read. The
design and the numbers are in [plans/archive/TX-Cache.md](../../plans/archive/TX-Cache.md); the code is `moqui-entity`
`entity/cache/tx.rs`, `hold.rs` and `batch.rs`. The `transaction-facade@use-transaction-cache` property (default true; `-Dmoqui_conf__transaction_facade__use_transaction_cache=false`) turns it
off everywhere, each `cache` service then running as `use` does.

**Which service to mark.** A screen transition's transaction (and a screen's with `begin-transaction`) holds already:
it begins as `cache` does, unless the `screen-facade@tx-cache` property is `false`. Otherwise the service an operation starts
with (a REST call's, a job's), not an inner service many callers share: a `cache` call that joins its caller's transaction turns holding on for the rest of
that transaction, as Java's `initTransactionCache` does, so a shared inner service would change its callers. A
`transaction` attribute on a `service-call` decides the cache for that call, as in Java: `force-new` (or `use`) there
runs a `cache` service without it, so call one in a transaction of its own with `transaction="force-cache"`.

**What reads see.** The transaction keeps rows by primary key, including missing keys, and lists without a limit
or offset. Repeating a find can therefore return the earlier answer even after another transaction commits.
A find by the whole key of a row the transaction created, or a list of the children of
a row it created (a condition on a type-one relationship's key), reads nothing from the database. A find the shared
entity cache answers is left to it. A service that needs every ordinary read to see the latest commits runs
without the transaction cache.

**Locks.** A `for-update` or `for-no-key-update` find goes to the database and locks there, then sees the held writes.
Either kind of locking find drops the transaction's missing keys and cached lists across all entities, including
lists of selected fields. A list with matches can still lack a newly created row. For example, two requests can
both miss a case, lock the same party and look up the case again. At read committed, the second request can now
see the case the first committed while it waited. The transaction keeps its pending writes and individual rows
already found by key. To refresh an existing row, lock that row itself.

Creates, updates and deletes take their locks at commit when the batch writes them, keeping the lock time short.
A service that needs an interim lock from a write (an insert that makes another request wait, a counter row
created so the next one waits on it) takes it with a `for-update` find of a row that is there, or makes that row in a
`force-new` call first (as `ChatServices.record#UserChange` makes a user's `ChatUserState` with `ensure#UserStates`),
or runs without the cache. A very large operation may want its locks as it goes, and runs without it too.

**A lock on a parent row.** A `for-no-key-update` find (`forNoKeyUpdate(true)` in a script, an MR Moqui addition) locks
as `for-update` does, with Postgres's `FOR NO KEY UPDATE` (other databases lock for update): it still makes a second
locking transaction wait, but not another transaction's insert of a child row, whose foreign key check takes
`FOR KEY SHARE` on the parent. Use it for a row locked only to serialize work, such as an organization's `Party` that
Mantle locks before it posts to the ledger, when the transaction changes none of the row's key fields (the primary key,
or a unique index's fields): with `FOR UPDATE` such a lock deadlocks with a transaction that holds a row the poster
needs and inserts a child of the locked one (an `Invoice` of the organization). Nor does it wait for another
transaction's insert of a child row that is in flight, as `FOR UPDATE` would. The two attributes cannot both be true.
Taking `FOR UPDATE` on a row the same transaction already holds no-key upgrades the lock, and that waits for the other
transactions holding `FOR KEY SHARE` on the row (their uncommitted child inserts).

**A lock and a transaction of its own.** A transaction never waits for itself, but a `force-new` call waits for its own
caller, which waits for it, until the lock times out. On every database that is a call that writes or locks a row the
caller holds. MySQL and MariaDB have no `FOR NO KEY UPDATE`, so there it is also a call that writes a row with a foreign
key to one the caller locked, even with `for-no-key-update` (an organization's `Party`, a `ContactList`); Postgres lets
it pass, so the specs do not show it. So before a `force-new` call, take no lock on a row that its own rows refer to: make such a row in the caller's transaction and give a transaction of
its own only to what must stand or fail alone (the mail, the gateway's call), call it before the lock or after the commit
(`runOnCommit`), or give the row's entity a `one-nofk` relationship when it is a log or a queue
([Practices-App-Dev](../dev/Practices-App-Dev.md)). An update the caller made is not in the database before its commit, as
its writes are held (above), but is with `service-facade@tx-cache` false or in a transaction that a `force-new` call began.

**Errors.** An update of a row the transaction deleted or read as missing fails at once; one of a row it knows nothing
of fails at the commit if it changes no row, as a direct update does. A create of a row the database has fails at the
first find that loads that row, else at the commit; the commit's failure names the write, its key and the service that
held it. A service that must report each row it could not write on its own (`save#DataGridChanges`) runs without the
cache.

**Views.** A find or count of a view entity sees the transaction's held rows of its members without writing them: on
Postgres each member table it holds rows of that may be in the result is read as a sub-select of the table's other rows
and the held ones (`UNION ALL` of their values), so the database joins, filters, groups and counts what the transaction
would see. A view built in code (a data document, a REST query view) reads its members so too, and a `distinct` or
`having` find or count of an entity the transaction holds rows of reads that entity's table so.

**What writes the held rows early** (an early flush, which costs a batch of its own): a view read that cannot be
shadowed so (another database, a member with a full-text field or an encrypted key, more than 500 held rows of its members),
a `distinct` or `having` find of an entity that cannot be shadowed so (the held writes up to that
entity's last); raw SQL (`run_sql`, and the conditional updates of the git and CI rows, which also make the
transaction forget what it read, as the statement may change it); a `no-tx-cache` service joining (after which the transaction writes
through and keeps what it read); more than 10,000 held writes. Do work that reads a document of the rows a service
wrote (a search index) after the commit (`registerOnCommit`).

**Strict and census modes.** `moqui.tx_cache.strict=true` (or `MOQUI_TX_CACHE_STRICT=true`, tests only) makes an early
flush mark the transaction rollback-only, so a test of a `cache` service fails when it does not commit in one batch.
`moqui.tx_cache.everywhere=true` (`MOQUI_TX_CACHE_EVERYWHERE`, dev and test only) makes every transaction hold; with
`MOQUI_TX_CACHE_CENSUS_FILE` set, each early flush and each failed commit batch is a line in that file, naming the
service: run it over a component's specs to find the next services to mark, and what stops them. With the file set,
in census mode or not, each transaction also writes a `frame` line when it ends: the service that ended it, its cache
mode, its held writes, its reads from memory and from the database, its early flushes and its waited round trips. Two
runs of the same specs, one with the cache everywhere and one without, give per service what the cache would save; a
run before and after marking services gives what it did. Each transaction's
counts (held writes, reads from memory and from the database, early flushes by cause, the batch's statements and waited
round trips) are a debug event at its end, and `entity::cache::tx_cache_stats()` sums them for the thread.

## Entity-auto provenance and status

On insert the engine fills a declared `createdDate` of type `date-time` from the transaction clock and a
`createdByUserId` of type `id` from the current user, if known. These non-key fields are immutable. Entity-auto
input and `setFields` omit them. Trusted code can set either directly on a new value, including an explicit null
when importing unknown history. The data loader and the ETL loader are trusted: a record keeps the creation fields
its source gives, whichever write path it takes. A loaded record of an optimistic-lock entity that names no
`lastUpdatedStamp` is written over the current row, so the same data loads twice.

An entity with `statusId` can opt in to a particular status flow with `status-flow-field="flowId"`, naming
a separate text field. Entity-auto update and store check the transition in the stored row's flow, using
`Default` when that field is empty. The field must be `create-only`: the flow is set when the row is made, so
neither the same edit nor an earlier one can move the row into a flow that allows the transition.
Without this attribute the existing check accepts a permitted transition from any flow.

### A component's status flows and the instance's own

`StatusFlow.managedBy` names the component that keeps a flow, in its seed data or by its own services (a case workflow is
mr-mantle's, a flow for projects mr-boss's). A seed load writes it, so give each `StatusFlow` row of a component its name. A flow
without it is the instance's own.

Tools › Status Flows shows any flow as its statuses in order with an arrow for each transition, and both as lists. The Default flow has
statuses of every type, so it is shown for one type at a time. Who may change records in Tools' data grid can also:

- **Copy** a flow, a component's or the instance's own, under a name and an ID of its own. The copy has the statuses, the transitions
  and the type. What a component keeps beside its flow (the roles of a project's moves, what a case's move needs) is not copied.
- Change the instance's own flow: rename it, add a status, mark it as a first one, and take one out; draw an arrow from a status to
  another, choose an arrow to name or remove it, and set a transition's order and permission with its **Edit**, at the arrow or in the list.
- Delete the instance's own flow, once no record names it.

A component's flow does not change there, and the refusal names the component. Where the component has settings for it, it is changed in
them: a projects' flow in Projects, a case workflow in Customer Service. A copy is a separate flow, which no application takes by itself:
a project takes only the projects' own flows, and a case only a case workflow. It is for records that name it (`Request.statusFlowId`,
`WorkEffort.statusFlowId`).

- A change counts at once, for the next change of a record's status. A record in a status that the flow no longer leaves stays in it.
- A transition of any flow counts for an entity with no `status-flow-field`, also for a record that names a flow. So one added to a flow
  of the instance's own is open to those records too, and one taken out of it, or kept for a permission in it, stays open while another flow
  has it. Only `mantle.request.Request` has a `status-flow-field`: a request is held to the flow it names, or else to Default.
- mr-mantle is stricter for work efforts (`WorkRules.js`). A work item of a project is held to its own flow. Other work (a project, a run,
  a milestone) makes the moves of the flows that a component keeps, but for the projects' own; a flow with no `managedBy` opens its moves
  only to work that names it.
- A transition that another flow keeps for a permission, and that Default does not have for everyone, is refused without that permission, and
  a copy leaves it out and says so.
- The mark of a first status (`StatusFlowItem.isInitial`) is for an application that asks. Projects alone reads it, for the flows its
  projects take; nothing else keeps a new record from another status.
- A status bar shows the statuses that have a `StatusFlowItem` as the flow's stages. A flow has them for all of its statuses, for some (a
  payable invoice leaves out the supplier's) or for none. A status that a change brings in gets one where the flow has any.

The services are in `moqui.tools.StatusFlowServices`. None is remote.

An edit of an `optimistic-lock="true"` entity must include the original `lastUpdatedStamp`. The update
compares that value in SQL and advances the stamp by at least one tick. A service body can issue an
internal, non-generic command on the current row, for example to advance an invoice after posting.
If it omits the version, the entity-auto call first locks the row in its transaction and takes the
version from that read. This does not apply to direct edits, generic calls or nested input rows.
A supplied version is always checked.
