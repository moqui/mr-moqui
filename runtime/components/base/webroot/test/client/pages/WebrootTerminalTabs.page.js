/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The Terminal screen (apps/Terminal.qvue) with two tabs, its keys from xterm.js to the shell's keymap. Sessions have no
// socket: what they send is kept.
"use strict"
const store = moqui.terminal
const sent = {}
const kept = {desktop: window.moquiDesktop, refresh: store.refresh, overrides: moqui.keymap.overrides}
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
    localStorage.setItem(moqui.scopedKey ? moqui.scopedKey("moqui.terminal.layout") : "moqui.terminal.layout",
        JSON.stringify({tabs, active: tabs[0].id}))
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
