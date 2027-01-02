/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// Who else is here, over a page's dialog with a form that may be edited together (js/WebrootWatch.js, js/WebrootTogether.js): the chip,
// and the window or bar it opens, can be pressed there, cover no button of the dialog, and go back under when it closes.
spec({ server: false, timeout: 60 })
const PAGES = "/files/component/webroot/test/client/pages/"
// foot: the height of the player's bar
function over(width, foot = 0) {
    const page = browser.newPage({ viewport: { width, height: 800 }, settleAfterAction: false })
    page.setContent(`<!doctype html><html><head><meta name="viewport" content="width=device-width"><link rel="stylesheet" href="/libs/quasar/quasar.prod.css">
        <link rel="stylesheet" href="/css/WebrootVue.qvt.css"></head><body></body></html>`)
    for (const script of ["/libs/vue/vue.global.prod.js", "/libs/quasar/quasar.umd.prod.js", "/js/MoquiLib.js", "/js/MoquiL10n.js", "/js/WebrootFloats.js",
        "/js/WebrootWatch.js", "/js/WebrootTogether.js", "/js/WebrootVue.qvt.js", PAGES + "settled.js", PAGES + "WebrootTogether.room.js"]) page.addScript(script)
    const out = page.evaluate(async (foot) => {
        document.body.style.setProperty("--m-foot", foot + "px")
        const Dialog = Vue.createApp({
            template: `<m-container-dialog ref="dialog" title="Edit the order"><div style="height:1500px">A long form</div>
                <q-btn id="last" class="full-width">Update</q-btn></m-container-dialog>`
        })
        Dialog.use(Quasar, { plugins: moqui.qvt.quasarPlugins(Quasar) })
        Dialog.config.globalProperties.moqui = moqui;
        ["m-dialog", "m-container-dialog"].forEach((name) => Dialog.component(name, moqui.qvt.components[name]))
        const { dialog } = Dialog.mount(document.body.appendChild(document.createElement("div"))).$refs
        await until("the form", () => form() && together.shares.size)
        client.hear({ watch: "people", records: [["moqui.Order", "O1"]] })
        client.hear({ form: "open", peers: [] })
        await until("the chip", () => button("people"))
        const box = (el) => el.getBoundingClientRect()
        // whether a press in the middle of it is one on it
        const onTop = (el) => { const { left, top, width, height } = box(el); return el.contains(document.elementFromPoint(left + width / 2, top + height / 2)) }
        const apart = (a, b) => a.bottom <= b.top || b.bottom <= a.top || a.right <= b.left || b.right <= a.left
        dialog.show()
        await until("the dialog", () => $("#last"))
        await until("it has opened", () => !document.querySelector(".q-transition--scale-enter-active, .q-dialog__inner .q-transition--fade-enter-active"))
        $("#last").scrollIntoView({ block: "end" })
        await settle()
        const found = { chip: onTop(button("people")), last: onTop($("#last")), clear: apart(box($("#last")), box(button("people"))) }
        await press("people")
        const join = await until("Edit together", () => button("together"))
        await sleep(50)
        Object.assign(found, { floats: watch.floating(), window: onTop(join) })
        dialog.hide()
        await until("it has closed", () => !$("#last"))
        await settle()
        // the next dialog lies over the window, which the user opened over the one before
        dialog.show()
        await until("the next dialog", () => $("#last"))
        await sleep(300)
        found.next = onTop(button("together"))
        dialog.hide()
        await until("it has closed too", () => !$("#last"))
        watch.showPeople(false)
        await settle()
        found.under = !$(".m-watch-chips").classList.contains("m-watch-chips--over")
        return found
    }, foot)
    page.close()
    return out
}
feature("who else is here is reached over a dialog, and covers none of its buttons", {
    when() {
        return { wide: over(1080), phone: over(375), playing: over(375, 72) }
    },
    then({ wide, phone, playing }) {
        playing == phone
        wide.floats === true
        phone.floats === false
        wide.chip === true
        phone.chip === true
        wide.last === true
        phone.last === true
        wide.clear === true
        phone.clear === true
        wide.window === true
        phone.window === true
        wide.next === false
        phone.next === false
        wide.under === true
        phone.under === true
    }
})
