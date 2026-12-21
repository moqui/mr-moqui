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

// The live shells use the development server. ThemeLayout covers the offline components.
spec({ setupSpec() { login("john.doe") }, timeout: 60 })

function portrait() {
    const page = browser.newPage({user: "john.doe", viewport: {width: 1080, height: 1920}})
    page.allowProblems(/userPhoto\?userId=/)
    return page
}

feature("the account links end both menus and full-height pages reach the bottom", {
    expect() {
        const page = portrait()
        page.goto("/apps/AppList").status == 200
        page.locator("#account-menu summary").click()
        page.waitFor(() => /^Built on MR Moqui \d/.test(document.querySelector("#account-menu li:last-child.built-on a")?.textContent))
        page.evaluate(() => !document.querySelector("#footer, a[href*=ScreenTree]"))
        page.goto("/qapps/AppList").status == 200
        page.waitFor(() => document.querySelector(".m-layout-page") && !!document.querySelector("#m-account"))
        page.evaluate(() => parseFloat(getComputedStyle(document.querySelector(".m-layout-page")).paddingBottom) > 0)
        page.locator("#m-account").click()
        page.waitFor(() => /^Built on MR Moqui \d/.test(document.querySelector(".q-menu #m-built-on:last-child")?.textContent))
        page.evaluate(() => !document.querySelector(".q-footer, a[href*=ScreenTree]"))
        page.goto("/qapps/BasicComms/Inbox/Mail").status == 200
        page.waitFor(() => Math.abs(document.querySelector(".m-inbox")?.getBoundingClientRect().bottom - innerHeight) < 1, {timeout: 15})
        page.evaluate(() => document.documentElement.scrollHeight === innerHeight)
        page.close()
    }
})
