# Data classes

The framework's data by how much protection it needs, what each class gets, and [the goals](#goals) for each. An application puts its own fields in
these classes in its own document. A class is a description, not a setting: nothing in the code reads it, and what
protects a value is what the table says.

| Class | What is in it |
| --- | --- |
| **Secret** | Keys, passwords and tokens: [the secret inventory](Attack-Surface-Data.md#secret-inventory), [the encrypted fields](Attack-Surface-Data.md#encrypted-fields) but for `PartyIdentification.idValue`, password hashes, vault items |
| **Restricted** | Data that does harm to a person when it is read: government and tax identification numbers, the content of mail, chat, calls, recordings and voicemail, live locations, a conversation with an agent that its user made [private](../ai/Assist.md#private-conversations), and the [questions of people from outside](../ai/Outside-Answers.md) |
| **Confidential** | Data of people and of the business: accounts with their names and addresses, visits, who was in a call with whom and when, and that one goes on in a room with how many in it, files in drives, the other conversations with agents, the findings and reports of a [self audit](../ai/Self-Audit.md) (its report of security problems among them), logs and audit rows |
| **Internal** | How the system is set up: authorization rows, jobs, screens' settings, conf values that are not secrets |
| **Public** | What a page or a file open to anyone shows |

| Protection | Secret | Restricted | Confidential | Internal | Public |
| --- | --- | --- | --- | --- | --- |
| At rest | Encrypted by the server ([Key policy](Key-Policy.md)); a password and a login key only as a hash | Encrypted only where the field says `encrypt="true"`; a chat room can be end to end encrypted. The rest is as safe as the disk | The disk's encryption, which is the host's | The same | - |
| On the network | TLS; plain HTTP, and phones without TLS, are off until turned on | The same | The same | The same | The same |
| Read by | The server's code. A stored secret is not shown again; the generic tools refuse these entities or mask the field | The people it belongs to or is shared with, by the service that owns it | Artifact authorization, entity filters and the services' own checks | Administrators | Anyone |
| In logs | Masked by the name of the parameter or setting; each read of an encrypted field is a row of `SecretAccessLog` | Not written; mail addresses and phone, card, account and identity numbers masked with `logging@personal-data` `false` | User ids and, unless `logging@client-address` or `@personal-data` is `false`, addresses are written | Written | Written |
| Kept | Until it is replaced or removed | A chat room's by the room's own retention; conversations with an agent, recordings and captions as [Logs](Logs.md#tables-of-events) says; mail and the rest until someone deletes it | Logs, conversations and self audits as [Logs](Logs.md) says, for most once [a job is turned on](#how-long-each-is-kept); the rest until someone deletes it | Until changed | Until changed |
| In a backup | Yes, still encrypted; the key is in the recovery bundle, not in the backup | Yes | Yes | Yes | Yes |

### Fields named for a secret

A field of the framework's entities whose name says password, secret, token, key of a login or an API, credential or cookie
is encrypted by the server, or its name says that it is a hash, a wrap or an id, or it is one of these:

- A hash: `UserLoginKey.loginKey`, and what names a device by it: `UserLoginKeyUse.loginKey`, `AgentMcpOAuthGrant.loginKey`,
  `LlmApiClient.loginKey`, `WebPushSubscription.loginKey`, `MapPackageDownload.userLoginKey`, `ChatBridge.deviceLoginKey`,
  `ChatAddress.commandLoginKey`, `ClientPairingCode.usedByLoginKey`, `UserLoginKey.madeByLoginKey`, `UserAppPassword.deviceLoginKey`; `UserAccount.currentPassword`,
  `UserAccount.resetPassword`, `UserPasswordHistory.password`, `UserResetPassword.resetPassword`.
- What tells one holder of a lock from another, and opens nothing: `NamedLock.leaseToken`, `AlertRuleLock.leaseToken`,
  `ScreenScheduledLock.leaseToken`, `RecoveryAction.leaseToken`, `ResourceLock.lockToken`.
- A name, an address or a hint: `SecretValue.secretName`, `InstanceKindSecret.secretName`, `AppInstanceSecret.secretName`,
  `RecoveryAdapter.secretProperty`, `MapProvider.apiKeyParameter`, `EdgeHost.stickyCookie`, `EmailOAuthProvider.tokenUrl`,
  `OauthFlow.tokenUrl`; `UserAccount.passwordHint`, which its user writes.
- `HttpSession.sessionToken`: the token against forged requests, which is good only with the session's own signed cookie.

A value that is only encoded (Base64 in a header, a signed cookie's text) is in the class of what it holds: encoding
and signing hide nothing.

### Restricted fields

A field of the framework that holds what a person wrote, said or was, or where they are, is encrypted by the server or is here with
the reason it is not. The spec `SecurityDocuments` finds them by their names. All of them are read only through the service that
owns them, and lie on the disk, which the deployer encrypts ([Key policy](Key-Policy.md)).

| Fields | What they hold | Why the server does not encrypt them |
| --- | --- | --- |
| `FormResponseAnswer.restrictedText` | The answer to a form's field marked restricted (`DbFormField.isRestricted`), such as a taxpayer's number | It does |
| `FormResponseAnswer.valueText` | Every other answer | Counted and searched by value; a field whose answers need it is marked |
| `EmailMessage.subject`, `EmailMessage.body`, `EmailMessage.bodyText`, `EmailMessage.snippet`, `EmailMessage.headersString`, `EmailOutOfOffice.subject`, `EmailOutOfOffice.bodyHtml`, `EmailTextBlock.bodyHtml` | Mail | Searched, and stored the same on the mail server it is synced with |
| `ChatEvent.contentJson`, `ChatEvent.bodyText`, `ChatToDevice.contentJson`, `ChatScheduledMessage.body`, `ChatScheduledMessage.bodyText` | Chat | Searched; a room can be end to end encrypted, and then these hold ciphertext |
| `CallTranscript.text` | What was said on a call or in a voicemail | Searched; removed by its own period |
| `LocationLatest.latitude`, `LocationLatest.longitude`, `LocationXmppLatest.latitude`, `LocationXmppLatest.longitude`, `LocationTrailPoint.latitude`, `LocationTrailPoint.longitude` | Where a person is | Compared by distance; removed when the share ends |
| `AgentInput.messageText`, `AgentConversation.summary`, `AgentConversation.compactionSummary`, `AgentRun.resultJson`, `AgentDelegatedTask.resultSummary`, `AgentToolCall.argumentsJson`, `AgentToolCall.resultSummary`, `AgentApproval.argumentsJson`, `AgentApproval.resultJson`, `AgentSelfAudit.summary` | Conversations with an agent | Searched and read whole for each turn; removed by their own periods |
| `AgentOutsideQuestion.question`, `AgentOutsideQuestion.answer` | What a person from outside asked, and the answer | Read whole by staff; removed after 13 days. A page that asks may have the answer in the web session until that ends |
| `SystemMessage.messageText` | A message to or from another system, whatever it carries | Read by its processors and by who mends a failed one; a secret in one is the sender's to leave out |
| `ServiceJobRun.parameters`, `ServiceJobRun.results`, `OperationReceipt.resultJson` | What a job or an operation was given and answered | Shown to operators; a secret is given by a private file or a stored setting |

These have such a name and hold no person's content: `AgentSkill.body`, `EmailTemplate.subject`, `DevArtifact.summary`, `MonitorIncident.summary`,
`MonitorIncidentEvidence.summary`, `MonitorBaseline.subject`, `MonitorRegression.subject` (the service and task or event a client metric is of), `ReportDefinition.bodyJson`, `ReportDefinitionVersion.bodyJson`, `WikiBlog.summary`, `DbFormFieldOption.text`,
`DbFormFieldEntOpts.text`, `TransferItem.resultText`, `ResourceUpload.resultText` (where an uploaded file was put, and what its page was answered); `GeoPoint.latitude`, `GeoPoint.longitude`, `OverturePlace.latitude`, `OverturePlace.longitude`,
`OvertureAddress.latitude`, `OvertureAddress.longitude` (places of a map; whose place a `GeoPoint` is, the application's record says).

Where people stand in a place, who has a voice line there and what is said over it ([Comms, Voices in a place](../tools/Comms.md#voices-in-a-place)) is
Restricted too and in no field: it is in the server's memory while it lasts, and in no log, span or statistic.

## Goals

What each class should get, for the framework and the applications built on it. MR Moqui is a volunteer-driven open source
project: these are what the contributors aim for and hold a change against, not commitments. The last column is where the
code does less today; an application's own document names its fields.

| Class | Protection | Goal | Where the code does less |
| --- | --- | --- | --- |
| **Secret** | Encryption, integrity | Stored only encrypted with authentication (AES-256-GCM), or as a hash; TLS on the network | - |
| | Access, privacy | Read by the server's code; not shown again, but for a card or account number to its owner and to who has the permission for such numbers | - |
| | Logging, retention | Never in a log; each read recorded; removed when it is replaced or no longer needed | An old version of a keyring key stays until an operator destroys it (`moqui operator retire`) |
| **Restricted** | Encryption | Identification numbers and door codes encrypted by the server; the rest at least by an encrypted disk, which the deployer sets up | Content that relies on the disk, field by field in [the list](#restricted-fields) and in an application's document |
| | Access, privacy | The person, those it is shared with, and a named permission; an identification number by its last four characters; to an AI model outside the server only when the user is told | Only some fields are kept from AI models |
| | Integrity, logging | A change is in the audit log; the content is never in a log line | Not every field has an audit log. No line of the framework quotes content; one may name a mail address or a phone number, which `logging@personal-data` `false` masks |
| | Retention | A period for each kind that the deployer can set | Off as shipped; [what has a period](#how-long-each-is-kept) |
| **Confidential** | Encryption, integrity | TLS, and the disk's encryption, by the deployer; money and prices with an audit log | Not every such field has an audit log |
| | Access, privacy, logging | Artifact authorization and the organization filter; only ids in log lines | User ids are in log lines, and as shipped so are client and mail addresses and phone numbers (`logging@client-address`, `logging@personal-data`) |
| | Retention | Until someone deletes it, or a period the deployer sets | Accounts and an application's records stay until someone deletes them, and drive files as shipped; [what has a period](#how-long-each-is-kept) |
| **Internal** | All | Administrators only; a change of authorization recorded; TLS | - |
| **Public** | All | Anyone may read; only the owner or a moderator changes it | - |

## How long each is kept

What removes the old data of each class by itself. "Off" ships paused or with 0 days, which keep everything, and a
deployer who has a period to keep to turns it on in System › Operations › Jobs. [Logs](Logs.md#tables-of-events) has each table.

| Class | Data | Removed by |
| --- | --- | --- |
| **Secret** | A generated key replaced, a code, a session's keys | Its replacement or its end; an old keyring version by an operator |
| **Restricted** | Chat | A room's own retention, once someone sets it; a message that expires, at its time |
| | Calls | `purge_EventRecords_daily` `callDays`, off |
| | Recordings; captions and transcripts | `calls/recording@retention-days`; `calls/captions@retention-days` |
| | Live locations | When the share ends |
| | Private conversations with an agent | `llm-facade/retention@private-days` |
| | Questions of people from outside | `clean_AgentData_daily`, 13 days after they were asked, which is no setting |
| | Mail, voicemail | `purge_OldContent_daily` `mailDays` and `voicemailDays`, off; until then whoever has the mailbox deletes |
| | Notices that could not be mailed: to whom and why not, never the text | `clean_UnsentNotices_daily` `daysToKeep`, 30 days; one that may have been sent stays until someone settles it in the mail queue |
| **Confidential** | Conversations with agents, self audits | `llm-facade/retention`, `llm-facade/self-audit@days` |
| | Telemetry, with addresses and user ids | The `retention-days` settings of `telemetry` |
| | What users do in pages and apps (`telemetry/client@level`, `off` by default): tasks tried, forms, controls and screens by their names in the app, counts of keys and presses, searches by their scope, with the user and visit; never what was typed or searched | `telemetry@span-retention-days` and `telemetry@log-retention-days` (7), or when the user turns it off |
| | Visits | `purge_Visit_daily` `daysToKeep`, off |
| | Sign-ins, refused uses and files, authorization changes, vault events | `purge_AccessRecords_daily`, off |
| | Incidents, runs of syncs and loads, looks at conversations, deployments | `purge_EventRecords_daily`, off |
| | The audit log | `purge_EntityAuditLog_daily`, off: applications read it as history |
| | Reads of secrets; SQL that was run; job runs | `seal@secret-access-retention-days`; `tools@database-audit-days`; `clean_ServiceJobRun_daily` |
| | Files in people's own and shared drives | `purge_OldContent_daily` `driveFileDays`, off: to the trash, which `purge_ResourceTrash_daily` empties |
| | Files on records, in git and in mirrors | Those in the trash only (`purge_ResourceTrash_daily`) |
| | Accounts, and the records of applications | Nothing: whoever keeps them decides, record by record, since orders and books name them |
| **Internal**, **Public** | Settings, pages | Nothing: they are what is in use |

**What a record names is held.** `purge_OldContent_daily` keeps a message, a voicemail or a file that a record of any
component names, however old: it looks in every entity for a field whose name ends in `emailMessageId`, `voicemailId` or
`location` that holds it, and for a file for a path beside a `driveId` (a map's overlay, a favorite, a folder of records), and
keeps everything it was looking at while one of them cannot be read. The hold ends with that record:
a notification's mail goes once the notification is gone. A shared file is kept too. A link in a
text (a chat message, a wiki page) is not seen, which is why a file goes to the trash first. An application whose record names
content another way gives it such a field.

## What the deployer decides

Whether the disk and the database's volume are encrypted; how long personal data is kept, by turning on the jobs [above](#how-long-each-is-kept)
and by deleting what has none; and whether a law puts one of these fields in a stricter class.

`SecurityDocuments` (`runtime/components/base/framework/test/`) fails when an entity of the framework has a field named for a
secret that is neither encrypted nor in [the list](#fields-named-for-a-secret), or for a person's content that is not in
[the other](#restricted-fields).
