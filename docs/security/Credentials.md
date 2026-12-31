# Credentials

The life of every credential MR Moqui gives, takes or keeps: how it is made and shown, how it is stored, how long it
lives, who ends it and what is left. It is for operators and reviewers. Change it with the code: a new credential gets a
row here in the same commit.

What stands elsewhere is not repeated: how each one signs in, with its second factor and its limit on tries, is in
[Sign-in pathways](Sign-In-Pathways.md); the server's own keys are in the [key policy](Key-Policy.md); what is written
of each use is in [Logs](Logs.md); the actions that ask for a new sign-in are in [Recent sign-in](Recent-Auth.md); what
to do after a breach is in [Incident response](Incident-Response.md).

Contents: [what holds for every row](#what-holds-for-every-row) ·
[people and their devices](#people-and-their-devices) · [links and codes](#links-and-codes-given-to-someone) ·
[machines and connections](#machines-and-connections) · [ending access](#ending-access)

## What counts as a credential

A credential is a value that lets its holder sign in, act as someone or open something. There are three kinds:

- one of a **person** or a person's device: a password, a session, a key;
- a **link or code** given to someone who may have no account, which opens one thing;
- one of a **machine**, in both directions: a token with which a program calls this server, and a key this server keeps
  to call another service.

The keys with which the server signs and encrypts for itself are not here; Key policy has them. A row below says so
where a credential is signed with one of them and stored nowhere.

## What holds for every row

- **Made.** The random part comes from the operating system. "n characters" are letters, digits, `-` and `_`, 6 bits
  each, unless the row says otherwise.
- **Stored.** A **digest** is a SHA-256 hash: the server recognizes the value and cannot show it again. **Argon2id** is
  for what a person chooses and for printed codes. An **encrypted field** is for what the server has to read back:
  AES-256-GCM under a key that is not in the database ([encrypted fields](Attack-Surface-Data.md#encrypted-fields)).
- **Shown.** "Once" means in the answer that makes it. No page or list shows it after that.
- **The account.** Every way to sign in passes one gate, which refuses an account that is disabled for good or past its
  end date (**closed**, in the rows below) and one that is only for a shared display. The lock after failed passwords stops passwords and codes only: a key, an app
  password, an SSH key, a phone and an open session go on. A phone is refused only while the account is closed.
- **Recent sign-in** means that the person signed in, or confirmed who they are, in the last five minutes.
- **Ended** means refused at its next use, on every member of a cluster: the row is read again at each use. A web
  session is ended on the other members by a message between them. An open connection or socket is asked again each
  minute.
- **What remains.** Where a row says nothing else, the ended row stays with its dates as the record. It holds a digest
  or nothing, and opens nothing.
- **Told.** The owner of an account is told, in the application and by mail, of a new password, address, factor, key or
  app password, whoever made it, and reminded of a password, printed codes, an access token, an SSH key and a program's key
  for one service 30, 7 and 1 days before they end ([Account-Notices](Account-Notices.md)).
- **Logged.** No value is written to a log, and a failed one is never repeated in a message. The one exception is the
  first administrator's setup secret, which is in the startup log by design.

**After a restore** the database is as it was at the backup. A credential ended since then is good again until its own
end date, an account closed since is open again, and an old password is the password again; a credential made since is
unknown. What lives minutes, as a web session without use does, is mostly over by itself. So before a restored server is
opened, run `moqui operator end-links` ([Ending access](#ending-access)), which also works with the server stopped, with
`--keys`, `--apps` and `--phones` when keys may have been ended since the backup. Then close the accounts closed since,
and end by hand what the command names as left.

**A copy of the database** with the same seal, such as a test system made from production, takes the credentials of the
original, and signs in at the outside services as the original does. Before the copy's server first starts, run `moqui
operator end-links --keys --apps --phones --agents --jobs --reason TEXT` on it, and take the outside services' keys out
of it before it reaches a network. Without the seal the encrypted fields do not open. A
**backup** holds the fields as they are stored and no key, and a credential ended today is still in yesterday's backup.

## People and their devices

| Credential, and who has it | Made and shown | Stored | Lives | Ended by | What remains |
| --- | --- | --- | --- | --- | --- |
| **Account password**: its owner | By the owner, or by an administrator with `ADMIN_PASSWORD` and a recent sign-in, which `password@admin-reset-only` ends (they then only have a reset mailed). At least 8 characters, [screened](Sign-In-Pathways.md#what-a-new-password-may-not-be). Never shown | Argon2id. A hash of an older kind is made anew at the next sign-in | 104 weeks (`password@change-weeks`, 0 for no end) | A change, which ends more than the password: see [Ending access](#ending-access) | The hashes of the last 5 (`@history-limit`), which a new password may not repeat |
| **Reset password**: who reads the account's mailbox | Anyone who names the account can ask, within a limit. 22 characters, in one mail that is not kept; the answer is the same for an unknown name | Argon2id | 48 hours (`@email-expire-hours`); a request by someone else does not end the one the owner has. Good only to set a new password, with the second factor where one is owed | Any change of the password ends them all, as does a changed address, the closing of the account and the end of its access | Nothing: those out of date are deleted at the next request |
| **Authenticator app**: its owner | By the owner or an administrator, after a recent sign-in. 160 bits, shown until the first right code confirms it | Encrypted field | No end date unless one is given. Each code once, about 90 seconds | Owner or administrator, after a recent sign-in | The ended row |
| **Printed codes**: their owner | Six of 8 digits, after a recent sign-in; shown once | Argon2id | A year, each code once | A new list ends the earlier one | Used rows |
| **Sent code**: who reads the mail or phone | 6 digits, within the account's limits (`login@sent-codes-per-hour`, `@reauth-email-codes-per-hour`); the message is not kept | Digest | 10 minutes, once, only in the sign-in that asked for it | A newer code of the same factor; the end of the factor | Used rows |
| **Web session**: a browser | At the first request: an id and a token of 160 bits each. The id goes to the browser alone (`__Host-moqui.session`, HttpOnly), the token to the session's pages. A new id at each sign-in, confirmation and sign-out | The row, with id and token. The cookie also carries a signature whose key is not in the database, so a row makes no cookie | 60 minutes without use. A limit from the sign-in and a number for each account can be set ([Session limits](../Run-Deploy.md#session-limits)) | Sign-out, which ends the account's other browser sessions too; the owner in "Where you are signed in"; an administrator; a password change | Idle rows go within a minute; the visit stays, as the record |
| **Proof of a recent sign-in**, and the step between password and code | By the server, when a person proves who they are | In the session; for an installed app beside its key | 5 minutes; that it opened the SQL Runner or the command line, an hour after the last use of it ([Recent sign-in](Recent-Auth.md#administrators-tools)); the step between, 10 minutes and only while the password is the same | The end of the session, or another user in it | Nothing |
| **Login as**: an administrator | With `ADMIN_LOGIN_AS` and a recent sign-in, never for an account with access the administrator lacks. No credential of the user is made or seen: the administrator's session becomes the user's | The administrator's session | As that session, from the administrator's own sign-in. It never counts as a recent sign-in of the user | As the session | A line in the log |
| **Device key**: an installed app or terminal client | After a sign-in in the app; 40 characters, once, to the app. A computer keeps it in the system's key store, or, where that does not answer, in a file of its user, and the app says so. A phone seals it with a key that never leaves it, outside backups and transfers | Digest | 90 days (`login-key@device-expire-hours`), or the session's absolute limit when that is set. The app renews it in its last third; the key it replaces ends within 10 minutes | The owner in the device list; an administrator; sign-out in the app, tried again while the server cannot be reached. Uninstalling tells the server nothing: end the device in the list, as also the key of the desktop tools for the app's own node | The ended row, until the account's next key is made |
| **Login key**: a program of the user | By the signed-in user's client; 40 characters, once | Digest | 144 hours (`login-key@expire-hours`) | Owner, administrator, or its own sign-out | As the device key |
| **Access token**: Git over HTTP and its REST | By its user after a recent sign-in; 40 characters, once | Digest | 90 days, at most 366 | Owner or administrator | As the device key |
| **Scoped key**: a client for one service (gateway, Git, tasks, terminal) | By a session after a recent sign-in, or by an app with its device key; for another account with `ADMIN_LOGIN_AS`. 40 characters, once | Digest, with its scope | 90 days; not renewed | Owner in the device list, administrator, or its holder | As the device key |
| **App password**: a program that asks for a name and password | By its user after a recent sign-in, for one of drives and calendars, contacts, SFTP drives, Git, XMPP, or AI services. 28 letters and digits (138 bits), once | Digest; for XMPP also SCRAM verifiers | No end date. One made for a device ends with the device's key | Owner or administrator: at once, on an open SSH or XMPP connection within a minute | The ended row, with the date of its last use |
| **SSH key**, and an open SSH connection | The public key by its user after a recent sign-in; one that any account has is refused | Public key and fingerprint | No end date unless one is given | Owner or administrator. The connection closes within a minute of the end of its key, app password, or account. One signed in by the account's password closes when that is changed or the account's access is ended | The ended row |
| **Open socket**: notifications, terminal, Dev AIDE | With the session or key of the page | Memory | As long as its session or key, asked again each minute. The programs of a terminal that is kept with no window end soon after the account is closed | With them | Nothing |
| **Terminal ticket and session token** | The ticket once, to the page of a user who confirmed password and code. The token in the environment of a program inside a terminal session | Ticket: memory. Token: signed, not stored | Ticket 5 minutes, for that user. Token while that session runs, and only from the same machine | By time; with the session | Nothing |
| **Sign-in at a provider, under way** | By the server: state, nonce and PKCE verifier, to the provider in the redirect | In the session, with the provider's ID token for the sign-out there | Until the answer, taken once, in the same session | A new start; the end of the session. A disabled provider is refused at both ends | Nothing |
| **Installed app's sign-in code** | After the person's sign-in and confirmation in the browser; 43 characters, once, to the app's registered address | Digest | 60 seconds, once, with the app's own verifier; the sign-in that waits for it 15 minutes | Its use | Deleted when the next one is made |
| **Presenter's key**: a browser the server runs to show a page | By the server, for the profile's user; 40 characters, to that browser | Digest | 60 seconds, once; no other sign-in takes it | Its use | Nothing: the row is deleted at its use |
| **First administrator's setup secret**: who reads the startup log | At a start with no account, while `initial-admin-enabled` is on (it ships off); 28 letters and digits, or the conf's value, which is not logged | Memory | Until the first account exists or the process ends | The first account | The line in the log |
| **Shared device**: a kiosk, scanner or display ([Shared devices](Shared-Devices.md)) | A holder of `ADMIN_ACCESS_MANAGE` registers it for a display account. The code, 20 letters and digits, once to that administrator; the credential, 43 characters, only to the device's browser | Digests | Code 15 minutes, once. Credential to the registration's end (at most 730 days) and its idle limit (7 days). It is replaced each day, the one before good for 10 minutes; an older one stops the device | An administrator; the end of its display account | The ended row and its audit rows |
| **Push registration**: a browser's or an app's | By the signed-in page or app, at most 10 browsers for a user | The address, and its secret in an encrypted field | A browser's until its session is ended; one whose session only ran out of time stays, so notices go on. An app's as long as its device key | Sign-out, or whatever ends the session or the key; a closed account | One its push service refuses is disabled |
| **Chat keys of a device** ([Chat keys](../interfaces/Chat-Keys.md)) | In the browser or app; the server gets public halves only | Public | While the device is used; an unused automatic one goes by a daily job | Owner, after a recent sign-in for a device that holds keys | They sign nobody in |
| **SIP phone**: a desk or soft phone | By a user for themselves, at most 10, or by a voice administrator; a password of 22 characters, once | Digest verifiers in encrypted fields, MD5 only for a phone set up as `legacy` | No end date. Refused while the account is closed | Owner or voice administrator: a new password, or removal, ends its registrations and calls. A change of the account's password leaves it | The row, without verifiers |
| **XMPP client**: FAST token, push registration | Token: to a client after its app password signed in. Registration: by the client, at most 50 | Encrypted fields | Token 14 days, replaced as it is used; it ends with its app password. A registration until the client takes it back; it says only that something waits | With the app password; by the client | Old tokens go daily |
| **Linked mesh radio** ([Chat mesh](../interfaces/Chat-Mesh.md#a-persons-radio)) | By a code of 8 digits, shown once after a recent sign-in and sent from the radio | The code as a digest; the radio's public key | Code 15 minutes, once. The link has no end date; it is refused while the account is closed | Unlink, by the person or a chat bridge administrator; the services and password changes in [Ending access](#ending-access). A sign-out leaves it | The ended row |
| **Radio command key**: the app that asked for it | By the server for an app with its device key and a strong sign-in in the last hour; 32 bytes, once | Encrypted field | No end date | A new key; the end of the link; the end of the device whose app made it | Nothing that is read |
| **PASS registration**: who reads the mailbox | By a visitor of a public site; 64 characters, in one mail that is not kept | Digest | 1 hour, once | Asking again | Deleted hourly |
| **PASS sign-in**: the site's server, never the browser | By a sign-in on the site: a delegation of 64 characters. By way of a provider first a hand-off with a code of 64 characters | Digest | Delegation 15 minutes from its last use, 12 hours from the sign-in, or less by the session's absolute limit. Hand-off 10 minutes, its code 60 seconds | Sign-out; the person's account page; a changed password, an ended visit or a closed account, at the next use | Deleted hourly |
| **Staff invitation** `/i/` | By an administrator, for the organizations and groups they may give; 43 characters, in a mail that is not kept, or once to the inviter where no mail server is set | Digest | 7 days (1 to 30), once, by the account with the invited address or a new one. The inviter's rights are asked again when it is accepted | An administrator; sending it again; the closing or the end of the access of the account with that address | The row, as history |
| **Household invitation** `/h/` | By who adds people to a household (guests: who invites guests), and by who runs the server for the first organizer of a new one, after a recent sign-in; 43 characters, in a mail that is not kept, or shown with its QR code to who invites | Digest | 7 days, a child's 1, once, by the account signed in or a new one that it makes. What it gives is asked of who invited again when it is accepted; a child whose sign-in another household keeps waits for an organizer there | Who adds people there; a new link, which ends the one before; the closing or the end of the access of the inviter's account, or of the account with that address | The row, as history |
| **Vault keys** ([Vaults](Vaults.md)): a personal key, a membership, a recovery share | In the person's client. The server gets public halves and wraps it cannot open; the recovery code is shown once, there | Ciphertext | No end date | Personal key: its owner makes a new one. Membership: a manager removes the member, which makes a new vault key. Recovery key: a new one, after each use | Replaced personal keys, to check older signatures |
| **Vault device memory, delivery, recovery session** | By the person's app; by a sender for one recipient; by a holder of a recovery share | The memory's half in an encrypted field, the other half on the device; the others sealed to one key | Memory 8 hours, at most 24. Recovery session one day. A delivery has no end date | Memory: Lock, sign-out, a new personal key. Session: its holder or any member | A filed delivery, still sealed |

What a browser keeps by itself is the pages' settings, sealed drafts, unsent messages and [changes that wait](../ui/Qvt-Client.md#changes-that-wait), the chat's keys and the queue of the
[player](../ui/Qvt-Client.md#the-player) (ids, titles and paths, sealed as drafts are; the current id and place beside it in the clear): no password, login key or session id beside the cookie.
Signing out clears the queue, the drafts, the unsent messages and the changes, and asks first when there are some of the last three.

## Links and codes given to someone

The address of a link is the credential: who receives it can use it, so send it as you would a key. Unless its row says
otherwise, the server keeps the digest of the random part with the record, and the link is given in the answer that made
it or in a mail. A link opens its one thing and signs nobody in, and what it opens is read again at each use.

| Credential, and who has it | Made and shown | Stored | Lives | Ended by | What remains |
| --- | --- | --- | --- | --- | --- |
| **File or folder link** `/s/` | By a manager of the drive, to view, edit or drop files at one path; 32 characters, once. A password can be added | Digest; the password as Argon2id | No end date unless one is given. The right password opens it for an hour at a time | Its maker or a manager of the drive. It also stops when its maker no longer manages the drive. A closed account's links go on until an administrator ends them (`end#AccountFileLinks`) | The ended row, with its openings |
| **Published calendar** `/cal/` | By a manager of the calendar, one for a calendar; 40 characters. BOSS's Settings, Calendars makes it for the calendar's owner alone (for an organization's calendar, whoever manages it), shows it again to them only, and leaves it out of messages, logs and agents' renders; the service's answer gives it to any manager. A password can be added | Encrypted field; the password as Argon2id | No end date unless one is given | Any manager, or a new link in its place; the deletion of the calendar | The ended row |
| **Room invite link** `/join/` | By a moderator, or a member of a public room; 32 characters, shown again to its maker and the moderators; at most 20 in force for a room | Digest, and an encrypted field to show it again | 7 days, at most 30, or no end when that is chosen; a number of uses can be set. Only for signed-in people | Its maker or a moderator; the archiving of the room. It stops when its maker may no longer make it or is closed. Who joined stays a member | The ended row, with its uses |
| **Call link** `/call/`, and a **guest's credential** | The link by a signed-in user; 32 characters, once. The credential by the server for each guest; 40 characters, once, to the guest's page | Digests | Link 7 days, at most 90. Guest 4 hours, one call | The link's owner, which sends its guests out; the closing of the owner's account. A guest: leaving, or being removed | Ended rows, with the call |
| **Relay credential** for a call's media ([TURN](../interfaces/TURN.md)) | By the server for someone admitted to a call, or an XMPP client | Signed, not stored | 4 hours (`media-server/turn-server@credential-hours`). It relays media and opens no data | By time, or a new `@auth-secret` for all of them | Nothing |
| **Voicemail PIN**: the box's user | By the user; 6 to 12 digits (`voicemail@pin-min-digits`), never a run or one digit repeated | Argon2id | No end date. After wrong ones the box is closed to a PIN for a while | A new PIN, or clearing it | Nothing |
| **Chat file address** `/xmpp-upload/` | To every reader of a message with a file, over XMPP; 32 characters or a signature of 40 | Digest | One upload within an hour; then as long as the file, for whoever has the address, as the protocol defines it | The deletion of the message or file. An upload no message has goes after a day | Nothing |
| **File address for a phone network** `/channels/` | By the server for each file sent as a text message | Signed, not stored | 60 minutes (`channels@media-minutes`) | By time; the deletion of the file | Nothing |
| **Location link** `/location/` | By the owner of a share, one for a share; the secret stands after the `#`, so no request carries it in its address | Digest | As the share: 24 hours (`location@max-share-hours`) unless ongoing shares are allowed | The owner; the end of the share | Deleted 30 days after the share ends |
| **Portal link**: a customer's or supplier's, for one invoice, order, quote, request, return, case, survey or reservation | By a user with the record's permission, or by the server for a mail; 48 characters | Digest | 60 days, at most 366. An order's and a reservation's 366, a case's feedback 14. A record that is closed, cancelled or moved to another party no longer opens | A user with the record's permission. Some kinds keep one link, which a new one replaces: payment, queue, feedback and sales quote. It is the organization's, so it stays when the user who made it leaves | The ended row: who made and ended it |
| **Order change code**: who reads the order's mailbox | By the server when an order link asks; 8 digits, to the order's own address only | Digest | 15 minutes, once, within a limit on tries, only with that link | A newer code | The ended row |
| **Download address** | By the server for one file of an order | Digest | 10 minutes. The order's right to the file and its count are read again | A refund or return, with the right | The ended row |
| **Portal invitation**: a contact's, a mailing list's, a site member's | By a user with the app's permission, the list's owner or the site's owner; 64 characters, once | Digest, of the address too | 14 days; a site member's 7 unless another date is given. Once, for an account whose verified address is the invited one | The site's owner or an operator; a site member's as a staff invitation | Removed as the site's retention says |
| **A contact's portal access**: a signed-in person, for one customer or supplier | By a redeemed invitation | A plain row, no secret | While the relationship lasts | A user who may invite contacts (`end#Contact`), which ends the links the contact made too; the end of the relationship; a closed account | The ended row |
| **Payment return key** | By the server for one payment; 40 characters, to the payment provider in the return address | Digest | While the payment is open, and a day after. It shows the payment's state only | By time | The payment's record |
| **Shopping cart** | By the server at a visitor's first item; 48 characters, kept in the web session | Digest | 30 days for a guest, 90 for an account, from the last use; a new one at sign-in and sign-out | The order; a merge into the account's cart | The ended row |
| **Cart recovery link** | In a recovery mail; 48 characters | Digest | The store's recovery window, once, only for the signed-in customer | A newer mail | With the cart |
| **Mail preferences**: unsubscribe link `/u/`, confirmation of a subscription, a store's or a list's | One in each mail; 22 to 64 characters. A masked address is shown | Digest; the code that confirms leaving a list is kept as it is | Unsubscribe a year, or the list's own days; a subscription 7 days; a store's confirmation 60 days; leaving 14 days | By time. An unsubscribe link has to work for as long as its mail is kept, so nobody ends one early | The consent it changed |
| **Mail tracking**: a tracked link, the picture that marks a mail as opened | In the mail, for who allows it | Digest; the picture's address is signed and not stored | 90 days; the picture 365. They open nothing | By time | By the site's retention |
| **Forum mail**: opt-out link, reply address, link to a held message | In the mail; 32 or 64 characters | Digests | 365 days; 90; 30. A reply counts only from the member's own proven address, a held message only for the sender's account | By time; the member's right to post is asked at each use | Opt-outs go by a job |
| **Request form** `/r/` | By a user who may change the project; 32 characters, shown again in its settings | As it is, since it only lets someone file a request | No end date | A new link; turning it off; the closing of the project | Nothing |
| **Second factor recovery**: its code, and the links in its mails ([Factor-Recovery](Factor-Recovery.md)) | For an account that lost its second factor. The code by an administrator who verified the person, or by the server after a customer's wait: 16 digits, once. The link that starts a customer's by a mail to the account's address, and the Cancel link in each notice: 64 characters | The code as Argon2id; the links as digests, and the Cancel link's token until the recovery ends, as each notice repeats it | The code an hour from an administrator (`factor-recovery@staff-code-minutes`), a day when it was mailed; it works beside the password only, and makes one new factor. The first link 7 days | Its use; the Cancel link; an administrator; a right code of the old factor; a new password or address | The record, with who asked and how it ended, and no code or link |
| **Theme preview, article rating** | By the server, for one theme draft or one page view | Digest | 20 minutes; an hour | By time; the maker's rights are asked at each use | The rating |
| **Ticket entry code** | By the server; 24 characters from a secret of the event, shown again on the reservation and in its mail | Digest; the event's secret in an encrypted field | From a day before the event to 12 hours after, one entry | A reissue or correction; the cancellation of the reservation | With the registration |
| **Kiosk badge and PIN**: a worker | The badge by an HR editor: 20 digits, printed once within 15 minutes. The PIN by the worker: 4 to 8 digits | Digest; the PIN as Argon2id | No end date, only at the employer's registered devices. Wrong PINs lock it, for longer each time | HR; a new badge; the end of the employment | The ended row; attempts 90 days |
| **Promotion and gift card codes** | By a store's staff, who see them again | Promotion as it is; gift card in an encrypted field | A promotion by its dates and limits. No payment takes a gift card's code yet | The store's staff | With the orders |

## Machines and connections

### Programs and servers that call this one

| Credential, and who has it | Made and shown | Stored | Lives | Ended by | What remains |
| --- | --- | --- | --- | --- | --- |
| **MCP client's connection** ([MCP](../ai/MCP.md)): a code, a refresh token and an access token | By the user on the consent page, after a recent sign-in and with the permissions to use agents over MCP; 40 to 48 characters each, to the client. A client registers by itself, holds no secret, and may only name an allowed redirect host | Digests | Code 60 seconds, once. Access token 60 minutes. The connection 30 days from the consent; a refresh replaces both tokens and does not move that end. Any refresh token but the current one ends the connection | The user in the device list; an agent administrator; whatever ends the account's login keys. A closed account is refused | Ended rows go hourly, after a day |
| **An MCP write that waits for approval**: the calling client | By the server for one call, one user and the same arguments | Signed, not stored | To the approval's end date; runs once | The approval's end | The approval |
| **Gateway client's key** ([Gateway](../ai/Gateway.md)) | By an agent administrator after a recent sign-in, `ADMIN_LOGIN_AS` too for another account: a login key for the gateway alone, once | Digest | As a scoped key: 90 days. A new key ends the one before | Turning the client off; whatever ends the login key | As a login key |
| **Turn token of an outside chat member** | By the server at each wake of the member's endpoint | Digest | 30 minutes (`mcp@turn-minutes`) and 3 replies in one conversation | The last reply; the end of the member | The ended row |
| **Runner pool token** ([Pipelines](../interfaces/Pipelines.md)) | By the pool's administrator, one for a pool; 32 random bytes, once | Digest | 7 days (`git-ci@pool-token-days`). It belongs to the pool, not to who made it | A new one, which can end the runners it made; the pool's administrator | With the pool |
| **Runner token**: a runner | At its registration; 32 random bytes | Digest | 90 days (`git-ci@runner-token-days`, 0 for no end); replaced at half that time | The pool's administrator, which stops its job too; the deletion of the pool | With the pool |
| **Job token; deployment fetch token** | By the server for one job, or for one deployment's target | Digest | While the job runs, or the deployment (at most 600 seconds). Reads one commit or branch | The end of the job or deployment | A digest that opens nothing |
| **LFS transfer token**: a Git client | By the server for one repository, reading or writing | Signed, not stored | An hour. The account and its right are asked at each request | By time; `rotate lfs-token --emergency` for all of them | Nothing |
| **Ingest key**: a program that sends to Monitor | By a user with `MONITOR_INGEST`, or for a managed instance; 32 random bytes, once; one for an app is marked for client events only | Digest | 90 days, at most 3650; an instance's 365. Refused when its account is closed or loses the permission | Its owner; the removal of the instance | The ended row |
| **Recovery action's callback token** | By the server for one action, to its adapter | Digest | While the action runs; good only together with an ingest key | The end of the action | With the action |
| **SQL run token** | By the server for one statement that writes, to the person who asked | Digest | 10 minutes, once, for the same text, database and person | Any use of it | With the database audit |
| **Agent's approval** | By an agent's run, for one tool and its arguments; no secret. Only the run's own user decides, in their own session | A plain row | To its end date; runs once | A decision; the end of the run | With the run |
| **Edge node**: a pairing code, then its link key ([edge nodes](Attack-Surface-Cluster-Edge.md)) | The code by an administrator; 12 characters of 32 kinds (60 bits), once. The key by the node itself | Digests; the private key on the node only | Code 60 minutes, at most 1440, once. The key has no end date | `revoke#EdgeClient` closes the link on every member | The ended row |
| **Managed instance**: a pairing code, then its link key ([the manager link](../Run-Deploy.md#the-manager-link)) | The code by an `INSTANCE_ADMIN` who approves for the environment, once. The key by the instance itself | Digests; the private key on the instance only | Code 15 minutes, once. The key has no end date | `revoke#InstanceLink`; the manager then unwraps no key for it | The row, without key or code |
| **Cluster member's key** | By hand, one pair for all members | The deployer's secret store | Its certificate's end | A new pair on every member. One member is not shut out alone | Nothing |
| **PASS client's secret**: a public site's server, for its calls to the authority | By hand, at both ends | The deployer's secret store; the authority may keep the digest alone | No end date | A new one at both ends | Nothing |
| **Vault lease** ([Vaults](Vaults.md)) | Asked for by a person for named items, and signed by an approver | Sealed to a key in one member's memory | The operation, at most 4 hours (`vault@lease-max-hours`), or until the server stops | The person who asked, an approver or manager of the vault, or a holder of `VAULT_ADMIN`, on any member | The ended row, with each use |
| **Machine access to a vault item** | Through an approved lease, for named operations | Sealed under a server key | No end date; it stays when the person who gave it leaves | `revoke#VaultMachineAccess`, which lists the items to change | The record of its uses |

A file's lock token, the server's own leases and the records that refuse a repeated signature open nothing, and are not
credentials.

### Keys this server keeps for other services

An administrator types these, or the other service gives them. They have one life:

- **Shown** never again: a page says only that there is one. The exception is System's page for the raw record of a
  message remote, which shows its stored values to a member of `ADMIN`.
- **Stored** in an encrypted field, or in the conf where the deployer sets it there
  ([secret inventory](Attack-Surface-Data.md#secret-inventory)). Where changes of the field are audited, the earlier
  value stays in the audit log, encrypted too.
- **Lives** with no end date here; the other service may have one. With a new address, user or client, give the key
  again, so it goes only where it was given for; for a mirror the change is refused without one.
- **Ended** in two places: delete or turn off the connection here, and end the key at the other service. No revoke
  command ends one. Except where the table says so, it does not depend on the account of the person who typed it.

| Key | Given by | What differs |
| --- | --- | --- |
| Message remotes, with payment and shipping services: password, private key, shared secrets | A holder of `ADMIN_CONNECTION_MANAGE` | Some also prove calls that come in: a signature with a time is good for five minutes, once |
| Sign-in providers: client secret, keystore passwords | The same, after a recent sign-in | A new client or endpoint turns the provider off until it is tested |
| Mail servers: passwords | The mailbox's owner or an administrator | The mailbox is read until it is turned off or deleted, also when its owner's account is closed |
| Mail by Google or Microsoft ([Mail OAuth](../interfaces/Mail-OAuth.md)): refresh and access token | The provider, after a sign-in there that is waited for 10 minutes | Signing the mailbox out deletes both, and asks the provider to end the grant where it takes such a call; Microsoft does not |
| Model servers, outside MCP servers and agents, endpoints of outside chat members | An administrator | - |
| Receiver of an A2A task's notifications | The caller of the task | 7 days. Dropped when the caller's key, account or permission has ended |
| Repository remotes and deployed components: access token | An administrator | Replace it with a new address, and clear it when the component is no longer used. The one-time token of a signed deploy is not stored |
| Push mirrors | Who may delete the repository | The mirror pauses when that person loses the right or their account is closed, until the key is given again |
| Webhooks | Who may delete the repository | Signs deliveries and is never sent. In Smithy it stops when that person loses the repository or their account is closed |
| CI secrets | A repository's or organization's administrator | Given to trusted runs only, each use recorded; deleted with the repository |
| Entity syncs and outside databases | A member of `ADMIN`; a holder of `DATABASE_EXTERNAL`, never on a production server | After a change or deletion no member uses the earlier connections to that database |
| Phone trunks; SMS and RCS providers; map services | Their administrators | A bridge's settings are typed as a whole. Turned off, it sends and takes nothing |
| A person's own chat bridge: GroupMe, iMessage, JMP, the phone's SIM | That person | Forgotten here when they disconnect it, and for JMP when their number is routed to someone else, texts through another bridge or is removed. While their account is closed, GroupMe, iMessage and a JMP account elsewhere are signed out and held, and go on when it is opened again. The secret in the address given to their iMessage server is made here and changes with the server's address |
| Monitor's scrape targets | A Monitor administrator, or the making of an instance | Deleted with the target |
| Import from GitHub | The person who imports | Deleted when the import ends, or when they may no longer import |
| Certificates by ACME | The server | The key is replaced at each renewal, and deleted when the name is removed; the certificate itself runs to its own end |
| Managed instances' passwords and keys | The making of the instance, or a person | In a vault, read through a lease, changed by a [rotation](../Run-Deploy.md#rotation) |
| [Dev AIDE](../tools/Dev-AIDE.md)'s keys for a server and for Git | A sign-in at that server, or an administrator | Removing the server ends them there too, or only here when it does not answer |

## Ending access

What each way of ending access does to each family. "Yes" is at once or, for an open connection, within a minute;
"refused" means that the credential stays and does not work, and would again if the account were opened; "-" means not
touched.

| Family | `revoke#OwnAccess` | `revoke#AccountAccess` | `revoke#AllAccess` | Account closed | Password changed | Device removed | Employment ended |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Web sessions, with browser notices and PASS sign-ins | Yes, this one too | Yes | Yes, but the one that asks | Yes, at the next request | Yes, but the one that changes it | - | Yes, when it takes effect now and they work for no other organization here |
| SSH connections signed in by the password | Yes | Yes | Yes, the caller's too | Yes | Yes | - | As the web sessions |
| Login and device keys, access tokens, scoped keys, MCP connections | Yes | Yes | Yes | Refused | When chosen; always when mailed or by an administrator | That device's keys, those its renewals replaced or gave it too, with its notices and location shares; keys for one service made on it go on and are named | - |
| App passwords, with XMPP tokens | Yes | Yes | Yes | Refused | As the keys | Those made for the device | - |
| Linked radios | Yes | Yes | Yes | Refused | As the keys | The command key its app made | - |
| SSH keys; SIP phones | - | Yes | Yes | Refused | - | - | - |
| Shared devices that open as the account | - | Yes | Yes, all devices | Refused | - | By an administrator | - |
| Ingest keys | - | Yes | Yes | Refused | - | - | - |
| Call links, with their guests | - | Yes | Yes | Refused | - | - | - |
| File links | - | Yes | Yes | - | - | - | - |
| An open recovery of a second factor, with its code and links | - | Cancelled | Cancelled | Cancelled | Cancelled | - | - |
| Chat invite links | - | Yes | Yes | Refused | - | - | - |
| What was mailed or handed out and not used yet: reset passwords, sign-in codes (sent for a second factor, or [made for a child](Sign-In-Pathways.md#a-sign-in-code-from-somebody-who-helps), which end with their maker's account too), registration links, app codes, staff, site and household invitations (also those to a household that its user made) | - | Yes | Yes | Yes; when an end date passes they are refused, but open invitations stay | The reset passwords | - | When the account is closed with it |
| Agents that run as the account | - | Paused | Paused | Refused | - | - | - |
| CI pool, runner and job tokens, a deployment's fetch token; service jobs | - | - | Yes; jobs paused | - | - | - | - |
| Pairing codes of edge nodes, instances and shared devices; one-use tokens of a sign-in between servers | - | - | Yes | - | - | - | - |
| Links to one record of an application (orders, quotes, invoices, returns, cases, surveys, reservations, a queue's form), with the codes, downloads and payment return keys made for one | - | - | Yes | - | - | - | - |
| Guest location links; file addresses over XMPP; published calendars; a project's request form; reply addresses of a forum; theme previews | - | - | Yes | - | - | - | - |
| Turn tokens of outside chat members; addresses for the updates of an A2A task | - | - | Yes | - | - | - | - |
| Unsubscribe links and mail preferences; ticket codes; edge and instance links | - | - | - | - | - | - | - |
| Push mirrors, webhooks, own chat bridges, shared devices set up for others | - | Named in the answer | - | Mirrors pause; own chat bridges are held | - | - | - |
| Kiosk badge | - | - | - | - | - | - | Yes |
| A contact's access to a customer or supplier | - | - | - | Refused | - | - | With the relationship |
| Passwords and second factors | - | - | - | Refused | The password, and mailed ones | - | - |

Who runs each, and what to do besides:

- **`revoke#OwnAccess`** is "sign out everywhere" in the account's own settings. After it, look at the SSH keys, phones
  and links in the account's own lists, which it leaves.
- **`revoke#AccountAccess`** is on Admin's page of a user, for a holder of `ADMIN_IDENTITY_MANAGE`; an account with
  access the administrator lacks is refused. `kindList` narrows it, and one credential can be named alone. It does not
  close the account. Decide on what its answer names as left.
- For one account (`revoke#OwnAccess`, `revoke#AccountAccess`) the rows of a family end in one transaction, so one that
  the database cannot write leaves the others of its family too; the answer names the family in `failedKinds`, and the other
  families end. Run it again once what the server log names is put right. (`revoke#AllAccess` ends rows in groups, and one
  by one where a group fails.)
- **`revoke#AllAccess`** is for an incident, a restore or a copy. It is run as a service, with `ADMIN_IDENTITY_MANAGE`
  and `ADMIN_IDENTITY_GLOBAL`, and names the jobs it paused. With `countOnly` it answers how many of each kind it would
  end and writes nothing. After it, follow [Incident response](Incident-Response.md):
  rotate the keys and end the keys at other services. What the applications gave out is ended by a rule of each component on
  `end#ComponentLinks`, an internal service: a component with links of its own adds one, with
  `org/moqui/admin/GivenLinks.js`.
- **`moqui operator end-links`** does the same on the server's own machine, with no sign-in: for the operators who
  may use its [operator socket](../Run-Deploy.md#sealed-start), or, with the server stopped, for the user who owns the
  runtime's files. With no option it ends the sessions, the sign-ins on PASS sites, the open replacements of a lost
  second factor and what was handed out: file, chat and call links, codes, invitations, links to one record, the other links and the tokens of outside agents. `--keys` adds login and device keys, SSH keys, ingest keys and CI tokens;
  `--apps` app passwords and XMPP tokens; `--phones` phones, radios and shared devices; `--agents` and `--jobs` pause
  those. `--dry-run` counts and changes no record. `--reason` is required and is kept with the run. It prints what it
  leaves, with the option for each kind that was not asked for. A kind that fails is named, the others go on, and the command ends with exit status 1.
- **An account closed.** Admin's Disable first ends the sessions, keys, app passwords, SSH keys, phones, radios, shared
  devices, PASS sign-ins and agents, then closes the account; opening it again brings none of them back. An end date
  alone ends no row: from that date all are refused. File links go on until `end#AccountFileLinks`. The person's own chat
  bridges (GroupMe, iMessage, a JMP account elsewhere) are held, not ended: they are signed out within about a minute,
  with what they sign in with kept, and go on by themselves when the account is opened again.
- **A password changed** ends the reset passwords too. SSH keys and phones stay, and so does the device key the change was made with.
- **A second factor recovered** ([Factor-Recovery](Factor-Recovery.md)) ends the account's sessions, login keys, app
  passwords, linked radios and PASS sign-ins, and the open SSH connections that were signed in by its password. SSH keys
  and phones stay.
- **A device removed** from the device list ends its key and what was made with it. For a shared device it is
  `revoke#Device`, in Admin.
- **Employment ended** in People ends the person's relationships to the employer, and, when they work for no other
  organization here, their group memberships. An operator with a recent sign-in does that part, or is told that it
  waits. Where the account is not closed with it, its keys stay: close the account in Admin as well.

All three services ask for a recent sign-in, end each kind by itself, and name a kind that failed in `failedKinds`: run
them again for it. `revoke#AllAccess` and the command end the rows of a kind in groups, each in a transaction of its own,
and a group that fails row by row: only a row that cannot be written stays, and the log names what was wrong with it. When
the audit row cannot be written, `failedKinds` names it too, as `auditRow`, and the counts are in the answer and the log.

The run of the last two is on the audit log with its counts and reason, and on the security event log with its counts,
with no link or code in either.

**Ended one by one**, by no command above: the account's vault memberships, which a manager of each vault removes,
voicemail PINs, edge and instance links, machine access to vaults, the secrets with which other systems call this
server (message remotes, bridges, webhooks, PASS clients), and every key this server
keeps for another service. Unsubscribe links stay on purpose, since mail that was sent must go on working, and ticket
codes, whose holders paid for them. An address that is signed and stored nowhere ends by itself within hours, or with a
rotation of its key.
