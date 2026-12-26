// The lanes of a list (form-list view-lanes, m-list-lanes; docs/ui/Qvt-Client.md, "Lanes"): the layout and the moves as pure rules, and
// one page of the view with its keys, a drag, its arrows, changes made one after another and a refused one.
// WebrootVue.qvt.js starts the Vue app only when the page has #moqui-config plus Vue and Quasar.
spec({ server: false, timeout: 60 })

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/WebrootVue.qvt.js"],
    test: "/files/component/webroot/test/client/pages/WebrootVue.qvt.lanes.page.js",
})

// Four steps in three lanes, the last one empty, and a form above them; a save waits for held[n](ok), and the list, read again, for
// load(ids, more): the steps in that order, with a new version and other values of the page; load(null) is a list that does not load.
// With vm.whole the list is not read in place: the page loads again.
const lanesPage = (viewport) => {
    const page = browser.newPage({ settleAfterAction: false, viewport })
    page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"><link rel="stylesheet" href="/css/WebrootVue.qvt.css">
        <style>.q-icon{width:1em;overflow:hidden}</style></head><body><div id="app">
            <m-form :key="'n'+page" name="Note" action="/apps/x/note" :fields-initial="{version:String(version),note:''}" v-slot="form"><m-text-line v-model="form.fields.note" name="note" label="Note"></m-text-line></m-form>
            <m-list-views :key="page" id="Steps_views" form-name="Steps" form-location="/Items#Steps" :views="['lanes','list']" :rows="rows"
                :lanes="{laneField:'actor',laneOrder:order,titleField:'name',keyFields:['id'],nextField:'next',parameterName:'lane',transition:'/apps/x/move',
                    linkTransition:'/apps/x/link',linkParameters:{version},linkLabelName:label,linkScreen:screen,linkScreenParameters:{version},
                    createTransition:'/apps/x/create',parameters:{version},createParameters:{version}}" :reload="whole ? null : reload" shown="lanes" chosen="lanes"></m-list-views>
        </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
        <script src="/js/MoquiLib.js"></script><script src="/js/WebrootWatch.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
        window.sent=[]; window.held=[];
        const json={'Content-Type':'application/json'};
        // the descriptions of the lanes, which a list the server gave none of asks for; every other request waits
        const columns=['Buyer','Seller','Bank'].map((value)=>({value,label:value==='Bank'?'The bank':value}));
        window.fetch=(url,init)=>{if(String(url).startsWith('/listViewColumns'))return Promise.resolve(new Response(JSON.stringify({columns}),{status:200,headers:json}));
            const [path,query]=String(url).split('?');sent.push({path,params:Object.fromEntries(new URLSearchParams(query||init&&init.body||''))});
            return new Promise((done)=>held.push((ok)=>done(ok?new Response('{}',{status:200,headers:json}):new Response(JSON.stringify({errorCode:400,errors:'Not there'}),{status:400,headers:json}))));};
        window.loads=[];
        window.load=(ids,more)=>{if(ids){vm.version++;Object.assign(vm,more);if(vm.whole)vm.page++;vm.rows=ids.map((id)=>vm.rows.find((row)=>row.id===id));}loads.splice(0).forEach((done)=>done(!!ids));return true;};
        window.look=()=>({steps:Array.from(document.querySelectorAll('[data-lane-step]'),(card)=>card.dataset.laneStep+':'+card.dataset.lane),
            lanes:Array.from(document.querySelectorAll('.m-lanes-head .m-lanes-title'),(lane)=>lane.textContent),arrows:document.querySelectorAll('.m-lanes-arrow').length,
            said:document.querySelector('.m-list-lanes [role=status]').textContent,focus:document.activeElement.dataset.laneStep||'',reloads:vm.reloads});
        window.drag=(from,to,kind)=>{const at=(el)=>{const box=el.getBoundingClientRect();return {clientX:box.left+box.width/2,clientY:box.top+box.height/2};};
            const fire=(el,type,where)=>el.dispatchEvent(new PointerEvent(type,Object.assign({bubbles:true,cancelable:true,button:0,pointerId:1,pointerType:kind||'mouse'},where)));
            fire(from,'pointerdown',at(from));return {move:(where)=>fire(window,'pointermove',where||at(to)),up:()=>fire(window,'pointerup',at(to))};};
        const app=Vue.createApp({data(){return {rows:[{id:'a',actor:'Buyer',name:'Asks',next:'b'},{id:'b',actor:'Seller',name:'Offers',next:'c'},
                {id:'c',actor:'Buyer',name:'Orders',next:'a,d'},{id:'d',actor:'Seller',name:'Ships',next:''}],
            appRootPath:'',moquiSessionToken:'t',loading:0,activeContainers:{},reloads:0,page:0,version:1,label:null,screen:null,whole:false,order:'Buyer,Seller,Bank',currentParameters:{},currentPath:'/x/Items'};},computed:{currentLinkUrl(){return '/qapps/x/Items';}},methods:{getCsrfToken(){},addNotify(){},reload(){this.reloads++;return new Promise((done)=>loads.push(done));},reloadSubscreens(){this.reload();},addContainer(){},removeContainer(){}}});
        app.use(Quasar);Object.keys(moqui.qvt.components).forEach((name)=>app.component(name,moqui.qvt.components[name]));
        window.vm=moqui.webrootVue=app.mount('#app');
        </script></body></html>`)
    page.waitFor(() => !!(window.vm && document.querySelector("[data-lane-step]")))
    return page
}

feature("a step moves by keys, Alt and a key, and a drag, each posting its lane and the row before it; a refused one goes back", {
    expect() {
        const page = lanesPage({ width: 1100, height: 700 })
        const look = () => page.evaluate(() => look())
        page.waitFor(() => document.querySelectorAll(".m-lanes-arrow").length === 4)
        assert.deepEqual([look().lanes, look().steps], [["Buyer", "Seller", "The bank"], ["a:Buyer", "b:Seller", "c:Buyer", "d:Seller"]])

        // picked up, said, put in the empty lane at the start
        page.evaluate(() => { document.querySelector("[data-lane-step=b]").focus(); return true })
        page.press("m")
        assert.ok(look().said.includes("Offers"))
        page.press("ArrowRight")
        page.press("ArrowUp")
        assert.equal(look().said, "The bank, 1 of 4")
        page.press("Enter")
        page.waitFor(() => sent.length === 1)
        assert.deepEqual(page.evaluate(() => sent[0]), { path: "/apps/x/move", params: { version: "1", id: "b", lane: "Bank", previousSiblingId: "", moquiSessionToken: "t" } })
        assert.deepEqual(look().steps, ["b:Bank", "a:Buyer", "c:Buyer", "d:Seller"])
        // refused: back where it was with the answer's message, and the list is read again: it may have changed since
        page.allowProblems(/Not there/)
        page.evaluate(() => { held[0](false); return true })
        page.waitFor(() => look().steps[0] === "a:Buyer")
        page.waitFor(() => document.body.innerText.includes("Not there"))
        assert.deepEqual([look().said, look().focus, look().reloads], ["Not moved", "b", 1])
        page.evaluate(() => load(["a", "b", "c", "d"]))

        // Escape leaves it; Alt and a key moves it a place at once, and it has the focus when the list has loaded
        page.press("m")
        page.press("ArrowDown")
        page.press("Escape")
        page.press("Alt+ArrowDown")
        page.waitFor(() => sent.length === 2)
        assert.deepEqual(page.evaluate(() => [sent[1].params.lane, sent[1].params.previousSiblingId]), ["Seller", "c"])
        page.evaluate(() => { held[1](true); return true })
        page.waitFor(() => vm.reloads === 2)
        page.evaluate(() => load(["a", "c", "b", "d"]))
        page.waitFor(() => look().focus === "b")

        // a drag to a place in another lane; a touch drags once it was held, and one that moves first scrolls
        page.evaluate(() => { const at = drag(document.querySelector("[data-lane-step=d]"), document.querySelector("[data-lane-step=a]"), "touch"); at.move(); at.up(); return true })
        assert.equal(page.evaluate(() => sent.length), 2)
        page.evaluate(() => {
            const head = document.querySelector(".m-lanes-head").getBoundingClientRect()
            const at = drag(document.querySelector("[data-lane-step=d]"), document.querySelector("[data-lane-step=a]"))
            at.move({ clientX: head.left + 40, clientY: head.bottom + 4 })
            at.up()
            return true
        })
        page.waitFor(() => sent.length === 3)
        assert.deepEqual(page.evaluate(() => [sent[2].params.id, sent[2].params.lane, sent[2].params.previousSiblingId]), ["d", "Buyer", ""])
    },
})

feature("an arrow is added by a drag from a step's handle and removed with a click on it; a phone has the steps in order with a menu", {
    expect() {
        const page = lanesPage({ width: 1100, height: 700 })
        page.waitFor(() => document.querySelectorAll(".m-lanes-arrow").length === 4)
        page.evaluate(() => { const at = drag(document.querySelector("[data-lane-step=b] .m-lane-port"), document.querySelector("[data-lane-step=d]")); at.move(); at.up(); return true })
        page.waitFor(() => sent.length === 1)
        assert.deepEqual(page.evaluate(() => sent[0]), { path: "/apps/x/link", params: { version: "1", id: "b", nextId: "d", linkAction: "add", moquiSessionToken: "t" } })
        page.waitFor(() => document.querySelectorAll(".m-lanes-arrow").length === 5)
        page.allowProblems(/Not there/)
        page.evaluate(() => { held[0](false); return true })
        page.waitFor(() => document.querySelectorAll(".m-lanes-arrow").length === 4)
        page.evaluate(() => load(["a", "b", "c", "d"]))
        page.evaluate(() => {
            const arrow = document.querySelector(".m-lanes-arrow .m-lanes-hit")
            for (const type of ["pointerdown", "click"]) arrow.dispatchEvent(new MouseEvent(type, { bubbles: true, clientX: 200, clientY: 200 }))
            return true
        })
        page.locator(".m-lanes-remove").click()
        page.waitFor(() => sent.length === 2)
        assert.deepEqual(page.evaluate(() => [sent[1].params.id, sent[1].params.nextId, sent[1].params.linkAction]), ["a", "b", "remove"])
        page.evaluate(() => { held[1](true); return true })
        page.waitFor(() => loads.length === 1)
        page.evaluate(() => load(["a", "b", "c", "d"]))

        page.setViewport(390, 800)
        page.waitFor(() => !!document.querySelector(".m-list-lanes--phone"))
        const phone = page.evaluate(() => ({ wide: document.documentElement.scrollWidth, names: Array.from(document.querySelectorAll(".m-lane-name"), (name) => name.textContent), svg: document.querySelectorAll(".m-lanes-arrows").length }))
        assert.deepEqual(phone, { wide: 390, names: ["1 · Buyer", "2 · Seller", "3 · Buyer", "4 · Seller"], svg: 0 })
        page.locator("[data-lane-step=c] .m-lane-menu").click()
        page.locator("[data-action=up]").click()
        page.waitFor(() => sent.length === 3)
        assert.deepEqual(page.evaluate(() => [sent[2].params.id, sent[2].params.lane, sent[2].params.previousSiblingId]), ["c", "Buyer", "a"])
    },
})

feature("changes made quickly show at once and are saved one after another, each from the list that has the one before; a refusal takes back the rest", {
    expect() {
        const page = lanesPage({ width: 1100, height: 700 })
        const look = () => page.evaluate(() => look())
        const answer = (ok) => { page.evaluate((good) => { held[held.length - 1](good); return true }, ok); page.waitFor(() => loads.length === 1) }
        const press = (id, keys) => { page.evaluate((step) => { document.querySelector(`[data-lane-step=${step}]`).focus(); return true }, id); page.press(keys) }
        const last = () => page.evaluate(() => { const { version, id, previousSiblingId, linkAction } = sent[sent.length - 1].params; return [sent.length, version, id, linkAction || previousSiblingId].join(" ") })
        page.evaluate(() => { vm.label = "label"; return true })

        // two moves and the name of an arrow: all three show, one is sent
        press("a", "Alt+ArrowDown")
        press("d", "Alt+ArrowUp")
        press("a", "a")
        page.locator(".m-lanes-linked-name input").fill("Asks for it")
        page.locator(".m-lanes-linked-name button").click()
        page.press("Escape")
        page.waitFor(() => !document.querySelector(".q-dialog"))
        assert.deepEqual([look().steps.map((step) => step[0]).join(""), look().said, last()], ["badc", "Arrow to Offers renamed", "1 1 a b"])
        page.waitFor(() => !!document.querySelector(".m-lanes-saving"))

        // the next goes from the list that has the first, with its version and the row before it there
        answer(true)
        assert.equal(last(), "1 1 a b")
        page.evaluate(() => load(["b", "a", "c", "d"]))
        page.waitFor(() => sent.length === 2)
        assert.deepEqual([look().steps.map((step) => step[0]).join(""), last()], ["badc", "2 2 d a"])
        // a page that loads again meanwhile has a new view: it goes on from there, once it has read the list
        page.evaluate(() => { vm.page++; return true })
        answer(true)
        page.evaluate(() => load(["b", "a", "d", "c"]))
        page.waitFor(() => sent.length === 3)
        assert.deepEqual([last(), page.evaluate(() => sent[2].params.label)], ["3 3 a update", "Asks for it"])

        // refused with one waiting behind it: both are taken back, and it is said; the view picked meanwhile opens
        page.allowProblems(/Not there/)
        press("c", "Alt+ArrowUp")
        page.locator("[data-view=list]").click()
        assert.equal(page.evaluate(() => document.querySelector(".m-list-views").dataset.view), "lanes")
        answer(false)
        assert.deepEqual([look().steps.map((step) => step[0]).join(""), look().said], ["badc", "Not changed"])
        page.waitFor(() => document.body.innerText.includes("Changes not saved: 2"))
        page.evaluate(() => load(["b", "a", "d", "c"]))
        page.waitFor(() => document.querySelector(".m-list-views").dataset.view === "list")
        assert.equal(page.evaluate(() => sent.length), 3)
    },
})

feature("a new step shows though its answer names no screen, and a list that loads without the lane of a step picked up puts it down", {
    expect() {
        const page = lanesPage({ width: 1100, height: 700 })
        page.evaluate(() => { document.querySelector("[data-lane-step=d]").focus(); return true })
        page.press("n")
        page.locator("input[name=name]").fill("Pays")
        page.locator(".m-lanes-create-submit").click()
        page.waitFor(() => sent.length === 1)
        page.evaluate(() => { held[0](true); return true })
        page.waitFor(() => loads.length === 1)
        page.evaluate(() => load(["a", "b", "c", "d"]))
        page.waitFor(() => !document.querySelector(".q-dialog"))

        page.evaluate(() => { document.querySelector("[data-lane-step=d]").focus(); return true })
        page.press("m")
        page.press("ArrowRight")
        page.waitFor(() => !!document.querySelector(".m-lanes-mark"))
        page.evaluate(() => load(["a", "b", "c", "d"], { order: "Buyer,Seller" }))
        page.waitFor(() => !document.querySelector(".m-lanes-mark"))
        const { lanes, steps, said } = page.evaluate(() => look())
        assert.deepEqual([lanes, steps.length, said], [["Buyer", "Seller"], 4, "Not moved"])
    },
})

feature("the page does not load under the user after a change, and what was typed in another form of it stays, with Entity Watch off too", {
    expect() {
        const page = lanesPage({ width: 1100, height: 700 })
        page.evaluate(() => { vm.whole = true; document.querySelector("[data-lane-step=a]").focus(); return true })
        page.press("Alt+ArrowDown")
        page.locator("input[name=note]").fill("Call them")
        page.evaluate(() => { held[0](true); window.since = Date.now(); return true })
        page.waitFor(() => Date.now() - since > 1300)
        assert.deepEqual(page.evaluate(() => [vm.reloads, document.activeElement.name]), [0, "note"])
        page.press("Tab")
        page.waitFor(() => vm.reloads === 1)
        page.evaluate(() => load(["b", "a", "c", "d"]))
        page.waitFor(() => document.querySelector("input[name=note]").value === "Call them")
        assert.deepEqual(page.evaluate(() => moqui.screenForms.filter((form) => form.fields).map((form) => [form.fields.version, form.fields.note])), [["2", "Call them"]])
    },
})

feature("a new step waits for all changes, and one refused is sent again from the list as it is; the view of another list is no other record", {
    expect() {
        const page = lanesPage({ width: 1100, height: 700 })
        const press = (id, keys) => { page.evaluate((step) => { document.querySelector(`[data-lane-step=${step}]`).focus(); return true }, id); page.press(keys) }
        const answer = (ok, order) => {
            page.evaluate((good) => { held[held.length - 1](good); return true }, ok)
            page.waitFor(() => loads.length === 1)
            page.evaluate((ids) => load(ids.split("")), order)
        }
        const last = () => page.evaluate(() => { const { path, params } = sent[sent.length - 1]; return [sent.length, path.split("/").pop(), params.version, params.id || params.name].join(" ") })
        press("a", "Alt+ArrowDown")
        page.press("n")
        press("d", "Alt+ArrowUp")
        // another list of the page shows another view now, which its address says
        page.evaluate(() => { vm.currentParameters = { Others_view: "list" }; return true })
        answer(true, "bacd")
        page.waitFor(() => sent.length === 2)
        assert.deepEqual([last(), page.evaluate(() => document.querySelectorAll(".q-dialog").length)], ["2 move 2 d", 0])
        answer(true, "badc")

        page.waitFor(() => document.querySelector("input[name=name]"))
        page.locator("input[name=name]").fill("Pays")
        page.locator(".m-lanes-create-submit").click()
        page.waitFor(() => sent.length === 3)
        assert.equal(last(), "3 create 3 Pays")
        page.allowProblems(/Not there/)
        answer(false, "badc")
        page.waitFor(() => moqui.screenForms.some((form) => form.fields && "name" in form.fields && String(form.fields.version) === "4"))
        page.locator(".m-lanes-create-submit").click()
        page.waitFor(() => sent.length === 4)
        assert.equal(last(), "4 create 4 Pays")
    },
})

feature("an arrow just drawn has the cursor in its name, and one with a screen is edited there with its two steps and what the list posts", {
    expect() {
        const page = lanesPage({ width: 1100, height: 700 })
        page.evaluate(() => { Object.assign(vm, { label: "label", screen: "/apps/x/Arrow?kind=1" }); return true })
        page.waitFor(() => document.querySelectorAll(".m-lanes-arrow").length === 4)
        page.evaluate(() => { const at = drag(document.querySelector("[data-lane-step=b] .m-lane-port"), document.querySelector("[data-lane-step=d]")); at.move(); at.up(); return true })
        page.waitFor(() => document.activeElement.name === "linkLabel")
        page.locator(".m-lanes-linked .m-lanes-edit").click()
        page.waitFor(() => sent.length === 1)
        assert.deepEqual(page.evaluate(() => sent[0]), { path: "/apps/x/Arrow.qvt", params: { kind: "1", version: "1", id: "b", nextId: "c", linkAction: "update" } })
    },
})
