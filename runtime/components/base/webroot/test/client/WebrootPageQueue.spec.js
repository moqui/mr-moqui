/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// Changes that wait in a page for a network (moqui.pageQueue, js/WebrootPageQueue.js): in the page file the queue alone, against a server made
// in the page that does what comes twice once; here the component m-queued around the buttons of a screen, in a page that is drawn again in place.
spec({ server: false, timeout: 60 })

browser.runInPage({
    scripts: ["/libs/vue/vue.global.prod.js", "/js/MoquiLib.js", "/js/WebrootPageQueue.js"],
    test: "/files/component/webroot/test/client/pages/WebrootPageQueue.page.js",
})

// two chores, each a row with its buttons as an xml screen writes them; the server takes the first off the list when it is done
const PAGE = `<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app"><m-subscreens-active></m-subscreens-active></div>
    <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
    <script src="/js/MoquiLib.js"></script><script src="/js/WebrootWatch.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
    Quasar.QDialog.props.transitionDuration.default = 0;
    moqui.claimUnsent('BOB');
    window.asked = []; window.next = []; window.drawn = 0; window.isOnline = true;
    Object.defineProperty(navigator, 'onLine', { get: () => window.isOnline, configurable: true });
    window.chores = [{ id: 'C1', name: 'Bathroom', state: 'open' }, { id: 'C2', name: 'Kitchen', state: 'open' }];
    const act = (chore, name, path, more) => '<m-form action="/apps/Chores/' + path + '" class="m-link-form"><input type="hidden" name="choreId" value="' + chore.id + '"><input type="hidden" name="operationKey" value="k' + drawn + '">' + (more || '') + '<q-btn type="submit"><q-icon left name="check"></q-icon>' + name + '</q-btn></m-form>';
    const page = () => { drawn++; return '<h1 id="Drawn">' + drawn + '</h1><m-form id="Note" action="/apps/Chores/note" :fields-initial="{note:\\'\\'}" v-slot="f"><m-text-line name="note" label="Note" v-model="f.fields.note"></m-text-line></m-form>' +
        chores.filter((chore) => chore.state !== 'done').map((chore) => '<div class="tr" data-row="' + chore.id + '"><b>' + chore.name + ' ' + chore.state + '</b><m-queued record="Chore:' + chore.id + '" label="' + chore.name + '">' + act(chore, 'Done', 'done') +
            act(chore, 'Start', 'start') + '<m-container-dialog id="Skip_' + chore.id + '" button-text="Skip">' + act(chore, 'Skip it', 'skip', '<input name="why" value="Rain">') + '</m-container-dialog></m-queued></div>').join(''); };
    window.fetch = async (url, init) => {
        const at = new URL(url, location.href);
        if (at.pathname === '/apps/Chores.qvt') return new Response(page(), { headers: { 'Content-Type': 'text/html', 'X-Moqui-Qvt': 'merged-fragment', 'X-Moqui-In-Place': 'true' } });
        const body = new URLSearchParams(init.body), act = at.pathname.split('/').pop(), way = next.shift();
        asked.push(act + ' ' + body.get('choreId') + ' ' + (body.get('why') || ''));
        if (way === 'offline') throw new TypeError('no network');
        if (way) return new Response(JSON.stringify({ errors: way }), { status: 400, headers: { 'Content-Type': 'application/json' } });
        chores.find((chore) => chore.id === body.get('choreId')).state = { done: 'done', start: 'started', skip: 'done' }[act];
        return new Response('{"screenUrl":"/apps/Chores"}', { headers: { 'Content-Type': 'application/json' } });
    };
    const app = Vue.createApp({ data() { return { appRootPath: '', basePath: '/apps', linkBasePath: '/apps', moquiSessionToken: 't', loading: 0, currentPathList: ['Chores'], extraPathList: [], currentParameters: {},
            bodyParameters: null, navMenuList: [], basePathSize: 0, activeSubscreens: [], activeContainers: {}, screenContexts: [], navLoad: null, currentLoadRequest: null }; },
        computed: { currentSearch() { return ''; }, currentPath() { return '/apps/Chores'; }, currentLinkUrl() { return '/apps/Chores'; } },
        methods: { getCsrfToken() {}, addNotify() {}, addContainer(id, vm) { this.activeContainers[id] = Vue.markRaw(vm); }, removeContainer(id) { delete this.activeContainers[id]; }, hideContainer() {}, reloadContainer() {},
            getLinkPath: (path) => path, addSubscreen(level) { level.pathIndex = this.activeSubscreens.length; level.loadActive(); this.activeSubscreens.push(Vue.markRaw(level)); }, reloadSubscreens() { asked.push('page'); }, setUrl(url) { asked.push('to ' + url); } } });
    app.use(Quasar, { plugins: moqui.qvt.quasarPlugins(Quasar) }); app.config.globalProperties.moqui = moqui;
    ['m-form', 'm-text-line', 'm-dialog', 'm-container-dialog', 'm-queued', 'm-queued-rest', 'm-subscreens-active'].forEach((name) => app.component(name, moqui.qvt.components[name]));
    window.vm = moqui.webrootVue = app.mount('#app');
    window.row = (id) => document.querySelector('[data-row="' + id + '"]');
    window.button = (within, text) => Array.from((within || document).querySelectorAll('button')).find((el) => (el.querySelector('.block') || el).textContent.trim().replace(/^check(?=.)/, '') === text);
    window.said = (id) => { const at = row(id); return at ? Array.from(at.querySelectorAll('[data-queued]')).map((el) => el.dataset.queued + ': ' + Array.from(el.children).find((one) => one.tagName === 'SPAN' && !one.className).textContent).join() : 'gone'; };
    window.online = (is) => { isOnline = is; dispatchEvent(new Event(is ? 'online' : 'offline')); };
    window.shows = () => Number(document.getElementById('Drawn').textContent);
    </script></body></html>`

