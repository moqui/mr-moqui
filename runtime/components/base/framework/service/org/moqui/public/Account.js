/* Framework-only public identity bridge. CC0 plus patent grant. */
const prefix = 'moqui.security.public.'
const fail = (kind, text) => {
    const e = new Error(text)
    e.moquiErrorKind = kind
    throw e
}
const digest = (s) => ec.user.singleUseCodeHash(String(s))
const now = () => ec.user.timestampMillis(ec.user.nowTimestamp)
// An account that is gone, disabled for good (no disabledDateTime, as disable#UserAccount leaves it) or past its
// terminateDate, as the framework's own closed-account test. A tarpit lock (disabled with a disabledDateTime) stops new
// password sign-ins only, so failed logins by someone else do not end the owner's delegation (SEC-PSA-02).
const closed = (ua) =>
    !ua ||
    (ua.disabled === 'Y' && !ua.disabledDateTime) ||
    (ua.terminateDate && ec.user.timestampMillis(ua.terminateDate) <= now())
const find = (name, p) => ec.entity.find(prefix + name).condition(p)
const create = (name, p) => {
    const v = ec.entity.makeValue(prefix + name)
    for (const [k, x] of Object.entries(p)) v.set(k, x)
    v.create()
    return v
}
/* Counts one attempt of `key` in its window and answers whether it is within `limit`. With `peek` it counts nothing and
   answers whether one more would be: a caller that counts only failures asks first, then records a failure. */
function recordAttempt(p) {
    const duration = Number(p.windowMillis), time = now()
    const bucketId = digest(p.key + ':' + Math.floor(time / duration))
    const counters = ec.resource.script('component://framework/service/org/moqui/BucketCounter.js')
    const count = Number(counters.adjust('PublicAccount', bucketId, time, p.peek ? null : 1, null, duration).countValue)
    return { allowed: p.peek ? count < Number(p.limit) : count <= Number(p.limit) }
}
/* `verified`: the caller already authenticated this client another way, the host's PassAuthority over gRPC (the
   secret on its direct listener, or the edge link's identity); only its sites are checked then. Server code only. */
function clientRegistered(clientId, clientSecret, siteId, verified) {
    const sites = String(
        ec.factory.getConfValue('pass-authority/client[' + clientId + ']@sites') || '',
    ).split(',')
    return (
        !!clientId &&
        (verified === true ||
            // compared by digest on the server; the secret never reaches the script (SEC-SCR-03)
            System.propertyMatches(
                'pass-authority/client[' + clientId + ']@secret',
                clientSecret == null ? '' : String(clientSecret),
            )) &&
        (siteId == null || sites.includes(siteId))
    )
}
/* What a limit counts a client's address by, as the host's web protection does (its `client-ipv6-prefix`): an IPv6 address
   by its network, since one client holds the whole of it, any other text as it is. */
function clientNetwork(address) {
    const text = String(address || '').trim().toLowerCase()
    if (!/^[0-9a-f:]+$/.test(text) || !text.includes(':')) return text
    const [head, tail] = text.split('::').map((half) => half.split(':').filter(Boolean))
    const zeros = 8 - head.length - (tail?.length || 0)
    if (zeros < 0) return text
    const set = ec.factory.getConfValue('webapp-list/webapp[webroot]/web-protection@client-ipv6-prefix')
    const prefix = /^\d+$/.test(set || '') ? Number(set) : 64
    return [...head, ...Array(zeros).fill('0'), ...(tail || [])]
        .map((group, at) => {
            const cut = 16 - Math.min(16, Math.max(0, prefix - at * 16))
            return ((parseInt(group, 16) >> cut) << cut).toString(16)
        })
        .join(':')
}
/* A registered PASS deployment forwards its browser's address; everyone else is limited by their own. Mantle's
   PassAuthority sets the key (passRequester) for a call of a client it has verified, over REST or gRPC, only for the
   length of that call. The headers a request names a client by are not read here: PassApi counts wrong secrets. */
