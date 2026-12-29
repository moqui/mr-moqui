# Logs and event records

Every log the server writes and every table that records who did what: what is in it, its format, where it is kept, who
can read it and for how long. What each application adds is in its own documents. How a line is written, and what is
kept out of it, is [Logs and spans](Attack-Surface-Data.md#logs-and-spans); how to use them after a breach is
[Incident response](Incident-Response.md). What each credential is, and who ends it, is in
[Credentials](Credentials.md). All times are UTC.

## Where log lines go

A line goes to these places and no other (`crates/moqui-host/src/logging.rs`):

| Log | Format | Kept in | Read by | How long |
| --- | --- | --- | --- | --- |
| Server log, `moqui.log` (all) and `moqui-error.log` (WARN and ERROR) | One line an event: time, level, `[thread]`, target, `[user ID]`, message, fields; control characters escaped | `logging@dir` (`runtime://log`), files `0600`, directory `0700`; empty writes none | The server's user and host root | `logging@max-files` (30) rolled files of each kind, one a day or at `logging@max-size-mb` (100). A size and a count, not a number of days |
| Console | The same, for people | stderr, so the service manager's journal or the container's log | Who reads those on the host | The host decides |
| Log records and errors, `otel_logs` and `otel_errors` | OpenTelemetry fields, with the trace, user and visit | The search database, or OpenSearch | System › Monitor: who has `SYSTEM_APP`, seeded to `ADMIN` | `telemetry@log-retention-days` (7), `telemetry@error-retention-days` (90) |
| Spans and metrics, `otel_spans` and `otel_metrics` | The same: routes, artifacts, SQL with its literals replaced, durations | The same | The same | `telemetry@span-retention-days` (7); metrics by `minute-` (7), `hour-` (90) and `day-retention-days` (730) |
| Client events and attempts, in `otel_logs` and `otel_spans` ([Monitoring](../tools/Monitoring.md#client-events)) | Names of tasks, forms, fields, controls and screens, outcomes and counts, with the user and visit a browser is signed in with | The same | The same; the `experience-*` datasets too | The same as their index; with `telemetry/client@level` `off`, the default, none is taken; a user who turns it off has theirs deleted |
| Session replays, `browser_replays` | rrweb events | The same | `MONITOR_REPLAY` as well; each one opened is logged | `telemetry@replay-retention-days` (7) |
| A collector outside the server | OTLP over HTTP, the telemetry above but client events and session replays | `telemetry@otlp-endpoint`; empty, the default, sends nothing | Who runs it | Who runs it |
| Live views | The lines as they are written | Nowhere: the log pane of the terminal client (`moqui tui`, and over SSH its WARN and ERROR lines for an administrator) | Who may open those | - |
| Embedded database, `start.log` | PostgreSQL's own | The data directory, `runtime/db/embedded` | The server's user and host root | Not rolled |
| OpenSearch, when the server starts it: `moqui-start.log` and OpenSearch's own | OpenSearch's own | `logs` in its directory | The same | OpenSearch's own rules |

A line's target is the Rust module that wrote it, but for the ones named here and in the next section.
`moqui_host::request_log`, off until `logging@request-log` (false) is on, has a line for each HTTP request: method,
redacted path, status, time, user, client address, route. `script` is what a script writes to its console,
`moqui_core::script::runtime::services` a service call that failed in a script, `moqui::panic` a fault of the server's
code, `moqui.pool` (DEBUG) and `moqui::tx_cache::census` the state of the pools and of the transaction cache, and
`moqui_desktop::sidecar` the desktop app's server. `logging@level` (`info`) sets the least level of the console and `moqui.log`.

## Security lines

The security events that have a line of their own in the server log, and so in `otel_logs`:

| Target | A line for | Has | Limit |
| --- | --- | --- | --- |
| `moqui::security::event`, WARN | Each of: a membership of a privileged group, or of one with a sealed permission, added or changed, a component deployed, every credential ended (`revoke#AllAccess`, `moqui operator end-links`), the server sealed or unsealed, an earlier `seal.json` put back found at a start, a key rotated, the keyring reset, a lost second factor's recovery asked for, approved, used, cancelled or expired. Keep who may reach the operator socket few, and watch the host's own log of who does | The event's kind, and a detail with no secret | None |
| `moqui::security::signin`, INFO, and WARN for a refusal | Each sign-in attempt by any path | Result, method, second factor, name, account, address; never the credential | A client's refusals: a limited number a minute, then a count. A key's repeated successes: a line now and then |
| `moqui::security::refused`, WARN | A request refused for its anti-forgery token, site or origin, or by the web protection, and a file in which the malware scan found something | Kind (`csrf`, `cross_site`, `origin`, `web_protection`, `malware`), client, what was asked for; for a file its name, the way it came and what was found | A limited number a minute for each client and kind, then a count |
| `moqui.monitor.audit`, WARN, and INFO for incidents, recovery and accounts | What an administrator changes while the server runs: a runtime setting set, extended, reverted or expired, a listener, a reload of the conf or an edit of its file, a component deployed or removed; an incident opened, viewed or changed; a recovery and its decision; a login key made for another account; an agent's account changed | Who, what, and the value before and after where there is one | None |
| `moqui.report.audit`, INFO | A report run or exported, and a report's definition, schedule or alert rule changed, paused, given to another owner or delivered | Who, which, format and rows | None |

Each password tried on a shared link (`open#PublicShare`) is a line of the log too, with the share's id: `Shared link
<resourceShareId>: password wrong`, `right`, or `not checked, too many tries`; a link takes 10 tries in ten minutes.

The counters `moqui.security.events`, `.signin_failures`, `.decrypts` (reads of encrypted fields) and `.refusals` have
no such limit, and the shipped `security-*` alert rules watch the first three; a rule tells no one until a copy of it names a contact
([Security alerts](Incident-Response.md)).

## Tables of events

All are rows of the server's database. "Generic tools" are the Tools entity screens, entity REST and data loads.

| Table | A row for | Written | Read by | Kept |
| --- | --- | --- | --- | --- |
| `moqui.security.UserLoginHistory` | A sign-in or failed one of an account: account, time, visit, result (also that a second factor was asked for, or that the attempt locked the account), the failures before a sign-in, and of a failed one the client's address and browser and whether it came in a session signed in to the account; not the password tried. Where a successful one came from is its visit's: not known where no visits are kept | With `user-facade/login@history-store` (true); at most one failure and one lock a minute for an account, and one success and one wait for a code a minute for each visit | The account's page in System › Security, the readiness report | No end until `purge_AccessRecords_daily` is turned on, then `signInDays`, at least the days the new-device notice looks back; an account's last one always |
| `moqui.security.AccountNotice` | What an account's owner is told about its sign-in ([Account-Notices](Account-Notices.md)): the kind, when, from which visit (or address and browser, when the visit was taken back) or by whom, the address before a changed one, when it was told. `AccountNoticeMail`: to which address its mail went, what the address is to the account, when and in how many tries. Never a password, code or key | Right after the commit of the change, or after the history row of an attempt | Its services only; the person gets the notice. Not by generic tools | 180 days after it was told, `account_expiry_reminders` |
| `moqui.security.ArtifactAuthzFailure` | A use of a screen, service, entity or operation refused by authorization: artifact, action, user, address | Always; not for a check that only lists what a user may do | Generic tools | The same job, `refusalDays` |
| `moqui.security.MalwareFinding` | A file refused by the [malware scan](Attack-Surface-Files.md#the-malware-scan), when a scanner is set: what was found, the file's name, the way it came, the user or a sender that is none, address; not its content | In a transaction of its own, so also when the request is rolled back; 20 rows a day for each giver and 200 for all who are no users, then a count on the last (`findingCount`). Not for a file over the size or while the scanner does not answer: those are lines of the log | `ADMIN_ACCESS_VIEW`, by `AuditServices.find#MalwareFindings`: the names are of people's own files. Not by generic tools | The same job, `refusalDays` |
| `moqui.security.ArtifactTarpitLock` | An artifact closed to a user by the tarpit until a time | When a tarpit rule trips | The account's page | The same job, `refusalDays` after it ended |
| `moqui.entity.EntityAuditLog` | A change of a field with `enable-audit-log`: old and new value, who, when, visit, artifact stack. An encrypted field's values are encrypted | With the change, in its transaction | `ADMIN_AUDIT_VIEW`; applications show parts as history. Generic tools cannot write it | `purge_EntityAuditLog_daily`: nothing until its `daysToKeep` and `entityNames` are set |
| `moqui.security.AuthzHistory` | A change of an authorization row, and an ended membership or permission: before, after, who | By entity rules | `ADMIN_ACCESS_VIEW`, in the access review, which may be wrong for a date before the days kept. Not by generic tools | The same job, `authorizationDays` |
| `moqui.security.SecretAccessLog` | A read of an encrypted field, a use of a secret; reads on hot paths as a count a minute. Never a value. Create-only: no row is changed, and only its purge deletes | Always | `ADMIN_ACCESS_VIEW`. Not by generic tools | `seal@secret-access-retention-days` (365), `purge_SecretAccessLog_daily` |
| `moqui.database.DatabaseAudit` | What ran outside the entity facade: each SQL statement of the SQL console, database jobs, grid saves, loads, ETL; who and how many rows | In a transaction of its own, for a failure too | Who ran a statement, their own history in the SQL console; the rest by SQL. Not by generic tools | `tools@database-audit-days` (90), `DatabaseAuditPurge` |
| `moqui.security.vault.VaultEvent` | A change of a vault, its members or items, a lease, a machine's use of an item | In the change's transaction: with no event there is no change | The vault's members; a person their own | The same job, `vaultDays` |
| `moqui.agent.AgentAuditLog` | A holder of `AgentAudit` opened another person's conversation or run, or a question of a person from outside, and why; and each conversation a [self audit](../ai/Self-Audit.md) read whole, with who started it | Before it is shown | System › LLM | `purge_EventRecords_daily`, `agentAuditDays` |
| `moqui.agent.AgentRun` and its events, `moqui.llm.LlmCall` | What an agent did for whom; a model call's cost, and its text only with `llm-facade/content-log@enabled` (false), secrets removed, and never for a private conversation | As it runs | The person; `AgentAdmin` the lists; `AgentAudit` the content | With its conversation: `llm-facade/retention@conversation-days` (365) after the last message, `llm-facade/retention@private-days` (7) for a private one, or after it was made private when that is later. A run with none, `llm-facade/retention@run-days` (90). A call's text, `llm-facade/content-log@retention-days` (14) |
| `moqui.agent.AgentOutsideQuestion` | A [question of a person from outside](../ai/Outside-Answers.md): account, time, question, answer, the articles found, the model. The model call's `LlmCall` row has no user, words or error text, and a log line only the question's id and state | Before a model is asked, and again at its end | `AgentAudit`, one at a time by `get#Question` and each reading in `AgentAuditLog`; generic tools without a log | 13 days, by `clean_AgentData_daily`; no setting |
| `moqui.agent.AgentSelfAudit`, its facets and findings | A self audit: who started it, the period, the model and cost, what it found, its reports | As it works | `ADMIN`, or a group given `SELF_AUDIT` | `llm-facade/self-audit@days` (365) after it started; a facet goes with its conversation |
| `moqui.terminal.TerminalSession` | A command line or program session of the terminal opened: who, kind, program and arguments, directory, address, when, how it ended; a command run at the `moqui>` prompt, over SSH, in a chat or over a mesh, by its name and target, a `js` line as its SHA-256; an administrator ending another's session. What is typed inside a session is not in it | As it starts and ends; the prompt's commands with a log line too | Generic tools. System › Terminal Sessions shows the sessions of now, not these rows | 90 days, `clean_TerminalSessions_daily` `daysToKeep` |
| Terminal recordings, a file each with a `TerminalRecording` row | What a session showed, when its owner records it | With `terminal@recording` (`offer`); `runtime/terminal/recordings`, `0600` | Its owner plays it; an administrator lists and deletes it | `terminal@recording-days` (30), and `terminal@recording-max-mb` (256) |
| `moqui.service.job.ServiceJobRun` | A run of a service job: parameters as given, results, errors | Always; a success of a job with `errorHistoryOnly` is removed | `ADMIN_OPERATION_VIEW`, without the parameters | 30 days, `clean_ServiceJobRun_daily` `daysToKeep` |
| `moqui.server.Visit` | A web session: first request, referrer, browser, address, place where one is known | With `server-stats@visit-enabled` (true). `false` keeps none: a session then has a key in its place, and the lists of sessions name no device or address | System | `purge_Visit_daily`: nothing until its `daysToKeep` is set, and never one an order, payment or sign-in names |
| `moqui.resource.GitUpdate` | A push, fetch or import of a repository: who, address, refs before | Always | The repository's page | 90 days, `clean_GitUpdates_daily`; the log of a pipeline job `git-ci@log-retention-days` (90) |
| `moqui.entity.sync.EntitySyncHistory`, `moqui.etl.EtlRun` | A run of an entity sync, or of a data load between databases, with its errors | Always | System, and the database tools | The same job, `syncDays` |
| `moqui.monitor.MonitorIncident`, `RecoveryDecision`, `RecoveryAction` | An incident with its causes, and what automatic recovery decided and did | As it happens | `MONITOR_INCIDENT` | The same job, `incidentDays` after it was resolved; an open one always |
| `moqui.call.CallSession`, `CallUserLog`, `CallNoticeConsentHistory` | A call: who, when, how it ended; who was told of a recording or captions, and agreed | Always | Each person their own, under Calls › History; the rest by generic tools | The same job, `callDays` after it ended; a call whose recording, transcript or voicemail is still there stays. A recording is kept `calls/recording@retention-days` (90), captions and transcripts `calls/captions@retention-days` (30) |
| `moqui.chat.ChatBridgeWebhookRefused` | A network's webhook whose signature was wrong, with its body | At most 1000 a bridge | `ChatBridgeAdmin` | 30 days |
| `moqui.server.DeployedComponentHistory` | A component deployed or removed: commit, who, report | Always | Generic tools; no screen lists it | `purge_EventRecords_daily`, `deployDays` |
| `moqui.call.VoiceAuthFailure`, `VoicemailPinFailure` | Refused SIP sign-ins of an address, wrong voicemail PINs: counts, not a line each | On each failure | System › Voice › Fraud, the blocked addresses | An address's until an administrator clears it; a mailbox's a day after its last failure |

`purge_AccessRecords_daily` (`org.moqui.admin.AuditServices.purge#AccessRecords`) ships paused, with 365 days for sign-ins,
refused uses and refused files and 1095 for the other two; 0 days keeps every row of a table. Who holds `ADMIN_OPERATION_MANAGE` turns it
on and sets the days in System › Operations › Jobs. The audit log records both, with who did it and the value before, and
`find#Changes` lists them; a person who runs the service by hand gives the job's own days and no others. That record is a
row of `EntityAuditLog`, which `purge_EntityAuditLog_daily` deletes when someone names
`moqui.service.job.ServiceJobParameter` in its `entityNames`, itself a change of a job's parameter.

`purge_EventRecords_daily` (`purge#EventRecords`) is the same for the calls, incidents, runs, looks at others' conversations and
deployments: it ships paused, with 365 days for calls and runs and 1095 for the others, and is turned on and set in the same place.
`purge_OldContent_daily` (`purge#OldContent`) is not for logs but for voicemail, mail and drive files
([Data-Classes](Data-Classes.md#how-long-each-is-kept)); it ships paused with 0 days of each.
Until one of the first two is, its tables keep every row ([Logs that grow](../Run-Deploy.md#logs-that-grow)).

## Used for

`UserLoginHistory` and the sign-in lines answer who signed in; `ArtifactAuthzFailure` and the refused lines, who tried
what; `EntityAuditLog`, `AuthzHistory` and `VaultEvent`, who changed what; `SecretAccessLog`, who read a secret;
`DatabaseAudit`, what was done past the entity layer. Rows and files can be changed by who holds the server's user or
its database, so evidence that has to survive a taken-over server goes to a collector outside it as it is written:
`telemetry@otlp-endpoint`.

## What the deployer decides

How long each of these is kept, for the law and the contracts that apply; who gets `SYSTEM_APP`, `ADMIN_AUDIT_VIEW` and
`ADMIN_ACCESS_VIEW`; whether to send the telemetry to a separate store. The defaults above are only what the software
does until someone chooses.
