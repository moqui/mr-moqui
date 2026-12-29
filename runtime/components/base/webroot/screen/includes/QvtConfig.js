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

// calls of the settings: appRoot, the Comms app for this page, and appRoots, all the user may open
function commsRoots(ec) {
    const comms = ec.resource.script('component://framework/service/org/moqui/ui/CommsLinks.js')
    const appRoots = comms.appRoots()
    return { appRoot: appRoots.length ? appRoots[0].path : comms.appRoot(), appRoots: appRoots }
}

// The settings of the qvt client (docs/ui/Qvt-Client.md): the /qapps page writes them as one JSON block in the shell
// (qapps.xml, WebrootVue.qvt.html.fancy) and the desktop client gets them from its clientConfig transition, so both agree.
// No session token here: the page adds its own; the desktop client signs in by key and needs none.
//
// options: staticOnly (the runtime build of Vue, server-static templates only), localeTag, quasarLang, rumSettings,
// clientLevel (the session's client telemetry level from get#BrowserSettings, docs/tools/Monitoring.md Client events),
// privatePaths (where the page reports nothing), optedOut and reportsOffered (from the same service).
function build(ec, sri, options) {
    const staticOnly = !!options.staticOnly
    const localeTag = options.localeTag
    const quasarLang = options.quasarLang
    const rumSettings = options.rumSettings || null
    const clientLevel = String(options.clientLevel || 'off')
    // The snapshot of the user for the browser ec of a server-static screen: the account without its password columns, and the
    // preferences the user has set (ec.user.getPreference falls back to group and default values, so each is read through it).
    const account = ec.user.userAccount || {}
    const preferences = {}
    if (ec.user.userId) {
        // the user's own rows: read as the user where authorization may not be disabled (a preview, SEC-AI-102)
        const query = ec.entity.find('moqui.security.UserPreference').condition('userId', ec.user.userId)
        const found = (ec.artifactExecution.authzLocked() ? query : query.disableAuthz()).list()
        for (let i = 0; i < found.length; i++) {
            const key = found.get(i).get('preferenceKey')
            // Upgraded accounts may still have local queue names saved by the retired browser connector.
            if (key.startsWith('qz.')) continue
            preferences[key] = ec.user.getPreference(key)
        }
    }
    // SHELL_START_APP: the app /qapps opens on with no path, when the user may open it (the apps of the kept shell providers);
    // without the user's choice, the AppList
    // SHELL_DENSITY: comfortable (the default) or compact (docs/ui/Qvt-Client.md, Preferences)
    let startApp = ''
    const startPref = ec.user.userId ? ec.user.getPreference('SHELL_START_APP') : null
    if (startPref) {
        try {
            if (sri.getShellProviders('notificationTopics', true).apps.some((app) => app.name === startPref)) startApp = startPref
        } catch (e) { ec.logger.warn('Start app ' + startPref + ' not checked: ' + e) }
    }
    const logoList = sri.getThemeValues('STRT_HEADER_LOGO')
    const titleList = sri.getThemeValues('STRT_HEADER_TITLE')
    // STRT_AVATAR_URL is a template with the characters ${userId}. Do not expand it here: the browser replaces the user id.
    const avatarList = sri.getThemeValues('STRT_AVATAR_URL')
    // The Quasar configuration of the theme (brand colors, notify, loadingBar) as JSON in a STRT_QUASAR_CONFIG resource; a bad one is logged and skipped.
    let quasarConfig = null
    for (const text of sri.getThemeValues('STRT_QUASAR_CONFIG')) {
        try { quasarConfig = Object.assign(quasarConfig || {}, JSON.parse(text)) } catch (e) { ec.logger.error('Theme STRT_QUASAR_CONFIG is not JSON: ' + e) }
    }
    // Appearance (docs/ui/Qvt-Client.md, Appearance): the theme's color schemes and fonts, the user's choices the theme's policy
    // allows, the effective scheme and the style sheets the page links before the client starts, after the theme's
    // STRT_APPEARANCE_SERVICE extensions (org.moqui.ui.ShellServices.get#Appearance). A failure is logged and the shell keeps its own look.
    let appearance = { colorSchemes: [], fonts: [], values: {}, links: [], policy: {}, keys: [], tokens: {} }
    try {
        appearance = ec.service.sync().name('org.moqui.ui.ShellServices.get#Appearance')
                .parameter('screenThemeId', sri.getCurrentThemeId()).disableAuthz().call().appearance || appearance
    } catch (e) { ec.logger.error('Appearance of theme ' + sri.getCurrentThemeId() + ' not built: ' + e) }
    const lockedKeys = (appearance.policy && appearance.policy.lockedKeys) || []
    // the theme's forced mode wins; a locked mode or density is the shell's default, not what the user chose before
    // A boolean mode is the permission to choose, not a forced color mode.
    const policyMode = appearance.policy && appearance.policy.mode
    const forcedMode = ['light', 'dark', 'auto'].includes(policyMode) ? policyMode : ''
    const darkPref = forcedMode ? (forcedMode === 'dark' ? 'true' : forcedMode === 'auto' ? 'auto' : 'false')
            : lockedKeys.includes('QUASAR_DARK') ? null : ec.user.getPreference('QUASAR_DARK')
    const watchOffered = !!ec.user.userId && ec.factory.getConfValue('entity-facade/entity-watch@enabled') === 'true'
    // What is allowed to a guarded account, such as a child's (docs/ai/Guarded-Accounts.md), of what the page itself decides; null for
    // any other. In a preview, which may not ask, it is any other's.
    const policy = ec.user.userId && !ec.artifactExecution.authzLocked()
            ? ec.resource.script('component://framework/service/org/moqui/agent/AccountPolicy.js').policyOf(ec.user.userId) : null
    const density = (ec.user.userId && !lockedKeys.includes('SHELL_DENSITY') && ec.user.getPreference('SHELL_DENSITY')) === 'compact' ? 'compact' : 'comfortable'
    return {
        pageTraceId: ec.context.sharedMap.telemetryPageTraceId || '', rum: rumSettings,
        // optedOut: the user chose off themselves, on which an app has its earlier records deleted
        clientTelemetry: { level: clientLevel, optedOut: !!options.optedOut, attemptTimeoutSeconds: Number(ec.factory.getConfValue('telemetry/client@attempt-timeout-seconds')) || 600,
            privatePaths: Array.from(options.privatePaths || [], String) },
        appHost: ec.web.getHostName(true), appRootPath: '', basePath: '/apps', linkBasePath: '/qapps',
        userId: ec.user.userId, username: ec.user.username, userFullName: (ec.user.userAccount && ec.user.userAccount.userFullName) || '',
        locale: localeTag, timeZone: ec.user.timeZone, quasarLang: quasarLang.replace(/-([a-zA-Z])/g, (m, ch) => ch.toUpperCase()),
        darkMode: darkPref == 'auto' ? 'auto' : darkPref == 'true', leftOpen: ec.user.getPreference('QUASAR_LEFT_OPEN') == 'true',
        leftMini: ec.user.getPreference('QUASAR_LEFT_MINI') == 'true', leftWidth: Number(ec.user.getPreference('QUASAR_LEFT_WIDTH')) || 0,
        trayWidth: Number(ec.user.getPreference('QUASAR_TRAY_WIDTH')) || 0,
        density: density, startApp: startApp,
        // Entity Watch (js/WebrootWatch.js): whether this server has it on, and whether the user (or a group of theirs) left it on
        entityWatchOffered: watchOffered, entityWatch: watchOffered && ec.user.getPreference('ENTITY_WATCH') !== 'false',
        notificationEndpoint: (ec.user.userId && System.getProperty('webapp_notification_endpoint')) || '',
        // calls (js/WebrootCall.js): the Comms app the call links and transitions are under, for a signed-in user with the socket;
        // appRoots, all they may open ({path, suite}), as a page goes on from one suite to another without a load
        calls: (ec.user.userId && System.getProperty('webapp_notification_endpoint')) ? commsRoots(ec) : null,
        // the account menu's Terminal, when the host serves the browser terminal (the /termws endpoint), but for an account from
        // outside, to which no client of the terminal is open
        terminalUrl: (ec.user.userId && System.getProperty('webapp_terminal_endpoint') && !ec.user.isOutsideAccount()) ? '/qapps/Terminal' : '',
        // the account menu's page of what one's pages report, while the server offers a choice (apps/ReportsOfUse.xml)
        reportsUrl: options.reportsOffered ? '/qapps/ReportsOfUse' : '',
        // the account menu's Account of somebody from outside: their page on the public site whose customer they are, another address
        accountUrl: accountUrlOf(ec),
        navPlugins: sri.getThemeValues('STRT_HEADER_NAVBAR_COMP'), accountPlugins: sri.getThemeValues('STRT_HEADER_ACCOUNT_COMP'),
        // Assist (js/WebrootAssist.js): the agents are built and on, and the user may use them (AgentUse); else the drawer makes no request
        assist: !!(ec.user.userId && ec.llm && ec.llm.isEnabled() && ec.user.hasPermission('AgentUse')),
        userAccount: { partyId: account.partyId || '', emailAddress: account.emailAddress || '', userFullName: account.userFullName || '' },
        appearance: appearance,
        preferences: preferences, moquiVersion: shownVersion(ec), quasar: quasarConfig,
        // a notice before a link to another site is followed (js/WebrootVue.qvt.js onOutsideClick)
        leaveNotice: ec.factory.getConfValue('webapp-list/webapp[webroot]@leave-notice') === 'true',
        // a guarded account: whether a link to another site opens, after the page has asked (allowOutsideSites), or its address is shown as text
        guardedAccount: policy ? { allowOutsideSites: policy.allowOutsideSites === true } : null,
        // the longest path and query the server takes: the client sends a longer screen query as a body (moqui.uriTooLong)
        maxUriLength: Number(ec.factory.getConfValue('webapp-list/webapp[webroot]/web-protection/requests@max-uri-length')) || 8192,
        avatarUrl: avatarList.length ? String(avatarList[0]) : '',
        qvt: { build: staticOnly ? 'runtime' : 'compiler', handles: staticOnly ? ['static-template'] : ['merged-fragment', 'static-template'] },
        // the shell (m-qapps-root): the theme's logo, title and attribution, the logout URL, and its labels in the user's language
        shell: { logoUrl: logoList.length ? sri.buildUrl(logoList[0]).url : '', title: titleList.length ? ec.resource.expand(titleList[0], '') : '',
            logoutUrl: sri.buildUrl('/Login/logout').url, builtOn: ('Built on MR Moqui ' + shownVersion(ec)).trim() },
        labels: { sendCodeTo: ec.l10n.localize('Send code to'), documentation: ec.l10n.localize('Documentation'), notifyHistory: ec.l10n.localize('Notify History'),
            screenHistory: ec.l10n.localize('Screen History'), account: ec.l10n.localize('Account'), welcome: ec.l10n.localize('Welcome'),
            logout: ec.l10n.localize('Logout'), switchDarkLight: ec.l10n.localize('Switch Dark/Light'), reLogin: ec.l10n.localize('Re-Login'),
            authenticationCode: ec.l10n.localize('Authentication Code'), signIn: ec.l10n.localize('Sign in'), password: ec.l10n.localize('Password'),
            reloadPage: ec.l10n.localize('Reload Page'),
            leaveTitle: ec.l10n.localize('Leave this site?'), leaveNote: ec.l10n.localize('This link goes to {host}, another site with its own rules for your data.'),
            leaveOpen: ec.l10n.localize('Leave'), leaveStay: ec.l10n.localize('Stay'),
            // a guarded account that opens no other site
            outsideTitle: ec.l10n.localize('A link to another site'),
            outsideNote: ec.l10n.localize('This account does not open links to other sites. Whoever looks after it can allow that. The address, to read or copy:'),
            copy: ec.l10n.localize('Copy'), terminal: ec.l10n.localize('Terminal UI'),
            reportsOfUse: ec.l10n.localize('Reports of errors and use'),
            // the suite shell: launcher, search and palette, quick create, the tray and its counts, the keys (docs/ui/Qvt-Client.md)
            menu: ec.l10n.localize('Menu'), applications: ec.l10n.localize('Applications'), allApplications: ec.l10n.localize('All applications'), search: ec.l10n.localize('Search'),
            quickCreate: ec.l10n.localize('Create'), paletteCreate: ec.l10n.localize('Create: {label}'), quickCreateFirst: ec.l10n.localize('Create in this app'), today: ec.l10n.localize('Today'),
            chat: ec.l10n.localize('Chat'), mail: ec.l10n.localize('Mail'), messages: ec.l10n.localize('Messages'), close: ec.l10n.localize('Close'),
            trayNotifications: ec.l10n.localize('Alerts'), trayDialer: ec.l10n.localize('Call'), missedCalls: ec.l10n.localize('Missed calls'),
            closeTopmost: ec.l10n.localize('Close the dialog, menu or panel'), keyboardShortcuts: ec.l10n.localize('Keyboard shortcuts'),
            keysEverywhere: ec.l10n.localize('Everywhere'), keysScreen: ec.l10n.localize('This screen'), recent: ec.l10n.localize('Recent'), screens: ec.l10n.localize('Screens'),
            // a list's row keys (plans/archive/MR-Upgrade-Framework.md F3)
            keysList: ec.l10n.localize('A list row'), listMove: ec.l10n.localize('Move to the row before or after'), listEnds: ec.l10n.localize('Go to the first or last row'),
            listOpen: ec.l10n.localize('Open the row'), listEdit: ec.l10n.localize('Edit the row'), listSelect: ec.l10n.localize('Select the row'),
            listFind: ec.l10n.localize('Find in the list'), listNothingToOpen: ec.l10n.localize('Nothing to open on this row'), listKeysHint: ec.l10n.localize('Up and Down move between rows, Enter opens, e edits, Space selects, f finds'),
            // the keys that move a row of a tree and a card of the lanes
            keysTree: ec.l10n.localize('A row that moves'), treeUpDown: ec.l10n.localize('Move the row up or down'),
            treeInOut: ec.l10n.localize('Put the row under the one before it, or out of it'),
            keysLanes: ec.l10n.localize('A card of the lanes'), lanesMove: ec.l10n.localize('Move the card: the arrow keys choose the place, Enter puts it there'),
            lanesArrows: ec.l10n.localize('Move the card up, down or to the lane beside it'),
            // a record opened from a list: [ and ] (plans/archive/MR-Upgrade-Framework.md F5)
            recordPrevious: ec.l10n.localize('Previous record'), recordNext: ec.l10n.localize('Next record'), recordOf: ec.l10n.localize('{n} of {total}'),
            recordFirst: ec.l10n.localize("This is the list's first record"), recordLast: ec.l10n.localize("This is the list's last record"),
            recordFirstOfPage: ec.l10n.localize("This is the first record of the list's page; the page before is on the list"),
            recordLastOfPage: ec.l10n.localize("This is the last record of the list's page; the next page is on the list"),
            savedFinds: ec.l10n.localize('Saved finds'), actions: ec.l10n.localize('Actions'), more: ec.l10n.localize('More'),
            noResults: ec.l10n.localize('Nothing found'), paletteHint: ec.l10n.localize('Search screens, records and actions'),
            paletteEmpty: ec.l10n.localize('Type to search screens, records, people and actions'),
            paletteKeys: ec.l10n.localize('↑ ↓ to move, Enter to open, Ctrl+Enter in a new tab'),
            // the account menu's status (js/WebrootChat.js)
            statusOnline: ec.l10n.localize('Online'), statusAway: ec.l10n.localize('Away'), statusDnd: ec.l10n.localize('Do not disturb'),
            statusInvisible: ec.l10n.localize('Invisible'), statusOffline: ec.l10n.localize('Offline'),
            setStatus: ec.l10n.localize('Set a status message'), clearStatus: ec.l10n.localize('Clear status message'),
            statusText: ec.l10n.localize("What's your status?"), emoji: ec.l10n.localize('Emoji'), clearAfter: ec.l10n.localize('Clear after'),
            dontClear: ec.l10n.localize("Don't clear"), minutes30: ec.l10n.localize('30 minutes'), hour1: ec.l10n.localize('1 hour'),
            hours4: ec.l10n.localize('4 hours'), thisWeek: ec.l10n.localize('This week'),
            save: ec.l10n.localize('Save'), cancel: ec.l10n.localize('Cancel'),
            // the account menu's Theme, and the Appearance dialog (m-appearance-dialog)
            theme: ec.l10n.localize('Theme'), appearance: ec.l10n.localize('Appearance'), appearanceMode: ec.l10n.localize('Mode'), modeLight: ec.l10n.localize('Light'),
            modeDark: ec.l10n.localize('Dark'), modeAuto: ec.l10n.localize('Auto (system)'), colorScheme: ec.l10n.localize('Color scheme'),
            accentColor: ec.l10n.localize('Accent color'), schemeColor: ec.l10n.localize('Scheme color'), fonts: ec.l10n.localize('Fonts'),
            fontBody: ec.l10n.localize('Text'), fontHeading: ec.l10n.localize('Headings'), fontMono: ec.l10n.localize('Code'),
            themeDefault: ec.l10n.localize('Theme default'), textSize: ec.l10n.localize('Text size'),
            sizeSmall: ec.l10n.localize('Small text (tables, captions)'), sizeLarge: ec.l10n.localize('Large text (headings)'),
            density: ec.l10n.localize('Density'), densityComfortable: ec.l10n.localize('Comfortable'), densityCompact: ec.l10n.localize('Compact'),
            motion: ec.l10n.localize('Motion'), motionAuto: ec.l10n.localize('Follow the system'), motionReduce: ec.l10n.localize('Reduce'),
            motionFull: ec.l10n.localize('Full'), readability: ec.l10n.localize('Readability'), lineRelaxed: ec.l10n.localize('Relaxed line spacing'),
            linksUnderline: ec.l10n.localize('Underline links'), corners: ec.l10n.localize('Corners'), cornersDefault: ec.l10n.localize('Rounded'),
            cornersSquare: ec.l10n.localize('Square'), cornersRound: ec.l10n.localize('More rounded'), resetDefaults: ec.l10n.localize('Reset to defaults'),
            done: ec.l10n.localize('Done'), terminalKeys: ec.l10n.localize('Terminal keys'), keysModern: ec.l10n.localize('Modern'),
            keysClassic: ec.l10n.localize('Classic (green screen)'), terminalKeysHint: ec.l10n.localize('For the terminal client: moqui tui, and over SSH'),
            watch: ec.l10n.localize('Changes by others'), watchTell: ec.l10n.localize('Tell me when what I have open is changed'),
            watchHint: ec.l10n.localize('Off, others do not see what you have open either'),
            // the account menu's Notifications on this device (js/WebrootPush.js)
            pushNotifications: ec.l10n.localize('Notifications on this device'), pushBlocked: ec.l10n.localize("Blocked in the browser's site settings"),
            pushBlockedHelp: ec.l10n.localize("Notifications are blocked for this site; allow them in the browser's site settings"),
            pushInstall: ec.l10n.localize('Add to Home Screen to get notifications when closed'), pushPageOpen: ec.l10n.localize('While a page is open'),
            pushServerOff: ec.l10n.localize('While a page is open; this server does not send push'), pushClosed: ec.l10n.localize('Also when the app is closed'),
            pushFailed: ec.l10n.localize('Could not turn on notifications on this device'),
            // the drawer's rail toggle
            expandMenu: ec.l10n.localize('Expand the menu'), collapseMenu: ec.l10n.localize('Collapse the menu'), resizeMenu: ec.l10n.localize('Resize the menu'),
            // the border of the drawer at the right (the tray)
            resizeTray: ec.l10n.localize('Resize the drawer'),
            // Assist (js/WebrootAssist.js; its other texts are moqui.assist.labels); {name} is the agent's name as the user
            // knows it (their own name for Assist), filled in the page
            assist: ec.l10n.localize('Assist'), askAssist: ec.l10n.localize('Ask {name}') }
    }
}

