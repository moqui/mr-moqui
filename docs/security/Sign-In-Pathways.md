# Sign-in pathways

Every way a request, a connection or a job gets an identity in MR Moqui and its applications, with what it proves, whether
the account's second factor is asked, what limits tries, and what turns it on (OWASP ASVS 5.0.0, 6.1.3). Change it with the
code: a new pathway gets a row here in the same commit. How long each credential lives and how it is ended is in
[Credentials](Credentials.md).

What each must hold:

- **A person's password** is never enough where the account has a second factor: a pathway asks for the factor, or refuses
  the password. It counts toward the account's lock.
- **A credential made after a sign-in** (a key, an app password, a token, a registered device) stands for that sign-in, so
  it asks for no factor again. It is random, kept as a hash or checked by signature, revocable by itself, and limited to
  its scope where it has one.
- **A machine or a guest** gets no user account by its pathway: a machine is held to its own row, a guest to what the link
  opens.

"Count" is the account's failure count and lock (`user-facade/login@max-failures`, `@disable-minutes`). "Web limits" are the per-client `login`
rate limit and the `auth-failure` ban, which work where [web protection](Attack-Surface-Web.md#web-protection) is on; "ban"
alone means that a refusal is noted for it. "None" under second factor means the credential skips it by rule
(`signin_core.rs` `FACTOR_RULES`).

| Pathway | What is proved | Second factor | Limit on tries | Turned on or off | Code |
| --- | --- | --- | --- | --- | --- |
| **Ends in a signed-in user, web** | | | | | |
| Login form | password | asked when the account has one | count; web limits | always on | `Login.xml` login; `login.rs` |
| `/rest/login` with sendOtp, verifyOtp | password | asked | count; web limits | always on | `screen/dispatch.rs` |
| SecondFactor page | password step in this session | this is it | count; web limits | when a factor is required | `SecondFactor.xml`; `factor.rs` |
| Recovery of a lost factor, web and PASS | password in this session, and a one-time code an administrator gave or the mailbox received after a wait | replaced: its first code finishes the sign-in ([Factor-Recovery](Factor-Recovery.md)) | count; web limits | always for staff; `factor-recovery@customer-enabled` | `FactorRecovery.js`; `login.rs` |
| HTTP Basic, `authUsername` | password | left signed out when one is owed | count; ban | always on | `screen/mod.rs` `authenticate` |
| Login changePassword | old or reset password, or a sign-in code; then signed in with the new one | asked | count | always on | `Login.xml` |
| Sign-in code made for a child, on the two pages that change a password | sixteen digits that an organizer of the child's household had made, once, for 15 minutes; they set a new password and sign nobody in ([below](#a-sign-in-code-from-somebody-who-helps)) | asked | count | `password@sign-in-codes`, off; an application with households turns it on | `SignInCode.js`; `login.rs` `reset_proof`; mr-mantle `HouseholdSignIn.js` |
| `api_key`, `login_key` header, scope `account` | key (hash, expiry); one with no scope is refused | none | ban | per key; 144 h by default | `login.rs` |
| Device key | key made after a sign-in | at its making | ban | per device; 2160 h, renewed | `login.rs`; `user_keys.rs` |
| Scoped key (Git, tasks, gateway) | key, on its declared paths, one request | none | ban | per key | `login.rs`; `key-scope` in `.rest.xml` |
| SSO, OIDC and OAuth 2 | provider's answer, state, nonce, PKCE | left to the provider; OIDC: what the provider says of it, when the AuthFlow requires it ([below](#how-strong-a-sign-in-at-a-provider-was)) | none here | per AuthFlow | `moqui-host/src/sso.rs`; `/sso` |
| SSO, SAML | refused in this port | not applicable | not applicable | not available | `moqui-host/src/sso.rs` |
| Installed app's SSO | provider sign-in, challenge, confirmation, code once | as SSO | code once, 15 minutes | `app-redirect-uris` and an AuthFlow | `service/sso_app.rs` |
| First administrator | loopback or setup secret, no administrator yet | none | once | `initial-admin-enabled`, off | `user/setup.rs` |
| Login as, Tools and BOSS | administrator's session, `ADMIN_LOGIN_AS`, recent sign-in | the administrator's | not applicable | permission | `UserAccountDetail.xml`; BOSS `UserDetail.xml` |
| Presenter window | one-time key, 60 s | none | once | presenter use | `moqui-host` `presenter/services.rs` |
| **Confirms a user, no new sign-in** | | | | | |
| ReAuth | password, then code; or provider | asked | count; web limits on the password | always on | `ReAuth.xml`; `recent_auth.rs` |
| ChangePassword page | old or reset password, or a sign-in code | asked | count; web limits | always on | `ChangePassword.xml` |
| **Shared device** | | | | | |
| Registration and `moqui.device` cookie | registration code once, then device credential | none; a display account | code once; each refusal counts for the ban | per registered device | `user/device.rs`; `/Device` |
| **PASS** | | | | | |
| Account sign-in and registration | password; or a verified address | asked | count; web limits | per site | mr-pass `Facade.js`; `public/Account.js` |
| Delegation and SSO handoff | delegation digest with the client; one-time handoff | at the sign-in it came from | client failures counted | per client | `Account.js`; `PassAuthority.js` |
| **SSH and terminal** | | | | | |
| Password | account password | refused when one is owed | count | `ssh-server`, on, port 2222 | `ssh/server.rs` |
| App password, "ssh" scope | app password; drives only | none | SSH's own per-address failures | per app password | `ssh/server.rs` |
| Public key | key signature | none | SSH's own per-address failures | per key; Git over SSH on a connection signed in by password only with `git-password-auth`, off | `ssh/server.rs` |
| Sign-in dialog | password | asked | count | with SSH | `ssh/server.rs`; `tui.rs` |
| Terminal client link, `/termws` | device key; random ticket of 300 s | at the key's making | ban for the key | terminal settings | `tui.rs`; `termws.rs` |
| **Other protocols** | | | | | |
| Git over HTTP | access token, app password or password | password refused when one is owed; others none | count for the password; ban | `git-server`, on | `moqui-git/src/server/mod.rs` |
| Git LFS | HMAC token, 1 h, from a Git sign-in | at that sign-in | not applicable | with Git | `moqui-git` `lfs.rs` |
| Smithy API | access token, Git scope | none | ban | with mr-pass | `SmithyApi.js` |
| DAV and CardDAV | app password; account password if allowed | password refused when one is owed | count for the password | `account-password`, off | `moqui-dav`, login |
| XMPP | app password (SCRAM, PLAIN) or FAST token | none | failed sign-ins by source, across nodes | `xmpp-server`, off | `moqui-xmpp`; `xmpp/mod.rs` |
| SIP phone | digest of the device's own secret | none | per source and device | per SIP device | `SipDevices.js` checkDigest; `moqui-sip` |
| LLM gateway | app password "ai", or key with gateway scope | none | ban | gateway setting and a client | `gateway/mod.rs` |
| A2A | key, or app password "ai" | none | ban | conf, off | `a2a/mod.rs` |
| MCP | access key from OAuth, or a login key | at the consent's sign-in | code once, 60 s | `server-enabled`, `oauth-enabled`, off | `mcp/oauth/` |
| **Machines, no user account of a person** | | | | | |
| `/rest/sm` | the remote's stored verifier (login, HMAC, URL token) | not applicable | peer failures counted | per SystemMessageRemote | `system_sync/message.rs` |
| PASS client | client secret | not applicable | peer failures counted | per client | `PassApi.js`; gRPC transport |
| Edge link, cluster, instance link | pinned key; pairing code once, 15 minutes for an instance, for an edge node as long as its maker sets | not applicable | single use | edge, cluster and instance settings | `edge/delegate.rs`; `moqui-instance` `link.rs` |
| CI runner, Monitor ingest | token or key hash | not applicable | own ban for CI tokens | per runner or key | `moqui-git` `ci/`; `monitor/receiver.rs` |
| **Guests and visitors, never a user** | | | | | |
| Call guest | link token, then lobby or policy | none | joins by link (`calls@guest-joins-per-minute`); guest cap | per call link | `Calls.js`; `notws/rtc.rs` |
| `/s`, `/cal` | token; optional password | none | by link and by requester (`/s`); own password limit (`/cal`) | per share or calendar | FileServices; CalendarServices |
| `/location` | selector and secret | none | wrong secrets and views are limited | per link | LocationServices |
| `/r` | project or queue token | none | by requester and by address given; CAPTCHA | per project or queue | RequestServices |
| `/u` | mail token | none | by requester | per mailing | ConsentServices |
| `/join` | invite token and a signed-in user | the user's own | by requester | per invite | ChatInviteServices |
| `/i` | invitation token, and the invited account or a new one | factor key set up at acceptance | wrong codes counted | per invitation | `Invitations.js` |
| `/h` | a household's invitation token, and the signed-in account or a new one, which it signs nobody in to | the account's own at its sign-in | by requester | per invitation | mr-mantle `HouseholdInvitations.js` |
| Portal links | record token; for a change of an order a mailed code too | none | by requester; a limit on a mailed code's tries | per record | mr-mantle `ExternalAccess.js` |
| Shop cart | cart token in the site's session | none | by requester | per store | mr-mantle `ShopCart.js` |
| Theme preview | random preview token on the site's preview host; its maker's rights are asked again | none | none; the token is random | per preview | mr-mantle `ThemeAuthoring.js` |
| Event ticket code | the code, at a registered device or by the event's staff | none | by device or user | per event | mr-mantle `EventCheckIn.js` |
| Kiosk badge and PIN | badge number and PIN, at a registered device | the PIN | wrong PINs are limited, by badge | per badge | mr-mantle `KioskIdentity.js` |
| Voicemail PIN | the box's PIN, on a call to it | none | wrong PINs are limited, by box and by calling number | per box | `Voicemail.js` |
| `/xmpp-upload` | slot token, one PUT | none | none; the token is random | `xmpp-server`, off | `xmpp/upload.rs` |
| `/channels/<bridge>/media` | signed address with an end | none | not applicable | `channels@webhooks-enabled`, off | `channels.rs` |
| Radio link code; command key | a code sent over the radio once; a key per message | none | by radio and by the server's radio | per bridge | `Mesh.js` |
| **Internal** | | | | | |
| Jobs, queued work, run-as | a stored user id, through the account gate | none | not applicable | per job | `login.rs` `internal_login`; callers of `internalLoginUser` |

The owner of an account is told of a sign-in from a new device, a lock, a right password with no code after it and a sign-in
after failed attempts, whatever the pathway ([Account-Notices](Account-Notices.md)). The answer to who signs in says nothing of it.

## How strong a sign-in at a provider was

An OpenID provider says in its signed ID token how it signed the user in (`acr`, the level; `amr`, the methods) and when
(`auth_time`). Three fields of the provider's configuration (Admin or Tools; `OidcFlow`) hold a sign-in to it. All are empty,
so not checked, until they are set; for an enabled provider an access administrator (`ADMIN_ACCESS_MANAGE`) sets them,
and who enables a disabled one is shown them and what changed since it was last enabled:

- **Sign-in level required** (`requiredAcr`): the token's `acr` must be one of these values, separated by spaces. They are
  sent with the request (`acr_values`), so a provider that supports it asks the user for what is missing.
- **Sign-in method required** (`requiredAmr`): the token's `amr` must have one of these, such as `mfa`.
- **Minutes since the sign-in** (`maxSignInMinutes`): sent as `max_age`, so the provider asks a user who signed in there
  longer ago to do it again; a token that is older or has no `auth_time` is refused, with a minute allowed for the clocks.

A claim that is required and missing refuses the sign-in, and only the ID token counts, never the user info. Which values a
provider sends, and whether it needs a setting to send them, is in its own documentation. An OAuth 2 provider (GitHub,
Bitbucket and the others that are not OpenID) says none of it: where second factors matter, use an OpenID provider or accounts
of this server.

**For the same strength on every pathway**, require a second factor of the user groups that matter
(`UserGroup.requireAuthcFactor`, Admin's sign-in rules) and set `requiredAmr` or `requiredAcr` on each provider, with no
OAuth 2 provider enabled. Each password pathway then asks for the factor or refuses the password, and a key, an app password or
a token stands for a sign-in that had it.

### Which groups a sign-in at a provider gives

The roles the provider names give and end the groups they are mapped to, at each sign-in. The provider's default group is
given once: by the sign-in that makes the account or first links it, when no mapped role gives a group. So ending an
account's memberships takes its access away while its account at the provider still works: it signs in with no groups. A
person who loses the last mapped role is in no group either; map a role everybody has where all should keep a group.
Closing the account keeps the person out altogether.

## A sign-in code from somebody who helps

A mailed reset password helps nobody without a mailbox, such as a child. For them an application can let somebody who helps
have a **sign-in code** made and hand it over (`org.moqui.impl.UserServices.issue#SignInCode`). The user gives it with their
username as the old password, where a password is changed, and chooses a new one.

- **What it is.** Sixteen digits (53 bits), shown once to who had it made, kept as an argon2 hash, and in no mail, log or
  audit row. It ends after 15 minutes, with one password change, when another is made, and with everything that ends a reset
  password ([Credentials](Credentials.md)), of the account or of who made it: a closed maker's code opens nothing.
- **Where there are any.** None is made while `user-facade/password@sign-in-codes` is false, as it ships; the application that
  makes them sets it. The Change Password form speaks of a code only where it is true.
- **What it does.** It changes the password and never signs in by itself. A wrong one counts as a failed sign-in, a locked
  account takes it once the lock ends, and a second factor is still asked for. The change ends the account's other sessions,
  login keys and app passwords, as one with a mailed reset password does.
- **Beside the mailed ones.** It takes no place among the three reset passwords in date, and `reset#Password` answers the same
  with one open.
- **Who made it is told.** Once it is used, a notification in the application names who made it and when, whatever the settings
  of the other notices, and never by mail ([Account-Notices](Account-Notices.md)). The audit log of the account has who made, ended
  and used one.
- **Who may have one made** is asked by the application, with a recent sign-in. The service is not remote, runs only for a
  caller with authorization disabled, and refuses one's own account, a closed one, and one that holds access its maker lacks.

Mantle has the one use of it: an organizer of a household, for a child whose account that household made
(`mantle.party.HouseholdServices.issue#SignInCode`). It is refused for an account that reaches anything beside households: a
user group that `mantle@household-account-groups` does not name, an organization that is no household, a public site. It is refused
too for one whose person is an adult member of another household, where the code would open that household's records and their part
in it; a child or a guest elsewhere is still helped. The organizer is not told which; the server's log says it. An open code ends when
the child leaves, becomes a member here or in another household, or their other household takes this help over, and when who made it
organizes the household no more. What the
account is given in the code's fifteen minutes otherwise, such as a user group, does not end it. That is accepted: the time is short,
and the account is told of a code that was used. Where it matters, end the code first (`end#SignInCode`).

One household at a time gives this help. It goes to another household of the child when an organizer of each agrees, both with a recent
sign-in, within seven days (`hand#SignInHelp`, `accept#SignInHelp`). When the child leaves the household that had it, it passes to one
they are still a child in, and none has it once they are a member.

Whoever hands a child the code could type it themselves. They would be setting a password the child does not know, and the child
finds the notice, and that their password changed.

## What a new password may not be

Every place that sets an account's password (the account pages, an administrator, the first administrator, an
invitation, a registration, a recovery) goes through `update#PasswordInternal` and asks the same check
(`crates/moqui-core/src/user/screen.rs`). It asks for a length (`user-facade/password@min-length`, 8) and no kind of
character, and refuses, without regard to case:

- **a common or breached password**: the UK NCSC's 100,000 most used of Have I Been Pwned, kept as shortened hashes in
  the binary;
- **a name of the account**: a password with the username, the part of the email address before the `@`, or the person's
  name in it, whole or any of its words of 4 letters or more;
- **a name of the system or its organization**: `moqui`, the name in the server's domain (`acme` of
  `shop.acme.example`; one under 4 letters, as `ibm`, belongs in the next list), and the names of the organization, which
  an application gives through `user-facade/password@refuse-words-service` (mr-mantle answers its internal organizations'
  names);
