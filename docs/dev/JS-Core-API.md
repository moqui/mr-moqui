# The `ec` API of server scripts

`ec` is the execution context of the thread of work a script runs in: the user, the messages, the transaction, the
context stack, and the facades for entities, services, resources, screens and the web request. It is Moqui Java's
`ExecutionContext` with the same member names, read from JavaScript. This page lists every facade of `ec` and every
object a facade returns, member by member, and then how they differ from Moqui Java.

`ec` is a global of the server's script engine. It is there in a service body (inline actions, a `.js` file, a script
module), in XML actions compiled to a script, in a screen's actions, transitions and widget expressions, in a trusted
template, and in a server spec of `moqui test`. A locked template has only the data it was given
([JS-Fancy-Templates](JS-Fancy-Templates.md#locked-templates)), and a server-static screen in the browser has a small
`ec` of its own ([JS-Screen-Scripts](JS-Screen-Scripts.md#in-the-browser)).

Related pages: [JS-Globals](JS-Globals.md) (`Decimal`, timestamps, the utility objects, `MNode`),
[JS-Service-Scripts](JS-Service-Scripts.md), [JS-XML-Actions](JS-XML-Actions.md),
[JS-Screen-Scripts](JS-Screen-Scripts.md), [JS-Templates-Macros](JS-Templates-Macros.md) (the `sri` object),
[JS-Fancy-Templates](JS-Fancy-Templates.md), [JS-Framework-Services](JS-Framework-Services.md),
[JS-Testkit](JS-Testkit.md), [JS-Types-Tooling](JS-Types-Tooling.md) (the typed declarations of everything here),
[Web-Scripts](../interfaces/Web-Scripts.md) (the request and response of a web script),
[Services](../logic/Services.md) (errors and transactions of a service call),
[Attack-Surface](../security/Attack-Surface-Web.md#the-system-scope) (`runAsSystem`) and [Native-Components](Native-Components.md) (tools).

Contents: [Conventions](#conventions) · [`ec`](#ec) · [`ec.context`](#eccontext) · [`ec.user`](#ecuser) ·
[`ec.message`](#ecmessage) · [`ec.l10n`](#ecl10n) · [`ec.resource`](#ecresource) · [`ec.logger`](#eclogger) ·
[`ec.cache`](#eccache) · [`ec.transaction`](#ectransaction) · [`ec.artifactExecution`](#ecartifactexecution) ·
[`ec.entity`](#ecentity) · [`ec.service`](#ecservice) · [`ec.screen`](#ecscreen) · [`ec.web`](#ecweb) ·
[`ec.search`](#ecsearch) · [`ec.factory`](#ecfactory) · [`ec.makeNotificationMessage()`](#ecmakenotificationmessage) ·
[`ec.llm`](#ecllm) · [Differences from Moqui Java](#differences-from-moqui-java)

## Conventions

**Two forms.** Groovy reads a Java getter as a property or as a method, and scripts ported from it use both. Each
facade of `ec` has both forms of each of its members: a getter or value `x` also has `getX()`, and a `getX()` or
`isX()` that needs no argument also reads as the property `x` (`ec.transaction.transactionInPlace`). So `ec.user.userId` and `ec.user.getUserId()` are the same, as are
`ec.message.errors` and `ec.message.getErrors()`, `ec.factory.moquiVersion` and `ec.factory.getMoquiVersion()`. `ec`
itself has `ec.getUser()`, `ec.getMessage()` and the rest, which return `ec.user`, `ec.message` and the rest. A `getX`
that needs an argument (`ec.user.getPreference(key)`) is a method only. The tables below list one form; the other is
there. The rule covers the facades, not the objects they return (a find, an entity value, a REST response), whose
tables list what they have.

**The context.** `ec.context` is the same object as the bare name `context`, and a name in it is also a bare name:
`context.orderId`, `ec.context.get("orderId")` and `orderId` read the same value.

**Values.** A decimal field or parameter is a `Decimal` host value, not a JavaScript number, and a timestamp is
ISO-8601 text; [JS-Globals](JS-Globals.md) has both. A Java `Map` is a plain object, a `List` an array, a `Set` a
`Set`. Bytes are a `Uint8Array`.

**Errors.** A facade call that fails throws an `Error` with the message. A service call does not throw for a failed
service: the failure is in `ec.message` ([`ec.service`](#ecservice)).

## `ec`

The top-level members.

| Member | |
|---|---|
| `context` | The context stack ([`ec.context`](#eccontext)); the same object as the name `context` |
| `contextRoot` | The entries of the root map of the context stack |
| `user` | [`ec.user`](#ecuser) |
| `message` | [`ec.message`](#ecmessage) |
| `l10n` | [`ec.l10n`](#ecl10n) |
| `resource` | [`ec.resource`](#ecresource) |
| `logger` | [`ec.logger`](#eclogger) |
| `cache` | [`ec.cache`](#eccache) |
| `transaction` | [`ec.transaction`](#ectransaction) |
| `artifactExecution` | [`ec.artifactExecution`](#ecartifactexecution) |
| `entity` | [`ec.entity`](#ecentity) |
| `service` | [`ec.service`](#ecservice) |
| `screen` | [`ec.screen`](#ecscreen) |
| `web` | [`ec.web`](#ecweb) |
| `search` | [`ec.search`](#ecsearch) |
| `factory` | [`ec.factory`](#ecfactory) |
| `llm` | [`ec.llm`](#ecllm); only in a build with the `llm` feature |
| `vault` | [`ec.vault`](#ecvault): a value from the vault lease the code runs under |
| `mail` | [`ec.mail`](#ecmail): the verdict of a message's `Authentication-Results` on its From |
| `getTool(name, ...parameters)` | The object of a component's Rust tool factory; the same as `ec.factory.getTool` ([tools](#tools)) |
| `makeNotificationMessage()` | A notification builder ([below](#ecmakenotificationmessage)) |
| `getNotificationMessages(topic)` | The signed-in user's notification messages, of one topic or of all, as plain objects; empty with nobody signed in |
| `getContext()`, `getContextRoot()`, `getUser()`, `getMessage()`, `getL10n()`, `getResource()`, `getLogger()`, `getCache()`, `getTransaction()`, `getArtifactExecution()`, `getEntity()`, `getService()`, `getScreen()`, `getWeb()`, `getFactory()` | Each member by its Java getter |

## `ec.context`

The context stack, Java's `ContextStack`: a stack of maps read as one map, the top map first. A service call, a
screen and an included section each push a map, so what they set does not leak to the caller. A name no map holds
reads as null. `context.x = v` sets `x` in the top map, `delete context.x` removes it from the top map, `"x" in
context` tells whether any map holds it, and `Object.keys(context)` and a spread give the visible names.

A name in the context wins over a method of the same name: with a context name `size`, `context.size` reads that
name, so read such a name with `context.get("size")`.

| Member | |
|---|---|
| `get(name)`, `getByString(name)` | The value of the name, null when no map holds it |
| `put(name, value)` | Sets the name in the top map; returns the value it had |
| `putAll(map)` | Sets each entry in the top map |
| `remove(name)` | Removes the name from the top map; returns the value it had |
| `containsKey(name)` | Whether any map holds the name |
| `containsValue(value)` | Whether a visible name has the value (by `===`) |
| `keySet()` | The visible names |
| `values()` | The values of the visible names |
| `entrySet()` | Each visible name as `{key, value, getKey(), getValue()}` |
| `size()`, `isEmpty()` | How many names are visible; whether none is |
| `getCombinedMap()` | One plain object of the visible names |
| `push()`, `push(map)` | A new top map, empty or with the entries given; returns the stack |
| `pop()` | Removes the top map and returns its entries. The last map stays |
| `pushContext()` | Sets the whole stack aside for an empty one, until `popContext()`; returns the stack |
| `popContext()` | Brings back the stack `pushContext()` set aside; returns the stack |
| `getRootMap()` | The entries of the root map (also `ec.contextRoot`) |
| `addRootMap(map)` | Adds a map below every other as the root map |
| `clear()` | Empties the top map. In a screen's actions that is what they have set and the values of the declared `<parameter>`s; the request's other values are in the map below and stay |
| `sharedMap`, `getSharedMap()` | One map for the execution context, whatever the stack holds, shared by every service call in it. A value is copied in and out, so change an object in it by assigning its key again |
| `toString()` | `ContextStack[name, name, ...]` |

```js
ec.context.push({ orderId: "100" })       // a frame of its own
try {
    total = ec.resource.expression("orderId + '-A'", null)
} finally {
    ec.context.pop()                       // what the frame set is gone
}

ec.context.pushContext()                   // nothing of the caller is visible
try { /* ... */ } finally { ec.context.popContext() }
```

Passed to a host call, `context` is the combined map of the visible names. `parameters(ec.context)` on a service call
reads the service's in-parameters from the stack.

## `ec.user`

The user of the session, with the locale, the time zone and the effective time, and the login and credential helpers
the user services call.

| Member | |
|---|---|
| `userId`, `username` | The signed-in user's id and username; null with nobody signed in |
| `loginKeyKind` | The kind of login key this request's user signed in with (the `api_key` or `login_key` header, or `loginUserKey`), read from its `UserLoginKey`: `device` (a device's key, `deviceName`), `token` (an access token, `description`, or a key made for git alone, which only git over HTTP and the REST resources that declare `key-scope` `git` take: `scope` `git`), `session` (a `getLoginKey` key) or `scoped` (a key for one service, `scope`, which only that service's login and the REST resources that declare its `key-scope` take; such a key, and a token, sign in their request alone, never the web session); null for a password, cookie or any other login. For this request only: the session's next request by cookie has none |
| `loginKeyId` | The id of that `UserLoginKey`, with `loginKeyKind`: its stored hash, as `get#UserDeviceKeys` names a device (`loginKey`), never the key itself; null for any other login, and for this request only. A location share records the device it is sent from by it ([Maps, Live location](../tools/Maps.md#live-location)) |
| `agentId` | The agent this execution context works for: the `AgentDefinition` of the run (an MCP or A2A call, a drawer, chat or job run) whose tool called the service or rendered the screen, and the run's async work; null for a person's own request. Chat leaves an agent's reads out of encrypted rooms and rooms with outside members by it (`find#AgentHiddenRooms`) |
| `agentAtWork` | Whose agent's work this is: `agentId`, or `_NA_` where the session is narrowed by what the user turned off for agents and no agent is named; null for a person's own work, by an access token too. For a change that an agent may not make in passing, as the words of its commits |
| `userAccount` | The signed-in `UserAccount` as a map, without its credential and lockout columns; null with nobody |
| `locale`, `setLocale(locale)` | The locale the user chose (the session's, from the account), else the request's `Accept-Language`, else the system's (`defaultLocale`, also for a job or any work with no browser); setting saves it on the signed-in user's account. Null or empty clears it |
| `timeZone`, `setTimeZone(zone)` | The session's time zone (an IANA name), the user's own, else the system's (`defaultTimeZone`); setting saves it on the account. An unknown zone is an error |
| `defaultLocale`, `defaultTimeZone` | The system's defaults, `instance@default-locale` and `instance@default-time-zone` as read at start: the locale of a person who has chosen none and whose browser names none, the zone of a person who has chosen none, and both of work with no person (a job, its cron, a feed). The machine's own zone is never used |
| `currencyUomId`, `setCurrencyUomId(uomId)` | The currency of the signed-in user's account; the set does nothing with nobody signed in |
| `nowTimestamp` | The effective time when one is set, else the clock |
| `getNowCalendar()` | The effective time as a `Date` |
| `setEffectiveTime(time)` | `nowTimestamp`, date filters with no date, and the entity-auto `fromDate` and audit stamps use `time` (epoch millis, a `Date` or timestamp text) in this execution context; null goes back to the clock |
| `timestampMillis(value)` | Epoch milliseconds of a timestamp, null when the value is not one |
| `getPreference(key)` | The user's preference: a property, the user's `UserPreference`, a group's, or null |
| `getPreferences(keyRegexp)` | The preferences as a map; with a pattern, those whose whole key matches it. The pattern is matched in linear time (the Rust `regex` syntax: no back-references or look-around) and has at most 256 characters |
| `setPreference(key, value)` | Saves the user's preference. Throws for one that only the person sets, where an agent works for them, under a token or an app password, or in the session of somebody who signed in as them; a write of the entity by another user is refused such a value too. A component names those that are a consent in its `MoquiConf.xml`, with the values that all may set: `<user-facade><authz><own-preference name="ACME_SHARED" others-may-set="none"/></authz></user-facade>` |
| `context` | A map for the user of this execution context, read by the entity filters. `get`, `put`, `putAll`, `remove`, `containsKey`, and names as properties. A list read from it is a copy |
| `hasPermission(permissionId)` | Whether the user has the permission |
| `isInGroup(userGroupId)` | Whether the user is in the group |
| `isOutsideAccount(userId)` | Whether the account of the current user, or of the user given, is one from outside: it holds `EXTERNAL_USER`, or is in no group besides `ALL_USERS` (a customer who registered). A failed read counts as outside. False without a user (system work). Such an account sees no other user's presence, reaches neither the Constitution nor the terminal, and has no drive of its own |
| `isPermissionWithheld(userPermissionId)` | Whether the session's user turned the permission off for agents in Assist settings and this session is narrowed so (an agent's run): `hasPermission` is false for it then, and a screen can say why it hides an action the user holds. False outside a narrowing and for a permission that restricts (never withheld) |
| `withheldArtifactGroupIds()` | The artifact groups the session's user turned off for agents in Assist settings, when this session is narrowed so (an agent's run), as a list in id order; empty outside a narrowing. The framework leaves their allow and always-allow records out of the user's checks (a deny stays), so code that reads `ArtifactAuthz` records itself leaves the same ones out |
| `heldBeyond(userId)` | Why the user may not act as or on that account (bounded delegation: the account is in a privileged group the user is not in, in a group only the holders of a permission assign (its `CapabilityBundle`'s `delegablePermissionId`) that the user neither holds nor is in the group for, or holds through a current group a sealed permission the user lacks; a member of `ADMIN` passes the second), or null when they may |
| `getUserGroupIdSet(userId)` | The group ids of the current user, or of the user given, as a list (so it works as the value of an `in` condition) |
| `visitId`, `visit` | The `moqui.server.Visit` of the session, its id and the record as a map; null outside one, and where `server-stats@visit-enabled` is `false` |
| `sessionKey` | What names the session in `find#Sessions` and in what is kept for it alone: its `visitId`, or a key of its own where the server keeps no visits. For no field with a foreign key to a Visit; null outside a session |
| `getVisitUserId()` | The user of the visit, which a later login in the same visit does not change |
| `visitorId` | The visitor id of the session, or null (always for a new session with `server-stats@visitor-enabled` `false`) |
| `endVisit(visitId)` | By a visit's id or a session's key, ends another session of the signed-in user; how many web sessions ended. An error for the current visit or another user's |
| `getClientIp()` | The request's client address; empty outside a request |
| `loginUser(username, password)` | Whether the user is logged in. A failure adds its message to `ec.message` and returns false; false with no message when a second factor is still needed |
| `internalLoginUser(username, secondFactorVerified)` | Logs the user in without a password; a failure is a message and false. A job's login borrows the account: it leaves `UserAccount.hasLoggedOut` as it is (a person's sign-in, a second factor's code, clears it). A user who was narrowed in this context (an access token's scope, what they turned off for agents) is as narrow again; any other is whole. `secondFactorVerified` true, from a screen that has just verified the second factor's code of a sign-in whose password this session checked, makes it a strong sign-in (the vault's wrapped key needs one); with no such sign-in waiting any more it signs nobody in |
| `loginUserKey(loginKey, scope)` | Whether the login key logged its user in; a key that does not adds an error message. With `scope` (`git`), a key made for that scope logs in too, as that scope's own login takes it, and a key of another scope does not: Smithy's Forgejo API signs in its access tokens so |
| `loginAnonymousIfNoUser()` | With nobody logged in the session becomes anonymous; whether this call did that |
| `logoutUser()` | Logs out; true unless it failed. It marks the account `hasLoggedOut`, which ends its sessions in every browser |
| `logoutLocal()` | Ends this context's login only (Java's `logoutLocal`), writing nothing to the account: the end of a job's `internalLoginUser`, so the person's own sessions go on; true unless it failed |
| `getLoginKey(expireHours)` | A new login key (an API key) of the signed-in user; an error with nobody signed in |
| `passwordRules` | The password policy of the conf: `{minLength, minDigits, minOthers}` |
| `loginRules` | The login policy of the conf: `{maxFailures, disableMinutes, historyLimit, emailExpireHours, emailRequireChange, adminResetOnly, sentCodeMinutes, sentCodesPerHour, phoneCodes, emailCodes}` |
| `hashPassword(password)` | A new argon2 password hash |
| `passwordsMatch(plain, stored, hashType, salt, base64)` | Whether the plain text matches a stored hash, argon2 or a legacy digest; an empty stored hash never matches |
| `checkOldPassword(userId, oldPassword, givenName?)` | The old password of a password change (`update#Password`), behind the gate of a password login (lock window, terminate date, `ipAllowed`, one check at a time): `password` when it is the current password, `resetPassword` when it is a reset password in date, `signInCode` when it is a sign-in code somebody made for the account (`issue#SignInCode`), typed with or without its spaces, else null. A null or unknown user, a locked or terminated account, an address not allowed and a wrong password are all null and take as long; a wrong one counts as a failed login. `givenName` is what the caller named the user by, for one with no account: its guesses wait for each other as an account's do |
| `preAuthenticated(step)` | The user this web session may take the step for by what it proved in the last ten minutes, while the account's password is the same and its access was not ended: `{userId, username, proof}`, else null. `enrol` (thirty minutes) is the first code of the factor a recovery sets up. `signIn` is the code that finishes a sign-in (`proof` `signIn`: its password was checked); `passwordChange` the code that stands in for the old password (`signIn`, `password`, `resetPassword` or `signInCode`, the last while that code is open). The session attributes `moquiPreAuthcUsername` and `moquiAuthcFactorRequired` only name the user and say what a form shows |
| `keepPasswordProof(userId, proof)` | Keep in the session what `checkOldPassword` answered, for the code `update#Password` asks for next |
| `checkCountedCode(userId, code)` | A second factor's code that stands in for a login (`validate#UserAuthcFactorCode` with `countFailure`), behind the same gate: the id of the factor it verified (`compare#UserAuthcFactorCode`), else null. A null or unknown user and a terminated account are null; a still disabled account is counted and its code not checked; no more of the user's codes are compared at once than the failures the account has left, and one past them is counted and not compared; a wrong code counts as a failed login. Each refusal is noted for the web protection |
| `checkCountedRecoveryCode(userId, code, siteId)` | The code of a recovery of a lost second factor ([Factor-Recovery](../security/Factor-Recovery.md)), behind the gate of `checkCountedCode` and counted as a failed login when wrong: the recovery's id, else null. `siteId` is the PASS site it is given at, empty for this server's own pages. It finishes no sign-in |
| `operatorUid()` | The system user of the `moqui operator` command that runs this service, else null: a job, a queued call or a request has none, though nobody is signed in there and authorization is off as well. For a service that only the operator on the server may use |
| `openFactorEnrolment(userId)` | Once a recovery's code was taken, the session's sign-in of that account, which waits for its second factor, becomes the setting up of a new one (`preAuthenticated("enrol")`); an error when no sign-in of it waits |
| `takeFactorCode(factorId, step)` | Take a factor's code once (`compare#UserAuthcFactorCode`): with no `step` a single-use code ends only while it has not ended; with a `step` (`totpCodeStep`'s) an authenticator factor keeps it only while its last step taken is before it. One conditional update in the caller's transaction, so of two right submissions of one code only one takes it; a caller that rolls back gives the code back. True when this call took it |
| `countFailedLogin(userId)` | Count a failed login of the account as a wrong password is counted (`increment#UserAccountFailedLogins`): committed at once, failures counted at once each counted, and past `loginRules.maxFailures` the account locks for `disableMinutes` |
| `accountMaySignIn(username)` | Whether the account may sign in now, read as the sign-in core reads it for a credential that is not the password: not disabled for good, not past its `terminateDate`, not a display account, no password change owed; a lock window of the password does not stop it (Sealed-Secrets §3.6). It changes nothing. For a protocol that checks its own credential (XMPP), so the disable and the end date are read one way on every path |
| `accountOpen(username)` | Whether the account is open now: not disabled for good, not past its `terminateDate`; a lock window of the password does not stop it. It changes nothing. For a device with a credential of its own (a SIP phone), which a password change the account owes, an expired account password or a display account does not stop |
| `canonicalUsername(username)` | The username's canonical form: Unicode NFKC, trimmed, case folded. Every sign-in finds the account by it (`UserAccount.canonicalUsername`), and no two accounts have one form ([Sealed-Secrets §3.6](../../plans/archive/Sealed-Secrets.md)). Changes nothing |
| `initialAdminLocal` | Whether this request comes from this machine (a loopback peer straight to the listener, no proxy's forwarding header), so the first administrator's form needs no setup secret |
| `initialAdminAllowed(setupSecret)` | Whether this request may create the first administrator: `initialAdminLocal`, or `setupSecret` is the one-time secret the server wrote to its startup log while no account exists (dashes, spaces and case aside) |
| `passwordRefused(password, userId)` | Why the password may not become the account's, as the message to show, or null: common or breached, a name of the account, the host or the organization in it (`user-facade/password@screen`), or a word of `@refuse-words`. The length and character minimums are `passwordRules`. For a new password only, never a sign-in |
| `secondFactorRequired(userId)` | Whether the user signs in with a second factor (`get#UserAuthcFactorRequired`): they have one, or are in a group with `requireAuthcFactor` (`signInFactors(userId).required`) |
| `signInFactors(userId)` | What a sign-in asks for after the password: `{required, factorIds, accountEmail}`. `factorIds` are the factors whose code is taken; with none, `accountEmail` is whether the account has an address a code can be sent to ([the rule](../security/Sign-In-Pathways.md#which-factor-a-sign-in-asks-for)) |
| `singleUseCodeHash(code)` | The stored form of a single-use code that was sent |
| `printedCodeHashes(codes)` | The stored forms of a batch of printed codes, in their order: argon2id with one random salt for the batch |
| `matchSingleUseCode(code, storedHashes)` | The index of the stored single-use code (`UserAuthcFactor.factorOption`) the code is, or -1; one argon2 hash for each batch of printed codes among them |
| `codeAttempt()` | The digest of what a sent code belongs to, which it keeps (`UserAuthcFactor.attemptHash`) and is taken in alone: the attempt of a session that proved a password and waits for the code (`preAuthenticated`), the session of a signed-in user, or the login key of a request signed in by one |
| `randomCode(width)` | A random number of `width` digits (6) as text, zero padded |
| `randomString(length)` | Random URL-safe text of the length |
| `serverGrant(purpose, subject, ttlSeconds)` | A token for the subject, valid `ttlSeconds` (3600; at most 7 days), keyed by a key the server derives for the purpose from its own secret (`webapp-list/webapp[webroot]/session-config@cookie-key`), which no script reads: to sign a value handed to a client (a page's nonce) where `ec.resource.makeGrant` would need a key of the script's own. An error with no purpose or no server secret |
| `checkServerGrant(purpose, subject, token)` | Whether the token is a `serverGrant` of this purpose and subject that has not expired; false for a null token. A new `webapp-list/webapp[webroot]/session-config@cookie-key` ends every grant |
| `totpSecret()` | A new TOTP shared secret (base32) |
| `totpCodeValid(secret, code)` | Whether the code is the authenticator code of the secret now, or one period either side |
| `totpCodeStep(secret, code, afterStep)` | The step (period number) the code is the authenticator code of the secret for now, one period either side, when it is after `afterStep` (the last step a code of the factor was taken for; null for none); else null. A factor keeps the step it took (`UserAuthcFactor.lastTotpStep`), so a code works once |
| `totpUri(label, issuer, secret)` | The `otpauth://totp/` URI an authenticator app scans; null when the secret or label is not valid |
| `getPeriodRange(period, poffset, pdate)` | `[from, thru]` of a period (`day`, `week`, `month`, `quarter`, `year`, `7d`, `30d`, ...) offset by `poffset` from `pdate` or today |
| `getPeriodRange(baseName, inputs)` | The range of `{baseName}_period`, `_poffset` and `_pdate` of the inputs map, else its `{baseName}_from` and `_thru`: `[from, thru)` as Timestamps either way, a missing end null. A `_thru` day (`yyyy-MM-dd`) takes in that day (the range ends at the start of the next); a `_thru` with a time of day ends there; a text that does not read is null |
| `getPeriodLabel(period, poffset)` | The range a period choice gives, in words: `Last 90 Days` for `30d` at -3, `This Month`, `2 Quarters Ago`, `±30 Days`; localized |
| `getPeriodDescription(period, poffset, pdate)` | The label, the date it counts from and the dates it covers: `Last 90 Days from 2026-10-17 (2026-07-19 to 2026-10-17)`, the end date inclusive |

## `ec.message`

The messages and errors of the execution context. An error stops the service calls after it and rolls back the
transaction ([Services](../logic/Services.md)). The lists are arrays, empty when there is nothing.

| Member | |
|---|---|
| `addMessage(message, type)` | A message for the user; the type is `info` (the default), `success`, `warning` or `danger` |
| `addPublic(message, type)` | A message that a public site or portal may also show; it is in `messages` and `publicMessages` |
| `addError(message, errorClass)` | An error: a refusal, which a web answer gives the status 400 (a body that throws is a fault, 500: [Services](../logic/Services.md#the-status-of-an-answer-with-errors)); with an `errorClass` (as `errorClass(err)` gives it) one of that class: `fault` (500), `authenticationRequired` (401), `unauthorized` (403) |
| `addValidationError(form, field, serviceName, message)` | An error for one field of a form or service; its message is also in `errors` |
| `addReportError(message, field)` | A validation error a screen adds on purpose for a value of its own request it could not read (a find field's date), knowing its widgets are safe to show with it. It is a validation error in every other respect; while each error held is one (and no service call was skipped), the screen's sections keep their widgets below the errors' box, where any other error replaces them ([JS-Screen-Scripts](JS-Screen-Scripts.md)) |
| `addFault(message)` | An error that is a fault, not a refusal: the work failed (a caught exception, a remote that did not answer), so a web answer is a 500 and a client tries the request again. Use it where a script catches a failure and records it ([Services](../logic/Services.md#the-status-of-an-answer-with-errors)) |
| `hasError()` | Whether there is an error |
| `hasFault()` | Whether an error now held is a fault (`addFault`, a service body that threw), so a web answer with it is a 500 |
| `errorClass(error)` | The class of a caught error: `refusal`, `fault`, `authenticationRequired` or `unauthorized`, by its `moquiErrorKind` (a fault kind winning over the refusal mark), else `refusal` for `moquiRefusal: true`, else `fault`. With no argument, the class that decides the errors now held (a fault, then a sign-in, then an authorization refusal, then a refusal), null with none |
| `errorMark(errorClass)` | The marks for an error a script throws of that class, or of the errors now held: `{moquiRefusal: true}` for a refusal of any class, with `moquiErrorKind` too for a sign-in or an authorization refusal (`AuthenticationRequired`, `Unauthorized`), so it is still a 401 or a 403 (only the framework's own authorization failure, marked `moquiDenied`, rolls back the caller's transaction and passes a caller's `ignore-error`), `{}` for a fault. A helper that clears the errors before it throws keeps them a refusal with `throw Object.assign(new Error(errors), ec.message.errorMark())`, taken before the clear |
| `errorStatus()` | The status a web answer with the errors now held gets: 500 with a fault, else 401, 403, then 400; 200 with none |
| `isFault(error)` | Whether a caught error is a fault: true unless it carries a refusal's kind (`moquiErrorKind` of `NotFound`, `Conflict`, `Unprocessable`, `Validation`, `BadRequest`, `MethodNotAllowed`, or a sign-in or authorization refusal) or the refusal mark `moquiRefusal: true`. For `catch (err) { ec.message.isFault(err) ? ec.message.addFault(...) : ec.message.addError(...) }` |
| `errors` | The error texts, a validation error's message among them |
| `errorsString`, `getErrorsString()` | The errors as one text, each on a line |
| `validationErrors` | Each as `{form, field, serviceName, message, formPretty, fieldPretty, serviceNamePretty, stringPretty}` |
| `messages` | The message texts |
| `messagesString` | Each message and a newline |
| `messageInfos` | Each message as `{message, typeString}` |
| `publicMessages`, `publicMessageInfos` | The same for the messages added with `addPublic` |
| `clearErrors()` | Clears the errors and validation errors; the messages stay |
| `clearAll()` | Clears the errors, the messages and the public messages |
| `pushErrors()` | Sets the current errors aside, so a call that follows starts with none |
| `popErrors()` | Adds back the errors `pushErrors()` set aside |

```js
if (!order) {
    ec.message.addError(ec.resource.expand("Order ${orderId} not found", null))
    return
}
ec.message.addMessage("Order approved", "success")

// a call whose failure the caller reports itself
ec.message.pushErrors()
ec.service.sync().name("my.Services.check#Thing").parameters({ thingId }).call()
const problems = ec.message.errors
ec.message.clearErrors()
ec.message.popErrors()
```

Taking the errors back does not take a rollback-only mark off the transaction; [Services](../logic/Services.md) has
the pattern for a call that may fail.

## `ec.l10n`

Localized text, and formatting and parsing in the session's locale and time zone.

| Member | |
|---|---|
| `localize(text, locale)` | The text in the locale given, else the session's; the text itself when there is no `LocalizedMessage` |
| `format(value, pattern, locale, timeZone)` | A number, date, time or timestamp as text; a timestamp in the zone named (an IANA name), else the session's. `ec.entity.databaseTimeZone` as the zone is ignored. Month and weekday names and the AM/PM marker are in the locale's language: Spanish (`lunes`, `ene`, `p. m.`), Chinese (`周一`, `1月`, with weeks from Monday), and English for any other. Only the names change, the order is the pattern's, so a pattern to show people is itself localized: `ec.l10n.format(date, ec.l10n.localize('EEEE, MMM d'))`. For text that is data, such as a file's date field, name the locale (`'en_US'`) |
| `formatNumber(value, pattern)`, `formatValue(value, pattern)` | `format` |
| `formatCurrency(amount, uomId, fractionDigits, locale, hideSymbol)` | An amount with the currency's symbol and digits |
| `formatCurrencyNoSymbol(amount, uomId, fractionDigits)` | The same without the symbol |
| `roundCurrency(amount, uomId, precise, roundingMode)` | The amount rounded to the currency's digits, a `Decimal`; the mode is a `RoundingMode` name or an old `ROUND_*` number |
| `parseTimestamp(text, format, locale, timeZone)` | A timestamp, or null. Text that names no offset is read in `timeZone`, else the session's. The locale is not used: names and AM/PM markers read in every language `format` writes |
| `addPeriod(value, amount, uomId, timeZone)` | `value` moved by `amount` of a time unit (`TF_ms`, `TF_s`, `TF_min`, `TF_hr`, `TF_day`, `TF_wk`, `TF_mon`, `TF_yr`, or `millisecond` to `year`). Units below a day are exact lengths; days and weeks are calendar days in `timeZone` (else the session's), keeping the wall time across a DST change; months and years keep the day of the month, the last day of a shorter one (January 31 and a month is February 28). A fraction of a day or week is exact time after its whole days; months and years move by whole ones. A date (`yyyy-MM-dd` text, given back as text, or a `Date`) moves with no zone; null gives null. Use it for a period someone reads on a calendar (a due day, a month's renewal); add milliseconds for a length of time (a token's lifetime, a run's two hours) |
| `parseDateTime(text, format)` | `parseTimestamp` |
| `parseDate(text, format)`, `parseTime(text, format)` | A date or a time, or null |
| `parseNumber(text, format)` | A `Decimal`, or null: the text as the user's locale writes a number, or by the `format`. `65000.5`, as a program and a browser's number input write it, is that number in every locale; only `1.234`, which is also grouped digits, is 1234 where `.` groups |
| `getAvailableTimeZones()` | The time zone names the server knows, sorted: those of the machine's zone files, and the old names of its zones (`US/Central`) where the machine has them in a package of their own |
| `getAvailableLocales()` | A fixed list of common locales, each `{locale, name}` with an English name |

## `ec.resource`

Script text, templates and files by location (`component://`, `runtime://`, `dbresource://`, `git://`, `classpath://`,
`file:`, `content://`).

### Scripts and expansion

These run in the calling script's own names: the text reads and writes the caller's context. With a `map`, its entries
are in a context frame of their own while the text runs; an entity value may be the map.

| Member | |
|---|---|
| `expand(text, location, map, localize)` | Localizes text shorter than 256 characters, then expands `${}` against the context and `map`. The words an expression itself shows are localized too, each by a row of its own ([Practices-App-Dev](Practices-App-Dev.md#words-inside-an-expression)); one that is compared or passed to a call is not. A fourth argument `false` skips the localization. Null text expands to nothing |
| `expandNoL10n(text, location, map)` | `expand` without the localization |
| `expression(expression, location, map)` | The value of the expression; null for an empty one |
| `condition(expression, location, map)` | Whether the expression holds, by JavaScript's truth; false for an empty one |
| `script(location)` | The value of the script file: what it returns, or its last expression |
| `script(location, method)` | Calls the function of that name on the file's value, with no arguments, and gives its result (the file's value when it has no such function) |
| `script(location, method, additionalContext)` | The same, with the map's entries in a context frame of their own |
| `template(location, data)` | The file rendered by the template renderer for its extension, as text; a string second argument is the default extension instead |
| `getTemplateRendererExtensionSet()` | The file extensions that have a template renderer |

```js
const title = ec.resource.expand("Order ${orderId} for ${customerName}", null, { customerName: party.organizationName })
if (ec.resource.condition(rule.conditionExpression, null, { order })) { /* ... */ }
const helpers = ec.resource.script("component://my-app/script/OrderHelpers.js")
helpers.recalculate(orderId)
```

### Locations and references

| Member | |
|---|---|
| `getLocationReference(location)` | A resource reference (below). `location#versionName` is a reference of that version; its writes (`putText`, `putBytes`, `putStream`, `putUpload`, `copyFrom`, `delete`, `move`) go to the location as given, and it derives no child (`getChild`, `findChildFile`, `findChildDirectory`, `findMatchingDirectory`, `getDirectoryEntries` throw). A write, delete, move or restore at a location with a `#` is refused on every storage, since a read stops at the `#`; an uploaded file's name (`getName()`) has its `#`, `?` and control characters made `_`. An `http` or `https` reference sends its GET the first time a script reads `exists`, `file`, the size, the text or the stream; its name, content type, `isText()` and `isBinary()` need no request |
| `getUriReference(uri)` | The same; a URI is a location here |
| `getLocationText(location, cacheOrCharset)` | The file's text. A second argument that is a charset name decodes the bytes in it; a cache flag is ignored |
| `getLocationStream(location)` | The file as a stream, null for a file that is not there |
| `getContentType(filename)`, `contentTypeOf(filename)` | The content type of a file name, or null |
| `isTextFilename(filename)` | Whether the file name's content type is text; also `ResourceReference.isTextFilename` |
| `isEditableTextFilename(filename)` | Whether a file of this name is one to edit as text: a text content type, or a source, data or exchange format with none (`sql`, `py`, `toml`, `tsv`, `ics`, ...; `TEXT_EXTENSIONS` in `crates/moqui-lib/src/resource.rs`). By the name only: the content may still not be text. Where a file is kept, served or indexed goes by `isTextFilename` |

A resource reference is data (`location`, `fileName`, `exists`, `directory`, `file`, `contentType`, `text`, `binary`,
and `size` and `lastModified`, read when asked for) with Java's `ResourceReference` methods. It keeps them in the
context, in a list or a map there, and as a parameter or a result of a service, an asynchronous one with `callFuture()`
too. As JSON it is its data alone, so a call whose parameters may be stored takes the `location`: a service run as a
job; an asynchronous `call()`, `registerOnCommit()` or `registerOnRollback()`, which is stored when the service queue is
full or the server stops; and a call whose `tx-commit` rules read it, since they may run from the outbox:

| Member | |
|---|---|
| `getLocation()`, `getFileName()`, `getName()`, `getExists()`, `isDirectory()`, `isFile()`, `isText()`, `isBinary()`, `getContentType()`, `getSize()`, `length()`, `getLastModified()` | The data by Java's names |
| `tryExists()` | Whether it is there, thrown as an error when that cannot be told (a file the server may not look at, a disk or network file system that failed to answer), where `exists` is false; MR Moqui's |
| `getText(versionName)` | The file's text, or that version's; null for a file that is not there |
| `openStream()`, `getInputStream()` | The bytes as a stream; null for a file that is not there |
| `putText(text, note)`, `putBytes(bytes, note)` | Writes the file; a note is kept with the version the write makes |
| `putStream(stream, note)` | Writes a stream (of `openStream()` or an upload's `getInputStream()`) or a `Uint8Array` |
| `putUpload(fileItem)` | Writes an uploaded file |
| `copyFrom(source)` | Copies from a location or another reference |
| `move(newLocation)` | Moves the file; nothing when it is not there |
| `delete()` | Deletes it |
| `getDirectoryEntries()`, `directoryEntries` | The references of a directory's entries; thrown for storage that is not there now, which is no empty directory |
| `getChild(name)` | The reference of a name under the matching directory |
| `getChildren()` | The files of the matching directory; null when there is none |
| `findMatchingDirectory()` | The directory named as this file without its extensions (only the file name's), or this directory; for a reference with `matchingDirectoryLocation` set (a wiki folder page's `README.md`), that directory |
| `findChildFile(relativePath)`, `findChildDirectory(relativePath)` | A file or directory under this one, by path, else searched for by name; a reference that does not exist when nothing is found |
| `getActualChildPath()` | The path of a file `findChildFile` found, under the directory it was found in |
| `walkChildTree(flatList, treeList)` | Adds `{path, name, location}` of every file under this one to the flat list, and as a tree with `childResourceList` to the other; either may be null |
| `supportsVersion()` | Whether the location keeps versions (`dbresource://`, `git://`) |
| `getVersion(versionName)`, `getCurrentVersion()`, `currentVersion`, `getRootVersion()` | A version (below), or null |
| `getVersionHistory()` | The versions |
| `getNextVersions(versionName)` | The versions made from that one |
| `getVersionDiff(versionNameLhs, versionNameRhs)` | The line diff between two versions of at most 2 MB each (an empty name is the current text): `{fromName, toName, unifiedDiff, html, stats: {insertions, deletions, hunks}, hunks}` |

A version is `{versionName, previousVersionName, versionDate, userId, note}` with `getVersionName()`,
`getPreviousVersionName()`, `getVersionDate()`, `getUserId()`, `getNote()`, `getText()`, `getPreviousVersion()`,
`getNextVersions()` and `getMap()`.

A stream has `readAllBytes()`, `getText(charset)`, `read(offset, max)` (a window of the bytes), `write(location)`,
`available()`, `size` and `close()`. A script does not read it a byte at a time.

### Files, versions, archives and digests

Change sets, version notes and change logs are described in
[Revision-Management](../data/Revision-Management.md).

| Member | |
|---|---|
| `putContent(location, content, note)` | Writes text, a `Uint8Array`, an uploaded file or a stream, with a note for the version (the commit message on `git://`, `versionNote` on `dbresource://`) |
| `makeChangeSet(root)` | A change set under one root: `write(path, content, {isNew})`, `delete(path)`, `move(from, to)`, `mkdir(path)`, `author(userId, date)`, `size()`, then `commit(message)` gives `{versionName, applied, failures: [{path, error}]}`. One commit on `git://`, the changes in order elsewhere Content is a text, bytes, an uploaded file or a stream, and the last two are written without being read whole into memory. `isNew` refuses a file that is there already on `disk://`, which keeps no versions |
| `getLastChange(location)` | `{isFile, size, versionName, date, userId, note}` of a file or directory; null when nothing is there |
| `getChildChanges(location)` | The same for each entry of a directory, with `name` |
| `getChangeLog(location, limit)` | The versions under a location, newest first (100): `{versionName, previousVersionName, versionDate, userId, note, paths}` |
| `getTreeSize(location, maxMillis)` | The bytes under a location. More than a million files and directories throw, so a quota is never judged by part of a tree; with `maxMillis` (a page that shows the size) that is null, as is a tree not counted in that time |
| `getTreeFileCount(location)` | How many files are under a location; more than a million files and directories throw, as in `getTreeSize` |
| `getContentAddress(location)` | What the storage names a file's content by (`location#versionName`: that version's), to pin a revision: `{kind, id, size, tag}` with `kind` `git-lfs` (an LFS object's oid; a map archive in git must be one), `git-object`, `content-blob`, `digest` (a small `dbresource://` file's SHA-256) or `file-time` (a `disk://` file's size and modification time), and `tag` the strong tag the content is sent with (`sha256-...`, `git-...`, `disk-...`); null for a `file://` one or nothing there |
| `getPublicTag(tag)` | What an address or an `ETag` has in place of a content's tag: for a `disk://` file, whose tag is its size and the times it was changed, `file-` and 32 hex digits of an HMAC by the server's key, the same on every server of an installation and after a restart; for others the tag |
| `walkChanges(location, options)` | A page of the files under a `dbresource://`, `git://` or `disk://` location: `{fileList, problemList, after, versionName, isWholeTree, wholeTreeNeeded}`, each file `{path, size, date, versionName, tag, isDeleted}` with `date` in milliseconds. Options: `after` (the `after` of the page before; only a null one is the end, a page may be short or empty, and a finished walk does not say that a file it did not give is gone), `limit` (500, at most 5000) and `sinceVersion` (on `git://`, only what changed since the `versionName` of an earlier walk). The order, the cursor and what is left out: [Walking a tree](../data/Revision-Management.md#walking-a-tree) |
| `getStorageStatus(location)` | Whether the storage behind a location can be used from this server: `{available, readOnly, message}`, the message for the user and null when it is available. A `disk://` root this server does not have, or whose folder is not mounted, is not available, and reading there throws; other storage always is ([Folders of the server](../data/Revision-Management.md#folders-of-the-server)) |
| `getUnlisted(location, most)` | What a listing of a folder leaves out, at most `most` (100): `[{name, reason}]`, on `disk://` hidden names, links, special files and names that are not UTF-8; empty on other storage |
| `isStorageReadOnly(location)` | The `readOnly` of `getStorageStatus`, from the conf or the drive's directory row alone |
| `getDiskRoots()` | The conf's `disk-root` elements, by name, without the directories given for single drives: `[{name, location, readOnly, available, totalBytes, availableBytes}]`, without their paths; the bytes are of the disk each is on, null where the folder is away or the platform does not say |
| `isDiskWithin(location, folder)` | Whether a `disk://` location is that folder of the server, or in it, by where the two are on the disk: two `disk-root` elements may name one folder |
| `restoreVersion(location, versionName, note)` | Writes a version back as the newest; the new version's name |
| `getVersionBytes(location, versionName)` | The bytes of a version, or null |
| `textDiff(oldText, newText, fromName, toName)` | The line diff of two texts, as `getVersionDiff` gives it |
| `readLines(location, offset, maxLines, maxBytes)` | A window of a text file's lines, from line `offset`, at most `maxLines` (1000) and `maxBytes` (16 MB) |
| `digest(location, algorithm)` | The digest of a file's bytes, read as a stream (`sha256` by default) |
| `digestBytes(bytes)` | SHA-256 of a Uint8Array in lowercase hex |
| `protectContent(bytes, use)` | Publish an immutable copy for this relying action (`use`: `recordEntityName`, `recordId`, `purpose`, `audience`, and `retainUntilDate`, empty for forever). Returns `{contentUseId, contentHash}`. Mantle's writers call it through `record/Evidence.js` `protect`, which dates the retention by the organization's policy |
| `readProtectedContent(contentUseId, use)` | Resolve this use and return the verified original bytes. A missing, mismatched or unverified version fails, and so does a use whose relying record the caller cannot find under its authorization (artifact authorization and entity filters; none when the caller disabled them), or whose relying record's entity has more than one primary key field. |
| `readObservedContent(contentUseId, use)` | Resolve this use and return the bytes observed for it, verified or not: an imported file shown with its evidence status. Never for a decision, copy or send, which read `readProtectedContent`. A use with no bytes fails, and the relying record is found first as for `readProtectedContent`. |
| `releaseProtectedContent(contentUseId, use)` | Release only this use after its retention date. Shared blobs remain until no longer referenced. |
| `digestText(text, algorithm)` | The digest of text's UTF-8 bytes, lower-case hex (`sha256` by default, or `sha1`) |
| `hmac(key, message, encoding)` | HMAC-SHA256 of the message with a secret key (both as UTF-8), lower-case hex, or unpadded URL-safe base64 with `base64url`: the same for the same key and message (a keyed derivation; `makeGrant` for a token that expires); refused without a key |
| `gunzip(source, target, maxBytes)` | Unpacks a gzip file to a location; past `maxBytes` (4 GB) it writes nothing |
| `extractArchive(source, target, limits)` | Unpacks a zip, or a tar, gzipped or not, its location or a stream, under a location: `{entries: [{path, size}], folders, skipped: [{path, reason}]}`, `folders` the paths of those it names, which are not made. Links and paths that lead out are skipped, and a `#` in a name is `_`. On Windows so is a name it would take for something else, such as `nul.txt` or `a.txt:b`. `limits` are `maxEntries` (1,000,000), `maxBytes` (4 GB, of a zip only of what is unpacked) and `entries`, a list of the paths or file names to unpack, the others and the `folders` left out. One past a limit, or with none of the `entries` to unpack, is an error and nothing is written |
| `writeZip(target, entries)` | A zip of the files at the entries' locations (`[{path, location, stored}]`), each deflated, or with `stored` true as it is (a file already compressed, such as a map archive): `{count, size, failures: [{path, error}]}` |
| `writeTarGz(target, entries)` | A `.tar.gz` of entries |
| `extractText(location, cacheKey, maxChars, cacheOnly)` | The text of a PDF, workbook, text file, DOCX, ODT, PPTX, ODP, RTF or EPUB (100000 characters), kept under `runtime://tmp/file-text` by the key; `""` when it has none; null with `cacheOnly` when not extracted yet. PDF and Office document cache entries include the document reader byte limit and character count, and Office ones the version of their reader, so a text kept by an older one is read again. A workbook contributes visible sheets only. If no spreadsheet slot is free, the call throws and keeps nothing |
| `readSheetPreview(location, sheetName, maxRows, maxCols)` | The first rows of a visible sheet (100 by 26), each cell's text cut at 1000 characters: `{sheetNames, sheetName, rows, truncated}`; null when it is not a spreadsheet or is refused (an xls, or past the checks `readSheet` names) |
| `readSheet(source, options)` | One sheet of a spreadsheet (xlsx, xlsm, xlsb or ods, found from the content) as a CSV's rows, in native code: `{sheetNames, sheetName, rows, rowNumbers}`, each row a list of texts from the first used column, as wide as the widest, `""` for an empty cell, a row with no value left out, and `rowNumbers` each row's row in the sheet (from 1); null when it is not a spreadsheet. An xls (Excel 97-2003) is refused: save it as xlsx or ods. `source` is a location (read as a stream), a `Uint8Array`, an uploaded file or a stream. A cell is its saved value: a formula is never calculated, a whole number has no decimals (a code typed as a number has already lost its leading zeros), a date is ISO with no zone (`2024-03-01`, `2024-03-01T12:30:00`, a time alone `08:30:00`), a boolean `true` or `false`, an error cell its code (`#DIV/0!`). `options`: `sheetName`, else `sheetIndex` (0); and limits that refuse the sheet with the limit named, never cut it short: `maxBytes` (16 MiB of file), `maxRows` (10000 with a value), `maxColumns` (200), `maxCellLength` (32767 characters) and `maxChars` (16 MiB of text in all); the grid, rows by width, is at most twice `maxRows` by `maxColumns` cells, from 100,000 to 2 million. Before the file is parsed it is refused when its zip's parts expand past 64 MiB, an XML part does not parse cleanly, it holds more than 100,000 of a kind of style, 1,048,576 shared strings, 10,000 sheets, or 100,000 defined names or relationships (the workbook part the package names is read as XML whatever its name), or it is an ods whose repeated rows and cells would make more than that many cells or 64 MiB of text when the reader builds it (it builds an ods whole), or that the check cannot read as the reader does (a malformed attribute, a cell inside a cell, an end tag that does not match, two parts of one name in the reader's lookup). An xlsx or xlsb sheet is read cell by cell and refused as soon as it passes a limit; an ods sheet is held to the limits after it is built. The server reads at most 4 books at once, at most 2 of them for one user and 1 for the Drive's background text extraction (`extractText`); a read waits up to 30 seconds for its turn, then is refused. The import wizard reads a workbook through it |
| `readSqlite(source, options)` | Runs read-only SQL on a SQLite file in native code: `{tables: [{name, type, sql}], userVersion, results: {key: rows}}`. `source` and `options.wal` (its write-ahead log) are a location, a `Uint8Array`, an uploaded file or a stream. `options.queries` is `{key: sql}` or `{key: {sql, params}}`. Each row is an object by column name; an INTEGER past 2^53 is its digits as a string, a BLOB a `Uint8Array`. Limits: `maxRows` (1000000 in all), `maxBytes` (1 GiB a file), `maxResultBytes` (256 MiB of rows and table definitions in all), `timeoutSeconds` (60). The file is read from a private copy that is removed after the call; a statement that writes is refused. See [Fast-Bulk-Import.md](Fast-Bulk-Import.md) |
| `makeGrant(key, subject, ttlSeconds)` | A signed grant for the subject, valid `ttlSeconds` (3600); with no key of the script's own, `ec.user.serverGrant` |
| `checkGrant(key, subject, token)` | Whether the token is a valid grant of the same key and subject |
| `writePrivateFile(text, extension)` | The text in a new file of the server's user alone (mode 0600, a random name under `runtime/tmp/private`, made 0700), and its `runtime://` location: for text a job reads and deletes (`getLocationReference(location).delete()`), which its parameters would keep. The extension is 1 to 8 lower-case letters and digits |

Protected content is for trusted service scripts. Authorize the relying record and action on every call.
Construct `use` from its stored `recordEntityName`, `recordId`, `purpose` and `audience`. Never take these
fields from the client. Each call to protect creates a new use. Save its id and hash with the action
in the same transaction. Set `retainUntilDate` when protecting if release is permitted after that
timestamp. Omitting it retains the use indefinitely. Retention on reads and releases comes from the stored use.


### Barcodes and rendering

| Member | |
|---|---|
| `code128Svg(text, options)` | The Code 128 barcode as an inline `<svg>` sized in millimetres, for a print document. Options: `height`, `moduleWidth`, `fontSize`, `fontFamily`, `humanReadable`, `quietZone`. No text, or text Code 128 cannot hold, gives `""` |
| `barcodeSvg(symbology, text, options)` | The barcode of a named symbology; text it cannot hold is an error ([Barcodes](../data/Barcodes.md)) |
| `parseGs1(text)` | The application identifiers of a GS1 barcode's text |
| `isValidGs1CheckDigit(text)` | Whether the last digit is the GS1 check digit of the rest |
| `xslFoTransform(document, xslt, out, contentType)` | The PDF bytes of an `html-print` document (old name `xsl-fo`), a `Uint8Array`. `xslt` must be null and `out` is ignored. Throws when this server has no PDF engine, but not in a service that a data file of type `demo` calls: there an error is logged and a page that says it was not printed comes back |
| `markdownHtml(text, base)` | CommonMark as HTML, not sanitized; relative link and image destinations resolved against `base` when given. A markdown `javascript:`, `vbscript:` or link `data:` destination is written as `#` |
| `makeThumbnail(source, target, maxSize)` | Writes a PNG thumbnail of an image, no side over `maxSize` (256): `{width, height, contentType}`; null when the file is not an image, or is past the image services' limits (64 megapixels, 183 MiB) |
| `makeStickerThumbnail(source, target, maxSide, thumbSize)` | A chat sticker's picture checked before it is decoded: its format from its bytes (PNG, GIF or WebP only), its sides from its header (none over `maxSide`, 512), then decoded within 16 MiB and its still PNG thumbnail (`thumbSize`, 128) written: `{format, contentType, width, height, thumbWidth, thumbHeight}`, or `{reasonCode: badType or tooLarge, format, width, height}` |
| `makePdfPreview(source, target, maxSize, page)` | Writes a page of a PDF, from 1 (the first), as a PNG no side of which is over `maxSize` (1024): `{width, height, pages, contentType}`; a page the PDF does not have writes nothing and is 0 by 0, with the `pages` there are; null when the engine is missing, the PDF exceeds the document reader byte limit or it cannot open |
| `imageAvailable` | Whether this build can read images |
| `theme` | The theme composition adapter: `validate`, `render`, `engines`, `engineInfo`, `limits`, `sanitizeSvg`, `sanitizeRichText` ([Themes](../ui/Themes.md)) |

## `ec.logger`

The server log, by level. The last argument of each call may be a caught error, logged after the message as
`message: name: text`.

| Member | |
|---|---|
| `trace(message, thrown)`, `debug(message, thrown)`, `info(message, thrown)`, `warn(message, thrown)`, `error(message, thrown)` | A line at the level |
| `log(level, message, thrown)` | The level is a name (`trace`, `debug`, `info`, `warn`, `error`, `off`) or one of the level numbers; `off` and 0 log nothing |
| `logEnabled(level)` | Whether a message at the level would be written |
| `OFF_INT`, `FATAL_INT`, `ERROR_INT`, `WARN_INT`, `INFO_INT`, `DEBUG_INT`, `TRACE_INT`, `ALL_INT` | Java's level numbers: 0, 100, 200, 300, 400, 500, 600 and 2147483647. A number between two levels is the more severe one |

```js
try { send(order) } catch (err) { ec.logger.warn(`Could not send order ${orderId}`, err) }
```

## `ec.cache`

The named framework caches. A name the conf does not define is made with the default settings on first use.

| Member | |
|---|---|
| `getCache(name)` | The cache of the name |
| `getLocalCache(name)`, `getDistributedCache(name)` | `getCache(name)` |
| `cacheExists(name)` | Whether a cache of the name exists |
| `getCacheNames()` | The names of the caches |
| `clearAllCaches()` | Empties every cache |
| `clearCachesByPrefix(prefix)` | Empties the caches whose names begin with the prefix |
| `getAllCachesInfo(orderByField, filterRegexp)` | A row of statistics for each cache, for Tools |
| `makeElementInfoList(cacheName, orderByField)` | A row for each entry of a cache, for Tools |

A cache. Keys are text.

| Member | |
|---|---|
| `get(key)` | The value, or null |
| `put(key, value)` | Sets the value |
| `remove(key)` | Removes the key; whether it was there |
| `containsKey(key)` | Whether the key is there |
| `getAndPut(key, value)` | Sets the value; returns the one it had |
| `getAndRemove(key)` | Removes the key; returns the value it had |
| `putIfAbsent(key, value)` | Puts only when the key is not there; whether it put |
| `replace(key, value)` | Puts only when the key is there; whether it was |
| `getAll(keys)` | A map of those keys' values |
| `putAll(entries)` | Puts each entry of a map |
| `removeAll(keys)` | Removes those keys, or every entry with no argument |
| `clear()` | Removes every entry |
| `keySet()` | The keys |
| `size()` | How many entries |
| `getName()` | The cache's name |

## `ec.transaction`

The transaction of the default entity group, as Java's `TransactionFacade`. A service call manages its own
transaction ([JS-Service-Scripts](JS-Service-Scripts.md#transactions)); these are for a script that needs one of its
own.

| Member | |
|---|---|
| `isTransactionInPlace()` | Whether a transaction is in place |
| `begin(timeout)` | Begins a transaction (timeout in seconds, null for the default); whether this call began one. With one in place it joins it and returns false |
| `commit(began)` | Commits when `began` is true or not given; nothing when it is false. A transaction marked rollback-only is rolled back, which is an error |
| `rollback(began, message, error)` | Rolls back when `began`, else marks the transaction in place rollback-only |
| `rollback(message, error)` | Rolls back the transaction in place |
| `setRollbackOnly(message, error)` | Marks the transaction in place rollback-only |
| `suspend()` | Suspends the transaction in place; whether there was one |
| `resume()` | Resumes the suspended transaction |
| `getStatus()`, `status` | 0 active, 1 marked rollback-only, 6 no transaction (the numbers of `javax.transaction.Status`) |
| `getStatusString()`, `statusString` | Such as `Active (0)` |
| `runUseOrBegin(timeout, rollbackMessage, body)` | `body()` in the transaction in place, or in one of its own: committed when it returns, rolled back (or, joined, marked rollback-only) when it throws. Returns what `body` returns |
| `runRequireNew(timeout, rollbackMessage, body)` | `body()` in a new transaction, the one in place suspended until it ends |
| `isTransactionCacheActive()` | Whether the transaction cache is on |
| `initTransactionCache(readOnly)` | `ec.entity.startTxCacheDb(readOnly)` |
| `flushAndDisableTransactionCache()` | `ec.entity.stopTxCache()` |

```js
const began = ec.transaction.begin(null)
try {
    order.set("statusId", "OrderApproved").update()
    ec.transaction.commit(began)
} catch (err) {
    ec.transaction.rollback(began, "Error approving order", err)
    throw err
}

// the same, and a unit of work that commits whatever the caller's transaction does
ec.transaction.runUseOrBegin(null, "Error approving order", () => order.set("statusId", "OrderApproved").update())
ec.transaction.runRequireNew(60, "Error writing the log row", () => log.create())
```

A `begin` that joins takes nothing that must be given back, so `begin`, `try`, `commit(began)` is balanced.

## `ec.artifactExecution`

The stack of artifacts being run (screens, services, entities) and the authorization switches of the execution
context.

| Member | |
|---|---|
| `getStack()`, `getStackArray()` | The frames of the artifact stack, top first, each `{name, typeEnumId, actionEnumId}` |
| `peek()` | The top frame, or null |
| `push(name, typeEnumId, actionEnumId, requiresAuthz)` | Pushes a frame, checked as any is; throws when the user is not authorized. The type and action are Java's enum ids (`AT_OTHER`, `AUTHZA_VIEW`) or their short forms. The caller pops it |
| `pop()` | Removes the top frame |
| `getStackNameString()` | The artifact names on the stack, top first, joined with `, ` |
| `isPermitted(name, artifactType, action)` | Whether the user may reach one artifact |
| `isPermittedOwn(name, artifactType, action, artifactAuthzId?)` | With an ID, only the winning grant with that ID counts.  The same question of the user's own authorization records: nothing is inherited from the frames on the stack, so a screen mounted under another app's inheritable always-allow can ask whether the user holds an artifact's grant themselves (the System screens' instance administrator sections, `tools/template/AdminMount.js`). It is asked with authorization required even where a caller disabled it (a `disableAuthz()` call, a job), so a deny or no record is false there too; a job's run-as user is asked, and a call with no user is allowed only by the records of every user (`ALL_USERS`) |
| `disableAuthz()` | Authorization is not checked in this execution context until `enableAuthz()`. Returns whether it was already disabled |
| `enableAuthz()` | Checks authorization again |
| `authzDisabled()` | Whether authorization is disabled, by a script or by the caller (a call with `disableAuthz()`, a job); changes nothing |
| `authzLocked()` | Whether a preview's proposed screen text runs here, on its allow-list host ([JS-Screen-Scripts, In a preview of proposed text](JS-Screen-Scripts.md#in-a-preview-of-proposed-text)): `disableAuthz()`, a find's or a service call's, and a change of user are refused then. Framework template code asks it before a read it would otherwise make with authorization off; it, `isPermitted` and `isPermittedOwn` are the `ec.artifactExecution` members the proposed text may call |
| `disableEntityEca()` | Entity ECA rules do not run for this execution context's writes. Returns whether they were already disabled |
| `enableEntityEca()`, `entityEcaDisabled()` | Runs them again; whether they are disabled |
| `disableTarpit()` | No hit of this execution context is counted against a tarpit until `enableTarpit()`. Returns whether it was already disabled |
| `enableTarpit()` | Counts hits again |
| `setAnonymousAuthorizedAll()`, `setAnonymousAuthorizedView()` | What runs under the top frame is authorized for an anonymous user, for every action or for view |
| `runAsSystem(body)` | `body()` with no user and authorization off, in a fresh execution context that shares the transaction; the caller's user and authorization come back after. A login of the caller in `body` is as narrow as the caller is (an access token's scope, what they turned off for agents); of another user, whole. Only a service's own code may call it ([Attack-Surface](../security/Attack-Surface-Web.md#the-system-scope)) |
| `runAsLogin(username, body)` | `body()` logged in as the user, in a fresh execution context that shares the transaction, with authorization on whatever the caller disabled and nothing inherited from the artifacts above (an `anonymous-all` service's grant); what narrows the caller's session (what its user turned off for agents, a narrow credential's scope) narrows it too. For work on a user's behalf, in a job or a person's request: the caller's own session is not touched. Throws an `AuthenticationRequired` error (its `moquiErrorKind`) when the user cannot log in, and `body` does not run. The shared map is the scope's own, so return what the caller needs of it. Only a service's own code may call it, as `runAsSystem`; `body` itself is under no service, so what only a service's own code may do (`runAsSystem`) goes in a service it calls |
| `runAsUser(location, body)` | `body()` as the current user with authorization on, whatever disabled it, with the screen at `location` checked for all actions and pushed under it |
| `getFindFiltersForUser(entityName)` | The `EntityFilter` records that apply to a find on the entity, those of an included set with that set's id; null when none do. A record held through a relationship (`filter-through`) has none of its own |

```js
const already = ec.artifactExecution.disableAuthz()
try {
    account = ec.entity.find("moqui.security.UserAccount").condition("userId", userId).one()
} finally {
    if (!already) ec.artifactExecution.enableAuthz()
}
```

## `ec.entity`

Records by entity name: finds, values, lists, conditions, and the data loader and writer.

### The facade

| Member | |
|---|---|
| `find(entityName)` | A find builder ([EntityFind](#entityfind)) |
| `makeValue(entityName)` | A new value that is not in the database ([EntityValue](#entityvalue)) |
| `lockGrantPeriods(entityName, ownerId, subjectId)` | Locks a group and a user or permission, or a number (`moqui.call.PhoneNumberUser`), presenter session (`moqui.agent.AgentPresenterDirector`) or mail account (`moqui.basic.email.EmailAccountUser`) and a user until the transaction ends. Supply the full entity name. Take it before reading a period for update, so the read and the write lock in the writers' order. Needs a transaction |
| `fastFindOne(entityName, useCache, disableAuthz, ...pkValues)` | The value of the primary key values, in the entity's key order (also as one array); null with fewer values than key fields |
| `createBulk(values)` | Creates each value, in order |
| `sequencedIdPrimary(seqName, staggerMax, bankSize)` | The next id of a sequence name, as text. No stagger is 0, no bank size 50 |
| `tempSetSequencedIdPrimary(seqName, nextSeqNum, bankSize)` | Pins the next ids of an entity or sequence name to `nextSeqNum` through `nextSeqNum + bankSize`, for the whole server. For tests |
| `tempResetSequencedIdPrimary(seqName)` | The next id of the sequence comes from the database again |
| `vectorStatus(entityName, fieldName)` | Whether a `type="vector"` field can be used now: `{entityName, fieldName, available, reason, profile, dimensions, frameworkFilled, embedsText}` ([Vector-Search.md](../data/Vector-Search.md)) |
| `vectorFields()` | That status for every vector field of the entity model |
| `setVector(entityName, pk, fieldName, value)` | Sets the vector of one row of a field with no `embed-from`: an array of numbers, text to embed, or null to clear. `pk` is a map, or the one value of a one-key entity. True when the row was there. Needs update authorization |
| `embedPendingVectors({entityName, fieldName, limit})` | One round of the vector fill job, as `[{entityName, fieldName, read, embedded, unchanged, empty, failed, skipped, error}]`; with no field named, every framework-filled field that is available |
| `vectorBacklog({entityName, fieldName})` | How many rows wait for the fill job, as `[{entityName, fieldName, pending}]` |
| `addJsonKeyIndex(entityName, fieldName)` | Makes the index for the ranges and the order of one key of a `type="json"` field (`customFields.weight:number-decimal`) while the table is written to. True when it is there; false when the database did not make it, which is logged. An error with a transaction open: call it from a service with `transaction="ignore"` registered on commit ([Custom-Fields.md](../data/Custom-Fields.md#indexes)) |
| `getCustomFields(entityName, all)` | The custom fields defined for an entity that the user sees, ended ones too, in the order they are shown; with `all` every one, for what a service does of itself and shows nobody ([Custom-Fields.md](../data/Custom-Fields.md#definitions)): `customFieldId`, `name` (`customFields.weight`), `key`, `typedKey`, `label`, `help`, `type`, `required`, `defaultValue`, `minValue`, `maxValue`, `maxLength`, `showInList`, `isFilter`, `isIndexed`, `typeFieldName`, `recordTypes`, `screens`, `options` (`{value, label, ended}`), `maySee`, `mayChange`, `ended`, `record` (`{entityName, text}` of a user or party) |
| `getCustomFieldEntityNames()` | The entities that have `customFields`, no views: what a custom field may be of |
| `customFieldAuditCondition(entityName)` | A condition for a find of `EntityAuditLog` that leaves out the changes of the custom fields the user does not see, those with no definition among them, of one entity or a list of them; null when they see them all. For every list of an entity's changes: `find.condition(ec.entity.customFieldAuditCondition("mantle.order.OrderHeader"))` |
| `watchRecord(entityName, pk, {focus, viewers})` | The part of the page being made now shows the record, for one no find read ([Entity-Watch](../logic/Entity-Watch.md)): its tab is told when it changes. With `focus: true` it is what the screen is about, so those who have it open see each other, unless `viewers` is false. Call it only after the screen's own check that the user may see the record: it is the word for that, by which a form of the record may be filled in with others. `pk` is a map, or the one value of a one-key entity. False when nothing is watched here |
| `noteChanged(entityName, pk, fieldNames)` | Tells the tabs that show the record that it changed, after a write with SQL of your own: when the transaction commits, or now with none. The entity facade's own writes are told without it |
| `getWatchers(entityName, pk)` | The open tabs whose screen is about the record, as `[{userId, tabId, visible, editing, read, mark}]`; `tabId` is null for a user at another member of the cluster, `read` is true when the page had the record to show (a find with its user's own authorization gave it, or `watchRecord` named it) and false when its `<context>` only names it, and `mark` stands for the user where a form is edited together. Whether the user asking may see those people is not checked: `org.moqui.ui.WatchServices.get#People` does |
| `getLastChange(entityName, pk)` | Who made the last change those tabs were told of, `{userId, millisAgo}`; null when there was none or no user made it |
| `clearWatches({sessionId, userId, tabId, scope})` | Drops the watches of a session, of all of a user's tabs, of one tab (`userId` and `tabId`), or of one part of it (`scope` too) |
| `dropJsonKeyIndex(entityName, fieldName)` | Drops that index; true when it is gone. As above, not with a transaction open |
| `conditionFactory`, `getConditionFactory()` | The condition factory ([Conditions](#conditions)) |
| `getDataDocuments(dataDocumentId, condition, fromUpdateStamp, thruUpdateStamp)` | The documents of a `DataDocument`, as plain objects; the condition is one of the factory or a map of alias to value |
| `getEntityDataDocument()` | Java's `EntityDataDocument`: `getDataDocuments(id, condition, from, thru)`, `unheldEntityName(id)` (the entity in the document whose records no entity filter holds to the user's organizations, so they read no row of its view; null when there is none), `writeDocumentsToFile(path, ids, condition, from, thru, pretty)`, `writeDocumentsToDirectory(...)`, `writeDocumentsToWriter(writer, ...)`, and `writeUserDocumentsToWriter(writer, ...)`, the rows the user's own find reads (the entity filters of the running artifact), where the others read every row; each write gives the count |
| `getValueListFromPlainMap(graph, entityName)` | A graph of plain maps flattened to a list of unpersisted values, inheriting keys and skipping read-only relationships |
| `makeDataLoader()`, `makeDataWriter()` | The builders [below](#data-loader-and-writer) |
| `startTxCacheDb(hold)` | Enters the transaction cache on this thread; `hold` must be true (writes never reach the database). A second start while one is active is an error |
| `stopTxCache()` | Leaves it; nothing when none is active |
| `isTxCacheActive()` | Whether one is active on this thread |
| `databaseTimeZone` | `UTC`, the time zone of the database timestamps |
| `getDatabaseConfName(entityName)` | The `database-list` name of the database the entity's group is on (`postgres` for the embedded cluster) |
| `getEntityGroupName(entityName)` | The entity's group, null for no such entity |

### EntityFind

A find builder. Each chain method changes the builder and returns it. A run (`one()`, `list()`, `count()`) leaves
the find as it was, so it can run again. Every condition is ANDed with the others as written, so a field equal to two
values finds nothing; only `condition(field, value)` called again for a field replaces its earlier value (or a map's),
as Java's does. A security condition is best a condition object or `condition(field, operator, value)`, which no later
call replaces. `one()` with the whole primary key applies the equalities set on their own beside the key
(`condition(field, value)`, an `entity-find-one`'s `field-map`): a scope check written so (an owner, a parent) refuses
the row. The entries of a map (`condition({...})`, the context of an `entity-find-one` with no field-map) on fields other
than the key are left out, as Java's simple map: code passes a key map with more in it. Write a scope check beside a
full key as `condition(field, value)`, never in the key's map.

A key of a `type="json"` field is a name wherever a field is one here: `customFields.severity`, or with the type it
compares as `customFields.weight:number-decimal` ([Custom-Fields.md](../data/Custom-Fields.md#reading-one-key)). A value
that selected it holds it as `customFields.weight`. In a map of conditions a name of the field that is not a key is left
out as any unknown name is; alone it is an error. The field itself is a map no condition compares, so a value for it is an
error either way; the context (`condition(ec.context)`) and a search form's input leave it out.

A name in a map (`condition({...})`) that is not a field of the entity is left out by a read: `one()`, `list()`, `count()`
and the rest. **A bulk change refuses it**: `deleteAll`, `updateAll` and `purge`, and `entity-delete-by-condition`, throw an
error that names the entity and the names before a row is read, as a mistyped name would take every row. The context and a
search form's input hold names of their own, so theirs say nothing; a bulk change by one of those is refused when none of
the entity's fields is in it and the find has no other condition, or when it has a value for a json field itself
(`customFields`), which a read leaves out. `find(entity).deleteAll()`, with no condition asked for, takes every row. An
entity-auto `delete#` with `*` in its key goes by the fields and the keys of a json field (`customFields.severity`) given,
and is refused when names the entity does not have are all that is given beside the key.

| Member | |
|---|---|
| `condition(field, value)` | The field equals the value; a null value is `IS NULL`. Replaces an earlier `condition(field, value)` or map entry for the field |
| `condition(field, operator, value)` | A comparison; the operators are [below](#conditions). An unknown one is an error |
| `condition(map)` | Each entry as an equals condition (a later `condition(field, value)` replaces it), a name that is no field left out by a read and refused by a bulk change; beside the whole primary key, `one()` leaves out the entries on other fields. A list is an error: make one condition of it with `makeCondition(list)` |
| `condition(condition)` | A condition of the factory; null is skipped |
| `conditionToField(field, operator, toField)` | One field against another |
| `conditionDate(fromField, thruField, moment)` | Rows in effect at the moment (now when empty): from is null or not after it, thru is null or after it |
| `havingCondition(condition)` | A condition on aggregate aliases of a view entity, one of the factory or a map; null is skipped |
| `searchFormMap(inputs, defaultParameters, skipFields, defaultOrderBy, alwaysPaginate, genericInput)` | The conditions, order and page a search form's inputs give (`name`, `name_op`, `name_not`, `name_ic`, `name_from`, `name_thru`, `orderByField`, `pageIndex`, `pageSize`); what it applied is put in the context. The inputs take no condition or order on a password field, nor an order on an encrypted field or a `skipFields` one; an encrypted field takes only an `equals`, and none at all with `genericInput` (a find whose entity the request named) |
| `searchFormInputs(inputFieldsMapName, defaultOrderBy, alwaysPaginate)` | `searchFormMap` over the context, or over the map of that name in it |
| `searchFormInputs(inputFieldsMapName, defaultParameters, defaultOrderBy, alwaysPaginate)` | The same with default parameters |
| `requireSearchFormParameters(require)` | The find gives nothing unless the search form inputs give a condition |
| `selectField(fields)`, `selectFields(fields)` | The fields to read: comma separated text or a list |
| `orderBy(fields)` | Comma separated text or a list; `-` before a field is descending, `^` ignores case |
| `orderByKey()` | The primary key as the order, after any given before; nothing for a view. For a read whose first of several rows must be the same one each time |
| `limit(limit)`, `offset(offset)` | The page; null is none |
| `offset(pageIndex, pageSize)` | The offset `pageIndex * pageSize`; does not set the limit |
| `distinct(flag)` | Distinct rows |
| `useCache(flag)` | Through the entity cache; null leaves the entity's own setting |
| `useClone(flag)` | Reads from a clone datasource of the entity's group when one is open |
| `forUpdate(flag)` | Locks the rows for update |
| `forNoKeyUpdate(flag)` | Locks with Postgres's `FOR NO KEY UPDATE`, which does not block another transaction's foreign key check on the rows; other databases lock for update |
| `disableAuthz()` | The find is not checked or filtered by authorization |
| `resultSetType(type)` | 1003 forward only (the default), 1004 or 1005 scrolling, for `iterator()` |
| `resultSetConcurrency(concurrency)` | Accepted; an iterator is read only |
| `fetchSize(size)`, `maxRows(rows)` | Accepted and not used |
| `copy()` | A copy of the find, so a page's `list()` and the `count()` of all rows can both run |
| `one()` | The one value, or null |
| `oneMaster(master)` | The value with the related records of a master definition (`default`), as a plain object; null for none |
| `nearest(fieldName, options)` | The rows nearest to a text or vector by a `type="vector"` field, nearest first, among the rows the conditions allow: `options` is the text, an array of numbers, or `{text | vector, limit, minScore}`. The find then has its own order and limit, and `list()` is its only run ([Vector-Search.md](../data/Vector-Search.md)) |
| `nearestScores()` | The cosine similarity of each row of the last `list()` of a nearest find, in the rows' order |
| `list()` | The rows ([EntityList](#entitylist)) |
| `listMaster(master)` | Each row with the related records of a master definition, as plain objects |
| `iterator()` | The rows through a database cursor ([EntityListIterator](#entitylistiterator)) |
| `count()` | How many rows match |
| `updateAll(fieldsToSet)` | Sets the fields on each row found and updates the ones that change; how many were updated. Each row's ECA rules run |
| `deleteAll()` | Deletes the rows; how many. Each row's ECA rules run: with none (and no data feed keeping values), the rows are read a chunk at a time by primary key and each chunk deleted in one statement |
| `purge(maxSeconds, chunkSize)` | Deletes the rows a chunk at a time by primary key, each chunk committed on its own; a failed chunk is logged and passed over, and no chunk begins after `maxSeconds`. How many rows the committed chunks deleted |
| `getEntityName()` | The entity of the find |
| `getSelectFields()` | The fields selected, empty for all |
| `getLimit()`, `getOffset()` | The limit and offset, or null |
| `getPageIndex()`, `getPageSize()` | `offset / pageSize`, 0 with no offset; the limit, 20 with none |
| `getResultSetType()` | The type set, 1003 by default |
| `getFetchSize()`, `getMaxRows()` | null |
| `getQueryTextList()` | The SQL the find ran, without its bound values |
| `selectFormFields(formName)` | The fields of a form-list, for its `entity-find`; generated code only |

```js
const orders = ec.entity.find("mantle.order.OrderHeader")
    .condition("statusId", "in", ["OrderPlaced", "OrderApproved"])
    .condition("placedDate", "greater-equals", fromDate)
    .conditionDate("fromDate", "thruDate", null)
    .orderBy("-placedDate")
    .limit(20)
    .list()
for (const order of orders) { /* order.orderId, order.get("grandTotal") */ }

const header = ec.entity.find("mantle.order.OrderHeader").condition("orderId", orderId).useCache(true).one()
if (header == null) { ec.message.addError(`Order ${orderId} not found`); return }
```

### EntityValue

One record. A field reads and writes as a property (`value.statusId`, `value["statusId"]`) and with `get` and `set`.
A method wins over a field of the same name. A relationship name also reads as a property: the related value for a
`one` relationship, the list for a `many`. `Object.keys(value)` gives the fields the value holds. `==` on two values
is identity; `equals` compares them. A value a method returns as itself (`value.create()`, `setAll`) is the same
object; a record read back another way (from the context or a map) after a script has handled about a thousand other
records may be a second object over the same record, its fields shared, so compare records with `equals`.

| Member | |
|---|---|
| `get(field)` | The field, a localized field in the user's locale; a relationship name gives the related value or list; null for any other name |
| `set(field, value)` | Sets the field, converting text to the field's type; returns the value. A `type="json"` field takes the keys of the map given and keeps its others, a null one goes; a key compared as a number or a date is named with its type, `{"weight:number-decimal": "2.50"}`, which checks the value and stores it in one form ([Custom-Fields.md](../data/Custom-Fields.md#writing)); a change inside the map it holds is no change |
| `setString(field, value)`, `setBytes(field, value)` | `set` |
| `setFields(fields, setIfEmpty, namePrefix, pks)` | Sets the entity's fields from a map or another value: empty values too with `setIfEmpty`; from names with the prefix; `pks` true for the key fields only, false for the others, null for all |
| `setAll(fields)` | `setFields(fields, true, null, null)` |
| `setSequencedIdPrimary()` | Sets the single primary key field to the entity's next sequenced id |
| `setSequencedIdSecondary()` | Sets the last key field to the next number within the other key fields |
| `create()` | Inserts the record |
| `update()` | Writes the fields that changed since the value was read or last written |
| `createOrUpdate()`, `store()` | Updates when the record is there, else creates |
| `delete()` | Deletes the record |
| `refresh()` | Reads the row of the primary key again and replaces the fields. False, and unchanged, when there is no row |
| `getEntityName()`, `resolveEntityName()` | The full entity name |
| `getEntityNamePretty()`, `resolveEntityNamePretty()` | The short entity name in words (`OrderPart` is `Order Part`) |
| `isField(name)` | Whether the entity has a field of the name |
| `isFieldSet(name)` | Whether the value holds the field, null or not |
| `isFieldModified(name)`, `isModified()` | Whether the field, or any field, changed since the value was read or last written |
| `isFieldGiven(name)` | Whether the code holding the value set the field, to what it held or not: each field held on a value not read, each one set since on one read. In an entity ECA rule, whether the write's caller gave it, not the update filling it in from the stored row |
| `isUnreadable(name)` | Whether the field is encrypted and could not be decrypted, so it reads as a placeholder. Ask before a secret is used: nothing is compared with, signed with or sent a value that did not open |
| `getOriginalDbValue(name)` | What the field held when the value was read or last written |
| `getPrimaryKeys()` | The primary key fields as a map |
| `getPrimaryKeysString()` | The primary key values joined by `::` |
| `containsPrimaryKey()` | Whether every primary key field has a value |
| `getMap()` | The fields as a plain object |
| `getPlainValueMap(dependentLevels)` | The fields without the nulls, with `_entity`, and the dependent relationships' values down `dependentLevels` |
| `getMasterValueMap(master)` | The value with the related records of a master definition (`default`), as plain objects |
| `entrySet()` | Each field as `{key, value, getKey(), getValue()}` |
| `mapMatches(fields)` | Whether each entry of the map equals the value's field |
| `equals(other)` | The same entity with the same field values |
| `compareTo(other)` | By entity name, then the primary key fields, then the others: negative, zero or positive |
| `cloneValue()` | A separate value with the same entity and fields |
| `isMutable()` | true |
| `getNoCheckSimple(field)` | `get` |
| `getString(field)`, `getBoolean(field)`, `getLong(field)`, `getDouble(field)`, `getBigDecimal(field)`, `getTimestamp(field)`, `getDate(field)`, `getTime(field)`, `getBytes(field)` | The field converted to the type, null for none |
| `findRelated(relationship, byAndFields, orderBy, useCache, forUpdate, forNoKeyUpdate)` | The related rows, as a list |
| `findRelatedOne(relationship, useCache, forUpdate, forNoKeyUpdate)` | The related value, or null |
| `findRelatedCount(relationship, byAndFields, useCache)` | How many related rows |
| `findRelatedFk(skipEntities)` | The rows of every entity that holds a foreign key to this value, as one list; skip by full name, short alias or entity name, in an array or a `Set` |
| `deleteRelated(relationship)` | Deletes the related rows |
| `deleteWithRelated(relationships)` | Deletes the rows of the named `many` relationships, then this value. False, with nothing deleted, when rows of another entity still reference it |

The setters and the writes return the value, so they chain:

```js
const item = ec.entity.makeValue("mantle.order.OrderItem")
    .setAll({ orderId, orderPartSeqId: "01", productId, quantity: 2 })
    .setSequencedIdSecondary()
    .create()

const order = ec.entity.find("mantle.order.OrderHeader").condition("orderId", orderId).forUpdate(true).one()
order.statusId = "OrderApproved"
order.update()
```

### EntityList

The rows of a find. It reads as an array: `list[0]`, `list.length`, `for (const row of list)`, a spread. A field set
on a row is kept in the list.

The methods that filter or order change the list itself and return it. The Array methods that give a new array in
JavaScript (`map`, `filter`, `slice`, `concat`, `toSorted`, `toReversed`, `flat`, `flatMap`) give a plain array of the
rows and leave the list as it was.

| Member | |
|---|---|
| `length`, `size()`, `isEmpty()` | How many rows; whether none |
| `get(index)`, `[index]` | The row; null outside the rows |
| `first()`, `getFirst()`, `last()` | The first or last row, null for an empty list |
| `filterByAnd(fields)`, `filterByAnd(name, value, ...)` | The list keeps the rows that match every field |
| `removeByAnd(fields)` | The list drops the rows that match |
| `filterByCondition(condition, include)` | The list keeps the rows the condition matches, or with `include` false those it does not |
| `filterByDate(fromField, thruField, moment, ignoreIfEmpty)` | The list keeps the rows in effect at the moment (now for none); `fromDate` and `thruDate` by default |
| `filterByLimit(offset, limit)` | The list keeps `limit` rows from `offset` |
| `filterByLimit(inputFieldsMapName, alwaysPaginate)` | The same by the `pageIndex` and `pageSize` of the context, or of the map of that name in it |
| `orderByFields(fields)` | The list ordered by each field in turn (a list or comma separated text), `-` for descending |
| `sort(compare)`, `reverse()` | The list sorted or reversed in place |
| `findByAnd(fields)`, `findByAnd(name, value, ...)` | A new list of the rows that match |
| `getPartialList(offset, limit)` | A new list of `limit` rows from `offset` (0-based), sharing the rows |
| `cloneList()` | A new list of copies of the rows |
| `indexMatching(fields)` | The index of the first row that matches, -1 for none |
| `add(value)`, `add(index, value)`, `addAll(values)` | Adds rows; true |
| `addIfMissing(value)`, `addAllIfMissing(values)` | Adds a value no row equals |
| `remove(index)`, `remove(value)` | By index: the row removed, or null. By value: whether one was removed |
| `set(index, value)` | Replaces a row; the row it had |
| `move(fromIndex, toIndex)` | Moves a row |
| `clear()` | Removes every row |
| `push(...)`, `pop()`, `shift()`, `unshift(...)`, `splice(...)` | As on an array; they change the list |
| `getValueMapList()` | Each row's `getMap()` |
| `getPlainValueList(dependentLevels)` | Each row's `getPlainValueMap(dependentLevels)` |
| `getMasterValueList(master)` | Each row's `getMasterValueMap(master)` |
| `forEach`, `find`, `findIndex`, `findLast`, `findLastIndex`, `some`, `every`, `reduce`, `reduceRight`, `includes`, `indexOf`, `lastIndexOf`, `join`, `at`, `entries`, `keys`, `values` | As on an array of the rows |
| `map`, `filter`, `slice`, `concat`, `flatMap`, `flat`, `toSorted`, `toReversed` | As on an array; the result is a plain array |
| `toJSON()` | The rows, so `JSON.stringify(list)` writes them |

```js
const active = ec.entity.find("mantle.party.PartyRole").condition("partyId", partyId).list()
    .filterByDate("fromDate", "thruDate", null)       // the list itself, filtered
const roleIds = active.map((row) => row.roleTypeId)   // a plain array
```

### EntityListIterator

A find's rows through a database cursor, so a long result is never held whole. It reads forward only unless the
find's `resultSetType` is 1004 or 1005, or the find is for update; a move back or a jump on a forward-only iterator
throws. `for (const row of iterator)` reads it. Close it when done; it closes itself after its last row and at the
end of the script.

| Member | |
|---|---|
| `next()` | The next row; null after the last |
| `hasNext()` | Whether a row follows |
| `previous()`, `hasPrevious()` | The row before, null before the first; whether there is one |
| `nextIndex()`, `previousIndex()` | The indexes of the rows `next()` and `previous()` would give |
| `first()`, `last()` | Moves to the first or last row; false when there is none |
| `beforeFirst()`, `afterLast()` | Moves before the first row or after the last |
| `absolute(rowNum)` | Moves to row `rowNum`, 1-based, from the end when negative; true when on a row |
| `relative(rows)` | Moves by a number of rows; true when on a row |
| `currentIndex()` | The current row, 1-based; 0 before the first |
| `currentEntityValue()` | The current row, or null |
| `setFetchSize(rows)` | How many rows the cursor fetches at a time |
| `getCompleteList(closeAfter)` | Every row as a list: from the first when the find scrolls, else from here on |
| `getPartialList(offset, limit, closeAfter)` | Up to `limit` rows from row `offset`, 1-based from the first |
| `writeXmlText(writer, prefix, dependentLevels)` | Writes each row as its XML element to an object with a `write` method; the records written |
| `writeXmlTextMaster(writer, prefix, masterName)` | The same with the records of a master definition |
| `close()` | Closes the cursor |

### Conditions

`ec.entity.conditionFactory` makes condition objects for `EntityFind.condition`, `havingCondition`,
`filterByCondition` and `getDataDocuments`.

Operators are names: `equals` (`=`), `not-equals` (`!=`, `<>`), `less` (`<`), `greater` (`>`), `less-equals` (`<=`),
`greater-equals` (`>=`), `like`, `not-like`, `contains`, `not-contains`, `begins`, `in`, `not-in`, `between`,
`not-between`, `is-null`, `is-not-null`. Java's other spellings are taken too: `not-equal`, `less-than`, `greater-than`,
`less-than-equal-to`, `greater-than-equal-to`, `IN`, `NOT IN`, `BETWEEN`, `LIKE`, `NOT LIKE`, `IS NULL`, `IS NOT NULL`.
The value of `in` and `not-in` is a list or comma separated text; of `between` and `not-between` a list of the low and the
high value. The join operators are `and` and `or`.

`like` is SQL `LIKE`: the value is the pattern, its `%` and `_` wildcards, on every field (a `text-fts` one too) and
every database. `contains` (the text anywhere in the field), `not-contains` and `begins` (the field starts with it) take
the text as typed: its `%`, `_` and `!` are those characters, escaped, and the SQL is `LIKE ? ESCAPE '!'`. Search text a
user typed goes in `contains` or `begins`, never into a `like` pattern; with `ignoreCase` (or `.ignoreCase()`) either
compares without regard to case. A null value of any of these is `IS NULL` (`IS NOT NULL` for the negations), as for
`equals`, and an empty text matches every row whose field is not null (`contains ''` is `LIKE '%%'`): leave the condition
out for an empty search, as an `econdition`'s `ignore-if-empty="true"` does. For a search box over several fields,
`makeContains(fields, text)` makes every word match one of them. Full-text search is the search facade's ([`ec.search`](#ecsearch)), not a find operator.

```js
ec.entity.find("moqui.agent.AgentConversation")
    .condition(ec.entity.conditionFactory.makeCondition("title", "contains", "50%", false, true))
    .list(); // titles with "50%" in them, any case
```

| Member | |
|---|---|
| `makeCondition(field, operator, value, orNull, ignoreCase)` | A comparison; with `orNull` the field may also be null; with `ignoreCase` text compares without regard to case |
| `makeCondition(left, joinOperator, right)` | Two conditions joined: `makeCondition(a, "or", b)`. A map as the right side is its entries as equals conditions; null is skipped |
| `makeCondition(conditions, joinOperator, mapOperator, mapJoinOperator)` | A list joined (`and`). A map or a record in the list is its entries compared with `mapOperator` (`equals`) and joined by `mapJoinOperator` (`and`); null is skipped, and anything else is an error |
| `makeCondition(fields, operator, joinOperator)` | The entries of a map compared with `operator` (`equals`) and joined by `joinOperator` (`and`) |
| `makeConditionToField(field, operator, toField)` | One field against another |
| `makeConditionDate(fromField, thruField, moment, ignoreIfEmpty, ignore)` | From and thru date fields that cover the moment, or now; null when ignored |
| `makeConditionWhere(sql)` | A SQL fragment used as written; null for empty text |
| `makeConditionExists(entityName, on, condition)` | A record of that entity (no view) names the row and meets the condition: `on` is a map of a field of the find to one of the record, and `condition` a condition on the record, a map of equalities, or nothing for any record. The database answers it row by row, so there is no list of ids. Such a find is never cached, whatever `useCache` or the entity says, as a write of the other entity would not reach the cache. The record is read without the entity filters, as with [`_exists`](Practices-App-Dev.md#service-implementations) in a `filterMap` |
| `makeContains(fields, text)` | A search by word: every word of the text (split on spaces, the first 10) `contains` in one of the fields (a list, or one name), ignoring case and taken as typed; null when the text has no word, so an empty search adds no condition |
| `getTrueCondition()` | A condition every row meets |
| `comparisonOperatorFromEnumId(enumId)` | The operator name of a `ComparisonOperator` enumeration id (`ENTCO_LESS` is `less`), or null |
| `makeActionConditionDirect(field, operator, from, value, toField, ignoreCase, ignoreIfEmpty, orNull, ignore)` | The condition of one `econdition` element, null when skipped; generated code only |

A join operator is `and` or `or`, in any case, or empty for `and`; any other (a typo such as `"OR "`) is an error, where Java
took it as `and`.

A condition:

| Member | |
|---|---|
| `ignoreCase()` | The comparison ignores case; returns the condition |
| `mapMatches(fields)` | Whether a map or entity value meets the condition. A SQL fragment cannot be checked |
| `mapMatchesAny(fields)` | Whether it meets any one comparison of the condition |
| `mapKeysNotContained(fields)` | Whether the condition names none of the map's keys |
| `populateMap(map)` | Puts the fields the condition requires to equal a value in the map given (or a new one), and returns it |
| `toString()` | The condition as text, for a log line |

```js
const cf = ec.entity.conditionFactory
const open = cf.makeCondition("statusId", "in", ["OrderPlaced", "OrderApproved"])
const mine = cf.makeCondition([{ customerPartyId: partyId }, { salesRepPartyId: partyId }], "or")
const orders = ec.entity.find("mantle.order.OrderHeader").condition(cf.makeCondition(open, "and", mine)).list()
```

### Data loader and writer

`ec.entity.makeDataLoader()` loads entity data text or files. Each setter returns the loader.

| Member | |
|---|---|
| `location(location)`, `locationList(locations)` | Files to load |
| `xmlText(text)`, `csvText(text)`, `jsonText(text)` | Text to load |
| `dataTypes(types)` | The data file types to load (`seed`, `demo`, ...) |
| `componentNameList(names)` | Only the data files of these components |
| `defaultValues(values)` | Field values for records that do not set them |
| `csvEntityName(name)`, `csvFieldNames(names)`, `csvDelimiter(char)`, `csvCommentStart(char)`, `csvQuoteChar(char)` | How CSV text is read; the field names are for text with no header line |
| `transactionTimeout(seconds)` | The timeout of each of the load's transactions |
| `useTryInsert(flag)` | Accepted and not used |
| `onlyCreate(flag)` | Leave records that are there as they are |
| `dummyFks(flag)` | Create a dummy record for a foreign key that points nowhere |
| `disableEntityEca(flag)`, `disableAuditLog(flag)`, `disableFkCreate(flag)`, `disableDataFeed(flag)` | Switch each off for the load's own writes: not for another thread's, and back on when the load ends. Under `disableEntityEca` the `UserSecurityChecks` rules still run, and so does the rule that a stored secret is cleared when its endpoint's address changes |
| `messageNoActionFiles(flag)` | With false, no message for a file that had nothing to load |
| `restoreSnapshot(flag)` | The import of a data snapshot ([Database](../tools/Database.md#export-and-snapshots)): the load goes on past a record it cannot store and counts it in the failures; it leaves out the entities a snapshot does not bring, runs no service element, replaces no row of a history and lowers no sequence. It commits as it goes |
| `restrictSensitiveEntities(flag)` | Refuse records of the entities no generic write takes (`WebUtilities.isGenericWriteRefused`), service elements, and a `UserAccount` record that sets a password field (`currentPassword`, `passwordSalt` and the rest), or that empties one or changes an identity field (`username`, `emailAddress`, `disabled` and the rest) of an account that is there; a new account may set the identity fields and have empty password fields. Tools' Data Load sets it, the seed and component loads do not |
| `protectUserAccounts(flag)` | With `restrictSensitiveEntities`, false takes a changed identity field of an account that is there after all; true is what a restricted load does without it |
| `confirmDemoData(flag)` | With true, demo data loads on an instance whose purpose is production too. Without it `load` throws there when the load has demo data: the message names the demo accounts, whose passwords are published, and nothing loads |
| `demoDataWarning()` | That message ahead of the load, to show and have confirmed; null when there is nothing to confirm |
| `load(messages, failures, skipped)` | Loads; the number of records. The messages are added to an array given. As Java, the load sets the caller's transaction aside and loads each text and file in a transaction of its own. A file or location that fails (a directory's file included) is logged, named in the messages and added to a `failures` array given as `{location, reason}`, and the next one loads. A text that fails loads nothing and throws: the message names the text, the record (`Could not store moqui.basic.Enumeration [enumId=X]`) and the database's reason. With `restoreSnapshot` there is also a failure for each entity with records that did not load (or service named by an element), with how many in `records` and the first of them named in its reason, and `skipped` gets the entities left out by rule, as `{entityName, records, reason}` |
| `check()`, `check(messages)` | Compares the data with the database and writes nothing: the messages of what did not match, or with an array the fields checked |
| `checkInfo()`, `checkInfo(diffInfoList, messages)` | A row for each record not found and each field that did not match, or with arrays the fields checked |
| `list()`, `list(messages, failures)` | The values of the records the data has, with nothing written; a location that fails is in the arrays given, as for `load` |

`ec.entity.makeDataWriter()` writes records as entity data. Each setter returns the writer.

| Member | |
|---|---|
| `fileType(type)` | `XML`, `JSON` or `CSV` |
| `entityName(name)`, `entityNames(names)`, `allEntities()` | The entities to write |
| `skipEntityName(name)`, `skipEntityNames(names)` | Entities to leave out |
| `dependentRecords(flag)`, `dependentLevels(levels)` | The dependent records with each record |
| `master(name)` | The records of a master definition with each record |
| `prefix(prefix)` | A prefix of the element names |
| `filterMap(fields)` | Only the records that match |
| `orderBy(fields)` | The order of the records |
| `fromDate(date)`, `thruDate(date)` | Only the records last updated in the range |
| `isoDateTime(flag)` | Timestamps as ISO-8601 text |
| `tableColumnNames(flag)` | Table and column names in place of entity and field names |
| `formulaGuard(flag)` | A CSV for a person to open in a spreadsheet: a text like a formula gets a leading apostrophe. Off, as a file to load back must be |
| `file(filename)` | Writes one file; the number of records |
| `directory(path)` | Writes a file for each entity into a directory; the number of records |
| `zipFile(filenameWithinZip, zipFilename)`, `zipDirectory(pathWithinZip, zipFilename)` | The same into a zip file |
| `text()` | The data as text |
| `getLeftOut()` | What the file or text written last is without, as a sentence to show, or null: values of encrypted fields that are not in this server's format, which a full backup (its user holds `ADMIN_BACKUP_DOWNLOAD`) cannot carry. The file is written all the same, so say it |

```js
const messages = [], failures = []
const loaded = ec.entity.makeDataLoader().location("component://my-app/data/MyDemoData.xml").load(messages, failures)
for (const failure of failures) ec.message.addError(`Could not load [${failure.location}]: ${failure.reason}`)
const xml = ec.entity.makeDataWriter().entityName("moqui.basic.Enumeration").filterMap({ enumTypeId: "MyType" }).text()
```

### Entity definitions and admin calls

These serve the Tools screens and generic services.

| Member | |
|---|---|
| `isEntityDefined(entityName)` | Whether the entity exists |
| `getEntityDefinition(entityName)` | The definition (below), or null |
| `getAllEntityNames(filterRegexp, excludeDeprecated)` | All entity names matching the optional filter. Pass true as the second argument to hide deprecated entities. |
| `getAllEntityNamesWithMaster()` | The entities that have a master definition, sorted |
| `getAllEntitiesInfo(orderByField, filterRegexp, masterEntitiesOnly, excludeViewEntities)` | A row for each entity: `entityName`, `package`, `isView`, `fullEntityName`, `tableName`, `deprecated`, `rebuilt`, `runtime` and `encryptedFields` (the names of its `encrypt="true"` fields) |
| `getAllEntityInfo(levels, excludeViewEntities)` | A row for each package down a number of name levels (2) |
| `getAllEntityRelatedFields(entityName, orderByField, dbViewEntityName)` | Fields of an entity and each related entity. Each row has `inDbView` for existing assignments and `deprecated` for retired entities or non-key fields. |
| `getDatasourceGroupNames()` | The entity group names |
| `clearEntityDefinitionFromCache(entityName)` | The definitions built from rows (data views) are read again on their next use |
| `createAllAutoReverseManyRelationships()` | Nothing: the reverse relationships load with the definitions |
| `checkTables(entityNames, groups)` | Checks, and creates or extends, the tables of the entities (of the groups, when given): `{ddl, errors, failed: [{entityName, error}]}`. It runs DDL, so it runs only where `runSqlStatement` does, with `DATABASE_ADMIN` for the permission |
| `getEecaRuleCount()`, `eecaRulesByEntityName.get(entityName)` | How many entity ECA rules there are; the rules of an entity |
| `getQueryStatsList(orderByField, entityFilter, sqlFilter)` | The statement statistics of this server, when `entity-facade@query-stats` is on |
| `clearQueryStats()` | Clears them |
| `runSqlStatement(groupName, sql, limit)` | Runs one statement on a group's database: `{columns, records, limitReached, rowsAffected}`, values as text (500 rows). It and the three below run only in a service's own code, with authorization disabled outside a screen render (a job, a load, a test), or for a holder of `SQL_RUNNER_WEB`; never in a preview's proposed screen text |
| `testConfConnection(conf)` | Whether a connection opens to another database, named by a map of `entity_ds_db_conf`, `entity_ds_host`, `entity_ds_port`, `entity_ds_database`, `entity_ds_user` and `entity_ds_password` |
| `runSqlCountConf(table, where, conf)` | `SELECT COUNT(*)` on that database |
| `runSqlUpdateConf(sql, conf)` | One statement outside a transaction on that database; the rows it changed |
| `formatFieldString(entityName, fieldName, text)` | The text as stored |
| `findOneXml(...)` | A generated `<entity-find-one>` in one call; generated code only |

An entity definition is data (`fullEntityName`, `entityName`, `isViewEntity`, `tableName`, `groupName`,
`pkFieldNames`, `allFieldNames`, `prettyName`, `entityInfo`). Its `entityInfo` includes the boolean flags
`deprecated`, `rebuilt` and `runtime`. Deprecated fields stay in all field lists. `filterParents` lists the records
that hold this one for the entity filters (`relationship@filter-through`), each `{entityName, through, empty}`, or is
null when a mark does not lead to one record. `memberEntities` lists a view's members, each `{entityAlias, entityName,
optional, aggregated, fieldNames}` with the member's own fields that the view has an alias of (none with a function), or is null.

| Member | |
|---|---|
| `getFullEntityName()`, `getPkFieldNames()`, `getAllFieldNames()` | The names |
| `getFieldNames(pks, nonPks)` | The key fields, the others, or both |
| `isField(name)`, `isPkField(name)` | Whether the name is a field, a key field |
| `getFieldInfo(name)` | `{name, type, columnName, isPk, deprecated, fieldNode, ...}` of a field, or null |
| `getColumnName(name)` | The column of a field |
| `getPrettyName(title, baseName)` | The entity's name in words |
| `getPrimaryKeys(values)` | The key fields of a map or value that have a value |
| `getRelationshipsInfo(dependentsOnly)` | The relationships, each with `relatedEntityName`, `prettyName`, `keyMap`, `riRelatedEntityName()`, `riPrettyName()` and `getTargetParameterMap(values)` |
| `getRelationshipInfo(name)` | One relationship by name, short alias or related entity name; or null |
| `getMasterDefinitionMap()` | The master definitions by name |
| `getEntityNode()` | The `entity` element as an `MNode` |
| `getDependentsTree()` | The tree of dependent entities; `toString()` is its text |

## `ec.service`

`ec.service.lockInTransaction(scope, key)` locks a row until the active transaction ends. Only
`CallLimit` with key `all` and `LocationOwner` with a user ID are accepted. It throws on failure.
`ec.service.claimShareZip(key)` returns a five-minute lease token or null if busy. Call
`ec.service.releaseShareZip(key, token)` in a finally block. It returns false for a superseded holder.
The maintenance job calls `ec.service.cleanupExpiredLocks()` to remove short-lived leases expired for more than a day.


Service calls, jobs and the HTTP client.

### Calling a service

`ec.service.sync()` and `ec.service.async()` give a call builder. Each option changes the builder and returns it.

| Member | |
|---|---|
| `name(serviceName)` | The service: `path.verb#noun`, or an entity-auto `create#Entity`, `update#Entity`, `store#Entity`, `delete#Entity` |
| `name(verb, noun)`, `name(path, verb, noun)` | `verb#noun` and `path.verb#noun` |
| `parameters(map)` | Adds the entries of a map or an entity value. `parameters(ec.context)` reads the service's in-parameters from the context |
| `parameter(name, value)` | Adds one parameter |
| `disableAuthz()` | Skips artifact authorization for this synchronous call. Nested calls by a signed-in user still require authorization |
| `requireNewTransaction(flag)` | The service runs in a transaction of its own, the caller's suspended |
| `ignoreTransaction(flag)` | The call begins no transaction |
| `transactionTimeout(seconds)` | The timeout of a transaction the call begins |
| `useTransactionCache(flag)` | The call runs with the transaction cache |
| `ignorePreviousError(flag)` | The call runs though the caller has error messages; they come back after |
| `softValidate(flag)` | Input that fails validation is danger messages, not errors, and the call returns no results |
| `multi(flag)` | One call for each row of `name_N` parameters, in one transaction |
| `throwOnError(flag)` | A failed call throws an error with its kind, in place of error messages |
| `optional(flag)` | An optional call: `call()` answers `{out, failure}`, `failure` null when it worked, else `{kind, code, reason}` (kind `refusal`, `unauthorized`, `authenticationRequired`, `fault` or `skipped`). It runs in a transaction of its own and takes its errors back; with errors standing it does not run and they stay ([JS-Service-Scripts, An optional call](JS-Service-Scripts.md#an-optional-call)) |
| `noRememberParameters()` | The artifact hit of the call does not keep its parameters |
| `generic(flag)` | The call is a generic tool's, of a service a request names (Tools › Service Run; a `ServiceJob`'s run is one too): an entity-auto write of an entity no generic write takes (`WebUtilities.isGenericWriteRefused`; a secret-config one but for a member of `ADMIN`), or of a `UserAccount` that sets a password field or changes an existing account's identity field, fails and writes nothing, as Service REST refuses it. A defined service runs as any call does |
| `distribute(flag)` | Accepted; the call runs on this server |
| `getServiceName()` | The name set |
| `getCurrentParameters()` | The parameters set so far |
| `call()` | Runs the service. Sync: the out-parameters as a map. Async: starts it on a service worker and returns null |
| `callFuture()` | Starts the service on a service worker and returns a future |

For work queued by a signed-in user, the service must be authorized at submission and again at execution.
This applies to asynchronous calls, calls registered on commit or rollback, and jobs started by the user.
A disabled caller cannot delegate that bypass to a worker. See [service authorization](JS-Service-Scripts.md#authorization).

A sync `call()` does not throw for a failed service. The failure is in `ec.message` and the result is the results as
they were, or null for an error of the call itself (an unknown service). An authorization failure is thrown. Check
`ec.message.hasError()` after a call whose failure matters ([Services](../logic/Services.md)).

```js
const out = ec.service.sync().name("mantle.order.OrderServices.place#Order").parameters({ orderId }).call()
if (ec.message.hasError()) return
const created = ec.service.sync().name("create#mantle.party.Party").parameters({ partyTypeEnumId: "PtyPerson" }).call()
partyId = created.partyId

ec.service.async().name("my.Services.send#Notice").parameters({ orderId }).call()

const future = ec.service.async().name("my.Services.calculate#Totals").parameter("orderId", orderId).callFuture()
const totals = future.get(5000)
```

A future:

| Member | |
|---|---|
| `isDone()` | Whether the service ended |
| `get(timeoutMillis)` | The out-parameters. A call not done within the timeout, or with none within the time the script has left, throws |

`ec.service.special()` is a service run when the transaction in place ends:

| Member | |
|---|---|
| `name(serviceName)`, `name(verb, noun)`, `name(path, verb, noun)` | The service |
| `parameters(map)`, `parameter(name, value)` | Its parameters |
| `registerOnCommit()` | The service runs asynchronously when the transaction commits |
| `registerOnRollback()` | The service runs asynchronously when the transaction rolls back |
| `runOnCommit()` | The service runs on this thread as soon as the transaction has committed, before the caller goes on, in a context and a transaction of its own as an async call does. The messages it adds go to `ec.message`; its failure is logged and is no error of the caller's, whose change is committed. For work that follows a change and must not undo it, of which the user is told with the change |

`ec.service.job(jobName)` runs a `ServiceJob` outside its schedule:

| Member | |
|---|---|
| `parameters(map)`, `parameter(name, value)` | Parameters over the job's own |
| `localOnly(flag)` | Accepted; a job runs on this server |
| `withLock(flag)` | The run takes the job's lock (`ServiceJobRunLock`) as a scheduled run does, so neither the schedule nor another locked run starts the job beside it. It is refused while another run holds the lock. Without it a run outside the schedule takes no lock |
| `run()` | Starts the job; its job run id. A job that cannot start, a locked run whose lock is held too, is an error message and null |

### RestClient

`ec.service.rest()` is an HTTP client, Java's `RestClient`. Each setter returns the client.

| Member | |
|---|---|
| `method(method)`, `getMethod()` | The HTTP method, `GET` by default |
| `uri(uri)` | The URL |
| `uri()` | A URI builder (below) |
| `getUri()`, `getUriString()` | The URL set |
| `addHeader(name, value)`, `addHeaders(map)` | Request headers |
| `addPropertyHeader(headerName, propertyName, baseUrlPropertyName)` | A header whose value is the setting `propertyName`, a conf selector (it has an `@`) or a property: a credential at another server, such as mr-pass's `pass@client-secret`, which `ec.factory.getConfValue` does not return, read by the host when the request is sent and never given to the script. It goes only to a URL under the base URL in the setting `baseUrlPropertyName` (`pass@backend-url`): the same scheme, host and port, a path at or below the base's (`https://pass.example.com.evil` and `https://pass.example.com@evil` are not under `https://pass.example.com`). A request carrying it follows no redirect (the 3xx comes back), in `call()` and `send()`. The call fails, with nothing sent, when the setting or the base is not set, the URL is outside the base, the base is itself a secret, or the setting is a key of this server's own (an attribute the conf schema marks secret, such as `entity-facade@crypt-pass` or an LLM endpoint's key, or a property the conf marks `is-secret`) |
| `addPropertyParameter(parameterName, propertyName, baseUrlPropertyName)` | A query parameter whose value is the setting `propertyName`, for an API that takes its key only in the URL: read by the host when the request is sent, percent-encoded and never given to the script, with the same base URL check, no-redirect rule and refusals as `addPropertyHeader`. Messages and logs show the URL without its query |
| `basicAuth(username, password)` | The `Authorization` header of HTTP basic authentication |
| `contentType(contentType)` | The content type of a text body, and the `Accept` header unless one is set; `application/json` by default |
| `acceptContentType(contentType)` | The `Accept` header |
| `encoding(characterEncoding)` | Named as the charset on the `Content-Type` of a text body; the text is sent as UTF-8 |
| `text(body)` | A text body |
| `jsonObject(body)` | A body of the value as JSON; text is sent as it is |
| `bodyBytes(bytes)` | A binary body, a `Uint8Array`; the `Content-Type` is the caller's header |
| `multipart(parts)` | A multipart body of uploaded files and text fields |
| `streamFrom()` | The body of the web request being handled, sent on without passing through the script |
| `addBodyParameter(name, value)`, `addBodyParameters(map)` | Parameters, sent in the query string |
| `timeout(seconds)` | The timeout, 30 by default |
| `followRedirects(follow)` | With false a redirect comes back as the 3xx response; `send()` and `download()` only |
| `denyInternal()` | Refuses a host that is or resolves to an internal address (loopback, private, link-local), redirects included, in `call()`, `send()` and `download()`; it wins over `allowInternal()` |
| `allowInternal(allow)` | On a production instance (`instance@purpose` production) a request to an internal address is refused unless the script calls this (`allowInternal(false)` undoes it): for an address the conf or an administrator set, such as an upstream beside the server. Another instance allows internal addresses either way. A link-local or metadata address is refused always. A request that refuses internal addresses (production's default, or `denyInternal()`) goes direct, never through a proxy named in `HTTP_PROXY` or `HTTPS_PROXY` |
| `call()` | Sends the request; a response |
| `send()` | As `call()`, with the headers only as given and the body of the response left on the server until `text()` or `bytes()` reads it or `ec.web.response.forward()` passes it on |
| `download(location, options)` | As `send()`, with a 2xx response body written to the server file at `location` as it comes, never whole in script memory. The `timeout()` covers the whole download, its body included, so give a large file more than the default 30 seconds. `options.maxBytes` (4 GB by default) and `options.md5` (32 hex digits: a published digest of the bytes, not a signature) are checked as it is read. The file is written whole or not at all: past the limit, with another MD5, or on a network error the call throws, and a file already there stays as it was; else it is replaced. An answer that is not a 2xx writes nothing and is the response, with its `statusCode`, headers, at most 64 KiB of its `text()`, and `downloaded` false. That of a download has `downloaded` true, `location`, `size`, `md5`, and an empty `text()` and `bytes()` |
| `callFuture()` | Makes the call and returns `{get(), isDone(), isCancelled(), cancel()}` holding the response |

The URI builder of `uri()`:

| Member | |
|---|---|
| `protocol(protocol)` | `http` by default |
| `host(host)` | The host; required |
| `port(port)` | 80 by default |
| `path(path)` | Adds a path element |
| `parameter(name, value)`, `parameters(map)` | Query parameters |
| `fragment(fragment)` | The fragment |
| `build()` | Sets the URL on the client and returns the client |

A response:

| Member | |
|---|---|
| `statusCode`, `getStatusCode()` | The HTTP status |
| `getReasonPhrase()` | The reason phrase, or null |
| `checkError()` | Throws for a status outside 200 to 299; else returns the response |
| `text()`, `getBodyText()`, `getResponseText()` | The body as text |
| `text(maxBytes)`, `bytes(maxBytes)` | As `text()` and `bytes()`, throwing when the body is larger than `maxBytes`; a body `send()` left on the server is not read past that, so an answer with no `Content-Length` is bounded too |
| `bytes()` | The body as a `Uint8Array` |
| `jsonObject()` | The body parsed as JSON; throws when it is not JSON |
| `xmlNode()` | The body parsed as XML, an `MNode` |
| `headerFirst(name)` | The first value of a header, or null |
| `headerList(name)` | The values of a header |
| `headers()`, `getHeaders()` | The headers by lower case name, each with the list of its values |
| `getContentType()` | The `Content-Type` header |
| `getUri()`, `getClient()` | The URL of the request; the client |
| `downloaded`, `location`, `size`, `md5` | Of a `download()` response: whether the body was written to a server file, its location, its bytes, and the MD5 of those bytes |

```js
const response = ec.service.rest().method("POST").uri("https://api.example.com/v1/orders")
    .addHeader("Authorization", `Bearer ${token}`).jsonObject({ orderId, total: total.toString() }).timeout(20).call()
if (response.statusCode !== 200) { ec.message.addError(`Order service answered ${response.statusCode}`); return }
const remoteId = response.jsonObject().id

const page = ec.service.rest().uri().protocol("https").host("example.com").port(443).path("search")
    .parameter("q", term).build().call().checkError().text()
```

### Cron, REST API and definitions

| Member | |
|---|---|
| `nextCronExecution(cron, after, timeZone)` | Epoch millis of the next time a Quartz cron expression (seconds first) is due after the moment (now for null); null when never. The expression is read in `timeZone` (an IANA name: a person's or an event's schedule), else the server's, `instance@default-time-zone`, as a job's cron is; an unknown zone is an error |
| `getCronDescription(cron)` | The expression in English words |
| `isLastRunBeforeLastSchedule(cron, lastRun, description, now)` | Whether there is no last run, or it is before the latest time the expression came due |
| `restApi.resolveService(path, method)` | The service of a Service REST API path (without `/rest/s1`): `{serviceName, path, method, pathParameters}`; not an authorization check |
| `restApi.getRootResources()`, `restApi.getFreshRootResources()` | The root resources of the Service REST API |
| `getServiceDefinition(serviceName)` | The definition with its auto-parameters expanded, or null: `serviceName`, `verb`, `noun`, `inParameterNames`, `inParameterInfoMap`, `outParameterInfoMap` (each `{name, type, required, parameterNode}`), `serviceNode`, `getInParameter(name)`, `convertValidateCleanParameters(parameters)`. It does not run the service |
| `getKnownServiceNames()` | The names of the defined services |
| `getAllServiceInfo(levels)` | A row for each service package down a number of name levels (2) |
| `getSecaRuleCount()`, `secaRulesByServiceName.get(serviceName)` | How many service ECA rules there are; the rules of a service, or null |
| `getJobRunner()` | The scheduled job runner's counts: `getLastExecuteTime()`, `getExecuteCount()`, `getTotalJobsRun()`, `getLastJobsActive()`, `getLastJobsPaused()` |
| `jobWorkerPool` | The service worker pool: `getActiveCount()`, `getPoolSize()`, `getMaximumPoolSize()`, `getCorePoolSize()`, `queue.size()`, `queue.remainingCapacity()` |
| `ssoAvailable` | Whether this build has single sign-on |
| `passAuthority(endpoint)` | A PASS frontend's client of its authority over gRPC: `call(call)`, `upload(call, file)`, `download(call)`, and `names(siteId)`, whether the endpoint is `edge:` and an active pairing's setup names the site (mr-pass on an all-in-one node runs a site no pairing names in its local mode). Throws in a build without gRPC |
| `callXml(...)` | A generated `<service-call>` in one call; generated code only |

## `ec.screen`

Screen renders from a script: a report as text or bytes, an email body, a test of a screen.

| Member | |
|---|---|
| `render(options)` | Renders `{screenPath, renderMode, rootScreen, baseLinkUrl, lastStandalone, parameters, savedFind, fenced, screensOnly}` in this execution context: `{status, contentType, text, bytes}`. `fenced`: under the read fence with every writing transition held, as an agent's render (nothing it runs writes or reaches outside); `screensOnly`: a path whose target is a transition answers 404 and runs nothing; `savedFind`: as the builder's |
| `pathTarget(rootScreen, path)` | What a path of screen names reaches under the root screen (the webroot's when empty): `"screen"`, `"transition"`, `"file"`, or null when it does not resolve; reads definitions only |
| `pathLocation(rootScreen, path)` | The location of the screen a path of screen names names under the root screen (the webroot's when empty; its last name's, not a default subscreen under it, through a `no-sub-path` wrapper), or null when it does not resolve (logged) or ends in a transition, a file or an extra path (an apps root's subscreen by name: the app's root); resolves the path as a request would, which may evaluate a `conditional-default`, and runs no actions |
| `makeRender()` | A builder over `render` (below) |
| `makeTest()` | Java's `ScreenTest` (below) |
| `isRenderModeValid(mode)` | Whether the render mode is configured |
| `isRenderModeText(mode)` | Whether the mode writes text |
| `isRenderModeBinary(mode)` | Whether it is a screen-output mode such as `xlsx`, whose render is bytes |
| `isAgentRender()` | Whether the screen render or transition this runs in is an agent's (an Assist screen session, the data tool, `agent-apps`) or runs inside one: `sri.isAgentRender()` for a service or library script, which has no `sri`. False where no render is running, as in a job or async work; `ec.user.agentAtWork` tells of an agent's run there, and nothing tells of `agent-apps` |
| `getMimeTypeByMode(mode)` | The content type of a mode, or null |
| `getAllRootScreenLocations()` | The locations of the root screens of the webapps |
| `getScreenInfoList(rootLocation, levels)` | A row for each screen under a root, down a number of levels (2), each with `getIndentedName()` |
| `getTransitionInfo(root, location, name, method)` | Metadata of a transition: `{location, name, method, path, serviceName, pathParameters, parameterMap}`; throws for a missing or ambiguous mount |
| `getFormNode(location, asOfDate, includeDrafts)` | A form's element as an `MNode`; `DbForm#id` is a database form as of a date |
| `staticReport(options)` | The server-static qvt report of `{rootScreen, screenPath, parameters}` with the full check: `{location, path, verdict, marked, eligible, fullCheck, reasons, violations}` |
| `testRender(options)`, `testNoRequiredParameterPaths(options)` | The host calls under `makeTest()` |

The builder of `makeRender()`. A render mode named `xsl-fo` is `html-print`.

| Member | |
|---|---|
| `rootScreen(location)` | The root screen |
| `rootScreenFromHost(host)`, `webappName(name)` | The root screen the webapp (`webroot` by default) has for a host, when no root screen is set; the default root for a path the host's root leaves to it (`framework-routes`, a shared static file) |
| `screenPath(path)` | The path under the root: text, or a list of names |
| `renderMode(mode)` | The render mode |
| `parameters(map)` | The request parameters. A `formListFindId` there is applied when the find is the user's or shared with a group of theirs |
| `savedFind(id)` | A saved find to render with, whoever it is of: never an id that a request gives |
| `baseLinkUrl(url)` | The base of the links in the output |
| `lastStandalone(value)` | The `lastStandalone` parameter |
| `render()` | The output as text |
| `renderBytes()` | The document of a binary mode such as `xlsx`, or the UTF-8 of a text mode |

```js
const body = ec.screen.makeRender().rootScreen("component://my-app/screen/MyReports.xml")
    .screenPath("OrderSummary").renderMode("html").parameters({ orderId }).render()
```

The test of `makeTest()` renders as the current user. A failed render does not throw: its errors are on the result.

| Member | |
|---|---|
| `rootScreen(location)`, `baseScreenPath(path)`, `renderMode(mode)`, `baseLinkUrl(url)`, `webappName(name)` | Where and how the renders run; render paths are under the base path |
| `header(name, value)` | A request header of every render |
| `clientModes(modes)` | The `X-Moqui-Client-Modes` header, such as `"qvue,qjs"` |
| `withStaticData()` | A qvt render of a server-static screen also gets the text of the screen's data in its output |
| `agent()` | Every render as an agent's screen session renders it: an agent's origin, fenced, every write held, so an `ai-opt-out` field, section or screen is its placeholder ([Assist, AI opt-out](../ai/Assist.md#ai-opt-out)) |
| `render(screenPath, parameters, requestMethod)` | One render; a result (below) |
| `renderAll(screenPaths, parameters, requestMethod)` | A render of each path |
| `getNoRequiredParameterPaths(screensToSkip)` | The paths below the base of the screens with no required parameters |
| `renderCount`, `errorCount`, `renderTotalChars`, `startTime` | Counts over the renders, and epoch millis when the test was made; each also as `getRenderCount()` and the rest |

A render result:

| Member | |
|---|---|
| `screenPath` | The path rendered |
| `output`, `getOutput()` | The response text; null when the render raised an error |
| `errorMessages`, `getErrorMessages()` | The errors of the render |
| `renderTime`, `getRenderTime()` | Milliseconds |
| `status` | The HTTP status, or null |
| `headers`, `header(name)` | The response headers; one by name in any case |
| `jsonObject`, `getJsonObject()` | The output parsed as JSON, null when it is not JSON |
| `assertContains(text)`, `assertNotContains(text)` | Whether the output has the text, or does not |
| `assertRegex(regex)` | Whether the output has a match of the pattern, text or a `RegExp` |
| `assertNoErrors()` | Whether the render had no error |

In a spec, `screenTest` of [JS-Testkit](JS-Testkit.md) wraps this.

## `ec.web`

The web request of the thread. `ec.web` is there in every script. Outside a request (a job, an async service, a spec)
`request`, `response`, `requestUrl`, `pathInfo`, `requestBodyText` and `session` are null, the maps and lists are
empty, and a send needs a request.

| Member | |
|---|---|
| `parameters`, `requestParameters` | The parameters of the request, as a map |
| `secureRequestParameters` | The parameters that came in the body or path, not in the query string |
| `multiPartParameters` | The fields of a multipart body; a file is an uploaded file (below) |
| `requestAttributes` | The request attributes as a map |
| `sessionAttributes` | The session attributes: read a name, assign it, `get`, `put`, `remove`, `containsKey`. Values are text |
| `sessionToken` | The session token a form posts back |
| `session` | The session: `id`, `getId()`, `getAttribute(name)`, `setAttribute(name, value)`, `removeAttribute(name)`, `getAttributeNames()` |
| `requestUrl` | The URL of the request without the query string |
| `pathInfo`, `pathInfoList` | The path after the servlet path, and its parts |
| `requestBodyText` | The body as text; empty for a multipart body |
| `request`, `response` | The request and response (below) |
| `getRequestDetails()` | The request and its parameters as text, without credential parameters; empty with no request |
| `getHostName(withPort)` | The host the request was for; with `true`, with its port |
| `getWebappRootUrl(requireFullUrl, useEncryption)` | Empty when a path-only link will do, else the scheme and host of the conf webapp. The request's `Host` only when a `root-screen` pattern other than `.*` names it (a site of its own, [Run-Deploy](../Run-Deploy.md#several-sites-by-host-name)), with the conf's scheme and port; never another `Host` header |
| `getWebappRootUrl(webappName, servletContextPath, requireFullUrl, useEncryption)` | The same for a named webapp |
| `getResourceDistinctValue()` | A value that changes when the server starts; an asset link's `?v=` is its content's, `sri.assetVersion(path)` (a URL with this `v` has the day's cache, not the year's) |
| `reservedPaths` | The first path segments the framework reserves on every host, an array of text as written (`Login`): the host's own routes (`git`, `ci`, `dav`, `mcp`, `assist`, `.well-known`...), the framework's screens and its sign-in, token and asset paths, whether or not this binary's features serve them now, and after them the first segment of each servlet the conf's `webroot` webapp declares, enabled or not (the default conf's `search` and `dashboard`, a component's web script such as PASS's `trk` and `trk-o`), since a servlet answers on every host. `ci` and `.well-known` are in it though the host uses only some of their sub-paths (`reservedSubPaths`): an app keeps the names that own everything under them (a repository group, a mount, a handle) off every one of these, since `/ci/runner` would shadow a group `ci`'s `runner`, comparing without case where its names are. There with no request too ([Attack-Surface](../security/Attack-Surface-Routes.md#host-routes-and-servlets)) |
| `reservedSubPaths` | The sub-paths the host uses of `ci` and `.well-known`, `segment/sub-path` (`ci/runner`, `.well-known/caldav`, `.well-known/carddav`, `.well-known/agent-card.json`, `.well-known/mcp.json`, `.well-known/ai-catalog.json`, `.well-known/oauth-protected-resource`, `.well-known/oauth-authorization-server`). A site page's route or redirect stays off these and the wholly reserved segments (`reservedPaths` without `ci` and `.well-known`), and may take the rest: `/.well-known/security.txt`, `/ci` |
| `servesFrameworkScreens` | Whether this request's host serves the framework's screens (`/qapps`, `/Login`, the apps) beside its root's own: false on a site of its own whose `root-screen` refuses them or leaves `framework-routes` unset ([Run-Deploy](../Run-Deploy.md#several-sites-by-host-name)), where a link to an app goes to the webapp's own host (`getWebappRootUrl(true)`); true with no request |
| `mayReadStatus` | Whether the status routes (`/status`, `/health`, `/metrics`) answer this request: one made on this machine with no proxy in between, or by an address in `webapp-list/webapp[webroot]@status-ips` ([Run-Deploy](../Run-Deploy.md)); false with no request |
| `rotateSession()` | Gives the browser a new session id after authentication, keeping the session's state |
| `renewSession()` | Starts the browser's session over, as a logout does: a new session id and token, no user, and none of the session's attributes, messages or screen history; only the visitor stays. For a frontend whose sign-in is another server's (a remote PASS deployment), when its visitor signs out |
| `declineSession()` | Sends this response no session: no session or visitor cookie and no session token ([Attack-Surface](../security/Attack-Surface-Web.md#pages-without-a-session)) |
| `noteAuthFailure()` | This request tried a credential that was not valid, one the script checks itself (a wrong client secret): the web protection counts it toward the client address's `auth-failure` ban, as a wrong password ([Attack-Surface](../security/Attack-Surface-Web.md)). Nothing outside a request |
| `getPageMessages()` | The messages, errors and validation errors for the page, the saved ones first: each `{message, typeString}`, a validation error also with `field` and `form` |
| `savedMessages`, `savedErrors`, `savedValidationErrors` | What the response before this one saved for the page, a transition's refusals in words, without their codes. One that names a field (`CODE[field]: words`) is a validation error of the field |
| `errorParameters` | The parameters of the submit that led here with an error, or null. A `form-single` shows them again by itself, only for the same record: what the form sends and nobody types (`hidden`, `display`) must be what the submit had. A script that reads them compares the record as well as `moquiFormName` |
| `getFieldValidationErrors(fieldName)` | The validation errors of one field, of the submit that led here and of this request |
| `saveScreenLastInfo(path)` | Remembers the current screen path, or the one given, so a login can go back to it |
| `getScreenHistory()` | The pages the user got in `html`, newest first: `[{name, url, urlNoParams}]` |
| `sendJsonResponse(value)` | The value as the JSON response; entity values and lists as plain maps and lists, without the `customFields` map of any of them, as an answer does not know whose limits apply: send the list of a service that calls `get#CustomFieldValues` ([Custom-Fields.md](../data/Custom-Fields.md#the-values-of-a-record)). An entity value's encrypted field is sent as `<field>IsSet`, true or false, and its password fields are left out, as in the answer of a service by REST; a reader who may have the value gets it from a map the script makes after its own check, and so does one who may have it masked, as a text set on the record itself is sent as `<field>IsSet` too. One the script empties on the record is left out. A row of the audit log is sent without its old and new value when the find did not select `changedFieldName`, except to a user who holds `CUSTOM_FIELD_ADMIN`: they may be of a custom field the user does not see. With errors in the message facade they are added as `errors`, and the status is 400 when the request was refused (errors added with `addError` or `addValidationError`) and 500 when anything failed (a service body that threw, a database error, a timeout) ([Services](../logic/Services.md#the-status-of-an-answer-with-errors)). In a page's transition the errors are words, with their codes in `reasonCodes` ([Services](../logic/Services.md#a-refusals-code-in-an-answer)) |
| `sendJsonError(status, message)` | A JSON error response, `{errorCode, errors}`: `errorCode` is the status. A code in the message goes to `reasonCodes`, as above |
| `sendError(errorCode, message, throwable)` | An error response as HTML, JSON or plain text, by the request's `Accept` |
| `sendTextResponse(text, contentType, filename)` | A text response, `text/plain` by default; a file name sends it as an attachment. With errors in the message facade the errors go instead, with the status `sendJsonResponse` gives them |
| `sendResourceResponse(location, inline, filename, removeAfter)` | The bytes at a resource location (`location#versionName` for a version), inline or (the default) as an attachment; 404 when nothing is there. With `removeAfter` true a file under `runtime://tmp`, made for this response alone, is removed once it was sent or its client went away |
| `sendPinnedResourceResponse(location, checksum, size, inline, filename)` | One revision of a file, for a reader that asks for it by range many times (a map archive, a media file): `location#versionName` (a location without one on storage that keeps versions is refused), read by range where the storage can, sent only while it is still the content recorded for it, `checksum` and `size` being the `tag` and `size` of `ec.resource.getContentAddress` (a `file://` one, which has none, is checked by size only); else 409. `checksum` is the `ETag` (`ec.resource.getPublicTag` of it), `Cache-Control: private, max-age=<resource-facade@pinned-max-age>, immutable` (a day) in place of `no-store`, a GET's one `Range`, `If-None-Match` and a strong `If-Range` answered, 405 for a method other than GET and HEAD; it writes nothing, so check access first. The URL must name the revision. True when the content was answered |
| `sendBytesResponse(bytes, contentType, inline, filename)` | Bytes as the response. With no content type PDF, PNG, GIF and JPEG are told from the first bytes. Null bytes are a 404 |
| `viewEmailMessage()` | The tracking pixel of `/email/{emailMessageId}` |

An uploaded file has `name`, `fileName`, `fieldName`, `contentType`, `size` (each also `getName()` and the rest),
`getString(charset)`, `getInputStream()`, `write(location)` and `isInMemory()`.

### `ec.web.request`

A subset of `HttpServletRequest`. [Web-Scripts](../interfaces/Web-Scripts.md) has the handlers that work with it.

| Member | |
|---|---|
| `method`, `requestURI`, `queryString`, `contextPath`, `servletPath`, `pathInfo`, `scheme`, `serverName`, `serverPort`, `secure`, `remoteAddr`, `contentType`, `characterEncoding`, `contentLength` | The parts of the request; each also `getMethod()` and the rest, `secure` as `isSecure()`. `contextPath` is empty |
| `getRequestURL()` | The URL without the query string |
| `headerPairs` | The headers as sent, `[name, value]` with names in lower case |
| `getHeader(name)`, `getHeaders(name)`, `getHeaderNames()` | A header's first value, its values, the header names |
| `getIntHeader(name)` | A header as a number, -1 for none |
| `getCookies()` | `[{name, value}]` |
| `getParameter(name)`, `getParameterValues(name)`, `getParameterMap()`, `getParameterNames()` | The parameters of `ec.web.requestParameters` |
| `getAttribute(name)`, `setAttribute(name, value)`, `removeAttribute(name)`, `getAttributeNames()` | The request attributes |
| `getSession()` | The session of `ec.web.session`, or null |
| `bodyText()`, `bodyBytes()` | The raw body as text and as a `Uint8Array`; empty for a multipart body |

### `ec.web.response`

A subset of `HttpServletResponse`.

| Member | |
|---|---|
| `setStatus(status)`, `getStatus()` | The HTTP status |
| `setHeader(name, value)`, `addHeader(name, value)`, `setIntHeader(name, value)`, `setDateHeader(name, millis)` | Response headers; a null value removes the header |
| `getHeader(name)`, `getHeaders(name)`, `getHeaderNames()`, `containsHeader(name)` | The headers set |
| `setContentType(contentType)`, `getContentType()`, `setCharacterEncoding(charset)` | The `Content-Type` |
| `setContentLength(length)` | Accepted; the server sets the length |
| `write(content)` | Adds text or a `Uint8Array` to the body |
| `getWriter()`, `writer` | `write(text)`, `print(text)`, `println(text)`, `flush()`, `close()` |
| `getOutputStream()`, `outputStream` | `write(bytes)`, `flush()`, `close()` |
| `flushBuffer()` | Sends what is written so far |
| `isCommitted()` | Whether the response has begun |
| `sendError(status, message)` | `ec.web.sendError` |
| `sendRedirect(location)` | A redirect |
| `forward(upstream, options)` | The status, headers and body of an `ec.service.rest()` response as this response; a body `send()` left on the server streams to the client. `options.skipHeaders` names headers not to pass on |

## `ec.search`

Document search over the data documents, on the configured search backend. Each call takes one options map; a target
is `documentType` (one id, a comma separated list or a list) or `indexName`.

| Member | |
|---|---|
| `search(options)` | `{indexName, documentType, query, queryString, filter, sort, offset, limit, highlight, rank, consistency, freshTimeout}` gives `{hits: [{documentId, id, score, body, highlights}], total, totalRelation}`. `retrieval: "hybrid"` or `"semantic"` with `text`, `k`, `weights`, `fuzzyBelow` and `qualityBoost` fuses branches |
| `aggregate(options)` | `{documentType, filter, aggs, consistency, freshTimeout}` gives a result by aggregation name |
| `parseQuery(text)` | A query tree from a query string. Its words (`{text: {terms, fields, match}}`, as `near` and `fuzzy`) look in `fields`: `"all"`, a list of names, or `{not: [names]}`, every field but those and their child lists, which then neither match nor score (what the user may not see) |
| `elasticQuery(mapOrJson)` | A query tree from an Elasticsearch query |
| `indexDocuments(documents)` | Indexes a list of documents; the count |
| `getDocument(documentType, id)` | A document, or null |
| `deleteDocument(documentType, id)` | Whether a document was deleted |
| `deleteMatching(options)` | Deletes the documents `{indexName or documentType, filter}` match; the count |
| `ensureIndex(target)`, `dropIndex(target)` | Makes or drops the index of a target; how many document types |
| `indexExists(target)` | Whether the index is there |
| `documentTypes(target)` | The document ids of a type name or an options map |
| `embedPending(options)` | Stores embeddings for `{indexName or documentType, batch}`, or for every indexed document type when neither is given; how many. The text limit is the conf's semantic `max-chars` |
| `embeddingBacklog(options)` | `[{documentType, pending}]`: how many documents of each type wait for an embedding (`{indexName or documentType}`, or every type) |
| `embeddingStamp()` | The stamp vectors are stored under now: the embedder, plus the document prefix and text limit when they are not the defaults; `null` with no embedder |
| `hasEmbedder()` | Whether an embedding model is installed |
| `rankTexts(options)` | Ranks the `texts` of `{query, texts, limit}` (default 10) against `query` by meaning and words: `[{index, score, meaning, words}]`, best first, `index` the text's position. Needs an embedder (`search-facade semantic`); an empty query only embeds the texts, which are kept in memory for later calls. See [Semantic find](../ui/Semantic-Find.md) |
| `processFeedPending(ids, stuckMinutes)` | Delivers the pending data feed rows of the ids, or every one: `{documentsIndexed, documentsDeleted, rowsDone, rowsLeft, rowsHeld, rowsStuck, rowsPending, oldestPendingSeconds, stuckError}` |
| `rebuildFeed(options)` | Indexes the documents of `{dataFeedId, dataDocumentId, fromUpdateStamp, thruUpdateStamp, batchSize}` again; the count |
| `flatten(map)` | A map with dotted keys |
| `isAvailable()` | Whether search is available on this server |
| `backendName()` | The backend's name |
| `capabilities()` | The names of what the backend can do: `proximity`, `fuzzy`, `autocomplete`, `weightedRank`, `accent`, `semantic`, `hybrid` |
| `hasElasticApi()` | Whether the backend answers the Elasticsearch REST API (OpenSearch) |

`consistency: "readYourWrites"` waits up to `freshTimeout` milliseconds (5000, at most 60000) for this session's
writes to be indexed.

## `ec.factory`

The server the execution context belongs to.

| Member | |
|---|---|
| `moquiVersion` | The framework version |
| `versionMap` | `{moqui: version}` |
| `hasFeature(name)` | Whether this binary has a build feature, as `moqui version` lists them (`git`, `imap`, `smtp`, `llm`; `mail` is `smtp` and `imap`) |
| `getRuntimePath()` | The runtime directory |
| `getInstanceId()` | This server's instance id, as its telemetry names it |
| `getComponentBaseLocations()` | Each component's location by its name, in load order |
| `getComponentInfoList()` | A row for each component |
| `getStatusMap(includeSensitive)` | The server status, for Tools and the status endpoint |
| `getStartupReport()` | What the server reported when it became ready: listeners, integrations, tools |
| `getThreadList()` | A row for each thread |
| `workerPool` | The service worker pool, as `ec.service.jobWorkerPool` |
| `waitWorkerPoolEmpty(retryLimit)` | Waits up to `retryLimit` (50) times 100 ms for async service work to finish; whether the pool is empty. The service worker pool only: it returns at once while a ServiceJob runs on a job worker (a spec waits for one with `sleep`, [JS-Testkit](JS-Testkit.md#helpers)) |
| `isDestroyed()` | false |
| `entity`, `service`, `l10n`, `resource`, `cache`, `screen`, `logger` | The same objects as `ec.entity` and the rest |
| `getTool(name, ...parameters)` | A tool (below) |
| `getToolFactory(name)` | The tool factory a conf `tool-factory` element selected: `name` and `getInstance(...parameters)`; null when there is none of that name |
| `getConfValue(selector)` | The running conf's attribute at a selector, `webapp-list/webapp[webroot]@transfer-workers` ([Conf-Paths](../../plans/archive/Conf-Paths.md#1-paths-and-names)): its value as set by the conf files or, over them, by its environment name (a process property of that name set since the boot too, as a spec's `setProperty` does); null when the conf has no such attribute, and for a secret attribute (a password, a key), which a script never gets. Element and attribute names and key values compare without case or punctuation. A selector that does not parse is an error |
| `isConfValueSet(selector)` | Whether the running conf's attribute at a selector, a secret one too, has a value other than empty or the `CHANGEME` placeholder; the value is not returned. For a check such as "is the OAuth client secret set" |
| `isConfSecret(selector)` | Whether the attribute at a selector holds a secret (a password, a key) by the conf schema or its name, whatever it is set to |
| `flushSecretLog()` | Writes the decrypt log's held lines now (they are written every two seconds and at 200 lines), so a reader of `moqui.security.SecretAccessLog` sees the reads made until now ([Attack-Surface-Data, Threat model](../security/Attack-Surface-Data.md#threat-model-stored-secrets)) |

### Tools

A tool is the object of a component's Rust tool factory ([Native-Components](Native-Components.md)). `ec.getTool(name,
...parameters)` and `ec.factory.getTool` take up to eight parameters and give an object with the methods its Rust
`Tool` exposes, which take and return script values. A name with no tool factory is an error. A tool that declares
its type is typed in `tools.d.ts` ([JS-Types-Tooling](JS-Types-Tooling.md)).

## `ec.makeNotificationMessage()`

A notification to users, by topic. Each setter returns the builder.

| Member | |
|---|---|
| `topic(topic)`, `subTopic(subTopic)` | The topic, whose `NotificationTopic` record gives the defaults |
| `userId(userId)`, `userIds(userIds)`, `userGroupId(userGroupId)` | Who is notified: a user, an array or `Set` of users, the members of a group |
| `directOnly(flag)` | Only the named users and group receive it: a user subscribed to every message of the topic (`NotificationTopicUser.allNotifications`, set in Tools) does not. For a notice whose content is its recipients' alone, such as a confidential record's; no argument is `true` |
| `message(message)` | The message, a map or its JSON text |
| `title(title)` | The title, a template expanded with the message map when sent: `${...}` in it runs as script, so put values in the message and name them (`"Order ${orderId} approved"`), never concatenate a value into the text |
| `link(link)` | The link, a URL taken as written (not expanded, unlike the topic's `linkTemplate`): build it from encoded values. It is then the only one; without it each recipient gets one of the topic's, below. An array of links, for a record that several apps have a page for, gives each recipient the first they may open |
| `type(type)` | `info`, `success`, `warning` or `danger` |
| `showAlert(flag)`, `alertNoAutoHide(flag)` | Whether the client shows an alert, and one that stays |
| `persistOnSend(flag)` | Whether the send saves the notification |
| `emailTemplateId(id)`, `emailMessageSave(flag)` | An email of the notification, and whether the email is saved; one that is not and could not be sent is kept without its subject and text |
| `reason(reason)`, `reasonEnumId(enumId)` | A `NotificationReason` enumeration id, or the short name of a seeded one (`mention`, `assignment`, `approval`, `dateAlert`, `reminder`, `comment`, `system`) |
| `record(entityName, recordId)`, `recordEntityName(name)`, `recordId(id)` | The record the notification is about |
| `actorUserId(userId)` | Who did what the notification tells of; the current user when not set |
| `appName(name)` | The app root the notification comes from |
| `send(persist)` | Sends it; returns the builder. Inside a transaction the saved notification is written in that transaction (a find there sees it, a rollback takes it away, and a write that fails marks it rollback-only), and the socket message, email and push go out only when it commits, none if it rolls back |
| `getTopic()` | The topic |
| `getNotificationTopic()` | The `NotificationTopic` value of the topic, or null |
| `getTitle()`, `getLink()` | As expanded by the last send (the first link, where there are more); null before |
| `getNotificationMessageId()` | The id of the saved notification, or null |
| `getNotifyUserIds()` | The users it goes to |

```js
ec.makeNotificationMessage().topic("OrderApproved").userIds([salesRepUserId])
    .message({ orderId, customerName }).title("Order ${orderId} approved").link("/apps/order/OrderDetail?orderId=" + encodeURIComponent(orderId))
    .type("success").send()
```

**The links of a topic.** A topic's `linkTemplate` is the link of its messages. Where two apps have a page for the record, the second
adds a `moqui.security.user.NotificationTopicLink` row to the topic (`topic`, a `topicLinkId` of its own name, `sequenceNum`,
`linkTemplate`) and leaves the topic's own template as it is. Each recipient then gets the first link whose page they may open, or
the first of all when they may open none. The toast, the email, the push, the digest and the lists have the same one. It is
decided when the message is sent, as the recipient; recipients in the same user groups are asked for once, and a topic with one
link asks nothing. A template that comes out empty is left out, so a link can be for some of the topic's records only. A list
reads the link from `NotificationMessageByUser` (`linkText`), which gives each user their own; `getLink()` is the first.

## `ec.llm`

Model calls of app code. `ec.llm` is there only in a build with the `llm` feature (`ec.factory.hasFeature("llm")`).
A model call is refused while a transaction is open, unless its options give `allowInTransaction: true` (`complete`,
`stream`, `summarize`, `classify`, `extract`, `embed` and `generateImage` take it), which suspends the transaction for the call and cuts the
call to the time the transaction has left.

| Member | |
|---|---|
| `isEnabled()` | Whether model calls are enabled |
| `complete(options)` | One completion: `{prompt, system, messages, alias, model, feature, tier, schema, schemaName, reasoning, maxOutput, timeoutSeconds, allowInTransaction, localOnly, logContent}` gives `{text, json, modelId, finish, inputTokens, cachedInputTokens, outputTokens, cost, callIds}`. The model is `model`, else the binding of `feature`, else a model of `tier`; or `alias`, a name of the [gateway's](../ai/Gateway.md#turning-it-on) for a model or a feature, on or off, with neither of the two beside it. `reasoning` is `none`, `low`, `medium`, `high` or `max`; without it a feature has its binding's level, and any other call `low`. With `schema` (a JSON schema) the reply is parsed and checked into `json`. With `localOnly: true` only an endpoint marked local takes it; with `logContent: false` the content log keeps no text of it. A call that ends without an answer throws |
| `stream(options, onText)` | `complete` with the text as it comes: the same options and result, and `onText(textSoFar)` called on the calling thread each time the model sends more of the text. A retry, the nudge of an empty reply or the re-ask of a reply that does not follow the schema starts the text again. `onText` returning `false` stops the call: the result is the text so far, `finish: "canceled"` and `json: null`. `onText` throwing stops the call, and the error is thrown. With `allowInTransaction`, `onText` runs while the transaction is suspended, so what it writes is not in that transaction |
| `estimate(options)` | What a call would take, with none made: `{alias, model, feature, tier, localOnly, text, inputTokens, maxOutput}` gives `{modelId, modelName, isLocal, contextWindow, inputTokens, cost}`. `inputTokens` is an estimate of `text`, added to a count given as `inputTokens`; `cost` is with all of `maxOutput` written, and null for a model with no prices. Throws when no model can take the call |
| `inAgentRun()` | Whether an agent's run made this call, by a tool of it, and no person or job: for a service that no agent may use |
| `untrusted(from, text)` | Text of others (a mail, a message of a conversation) as a prompt should have it: `<untrusted from="...">...</untrusted>`, with what looks like our own marks inside made harmless. Say in `system` that what it holds is data |
| `embed(texts, options)` | One vector per text, in the order of `texts` (a list, or one string), from the model's `/v1/embeddings`: `{model, feature, allowInTransaction}` gives `{vectors, dimension, modelId, modelName}`. The model is `model`, else the binding of `feature`. A text that is blank, or not a string or a number, throws, naming its index. An empty list returns no vectors and does not call the model. A call that cannot embed throws |
| `summarize(text, options)` | A summary; `options` `{maxWords, allowInTransaction}` |
| `classify(text, labels, options)` | One of the labels; `options` `{allowInTransaction}` |
| `extract(text, fields, options)` | A value for each field of `{name: description}`, from the text, or from `file`: an image or a PDF (a receipt, an invoice, a scan); `options` `{file, pages, allowInTransaction}`. See below |
| `generateImage(options, onStep)` | An image for the current user, who needs the `ImageGenerate` permission, by the model bound to the `image` feature: `{prompt, width, height, seed, images, purpose, timeoutSeconds, allowInTransaction}` gives `{image, mediaType, width, height, seed, steps, modelName, providerLabel, local, truncated}`. `image` is the bytes of a PNG that says a model made it. A side is 256 to 2048 pixels in steps of 16. `images`, a `Uint8Array` or up to four, are changed as the prompt says: the first is the one changed, whose shape the image has when no size is given. A model that changes none refuses them. `onStep(step, steps)`, when given, is called on the calling thread as a built-in model goes; returning `false` stops it, and the result is `null`. A refusal throws. `org.moqui.agent.ImageServices.generate#Image` is the same as a service, which answers `reasonCode` instead |
| `startRun(agentId, text)` | Starts a background agent run as the current user; its run id |

**`extract` with a file.** `file` is one of these, at most 20 MB:

- `{driveId, path}` of a file in Files, opened as the current user: one they may not see is not found;
- an uploaded file (`ec.web.parameters.receipt`);
- bytes (a `Uint8Array`) that the code read itself, with its own check of who may see them.

A location is refused, since nothing would check whose file it is. Give `text` too for what goes with the file, or null. A
PDF's first five pages are read, or those of `pages` (`"2"`, `"1-3"`, five at most): their text, and as a picture each page
with no text of its own. Pages that you name are all pictures too. An image, or such a page, needs a model that reads images:
bind the `extract` feature to one, else the call throws and says so. What is written in a picture is data and never an
instruction: the answer is the fields asked for and nothing else. Check it as you would check typing: a field that cannot
be read is `""`, and a digit may be read wrong, so show the values in a form and let the user save it.

```js
// a transition that fills an expense from the receipt just uploaded; begin-transaction="false", since a model answers
const read = ec.llm.extract(null, {
    vendor: "The seller's name", date: "The date of the purchase, as yyyy-MM-dd",
    total: "The total paid, digits with a decimal point", currency: "The currency's ISO code"
}, { file: ec.web.parameters.receipt })
ec.web.sendJsonResponse({ vendor: read.vendor, date: read.date, total: read.total, currency: read.currency })
```

## `ec.vault`

An operational vault item's value, only from the lease the code runs under (plans/archive/Vault-Instances.md §3.7,
[Vaults](../security/Vaults.md#leases)): a kind's service that a provision or a deploy calls under its lease reads
the credentials it needs by binding. There is no member that hands out a vault value at will.

| Member | |
|---|---|
| `leased(binding)` | The fields of the item bound to `binding` (`AppInstance:demo:dbPassword`) in the thread's lease, as `{name: value}` |
| `leased(binding, field)` | One field of it, as text |

Each read writes a `VeLeaseUsed` event, committed before the value comes back; when the event cannot be written, or
the code runs under no lease, the lease names no such item, or it has ended or been revoked, `leased` throws. A
leased value stays in the operation: an async call, a call registered for the end of the transaction, a job run, a
queued call or a call's tx rules whose parameters or results hold one of its secret fields is refused, and it never
goes into a log or an event. The lease is the thread's while the operation runs, so every script on that thread under
it (a rule a call fires, another service it calls) reads it too ([Vaults](../security/Vaults.md#leases)). A build
without the `vault` feature throws that the vault is not built in.

## `ec.mail`

The one reader of a received message's `Authentication-Results` (RFC 8601), for code that trusts "the receiving server
authenticated this sender": the mail client's remote images, a post by mail, a held message's sender. It reads quoted
strings and comments as the RFC has them, so a sender's text inside a quoted property (`smtp.mailfrom="x; dmarc=pass
header.from=a.org"`) is never a result. In every build (`moqui_lib::mail_auth`, which the mail listener reads with too).

| Member | |
|---|---|
| `authVerdict(headers, from, trusted)` | `"pass"`, `"fail"` or null for the From address `from` (`ann@a.org` or `Ann <ann@a.org>`). `headers` is the raw header block (`headersString`), or a list of the `Authentication-Results` values, topmost first; `trusted` is an authserv-id or a list of them. `"fail"` when any field's first DMARC result is `fail` for the From domain (its `header.from` that domain, or none named; a mailing list's upstream failure for the author's domain is not one). `"pass"` only from the topmost field, when its authserv-id is one of `trusted` and its first DMARC result passed with `header.from` the From domain, or its first DKIM result passed with `header.d` (or `header.i`) that very domain (strict alignment). A lower field of a trusted id, another server's, another domain's or a later result of a method counts for nothing. With `trusted` empty there is no pass |

## Differences from Moqui Java

A script written for Moqui Java ports with the same member names. These are the places where what a member does or
returns is not what Java's does. [JS-XML-Actions](JS-XML-Actions.md#groovy-that-does-not-carry-over) has the Groovy
that does not carry over.

### Behaviour

- **Values.** A decimal is a `Decimal` host value with methods, not a number with operators, and a timestamp is
  ISO-8601 text ([JS-Globals](JS-Globals.md)). A Java `Map` is a plain object and a `List` an array, so
  `ec.message.errors`, `messages`, `messageInfos`, `publicMessages` and `validationErrors` are arrays, empty when there
  is nothing, and a validation error is a plain object with `stringPretty` for Java's `toStringPretty()`.
- **Entity lists.** The filters and orders (`filterByAnd`, `filterByDate`, `filterByCondition`, `filterByLimit`,
  `orderByFields`, `removeByAnd`, `sort`, `reverse`) change the list in place and return it, as Java's do. The Array
  methods `map`, `filter`, `slice`, `concat` and `toSorted` return plain arrays, not entity lists.
- **Entity values.** `==` on two values is identity; use `equals`. `update()` writes only the fields that changed since
  the value was read or last written.
- **Finds.** A find can run more than once. `fetchSize` and `maxRows` are accepted and not used; `resultSetConcurrency`
  is accepted and an iterator is read only. `deleteAll`, `updateAll` and `purge` refuse a name in a `condition(map)` that
  the entity does not have, which Java leaves out there as in a read. Operators are names, not enum constants. The data
  loader's `useTryInsert` is accepted and not used.
- **`ec.web`** exists outside a web request, with null and empty reads, where Java's `ec.web` is null. Test
  `ec.web.request`, not `ec.web`, to tell whether there is a request.
- **`ec.context`.** A name reads and writes as a property, and a context name wins over a method of the same name, so
  read a name such as `size` with `get`.
- **Service calls.** `distribute` and a job's `localOnly` have no effect: a call runs on this server. `callFuture` is
  on every call builder. A sync call that fails gives an error message and null, not an exception, except an
  authorization failure and a call with `throwOnError(true)`.
- **RestClient.** `callFuture()` makes the call at once, on the calling thread. Text bodies are sent as UTF-8 whatever
  `encoding` names. `xmlNode()` gives an `MNode`.
- **`ec.user.getNowCalendar()`** gives a `Date`. `ec.l10n.parseDateTime` gives a timestamp.
- **`ec.logger`** has no fatal level: `FATAL_INT` logs as an error and `ALL_INT` as a trace.
- **`ec.search`** replaces `ec.elastic`. It takes query trees and Elasticsearch queries (`elasticQuery`) and runs on
  the configured backend.
- **`ec.transaction`** is the transaction of the default entity group. `getStatus()` gives 0, 1 or 6 only.
- **`ec.entity.startTxCacheDb`** takes `hold` true only: a transaction cache that flushes to the database is refused.
  `clearEntityDefinitionFromCache` drops every definition built from rows, not the one named.
- **`ec.resource`.** `getUriReference` takes a location. `xslFoTransform` returns the PDF bytes and ignores `out`.
  `getLocationText`'s second argument is a charset name. A stream is read whole, in a window, or written to a
  location.
- **`ec.l10n`.** `getAvailableLocales()` is a fixed list. `ec.service.getCronDescription` is English whatever the
  locale. `ec.entity.formatFieldString` gives the text as stored.
- **`ec.artifactExecution`** keeps no history: what ran is in the telemetry traces
  ([Monitoring](../tools/Monitoring.md)).
- **`ec.factory.isDestroyed()`** is always false, and `ec.factory.entity` and the rest are `ec`'s own facades.

### Additions

Members Moqui Java does not have.

| Facade | |
|---|---|
| `ec` | `search`, `llm` |
| `ec.context` | Property reads and writes, `in`, `delete`, `Object.keys` |
| `ec.user` | `sessionKey`, `agentAtWork`, `defaultLocale`, `defaultTimeZone`, `passwordRules`, `loginRules`, `endVisit`, `hashPassword`, `passwordsMatch`, `checkOldPassword`, `preAuthenticated`, `keepPasswordProof`, `checkCountedCode`, `checkCountedRecoveryCode`, `operatorUid`, `openFactorEnrolment`, `takeFactorCode`, `countFailedLogin`, `accountMaySignIn`, `accountOpen`, `canonicalUsername`, `initialAdminLocal`, `initialAdminAllowed`, `singleUseCodeHash`, `passwordRefused`, `secondFactorRequired`, `signInFactors`, `printedCodeHashes`, `matchSingleUseCode`, `codeAttempt`, `randomCode`, `randomString`, `serverGrant`, `checkServerGrant`, `totpSecret`, `totpCodeValid`, `totpCodeStep`, `totpUri`, `timestampMillis` |
| `ec.l10n` | `getAvailableTimeZones`, `getAvailableLocales`, the time zone argument of `format`, `addPeriod` |
| `ec.resource` | `makeChangeSet`, `putContent`, `getLastChange`, `getChildChanges`, `getChangeLog`, `getTreeSize`, `getContentAddress`, `getPublicTag`, `walkChanges`, `getStorageStatus`, `getUnlisted`, `isStorageReadOnly`, `getDiskRoots`, `isDiskWithin`, `restoreVersion`, `getVersionBytes`, `textDiff`, `readLines`, `digest`, `digestBytes`, `protectContent`, `readProtectedContent`, `readObservedContent`, `releaseProtectedContent`, `digestText`, `hmac`, `gunzip`, `extractArchive`, `writeZip`, `writeTarGz`, `extractText`, `readSheetPreview`, `readSheet`, `readSqlite`, `makeThumbnail`, `makeStickerThumbnail`, `makePdfPreview`, `imageAvailable`, `makeGrant`, `checkGrant`, `writePrivateFile`, `markdownHtml`, `code128Svg`, `barcodeSvg`, `parseGs1`, `isValidGs1CheckDigit`, `theme`; version notes on a reference's `putText`, `putBytes` and `putStream`, and `getVersionDiff` |
| `ec.artifactExecution` | `runAsSystem`, `runAsLogin`, `runAsUser`, `isPermitted`, `isPermittedOwn` |
| `ec.entity` | `checkTables`, `runSqlStatement`, `testConfConnection`, `runSqlCountConf`, `runSqlUpdateConf`, `addJsonKeyIndex`, `dropJsonKeyIndex`; EntityFind `forNoKeyUpdate`, `purge`; the `forNoKeyUpdate` argument of `findRelated` and `findRelatedOne`; EntityValue `getEntityNamePretty`, and fields and relationships as properties; EntityList as an array with the Array methods |
| `ec.service` | `throwOnError`, `nextCronExecution`, `restApi.resolveService`, `passAuthority`, `ssoAvailable`; RestClient `addPropertyHeader`, `addPropertyParameter`, `bodyBytes`, `multipart`, `streamFrom`, `followRedirects`, `denyInternal`, `allowInternal`, `send`, `download`; response `bytes`, `downloaded`, `location`, `size`, `md5` |
| `ec.screen` | `render(options)`, `renderBytes`, `isRenderModeBinary`, `isAgentRender`, `staticReport`, `getTransitionInfo`; a screen test's `header`, `clientModes`, `withStaticData`, `agent`, and a result's `status`, `headers`, `header` |
| `ec.web` | `rotateSession`, `renewSession`, `declineSession`, `noteAuthFailure`, `getPageMessages`, `request.bodyText`, `request.bodyBytes`, `request.headerPairs`, `response.write`, `response.forward` |
| `ec.factory` | `hasFeature`, `getStartupReport`, `getInstanceId`, `getThreadList` |
| `ec.makeNotificationMessage()` | `reason`, `reasonEnumId`, `record`, `recordEntityName`, `recordId`, `actorUserId`, `appName` |

### Not available

Java members that are not there, and what to use.

| Java member | |
|---|---|
| `ec.runAsync(closure)` | `ec.service.async()` |
| `ec.isSimSession` | Not there |
| `ec.getElastic()`, `ec.elastic` | [`ec.search`](#ecsearch) |
| `ec.initWebFacade`, `ec.destroy`, `ec.getContextBinding` | Not there: the host makes and ends the execution context, and the context is the script's names |
| `ec.context.clone` | `ec.context.getCombinedMap()` for a copy of the visible names |
| `ec.message.copyMessages` | Not there |
| `ec.message.addError(ValidationError)` | `addValidationError(form, field, serviceName, message)` |
| `ec.l10n.formatDateTime(Calendar, ...)` | `ec.l10n.format(timestamp, pattern, locale, timeZone)` |
| `ec.l10n.parseTimestamp` locale argument | Accepted and not used |
| `ec.cache.registerCache`, `ec.cache.getCache(name, K, V)` | `getCache(name)`: a cache is made on first use and its keys are text |
| `ec.transaction` XA resource, enlist and synchronization calls | `ec.service.special()` for work at commit or rollback |
| `ec.artifactExecution.getHistory`, `printHistory` | The telemetry traces ([Monitoring](../tools/Monitoring.md)) |
| `ec.web.getServletContext`, `applicationAttributes` | Not there; `ec.cache` for server-wide state |
| `ec.web.savedPublicMessages` | Not there |
| `ec.web.handleJsonRpcServiceCall`, `handleEntityRestCall`, `handleServiceRestCall`, `handleSystemMessage` | Not there: the host routes REST and system messages itself |
| `ec.resource.getLocationDataSource` | `getLocationStream(location)`, or a reference's `openStream()` |
| `ec.resource.template(location, Writer)` | `template(location, data)` returns the text |
| `ec.factory.getExecutionContext`, `destroy`, class loaders, listener registration, `checkEmptyDb` | Not there |
| `ec.entity.sqlFind`, `getConnection` | `ec.entity.runSqlStatement(groupName, sql, limit)` |
| `ec.entity.rest` | Not there: the host routes entity REST itself |
| `ec.entity.makeEtlLoader` | `makeDataLoader()` |
| `ec.entity.getDataFeedDocuments` | `getDataDocuments(dataDocumentId, condition, from, thru)` |
| `ec.entity.find(MNode)` | `find(entityName)` and the chain methods |
| EntityFind `makeEntityDynamicView`, `EntityDynamicView` | A view entity, or a `DbViewEntity` |
| EntityFind option getters other than `getSelectFields`, `getEntityName`, `getLimit`, `getOffset`, `getPageIndex`, `getPageSize`, `getResultSetType`, `getFetchSize`, `getMaxRows`, `getQueryTextList` | Not there |
| EntityFind `extract` | Not there |
| EntityValue `touchField`, `checkFks`, `checkAgainstDatabase`, `checkAgainstDatabaseInfo` | The data loader's `check()` and `checkInfo()` compare data with the database |
| EntityValue `deleteWithCascade` | `deleteWithRelated(relationships)` |
| EntityValue `writeXmlText`, `makeXmlElement` | `makeDataWriter()`, or an iterator's `writeXmlText` |
| EntityList `getOffset`, `getLimit`, `getPageIndex`, `getPageSize`, `isFromCache` | The find's `getOffset()`, `getLimit()`, `getPageIndex()`, `getPageSize()` |
| EntityList `writeXmlText` | An iterator's `writeXmlText`, or `makeDataWriter()` |
| `ComparisonOperator`, `JoinOperator` enums | Operator names: `"equals"`, `"in"`, `"and"`, `"or"` |
| `ec.service.registerCallback` | Not there |
| `ec.service.callJsonRpc` | `ec.service.rest()` |
| `ec.service` `getRunnable`, `getCallable` | `ec.service.async()` |
| RestClient `addFieldPart`, `addFilePart` | `multipart(parts)` |
| RestClient `retry`, `timeoutRetry`, `maxResponseSize`, the pool settings | Not there |
| RestClient `stream`, `streamSse` | `send()`, with the body read by `bytes()` or passed on by `ec.web.response.forward()` |
| ScreenRender `encoding`, `macroTemplate`, `servletContextPath`, `saveHistory`, `getPostRenderContext` | Not there |
| ScreenRender `render(Writer)` | `render()` returns the text, `renderBytes()` the bytes |
