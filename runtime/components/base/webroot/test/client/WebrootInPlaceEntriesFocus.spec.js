/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The focus in what a section-iterate repeats, and its dialogs that stay open after a save, while a page is updated in place or made anew (moqui.inPlace,
// moqui.watch; docs/ui/Qvt-Client.md, Pages updated in place). The page is that of WebrootInPlace.spec.js.
spec({ server: false, timeout: 60 })

const PAGE = files.read("test/client/pages/WebrootInPlace.html")

// Entries within others, each with a form of its own, a link that posts and a dialog that stays open after a save; anew: the page has another script at
// each load, so it is made anew
const FORMS = PAGE.replace("window.asked=[];", "window.asked=[];window.posted=[];window.groups=[];window.anew=false;window.loads=0;window.paused='N';window.tabled=false;")
    .replace("'<m-dynamic-container id=\"Panel\"", `(tabled?'<div class="q-table__container" data-key-fields="groupId"><div class="tbody">':'')+groups.map(([group,all])=>(tabled?'<div class="tr"><a href="/apps/Group?groupId='+group+'">'+group+'</a>':'')+all.map((seq,at)=>{const form=(name,to,body)=>'<m-form name="'+name+'_'+at+'" id="'+name+'_'+at+'" action="'+to+'" :fields-initial="{\\'groupId\\':\\''+group+'\\',\\'seq\\':\\''+seq+'\\',\\'isPaused\\':\\''+paused+'\\',\\'note\\':\\'\\'}" v-slot="f">'+line('note','Note')+(body||'')+'</m-form>';
            return form('Own','/act','<q-btn type="submit" label="Save"></q-btn>')+'<m-form action="/act" class="m-link-form"><input type="hidden" name="groupId" value="'+group+'"><input type="hidden" name="seq" value="'+seq+'"><input type="hidden" name="isPaused" value="'+paused+'"><q-btn type="submit" label="Take"></q-btn></m-form><m-container-dialog id="Keep_'+at+'" button-text="Keep" title="Keep" keep-open>'+form('KeepForm','/act')+'</m-container-dialog>';}).join('')+(tabled?'</div>':'')).join('')+(tabled?'</div></div>':'')+(anew?'<m-script>window.loaded='+(++loads)+';</m-script>':'')+'<m-dynamic-container id="Panel"`)
    .replace("'/hold':()=>{", "'/act':()=>{posted.push(['groupId','seq'].map((name)=>window.body.get(name)).join(' '));return '/apps/Order?orderId=O1';},'/hold':()=>{")
feature("the focus in a field, on a link or on the button of a save, and a dialog that stays open after it, are of the same entry once the page is drawn, in place or anew, though another group has the same IDs; without the entry nothing has the focus", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(FORMS)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        return page.evaluate(async () => {
            Quasar.QDialog.props.transitionDuration.default = 0
            const wait = (ms) => new Promise((done) => setTimeout(done, ms))
            const until = async (fn) => { for (let left = 300; left; left--) { if (fn()) return; await wait(10) } throw new Error("waited for " + fn) }
            const all = (css) => Array.from(document.querySelectorAll(css))
            const labelled = (name) => all("[id^=Own_] button, .m-link-form button, [data-dialog-id^=Keep_] button").filter((el) => el.textContent.trim().endsWith(name))
            const shown = () => all("form.m-link-form").map((el) => Array.from(el.querySelectorAll("input:not([name=isPaused])"), (one) => one.value).join(" ")).join()
            // it is looked for some times in each wait below
            moqui.focusBack.LOOK = 4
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
                await wait(25)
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
                // the only one of its group: another value of it changes, and item 2 comes in its place
                const alone = []
                for (const [name, find] of [["field", () => all("[id^=Own_] input[name=note]")[0]], ["link", () => labelled("Take")[0]], ["typed", () => all("[id^=Own_] input[name=note]")[0]]]) {
                    for (const [seq, now] of [["1", "Y"], ["2", "N"]]) {
                        if (name === "typed" && seq === "1") continue
                        window.anew = false
                        window.paused = "N"
                        await read([["B", ["1"]]])
                        const el = find()
                        el.focus()
                        if (name === "typed") { el.value = "ours"; el.dispatchEvent(new Event("input", { bubbles: true })) }
                        window.anew = anew
                        window.paused = now
                        await read([["B", [seq]]])
                        if (name === "typed") {
                            await until(() => moqui.watch.state.lost.length)
                            alone.push(all("[id^=Own_] input[name=note]")[0].value + "/" + moqui.watch.state.lost.map((item) => item.text).join())
                            moqui.watch.resolve()
                            await until(() => !document.querySelector(".q-dialog"))
                        } else alone.push(of(document.activeElement))
                    }
                }
                out["alone" + (anew ? " anew" : "")] = alone.join()
                window.paused = "N"
                // the user's own save, with the first group gone by then
                window.anew = false
                await read([a, b, c])
                const save = labelled("Save")[2]
                save.focus()
                window.anew = anew
                window.groups = [b, c]
                save.click()
                await until(() => shown() === "B 1,B 2,C 1" && idle())
                await wait(60)
                out["save" + (anew ? " anew" : "")] = of(document.activeElement)
                window.anew = false
                await read([a, b, c])
                labelled("Keep")[2].click()
                await until(() => document.querySelector(".q-dialog input[name=note]"))
                window.anew = anew
                const { loads } = window
                moqui.watch.forms().find((one) => one.$el && one.$el.contains(document.querySelector(".q-dialog input[name=note]"))).submitForm()
                await until(() => idle() && (!anew || window.loads > loads))
                await wait(60)
                out["keep" + (anew ? " anew" : "")] = of(document.querySelector(".q-dialog input[name=note]"))
                Object.values(vm.activeContainers).concat(Array.from(moqui.watch.dialogs)).forEach((one) => { if (one.isShown === true) one.isShown = false })
                await until(() => !document.querySelector(".q-dialog"))
            }
            // several in one row of a list, whose key fields tell the row alone
            window.anew = false
            window.tabled = true
            const inRow = []
            for (const find of [() => all("[id^=Own_] input[name=note]"), () => labelled("Take")]) {
                for (const [was, now] of [[[["B", ["1", "2"]]], [["B", ["2"]]]], [[["B", ["1", "2"]]], [["B", ["2", "1"]]]], [[["B", ["1"]]], [["B", ["2"]]]]]) {
                    await read(was)
                    find()[0].focus()
                    await read(now)
                    inRow.push(of(document.activeElement))
                }
            }
            out.inRow = inRow.join()
            return out
        })
    },
    then(out) {
        out == { inRow: "none,B1,none,none,B1,none", field: "B1,B1,none,none", link: "B1,B1,none,none", alone: "B1,none,B1,none,/ours", save: "B1", keep: "B1", "field anew": "B1,B1,none,none", "link anew": "B1,B1,none,none", "alone anew": "B1,none,B1,none,/ours", "save anew": "B1", "keep anew": "B1" }
    }
})