const open = () => {
    const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
    page.setContent(PAGE)
    page.waitFor(() => !!row("C2") && !!moqui.pageQueue.start)
    return page
}
const press = (page, id, text) => page.evaluate(([id, text]) => { button(id ? row(id) : null, text).click(); return true }, [id, text])

feature("a press that waits while its page is drawn again in place stays with its record, goes once, and draws the page once", {
    when() {
        const page = open()
        page.evaluate(() => { online(false); const el = document.querySelector("#Note input"); el.focus(); el.value = "half a note"; el.dispatchEvent(new Event("input", { bubbles: true })); return true })
        press(page, "C2", "Done")
        page.waitFor(() => !!said("C2"))
        // the same again is no second one
        press(page, "C2", "Done")
        const waits = page.evaluate(() => ({ first: said("C1"), second: said("C2"), asked: asked.length, kept: moqui.unsentCount() }))
        // somebody else did the first chore, so that the second is in the place of its row
        page.evaluate(() => { chores[0].state = "done"; moqui.inPlace.reload(vm.activeSubscreens[0]); return true })
        page.waitFor(() => shows() === 2 && vm.loading === 0)
        const moved = page.evaluate(() => ({ first: said("C1"), second: said("C2"), rows: document.querySelectorAll(".tr").length }))
        page.evaluate(() => { online(true); return true })
        page.waitFor(() => said("C2") === "gone")
        return { waits, moved, end: page.evaluate(() => ({ asked: asked.join(), drawn, kept: moqui.unsentCount(), note: document.querySelector("#Note input").value })) }
    },
    then({ waits, moved, end }) {
        waits == { first: "", second: "waiting: Done · Waiting for a network", asked: 0, kept: 1 }
        moved == { first: "gone", second: "waiting: Done · Waiting for a network", rows: 1 }
        end == { asked: "done C2 ", drawn: 3, kept: 0, note: "half a note" }
    }
})

feature("a refusal is at its row with Retry and Discard, a form in a dialog closes it as it is pressed, and with a network nothing is said", {
    when() {
        const page = open()
        page.evaluate(() => { next.push("Ann does this one"); return true })
        press(page, "C1", "Start")
        page.waitFor(() => said("C1").startsWith("refused"))
        const refused = page.evaluate(() => ({ said: said("C1"), drawn }))
        press(page, "C1", "Retry")
        page.waitFor(() => row("C1").textContent.includes("started") && !said("C1"))
        press(page, "C2", "Skip")
        page.waitFor(() => !!button(null, "Skip it"))
        page.evaluate(() => { online(false); return true })
        press(page, null, "Skip it")
        page.waitFor(() => !!said("C2") && !document.querySelector(".q-dialog"))
        const skipped = page.evaluate(() => said("C2"))
        press(page, "C2", "Take back")
        page.waitFor(() => !said("C2"))
        return { refused, skipped, end: page.evaluate(() => ({ asked: asked.join(), kept: moqui.unsentCount() })) }
    },
    then({ refused, skipped, end }) {
        refused == { said: "refused: Start · Not sent: Ann does this one", drawn: 1 }
        skipped == "waiting: Skip it · Waiting for a network"
        end == { asked: "start C1 ,start C1 ", kept: 0 }
    }
})

