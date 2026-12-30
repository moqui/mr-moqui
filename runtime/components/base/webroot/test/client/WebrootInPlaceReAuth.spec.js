/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// What is sent once the user has confirmed who they are (recent-auth, moqui.reauth; docs/ui/Qvt-Client.md, Pages updated in place) is what the
// form had as its button was pressed; where the page was drawn meanwhile with another record or version there, or without the form, nothing is.
// The page is that of WebrootInPlace.spec.js. The question itself is that of moqui-html.spec.js: here it is answered by yes() and no().
spec({ server: false, timeout: 60 })

const pause = (page, ms) => page.evaluate((ms) => new Promise((done) => setTimeout(() => done(true), ms)), ms)

const PAGE = files.read("test/client/pages/WebrootInPlace.html").replace("const app=Vue.createApp(", `
    window.rows=[['R1',1],['R2',1]];window.posted=[];window.notices=[];window.asks=0;window.strict=false;window.status='Open';window.target='/apps/file?of=R1';window.refusals=0;window.team=1;
    pages['/apps/Order.qvt']=()=>'<b id="Status">'+status+'</b><div class="tbody" data-key-fields="rowId">'+rows.map(([id,version],at)=>
            '<div class="tr"><m-form id="Row_'+at+'" name="Row_'+at+'" action="/row" recent-auth :fields-initial="{rowId:\\''+id+'\\',version:\\''+version+'\\',seen:\\''+status+'\\',team:\\''+team+'\\',note:\\'\\'}" v-slot="f">'+line('note','Note')+line('seen','Seen')+'<m-display name="team" label="Team" label-wrapper :model-value="f.fields.team"></m-display>'+
            '<q-btn type="submit" name="how" value="hold" label="Hold '+id+'"></q-btn><q-btn type="submit" name="how" value="pay" label="Pay '+id+'"></q-btn></m-form>'+
            '<m-form id="Trust_'+at+'" name="Trust_'+at+'" action="/trust" recent-auth><input type="hidden" name="rowId" value="'+id+'"><q-btn type="submit" label="Trust '+id+'" data-confirm="Trust '+id+'?"></q-btn></m-form>'+
            '<m-form id="Late_'+at+'" name="Late_'+at+'" action="/late"><input type="hidden" name="rowId" value="'+id+'"><input type="hidden" name="version" value="'+version+'"><q-btn type="submit" label="Late '+id+'"></q-btn></m-form></div>').join('')+'</div>'+
        '<m-checkbox-set id="Ticks" checkbox-parameter="rowId" :checkbox-values="['+rows.map(([id])=>'\\''+id+'\\'').join()+']" v-slot="set"><q-checkbox v-for="n in '+rows.length+'" :key="n" :id="\\'Tick\\'+n" v-model="set.checkboxStates[n-1]"></q-checkbox>'+
            '<m-form id="Ticked" name="Ticked" action="/ticked" recent-auth :parent-checkbox-set="set"><q-btn type="submit" label="All ticked"></q-btn></m-form></m-checkbox-set>'+
        '<step-of-wizard><m-form id="Step" name="Step" action="/step" recent-auth :fields-initial="{version:\\''+team+'\\',plan:\\'\\'}" v-slot="f">'+line('plan','Plan')+'<q-btn type="submit" label="Next"></q-btn></m-form><m-form id="Shared" name="Shared" action="/step" recent-auth co-edit="Plan 1" :fields-initial="{plan:\\'\\'}" v-slot="f">'+line('plan','Plan')+'<q-btn type="submit" label="Share"></q-btn></m-form></step-of-wizard>'+
        '<a id="File" href="'+target+'" data-recent-auth>File</a><m-dynamic-container id="Panel" url="/apps/Panel"></m-dynamic-container>';
    const post=(name)=>()=>{const file=body.get('file');posted.push([name,...['rowId','version','note','seen','how','rowId_0','rowId_1','plan'].map((one)=>body.get(one)).filter((one)=>one!==null),file?file.name:null].filter((one)=>one!==null).join(' '));return '/apps/Order?orderId=O1';};
    ['row','trust','late','ticked','step'].forEach((name)=>{answers['/'+name]=post(name);});
    const served=window.fetch;
    window.fetch=async(url,init)=>{if(strict&&init&&init.method==='POST'){refusals++;return new Response('{"errors":["Confirm it is you"]}',{status:403,headers:{'Content-Type':'application/json','X-Moqui-Reauth':'required'}});}return served(url,init);};
    const question=()=>{asks++;return new Promise((ok,not)=>{window.yes=()=>{strict=false;ok(true);};window.no=()=>not({reasonCode:'cancelled'});});};
    moqui.reauth={ensure:question,confirm:question};
    document.addEventListener('click',moqui.qvt.onConfirmClick,true);document.addEventListener('click',(event)=>{moqui.qvt.onRecentAuthClick(event);if(event.target.closest('#File'))event.preventDefault();});
    window.wizard={refused:0,addForm(){},removeForm(){},isStepForm:()=>false,stepRefused(){wizard.refused++;}};
    window.formOf=(name)=>moqui.screenForms.find((one)=>one.$attrs.name===name);
    const app=Vue.createApp(`)
    .replace(/\['m-form','m-text-line'.*?\]\.forEach\(/, "app.component('step-of-wizard',{provide(){return{mWizard:window.wizard};},template:'<div><slot></slot></div>'});Object.keys(moqui.qvt.components).forEach(")
const CHANGED = "This page was changed after you opened the dialog. Look at it before you send again."

/** The page, with what is done in it: a button pressed, the question answered, and the page drawn with what another person saved. */
const open = () => {
    const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
    page.allowProblems(/Confirm it is you|403/)
    page.setContent(PAGE)
    page.waitFor(() => text("PanelText") === "Open" && idle())
    page.evaluate(() => { const { notify } = vm.$q; vm.$q.notify = (options) => { notices.push(options.message); return notify(options) }; return true })
    const press = (label) => {
        const before = page.evaluate(() => asks)
        page.evaluate((label) => { named(label).click(); return true }, label)
        page.waitFor((before) => asks > before, { arg: before })
    }
    const answered = (word) => {
        page.evaluate((word) => { window[word](); return true }, word)
        pause(page, 60)
        page.waitFor(() => idle() && !moqui.formsSending.size)
    }
    const drawn = (change) => {
        page.evaluate(change)
        page.evaluate(() => { asked.length = 0; moqui.inPlace.reload(vm.activeContainers.Panel); return true })
        page.waitFor(() => asked.some((one) => one.startsWith("Order")) && idle())
        pause(page, 250)
    }
    const type = (form, value) => page.evaluate(([form, value]) => { type(form, value); return true }, [form, value])
    // what was sent, and whether the user was told that the page changed, since the last time
    const out = () => page.evaluate((words) => {
        return posted.splice(0).join() + "|" + notices.splice(0).filter((one) => one === words).length
    }, CHANGED)
    return { page, press, answered, drawn, type, out }
}

feature("a form that asks for a recent sign-in sends what it had as its button was pressed, with its file and the button, or nothing when its row is of another record or version by then, or gone; what was typed stays", {
    when() {
        const { page, press, answered, drawn, type, out } = open()
        const is = {}
        type("Row_0", "mine")
        page.evaluate(() => { formOf("Row_0").fields.file = new File(["x"], "a.txt"); return true })
        press("Pay R1")
        drawn(() => { status = "Theirs"; return true })
        answered("yes")
        is.same = out()
        page.evaluate(() => { delete formOf("Row_0").fields.file; return true })
        type("Row_0", "mine")
        press("Hold R1")
        drawn(() => { rows = [["R0", 1], ["R1", 1], ["R2", 1]]; return true })
        answered("yes")
        is.moved = out() + "|" + page.evaluate(() => ["Row_0", "Row_1"].map((name) => formOf(name).fields.note).join())
        press("Hold R1")
        drawn(() => { rows[1][1] = 2; return true })
        answered("yes")
        is.version = out() + "|" + page.evaluate(() => formOf("Row_1").fields.note)
        // looked at and pressed again, it goes as it is now
        press("Hold R1")
        answered("yes")
        is.again = out()
        type("Row_2", "last")
        press("Pay R2")
        drawn(() => { rows.pop(); return true })
        answered("yes")
        pause(page, 200)
        const gone = out()
        press("Pay R1")
        drawn(() => { team = 2; return true })
        answered("yes")
        is.shown = out()
        is.gone = gone + "|" + page.evaluate(() => moqui.watch.state.lost.map((one) => one.text).join())
        return is
    },
    then(is) {
        is.same == "row R1 1 mine Open pay a.txt|0"
        is.moved == "|1|,mine"
        is.version == "|1|mine"
        is.again == "row R1 2 mine Theirs hold|0"
        is.gone == "|1|last"
        is.shown == "|1"
    }
})

feature("pressed twice it asks once and is sent once; cancelled, nothing is sent and the button works again; a wizard's step is free again after each", {
    when() {
        const { page, press, answered, drawn, type, out } = open()
        const is = {}
        press("Pay R1")
        page.evaluate(() => { named("Pay R1").click(); formOf("Row_0").submitGo(); return true })
        pause(page, 60)
        is.asks = page.evaluate(() => asks)
        answered("no")
        is.cancelled = out()
        press("Pay R1")
        answered("yes")
        is.sent = out()
        type("Step", "tea")
        press("Next")
        answered("no")
        is.stepCancelled = out() + "|" + page.evaluate(() => wizard.refused)
        press("Next")
        drawn(() => { team = 2; return true })
        answered("yes")
        is.stepChanged = out() + "|" + page.evaluate(() => [wizard.refused, formOf("Step").fields.plan].join())
        press("Next")
        answered("yes")
        is.step = out()
        // filled in together with others: another writes on in it, and another saves it, while the question is there
        const others = (change) => {
            page.evaluate(() => { window.saving = false; moqui.together = { held: () => saving, saving: () => () => null, changed() {}, anew() {}, stays() {}, add() {}, remove() {} }; return true })
            press("Share")
            page.evaluate(change)
            answered("yes")
            page.evaluate(() => { delete moqui.together; return true })
            return out() + "|" + page.evaluate(() => wizard.refused)
        }
        is.together = others(() => true)
        is.written = others(() => { formOf("Shared").fields.plan = "theirs"; return true })
        is.held = others(() => { saving = true; return true })
        return is
    },
    then(is) {
        is.asks == 1
        is.cancelled == "|0"
        is.sent == "row R1 1  Open pay|0"
        is.stepCancelled == "|0|1"
        is.stepChanged == "|1|2,tea"
        is.step == "step 2 tea|0"
        is.together == "step |0|2"
        is.written == "|1|3"
        is.held == "|0|4"
    }
})

feature("a form that the server refuses for want of a recent sign-in is sent again as it was, or not at all; so are a link that posts after its own question, and the ticked rows of a list; a plain link leads where it led", {
    when() {
        const { page, press, answered, drawn, out } = open()
        const is = {}
        page.evaluate(() => { strict = true; return true })
        press("Late R1")
        page.evaluate(() => { formOf("Late_0").submitGo(); return true })
        drawn(() => { status = "Theirs"; return true })
        answered("yes")
        is.late = out() + "|" + page.evaluate(() => refusals)
        page.evaluate(() => { strict = true; return true })
        press("Late R1")
        drawn(() => { rows[0][1] = 2; return true })
        answered("yes")
        is.lateVersion = out() + "|" + page.evaluate(() => named("Late R1").disabled)
        const trust = () => {
            page.evaluate(() => { named("Trust R1").click(); return true })
            page.waitFor(() => !!named("Confirm"))
            press("Confirm")
        }
        trust()
        drawn(() => { rows = [["R0", 1], ["R1", 2], ["R2", 1]]; return true })
        answered("yes")
        is.trustMoved = out()
        trust()
        answered("yes")
        is.trust = out()
        page.evaluate(() => { document.getElementById("Tick2").click(); document.getElementById("Tick3").click(); return true })
        press("All ticked")
        drawn(() => { rows.reverse(); return true })
        answered("yes")
        is.ticked = out()
        page.evaluate(() => { document.getElementById("Tick1").click(); return true })
        press("All ticked")
        drawn(() => { rows.shift(); return true })
        answered("yes")
        is.tickedGone = out()
        const follow = () => page.evaluate(() => { document.getElementById("File").firstChild.parentNode.click(); return true })
        follow()
        drawn(() => { target = "#other"; return true })
        answered("yes")
        is.link = out() + "|" + page.evaluate(() => location.hash)
        follow()
        answered("yes")
        is.linkAgain = out() + "|" + page.evaluate(() => location.hash)
        return is
    },
    then(is) {
        is.late == "late R1 1|0|1"
        is.lateVersion == "|1|false"
        is.trustMoved == "|1"
        is.trust == "trust R1|0"
        is.ticked == "ticked R1 R2|0" || is.ticked == "ticked R2 R1|0"
        is.tickedGone == "|1"
        is.link == "|1|"
        is.linkAgain == "|0|#other"
    }
})
