/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// What is open over a page while it is updated in place (moqui.inPlace, moqui.watch; docs/ui/Qvt-Client.md, Pages updated in place): a dialog,
// a menu or a question is never of another record or version than the one it was opened for. The page is that of WebrootInPlace.spec.js.
spec({ server: false, timeout: 60 })

const PAGE = files.read("test/client/pages/WebrootInPlace.html")
const pause = (page, ms) => page.evaluate((ms) => new Promise((done) => setTimeout(() => done(true), ms)), ms)

// the dialog posts a version, which the server refuses when it is not that of now, and has a field for one that the user sees
const VERSIONS = PAGE.replace("window.asked=[];", "window.asked=[];window.version=1;window.posted=[];window.told=[];window.wrong=null;")
    .replace('<m-form id="Hold" name="Hold" action="/hold" v-slot="f">', `<m-form id="Hold" name="Hold" action="/hold" :fields-initial="{expectedRevision:\\''+version+'\\',planRevision:\\'p'+version+'\\',reason:\\'\\'}" v-slot="f">'+line('reason','Reason')+line('planRevision','Plan')+'`)
    .replace("'/hold':()=>{", "'/hold':()=>{const sent=['expectedRevision','planRevision','reason'].map((name)=>window.body.get(name));posted.push(sent.join());if(wrong)return wrong;if(sent[0]!==String(version))return {errors:['Someone saved a change']};")
    .replace("'/save':()=>{", "'/save':()=>{version++;").replace("JSON.stringify(to?{screenUrl:to}", "JSON.stringify(to&&!to.big?to:to?{screenUrl:to}")
    .replace("window.vm=moqui", "const notified=moqui.notifyMessages;moqui.notifyMessages=(messages,...rest)=>{told.push(...(Array.isArray(messages)?messages:[]).map((one)=>one.message||one));return notified(messages,...rest);};window.vm=moqui")
feature("a form in an open dialog of the page keeps the version it was opened with when the page is drawn with what another person saved: it is refused once, with what was typed kept, and then the user is told to look and it is sent with the one of now", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.allowProblems(/Someone saved a change|Reason is too short/)
        page.setContent(VERSIONS)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        // the page of a save is on its way as the dialog is opened, and another person saves
        page.evaluate(() => { window.hold = new Promise((done) => { window.release = done }); type("Edit", "Second"); named("Save").click(); return true })
        page.waitFor(() => asked.some((one) => one.startsWith("Order")))
        page.evaluate(() => { named("Put on hold").click(); return true })
        page.waitFor(() => !!document.querySelector("#Hold input"))
        page.evaluate(() => { type("Hold", "late"); version = 9; order.status = "Theirs"; hold = null; release(); return true })
        page.waitFor(() => text("Title") === "Second" && idle())
        page.evaluate(() => { asked.length = 0; moqui.inPlace.reload(vm.activeContainers.Panel); return true })
        page.waitFor(() => text("Status") === "Theirs" && idle())
        const sends = (count, answer) => {
            page.evaluate((answer) => { window.wrong = answer; named("Hold it").click(); return true }, answer)
            page.waitFor((count) => posted.length === count && !moqui.formsSending.size, { arg: count })
            pause(page, 100)
        }
        // refused for what was typed alone: with the same version again
        sends(1, { validationErrors: [{ field: "reason", message: "Reason is too short" }] })
        sends(2, null)
        const told = page.evaluate(() => told.join())
        sends(3, null)
        // the user takes what another person saved (Entity Watch, Refresh) while the dialog is open: that is what they send it for
        page.evaluate(() => { order.held = false; asked.length = 0; moqui.inPlace.reload(vm.activeContainers.Panel); return true })
        page.waitFor(() => !!named("Put on hold") && idle())
        // Vue passes over a click in the millisecond in which the button was made
        pause(page, 20)
        page.evaluate(() => { vm.activeContainers.WhyDialog.isShown = false; named("Put on hold").click(); return true })
        page.waitFor(() => !!document.querySelector("#Hold input"))
        page.evaluate(() => {
            version = 20
            const level = vm.activeSubscreens[0]
            const part = { id: "Page", kind: "screen", vm: level, text: "", pending: { what: "page", told: { records: [] }, text: pages["/apps/Order.qvt"](), textAt: 1, result: { headers: new Headers() } } }
            moqui.watch.parts.set("Page", part)
            window.took = moqui.watch.apply()
            moqui.watch.parts.delete("Page")
            return true
        })
        pause(page, 100)
        sends(4, null)
        return { posted: page.evaluate(() => posted), told, took: page.evaluate(() => took) }
    },
    then({ posted, told, took }) {
        posted == ["1,p9,late", "1,p9,late", "9,p9,late", "20,p20,"]
        took == true
        told == "This page was changed after you opened the dialog. Look at it before you send again."
    }
})

