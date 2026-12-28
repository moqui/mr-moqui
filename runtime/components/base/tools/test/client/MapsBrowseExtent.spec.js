// Maps › Browse in qvue, its one render in the regression suite (MapsScreens renders its terminal twin): Browse.qvue is
// the MapsBrowse component and draws its m-map, and opened with an extent (a Dashboards geomap's country:
// docs/tools/Maps.md, From a dashboard) it opens on it at the first load. Its check is Browse.qvue's own: moqui.map
// (WebrootMap.js) loads only as m-map mounts, after the first view is set, so a check there left the extent unread on a
// fresh page. The view is read once the page settles and Browse has its configuration. On the same render, live location
// (plans/archive/Location-Sharing.md §3.3): a share started from Browse, sent from the page, drawn on the live layer, shown by the
// app bar's "Sharing location" chip (a shell indicator, its label text) and stopped; a failed read hides nothing, and the
// page once closed starts no watch again. Before that the page's link names a file of the user's (fileSource): Add overlay
// opens with it, nothing is added until its button is pressed, and then the map goes to it and the link names it no more.
const RUSSIA = "27.2865,41.1518,-169.8983,77.6975"

/** The MapsBrowse component of the page, found in the shell's tree of components. */
function browse() {
    const find = (vnode) => {
        if (!vnode) return null
        const component = vnode.component
        if (component && component.type && component.type.name === "MapsBrowse") return component.proxy
        if (component) return find(component.subTree)
        return Array.isArray(vnode.children) ? vnode.children.map(find).find(Boolean) || null : null
    }
    return window.moqui && moqui.webrootVue ? find(moqui.webrootVue.$.subTree) : null
}

