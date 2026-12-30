# Security review, round 2: Low findings of its own reading

> **Status 2026-12-30: 304 findings, 301 fixed and 3 accepted. None is open.** Moved here from [Security-Review2](Security-Review2.md) that day.

The Low findings of the scripted runs and of the reading of December 2026, in the columns of the review's table of [findings by area](Security-Review2.md#findings-by-area),
where the High, Medium and Info ones are. Its [scale and ids](Security-Review2.md#severity-status-and-ids) and what it says of the readers' numbers in parentheses,
of `reported` and `confirmed`, and of the tests of a fix hold here too. The Low findings of the outside scan are in
[Security-Review2-Low2](Security-Review2-Low2.md), its entries rated high or medium, and [Security-Review2-Low3](Security-Review2-Low3.md), its entries rated low.

| Area | Findings | Accepted |
| --- | ---: | ---: |
| WEB | 17 |  |
| ADM | 7 |  |
| TLS | 15 |  |
| AI | 32 |  |
| GIT | 9 | 1 |
| MAIL | 6 |  |
| FIL | 14 |  |
| COM | 36 |  |
| CLU | 15 |  |
| DAT | 27 | 1 |
| PSA | 2 |  |
| PSF | 6 |  |
| PSS | 3 |  |
| PFS | 10 |  |
| BOS | 27 | 1 |
| BAP | 26 |  |
| MAR | 2 |  |
| CLI | 25 |  |
| SCR | 5 |  |
| OUT | 5 |  |
| SUP | 3 |  |
| DEV | 12 |  |
| **All** | **304** | **3** |

## Web authentication and controls

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-WEB-202 | `moqui-core/src/web/address.rs` | With `client-ip-header` set and no `trusted-proxies`, any caller names itself loopback, which no limit counts | fixed: a peer elsewhere cannot name a loopback address |
| SEC-WEB-207 | `moqui-host/src/http/serve.rs` `h2_answer` | A gRPC call on the HTTPS listener passes no web protection check | confirmed, fixed 2026-12-23: a call passes the checks of any request first (F1-3, S1-4) |
| SEC-WEB-208 | webroot `ProxyServlet.js` | The search and dashboard proxies pass on this server's own key and session token names | reported, fixed 2026-12-23: the server's own names are taken out of the headers, the query and the Referer (F1-5) |
| SEC-WEB-209 | `moqui-core/src/screen/static_files.rs` | On Windows a trailing dot or space may pass the blocked file types | not confirmed (needs Windows); fixed 2026-12-23: a name that ends in a dot or a space is refused on every platform (F1-6) |
| SEC-WEB-211 | `moqui-core/src/user/login.rs` `old_password_ok` | A password change does not check the account's `ipAllowed` | reported, fixed 2026-12-23: asked as at a sign-in (F2-2) |
| SEC-WEB-212 | `moqui-core/src/screen/mod.rs` `authenticate` | Sign-in names are taken from a link's query, so a link can sign a visitor in to the sender's account | reported, fixed 2026-12-23: from the request's body only (F2-3) |
| SEC-WEB-213 | framework `UserServices.xml` `update#Password` | A mailed reset password and a second-factor code sign in without the password being changed | reported, fixed 2026-12-23: one marker of what the session proved; a reset password leads to a password change only (F2-4, S2-3) |
| SEC-WEB-214 | framework `UserServices.xml` `reset#Password` | Anyone can replace an account's mailed reset password every five minutes | reported, fixed 2026-12-23: each mailed password stays good for its own time, three at most (F2-5) |
| SEC-WEB-215 | `moqui-core/src/user/session.rs` `end_sessions_using` | A session waiting for its second factor outlives a password change | reported, fixed 2026-12-23: the marker ends with the password it was made on, and after ten minutes (F2-6, S2-4) |
| SEC-WEB-217 | `moqui-host/src/shed.rs` `select_targets` | Load shedding turns away known clients before a new one that caused the load | reported, fixed 2026-12-23: all of a new client's traffic counts as growth (F10-2) |
| SEC-WEB-220 | `moqui-core/src/service/user_keys.rs`, `user/session.rs` | A cookie session begun with an unscoped login key goes on after the key is revoked or ends | reported, fixed 2026-12-23: it ends with the key, at the session's next request; a socket already open goes on until then (S2-5) |
| SEC-WEB-223 | `moqui-core/src/screen/render.rs` `save_parameters` | A request another site started can change the signed-in user's saved screen parameters | confirmed, fixed 2026-12-23: such a request saves nothing (R2-2) |
| SEC-WEB-224 | webroot `webroot.xml` `status` | Behind a proxy on the same machine, `/status` answers everyone until `client-ip-header` is set, as `/health` did (SEC-TLS-203) | fixed 2026-12-23: `/status` answers by the rule of `/health` and `/metrics`, one function for the three (`moqui-core/src/web/status.rs`), and others get 404 |
| SEC-WEB-227 | `moqui-core/src/user/login.rs` | While a right password still waited for its second factor, the session it was sent in could count as the person's | confirmed, fixed 2026-12-23: nobody new is signed in until the second factor is given, and another user of the session is signed out (N1-3) |
| SEC-WEB-228 | `moqui-core/src/user/session.rs` | On several servers, the end of a user's sessions could miss one that another server had not written yet, and an ended one could be written back | confirmed, fixed 2026-12-23: the other servers are told whose sessions end, and an ended session is not written again (N1-4, N1-5) |
| SEC-WEB-229 | `moqui-core/src/web/status.rs` | Where `status-ips` names a proxy, the status pages answered whoever came through it | confirmed, fixed 2026-12-23: a request with a forwarding header is never taken as the proxy's own (N1-6) |
| SEC-WEB-230 | `moqui-core/src/user/password.rs`, `login.rs` | After the password hash's cost was raised, the time of a refusal told whether an account with an older hash exists | confirmed, fixed 2026-12-24: the difference is spent too (R-3l-F3) |

## Administration, identity and sign-in

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-ADM-206 | framework `admin/Identity.js` `revoke#AccountAccess` | Ending an account's access left some of its machine credentials | confirmed, fixed 2026-12-23: it ends every kind the account has, goes on past one that fails, and says what ended (P3c-3) |
| SEC-ADM-207 | `moqui-core/src/user/login.rs`, `service/user_keys.rs` | Ending a device by a key that a renewal had just replaced left its newer key signed in | confirmed, fixed 2026-12-24: a renewal locks the device's keys and is one transaction, and ending any key of a device ends all of them (P3a-3) |
| SEC-ADM-208 | `moqui-core/src/service/user_keys.rs` | A key that a device made for one service outlived the device, and nobody was told | confirmed, fixed 2026-12-24: the key says which device made it, and signing the device out names the keys that still work and offers to end them (P3a-4) |
| SEC-ADM-209 | `moqui-core/src/service/mesh_admin.rs` | A command over a mesh radio could change some rows that no generic tool may write | confirmed, fixed 2026-12-24: it is refused as there, but for an update that only ends an invitation, a link, a share or a grant (R-2j-5) |
| SEC-ADM-210 | framework `Security.eecas.xml`, git repositories and remotes | A connection given another address kept the secret that was meant for the one before | confirmed, fixed 2026-12-25: the stored secret goes unless it is given again (P3c-2) |
| SEC-ADM-211 | framework `admin/ConfigurationProviders.js` | A sign-in provider could be enabled that signs in accounts with more access than its administrator may give | confirmed, fixed 2026-12-25: protected grants count too, as where such a group is given (G4a-3) |
| SEC-ADM-212 | framework `admin/Access.js`, `admin/Identity.js` | An access administrator could loosen the sign-in rules of their own groups and account | confirmed, fixed 2026-12-25: another access administrator does it, or a member of `ADMIN`, whose change is marked on the audit log (G4a-4) |

## Tools, System, Monitor and Dashboards

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-TLS-202 | `moqui-host/src/http/serve.rs` `h2_answer` | A gRPC telemetry call on the HTTPS listener has no time limit while it holds a shared permit | reported, fixed 2026-12-23: a call waits as long as on the gRPC listener's own port (F10-5) |
| SEC-TLS-203 | `moqui-host/src/http.rs` `status_allowed` | Behind a proxy on the same machine, `/health` and `/metrics` answer everyone until `client-ip-header` is set | reported, fixed 2026-12-23: a request a local proxy passed on without a believed header is answered 404, on `/status` too (SEC-WEB-224) (F10-6) |
| SEC-TLS-218 | `moqui-calc/src/room.rs`; our fork of IronCalc | A calculation that failed inside the engine left its open workbook unusable | confirmed, fixed 2026-12-23: the room is opened anew from what was saved, and the engine ends the calculation cleanly (N24-6) |
| SEC-TLS-219 | `moqui-host/src/notws/calc.rs` | A viewer's place in a workbook is sent to all other viewers with no rate | confirmed, fixed 2026-12-23: the latest place goes out at intervals (N11b-5) |
| SEC-TLS-220 | framework `entity/Security.eecas.xml`; `impl/BackupDestination.js` | The rule on changing where backups go did not watch the host key or the private network rule | confirmed, fixed 2026-12-23: both are watched as the address is (N3b-3) |
| SEC-TLS-221 | `moqui-report/src/recovery/execute.rs` | Recovery calls that may go to internal addresses are not held to the deployer's list of hosts | confirmed, fixed 2026-12-23: they are (N6-2) |
| SEC-TLS-222 | `moqui-host/src/http.rs` | Which requests are traced may follow a value that an anonymous caller sends | confirmed, fixed 2026-12-23: it goes by a key that no caller knows (N6-3) |
| SEC-TLS-223 | `moqui-collab/src/board.rs` | On a board, a changed value under a key that the board has already was not checked as a new one is | confirmed, fixed 2026-12-24: each element that an update adds or changes is checked (found in the review of a fix) |
| SEC-TLS-224 | `tools/screen/Tools/Database/SpeedTest.xml` | The database speed test ran when its page was opened, with any number of calls | confirmed, fixed 2026-12-23: it runs on its button alone, for a bounded number of calls (Zc-4) |
| SEC-TLS-225 | `moqui-tools/src/sql.rs` | Explain Analyze did not ask all that a run of the same statement asks | confirmed, fixed 2026-12-24: a read has the refusals of a read-only run, a change is refused over a mesh, and a refusal is on the audit log (G7a-3) |
| SEC-TLS-226 | `moqui-collab/src/board.rs`, `src/lib.rs` | A whiteboard with very many image entries made each further change slow for everybody | confirmed, fixed 2026-12-25: a change is checked for what it adds, off the socket's thread, and the entries are bounded (G3-4) |
| SEC-TLS-227 | `moqui-maps/src/parquet/meta.rs` | A small Parquet file could take much memory by its lists of parts | confirmed, fixed 2026-12-25: row groups, column chunks and pages have limits (G5a-2) |
| SEC-TLS-228 | `moqui-lib/src/geo/overlay/gml.rs` | A deeply nested GML file took very long to read | confirmed, fixed 2026-12-25: in time by its size (G5c-3) |
| SEC-TLS-229 | `moqui-lib/src/geo/proj.rs` | A projection's name could end the reading of a map file with a panic | confirmed, fixed 2026-12-25: such a name is none of a UTM zone (G5c-6) |
| SEC-TLS-230 | `moqui-tools/src/maps_extract.rs` | A map archive that lists one place with two lengths could end an extract, or mix its tiles | confirmed, fixed 2026-12-25: it is refused (G5c-7) |

## LLM, A2A, MCP and Assist

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-AI-202 | `moqui-llm/src/mcp/oauth/clients.rs` `clean_name` | A registered client's name can carry bidirectional and invisible characters onto the consent page | reported, fixed 2026-12-23: visible characters only, set apart from the text around it (F4-2, S3-5) |
| SEC-AI-203 | `moqui-llm/src/mcp/resources/wiki.rs` | A wiki page read by its old address after a move skips the rule that keeps a room's pages from agents | reported, fixed 2026-12-23: the rule is asked of the space the page is in now. No test covers a moved page (F4-3) |
| SEC-AI-204 | `moqui-ml-api/src/chat.rs` | A request's tool results are matched to its calls in quadratic time, and in the gateway before its quota and limits | reported, fixed 2026-12-23: calls are found by id in a table, and the messages are read once the quota and limits have passed (F9-1) |
| SEC-AI-205 | `moqui-llm/src/gateway/pictures.rs` `remote_content` | The gateway's check for inline content knows four key names, so other media addresses pass (SEC-AI-100) | reported, fixed 2026-12-23: media is inline under every name a part has for it; only the conversation's own text may be an address (F9-2) |
| SEC-AI-209 | `moqui-llm/src/a2a/`; the run event streams | The event streams of runs and A2A tasks never look at their credential again | reported, fixed 2026-12-23: asked again every 60 seconds (S3-3) |
| SEC-AI-210 | `moqui-llm/src/a2a/push.rs` | An A2A task's push notifications go on after the key, client or permission that asked for them ended | reported, fixed 2026-12-23: asked before each notification; the config goes when its access has ended (S3-4) |
| SEC-AI-217 | `moqui-llm/src/tools/delegate.rs`, `lazy.rs` | Approval cards left out some arguments and did not say so | confirmed, fixed 2026-12-23: a card names what it does not show (G8b-2) |
| SEC-AI-218 | `moqui-ml/src/ops/glimmer/vision.rs` | One call's images are encoded before the calls take turns, so other callers of that model wait | confirmed, fixed 2026-12-23: images are encoded one at a time, between the other calls' steps (N16a-1) |
| SEC-AI-219 | framework `ml/lib/chat_text.js`; `moqui-llm/src/local/chat.rs` | A built-in model may read a mark in an assistant's earlier text as a real one | confirmed, fixed 2026-12-23: an assistant's text is always text (N16b-1) |
| SEC-AI-220 | `moqui-ml-api/src/request.rs` | The size of a prompt leaves out part of a call's arguments | confirmed, fixed 2026-12-23: arguments count as they are rendered (N16b-2) |
| SEC-AI-221 | our Candle fork, quantized and attention kernels; `moqui-ml/src/ops/` | Two GPU kernels rely on a model file's shapes without checking them | confirmed, fixed 2026-12-23: shapes that do not agree are refused when the model loads, and in the kernels (N23-1, N23-2) |
| SEC-AI-222 | `moqui-ml/src/device.rs` | After a GPU fault every later session of the helper fails | confirmed, fixed 2026-12-23: the helper sees that its device is lost and starts again (N23-3) |
| SEC-AI-223 | `moqui-llm/src/trigger.rs` | A trigger could run any agent as an account that some other agent already named | confirmed, fixed 2026-12-24: an account that is not the trigger's own agent's asks what naming it on an agent asks (G9-4) |
| SEC-AI-224 | `moqui-core/src/screen/agent_tools.rs` | A page's agent tool could show a value of the request where a service's answer belongs | confirmed, fixed 2026-12-24: it runs the page's actions as the page does (R-6h-F1) |
| SEC-AI-225 | tools `Llm/Calls`; `moqui-llm/src/usage.rs` | The text of a provider's error was shown to who may not read a call's content, and kept past its days | confirmed, fixed 2026-12-25: it is content: shown to the call's own user or with `AgentAudit`, and cleared with the rest (Zc-3) |
| SEC-AI-226 | tools `Llm/Conversations/ConversationList.xml` | The list of conversations could be searched and sorted by fields it does not show | confirmed, fixed 2026-12-25: by its listed columns only (G9-3) |
| SEC-AI-227 | `moqui-llm/src/run/` | A message sent with an app password or a key for one service went on in a run with the user's full rights | confirmed, fixed 2026-12-25: what comes in under such a credential holds the rest of the run to it (G8a-3) |
| SEC-AI-228 | `moqui-llm/src/tools/data.rs`, `tools/spill.rs` | Text from outside lost its mark as untrusted when it was cut or read on by parts | confirmed, fixed 2026-12-25: each part shown has its marks, and the server's own line stands outside them (G8b-4) |
| SEC-AI-229 | `moqui-llm/src/presenter.rs` | What earlier commands of a presenter had answered went into its prompt unmarked | confirmed, fixed 2026-12-25: as untrusted text, on one line (U5-1) |
| SEC-AI-230 | `moqui-llm/src/memory.rs`, `skills/learn.rs` | An agent could remember something from a web page or a picture without asking | confirmed, fixed 2026-12-25: it asks as for a tool's result (G8b-3) |
| SEC-AI-231 | `moqui-llm/src/gateway/mod.rs` | A gateway call that was dropped before its answer counted nothing toward the limits | confirmed, fixed 2026-12-25: what was sent is counted by an estimate (G8b-5) |
| SEC-AI-232 | `moqui-host/src/browser_worker/`; `WebrootAssistCover.js` | The presenter read parts of a page that are kept from AI | confirmed, fixed 2026-12-25: reads leave out what a picture of the page covers, and say what was left out (U5-2) |
| SEC-AI-233 | `moqui-host/src/presenter/services.rs` | Requests to a call's presenter went on after the person had lost the right to direct it, or was out of the call | confirmed, fixed 2026-12-25: asked again when a request starts and at each command, and all end with the right (U5-3) |
| SEC-AI-234 | `moqui-host/src/presenter/link.rs` | Another program of the machine could answer in place of the server's browser worker | confirmed, fixed 2026-12-25: the worker the server starts shows that it is the one before it gets a token (U5-4) |
| SEC-AI-235 | `moqui-llm/src/assist/canvas.rs`; `WebrootAssist.js` | The question before a canvas's change did not mark characters that draw nothing or turn the text around | confirmed, fixed 2026-12-25: marked as in every approval (Zb-2) |
| SEC-AI-236 | `moqui-llm/src/retention.rs`, `memory.rs` | A deleted conversation left lessons and memories that were made from it | confirmed, fixed 2026-12-25: they go with it (G9-5) |
| SEC-AI-237 | `moqui-llm/src/local/engine.rs`, `speech.rs` | The error of a built-in model could show a path of the server or a script's stack | confirmed, fixed 2026-12-25: the caller gets a plain sentence, and the Built-in page the rest (U2-4) |
| SEC-AI-238 | `moqui-llm/src/speech.rs`; mr-boss `ironstone/commons/FileTranscripts.js` | A person from outside could have a recording transcribed, which nothing else of the models gives them | confirmed, fixed 2026-12-25: refused; staff may have a note transcribed that such a person sent (U2-3) |
| SEC-AI-239 | `moqui-ml-helper/src/sandbox.rs` | On an older Linux kernel only a part of the model helper was held to its files, and nothing said so | confirmed, fixed 2026-12-25: it is held before it starts a thread, and the Built-in page says what holds it (U2-1) |
| SEC-AI-240 | `moqui-ml/src/js/template.rs`, `src/grammar` | A model's chat template or a tool's schema could take the model helper's memory, or end it | confirmed, fixed 2026-12-25: both have limits, and a text that is too long is compacted as any other (U1-3) |
| SEC-AI-241 | `moqui-code/src/command/thread.rs` | A thread of Agent Code could be given the number that another user's conversation takes next | confirmed, fixed 2026-12-25: an id of a client's own never has the form of the server's numbers (G1-3) |
| SEC-AI-242 | `moqui-code/src/effect.rs` | Agent Code kept effects that nothing carries out, with no limit | confirmed, fixed 2026-12-25: one is taken only when something carries it out, and a failed one goes after 30 days (G1-4) |

## Git hosting and pipelines

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-GIT-201 | `moqui-git/src/ci/runner/mod.rs` | A job that prints one unbroken line, or prints faster than the server takes it, grows the runner's memory without end | fixed: a line is cut at a cap, and the channel is bounded |
| SEC-GIT-212 | `moqui-git/src/ci/service/deploys.rs` | A deployment's report from its target is shown to every signed-in viewer | confirmed, fixed 2026-12-23: for maintainers only (N13-6) |
| SEC-GIT-213 | `moqui-git/src/fs.rs`, `lib.rs` | An import or a fetch has no limit of time or size | confirmed, fixed 2026-12-23: `git-server` sets both (N13-7) |
| SEC-GIT-214 | `moqui-git/src/ci/runner/` | A job may keep its runner busy after its time is over | confirmed, fixed 2026-12-23: a step past its time ends, whoever holds its output (N13-8) |
| SEC-GIT-215 | `moqui-git/src/ci/trust.rs` | The repository of a drive or a wiki space runs pipelines that nobody turned on | confirmed, fixed 2026-12-23: it runs none until they are turned on (N13-9) |
| SEC-GIT-216 | `mr-mantle` `work/GitServices.xml` `find#TaskReferences` | A commit that names a task is listed on that task, whatever its project | confirmed, accepted: it is how commits are linked, and the guide to Git hosting says so (T3-11) |
| SEC-GIT-217 | `mr-mantle` `work/GitServices.xml` `resolve#ReviewThread` | A review thread of a Smithy merge request was settled from Projects by a weaker rule than Smithy's | confirmed, fixed 2026-12-24: Smithy's own rule decides (R2-3) |
| SEC-GIT-218 | `mr-mantle` `work/GitIssues.js` | A repository linked to several projects listed, and took, tasks of those the caller may not see | confirmed, fixed 2026-12-24: only the projects that the caller may view are read, and only one they may update takes a task (R3-4) |
| SEC-GIT-219 | `moqui-git/src/service/hosting.rs` | Whoever pushed commits to another's merge request counted as its reviewer | confirmed, fixed 2026-12-25: a setting of the branch rule, off by default, counts them only for commits that another counted approval covers (T5-2) |

## Mail

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-MAIL-204 | `moqui-mail/src/store.rs`; framework `EmailClientServices.xml` | The automatic reply uses the stored From text as a list of recipients | reported, fixed 2026-12-23: one plain address, else no automatic reply (F13-4) |
| SEC-MAIL-205 | `moqui-host/src/smtp.rs` `rspamd` | A name that does not fit an HTTP header turns the Rspamd check off for the message | reported, fixed 2026-12-23: names are sent in UTF-8, so Rspamd is always asked (F13-5) |
| SEC-MAIL-206 | `moqui-host/src/smtp.rs` `sender_key` | A forged envelope sender uses up the real sender's hourly allowance | reported, fixed 2026-12-23: a sender's allowance is charged only for mail SPF passed; other mail is counted with its network (F13-6, S4-8) |
| SEC-MAIL-207 | `moqui-host/src/smtp.rs` `connection` | A few addresses can hold every SMTP connection | reported, fixed 2026-12-23: one network holds at most a quarter of the connections (F13-7) |
| SEC-MAIL-208 | mr-mantle `humanres/Expense.js`, `Recruiting.js` | Two mail rule actions, for an expense line and an application, act on a From nobody proved | reported, fixed 2026-12-23: both ask whether the sender is proved (S4-6) |
| SEC-MAIL-210 | `moqui-host/src/smtp.rs` | In internet mode a message refused after it was read counted toward no limit | confirmed, fixed 2026-12-23: every message read counts (N8-6) |

## Files, DAV, SSH and the terminal

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-FIL-201 | `moqui-host/src/termws.rs` | `/termws` sets no message size, so the library's 64 MiB stands for a signed-in user | fixed: 1 MiB, and the browser sends a long paste in pieces |
| SEC-FIL-203 | `FileServices.xml` `check#PublicShareToken`; `call/Calls.js` | File links and call links go on working after the account that made them is disabled. Whether a leaver's file links should end is the owner's to say | reported, fixed 2026-12-23: call links end with their maker's account; file links stay, and an administrator lists and ends them (the owner's choice) (F3-3) |
| SEC-FIL-204 | `moqui-host/src/termws.rs`, `agentws.rs` `still_signed_in` | An open terminal or Agent Code socket outlives the disabling of its account; `/notws` checks for it (threat model W8) | confirmed, fixed 2026-12-23: every socket opened by a session asks for the account (F10-3, S3-2) |
| SEC-FIL-205 | `moqui-host/src/termws.rs` | `/termws` does not count a refused login key | reported, fixed 2026-12-23: counted as `/notws` counts it (F10-4, S1-5) |
| SEC-FIL-206 | `moqui-host/src/ssh/server.rs` `permissions_of` | An open SSH connection goes on opening channels after the key or app password it signed in with is removed | reported, fixed 2026-12-23: asked at each channel and every 60 seconds (S5 E029-1) |
| SEC-FIL-214 | `moqui-dav/src/elfinder.rs` | The file manager writes a script page without `DATABASE_ADMIN`, which the wiki asks for | confirmed, fixed 2026-12-23: the same permission is asked (N18a-3) |
| SEC-FIL-215 | framework `resource/FileServices.xml` | On a records drive an upload, a move or a restore was asked about by its folder, not by all it reaches | confirmed, fixed 2026-12-25: every path it reaches is asked about, and a mapped folder is changed by a manager only (G7b-10) |
| SEC-FIL-216 | framework `resource/Shares.js` | A share with a person went on after its maker lost their own access | confirmed, fixed 2026-12-25: it gives nothing while its maker may not edit the item, and the lists say so (G7b-11) |
| SEC-FIL-217 | framework `resource/Shares.js` | One member who declined a share with a group hid it for all of them | confirmed, fixed 2026-12-25: each member answers for themselves (G7b-12) |
| SEC-FIL-218 | framework `resource/FileServices.xml` | A new file at the path of one deleted for good took over its shares and links | confirmed, fixed 2026-12-25: they give nothing in the trash and end with the item; an item replaced by a new version keeps them (P3b-5) |
| SEC-FIL-219 | `moqui-host/src/term/`, `src/ssh/` | An open terminal, share or file connection went by the username, which may be another account's by now | confirmed, fixed 2026-12-25: by the account's id (G5b-4) |
| SEC-FIL-220 | `moqui-host/src/termws.rs`, `src/command/attach.rs` | Terminal windows went on for up to days after the permission for them was taken away | confirmed, fixed 2026-12-25: it is asked again each minute, over SSH too (G5b-5) |
| SEC-FIL-221 | `webroot/js/WebrootTerminal.js`; `moqui-host/src/term/record.rs` | A program in a terminal could write the clipboard of who only watched, or read a recording | confirmed, fixed 2026-12-25: only that of the window that types, and a replay writes none (G5b-6) |
| SEC-FIL-222 | `moqui-host/src/term_cli.rs`, `src/tui.rs` | The command line client sent its key over plain HTTP, and to where a redirect led | confirmed, fixed 2026-12-25: HTTPS or the machine itself, and no redirect is followed (G5b-7, G5b-8) |

