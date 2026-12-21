// A fresh page represents a restart with the same account store. The desktop queue and cached GET are
// stand-ins here (real store and transport in moqui-client's flush_tests). Both writes and the lost reply
// go through the server's authenticated /apps transitions. Run ./moq accept webroot --spec DesktopLayoutSync
spec({timeout: 90})

function windowOfUser() {
    const page = browser.newPage({user: "john.doe", viewport: {width: 1080, height: 1920}})
    page.allowProblems(/userPhoto\?userId=/)
    page.goto("/qapps/AppList")
    page.waitFor(() => !!document.querySelector("#m-float-arrange"))
    return page
}

feature("an offline edit survives a restart and a lost reply makes just one conflict copy without moving either window", {
    when() {
        const first = windowOfUser()
        const saved = first.evaluate(async () => {
            const {layouts, webrootVue} = moqui
            const layoutId = layouts.id()
            const edit = {layoutId, clientRef: layoutId, saveAction: "save", layoutName: "Office " + layoutId,
                definition: JSON.stringify(layouts.capture(webrootVue, false))}
            await layouts.online.write(edit)
            const layoutsAtDisconnect = await layouts.online.list(layoutId)
            const queue = []
            const offline = layouts.storeFor({
                kinds: async () => ({kinds: ["window-layout"]}),
                add: async (kind, payload) => queue.push({kind, payload, id: payload.clientRef, state: "queued"})
            })
            moqui.floats.toggleEdge("top")
            await offline.write({...edit, baseRevision: layoutId, clientRef: layouts.id(),
                definition: JSON.stringify(layouts.capture(webrootVue, false))})
            return {queue, layoutsAtDisconnect, edit}
        })
        first.close()

        const other = windowOfUser()
        const remote = other.evaluate(async edit => {
            moqui.floats.toggleEdge("bottom")
            return moqui.layouts.online.write({...edit, baseRevision: edit.layoutId, clientRef: moqui.layouts.id(),
                definition: JSON.stringify(moqui.layouts.capture(moqui.webrootVue, false))})
        }, saved.edit)

        const restarted = windowOfUser()
        const result = restarted.evaluate(async ({queue, layoutsAtDisconnect}) => {
            const request = moqui.request
            const local = moqui.layouts.storeFor({
                kinds: async () => ({kinds: ["window-layout"]}), list: async () => queue
            })
            moqui.request = async (url, options) => url === "/apps/windowLayouts?includeDefinitions=true"
                ? {json: {layouts: layoutsAtDisconnect}} : request(url, options)
            const [pending] = await local.list()
            await moqui.layouts.apply(moqui.webrootVue, pending)
            moqui.request = request
            const before = moqui.floats.state.reserved.top
            await moqui.layouts.online.write(queue[0].payload) // reply lost, operation still waiting
            const receipt = await moqui.layouts.online.write(queue[0].payload)
            const rows = await moqui.layouts.online.list()
            return {rows, receipt, pending: pending.status, before, after: moqui.floats.state.reserved.top}
        }, saved)
        const untouched = other.evaluate(() => moqui.floats.state.reserved.top === 0 && moqui.floats.state.reserved.bottom > 0)
        other.close()
        restarted.close()
        return {result, remote, untouched, name: saved.edit.layoutName}
    },
    then({result, remote, untouched, name}) {
        result.pending === "Pending"
        result.before > 0 && result.before === result.after && untouched
        result.receipt.conflict && result.receipt.layoutId !== remote.layoutId
        result.rows.filter(row => row.layoutName.startsWith(name)).length === 2
        result.rows.some(row => row.revision === remote.revision && row.layoutName === name)
        result.rows.some(row => row.revision === result.receipt.revision && row.layoutName.includes("conflict copy"))
    }
})
