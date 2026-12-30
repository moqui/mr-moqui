/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// A page updated in place after a save (moqui.inPlace in js/WebrootVue.qvt.js, docs/ui/Qvt-Client.md, Pages updated in place): the real
// components with a stand-in for the server. Its screen is an order with a form, lines with a form each, an in-place field, dialogs and
// a panel that loads its own data.
spec({ server: false, timeout: 60 })

const PAGE = `<!doctype html><html><head><link rel="stylesheet" href="/libs/quasar/quasar.prod.css"></head><body><div id="app"><m-subscreens-active></m-subscreens-active></div>
    <script src="/libs/vue/vue.global.prod.js"></script><script src="/libs/quasar/quasar.umd.prod.js"></script>
    <script src="/js/MoquiLib.js"></script><script src="/js/WebrootWatch.js"></script><script src="/js/WebrootVue.qvt.js"></script><script>
    Quasar.QDialog.props.transitionDuration.default=0;
    window.asked=[];window.went=[];window.pageAnswers=0;window.hold=null;window.inPlace=true;
    window.order={name:'First',status:'Open',due:'Monday',held:false,key:1,lines:[['L1','5'],['L2','7'],['L3','9']]};
    const line=(name,label)=>'<m-text-line name="'+name+'" label="'+label+'" v-model="f.fields.'+name+'"></m-text-line>';
    const pages={
        '/apps/Order.qvt':()=>'<h1 id="Title">'+order.name+'</h1><b id="Status">'+order.status+'</b>'+(order.held?'<div id="HeldBox">On hold</div>':'')+
            '<m-form id="Edit" name="Edit" action="/save" :fields-initial="{orderId:\\'O1\\',name:\\''+order.name+'\\',operationKey:\\'k'+(order.key++)+'\\'}" v-slot="f">'+line('name','Name')+'<q-btn type="submit" label="Save"></q-btn></m-form>'+
            '<m-form id="Note" name="Note" action="/note" :fields-initial="{note:\\'\\'}" v-slot="f">'+line('note','Note')+'<q-btn type="submit" label="Add note"></q-btn></m-form>'+
            '<m-editable id="Due" label-value="'+order.due+'" url="/due" widget-type="text-line"></m-editable>'+
            '<div class="tbody">'+order.lines.map(([id,count],at)=>'<div class="tr"><m-form id="Line_'+at+'" name="Line_'+at+'" action="/line" :fields-initial="{lineId:\\''+id+'\\',count:\\''+count+'\\'}" v-slot="f">'+line('count','Count')+'</m-form></div>').join('')+'</div>'+
            (order.held?'':'<m-container-dialog id="HoldDialog" button-text="Put on hold"><m-form id="Hold" name="Hold" action="/hold" v-slot="f"><q-btn type="submit" label="Hold it"></q-btn></m-form></m-container-dialog>')+
            '<m-container-dialog id="WhyDialog" button-text="Why"><p id="Why">'+order.status+'</p></m-container-dialog>'+
            '<m-dynamic-container id="Panel" url="/apps/Panel"></m-dynamic-container>',
        '/apps/Panel.qvt':()=>'<i id="PanelText">'+order.status+'</i>'
    };
    // the form of a line is found again by the line
    const answers={'/save':()=>{order.name=window.body.get('name').trim();return '/apps/Order?orderId=O1';},'/note':()=>'/apps/Order?orderId=O1','/hold':()=>{order.held=true;order.status='Held';order.lines.shift();return '/apps/Order?orderId=O1&_openDialog=WhyDialog';},
        '/due':()=>{order.due='Tuesday, week 2';return null;},'/copy':()=>'/apps/Order?orderId=O2'};
    window.fetch=async(url,init)=>{const at=new URL(url,location.href);init=init||{};
        if(pages[at.pathname]){asked.push(at.pathname.split('/').pop()+at.search);const text=pages[at.pathname]();if(at.pathname==='/apps/Order.qvt'&&hold)await hold;
            if(window.down)throw new TypeError('no network');
            return new Response(text,{headers:Object.assign({'Content-Type':'text/html','X-Moqui-Qvt':'merged-fragment'},inPlace&&at.pathname==='/apps/Order.qvt'?{'X-Moqui-In-Place':'true'}:{})});}
        window.body=init.body instanceof FormData?init.body:new URLSearchParams(init.body||'');asked.push('POST '+at.pathname);
        const to=answers[at.pathname]();
        return new Response(JSON.stringify(to?{screenUrl:to}:{valueText:order.due}),{headers:{'Content-Type':'application/json'}});};
    const app=Vue.createApp({data(){return{appRootPath:'',basePath:'/apps',linkBasePath:'/apps',moquiSessionToken:'t',loading:0,currentPathList:['Order'],extraPathList:[],currentParameters:{orderId:'O1',tab:'lines'},
            bodyParameters:null,navMenuList:[],basePathSize:0,activeSubscreens:[],activeContainers:{},screenContexts:[],navLoad:null,currentLoadRequest:null}},
        computed:{currentSearch(){return moqui.objToSearch(this.currentParameters);},currentPath(){return '/apps/'+this.currentPathList.join('/');},currentLinkUrl(){return this.currentPath+'?'+this.currentSearch;}},
        methods:{getCsrfToken(){},addNotify(){},addContainer(id,vm){this.activeContainers[id]=Vue.markRaw(vm);},removeContainer(id,vm){if(this.activeContainers[id]===vm)delete this.activeContainers[id];},hideContainer(){},reloadContainer(){},
            getLinkPath:(path)=>path,addSubscreen(level){level.pathIndex=this.activeSubscreens.length;level.loadActive();this.activeSubscreens.push(Vue.markRaw(level));},reloadSubscreens(){went.push('page');},setUrl(url){went.push(url);}}});
    app.use(Quasar,{plugins:moqui.qvt.quasarPlugins(Quasar)});app.config.globalProperties.moqui=moqui;
    ['m-form','m-text-line','m-editable','m-dialog','m-container-dialog','m-dynamic-container','m-subscreens-active'].forEach(name=>app.component(name,moqui.qvt.components[name]));
    window.vm=moqui.webrootVue=app.mount('#app');
    window.named=(text)=>Array.from(document.querySelectorAll('button')).find(el=>(el.querySelector('.block')||el).textContent.trim()===text);
    window.input=(form,name)=>document.querySelector('#'+form+' input[name="'+name+'"]')||document.querySelector('#'+form+' input');
    window.type=(form,text)=>{const el=input(form);el.focus();el.value=text;el.dispatchEvent(new Event('input',{bubbles:true}));};
    window.text=(id)=>(document.getElementById(id)||{}).textContent;
    window.idle=()=>vm.loading===0;
    </script></body></html>`

const open = (more) => {
    const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
    page.setContent(PAGE)
    page.waitFor(() => text("PanelText") === "Open")
    page.evaluate(() => { asked.length = 0; document.querySelectorAll("#app *").forEach((el) => { el.mine = true }); return true })
    return page
}
// what is asked of the server until it is quiet, and nothing of the page was made anew but what the save changed
const pressed = (page, label, count) => {
    page.evaluate((label) => { named(label).click(); return true }, label)
    page.waitFor((count) => asked.length >= count && idle(), { arg: count })
}

