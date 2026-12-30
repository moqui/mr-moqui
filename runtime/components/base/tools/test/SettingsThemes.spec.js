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

// System › Settings › Themes (tools/screen/System/Settings/Themes.xml): a theme's own resources, what it takes from its parent,
// its schemes and the contrast of one; Override copies a parent's rows of a type into the theme, which then has its own.
// Run: ./moq test tools --spec SettingsThemes
const THEME = "KDE_STYLE_QUASAR"
const systemRoot = "component://tools/screen/System.xml"

// the page as the qvt client gets it, with its static data (the form-lists' rows)
function render(parameters) {
    const out = ec.screen.makeTest().rootScreen(systemRoot).renderMode("qvt").withStaticData().render("Settings/Themes", Object.assign({lastStandalone: "true"}, parameters), null)
    return {errors: out.errorMessages.join(" | "), page: String(out.output || "")}
}
function sys(run) {
    ec.artifactExecution.disableAuthz()
    try { return run() } finally { ec.artifactExecution.enableAuthz() }
}
// a row of the inherited list by its Override link: the Default's logo, taken from the parent
const INHERITED_LOGO = /name="fromThemeId" value="DEFAULT_QUASAR"><input type="hidden" name="resourceTypeEnumId" value="STRT_HEADER_LOGO"/
const logoRows = () => sys(() => ec.entity.find("moqui.screen.ScreenThemeResource")
    .condition({screenThemeId: THEME, resourceTypeEnumId: "STRT_HEADER_LOGO"}).useCache(false).list())

spec({
    setupSpec() { login("john.doe") },
    cleanupSpec() {
        sys(() => ec.entity.find("moqui.screen.ScreenThemeResource").condition({screenThemeId: THEME, resourceTypeEnumId: "STRT_HEADER_LOGO"}).deleteAll())
    }
})

feature("a theme's page shows its own resources, the parent's it takes, its schemes and the contrast of its first scheme", {
    when() { return render({screenThemeId: THEME}) },
    then({errors, page}) {
        errors == ""
        // its own style sheet, the Default's logo it takes, its Breeze scheme and Breeze's contrast check
        page.includes("/css/WebrootVue.qvt.kde-style.css")
        INHERITED_LOGO.test(page)
        page.includes("/images/MoquiLogoSmall.png")
        page.includes("BREEZE")
        page.includes("Every pair reads (WCAG AA).")
        // a list whose rows are saved names their key, by which what is typed in a row stays with its record; one that only shows does not
        /id="SchemeList_table"[^>]* data-key-fields="colorSchemeId"/.test(page)
        !/id="ContrastList_table"[^>]* data-key-fields=/.test(page)
    }
})

feature("Override copies the parent's rows of a type into the theme, which then takes them from no parent", {
    when() {
        const before = logoRows().length
        ec.screen.makeTest().rootScreen(systemRoot).render("Settings/Themes/overrideResource",
            {screenThemeId: THEME, fromThemeId: "DEFAULT_QUASAR", resourceTypeEnumId: "STRT_HEADER_LOGO"}, "post")
        const rows = logoRows()
        return {before, rows, page: render({screenThemeId: THEME}).page}
    },
    then({before, rows, page}) {
        before == 0
        rows.length == 1
        rows[0].resourceValue == "/images/MoquiLogoSmall.png"
        // the logo is the theme's own now: no longer in the list of what it takes from its parent
        !INHERITED_LOGO.test(page)
        page.includes("/images/MoquiLogoSmall.png")
    }
})