## Calls, chat and messaging

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-COM-209 | `moqui-xmpp/src/s2s/limits.rs` `block`; `chat/XmppFederation.js` | An administrator's block of a domain does not reach the streams, calls or rooms | reported, fixed 2026-12-23: a block reaches streams both ways, calls and rooms, on every node within seconds and at the edge node, subdomains with it, with a screen for the list (F12-5, S4-2) |
| SEC-COM-210 | `chat/XmppFederation.js` | Another server can fill a user's roster and a room's occupant list | reported, fixed 2026-12-23: at most 50 requests and 500 room members from one server, 1,000 outside people in a room, and ten apps of one person (F12-6, S4-10) |
| SEC-COM-211 | `chat/XmppFederation.js`; `ChatBridgeServices.xml` `note#DeliveryReceipt` | A delivery receipt is not tied to the person the message went to | reported, fixed 2026-12-23: a receipt counts only in the conversation the message went to (F12-7, F11-5, S4-7) |
| SEC-COM-212 | `moqui-host/src/xmpp/edge_s2s.rs` | An edge node tells a stranger which usernames exist | reported, fixed 2026-12-23: a stanza to an unknown username is dropped with no answer, as the node does (F12-8) |
| SEC-COM-213 | `chat/XmppFederation.js` `roomPresence` | Someone of another server can take a room name that looks like a member's | reported, fixed 2026-12-23: names are compared without case, width, spaces and invisible characters. Look-alike letters of two alphabets are not compared: the server shown with an outside person's name tells them apart (F12-9, F11-6, S4-9) |
| SEC-COM-214 | `moqui-xmpp/src/session/auth.rs` | Sign-ins started and never finished are not counted | reported, fixed 2026-12-23: counted at a tenth of a failure (F12-10) |
| SEC-COM-215 | `moqui-host/src/sip/jingle.rs` | A call's later signalling is matched by session id alone, not by who sends it | reported, fixed 2026-12-23: by session, sender and the way it came (F12-11, F14-7) |
| SEC-COM-218 | `moqui-host/src/notws/rtc.rs` `guest_frame` | A call guest's join, offer, candidate, publish and subscribe frames have no rate, and some leave state without bound | reported, fixed 2026-12-23: the frames have a rate, and what a leg names is bounded (F14-3) |
| SEC-COM-219 | framework `call/Calls.js` `guestJoin` | A removed or denied call guest comes back by the same link | reported, fixed 2026-12-23: after a removal or a refusal every later guest of that meeting waits to be let in (F14-4) |
| SEC-COM-220 | framework `call/CallRecordings.js` | A guest can give and withdraw consent without limit, pausing everyone's recording each time | reported, fixed 2026-12-23: consent is given again at most five times in ten minutes; a withdrawal is always taken (F14-5) |
| SEC-COM-221 | framework `call/Voicemail.js`, `Voice.js` | There is no limit on the messages one caller leaves or one voicemail box holds | reported, fixed 2026-12-23: a box holds 500 messages (`voicemail@max-messages`) and takes ten an hour from one caller; a full one says so (F14-8) |
| SEC-COM-226 | `moqui-host/src/rtc/tcp.rs`, `turn.rs` | A media connection over TCP keeps its slot without ever authenticating | reported, fixed 2026-12-23: a connection that has not proved itself in 15 to 20 seconds is closed (S5 E037-1) |
| SEC-COM-227 | `moqui-host/src/xmpp/wire.rs`; framework `chat/XmppFederation.js` | A stanza from the edge node may name the local node's own domain as its sender. Needs `s2s-through-edge`, off by default | reported, fixed 2026-12-23: a stanza is taken only from its stream's own domain, never from one of ours (S5 E043-2) |
| SEC-COM-244 | framework `chat/GroupMe.js`, `IMessage.js`, `Jmp.js` | A bridge that an administrator disabled can be turned on again by its owner | confirmed, fixed 2026-12-23: only an administrator undoes it (G6c-2, N12-6) |
| SEC-COM-245 | `moqui-host/src/rtc/agent.rs` | Voice agents were found by an id that two paired servers may both use | confirmed, fixed 2026-12-23: they are found by their call and leg (N8-3) |
| SEC-COM-246 | `moqui-host/src/rtc/driver.rs` | A guest who joined after the stage was set could get video the host withholds from guests | confirmed, fixed 2026-12-23: a room made after its stage has the stage's rule (N8-4) |
| SEC-COM-247 | `moqui-host/src/xmpp/s2s.rs`; `moqui-xmpp/src/session/` | Presence from other servers, and what a user sends to them, have no allowance of their own | confirmed, fixed 2026-12-23: each has one (N10-4, N10-6) |
| SEC-COM-248 | `moqui-xmpp/src/framing.rs` | Before its sender is authenticated a stream may send as much at once as after, and only bytes are counted | confirmed, fixed 2026-12-23: less until then, and the parts are counted too (N10-5) |
| SEC-COM-249 | `moqui-host/src/notws/rtc.rs` | Some messages of a call page have no rate, and a rate counts by what the message names | confirmed, fixed 2026-12-23: each kind has a rate, counted by the person who sends (N11b-3, N11b-4) |
| SEC-COM-250 | framework `chat/Jmp.js`; `moqui-channels/src/jmp_commands.rs` | A person's JMP account is connected, and its commands started, without a recent sign-in | confirmed, fixed 2026-12-23: both ask for one (N12-7) |
| SEC-COM-251 | our fork of stun-proto; `turn-server-proto` | The limit on what the TURN server keeps for unknown addresses does not hold for those that have signed in | confirmed, fixed 2026-12-23: theirs expire too (N24-5); since 2026-12-29, without the fork, nonces are not stored and a username signs in from a limited number of addresses |
| SEC-COM-252 | `moqui-host/src/command/chat.rs` | The chat command that shows records does not see that a view renames an encrypted field | confirmed, fixed 2026-12-23: it goes by the field itself (N11b-6) |
| SEC-COM-254 | framework `call/Calls.js` | A call link kept its room after its maker had left it, for Assist's answers and the call's posts there | confirmed, fixed 2026-12-25: while its owner is out of the room a link's meeting is not the room's, and the room's boards in it close (G6c-1, P3b-3) |
| SEC-COM-255 | framework `call/Voicemail.js` | A voicemail box opened by its PIN, and took messages, after its owner's account had ended | confirmed, fixed 2026-12-25: the box, calls, queues and transfers ask whether the account is open; a short password lock changes nothing (P3b-4) |
| SEC-COM-256 | framework `call/CallRecordings.js` | A member of a number's room could see that a colleague's phone call was recorded | confirmed, fixed 2026-12-25: a recording shows by the call's own rule (G6b-2) |
| SEC-COM-257 | framework `chat/ChatServices.xml` | Search found messages of a room that was public once | confirmed, fixed 2026-12-25: it takes the rooms that are public now (G6b-3) |
| SEC-COM-258 | basic-comms `ComposeServices.xml` | The mail window's recipient search named accounts that chat hides from the user | confirmed, fixed 2026-12-25: it offers those the user may reach (G6c-3) |
| SEC-COM-259 | framework `chat/ChatBridgeServices.xml` | A bridged room's link could have any scheme | confirmed, fixed 2026-12-25: it is an http or https address, and a page follows no other (G6a-4) |
| SEC-COM-260 | framework `maps/LocationShares.js` | Positions a phone kept while offline reached people added to the share since they were taken | confirmed, fixed 2026-12-25: a share is read by when a position was taken, too (G5a-3) |
| SEC-COM-261 | framework `maps/LocationShares.js` | A batch of positions made as many trail rows as it held | confirmed, fixed 2026-12-25: points go on a trail no closer than half of `min-interval-seconds` (G5a-4) |
| SEC-COM-262 | `moqui-core/src/service/chat_bridge.rs`; `moqui-llm/src/chat.rs` | A phone notice and Assist named a contact on another server by its address, not by the name the user gave | confirmed, fixed 2026-12-25: by the user's own name for them, which goes to no other server (G6b-4) |
| SEC-COM-263 | `moqui-core/src/service/chat_command.rs` | A person's radio could get the rest of a command's answer that was asked for in the browser | confirmed, fixed 2026-12-25: what is kept goes only where it was asked for, and the node's answer to a line of the web goes to no radio (N3a-1) |
| SEC-COM-264 | framework `chat/Mesh.js`; `moqui-client/src/mesh` | An app could send a message of a room that deletes on a timer by a mesh radio, whose device keeps it | confirmed, fixed 2026-12-25: such a room is none of those a radio reaches (N15-2) |
| SEC-COM-265 | `moqui-client/src/mesh/radio.rs` | The app took a radio line for a contact's by the start of a key that two contacts share | confirmed, fixed 2026-12-25: such a line is left out, and the app says so (U4-6, X2-6) |
| SEC-COM-266 | `moqui-mesh/src/meshcore/session.rs` | A radio could have the app or the server keep a list of contacts without end | confirmed, fixed 2026-12-25: 1,024 at most, in three minutes, and the reason is shown (U4-7) |
| SEC-COM-267 | `moqui-channels/src/mesh/inbound.rs` | Anybody on a public mesh could fill a room with members, each under a new name | confirmed, fixed 2026-12-25: after 50 new names a day further ones post as one member (U4-8) |