// each row has a dialog, known by the number of the row, with a form that has the row's record and one of a link that posts it as an input
const TURNING = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[['R1','One'],['R2','Two']];window.version=1;window.posted=[];")
    .replace("'<m-dynamic-container id=\"Panel\"", `rows.map(([id,name],at)=>'<div class="tr"><m-container-dialog id="RowDialog_'+at+'" button-text="Edit '+id+'"><m-form id="RowForm_'+at+'" name="RowForm_'+at+'" action="/row" :fields-initial="{rowId:\\''+id+'\\',version:\\''+version+'\\',note:\\'\\'}" v-slot="f">'+line('note','Note')+'<q-btn type="submit" label="Save row"></q-btn></m-form></m-container-dialog></div>').join('')+
            '<m-container-dialog id="PlaceDialog" button-text="Place"><m-form id="Place" name="Place" action="/place"><input type="hidden" name="orderRevision" value="'+version+'"><q-btn type="submit" label="Place it"></q-btn></m-form></m-container-dialog>'+'<m-dynamic-container id="Panel"`)
    .replace("'/hold':()=>{", "'/row':()=>{posted.push('row '+window.body.get('rowId')+' '+window.body.get('note'));return '/apps/Order?orderId=O1';},'/place':()=>{posted.push('place '+window.body.get('orderRevision'));return window.body.get('orderRevision')===String(version)?'/apps/Order?orderId=O1':{errors:['Someone saved a change']};},'/hold':()=>{")
    .replace("JSON.stringify(to?{screenUrl:to}", "JSON.stringify(to&&!to.big?to:to?{screenUrl:to}")
feature("an open dialog of a row never becomes another record's when the page is drawn in place and the rows moved: it is closed and what was typed is offered; it stays when its record is there, and a link that posts keeps its version in a dialog", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.allowProblems(/Someone saved a change/)
        page.setContent(TURNING)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        const opens = (label) => { page.evaluate((label) => { named(label).click(); return true }, label); page.waitFor(() => !!document.querySelector(".q-dialog form")) }
        const drawn = (change) => {
            page.evaluate(change)
            page.evaluate(() => { asked.length = 0; moqui.inPlace.reload(vm.activeContainers.Panel); return true })
            page.waitFor(() => asked.some((one) => one.startsWith("Order")) && idle())
            pause(page, 250)
            return page.evaluate(() => [document.querySelectorAll(".q-dialog form").length, (document.querySelector(".q-dialog input[name=note]") || {}).value, moqui.watch.state.lost.map((one) => one.text).join(), moqui.watch.state.conflicts.length].join())
        }
        opens("Edit R1")
        page.evaluate(() => { const el = document.querySelector(".q-dialog input[name=note]"); el.focus(); el.value = "of one"; el.dispatchEvent(new Event("input", { bubbles: true })); return true })
        const stays = drawn(() => { version = 2; rows[0][1] = "One, renamed"; return true })
        const moved = drawn(() => { rows.unshift(["R0", "New"]); return true })
        page.evaluate(() => { moqui.watch.state.lost = []; moqui.watch.state.conflictShow = false; return true })
        page.waitFor(() => !document.querySelector(".q-dialog"))
        // with nothing typed it is closed too, as its button would save the other one
        opens("Edit R1")
        const untyped = drawn(() => { rows.shift(); return true })
        const posted = page.evaluate(() => posted.join())
        opens("Place")
        drawn(() => { version = 3; return true })
        const place = (count) => { page.evaluate(() => { named("Place it").click(); return true }); page.waitFor((count) => posted.length === count && !moqui.formsSending.size, { arg: count }); pause(page, 100) }
        place(1)
        place(2)
        return { stays, moved, untyped, posted, placed: page.evaluate(() => posted.join()) }
    },
    then({ stays, moved, untyped, posted, placed }) {
        stays == "1,of one,,0"
        moved == "0,,of one,0"
        untyped == "0,,,0"
        posted == ""
        placed == "place 2,place 3"
    }
})

