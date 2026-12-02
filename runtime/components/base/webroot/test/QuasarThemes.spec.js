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

// The seeded Quasar themes, their color schemes and fonts (data/WebrootQuasarThemeData.xml, WebrootQuasarThemesData.xml;
// docs/ui/Qvt-Client.md, Appearance and Themes): each scheme's text reads on its surfaces (get#SchemeContrast), and each
// theme's default scheme, style sheets and fonts are there.
// Run: ./moq test webroot --spec QuasarThemes

// The pairs a seeded scheme may fail, each with why it still reads: "SCHEME mode foreground/background".
const CONTRAST_EXCEPTIONS = {
    // a filled button of the tube schemes is inverse video: their extraCss writes its label in the page's black
    "PHOSPHOR dark white/primary": "the label is #021405 (extraCss)",
    "AMBER dark white/primary": "the label is #140c00 (extraCss)",
}

const WEBROOT = "component://webroot/screen/webroot"

function asAdmin(run) {
    ec.artifactExecution.disableAuthz()
    try { return run() } finally { ec.artifactExecution.enableAuthz() }
}

// a style sheet the webroot serves (/css or /libs) is a file of it; another (a component's mount, a host) is not checked here
function servedHere(path) {
    return typeof path === "string" && (path.startsWith("/css/") || path.startsWith("/libs/"))
}

function fileThere(path) {
    try { return !!ec.resource.getLocationText(WEBROOT + path) } catch (e) { return false }
}

feature("every seeded color scheme's text reads on its surfaces, in light and dark", {
    when() {
        return asAdmin(() => {
            const schemes = ec.entity.find("moqui.screen.ScreenColorScheme").list().map(row => row.colorSchemeId)
            const failures = []
            let checked = 0
            for (const colorSchemeId of schemes) {
                const result = ec.service.sync().name("org.moqui.ui.ShellServices.get#SchemeContrast")
                    .parameters({colorSchemeId}).call()
                for (const check of result.checks) {
                    checked++
                    const key = `${colorSchemeId} ${check.mode} ${check.foreground}/${check.background}`
                    if (!check.passes && !CONTRAST_EXCEPTIONS[key])
                        failures.push(`${key}: ${check.foregroundValue} on ${check.backgroundValue} is ${check.ratio}, under ${check.minimum}`)
                }
            }
            return {schemes, checked, failures}
        })
    },
    then({schemes, checked, failures}) {
        schemes.length >= 5
        checked > 0
        failures == []
    }
})

feature("each Quasar theme's default scheme is one it offers, and its style sheets and fonts are served", {
    when() {
        return asAdmin(() => {
            const themes = ec.entity.find("moqui.screen.ScreenTheme").condition({screenThemeTypeEnumId: "STT_INTERNAL_QUASAR"})
                .list().map(row => row.screenThemeId)
            const problems = []
            for (const screenThemeId of themes) {
                const {appearance} = ec.service.sync().name("org.moqui.ui.ShellServices.get#Appearance")
                    .parameters({screenThemeId}).call()
                const offered = appearance.colorSchemes.map(scheme => scheme.id)
                if (appearance.defaultSchemeId && !offered.includes(appearance.defaultSchemeId))
                    problems.push(`${screenThemeId}: default scheme ${appearance.defaultSchemeId} is not offered`)
                const sheets = ec.entity.find("moqui.screen.ScreenThemeResource")
                    .condition({screenThemeId, resourceTypeEnumId: "STRT_STYLESHEET"}).list().map(row => row.resourceValue)
                for (const sheet of sheets.filter(servedHere)) if (!fileThere(sheet)) problems.push(`${screenThemeId}: no ${sheet}`)
            }
            const fonts = ec.entity.find("moqui.screen.ScreenFontOption").list()
            for (const font of fonts) {
                if (servedHere(font.stylesheetLocation) && !fileThere(font.stylesheetLocation))
                    problems.push(`font ${font.fontOptionId}: no ${font.stylesheetLocation}`)
            }
            const fontIds = fonts.map(font => font.fontOptionId)
            for (const scheme of ec.entity.find("moqui.screen.ScreenColorScheme").list()) {
                for (const name of ["defaultFontBodyId", "defaultFontHeadingId", "defaultFontMonoId"]) {
                    if (scheme[name] && !fontIds.includes(scheme[name])) problems.push(`scheme ${scheme.colorSchemeId}: no font ${scheme[name]}`)
                }
            }
            return {themes, problems}
        })
    },
    then({themes, problems}) {
        for (const id of ["DEFAULT_QUASAR", "GREEN_SCREEN_QUASAR", "CORPORATE_QUASAR", "NEXT_STYLE_QUASAR", "WINDOWS_STYLE_QUASAR",
            "KDE_STYLE_QUASAR", "LAB_QUASAR", "PAPER_QUASAR", "KIOSK_QUASAR"]) assert(themes.includes(id), id)
        problems == []
    }
})

feature("the Kiosk theme keeps its sizes, density, fonts and motion, and leaves the scheme, mode and theme choice open", {
    when() {
        return asAdmin(() => ec.service.sync().name("org.moqui.ui.ShellServices.get#Appearance")
            .parameters({screenThemeId: "KIOSK_QUASAR"}).call().appearance.policy)
    },
    then(policy) {
        for (const key of ["SHELL_DENSITY", "THEME_SIZE_SMALL", "THEME_SIZE_LARGE", "THEME_FONT_BODY", "THEME_MOTION", "THEME_RADIUS"])
            assert(policy.lockedKeys.includes(key), key)
        !policy.lockedKeys.includes("THEME_COLOR_SCHEME")
        !policy.lockedKeys.includes("QUASAR_DARK")
        policy.theme === true
    }
})