## Cluster and edge node

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-CLU-201 | `moqui-host/src/guard.rs` `is_shed_exempt_path` | Load shedding exempts every `/cluster/` path on the public listener, so an anonymous caller is never shed there | fixed: the cluster has a listener of its own, and the path is no longer exempt |
| SEC-CLU-204 | `moqui-host/src/manage_link/accept.rs` `serve_up` | The manager link has no limit on refused up connections | reported, fixed 2026-12-23: a source refused often is refused before the look-up, unless its key is one pinned here, as on the edge link (F15-2, S5 E044-1) |
| SEC-CLU-205 | `moqui-host/src/manage_link/accept.rs` `pair_allowed` | The manager's Pair limit counts exact addresses in a table with no bound | reported, fixed 2026-12-23: counted by network in the bounded table the edge link uses (F15-3, S5 E044-1) |
| SEC-CLU-206 | `moqui-host/src/manage_link/accept.rs` `admit_address` | The manager forgets each instance's last address when it restarts, and another cluster member never knows it | confirmed, fixed 2026-12-23: the address, the link's state and an operator's confirmation are on the instance's row (F15-4, R2-1; Info until R2) |
| SEC-CLU-208 | `moqui-host/src/edge_link/tunnel.rs` | An edge node's tunnel ports have no share for each source | reported, fixed 2026-12-23: a source has at most a quarter of a tunnel port's connections (S5 E042-1) |
| SEC-CLU-209 | `moqui-host/src/edge_link/accept.rs`, `hosts.rs` | A refused pairing attempt reloads the edge node's host table | reported, fixed 2026-12-23: only a pairing that was made loads the table again (S5 E043-1) |
| SEC-CLU-215 | `moqui-host/src/guard.rs`, `http/serve.rs` | Load shedding leaves out anonymous requests on the monitoring receiver's paths | confirmed, fixed 2026-12-23: only what the receiver serves to a known sender is left out (N11a-1) |
| SEC-CLU-216 | `moqui-host/src/edge_link/tunnel.rs` | On a server that is its own edge node, its XMPP ports pass a client to a paired node without that node's bans | confirmed, fixed 2026-12-23: web protection and the node's bans are asked, as at a tunnel port (N11a-2) |
| SEC-CLU-217 | `moqui-instance/src/environments.rs`, `services.rs` | One instance administrator could loosen the rules that ask for a second one | confirmed, fixed 2026-12-25: such a change waits for another member of the approver group; `ADMIN` names another group when nobody in it can act (K2a-1, K2a-2) |
| SEC-CLU-218 | `moqui-instance/src/actions.rs` | A rollback of an instance asked for as an action ran without the second member that a deploy waits for | confirmed, fixed 2026-12-25: both ways wait (K2a-7, K2a-10) |
| SEC-CLU-219 | `moqui-instance/src/transit.rs`, `actions.rs` | An approval could be used for another ask than the one shown | confirmed, fixed 2026-12-25: it is for what was shown, and is refused when that has changed (K2a-9) |
| SEC-CLU-220 | `moqui-instance/src/lifecycle.rs`, `removal.rs` | A removed instance kept its link key and its database user | confirmed, fixed 2026-12-25: its keys are forgotten and the user is locked; a removal that failed half way can be finished (K2a-5) |
| SEC-CLU-221 | `moqui-instance/src/database.rs` | The database clients of the manager did not check the server's certificate | confirmed, fixed 2026-12-25: they check it against the one the manager made, before a value is staged (K2a-6) |
| SEC-CLU-222 | `moqui-host/src/manage_link/accept.rs`; `moqui-instance/src/transit.rs` | An accepted instance's link had no limit on calls, streams or bytes | confirmed, fixed 2026-12-25: it has, and an unseal from a new address always leaves its row (K2a-8) |
| SEC-CLU-223 | `moqui-instance/src/services.rs` | Two environments with names alike shared one container network | confirmed, fixed 2026-12-25: the name tells them apart, and a network of another environment is refused (K2a-11) |