// a list of roles that names the party alone as its key: each row has a dialog with a form that has the row's number, two with a form that has the
// same name in all rows, as the server gives a form-single in a row, one with a link that posts, one that loads its screen, and one of text alone, which goes by the row
const ROLES = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[];window.keyed='partyId';")
    .replace("'<m-dynamic-container id=\"Panel\"", `'<div class="tbody" data-key-fields="'+keyed+'">'+rows.map(([party,role],at)=>'<div class="tr"><m-container-dialog id="Edit_'+at+'" button-text="Edit"><m-form id="EditRole_'+at+'" name="EditRole_'+at+'" action="/role" :fields-initial="{\\'partyId\\':\\''+party+'\\',\\'roleTypeId\\':\\''+role+'\\',\\'note\\':\\'\\'}" v-slot="f">'+line('note','Note')+'</m-form></m-container-dialog>'+
            '<m-container-dialog id="One_'+at+'" button-text="Edit"><m-form id="Role" name="Role" action="/role" :fields-initial="{\\'partyId\\':\\''+party+'\\',\\'roleTypeId\\':\\''+role+'\\',\\'note\\':\\'\\'}" v-slot="f">'+line('note','Note')+'</m-form></m-container-dialog>'+
            '<m-container-dialog id="Copy_'+at+'" button-text="Copy"><m-form id="Role" name="Role" action="/role" :fields-initial="{\\'partyId\\':\\''+party+'\\',\\'roleTypeId\\':\\''+role+'\\',\\'note\\':\\'\\'}" v-slot="f">'+line('note','Note')+'</m-form></m-container-dialog>'+
            '<m-container-dialog id="Text_'+at+'" button-text="Text"><p>'+role+'</p></m-container-dialog><m-form id="Del_'+at+'" name="Del_'+at+'" action="/del"><input type="hidden" name="partyId" value="'+party+'"><input type="hidden" name="roleTypeId" value="'+role+'"></m-form>'+
            '<m-container-dialog id="Drop_'+at+'" button-text="Drop"><m-form id="DropRole_'+at+'" name="DropRole_'+at+'" action="/drop"><input type="hidden" name="partyId" value="'+party+'"><input type="hidden" name="roleTypeId" value="'+role+'"></m-form></m-container-dialog>'+
            '<m-dynamic-dialog id="Own_'+at+'" url="/apps/Role?partyId='+party+'&amp;roleTypeId='+role+'" button-text="Open"></m-dynamic-dialog></div>').join('')+'</div><m-dynamic-container id="Panel"`)
    .replace("'/apps/Panel.qvt':", "'/apps/Role.qvt':()=>'<p>Role</p>','/apps/Panel.qvt':").replace("'m-dynamic-container','m-subscreens-active'", "'m-dynamic-container','m-dynamic-dialog','m-subscreens-active'")
