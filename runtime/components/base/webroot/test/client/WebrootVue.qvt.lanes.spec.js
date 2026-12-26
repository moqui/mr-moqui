// The lanes of a list (form-list view-lanes, m-list-lanes; docs/ui/Qvt-Client.md, "Lanes"): the layout and the moves as pure rules, and
// one page of the view with its keys, a drag, its arrows and a refused change.
// WebrootVue.qvt.js starts the Vue app only when the page has #moqui-config plus Vue and Quasar.
spec({ server: false, timeout: 60 })

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/WebrootVue.qvt.js"],
    test: "/files/component/webroot/test/client/pages/WebrootVue.qvt.lanes.page.js",
})

// Four steps in three lanes, the last one empty; a save waits for held[n](ok), and the list loads again with the rows given to load().
const lanesPage = (viewport) => {
    const page = browser.newPage({ settleAfterAction: false, viewport })
    page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"><link rel="stylesheet" href="/css/WebrootVue.qvt.css">
        <style>.q-icon{width:1em;overflow:hidden}</style></head><body><div id="app">
            <m-list-views id="Steps_views" form-name="Steps" form-location="/Items#Steps" :views="['lanes','list']" :rows="rows"
                :lanes="{laneField:'actor',laneOrder:'Buyer,Seller,Bank',titleField:'name',keyFields:['id'],nextField:'next',parameterName:'lane',transition:'/apps/x/move',
                    linkTransition:'/apps/x/link',linkParameters:{story:'S'},createTransition:'/apps/x/create',parameters:{story:'S'}}" :reload="() => { reloads++; }" shown="lanes" chosen="lanes"></m-list-views>
        </div><script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
        <script src="/js/MoquiLib.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
        window.sent=[]; window.held=[];
        const json={'Content-Type':'application/json'};
        window.fetch=(url,init)=>{sent.push({path:String(url).split('?')[0],params:Object.fromEntries(new URLSearchParams(init&&init.body||''))});
            return new Promise((done)=>held.push((ok)=>done(ok?new Response('{}',{status:200,headers:json}):new Response(JSON.stringify({errorCode:400,errors:'Not there'}),{status:400,headers:json}))));};
        window.load=(rows)=>{vm.rows=rows;return true;};
        window.look=()=>({steps:Array.from(document.querySelectorAll('[data-lane-step]'),(card)=>card.dataset.laneStep+':'+card.dataset.lane),
            lanes:Array.from(document.querySelectorAll('.m-lanes-head .m-lanes-title'),(lane)=>lane.textContent),arrows:document.querySelectorAll('.m-lanes-arrow').length,
            said:document.querySelector('.m-list-lanes [role=status]').textContent,focus:document.activeElement.dataset.laneStep||'',reloads:vm.reloads});
        window.drag=(from,to,kind)=>{const at=(el)=>{const box=el.getBoundingClientRect();return {clientX:box.left+box.width/2,clientY:box.top+box.height/2};};
            const fire=(el,type,where)=>el.dispatchEvent(new PointerEvent(type,Object.assign({bubbles:true,cancelable:true,button:0,pointerId:1,pointerType:kind||'mouse'},where)));
            fire(from,'pointerdown',at(from));return {move:(where)=>fire(window,'pointermove',where||at(to)),up:()=>fire(window,'pointerup',at(to))};};
        const app=Vue.createApp({data(){return {rows:[{id:'a',actor:'Buyer',name:'Asks',next:'b'},{id:'b',actor:'Seller',name:'Offers',next:'c'},
                {id:'c',actor:'Buyer',name:'Orders',next:'a,d'},{id:'d',actor:'Seller',name:'Ships',next:''}],
            appRootPath:'',moquiSessionToken:'t',loading:0,reloads:0,currentParameters:{}};},computed:{currentLinkUrl(){return '/qapps/x/Items';}},methods:{getCsrfToken(){},addNotify(){}}});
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
        assert.deepEqual([look().lanes, look().steps], [["Buyer", "Seller", "Bank"], ["a:Buyer", "b:Seller", "c:Buyer", "d:Seller"]])

        // picked up, said, put in the empty lane at the start
        page.evaluate(() => { document.querySelector("[data-lane-step=b]").focus(); return true })
        page.press("m")
        assert.ok(look().said.includes("Offers"))
        page.press("ArrowRight")
        page.press("ArrowUp")
        assert.equal(look().said, "Bank, 1 of 4")
        page.press("Enter")
        page.waitFor(() => sent.length === 1)
        assert.deepEqual(page.evaluate(() => sent[0]), { path: "/apps/x/move", params: { story: "S", id: "b", lane: "Bank", previousSiblingId: "", moquiSessionToken: "t" } })
        assert.deepEqual(look().steps, ["b:Bank", "a:Buyer", "c:Buyer", "d:Seller"])
        // refused: back where it was with the answer's message, the list not read again
        page.allowProblems(/Not there/)
        page.evaluate(() => { held[0](false); return true })
        page.waitFor(() => look().steps[0] === "a:Buyer")
        page.waitFor(() => document.body.innerText.includes("Not there"))
        assert.equal(look().reloads, 0)

        // Escape leaves it; Alt and a key moves it a place at once, and it has the focus when the list has loaded
        page.press("m")
        page.press("ArrowDown")
        page.press("Escape")
        page.press("Alt+ArrowDown")
        page.waitFor(() => sent.length === 2)
        assert.deepEqual(page.evaluate(() => [sent[1].params.lane, sent[1].params.previousSiblingId]), ["Seller", "c"])
        page.evaluate(() => { held[1](true); return true })
        page.waitFor(() => vm.reloads === 1)
        page.evaluate(() => load(["a", "c", "b", "d"].map((id) => vm.rows.find((row) => row.id === id))))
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
        assert.deepEqual(page.evaluate(() => sent[0]), { path: "/apps/x/link", params: { story: "S", id: "b", nextId: "d", linkAction: "add", moquiSessionToken: "t" } })
        page.waitFor(() => document.querySelectorAll(".m-lanes-arrow").length === 5)
        page.allowProblems(/Not there/)
        page.evaluate(() => { held[0](false); return true })
        page.waitFor(() => document.querySelectorAll(".m-lanes-arrow").length === 4)
        page.evaluate(() => {
            const arrow = document.querySelector(".m-lanes-arrow .m-lanes-hit")
            for (const type of ["pointerdown", "click"]) arrow.dispatchEvent(new MouseEvent(type, { bubbles: true, clientX: 200, clientY: 200 }))
            return true
        })
        page.locator(".m-lanes-remove").click()
        page.waitFor(() => sent.length === 2)
        assert.deepEqual(page.evaluate(() => [sent[1].params.id, sent[1].params.nextId, sent[1].params.linkAction]), ["a", "b", "remove"])
        page.evaluate(() => { held[1](true); return true })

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