## Data layer and stored secrets

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-DAT-201 | `moqui-vault-server/src/personal.rs` | Any signed-in user can test usernames and get their user ids | reported, fixed 2026-12-23: an account with no key is answered as one that does not exist, and look-ups by username are counted, 30 a minute; who has a key can still be asked, by the owner's decision (F15-6) |
| SEC-DAT-207 | `moqui-core/src/seal/keyring.rs` | Some keys stay in memory after `moqui operator seal`; their use is refused | confirmed, fixed 2026-12-23: they are dropped too (K1a-4) |
| SEC-DAT-208 | `moqui-core/src/seal/keyring.rs` | One failed read of the keyring makes the server give up good keys for a moment | confirmed, fixed 2026-12-23: the keys held stay in use until a new read succeeds (K1c-2) |
| SEC-DAT-209 | `moqui-entity/src/entity/sensitive.rs`; framework `entity/SecurityEntities.xml` | The generic data tools can change the rows of the server's own keys; they give no key | confirmed, fixed 2026-12-23: refused, by the same mark (N7-4) |
| SEC-DAT-210 | framework `entity/TerminalEntities.xml` | The generic data tools can set the system account of a person's terminal, past the service's checks | confirmed, fixed 2026-12-23: refused, by the same mark (N7-5) |
| SEC-DAT-211 | framework `entity/Security.eecas.xml` | Two kinds of stored script have no rule that asks for `DATABASE_ADMIN` | confirmed, fixed 2026-12-23: both have it (N18a-2) |
| SEC-DAT-212 | `moqui-core/src/seal/mod.rs` | An older form of the seal's file is still opened when the recovery shares are given | confirmed, accepted: it is how an older instance is recovered, and the documents say so (K1a-5) |
| SEC-DAT-213 | `moqui-core/src/seal/methods/tpm.rs` | A TPM seal opened on its machine whatever system was started there | confirmed, fixed 2026-12-24: a new one is bound to PCR 7 (Secure Boot), and one that states no such binding is refused; the packaged unit on a new systemd is open in Remaining-Work (K1a-3) |
| SEC-DAT-214 | `moqui-core/src/seal/secrets.rs` | An earlier row of a stored secret, put back in the database, was used again | confirmed, fixed 2026-12-24: `seal.json` keeps each one's newest generation and refuses an earlier; after a restore an operator lists and accepts them (K1a-6) |
| SEC-DAT-215 | `moqui-core/src/seal/mod.rs` | The number of share holders could be lowered from the server's own `.env` file | confirmed, fixed 2026-12-24: it comes from the conf files, or the environment that started the server (K1a-7) |
| SEC-DAT-216 | `moqui-host/src/lib.rs`, `parent_seal.rs` | The commands that handle the root key were readable by other processes of the server's user | confirmed, fixed 2026-12-24: they have the server's own limits from their start: no dump, no core file (K1a-8) |
| SEC-DAT-217 | `moqui-core/src/seal/methods/tpm.rs` | `systemd-creds` was started with the server's environment | confirmed, fixed 2026-12-24: it gets the few variables it needs (K1a-9) |
| SEC-DAT-218 | `moqui-host/src/operator/commands.rs` | Exports of the recovery bundle and refused commands left no record, and the others did not name the operator | confirmed, fixed 2026-12-24: each command is recorded with the user that ran it, however it ends (K1c-3) |
| SEC-DAT-219 | `moqui-host/src/operator/client.rs` | An export into a file that was there kept that file's mode | confirmed, fixed 2026-12-24: it is written to a new file of the operator's own and moved there (K1c-4) |
| SEC-DAT-220 | `moqui-vault/src/keyversion.rs` | A check of a person's key counted for any user id a member list gave that key | confirmed, fixed 2026-12-25: the user id, the key's id and the key are compared, and a replaced key anchors no later entry (K1b-3) |
| SEC-DAT-221 | `moqui-vault/src/vault.rs`, `moqui-client/src/vault` | An older copy of an item was taken under any revision number | confirmed, fixed 2026-12-25: the revision is in what is sealed, and the page, the apps and the command remember the newest they opened and say when an older one comes (K1b-4) |
| SEC-DAT-222 | `moqui-vault/src/vault.rs`, `moqui-git/src/ops.rs` | A value the server deposits in an operational vault named no sender | confirmed, fixed 2026-12-25: the server signs its revision and its body, and a member's client says what is proved before it takes one in (K1b-6) |
| SEC-DAT-223 | `moqui-vault/src/ops.rs` | A changed item could be sealed under an item key the server had held | confirmed, fixed 2026-12-25: a key the server made or opened is used for no later write (K1b-5) |
| SEC-DAT-224 | `moqui-vault/src/managed.rs` | A share holder had only the manager's word for which link key is the instance's | confirmed, fixed 2026-12-25: its fingerprint is inside the sealed share, and the client refuses another (K1b-2) |
| SEC-DAT-225 | `moqui-vault/src/fill/app.rs`, `moqui-mobile/src/autofill.rs` | On Android 8 a login saved for an https site was offered on its http page | confirmed, fixed 2026-12-25: where the browser does not state the scheme the picker warns before a pick, and what is saved names no website (K1b-7) |
| SEC-DAT-226 | `moqui-vault-server/src/recovery/sessions.rs` | A recovery's holder got the vault's key wrap at its start, and from an ended session | confirmed, fixed 2026-12-25: it comes once enough shares are in, from an open session, after a recent sign-in (K2b-1) |
| SEC-DAT-227 | `moqui-vault-server/src/limits.rs` | No limit on vaults, items, revisions, deliveries and waiting leases, and lists with every body | confirmed, fixed 2026-12-25: the conf's `vault` element limits them, and a list gives at most 8 MB of bodies at once (K2b-2) |
| SEC-DAT-228 | `moqui-vault-server/src/vaults.rs` | Deleting a vault left its leases and machine access | confirmed, fixed 2026-12-25: they end with it, and the answer names what to change at its source (K2b-3) |
| SEC-DAT-229 | `moqui-host/src/echo.rs`, `vault_cmd/` | Where a terminal could not hide what is typed, secrets were read with it shown | confirmed, fixed 2026-12-25: they are hidden on Windows too, or not read (K2b-4) |
| SEC-DAT-230 | `moqui-vault-server/src/recovery` | Any signed-in user could list the recovery keys with their holders | confirmed, fixed 2026-12-25: holders are named to them, the key's maker and `VAULT_RECOVERY`; others get those of their vaults, or the unused ones they may choose, without the holders (K1c-6) |
| SEC-DAT-231 | `moqui-vault-server/src/recovery/sessions.rs` | A recovery cancelled or run out after its shares came left the key as not used | confirmed, fixed 2026-12-25: shares count across a holder's sessions, and the key is marked used, its owners told to replace it (P3a-10) |
| SEC-DAT-232 | framework `SecretAccessLog` | Application code could change or delete rows of the log of decrypted secrets | confirmed, fixed 2026-12-25: the log is create-only, and only its purge deletes; a purge that leaves rows is an error (K1c-5) |

