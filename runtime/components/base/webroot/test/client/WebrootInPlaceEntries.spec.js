/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// What a section-iterate repeats, while a page is updated in place (moqui.inPlace, moqui.watch; docs/ui/Qvt-Client.md, Pages updated in place): an open
// dialog of an entry is known by what its form sends, as its ID has only the number of the entry. The page is that of WebrootInPlace.spec.js.
spec({ server: false, timeout: 60 })

const PAGE = files.read("test/client/pages/WebrootInPlace.html")

// The dialogs as the server numbers them, all with the same title and with hidden fields alone that say of which record they are: of an entry; of an
// entry in another entry, where each group has the same IDs; of a row of a list in an entry; and several in one row, for each entry in it.
const ENTRIES = PAGE.replace("window.asked=[];", "window.asked=[];window.posted=[];window.kind='entry';window.groups=[];")
    .replace("'<m-dynamic-container id=\"Panel\"", `(()=>{const dialog=(id,number,group,seq)=>'<m-container-dialog id="Change_'+id+'" button-text="Change" title="Change"><m-form name="ChangeForm_'+number+'" id="ChangeForm_'+number+'" action="/act" :fields-initial="{\\'groupId\\':\\''+group+'\\',\\'seq\\':\\''+seq+'\\',\\'note\\':\\'\\'}" v-slot="f">'+line('note','Note')+'</m-form></m-container-dialog>';
            const table=(key,rows)=>'<div class="q-table__container" data-key-fields="'+key+'"><div class="tbody">'+rows.map((row)=>'<div class="tr">'+row+'</div>').join('')+'</div></div>';let count=0;
            return groups.map(([group,all],at)=>'<p>Group</p>'+({entry:()=>all.map((seq)=>dialog(count,count++,group,seq)).join(''),nested:()=>all.map((seq,entry)=>dialog(entry,entry,group,seq)).join(''),
                list:()=>table('seq',all.map((seq,row)=>'<b>'+seq+'</b>'+dialog(row+'_'+at,at,group,seq))),row:()=>table('groupId',['<b>'+group+'</b>'+all.map((seq,entry)=>dialog(at+'_'+entry,entry,group,seq)).join('')])})[kind]()).join('');})()+'<m-dynamic-container id="Panel"`)
    .replace("'/hold':()=>{", "'/act':()=>{posted.push(['groupId','seq','note'].map((name)=>window.body.get(name)).join(' '));return '/apps/Order?orderId=O1';},'/hold':()=>{")
feature("an open dialog of an entry of a section-iterate, also of one within another, of a list in an entry and one of several in a row, saves to the record it was opened for or closes and what was typed is offered", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(ENTRIES)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        return page.evaluate(async () => {
            const wait = (ms) => new Promise((done) => setTimeout(done, ms))
            const until = async (fn) => { for (let left = 300; left; left--) { if (fn()) return; await wait(10) } throw new Error("waited for " + fn) }
            const { watch } = moqui
            const buttons = () => Array.from(document.querySelectorAll("[data-dialog-id^=Change_] button"))
            const note = () => document.querySelector(".q-dialog input[name=note]")
            const drawn = async (now) => {
                window.groups = now
                asked.length = 0
                moqui.inPlace.reload(vm.activeContainers.Panel)
                await until(() => asked.some((one) => one.startsWith("Order")) && idle() && buttons().length === now.reduce((all, [, seqs]) => all + seqs.length, 0))
                await wait(60)
            }
            const [a, b, c] = [["A", ["1", "2"]], ["B", ["1", "2"]], ["C", ["1"]]]
            const changes = { same: [a, b, c], added: [["Z", ["1"]], a, b, c], gone: [a, ["B", ["2"]], c], before: [["A", ["2"]], b, c], group: [b, c], its: [a, c] }
            const out = {}
            for (const name of ["entry", "nested", "list", "row"]) {
                window.kind = name
                const all = []
                for (const [change, now] of Object.entries(changes)) {
                    await drawn([a, b, c])
                    posted.length = 0
                    buttons()[2].click()
                    await until(note)
                    note().value = "ours"
                    note().dispatchEvent(new Event("input", { bubbles: true }))
                    await drawn(now)
                    if (note()) {
                        const form = watch.forms().find((one) => one.$el && one.$el.contains(note()))
                        form.submitForm()
                        await until(() => posted.length && idle())
                        all.push(change + " " + posted.join())
                    } else {
                        await until(() => watch.state.lost.length)
                        all.push(change + " offered " + watch.state.lost.map((item) => item.text).join())
                    }
                    watch.resolve()
                    Object.values(vm.activeContainers).concat(Array.from(watch.dialogs)).forEach((one) => { if (one.isShown === true) one.isShown = false })
                    await until(() => !document.querySelector(".q-dialog"))
                }
                out[name] = all.join("; ")
            }
            return out
        })
    },
    then(out) {
        // one that has another ID by then is another's, and closes; in a list and among other groups an entry may have the ID it had
        out.entry == "same B 1 ours; added offered ours; gone offered ours; before offered ours; group offered ours; its offered ours"
        out.nested == "same B 1 ours; added B 1 ours; gone offered ours; before B 1 ours; group offered ours; its offered ours"
        out.list == "same B 1 ours; added offered ours; gone offered ours; before B 1 ours; group offered ours; its offered ours"
        out.row == "same B 1 ours; added offered ours; gone offered ours; before B 1 ours; group offered ours; its offered ours"
    }
})

