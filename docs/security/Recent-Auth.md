# Recent sign-in

Some actions need the user to have signed in a moment ago, not just to hold a signed-in session: resetting their chat
identity, starting or deleting a key backup (or its keys, or giving it another public key), removing a device that
holds encryption keys, issuing single use codes, adding or ending a second factor, making an SSH key, an access token,
an app password or a desk or soft phone's password, connecting their iMessage or a JMP account on another server, starting a command on their JMP
account, getting a code that links a mesh radio, and changing the account's own email address (where a password reset is
mailed) or its provider link (`externalUserId`). An administrator's actions on another account need it too: setting its
password, issuing its codes, adding or ending its factors, changing its email address or provider link, revoking its keys
and Login as. So do registering a shared device and showing its code, uploading and importing a data snapshot, which writes any record, and making or downloading one,
which holds any; the operations of [an administrator's tools](#administrators-tools): data exports, backups, the SQL
Runner, the command line and the server's terminals, component deploys, conf edits, settings and grants of access; approving
[an agent's action](#an-agents-action) that is one of these; making a [sign-in code](Sign-In-Pathways.md#a-sign-in-code-from-somebody-who-helps)
for a child, an organizer or who looks after the money in a household; and [money](#money): payment runs, payroll and bank accounts. A
stolen session (a cookie taken from a browser left signed in) then cannot do them alone. The check is reusable for any
sensitive action.
What else a decision looks at is in [Access-Context](Access-Context.md).

## What counts as a sign-in

The session keeps the time of its user's last sign-in that proved who they are (`moquiLastAuth`, with the user id):

- a password login: the login form, an SSH or terminal password, Basic credentials;
- the code that finishes a second factor;
- an SSO login (`/sso/callback/{authFlowId}`) at the time the provider says the user signed in: an OpenID Connect ID token's
  `auth_time` (none without one, so a login the provider answered from an old session of its own is not recent); an
  OAuth provider proves no time, so only a re-authentication the user asked for counts, taken at its word;
- a re-authentication (`reauthenticate#User`).

A login key, an API key, an app password and an internal login (jobs, `internalLoginUser`, an administrator's "login as")
never count. A logout drops it, and it belongs to its user: another user's login in the same session drops it, so the
first user coming back by a key or an internal login has none. A login for one piece of work (a service called with
credentials) puts the session's own back.

### The session's id

A re-authentication, and a sign-in at the login form or a provider by the user the session already holds, give the session
a new id (`user/session.rs` `renew_id`), so a copy of the old cookie gains nothing by it. The session token of the open
pages stays. The answer with the new cookie may be lost, so the old id stays what it was, without the new sign-in, until
the first request with the new one or for half a minute, whichever is first, then ends on every server. Signing out
everywhere, a changed password and a closed account end both at once.

A request that began with the old id before that ended, such as a long upload, is served in the session when its body is
there, as one with no recent sign-in. One that comes with it in the half minute after is answered 307 to the same address,
and the browser sends it again with its new cookie. That is once: a repeat that still has the old id, and any later one, is
answered as nobody's, alone: no answer to an old id sets a session cookie, so the user stays signed in. A browser that
never got the new cookie, whose old id has ended, sees the sign-in page and signs in again at once. Open sockets and streams
go on with the new id. A client that keeps no cookies sees no change.

The code is `crates/moqui-core/src/user/login.rs` (`recent_auth`, `last_auth_millis`, `check_reauth_password`) and
`user/factor.rs` (`reauthenticate`).

## Services

`org.moqui.sso.RecentAuthServices` (`crates/moqui-core/src/service/recent_auth.rs`):

| Service | What |
| --- | --- |
| `check#RecentAuth` | `recent` within `maxAgeSeconds` (300 by default), `authAgeSeconds`, and how the user confirms who they are: `method` `password` (with `secondFactor`) or `sso` (an account without a password: `authFlowId`, `authFlowList`). With `required`, not recent is an error |
| `reauthenticate#User` | The signed-in user's password, then the code of their second factor. A wrong password or code counts as a failed login. A checked password waits five minutes for its code, which may then come alone. The user and the session stay; the session gets a new id and keeps its token, so open pages go on ([below](#the-sessions-id)) |
| `send#ReauthCode` | A code to the user's own email or SMS factor, once the password was checked; with a wait between two in a session |
| `require#RecentAuth` | Refuses unless the user signed in within the last five minutes: the error "Confirm it is you: sign in again to do this", `reasonCode` `reauthRequired`, and the response header `X-Moqui-Reauth: required`. A caller with authorization disabled (the schedule, a setup service) passes. It guards the caller's own credentials and factors, an administrator's actions on another account, a snapshot's upload, import, export and download, and [an administrator's tools](#administrators-tools) |

A service that guards an action calls `check#RecentAuth` or `require#RecentAuth` and refuses when it is not recent.
Both only answer about the caller's session, so a call of either needs no grant (`authenticate="anonymous-all"`), also
from a service an app's own request calls.
The ChatKeys services answer `reasonCode` `reauthRequired` ([Chat keys](../interfaces/Chat-Keys.md)). The account
services go through `org.moqui.impl.UserServices.check#AccountAction` with `recentAuth`: the factor and code services
on the user's own account, and `update#UserAccount` when it changes the user's own `emailAddress`, or as an account
administrator the `externalUserId` or `externalAuthFlowId` (a cleared value counts); `user_keys.rs` calls
`require_recent_auth` for `create#UserSshKey`, `create#UserAccessToken` and `create#UserAppPassword`;
`create#SipDevice` and `rotate#SipDeviceCredential` ask by `require#RecentAuth`, and `DeviceServices.register#Device` and
`issue#DeviceCode` by `assertRecentAuth()`; `MeshServices.create#LinkCode` calls `require#RecentAuth`, and an app's request for a code (`/qapps/meshLinkCode`) is
checked by its transition, which answers `reasonCode` `reauthRequired` for the app to ask.

An administrator's actions on another account are guarded too, after the permission and the check of the access that
account holds (`heldBeyond`): setting its password (`update#Password` with `ADMIN_PASSWORD`, unless `password@admin-reset-only` refuses it to all), issuing its codes or adding
a factor where its sign-in asks for none, starting or approving the recovery of a lost one and showing its code
([Factor-Recovery](Factor-Recovery.md)), changing its email address or provider link (`update#UserAccount`), revoking its keys, tokens,
app passwords, SSH keys, phones, mesh radios, links and sessions (`revoke#AccountAccess`, every kind; `revoke#Sessions` for another
account's sessions), and Login as (Tools `UserAccountDetail.xml` and mr-boss Admin's `UserDetail.xml` `loginAs`, which
log in only when it is recent). Ending the user's own other sessions is not guarded. `reset#Password` is not either:
anyone may ask it, and it only mails the account's own address. A caller with authorization disabled (a job, a setup
service, a lifecycle's scheduled step) passes. Mantle's account lifecycle asks it before it starts a disable now or a
removal now that ends the account's memberships, and before a retry of a step that revokes access or ends sessions, so
such an operation is refused whole (`REAUTH_REQUIRED`) rather than left half done; a People separation is never
refused: without a recent sign-in its account steps wait for an identity operator.

### Administrators' tools

Each asks a person who may do it (who may not is told that instead), where it is done, so a page, REST, the terminal, an
agent's tool and a script meet the same check:

| Operation | Asked at | Not asked |
| --- | --- | --- |
| Data exports: Tools' Export and AutoEdit export, Browse's list and a data view as a file or with no page limit (`ListExport.js`), a data document's records, the data grid's file, a Calc workbook opened from Tools, a snapshot (`export#EntityDataSnapshot` and its job), System › Data › Export data (`run#ExportRequest`) | each export | a report's, a list's or a dataset's own download in an application, which has its own rules; the grid's pages and entity REST, which read a page at a time |
| Backups: `run#Backup`, `backup#EmbeddedDatabase`, the start or a change of its job, and a change of where backups go (`BackupDestination.js`, besides `ADMIN_BACKUP_DOWNLOAD`). A backup is downloaded and restored on the server's host, by no page | each | the schedule |
| The SQL Runner, and any other SQL a person writes: a data grid, a Calc sheet or an ETL mapping over SQL, a workbook with new SQL as it is saved, and a report of one, or of a dashboard that shows one, sent now (`ask_for_sql`) | when it is opened | each run after that; a workbook on its schedule (`SavedSql`), whose SQL was asked about as it was saved, or came by a repository's own pull |
| What runs code on the server: the command line (`js` does, as Moqui Java's Groovy shell), its lines sent by chat, an expression in an ETL mapping, and the Terminal's host and thread terminals, on the server's own machine too, those that Dev-AIDE's Rebuild and Run locally open among them | when one is opened (`term/access.rs` `check_opened`) | each line, an attach, and each other of them that the session opens, while it uses one; a window that only watches; an SSH connection, whose sign-in opened it; the Desktop app's own node in process |
| Components: `load#Component`, `load#ComponentData`, `deploy#Component`, `update#Component`, `remove#Component` | each | a preview, a scan, discarding a staged one; the command line's own commands, a start, an attested deploy; Dev AIDE's Create component, which loads what it makes from this server's own template |
| Conf: `save#ConfFile`; in Dev-AIDE a save, new file, move, delete or replace of a file of `runtime/conf` or a `MoquiConf.xml` (`Context::confirm_conf`) | each save, when the text can be saved | `reload#Conf`, which reads the files the server has; an agent's own write, which its tier allows (who approves it is asked, [below](#an-agents-action)); a worktree or a hosted branch, which is not loaded; what git writes ([below](#an-agents-action)) |
| Jobs: a `ServiceJob` made or given another service, a parameter of one made, changed or removed, and a user added to a job that runs as its user (`Security.eecas.xml` `RecentAuthJob`, `RecentAuthJobParameter`, `RecentAuthJobUser`, `JobRecentAuth.js`): the schedule runs it with nobody to ask | each | its schedule, pause, topic, history and who is told; the start of one whose service does not ask; a job that seed data, a component or the server makes. A job that [asks at its start](#a-snapshot) asks for all of these |
| Settings of the instance: a write of `moqui.server.InstancePreference` (`Security.eecas.xml` `RecentAuthInstancePreference`), from System › Settings, BOSS's Admin, `store#InstancePreference` and entity REST; Agent Code's server settings and policies (`update#Settings`); Dev-AIDE's settings (`set#Setting`) | each | a person's own preferences; what the server keeps there for itself |
| Access: a write that gives a group membership, a permission, an artifact authorization or an artifact of a group (`Security.eecas.xml` `RecentAuthGrant*`, `GrantRecentAuth.js`), an invitation of staff, a new link for it and showing its link (`IdentityServices` `invite#User`, `resend#Invitation`, `reveal#InvitationLink`) | each | ending one, ending it earlier or starting it later; what a rule gives |
| Row filters: a write that ends one (`ArtifactAuthzFilter`, `EntityFilterSet`, `EntityFilter`) or may let more through it: another map, entity or set, a condition for when it applies, an "or", a missing field allowed (`GrantRecentAuth.js` `widens`); one that opens a data document to who is held to organizations | each | one more filter, and a condition taken away, which only narrow; a label |

**A tool that is opened** (`require_opened_tool`): the session keeps that its user opened it after a recent sign-in, and
every use keeps it open, until an hour with no use, a sign-out or another user's sign-in. A run in a session that never
opened it is asked itself, and refused, so opening is not only the page's matter. The SQL page opens it as it is shown
(`open#SqlRunner`), the terminal's with its first run (`check#SqlRunner` says whether to show the form for the sign-in). One
tool does not open the other: the SQL Runner is one, what runs code on the server the second.
Typing in a terminal that is open is not such a use. That terminal goes on, however long it is worked in, and after an hour
in which none was opened or attached to, the next one asks.

**What a rule gives** asks nobody: a sign-in through a provider, a hire's or a withdrawn separation's groups, the groups of
an invitation as it is accepted (who invited was asked), a service team's group, a seed load, a job, a setup service, the
import of a Moqui Java database (a command on the server's host). A
service marks such a write with `UserSecurityChecks.recentAuthAnswered(() => ...)`; an import whose rows give access is asked
once for the file (`TransferTarget.recentAuth`). A service of an application that gives access or takes a copy of
everything calls `UserSecurityChecks.assertRecentAuth()` ([JS-Globals](../dev/JS-Globals.md)).

**API keys.** A key is never a recent sign-in, so none of these can be done with one, nor with an access token or an app
password. A script has the schedule (a job made after a recent sign-in), the server's host (`moqui load`, `moqui load-save`,
`./moq component-get` and a start, the conf files and `reload#Conf`), and for a deploy the attested one
([Component-Deploy](../tools/Component-Deploy.md#the-gate)); a client that signs in with a name and password in each request
(Basic) has a recent sign-in.

### An agent's action

An agent's run has no sign-in, so an operation that asks refuses the agent, approved or not: a service or a screen the agent
calls says so, and the person does it themselves. Two things an agent does are not refused, as its tier and the approval
allow them. There the person who approves is asked as if they did it (`crates/moqui-llm/src/approval/mod.rs` `SignIn`,
`Decider::confirm`):

- a change set in Dev-AIDE with conf in it, by the rule of a person's own save (`propose.rs` `writes_conf`);
- opening a terminal for the agent, or letting it use the person's (`agent/terminal.rs`): asked as opening one is, so not
  while the session has one open. Ending one does not ask.

It is asked wherever the decision is made: the Assist drawer, a chat's card, the terminal pane (its password form; a ticket
given in the last five minutes answers it), Allow once of a call that Auto-approve denied, and `decide#AgentApproval`. A
confirmation number over a mesh, which has no sign-in, never approves one. A rejection, Edit in screen (the screen asks) and
an approval of anything else are not asked. Arguments edited in the card do not get around it: a change set or a terminal's
call that asks now, and did not when its card was made, is not run. Auto-approve always leaves conf and the opening of a
terminal to the person; what it allows by itself, typing in a terminal that runs among it, asks nobody, as nobody decides.

**What git writes** in Dev-AIDE (a pull, a merge's files, a discard, the landing of a worktree's branch) asks nobody, conf
among the files or not. It is so by decision: what git brings was committed, and reviewed, in its repository, one pull or
merge writes many files at once, and a discard goes back to what was committed. Who may do it is Dev-AIDE's tier's to say.

### Money

mr-mantle asks where the operation is done, so BOSS, Marble, REST and a script ask alike, after who may not is told that:

| Operation | Asked at | Not asked |
| --- | --- | --- |
| A payment run (`PaymentRuns.js`): approving it, executing or resuming it, a part of that called by itself, and writing its bank file | each; an execution once, however long | making, changing, sending or cancelling one; a file that was written before |
| Payroll: approving a pay run and making it final, a pay adjustment's approval, processing a period or a person's pay, approving a period's invoices, making, authorizing and delivering its payments, reopening a period (`PayrollRuns.js`, `PayrollObligations.js`, `PayInputs.js`, `PayrollServices.xml`), and any write of the older payroll's adjustments (`RecentAuth.eecas.xml`) | each | a calculation, a preview, an adjustment proposed or refused, a run sent back to review |
| Bank accounts, of a person, a supplier, a customer, an organization or a payroll (`RecentAuth.eecas.xml`, `RecentAuthRules.js`, `store#CustomerBankAccount`): one made, its number, bank or NACHA setup changed, its owner, purpose or start changed (the one that started last is paid), one taken up again after its end, on Settings › Payment methods too (`store#PaymentMethod`) | each | ending or removing one, its label, balances and next check number |

| Two parties made one (`merge#Parties`) where either has a bank account, as the bills of both are then paid there | each | a merge with no bank account; a user's own personal contact, unless it has one itself |
| The whole number of a card, a bank account, a financial account, an identity document or a work permit shown, which every other answer has masked (`get#PaymentMethodNumber`, `get#FinancialAccountNumber`, `get#QualificationNumber`) | each | its masked form; a bank file and a check, which carry it |

| A payment run, a pay run or a pay adjustment set to approved by a write of its row, as in Tools' Edit (`RecentAuth.eecas.xml`) | each | any other status; hours and salary, which are approved as they are made |

| A shopper's saved cards at a PASS site: one added or ended, and the card that a subscription renews with changed (`ShopCustomer.js`, `ShopSubscriptions.js`) | each | a payment, a new subscription, a renewal cancelled or tried again, and the way back from the provider's page where a card was given |

Cards everywhere else are not asked. Nor are the approval of one payment by itself, a bank file made or sent by itself
outside a payment run, and an organization's own accounting settings.

**Approvals from the notifications.** `NotificationTopic.approveRecentAuth` says that a topic's approve service asks (a pay
run, a pay adjustment), so BOSS's and Marble's lists ask before an Approve is sent, and Approve selected asks once, before it
approves any. The service asks by itself whatever the topic says.

### A household

mr-mantle asks where these are done, after who may not is told that (`party/Household.js`, `party/HouseholdSignIn.js`,
`party/HouseholdInvitations.js`):

| Operation | Asked at | Not asked |
| --- | --- | --- |
| A [sign-in code](Sign-In-Pathways.md#a-sign-in-code-from-somebody-who-helps) for a child (`HouseholdServices.issue#SignInCode`) | each | ending one |
| Making somebody an organizer, or the one who looks after the money (`change#MemberKind`, `store#MemberPermissions`, and a new person or household with such a start) | each | every other capability, an app turned on or off, and taking one away |
| Handing the help for a child to sign in to their other household, and taking it over (`hand#SignInHelp`, `accept#SignInHelp`) | each, on both sides | taking the offer back |
| An invitation to the household, a new link for it, and showing its link (`HouseholdInvitationServices` `invite#Person`, `resend#Invitation`, `reveal#Link`) | each | ending one; accepting one (who invited was asked); agreeing that a child is in another household too (`confirm#Invitation`) |
| A link that opens without an account, to a file or a calendar of a household or in its request, a change of a calendar's, and showing a calendar's address (`HouseholdShares.js` `givesLink`). So are a link into a call or a chat room and to a live location, a later end of that, and the address of a room's link, in a household's request and of its room (`LinkHousehold.secas.xml`) | each | ending one; sharing with somebody of the household |
| Allowing a child links, sites and mail accounts of others, outside numbers, or agents and captions around them (mr-home's `ChildAccountServices.store#ChildSwitch`) | each | turning one off |
| More time for a guest: a later last day, or none (`HouseholdOutsideServices.store#GuestLastDay`) | each | an earlier one; taking one thing from them |
| Making a household (mr-home's `SetUpServices.create#Household`) | each | going on with one; its name, address and settings |

Ending somebody's place, and leaving, are not asked again: a place is given back by an invitation.

### A service of a component

A service that asks calls `UserSecurityChecks.assertRecentAuth()`, or an ECA rule of the entity does. A service that also runs
as a job has no session to ask in its run, so the component names it in its conf, and who starts or changes a job of it is
asked, as for the snapshot's jobs. A name there that is no service's is an error in the log at the start:

```xml
<user-facade><authz><recent-auth-job name="mantle.humanres.PayrollServices.process#TimePeriodPay"/></authz></user-facade>
```

### A snapshot

The import of a data snapshot (`EntityServices.import#EntityDataSnapshot`) asks where a person starts it, before a file is
stored, a job run is made or a foreign key is dropped, and its export and a database backup as they start:

- the service itself, so a call from REST, Service Run, an agent or a script; and `run#LoadWrap` when it loads a snapshot;
- the start of a job of one of these services (`check_job_start`, in `service/jobs.rs` `start_now`), whatever the job's name and
  the page or service that starts it. A worker has no session to ask of, so a run of one carries the answer of the
  person who started it, and a call the caller waits for (`callFuture()`) its caller's. A script that turns authorization off while somebody is signed in is asked too, as when it calls
  the service. Any other job a person starts, and a call queued for a worker, is refused when it reaches the
  import;
- the transitions of Tools › Data › Snapshots, the upload included;
- a write of a job of one of them, by the same list as the start (`Security.eecas.xml` `RecentAuthJob` and
  `RecentAuthJobParameter`, `assert_job_change`): the job or one of its parameters made, changed or removed, and another
  job given the service, or `loadKind` `snapshot`. The entities' own write asks, so every way that writes them does: System ›
  Operations › Job, the registered change (`store#Job`), the command line's `service`, a script with authorization off, a
  load with entity rules off. The generic tools, Service Run, REST and the loads of a request write no job at all;
- a run asked of the schedule (`execute#Recovery`), for a job registered for one.

The exception is who may run any code on the server, as `js` of the admin shell does (`SSH_SHELL`): code can load the file
with `ec.entity.makeDataLoader()` itself, which asks for neither the permission nor a sign-in, and can do whatever else the
server can.

A run of the schedule has no person to ask and goes on: whoever gave the job its schedule was asked. The server's commands,
a seed load, and a test or a setup script with nobody signed in are not asked. Nor is a person who changes the schedule of
another job, or whom a job tells (`ServiceJobUser`: an import never runs as them), nor an import, which asked before it began,
about the jobs among its records. What another job runs [asks too](#administrators-tools). The SQL Runner (`SQL_RUNNER_WEB`) writes the table, not the entity, and asks as it is
opened, not for the job. The time an upload took to arrive does not count against its sign-in: it is measured from when the request came.

The download of a snapshot asks in its transition, a partial one's too, after `ADMIN_BACKUP_DOWNLOAD` for one that is not
partial: refused, it goes back to the page, which says why. No other page or mail gives the file in production: `/resources`, for `ADMIN`, reads a server directory only on an
instance that is not production, and an email attaches by location only a component's file or, for a stored message, one at
`dbresource://` ([Mail](Attack-Surface-Mail.md#send-services)). Who may run any code on the server (`SSH_SHELL`), or signs in
to its host as its own user, reads it as any other file there. Deleting one does not ask.

## In the browser

`/ReAuth/check`, `/ReAuth/password`, `/ReAuth/sendCode` and `/ReAuth/sendEmailCode` (webroot `ReAuth.xml`) serve `js/WebrootReAuth.js`
(`moqui.reauth`, loaded for a signed-in user):

- `ensure()` checks first and asks only when needed;
- `retry(fn)` runs `fn` and, on `reauthRequired`, asks and runs it once more;
- `confirm()` asks: a password dialog, then the code (offering to send it to an email or phone factor), in Quasar dialogs,
  or a plain `dialog` element in the html mode, which loads the script when a form needs it.

A form (`m-form`, `WebrootVue.qvt.js` `submitGo`) whose answer carries `X-Moqui-Reauth` calls `moqui.reauth.confirm()`
and sends the form once more; a cancel shows the refusal. What is confirmed is what is sent: the values, the address and the button
are taken as it is pressed, and where the form is of another record or version once the user has confirmed, its button's confirmation
says something else, or it is gone, nothing is sent and the user is told; the question closes when its page is left ([Qvt-Client](../ui/Qvt-Client.md), "Pages updated in place"). The header is on the answer also when the transition's script
throws the refusal on (`if (ec.message.hasError()) throw new Error(ec.message.errorsString)`), which is a 400 as when it
leaves the error for the answer ([Services](../logic/Services.md#the-status-of-an-answer-with-errors)). A page's own request does the same with `moqui.request(url, {reauth: true,
...})` (the SQL Runner, the data grid, ETL, the conf editor).

A `form-single` with `recent-auth="true"` asks before it is sent, in the qvt and html modes (`ensure()`), so a large file is
sent once and stays chosen when the user cancels. An account that confirms at its provider leaves the page for it, so it
chooses the file again. A `link` with it to a transition (a download) asks before the browser follows it, or before its form is
sent, and a `form-list` before a row is, or before its CSV or XLSX link is followed. It may be an expression, as on System ›
Operations › Job, whose schedule asks only for a job that asks at its start (`UserSecurityChecks.jobAsksRecentAuth`); in the rows of a list it is each row's own, so a membership with no end, which its
row can only end, does not ask. The attribute is a convenience: the server asks itself.

An SSO-only account (no password) confirms one of two ways:

- **A code to its verified address.** When the account's `emailAddress` has a `VerifiedAddress` row (the provider verified
  it under a verified-email link rule, or the registration's mail link did), `check#RecentAuth` answers `emailCode`, and
  `confirm()` offers it: `/ReAuth/sendEmailCode` (`send#ReauthEmailCode`, with a wait between two in a session, and at most
  `login@reauth-email-codes-per-hour` to the address in an hour, whoever asks) mails a single-use code good for ten
  minutes, and `/ReAuth/password` takes it as `{code}` alone (`reauthenticate#User`). A wrong code counts as a failed
  login.
  This does not depend on the provider.
- **A fresh sign-in at its provider.** A POST of `/sso/reauth` with `authFlowId`, a same-origin `returnTo` and the session
  token (SEC-WEB-84); `/sso/login` is always a plain sign-in, so a link or another site cannot start a re-authentication.
  An OpenID provider is asked to sign the user in again (`prompt=login&max_age=0`) and returns to the page, where the user
  does the action again. The callback counts it only when the ID token's `auth_time` is after the request (a minute of
  clock skew allowed), so a provider that ignores the request gives no recent sign-in. An OAuth 2 provider has no
  `auth_time`, so its round trip counts only when the flow's `OauthFlow.reauthPrompts` is Y: set it (Admin's provider
  detail, "Confirms a sign-in", which a holder of `ADMIN_CONNECTION_MANAGE` changes after a recent sign-in) only for a
  provider that asks the user to sign in on every authorization. `check#RecentAuth` lists only the flows that can answer it
  (OpenID Connect, and OAuth with `reauthPrompts` Y).

In the terminal, BasicComms Settings, My devices has a "Confirm it is you" form (password and code), and the Import form
of Tools › Data › Snapshots has the same two fields when the sign-in is not recent; its Download is then a form with
them, posted (`confirmDownload`), as an address must hold no password. So has the form of the conf editor, and of Dev-AIDE's
Workspace for a conf file, always, as an edit may take longer than five minutes. The other pages with an operation that asks have "Confirm it is you" at their
top while the sign-in is not recent (F5 shows it on a page opened before): a screen takes in the transition and the
section of `component://tools/template/ConfirmSignIn.xml`, whose transition is the screen's own (RecentAuthOperations checks
each screen that asks). The SQL page has a refused statement again after it. An
account that signs in through a provider confirms in a browser.

## SSO sign-in hook

The conf's `user-facade` `login` `sso-linked-service` names a service told of each real sign-in through an OAuth or
OpenID Connect flow (`handle#Callback`) that links or confirms the account's provider id (`UserAccount.externalUserId`),
so an application can tie its own records to the identity (Smithy's GitHub authors, claimed by signing in with GitHub).
It is called once the sign-in's transaction commits, with authorization disabled, with:

| Parameter | |
|---|---|
| `userId`, `authFlowId` | who signed in, through which flow |
| `providerHost` | the host of the user info endpoint the profile was read from (the flow's own, or its client type's: `api.github.com`), else of the ID token's issuer |
| `externalUserId` | the provider's id |
| `login` | the provider's username (`login`, `preferred_username` or `username`), when the profile has one |
| `email`, `emailVerified` | the profile's email, and whether the provider's `email_verified` claim is true |
| `urlsOverridden` | the flow names an endpoint (OAuth) or a discovery or base URL (OpenID) of its own instead of its client type's |

A failure is logged and never blocks or undoes the sign-in. A write of `externalUserId` by hand (an administrator's
link) is no sign-in and calls nothing. Test: `cargo test -p moqui-core service::sso`.

## Tests

- `cargo test -p moqui-core --lib user::login`: which logins count, an account switch, a local login, and a
  re-authentication's password check; `service::sso`: the `auth_time` rules.
- `cargo test -p moqui-host --test it -- sso::`: against a test OpenID provider, a fresh sign-in is recent and an old
  `auth_time` is not; a re-authentication sends `prompt=login` and `max_age=0` and counts only with a new `auth_time`.
- `./moq test framework --spec RecentAuth,ChatKeys,ChatKeyBackup`: each guarded action refused with the same parameters
  after an internal login or an account switch and allowed after `reauthenticate#User` or a password login; the second
  factor's code, a wrong one counted; a code sent only after the password, not twice at once; the age.
- `./moq test framework --spec CredentialGuards,AdminSessions`: a stale administrator refused another account's codes,
  password, email and credential revoke, each allowed after `reauthenticate#User`; the owner's own features unchanged.
- `./moq test tools --spec SnapshotRecentAuth`: a snapshot's upload and import refused by each way to start them, with
  nothing stored or started, then allowed; its download refused without the sign-in or the permission, then sent;
  `SnapshotJobChange` (tools): each way of writing its job, refused with nothing written and then taken, and what another job
  runs, but not the rest of it. `cargo test -p moqui-core --lib recent_auth`: a scheduled import not asked, which jobs ask, a tool that is opened, a
  rule's grant, and a long upload.
- `./moq test framework --spec RecentAuthOperations`: an export, a backup, the SQL Runner, a component's load, a grant,
  a setting and a row filter, each refused and then done, and two rules over the sources of every loaded component: a page that
  sends what asks says so (`RecentAuthPages.js`), and one that asks has the terminal's form; `cargo test -p moqui-devkit --lib conf_edit` a conf save, `cargo
  test -p moqui-host --lib term::access` the command line, host and thread terminals; `moqui test-client framework --proofs --serve`
  two of them over HTTP (V7).
  `./moq test tools --spec SqlTui,ConfView`: the terminal's SQL page and conf form.
  `moqui test-client webroot --offline --spec moqui-html`: both browser modes ask before a file is sent and before a link is
  followed, and a page's own request asks and is sent once more.

- `cargo test -p moqui-llm --lib approval`: who approves an act that asks, by each way to decide; `cargo test -p dev-aide
  --lib a_change_set_with_conf`: which change sets do.
- `./moq test mr-mantle --spec AccountingPaymentRunControls,PayRuns,PayObligations,PayInputs,PayrollServices,PayrollAdjustments,PaymentMethodServices,AccountingCustomerFinance`:
  money, each refused and then done, with what is not asked; `./moq test mr-boss --spec
  AccountingPaymentRuns,AccountingBanking,PeoplePayInputs,Notifications,Contacts,ContactsDuplicates` and `./moq test mr-marble
  --spec PaymentMethodForm,PartyDuplicates,MyAccountNotifications` their pages.

**Not checked live:** a real SSO provider's `prompt=login`, `max_age` and `auth_time`.