feature("a save draws what changed in the page that is shown: one request for it, and the rest stays, with what was typed", {
    when() {
        const page = open()
        page.evaluate(() => { type("Note", "half a note"); type("Line_1", "70"); type("Edit", " Second "); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => text("Title") === "Second" && !named("Save").disabled)
        const saved = page.evaluate(() => ({ asked: asked.join(), went: went.join(), note: input("Note").value, line: input("Line_1").value, name: input("Edit").value,
            key: vm.activeSubscreens[0].$el.querySelector("#Edit") && moqui.watch.forms().find((form) => form.$attrs.id === "Edit").fields.operationKey,
            made: Array.from(document.querySelectorAll("#app *")).filter((el) => !el.mine && !el.closest(".q-ripple")).map((el) => el.id || el.className || el.tagName).join() }))
        // again at once
        page.evaluate(() => { asked.length = 0; type("Edit", "Third"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => text("Title") === "Third")
        return { saved, third: page.evaluate(() => ({ note: input("Note").value, name: input("Edit").value })) }
    },
    then({ saved, third }) {
        saved.asked == "POST /save,Order.qvt?orderId=O1&tab=lines,Panel.qvt"
        saved.went == ""
        saved.note == "half a note" && saved.line == "70"
        // what the server made of it, and its next key
        saved.name == "Second"
        saved.key == "k2"
        // the panel loaded its own again
        saved.made == "Panel,PanelText"
        third == { note: "half a note", name: "Third" }
    }
})

feature("a dialog closes after its save and the one asked for opens; what was typed in a row stays with its record; an entry form is empty again", {
    when() {
        const page = open()
        page.evaluate(() => { type("Line_1", "70"); return true })
        page.evaluate(() => { named("Put on hold").click(); return true })
        page.waitFor(() => !!named("Hold it"))
        pressed(page, "Hold it", 3)
        page.waitFor(() => !!document.getElementById("Why"))
        const held = page.evaluate(() => ({ box: text("HeldBox"), status: text("Status"), why: text("Why"), dialogs: document.querySelectorAll(".q-dialog").length, panel: text("PanelText"),
            asked: asked.join(), lines: Array.from(document.querySelectorAll(".tbody input")).map((el) => el.value).join(), button: !!named("Put on hold"), url: vm.currentSearch }))
        page.evaluate(() => { vm.activeContainers.WhyDialog.hide(); asked.length = 0; type("Note", "Called"); return true })
        pressed(page, "Add note", 3)
        page.waitFor(() => input("Note").value === "")
        return { held, went: page.evaluate(() => went.join()) }
    },
    then({ held, went }) {
        held.box == "On hold" && held.status == "Held" && held.why == "Held" && held.panel == "Held"
        held.dialogs == 1
        held.asked == "POST /hold,Order.qvt?orderId=O1&tab=lines&_openDialog=WhyDialog,Panel.qvt"
        // L1 went, so L2 is the first line now
        held.lines == "70,9"
        held.button == false
        held.url == "orderId=O1&tab=lines"
        went == ""
    }
})

feature("a field changed in its place shows what the page says after a later save, also when the page was asked for before", {
    when() {
        const page = open()
        page.evaluate(() => { type("Edit", "Second"); window.hold = new Promise((done) => { window.release = done }); named("Save").click(); return true })
        page.waitFor(() => asked.length === 3)
        // answered while the page is on its way, which shows the day before
        page.evaluate(() => { const due = moqui.webrootVue.activeSubscreens[0].$el.querySelector("#Due"); due.click(); return true })
        page.waitFor(() => !!document.querySelector(".q-popup-edit input"))
        page.evaluate(() => { const el = document.querySelector(".q-popup-edit input"); el.value = "Tuesday"; el.dispatchEvent(new Event("input", { bubbles: true })); return true })
        page.evaluate(() => { named("Save"); Array.from(document.querySelectorAll(".q-popup-edit button")).pop().click(); return true })
        page.waitFor(() => asked.includes("POST /due"))
        page.evaluate(() => { const go = window.release; window.hold = null; go(); return true })
        page.waitFor(() => idle() && text("Title") === "Second")
        return page.evaluate(() => ({ due: text("Due"), asked: asked.join() }))
    },
    then({ due, asked }) {
        due == "Tuesday, week 2"
        asked == "POST /save,Order.qvt?orderId=O1&tab=lines,Panel.qvt,POST /due,Order.qvt?orderId=O1&tab=lines,Panel.qvt"
    }
})

feature("another record, and a screen that does not say so, go the way of any save; a page that gets no answer stays, and can be saved again", {
    when() {
        const page = open()
        page.allowProblems(/no network|Could not connect|TypeError/)
        const same = page.evaluate(() => ["/apps/Order?orderId=O1", "/apps/Order", "/apps/Order?orderId=O1&lines=20", "/apps/Order?orderId=O1&tab=", "/apps/Order?orderId=O2", "/apps/Orders?orderId=O1", "/apps/Order?orderId=O1&tab=money"]
            .map((url) => { const found = moqui.inPlace.same(vm, vm.currentLinkUrl, url); return found ? moqui.objToSearch(found) : "no" }).join())
        page.evaluate(() => { window.down = true; type("Note", "half a note"); type("Edit", "Second"); return true })
        pressed(page, "Save", 2)
        page.waitFor(() => !named("Save").disabled)
        const down = page.evaluate(() => ({ title: text("Title"), note: input("Note").value, went: went.join() }))
        page.evaluate(() => { window.down = false; window.inPlace = false; vm.activeSubscreens[0].searchUsed = null; vm.activeSubscreens[0].loadActive(); return true })
        page.waitFor(() => idle() && text("Title") === "Second")
        page.evaluate(() => { type("Edit", "Third"); named("Save").click(); return true })
        page.waitFor(() => went.length === 1)
        return { same, down, went: page.evaluate(() => went.join()) }
    },
    then({ same, down, went }) {
        // one named with nothing in it is taken away
        same == "orderId=O1&tab=lines,orderId=O1&tab=lines,orderId=O1&tab=lines&lines=20,orderId=O1,no,no,no"
        down == { title: "First", note: "half a note", went: "" }
        went == "/apps/Order?orderId=O1"
    }
})

// the answers say in screenParameters which parameter they take away (an empty one in the response), as the server does
const TAKEN = PAGE.replace("JSON.stringify(to?{screenUrl:to}:{valueText:order.due})", "JSON.stringify({screenUrl:'/apps/Order?orderId=O1',screenParameters:{orderId:'O1',_openDialog:'',[taken]:''},valueText:order.due})")
    .replace("window.asked=[];", "window.asked=[];window.taken='tab';")

feature("a parameter that the answer takes away goes from the page asked for again and from the address, after a form's save and a field's changed in its place; one it does not name stays", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(TAKEN)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        const save = (name, taken) => {
            page.evaluate(({ name, taken }) => { asked.length = 0; window.taken = taken; vm.currentParameters = { orderId: "O1", tab: "lines", asOf: "2026-01-01" }; type("Note", "half a note"); type("Edit", name); named("Save").click(); return true }, { name, taken })
            page.waitFor((name) => text("Title") === name && idle(), { arg: name })
            return page.evaluate(() => [asked.find((one) => one.startsWith("Order")), vm.currentSearch, input("Note").value, went.length].join())
        }
        const form = [save("Second", "asOf"), save("Third", "tab")]
        page.evaluate(() => { asked.length = 0; window.taken = "asOf"; vm.currentParameters = { orderId: "O1", tab: "lines", asOf: "2026-01-01" }; document.querySelector("#Due").click(); return true })
        page.waitFor(() => !!document.querySelector(".q-popup-edit input"))
        page.evaluate(() => { const el = document.querySelector(".q-popup-edit input"); el.value = "Tuesday"; el.dispatchEvent(new Event("input", { bubbles: true })); return true })
        page.evaluate(() => { Array.from(document.querySelectorAll(".q-popup-edit button")).pop().click(); return true })
        page.waitFor(() => asked.some((one) => one.startsWith("Order")) && idle())
        return { form, field: page.evaluate(() => [asked.find((one) => one.startsWith("Order")), vm.currentSearch, went.length].join()),
            // the peek pane is told in the same way
            url: page.evaluate(() => [moqui.inPlace.asked({ screenUrl: "/apps/Task?id=T1", screenParameters: { id: "T1", asOf: "", _openDialog: "" } }), moqui.inPlace.asked({ screenUrl: "/apps/Task" }), moqui.inPlace.asked({ screenParameters: { asOf: "" } }), moqui.inPlace.asked(null)].join("|")) }
    },
    then({ form, field, url }) {
        form == ["Order.qvt?orderId=O1&tab=lines,orderId=O1&tab=lines,half a note,0", "Order.qvt?orderId=O1&asOf=2026-01-01,orderId=O1&asOf=2026-01-01,half a note,0"]
        field == "Order.qvt?orderId=O1&tab=lines,orderId=O1&tab=lines,0"
        url == "/apps/Task?id=T1&asOf=|/apps/Task||"
    }
})

// a page that shows a link once, after the save that made it
const ONCE = PAGE.replace("return '/apps/Order?orderId=O1';},'/note'", "return '/apps/Order?orderId=O1';},'/link':()=>{order.link='https://x.test/secret';return '/apps/Order?orderId=O1';},'/note'")
    .replace("window.asked=[];", "window.asked=[];window.marked=true;window.once=()=>{const link=order.link;order.link=null;return link?'<div'+(marked?' class=\"m-shown-once\"':'')+'><pre id=\"Link\">'+link+'</pre><q-btn icon=\"content_copy\"></q-btn><input type=\"number\" readonly value=\"12.5\"></div>':'';};")
    .replace("'/apps/Order.qvt':()=>'<h1", "'/apps/Order.qvt':()=>once()+'<m-form id=\"MakeLink\" name=\"MakeLink\" action=\"/link\" v-slot=\"f\"><q-btn type=\"submit\" label=\"Make a link\"></q-btn></m-form><h1")
    // the server says so of that answer alone, as it does of the first after a link whose parameters are kept (menuData)
    .replace("const text=pages[at.pathname]();", "const gives=!!order.link;const text=pages[at.pathname]();")
    .replace("?{'X-Moqui-In-Place':'true'}:{})", "?{'X-Moqui-In-Place':'true','X-Moqui-Watch':gives?'once':'1'}:{})")
    .replace("'m-form',", "'m-watch-layer','m-form',").replace('<m-subscreens-active></m-subscreens-active></div>', '<m-subscreens-active></m-subscreens-active><m-watch-layer></m-watch-layer></div>')
const oncePage = () => {
    const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
    page.setContent(ONCE)
    page.waitFor(() => text("PanelText") === "Open" && idle())
    page.evaluate(() => { asked.length = 0; window.gates = []; window.offered = () => [Array.from(document.querySelectorAll('[data-watch="once"]')).map((el) => el.textContent).join(), text("Title"), text("Link") || ""]; return true })
    return page
}
const orders = (page, count) => page.waitFor((count) => asked.filter((one) => one.startsWith("Order")).length === count, { arg: count })
// a save whose page is held on its way until its gate opens
const gated = (page, label, count) => {
    page.evaluate((label) => { window.hold = new Promise((done) => gates.push(done)); named(label).click(); return true }, label)
    orders(page, count)
}
const gate = (page, at) => page.evaluate((at) => { gates[at](); return new Promise((done) => setTimeout(() => done(text("Link") || ""), 60)) }, at)

feature("what the page shows only once is drawn though another save crossed it, and offered to be copied as the page of now takes it away; the user's own next save does that without a word", {
    when() {
        const out = {}
        const settled = (page) => { page.waitFor(() => idle() && !text("Link") && text("Title") === "Second" && !!document.querySelector('[data-watch="once"]')); return page.evaluate(() => offered().concat(named("Save").disabled, went.length)) }
        // answered without the page, which is asked for again
        const told = oncePage()
        gated(told, "Make a link", 1)
        told.evaluate(() => { order.name = "Second"; type("Note", "half a note"); moqui.inPlace.saves++; hold = new Promise((done) => gates.push(done)); return true })
        const shown = gate(told, 0)
        orders(told, 2)
        gate(told, 1)
        out.told = [shown].concat(settled(told), told.evaluate(() => input("Note").value))
        // two pages that cross, whichever comes first
        for (const order of [[0, 1], [1, 0]]) {
            const page = oncePage()
            gated(page, "Make a link", 1)
            page.evaluate(() => { type("Edit", "Second"); return true })
            gated(page, "Save", 2)
            const first = gate(page, order[0])
            page.evaluate(() => { hold = new Promise((done) => gates.push(done)); return true })
            const second = gate(page, order[1])
            if (order[0]) gate(page, 2)
            out["crossed" + order[0]] = [first, second].concat(settled(page))
        }
        // a component is told of a change; then the dialog is closed, and what it offered is not offered again
        const page = oncePage()
        pressed(page, "Make a link", 3)
        page.waitFor(() => !!text("Link"))
        page.evaluate(() => { order.name = "Second"; return moqui.inPlace.reload(vm.activeContainers.Panel) })
        out.reload = settled(page)
        page.evaluate(() => { document.querySelector('[data-watch="resolve"]').click(); return true })
        page.waitFor(() => !document.querySelector(".q-dialog"))
        // the user's own save
        page.evaluate(() => { asked.length = 0; return true })
        pressed(page, "Make a link", 3)
        page.waitFor(() => !!text("Link"))
        page.evaluate(() => { asked.length = 0; type("Edit", "Third"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => text("Title") === "Third")
        out.own = page.evaluate(() => new Promise((done) => setTimeout(() => done(offered()), 60)))
        return out
    },
    then({ told, crossed0, crossed1, reload, own }) {
        const link = "https://x.test/secret"
        // the text and what is in a field, without the name of the button's icon
        const copy = link + "\n12.5"
        told == [link, copy, "Second", "", false, 0, "half a note"]
        crossed0 == [link, "", copy, "Second", "", false, 0]
        crossed1 == ["", link, copy, "Second", "", false, 0]
        reload == [copy, "Second", "", false, 0]
        own == ["", "Third", ""]
    }
})

feature("a page with nothing marked as shown only once is drawn as it is now by every answer, though the server says it is not to be asked for again (X-Moqui-Watch: once)", {
    when() {
        const page = oncePage()
        page.evaluate(() => { marked = false; return true })
        pressed(page, "Make a link", 3)
        page.waitFor(() => !!text("Link"))
        page.evaluate(() => { order.name = "Second"; return moqui.inPlace.reload(vm.activeContainers.Panel) })
        page.waitFor(() => text("Title") === "Second" && idle())
        return { shown: page.evaluate(() => offered()) }
    },
    then({ shown }) {
        shown == ["", "Second", ""]
    }
})

// the screen below a parent that shows the record's name over its tabs
const NESTED = PAGE.replaceAll("/apps/Order", "/apps/Rec/Order").replace("currentPathList:['Order']", "currentPathList:['Rec','Order']")
    .replace("const pages={", "const pages={'/apps/Rec.qvt':()=>plainParent?'<!-- Rec --> <div id=\"tabs\"><m-subscreens-tabs></m-subscreens-tabs><m-subscreens-active></m-subscreens-active></div>':'<h2 id=\"Head\">'+order.name+'</h2><m-subscreens-active></m-subscreens-active>',")
    .replace("window.inPlace=true;", "window.inPlace=true;window.parentToo=true;window.plainParent=false;")
    .replace("inPlace&&at.pathname==='/apps/Rec/Order.qvt'", "(at.pathname==='/apps/Rec.qvt'?parentToo:inPlace)")
    .replace("window.vm=moqui", "app.component('m-subscreens-tabs',{template:'<i></i>'});window.vm=moqui")
const nested = (setup) => {
    const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
    page.setContent(setup ? NESTED.replace("window.plainParent=false;", "window.plainParent=false;" + setup) : NESTED)
    page.waitFor(() => text("PanelText") === "Open" && idle())
    page.evaluate(() => { asked.length = 0; went.length = 0; type("Note", "half a note"); type("Edit", "Second"); document.querySelector("#Note").mine = true; return true })
    return page
}
feature("a parent that shows the record is drawn in place with its page, asked for at the same time; one of only tabs is not asked for; one that does not say so loads as before", {
    when() {
        const both = nested()
        both.evaluate(() => { window.hold = new Promise((resolve) => { window.go = resolve }); return true })
        both.evaluate(() => { named("Save").click(); return true })
        both.waitFor(() => asked.length >= 4)
        const together = both.evaluate(() => asked.slice().sort().join())
        both.waitFor(() => text("Head") === "Second")
        const first = both.evaluate(() => text("Title"))
        both.evaluate(() => { hold = null; go(); return true })
        both.waitFor(() => text("Title") === "Second" && idle())
        const drawn = both.evaluate(() => [input("Note").value, !!document.querySelector("#Note").mine, vm.activeSubscreens.length, went.length].join())
        const tabs = nested("plainParent=true;")
        pressed(tabs, "Save", 3)
        tabs.waitFor(() => text("Title") === "Second")
        const alone = tabs.evaluate(() => [asked.slice().sort().join(), !!document.querySelector("#Note").mine].join())
        const silent = nested("parentToo=false;")
        silent.evaluate(() => { named("Save").click(); return true })
        silent.waitFor(() => went.length > 0)
        return { together, first, drawn, alone, silent: silent.evaluate(() => went.length) }
    },
    then({ together, first, drawn, alone, silent }) {
        together == "Order.qvt?orderId=O1&tab=lines,POST /save,Panel.qvt,Rec.qvt?orderId=O1&tab=lines"
        first == "First"
        drawn == "half a note,true,2,0"
        alone == "Order.qvt?orderId=O1&tab=lines,POST /save,Panel.qvt,true"
        silent == 1
    }
})

// the menu data's levels, each with the subscreen it opens with
const LEVELS = [{ name: "apps", path: "/apps", defaultSubscreen: "Home" }, { name: "Rec", path: "/apps/Rec", defaultSubscreen: "Order" }, { name: "Order", path: "/apps/Rec/Order" }]
feature("a save on a record's default tab that is answered with the record's own screen is drawn in place, and so where the app does not offer that tab; from another tab, or where a condition may choose another, it is gone to", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(NESTED.replace("return '/apps/Rec/Order?orderId=O1';},'/note'", "return '/apps/Rec?orderId=O1';},'/note'"))
        page.waitFor(() => text("PanelText") === "Open" && idle())
        const same = page.evaluate((levels) => {
            window.levels = levels
            window.found = (change, urls) => { vm.navMenuList = JSON.parse(JSON.stringify(levels)); change(vm.navMenuList); return urls.map((url) => { const params = moqui.inPlace.samePage(vm, url); return params ? moqui.objToSearch(params) : "no" }).join() }
            const own = "/apps/Rec?orderId=O1"
            return { plain: found(() => {}, [own, own + "&tab=", "/apps/Rec/Order?orderId=O1", "/apps/Rec?orderId=O2", "/apps?orderId=O1", "/apps/Other?orderId=O1"]),
                over: found((menu) => { menu[0].defaultSubscreen = "Rec" }, ["/apps?orderId=O1"]),
                conditional: found((menu) => { menu[1].defaultConditional = true }, [own, own + "&tab=lines&_openDialog=Why", own + "&tab=lines&more=1"]),
                another: found((menu) => { menu[1].defaultSubscreen = "Files" }, [own]), extra: found((menu) => { menu[2].path += "/7" }, [own]), none: found((menu) => { menu.length = 0 }, [own]) }
        }, LEVELS)
        page.evaluate(() => { found(() => {}, []); asked.length = 0; type("Note", "half a note"); type("Edit", "Second"); return true })
        pressed(page, "Save", 4)
        page.waitFor(() => text("Title") === "Second" && text("Head") === "Second")
        const drawn = page.evaluate(() => [input("Note").value, went.join(), asked.slice().sort().join()].join("|"))
        page.evaluate(() => { found((menu) => { menu[1].defaultSubscreen = "Files" }, []); type("Edit", "Third"); named("Save").click(); return true })
        page.waitFor(() => went.length > 0)
        // the order's own screen has no place for its default tab
        const bare = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        bare.setContent(PAGE.replace("currentPathList:['Order']", "currentPathList:['Order','Lines']"))
        bare.waitFor(() => text("PanelText") === "Open" && idle())
        bare.evaluate(() => { asked.length = 0; vm.navMenuList = [{ name: "Order", path: "/apps/Order", defaultSubscreen: "Lines" }, { name: "Lines", path: "/apps/Order/Lines" }]; type("Note", "half a note"); type("Edit", "Second"); return true })
        pressed(bare, "Save", 3)
        bare.waitFor(() => text("Title") === "Second" || went.length > 0)
        return { same, drawn, another: page.evaluate(() => went.join()), bare: bare.evaluate(() => [input("Note").value, went.join(), asked.filter((one) => one.startsWith("Order")).length].join("|")) }
    },
    then({ same, drawn, another, bare }) {
        same == { plain: "orderId=O1&tab=lines,orderId=O1,orderId=O1&tab=lines,no,no,no", over: "orderId=O1&tab=lines", conditional: "no,orderId=O1&tab=lines&_openDialog=Why,no", another: "no", extra: "no", none: "no" }
        drawn == "half a note||Order.qvt?orderId=O1&tab=lines,POST /save,Panel.qvt,Rec.qvt?orderId=O1&tab=lines"
        another == "/apps/Rec?orderId=O1"
        bare == "half a note||1"
    }
})

// with a read-only form that has no transition, a drop-down whose options depend on another field, and a container at an address of the record
const DEPENDS = PAGE.replace("'<m-dynamic-container id=\"Panel\"", `'<m-form-link id="Info" action="/apps/Order" :fields-initial="{status:\\''+order.status+'\\',find:\\'\\'}" v-slot="f">'+line('status','Status')+line('find','Find')+'</m-form-link>'+
            '<m-form id="Place" name="Place" action="/place" :fields-initial="{area:\\''+area+'\\',spot:\\''+spot+'\\',way:null,phone:\\''+phone+'\\'}" v-slot="f">'+line('area','Area')+
                '<m-text-line name="phone" id="Phone" label="Phone" mask="(###) ###-####" v-model="f.fields.phone"></m-text-line>'+
                '<m-drop-down name="way" id="Way" label="Way" v-model="f.fields.way" :fields="f.fields" :options="[{value:\\'air\\',label:\\'By air\\'},{value:\\'sea\\',label:\\'By sea\\'}]"></m-drop-down>'+
                '<m-drop-down name="spot" id="Spot" allow-empty label="Spot" v-model="f.fields.spot" :fields="f.fields" :options="[{value:\\''+spot+'\\',label:\\'Spot '+spot+'\\'}]" options-url="/spots" :depends-on="{area:\\'area\\'}"></m-drop-down></m-form>'+
            '<m-form id="Yard" name="Yard" action="/yard" :fields-initial="{gate:'+(gate?'\\''+gate+'\\'':null)+',dock:null}" v-slot="f">'+['gate','dock'].map((name)=>'<m-drop-down name="'+name+'" id="'+name+'" allow-empty label="'+name+'" v-model="f.fields.'+name+'" :fields="f.fields" :options="['+(gate?'{value:\\''+gate+'\\',label:\\'Gate '+gate+'\\'}':'')+']" options-url="/gates" server-search></m-drop-down>').join('')+'</m-form>'+
            '<m-dynamic-container id="Area" url="/apps/Area?area='+area+'"></m-dynamic-container>'+'<m-dynamic-container id="Panel"`)
    .replace("window.asked=[];", "window.asked=[];window.area='A';window.spot='a1';window.gate='g1';window.phone='8015551237';")
    .replace("'/apps/Panel.qvt':", "'/apps/Area.qvt':()=>'<i id=\"AreaText\">Area '+new URL(asked[asked.length-1],'http://x/').searchParams.get('area')+'</i>','/apps/Panel.qvt':")
    .replace("'/save':()=>{", "'/save':()=>{area='B';spot='b2';gate='';phone='8015551234';order.status='Moved';")
    .replace("window.body=init.body instanceof", "if(at.pathname==='/gates')return new Response(JSON.stringify([{value:'g1',label:'Gate g1'},{value:'g2',label:'Gate g2'}]),{headers:{'Content-Type':'application/json'}});if(at.pathname==='/spots'){asked.push('spots');return new Response(JSON.stringify(area==='B'?[{value:'b1',label:'Spot b1'},{value:'b2',label:'Spot b2'}]:[{value:'a1',label:'Spot a1'}]),{headers:{'Content-Type':'application/json'}});}window.body=init.body instanceof")
    .replace("['m-form',", "['m-form','m-form-link','m-drop-down',")
feature("what is stored comes to a form without a transition too, with what is typed in it kept; a field another depends on neither clears it nor has its options asked for over those of the page; no option of a value that is gone stays, but the one the user chose; a masked text is not taken for a change; a container goes to the record's new address", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(DEPENDS)
        page.waitFor(() => text("AreaText") === "Area A" && idle())
        page.locator("#dock").click()
        page.waitFor(() => !!Array.from(document.querySelectorAll(".q-menu .q-item")).find((el) => el.textContent.includes("Gate g2")))
        page.evaluate(() => { Array.from(document.querySelectorAll(".q-menu .q-item")).find((el) => el.textContent.includes("Gate g2")).click(); return true })
        page.waitFor(() => !document.querySelector(".q-menu"))
        page.evaluate(() => { const el = document.querySelector('#Info input[name="find"]'); el.value = "what I look for"; el.dispatchEvent(new Event("input", { bubbles: true })); named("Save").click(); return true })
        page.waitFor(() => text("AreaText") === "Area B" && idle())
        page.evaluate(() => new Promise((resolve) => setTimeout(() => resolve(true), 60)))
        return page.evaluate(() => {
            const options = {}
            const look = (node) => { if (!node) return; if (node.component) { const { proxy, type } = node.component; if (type.name === "mDropDown") options[proxy.name] = proxy.curOptions.map((option) => option.value).join(); look(node.component.subTree) }
                else if (Array.isArray(node.children)) node.children.forEach(look) }
            look(vm.$.subTree)
            const place = moqui.watch.forms().find((form) => form.$attrs.id === "Place")
            return { status: document.querySelector('#Info input[name="status"]').value, find: document.querySelector('#Info input[name="find"]').value,
                place: place.fields.area + place.fields.spot + place.fields.way, phone: [place.fields.phone, document.querySelector("#Phone").value, moqui.watch.typedNames(place).join()].join("|"), shown: document.querySelector("#Place").innerText.includes("Spot b2"),
                options, asks: asked.filter((one) => one === "spots").length, dock: document.querySelector("#Yard").innerText.includes("Gate g2") }
        })
    },
    then({ status, find, place, phone, shown, options, asks, dock }) {
        status == "Moved" && find == "what I look for"
        // the first option, which it had before too
        place == "Bb2air" && shown == true
        // a masked text is what is stored, not as it is shown
        phone == "8015551234|(801) 555-1234|"
        options == { way: "air,sea", spot: "b2", gate: "", dock: "g2" }
        asks == 0
        dock == true
    }
})

