# Framework services for application JavaScript

The framework ships services for the things most applications need: users and sign-in factors, email, chat, calls, files, wiki pages, search, reports, printing, notifications, system messages, git, and the tools that administer a server. Application JavaScript calls them through `ec.service`, and XML actions through `<service-call>`. This is a guide by group, to answer "is there already a service for this": what each group is for, its most useful services with their main parameters, and where the rest are. It is not a complete listing; [the complete list](#the-complete-list) says where that is.

In the tables a parameter marked `*` is required. Parameters and results are abbreviated to the main ones. A service's `description` in its XML file is the reference for its behaviour.

## Calling a service

```js
// synchronous: the results are a map
const out = ec.service.sync().name("org.moqui.impl.BasicServices.find#Enumeration")
    .parameters({ enumTypeId: "UserGroupType" }).call();
for (const row of out.enumerationList) { /* ... */ }

// asynchronous: on the worker pool, in its own transaction
ec.service.async().name("org.moqui.ui.NotificationServices.send#WebPush")
    .parameters({ userIdList: [userId], title: "Order shipped" }).call();
const future = ec.service.async().name("my.Services.build#Report").parameters({ reportId }).callFuture();
const result = future.get(30000);            // out-parameters; throws when not done in time

// a ServiceJob by name, now, with parameters over the job's own: the run id
const jobRunId = ec.service.job("clean_ServiceJobRun_daily").parameter("daysToKeep", 30).run();

// when the transaction in place commits (or rolls back)
ec.service.special().name("my.Services.notify#Shipped").parameters({ shipmentId }).registerOnCommit();
```

| Form | |
|---|---|
| `ec.service.sync()` | Runs in the caller's thread. `call()` returns the out-parameters. A failed call adds its errors to `ec.message` and the caller checks `ec.message.hasError()` ([Services](../logic/Services.md)) |
| `ec.service.async()` | `call()` queues the call and returns nothing; `callFuture()` returns an object with `isDone()` and `get(timeoutMillis)` |
| `ec.service.job(jobName)` | `parameters(map)`, `parameter(name, value)`, `run()`. A job that cannot start is an error in `ec.message` and `run()` returns null |
| `ec.service.special()` | `name(...)`, `parameters(map)`, `parameter(name, value)`, then `registerOnCommit()`, `registerOnRollback()` or, on this thread right after the commit, `runOnCommit()` |
| `<service-call name="..." in-map="..." out-map="..."/>` | The same call from XML actions ([JS-XML-Actions](JS-XML-Actions.md)) |

The builder members (`disableAuthz()`, `requireNewTransaction()`, `softValidate()`, `transactionTimeout()`, ...) are in [JS-Core-API](JS-Core-API.md). Writing a service is in [JS-Service-Scripts](JS-Service-Scripts.md), and what a failed call does to the transaction is in [Services](../logic/Services.md).

### Retrying a keyed action

For a client mutation, call `org.moqui.edge.ClientSyncServices.claim#ClientRequest` with `serviceName` and
`clientRef` before doing work. Return its result when `duplicate` is true. Otherwise, in the same transaction,
perform the action and call `store#ClientRequest` with the result. References are per user and service. A retry
with different parameters returns the original answer. Use a new reference for a new action.

For an action whose inputs must match, load
`ec.resource.script("component://framework/service/org/moqui/OperationReceipt.js")`. Check access on every call.
Use `once(request, action, kept)` in a transaction. Supply a code-owned `receiptKind`, `operationType`, raw
`callerKey`, any `scopeKey` and a digest of the relevant input in `requestHash`. Omit `globalKey` unless
preserving a globally reserved key. The scoped key hashes a JSON tuple including the current user. The receipt
compares each original part on replay. An overlapping insert may need a retry in a new transaction. A result
with `applied: true` consumes the key. Return safe fields only, using the optional `kept` callback to select them.
The daily cleanup removes receipts with an elapsed `expireDate`. Keep durable business facts on their own records.
When a completed result no longer stands (every message a send made was undone, so a resend is a new send), read the
receipt locked with `previous(request, true)` and pass it to `reopen(row)` in the same transaction: the next completion
records the new result, and a rollback keeps the old one. Never write the receipt's fields yourself.

For a preview, `confirm(request, domain)` also requires `previewId`, `fingerprint` and `requestHash`. The domain
provides `authorized()`, `lockPreview(id)`, `recalculate(preview)` and `apply(preview)`. Lock the preview row
for update and return its `expireDate` and `fingerprint`. The first application requires an unexpired preview
and a matching recalculated fingerprint. An authorized retry with matching inputs gets the recorded result
even after the preview expires. For a single-use preview, mark it consumed inside `apply` and refuse
consumed previews in `lockPreview` so a second caller key cannot apply the same preview again.
The end is exclusive unless the domain includes `inclusiveEnd: true` on the locked preview.
A split claim and completion service can check that boundary with `current(expireDate, inclusiveEnd)`.

Mantle's signed-in posting services use `EntityLib.operation` and `complete` in the posting transaction.
A preflight that may skip a new operation passes `false` as the fifth argument and calls `beginPosting(op)`
after deciding to proceed. A failed write must roll back the claim. Payment runs can resume an incomplete
run under the same key. Retain the audited `PostingOperation` for stock and ledger history, alongside the
non-expiring receipt. A bearer link with no signed-in user keeps its domain's capability checks and original
posting record. It has no access to a user's receipts.

### Service names

A service's name is the path of its file below a component's `service/` directory with dots, then `verb#noun`: `service/org/moqui/impl/UserServices.xml` with `<service verb="update" noun="Password">` is `org.moqui.impl.UserServices.update#Password`. A service with no noun is `path.verb` (`org.moqui.impl.BasicServices.noop`).

The authorization action of a call comes from the service's `authz-action`, else from its verb: `create` is create, `update` and `store` are update, `delete` is delete, `view`, `find`, `get` and `search` are view, and any other verb is all. A service that only reads and has another verb (`check#`, `count#`, `list#`, an approval hook's `answer#`) must declare `authz-action="view"`: a user whose grant is view only is otherwise refused it, also when another service calls it for them.

### Implicit entity-auto services

`create#`, `update#`, `store#` and `delete#` with an entity name are services with no definition. The entity name is any name the entity facade resolves.

```js
const made = ec.service.sync().name("create#moqui.basic.Enumeration")
    .parameters({ enumTypeId: "MyType", description: "First" }).call();   // made.enumId is sequenced
ec.service.sync().name("store#moqui.security.UserPreference")
    .parameters({ userId, preferenceKey: "my.key", preferenceValue: "on" }).call();
```

| Verb | |
|---|---|
| `create#Entity` | Creates the record. With one primary key field left out, it gets the entity's next sequenced id. With several, when the last one is left out it gets the next secondary sequence within the others (an item sequence id). A `fromDate` primary key left out is now |
| `update#Entity` | Updates the record of the primary key given. With a `statusId` given on an entity that has that field, the results add `oldStatusId` and `statusChanged`, and a changed status needs a `StatusFlowTransition` from the old one to the new one. A status that a flow has is not cleared by a call in a request |
| `store#Entity` | Creates the record when any primary key field is missing (sequenced as `create#`), else creates or updates it by its primary key. The `statusId` check of `update#` applies when the record exists |
| `delete#Entity` | Deletes the record. Every primary key field is needed; `*` in one or more of them deletes each record that matches the other fields given |

All four share these rules:

- Only the entity's fields are read from the parameters; other names are ignored. An empty string sets a field to null.
- The results are the record's primary key fields, so a `create#` returns the id it made.
- A parameter named as a relationship of the entity, holding a map or a list of maps, stores those related records with the parent's key filled in (a `store#` of each; `delete#` deletes only the record named).
- `<field>_changeReason` beside a field goes to that field's audit log row.
- An implicit call needs no login and has no authorization of its own; each entity operation it makes is authorized as any other. It joins the transaction in place or begins one.
- The entities that only their own services write (the database audit and the like) are refused.

A service file can also declare an entity-auto service (`type="entity-auto"`, the noun an entity name) to give it parameters, authentication or ECA rules, as `org.moqui.impl.BasicServices.create#UomConversion` does.

### Interfaces

A service of `type="interface"` has parameters and no body; calling one is an error. Another service takes its parameters with `<implements service="..."/>`, and adds its own. The framework uses interfaces where it calls a service whose name is data: the `sendServiceName` of a `SystemMessageType`, the `feedReceiveServiceName` of a `DataFeed`, an Email ECA rule's action, a shell provider's hook.

```xml
<service verb="send" noun="OrderMessage">
    <implements service="org.moqui.impl.SystemMessageServices.send#SystemMessage"/>
    <actions>...</actions>
</service>
```

### Implementations

| Implementation | |
|---|---|
| Inline actions | `<actions>` in the service file: XML actions and `<script>` JavaScript. The mail client, chat, files, wiki and Comms services are written this way |
| A `.js` module | The actions run one function of a module beside the XML file: `ec.resource.script('component://framework/service/org/moqui/call/Calls.js').execute('start', context)`. The call, admin, public account and chat key services are written this way |
| `type="rust"` | The `location` is a Rust function path such as `moqui_git::service::get_refs`. The registry is `crates/moqui-core/src/service/rust_services.rs`; each module registers its functions with `rust_service!`, and the framework crates (`moqui-mail`, `moqui-git`, `moqui-tools`, `moqui-dav`, `moqui-collab`, `moqui-devkit`, `moqui-llm`) add theirs. A component's own are in [Native-Components](Native-Components.md) |
| `type="entity-auto"` | The entity-auto runner, with the declared parameters |
| `type="interface"` | No body |