// A list with a form in each row, its save, a link that posts by a form beside the list, and entries of a section-iterate with a link that posts
const ROWS = PAGE.replace("window.asked=[];", "window.asked=[];window.rows=[];window.meanwhile=null;")
    .replace("'<m-dynamic-container id=\"Panel\"", `'<div class="table" data-key-fields="seq"><div class="tbody">'+rows.map(([seq,price,entries],at)=>'<div class="tr" tabindex="'+(at?-1:0)+'"><m-form name="Item_'+at+'" id="Item_'+at+'" action="/item" :fields-initial="{seq:\\''+seq+'\\',price:\\''+price+'\\',note:\\'\\'}" v-slot="f"><div class="td">'+line('note','Note')+'<q-btn type="submit" label="Save"></q-btn><q-btn type="submit" form="Take_'+at+'" label="Take"></q-btn>'+
        (entries||[]).map((entry)=>'<m-form action="/item" class="m-link-form"><input type="hidden" name="seq" value="'+seq+'"><input type="hidden" name="entry" value="'+entry+'"><q-btn type="submit" label="Pick"></q-btn></m-form>').join('')+'</div></m-form></div>').join('')+'</div></div>'+
        rows.map(([seq,price],at)=>'<m-form name="Take_'+at+'" id="Take_'+at+'" action="/item"><input type="hidden" name="seq" value="'+seq+'"><input type="hidden" name="price" value="'+price+'"></m-form>').join('')+'<m-dynamic-container id="Panel"`)
    .replace("'/hold':()=>{", "'/item':()=>{rows=meanwhile;return '/apps/Order?orderId=O1';},'/hold':()=>{")