// a form that adds a page of a space, whose pages are fetched for the space, and one that adds to a list, of which there is none yet
const ADDS = PAGE.replace("'<m-dynamic-container id=\"Panel\"", `'<m-form id="Add" name="Add" action="/note" :fields-initial="{space:null,page:null}" v-slot="f">'+
                '<m-drop-down name="space" id="space" label="Space" v-model="f.fields.space" :fields="f.fields" :options="[{value:\\'S1\\',label:\\'One\\'},{value:\\'S2\\',label:\\'Two\\'}]"></m-drop-down>'+
                '<m-drop-down name="page" id="page" label="Page" v-model="f.fields.page" :fields="f.fields" :options="[]" options-url="/pages" options-load-init :depends-on="{space:\\'space\\'}"></m-drop-down><q-btn type="submit" label="Add page"></q-btn></m-form>'+
            '<m-form id="Number" name="Number" action="/number" :fields-initial="{list:null}" v-slot="f"><m-drop-down name="list" id="list" label="List" v-model="f.fields.list" :fields="f.fields" :options="['+lists.map((one)=>'{value:\\''+one+'\\',label:\\'List '+one+'\\'}').join()+']"></m-drop-down></m-form>'+
            '<m-dynamic-container id="Panel"`)
    .replace("window.asked=[];", "window.asked=[];window.lists=[];")
    .replace("'/save':()=>{", "'/save':()=>{lists=['L1','L2'];")
    .replace("window.body=init.body instanceof", "if(at.pathname==='/pages'){const space=new URLSearchParams(init.body).get('space')||(init.body.get&&init.body.get('space'));return new Response(JSON.stringify([{value:space+'a',label:'Page a'},{value:space+'b',label:'Page b'}]),{headers:{'Content-Type':'application/json'}});}window.body=init.body instanceof")
    .replace("['m-form',", "['m-form','m-drop-down',")
