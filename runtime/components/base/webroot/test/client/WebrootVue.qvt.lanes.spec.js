// The lanes of a list (form-list view-lanes, m-list-lanes; docs/ui/Qvt-Client.md, "Lanes"): the layout and the moves as pure rules, and
// one page of the view with its keys, a drag, its arrows, changes made one after another and a refused one.
// WebrootVue.qvt.js starts the Vue app only when the page has #moqui-config plus Vue and Quasar.
spec({ server: false, timeout: 60, setupSpec() { openPage() } })

browser.runInPage({
    scripts: ["/js/MoquiLib.js", "/js/WebrootVue.qvt.js"],
    test: "/files/component/webroot/test/client/pages/WebrootVue.qvt.lanes.page.js",
})

// Four steps in three lanes, the last one empty, and a form above them; a save waits for held[n](ok), and the list, read again, for
// load(ids, more): the steps in that order, with a new version and other values of the page; load(null) is a list that does not load.
// asked has what was read: the list's rows, or the page. With vm.merged the list is as the server writes it into a page: its rows are read
// from the page's address and then the page loads, which has a container with a form of the same name; and as the server does it gives what
// a refused form posted to the next request, so the form of a page that is that request has the old version again. With vm.only the lanes
// are the one view of that list, which loads with the page alone. begin("levels") is a page of two levels, a frame and a record in it, and
// begin("dialog") a dialog with the form and the list in it; both load at once. vm.drawn has the steps in the order the page was drawn
// with, a dialog of its own for each, named by the row's number.
// All cases have one page, whose app is made anew for each (loading the libraries takes longer than most of them).
let shared = null
const lanesPage = (kind) => {
    shared.setViewport(1100, 700)
    shared.evaluate((name) => begin(name), kind || "")
    shared.waitFor(() => !!document.querySelector("[data-lane-step]"))
    return shared
}
function openPage() {
    const page = shared = browser.newPage({ settleAfterAction: false })
    page.setContent(`<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"><link rel="stylesheet" href="/css/WebrootVue.qvt.css">
        <style>.q-icon{width:1em;overflow:hidden}</style></head><body><div id="app"></div>
        <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
        <script src="/js/MoquiLib.js"></script><script src="/js/WebrootWatch.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
        const text='<m-text-line v-model="form.fields.note" name="note" label="Note"></m-text-line></m-form>';
        const form=(name,values)=>'<m-form name="'+name+'" action="/apps/x/'+name.toLowerCase()+'" :fields-initial="'+values+'" v-slot="form">'+text;
        const note=form('Note','{version:String($root.given||$root.version),note:&quot;&quot;}');
        const list=(attributes)=>'<m-list-views id="Steps_views" form-name="Steps" form-location="/Items#Steps" :rows="$root.rows" :lanes="$root.lanes" '+attributes+' shown="lanes" chosen="lanes"></m-list-views>';
        const views=':views="[&quot;lanes&quot;,&quot;list&quot;]" ';
        const templates={
            '':'<div :key="page">'+note+'<m-dynamic-container v-if="merged" id="Box" url="/x/Box"></m-dynamic-container>'+
                '<p class="drawn"><m-dynamic-dialog v-for="(step,at) in drawn" :key="step" :id="&quot;Edit_&quot;+at" :url="&quot;/x/Edit?version=&quot;+version+&quot;&amp;id=&quot;+step" button-text="Edit"></m-dynamic-dialog></p>'+
                list(':views="only?[&quot;lanes&quot;]:[&quot;lanes&quot;,&quot;list&quot;]" :rows-url="merged&&!only?&quot;/x/Items&quot;:undefined" :reload="merged?null:reload"')+'</div>',
            levels:'<m-subscreens-active></m-subscreens-active>',dialog:'<m-dynamic-dialog id="Dialog" url="/x/Dialog" open-dialog></m-dynamic-dialog>'};
        const parts={'/x/Box':form('Note','{note:&quot;&quot;}'),'/x/Edit':form('Edit','{version:String($root.version),note:&quot;&quot;}'),'/x/Dialog':note+list(views+'rows-url="/x/Dialog"'),
            '/x/Frame':form('Above','{note:&quot;&quot;}')+'<m-dynamic-container id="Box" url="/x/Box?id=1&_dynamic_container_id=Box"></m-dynamic-container><m-subscreens-active></m-subscreens-active>',
            '/x/Frame/Items':note+form('Other','{note:&quot;&quot;}')+list(views+'rows-url="/x/Frame/Items"')};
        const json={'Content-Type':'application/json'},html={'Content-Type':'text/html','X-Moqui-Qvt':'merged-fragment'};
        // the descriptions of the lanes, which a list the server gave none of asks for; every other request waits
        const columns=['Buyer','Seller','Bank'].map((value)=>({value,label:value==='Bank'?'The bank':value}));
        const answer=(body,status,headers)=>new Response(body,{status,headers});
        window.fetch=(url,init)=>{const [path,query]=String(url).split('?');
            if(path==='/listViewColumns'){if(!query){asked.push('kept');refused='';}return Promise.resolve(answer(JSON.stringify({columns}),200,json));}
            const part=parts[path.replace('.qvt','')];
            if(part&&!/moquiListRows/.test(query))return Promise.resolve(answer(part,200,html));
            if(part||path==='/x/Items.qvt'){asked.push('rows');refused='';return new Promise((done)=>loads.push(()=>
                done(answer('<m-list-view-rows view="lanes" :rows="$root.rows" :lanes="$root.lanes"></m-list-view-rows>',200,html))));}
            const params=Object.fromEntries(new URLSearchParams(query||init&&init.body||''));sent.push({path,params});
            return new Promise((done)=>held.push((ok)=>{if(!ok&&path==='/apps/x/note')refused=params.version;
                done(ok?answer(JSON.stringify(ok===true?{}:{screenUrl:ok}),200,json):answer(JSON.stringify({errorCode:400,errors:'Not there'}),400,json));}));};
        window.load=(ids,more)=>{if(ids){vm.version++;Object.assign(vm,more);vm.rows=ids.map((id)=>vm.rows.find((row)=>row.id===id));}loads.splice(0).forEach((done)=>done(!!ids));return true;};
        window.look=()=>({steps:Array.from(document.querySelectorAll('[data-lane-step]'),(card)=>card.dataset.laneStep+':'+card.dataset.lane),
            lanes:Array.from(document.querySelectorAll('.m-lanes-head .m-lanes-title'),(lane)=>lane.textContent),arrows:document.querySelectorAll('.m-lanes-arrow').length,
            said:document.querySelector('.m-list-lanes [role=status]').textContent,focus:document.activeElement.dataset.laneStep||'',reloads:asked.length});
        window.drag=(from,to,kind)=>{const at=(el)=>{const box=el.getBoundingClientRect();return {clientX:box.left+box.width/2,clientY:box.top+box.height/2};};
            const fire=(el,type,where)=>el.dispatchEvent(new PointerEvent(type,Object.assign({bubbles:true,cancelable:true,button:0,pointerId:1,pointerType:kind||'mouse'},where)));
            fire(from,'pointerdown',at(from));return {move:(where)=>fire(window,'pointermove',where||at(to)),up:()=>fire(window,'pointerup',at(to))};};
        let app=null,apps=0,refused='';
        window.begin=(kind)=>{
            if(app)app.unmount();
            Object.assign(window,{sent:[],held:[],loads:[],asked:[]});refused='';sessionStorage.clear();
            document.querySelectorAll('.q-notification').forEach((note)=>note.remove());
            // another address for each, so that none has the changes of the one before
            const at='/x/Items'+(++apps);
            app=Vue.createApp({template:templates[kind||''],data(){return {rows:[{id:'a',actor:'Buyer',name:'Asks',next:'b'},{id:'b',actor:'Seller',name:'Offers',next:'c'},
                    {id:'c',actor:'Buyer',name:'Orders',next:'a,d'},{id:'d',actor:'Seller',name:'Ships',next:''}],
                appRootPath:'',moquiSessionToken:'t',loading:0,activeContainers:{},page:0,version:1,given:'',label:null,screen:null,merged:false,only:false,drawn:[],order:'Buyer,Seller,Bank',currentParameters:kind?{id:'1'}:{},currentPath:kind?'/x/Frame/Items':at,
                    currentPathList:['Frame','Items'],basePath:'/x',basePathSize:0,navMenuList:[],activeSubscreens:[]};},
                computed:{currentLinkUrl(){return '/qapps'+at;},currentSearch(){return moqui.objToSearch(this.currentParameters);},lanes(){const {version,label,screen,order}=this;return {laneField:'actor',laneOrder:order,titleField:'name',keyFields:['id'],nextField:'next',
                    parameterName:'lane',transition:'/apps/x/move',linkTransition:'/apps/x/link',linkParameters:{version},linkLabelName:label,linkScreen:screen,linkScreenParameters:{version},
                    createTransition:'/apps/x/create',parameters:{version},createParameters:{version}};}},
                methods:{getCsrfToken(){},addNotify(){},reload(){asked.push('list');return new Promise((done)=>loads.push(done));},addContainer(id,box){this.activeContainers[id]=box;},removeContainer(id){delete this.activeContainers[id];},
                    reloadContainer(id){asked.push(id);this.activeContainers[id].reload();},addSubscreen(level){level.pathIndex=this.activeSubscreens.push(level)-1;level.loadActive();},
                    setUrl(url){this.currentParameters=moqui.searchToObj(url.split('?')[1]);this.activeSubscreens.splice(1);this.activeSubscreens[0].loadActive();},
                    reloadSubscreens(){asked.push('page');const given=refused;refused='';loads.push(()=>{moqui.watch.draws(this);this.given=given;this.drawn=this.drawn.length?this.rows.map((row)=>row.id):[];this.page++;});}}});
            app.use(Quasar);app.config.globalProperties.moqui=moqui;Object.keys(moqui.qvt.components).forEach((name)=>app.component(name,moqui.qvt.components[name]));
            window.vm=moqui.webrootVue=app.mount('#app');return true;};
        </script></body></html>`)
    page.waitFor(() => !!window.begin)
}