## PASS authority and public accounts

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-PSA-202 | framework `public/Account.js` `requesterKey` | The PASS limits count an IPv6 caller by its full address, not its network | reported, fixed 2026-12-23: an IPv6 caller is counted by its /64 (F8-3, S6-4) |
| SEC-PSA-203 | framework `public/Account.js` `requesterKey` | A wrong client secret is tested without a count outside the REST servlet (rest of SEC-PSA-03) | reported, fixed 2026-12-23: the count goes by what the authority set for a client it verified (S6-3) |

## PASS frontend (mr-pass)

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-PSF-201 | mr-pass `service/pass/Account.js` `clearRemoteSession` | Sign-out on a remote frontend keeps the session's guest order links for the next person at that browser | reported, fixed 2026-12-23: the browser's session starts over, as at a local sign-out (F5-4, S6-2) |
| SEC-PSF-203 | `moqui-core/src/script/theme/markup.rs`, `svg.rs` | A CSS function name written with escapes skips the address check in SVG presentation attributes; the site's CSP stops the load | reported, fixed 2026-12-23: the attributes are checked as CSS, escapes decoded (S8-2) |
| SEC-PSF-208 | `mr-mantle` `forum/ForumModeration.js` | A group's Owner could show a post again that the site's staff had removed, or close a report on their own | confirmed, fixed 2026-12-24: staff's removal stands, and nobody decides about their own post (T5-3) |
| SEC-PSF-209 | `mr-mantle` `smithy/SmithyManage.js` | Adding a member showed the name behind a hidden profile | confirmed, fixed 2026-12-24: such a member shows by handle alone (T5-6) |
| SEC-PSF-210 | `mr-mantle` `entity/forum/ForumViews.xml` | A client's account counted as one of the organization's own people | confirmed, fixed 2026-12-24: a holder of `EXTERNAL_USER` does not, and confirms their address by mail (T5b-3) |
| SEC-PSF-211 | `mr-mantle` `party/ExternalAccess.js`, `forum/Forum.js` | Someone taken off a site could go on opening its customer or supplier pages | confirmed, fixed 2026-12-24: the end of a membership ends that access; a suspension does not, and the page says so, decided by the owner (W3-4c) |

## PASS application services (Mantle)

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-PSS-201 | mr-mantle `product/ShopCatalog.js` `findProducts`, `getSitemap` | The product list searches by text without the shop search limit | reported, fixed 2026-12-23: a list with a query counts as a search, and the sitemap is kept a minute (F5-1, S6-5) |
| SEC-PSS-202 | mr-mantle `order/ShopCheckout.js` | Guest checkout calls the carrier and tax services with only the cart lookup limit | reported, fixed 2026-12-23: the steps that ask a carrier or the tax service count against `mantle@shop-delivery-calls`, 120 in ten minutes (F5-2, S6-6) |
| SEC-PSS-204 | mr-mantle `order/ShopCheckout.js` `requireCartWrite` | Checkout steps read the checkout's status without a lock, so one can land after the submit and change the shopper's own order. Whether a later step refuses it is not settled | confirmed, fixed 2026-12-23: each step holds the order's lock. Two calls at once were not tested (S6-1) |

