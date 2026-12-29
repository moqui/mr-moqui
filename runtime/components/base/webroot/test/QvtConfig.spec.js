/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

// The shell's settings builder restores the saved choice without mistaking permission to choose for a forced mode.
// No screen render or database is needed for the policy/choice precedence rule.
spec({database: false})

// isOutside: what the framework says of the account; site: what the service of the public sites does for the user it is given.
const SITE_SERVICE = 'test.Sites.get#AccountSite'
function configFor(policy, savedMode, getConfValue = () => null, {accountPolicy = null, ...options} = {}, {isOutside = false, isLocked = false, site = () => null, log = []} = {}) {
    const configModule = runInContext(ec.resource.getLocationText('component://webroot/screen/includes/QvtConfig.js'), {
        System: {getProperty: () => ''}
    })
    const preferences = {QUASAR_DARK: savedMode, 'qz.print.enabled': 'true', 'qz.printer.main.active': 'Legacy queue'}
    const keys = Object.keys(preferences)
    const appearance = {policy}
    const serviceOf = () => ({
        name(name) { this.called = name; return this }, parameter() { return this }, parameters(map) { this.given = map; return this },
        throwOnError() { return this }, disableAuthz() { return this },
        call() { return this.called === SITE_SERVICE ? site(this.given.userId) : {appearance} }
    })
    const find = {condition() { return this }, disableAuthz() { return this }, list: () => ({length: keys.length, get: index => ({get: () => keys[index]})})}
    const context = {
        user: {userId: 'UI_TEST', username: 'ui.test', userAccount: {}, getPreference: key => preferences[key] || null, isOutsideAccount: () => isOutside},
        entity: {find: () => find}, service: {sync: serviceOf}, context: {sharedMap: {}},
        artifactExecution: {authzLocked: () => isLocked},
        web: {getHostName: () => 'localhost'}, l10n: {localize: text => text},
        resource: {expand: text => text, script: () => ({policyOf: () => accountPolicy})},
        factory: {moquiVersion: 'test', getConfValue},
        message: {pushErrors: () => log.push('push'), clearErrors: () => log.push('clear'), popErrors: () => log.push('pop')},
        logger: {error: message => {
            if (!message.startsWith('The account page')) throw new Error(message)
            log.push(message)
        }}
    }
    const sri = {getThemeValues: () => [], getCurrentThemeId: () => 'DEFAULT_QUASAR', buildUrl: path => ({url: path})}
    return configModule.build(context, sri, {localeTag: 'en-US', quasarLang: 'en-US', ...options})
}

feature('the page is told where its browser reports nothing', {
    expect() {
        assert.equal(configFor({}).clientTelemetry.privatePaths.length, 0)
        const told = configFor({}, 'true', () => null, {privatePaths: ['/apps/village']})
        assert.equal(told.clientTelemetry.privatePaths.join(), '/apps/village')
    }
})

feature('the shell ignores obsolete printer preferences on upgraded accounts', {
    expect() {
        const cfg = configFor({}, 'true')
        assert.equal(cfg.qz, undefined)
        assert.deepEqual(Object.keys(cfg.preferences), ['QUASAR_DARK'])
    }
})

// Their account is on the public site whose customer they are; anybody else has theirs on this server.
feature('only an account from outside is given the address of its account on its site, and only a safe one', {
    expect() {
        const url = 'https://club.example.test/account/Settings'
        const conf = name => name === 'user-facade/account-notices@site-service' ? SITE_SERVICE : null
        const of = (more, getConfValue = conf) => configFor({}, 'true', getConfValue, {}, more).accountUrl
        const asked = []
        const site = userId => { asked.push(userId); return {siteName: 'Club', accountUrl: url} }
        assert.equal(of({isOutside: true, site}), url)
        assert.equal(of({isOutside: false, site}), '')
        // a preview asks nothing
        assert.equal(of({isOutside: true, isLocked: true, site}), '')
        assert.deepEqual(asked, ['UI_TEST'])
        // of no site, and with no component that has sites
        assert.equal(of({isOutside: true, site: () => null}), '')
        assert.equal(of({isOutside: true, site}, () => null), '')
        for (const unsafe of ['javascript:alert(1)', 'http://club.example.test/', '//club.example.test/', ' https://club.example.test/'])
            assert.equal(of({isOutside: true, site: () => ({accountUrl: unsafe})}), '', unsafe)
        // what fails is logged, and leaves the page and the messages of its request as they were
        const log = []
        assert.equal(of({isOutside: true, log, site: () => { throw new Error('no sites today') }}), '')
        assert.deepEqual([log[0], ...log.slice(2), log.length], ['push', 'clear', 'pop', 4])
        assert.ok(log[1].includes('no sites today'))
    }
})