feature("a dialog open over a row closes when another of the same party is there, where the list names the party alone as its key and has two rows of it; where the party tells, it stays for another role", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(ROLES)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        return page.evaluate(async () => {
            const wait = (ms) => new Promise((done) => setTimeout(done, ms))
            let turn = 0
            const drawn = async (now) => { rows = now; const name = "Turn " + ++turn; order.name = name; moqui.inPlace.reload(vm.activeContainers.Panel); while (text("Title") !== name || !idle()) await wait(5); await wait(20) }
            // the dialogs of the first row that stay open, as the rows that were become those that are
            const stay = async (was, now) => {
                await drawn(was)
                const dialogs = ["Edit_0", "One_0", "Drop_0", "Own_0", "Text_0"].map((id) => vm.activeContainers[id])
                dialogs.forEach((one) => { one.isShown = true })
                await wait(20)
                await drawn(now)
                const left = dialogs.filter((one) => one.isShown).map((one) => one.id).join()
                dialogs.forEach((one) => { one.isShown = false })
                await wait(5)
                return left
            }
            const [customer, agent, other] = [["P1", "Customer"], ["P1", "Agent"], ["P2", "Agent"]]
            return { turned: await stay([customer, agent], [agent, customer]), gone: await stay([customer, agent], [agent]), added: await stay([customer, other], [agent, customer]),
                changed: await stay([customer, other], [agent, other]), same: await stay([customer, agent], [customer, agent]) }
        })
    },
    then({ turned, gone, added, changed, same }) {
        turned == ""
        gone == ""
        // the two are only in the page that comes
        added == ""
        changed == "Edit_0,One_0,Drop_0,Own_0,Text_0"
        same == "Edit_0,One_0,Drop_0,Own_0,Text_0"
    }
})

// a list with no forms in it, whose rows are told by their links alone: the user, and the entry that the dialog shows
const ENTRIES = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[];window.version=1;window.linked=true;")
    .replace("'<m-dynamic-container id=\"Panel\"", `'<div class="tbody">'+rows.map(([user,entry],at)=>'<div class="tr">'+(user?'<a href="/apps/User?userId='+user+'">'+user+'</a> <a href="/apps/Entry?id='+entry+'">'+entry+'</a>':'')+'<m-container-dialog id="Text_'+at+'" button-text="Text"><p>'+entry+'</p></m-container-dialog><q-btn-dropdown label="More '+at+'">'+(linked?'<a href="/apps/Edit?id='+entry+'&amp;version='+version+'">Edit '+entry+'</a>':'<a>Look</a>')+'</q-btn-dropdown></div>').join('')+'</div><m-dynamic-container id="Panel"`)
feature("a dialog or a menu with links open over a row that has only links closes when another entry of the same user is there, and the focus on a link goes with its entry, also when a save changed another link of it", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(ENTRIES)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        return page.evaluate(async () => {
            const wait = (ms) => new Promise((done) => setTimeout(done, ms))
            let turn = 0
            const drawn = async (now) => { rows = now; const name = "Turn " + ++turn; order.name = name; moqui.inPlace.reload(vm.activeContainers.Panel); while (text("Title") !== name || !idle()) await wait(5); await wait(20) }
            const open = async (was, now) => {
                await drawn(was)
                const dialog = vm.activeContainers.Text_0
                dialog.isShown = true
                await wait(20)
                await drawn(now)
                const stays = dialog.isShown
                dialog.isShown = false
                await wait(5)
                return stays
            }
            // the links of the first row's menu after, where it is open still
            const menu = async (was, now) => {
                await drawn(was)
                named("More 0").click()
                while (!document.querySelector(".q-menu a")) await wait(5)
                version++
                await drawn(now)
                const left = Array.from(document.querySelectorAll('.q-menu:not([class*="-leave-"]) a'), (one) => one.textContent).join()
                if (left) named("More 0").click()
                while (document.querySelector(".q-menu")) await wait(5)
                return left
            }
            // the link that has the focus after, as "row: text", of the second one in the first row
            const focus = async (was, now) => {
                await drawn(was)
                document.querySelectorAll(".tbody .tr a")[1].focus()
                await drawn(now)
                const el = document.activeElement, row = el.closest(".tr")
                return row ? Array.from(row.parentElement.children).indexOf(row) + ": " + el.textContent : "none"
            }
            const [first, second, other] = [["U1", "E1"], ["U1", "E2"], ["U2", "E3"]]
            const menus = [await menu([first, second], [second, first]), await menu([first, second], [first, second, other])]
            // a row that has its links in the menu alone
            menus.push(await menu([["", "E1"], ["", "E2"]], [["", "E2"], ["", "E1"]]))
            linked = false
            menus.push(await menu([first, second], [second, first]), await menu([first, second], [first, second, other]))
            return { menus, moved: await open([first, second], [second, first]), added: await open([first, other], [second, first, other]), same: await open([first, second], [first, second, other]),
                goes: await focus([first, second], [second, first]), changed: await focus([first, other], [other, ["U1", "E1b"]]), gone: await focus([first, second], [other, second]) }
        })
    },
    then({ moved, added, same, menus, goes, changed, gone }) {
        [moved, added, same] == [false, false, true]
        // the version in a link is not of the record
        menus == ["", "Edit E1", "", "", "Look"]
        goes == "1: E1"
        // the user tells the rows from each other, before and after
        changed == "1: E1b"
        // it is in its place, and not on another entry of the user
        gone == "0: E3"
    }
})