## Forum and Smithy

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-PFS-203 | mr-mantle `forum/Forum.js` `findTopics` | A title word that matches nothing evaluates up to 1,000 topics for one anonymous GET | reported, fixed 2026-12-23: a page for a visitor ends with a cursor after 200 topics, and a batch's titles are read in one query (F6-3) |
| SEC-PFS-204 | mr-mantle `forum/Forum.js` `findTags` | The tag list gives the ids of categories the reader cannot discover | reported, fixed 2026-12-23: only the categories the reader may discover (F6-4, S7-6) |
| SEC-PFS-207 | mr-mantle `smithy/SmithyIssues.js` | The title of a merge request held for moderation, or refused, shows on the public issue it names | reported, fixed 2026-12-23: only requests the reader may see (F7-3, S9-5) |
| SEC-PFS-210 | mr-mantle `forum/ForumCore.js` | A post with no author counts as an anonymous visitor's own. Whether such posts exist is not known | reported, fixed 2026-12-23: a visitor is the author of nothing (S7-3) |
| SEC-PFS-211 | mr-mantle `forum/Forum.js` `getProfile` | A suspended or expired member still reads profiles shown to members only | reported, fixed 2026-12-23: members by a standing membership (S7-5) |
| SEC-PFS-212 | mr-mantle `forum/ForumCore.js` `site` | A visitor can tell an unpublished site's id from one that does not exist | reported, fixed 2026-12-23: an unpublished site is Not Found to all who may not see it (S8-3) |
| SEC-PFS-213 | mr-mantle `smithy/Smithy.js` `findRefs`; mr-pass `script/SmithyApi.js` | Visitors' comparisons have no limit on how many run at once; the branch list runs one for each branch, and a commit's `.diff` one for each file | reported, fixed 2026-12-23: visitors' comparisons have a share of their own, the branch list spends at most 5 seconds on them, and a `.diff` is one read, refused past 4 MiB (S9-3) |
| SEC-PFS-214 | mr-mantle `smithy/SmithyAgreements.js` `told` | The agreement check's status text names members whose profile is not shown | reported, fixed 2026-12-23: the public handle only (S9-4) |
| SEC-PFS-215 | mr-mantle `smithy/SmithySite.js` `targetViewable` | An old address can redirect a visitor to a private repository's path | reported, fixed 2026-12-23: no redirect to what the visitor may not see (S9-6) |
| SEC-PFS-217 | mr-mantle `smithy/SmithyReviews.js` | A group's merge requests are read whole, however many there are, for one page of them | confirmed, fixed 2026-12-23: counted and paged in the database (R1-2) |

## BOSS access model; Admin, Commons, People, Accounting

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-BOS-226 | `mr-mantle` `entity/account/`, `humanres/`; framework `UserAccount.partyId` | A change of one's own bank account's numbers, of a rate, and of an account's person was not in the audit log | confirmed, fixed 2026-12-23: all three are audited, the account number encrypted (N19-2) |
| SEC-BOS-227 | `mr-mantle` `account/PaymentRuns.js`; `mr-boss` `data/BossAccountingSetupData.xml` | One person could make, deliver and reconcile a single outgoing payment of any amount | confirmed, fixed 2026-12-23: above an amount the organization sets, another person approves it. No amount is set by default, and who raises or removes the amount holds `ACCOUNTING_SELF_APPROVAL`, also when preferences are copied. Each payment is judged alone, also several to one payee in a day (N21-2) |
| SEC-BOS-228 | `mr-mantle` `ledger/AccountingSetup.js` `clone#Preferences` | A copy of accounting preferences took the self-approval setting along without asking its permission | confirmed, fixed 2026-12-23: it stays off in the copy unless its maker holds `ACCOUNTING_SELF_APPROVAL`, and the preview says so (T1b-4) |
| SEC-BOS-229 | `mr-mantle` `humanres/Employment.js` | A hire from an offer does not ask whether the applicant works for another organization | confirmed, accepted: refusing it would stop ordinary hires (B1b-5) |
| SEC-BOS-230 | `mr-mantle` `work/MaintenanceDispatch.js` | A maintenance team's default project could be another organization's, and its name was shown | confirmed, fixed 2026-12-24: it is a project of the team's organization that the user may see (T3b-12) |
| SEC-BOS-231 | `mr-mantle` `work/ResourceServices.xml` `update#Allocation` | An approver could widen their own allocation after another had approved it | confirmed, fixed 2026-12-24: it is requested again, and another approver decides (T3c-4) |
| SEC-BOS-232 | `mr-boss` `accounting/Collections.js` | The collection choices named a customer's open invoices, and payable schedules, to any Accounting role | confirmed, fixed 2026-12-24: receivables and payables are each for who works with them (B1c-4) |
| SEC-BOS-233 | `mr-boss` `purchasing/Bills.js` | The text of a match exception gave prices that the page withholds | confirmed, fixed 2026-12-24: without the right to amounts only the exception's name shows (R1c-5) |
| SEC-BOS-234 | `mr-boss` `projects/ProjectServices.xml` | A project's manager without the money right saw and changed its client budget, and saw its profit | confirmed, fixed 2026-12-24: decided by the owner, a project's money is for those who manage money, on every page, in REST and in exports (R1-7) |
| SEC-BOS-235 | `mr-mantle` `humanres/Recruiting.js` | A recruiter who entered an email address learned the name of a person of another organization | confirmed, fixed 2026-12-24: the form finds the people the employer knows, and else makes a new applicant (T3b-4) |
| SEC-BOS-236 | `mr-mantle` `humanres/PayrollResults.js` | A payslip told its reader of an adjustment to a line that it leaves out | confirmed, fixed 2026-12-24: it goes with its line (T3b-5) |
| SEC-BOS-237 | `mr-mantle` `humanres/Checklists.js` | Who may open one task of a checklist read the names of the others | confirmed, fixed 2026-12-24: it names the tasks that its reader may open (T3b-10) |
| SEC-BOS-238 | `mr-mantle` `humanres/Lookups.js`, `request/SupportCases.js` | An administrator of one organization changed the lists that all organizations share | confirmed, fixed 2026-12-24: an administrator of all of them does, decided by the owner (T3b-11) |
| SEC-BOS-239 | `mr-mantle` `party/Identity.js` | The access of a person who starts at another organization in some days could be changed by one organization's administrator | confirmed, fixed 2026-12-24: a later start counts, too (R-1m-F2) |
| SEC-BOS-240 | `mr-mantle` `party/Lifecycle.js` `workAddress` | A hire's invitation went to an address that someone else may have entered | confirmed, fixed 2026-12-24: HR confirms the address with the hire (R-1m-F6) |
| SEC-BOS-241 | `mr-mantle` `party/Lifecycle.js` | The end of a fixed term left the person's account open | confirmed, fixed 2026-12-24: HR and the operators are told some days before, and the account closes at the end; one that not everybody may close, and one seen late, waits for an operator (R-8h-a) |
| SEC-BOS-242 | `mr-mantle` `humanres/Employees.js`, `party/DuplicateServices` | HR of a former employer saw a person's present work contact | confirmed, fixed 2026-12-24: it shows to those who work with the person now (W3-4b) |
| SEC-BOS-244 | `mr-mantle` `other/Budgets.js` | An editor could raise an approved budget by a revision | confirmed, fixed 2026-12-24: a raise of the approved total waits for another person's approval, amounts within it move freely, decided by the owner (T1b-7) |
| SEC-BOS-245 | `mr-mantle` `request/PurchaseRequests.js` | A buyer could change a submitted purchase request and approve it | confirmed, fixed 2026-12-24: who changes it is one of its authors (B1b-2) |
| SEC-BOS-246 | `mr-mantle` `humanres/Recruiting.js`, offers | A recruiter could handle their own application and offer | confirmed, fixed 2026-12-24: another recruiter does (B1b-10) |
| SEC-BOS-247 | `mr-mantle` `humanres/Organization.js`, `Employment.js` | An HR editor could choose their own manager, who approves for them | confirmed, fixed 2026-12-24: another HR editor does, at a hire too (T3b-8) |
| SEC-BOS-248 | `mr-mantle` `work/RateAccess.js`; `mr-boss` `BillingServices.xml` | A payroll editor could end their own pay rate and set that of their own time | confirmed, fixed 2026-12-24: another payroll editor does (T3b-2) |
| SEC-BOS-249 | `mr-mantle` `ledger/AccountingSetup.js` | A posting default took an account of another organization | confirmed, fixed 2026-12-24: it takes one of the organization's chain or of the standard chart (T1b-3) |
| SEC-BOS-250 | `mr-mantle` `ledger/Currencies.js` | A rate from a pasted file stood as the provider's own | confirmed, fixed 2026-12-24: it names who pasted it, and the provider's own replaces it until one is accepted (T1b-5) |
| SEC-BOS-251 | `mr-mantle` `account/RecurringInvoices.js` | A recurring schedule could be turned to the other side with that side's permission alone | confirmed, fixed 2026-12-24: a schedule keeps its side and its party (R1b-5) |
| SEC-BOS-252 | `mr-mantle` `account/PaymentRuns.js` | An approved payment run could pay into an account that was changed or ended after the approval | confirmed, fixed 2026-12-24: it is proposed again, the bank file takes only the accounts approved, and the run names the suppliers whose account changed (W2-2) |
| SEC-BOS-253 | `mr-boss` `accounting/Tax.js` | The tax statement page opened a wage statement of the same organization by its id for finance staff with no payroll right | confirmed, fixed 2026-12-24: it opens sales tax and 1099 statements only, as its list; found in the work on the open points |