feature("a button is off until its press has an answer or waits, so that two taps do it once", {
    when() {
        const page = open()
        page.evaluate(() => {
            // the page is drawn again some time after the answer
            const { fetch } = window
            window.refs = new Set()
            window.fetch = async (url, init) => {
                if (String(url).includes(".qvt")) await new Promise((resolve) => setTimeout(resolve, 300))
                if (init && init.body) refs.add(new URLSearchParams(init.body).get("clientRef"))
                return fetch(url, init)
            }
            window.isOff = (id, text) => button(row(id), text).disabled
            return true
        })
        const isOff = page.evaluate(async () => {
            const el = button(row("C2"), "Start")
            el.click()
            await new Promise((resolve) => setTimeout(resolve, 150))
            const isOff = el.disabled
            el.click()
            return isOff
        })
        page.waitFor(() => vm.loading === 0 && shows() > 1 && !isOff("C2", "Start"))
        const twice = page.evaluate(() => ({ asked: asked.join(), refs: refs.size }))
        // refused, and with no network: on again at once
        page.evaluate(() => { next.push("Ann does this one"); return true })
        press(page, "C1", "Start")
        page.waitFor(() => said("C1").startsWith("refused"))
        const refused = page.evaluate(() => isOff("C1", "Start"))
        press(page, "C1", "Discard")
        page.waitFor(() => !said("C1"))
        page.evaluate(() => { online(false); return true })
        press(page, "C1", "Start")
        page.waitFor(() => said("C1").startsWith("waiting"))
        return { isOff, twice, refused, waits: page.evaluate(() => isOff("C1", "Start")) }
    },
    then({ isOff, twice, refused, waits }) {
        isOff == true
        twice == { asked: "start C2 ", refs: 1 }
        refused == false
        waits == false
    }
})

feature("a row has the buttons that can do something: one that was too large to wait, one that the server has trouble with, and one that something else answers", {
    when() {
        const page = open()
        page.evaluate(() => { window.acts = (id) => Array.from(row(id).querySelectorAll("[data-queued] button")).map((el) => el.textContent.trim()).join(); return true })
        page.evaluate(() => moqui.pageQueue.send({ record: "Chore:C1", key: "note", path: "/apps/Chores/note", params: { note: "x".repeat(70000) }, words: "Note" }))
        page.waitFor(() => said("C1").startsWith("refused"))
        const large = page.evaluate(() => acts("C1"))
        press(page, "C1", "Discard")
        page.waitFor(() => !said("C1"))
        // the server's own trouble
        page.evaluate(() => {
            const { fetch } = window
            moqui.pageQueue.TIMES.retryMs = [60000]
            window.fetch = async (url, init) => (String(url).includes("/start") ? (new URLSearchParams(init.body).get("choreId") === "C1" ? new Response("", { status: 500 }) : new Response("<html>Sign in</html>", { headers: { "Content-Type": "text/html" } })) : fetch(url, init))
            online(true)
            return true
        })
        press(page, "C1", "Start")
        page.waitFor(() => said("C1").startsWith("waiting"))
        press(page, "C2", "Start")
        page.waitFor(() => said("C2").startsWith("waiting"))
        return { large, trouble: page.evaluate(() => said("C1") + " " + acts("C1")), other: page.evaluate(() => said("C2") + " " + acts("C2")) }
    },
    then({ large, trouble, other }) {
        large == "Retry,Discard"
        trouble == "waiting: Start · Waiting for the server, which may have it already Discard"
        other == trouble
    }
})