// The account page of the public site whose customer the user is, for an account from outside alone; '' for any other, for one of no site
// and where it cannot be read. The component that has the sites answers it (user-facade/account-notices@site-service).
function accountUrlOf(ec) {
    // where authorization may not be disabled (a preview, SEC-AI-102) the service cannot be asked
    if (!ec.user.userId || ec.artifactExecution.authzLocked() || !ec.user.isOutsideAccount()) return ''
    const service = ec.factory.getConfValue('user-facade/account-notices@site-service')
    if (!service) return ''
    ec.message.pushErrors()
    try {
        const found = ec.service.sync().throwOnError(true).name(service).parameters({ userId: ec.user.userId }).disableAuthz().call()
        const url = String((found && found.accountUrl) || '')
        return url.startsWith('https://') ? url : ''
    } catch (e) {
        ec.logger.error('The account page of user ' + ec.user.userId + ' on their site could not be read (' + service + '): ' + e)
        return ''
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}

// Whether the page finds by meaning (js/MoquiFind.js, docs/ui/Semantic-Find.md): a signed-in user on a server with an
// embedding model; otherwise the script is not loaded and Ctrl+F stays the browser's own find (mr-moqui plans/archive/Big-Reviews1.md
// B-12). A page that turns it on attaches it to its text (BOSS's Knowledge reader).
function findByMeaning(ec) {
    try {
        return !!(ec.user.userId && ec.search && ec.search.hasEmbedder())
    } catch (e) {
        ec.logger.warn('Whether an embedding model is set up was not read: ' + e)
        return false
    }
}

// The version of MR Moqui a page may show (the account menu), empty with webapp@show-version="false" (OWASP ASVS 13.4.6).
function shownVersion(ec) {
    return ec.factory.getConfValue('webapp-list/webapp[webroot]@show-version') === 'false' ? '' : ec.factory.moquiVersion
}

// The Quasar language pack of the user's locale, one of those vendored, else the first of the language, else en-US.
function quasarLangOf(localeTag) {
    const quasarLangs = ['en-US', 'de', 'es', 'fr', 'it', 'pt-BR', 'ja', 'zh-CN', 'ru', 'nl']
    const language = localeTag.split('-')[0]
    return quasarLangs.includes(localeTag) ? localeTag : quasarLangs.find((tag) => tag.split('-')[0] === language) || 'en-US'
}

;({ build: build, quasarLangOf: quasarLangOf, findByMeaning: findByMeaning, shownVersion: shownVersion })