// Entries within others, each with a form of its own, a link that posts and a dialog that stays open after a save; anew: the page has another script at
// each load, so it is made anew
const FORMS = PAGE.replace("window.asked=[];", "window.asked=[];window.posted=[];window.groups=[];window.anew=false;window.loads=0;")
    .replace("'<m-dynamic-container id=\"Panel\"", `groups.map(([group,all])=>all.map((seq,at)=>{const form=(name,to,body)=>'<m-form name="'+name+'_'+at+'" id="'+name+'_'+at+'" action="'+to+'" :fields-initial="{\\'groupId\\':\\''+group+'\\',\\'seq\\':\\''+seq+'\\',\\'note\\':\\'\\'}" v-slot="f">'+line('note','Note')+(body||'')+'</m-form>';
            return form('Own','/act','<q-btn type="submit" label="Save"></q-btn>')+'<m-form action="/act" class="m-link-form"><input type="hidden" name="groupId" value="'+group+'"><input type="hidden" name="seq" value="'+seq+'"><q-btn type="submit" label="Take"></q-btn></m-form><m-container-dialog id="Keep_'+at+'" button-text="Keep" title="Keep" keep-open>'+form('KeepForm','/act')+'</m-container-dialog>';}).join('')).join('')+(anew?'<m-script>window.loaded='+(++loads)+';</m-script>':'')+'<m-dynamic-container id="Panel"`)
    .replace("'/hold':()=>{", "'/act':()=>{posted.push(['groupId','seq'].map((name)=>window.body.get(name)).join(' '));return '/apps/Order?orderId=O1';},'/hold':()=>{")
feature("the focus in a field, on a link or on the button of a save, and a dialog that stays open after it, are of the same entry once the page is drawn, in place or anew, though another group has the same IDs; without the entry nothing has the focus", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(FORMS)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        return page.evaluate(async () => {
            const wait = (ms) => new Promise((done) => setTimeout(done, ms))
            const until = async (fn) => { for (let left = 300; left; left--) { if (fn()) return; await wait(10) } throw new Error("waited for " + fn) }
            const all = (css) => Array.from(document.querySelectorAll(css))
            const labelled = (name) => all("[id^=Own_] button, .m-link-form button, [data-dialog-id^=Keep_] button").filter((el) => el.textContent.trim().endsWith(name))
            const shown = () => all("form.m-link-form").map((el) => Array.from(el.querySelectorAll("input"), (one) => one.value).join(" ")).join()
            moqui.focusBack.LOOK = 10
            // whose entry an element is in
            const of = (el) => {
                const form = el && moqui.watch.forms().find((one) => one.$el && one.$el.contains && one.$el.contains(el))
                if (!form) return "none"
                const value = (name) => form.fields[name] || form.$el.querySelector("input[name=" + name + "]").value
                return value("groupId") + value("seq")
            }
            const read = async (now) => {
                window.groups = now
                const names = now.map(([group, seqs]) => seqs.map((seq) => group + " " + seq).join()).join()
                asked.length = 0
                moqui.inPlace.reload(vm.activeContainers.Panel)
                await until(() => asked.some((one) => one.startsWith("Order")) && idle() && shown() === names)
                await wait(80)
            }
            const [a, b, c] = [["A", ["1", "2"]], ["B", ["1", "2"]], ["C", ["1"]]]
            const out = {}
            for (const anew of [false, true]) {
                for (const [name, find] of [["field", () => all("[id^=Own_] input[name=note]")[2]], ["link", () => labelled("Take")[2]]]) {
                    const seen = []
                    for (const now of [[["A", ["2"]], b, c], [b, c], [a, ["B", ["2"]], c], [a, c]]) {
                        window.anew = false
                        await read([a, b, c])
                        find().focus()
                        window.anew = anew
                        await read(now)
                        seen.push(of(document.activeElement))
                    }
                    out[name + (anew ? " anew" : "")] = seen.join()
                }
                // the user's own save, with the first group gone by then
                window.anew = false
                await read([a, b, c])
                const save = labelled("Save")[2]
                save.focus()
                window.anew = anew
                window.groups = [b, c]
                save.click()
                await until(() => shown() === "B 1,B 2,C 1" && idle())
                await wait(150)
                out["save" + (anew ? " anew" : "")] = of(document.activeElement)
                window.anew = false
                await read([a, b, c])
                labelled("Keep")[2].click()
                await until(() => document.querySelector(".q-dialog input[name=note]"))
                window.anew = anew
                const { loads } = window
                moqui.watch.forms().find((one) => one.$el && one.$el.contains(document.querySelector(".q-dialog input[name=note]"))).submitForm()
                await until(() => idle() && (!anew || window.loads > loads))
                await wait(150)
                out["keep" + (anew ? " anew" : "")] = of(document.querySelector(".q-dialog input[name=note]"))
                Object.values(vm.activeContainers).concat(Array.from(moqui.watch.dialogs)).forEach((one) => { if (one.isShown === true) one.isShown = false })
                await until(() => !document.querySelector(".q-dialog"))
            }
            return out
        })
    },
    then(out) {
        out == { field: "B1,B1,none,none", link: "B1,B1,none,none", save: "B1", keep: "B1", "field anew": "B1,B1,none,none", "link anew": "B1,B1,none,none", "save anew": "B1", "keep anew": "B1" }
    }
})