feature("after a save in place a form that adds has the first option again, also of those that were fetched, and so has a drop-down that gets its first options with the page", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(ADDS)
        const has = (page_) => page.waitFor((page_) => { const { fields } = moqui.watch.forms().find((form) => form.$attrs.id === "Add"); return idle() && fields.page === page_ && !named("Add page").disabled }, { arg: page_ })
        const fields = () => page.evaluate(() => Object.fromEntries(["Add", "Number"].map((id) => { const form = moqui.watch.forms().find((one) => one.$attrs.id === id); return [id, JSON.stringify(form.fields) + moqui.watch.typedNames(form).join()] })))
        page.waitFor(() => text("PanelText") === "Open")
        has("S1a")
        const first = fields()
        // a page the user chose
        page.evaluate(() => { moqui.watch.forms().find((form) => form.$attrs.id === "Add").fields.page = "S1b"; return true })
        page.evaluate(() => { asked.length = 0; return true })
        pressed(page, "Add page", 3)
        has("S1a")
        const again = fields()
        page.evaluate(() => { asked.length = 0; type("Edit", "Second"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => text("Title") === "Second")
        has("S1a")
        return { first, again, saved: fields() }
    },
    then({ first, again, saved }) {
        first == { Add: '{"space":"S1","page":"S1a"}', Number: '{"list":null}' }
        again == first
        saved == { Add: '{"space":"S1","page":"S1a"}', Number: '{"list":"L1"}' }
    }
})

// a list that is one form (transition on the form-list), its rows by number, and a form whose record has a version only while it is open
const MULTI = PAGE.replace("'<div class=\"tbody\">'+order.lines", `'<m-form id="Stamp" name="Stamp" action="/stamp" :fields-initial="{orderId:\\'O1\\''+(order.held?'':',lastUpdatedStamp:\\'5\\'')+'}" v-slot="f">'+line('orderId','Order')+'</m-form>'+
            '<m-form id="All" name="All" action="/all" :fields-initial="{_isMulti:\\'true\\''+order.lines.map(([id,count],at)=>',lineId_'+at+':\\''+id+'\\',count_'+at+':\\''+count+'\\'').join('')+'}" v-slot="f"><div class="tbody">'+
                order.lines.map(([id,count],at)=>'<div class="tr">'+line('count_'+at,'Count '+at)+'</div>').join('')+'</div><q-btn type="submit" label="Save all"></q-btn></m-form>'+
            '<div class="tbody">'+order.lines`)
    .replace("const answers={", "const answers={'/all':()=>{window.sent=Object.fromEntries(window.body.entries());return '/apps/Order?orderId=O1';},")
feature("a row that left a list is not posted by a later save, nor a field its form no longer has; what was typed goes with its row, and what was typed in the row that left can be copied", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(MULTI)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        const form = (id) => page.evaluate((id) => { const { fields } = moqui.watch.forms().find((form) => form.$attrs.id === id); return Object.keys(fields).sort().map((name) => name + "=" + fields[name]).join() }, id)
        const typeCount = (at, value) => page.evaluate(([at, value]) => { const el = document.querySelector('#All input[name="count_' + at + '"]'); el.focus(); el.value = value; el.dispatchEvent(new Event("input", { bubbles: true })); return true }, [at, value])
        // the first line goes (its hold answers so), what was typed is of the first and the third
        typeCount(0, "50")
        typeCount(2, "90")
        page.evaluate(() => { named("Put on hold").click(); return true })
        page.waitFor(() => !!named("Hold it"))
        pressed(page, "Hold it", 3)
        page.waitFor(() => text("HeldBox") === "On hold" && document.querySelectorAll('#All input[name^="count_"]').length === 2)
        page.evaluate(() => new Promise((resolve) => setTimeout(() => resolve(true), 60)))
        const [all, stamp] = [form("All"), form("Stamp")]
        const waits = page.evaluate(() => moqui.watch.kept.map((item) => item.mineText).join())
        pressed(page, "Save all", 5)
        return { all, stamp, waits, sent: page.evaluate(() => Object.keys(sent).filter((name) => /_\d$/.test(name)).sort().map((name) => name + "=" + sent[name]).join()) }
    },
    then({ all, stamp, waits, sent }) {
        all == "_isMulti=true,count_0=7,count_1=90,lineId_0=L2,lineId_1=L3"
        stamp == "orderId=O1"
        waits == "50"
        sent == "count_0=7,count_1=90,lineId_0=L2,lineId_1=L3"
    }
})

// rows with a form each, which post what a save changes: a hash, a revision, when it was changed; and show how long ago that was, and a count
const ROWS = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[['R1',4],['R2',4],['R3',4],['',7],['',7]];window.turn=1;window.keyed='';")
    .replace("'<div class=\"tbody\">'+order.lines", `'<div class="tbody"'+(keyed?' data-key-fields="orderId rowId"':'')+'>'+rows.map(([id,left],at)=>'<m-form id="Row_'+at+'" name="Row_'+at+'" action="/note" :fields-initial="{orderId:\\'O1\\',rowId:\\''+id+'\\',hash:\\'h'+turn+'\\',expectedRevision:\\''+turn+'\\',lastChangeDate:\\'179'+turn+'\\',whenText:\\''+turn+' min ago\\',whenText_display:\\''+turn+' min ago\\',left:\\''+left+'\\',left_display:\\''+left+'\\',note:\\'\\'}" v-slot="f">'+line('note','Note')+'</m-form>').join('')+'</div>'+
            '<div class="tbody">'+order.lines`)
