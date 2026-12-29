// The page before another site, for a guarded account such as a child's (docs/ai/Guarded-Accounts.md, "What it is allowed"): every way a link
// is followed shows all of its address first, or the address alone where the account may open no other site. Any other account is asked nothing.
// The notice of webapp@leave-notice, on the same listener, is in WebrootVue.qvt.shell.page.js.
// Run: ./moq test-client webroot --offline --spec OutsideSites
let page
const OUT = "https://school.example/lessons/7?from=home#part-2"
spec({
    server: false,
    timeout: 15,
    setupSpec() {
        page = browser.newPage({viewport: {width: 390, height: 700}, settleAfterAction: false})
        page.allowProblems(/Blocked script execution in 'about:srcdoc'.*sandboxed/)
        page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css">
            <link rel="stylesheet" href="/css/WebrootVue.qvt.css"></head><body><div id="app">
            <m-link id="link" href="${OUT}">Lessons</m-link> <m-link id="own" href="/qapps/Hub">Hub</m-link>
            <m-markdown id="text" text="[Lessons](${OUT})"></m-markdown><m-html-view id="mail" text="Look at ${OUT}"></m-html-view>
            <a id="write" href="mailto:carol@example.com">Write</a></div>
            <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
            <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script></body></html>`)
        page.evaluate(() => {
            window.opened = []
            window.gone = []
            window.open = (...args) => {
                opened.push(args)
            }
            // what the browser itself would follow, or open its menu for
            const last = event => {
                const link = event.target.closest && event.target.closest("a")
                if (link && !event.defaultPrevented) gone.push(event.type + " " + (link.id || "text"))
                event.preventDefault()
            }
            ;["click", "auxclick", "contextmenu"].forEach(type => window.addEventListener(type, last))
            Quasar.QDialog.props.transitionDuration.default = 0
            moqui.config = {guardedAccount: {allowOutsideSites: true}}
            moqui.qvt.watchOutside(document)
            const app = Vue.createApp({
                data: () => ({basePath: "/apps", linkBasePath: "/qapps", currentPathList: [], currentParameters: {}}),
                methods: {
                    getLinkPath: href => href,
                    setUrl(href) {
                        gone.push("shell " + href)
                    }
                }
            })
            app.use(Quasar, {plugins: moqui.qvt.quasarPlugins(Quasar)})
            app.config.globalProperties.moqui = moqui
            Object.entries(moqui.qvt.components).forEach(([name, component]) => app.component(name, component))
            moqui.webrootVue = app.mount("#app")
            // the link of a place on the page, and in it one press of a kind
            window.linkIn = id => {
                const at = document.getElementById(id)
                const frame = at.querySelector("iframe")
                return frame ? frame.contentDocument.querySelector("a[href]") : at.matches("a") ? at : at.querySelector("a[href]")
            }
            window.press = (id, type, button) => {
                const link = linkIn(id)
                link.dispatchEvent(
                    new link.ownerDocument.defaultView.MouseEvent(type || "click", {
                        bubbles: true,
                        cancelable: true,
                        button: button || 0
                    })
                )
            }
            window.said = () => {
                const dialog = document.querySelector(".q-dialog .m-leave-notice")
                return (
                    dialog && {
                        address: dialog.querySelector(".m-leave-address").textContent,
                        note: dialog.textContent,
                        buttons: Array.from(dialog.querySelectorAll("button"), one => one.textContent).join()
                    }
                )
            }
            return true
        })
        page.waitFor(() => linkIn("text") && linkIn("mail"))
    }
})
const answer = name => {
    page.waitFor(() => document.querySelector(".q-dialog .m-leave-notice"))
    const said = page.evaluate(() => said())
    page.getByText(name, {exact: true}).click()
    page.waitFor(() => !document.querySelector(".q-dialog"))
    return Object.assign(
        said,
        page.evaluate(() => ({opened: opened.splice(0), gone: gone.splice(0)}))
    )
}
const press = (id, type, button) => page.evaluate(([id, type, button]) => press(id, type, button), [id, type, button])

feature("a guarded account that may open other sites is shown the whole address, and opens it with its own press", {
    when() {
        const answers = [["link"], ["text"], ["mail"], ["link", "auxclick", 1], ["text", "contextmenu", 2]].map(one => {
            press(...one)
            return answer("Leave")
        })
        press("link")
        const stayed = answer("Stay")
        // a script's own
        page.evaluate(address => moqui.openLink(address), OUT)
        answers.push(answer("Leave"))
        press("own")
        press("write")
        const followed = page.evaluate(() => ({
            gone: gone.splice(0),
            asked: !!said(),
            sandbox: document.querySelector("iframe").getAttribute("sandbox")
        }))
        return {answers, stayed, followed}
    },
    then({answers, stayed, followed}) {
        answers.every(one => one.address === OUT && one.note.includes("This link goes to school.example"))
        answers.every(
            one =>
                one.gone.length === 0 &&
                one.opened.length === 1 &&
                one.opened[0][0] === OUT &&
                one.opened[0][2].includes("noopener")
        )
        answers.length == 6
        stayed.address == OUT && stayed.opened.length == 0 && stayed.gone.length == 0
        // a link of this site and one to write a mail are as anybody's
        followed.gone == ["shell /qapps/Hub", "click write"]
        followed.asked == false
        // no link of a mail opens by itself
        followed.sandbox == "allow-same-origin"
    }
})

feature("one that may not gets the address as text, and who can allow it", {
    when() {
        page.evaluate(() => {
            moqui.config.guardedAccount = {allowOutsideSites: false}
        })
        const answers = [["link"], ["text"], ["mail"], ["link", "auxclick", 1], ["mail", "contextmenu", 2]].map(one => {
            press(...one)
            return answer("Close")
        })
        page.evaluate(address => moqui.openLink(address), OUT)
        answers.push(answer("Close"))
        return {answers}
    },
    then({answers}) {
        answers.length == 6
        answers.every(one => one.address === OUT && one.opened.length === 0 && one.gone.length === 0)
        answers.every(one => one.note.includes("Whoever looks after it can allow that") && !one.buttons.includes("Leave"))
    }
})

feature("any other account is asked nothing", {
    when() {
        const seen = page.evaluate(address => {
            moqui.config.guardedAccount = null
            press("link")
            press("text", "auxclick", 1)
            press("link", "contextmenu", 2)
            moqui.openLink(address)
            return {opened: opened.splice(0), gone: gone.splice(0), asked: !!said()}
        }, OUT)
        return {seen}
    },
    then({seen}) {
        seen.opened == [[OUT, "_blank", "noopener"]]
        seen.gone == ["click link", "auxclick text", "contextmenu link"]
        seen.asked == false
    }
})

feature("a page of the html render mode asks the same, by what its head says of the account", {
    when() {
        const html = browser.newPage({settleAfterAction: false})
        const tried = meta => {
            html.setContent(`<!doctype html><html><head>${meta}<script>
                window.told = []; window.open = (...args) => { told.push("open " + args[0] + " " + args[2]); };
                window.confirm = (note) => { told.push("ask " + note); return true; }; window.prompt = (note, address) => { told.push("tell " + note + " " + address); };
                window.addEventListener("click", (event) => { if (!event.defaultPrevented) told.push("followed"); event.preventDefault(); });
                </script><script src="/js/moqui-html.js"></script></head><body><a href="${OUT}">Lessons</a></body></html>`)
            html.locator("a").click()
            return html.evaluate(() => told)
        }
        const seen = [
            tried('<meta name="moqui-outside" data-host="home.example" data-opens="true" content="To {host}.">'),
            tried('<meta name="moqui-outside" data-host="home.example" data-opens="false" content="Ask.">'),
            tried("")
        ]
        html.close()
        return {seen}
    },
    then({seen}) {
        seen == [["ask To school.example.\n\n" + OUT, "open " + OUT + " noopener,noreferrer"], ["tell Ask. " + OUT], ["followed"]]
    }
})
