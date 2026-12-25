# Data classes

The framework's data by how much protection it needs, what each class gets, and [the goals](#goals) for each. An application puts its own fields in
these classes in its own document. A class is a description, not a setting: nothing in the code reads it, and what
protects a value is what the table says.

| Class | What is in it |
| --- | --- |
| **Secret** | Keys, passwords and tokens: [the secret inventory](Attack-Surface-Data.md#secret-inventory), [the encrypted fields](Attack-Surface-Data.md#encrypted-fields) but for `PartyIdentification.idValue`, password hashes, vault items |
| **Restricted** | Data that does harm to a person when it is read: government and tax identification numbers, the content of mail, chat, calls, recordings and voicemail, live locations, and a conversation with an agent that its user made [private](../ai/Assist.md#private-conversations) |
| **Confidential** | Data of people and of the business: accounts with their names and addresses, visits, files in drives, the other conversations with agents, the findings and reports of a [self audit](../ai/Self-Audit.md) (its report of security problems among them), logs and audit rows |
| **Internal** | How the system is set up: authorization rows, jobs, screens' settings, conf values that are not secrets |
| **Public** | What a page or a file open to anyone shows |

| Protection | Secret | Restricted | Confidential | Internal | Public |
| --- | --- | --- | --- | --- | --- |
| At rest | Encrypted by the server ([Key policy](Key-Policy.md)); a password and a login key only as a hash | Encrypted only where the field says `encrypt="true"`; a chat room can be end to end encrypted. The rest is as safe as the disk | The disk's encryption, which is the host's | The same | - |
| On the network | TLS; plain HTTP, and phones without TLS, are off until turned on | The same | The same | The same | The same |
| Read by | The server's code. A stored secret is not shown again; the generic tools refuse these entities or mask the field | The people it belongs to or is shared with, by the service that owns it | Artifact authorization, entity filters and the services' own checks | Administrators | Anyone |
| In logs | Masked by the name of the parameter or setting; each read of an encrypted field is a row of `SecretAccessLog` | No rule by class: a line is masked by a parameter's name only | The same; user ids and addresses are written | Written | Written |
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

## Goals

What each class should get, for the framework and the applications built on it. MR Moqui is a volunteer-driven open source
project: these are what the contributors aim for and hold a change against, not commitments. The last column is where the
code does less today; an application's own document names its fields.

| Class | Protection | Goal | Where the code does less |
| --- | --- | --- | --- |
| **Secret** | Encryption, integrity | Stored only encrypted with authentication (AES-256-GCM), or as a hash; TLS on the network | - |
| | Access, privacy | Read by the server's code; not shown again, but for a card or account number to its owner and to who has the permission for such numbers | - |
| | Logging, retention | Never in a log; each read recorded; removed when it is replaced or no longer needed | An old version of a keyring key stays until an operator destroys it (`moqui operator retire`) |
| **Restricted** | Encryption | Identification numbers and door codes encrypted by the server; the rest at least by an encrypted disk, which the deployer sets up | Fields an application's document names as not encrypted; the answers of a filed W-2 or 1099 form, which hold the taxpayer's number (`FormResponseAnswer.valueText`); content whose document says it relies on the disk |
| | Access, privacy | The person, those it is shared with, and a named permission; an identification number by its last four characters; to an AI model outside the server only when the user is told | Only some fields are kept from AI models |
| | Integrity, logging | A change is in the audit log; the content is never in a log line | Not every field has an audit log, and a log line is masked by a parameter's name only |
| | Retention | A period for each kind that the deployer can set | Mail and voicemail stay until someone deletes them; [what has a period](#how-long-each-is-kept) |
| **Confidential** | Encryption, integrity | TLS, and the disk's encryption, by the deployer; money and prices with an audit log | Not every such field has an audit log |
| | Access, privacy, logging | Artifact authorization and the organization filter; only ids in log lines | User ids and client addresses are in log lines |
| | Retention | Until someone deletes it, or a period the deployer sets | Files, accounts and an application's records stay until someone deletes them; [what has a period](#how-long-each-is-kept) |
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
| | Mail, voicemail | Nothing. Whoever has the mailbox deletes; a deleted message goes from the trash |
| **Confidential** | Conversations with agents, self audits | `llm-facade/retention`, `llm-facade/self-audit@days` |
| | Telemetry, with addresses and user ids | The `retention-days` settings of `telemetry` |
| | Visits | `purge_Visit_daily` `daysToKeep`, off |
| | Sign-ins, refused uses and files, authorization changes, vault events | `purge_AccessRecords_daily`, off |
| | Incidents, runs of syncs and loads, looks at conversations, deployments | `purge_EventRecords_daily`, off |
| | The audit log | `purge_EntityAuditLog_daily`, off: applications read it as history |
| | Reads of secrets; SQL that was run; job runs | `seal@secret-access-retention-days`; `tools@database-audit-days`; `clean_ServiceJobRun_daily` |
| | Files in drives and on records | Those in the trash only (`purge_ResourceTrash_daily`) |
| | Accounts, and the records of applications | Nothing: whoever keeps them decides, record by record, since orders and books name them |
| **Internal**, **Public** | Settings, pages | Nothing: they are what is in use |

## What the deployer decides

Whether the disk and the database's volume are encrypted; how long personal data is kept, by turning on the jobs [above](#how-long-each-is-kept)
and by deleting what has none; and whether a law puts one of these fields in a stricter class.

`SecurityDocuments` (`runtime/components/base/framework/test/`) fails when an entity of the framework has a field named for a
secret that is neither encrypted nor in [the list](#fields-named-for-a-secret).
