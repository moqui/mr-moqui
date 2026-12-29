# External systems, pools and limits

The server's pools, and the outside systems it calls or depends on that have a limit, a time or a retry of their own: how
many connections at once, what happens at that limit, how long it waits, whether it tries again and how it lets go.
Every request the server makes, with whose address it goes to, its credentials, its guard and its limits, is in
[Outbound](Attack-Surface-Outbound.md#requests-the-server-makes); one that is there and not here uses the default client
or the times that table gives. A setting is named as `element@attribute`; a number beside it is the default, and `MoquiDefaultConf.xml` has the others.

One rule holds for all: a connection, file or worker is released when the value that owns it is dropped, on an error or
a panic too; a database connection goes back to its pool when its transaction ends.

## The server's own pools

| Pool | At once | At the limit | Waits |
| --- | --- | --- | --- |
| Web connections | `web-protection/connections@max`, and `web-protection/connections@max-per-client` where the client's address is known | The next is closed | `web-protection/connections@header-timeout` seconds for the headers, `web-protection/connections@write-timeout` for a write |
| Requests that run | `tools@request-pool-max` | `tools@request-queue` wait; one past it, or that waited `web-protection/overload@queue-timeout` seconds, is answered 503, with `Retry-After` from `web-protection/overload@retry-after` | `web-protection/requests@request-timeout` seconds |
| Uploads being read | `web-protection/requests@max-uploads`, and `web-protection/requests@max-spool` bytes together | 503 | `web-protection/requests@upload-idle-timeout` seconds, and a least speed |
| Background service calls | `tools@worker-pool-max` less the job workers of the next row | `tools@worker-queue` wait | The call's own transaction timeout |
| Scheduled jobs | `service-facade@job-pool-core` run, on workers of their own; of one job all but one of them, and one at least, so a job many people start leaves a worker for the others. At most `service-facade@job-pool-max` runs, or twice the processors when that is more, wait for a worker, and as many, of all jobs together, are held back for others of their own job, which take no place of a run that a worker is free for | A run asked for past that is refused. A due job waits for a later check, by this server or another member, also while its own runs are all that run of one job; `service-facade@scheduled-job-check-time` (60) seconds apart | The same |
| Database connections, transactional | `inline-jdbc` `pool-maxsize`, with a default by kind of database. `pool-reserve` of them are not given to ordinary work | The work waits, then fails with "timed out waiting for a connection", a 503 to a web client | `pool-time-wait`, 30 seconds; an idle one is closed after `pool-time-idle`, 60 seconds, while more than `pool-minsize`, 5, are open |
| Database connections, content | A pool of its own | The same | The same |
| PDF pages | `screen-facade/pdf@page-limit` | The next waits | `screen-facade/pdf@timeout` seconds |
| Agent runs | `llm-facade/limits@max-concurrent-runs` | `llm-facade/limits@run-queue` wait | `llm-facade/limits@max-run-seconds` |

A server whose request and service workers could want more connections than a pool has does not start
(`check_serve_caps`).

## External systems

"Default client" is `moqui_lib::http::RestClient`: 10 seconds to connect, 30 in all, 5 redirects on the same host, an
answer of 16 MiB, and with all of its kind at most `resource-facade@outbound-max-connections` (512) requests at once in a server, one
more waiting up to 10 seconds for a place. "No" under "Tried again" means that the caller gets the error, and a person or a later job tries again.

| System | At once | Connect; whole call | Tried again | When it is down |
| --- | --- | --- | --- | --- |
| Postgres (external) | The pools above | 10 s, with TLS and startup; a statement as long as its transaction, or the `read-timeout` that is set; a cancel 5 s | A dead idle connection is replaced at checkout; a statement is not repeated | Requests fail with 503; the server goes on, and connects when it is back |
| MySQL | The pools above | 10 s; a read 600 s, a write 60 s; a cancel 5 s | As Postgres | As Postgres |
| An external database a developer connects, off production only | 4 | 30 s for a connection | No | That tool's call fails |
| OpenSearch, with `search-facade@backend` (`postgres`) set to it | No limit of its own | Default client; a report's search under its budget | No | Searches and indexing fail |
| Malware scanner (clamd), with `resource-facade/malware-scan@address` set | `max-scans` (8), one connection a file; the others wait. clamd takes `MaxThreads` (10) at once | 5 s, the lookup of its name too; `timeout-seconds` (60) for all files of a request with their wait, and for each file of a mail or a push | No; the sender sends the file again, and a mail server its message | Every file is refused with 503, and mail waits on its server |
| SMTP server of an `EmailServer` | No limit of its own | 60 s to connect, 120 s a session | Only when it refused an OAuth token: once, with a new token, in the same 120 s | The message keeps its error, and a person or the caller sends it again |
| Mail to MX hosts | 8 sessions | 60 s a command, 10 minutes a domain | After `mail-delivery@retry-seconds` (300), doubling to 4 hours, for `mail-delivery@days` (5) | The sender gets a report |
| IMAP and POP | 4 accounts syncing | 30 s; a read 60 s, a whole answer `email-client@answer-timeout` seconds | At the account's next sync; IDLE after 30 s, doubling to 15 minutes | The mailbox shows the error; stored mail stays |
| Mail OAuth provider | One a mailbox | 20 s | At the next sync | As IMAP |
| Sign-in provider (OIDC) | One a sign-in | 30 s | No | That sign-in fails; the other ways in work |
| PASS authority over gRPC | One channel | 10 s; 30 s | No | The frontend's call fails |
| Edge link | One link | 10 s; a ping each 15 s | From 1 s to 30 s; up to 10 minutes after a refusal | Queued kinds wait, `edge@queue-retention-days` (14); live ones fail |
| Cluster members | One sender, its peers at once | 10 s | 3 tries, 100 and 500 ms apart; then the peer is left out for 5 s | At most 10,000 messages wait; a peer that missed one clears its entity caches |
| Model provider | `llm-facade/endpoint` `max-concurrent`; empty is no limit | `connect-timeout-seconds`, 10; no byte for `idle-timeout`, 120 s | 3 attempts, from 1 s with jitter, or its `Retry-After` up to 60 s | The run fails with the reason |
| Model provider, for [outside answers](../ai/Outside-Answers.md) | `llm-facade/outside-answers@max-concurrent` (2) | 45 s in all | No | The person is told that there is no answer now |
| A2A push | Each receiver holds up only its own | `llm-facade/a2a/push@timeout-seconds` (15) | After 1, 5 and 30 minutes, then 2 hours, `llm-facade/a2a/push@max-attempts` (6) in all | Given up |
| AI task webhook | One a task | 15 s | No | Logged |
| Web Push and FCM | One user's take at most 6 s of a round | 3 s; FCM 10 s | From 10 s, doubling to an hour, 12 attempts | The push is given up; the message is in the chat |
| SMS and RCS providers | No limit of its own | 10 s; 30 s | By the bridge's queue: after 5 and 30 s, 2, 10 and 30 minutes, then an hour, 8 attempts | The message shows as not sent |
| GroupMe | `chat@groupme-node-max` bridges a server; the sends of a bridge are limited in rate | 10 s; 30 s, a file 20 s, an upload 60 s, a long poll 75 s | A send by the bridge's queue; one whose answer was lost, and that is not found there, 3 times at most. The push channel from 2 s, doubling to 5 minutes | The bridge shows the error; a send whose outcome is not known says so |
| BlueBubbles (iMessage) | A limited number of bridges a server; the sends of a bridge are limited in rate | 10 s; 90 s for the text and for each file, a file read 60 s | A send by the bridge's queue; reading what was missed after 60 s | As GroupMe |
| JMP (XMPP) | One session a bridge | 10 s; an answer 20 s, a file sent 120 s, a file read 30 s | A session again after 2, 5, 15 and 30 s, then each 60 s; what was missed is read then, at most 1000 messages | As GroupMe |
| A mesh radio, by TCP or a serial port | One session a radio | 5 s to connect | The link from 1 s, doubling to 60 s; a direct message 14 attempts, from a minute to a day apart | The bridge shows the error |
| SIP trunk | `VoicePolicy.maxConcurrentCalls`, 20 unless set | 5 s; TLS 10 s; registration 32 s | From 5 s, doubling to 5 minutes | Calls fail or take the number's fallback |
| Git webhooks | One pass at a time, of `git-server@queue-pass-seconds` | 10 s | After 1, 2, 4 minutes and on; 8 failures | In error, and no longer tried |
| Git mirrors | One push a mirror | 60 s to the first answer, 30 minutes to transfer | After 1 minute, doubling to 6 hours | The mirror keeps the error |
| System messages to a remote | As its job runs, which is paused until someone turns it on | Default client | `retryMinutes` 60, `retryLimit` 24 | In error, and no longer tried |
| ACME authority | One order | 60 s to start an order, 180 s to finish it | 6 hours after a failure, by the daily renewal job or a member's check | The certificate in use stays, and System home names it near its end |
| Federated XMPP servers | `xmpp-server@s2s-max-domains` domains, a stream idle `xmpp-server@s2s-idle-seconds` seconds is closed | 10 s for a handshake, 60 s to authenticate | No | The sender is answered `remote-server-not-found` or `remote-server-timeout` |
| Cloud KMS and Vault Transit, for the seal | One, at an unseal | 10 s; 30 s | No | The server stays sealed; the recovery shares open it |
| Remote agents and MCP servers | One a call | 5 s; the call's own time | No | The agent's tool answers the error |
| Report alert webhook; backup alert webhook | One | 10 s; 5 s | No | Logged, without the URL |
| Recovery webhook | One | 10 s | 5 attempts | The recovery's record has the failure |
| S3 for backups | One backup | 60 s a request, and a second more for each 100 KB of a part; an hour to complete or copy an object | A lost connection or an answer of 500 or more: 4 tries, 4, 16 and 64 s apart | That backup's copy is missing, and reported |
| S3 object stores (`resource-facade/object-store`) | One a call | As for backups | As for backups, but 2 tries, 250 ms apart | The caller gets the error; nothing is tried again later |
| SFTP servers (system messages, backup copies, scripts, git mirrors over SSH) | One a call | 120 s for a connection, a sign-in or a call; a command 30 minutes. A file read whole is at most `resource-facade@sftp-max-read` bytes | No; its job runs again | The message, copy or mirror keeps the error |
| A CI runner's server, seen from the runner | One a runner | 10 s; 120 s a call, an hour a transfer | A job's calls after a lost connection or an answer of 500 or more: 4 tries, 2, 4 and 6 s apart; registering and asking for a job once | The job fails |
| OpenTelemetry collector | One, and 64 batches waiting | 2 s; 5 s | 2 retries on 429 and 503, each wait at most 15 s | Batches past the 64 are dropped |
| Docker or Podman host | One a job or action | 60 s; a pull 5 minutes | No | The job or action fails |
| Printers over IPP | One a print | 60 s | No | The print job keeps the error |
| Map providers and geocoders, asked by the server (a provider's test, the proxy, a search) | As many as are asked for | 10 s | No; a redirect is not followed | The map or the search says that the provider did not answer |
| Media helper | Its workers | `media@job-timeout-seconds` | At the next job | The feature answers that it is not available |

## What this does not do

- No circuit breaker is shared by all calls: only cluster peers and links are left out for a while after failures. A
  slow system holds one worker for each call to it, up to the times above, and a script's `ec.service.rest()` may set a
  longer time with `timeout()`.
- SMTP servers, OpenSearch and the SMS providers have no limit on connections but the workers that call them.

## What the deployer decides

The size of the pools for the machine, and of the database's own `max_connections`, which has to hold the pools of every
member together; `max-concurrent` for a model provider's plan; which jobs run.