function requesterKey() {
    const preset = ec.user.context.passRequester
    if (preset) return String(preset)
    const request = ec.web?.request
    if (!request) return 'service'
    return clientNetwork(request.remoteAddr) || 'service'
}
/* Each action's limits: attempts per requester in ten minutes, and per address (an email or a user name) in its window.
   A sign-in ('session': startSession and completeSession) counts per requester, so one client cannot try one password
   on many accounts, and per user name, so many clients cannot try many passwords on one (SEC-PSA-01); a person's few
   sign-ins and second-factor steps stay well inside both. A code asked for ('code') counts per requester here; what one
   account may have sent is send#ExternalAuthcCode's own limit. */
const THROTTLE = {
    // the recovery of a lost factor, apart from registration's checks, which would else hold up a Cancel
    factorStep: { requester: 20 },
    factorRequest: { requester: 5, message: 'Wait before asking for another link' },
    verification: { requester: 20 },
    code: { requester: 20, message: 'Wait before asking for another code' },
    session: {
        requester: 20,
        address: 10,
        addressWindow: 600000,
        message: 'Wait before signing in again',
    },
}
function throttle(action, address) {
    const limits = THROTTLE[action] || {}
    const key = action + ':ip:' + requesterKey()
    const attempt = (key, limit, windowMillis) =>
        ec.service
            .sync()
            .throwOnError(true)
            .name('org.moqui.public.AccountServices.record#Attempt')
            .parameters({ input: { key, limit, windowMillis } })
            .requireNewTransaction(true)
            .call().result.allowed
    if (
        !attempt(key, limits.requester || 10, 600000) ||
        (address &&
            !attempt(
                action + ':address:' + String(address).trim().toLowerCase(),
                limits.address || 3,
                limits.addressWindow || 3600000,
            ))
    )
        fail(
            'Tarpit',
            ec.l10n.localize(limits.message ||
                'Wait before requesting more account instructions'),
        )
}
function verified() {
    const ua = ec.user.userAccount
    return (
        !!ua &&
        !!find('VerifiedAddress', {
            userId: ua.userId,
            emailAddress: ua.emailAddress,
        }).one()
    )
}
/* Placeholder until verification: nobody, including whoever asked for the mail, knows it. */
function unusablePassword() {
    const rules = ec.user.passwordRules
    return (
        ec.user.randomString(48) +
        '7'.repeat(Number(rules.minDigits) || 0) +
        '!'.repeat(Number(rules.minOthers) || 0)
    )
}
/* What update#PasswordInternal found wrong with a password, which the visitor can put right: the public messages after
   the first `told`. */
function passwordIssues(told) {
    return ec.message.getPublicMessages().slice(told).join('. ') || ec.l10n.localize('Password does not satisfy account policy')
}

/* The account a registration's address names, by its email address or its user name, either ignoring case, as
   create#UserAccount refuses one (SEC-PSA-06). */
function accountNamed(field, email) {
    return Array.from(
        ec.entity
            .find('moqui.security.UserAccount')
            .condition(ec.entity.conditionFactory.makeCondition(field, 'equals', email).ignoreCase())
            .limit(2)
            .list(),
    )[0] || null
}
/* Whether an account of a registration not verified yet was taken into use another way: enabled or disabled by hand (the
   audit log has the change), signed in to, or given a group. Its state is then the administrator's, not registration's. */
function takenUp(userId) {
    const rows = (entity, fields) => ec.entity.find(entity).condition(fields).useCache(false)
    const has = (entity, fields) => rows(entity, fields).limit(1).list().length > 0
    return (
        has('moqui.entity.EntityAuditLog', {
            changedEntityName: 'moqui.security.UserAccount',
            changedFieldName: 'disabled',
            pkPrimaryValue: userId,
        }) ||
        has('moqui.security.UserLoginHistory', { userId, successfulLogin: 'Y' }) ||
        Array.from(rows('moqui.security.UserGroupMember', { userId }).list()).some((row) => row.userGroupId !== 'ALL_USERS')
    )
}
/* end#OpenRegistration: an account that somebody enabled or disabled by hand waits for no first verification any more. Its
   links stop working, and a later registration of its address makes no new one. */