feature("what is typed in a row of a list that names its key fields stays with its record though a save changes its hash, its revision and how long ago it was; without them, and in another record or one of two alike, it is not put, but can be copied", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(ROWS)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        // the first row goes; the third has another count; the last two are the same but for their place. Then the only row is another
        // record at its place
        const saved = (name, change) => {
            page.evaluate(() => { asked.length = 0; rows.forEach((one, at) => type("Row_" + at, "of " + (one[0] || "none"))); type("Edit", "x"); return true })
            page.evaluate(change)
            page.evaluate((name) => { turn++; type("Edit", name); return true }, name)
            pressed(page, "Save", 3)
            page.waitFor((name) => text("Title") === name, { arg: name })
            return page.evaluate(() => new Promise((done) => setTimeout(() => done([rows.map((one, at) => one[0] + "=" + input("Row_" + at).value).join(), moqui.watch.kept.map((item) => item.mineText).join()]), 60)))
        }
        // the page as it is with other rows; keyed: the server says which are the key fields of a row
        const shown = (name, of, keyed) => {
            page.evaluate(([name, of, keyed]) => { moqui.watch.kept = []; Object.assign(window, { rows: of, keyed }); order.name = name; return moqui.inPlace.reload(vm.activeContainers.Panel) }, [name, of, keyed])
            page.waitFor((name) => text("Title") === name && idle(), { arg: name })
        }
        const first = saved("Second", () => { rows.shift(); rows[1][1] = 3; return true })
        shown("Third", [["R2", 4]], false)
        const other = saved("Fourth", () => { rows[0] = ["R9", 4]; return true })
        shown("Fifth", [["R1", 4], ["R2", 4], ["", 5]], true)
        const keyed = saved("Sixth", () => { rows = [["R7", 4], ["R2", 1], ["", 6]]; return true })
        return { first, other, keyed }
    },
    then({ first, other, keyed }) {
        keyed == ["R7=,R2=of R2,=", "of R1,of none"]
        // another hash and no key fields: they may be other records
        first == ["R2=,R3=,=,=", "of R1,of R2,of R3,of none,of none"]
        other == ["R9=", "of R2"]
    }
})

// rows as they are given, the names in ctl with a control, each a form of its own (Row_0) and again all in one form (All)
const GIVEN = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[];window.ctl=['note'];window.links=[];window.keyed='';window.first=(one)=>JSON.stringify(one).replace(/\"/g,'&quot;');")
    .replace("'<div class=\"tbody\">'+order.lines", `'<div'+(keyed?' data-key-fields="'+keyed+'"':'')+'>'+rows.map((one,at)=>'<m-form id="Row_'+at+'" name="Row_'+at+'" action="/note" :fields-initial="'+first(Object.assign({note:''},one))+'" v-slot="f">'+ctl.map((n)=>line(n,n)).join('')+
            (links.length?'<form class="m-link-form">'+links.map((n)=>'<input type="hidden" name="'+n+'" value="'+one[n]+'">').join('')+'</form>':'')+'</m-form>').join('')+
            '<m-form id="All" name="All" action="/note" :fields-initial="'+first(Object.assign({_isMulti:'true'},...rows.map((one,at)=>Object.fromEntries(Object.entries(Object.assign({note:''},one)).map(([k,v])=>[k+'_'+at,v])))))+'" v-slot="f">'+rows.map((one,at)=>ctl.map((n)=>line(n+'_'+at,n)).join('')).join('')+'</m-form></div>'+
            '<div class="tbody">'+order.lines`)
// what was typed in the rows that were (its place there), by the rows that are now, and what is offered: [was, now, in, offered, key fields, names with a control, names in the
// form of a link in the row]
const ROW_CASES = {
    "another record that differs in its revision alone": [[{ postId: "P1", revision: "5" }], [{ postId: "P1", revision: "6" }], "-", "0"],
    "another that differs in its hash alone": [[{ repo: "R", commitHash: "a" }], [{ repo: "R", commitHash: "b" }], "-", "0"],
    "two rows of two hashes in the other order": [[{ repo: "R", commitHash: "a" }, { repo: "R", commitHash: "b" }], [{ repo: "R", commitHash: "b" }, { repo: "R", commitHash: "a" }], "1,0", ""],
    "a new row like it before it": [[{ orderId: "O1", productId: "A", lineRevision: "1" }], [{ orderId: "O1", productId: "A", lineRevision: "9" }, { orderId: "O1", productId: "A", lineRevision: "2" }], "-,-", "0"],
    "a new row that is the same but for its place": [[{ orderId: "O1", productId: "A" }], [{ orderId: "O1", productId: "A" }, { orderId: "O1", productId: "A" }], "-,-", "0"],
    "a row without its id, then a record that has one": [[{ orderId: "O1", lineId: "" }], [{ orderId: "O1", lineId: "L7" }], "-", "0"],
    "the row to add with, after a record was added": [[{ itemId: "I1" }, { itemId: "" }], [{ itemId: "I1" }, { itemId: "I2" }, { itemId: "" }], "0,-,1", ""],
    "a record's row that went, before the row to add with": [[{ itemId: "I1" }, { itemId: "" }], [{ itemId: "" }], "1", "0"],
    "another value than the row had": [[{ orderId: "O1" }], [{ orderId: "O1", lineId: "L7" }], "-", "0"],
    "a key that the user sees in a control": [[{ orderId: "O1", code: "X" }], [{ orderId: "O1", code: "Y" }], "-", "0", "code", ["note", "code"]],
    "the same, in two rows": [[{ orderId: "O1", code: "X" }], [{ orderId: "O1", code: "X" }, { orderId: "O1", code: "X" }], "-,-", "0", "code", ["note", "code"]],
    "the same record by its key fields, with another hash and at another place": [[{ lineId: "L1", hash: "a" }], [{ lineId: "L2", hash: "b" }, { lineId: "L1", hash: "b" }], "-,0", "", "lineId"],
    "the same where a link of the row (Remove) posts them in a form of its own": [[{ lineId: "L1", hash: "a" }], [{ lineId: "L2", hash: "b" }, { lineId: "L1", hash: "b" }], "-,0", "", "lineId", ["note"], ["lineId", "hash"]],
    "two rows with those key fields": [[{ lineId: "L1", hash: "a" }], [{ lineId: "L1", hash: "b" }, { lineId: "L1", hash: "c" }], "-,-", "0", "lineId"]
}
feature("what is typed in a row goes back by itself only into the one row that is known to be the same record, in a form for each row and in one for the whole list; else it is offered to be copied", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(GIVEN)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        return page.evaluate(async (cases) => {
            const wrong = []
            let turn = 0
            const drawn = async () => { const name = "Turn " + ++turn; order.name = name; moqui.inPlace.reload(vm.activeContainers.Panel); while (text("Title") !== name || !idle()) await new Promise((done) => setTimeout(done, 5)); await new Promise((done) => setTimeout(done, 20)) }
            const input = (kind, at) => document.querySelector(kind === "each" ? "#Row_" + at + ' input[name="note"]' : '#All input[name="note_' + at + '"]')
            for (const [name, [was, now, into, offered, key, controls, posted]] of Object.entries(cases)) for (const kind of ["each", "all"]) {
                Object.assign(window, { rows: was, keyed: key || "", ctl: controls || ["note"], links: posted || [] })
                await drawn()
                moqui.watch.kept = []
                was.forEach((row, at) => { const el = input(kind, at); el.focus(); el.value = String(at); el.dispatchEvent(new Event("input", { bubbles: true })) })
                rows = now
                await drawn()
                const found = [now.map((row, at) => input(kind, at).value || "-").join(), moqui.watch.kept.map((item) => item.mineText).join(), moqui.watch.state.conflicts.length].join(" | ")
                if (found !== [into, offered, 0].join(" | ")) wrong.push(name + ", " + kind + ": " + found)
            }
            return { wrong, turn }
        }, ROW_CASES)
    },
    then({ wrong, turn }) {
        wrong == []
        turn == 56
    }
})

// rows with a dialog that loads a screen, at the addresses given
const DIALOGS = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[];window.keyed='';")
    .replace("'<div class=\"tbody\">'+order.lines", `'<div'+(keyed?' data-key-fields="'+keyed+'"':'')+'>'+rows.map((one,at)=>'<m-dynamic-dialog id="EditRow_'+at+'" url="/apps/Row?'+one.replace(/&/g,'&amp;')+'" button-text="Edit"></m-dynamic-dialog>').join('')+'</div>'+
            '<div class="tbody">'+order.lines`)
    .replace("const pages={", `const pages={'/apps/Row.qvt':()=>'<m-form id="RowEdit" name="RowEdit" action="/note" :fields-initial="{note:\\'\\'}" v-slot="f">'+line('note','Note')+'</m-form>',`)
    .replace("'m-dynamic-container','m-subscreens-active'", "'m-dynamic-container','m-dynamic-dialog','m-subscreens-active'")
// the rows that were, with text typed in the dialog of one, and the rows of the page that takes its place: the row whose dialog is open with it, or none
const DIALOG_CASES = {
    "the same address at another place": [["postId=P1&revision=5", "postId=P2&revision=5"], 0, ["postId=P0&revision=5", "postId=P1&revision=5"], 1],
    "another revision, which may be another record": [["postId=P1&revision=5"], 0, ["postId=P1&revision=6"], "none"],
    "another hash of a row whose key fields are in it": [["postId=P1&hash=a"], 0, ["postId=P2&hash=b", "postId=P1&hash=b"], 1, "postId"],
    "a key field that is not in it": [["postId=P1&hash=a"], 0, ["postId=P1&hash=b"], "none", "postId lineId"],
    "a revision that is a key field": [["postId=P1&revision=5"], 0, ["postId=P1&revision=6"], "none", "postId revision"],
    "two alike in the page that comes": [["postId=P1&hash=a"], 0, ["postId=P1&hash=b", "postId=P1&hash=c"], "none", "postId"],
    "two alike in the page that goes": [["postId=P1", "postId=P1"], 1, ["postId=P1"], "none"]
}
feature("what is typed in a dialog of a row goes back by itself, in the dialog open again, only where that is known to be of the same record; else it is offered to be copied", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(DIALOGS)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        return page.evaluate(async (cases) => {
            const wrong = []
            const wait = (ms) => new Promise((done) => setTimeout(done, ms))
            const until = async (fn) => { for (let turn = 0; turn < 300 && !fn(); turn++) await wait(5); return fn() }
            const level = vm.activeSubscreens[0]
            const note = () => document.querySelector('form#RowEdit input[name="note"], #RowEdit input[name="note"]')
            // the page made anew, not in place
            const load = async (of, key) => { Object.assign(window, { rows: of, keyed: key || "" }); level.searchUsed = null; const was = level.useKey; level.loadActive(); await until(() => level.useKey !== was && idle()); await wait(30) }
            window.inPlace = false
            for (const [name, [was, at, now, into, key]] of Object.entries(cases)) {
                await load(was, key)
                moqui.watch.kept = []
                const dialog = vm.activeContainers["EditRow_" + at]
                dialog.isShown = true
                if (!await until(note)) { wrong.push(name + ": no dialog"); continue }
                note().focus(); note().value = "typed"; note().dispatchEvent(new Event("input", { bubbles: true }))
                await wait(10)
                let loads = true
                moqui.watch.keepWhile(() => loads, () => true, [moqui.watch.dialogKey(dialog)])
                await load(now, key)
                await wait(60)
                loads = false
                const open = now.map((row, one) => one).filter((one) => vm.activeContainers["EditRow_" + one].isShown).map((one) => one + (note() && note().value === "typed" ? "" : " without the text")).join() || "none"
                const offered = moqui.watch.kept.map((item) => item.mineText).join()
                if (open !== String(into) || offered !== (into === "none" ? "typed" : "")) wrong.push(name + ": in " + open + ", offered " + offered)
            }
            return { wrong }
        }, DIALOG_CASES)
    },
    then({ wrong }) {
        wrong == []
    }
})