feature("what was kept is sent whatever page is open, once the connection is back, and a refusal there is told with the way to its page", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        // a page of another app, that has nothing of the queue
        page.setContent(PAGE.replace("chores.filter((chore) => chore.state !== 'done')", "[]"))
        page.waitFor(() => !!document.getElementById("Drawn"))
        const isLoaded = page.evaluate(async () => {
            const loaded = !!moqui.pageQueue.start;
            const keep = async (clientRef, choreId, at) => localStorage.setItem("moqui.pageQueue.BOB/" + clientRef, await moqui.sealUnsent(JSON.stringify({ clientRef, by: "", record: "Chore:" + choreId, key: "done", path: "/apps/Chores/done",
                parameters: {}, params: { choreId }, words: choreId + ": Done", link: "/qapps/Chores?day=1", pressedDate: at, at, attempts: 0, nextDate: 0 })));
            await keep("r1", "C1", 1);
            await keep("r2", "C2", 2);
            next.push("Ann did it");
            moqui.openLink = (link) => asked.push("open " + link);
            online(true);
            return loaded;
        })
        page.waitFor(() => asked.length === 2 && !!button(null, "Open"))
        const told = page.evaluate(() => document.querySelector(".q-notification__message").textContent)
        press(page, null, "Open")
        return { isLoaded, told, end: page.evaluate(() => ({ asked: asked.join(), kept: moqui.unsentCount(), drawn })) }
    },
    then({ isLoaded, told, end }) {
        isLoaded == false
        told == "Not sent: C1: Done. Ann did it"
        end == { asked: "done C1 ,done C2 ,open /qapps/Chores?day=1", kept: 1, drawn: 1 }
    }
})

feature("what was refused for a record that has no row in the page any more is told apart, with Retry and Discard, and one with a row is not told twice", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(PAGE.replace('<m-queued record=', '<m-queued by="chores" record=').replace(`'</h1><m-form id="Note"`, `'</h1><div id="Rest"><m-queued-rest by="chores"></m-queued-rest></div><m-form id="Note"`))
        page.waitFor(() => !!row("C2") && !!moqui.pageQueue.start)
        page.evaluate(async () => {
            window.rest = () => Array.from(document.querySelectorAll("#Rest [data-queued]")).map((el) => el.querySelector(":scope > span").textContent).join()
            const keep = async (clientRef, choreId, by, name, at) => localStorage.setItem("moqui.pageQueue.BOB/" + clientRef, await moqui.sealUnsent(JSON.stringify({ clientRef, by, record: "Chore:" + choreId, key: "done", path: "/apps/Chores/done",
                parameters: {}, params: { choreId }, words: name + ": Done", link: "", pressedDate: at, at, attempts: 0, nextDate: 0, error: "Ann did it" })))
            await keep("r1", "C1", "chores", "Bathroom", 1)
            await keep("r2", "C2", "chores", "Kitchen", 2)
            await keep("r3", "C9", "chores", "Cellar", 3)
            await keep("r4", "C8", "lists", "Milk", 4)
            await moqui.pageQueue.start()
            return true
        })
        page.waitFor(() => !!said("C1") && !!rest())
        const both = page.evaluate(() => ({ first: said("C1"), rest: rest() }))
        // somebody did the first one: its row goes
        page.evaluate(() => { chores[0].state = "done"; moqui.inPlace.reload(vm.activeSubscreens[0]); return true })
        page.waitFor(() => said("C1") === "gone" && rest().includes("Bathroom"))
        const alone = page.evaluate(() => rest())
        const pressAt = (words, text) => page.evaluate(([words, text]) => { button(Array.from(document.querySelectorAll("#Rest [data-queued]")).find((el) => el.textContent.includes(words)), text).click(); return true }, [words, text])
        pressAt("Cellar", "Discard")
        page.waitFor(() => !rest().includes("Cellar"))
        // refused again it is told there, and not by a notice too
        page.evaluate(() => { next.push("Ann did it, really"); return true })
        pressAt("Bathroom", "Retry")
        page.waitFor(() => rest().includes("really"))
        const notices = page.evaluate(() => document.querySelectorAll(".q-notification").length)
        const before = page.evaluate(() => shows())
        pressAt("Bathroom", "Retry")
        page.waitFor(() => !rest())
        page.waitFor((before) => shows() > before, before)
        return { both, alone, notices, end: page.evaluate(() => ({ asked: asked.join(), kept: moqui.unsentCount(), second: said("C2") })) }
    },
    then({ both, alone, notices, end }) {
        both == { first: "refused: Done · Not sent: Ann did it", rest: "Cellar: Done · Not sent: Ann did it" }
        alone == "Bathroom: Done · Not sent: Ann did it,Cellar: Done · Not sent: Ann did it"
        notices == 0
        end == { asked: "done C1 ,done C1 ", kept: 2, second: "refused: Done · Not sent: Ann did it" }
    }
})