feature("in a list with a form in each row the focus stays in a field, on a save and on a link that posts as another value of the row changes, in a draw the user asked for or not; after the user's own save with a row above gone it is on that save, and with its own row gone on the row there now", {
    when() {
        const page = browser.newPage({ viewport: { width: 1200, height: 900 }, settleAfterAction: false })
        page.setContent(ROWS)
        page.waitFor(() => text("PanelText") === "Open" && idle())
        return page.evaluate(async () => {
            const wait = (ms) => new Promise((done) => setTimeout(done, ms))
            const until = async (fn) => { for (let left = 300; left; left--) { if (fn()) return; await wait(10) } throw new Error("waited for " + fn) }
            const all = (css) => Array.from(document.querySelectorAll(css))
            const labelled = (name) => all(".tbody button").filter((el) => el.textContent.trim().endsWith(name))
            const seqs = () => moqui.watch.forms().filter((one) => one.$attrs.name && one.$attrs.name.startsWith("Item_")).map((one) => one.fields.seq + one.fields.price).join()
            moqui.focusBack.LOOK = 4
            moqui.focusBack.LATE = 25
            // what has the focus: a field, a button or a row, and of which row
            const at = () => {
                const el = document.activeElement
                const row = el.closest(".tbody .tr")
                if (!row) return "none"
                const entry = el.closest(".m-link-form")
                return (el === row ? "row" : el.name || el.textContent.trim()) + " " + moqui.watch.forms().find((one) => one.$el.parentElement === row).fields.seq + (entry ? " " + entry.querySelector("[name=entry]").value : "")
            }
            // looked for some times, and longer where the row that is there now takes it only after a while
            const settled = async () => { await wait(15); for (let left = 10; left && at() === "none"; left--) await wait(10) }
            const drawn = async (now, quiet) => {
                rows = now
                asked.length = 0
                if (quiet) moqui.inPlace.reload(vm.activeContainers.Panel)
                else moqui.inPlace.again(vm, null, false, false)
                await until(() => asked.some((one) => one.startsWith("Order")) && idle() && seqs() === now.map(([seq, price]) => seq + price).join())
                await settled()
            }
            const [a, b, c] = [["A", "5"], ["B", "7"], ["C", "9"]]
            const finds = { field: () => all(".tbody input[name=note]"), save: () => labelled("Save"), take: () => labelled("Take") }
            const out = {}
            for (const [name, find] of Object.entries(finds)) {
                const seen = []
                for (const quiet of [true, false]) {
                    for (const now of [[a, ["B", "8"], c], [["B", "8"], c], [a, c]]) {
                        await drawn([a, b, c], true)
                        find()[1].focus()
                        await drawn(now, quiet)
                        seen.push(at())
                    }
                }
                out[name] = seen.join()
            }
            // the user's own save, and what another person did by then
            const saved = async (was, el, now) => {
                document.activeElement.blur()
                await drawn(was, true)
                el().focus()
                window.meanwhile = now
                el().click()
                await until(() => rows === now && idle() && seqs() === now.map(([seq, price]) => seq + price).join())
                await wait(40)
                await settled()
                return at()
            }
            const own = []
            for (const name of ["save", "take"]) for (const now of [[["B", "8"], c], [a, c]]) own.push(await saved([a, b, c], () => finds[name]()[1], now))
            out.own = own.join()
            // an add row that is a row like the others: its first field again, for the next line
            out.added = await saved([a, b, ["", ""]], () => finds.save()[2], [a, b, c, ["", ""]])
            // of an entry within the row: its own, or nothing
            const pick = () => labelled("Pick")[1]
            const picked = []
            for (const now of [[a, ["B", "7", ["2"]]], [["B", "7", ["1", "2"]]], [a, ["B", "7", ["1", "3"]]]]) picked.push(await saved([a, ["B", "7", ["1", "2"]]], pick, now))
            out.picked = picked.join()
            return out
        })
    },
    then(out) {
        const stays = (name) => [true, false].map(() => name + " B," + name + " B," + (name === "note" ? "none" : "row C")).join()
        out == { field: stays("note"), save: stays("Save"), take: stays("Take"), own: "Save B,row C,Take B,row C", added: "note ", picked: "Pick B 2,Pick B 2,row B" }
    }
})