// each row has a menu with a link that posts, a dialog that loads a screen of its own, a button that asks before it posts, and one that needs a
// recent sign-in
const MENUS = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[['R1','One'],['R2','Two']];window.version=1;window.posted=[];window.opened='';window.keyed='';window.refused=false;")
    .replace("'<m-dynamic-container id=\"Panel\"", `'<div'+(keyed?' data-key-fields="'+keyed+'"':'')+'>'+rows.map(([id,name],at)=>{const link=(name,label,more,needs)=>'<m-form'+(needs||'')+' id="'+name+'_'+at+'" name="'+name+'_'+at+'" action="/'+name.toLowerCase()+'"><input type="hidden" name="rowId" value="'+id+'"><input type="hidden" name="version" value="'+version+'"><input type="hidden" name="moquiPageValues" value="tab='+opened+'"><input type="hidden" name="operationId" value="'+(order.key++)+'"><q-btn type="submit" label="'+label+' '+id+'"'+(more||'')+'></q-btn></m-form>';
            return '<div class="tr"><q-btn-dropdown label="More '+id+'"><div>'+link('Pause','Pause')+'</div></q-btn-dropdown><m-dynamic-dialog id="Own_'+at+'" url="/apps/Row?rowId='+id+'&version='+version+'&name='+name+'" button-text="Open '+id+'"></m-dynamic-dialog>'+link('Drop','Drop',' data-confirm="Drop this?"')+link('Trust','Trust','',' recent-auth')+'</div>';}).join('')+'</div><m-dynamic-container id="Panel"`)
    .replace("'/apps/Panel.qvt':", "'/apps/Row.qvt':()=>'<m-form id=\"Own\" name=\"Own\" action=\"/own\" :fields-initial=\"{note:\\'\\'}\" v-slot=\"f\">'+line('note','Note')+'</m-form>','/apps/Panel.qvt':")
    .replace("return new Response(JSON.stringify(to?", "if(to instanceof Response)return to;return new Response(JSON.stringify(to?")
    .replace("'/hold':()=>{", "'/trust':()=>{if(refused){refused=false;return new Response('{}',{status:401,headers:{'Content-Type':'application/json','X-Moqui-Reauth':'required'}});}posted.push('trust '+window.body.get('rowId'));return '/apps/Order?orderId=O1';},'/pause':()=>{posted.push('pause '+window.body.get('rowId')+' '+window.body.get('version'));return '/apps/Order?orderId=O1';},'/drop':()=>{posted.push('drop '+window.body.get('rowId'));return '/apps/Order?orderId=O1';},'/hold':()=>{")
    .replace(/\['m-form','m-text-line'.*?\]\.forEach\(/, "document.addEventListener('click',moqui.qvt.onConfirmClick,true);Object.keys(moqui.qvt.components).forEach(")
feature("an open menu of a row, a dialog of a row that loads its own screen, a question asked before a link posts and the password it needs are never for another record after the page is drawn in place: they close, what was typed is offered, and what was agreed to is sent only for what was asked", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(MENUS)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        const click = (label, there) => { page.evaluate((label) => { named(label).click(); return true }, label); page.waitFor((there) => !!document.querySelector(there), { arg: there }); pause(page, 100) }
        const drawn = (change) => {
            page.evaluate(change)
            page.evaluate(() => { asked.length = 0; moqui.inPlace.reload(vm.activeContainers.Panel); return true })
            page.waitFor(() => asked.some((one) => one.startsWith("Order")) && idle())
            pause(page, 250)
            return page.evaluate(() => [document.querySelectorAll(".q-menu").length, document.querySelectorAll(".q-dialog").length, moqui.watch.state.lost.map((one) => one.text).join()].join())
        }
        const out = {}
        click("More R1", ".q-menu form")
        // what the page was opened with is another, which says nothing of the row, and neither does an operationId, which is made anew in each answer
        out.menuSame = drawn(() => { opened = "lines"; return true })
        out.menuMoved = drawn(() => { rows.unshift(["R0", "New"]); return true })
        click("More R1", ".q-menu form")
        out.menuVersion = drawn(() => { version = 2; return true })
        // the list says what its key is: another name is no other record
        drawn(() => { keyed = "rowId"; return true })
        click("Open R1", ".q-dialog input[name=note]")
        page.evaluate(() => { const el = document.querySelector(".q-dialog input[name=note]"); el.focus(); el.value = "own"; el.dispatchEvent(new Event("input", { bubbles: true })); return true })
        out.ownSame = drawn(() => { version = 3; rows[1][1] = "One_renamed"; return true })
        out.ownMoved = drawn(() => { rows.shift(); return true })
        page.evaluate(() => { moqui.watch.state.lost = []; moqui.watch.state.conflictShow = false; return true })
        page.waitFor(() => !document.querySelector(".q-dialog"))
        // the question is answered after the rows moved: nothing is sent; asked again and agreed to, it is
        click("Drop R1", ".q-dialog")
        drawn(() => { rows.unshift(["R0", "New"]); return true })
        const agree = () => { page.evaluate(() => { named("Confirm").click(); return true }); page.waitFor(() => !document.querySelector(".q-dialog")); pause(page, 200) }
        agree()
        out.asked = page.evaluate(() => posted.join() + "|" + document.body.innerText.includes("This page was changed after you opened the dialog."))
        click("Drop R1", ".q-dialog")
        drawn(() => { opened = "notes"; return true })
        agree()
        out.again = page.evaluate(() => posted.join())
        // the same while the user gives their password, asked for before the post or after the server refused it
        page.evaluate(() => { posted.length = 0; const wait = () => new Promise((done) => { window.given = done }); moqui.reauth = { ensure: wait, confirm: wait }; return true })
        const trusts = (change) => {
            page.evaluate(() => { window.given = null; named("Trust R1").click(); return true })
            page.waitFor(() => !!window.given && !moqui.formsSending.size)
            drawn(change)
            page.evaluate(() => { given(); return true })
            pause(page, 200)
            return page.evaluate(() => posted.join())
        }
        out.moved = trusts(() => { rows.shift(); return true })
        out.stayed = trusts(() => { opened = "lines"; return true })
        page.evaluate(() => { posted.length = 0; const { confirm } = moqui.reauth; moqui.reauth = { ensure: () => Promise.resolve(), confirm }; refused = true; return true })
        out.refusedMoved = trusts(() => { rows.unshift(["R0", "New"]); return true })
        page.evaluate(() => { refused = true; return true })
        out.refusedStayed = trusts(() => { opened = "notes"; return true })
        return out
    },
    then(out) {
        out.menuSame == "1,0,"
        out.menuMoved == "0,0,"
        out.menuVersion == "0,0,"
        out.ownSame == "0,1,"
        out.ownMoved == "0,0,own"
        out.asked == "|true"
        out.again == "drop R1"
        out.moved == ""
        out.stayed == "trust R1"
        out.refusedMoved == ""
        out.refusedStayed == "trust R1"
    }
})