## BOSS business apps and the Mantle REST root

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-BAP-211 | `mr-boss` `customerservice/Customers.js` | Customer Service showed a customer's tax registration numbers whole to every agent | confirmed, fixed 2026-12-23: its last four characters show (R1c-6) |
| SEC-BAP-212 | `mr-boss` `shared/RecordFilesServices.xml`; `mr-mantle` `order/OrderFiles.js` | An order's issued documents were kept like any other file, so a person could replace one | confirmed, fixed 2026-12-23: the files that Mantle's services issue are not added, replaced or removed by a person, and one that is not as it was stored is left out (N19-1) |
| SEC-BAP-213 | `mr-mantle` `request/Channels.js` | A support channel's route could name the forum of another organization's site | confirmed, fixed 2026-12-24: a new route takes a site of the queue's own organization; one that names another keeps it (B2d-7) |
| SEC-BAP-215 | `mr-mantle` `request/CaseNotes.js`, `record/RecordNotes.js`, `data/InventoryAndWorkDocuments.xml` | A case's internal note could be read or searched from a task, an order or a facility that it was also filed on, and until the next change of a request that had just become a case | confirmed, fixed 2026-12-24: the notes and the search document of each such record leave it out, and the request is indexed again when it becomes a case. An existing search index is built again (Upgrading) |
| SEC-BAP-216 | `mr-boss` `comms/InboxServices.xml` `unlink#ThreadRecord` | The Inbox took a colleague's message off a record for anyone who could see the record | confirmed, fixed 2026-12-24: it asks for the sender or the right to change the record, as Chatter does (T4-13) |
| SEC-BAP-217 | `mr-mantle` `product/StoreAdmin.js` | A store could be bound to any open wiki space, whose pages the store then writes | confirmed, fixed 2026-12-24: who binds the space administers it (B2d-5) |
| SEC-BAP-218 | `mr-mantle` `order/OrderServices.xml` `add#OrderPartParty` | An order's editor could add or take away the roles that decide who sees and approves it | confirmed, fixed 2026-12-24: the representative and team roles of a sale ask for the sales team's rights and follow the quote's own rules (T2b-4) |
| SEC-BAP-219 | `mr-mantle` `order/SalesApprovals.js`, `OrderServices.xml` | A product could go on a sale at no price with nobody asked | confirmed, fixed 2026-12-24: an order rule covers the line or a sales approver enters it; a line with no price is asked about when the order is placed or approved (T2b-3) |
| SEC-BAP-220 | `mr-mantle` `order/ReturnPolicies.js` | A return of several orders was judged by the policy dates of one of them | confirmed, fixed 2026-12-24: each line is judged by its own order (T2b-5) |
| SEC-BAP-221 | `mr-mantle` `order/OrderServices.xml` `update#OrderHeader` | An order's editor could change who entered it, which the approval rules read | confirmed, fixed 2026-12-24: a person's call takes only the fields that an editor may change (T2-4) |
| SEC-BAP-222 | `mr-mantle` `order/ReturnServices.xml` `create#ReturnFromOrder` | A return could name another organization's warehouse | confirmed, fixed 2026-12-24: the warehouse is one of the seller's, as on the return's own page (T2b-7) |
| SEC-BAP-223 | `mr-mantle` `work/ProductionQuantities.js` | A loss with a free reason, or in several parts, passed the limit above which a supervisor approves | confirmed, fixed 2026-12-24: a free reason has the organization's limit, and the losses of a line count together (T3c-5) |
| SEC-BAP-224 | `mr-mantle` `request/Warranty.js` `linkWork`, `updateWork` | A repair could be placed at another organization's facility, and go on after its claim was refused | confirmed, fixed 2026-12-24: the facility is the organization's, and starting or finishing asks the claim's present decision (T3c-7) |
| SEC-BAP-225 | `mr-mantle` `work/ProductionQuantities.js` `store#ProductionOutput` | An output line named a product of another organization by its id | confirmed, fixed 2026-12-24: it takes the products that the user may see (T3c-8) |
| SEC-BAP-226 | `mr-mantle` `request/Warranty.js` | The date that a warranty claim is judged by could be changed with the request | confirmed, fixed 2026-12-24: it changes with a reason, never to the future, and the claim is decided again (T3c-9) |
| SEC-BAP-227 | `mr-mantle` `work/WorkAccess.js` `requireRunCreate` | By REST a production run could be put under another organization's work | confirmed, fixed 2026-12-24: the work above it is asked as the run itself is (W1-2b) |
| SEC-BAP-228 | `mr-mantle` `order/ReturnHeaders.js` | A charge that is on two returns could be credited in full on each | confirmed, fixed 2026-12-24: a return takes no more than was billed, less what other returns take (R-1h-3) |
| SEC-BAP-229 | `mr-mantle` `request/Knowledge.js`, `Channels.js`; `mr-boss` feedback and clock reports | Text and times of a restricted queue's case reached people outside its team by an article draft, a template, a feedback list and a report | confirmed, fixed 2026-12-24: each asks the queue's rule (T3b-15) |
| SEC-BAP-230 | `mr-mantle` `forum/ForumIntegration.js` | A forum topic could be made a case in another organization's queue | confirmed, fixed 2026-12-24: it takes a queue of the site's organization, or of one the moderator works for (T5-5) |
| SEC-BAP-231 | `mr-mantle` `marketing/MarketingAutomations.js` | Enrolling and simulating told whether a person of another organization may be mailed | confirmed, fixed 2026-12-24: both take the organization's own audience (T4b-4) |
| SEC-BAP-232 | `mr-mantle` `party/PurchaseAgreements.js` | An agreement named a party or product of another organization by its id | confirmed, fixed 2026-12-24: signers, products and risk owners are those that its editor may choose (T4b-7) |
| SEC-BAP-233 | `mr-mantle` `public/ThemeAuthoring.js` `importTheme` | A theme designer's import could write source that needs the theme developer's right | confirmed, fixed 2026-12-24: a package with source of its own asks that right; a release's export does not (B2d-3) |
| SEC-BAP-234 | `mr-mantle` `product/Labels.js`, `facility/Printing.js`; framework `admin/ConfigurationConnections.js` | Labels could be printed on another organization's printer | confirmed, fixed 2026-12-24: a printer may belong to one organization, and lists, prints and its connection ask whose it is (T2c-3) |
| SEC-BAP-235 | `mr-mantle` `party/PurchaseAgreements.js` | The text and signers of an approved agreement could change with no new approval | confirmed, fixed 2026-12-24: a change ends the approval, and both texts are on the audit log (T4b-3) |
| SEC-BAP-236 | `mr-mantle` `marketing/MarketingDispatch.js`, `MarketingAutomations.js`; suppliers and agreements | Who wrote a part of a record could approve or release it when another had saved it last | confirmed, fixed 2026-12-24: everyone who wrote it since its last approval is an author (T4b-5) |
| SEC-BAP-237 | `mr-mantle` `party/PurchaseAgreements.js` | An agreement with an item that has no limit was approved as one of no value | confirmed, fixed 2026-12-24: it takes the steps of the highest band (T4b-6) |

## MarbleERP

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-MAR-204 | `mr-marble` `template/party/SalesAgreement.js` | An approved purchase agreement could be changed with no new revision and no new approval | confirmed, fixed 2026-12-23: it changes through Mantle's services, which ask for the approval again (N22-1) |
| SEC-MAR-205 | `mr-marble` `Customer/CustomerData.xml` | Customer Data could list people known by a job application alone | confirmed, fixed 2026-12-23: employees and applicants are left out for who may not see them (X5-12) |