feature("a step moves by keys, Alt and a key, and a drag, each posting its lane and the row before it; a refused one goes back", {
    expect() {
        const page = lanesPage()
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
        page.waitFor(() => asked.length === 2)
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
        const page = lanesPage()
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
        const page = lanesPage()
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
        const page = lanesPage()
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

feature("after a change the page does not load under the user; what was typed stays in its own form, and a refused form is sent again with the present version", {
    expect() {
        const page = lanesPage()
        page.evaluate(() => { vm.merged = true; return true })
        page.waitFor(() => document.querySelectorAll("input[name=note]").length === 2)
        page.evaluate(() => { document.querySelector("[data-lane-step=a]").focus(); return true })
        page.press("Alt+ArrowDown")
        // a form of the same name in a container of the page
        page.locator("input[name=note]").nth(1).fill("Inside")
        page.locator("input[name=note]").nth(0).fill("Call them")
        page.evaluate(() => { held[0](true); return true })
        page.waitFor(() => loads.length === 1)
        page.evaluate(() => { load(["b", "a", "c", "d"]); window.since = Date.now(); return true })
        page.waitFor(() => Date.now() - since > 1300)
        assert.deepEqual(page.evaluate(() => [asked, document.activeElement.name]), [["rows"], "note"])

        // sent from the field with the version it was drawn with, while something else loads, and refused: the list takes what the server
        // kept of it, then the page loads though the cursor is there
        page.allowProblems(/Not there/)
        page.evaluate(() => { vm.loading = 1; return true })
        page.press("Enter")
        page.waitFor(() => sent.length === 2)
        page.evaluate(() => { held[1](false); return true })
        page.waitFor(() => asked.length === 2)
        page.evaluate(() => load(["b", "a", "c", "d"]))
        page.waitFor(() => asked.length === 3)
        page.evaluate(() => load(["b", "a", "c", "d"]))
        page.waitFor(() => vm.page === 1 && document.querySelectorAll("input[name=note]").length === 2 && document.activeElement.name === "note")
        assert.deepEqual(page.evaluate(() => [asked, Array.from(document.querySelectorAll("input[name=note]"), (field) => field.value), vm.loading]), [["rows", "rows", "page"], ["Call them", "Inside"], 1])
        page.press("Enter")
        page.waitFor(() => sent.length === 3)
        assert.deepEqual(page.evaluate(() => [1, 2].map((at) => [sent[at].params.version, sent[at].params.note])), [["1", "Call them"], ["4", "Call them"]])
    },
})

feature("a save that shows a page of two levels again keeps the text of its other forms, and a text typed at one record is not put in another's form", {
    expect() {
        const page = lanesPage("levels")
        const notes = () => page.evaluate(() => moqui.screenForms.filter((form) => form.fields).map((form) => form.$attrs.name + ":" + form.fields.note).sort().join(" "))
        const fill = (name, text) => page.locator(`form[name=${name}] input`).last().fill(text)
        const go = (how) => { page.evaluate(() => { window.before = document.querySelector("form[name=Other]"); return true }); how(); page.waitFor(() => { const now = document.querySelector("form[name=Other]"); return !!now && now !== before && !!document.querySelector("[data-lane-step]") }) }
        const visit = (id) => go(() => page.evaluate((at) => { vm.setUrl("/x/Frame/Items?id=" + at); return true }, id))
        page.waitFor(() => document.querySelectorAll("form").length === 4)
        // a container of the page is at another record than the one the page gives it
        page.evaluate(() => { window.before = document.querySelector("form[name=Note]"); vm.activeContainers.Box.load("/x/Box?id=2"); return true })
        page.waitFor(() => !before.isConnected && document.querySelectorAll("form").length === 4)
        page.locator("form[name=Note] input").first().fill("of record 2")
        fill("Above", "up")
        fill("Other", "low")
        page.locator("form[name=Note] input").last().press("Enter")
        page.waitFor(() => sent.length === 1)
        go(() => page.evaluate(() => { held[0]("/x/Frame/Items?id=1"); return true }))
        page.waitFor(() => document.querySelectorAll("form").length === 4)
        assert.equal(notes(), "Above:up Note: Note: Other:low")

        // the page's own record in that container, by a link to it: its text stays
        page.evaluate(() => { window.before = document.querySelector("form[name=Note]"); vm.activeContainers.Box.load("/x/Box?id=1"); return true })
        page.waitFor(() => !before.isConnected && document.querySelectorAll("form").length === 4)
        page.locator("form[name=Note] input").first().fill("of record 1")
        page.locator("form[name=Note] input").last().press("Enter")
        page.waitFor(() => sent.length === 2)
        go(() => page.evaluate(() => { held[1]("/x/Frame/Items?id=1"); return true }))
        page.waitFor(() => document.querySelectorAll("form").length === 4)
        assert.equal(notes(), "Above:up Note: Note:of record 1 Other:low")

        // another record in that container, and another one of the page, then Back
        page.locator("form[name=Note] input").first().fill("of record 1")
        page.evaluate(() => { window.before = document.querySelector("form[name=Note]"); vm.activeContainers.Box.load("/x/Box?id=3"); return true })
        page.waitFor(() => !before.isConnected && document.querySelectorAll("form").length === 4)
        assert.equal(notes(), "Above:up Note: Note: Other:low")
        visit("2")
        fill("Other", "of 2")
        visit("1")
        assert.equal(notes(), "Above: Note: Note: Other:")
    },
})

feature("a form in one dialog with the lanes that is refused is sent again with its text and the present version", {
    expect() {
        const page = lanesPage("dialog")
        page.evaluate(() => { document.querySelector("[data-lane-step=a]").focus(); return true })
        page.press("Alt+ArrowDown")
        page.locator("input[name=note]").fill("Call them")
        page.evaluate(() => { held[0](true); return true })
        page.waitFor(() => loads.length === 1)
        page.evaluate(() => load(["b", "a", "c", "d"]))
        page.allowProblems(/Not there/)
        page.locator("input[name=note]").press("Enter")
        page.waitFor(() => sent.length === 2)
        page.evaluate(() => { document.activeElement.blur(); held[1](false); return true })
        page.waitFor(() => loads.length === 1)
        page.evaluate(() => load(["b", "a", "c", "d"]))
        page.waitFor(() => asked.length === 3 && moqui.screenForms.some((form) => form.fields && form.fields.note === "Call them" && form.$el.isConnected))
        assert.deepEqual(page.evaluate(() => [asked, moqui.screenForms.filter((form) => form.fields && "note" in form.fields).map((form) => form.fields.version)]), [["rows", "rows", "Dialog"], ["3"]])
    },
})

feature("with the lanes as the only view a refused form has the page load once, and keeps its text", {
    expect() {
        const page = lanesPage()
        page.evaluate(() => { Object.assign(vm, { merged: true, only: true }); return true })
        const save = (text, ok) => {
            page.locator("form[name=Note] input").first().fill(text)
            page.press("Enter")
            page.waitFor(() => !!held.length)
            page.evaluate((good) => { document.activeElement.blur(); held.pop()(good); return true }, ok)
        }
        save("", true)
        page.allowProblems(/Not there/)
        save("second", false)
        page.waitFor(() => asked.includes("page"))
        page.evaluate(() => { load(["a", "b", "c", "d"]); window.since = Date.now(); return true })
        page.waitFor(() => Date.now() - since > 500)
        assert.deepEqual(page.evaluate(() => [asked, moqui.screenForms.filter((form) => form.fields && form.fields.version).map((form) => [form.fields.version, form.fields.note])]), [["kept", "page"], [["2", "second"]]])
    },
})

feature("a new step waits for all changes, and one refused is sent again from the list as it is; the view of another list is no other record", {
    expect() {
        const page = lanesPage()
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
        const page = lanesPage()
        page.evaluate(() => { Object.assign(vm, { label: "label", screen: "/apps/x/Arrow?kind=1" }); return true })
        page.waitFor(() => document.querySelectorAll(".m-lanes-arrow").length === 4)
        page.evaluate(() => { const at = drag(document.querySelector("[data-lane-step=b] .m-lane-port"), document.querySelector("[data-lane-step=d]")); at.move(); at.up(); return true })
        page.waitFor(() => document.activeElement.name === "linkLabel")
        page.locator(".m-lanes-linked .m-lanes-edit").click()
        page.waitFor(() => sent.length === 1)
        assert.deepEqual(page.evaluate(() => sent[0]), { path: "/apps/x/Arrow.qvt", params: { kind: "1", version: "1", id: "b", nextId: "c", linkAction: "update" } })
    },
})

feature("a form in an arrow's screen that is refused has the screen again with the present version, and keeps its text", {
    expect() {
        const page = lanesPage()
        page.evaluate(() => { Object.assign(vm, { label: "label", screen: "/x/Edit" }); return true })
        page.waitFor(() => document.querySelectorAll(".m-lanes-arrow").length === 4)
        page.evaluate(() => { const at = drag(document.querySelector("[data-lane-step=b] .m-lane-port"), document.querySelector("[data-lane-step=d]")); at.move(); at.up(); return true })
        page.waitFor(() => document.activeElement.name === "linkLabel")
        page.locator(".m-lanes-linked .m-lanes-edit").click()
        page.waitFor(() => !!document.querySelector("form[name=Edit] input"))
        page.allowProblems(/Not there/)
        page.locator("form[name=Edit] input").fill("Later")
        page.press("Enter")
        page.waitFor(() => sent.length === 1)
        page.evaluate(() => { held[0](false); return true })
        page.waitFor(() => loads.length === 1)
        page.evaluate(() => load(["a", "b", "c", "d"]))
        const edits = () => moqui.screenForms.filter((form) => form.$el.isConnected && form.$attrs.name === "Edit").map((form) => form.fields.version + " " + form.fields.note)
        page.waitFor(() => moqui.screenForms.some((form) => form.$el.isConnected && form.$attrs.name === "Edit" && form.fields.version === "2"))
        assert.deepEqual(page.evaluate(edits), ["2 Later"])
    },
})

feature("a form in a row's dialog that is refused is in the dialog of the same row again, whatever number the row has then", {
    expect() {
        const page = lanesPage()
        page.evaluate(() => { Object.assign(vm, { merged: true, drawn: ["a", "b", "c", "d"] }); document.querySelector("[data-lane-step=a]").focus(); return true })
        page.press("Alt+ArrowDown")
        page.waitFor(() => sent.length === 1)
        page.evaluate(() => { document.querySelector(".drawn button").click(); return true })
        page.waitFor(() => !!document.querySelector("form[name=Edit] input"))
        page.locator("form[name=Edit] input").fill("Of a")
        page.evaluate(() => { held[0](true); return true })
        page.waitFor(() => loads.length === 1)
        page.evaluate(() => load(["b", "a", "c", "d"]))
        page.allowProblems(/Not there/)
        page.locator("form[name=Edit] input").press("Enter")
        page.waitFor(() => sent.length === 2)
        page.evaluate(() => { held[1](false); return true })
        page.waitFor(() => asked.length === 2)
        page.evaluate(() => load(["b", "a", "c", "d"]))
        page.waitFor(() => asked.includes("page"))
        page.evaluate(() => load(["b", "a", "c", "d"]))
        page.waitFor(() => vm.page === 1 && moqui.screenForms.some((form) => form.$el.isConnected && form.$attrs.name === "Edit"))
        assert.deepEqual(page.evaluate(() => moqui.screenForms.filter((form) => form.$el.isConnected && form.$attrs.name === "Edit").map((form) => {
            let at = form
            while (at.$options.name !== "mDynamicDialog") at = at.$parent
            return [at.id, at.url.split("id=")[1], form.fields.note]
        })), [["Edit_1", "a", "Of a"]])
    },
})