// the record layout: an alert that comes before its body as a hint after it goes, none with an id
const RECORD = PAGE.replace(`'<m-dynamic-container id="Panel" url="/apps/Panel"></m-dynamic-container>'`, `(order.held?'<div class="alert">Held</div>':'')+'<div class="row m-record-body"><div class="m-record-main"><p contenteditable="true"></p><m-dynamic-container id="Panel" url="/apps/Panel"></m-dynamic-container></div></div>'+(order.held?'':'<i>Not held</i>')`)
feature("the body of a record stays, with what is typed in it, when a save puts an alert before it", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(RECORD)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        page.evaluate(() => { window.body0 = document.querySelector(".m-record-body"); document.querySelector("[contenteditable]").textContent = "half a comment"; named("Put on hold").click(); return true })
        page.waitFor(() => !!named("Hold it"))
        pressed(page, "Hold it", 3)
        page.waitFor(() => !!document.querySelector(".alert"))
        return page.evaluate(() => ({ same: document.querySelector(".m-record-body") === body0, typed: document.querySelector("[contenteditable]").textContent, after: document.querySelector(".alert").nextElementSibling === body0 }))
    },
    then({ same, typed, after }) {
        typed == "half a comment"
        same == true
        after == true
    }
})

feature("a component that changed something itself has the page drawn in place (moqui.inPlace.reload) and its dialog closed, not one that the address once opened; loaded where that cannot be", {
    when() {
        const page = open()
        page.evaluate(() => { type("Note", "half a note"); named("Put on hold").click(); return true })
        page.waitFor(() => !!named("Hold it"))
        const inPlace = page.evaluate(() => {
            order.name = "Second"
            vm.currentParameters = { ...vm.currentParameters, _openDialog: "WhyDialog" }
            return moqui.inPlace.reload(moqui.watch.forms().find((form) => form.$attrs.id === "Hold"))
        })
        page.waitFor(() => text("Title") === "Second" && idle() && !document.querySelector(".q-dialog"))
        const drawn = page.evaluate(() => [asked.join(), input("Note").value, went.length].join(" "))
        const loads = page.evaluate(() => { vm.bodyParameters = { find: "x" }; return moqui.inPlace.reload(vm) || went.join() })
        // the root of a page without the shell has no address of its own
        const bare = page.evaluate(() => moqui.inPlace.reload({ $root: { reloadSubscreens() { went.push("bare") } } }) || went.join())
        return { inPlace, drawn, loads, bare }
    },
    then({ inPlace, drawn, loads, bare }) {
        inPlace == true
        drawn == "Order.qvt?orderId=O1&tab=lines,Panel.qvt half a note 0"
        loads == "page"
        bare == "page,bare"
    }
})