## Clients

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-CLI-201 | webroot `js/WebrootChat.js` `plainText` | A message's HTML is read in an element of the page, which loads its images and runs their handlers | fixed |
| SEC-CLI-202 | `moqui-host/src/vault_cmd/` | `moqui vault` prints names from the server and other members with their control characters | reported, fixed 2026-12-23: control characters and direction overrides are shown escaped (F15-5) |
| SEC-CLI-207 | `tauri-plugin-sim-dialer`: `SimCallActivity.kt`, `SimInCallService.kt` | A press of Answer for one carrier call could answer a later one | confirmed, fixed 2026-12-24: Answer, Decline and Reply name their call and act once. To be checked by a person on a phone (U7-1) |
| SEC-CLI-208 | `webroot/js/WebrootVue.qvt.js` | Reading a Markdown text loaded the images it named from other hosts | confirmed, fixed 2026-12-25: they are links, and a diagram draws none and names nothing outside itself in its CSS (G6a-2) |
| SEC-CLI-209 | `webroot/js/moqui-html.js`; `moqui-core/src/notify/message.rs` | A notification's link could have any scheme in the `/apps` client | confirmed, fixed 2026-12-25: both clients follow app paths, http, https, mailto and tel alone, and the server sends no other (G6a-5) |
| SEC-CLI-210 | `moqui-desktop/src/browser/fill.rs`; `moqui-vault/src/passkey.rs` | The vault went by a frame's address alone, also when the document in it was not of that site | confirmed, fixed 2026-12-25: a frame is filled only when its document is of the site (U6-2) |
| SEC-CLI-211 | `moqui-desktop/src/browser/` | A web page could open the computer's mail and call programs by itself, as often as it liked | confirmed, fixed 2026-12-25: the person says so in the strip (U6-3, X2-5) |
| SEC-CLI-212 | `moqui-desktop/src/browser/passkey.rs` | A page's passkey requests, titles and questions to the app had no limit | confirmed, fixed 2026-12-25: each has one (U6-4, X2-4) |
| SEC-CLI-213 | `moqui-desktop/src/browser/guard.rs` | A web tab reached ports that the app's own node listens on | confirmed, fixed 2026-12-25: it reaches none of the node's TCP ports; a name that resolves to this computer, and what other programs listen on, stay the site's own matter (U6-5) |
| SEC-CLI-214 | `moqui-desktop/src/browser/fill.rs` | The vault filled fields a person does not see, and did not list them | confirmed, fixed 2026-12-25: only fields that show, and the picker lists them (U6-6, X2-7) |
| SEC-CLI-215 | our patch of the CEF binding | A page's request header with other than plain ASCII ended the desktop app | confirmed, fixed 2026-12-25: it goes on as its bytes, and an address that is too long gets a 414 (U6-7) |
| SEC-CLI-216 | `moqui-desktop/src/tools/viewer.rs` | A password copied from the vault stayed in clipboard histories | confirmed, fixed 2026-12-25: it is marked for them to leave out (X3-4) |
| SEC-CLI-217 | `moqui-desktop/src/updates.rs` | An update of a .deb or .rpm install lay in a folder of the user's between its check and its installation | confirmed, fixed 2026-12-25: such an install opens the release page; the AppImage and macOS update in place (X3-2) |
| SEC-CLI-218 | `tauri-plugin-sim-dialer`, Android | A SIM call showed the name the network gave as if it were a contact's | confirmed, fixed 2026-12-25: the contact's name, or the number with the network's name marked as such (U7-2) |
| SEC-CLI-219 | `moqui-mobile`, Android `ScreenShare.kt` | A consent given after a screen share had ended started the capture | confirmed, fixed 2026-12-25: it starts nothing (U7-3) |
| SEC-CLI-220 | `moqui-mobile`, Android `LocationShare.kt` | A phone's location share went on past the end the person had agreed to when the server gave a later one | confirmed, fixed 2026-12-25: the person is asked, and it stops or pauses at the agreed end (U7-4) |
| SEC-CLI-221 | `moqui-mobile/src/autofill.rs` | The phone's vault could take a page in a browser it does not know for the form of an app | confirmed, fixed 2026-12-25: an app that shows a web page gets none of the app's sign-ins (U8-3) |
| SEC-CLI-222 | `moqui-mobile/src/commands.rs` | A sign-in to a web site for the server did not say which server gets the session, and left the site's cookies in the app | confirmed, fixed 2026-12-25: it says so, and leaves none (U8-4) |
| SEC-CLI-223 | `moqui-mobile`, Android autofill | The phone's picker did not say that a page is not secure | confirmed, fixed 2026-12-25: it does, as the desktop's (U8-5) |
| SEC-CLI-224 | `moqui-mobile`, Android `MeshRadio.kt` | The guide took a radio paired in Android for one whose link is authenticated | confirmed, fixed 2026-12-25: the guide says what a pairing tells; the radio's own key is not compared (X2-8) |
| SEC-CLI-225 | our patch of wry, Android | A file another app gave to a page's file field was read with the app's own rights | confirmed, fixed 2026-12-25: it is taken by the rules of a shared one (X3-3) |
| SEC-CLI-226 | `moqui-client/src/carddav/plan.rs` | Contacts deleted on the phone, by any app, were deleted on the server however many they were | confirmed, fixed 2026-12-25: many at once, or over a day, only after the person says so (X3-6) |
| SEC-CLI-227 | `moqui-mobile`, Android manifest | Another app could put a screen of its own into the app's task | confirmed, fixed 2026-12-25: no activity has an affinity but those with a task of their own (X3-7) |
| SEC-CLI-228 | `moqui-mobile`, Android `CallRules.kt` | A push of a call that came late rang as a new one | confirmed, fixed 2026-12-25: it shows as a missed call, and a ring ends after five minutes (Za-1) |
| SEC-CLI-229 | `moqui-client/src/lan.rs` | An app took every key it had learned for a server on the local network, with no end | confirmed, fixed 2026-12-25: it keeps those the server names now, for thirty days (N15-1) |

## Script engine, templates and parsers

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-SCR-201 | `moqui-core/src/script/oxide/convert.rs` | An array's claimed `length` sizes an allocation, so a script can ask for all the memory in one line | fixed |
| SEC-SCR-207 | `moqui-core/src/context/resource.rs` | The hold on proposed code was not asked for every way of reading another storage | confirmed, fixed 2026-12-23: it is asked where the storage is found, so by every use (N4-2) |
| SEC-SCR-208 | `moqui-lib/src/html_md.rs` | A web page kept as a note is measured only after it is converted, and may leave HTML in the note | confirmed, fixed 2026-12-23: the limit holds while it is converted, and the note has no HTML (N14-3, N14-4) |
| SEC-SCR-209 | framework `XmlActions.js`; five lists of mr-marble | A list that leaves out a cost for who may not see it could still be searched and sorted by it | confirmed, fixed 2026-12-25: `skip-fields` and `default-order-by` may be expressions, as the lists had them |
| SEC-SCR-210 | `moqui-core/src/script/host/sqlite.rs` | An SQLite file's own expressions could hold a thread past its time | confirmed, fixed 2026-12-25: columns worked out when read are left out and named, and an answer's bytes are bounded (X1-5) |

## Outbound requests, processes and packaging

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-OUT-204 | `podman/quadlet/moqui.container`, `systemd/moqui.service` | The server's units leave out hardening that costs nothing | fixed: `NoNewPrivileges` and seven settings. Not `PrivateDevices` or an empty capability set, which break the TPM seal, GPUs, radios and port 443 |
| SEC-OUT-207 | framework `call/SipDevices.js`, shared devices | A phone's password and a shared device's code were given without a recent sign-in | confirmed, fixed 2026-12-25: both ask it, as keys, tokens and factors do (P3a-6) |
| SEC-OUT-208 | `moqui-host/src/media/jobs.rs`; `mr-gpl-helper` | A media job could fill the disk | confirmed, fixed 2026-12-25: what it writes is bounded by its source, in the helper too, and it ends when the disk is nearly full (U3-2) |
| SEC-OUT-209 | `moqui-host/src/media/pool.rs`, `chat_media/turns.rs` | One user's thumbnails and clips could hold every media job | confirmed, fixed 2026-12-25: seven sizes, half of the queue and a quarter of the workers a user; the rest wait their turn (U3-3) |
| SEC-OUT-210 | `moqui-host/src/media/subcommand.rs` | The first start of a media helper had the server's whole environment | confirmed, fixed 2026-12-25: the few settings it reads (U3-5) |

## Dependencies, build and release

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-SUP-207 | `moqui-release/src/advisories.rs`; `SECURITY.md` | The GPL helper's crates are in no advisory check | confirmed, fixed 2026-12-23: they are checked with the others, and `SECURITY.md` says that FFmpeg and its codecs are in no check (N17-4) |
| SEC-SUP-208 | `podman/entrypoint.sh` | The container's start changed the owner of whatever a name in the data volume pointed to | confirmed, fixed 2026-12-24: it follows no link, and a file it cannot use stops the start with a message (G4b-2) |
| SEC-SUP-209 | `systemd/moqui-browser-worker.service` | The browser worker's unit named a runtime folder that the packages do not have, so the server's files stayed readable to it | confirmed, fixed 2026-12-24: the unit sees the program alone, with the limits of the server's own unit. To be checked on a Linux host (U5-5) |

## Development tools

| ID | Location | Finding | Status |
| --- | --- | --- | --- |
| SEC-DEV-208 | `moqui-devkit/src/index/` | Making the artifact index asked servers for the addresses that files name | confirmed, fixed 2026-12-23: an address is taken as written (N9-3) |
| SEC-DEV-209 | `moqui-devkit/src/index/mod.rs` | The index's walk followed links out of the component | confirmed, fixed 2026-12-23: links to folders are not followed, and one to a file only inside the component (N9-4) |
| SEC-DEV-210 | `dev-aide/service/org/moqui/devaide/Boards.js` | A board's image was written for a login by an API key | confirmed, fixed 2026-12-25: it is written once its directory may be (G2c-2) |
| SEC-DEV-211 | `dev-aide/src/agent/propose.rs`, `vcs.rs` | The card that asks for a change could leave out a part of it, and a commit's the files staged before | confirmed, fixed 2026-12-25: each part of a file that differs is named, or its lines counted (G2a-4, G2a-5) |
| SEC-DEV-212 | `dev-aide/src/agent/agents_file.rs`, `hosting/review.rs` | With a merge request checked out, the agent followed the instructions of its author | confirmed, fixed 2026-12-25: it follows the default branch's `AGENTS.md`, and says whose text it follows (G2a-3) |
| SEC-DEV-213 | `dev-aide/src/agent/plan_files.rs` | A plan could be written under the name of a file that steers agents without being asked for | confirmed, fixed 2026-12-25: such a name is asked for (G2a-6) |
| SEC-DEV-214 | `dev-aide/src/confine.rs` | Some places of the runtime that hold secrets, and other spellings of a closed name, could be read by Dev AIDE's tools | confirmed, fixed 2026-12-25: both are closed (G2b-2) |
| SEC-DEV-215 | `dev-aide/src/screens.rs`, `workspace.rs` | A screen's removal or move took a directory beside it that nobody had checked | confirmed, fixed 2026-12-25: each file in it is checked, a link is not followed, and files that no commit has are asked for (G2b-6) |
| SEC-DEV-216 | `dev-aide/src/vcs.rs`, `hosting/` | Answers, messages and the audit could show a git remote's address with its sign-in | confirmed, fixed 2026-12-25: without it (G2b-3) |
| SEC-DEV-217 | `dev-aide/src/vcs.rs` | A path could be read by git as a revision, and so name another file | confirmed, fixed 2026-12-25: a file of the index is asked for by its stage (G2b-4, G2b-5) |
| SEC-DEV-218 | `moqui-devkit/src/deploy/git.rs`, `deploy/load.rs` | A preview made during a component's deploy could change the files that were checked | confirmed, fixed 2026-12-25: each fetch has a directory of its own, and preview, deploy, update and removal take one lock (G4b-3) |
| SEC-DEV-219 | `moqui-devkit/src/deploy/conf_edit.rs` | A saved conf file could be read by others of the host for a moment | confirmed, fixed 2026-12-25: by its owner alone until it has the mode of the one it takes the place of (G4b-4) |