function endOpenRegistration(p) {
    const open = find('RegistrationChallenge', { userId: p.userId, newAccount: 'Y' }).forUpdate(true).list()
    for (const challenge of open) {
        if (!challenge.usedDate) challenge.set('usedDate', ec.user.nowTimestamp)
        challenge.set('newAccount', 'N')
        challenge.update()
    }
    return { ended: open.length }
}
function beginRegistration(p) {
    // the length first (RFC 5321's longest address): the pattern's work grows with the square of it
    if (String(p.emailAddress || '').length > 254 || !/^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(p.emailAddress || ''))
        fail('Unprocessable', ec.l10n.localize('A valid email address is required'))
    const email = p.emailAddress.trim().toLowerCase(),
        template = ec.factory.getConfValue('pass-authority@verification-template')
    if (!template) fail('Unavailable', ec.l10n.localize('Verification mail is not configured'))
    const old = accountNamed('emailAddress', email)
    const own = old && old.userId === ec.user.userId
    const neutral = { message: ec.l10n.localize('If eligible, verification instructions will be sent to the address.') }
    if (ec.user.userId && !own)
        fail('Unprocessable', ec.l10n.localize('Sign out before registering another address'))
    // Every request costs one password hash, as a new account's creation does, so the time of the answer does not tell a
    // new address from a claimed, unclaimed or refused one (SEC-PSA-06); the mail goes after the commit, on a worker.
    // A disabled account that never verified its address belongs to nobody yet; a later request replaces its challenge.
    const unclaimed =
        old &&
        !own &&
        old.disabled === 'Y' &&
        !find('VerifiedAddress', { userId: old.userId }).one() &&
        !!find('RegistrationChallenge', {
            userId: old.userId,
            newAccount: 'Y',
        }).one() &&
        !takenUp(old.userId)
    // an address another account has as its user name (not its email address) cannot make an account: answered as every
    // other request is, so the answer does not tell it apart
    const nameTaken = !old && !!accountNamed('username', email)
    if (nameTaken || (old && !own && !unclaimed)) {
        ec.user.hashPassword(unusablePassword())
        return neutral
    }
    if (old) ec.user.hashPassword(unusablePassword())
    // a new account and its challenge are written in one transaction of their own, so an account is never left without
    // its challenge (which would keep its address from registering again); a refusal (a name taken since the check) is
    // logged and answered as every other request is, never as a failure that tells the address apart
    ec.message.pushErrors()
    try {
        ec.transaction.runRequireNew(null, 'Registration not begun', () => {
            let userId = old?.userId
            if (!old) {
                const placeholder = unusablePassword()
                userId = ec.service
                    .sync()
                    .name('org.moqui.impl.UserServices.create#UserAccount')
                    .parameters({
                        username: email,
                        emailAddress: email,
                        newPassword: placeholder,
                        newPasswordVerify: placeholder,
                        disabled: 'Y',
                        deferIdentityLink: true,
                    })
                    .call()?.userId
                if (ec.message.hasError() || !userId) throw new Error('the account was not made')
            }
            for (const earlier of find('RegistrationChallenge', { userId })
                .forUpdate(true)
                .list())
                if (!earlier.usedDate) {
                    earlier.set('usedDate', ec.user.nowTimestamp)
                    earlier.update()
                }
            // the challenge's code is made by the worker that mails it (sendVerification): nothing of it is in this
            // request's parameters, so a call queued to the database when the service queue is full holds no code; until
            // then the digest is of a value nobody knows. The address is the account's own as stored (its case kept).
            const challengeId = ec.user.randomString(32)
            create('RegistrationChallenge', {
                registrationChallengeId: challengeId,
                userId,
                emailAddress: old?.emailAddress || email,
                tokenHash: digest(ec.user.randomString(64)),
                expireDate: now() + 3600000,
                newAccount: own ? 'N' : 'Y',
            })
            ec.service
                .special()
                .name('org.moqui.public.AccountServices.send#RegistrationVerification')
                .parameters({ challengeId })
                .registerOnCommit()
        })
    } catch (error) {
        ec.logger.error('Registration could not begin for a requested address: ' + String(error?.message || error).split('\n')[0])
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
    return neutral
}
/* send#RegistrationVerification, after the registration's commit: a new code for the challenge (its digest kept, the code
   only in the mail) and the verification mail. A challenge consumed or expired since gets none; a failed send is logged,
   and asking again resends. */
function sendVerification(p) {
    const c = find('RegistrationChallenge', { registrationChallengeId: p.challengeId || '' })
        .forUpdate(true)
        .one()
    if (!c || c.usedDate || ec.user.timestampMillis(c.expireDate) <= now()) return {}
    const template = ec.factory.getConfValue('pass-authority@verification-template')
    if (!template) return {}
    const token = ec.user.randomString(64)
    c.set('tokenHash', digest(token))
    c.update()
    ec.service
        .sync()
        .name('org.moqui.mail.EmailServices.send#EmailTemplate')
        .parameters({
            emailTemplateId: template,
            toAddresses: c.emailAddress,
            bodyParameters: { verificationToken: token },
            // no EmailMessage row: its body would keep the token in clear (SEC-MAIL-65)
            createEmailMessage: false,
        })
        .call()
    if (ec.message.hasError()) {
        ec.message.clearErrors()
        ec.logger.error('Registration verification mail failed for challenge ' + c.registrationChallengeId)
    }
    return {}
}
function verifyRegistration(p) {
    const c = find('RegistrationChallenge', {
        tokenHash: digest(p.token || ''),
    })
        .forUpdate(true)
        .one()
    if (!c || c.usedDate || ec.user.timestampMillis(c.expireDate) <= now())
        fail('NotFound', ec.l10n.localize('Verification link expired or not found'))
    if (c.newAccount === 'Y' && !p.newPassword)
        return { passwordRequired: true }
    const ua = ec.entity
        .find('moqui.security.UserAccount')
        .condition('userId', c.userId)
        .forUpdate(true)
        .one()
    // the address compared ignoring case: an account stored with a capital is still its own (SEC-PSA-06)
    if (!ua || String(ua.emailAddress || '').toLowerCase() !== String(c.emailAddress || '').toLowerCase())
        fail('NotFound', ec.l10n.localize('Verification link expired or not found'))
    // the first verification sets the password and enables the account: only one that nobody has taken into use since
    if (c.newAccount === 'Y' && takenUp(ua.userId))
        fail('NotFound', ec.l10n.localize('Verification link expired or not found'))
    if (
        !find('VerifiedAddress', {
            userId: ua.userId,
            emailAddress: ua.emailAddress,
        }).one()
    )
        create('VerifiedAddress', {
            userId: ua.userId,
            emailAddress: ua.emailAddress,
            verifiedDate: ec.user.nowTimestamp,
        })
    if (c.newAccount === 'Y') {
        const password = String(p.newPassword || '')
        const told = ec.message.getPublicMessages().length
        const out = ec.service
            .sync()
            .name('org.moqui.impl.UserServices.update#PasswordInternal')
            .parameters({
                userId: ua.userId,
                newPassword: password,
                newPasswordVerify: password,
                disabled: 'N',
            })
            .call()
        if (ec.message.hasError() || !out.updateSuccessful) {
            ec.message.clearErrors()
            fail('Unprocessable', passwordIssues(told))
        }
    }
    c.set('usedDate', ec.user.nowTimestamp)
    c.update()
    return { verified: true }
}
/* An address or a number as a page may show it before the second factor: enough for its owner to know it by. */
function masked(address) {
    const text = String(address || ''),
        at = text.lastIndexOf('@')
    return at > 0 ? text.slice(0, 1) + '•••' + text.slice(at) : '•••' + text.slice(-2)
}
/* What the sign-in that waits for a code takes: the kinds of factor, and those a code can be sent to
   (sendSessionCode). */
function factorsOffered() {
    const info = ec.service
        .sync()
        .name('org.moqui.impl.UserServices.get#ExternalUserAuthcFactorInfo')
        .call()
    ec.message.clearErrors()
    return {
        factorTypeEnumIds: Array.from(info?.factorTypeEnumIds || []),
        sendableFactors: Array.from(info?.sendableFactors || []).map((factor) => ({
            factorId: factor.factorId,
            factorTypeEnumId: factor.factorTypeEnumId,
            address: masked(factor.factorOption),
        })),
    }
}
/* A code for the sign-in or the password change whose password this session proved, or for a form of a signed-in account
   that asks for its password and a code, and good there alone (UserAuthcFactor.attemptHash). Nothing waiting, a factor that
   is not offered and a mail that fails answer alike; a limit is told, which only who gave the right password or is signed
   in reaches. */
function sendSessionCode(p) {
    if (ec.user.userId || ec.user.preAuthenticated('passwordChange')) {
        const out = ec.service
            .sync()
            .name('org.moqui.impl.UserServices.send#ExternalAuthcCode')
            .parameters({ factorId: p.factorId })
            // of its own, so a refusal that is not told does not roll back the caller's either
            .requireNewTransaction(true)
            .call()
        const refusal = ec.message.hasError() ? ec.message.errors[0] : null
        // the messages too: they name the whole address
        ec.message.clearAll()
        if (refusal && out?.limited) fail('Tarpit', refusal)
        if (refusal) ec.logger.warn('No code was sent for a public sign-in: ' + refusal)
    }
    return { message: ec.l10n.localize('If a sign-in waits for a code, it was sent. It is good for a few minutes, in this sign-in only.') }
}
function startSession(p) {
    const out = ec.service
        .sync()
        .name('org.moqui.impl.UserServices.login#UserAccount')
        .parameters({
            username: p.username,
            password: p.password,
            code: p.code,
        })
        .call()
    if (!out.loggedIn) {
        if (p.code) {
            ec.message.clearErrors()
            fail('AuthenticationRequired', 'Sign-in failed')
        }
        if (ec.web.sessionAttributes.moquiAuthcFactorRequired) {
            ec.message.clearErrors()
            return { authenticated: false, secondFactorRequired: true, ...factorsOffered() }
        }
        ec.message.clearErrors()
        fail('AuthenticationRequired', 'Sign-in failed')
    }
    return { authenticated: true, verified: verified() }
}
/* The client the host's PassAuthority over gRPC authenticated for the call under way (its direct listener's secret,
   or the edge link): Mantle's PassAuthority sets it in the user context around that call only, never from input. */
const transportVerified = (clientId) =>
    !!clientId && ec.user.context.passVerifiedClient === String(clientId)
function registeredClient(p) {
    if (
        !clientRegistered(
            p.clientId,
            p.clientSecret,
            p.siteId,
            transportVerified(p.clientId),
        )
    )
        fail('Unauthorized', ec.l10n.localize('Unregistered deployment or site'))
}
/* How long a delegation lasts from its sign-in however much it is used: twelve hours, or the server's absolute session
   limit (session-config absolute-hours) when that is less. */
function delegationMillis() {
    const hours = Number(
        ec.factory.getConfValue(
            'webapp-list/webapp[webroot]/session-config@absolute-hours',
        ) || 0,
    )
    return (hours > 0 && hours < 12 ? hours : 12) * 3600000
}
function issueDelegation(p) {
    const ua = ec.user.userId
        ? ec.entity
              .find('moqui.security.UserAccount')
              .condition('userId', ec.user.userId)
              .useCache(false)
              .one()
        : null
    if (!ua) fail('AuthenticationRequired', ec.l10n.localize('Complete authentication first'))
    registeredClient(p)
    const token = ec.user.randomString(64),
        expiresAt = now() + Math.min(15 * 60000, delegationMillis())
    create('DelegatedSession', {
        delegatedSessionId: ec.user.randomString(32),
        userId: ua.userId,
        clientId: p.clientId,
        siteId: p.siteId,
        // the session it is issued in: its visit, or its key where no visits are kept, which ends the delegation with it
        visitId: ec.user.sessionKey,
        credentialHash: digest(
            String(ua.currentPassword || '') +
                '|' +
                String(ua.passwordSalt || ''),
        ),
        tokenHash: digest(token),
        createdDate: ec.user.nowTimestamp,
        expireDate: expiresAt,
    })
    return {
        credential: token,
        expiresAt,
        subject: { handle: ua.username, verified: verified() },
    }
}
function authenticateDelegation(token, clientId, siteId) {
    const v = find('DelegatedSession', {
        tokenHash: digest(token),
        clientId,
        siteId,
    }).one()
    // from its issue, which is the sign-in: every sign-in on a frontend gets one of its own
    const cap = v?.createdDate
        ? ec.user.timestampMillis(v.createdDate) + delegationMillis()
        : 0
    if (
        !v ||
        v.revokedDate ||
        ec.user.timestampMillis(v.expireDate) <= now() ||
        cap <= now()
    )
        fail('AuthenticationRequired', ec.l10n.localize('Session expired'))
    const ua = ec.entity
        .find('moqui.security.UserAccount')
        .condition('userId', v.userId)
        .one()
    if (closed(ua)) fail('AuthenticationRequired', ec.l10n.localize('Session expired'))
    if (
        v.credentialHash &&
        v.credentialHash !==
            digest(
                String(ua.currentPassword || '') +
                    '|' +
                    String(ua.passwordSalt || ''),
            )
    ) {
        ec.logger.warn(
            'Delegation rejected because account credentials changed',
        )
        fail('AuthenticationRequired', ec.l10n.localize('Session expired'))
    }
    // one of a session with a key in a visit's place is revoked as that session ends (user/session.rs end_delegations)
    if (v.visitId && !v.visitId.startsWith('session:')) {
        const visit = ec.entity
            .find('moqui.server.Visit')
            .condition('visitId', v.visitId)
            .one()
        if (!visit || visit.thruDate) {
            ec.logger.warn(
                'Delegation rejected because the issuing visit ended or is unavailable',
            )
            fail('AuthenticationRequired', ec.l10n.localize('Session expired'))
        }
    }
    // Activity in the last third of the lifetime slides the expiry, never past the cap.
    const expires = ec.user.timestampMillis(v.expireDate)
    if (expires - now() < 5 * 60000 && expires < cap) {
        const renewed = ec.entity
            .find(prefix + 'DelegatedSession')
            .condition('delegatedSessionId', v.delegatedSessionId)
            .forUpdate(true)
            .one()
        renewed.set('expireDate', Math.min(now() + 15 * 60000, cap))
        renewed.update()
    }
    // Token issuance followed password/second factor; this request cannot supply a different subject.
    ec.user.internalLoginUser(ua.username)
    return v
}
function ssoHandoff(p, lock) {
    const q = find('SsoHandoff', { ssoHandoffId: p.handoffId }),
        row = (lock ? q.forUpdate(true) : q).one()
    if (
        !row ||
        row.usedDate ||
        ec.user.timestampMillis(row.expireDate) <= now() ||
        row.siteId !== p.siteId
    )
        fail('NotFound', ec.l10n.localize('Sign-in handoff expired'))
    return row
}
function prepareSso(p) {
    registeredClient(p)
    const callback = ec.factory.getConfValue(
        'pass-authority/client[' + p.clientId + ']@callback',
    )
    if (
        !callback ||
        !/^https?:\/\/[^/]+\//.test(callback) ||
        /[\r\n#]/.test(callback)
    )
        fail('Unavailable', ec.l10n.localize('SSO callback is not registered'))
    if (
        !String(ec.factory.getConfValue('pass-authority@sso-flows') || '')
            .split(',')
            .includes(p.authFlowId)
    )
        fail('Unauthorized', ec.l10n.localize('Sign-in provider is unavailable'))
    if (
        !/^[A-Za-z0-9_-]{16,80}$/.test(p.state || '') ||
        !/^[A-Za-z0-9_-]{64}$/.test(p.verifier || '')
    )
        fail('Unprocessable', ec.l10n.localize('Invalid sign-in challenge'))
    const flow = ec.entity
        .find('moqui.security.sso.AuthFlow')
        .condition('authFlowId', p.authFlowId)
        .one()
    if (
        !flow ||
        flow.disabled === 'Y' ||
        flow.inbound === 'Y' ||
        !['AftOidc', 'AftOauth'].includes(flow.authFlowTypeEnumId)
    )
        fail('Unavailable', ec.l10n.localize('Sign-in provider is unavailable'))
    const row = create('SsoHandoff', {
        ssoHandoffId: ec.user.randomString(32),
        clientId: p.clientId,
        siteId: p.siteId,
        authFlowId: p.authFlowId,
        callbackUri: callback,
        oauthState: p.state,
        verifierHash: digest(p.verifier),
        expireDate: now() + 600000,
    })
    return { handoffId: row.ssoHandoffId }
}
function startSso(p) {
    const row = ssoHandoff(p, false)
    if (row.codeHash) fail('NotFound', ec.l10n.localize('Sign-in handoff expired'))
    ec.web.sessionAttributes.passSsoHandoffId = row.ssoHandoffId
    const returnTo =
        '/rest/s1/pass/v1/sites/' +
        encodeURIComponent(row.siteId) +
        '/account/sso-complete?handoffId=' +
        encodeURIComponent(row.ssoHandoffId)
    ec.service
        .sync()
        .name('org.moqui.sso.AuthServices.login#User')
        // the site's page is another site to this server, and so is any that has a handoff of its own: the user is asked
        .parameters({ authFlowId: row.authFlowId, returnTo, askFirst: true })
        .call()
    return { started: true }
}
function completeSso(p) {
    const row = ssoHandoff(p, true)
    if (
        !System.secretEquals(ec.web.sessionAttributes.passSsoHandoffId, row.ssoHandoffId) ||
        row.codeHash
    )
        fail('NotFound', ec.l10n.localize('Sign-in handoff expired'))
    const ua = ec.user.userAccount
    if (!ua)
        fail('AuthenticationRequired', ec.l10n.localize('Complete account authentication first'))
    // the SSO sign-in itself passed the framework's own test, which a tarpit lock does not stop
    if (closed(ua)) fail('AuthenticationRequired', ec.l10n.localize('Account is unavailable'))
    const code = ec.user.randomString(64)
    row.set('userId', ua.userId)
    row.set('codeHash', digest(code))
    row.set('codeExpireDate', now() + 60000)
    row.update()
    ec.web.sessionAttributes.remove('passSsoHandoffId')
    return {
        redirectUrl:
            row.callbackUri +
            '?handoffId=' +
            encodeURIComponent(row.ssoHandoffId) +
            '&state=' +
            encodeURIComponent(row.oauthState) +
            '&code=' +
            encodeURIComponent(code),
    }
}
function exchangeSso(p) {
    registeredClient(p)
    const row = ssoHandoff(p, true)
    if (
        row.clientId !== p.clientId ||
        !System.secretEquals(digest(p.code || ''), row.codeHash) ||
        !System.secretEquals(digest(p.verifier || ''), row.verifierHash) ||
        ec.user.timestampMillis(row.codeExpireDate) <= now()
    )
        fail('AuthenticationRequired', ec.l10n.localize('Sign-in handoff expired'))
    const ua = ec.entity
        .find('moqui.security.UserAccount')
        .condition('userId', row.userId)
        .one()
    if (closed(ua)) fail('AuthenticationRequired', ec.l10n.localize('Account is unavailable'))
    ec.user.internalLoginUser(ua.username)
    row.set('usedDate', ec.user.nowTimestamp)
    row.update()
    return { ...issueDelegation(p), authenticated: true, verified: verified() }
}
/* The recovery of a lost second factor on a PASS site (org.moqui.impl.FactorRecoveryServices, docs/security/Factor-Recovery.md),
   by action. siteId and pageUrl (the site's own page, which the mails link to) come from the authority, never from the
   visitor. Every answer but a right code's is the same whoever asks: whether an account may recover is not told. */
function manageFactorRecovery(p) {
    const recovery = (verbNoun, parameters) => {
        const out = ec.service.sync().name('org.moqui.impl.FactorRecoveryServices.' + verbNoun).parameters(parameters).call()
        if (ec.message.hasError()) {
            ec.message.clearErrors()
            fail('Unprocessable', ec.l10n.localize('The recovery did not go on: start again'))
        }
        return out || {}
    }
    if (p.action === 'request') {
        throttle('factorRequest')
        recovery('request#CustomerRecovery', { siteId: p.siteId, pageUrl: p.pageUrl })
        return { requested: true }
    }
    if (p.action === 'start') {
        throttle('factorStep')
        return recovery('start#CustomerRecovery', { token: p.token, siteId: p.siteId })
    }
    if (p.action === 'cancel') {
        throttle('factorStep')
        return recovery('cancel#ByLink', { token: p.token })
    }
    if (p.action === 'use') {
        throttle('session', ec.web?.sessionAttributes?.moquiPreAuthcUsername || null)
        return recovery('use#RecoveryCode', { code: p.code, siteId: p.siteId })
    }
    if (p.action === 'enrolment') return recovery('get#Enrolment', { issuer: p.issuer, pageUrl: p.pageUrl })
    if (p.action === 'confirm') {
        throttle('factorStep')
        const out = recovery('confirm#Enrolment', { code: p.code })
        return out.signedIn ? { ...out, authenticated: true, verified: verified() } : out
    }
    fail('Unprocessable', ec.l10n.localize('Unsupported account security action'))
}
function execute(op, p) {
    const was = ec.artifactExecution.disableAuthz()
    try {
        if (op === 'recordAttempt') return recordAttempt(p)
        if (op === 'prepareSso') return prepareSso(p)
        if (op === 'startSso') return startSso(p)
        if (op === 'completeSso') return completeSso(p)
        if (op === 'exchangeSso') return exchangeSso(p)
        if (op === 'beginRegistration') {
            throttle('registration', p.emailAddress)
            return beginRegistration(p)
        }
        if (op === 'sendVerification') return sendVerification(p)
        if (op === 'endOpenRegistration') return endOpenRegistration(p)
        if (op === 'verifyRegistration') {
            throttle('verification')
            return verifyRegistration(p)
        }
        if (op === 'startSession' || op === 'completeSession') {
            throttle(
                'session',
                p.username ||
                    ec.web?.sessionAttributes?.moquiPreAuthcUsername ||
                    null,
            )
            return startSession(p)
        }
        if (op === 'sendSessionCode') {
            throttle('code')
            return sendSessionCode(p)
        }
        if (op === 'issueDelegation') return issueDelegation(p)
        if (op === 'requestRecovery') {
            throttle('recovery', p.emailAddress)
            ec.service
                .sync()
                .name('org.moqui.impl.UserServices.reset#Password')
                .parameters({ username: p.emailAddress })
                .call()
            ec.message.clearErrors()
            return {
                message: ec.l10n.localize('If eligible, recovery instructions will be sent.'),
            }
        }
        if (op === 'manageFactorRecovery') return manageFactorRecovery(p)
        if (op === 'manageAccount') {
            const ua = ec.user.userAccount
            if (!ua) fail('AuthenticationRequired', ec.l10n.localize('Sign in to continue'))
            if (p.action === 'password') {
                const told = ec.message.getPublicMessages().length
                const out = ec.service
                    .sync()
                    .name('org.moqui.impl.UserServices.update#Password')
                    .parameters({
                        userId: ua.userId,
                        oldPassword: p.oldPassword,
                        newPassword: p.newPassword,
                        newPasswordVerify: p.newPasswordVerify,
                        code: p.code,
                        // also end the account's login keys, MCP clients and app passwords
                        endCredentials: p.endCredentials === true || p.endCredentials === 'true',
                    })
                    .call()
                if (out?.passwordIssues && ec.message.hasError()) {
                    ec.message.clearErrors()
                    fail('Unprocessable', passwordIssues(told))
                }
                return out
            }
            // the addresses and phones a page can have a code sent to beside a form that asks for one
            if (p.action === 'factors') {
                const required = ec.service
                    .sync()
                    .name('org.moqui.impl.UserServices.get#UserAuthcFactorRequired')
                    .parameters({ userId: ua.userId })
                    .call()?.secondFactorRequired
                return { sendableFactors: required ? factorsOffered().sendableFactors : [] }
            }
            if (p.action === 'endVisit')
                return ec.service
                    .sync()
                    .name('org.moqui.impl.UserServices.end#UserVisit')
                    .parameters({ visitId: p.visitId })
                    .call()
            fail('Unprocessable', ec.l10n.localize('Unsupported account security action'))
        }
        if (op === 'endSession') {
            ec.user.logoutUser()
            return { authenticated: false }
        }
        fail('NotFound', ec.l10n.localize('Account action not found'))
    } finally {
        if (!was) ec.artifactExecution.enableAuthz()
    }
}
;({ execute, authenticateDelegation, clientRegistered, clientNetwork, requesterKey })
