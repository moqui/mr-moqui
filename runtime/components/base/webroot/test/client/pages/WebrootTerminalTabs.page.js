/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The Terminal screen (apps/Terminal.qvue) with two tabs, its keys from xterm.js to the shell's keymap. Sessions have no
// socket: what they send is kept.
"use strict"
const store = moqui.terminal
const sent = {}
const kept = {desktop: window.moquiDesktop, refresh: store.refresh, overrides: moqui.keymap.overrides}
const layoutKey = moqui.scopedKey ? moqui.scopedKey("moqui.terminal.layout") : "moqui.terminal.layout"
const onKey = event => moqui.keymap.handle(event)

// The screen over tabs of the sessions `ids`, in the desktop app or a browser.
const open = async (desktop, ids) => {
    window.moquiDesktop = desktop ? {} : undefined
    const sessions = {}
    for (const id of ids) {
        sessions[id] = {id, kind: "host", state: "running", title: id}
        sent[id] = ""
        store.create(id, {kind: "host", connect: false, send: bytes => (sent[id] += new TextDecoder().decode(bytes))})
    }
    store.refresh = async () => Object.assign(store.state, {sessions, order: ids.slice(), loaded: true})
    const tabs = ids.map(id => {
        const pane = store.tree.pane(id)
        return {id: "t-" + id, root: pane, focus: pane.id, zoom: ""}
    })
    localStorage.setItem(layoutKey, JSON.stringify({tabs, active: tabs[0].id}))
    const source = await fetch("/files/component/webroot/screen/webroot/apps/Terminal.qvue").then(response => response.text())
    const host = document.body.appendChild(document.createElement("div"))
    const app = Vue.createApp(moqui.parseVue(source))
    app.config.globalProperties.moqui = moqui
    app.use(Quasar)
    for (const [name, component] of Object.entries(moqui.qvtComponents)) app.component(name, component)
    const vm = app.mount(host)
    await settled()
    return {vm, close() {
        app.unmount()
        host.remove()
        ids.forEach(id => store.end(id))
    }}
}
// a key pressed in the terminal of `id`; true when the page took it, so the desktop app's own tabs do not get it
const press = async (id, key, keyCode, extra) => {
    const event = new KeyboardEvent("keydown", Object.assign({key, code: key, keyCode, ctrlKey: true, bubbles: true, cancelable: true}, extra))
    store.session(id).term.textarea.dispatchEvent(event)
    await settled()
    return event.defaultPrevented
}
window.addEventListener("keydown", onKey)

test("in the desktop app Ctrl+PgDn and PgUp change the screen's tabs, and Ctrl+Shift+Tab and Ctrl+Shift+2 are left to the app", async () => {
    const screen = await open(true, ["one", "two", "three"])
    try {
        assert.equal(screen.vm.active, "t-one")
        assert.ok(await press("one", "PageDown", 34), "taken from the app")
        assert.equal(screen.vm.active, "t-two")
        assert.equal(document.activeElement, store.session("two").term.textarea, "the tab's terminal has the keys")
        assert.ok(await press("two", "PageUp", 33))
        assert.ok(await press("one", "PageUp", 33), "around the end")
        assert.equal(screen.vm.active, "t-three")
        assert.ok(!(await press("three", "Tab", 9, {shiftKey: true})), "the app's own tabs'")
        assert.ok(!(await press("three", "@", 50, {shiftKey: true})), "Ctrl+Shift+2 too")
        assert.equal(screen.vm.active, "t-three")
        assert.deepEqual(sent, {one: "", two: "", three: ""}, "the programs get none of them")
        // the user's own key for it passes the terminal too, and the one it had is the program's again
        moqui.keymap.setOverrides({terminal: {terminalNextTab: "Alt+PageDown"}})
        await press("three", "PageDown", 34, {ctrlKey: false, altKey: true})
        assert.equal(screen.vm.active, "t-one")
        await press("one", "PageDown", 34)
        assert.equal(screen.vm.active, "t-one")
        assert.equal(sent.one, "\u001b[6;5~")
    } finally {
        moqui.keymap.overrides = kept.overrides
        screen.close()
    }
    assert.ok(!store.isOwnKey({key: "PageDown", ctrlKey: true}), "on another screen they are not the terminal's")
})

test("in the desktop app Ctrl+Shift+PgDn and PgUp move the tab shown one place, and it stays at an end", async () => {
    const screen = await open(true, ["one", "two", "three"])
    const order = () => screen.vm.tabs.map(tab => tab.id.slice(2)).join(" ")
    try {
        assert.ok(await press("one", "PageDown", 34, {shiftKey: true}))
        assert.equal(order(), "two one three")
        assert.equal(screen.vm.active, "t-one")
        assert.equal(document.activeElement, store.session("one").term.textarea, "the terminal keeps the keys")
        await press("one", "PageDown", 34, {shiftKey: true})
        await press("one", "PageDown", 34, {shiftKey: true})
        assert.equal(order(), "two three one", "not around the end")
        await press("one", "PageUp", 33, {shiftKey: true})
        assert.equal(order(), "two one three")
        assert.deepEqual(JSON.parse(localStorage.getItem(layoutKey)).tabs.map(tab => tab.id), ["t-two", "t-one", "t-three"], "the order is kept")
        assert.equal(sent.one, "")
    } finally {
        screen.close()
    }
})

