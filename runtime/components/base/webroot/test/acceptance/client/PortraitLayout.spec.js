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

function layouts(page) {
    page.locator("#m-float-arrange").click()
    page.locator("[data-layout-actions]").click()
    page.waitFor(() => !!document.querySelector("[data-layout-dialog] input"))
}

feature("a saved arrangement opens explicitly in another portrait window and each remains independent", {
    expect() {
        const first = portrait()
        first.goto("/qapps/BasicComms/Inbox/Mail").status == 200
        first.waitFor(() => !!document.querySelector(".m-inbox"), {timeout: 15})
        first.evaluate(() => {
            const handles = document.querySelectorAll("[data-layout-edge]")
            handles[0].dispatchEvent(new KeyboardEvent("keydown", {key:"Enter"}))
            handles[1].dispatchEvent(new MouseEvent("dblclick"))
            return true
        })
        first.waitFor(() => Math.abs(document.querySelector(".m-inbox").getBoundingClientRect().bottom - 1560) < 1)
        layouts(first)
        first.locator("[data-layout-dialog] input").fill("Portrait tools")
        first.getByRole("button", {name: "Save current layout"}).click()
        const saved = first.waitFor(() => document.querySelector("[data-layout-dialog] .q-item__label, [data-layout-dialog] [role=alert]")?.textContent)
        assert.equal(saved, "Portrait tools")
        const second = portrait()
        second.goto("/qapps/AppList").status == 200
        second.waitFor(() => !!document.querySelector("#m-float-arrange"))
        second.evaluate(() => moqui.floats.state.reserved.top === 0 && moqui.floats.state.reserved.bottom === 0)
        layouts(second)
        second.getByRole("button", {name: "Apply"}).click()
        second.waitFor(() => moqui.floats.state.reserved.top === 360 && moqui.floats.state.reserved.bottom === 360)
        second.evaluate(() => { moqui.floats.toggleEdge("top"); return moqui.floats.state.reserved.top === 0 })
        first.evaluate(() => moqui.floats.state.reserved.top === 360)
        second.close()
        first.close()
    }
})

feature("Terminal and Assist share the lower edge while the drawer moves between the page and a window", {
    expect() {
        const page = portrait()
        page.goto("/qapps/Terminal").status == 200
        page.waitFor(() => !!document.querySelector(".m-terminal-pane"), {timeout: 15})
        page.waitFor(() => !!moqui.assist?.state.available && !!document.querySelector("#m-counter-chat"))
        page.locator("#TerminalNew").click()
        page.locator("#TerminalNew-host-shell").click()
        page.waitFor(() => !!document.querySelector(".m-terminal-pane-focused .xterm-rows")?.textContent.trim())
        page.getByRole("button", {name: "Float"}).click()
        page.waitFor(() => !!document.querySelector("[data-float-kind=terminal] .xterm-rows"))
        page.evaluate(() => {
            moqui.floats.setEdge("bottom", 420)
            moqui.assist.undock(false)
            // in the open strip each half has its landing zone around its middle
            for (const [kind, x] of [["terminal", innerWidth / 4], ["assist", innerWidth * 3 / 4]]) {
                const tool = moqui.floats.state.floats.find(f => f.kind === kind)
                const move = moqui.floats.beginMove(tool.id, tool.x + 100, tool.y + 15)
                move.end(x, innerHeight - 200)
            }
            return true
        })
        page.waitFor(() => ["terminal", "assist"].every((kind, i) => {
            const rect = document.querySelector("[data-float-kind=" + kind + "]")?.getBoundingClientRect()
            return rect?.left === i * 540 && rect.width === 540 && rect.top === 1500 && rect.bottom === 1920
        }))
        page.evaluate(() => { moqui.floats.toggleEdge("bottom"); return true })
        page.waitFor(() => document.querySelectorAll("[data-float-chip]").length === 2)
        page.evaluate(() => { moqui.floats.toggleEdge("bottom"); return true })
        page.waitFor(() => !document.querySelector("[data-float-chip]"))
        page.locator("[data-float-kind=terminal] [data-float-action=end]").click()
        page.waitFor(() => !document.querySelector("[data-float-kind=terminal]"))
        page.locator("#m-counter-chat").click()
        page.waitFor(() => !!document.querySelector("#m-tray .m-chat-panel"))
        page.evaluate(() => { window.firstChatPanel = document.querySelector(".m-chat-panel"); return true })
        page.locator("#m-tray-undock-group").click()
        page.waitFor(() => !!document.querySelector("[data-float-kind=trayGroup] .m-chat-panel"))
        page.locator("#m-tray-undock").click()
        page.waitFor(() => !!document.querySelector("[data-float-kind=tray] .m-chat-panel"))
        page.locator("[data-float-kind=tray] [data-float-action=dock]").click()
        page.waitFor(() => !!document.querySelector("[data-float-kind=trayGroup] .m-chat-panel"))
        page.evaluate(() => document.querySelector(".m-chat-panel") === window.firstChatPanel)
        page.close()
    }
})
