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
        same == "orderId=O1&tab=lines,orderId=O1&tab=lines,orderId=O1&tab=lines&lines=20,orderId=O1&tab=lines,no,no,no"
        down == { title: "First", note: "half a note", went: "" }
        went == "/apps/Order?orderId=O1"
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

// with a read-only form that has no transition, a drop-down whose options depend on another field, and a container at an address of the record
const DEPENDS = PAGE.replace("'<m-dynamic-container id=\"Panel\"", `'<m-form-link id="Info" action="/apps/Order" :fields-initial="{status:\\''+order.status+'\\',find:\\'\\'}" v-slot="f">'+line('status','Status')+line('find','Find')+'</m-form-link>'+
            '<m-form id="Place" name="Place" action="/place" :fields-initial="{area:\\''+area+'\\',spot:\\''+spot+'\\',way:null}" v-slot="f">'+line('area','Area')+
                '<m-drop-down name="way" id="Way" label="Way" v-model="f.fields.way" :fields="f.fields" :options="[{value:\\'air\\',label:\\'By air\\'},{value:\\'sea\\',label:\\'By sea\\'}]"></m-drop-down>'+
                '<m-drop-down name="spot" id="Spot" allow-empty label="Spot" v-model="f.fields.spot" :fields="f.fields" :options="[{value:\\''+spot+'\\',label:\\'Spot '+spot+'\\'}]" options-url="/spots" :depends-on="{area:\\'area\\'}"></m-drop-down></m-form>'+
            '<m-dynamic-container id="Area" url="/apps/Area?area='+area+'"></m-dynamic-container>'+'<m-dynamic-container id="Panel"`)
    .replace("window.asked=[];", "window.asked=[];window.area='A';window.spot='a1';")
    .replace("'/apps/Panel.qvt':", "'/apps/Area.qvt':()=>'<i id=\"AreaText\">Area '+new URL(asked[asked.length-1],'http://x/').searchParams.get('area')+'</i>','/apps/Panel.qvt':")
    .replace("'/save':()=>{", "'/save':()=>{area='B';spot='b2';order.status='Moved';")
    .replace("window.body=init.body instanceof", "if(at.pathname==='/spots'){asked.push('spots');return new Response(JSON.stringify(area==='B'?[{value:'b1',label:'Spot b1'},{value:'b2',label:'Spot b2'}]:[{value:'a1',label:'Spot a1'}]),{headers:{'Content-Type':'application/json'}});}window.body=init.body instanceof")
    .replace("['m-form',", "['m-form','m-form-link','m-drop-down',")
feature("what is stored comes to a form without a transition too, with what is typed in it kept; a field another depends on does not clear it; a container goes to the record's new address", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(DEPENDS)
        page.waitFor(() => text("AreaText") === "Area A" && idle())
        page.evaluate(() => { const el = document.querySelector('#Info input[name="find"]'); el.value = "what I look for"; el.dispatchEvent(new Event("input", { bubbles: true })); named("Save").click(); return true })
        page.waitFor(() => text("AreaText") === "Area B" && idle() && asked.includes("spots"))
        page.evaluate(() => new Promise((resolve) => setTimeout(() => resolve(true), 60)))
        return page.evaluate(() => {
            const place = moqui.watch.forms().find((form) => form.$attrs.id === "Place")
            return { status: document.querySelector('#Info input[name="status"]').value, find: document.querySelector('#Info input[name="find"]').value,
                place: place.fields.area + place.fields.spot + place.fields.way, shown: document.querySelector("#Place").innerText.includes("Spot b2") }
        })
    },
    then({ status, find, place, shown }) {
        status == "Moved" && find == "what I look for"
        // the first option, which it had before too
        place == "Bb2air" && shown == true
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
        return { inPlace, drawn, loads }
    },
    then({ inPlace, drawn, loads }) {
        inPlace == true
        drawn == "Order.qvt?orderId=O1&tab=lines,Panel.qvt half a note 0"
        loads == "page"
    }
})