// a list with a board, a calendar and a tree on the page. The server writes the rows of the view it shows (shown); a cell of a card has the
// order's name, which no value of the row tells of. The rows of a view are asked of the page's address, those of the board and the calendar
// that are not on its page of /all, and a move waits for held[n]() while holding.
const VIEWS = PAGE.replace("'<m-dynamic-container id=\"Panel\"", "taskList()+'<m-dynamic-container id=\"Panel\"")
    .replace("window.asked=[];", `window.asked=[];window.shown='board';window.held=[];window.holding=false;window.apart=false;window.rowsUrl='/apps/Order';
    window.tasks=[{id:'T1',name:'One',stage:'todo',at:'2026-12-01 09:00:00'},{id:'T2',name:'Two',stage:'todo',at:'2026-12-02 09:00:00'},{id:'T3',name:'Three',stage:'todo',at:'2026-12-03 09:00:00',far:true}];
    const lit=(value)=>JSON.stringify(value).replace(/"/g,'&quot;');
    const slots=(view)=>tasks.filter((task)=>!task.far).map((task,at)=>'<template v-slot:'+({board:'card',calendar:'card',tree:'tree'})[view]+'_'+at+'="slot"><div class="td"><b class="cell" data-task="'+task.id+'">'+task.name+' of '+order.name+'</b>'+
        '<m-form id="Card_'+at+'" name="Card_'+at+'" action="/note" :fields-initial="{taskId:\\''+task.id+'\\',remark:\\'\\'}" v-slot="f"><m-text-line name="remark" label="Remark" v-model="f.fields.remark"></m-text-line></m-form></div></template>').join('');
    const settings=()=>' :rows="'+lit(tasks.filter((task)=>!task.far))+'" :board="'+lit({groupField:'stage',titleField:'name',keyFields:['id'],transition:'/move',columns:[{value:'todo',label:'To do'},{value:'done',label:'Done'}],allRows:apart,rowsUrl:apart?'/all':null})+
        '" :calendar="'+lit({startField:'at',titleField:'name',keyFields:['id'],transition:'/move',createTransition:'/create',rangeFind:apart,rangeUrl:apart?'/all':null})+'" :tree="'+lit({parentField:'up',keyFields:['id'],columns:[{fields:['name'],label:'Name'}],rollups:[],transition:'/move',parentParameter:'up'})+'"';
    window.taskList=()=>'<m-list-views id="Tasks_views" form-name="Tasks" form-location="/T#T" :views="[&quot;list&quot;,&quot;board&quot;,&quot;calendar&quot;,&quot;tree&quot;]" shown="'+shown+'" chosen="'+shown+'" rows-url="'+rowsUrl+'" rows-form="Tasks" :peek="{url:&quot;/apps/Task&quot;,keyField:&quot;id&quot;}"'+settings()+'>'+
        '<p id="ListText">'+tasks.map((task)=>task.name).join()+'</p>'+(shown==='list'?'':slots(shown))+'</m-list-views>';
    window.taskRows=(view)=>'<m-list-view-rows view="'+view+'"'+settings()+'>'+slots(view)+'</m-list-view-rows>';`)
    .replace("'/apps/Order.qvt':()=>", "'/apps/Order.qvt':()=>/moquiListRows/.test(asked[asked.length-1])?taskRows(asked[asked.length-1].split('Tasks.')[1]):")
    .replace("'/apps/Panel.qvt':", "'/apps/Task.qvt':()=>{const task=tasks.find((one)=>asked[asked.length-1].includes('id='+one.id));return '<i id=\"TaskName\">'+task.name+'</i><m-form id=\"Task\" name=\"Task\" action=\"/task\" :fields-initial=\"{id:\\''+task.id+'\\',name:\\''+task.name+'\\'}\" v-slot=\"f\">'+line('name','Name')+'<q-btn type=\"submit\" label=\"Save task\"></q-btn></m-form>';},'/apps/Panel.qvt':")
    .replace("inPlace&&at.pathname==='/apps/Order.qvt'", "at.pathname!=='/apps/Panel.qvt'")
    .replace("const answers={", "const answers={'/task':()=>{const id=window.body.get('id');tasks.find((one)=>one.id===id).name=window.body.get('name');return '/apps/Task?id='+id;},'/create':()=>{tasks.push({id:'T4',name:window.body.get('name'),stage:'todo',at:'2026-12-04 09:00:00'});return '/apps/Order?orderId=O1';},")
    .replace("const answers={", "const answers={'/move':()=>{const task=tasks.find((one)=>one.id===window.body.get('id'));if(window.body.get('stage'))task.stage=window.body.get('stage');return null;},")
    .replace("window.body=init.body instanceof", "if(at.pathname==='/all'){asked.push('all');return new Response(JSON.stringify(tasks.map(({far,...task})=>task)),{headers:{'Content-Type':'application/json'}});}if(at.pathname==='/move'&&holding)await new Promise((done)=>held.push(done));window.body=init.body instanceof")
    .replace(/\['m-form','m-text-line'.*?\]\.forEach\(/, "Object.keys(moqui.qvt.components).forEach(")
    .replace("window.vm=moqui", `window.board=()=>Array.from(document.querySelectorAll('.m-board-col'),(col)=>col.dataset.value+':'+Array.from(col.querySelectorAll('.m-board-card'),(card)=>card.textContent.trim().replace('Remark','')).join()).join(' ');
    window.list=()=>{let found=null;const look=(node)=>{if(!node||found)return;if(node.component){if(node.component.type.name==='mListViews')found=node.component.proxy;else look(node.component.subTree);}else if(Array.isArray(node.children))node.children.forEach(look);if(node.dynamicChildren)node.dynamicChildren.forEach(look);};look(vm.$.subTree);return found;};window.vm=moqui`)
const viewsPage = (setup) => {
    const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
    page.setContent(VIEWS.replace("window.rowsUrl='/apps/Order';", "window.rowsUrl='/apps/Order';" + (setup || "")))
    page.waitFor(() => text("PanelText") === "Open" && idle() && !!list())
    page.evaluate(() => { asked.length = 0; return true })
    return page
}
const remark = (page, id, value) => page.evaluate(([id, value]) => {
    const el = document.querySelector(`.cell[data-task="${id}"]`).parentElement.querySelector("input")
    if (value !== null) { el.focus(); el.value = value; el.dispatchEvent(new Event("input", { bubbles: true })) }
    return el.value
}, [id, value === undefined ? null : value])

feature("a save while a board shows draws the page in place: its cards have what is stored, also with the rows as they were, and keep what is typed in them", {
    when() {
        const page = viewsPage()
        const before = page.evaluate(() => { document.querySelector(".m-board").mine = true; return board() })
        remark(page, "T2", "half a remark")
        page.evaluate(() => { type("Edit", "Second"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => text("Title") === "Second")
        const same = page.evaluate(() => [asked.join(), board(), !!document.querySelector(".m-board").mine, went.length])
        same.push(remark(page, "T2"))
        // the first card is moved and goes from the page: the second has its number then
        page.evaluate(() => { list().moveCard(0, "done"); return true })
        page.waitFor(() => asked.includes("POST /move") && !list().posts)
        page.evaluate(() => { asked.length = 0; tasks.shift(); type("Edit", "Third"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => text("Title") === "Third")
        return { before, same, gone: page.evaluate(() => [asked.join(), board()]).concat(remark(page, "T2")) }
    },
    then({ before, same, gone }) {
        before == "todo:One of First,Two of First done:"
        same == ["POST /save,Order.qvt?orderId=O1&tab=lines,Panel.qvt", "todo:One of Second,Two of Second done:", true, 0, "half a remark"]
        gone == ["POST /save,Order.qvt?orderId=O1&tab=lines,Panel.qvt", "todo:Two of Third done:", "half a remark"]
    }
})

feature("a view whose rows were read on their own is read again when the page was drawn in place: a board, and a tree", {
    when() {
        const page = viewsPage("window.shown='list';")
        const seen = []
        for (const view of ["board", "tree"]) {
            page.evaluate((view) => { list().setView(view); return true }, view)
            page.waitFor((view) => document.getElementById("Tasks_views").dataset.view === view && idle(), { arg: view })
            remark(page, "T2", "half a remark")
            page.evaluate((view) => { asked.length = 0; type("Edit", "After " + view); return true }, view)
            pressed(page, "Save", 4)
            page.waitFor((view) => idle() && Array.from(document.querySelectorAll(".cell")).every((el) => el.textContent.endsWith("After " + view)), { arg: view })
            seen.push(page.evaluate(() => asked.slice(1).map((one) => one.replace(/\?.*(Tasks)|\?.*/, " $1").trim()).join()), remark(page, "T2"))
        }
        return { seen }
    },
    then({ seen }) {
        seen == ["Order.qvt,Panel.qvt,Order.qvt Tasks.board", "half a remark", "Order.qvt,Panel.qvt,Order.qvt Tasks.tree", "half a remark"]
    }
})

feature("a card moved while the page is on its way stays where it was put, and the page is asked for again", {
    when() {
        const page = viewsPage()
        page.evaluate(() => { window.hold = new Promise((done) => { window.release = done }); type("Edit", "Second"); named("Save").click(); return true })
        page.waitFor(() => asked.includes("Order.qvt?orderId=O1&tab=lines"))
        page.evaluate(() => { holding = true; list().moveCard(0, "done"); return true })
        page.waitFor(() => held.length === 1)
        // the page's answer, from before the move, comes before that of the move
        page.evaluate(() => { const go = release; hold = null; go(); return new Promise((done) => setTimeout(() => done(true), 80)) })
        const waits = page.evaluate(() => [text("Title"), board()])
        page.evaluate(() => { holding = false; held[0](); return true })
        page.waitFor(() => idle() && text("Title") === "Second")
        return { waits, moved: page.evaluate(() => [asked.filter((one) => one.startsWith("Order")).length, board()]) }
    },
    then({ waits, moved }) {
        waits == ["First", "todo:Two of First done:One of First"]
        moved == [2, "todo:Two of Second done:One of Second"]
    }
})

feature("a page on its way is drawn after a drag whose end does not come: its view was left, the button was let go elsewhere, or it lasts too long", {
    when() {
        const page = viewsPage()
        page.waitFor(() => (list().sortables || []).length === 2)
        const seen = []
        const save = (name, setup) => {
            page.evaluate(setup)
            page.evaluate((name) => { asked.length = 0; type("Edit", name); return true }, name)
            page.evaluate(() => { named("Save").click(); return true })
            page.waitFor((name) => text("Title") === name && idle(), { arg: name, timeout: 5 })
            seen.push(name)
        }
        save("Left", () => {
            const [first] = list().sortables
            first.options.onStart({ item: document.querySelector(".m-board-card"), from: first.el })
            list().setView("tree")
            return true
        })
        page.waitFor(() => !!document.querySelector(".m-list-tree"))
        const press = () => {
            list().setView("calendar")
            list().onEventDown({ button: 0, clientX: 5, clientY: 5, target: document.body, currentTarget: document.body }, list().events[0], "move")
            return true
        }
        page.evaluate(press)
        save("Elsewhere", () => { window.dispatchEvent(new PointerEvent("pointermove", { pointerType: "mouse", buttons: 0 })); return true })
        page.evaluate(() => { moqui.inPlace.WAIT = 150; return true })
        page.evaluate(press)
        save("Long", () => true)
        return { seen, waited: page.evaluate(() => list().underWay()) }
    },
    then({ seen, waited }) {
        seen == ["Left", "Elsewhere", "Long"]
        waited == false
    }
})

feature("a row moved in a tree while the page is on its way does not hold it up until the user leaves the field they are in: a move that is saved is in the page asked for again, one that waits for the list's rows goes on from the page's", {
    when() {
        const out = {}
        for (const by of ["told", "saved"]) {
            const page = viewsPage("window.rowsUrl='';")
            page.evaluate(() => { list().setView("tree"); return true })
            page.waitFor(() => !!list().$refs.tree && list().$refs.tree.whole)
            page.evaluate((by) => {
                window.hold = new Promise((done) => { window.release = done })
                order.name = "Second"
                if (by === "told") moqui.inPlace.reload(vm.activeContainers.Panel); else { type("Edit", "Second"); named("Save").click() }
                return true
            }, by)
            page.waitFor(() => asked.some((one) => one.startsWith("Order")))
            page.evaluate(() => { hold = null; holding = true; type("Note", "half a note"); list().treeChange({ view: "tree", key: "T2", parent: "T1", above: [] }); return true })
            // posted at once, or once the page has the rows after the save
            if (by === "told") page.waitFor(() => held.length === 1)
            page.evaluate(() => { release(); return new Promise((done) => setTimeout(() => done(true), 80)) })
            page.waitFor(() => held.length === 1, { timeout: 5 })
            const waits = page.evaluate(() => { const now = text("Title"); tasks[1].up = "T1"; holding = false; held[0](); return now })
            page.waitFor(() => text("Title") === "Second" && !list().posts, { timeout: 5 })
            out[by] = page.evaluate((waits) => [waits, input("Note").value, document.activeElement === input("Note"), went.join(), asked.filter((one) => one.startsWith("Order")).length, (list().laneQueue ? list().laneQueue.changes : []).length], waits)
        }
        return out
    },
    then({ told, saved }) {
        told == ["First", "half a note", true, "", 2, 0]
        // the page is read for the move once the user pauses
        saved == ["Second", "half a note", true, "", 1, 1]
    }
})

feature("the rows a board and a calendar ask for apart are read again with the page, a row moved there does not go back meanwhile, and the open card of an event stays with its event", {
    when() {
        const page = viewsPage("window.apart=true;")
        page.waitFor(() => board().includes("Three"))
        page.evaluate(() => { list().moveCard(list().boardItems.find((item) => item.row.id === "T3").index, "done"); return true })
        page.waitFor(() => asked.includes("POST /move") && !list().posts)
        page.evaluate(() => { window.boards = []; new MutationObserver(() => boards.push(board())).observe(document.querySelector(".m-board"), { childList: true, subtree: true, characterData: true }); asked.length = 0; type("Edit", "Second"); return true })
        pressed(page, "Save", 4)
        page.waitFor(() => text("Title") === "Second")
        const cards = page.evaluate(() => [asked.filter((one) => one === "all").length, board(), boards.length > 0 && boards.every((one) => one.endsWith("done:Three"))])
        page.evaluate(() => { list().setView("calendar"); list().calMode = "list"; list().anchor = Math.floor(Date.UTC(2026, 11, 1) / 86400000); return true })
        page.waitFor(() => document.querySelectorAll(".m-cal-agenda-item").length === 3)
        page.evaluate(() => { document.querySelectorAll(".m-cal-agenda-item")[1].click(); return true })
        page.waitFor(() => !!document.querySelector(".m-cal-pop .cell"))
        remark(page, "T2", "half a remark")
        // the first event is gone, so this one has its number
        page.evaluate(() => { asked.length = 0; tasks.shift(); type("Edit", "Third"); return true })
        pressed(page, "Save", 4)
        page.waitFor(() => text("Title") === "Third" && document.querySelectorAll(".m-cal-agenda-item").length === 2)
        return { cards, open: page.evaluate(() => [document.querySelector(".m-cal-pop .cell").textContent, document.querySelectorAll(".q-menu").length]).concat(remark(page, "T2")) }
    },
    then({ cards, open }) {
        cards == [1, "todo:One of Second,Two of Second done:Three", true]
        open == ["Two of Third", 1, "half a remark"]
    }
})

feature("a save in the pane beside a board draws the page and the pane in place, and one in a calendar's quick create closes it and shows the event", {
    when() {
        const page = viewsPage()
        page.setViewport(1400, 900)
        page.evaluate(() => { list().setPeek(true); list().peekSelect("T2"); return true })
        page.waitFor(() => text("TaskName") === "Two" && idle())
        remark(page, "T1", "half a remark")
        page.evaluate(() => { document.querySelector("#Task").mine = true; type("Task", "Renamed"); return true })
        pressed(page, "Save task", 4)
        page.waitFor(() => text("TaskName") === "Renamed" && board().includes("Renamed") && idle())
        const pane = page.evaluate(() => [board(), !!document.querySelector("#Task").mine, went.length]).concat(remark(page, "T1"))
        page.evaluate(() => { list().setView("calendar"); list().calMode = "list"; list().openCreate({ zone: "month", start: Date.UTC(2026, 11, 4) / 60000, end: Date.UTC(2026, 11, 5) / 60000 }, null); return true })
        page.waitFor(() => !!document.querySelector(".q-dialog input[name=name]"))
        page.evaluate(() => { const el = document.querySelector(".q-dialog input[name=name]"); el.value = "New one"; el.dispatchEvent(new Event("input", { bubbles: true })); named("Create").click(); return true })
        page.waitFor(() => idle() && !document.querySelector(".q-dialog") && Array.from(document.querySelectorAll(".m-cal-agenda-item")).some((el) => el.textContent.includes("New one")))
        return { pane, went: page.evaluate(() => went.length) }
    },
    then({ pane, went }) {
        pane == ["todo:One of First,Renamed of First done:", true, 0, "half a remark"]
        went == 0
    }
})

// a page that is a .qvue below the parent with the record's name and its dialog; the page's component is given as the server's would be loaded
const QVUE = NESTED.replace("window.plainParent=false;", "window.plainParent=false;window.refreshed=0;window.withMethod=true;")
    .replace("'</h2><m-subscreens-active>", "'</h2><m-container-dialog id=\"NameDialog\" button-text=\"Rename\"><m-form id=\"Name\" name=\"Name\" action=\"/save\" :fields-initial=\"{name:\\''+order.name+'\\'}\" v-slot=\"f\">'+line('name','Name')+'<q-btn type=\"submit\" label=\"Save name\"></q-btn></m-form></m-container-dialog><m-subscreens-active>")
    .replace("const app=Vue.createApp", `const load=moqui.loadComponent;moqui.loadComponent=(info,done,...more)=>{if(info.path!=='/apps/Rec/Order')return load(info,done,...more);
        asked.push('Board');done(Vue.markRaw({template:'<p id="PanelText">Open</p><m-form id="Edit" name="Edit" action="/save" :fields-initial="{name:own}" v-slot="f"><m-text-line name="name" label="Name" v-model="f.fields.name"></m-text-line><q-btn type="submit" label="Save"></q-btn></m-form><b id="Own">{{own}}</b><input id="Mine"><m-dynamic-container id="Files" url="/apps/Panel"></m-dynamic-container>',
            data:()=>({own:order.name}),methods:withMethod?{shellRefresh(){refreshed++;this.own=order.name;}}:{}}));};const app=Vue.createApp`)
const qvuePage = (setup) => {
    const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
    page.setContent(QVUE.replace("window.withMethod=true;", setup || "window.withMethod=true;"))
    page.waitFor(() => text("PanelText") === "Open" && text("Head") === "First" && idle())
    page.evaluate(() => { asked.length = 0; went.length = 0; document.getElementById("Mine").value = "half a text"; named("Rename").click(); return true })
    page.waitFor(() => !!named("Save name"))
    page.evaluate(() => { type("Name", "Second"); return true })
    return page
}
feature("a save of a parent's dialog draws the parent in place and has a .qvue page read its data once, by its shellRefresh(), and the containers in it theirs, and so does a save of its own; a page without that loads", {
    when() {
        const page = qvuePage()
        pressed(page, "Save name", 2)
        page.waitFor(() => text("Head") === "Second" && !document.querySelector(".q-dialog"))
        const parent = page.evaluate(() => [asked.join(), refreshed, document.getElementById("Mine").value, text("Own"), went.length])
        page.evaluate(() => { asked.length = 0; type("Edit", "Third"); return true })
        pressed(page, "Save", 2)
        page.waitFor(() => text("Head") === "Third" && !named("Save").disabled)
        const own = page.evaluate(() => [asked.join(), refreshed, document.getElementById("Mine").value, went.length])
        const plain = qvuePage("window.withMethod=false;")
        plain.evaluate(() => { named("Save name").click(); return true })
        plain.waitFor(() => went.length > 0)
        return { parent, own, plain: plain.evaluate(() => went.join()) }
    },
    then({ parent, own, plain }) {
        parent == ["POST /save,Rec.qvt?orderId=O1&tab=lines,Panel.qvt", 1, "half a text", "Second", 0]
        own == ["POST /save,Rec.qvt?orderId=O1&tab=lines,Panel.qvt", 2, "half a text", 0]
        plain == "/apps/Rec/Order?orderId=O1"
    }
})

// components that keep a copy of what they are given or loaded: a tree of nodes, the columns of a list, a find by a period, a list whose
// rows are read at one address, and a record's card
const COPIES = PAGE.replace("'<m-dynamic-container id=\"Panel\"", `'<m-tree-top id="Nodes" items="/nodes" open-path="'+openAt+'"></m-tree-top>'+
            '<m-form-column-config id="Columns" action="/columns" form-location="/T#T" :columns-initial="'+JSON.stringify(columns).replace(/"/g,'&quot;')+'"></m-form-column-config>'+
            '<m-form-link id="Find" action="/apps/Order" :fields-initial="{when_period:\\'7d\\',when_from:'+(from?'\\''+from+'\\'':'null')+',when_thru:null}" v-slot="f"><m-date-period id="When" name="when" label="When" :fields="f.fields"></m-date-period></m-form-link>'+
            '<m-form-list name="Rows" rows="/rows" selection selection-field="id" skip-form><template v-slot:row="r"><div class="td row-name">{{r.fields.name}}</div></template></m-form-list>'+
            '<m-record-card record-entity="Order" record-id="O1" card-url="/card"></m-record-card>'+'<m-dynamic-container id="Panel"`)
    .replace("window.asked=[];", `window.asked=[];window.openAt='N2';window.from='';window.columns=[{id:'hidden',label:'Not shown',children:[{id:'b',label:'B'}]},{id:'column_1',label:'Column 1',children:[{id:'a',label:'A'}]}];
    window.reads={'/nodes':()=>{const id=window.body.get('treeNodeId');window.openedAt=window.body.get('treeOpenPath');return id==='#'?[{id:'N1',text:'Top '+order.name,children:true},{id:'N2',text:'Shut',children:true}]:[{id:id+'a',text:'Under '+id+' '+order.name,children:false}];},
        '/rows':()=>['x','y'].map((id)=>({id,name:id+' '+order.name})),'/card':()=>({title:'Card '+order.name,id:'O1'})};`)
    .replace("window.body=init.body instanceof", "if(reads[at.pathname]){window.body=new URLSearchParams(init.body||'');return new Response(JSON.stringify(reads[at.pathname]()),{headers:{'Content-Type':'application/json'}});}window.body=init.body instanceof")
    .replace("const answers={", "const answers={'/columns':()=>{window.sentColumns=Object.fromEntries(window.body.entries());columns=sentColumns.ResetColumns?[columns[0]]:JSON.parse(sentColumns.columnsTree);return '/apps/Order?orderId=O1';},")
    .replace(/\['m-form','m-text-line'.*?\]\.forEach\(/, "Object.keys(moqui.qvt.components).forEach(")
const copies = () => {
    const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
    page.setContent(COPIES)
    page.waitFor(() => text("PanelText") === "Open" && idle() && !!document.querySelector(".row-name") && document.getElementById("Nodes").innerText.includes("Shut") && document.querySelector(".m-record-card").innerText.includes("First"))
    page.evaluate(() => { window.shownColumns = () => Array.from(document.querySelectorAll("#Columns .q-list"), (el) => Array.from(el.querySelectorAll("[data-column-field]"), (field) => field.dataset.columnField).join("")).join(); return true })
    return page
}
feature("what a tree of nodes, a client's list and a record's card have loaded is read again as the page is drawn in place, with the open nodes open and the ticked rows ticked; the node the user picked stays the current one until the page is opened at another", {
    when() {
        const page = copies()
        page.evaluate(() => { document.querySelectorAll("#Nodes li i")[0].click(); document.querySelectorAll("[role=row] .q-checkbox")[2].click(); return true })
        page.waitFor(() => !!document.getElementById("N1a"))
        page.evaluate(() => { document.getElementById("Nodes").mine = true; document.getElementById("N1a").mine = true; type("Edit", "Second"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => document.getElementById("N1a").innerText.includes("Second") && document.querySelector(".row-name").textContent.includes("Second") && document.querySelector(".m-record-card").innerText.includes("Second"))
        const current = () => page.evaluate(() => document.querySelector("#Nodes .text-success").textContent + "|" + openedAt)
        const at = [current()]
        page.evaluate(() => { document.querySelector("#N1 > span").click(); type("Edit", "Third"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => document.getElementById("N1a").innerText.includes("Third"))
        at.push(current())
        page.evaluate(() => { openAt = "N1a"; type("Edit", "Second"); return true })
        pressed(page, "Save", 3)
        page.waitFor(() => document.getElementById("N1a").innerText.includes("Second") && document.querySelector(".row-name").textContent.includes("Second") && document.querySelector(".m-record-card").innerText.includes("Second"))
        at.push(current())
        return page.evaluate((at) => ({ at, nodes: document.getElementById("Nodes").innerText.split(/\s*\n\s*/).filter((one) => one).join(), same: !!document.getElementById("N1a").mine,
            rows: Array.from(document.querySelectorAll(".row-name"), (el) => el.textContent + " " + el.closest("[role=row]").getAttribute("aria-selected")).join() }), at)
    },
    then({ at, nodes, same, rows }) {
        at == ["Shut|N2", "Top Third|N1", "Under N1 Second|N1a"]
        nodes == "Top Second,Under N1 Second,Shut"
        same == true
        rows == "x Second false,y Second true"
    }
})

feature("the columns of a list are those stored after its own save, sent once as one thing, and stay as the user arranged them after another save; a period's find shows the dates it has by now", {
    when() {
        const page = copies()
        const seen = [page.evaluate(() => shownColumns())]
        // arranged, not saved
        page.evaluate(() => { moqui.screenForms.find((form) => form.$attrs.id === "Columns" || form.id === "Columns").$parent.moveToCol(0, 0, 1); from = "2026-12-01"; type("Edit", "Second"); return true })
        const dates = [page.evaluate(() => !!document.getElementById("When_from"))]
        pressed(page, "Save", 3)
        page.waitFor(() => text("Title") === "Second")
        seen.push(page.evaluate(() => shownColumns()))
        dates.push(page.evaluate(() => !!document.getElementById("When_from")))
        page.evaluate(() => { asked.length = 0; return true })
        pressed(page, "Save Changes", 3)
        page.waitFor(() => !!window.sentColumns && idle())
        page.evaluate(() => { asked.length = 0; return true })
        pressed(page, "Reset to Default", 3)
        page.waitFor(() => shownColumns() === "")
        return { seen, dates, sent: page.evaluate(() => Object.keys(sentColumns).filter((name) => /Columns|Tree/.test(name)).join()) }
    },
    then({ seen, dates, sent }) {
        seen == ["b,a", ",ab"]
        dates == [false, true]
        sent == "ResetColumns"
    }
})