- **a word of the deployment's own list**: `user-facade/password@refuse-words`, comma separated, empty as shipped; put
  the names of products, sites and projects here.

Another spelling of the same letters (full-width ones, or an accent as a letter of its own) is compared too; the password
itself is kept as typed. The list of common passwords helps most at the shipped length: 46,483 of its entries have 8
characters or more, 2,121 have 11, 1,197 have 12 and 329 have 15. A deployment that sets a longer `@min-length` relies on
the length and on the last three rules, so give `@refuse-words` its own words then.

`user-facade/password@screen` `false` turns off all but the last. A sign-in is never refused by any of this: a password
set before still signs in, and is checked when it is next changed.

## Second factors

- A code sent by mail or text is good for `user-facade/login@sent-code-minutes` (10, and never more: a higher setting
  counts as 10 and is logged at start), once, and only in the sign-in that asked for it: in the session where the
  password was given, which a program that signs in at `/rest/login` has to keep. A printed code is good for a year,
  once, anywhere. An authenticator's code is taken for its 30 seconds and the ones before and after, about 90 seconds;
  with `user-facade/login@authenticator-drift-steps` 0 for its own 30 seconds only, and then a phone whose clock is off
  cannot sign in.
- There is a wait between the codes sent to an address or phone, and `user-facade/login@sent-codes-per-hour` an hour for an
  account, wherever it signs in: the sign-in page, a program, SSH, a PASS site. The code by email that confirms who is
  signed in to an account with no password has a limit of its own (`login@reauth-email-codes-per-hour`). The limit is the
  account's, whoever asks, so it can also hold its owner up: an account that must always get in should have an
  authenticator or printed codes, which do not count toward it
  ([limits that can disrupt a sign-in](Attack-Surface-Web.md#limits-that-can-disrupt-a-sign-in)).
- A PASS site sends codes too, from its own pages and for a site on another server (`send#SessionCode`): only after the
  right password, to an address shown in part, and with the same answer whether or not a sign-in waits. A signed-in
  visitor has one sent the same way for a form that asks for the password and a code (a new password, Git access): it is
  good in that sign-in at the site alone (the session, or the delegation of a site on another server), and only beside the
  password. That button does not ask for the password itself: an open session shows the account's addresses and phones in
  part, and what it asks for counts toward the account's codes of the hour. It shows no code, and nothing changes without
  the password.
- A text message can be redirected to another phone, so the pages where a phone is added say so, and
  `user-facade/login@phone-codes` `false` takes no phones: no new one, and no code sent to one there is. An account whose
  only factor is a phone then still owes a second factor: it takes a code by its account email, or an administrator
  recovers it.
- Whoever holds a mailbox reads its codes, so `user-facade/login@email-codes` `false` takes none: no email factor is set up,
  no code is sent to one there is or to the account's address, and an account with no password confirms who it is through its
  provider. Nobody comes in by less for it: an account that owed such a code still owes a second factor, and with no other an
  administrator recovers it. For OWASP ASVS v5.0.0-6.3.6 set `password@admin-reset-only` `true` and
  `factor-recovery@customer-enabled` `false` with it, since both mail what a sign-in takes.
- A lost factor is [recovered](Factor-Recovery.md) by the password and a one-time code: an administrator hands it over after
  verifying the person, or a PASS site mails it after a wait. Nobody ends or adds a factor of somebody else's account that
  a sign-in asks one of.
- The owner is told by mail when a factor is added or ends, at every address shown to be theirs, and reminded before printed
  codes end ([Account-Notices](Account-Notices.md)).

### Which factor a sign-in asks for

One function answers it for every pathway, page and report: `sign_in_factors` (`crates/moqui-core/src/user/factor.rs`,
`ec.user.signInFactors`).

| The account has | A sign-in asks for |
|---|---|
| a factor in date (a phone only once it was verified; an authenticator or an email also before) | one of those, and no other |
| only a phone never verified, or a phone while `login@phone-codes` is `false` | a code sent to the account's email address |
| none, in a group with `requireAuthcFactor` | a code sent to the account's email address |
| none | the password alone |

While `login@email-codes` is `false` an email factor counts as a phone does while phones are off, and no code goes to the
account's address: the accounts of the second and third rows, and those with an email factor alone, sign in once they are
recovered.

Required of the group `ALL_USERS`, it holds for everyone, a site's customers included, and then no customer replaces a lost
factor themselves: an administrator verifies each ([Factor-Recovery](Factor-Recovery.md#settings)).

A factor has no end unless one is given where it is set up; from that day it counts as removed. A printed code ends when
it is used, when a newer batch is printed, or after a year.

These accounts sign in with the password alone, unless a group of theirs has `requireAuthcFactor`:

- one with no factor: none was set up, its last was removed or is past the end given to it, or its printed codes are all
  used (add an authenticator beside them);
- one whose only factor is a phone never verified and that has no email address; the server logs a warning at each sign-in.

An account that owes a code and has no email address to send it to cannot sign in until an administrator
[recovers it](Factor-Recovery.md).
Where a code by email stands in for a factor, whoever holds the mailbox can reset the password and read the code: the one
mailbox is both proofs.
