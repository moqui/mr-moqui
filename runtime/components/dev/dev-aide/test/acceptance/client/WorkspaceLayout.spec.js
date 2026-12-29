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

spec({ setupSpec() { login("john.doe") }, timeout: 60 })

feature("the editor stays mounted when the file tree is adjusted, the panes stack, or space is reserved", {
    expect() {
        const page = browser.newPage({ user: "john.doe", viewport: { width: 1080, height: 1920 } })
        page.allowProblems(/userPhoto\?userId=/)
        const location = "component://dev-aide/screen/devstatic/DevAide.js"
        page.goto("/qapps/dev/Workspace?location=" + encodeURIComponent(location)).status == 200
        page.waitFor(() => !!document.querySelector("#DevFileStatus") && !!document.querySelector("#DevRail"), { timeout: 15 })
        page.waitFor(() => Math.abs(document.querySelector("#DevWorkspace").getBoundingClientRect().bottom - innerHeight) < 1)
        page.waitFor(() => !!document.querySelector("#DevWorkspace .cm-editor"))
        const original = page.evaluate(() => {
            window.originalEditor = document.querySelector("#DevWorkspace .cm-editor")
            return document.querySelector(".m-dev-side").offsetWidth
        })
        page.locator("#DevWorkspace .m-drawer-resize").press("ArrowRight")
        assert.equal(page.evaluate(() => document.querySelector(".m-dev-side").offsetWidth), original + 16)
        page.evaluate(() => {
            const divider = document.querySelector("#DevWorkspace .m-drawer-resize")
            for (const [type, clientX] of [["pointerdown", 300], ["pointermove", 360], ["pointerup", 360]]) {
                divider.dispatchEvent(new PointerEvent(type, {pointerId: 7, pointerType: "mouse", clientX}))
            }
            return true
        })
        assert.equal(page.evaluate(() => document.querySelector(".m-dev-side").offsetWidth), original + 76)
        // Larger type or a longer translated label changes the natural minimum. Keep all four
        // controls on one line and let the file actions use their own row.
        page.evaluate(() => {
            const tabs = document.querySelectorAll("#DevRail .q-btn")
            for (const tab of tabs) tab.style.fontSize = "24px"
            return true
        })
        page.waitFor(() => {
            const rail = document.getElementById("DevRail")
            const divider = document.querySelector("#DevWorkspace .m-drawer-resize")
            return Number(divider.getAttribute("aria-valuemin")) > rail.getBoundingClientRect().width &&
                Number(divider.getAttribute("aria-valuenow")) === Number(divider.getAttribute("aria-valuemin")) &&
                rail.closest(".m-dev-side").scrollWidth <= rail.closest(".m-dev-side").clientWidth
        })
        page.evaluate(() => {
            for (const tab of document.querySelectorAll("#DevRail .q-btn")) tab.style.fontSize = ""
            return true
        })
        page.setViewport(990, 1920)
        page.waitFor(() => !document.querySelector("#DevWorkspace .m-drawer-resize"))
        page.setViewport(1080, 1920)
        page.waitFor(() => !!document.querySelector("#DevWorkspace .m-drawer-resize"))
        assert.equal(page.evaluate(() => document.querySelector(".m-dev-side").offsetWidth), original + 76)
        page.evaluate(() => {
            moqui.floats.setEdge("bottom", 420)
            moqui.floats.setEdge("top", 200)
            return true
        })
        page.waitFor(() => Math.abs(document.querySelector("#DevWorkspace").getBoundingClientRect().bottom - 1500) < 1)
        page.evaluate(() => !!window.originalEditor && window.originalEditor === document.querySelector("#DevWorkspace .cm-editor"))
        page.close()
    }
})