feature('the shell restores saved dark, light and automatic choices when mode changes are allowed', {
    expect() {
        for (const [saved, expected] of [['true', true], ['false', false], ['auto', 'auto']]) {
            assert.equal(configFor({mode: true, lockedKeys: []}, saved).darkMode, expected)
            assert.equal(configFor({}, saved).darkMode, expected)
        }
    }
})

feature('a forced or locked mode takes precedence over the saved choice', {
    expect() {
        for (const [mode, expected] of [['dark', true], ['light', false], ['auto', 'auto']]) {
            assert.equal(configFor({mode, lockedKeys: ['QUASAR_DARK']}, 'true').darkMode, expected)
        }
        assert.equal(configFor({mode: false, lockedKeys: ['QUASAR_DARK']}, 'true').darkMode, false)
    }
})

feature('the shell asks before a link to another site only with webapp@leave-notice on', {
    expect() {
        assert.equal(configFor({}).leaveNotice, false)
        const asks = configFor({}, 'true', name => name.endsWith('webapp[webroot]@leave-notice') ? 'true' : null)
        assert.equal(asks.leaveNotice, true)
        assert.ok(asks.labels.leaveNote.includes('{host}'))
    }
})

// v5.0.0-13.4.6: a deployment may keep the version out of what its users see
feature('the shell gives the version of MR Moqui unless webapp@show-version is false', {
    expect() {
        const shown = configFor({}, 'true')
        assert.deepEqual([shown.moquiVersion, shown.shell.builtOn], ['test', 'Built on MR Moqui test'])
        const hidden = configFor({}, 'true', name => name.endsWith('@show-version') ? 'false' : null)
        assert.deepEqual([hidden.moquiVersion, hidden.shell.builtOn], ['', 'Built on MR Moqui'])
    }
})

// Big-Reviews1 B-12: the shell loads the find by meaning only for a signed-in user where an embedding model is set up
feature('the find by meaning is loaded only with an embedding model, for a signed-in user', {
    expect() {
        const lib = runInContext(ec.resource.getLocationText('component://webroot/screen/includes/QvtConfig.js'), {
            System: {getProperty: () => ''}
        })
        const of = (userId, hasEmbedder) => lib.findByMeaning({user: {userId}, search: {hasEmbedder: () => hasEmbedder},
            logger: {warn: () => {}}})
        assert.equal(of('UI_TEST', true), true)
        assert.equal(of('UI_TEST', false), false)
        assert.equal(of(null, true), false)
        assert.equal(lib.findByMeaning({user: {userId: 'UI_TEST'}, search: {hasEmbedder: () => { throw new Error('no search') }},
            logger: {warn: () => {}}}), false)
    }
})

feature('the shell is told whether a guarded account opens links to other sites, and of no other account anything', {
    expect() {
        const guarded = policy => configFor({}, 'true', () => null, {accountPolicy: policy}).guardedAccount
        assert.equal(guarded(null), null)
        assert.deepEqual(guarded({allowOutsideSites: true, allowLinks: false}), {allowOutsideSites: true})
        assert.deepEqual(guarded({allowOutsideSites: false, allowLinks: true}), {allowOutsideSites: false})
        assert.deepEqual(guarded({}), {allowOutsideSites: false})
    }
})