feature("Browse is the MapsBrowse component with its map, opened on an extent across the antimeridian at the first load, and its check refuses what is not one", {
    expect() {
        const page = browser.newPage({user: "john.doe"})
        page.allowProblems(/response: 404 Not Found .*\/apps\/Commons\/Settings\/Account\/userPhoto\?userId=EX_JOHN_DOE$/)
        page.goto("/qapps/maps/Browse?extent=" + encodeURIComponent(RUSSIA)).status == 200
        // once the page settles: the MapsBrowse component (Browse.qvue's name) with its configuration, its view and its map
        // element (the view as JSON: a reactive object does not come out of the page)
        const first = page.waitFor(`(() => { const vm = (${browse})()
            const map = document.getElementById("MapsBrowseMap")
            return vm && vm.effective && map ? { view: JSON.stringify(vm.view || null), map: true } : null })()`,
            {timeout: 10})
        const checked = page.evaluate(`(() => {
            const vm = (${browse})()
            const bad = ["", null, "1,2,3", "1,2,3,4,5", "a,2,3,4", "1,,3,4", "-181,0,10,10", "0,0,181,10", "0,-91,10,10", "0,0,10,91", "0,20,10,10"]
            return { france: JSON.stringify(vm.extentParameter("-4.5918,42.3433,8.0983,51.148")),
                spaced: JSON.stringify(vm.extentParameter("27.2865, 41.1518, -169.8983, 77.6975")),
                refused: bad.filter((text) => vm.extentParameter(text) !== null) }
        })()`)
        first.view == JSON.stringify({extent: [27.2865, 41.1518, -169.8983, 77.6975]})
        first.map == true
        checked.france == JSON.stringify([-4.5918, 42.3433, 8.0983, 51.148])
        checked.spaced == JSON.stringify([27.2865, 41.1518, -169.8983, 77.6975])
        checked.refused.length == 0

        // a drive's file in the link, its overlay taken off first, so that a press of the button alone adds it
        const asked = page.evaluate(`(async () => {
            const vm = (${browse})()
            const post = (name, params) => vm.request(name, { method: "POST", params })
            const body = new FormData()
            body.append("overlayFile", new File(['{"type":"Point","coordinates":[1,2]}'], "spec link.geojson"))
            const made = await post("addOverlay", body)
            const own = async () => (await vm.request("getConfig")).layers.filter((layer) => layer.isOwn && layer.path && layer.path.includes("spec link"))
            const path = (await own())[0].path
            await post("removeOverlay", { overlayId: made.overlayId })
            const { personalDriveId } = await vm.request("pickerData")
            vm.$root.setParameters({ fileSource: JSON.stringify({ kind: "drive", driveId: personalDriveId, path }) })
            window.specOverlays = own
            return true
        })()`)
        const offered = page.waitFor(`(() => { const chosen = document.getElementById("MapsOverlaySource"); return chosen && chosen.textContent })()`, {timeout: 10})
        const before = page.evaluate(`window.specOverlays().then((layers) => layers.length)`)
        page.locator(".q-dialog").getByRole("button", {name: "Add overlay"}).click()
        // the page goes to the file's area: its map's view, once drawn
        const shownArea = page.waitFor(`(() => { const vm = (${browse})()
            const box = vm && vm.lastView && vm.lastView.extent
            return !document.querySelector(".q-dialog") && !location.search.includes("fileSource") && box && box[2] - box[0] < 1 && box[0] < box[2] ? box : null })()`, {timeout: 10})
        const added = page.evaluate(`(async () => { const vm = (${browse})()
            const layers = await window.specOverlays()
            for (const layer of layers) await vm.request("removeOverlay", { method: "POST", params: { overlayId: layer.overlayId } })
            return layers.length })()`)
        asked == true
        offered.includes("spec link") && offered.includes("36 B")
        before == 0
        added == 1
        shownArea[0] < 1 && shownArea[2] > 1 && shownArea[1] < 2 && shownArea[3] > 2

        // Live location on the same render (plans/archive/Location-Sharing.md §3.3): the configuration carries the user's shares;
        // Share my location with a guest link starts one, sent from this page (the browser's position stood in for, as
        // watchPosition gives it) through reportPosition, its banner shown and its latest drawn on m-map's live layer as the
        // audience reads it; Stop ends it and the page stops sending
        let started, drawn, shown, chip, markup, failedRead, panel, stopped, closed
        try {
            started = page.evaluate(`(async () => {
                const vm = (${browse})()
                const fix = (ok) => setTimeout(() => ok({ coords: { latitude: 45.52, longitude: -122.68, accuracy: 12, heading: null, speed: null }, timestamp: Date.now() }), 0)
                Object.defineProperty(navigator, "geolocation", { configurable: true, value: {
                    watchPosition(ok) { fix(ok); return 7 }, getCurrentPosition(ok) { fix(ok) }, clearWatch() {} } })
                const configured = Array.isArray(vm.effective.locationShares)
                await vm.openShare()
                vm.shareForm.link = true
                vm.shareForm.label = "Spec walk"
                vm.nextShareStep(); vm.nextShareStep()
                const shareId = await vm.createShare()
                return { configured, shareId, link: vm.shareMade ? String(vm.shareMade.linkUrl || "") : "",
                    inApp: vm.walks(), geo: vm.geoUri({ label: "Sam & Co", position: { lat: 45.5, lon: -122.6 } }) }
            })()`)
            // the m-map-view component of the page (WebrootMap.js), whose live layer holds the shares
            const mapView = `(() => { const find = (vnode) => { if (!vnode) return null; const c = vnode.component
                if (c && c.type && c.type.name === "mMapView") return c.proxy
                if (c) return find(c.subTree)
                return Array.isArray(vnode.children) ? vnode.children.map(find).find(Boolean) || null : null }
                return find(moqui.webrootVue.$.subTree) })()`
            drawn = page.waitFor(`(() => { const view = ${mapView}
                const share = view && view.liveShares.find((one) => one.shareId === ${JSON.stringify(started.shareId)})
                const banner = document.querySelector('[data-maps-sharing="' + ${JSON.stringify(started.shareId)} + '"]')
                return share && share.latest && banner ? { lat: share.latest.lat, role: share.role, label: share.label, banner: banner.textContent,
                    feature: !!(view.liveSource && view.liveSource.getFeatureById("live:" + share.shareId)) } : null })()`, {timeout: 10})
            // the dialog shows the guest link (its page, the secret in the fragment; plans/archive/Location-Sharing.md §3.7) this once, until Done
            shown = page.locator("#MapsShareLinkToken").text()
            // the app bar's chip (the shell's indicator of the framework's live-location shell-indicator provider): Sharing location, sending here;
            // and an indicator's label is text, whatever it holds
            chip = page.waitFor(`(() => { const chip = document.getElementById("m-indicator-locationSharing")
                return chip && /sending here/.test(chip.textContent) ? { text: chip.textContent, aria: chip.getAttribute("aria-label") } : null })()`, {timeout: 10})
            page.evaluate(`moqui.shellIndicators.set("specMarkup", { label: "<img src=x>Spec" }), true`)
            markup = page.waitFor(`(() => { const chip = document.getElementById("m-indicator-specMarkup")
                const out = chip ? { text: chip.textContent, img: !!chip.querySelector("img") } : null
                if (chip) moqui.shellIndicators.remove("specMarkup")
                return out })()`, {timeout: 5})
            // a read of the user's own shares that fails (mineFailed) hides nothing and stops nothing: the page keeps the
            // share it had and goes on sending it
            failedRead = page.evaluate(`(async () => {
                const vm = (${browse})()
                const request = vm.request
                const before = vm.myShares.map((share) => share.shareId).join()
                vm.request = (name, options) => name === "locationShares"
                    ? Promise.resolve({ locationShares: [], failed: true, mineFailed: true, theirsFailed: false }) : request.call(vm, name, options)
                try { await vm.refreshShares() } finally { vm.request = request }
                await new Promise((resolve) => setTimeout(resolve, 50))
                return { before, kept: vm.myShares.map((share) => share.shareId).join(), sending: vm.sending.join(), gone: vm.liveGone.length }
            })()`)
            page.getByRole("button", {name: "Done"}).click()
            page.locator(".q-dialog__backdrop").waitFor({state: "detached", timeout: 5})
            // the Live location panel: Who sees my location lists it with its audience and its acts; nobody shares with this user
            page.click("#MapsLiveButton")
            panel = page.waitFor(`(() => { const card = document.querySelector('[data-maps-mine="' + ${JSON.stringify(started.shareId)} + '"]')
                return card ? { card: card.textContent, none: !!document.getElementById("MapsSharedNone") } : null })()`, {timeout: 5})
            page.click(`[data-maps-stop="${started.shareId}"]`)
            stopped = page.waitFor(`(() => { const vm = (${browse})()
                return !document.querySelector('[data-maps-sharing="' + ${JSON.stringify(started.shareId)} + '"]') && !vm.sending.length && !document.getElementById("m-indicator-locationSharing")
                    ? { mine: vm.myShares.length, watching: vm.watchId === null } : null })()`, {timeout: 10})
            // once the page has closed (its own beforeUnmount run), nothing starts the watch again: a late read that restores
            // a stored share, a share started or stopped, a watch asked for; nor says "sending here"
            closed = page.evaluate(`(async () => {
                const vm = (${browse})()
                let watches = 0
                Object.defineProperty(navigator, "geolocation", { configurable: true, value: {
                    watchPosition() { watches++; return 9 }, getCurrentPosition() { watches++ }, clearWatch() {} } })
                vm.$.type.beforeUnmount.call(vm)
                // a stored list under this session's hash naming a share the page lists as the user's own, and a share in
                // sending: what an open page would resume and note
                vm.effective = Object.assign({}, vm.effective, { locationShares: (vm.effective.locationShares || []).concat([
                    { shareId: "SPEC_LISTED", role: "owner", label: "Listed", thruDate: Date.now() + 3600000, reportIntervalSeconds: 5, audience: [] }]) })
                const key = moqui.scopedKey("moqui.maps.sendingShares." + moqui.webrootVue.userId)
                const seeded = JSON.stringify({ session: vm.sessionHash, shareIds: ["SPEC_LISTED"] })
                window.sessionStorage.setItem(key, seeded)
                vm.startSending("SPEC_CLOSED", { fresh: true })
                vm.restoreSending()
                vm.watchFixes()
                vm.sending = ["SPEC_LISTED"]
                vm.noteSending()
                const stored = window.sessionStorage.getItem(key)
                window.sessionStorage.removeItem(key)
                vm.sending = []
                // an overlay whose answer comes after the page closed leaves the parameters of the page shown by then alone
                const root = moqui.webrootVue
                const { setParameters, currentParameters } = root
                const request = vm.request
                let changed = 0
                root.setParameters = () => { changed++ }
                vm.request = (name) => Promise.resolve(name === "addOverlay" ? { applied: true, featureCount: 1, bounds: [1, 2, 1, 2] } : {})
                root.currentParameters = { fileSource: "of the next page" }
                try {
                    vm.addOverlay()
                    await new Promise((resolve) => setTimeout(resolve, 50))
                } finally { root.setParameters = setParameters; root.currentParameters = currentParameters; vm.request = request }
                return { changed, added: !vm.adding, watches, sending: vm.sending.length, pump: vm.pumpTimer === null || vm.pumpTimer === undefined,
                    hashed: !!vm.sessionHash, storedKept: stored === seeded,
                    note: (moqui.shellIndicators.state.notes || {}).locationSharing || "" }
            })()`)
        } finally {
            // a run that failed on the way leaves no active share: the one the page started is stopped (again, harmlessly);
            // a page too broken for that does not hide the failure that broke it
            try {
                page.evaluate(`(async () => { const vm = (${browse})()
                    const id = vm && vm.shareMade && vm.shareMade.shareId
                    if (id) await vm.request("stopShare", { method: "POST", params: { shareId: id } }).catch(() => null)
                    return true })()`)
            } catch (err) {
                log.warn("MapsBrowseExtent: the share was not stopped at the end: " + (err && err.message ? err.message : err))
            }
        }
        started.configured == true
        started.shareId != null
        /\/location\/[A-Za-z0-9_-]{16}#[A-Za-z0-9_-]{32}$/.test(started.link)
        shown.includes("shown this once")
        started.inApp == false
        started.geo == "geo:45.500000,-122.600000?q=45.500000,-122.600000(Sam%20%26%20Co)"
        drawn.lat == 45.52
        drawn.role == "owner"
        drawn.label == "Spec walk"
        drawn.banner.includes("guest link")
        drawn.feature == true
        panel.card.includes("guest link")
        panel.card.includes("Extend")
        panel.card.includes("Stop")
        panel.none == true
        stopped.watching == true
        chip.text.includes("Sharing location")
        chip.aria == "Sharing location · sending here"
        markup.text.includes("<img src=x>Spec")
        markup.img == false
        failedRead.before == started.shareId
        failedRead.kept == started.shareId
        failedRead.sending == started.shareId
        failedRead.gone == 0
        closed.added == true
        closed.changed == 0
        closed.watches == 0
        closed.sending == 0
        closed.pump == true
        closed.note == ""
        closed.hashed == true
        closed.storedKept == true
    }
})