A Rust service whose crate or feature is left out of a build still loads, so its definition, its types and its forms are there. A call fails with `service <name>: <feature> is not built into this host`. The features are listed by location prefix in `FEATURE_LOCATIONS` (`image`, `xlsx`) and in `crates/moqui-core/src/extension.rs` (`git`, `collab`, `tools`, `dav`, `devkit`, `smtp`, `imap`, `sip`, `test-client`, and `llm` for the `moqui_llm::` services). `ec.factory.hasFeature(name)` tells a script before it calls. The packages and their features are in [Build-Test](../Build-Test.md#packages).

### The complete list

- `moqui types` writes `services.d.ts`: every loaded service with its typed input and output map, so an editor completes names and parameters ([JS-Types-Tooling](JS-Types-Tooling.md)).
- The Tools app: Tools › Service lists the services, shows one service's parameters and runs it (`runtime/components/base/tools/screen/Tools/Service/`).
- `moqui autodoc` writes Markdown pages of the services, entities and screens ([Autodoc](Autodoc.md)).
- `moqui refs <service name>` lists what calls a service.
- The definitions: `runtime/components/base/framework/service/`, `runtime/components/base/basic-comms/service/` and `runtime/components/base/tools/service/`.

A file named `*.rest.xml` in a service directory (`tools/service/moqui.rest.xml`) is not a service file. It maps REST paths and methods to services for `/rest/s1`.

## Basics: `org.moqui.impl`

The services Moqui has always had under `org.moqui.impl`. Mostly inline actions; printing, images, entity sync and the user's keys are Rust.

### BasicServices

Enumerations, statuses, geos and units for drop-downs and checks.

| Service | |
|---|---|
| `find#Enumeration` | `enumTypeId*`, `orderByField` → `enumerationList` |
| `find#EnumerationByParent` | `parentEnumId*`, `includeParent`, `includeNested` → `enumerationList`, `enumIdSet` |
| `get#EnumsByTypeForDropDown` | `enumTypeId` → `resultList` |
| `find#StatusItem` | `statusTypeId*` → `statusItemList` |
| `find#StatusFlowTransitionToDetail` | `statusId*`, `statusFlowId` → `statusDetailList`: the statuses a record may go to |
| `get#GeoRegionsForDropDown` | `geoId`, `geoAssocTypeEnumId`, `geoTypeEnumId`, `term` → `resultList` |
| `get#UomConversionFactor` | `uomId*`, `toUomId*`, `effectiveDate` → `factor`, `offset`, `uomConversionId`, `reverse`, `fromDate`, `conversion` (the row): the `UomConversion` in effect, the direct row else the inverse one (`reverse`), the latest start and then the greater id; the row's own factor and offset, not inverted; all empty when no row relates the units, a factor of 1 for the same unit. It refuses nothing, so a caller keeps its own refusal and rounding |
| `convert#Uom` | `uomId*`, `toUomId*`, `amount*`, `effectiveDate` → `convertedAmount`, by `get#UomConversionFactor`; refuses units no row relates |
| `noop` | Nothing; a job or a transition that needs a service name |

Also `create#` and `update#UomConversion`, and `echo#Data` for tests.

### UserServices

Accounts, passwords, second factors and the current user's keys.

| Service | |
|---|---|
| `create#UserAccount` | `username*`, `newPassword*`, `newPasswordVerify*`, `emailAddress`, `requirePasswordChange`, the other `UserAccount` fields → `userId` |
| `create#UserAccountForReset` | `username*`, `emailAddress*`, `userFullName`, `partyId`: an account with a random password nobody sees, its user mailed a reset password → `userId` |
| `update#UserAccount` | `userId*` and the `UserAccount` fields |
| `update#Password` | `oldPassword*`, `newPassword*`, `newPasswordVerify*`, `userId` or `username`, `code`, `endCredentials` (also end the account's login keys, MCP clients and app passwords) → `updateSuccessful`, `passwordIssues` |
| `update#PasswordInternal` | `userId*`, `newPassword*`, `newPasswordVerify*`, `requirePasswordChange` → `updateSuccessful`, `passwordIssues`. No old password: for server code only. Every rule for a new password is here ([what it may not be](../security/Sign-In-Pathways.md#what-a-new-password-may-not-be)); the reasons are public messages |
| `reset#Password` | `userId` or `username` (or the email address as `username`): emails a reset password. Anonymous, and answers the same whether or not the account exists |
| `issue#SignInCode`, `end#SignInCode` | `userId*` (to end only one user's: `issuedByUserId`): make, where `user-facade/password@sign-in-codes` is true, or end, a [sign-in code](../security/Sign-In-Pathways.md#a-sign-in-code-from-somebody-who-helps) for another account, which its user gives as `oldPassword` → `username`, `signInCode`, `expireDate`; `ended`. For a service that asked who may, with a recent sign-in: they run only with authorization disabled |
| `enable#UserAccount`, `disable#UserAccount` | `userId*` |
| `set#Preference` | `preferenceKey*`, `preferenceValue`: the current user's preference, as `ec.user.setPreference` does |
| `end#UserVisit` | `visitId*` (or a session's key, `ec.user.sessionKey`) → `sessionCount`: end another session of the current user |
| `get#UserAuthcFactorInfo` | `userId*` → `secondFactorRequired`, `factorTypeEnumIds`, `userAuthcFactorList`, `sendableFactors` |
| `get#ExternalUserAuthcFactorInfo` | The factors the sign-in or password change waiting in this session takes, `sendableFactors` with a masked `factorOption` before the sign-in; send a code by `factorId` |
| `create#UserAuthcFactorEmail`, `create#UserAuthcFactorSms` | `userId*`, `factorOption*` (the address or number) → `factorId` |
| `create#UserAuthcFactorTotp`, `setup#UserAuthcFactorTotp` | `userId*` → `factorId`, `factorOption`; the QR code's text `qrUri` |
| `validate#UserAuthcFactorCode` | `userId*`, `code*` → `verified`, `factorId` |
| `create#SingleUseAuthcCodes` | `userId*`, `numberOfCodes` → `singleUseCodes` |
| `create#UserAccessToken`, `revoke#UserAccessToken` | `description`, `expireDays` → `accessToken`, `tokenId`, `loginKey`, `thruDate`. The token is shown once; revoke takes `tokenId` (or `loginKey`, the stored hash) |
| `find#UserAccessTokens` | `includeEnded` → `accessTokenList` of the current user: `tokenId`, `description`, `fromDate`, `thruDate`; never a token or its hash |
| `create#UserAppPassword`, `revoke#UserAppPassword`, `get#UserAppPasswords` | `name*`, `scope*` (`dav`, `ssh`, `git`, `xmpp` or `ai`, the one protocol that takes it) → `appPasswordId`, `password` |
| `create#UserSshKey`, `delete#UserSshKey` | `publicKey*`, `description` → `sshKeyId`, `fingerprint` |
| `find#UserSshKeys` | `includeEnded` → `sshKeyList` of the current user: `sshKeyId`, `description`, `keyType`, `fingerprint`, `fromDate`, `thruDate` |
| `get#UserDeviceKeys`, `revoke#UserDeviceKey`, `renew#UserDeviceKey` | The devices signed in by key (the desktop and mobile clients) |

The rest are the login steps (`login#UserAccount`, `validate#ExternalUserAuthcCode`, `send#ExternalAuthcCode`, `send#AuthcCodeEmail`, `send#AuthcCodeSms`), `get#InitialAdminNeeded` (→ `needed`, and while it is true the password
rules `minLength`, `minDigits`, `minOthers`; `disabled` when no account exists but `user-facade/login@initial-admin-enabled` is off) and
`create#InitialAdminAccount`, which refuses unless it is needed; its `joinAdvanced` puts the account in `ADMIN_ADV` too.

The services that make or end a factor or its codes refuse another user's account whose sign-in asks for a second factor.

### FactorRecoveryServices

The recovery of a lost second factor ([Factor-Recovery](../security/Factor-Recovery.md)). A refusal is `applied` false with
`reasonCode` and `reason`. Mantle's `IdentityServices` has the same for a caller scoped to organizations.

| Service | |
|---|---|
| `request#StaffRecovery` | `userId*`, `verifyMethodEnumId` (`FvmInPerson`, `FvmVideoCall`, `FvmPhoneCall`), `verifyNote` → `factorRecoveryId`, `approvalRequired`, `operatorApproves`, `personTold` (false when the server cannot mail the owner) |
| `approve#StaffRecovery`, `cancel#Recovery` | `factorRecoveryId*`: the second administrator's approval; the end of an open one |
| `reveal#StaffCode` | `factorRecoveryId*` → `recoveryCode`, `codeExpireDate`, `username`: once, to who asked for it |
| `find#Recoveries` | `userId*` → `recoveryList`, `canRequest` |

The administrator signed in themselves in the last minutes; a job under their name, or Login as, has no such sign-in. The rest
are the sign-in pages' (`use#RecoveryCode`, `get#Enrolment`, `confirm#Enrolment`,
`cancel#ByLink`), the customer's steps (`request#CustomerRecovery`, `start#CustomerRecovery`), `moqui operator`'s
(`find#WaitingApprovals`, `approve#ByOperator`, `start#ByOperator`: nobody else's, `ec.user.operatorUid()`), the job's
(`run#FactorRecoveries`) and the server's own.

### SystemMessageServices

Messages to and from other systems, kept as `SystemMessage` records with a status, retried by jobs.

| Service | |
|---|---|
| `queue#SystemMessage` | `systemMessageTypeId*`, `messageText*`, `systemMessageRemoteId`, `sendNow` → `systemMessageId`. An outgoing message, sent now by default |
| `receive#IncomingSystemMessage` | `systemMessageTypeId*`, `messageText*`, `systemMessageRemoteId`, `remoteMessageId` → `systemMessageIdList`, `duplicateOfId` |
| `store#ReceivedSystemMessage` | `systemMessageTypeId*`, `systemMessageRemoteId*`, `messageId*`, `messageText*` → `systemMessageId`, `duplicateOfId`: for a provider's own receive service |
| `send#ProducedSystemMessage`, `consume#ReceivedSystemMessage` | `systemMessageId*`: send or consume one now |
| `send#AllProducedSystemMessages`, `consume#AllReceivedSystemMessages` | `retryMinutes`, `retryLimit`: the jobs |
| `cancel#SystemMessage`, `reset#SystemMessageInError` | `systemMessageId*` |
| `send#SystemMessageRest`, `send#SystemMessageDirectLocal` | Send services to name in `SystemMessageType.sendServiceName` |

Interfaces to implement: `send#SystemMessage` (`systemMessageId*` → `remoteMessageId`), `consume#SystemMessage` (`systemMessageId*`), `receive#SystemMessage`, `produce#AckSystemMessage`. `org.moqui.sftp.SftpMessageServices` has `send#SystemMessageSftp` and `poll#SystemMessageSftp` (`systemMessageTypeId*`, `systemMessageRemoteId*`, `fileCountLimit` → `fileCount`, `failedFileList`) for messages as files on an SFTP server.

### EntityServices, EntitySyncServices

Data documents and feeds, entity snapshots, and sync between servers.

| Service | |
|---|---|
| `get#DataFeedDocuments` | `dataFeedId*`, `fromUpdateStamp`, `thruUpdateStamp` → `documentList` |
| `get#DataFeedLatestDocuments` | `dataFeedId*` → `documentList`, and moves the feed's `lastFeedStamp` |
| `create#`, `update#`, `clone#DataDocument`; `create#`, `update#`, `delete#` of `DataDocumentField` and `DataDocumentCondition` | Defining data documents in the database: any for who may change them in Tools, and for another user a report of a group of theirs ([Attack-Surface-Tools](../security/Attack-Surface-Tools.md)) |
| `export#EntityDataSnapshot` | `fromDate`, `thruDate`, `entitiesToInclude`, `entitiesToSkip`, `baseFilename` (the file's name ends in `-partial` for a user without `ADMIN_BACKUP_DOWNLOAD`), `fileType` → `recordsWritten` |
| `import#EntityDataSnapshot` | `zipFilename*`, `dummyFks`, `useTryInsert`, `disableEntityEca`, ... → `recordsLoaded`, `failures` (`{location, reason, records}`, each an error too), `skipped` (`{entityName, records, reason}`, left out by rule) |
| `rewrap#EncryptedFields` | `entityNameRegex` → `entitiesDone`, `recordsRewrapped`, `recordsSkipped`, `oldFormatLeft`, `entityList`: after a change of the field key version, or to move data loaded from Moqui Java, every encrypted value and audit copy to `v2` under the active key (plans/archive/Sealed-Secrets.md S1.5); a row changed meanwhile is left to its writer, and run again it writes only what is left; an entity left with no value in a Java format is marked v2 only, after which such a value read there is refused. Plain text stored before a field was encrypted is moved only while `entity-facade@crypt-read-plain` is `true`. Needs the sealed `ENCRYPTION_REWRAP`. Replaces `rewrite#EntityEncryptedFields` and `rewrite#EntityEncryptedFieldsAll` |
| `get#EncryptedFieldStatus` | → `oldFormatTotal`, `entityList` (`entityName`, `oldFormatCount`, `v2Only`): the values still in a format of Moqui Java, by entity |
| `EntitySyncServices.run#EntitySync` | `entitySyncId*`: one sync of an `EntitySync` record, push or pull. The values of custom fields go with their records, their definitions by [a data file on the partner](../data/Custom-Fields.md#who-sees-a-field) |

The top-level `org.moqui.EntityServices` has the interfaces a feed or a document names: `receive#DataFeed` (`documentList*`, `dataFeedId`, `feedStamp`), `receive#DataFeedDelete`, `add#ManualDocumentData` (its `deleted` out-parameter true when the document's source is gone, as a file deleted before it was indexed: the document is left out and a feed takes it out of the index), `transform#DocumentMapping`; and `process#DataFeedPending`, the job that delivers pending feed rows.

### ScreenServices

Form responses, database forms and scheduled screen renders.

| Service | |
|---|---|
| `create#FormResponse` | `formLocation*`, `formId`, `responseMap`, `userId` → `formResponseId` |
| `get#FormResponse` | `formResponseId*` → the `FormResponse` fields, `responseMap`, `dbForm`, `dbFormFieldList` |
| `update#FormResponse`, `delete#FormResponse` | `formResponseId*`, `responseMap*` |
| `get#FormResponseStats` | `formId*` → `formResponseCount` and counts by field |
| `publish#DbForm` | `formId*`, `fromDate`, `fieldNames` → `publishedFieldNames`: start the drafts of a dated form |
| `evaluate#DbFormDependencies` | `formId*`, `values`, `asOfDate` → `visibleFieldNames`, `hiddenFieldNames`, `requiredFieldNames`, `missingFieldNames` |
| `render#ScheduledScreens` | The job that renders and emails each `ScreenScheduled`, as its user when it has one: a user who cannot log in or view the screen is sent nothing, nor is one who no longer has what the find's page was opened for (`pageParameters`) |

The other DbForm services (`create#DbFormField`, `update#DbFormField`, `end#DbFormField`, `create#DbFormFieldSuccessor`, `store#DbFormFieldDependency`, ...) are what the form editor calls ([Db-Forms](../ui/Db-Forms.md)).

### CustomFieldServices

Custom field definitions and the values of a record ([Custom-Fields](../data/Custom-Fields.md#who-defines-a-field)).

| Service | |
|---|---|
| `find#CustomField` | `customFieldId`, `entityName`, `screenPath`, `appPath`, `text`, `includeEnded` → `fieldList`, `entityList`, `typeFieldList`, `screenList`, `groupList`, `mayShare`: what the user may define, with `mayEdit` and `mayLimit` of each field, and what a new field may be made of |
| `store#CustomField` | `customFieldId`, `revision`, the fields of `CustomField`, `options`, `screens`, `recordTypes`, `userGroups` → `customFieldId` |
| `end#CustomField` | `customFieldId*`, `restore` |
| `get#CustomFieldValues` | `entityName*`, `primaryKey`, `recordType`, `screenPath`, `includeEnded` → `fieldList`: a record's custom fields that the user sees, or a new record's with their defaults. Only for services: it does not check the record |
| `store#CustomFieldValues` | `entityName*`, `primaryKey*`, `values` (what a form posted; null is an error), `screenPath`, `isCreate`, `lastUpdatedStamp` (for a caller without a form), `skipRequired`, `checkOnly`, `recordValues` → `changedNames`, `changedValues` (with `checkOnly`): checks the values against the definitions and stores those that the user changed. Only for services: it does not check the record |

Interface to implement: `get#ManagedScreens` (→ `screenList`, `groupList`, `recordLabels`), a `custom-field-screens` provider of an app: the screens whose custom fields the user manages, the groups a field may be limited to, and what the app calls its records.

### PrintServices, ImageServices

| Service | |
|---|---|
| `PrintServices.print#Document` | `networkPrinterId*`, `inputStream` or `serialBlob`, `contentType`, `jobName`, `copies`, `duplex`, `pageRanges` → `printJobId`, `jobId` |
| `PrintServices.print#ResourceDocument` | `networkPrinterId*`, `resourceLocation*` → `printJobId`, `jobId` |
| `PrintServices.print#ScreenDocument` | `networkPrinterId*`, `screenLocation*`, `screenParameters`, `contentType` → `printJobId`, `jobId`: the screen as a PDF |
| `PrintServices.get#ServerPrinters` | `serverHost*`, `serverPort` → `networkPrinterIdList`: a `NetworkPrinter` for each printer of an IPP server |
| `PrintServices.hold#PrintJob`, `release#PrintJob`, `cancel#PrintJob`, `get#PrintJobDetailsFromServer` | `printJobId` |
| `ImageServices.convert#Image` | `inputLocation` or `inputImageStream`, `outputImageFormat*`, `outputResourceReferenceLarge` (and `Original`, `Medium`, `Small`, `Thumbnail`), `pixelWidthLarge*` (and the others) → `contentLocationLarge`, ... |
| `ImageServices.write#Image` | `image*` (bytes or a location), `outputResourceReference*`, `outputImageFormat*` → `contentLocation`, `succeeded` |

The image services need the `image` feature. They read and write jpg, png, gif, tiff, webp and bmp, and with the
`heic` feature (in every package) read heic and heif, the first image of a HEIC sequence too: a HEIC is never written,
so asked for one (or for its own format) they write a jpg, or a png when the image has alpha. An image is read upright,
as its EXIF orientation (a HEIC's `irot` and `imir`) says ([Media](../../plans/archive/Media.md) §2.1), and in sRGB, as its
color profile says, so what is written of it has the photo's colors and no profile.

What a photo says of itself (when and where it was taken, camera, rating, keywords) and a copy of it without that are
`org.moqui.media.MediaServices` `read#ImageInfo` and `copy#ImageWithoutMetadata`
([Media-Helper, Photos](../interfaces/Media-Helper.md#photos)); a copy of a video or sound file without that is its
`copy#MediaWithoutMetadata`, which answers `preparing` until the media helper has made it
([A copy without metadata](../interfaces/Media-Helper.md#a-copy-without-metadata)). What a sound file says of itself (title, artist, album, chapters, length) is its
`read#SoundInfo` ([Sound files](../interfaces/Media-Helper.md#sound-files)). A subtitle file as WebVTT is its `read#Subtitles`
([Subtitles](../interfaces/Media-Helper.md#subtitles)); a film made into one that a browser plays, and the subtitles inside a film, are its
`prepare#WebVideo` and `prepare#Subtitles`, which answer `preparing` with how far they are
([What a player waits for](../interfaces/Media-Helper.md#what-a-player-waits-for)). The pictures of a page of many photos, videos or covers are
its `get#DerivedPicture`, kept in a store with a limit ([Derived pictures](../interfaces/Media-Helper.md#derived-pictures)). An e-book is read by its
`read#BookPackage`, `get#BookMember` and `search#Book`, and `read#PdfInfo` says the title and the count of pages of a PDF ([Books](../interfaces/Books.md)).

### ExpressionServices: decimal formulas

The decimal evaluator of payroll formulas (IronStone People design PE-09): a formula a user writes over named decimal inputs, checked and computed in exact decimal. Its sandbox holds by construction, not by filtering: the Rust parser (`crates/moqui-lib/src/decimal_expr.rs`) builds a tree of numbers, input names, operators and the listed functions, and the evaluator computes over a map of decimals. There is no script engine, ExecutionContext, entity, service or I/O behind it, and neither service reads anything but its parameters.

| Service | |
|---|---|
| `ExpressionServices.validate#DecimalExpression` | `expression`, `inputNames` (a list; a name outside it is refused) → `valid`, `names` (the inputs it reads), `functions` (those it calls), `errorCode`, `errorMessage`, `errorPosition` |
| `ExpressionServices.evaluate#DecimalExpression` | `expression`, `inputs` (a map of name to decimal: a BigDecimal, a whole number, a script number or decimal text), `inputNames` → `valid`, `result` (a BigDecimal), `names`, `missingNames`, `errorCode`, `errorMessage`, `errorPosition` |

The language:
- numbers `12` and `12.50` (no sign, exponent or leading point; up to 28 digits); input names `[A-Za-z_][A-Za-z0-9_]*`, case-sensitive;
- `+ - * /`, unary `-`, parentheses; the comparisons `< <= > >= == !=`; `and`, `or`, `not` (reserved words);
- the functions `if(condition, then, else)`, `min(a, b, ...)`, `max(a, b, ...)`, `abs(x)`, `round(x, places)` (half away from zero), `floor(x, places)` (toward negative infinity) and `ceil(x, places)` (toward positive infinity), places a whole number from 0 to 28;
- two types, an amount and a condition: arithmetic and comparisons take amounts, `and`, `or`, `not` and `if`'s first argument take conditions, and the whole formula is an amount. `if` evaluates only the branch taken, and `and` and `or` stop at the operand that decides, so `if(days == 0, 0, amount / days)` never divides by zero;
- `+`, `-` and `*` are exact while the result fits the decimal type, 28 significant digits and at most 28 places (a product keeps the sum of the scales: `1000.10 * 12` is `12001.20`; past 28 places it rounds to the type, as `/` does), `/` keeps the type's full precision, and nothing else is rounded but by `round`, `floor` and `ceil`; zero has no sign (`-0` is `0`);
- at most 2000 characters and 32 levels of nesting.

A refused formula is answered, `valid` false with the code, a message and the 1-based character position where one applies; it is not a service error, so a caller checking a user's formula keeps its transaction. The codes: `EXPRESSION_REQUIRED`, `EXPRESSION_TOO_LONG`, `EXPRESSION_TOO_DEEP`, `SYNTAX_ERROR` (anything outside the grammar: text, `=`, `;`, `.`, `[`), `NUMBER_INVALID`, `UNKNOWN_NAME`, `UNKNOWN_FUNCTION`, `ARGUMENT_COUNT`, `TYPE_MISMATCH`, `MISSING_INPUT` (every name read must have a value, checked before evaluating; `missingNames` lists them), `INPUT_INVALID` (an input that is not a decimal, or a parameter of the wrong shape), `DIVIDE_BY_ZERO`, `OVERFLOW` and `ROUNDING_PLACES_INVALID`. The formula's records, units, dependencies and rounding stages are the application's (Mantle's payroll components).

```js
const out = ec.service.sync().name("org.moqui.impl.ExpressionServices.evaluate#DecimalExpression")
    .parameters({expression: "round(if(hours > 40, (hours - 40) * rate * 1.5, 0), 2)", inputs: {hours, rate}}).call()
if (!out.valid) throw new Error(out.errorCode + ": " + out.errorMessage)
```

### ServerServices, ServiceServices

Housekeeping jobs: `ServerServices.clean#PrintJobData` and `ServiceServices.clean#ServiceJobRun` (`daysToKeep`, `maxSeconds`), `ServerServices.backup#EmbeddedDatabase` (`dailyCount`, `weeklyCount`, `monthlyCount`, `backupDir`, `systemMessageRemoteId` → `archivePath`, `backupKind`, `bytesWritten`), and `ServerServices.get#VisitClientIpData` (`visitId*`).

## Top-level `org.moqui`

The files directly under `org/moqui` hold the interfaces that have kept their Java names, and one service.

| Service | |
|---|---|
| `EmailServices.send#EmailTemplate` | Interface: the parameters of sending a template ([Mail](#mail-orgmoquimail)) |
| `EmailServices.process#EmailEca` | Interface: what an Email ECA rule's service receives (`emailServerId`, `message`, `fields`, `bodyPartList`, `headers`, `flags`) |
| `GitServices.process#GitEca` | Interface: what a gitECA rule's service receives (`repositoryId`, `source`, `userId`, `refName`, `oldId`, `newId`, and for the pre events `newCommits`, `newCommitIds`, `newCommitsTruncated`, `forReview`, `packBytes`, `isMerge`, `mergeRequestId`, `mergeMethodEnumId`, `mergeSourceCommitId`) |
| `ImageServices.convert#Image` | Interface |
| `SmsServices.send#SmsMessage` | `contactNumber*`, `message*`, `countryCode`, `areaCode`, `fromNumber`, `userId`, `isPromotional` → `successful`, `messageId`, `errorMessage`, `reasonCode`. Sends a text through the messaging bridge of the system's number (or `fromNumber`); a promotional one needs an `sms-consent` yes and counts for its number's day (`smsMaxPromotionalPerNumber`), not the system's |

## Mail: `org.moqui.mail`

`EmailServices` sends and receives; `EmailClientServices` is the mail client's model (accounts, folders, threads, drafts, rules) that the Comms Inbox is built on. Sending and the server sync are Rust (`moqui-mail`, the `smtp` and `imap` features); the client services are inline actions. See [Mail-Inbound](../interfaces/Mail-Inbound.md) and [Comms](../tools/Comms.md).

| Service | |
|---|---|
| `EmailServices.send#EmailTemplate` | `emailTemplateId*`, `toAddresses*`, `ccAddresses`, `bccAddresses`, `bodyParameters`, `attachments`, `createEmailMessage`, `keepIfFailed` (with `createEmailMessage` false, a mail that could not be sent is kept without its subject and text, for 30 days: `clean_UnsentNotices_daily`), `fromUserId`, `toUserId`, `inReplyTo` → `messageId`, `emailMessageId`, `deliveryOutcome` (`not-sent` when refused before any transport, with `notSentReason`; retryable, permanent or uncertain on an SMTP failure), `notSentReason`. For internal use: no login is required, so do not expose it |
| `EmailServices.send#Email` | The same with `body` and `bodyText` given, and a login required |
| `EmailServices.send#EmailMessage` | `emailMessageId*`, `markSent` → `messageId`, `sendError`, `deliveryOutcome`: send a stored `EmailMessage` |
| `EmailServices.send#ScreenRenderEmail` | `screenLocation*`, `screenRenderMode*`, `toAddresses*`, `fileName`, `emailTemplateId`, `bodyParameters`: a rendered screen as an attachment |
| `EmailServices.poll#EmailServer` | `emailServerId*`: receive from IMAP or POP3 and run the Email ECA rules |
| `EmailServices.test#EmailServer` | `emailServerId*`, `testSmtp`, `testStore` → `success`, `stepList`, `folderList` |
| `EmailClientServices.get#UserEmailAccounts` | → `accountList`, `internalEmailAccountId` |
| `EmailClientServices.create#EmailAccount` | `emailAddress*`, `accountName`, `smtpHost`, `storeHost`, `mailUsername`, `mailPassword`, ... → `emailAccountId`, `emailServerId`, `emailIdentityId` |
| `EmailClientServices.sync#EmailAccount` | `emailAccountId*`, `inboxOnly`, `pushOnly` → `outcome`, `newCount`, `updatedCount`, `removedCount` |
| `EmailClientServices.find#Messages` | `emailAccountId`, `view`, `emailFolderId`, `emailLabelId`, `searchText`, `unreadOnly`, `threadMode`, `beforeDate`, `pageSize` → `threadList`, `hasMore`, `nextBeforeDate` |
| `EmailClientServices.get#Thread` | `emailMessageId` or `rootEmailMessageId` → `messageList`, `subject`, `canSend`, `unreadCount` |
| `EmailClientServices.save#Draft` | `emailMessageId`, `emailAccountId` or `emailIdentityId`, `toAddresses`, `ccAddresses`, `subject`, `body`, `attachmentList`, `parentEmailMessageId` → `emailMessageId`, `draftStamp`, `conflict` |
| `EmailClientServices.send#Draft` | `emailMessageId*`, `scheduledSendDate`, `holdSeconds` → `statusId`, `sent`, `messageId`, `sendError` |
| `EmailClientServices.set#MessageFlags` | `emailMessageId`, `emailMessageIdList` or `rootEmailMessageId`, `read`, `flagged`, `answered` → `updatedCount` |
| `EmailClientServices.move#Messages`, `apply#Labels`, `trash#Messages`, `archive#Messages`, `snooze#Messages` | The same message selection, with `emailFolderId*`, `addLabelIdList` and `removeLabelIdList`, `deleteForever` |
| `EmailClientServices.count#UnreadEmail` | `userId` → `unreadCount`, `unreadThreadCount`, `accountCountMap` |
| `EmailClientServices.import#EmailMessages` | `emailFolderId*`, `file`, `fileList`, `location` or `messageText` → `importedCount`, `duplicateCount`, `failedCount` (`.eml` and `.mbox`) |
| `EmailClientServices.run#EmailRules` | `emailAccountId`, `emailFolderId`, `emailRuleId`, `dryRun` → `matchedCount`, `actionCount`, `matchList` |
| `EmailClientServices.create#EmailRule`, `update#EmailRule`, `find#EmailRules` | `ruleName`, `emailAccountId`, `matchAllEnumId`, `conditionList` of `{field, operator, value, header}`, `actionList` of `{action, value}` (or `conditionsJson`, `actionsJson` text) → `emailRuleId`; `ruleList`. The lists are kept as `EmailRuleCondition` and `EmailRuleAction` rows; a component's own rules (demo data) write them with `store#EmailRuleLines`, authorization disabled |

`EmailClientServices` has about ninety services: folders and labels, identities, rules, out of office, text blocks, saved searches, OAuth sign-in of accounts ([Mail-OAuth](../interfaces/Mail-OAuth.md)), scheduled send and snooze jobs, and the change log the clients sync from. Read `runtime/components/base/framework/service/org/moqui/mail/EmailClientServices.xml`.

## Chat: `org.moqui.chat`

Rooms, members, messages and presence in `ChatServices`; end-to-end encryption keys in `ChatKeyServices` ([Chat-Keys](../interfaces/Chat-Keys.md)); bridges to other networks in `ChatBridgeServices` ([Chat-Bridges](../interfaces/Chat-Bridges.md)); what the XMPP server asks in `XmppServices` ([XMPP](../interfaces/XMPP.md)). Mostly inline actions. Many refusals are answers, not errors: read `reasonCode`.

| Service | |
|---|---|
| `ChatServices.create#Room` | `roomTypeEnumId`, `roomName`, `topic`, `memberUserIdList`, `recordEntityName`, `recordId`, `encrypted` → `chatRoomId`, `created`, `reasonCode`. A direct room is one per set of users |
| `ChatServices.find#Rooms` | `filter`, `searchText`, `includeArchived`, `recordEntityName`, `recordId`, `limit` → `roomList`, `unreadTotal`, `mentionTotal` |
| `ChatServices.get#Room` | `chatRoomId`, or `recordEntityName` and `recordId` → `room`, `member`, `access`, `memberList` |
| `ChatServices.add#Member`, `remove#Member` | `chatRoomId*`, `userId` or `userIdList`, `roleEnumId` → `addedUserIdList`. With no user, the current user joins or leaves |
| `ChatServices.send#Message` | `chatRoomId*`, `body` (safe HTML), `replyToEventSeq`, `threadRootEventSeq`, `chatAttachmentIdList`, `mentionUserIdList`, `clientRef` → `eventSeq`, `event`, `duplicate`, `reasonCode` |
| `ChatServices.edit#Message`, `redact#Message`, `react#Message`, `pin#Message` | `chatRoomId*`, `eventSeq*`, then `body` or `key` |
| `ChatServices.get#Timeline` | `chatRoomId` (or the record), `beforeSeq`, `afterSeq`, `aroundSeq`, `limit`, `threadRootEventSeq` → `eventList`, `hasMoreBefore`, `hasMoreAfter`, `lastReadEventSeq` |
| `ChatServices.mark#Read` | `chatRoomId*`, `eventSeq`, `markUnread` → `lastReadEventSeq` |
| `ChatServices.get#UnreadCounts` | `userId` → `total`, `unread`, `mentions`, `roomCounts` |
| `ChatServices.upload#Attachment` | `chatRoomId*`, `file` or `uploadId` → `chatAttachmentId`, `location`, `fileName` |
| `ChatServices.search#ChatEvents` | `searchText*`, `chatRoomId`, `limit`, `pageIndex` → `eventList`, `total` |
| `ChatServices.make#KeptRoom`, `keep#RoomMember` | `roomName*`, `createdByUserId*` → `chatRoomId`; `chatRoomId*`, `userId*`, `roleEnumId` (out of the room with none) → `changed` (`in`, `out`, `role` or null). For a room whose people an application keeps by a record of its own, as a household's room; with authorization disabled only |
| `ChatServices.create#Poll`, `vote#Poll`, `close#Poll` | `chatRoomId*`, `question*`, `optionList*`, `anonymous`, `multiple` → `eventSeq` |
| `ChatServices.set#UserStatus`, `get#UserStatuses` | `status` (online, away, dnd, invisible), `statusText`, `emoji`, `clearAfterMinutes` → `myStatus`; `userIdList` → `statusMap` by user id, only the caller's own for an account from outside (`ec.user.isOutsideAccount()`) |
| `ChatPushServices.run#ChatPush` | `nowMillis` → `jobCount`, `queuedCount`, `sentCount`, `retriedCount`, `failedCount`, `droppedCount`: one round of the chat push worker (internal; the tests' clock; [Qvt-Client, Chat push](../ui/Qvt-Client.md#install-and-web-push)) |
| `ChatPushServices.filter#RingUsers` | `userIdList*`, `fromUserId`, `callSessionId` → `ringUserIdList`: whose devices a call rings through do not disturb (internal) |

The rest of `ChatServices` is link previews, retention jobs, room and user change logs for clients, and the internal services of delivery. The Comms screens call the wrappers in [basic-comms](#comms-screens-basic-comms).

## Calls: `org.moqui.call`

Audio and video calls between users (`CallServices`), phone calls through SIP trunks (`VoiceServices`), and what surrounds them: transfers, queues, call handling rules, IVR menus, recording, captions, voicemail, SMS rooms, SIP devices and speech to text. Inline actions over the `.js` modules beside the files (`Calls.js`, `Voice.js`, `Voicemail.js`, ...); the media and SIP engines are Rust. Refusals are a `reasonCode`, and a repeated call answers `repeated`. See [WebRTC](../interfaces/WebRTC.md), [SIP](../interfaces/SIP.md), [Voicemail](../interfaces/Voicemail.md), [Call-Recording](../interfaces/Call-Recording.md) and [SMS](../interfaces/SMS.md).

| Service | |
|---|---|
| `CallServices.start#Call` | `calleeUserIdList` or `chatRoomId`, `video`, `idempotencyKey`, `requireE2ee` → `callSessionId`, `callLegId`, `call`, `reasonCode` |
| `CallServices.answer#Call`, `join#Call`, `decline#Call`, `leave#Call`, `end#Call` | `callSessionId*` → `callLegId`, `call`, `reasonCode` |
| `CallServices.get#Call` | `callSessionId*` → `call`: its state, participants and the user's own leg |
| `CallServices.find#Calls` | `outcome`, `pageIndex`, `pageSize` → `callList`, `callListCount`: the user's call history |
| `CallServices.count#MissedCalls`, `mark#MissedSeen` | `userId` → `missedCount` |
| `CallServices.create#CallLink` | `name*`, `chatRoomId`, `policy`, `video`, `expiryHours` → `callLinkId`, `token`, `path`: a meeting link for guests |
| `CallServices.get#IceServers` | `callSessionId*` → `iceServers` ([TURN](../interfaces/TURN.md)) |
| `VoiceServices.place#PhoneCall` | `phoneNumber*`, `fromNumber`, `idempotencyKey`, `hideCallerId` → `callSessionId`, `callLegId`, `phoneLegId`, `call`, `reasonCode` |
| `VoiceServices.send#PhoneDtmf`, `hold#PhoneCall`, `resume#PhoneCall` | `callSessionId*`, `digits*` |
| `VoiceServices.get#VoiceCapabilities` | → `supported`, `configured`, `active`, `reasonCode` |
| `VoiceServices.find#MyCallerIds` | → `numberList` |
| `CallTransferServices.transfer#Call` | `callSessionId*`, `targetType*` (user, number or queue), `targetId`, `mode` → `callTransferId`, `call` |
| `CallTransferServices.add#CallParticipant` | `callSessionId*`, `userId` or `phoneNumber` → `callLegId` |
| `CallRecordingServices.start#Recording`, `stop#Recording`, `find#Recordings` | `callSessionId*`, `kind` → `callRecordingId`, `recording` |
| `VoicemailServices.find#Voicemails`, `get#Voicemail`, `mark#VoicemailHeard`, `count#UnheardVoicemails` | `folder`, `heard`, `pageIndex`; `voicemailId*` → `voicemailList`, `voicemail`, `unheardCount` |
| `SmsServices.open#PairRoom` | `toNumber*`, `fromNumber` → `chatRoomId`: the chat room that texts a number |
| `SpeechServices.transcribe#Audio` | `audioLocation` or `audio`, `mediaType*`, `language`, `prompt` → `text`, `reasonCode`, `errorText` |
| `CallHandlingServices.normalize#PhoneNumber` | `phoneNumber` → `number` (E.164), `destinationClass` |

The administration services (`find#`, `store#` and `delete#` of `VoiceTrunk`, `PhoneNumber`, `RingGroup`, `CallQueue`, `IvrMenu`, `CommsSchedule`, `CallerList`, `SipDevice`) and the internal ones of the media nodes are in the same files.

## Resources: `org.moqui.resource`

Files in drives (`FileServices`), wiki pages (`WikiServices`), spreadsheets, rich-text images, co-edited documents, and the DAV server's address. `FileServices` and `WikiServices` are inline actions; the rest are Rust. A git-backed drive or wiki space keeps versions as commits ([Revision-Management](../data/Revision-Management.md)).

### DocumentServices

The internal services `get#DocumentInfo`, `read#Document` and `search#Document` take a `source` map. The
dispatcher `DocumentSourceServices.open#DocumentSource` resolves it as the caller. No location or credentials
are accepted. `DocumentSourceServices.find#DocumentFiles` takes `text` and returns up to 20 eligible Files hits.

| `kind` | Keys and scope |
| --- | --- |
| `drive` | `driveId`, `path`, optional `versionName` under the drive's access rules |
| `mail` | `store` (`email` or `internal`), `attachmentId` in the mounted Inbox provider |
| `wiki` | `wikiPageId` and optional `versionName` for committed text, or `attachment` for a current page attachment. Room exclusions apply even before an agent run. Saved boards describe visible shapes at that revision. |
| `git` | `repositoryId`, `path` and optional `revision` in a hosted repository. Use the owning drive or wiki for their repositories. |
| `record` | `providerId: "invoice"`, `recordId`, `recordContentId` under the invoice provider's checks |
| `sheet`, `board` | `documentId` or `roomId` for a CalcGrid JSON preview (top three rows and up to 30 columns from the first 20 visible sheets), `wikiPageId` for the live board's visible shapes as text |
| `transcript` | One of `callSessionId`, `callRecordingId`, `fileTranscriptId` for a completed, retained transcript. Authorized call readers get `needsTranscript` when none is available. Files jobs require the requester and unchanged source content. |
| `media` | `mediaItemId`: a video of Media (Mantle), of a library of the user's own or of a household whose member they are, with the original. Never through a share |
| `statement` | `driveId`, `path`, `paymentMethodId` and `formatEnumId` (`SifOfx`, `SifBai2` or `NachaReturn`) through Mantle |

Uploads, room attachments and Dev worktree files use Assist's own conversation checks. See
[Reading documents](../ai/Assist.md#reading-documents). The three services return `result` with a version,
format, views, coverage, warnings, `nextCursor` and either `outline` or ordered `parts`. Each part has an `at`
locator and a `cite` ID. `image` is a one-based index into the separate `images` output. Check `reasonCode`
before using a result. A missing or denied source returns `unavailable`. Pass `version` for follow-up reads
to detect replacement (`changed`). A cursor expires in 15 minutes and binds the source, version, caller and
arguments. Supply the original request plus `cursor` to continue.

`range` selects one domain. Counts start at one and both endpoints are included, except `timeMs`, which is a
half-open interval from zero. Use `limit` for fewer parts and `maxChars` for less text. `search#Document` takes
`query` and optional `caseSensitive`. It returns one snippet per matching part. A read accepts `view` of `auto`,
`text`, `image`, `rows` or `transcript` where available.

| Input | Selectors and fidelity |
| --- | --- |
| Plain text, Markdown, source, JSON, XML, YAML, logs, CSV and TSV | `lines:[1,10]` or logical delimited `rows:[1,10]`. HTML and EPUB skip directly hidden content. They do not evaluate external stylesheets. |
| PDF, PNG, JPEG, WebP, GIF, BMP, TIFF, HEIC and HEIF | `pages:[2,3]` for PDF. PDF requires the server's PDF engine, pictures require image support and HEIC/HEIF require `heic`. First frame or image only. |
| XLSX, XLSM, XLSB, ODS | `sheet:"Prices"` or visible `sheetIndex:1`, `cells:"A2:E10"`. Saved values, no recalculation. Requires `xlsx`. |
| DOCX, ODT, RTF, EPUB, PPTX, ODP | `section` and `paragraphs` for body text (paragraphs only for RTF), `slides` for slide text. Slide notes and hidden slides require `includeNotes` and `includeHidden` respectively. Layout, embedded graphics, headers, footers and notes can be omitted. A protected file gives `encrypted`; a book that only obscures its fonts is read. |
| EML, MBOX, ZIP, TAR, GZIP, TGZ | Select `message` or one listed `member` ID, then pass `childRange` for the member. No extraction to disk. `get#DocumentInfo` lists the first 1,000 entries of a ZIP or TAR, and the first messages of an MBOX with the count of all, also where a read is refused for its size or their number. |
| ICS, VCF, transcript text, EDI | `section` for an event or contact, `timeMs` for timestamped text, `segments` for X12, EDIFACT and iTrade. No imports or transcription. |
| Video of a drive or of Media (`video/*`), of any size | `timeMs` for a part, its end null for the film's. Frames evenly over it, each `image` named with its time: 8, or `limit` up to 16; and what is said there, where that is in writing: the user's own transcript of the unchanged file, an SRT or VTT of its name beside it, or text subtitles inside it. `view` is `image` or `transcript`. Info gives length, size, chapters and where the words are from. Frames need the [media helper](../interfaces/Media-Helper.md#frames-for-a-model). |
| SQLite | With `sqlite`, select an ordinary `table` by name from the outline and optionally `rows`. `get#DocumentInfo` with a `table` gives its `columns` in their order. The preview omits blobs and inspects at most 10,000 rows. |
| DOC, PPT, XLS, MSG | Export a copy as DOCX, PPTX, XLSX or EML respectively. See the [decision](../../plans/archive/Document-Legacy-Review.md). |

#### A user's file in another screen

A screen that opens or imports a file the user has on the server takes one parameter, `fileSource`: the keys of a
`drive`, `mail` or `wiki` source with an `attachment`, as JSON text. The script that uses it resolves it as the user
each time, with authorization on:

```js
const {fileFor} = ec.resource.script("component://framework/service/org/moqui/resource/DocumentSources.js")
const file = fileFor(fileSource, {maxBytes: 32 * 1024 * 1024})
if (file.reasonCode) { ec.message.addError(file.message); return }
const text = ec.resource.getLocationText(file.location)
```

It answers `fileName`, `contentType`, `size`, `location` and `versionName`, and for a drive file `driveId`, `path` and
`canWrite`; or `reasonCode` (`unavailable`, `limit`) with a localized `message`. `maxBytes` is
`document-reader@max-bytes` when not given. `infoOnly` leaves `location` out, to show what would be opened. Its rules are
those of a download, and those of Assist's reads as well for an agent, in its run or over `agent-apps`
([Attack surface](../security/Attack-Surface-Files.md#a-file-opened-or-imported-in-another-screen)). Call it in the screen's own
request, never in an async service or a job: a worker does not know of `agent-apps`. With `assistRules` a person's request is
answered as an agent's: `unavailable` for a file they have says that Assist may not open it (`limit` only that it is too
large), which a screen asks that keeps the file open where an agent could read it, as CalcGrid does. Assist's server
asks the same (`DocumentSourceServices.check#AssistFile`) before the page's `fileSource` reaches a model. Never send the
location to a client, and write nothing when the screen is only opened. A `file-opener` puts the screen in the menus of files
([Qvt-Client](../ui/Qvt-Client.md#openers-of-a-file)).

A video is not loaded, so `max-bytes` does not hold for it. Otherwise
the default `resource-facade/document-reader` settings allow 16 MiB, 30 seconds, two concurrent reads per
user and four per server. Results have at most 12,000 characters, 100 parts or 20 hits, 26 columns per tabular part and five
images. The reader bounds work at two million decoded characters or 200 PDF pages, and containers at
1,000 members and 64 MiB expanded across the parent and child. Source and model limits may be smaller.

#### A file shown to a person

`FileServices.get#Preview` shows a file of a drive. For an archive, a message, a mailbox, a document and a SQLite file, and
to say why a workbook does not open, it calls
`preview#Document` (`location*`, `fileName*`, `table`, `maxRows`, `maxChars`), which does not check who asks: a service that
calls it by location has checked that the user may have the file.

| Input | Answer |
| --- | --- |
| ZIP, TAR, TGZ, GZ | `kind` `archive`, `rows` of `[name, size]`, at most 1,000 |
| EML | `kind` `text`: who wrote it to whom, date, subject, the names of its attachments, and its text, also of a message that has only HTML |
| MBOX | `kind` `text`: how many messages, and the first 200 subjects |
| DOCX, ODT, PPTX, ODP, EPUB, RTF | `kind` `text`: its text, of which `get#Preview` asks for 4,000 characters |
| XLSX, XLSM, XLSB, ODS | `kind` `spreadsheet`: the `sheetNames` alone; the rows are `ec.resource.readSheetPreview`'s |
| SQLite | `kind` `spreadsheet`: the tables as `sheetNames`, and the first rows of `table`, else of the first one, under its columns; blobs are left out |

`truncated` says that there is more. A file with no preview gives `reasonCode` (`busy`, `timeout`, `canceled`, `limit`,
`malformed`, `encrypted`, `unsupportedFormat`, `featureOff`, `unavailable`) alone. Do not keep the answer `busy`, `timeout`, `canceled` or
`unavailable`: the next one may be another.

#### A file as a page

`convert#Document` gives a file as Markdown and its pictures, for a page of a wiki space. It writes nothing, and the caller
has checked that the user may have the file.

```js
const made = ec.service.sync().name("org.moqui.resource.DocumentServices.convert#Document")
    .parameters({fileName: file.fileName, contentType: file.contentType, location: file.location}).call()
if (made.reasonCode) { ec.message.addError(made.message); return }
const [page] = made.sectionList // {title, markdown, filenameList}
for (const {filename, content} of made.imageList) ec.resource.getLocationReference(folder + "/" + filename).putStream(content)
```

`content` (an uploaded file, a stream or bytes) is given in place of `location`. `sectionList` has one section, or with
`split` one for each chapter of an EPUB, whose `filenameList` names the pictures it uses. The Markdown has them as
`![alt](_attachments/<filename>)`. Each `content` of `imageList` is a stream, so a script holds none of the bytes.
Call it with no transaction in place, and have `MalwareScan.js` look at the pictures before they are kept.

| Input | Kept | Left out |
| --- | --- | --- |
| HTML | Headings, bold, italic, strike, code, links, lists, tables, quotes. The article alone when the page has exactly one, else the only `<main>`, else all of it | Navigation, forms, scripts, what the page hides |
| MD, MARKDOWN | The text as it is, raw HTML too, so clean it (`StringUtilities.cleanMarkdown`) where its writer is not trusted. YAML front matter becomes a block of code, and its `title` the title | |
| TXT | Paragraphs and line breaks. A sign that Markdown would read is escaped | Indents and runs of spaces |
| EPUB | As HTML, in the order of reading. With `split`, a file that neither the contents nor a heading of its own names goes on with the chapter before it | The contents (`<nav>`), and the page of contents when only a heading is left of it |
| DOCX | Headings by style or outline level, the title, bold, italic, strike, lists with their numbers, links, tables, quotes, code by its style, pictures with their alternative text, text boxes after their paragraph, text added in tracked changes, foot- and endnotes as `[1]` with a list at the end, the words of an equation | The table of contents, underline and colors, and with a note to the user: headers and footers, comments, deleted and hidden text, charts, SmartArt and embedded objects, EMF and WMF pictures, numbers such as `1.1` or `(a)` and those of headings |
| ODT | As DOCX, an equation as it was typed | As DOCX |
| RTF | As DOCX. The number or sign written beside a paragraph makes it an item of a list where the file has no table of lists | As DOCX |
| PPTX, ODP | Each slide under its title or `Slide 3`, its text as nested lists, other boxes as paragraphs, tables, pictures | Dates, footers and numbers of slides, and with a note to the user: hidden slides, speaker notes, comments, and objects as of DOCX |

PNG, JPEG, GIF and WebP pictures are kept as they came, BMP and TIFF as PNG or JPEG, and never an SVG. A picture on a website stays
there under its address. A link is kept with `http`, `https`, `mailto` or `tel`, in a Markdown file also a relative one; of any
other the words stay. `noteList` tells the user what was left out, as localized texts.

A file past a limit is refused, never cut: `document-reader@max-bytes` of input, 64 MiB and 1,000 members expanded, 1 MiB of
Markdown a section and 8 MiB in all. A picture past 200, 10 MiB or 32 MiB in all leaves its alternative text, and is counted
in `noteList`. A refusal has a `reasonCode` (`busy`, `timeout`, `canceled`, `limit`, `malformed`, `encrypted`,
`unsupportedFormat`, `featureOff`, `unavailable`) and a localized `message`. Markdown and plain text of up to 4 MiB take none of
the reader's places, so they are never `busy`.

### FileServices

A drive is a tree of files with members and permissions. Every user has a personal drive but an account from outside
(`ec.user.isOutsideAccount`): `ensure#PersonalDrive` and `create#Drive` refuse it, so ask first where your service keeps something
in the user's own drive. In a drive that such an account has from before `canWrite` is false and `canTrash` true.

| Service | |
|---|---|
| `get#UserDrives` | `includeArchived`, `includeUsage` → `driveList`, `personalDriveId` |
| `create#Drive` | `driveName*`, `description`, `storage` (folder, gitDb, gitLocal, ...), `quotaBytes`, `memberList` → `driveId`, `rootLocation` |
| `list#Folder` | `driveId*`, `path` → `fileList`, `folder`, `drive`, `breadcrumbList` |
| `get#ResourceInfo` | `driveId*`, `path*`, `versionName` → `resource`, with the location to read it from |
| `find#Resources` | `text`, `driveId`, `path`, `fileType`, `modifiedFrom`, `tagId`, `limit` → `resultList` |
| `upload#Resource` | `driveId*`, `path`, `file` or `fileList`, `versionNote`, `conflictPolicy`, `expectedDigest` → `uploadedList`, `versionName`, `conflict`, `gone`, `currentDigest`. With `expectedDigest`, for one file with `conflictPolicy` `replace`, the right to edit is asked of that file (a share of it alone is enough), and a file that is not as it was read is left as it is, and `conflict`, `gone` and `currentDigest` say so as `save#Text`'s do; `uploadedList` is then empty |
| `UploadServices.start#Upload` | `uploadId*`, `uploadGroupId`, `fileName*`, `totalSize*`, `relativePath`, `contentType`, `modifiedDate`, `contentHash`, `driveId`, `path`, `conflictPolicy`, `versionNote`, `targetServiceName`, `writtenServiceName`, `target` → `status`, `receivedSize`, `partBytes`: a file that arrives in parts, up to 50 GB; then `send#UploadPart`, `get#Upload`, `list#Uploads`, `finish#Upload` and `cancel#Upload` by its `uploadId`, and `finish#UploadGroup` by the group's ([Uploads in parts](../data/Uploads.md)) |
| `convert#ImageFile` | `driveId*`, `path*` → `newPath`, `name`, `size`: a picture (HEIC, TIFF, BMP, ...) as a PNG beside it, under a free name |
| `save#Text` | `driveId*`, `path*`, `text`, `versionNote`, `expectedDigest` → `versionName`, `conflict`, `gone`, `currentDigest`, `diff`; refused past the drive's quota. With `expectedDigest`, the `ec.resource.digest` of the file taken before its text was read, nothing is written when the file is not that any more: `conflict` is true (no error), and `gone`, `currentDigest` and `diff` are as `get#TextDiff` answers them. A file that has exactly `text` already is no conflict: nothing is written, and `versionName` is its present one. It has its own transaction, begun after the malware scan: call it with none in place |
| `create#Folder` | `driveId*`, `path`, `name*` → `newPath` |
| `rename#Resource` | `driveId*`, `path*`, `newName*` → `newPath` |
| `move#Resource`, `copy#Resource` | `driveId*`, `path` or `pathList`, `toDriveId`, `toPath`, `conflictPolicy` → `movedList`, `copiedList` |
| `trash#Resource`, `restore#Resource`, `empty#Trash` | `driveId*`, `path` or `pathList` → `trashList` |
| `get#TextDiff` | `driveId*`, `path*`, `text` → `gone` (no file is there), and else `currentDigest`, for the `expectedDigest` of a save over it, and `diff` (`ec.resource.textDiff` from the file to `text`; null for a file that is no text or over 2 MB). Writes nothing |
| `get#Versions`, `get#VersionDiff`, `restore#Version` | `driveId*`, `path*` → `versionList` |
| `share#Resource` | `driveId*`, `path`, `sharedWithUserId` (or a group, party, email, or `isLink`), `permissionEnumId`, `expireDate`, `password` → `shareId`, `linkToken`, `linkPath` |
| `download#Zip` | `driveId*`, `path` or `pathList` → `zipLocation`, `zipFilename`, `fileCount` |

What a file is by its name (`fileType`, `icon`, `isEditableText`), and what to do with one of an older Office format, is `kindOf(name, isDirectory)` and `adviceFor(name)` of `component://framework/service/org/moqui/resource/FileKinds.js`.

Also members and ownership, favorites, tags, activity, previews, public share links (`open#PublicShare`, `list#PublicShare`, ...) and the index jobs.

### TrashServices

The trash of `dbresource://` deletes a user asks for ([Revision-Management, Trash](../data/Revision-Management.md#trash)).

| Service | |
|---|---|
| `trash#Location` | `location*` → `trashId`, `driveId`: into its drive's trash under a drive's root, else `dbresource://.trash`; other storage is deleted. The caller checks the user may delete it |
| `list#Items` | → `trashList` (`trashId`, `location`, `name`, `isDirectory`, `size`, `trashedDate`, `expiresDate`, `trashedByUserId`), `trashDays`: the root trash |
| `restore#Item`, `delete#Item` | `trashId*` → `location` |
| `restore#DriveItem` | `trashId*` → `driveId`, `path`: an item of a drive's trash back to its path. Internal (`allow-remote="false"`): the caller has locked the trash row and checked the right, as `FileServices.restore#Resource` and a records drive's `restoreServiceName` do |
| `empty#Trash` | → `deletedCount`: the root trash |
| `purge#Trash` | `daysToKeep` (`resource-facade@trash-days`), `maxSeconds` → `deletedCount`: every trash, the job's |

### WikiServices

An account from outside has no notes space either: `ensure#UserNotesSpace` refuses it. `get#WikiPageAccess` answers `canDelete` beside
`canUpdate`, as a page of its notes from before may still be deleted.

| Service | |
|---|---|
| `get#PublishedWikiPageText` | `wikiSpaceId*`, `pagePath`, `versionName`, `getPageText` → `wikiPageId`, `pageText`, `pageLocation`, `publishedVersionName` |
| `get#WikiPageInfo` | The parameters of `get#WikiPageReference`, `versionName` → `pageLocation`, `pageName`, `attachmentList`, `breadcrumbMapList`, `currentVersionName` |
| `update#WikiPage` | `wikiSpaceId*`, `pageName*`, `wikiPageId` or `pagePath`, `parentPath`, `pageText`, `wikiType`, `versionNote` → `wikiPageId`, `pagePath`, `versionName`, `createdRecord`. Creates the page when it is not there. Without the space's `allowAnyHtml` an `html` page is cleaned and an `md` page's raw HTML; a `txt` page, and one of a type of no renderer, is stored as written |
| `import#WikiPage` | `file` (an upload) or `fileSource`, `wikiSpaceId` (the user's notes by default), `parentPath`, `pageName`, `split` (a book as a page for each chapter), `keepOriginal` → `wikiSpaceId`, `wikiPageId`, `pagePath`, `pageCount`, `imagesKept`, `warningList` (localized texts), `failedPaths`. Internal. Call it with no transaction in place ([A document made a page](../data/Revision-Management.md#a-document-made-a-page)) |
| `render#WikiPage` | `wikiSpaceId`, `pagePath` or `wikiPageId`, `versionName`, `baseLinkUrl` → `pageHtml`, `pageText`, `wikiType`, `renderedAs`, `exists`: the page as HTML to show, found under its space (never by a location), for a user who may view it, by its type and the space: markdown or HTML cleaned unless `allowAnyHtml`, a script page live only with `allowScriptPages`, anything else escaped text. With `allowAnyHtml` a Markdown page that has HTML outside of the safe set shows a board's `[[...]]` as written. Write `pageHtml` with no template expansion (in Vue by `v-html`: a `</div>` of the page ends a `v-pre`) |
| `get#WikiPageTypes` | → `wikiTypeList`, `scriptTypes`, `plainTypeList`, `scriptTypeList`: the types a user may give a new page, `md`, `html`, `txt`, and with `DATABASE_ADMIN` the script types `fancy`, `html.fancy`, `md.fancy`, `markdown.fancy`, which run as server script for whoever views the page. `check#WikiPageType` refuses any other, and a script page's file to a user without it (SEC-SCR-81) |
| `check#BoardSpace` | `wikiSpaceId*` → `offered`: whether the boards of the space are offered on this page beside the user's own. True, unless an application's service ECA says otherwise; not remote |
| `create#WikiSpace` | `wikiSpaceId*`, `rootPageDirectory`, `wikiType`, `repositoryKind`, `memberList` → `wikiSpaceId`, `rootPageLocation` |
| `move#WikiPage`, `delete#WikiPage` | `wikiPageId`, or `wikiSpaceId` and `pagePath`; `toWikiSpaceId`, `toParentPath`, `toPageName` |
| `get#WikiSpacePages` | `wikiSpaceId*`, `currentPagePath` → `allChildFileFlatList`, `rootChildResourceList` |
| `search#WikiPages` | `text*`, `wikiSpaceId`, `wikiSpaceIdList` (only of these spaces), `limit`, `retrieval` (`hybrid`: by meaning too where an embedding model is set up) → `pageList`, `usedIndex`, `usedMeaning` |
| `get#WikiPageHistory`, `get#WikiPageVersionDiff`, `restore#WikiPageVersion` | The page → `versionList`, `currentVersionName`, `publishedVersionName` |
| `get#WikiPageBacklinks`, `get#WikiPageLinks` | The page → `backlinkList` |
| `upload#WikiPageAttachment`, `delete#WikiPageAttachment` | The page, `attachmentFile` or `filename` → `attachmentReference`; a deleted file of a `dbresource://` space goes to the trash |
| `request#WikiPageReview` | The page, `versionName`, `reviewerUserIdList`, `dueDate`, `note` → `wikiPageReviewIdList`; then `decide#`, `refuse#`, `cancel#WikiPageReview` |
| `decide#WikiPageReview` | `wikiPageReviewId*`, `decision*` (`approve` or `changes`), `decisionNote`, `comparedVersionName`, `publish` → `statusId`, `publishedVersionName`. An approval that publishes needs the `comparedVersionName` that `get#WikiPageVersionDiff` answers for the `wikiPageReviewId`, with what the version changes |

### The others

| Service | |
|---|---|
| `SpreadsheetServices.read#Spreadsheet` | `location` or `contentBytes`, `sheetName` or `sheetIndex`, `headerRow`, `maxRows` → `sheetNameList`, `headerList`, `rowList`. The `xlsx` feature |
| `SpreadsheetServices.calculate#Spreadsheet` | `location` or `contentBytes` (an xlsx with formulas), `cellValues` (cell to value: `B2`, `Inputs!B2`; a text is set as typed, so `=B2*2` is a formula), `readCells` (cells and ranges), `outputLocation`, `returnBytes` → `sheetNameList`, `valueMap`, `textMap` (as formatted), `contentBytes`. Sets the cells, evaluates the workbook on the IronCalc engine and reads; xlsx only, and a workbook given back keeps no charts, images or pivot tables |
| `SpreadsheetServices.load#SpreadsheetEntity` | `entityName*`, `location` or `contentBytes`, `fieldMap`, `loadMode` → `recordCount` |
| `ResourceServices.upload#RichTextImage`, `get#RichTextImage` | `contentFile*` → `url`; `imageId*` → `location` |
| `MalwareServices.scan#File` | `location` or `content` (bytes, text or a stream), `fileName`, `mimeType`, `place` (the way the file came in, for the log), or a `fileList` of such maps, which have one time limit together (once the scanner does not answer, the rest are not sent) → `clean`; `content`, the bytes to keep in place of those given (a picture without its metadata, `resource-facade/uploads@remove-image-metadata`); `message`, when the file is refused (by the scanner, or by the rules of `resource-facade/uploads`); `tryAgain`, when the scanner did not answer; `unscannedReason`, when nobody looked at it (`OFF`: `resource-facade/malware-scan@address` is empty; `OVER_SIZE`: it is over `max-bytes` and `over-size` is `allow`); for a `fileList` a `resultList` of these. A file not scanned is not `clean`: the caller decides. `component://framework/service/org/moqui/resource/MalwareScan.js` has `check(files, place)`, which throws for a refused file and lets one through that was not scanned, `refused(files, place)`, which answers the first refused one, and `answers(files, place)`, each file's; all of them put the bytes to keep in the file's `content`, so keep that. For bytes that come in Base64 or in parts; an uploaded file has been through it ([The malware scan](../security/Attack-Surface-Files.md#the-malware-scan)). Call it before the transaction's first use of the database |
| `ResourceServices.gc#ContentBlobs` | `dryRun` → `deletedCount`, `deletedBytes`: the job that removes unreferenced blobs |
| `CollabServices.get#CollabDocument`, `save#CollabDocument` | `documentKey*`, `versionNote` → `snapshotText`, `isOpen`, `versionName`. The `collab` feature |
| `DavServices.get#SyncAddresses` | `driveId` → `enabled`, `davUrl`, `filesUrl`, `calendarsUrl`, `addressBooksUrl`, `sftpUrl` ([Sync](../interfaces/Sync.md)). The `dav` feature |

## Search: `org.moqui.search`

`SearchServices` indexes and searches data documents through the search facade. Inline actions.

| Service | |
|---|---|
| `search#DataDocuments` | `indexName*`, `queryString*`, `documentType`, `orderByFields`, `highlightFields`, `pageIndex`, `pageSize`, `flattenDocument` → `documentList`, `documentListCount`, and the page values |
| `index#DataFeedDocuments` | `dataFeedId*`, `dataDocumentId`, `fromUpdateStamp`, `thruUpdateStamp`, `batchSize` → `documentsIndexed` |
| `index#DataDocuments` | Implements `receive#DataFeed`: the feed's receive service that indexes `documentList` |
| `delete#DataDocument` | `documentId*`, `indexName`, `dataDocumentId` |
| `delete#Documents` | `indexName*`, `timestampField`, `daysToKeep`, `queryString` → `deletedCount` |
| `index#WikiSpacePages` | `dataDocumentId*`, `wikiSpaceId` |
| `embed#PendingDocuments` | `indexName`, `documentType`, `batch` → `embedded`: for semantic search, when it is enabled |

`ElasticSearchServices.xml` only includes `delete#Documents` under its old name, for `ServiceJob` records that still name it.

## Reports and monitoring: `org.moqui.report`, `org.moqui.monitor`

`ReportServices` is the report engine: datasets, queries, saved definitions (dashboards, reports, alert rules), schedules and their deliveries. `MonitorServices` and `TelemetryServices` are the monitor's incidents, releases, recovery, runtime settings and telemetry jobs. All Rust, but for the reads of the report screens (`ReportReads.js`) and the framework's scope policy. See [Monitoring](../tools/Monitoring.md).

| Service | |
|---|---|
| `ReportServices.list#Datasets`, `get#Dataset` | → `datasets`; `datasetId*` → `dataset` (each with `id`, `timeField` and `service`, true for a dataset that answers report queries with frames rather than records) |
| `ReportServices.query#Documents` | `datasetId*`, `queryString`, `filters`, `from`, `thru`, `sort`, `pageIndex`, `pageSize` → `hits`, `total`, `nextCursor`, `notices` |
| `ReportServices.run#Query` | `query*` → `frames`, `range`, `notices` |
| `ReportServices.list#Definitions`, `get#Definition`, `save#Definition` | `definitionType`; `definitionId*`; `definition*`, `note` → `definition`. The group a definition is shared with (`definition.userGroupId`) is one the saver belongs to or one whose share artifact (`org.moqui.report.share.<userGroupId>`) their own grant holds (`SHARE_GROUP_UNAVAILABLE` otherwise); a group kept as stored is not asked again |
| `ReportServices.find#ShareGroups` | `groupIds` → `groups` (`userGroupId`, `description`, `own`): the groups the caller may share a definition with, their own and of those named the ones they may name by the share artifact; `refusedGroupIds` |
| `ReportServices.render#Dashboard` | `definitionId*`, `variables`, `filters`, `from`, `thru`, `panelId` → `dashboard` |
| `ReportServices.preview#Report` | `definitionId*`, `renderMode`, `from`, `thru`, `variables` → `contentBase64`, `contentType`, `filename` |
| `ReportServices.create#Schedule`, `send#Report` | `definitionId*`, `cronExpression*`, `renderMode`, `userId` or `userGroupId` → `screenScheduledId` |
| `ReportServices.find#BusinessDatasets`, `get#BusinessDataset` | `datasetId`, `status` → `datasets`: the business datasets the caller reads or stewards, with state and checks; `datasetId*` → `dataset`, and for its steward `fields`, `conditions`, `uses`, `usesAvailable` |
| `ReportServices.get#BusinessDatasetOptions` | → `policies` (each with its `scopeParameter`), `operators`, `functions`, `canCreate`, and for a caller who may create a dataset `documents` |
| `ReportServices.store#Schedule`, `list#Schedules`, `pause#Schedule` | `screenScheduledId`, `definitionId`, `cronExpression`, `renderMode`, `recipientUserIds`, `recipientGroupIds`, `recipientCap`, `emailTemplateId`, `expectedRevision` → `screenScheduledId`, `deliveryMode`, `revision`, `recipientCount`: a schedule checked for each recipient ([Report delivery](../tools/Monitoring.md#report-delivery)); → `schedules`, the caller's own |
| `ReportServices.check#ReportAudience`, `find#ReportRecipients` | `definitionId*`, `recipientUserIds`, `recipientGroupIds`, `recipientCap` → `recipients` (each `eligible` or not with a `reasonCode`), `overCap`; `permissionId`, `term`, `userIds`, `groupIds` → `canDeliver`, `users` and `groups` that may be proposed, `selectedUsers`, `refusedUserIds`, `refusedGroupIds`: who may be named as a recipient, by the engine's rule or among a permission's holders |
| `ReportServices.find#ReportOccurrences`, `get#ReportOccurrence` | `screenScheduledId`, `received`, `administrative`, `pageIndex` → `occurrences`; `occurrenceId*` → `occurrence` (with `ownerName` for its owner and the administrator), `deliveries`, `ownDelivery`, `administers` |
| `ReportServices.get#AlertState`, `find#AlertDeliveries` | `definitionId*` → an alert rule the caller reads: `own`, `ownerName` (the owner by name; none for a shipped rule), `business`, `template`, `paused`, `available` with a `reasonCode`, and for the owner or an equivalent recipient `instances` (each series' labels, state, times and last value); `definitionId`, `received`, `administrative` → `deliveries`: each recipient's last outcome of the caller's own business rules, or the deliveries to the caller |
| `ReportServices.find#FiringAlerts` | `businessOnly`, `hiddenComponents` → `alerts` (`definitionId`, `title`, `own`, `ownerName`, `business`, `firingCount`, `firingSince`), `alertCount`: the rules firing now whose state the caller may know |
| `ReportServices.find#ScreenSchedules`, `store#ScreenSchedule` | `screenScheduledId` → `schedules`: the screen schedules the caller set up for themselves; `screenScheduledId*`, `cronExpression`, `renderMode`, `noResultsAbort`, `fromDate`, `thruDate`, `emailSubject`, `paused`, `clearFields` → `paused`: the timing, format, subject and pause of one of them, nothing else of the row |
| `ReportServices.create#Annotation` | `text*`, `time`, `source`, `tags`, `serviceName`, `recordType`, `recordId`, `link` → `annotationId`: a change marker or a business event on the time series |
| `MonitorServices.create#Incident`, `update#Incident`, `add#IncidentNote`, `list#Incidents` | `title*`, `severity`, `serviceName`, `summary` → `incidentId`, `incident` |
| `MonitorServices.list#RuntimeSettings`, `set#RuntimeSetting` | `key`, `value*`, `minutes*`, `reason*`: a setting changed for a while on every instance |
| `TelemetryServices.clean#TelemetryData`, `rollup#Metrics`, `scrape#Targets`, `run#Checks` | The telemetry jobs |

`ReportServices` also has the stewardship of business datasets (`create#BusinessDataset`, `store#BusinessDataset`, ...), definition versions, export and import, git sync of definitions, and the owned-resource services of schedules and alert rules.

## User interface: `org.moqui.ui`

What the shell and shared widgets call. `NotificationServices` is inline actions with Rust for push, `StatusServices` is inline, `ShellServices` is Rust but for `get#ScreenHelp` (a script), and `UnitServices` runs `UnitPolicy.js`.

| Service | |
|---|---|
| `NotificationServices.get#UserNotifications` | `inboxEnumId`, `topic`, `viewed`, `fromDate`, `text`, `pageIndex`, `pageSize` → `notificationList`, `notificationListCount`, `unreadCounts`, `approvalCount` |
| `NotificationServices.mark#NotificationsViewed` | `notificationMessageId` or `notificationMessageIdList`, `inboxEnumId` → `viewedCount` |
| `NotificationServices.approve#NotificationMessage`, `refuse#NotificationMessage` | `notificationMessageId*`, `reason` → `results`: calls the topic's approve or refuse service. A topic with `approveAtLink` is approved on its link's page only |
| `NotificationServices.store#WebPushSubscription`, `delete#WebPushSubscription`, `get#WebPushStatus` | `endpoint*`, `p256dhKey*`, `authSecret*` → `subscriptionId` |
| `NotificationServices.register#PushDevice`, `unregister#PushDevice` | `provider*` (fcm, unifiedpush), `token*`, `p256dhKey`, `authSecret`, `appId`, `platform`: a native app's FCM token or UnifiedPush endpoint, with its push keys |
| `NotificationServices.ack#Push` | `ackId*` → `acked`: the current user's device showed the push |
| `NotificationServices.find#PushHealth` | → `deviceList`, `totals`: every user's push devices and their counts (PushHealthAdmin) |
| `NotificationServices.send#WebPush` | `userIdList*`, `title`, `link`, `linkList` (in place of `link`: each user gets the first they may open), `topic`, `tag` → `sentCount`, `failedCount`. Internal; a persisted notification sends it |
| `ShellServices.get#ShellCounts`, `publish#ShellCounts` | `userId` → `counts`, `suites`; `userIdList*`: the badge counts of the shell, and of each [suite](../ui/Qvt-Client.md#suites) with its own |
| `ShellServices.get#OtherSuiteTopics` | `userId` → `topicList`: the notification topics the user finds in another suite's shell than the page's, which a list or count here leaves out |
| `ShellServices.get#OtherSuiteApps` | → `appNameList`: the current user's apps of another suite than the page's |
| `ShellServices.get#CommsRoot`, `get#CommsLinks` | `userId` → `appRoot`, `appRootList` (`path`, `suite`); `path*`, `chatRoomId`, `userIdList` → `linkList`: the Comms app for the links a person follows, and a link for others ([Links to Comms](../tools/Comms.md#links-to-comms)). Internal; a script uses `CommsLinks.js` |
| `ShellServices.get#Providers`, `call#Providers` | `hook*`, `parameters`, `sourceId`, `mutation` → `providerList`; `results`, `failedParts`, `refusedUserIdList` and `allowedUserIdList` (of `chat-target` and `call-target`): the shell providers the apps declare, then those a component's conf registers (`screen-facade/shell-providers`: `sms-consent`, `shell-indicator`, `same-organization`). A `world-source` and a `world-act` name the screen that guards them and run in its frame; one whose screen the user may not view is left out. A `world-source` is refused with `mutation`, a `world-act` without `mutation` and `sourceId` |
| `WatchServices.get#People`, `open#PeopleChat` | `recordList*` (`[[entityName, id]]`), `lastChange` → `recordList` (`people`, `more`, `changedBy`); `recordEntityName*`, `recordId*`, `userId` → `chatRoomId`: who else has a record open that a page of the user is about, and a chat with them ([Entity-Watch](../logic/Entity-Watch.md#who-else-is-here)) |
| `WatchServices.get#UserNames` | `userIdList*`, `chat` → `nameMap`, `chatUserIdList`: what the current user is told these people are called, where they edit a document with them or are in one [place](../tools/Comms.md#rooms), and with `chat` those of them the user may start a chat with. Internal; the sockets run it |
| `ShellServices.get#Appearance`, `set#UserScreenTheme` | `screenThemeId` → `appearance` ([Themes](../ui/Themes.md)) |
| `ShellServices.get#ScreenHelp` | `screenPath*` → `found`, `helpList` (`title`, `text`), `truncated`: a screen's help pages for an agent (the `screen_help` tool), for a screen the user may open |
| `StatusServices.get#StatusBar` | `statusId`, `statusTypeId`, `statusFlowId` → `current`, `stages`, `transitions`, `next` |
| `StatusServices.get#StatusColors` | `statusIdList` → `colors` |
| `UnitServices.get#UnitContext`, `store#Unit`, `store#UnitConversion`, `preview#UnitConversion`, `end#UnitConversion` | Units and conversions with revisions: `uomId`, `toUomId`, `conversionFactor`, `amount` → `unitRows`, `conversionRows`, `convertedAmount` |

A notification itself is sent with `ec.makeNotificationMessage()` ([JS-Core-API](JS-Core-API.md)), not a service.

## Sign-in: `org.moqui.sso`, `org.moqui.public`, `org.moqui.ext`

`AuthServices` is single sign-on through an `AuthFlow` (an identity provider) and the app login of the desktop and mobile clients; `RecentAuthServices` asks a user to confirm who they are before a sensitive step ([Recent-Auth](../security/Recent-Auth.md)). Both Rust. `public.AccountServices` is the account flow of a public site, each service taking one `input` map and answering one `result` map from `Account.js`, with `allow-remote="false"`.

| Service | |
|---|---|
| `sso.AuthServices.get#AppProviders` | → `authFlowList`: the identity providers a login page shows |
| `sso.AuthServices.login#User` | `authFlowId*`, `returnTo`, `reauth`: redirects to the identity provider |
| `sso.AuthServices.logout#User` | `returnTo` |
| `sso.AuthServices.check#Flow` | `authFlowId*` → `passed`, `message`, `callbackUrl` |
| `sso.RecentAuthServices.check#RecentAuth` | `maxAgeSeconds`, `required` → `recent`, `authAgeSeconds`, `method`, `secondFactor` |
| `sso.RecentAuthServices.reauthenticate#User` | `password`, `code` → `reauthenticated`, `codeNeeded`, `sendableFactors` |
| `public.AccountServices.start#Session`, `complete#Session`, `end#Session` | `input` → `result`: sign in and out |
| `public.AccountServices.send#SessionCode` | `input` (`factorId`, one of the `sendableFactors` that `start#Session` answered) → `result.message`: a code for the sign-in that waits in this session, with the same answer when none waits |
| `public.AccountServices.begin#Registration`, `verify#Registration`, `request#Recovery`, `manage#Account`, `manage#FactorRecovery` | `input` → `result` |
| `ext.GoogleServices.verify#ReCaptcha` | `reCaptchaToken`, `reCaptchaSecret`: an error when the token does not verify, or when the `reCAPTCHA.site.key` preference is set without `reCAPTCHA.secret.key`; with neither key nothing is verified |
| `ext.GoogleServices.get#ReCaptchaStatus` | → `keysSet`: whether both keys are set, never the keys |

## Administration: `org.moqui.admin`

What the System app's administration screens and the apps that mount them (IronStone Admin) call: access (groups, memberships, grants), configuration (instance settings, translations, identity providers, connections, protocols), identity (sessions and credentials of an account), operations (jobs, system messages, mail outcomes, notification topics), data transfer (the imports and exports of registered targets), backups, readiness (the registered checks and refreshes, the settings index and the support summary) and the AI Constitution. Inline actions over `.js` modules (`Access.js`, `ConfigurationSettings.js`, `OperationJobs.js`, ...); the Constitution services are Rust (`llm`). The write services take the `expectedRevision` that the read gave and answer `applied`, `reasonCode` and `reason` instead of failing.

A screen reads through `AdminCalls.js` beside them: `ec.resource.script('component://framework/service/org/moqui/admin/AdminCalls.js').read(serviceName, parameters, fallback)` calls the service in a transaction and an error frame of its own and answers `{out, failure}`, `failure` being the refusal's own reason ("CODE: words", or "PERMISSION is required") or the fallback text, never an exception's text. A `service-call` with `ignore-error="true"` clears the message, so a screen could not tell a refusal from an empty list.

| Service | |
|---|---|
| `AccessServices.find#Groups`, `get#Group` | `text`, `appName`, `kind`; `userGroupId*` → `groupList`; `group`, `members`, `grants` |
| `AccessServices.store#Membership`, `end#Membership` | `userGroupId*`, `userId*`, `fromDate`, `thruDate`, `expectedRevision`, `reason` → `applied`, `revision` |
| `AccessServices.preview#Grants`, `apply#Grants` | `userGroupId*`, `grantList*`, `expectedRevision*` → `changeList`, `applied` |
| `AccessServices.get#MatrixContext`, `apply#MatrixChanges` | The Capabilities screen's matrix: `appName`, `groups`, `kind`, `text`, `changes` (the proposal's tokens) → `columns`, `matrixRows`, `listRows`, `proposal`, `failure`; `changes*`, `revisions`, `reason` → `resultList`, `appliedCount`, `remainingChanges` |
| `ConfigurationServices.get#InstancePreference` | `settingKey*` → `value`, `numberValue`, `source`: a registered instance setting, for the code that uses it |
| `ConfigurationServices.get#EffectiveSettings`, `store#InstancePreference` | `settingKey`, `settingGroup`; `settingKey*`, `value`, `expectedRevision` |
| `ConfigurationServices.store#LocalizedMessage` | `original*`, `locale*`, `localized`, `expectedRevision` |
| `ConfigurationServices.find#Connections`, `store#Connection`, `test#Connection` | `adapterKey*`, `connectionKey`, `values`, `enabled` → `connectionList`; `passed`, `checkList` |
| `IdentityServices.find#Sessions`, `revoke#Sessions` | `userId`, `userIdList` or `allUsers` (with `text`, a name), `activeOnly`; `sessionKeyList`, `allOthers` → `sessionList`; `sessionCount` |
| `IdentityServices.get#AccountCredentials`, `revoke#AccountAccess` | `userId*`, `kindList`, `reason` → `factorList`, `credentialList`; `revokedCounts`, `failedKinds`, `leftList` |
| `IdentityServices.revoke#AllAccess` | `kindList`, `countOnly`, `reason` → `revokedCounts`, `failedKinds`, `pausedJobNames`. Every account's; `ADMIN_IDENTITY_MANAGE`, `ADMIN_IDENTITY_GLOBAL` and a recent sign-in |
| `OperationServices.find#Jobs`, `store#Job`, `find#JobRuns` | `jobName*`, `expectedRevision*`, `cronExpression`, `paused` → `jobList`; `applied`, `nextRun` |
| `OperationServices.find#Messages`, `apply#MessageRecovery` | System messages by `state`, `systemMessageTypeId`, `direction` → `messageList` |
| `OperationServices.find#MailOutcomes`, `retry#MailOutcome` | `state`, `emailMessageId`; `emailMessageId*`, `expectedRevision*` → `outcomeList`; `sent` |
| `OperationServices.find#Topics`, `store#TopicSubscription` | `topic*`, `username*`, `receiveNotifications`, `emailNotifications` |
| `DataTransferServices.find#ImportTargets`, `find#ExportTargets`, `find#Transfers` | The registered targets (`moqui.server.TransferTarget`) and their runs: `direction` (`import`, `export`), `targetId`, `scopeKey`, `state`, `fromDate`, `thruDate`, `pageIndex` → `targetList`, `canRun`; `transferList`, `transferCount`. `ADMIN_TRANSFER_VIEW` |
| `DataTransferServices.stage#Import`, `configure#Import`, `validate#Import`, `apply#Import`, `get#Transfer`, `retry#ImportItems`, `get#ImportReport` | The steps of an import, dispatched by its target's registration and run as the caller: `targetId*`, `operationKey`, the step's values → the import's state, counts and a page of `importRows`; `resultList`; `reportCsv`, `filename` |
| `DataTransferServices.get#ExportFields`, `preview#Export`, `run#Export` | An export of a registered target to its caller: `targetId*`, `scopeKey`, `selection`, `fieldList`, `operationKey` → `target`; `rowCount`, `fieldList`, `omittedFieldList`; `fileText`, `filename`, `contentType`, or `refused` with `reasonCode` and `reason` |
| `DataTransferServices.find#ExportRuns`, `get#ExportContext`, `run#ExportRequest` | What the Exports and Export data screens read and post: `kind`, `targetId`, `state`, dates, `pageIndex` → `transferList` (each with `countText`), `targetList`, `canRun`; `targetId`, `scopeKey`, `option1` to `option3`, `fields`, `review` → `targetOptions`, `elsewhereList`, `exportTarget`, `scopeOptions`, `slotList`, `fieldOptions`, `selectedFields`, `deniedFieldText`, `preview` or `previewRefusal`, `operationKey`; the same request with `operationKey` → `run#Export`'s answer. `ADMIN_TRANSFER_VIEW` or `ADMIN_TRANSFER_RUN`; the export `ADMIN_TRANSFER_RUN` |
| `DataTransferServices.find#ImportRuns`, `get#ImportDetail` | What the Imports and ImportDetail screens read: `targetId`, `scopeKey`, `state`, dates, `pageIndex` → `transferList` (each with `countText`, `detail`, `ownerRoute`, `ownerParameters`), `targetList`, `canRun`; `targetId*`, `operationKey*`, `pageIndex`, `errorsOnly` → the import as `get#Transfer` answers it with `importTarget`, `scopeTitle`, `importRows` (`sourceText`, `proposedText`, `warningText`), `failedCount`, `canEdit`. `ADMIN_TRANSFER_VIEW` or `ADMIN_TRANSFER_RUN` |
| `CertificateServices.get#Certificates`, `setup#AcmeName`, `renew#AcmeName`, `update#AcmeName`, `remove#AcmeName`, `renew#AcmeCertificates` | System › Certificates (Rust, `crates/moqui-host/src/acme`): the names this node answers and the certificate each is served → `certificateList`, `listenPort`, `directoryUrl`, `stagingUrl`, `challengePort`; a name set up with ACME: `hostName*`, `directoryUrl`, `contactEmail`, `termsAgreed`, `skipCheck` → `hostName`, `checkText`, or `reasonCode`; renewed now, stopped (`renewing`), removed; the renewal job → `renewed`, `failed`. The System screen's authorization |
| `ListenerServices.get#Listeners`, `set#Listener` | The listeners turned on and off while the server runs (Rust, `moqui_core::listeners`; [Run-Deploy](../Run-Deploy.md#settings-and-the-environment)): each listener's state and the settings behind it, with where each value comes from (with its port, host, own settings, the services carried on it with their switches, and for a way in whether clients reach it) → `listenerList`, `running`, `origin`, `recentChanges` (the last 20 changes since the start); `name*`, `enabled*`, `port`, `host`, `access`, `reason` (to turn one off), `persist`, `endNow`, `confirmLockout`, `confirmPublicHttp`, `confirmDependents` → `applied`, `message`, `settingList`, `outcomeList`, `noteList`, or `reasonCode` and `confirm`. `ADMIN`; to set, also the sealed `LISTENER_CONTROL` and a recent sign-in |
| `BackupServices.get#Coverage`, `find#Archives`, `run#Backup` | What is backed up and how the last backup went, the archives kept (metadata only), and one run of the instance's backup job: `reason`, `operationKey` → `coverage`, `canRun`, `mayRun`, `holdReason`; `archiveList`; `applied`, `stateText`, `reason`. `ADMIN_BACKUP_VIEW`, `ADMIN_BACKUP_RUN` |

| `ReadinessServices.get#Readiness`, `request#Refresh` | The checks of the registered readiness providers (`moqui.server.ReadinessProvider`) the caller may read, and one run of a registered refresh (`RefreshOperation`): `providerKey`, `ownerApp`, `healthGroupEnumId`, `state` (`notReady`: every one but `ready`), `scopeParameters`, `instanceOnly`, `expensiveOnly` (default false for lightweight providers, true for expensive providers only) → `hasExpensive`, `checks` (each with `state`, `message`, `subject`, `scope`, the freshness texts, `fixRoute`, `fixId`, `fixParameters`, `refreshKey`), `providers`, `failedProviders`, `checkedText`, `ownerOptions` and `groupOptions` (the owners and groups of the providers the caller may read, less those whose service refused the caller); `refreshKey*`, `scopeParameters`, `reason`, `operationKey` → `state` (`requested` or `failed`), `message`. A signed-in user; each provider's and operation's own permission |
| `ReadinessServices.get#Overview`, `get#HealthCards`, `get#SupportSummary` | The checks that are not ready, worst first, and the health cards (each with the key of its place: `route`, `routeId`, `parameters`); the health cards alone, with no provider run (Health's header); the support summary of the instance, its checks, protocols and effective settings, `redacted` for someone outside → `attention`, `notReadyCount` (all of them), `cards`, `failedProviders`, `hasExpensive`; `cards`; `summary`. `ADMIN_OVERVIEW_VIEW` |
| `ReadinessServices.find#Settings` | The settings index: `text`, `ownerApp`, `settingsGroupEnumId` → `entries` (the registered `SettingsEntry` rows whose screen opens to the caller's own groups, each with `destinationRoute` and `providerKey`), `appOptions`, `groupOptions`. A signed-in user |
| `ReadinessServices.check#InstanceSetup` | One of the framework's own checks, by its provider's key: `providerKey*` → `checks`. `ADMIN_OVERVIEW_VIEW` |
| `ServiceStatusServices.get#ServiceStatus` | Whether what people use on this server works, for whoever is signed in: always the same list → `serviceList`, each with `serviceKey` (`pages`, `sync`, `mailOut`, `comms`, `media`, `maps`, `backup`), `state` (`working`, `notWorking`, `notSetUp`, `notKnown`), `isSetUp`, `checkedDate` and, for `backup`, `lastSuccessDate`. No reason, host, path or count, which are `get#Readiness`'s. Outgoing mail with a server is `notKnown` and `isSetUp`. Kept for a minute (cache `moqui.admin.service.status`). A signed-in user |

`IdentityServices` and `OperationServices` also define the interfaces an application implements so its records show in administration: `define#OwnedResourceLookup`, `define#OwnedResourceTransfer`, `define#OwnedResourcePause`. `DataTransferServices` defines those of a transfer target's owner (`define#ImportStep`, `validate#TargetRow`, `apply#TargetRow`, `find#TargetScopes`, `find#TargetRuns`, `run#TargetExport`); a target's `ownerRoute` is a key the screen showing it resolves by its mount's routes ([Mounting the administration screens](../../runtime/components/base/tools/README.md#mounting-the-administration-screens)), never a URL. A component that gives out links, codes or invitations ends its own when every one is ended by a post-service rule on `IdentityServices.end#ComponentLinks` (`kind`, `countOnly` → `endedCount`, `failedCount`), with `org/moqui/admin/GivenLinks.js` ([Credentials](../security/Credentials.md#ending-access)). A readiness provider, a refresh operation and a settings entry are seed rows too, with a service answering the readiness contract: [Practices-App-Dev](Practices-App-Dev.md#readiness-refresh-and-settings-registrations).

## Git: `org.moqui.git`

Repositories kept by the server (in the database, on disk, or a mirror of a remote), with reads, commits, refs, merges, branch rules, webhooks and merge requests. Rust (`moqui-git`, the `git` feature); merge requests and webhooks are partly inline. See [Git-Hosting](../interfaces/Git-Hosting.md).

| Service | |
|---|---|
| `GitServices.find#GitRepositories` | `text`, `repositoryKind`, `includeArchived`, `includeMirrorSets`, `mirrorSetId`, `pageIndex`, `pageSize` → `repositoryList`, `repositoryListCount` |
| `GitMirrorSetServices.find#MirrorSets`, `store#MirrorSet` | Lists of repositories kept as mirrors ([Git-Hosting, Mirror sets](../interfaces/Git-Hosting.md#mirror-sets)) |
| `GitServices.init#GitRepository`, `fetch#GitRepository` | `repositoryId*` → `headCommitId`. A fetch may take minutes: call it with no transaction in place |
| `GitServices.get#GitRefs` | `repositoryId*`, `refType` → `defaultBranch`, `headCommitId`, `refList` |
| `GitServices.get#GitLog` | `repositoryId*`, `revision`, `path`, `afterCommitId`, `limit` → `commitList`, `hasMore` |
| `GitServices.get#GitCommit` | `repositoryId*`, `commitId*`, `stats` → `commit`, `fileList`, `insertions`, `deletions` |
| `GitServices.get#GitTree` | `repositoryId*`, `revision`, `path` → `commitId`, `isFile`, `entryList` |
| `GitServices.get#GitBlob` | `repositoryId*`, `path*`, `revision` → `size`, `binary`, `text`, `bytes` |
| `GitServices.get#GitBlame` | `repositoryId*`, `path*`, `revision`, `withLines` → `commitId`, `lineCount`, `hunkList` (`startLine`, `lineCount`, `commitId`, `shortId`, `summary`, `authorName`, `authorEmail`, `authorDate`, `lines`). Refused past the conf's size, line, history, comparison and time limits |
| `GitServices.get#GitArchive` | `repositoryId*`, `revision`, `format` (`zip`, `tar.gz`), `path` → `archiveLocation`, `fileName`, `contentType`, `archiveSize`, `contentBytes`, `fileCount`, `commitId`, `skippedList`: a file shared by the callers of that archive, to serve with `ec.web.sendResourceResponse(archiveLocation, false, fileName)` and never to delete. Refused past the conf's limits and for a tree with unsafe names |
| `GitServices.get#GitRepositoryUsage` | `repositoryId`, `repositoryIdList` → `usageList` (`repositoryId`, `repositoryKind`, `storedBytes`, `objectCount`, `lfsBytes`, `lfsObjectCount`), `totalStoredBytes`, `totalLfsBytes`: current after a push; for an application's quota code, not a visitor's route |
| `GitServices.delete#GitRepository` | `repositoryId*` → `directoryRemoved`, `directoryKept`: the repository and all the framework keeps of it. Needs delete (the right that forces a push): wrap it in the application's own rule; cannot be undone |
| `GitServices.check#GitLfsUpload` | An interface: the service `git-server` `lfs-upload-check-service` names, asked before an LFS upload with `repositoryId`, `userId`, `uploadBytes`, `objectCount`, `objectList`, and again once stored (`stored`, `uploadBytes` 0); its errors refuse |
| `GitServices.commit#GitFiles` | `repositoryId*`, `message*`, `fileMap`, `removePaths`, `renameMap`, `branch`, `newBranch`, `asProposal` (with `mergeRequestId`, `topic`, `title`, `description`, `draft`), `expectedBlobIds`, and with authorization disabled only `authorName`, `authorEmail`, `fileLocationMap`, `bypassBranchRules` → `commitId`, `refName`, `conflict`, `errorCode` (`GitFileChanged`), `conflictList` (`path`, `expectedBlobId`, `currentBlobId`), `mergeRequestId`, `mergeRequestNum`, `mergeRequestCreated`: one commit as the current user, to a branch (update), a new branch (create) or as a merge request's head with no branch (view); the branch rules apply as to a push |
| `GitServices.fork#GitRepository` | `sourceRepositoryId*`, `repositoryId*`, `description` → `repositoryId`, `forkNetworkId`, `refCount`: a repository of the source's kind sharing its objects, with its branches and tags; needs view of the source, the rest is the application's rule; `localPath` with authorization disabled only |
| `GitServices.get#GitCommitRefs` | `repositoryId*`, `commitId*`, `limit` → `commitId`, `refList` (`refName`, `refType`, `shortName`, `isDefaultBranch`), `truncated`: the branches and tags that contain a commit |
| `GitServices.get#GitCommitPushers` | `repositoryId*`, `commitIdList` (at most 500), `commitId` → `pusherList` (`commitId`, `userId`, `username`, `updateId`, `pushDate`): who brought each commit to the repository |
| `GitServices.create#GitRef`, `delete#GitRef` | `repositoryId*`, `refName*`, `refType`, `revision`, `message` → `objectId`, `commitId` |
| `GitServices.get#GitCompare` | `repositoryId*`, `head*`, `base`, `headRepositoryId` (a fork of the same network), `withDiffs`, `checkMergeable` → `aheadBy`, `behindBy`, `commitList`, `fileList`, `mergeable` |
| `GitServices.merge#GitRefs` | `repositoryId*`, `source*`, `target*`, `method`, `message`, `checkOnly` → `commitId`, `mergeable`, `conflictPaths` |
| `GitServices.create#GitCommitStatus` | `repositoryId*`, `commitId*`, `state*`, `context`, `targetUrl`, `description`: a CI check. A context under a prefix of `git-server` `reserved-status-contexts` (none by default) only with authorization disabled (`GitReservedContext`) |
| `GitServices.store#GitWebhook` | `repositoryId*`, `url*`, `events`, `secret`, `active` → `webhookId` |
| `GitServices.store#GitRepositoryMirror`, `find#GitRepositoryMirrors`, `delete#GitRepositoryMirror`, `push#GitRepositoryMirror` | `repositoryId*`, `mirrorId`, `url`, `username`, `credential`, `hostKeyFingerprint`, `refPattern`, `deleteRefs`, `enabled` → `mirrorId`; `repositoryId*` → `mirrorList` (`hasCredential`, never the credential); `mirrorId*` → `deleted`; `mirrorId*` → `queued` (a push running: `GitMirrorBusy: `). A new host, user or host key needs the credential again (or `clearCredential`). The delete right on the repository, or authorization disabled |
| `GitServices.fetch#GitRefs` | `repositoryId*`, `remoteUrl*`, `username`, `password`, `refMap*` (remote ref → local ref under `refs/heads/`, `refs/tags/`, `refs/merge-requests/`) → `fetched`, `problems`. With authorization on, a push's branch and reachability rules, and a merge request ref only as an imported one's first head. The delete right, or authorization disabled |
| `GitReviewServices.create#MergeRequest` | `repositoryId*`, `sourceRef*`, `title*`, `sourceRepositoryId` (a fork's branch: update right on the fork), `targetRef`, `description`, `draft`, `reviewerUserIdList`, `mergeRequestNum` (authorization disabled only); `imported` with `statusId`, `createdDate`, `mergedDate`, `closedDate`, `authorUserId` (authorization disabled or the delete right: no event fires) → `mergeRequestId`, `mergeRequestNum` |
| `GitReviewServices.propose#MergeRequest` | `repositoryId*`, `targetRef*`, `headCommitId*`, `topic`, `title`, `description`, `draft`, `mergeRequestId` → `mergeRequestId`, `mergeRequestNum`, `created`: what a push to `refs/for/<branch>` calls; authorization disabled only |
| `GitReviewServices.detach#MergeRequestSource` | `mergeRequestId*` → `sourceDetachedDate`: a merge request from a fork stops following the fork's branch; the delete right on the fork, its author, or authorization disabled |
| `GitReviewServices.set#MergeRequestHidden` | `mergeRequestId*`, `hidden` → `hiddenDate`: its head is not fetched or read by id while hidden; authorization disabled, else the delete right |
| `GitReviewServices.submit#MergeRequestReview`, `merge#MergeRequest`, `find#MergeRequests` | `mergeRequestId*`, `decision*`, `note`, `expectedHeadCommitId` (an approval needs it: `GitHeadRequired`; when another is the head now: `GitStaleRef`) → `statusId`; `mergeMethodEnumId`, `message`, `expectedHeadCommitId` (another head now: `GitStaleRef`), `deleteSourceBranch`, `forceDeleteSourceBranch` (authorization disabled only: a fork's branch) → `commitId`, `conflictPaths` |
| `GitServices.queue#GitWebhookEvent`, `GitReviewServices.queue#MergeRequestEvent` | `repositoryId*`, `event*`, `action`, `payload`; `mergeRequestId*`, `action*`: an event to the repository's webhooks. The update right on the repository, or authorization disabled |
| `GitCiServices.find#PipelineRuns` | `repositoryId*`, `refName`, `event`, `statusId`, `mergeRequestId`, `commitId`, `pipelineName`, `pageIndex`, `pageSize`, `includeHidden` → `runList`, `runCount`: pipeline runs ([Pipelines](../interfaces/Pipelines.md#services)) |
| `GitCiServices.get#PipelineRun`, `get#JobRun` | `pipelineRunId` (or `repositoryId`, `runNum`); `jobRunId*` → `run`, `jobList`, `canUpdate`; `job`, `stepList`, `failedTestList`, `artifactList` |
| `GitCiServices.get#JobLog` | `jobRunId*`, `afterChunkSeq`, `limit`, `offset`, `maxBytes`, `watch` → `chunkList`, `nextChunkSeq`, `text`, `nextOffset`, `logBytes`, `finished`, `statusId`; with `watch`, the topic `GitCiJobLog` |
| `GitCiServices.get#RunArtifact` | `artifactId*`, `offset`, `maxBytes` → `artifact` (with its `ci-artifact://` `location`), `bytes`, `nextOffset`, `done` |
| `GitCiServices.send#RunArtifact` | `artifactId*`, `inline`, `inlineActive` → `artifact`: sends it as the response (an HTML, SVG, XML or JavaScript file inline only with `inlineActive`, sandboxed) |
| `GitCiServices.set#RunArtifactKeep` | `artifactId*`, `keep*` → `artifact`. Needs update, or authorization disabled |
| `GitCiServices.run#Pipeline`, `rerun#PipelineRun` | `repositoryId*`, `pipelineName*`, `refName`; `pipelineRunId*` → `pipelineRunId`, `runNum`, `statusId`. Need update |
| `GitCiServices.cancel#PipelineRun`, `approve#PipelineRun`, `retry#JobRun` | `pipelineRunId*`; `jobRunId*` → `statusId`, `approvalState`, `jobRunId`. Need update (approve: or authorization disabled) |
| `GitCiServices.find#CiSecrets`, `store#CiSecret`, `delete#CiSecret` | `repositoryId` or `ownerId`; `secretId`, `name`, `value`, `scope` (`protected`, `tags`, `environment`), `environmentId` → `secretList` (no values), `secretId`, `deleted` |
| `GitCiServices.find#CiEnvironments`, `store#CiEnvironment`, `delete#CiEnvironment` | `repositoryId` or `ownerId`; `environmentId`, `name`, `targetUrl`, `token`, `cloneUrl`, `requiredPipeline`, `approvalRequired`, `approverGroupId`, `allowedRefs`, `dataTypes` → `environmentList` (`hasToken`, never the token; `targetUrl`, `cloneUrl` and `approverGroupId` to a maintainer only, `approverGroupSet` to everybody), `environmentId`, `deleted` |
| `GitCiServices.request#GitDeployment` | `repositoryId*`, `environment` (or `environmentId`), `refName`, `commitId` → `deploymentId`, `statusId`, `pipelineRunId`, `message`. Needs update ([Pipelines](../interfaces/Pipelines.md#deployments)) |
| `GitCiServices.decide#GitDeployment`, `cancel#GitDeployment` | `deploymentId*`, `decision` (approve, refuse), `reason` → `statusId`. Decide: an approver, never the requester; cancel: update or the requester |
| `GitCiServices.find#GitDeployments`, `get#GitDeployment` | `repositoryId*`, `environment`, `statusId`, `commitId`, `pageIndex`, `pageSize` → `deploymentList`, `deploymentCount`; `deploymentId*` → `deployment`, `canDecide`, `canCancel`. Need view; `errorText` and all of `deployResult` to a maintainer only (others: its `status`, `component` and `commitId`), `leaseId` also to who may approve it |
| `GitCiServices.find#GitDeploymentDeciders` | `deploymentId*`, `userIds*` → `userIds`: those of them who decide the deployment, as `decide#GitDeployment` holds its caller (an application that keeps the repository has a say: `check#GitRestWrite` `deployment.approver`). Authorization disabled only |
| `GitCiServices.find#RunnerPools`, `store#RunnerPool`, `delete#RunnerPool`, `create#RunnerPoolToken` | `runnerPoolId`, `poolName`, `instanceHostId`, `poolKind`, `trusted`, `enabled`, `maxConcurrent`, `allowedImages`, limits → `poolList`, `runnerPoolId`, `token` |
| `GitCiServices.get#RunnerUsage`, `delete#RepositoryRuns` | `repositoryId` or `ownerId`, `periodKey` → `minutesUsed`, `secondsUsed`, `untrustedMinutesUsed`, `jobCount`, `runningCount`; `repositoryId*` → `runCount` (a repository's runs, secrets, environments and schedules removed; `delete#GitRepository` does this itself) |
| `GitCiServices.check#PipelineRun`, `get#PipelineRunUrl` | Interfaces: what the conf's `git-ci` `run-check-service` and `run-url-service` receive and answer |

For files, prefer the resource facade with a `git` location or a git drive ([Resources](#resources-orgmoquiresource)); these services are for the repository itself.

## Agents and AI tasks: `org.moqui.agent`

LLM tasks, agent runs, approvals, triggers, skills and the administration of models. Rust in `moqui-llm` (the `llm` feature), except the evaluation services (`AgentEval.js`). See [Assist](../ai/Assist.md), [A2A](../ai/A2A.md) and [MCP](../ai/MCP.md).

| Service | |
|---|---|
| `AiTaskServices.run#Summarize` | `text*`, `maxWords`, `focus` → `summary`, `modelId` |
| `AiTaskServices.run#Classify` | `text*`, `labelList*`, `multiple` → `label`, `labelList` |
| `AiTaskServices.run#Extract` | `text*`, `fieldMap` or `schema` → `valueMap` |
| `AiTaskServices.run#Translate` | `text*`, `targetLanguage*` → `translatedText` |
| `AiTaskServices.run#Generate` | `instructions*`, `text` → `generatedText` |
| `AiTaskServices.run#AiTask` | `taskType*`, `input`, `modelId` → `output`, `modelId`: a task of the registry (`list#AiTaskTypes`) |
| `AiTaskServices.propose#AiFieldValue` | `entityName*`, `fieldName*`, `pk` or `recordId`, `instructions` → `proposedValue`, `currentValue`, `reason` |
| `OutsideServices.ask#Question` | `question`, `shownHost` → `state`, `answer`, `links` (`title`, `url`), `host`: for an account from outside with `AgentAskOutside`, with no transaction open ([Outside answers](../ai/Outside-Answers.md)). `OutsideServices.find#Sources` is the interface of the service that finds the articles |
| `AgentServices.start#AgentRun` | `messageText*`, `agentId`, `conversationId`, `surface` → `runId`, `conversationId`, `statusId`, `queued` |
| `AgentServices.cancel#AgentRun`, `submit#AgentInput`, `get#AgentRunEvents` | `runId*`, `messageText`, `afterSeq` → `statusId`, `eventList` |
| `AgentServices.decide#AgentApproval` | `approvalId*`, `decision*`, `feedback`, `arguments` → `statusId` |
| `AgentTriggerServices.store#AgentTrigger`, `fire#AgentTrigger` | `agentId`, `triggerTypeEnumId`, `cronExpression`, `dataDocumentId`, `instructions` → `triggerId`; `runId` |
| `AccountPolicyServices.get#AccountPolicies`, `store#AccountPolicy`, `withdraw#Allowances` | `userIdList` → `policyMap`, by user id what is allowed to each [guarded account](../ai/Guarded-Accounts.md#what-it-is-allowed); `userId*`, `allowLinks`, `allowOutsideSites`, `allowOutsideMail`, `allowOutsideCalls`, `allowAgentsAround`, `disabled` → `changed`; `userId*` → `changed`, turns off what is allowed beyond the start and nothing on. Internal; the last two only with authorization disabled, by a service that checked who may |
| `AgentAdminServices.check#LlmQuota` | `userId`, `scope` → `withinQuota`, `reason`, `usedTokens`, `maxTokens` |
| `AgentAdminServices.get#EffectiveConfig`, `test#Endpoint` | → `enabled`, `endpointList`, `modelList`, `bindingList`; `ok`, `latencyMs` |
| `AgentAdminServices.get#AgentModels` | `agentId*` → `modelList`: the model the agent would run on now, on its own and as a worker of each agent that calls it |

Each `run#` task also takes `async` (answers `taskId`), `webhookUrl` and `allowInTransaction`. `AgentServices.get#UserFacts` is the interface of a user-facts provider. `AgentEvalServices` scores runs and runs experiments over datasets; `RemoteAgentServices` stores remote A2A agents and MCP servers.

## Edge and client sync: `org.moqui.edge`

`EdgeServices` is the link between a local node and its edge node: pairing, the queue between them, replication and delegated calls. Rust. `ClientSyncServices` is what an offline-capable client uses: calls made once per client reference, and uploads in chunks. Inline.

| Service | |
|---|---|
| `EdgeServices.get#LinkStatus` | → `nodeRole`, `state`, `url`, `rttMs`, `lastError`, `compatible` |
| `EdgeServices.create#PairingCode`, `pair#EdgeNode` | `validMinutes` → `code`; `url*`, `code*`, `expectFingerprint` |
| `EdgeServices.get#PairingCodes`, `cancel#PairingCode` | → `codeList` (the unused codes); `pairingCodeId*` → `cancelled` |
| `EdgeServices.enqueue#Item` | `kind*`, `conversationKey*`, `idempotencyKey`, `payload`, `contentLocation` → `queueItemId`, `created`: an item for the other end, delivered in order once the link is up |
| `EdgeServices.get#QueueStatus` | `pairedNodeId` → `kindList`, `paused` |
| `ClientSyncServices.call#ClientRequest` | `serviceName*`, `clientRef`, `parameters` → `result`, `duplicate`: the call runs once per `clientRef` of the user |
| `ClientSyncServices.upload#Chunk` | `uploadId*`, `offset*`, `total*`, `fileName`, `contentType`, `chunk` → `received`, `complete` |
| `ClientSyncServices.get#UploadStatus`, `take#Upload` | `uploadId*` → `received`, `total`, `complete`; `location`, `fileName`, `fileSize` |

## Development and operations: `org.moqui.dev`

What the Tools and System apps call. Their reach is wide (SQL, conf files, restart), so each is gated by its own permissions; read a service's description before calling one from application code. Rust (`moqui-tools`, `moqui-devkit`, and the host's load runner), except `InstanceServices`.

| File | |
|---|---|
| `DatabaseServices` | The database tools: `get#Capabilities`, `compare#Schema` (`entityNames` → `tables`, `errors`), `run#Sql` (`sqlText*`, `parameters`, `allowChanges`, `token`, `limit` → `results`), `explain#Sql`, `get#TableStats`, `get#DatabaseActivity`, the data grid (`get#DataGridRows`, `export#DataGrid`), saved queries and connections ([Database](../tools/Database.md)) |
| `org.moqui.calc.CalcServices` | CalcGrid documents ([Database](../tools/Database.md#calc-mode), `moqui-calc`): `open#CalcDocument` (`definitionId`, or `source` with `columns`, `sort`, `filter`, or `workbookBytes` with `workbookName`, or `workbookLocation` → `roomId`, `shared`, `seq`, `unsaved`, `sheets`, `charts`, `evaluateMs`, `slowMs` (`calc@slow-ms`), `truncated`, `functions`, and of a workbook file `asValues`, `leftOut`, `lost`), `get#CalcCells` (`roomId*`, `sheet`, `row`, `column`, `width`, `height`, `since`, `client`, `selection` → `blockJson`, `seq`, `unchanged`, `peers`), `get#CalcState` (`roomId*` → the room's state), `edit#CalcDocument` (`roomId*`, `ops*`: edits applied in order, then one calculation: `input`, `paste`, `restore`, `clear`, `clearFormatting`, `style`, `fill`, `width`, `height`, `freeze`, `insertRows`, `deleteRows`, `insertColumns`, `deleteColumns`, `addSheet`, `renameSheet`, `moveSheet`, `deleteSheet`, `charts`, and alone `undo` or `redo` of the caller's own → the room's state with `canUndo`, `canRedo`), `get#CalcCellContent` (a cell as typed), `refresh#CalcDocument`, `save#CalcDocument` (`roomId*`, `title`, `definitionId`, `userGroupId` → `definitionId`, `version`, `roomId`), `revert#CalcDocument` (`roomId*`: everyone's unsaved edits discarded → the room's state), `export#CalcDocument` (`maxBytes`: refused with a message when the workbook is larger → `contentBytes`, `filename`), `close#CalcDocument`. `render#CalcDocument` (`definitionId*`, `profileId` → `contentBytes`, `filename`, `title`, `rowCount`: the saved document as an xlsx in no room, what a scheduled report sends; `allow-remote` false) and `get#CalcScope` (`definitionId*`, `profileId` → `scope`, `access`: the fingerprint of the caller's scope, which decides who shares a room and who may be sent an export). `check#CalcAgentRead` (`definitionId*` → `keptReason`: why agents may not have the document at all). `get#CalcProfiles` (→ `tools`, `profiles`, `canAuthor`), `find#CalcEntities` (`profileId`, `term` → `entityNames`), `set#CalcProfile` (`profileId*`: the caller's current access), `offer#FileOpener` (→ `offer`: whether the caller may open a file as a sheet; the condition service of the file-opener `calcgrid`, `allow-remote` false), `get#CalcFrame` (`definitionId*`, `range*`, `profileId` → `frame`: a range as a table, the source of the report dataset `calcgrid`). Each takes `profileId`: without it the call needs the Tools app, with it the access profile named, which the caller must hold ([CalcGrid and access profiles](../tools/Database.md#calcgrid-and-access-profiles)). A saved document's room is shared by the people of one scope on the server that opened it, and follows the document's edit log; a scratch workbook's is its opener's |
| `EtlServices` | Mappings that load a file into entities: `store#EtlMapping`, `check#EtlSample`, `run#EtlMapping` (`mappingId` or `mapping`, `location` or `contentBytes`, `wait` → `runId`, `statusId`, `loadCount`, `errorCount`), `get#EtlRuns` |
| `DevToolsServices` | The artifact index and XML edits: `find#Artifacts` (`text`, `kinds`, `components` → `artifacts`), `get#Artifact`, `get#ArtifactRefs` (`artifactId*`, `direction`), `apply#XmlOps`, `restart#Server` |
| `ComponentServices` | Conf and components on a running server: `reload#Conf`, `scan#Components`, `load#Component` (`componentName*`, `dataTypes` → `report`), `load#ComponentData`, `deploy#Component`, `update#Component` ([Component-Deploy](../tools/Component-Deploy.md)) |
| `LoadServices` | Load runs from Tools: `start#LoadRun` (`scriptLocation*`, `targetUrl`, `parameters` → `runId`), `get#LoadRunStatus`, `compare#LoadRuns` ([Load-Runner](../tools/Load-Runner.md)) |
| `SimServices` | `run#Steps` (`steps`, `read`, `label` → `steps`, `readResult`): service calls one after another in a sim run |
| `InstanceServices` | Provisioning application instances and their databases: `provision#AppInstance` (`appInstanceId`), and the interfaces `init#Instance`, `start#Instance`, `create#Database` with Docker, MySQL and Postgres implementations |

## Process stories: `org.moqui.hemp`

The process stories of the loaded components, from the `hemp/` directory each one ships ([Dev AIDE](../tools/Dev-AIDE.md)): who does what with an application, step by step. Rust (`moqui-devkit`, `src/hemp/story/`), read only, and there on a production server too. Both ask for the permission `HEMP_STORY_VIEW`: grant it to the groups your application shows stories to, and check your own right first.

| File | |
|---|---|
| `StoryServices` | `find#Stories` (`component` → `stories`, each with `component`, `story`, `title`, `kind`, `stepCount`, `actorCount`, `laneCount` and, for one that cannot be read, `problem`; `setCount`: how many components have a `hemp/` at all) and `get#Story` (`component*`, `story*` → `title`, `description`, `hash`, the counts, `lanes` and `steps`, each step with its `condition`, `action`, `sentence`, `leadsTo` and, when another story tells it, `detail`). A story is named, never located: `story` is `FulfillOrder`. The files are read at each call, so keep what you need |

## Comms screens: `basic-comms`

`runtime/components/base/basic-comms/service/org/moqui/comms/` holds the services of the Comms app's screens. They are wrappers over the mail, chat and file services that answer in the shape a screen wants, so server code usually calls the framework service and a screen or a client calls these. Inline actions. See [Comms](../tools/Comms.md).

| Service | |
|---|---|
| `InboxServices.get#InboxData` | → `accountList`, `mailboxList`, `searchList`, `totals`, `prefs` |
| `InboxServices.find#InboxRows` | `view`, `emailAccountId`, `emailFolderId`, `searchText`, `unreadOnly`, `cursor`, `pageSize` → `threadList`, `hasMore`, `nextCursor` |
| `InboxServices.get#ThreadView` | `store*`, `threadId*` → `thread` |
| `InboxServices.set#ThreadState` | `targetList`, `action*` (read, unread, flag, ...), `snoozedThruDate`, `emailFolderId` → `updatedCount`, `failedList` |
| `ComposeServices.get#ComposeData` | `emailMessageId`, `replyToEmailMessageId`, `forwardEmailMessageId`, `to`, `subject`, `recordEntity`, `recordId` → `compose` |
| `ComposeServices.save#ComposeDraft`, `send#Compose` | `fromValue*`, `toJson`, `ccJson`, `subject`, `body`, `scheduledSendDate` → `emailMessageId`, `sent`, `sendError` |
| `ComposeServices.search#Recipients` | `term`, `mode`, `limit` → `optionList` |
| `ChatScreenServices.get#ChatData` | `limit` → `me`, `prefs`, `roomList`, `unreadTotal`, `mentionTotal` |
| `ChatScreenServices.find#RecordRoom` | `recordEntityName*`, `recordId*` → `chatRoomId`, `created`: the room of a record, made on first use |
| `ChatScreenServices.send#ChatMessage`, `create#ChatRoom` | As the chat services, from the composer and dialogs |
| `FilePickerServices.get#PickerData`, `list#PickerFolder` | `driveId*`, `path` → `driveList`, `recentList`; `fileList`, `breadcrumbList` |
| `CommsServices.search#Users` | `term`, `limit`, `purpose` (`chat`, or `call` to ask the `call-target` hook) → `userList` of `{id, value, label}`: only the people the user may reach (the `chat-target` hook, no external user) |
| `CommsHomeServices.get#CommsHome` | → `cardList`, `needsReplyList`, `followUpList`, `meetingList`, `roomList` |

`ProviderInterfaces.xml` holds the interfaces an application implements to take part in Comms through shell providers: `inbox#Source`, `recipient#Source`, `record#Lookup`, `record#Link`, `create#From`, `contact#Card`, `home#Source`, `call#Target` and the others. `MailSettingsServices` is the mail settings screens.

## Tools: `tools`

`runtime/components/base/tools/service/moqui/tools/` has only a few services of the Tools and System home screens: `SystemHomeServices.get#SystemAttention` (→ `hasExpensive`, `items`: what needs an administrator, the readiness checks of `org.moqui.admin.ReadinessServices.get#Readiness` that are not ready among them), `SystemHomeServices.get#CounterSeries`, `ToolsHomeServices.get#ScreenCount` and `DatabaseLoadServices.run#LoadWrap`. Their names start `moqui.tools.`. The services behind the Tools screens are the [`org.moqui.dev`](#development-and-operations-orgmoquidev) group. `tools/service/moqui.rest.xml` is the REST mapping of the framework's services.
