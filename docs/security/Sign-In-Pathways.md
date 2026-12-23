# Sign-in pathways

Every way a request, a connection or a job gets an identity in MR Moqui and its applications, with what it proves, whether
the account's second factor is asked, what limits tries, and what turns it on (OWASP ASVS 5.0.0, 6.1.3). Change it with the
code: a new pathway gets a row here in the same commit.

What each must hold:

- **A person's password** is never enough where the account has a second factor: a pathway asks for the factor, or refuses
  the password. It counts toward the account's lock.
- **A credential made after a sign-in** (a key, an app password, a token, a registered device) stands for that sign-in, so
  it asks for no factor again. It is random, kept as a hash or checked by signature, revocable by itself, and limited to
  its scope where it has one.
- **A machine or a guest** gets no user account by its pathway: a machine is held to its own row, a guest to what the link
  opens.

"Count" is the account's failure count and lock (3 failures, 5 minutes by default). "Web limits" are the per-client `login`
rate limit and the `auth-failure` ban, which work where [web protection](Attack-Surface-Web.md#web-protection) is on; "ban"
alone means that a refusal is noted for it. "None" under second factor means the credential skips it by rule
(`signin_core.rs` `FACTOR_RULES`).

| Pathway | What is proved | Second factor | Limit on tries | Turned on or off | Code |
| --- | --- | --- | --- | --- | --- |
| **Ends in a signed-in user, web** | | | | | |
| Login form | password, or mailed reset password | asked when the account has one | count; web limits | always on | `Login.xml` login; `login.rs` |
| `/rest/login` with sendOtp, verifyOtp | password | asked | count; web limits | always on | `screen/dispatch.rs` |
| SecondFactor page | password step in this session | this is it | count; web limits | when a factor is required | `SecondFactor.xml`; `factor.rs` |
| HTTP Basic, `authUsername` | password | left signed out when one is owed | count; ban | always on | `screen/mod.rs` `authenticate` |
| Login changePassword | old or reset password | asked | count | always on | `Login.xml` |
| `api_key`, `login_key` header, unscoped | key (hash, expiry) | none | ban | per key; 144 h by default | `login.rs` |
| Device key | key made after a sign-in | at its making | ban | per device; 2160 h, renewed | `login.rs`; `user_keys.rs` |
| Scoped key (Git, tasks, gateway) | key, on its declared paths, one request | none | ban | per key | `login.rs`; `key-scope` in `.rest.xml` |
| SSO, OIDC and OAuth 2 | provider's answer, state, nonce, PKCE | left to the provider | none here | per AuthFlow | `moqui-host/src/sso.rs`; `/sso` |
| SSO, SAML | refused in this port | not applicable | not applicable | not available | `moqui-host/src/sso.rs` |
| Installed app's SSO | provider sign-in, challenge, confirmation, code once | left to the provider | code once, 15 minutes | `app-redirect-uris` and an AuthFlow | `service/sso_app.rs` |
| First administrator | loopback or setup secret, no administrator yet | none | once | `initial-admin-enabled`, off | `user/setup.rs` |
| Login as, Tools and BOSS | administrator's session, `ADMIN_LOGIN_AS`, recent sign-in | the administrator's | not applicable | permission | `UserAccountDetail.xml`; BOSS `UserDetail.xml` |
| Presenter window | one-time key, 60 s | none | once | presenter use | `moqui-host` `presenter/services.rs` |
| **Confirms a user, no new sign-in** | | | | | |
| ReAuth | password, then code; or provider | asked | count; web limits on the password | always on | `ReAuth.xml`; `recent_auth.rs` |
| ChangePassword page | old or reset password | asked | count; web limits | always on | `ChangePassword.xml` |
| **Shared device** | | | | | |
| Registration and `moqui.device` cookie | registration code once, then device credential | none; a display account | code once; each refusal counts for the ban | per registered device | `user/device.rs`; `/Device` |
| **PASS** | | | | | |
| Account sign-in and registration | password; or a verified address | asked | count; web limits | per site | mr-pass `Facade.js`; `public/Account.js` |
| Delegation and SSO handoff | delegation digest with the client; one-time handoff | at the sign-in it came from | client failures counted | per client | `Account.js`; `PassAuthority.js` |
| **SSH and terminal** | | | | | |
| Password | account password | refused when one is owed | count | `ssh-server`, on, port 2222 | `ssh/server.rs` |
| App password, "ssh" scope | app password; drives only | none | SSH's own per-address failures | per app password | `ssh/server.rs` |
| Public key | key signature | none | SSH's own per-address failures | per key | `ssh/server.rs` |
| Sign-in dialog | password | asked | count | with SSH | `ssh/server.rs`; `tui.rs` |
| Terminal client link, `/termws` | device key; ticket of 300 s | at the key's making | not traced | terminal settings | `tui.rs`; `termws.rs` |
| **Other protocols** | | | | | |
| Git over HTTP | access token, app password or password | password refused when one is owed; others none | count for the password; ban | `git-server`, on; `git-password-auth` | `moqui-git/src/server/mod.rs` |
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
| Edge link, cluster, instance link | pinned key; pairing token once, 15 minutes | not applicable | single use | edge, cluster and instance settings | `edge/delegate.rs`; `moqui-instance` `link.rs` |
| CI runner, Monitor ingest | token or key hash | not applicable | own ban for CI tokens | per runner or key | `moqui-git` `ci/`; `monitor/receiver.rs` |
| **Guests and visitors, never a user** | | | | | |
| Call guest | link token, then lobby or policy | none | 20 joins a minute; guest cap | per call link | `Calls.js`; `notws/rtc.rs` |
| `/s`, `/cal` | token; optional password | none | 10 a link and 30 a requester in 10 minutes (`/s`); own password limit (`/cal`) | per share or calendar | FileServices; CalendarServices |
| `/location` | selector and secret | none | locked at 10; 30 views a minute | per link | LocationServices |
| `/r` | project or queue token | none | 30 an hour; 5 an address; CAPTCHA | per project or queue | RequestServices |
| `/u` | mail token | none | none | per mailing | ConsentServices |
| `/join` | invite token and a signed-in user | the user's own | 30 an hour | per invite | ChatInviteServices |
| `/i` | invitation token, and the invited account or a new one | factor key set up at acceptance | wrong codes counted | per invitation | `Invitations.js` |
| **Internal** | | | | | |
| Jobs, queued work, run-as | a stored user id, through the account gate | none | not applicable | per job | `login.rs` `internal_login`; callers of `internalLoginUser` |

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
  once, anywhere. An authenticator's code is taken for its 30 seconds and the ones before and after, about 90 seconds.
- A text message can be redirected to another phone, so the pages where a phone is added say so, and
  `user-facade/login@phone-codes` `false` takes no phones: no new one, and no code sent to one there is. An account whose
  only factor is a phone then still owes a second factor: it takes a code by its account email, or an administrator
  sets it up again.

### Which factor a sign-in asks for

One function answers it for every pathway and page: `sign_in_factors` (`crates/moqui-core/src/user/factor.rs`,
`ec.user.signInFactors`).

| The account has | A sign-in asks for |
|---|---|
| a factor in date (a phone only once it was verified; an authenticator or an email also before) | one of those, and no other |
| none in date, and one that only passed its end date (printed codes left over from a year ago too) | that one again, or a code sent to the account's email address, for whoever lost the device since |
| the same, and no email address | that one; an administrator ends it |
| only one that nobody confirmed: a phone never verified, or a factor that passed its end date before it was | a code sent to the account's email address |
| the same, and no email address | the password alone, and the server logs a warning |
| none, in a group with `requireAuthcFactor` | a code sent to the account's email address |

A factor passes its end date with nobody deciding it because each used to be given a year at its setup without a word to
its owner. When its code is right it stays, with no end date, and the account's owner is told by the notice of a sign-in
from a new device (in the notification list and by email), since the device may be in other hands now. Until then the
account pages list it, and removing it there ends it. New factors have no end date unless one is given.

A factor that somebody ended never returns: one removed, a printed code used or replaced by a newer batch, and one given
an end date other than that year. The rows do not say who set a date, so two cases read wrong. An end of exactly a year
that somebody chose reads as nobody's, and the sign-in asks for a factor too many. An authenticator last used in the final
minute of its year reads as removed.

These accounts sign in with the password alone, though they once had a factor:

- one whose printed codes are all used, with no other factor: add an authenticator beside them;
- one whose last factor was removed, by its owner or an administrator, or was given an end date that has passed;
- one whose only factor was never confirmed, with no email address;
- one whose authenticator was used in the last minute of its year, as above.

A group with `requireAuthcFactor` asks each of them for a code by email. Where a code by email stands in for a factor, the
mailbox also gets a reset password, so the two proofs are then only as far apart as the password and that mailbox.