test("in the desktop app Ctrl+Shift+T opens a terminal tab, and in a browser it is the browser's", async () => {
    const opened = store.open
    store.open = async () => {
        store.state.sessions.two = {id: "two", kind: "host", state: "running", title: "two"}
        store.create("two", {kind: "host", connect: false, send: () => {}})
        return "two"
    }
    try {
        for (const desktop of [true, false]) {
            const screen = await open(desktop, ["one"])
            try {
                assert.equal(await press("one", "T", 84, {shiftKey: true}), desktop)
                assert.equal(screen.vm.tabs.length, desktop ? 2 : 1)
                if (desktop) assert.equal(document.activeElement, store.session("two").term.textarea, "the new tab has the keys")
                assert.equal(sent.one, "")
            } finally {
                screen.close()
                store.end("two")
            }
        }
    } finally {
        store.open = opened
    }
})

test("a tab dragged along the strip lands at the line; Escape and a drop off the strip leave it", async () => {
    const screen = await open(false, ["one", "two", "three"])
    const order = () => screen.vm.tabs.map(tab => tab.id.slice(2)).join(" ")
    const tab = at => document.getElementById("m-terminal-tab-" + at)
    const line = () => document.querySelector(".m-terminal-drop")
    const pointer = async (el, type, x, y) => {
        el.dispatchEvent(new PointerEvent(type, {clientX: x, clientY: y, button: 0, pointerType: "mouse", bubbles: true, cancelable: true}))
        await settled()
    }
    try {
        const box = tab(0).getBoundingClientRect(), last = tab(2).getBoundingClientRect()
        const x = box.left + 20, y = box.top + 10
        // a press that hardly moves is a click
        await pointer(tab(0), "pointerdown", x, y)
        await pointer(tab(0), "pointermove", x + 2, y)
        assert.ok(!line())
        await pointer(tab(0), "pointermove", last.right - 4, y)
        assert.ok(Math.abs(line().getBoundingClientRect().left - last.right) <= 2, "the line is after the last tab")
        await pointer(tab(2), "pointermove", last.left + 4, y)
        assert.ok(Math.abs(line().getBoundingClientRect().left - last.left) <= 2, "the line is before the last tab")
        await pointer(tab(2), "pointerup", last.left + 4, y)
        assert.equal(order(), "two one three")
        assert.ok(!line())
        assert.equal(screen.vm.active, "t-one")
        // to the first place, a tab that was not shown: it is shown
        await pointer(tab(2), "pointerdown", last.left + 20, y)
        await pointer(tab(0), "pointermove", box.left + 2, y)
        await pointer(tab(0), "pointerup", box.left + 2, y)
        assert.equal(order(), "three two one")
        assert.equal(screen.vm.active, "t-three")
        await pointer(tab(0), "pointerdown", x, y)
        await pointer(tab(2), "pointermove", last.right - 4, y)
        document.body.dispatchEvent(new KeyboardEvent("keydown", {key: "Escape", bubbles: true, cancelable: true}))
        await pointer(tab(2), "pointerup", last.right - 4, y)
        assert.equal(order(), "three two one", "Escape")
        await pointer(tab(0), "pointerdown", x, y)
        await pointer(document.body, "pointermove", last.right - 4, y + 200)
        assert.ok(!line(), "no line away from the strip")
        await pointer(document.body, "pointerup", last.right - 4, y + 200)
        assert.equal(order(), "three two one", "off the strip")
    } finally {
        screen.close()
    }
})

test("a session's buttons in the list are under its two lines, within the drawer", async () => {
    const screen = await open(false, ["one", "two"])
    try {
        store.state.sessions.one.title = "a title of a session that is a good deal longer than the drawer is wide"
        store.state.options = Object.assign({}, store.state.options, {recording: "on"})
        screen.vm.listOpen = true
        await settled()
        const drawer = document.getElementById("TerminalSessions").getBoundingClientRect()
        const item = document.getElementById("TerminalSession-one")
        const buttons = [...item.querySelectorAll(".q-btn")].map(el => el.getBoundingClientRect())
        assert.equal(buttons.length, 6)
        assert.ok(buttons.every(box => box.right <= drawer.right && box.top === buttons[0].top), "one row, in the drawer")
        assert.ok(buttons[0].top >= item.querySelector(".q-item__label--caption").getBoundingClientRect().bottom, "below the text")
        assert.ok(item.getBoundingClientRect().right <= drawer.right)
    } finally {
        screen.close()
    }
})

test("in a browser Ctrl+PgDn is not the screen's", async () => {
    const screen = await open(false, ["one", "two"])
    try {
        await press("one", "PageDown", 34)
        assert.equal(screen.vm.active, "t-one")
        assert.equal(sent.one, "\u001b[6;5~", "a browser that gives the page the key gives it to the program")
    } finally {
        screen.close()
        window.removeEventListener("keydown", onKey)
        store.refresh = kept.refresh
        window.moquiDesktop = kept.desktop
    }
})
