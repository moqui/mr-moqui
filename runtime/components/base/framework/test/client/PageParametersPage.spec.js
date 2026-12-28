/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The page parameters of an app root in the shell (docs/ui/Qvt-Client.md, "Page parameters"), on the framework's test app
// (test/screen/PageParameterApp.xml): its user has two places, and a page is of one of them.
// Run: moqui test-client framework --serve --spec PageParametersPage
const APP = "/qapps/pageParameterTest"
const PERSON = {user: "sec.page.place", password: "Tamarind-ridge-92!"} // ClientFixtures.spec.js

let page
const open = path => {
    const tab = browser.newPage({...PERSON, reducedMotion: "reduce", timeout: 30})
    // the shell asks for the photo and the calls of apps this person has none of
    tab.allowProblems(/userPhoto|activeCalls/)
    tab.goto(APP + path)
    return tab
}
const shows = (tab, selector, text) =>
    tab.waitFor(([selector, text]) => (document.querySelector(selector) || {}).innerText === text, {arg: [selector, text]})
const address = tab => tab.evaluate(() => location.pathname + location.search)
// what a .qvue screen sends from the page: a post, and an upload by fetch with the page's headers
const sends = tab =>
    tab.evaluate(async () => {
        const url = "/apps/pageParameterTest/Page/keep"
        const posted = await moqui.request(url, {method: "POST", params: {note: "a"}})
        const form = new FormData()
        form.append("photo", new File(["x"], "leak.txt", {type: "text/plain"}))
        form.append("moquiSessionToken", moqui.sessionToken)
        const uploaded = await (await fetch(url, {method: "POST", body: form, headers: moqui.tabHeaders()})).json()
        return [posted.json.testPlaceId, uploaded.testPlaceId, uploaded.file].join()
    })

spec({
    setupSpec() {
        page = open("/Page?testPlaceId=PLACE_B")
    },
    cleanupSpec() {
        page.close()
    }
})

feature("a page keeps what it was opened for in what it asks, sends and links to", {
    expect() {
        shows(page, "#PlaceAsked", "PLACE_B") == true
        sends(page) == "PLACE_B,PLACE_B,leak.txt"
        // the shell's data may come after the page's own
        page.waitFor(() => moqui.webrootVue.shellApps.some(app => app.name === "pageParameterTest")) == true
    }
})

feature("a link of the app that names no place opens in the page, with the place of the page", {
    when() {
        page.evaluate(() => {
            window.mine = true
            document.querySelector("#ToFind").click()
            return true
        })
    },
    then() {
        shows(page, "#PlaceOfPage", "PLACE_B") == true
        page.evaluate(() => window.mine) == true
        address(page) == APP + "/Find?testPlaceId=PLACE_B"
    }
})

feature("a form of the page writes for its place", {
    when() {
        page.evaluate(() => {
            window.said = []
            const notify = moqui.notifyMessages
            moqui.notifyMessages = (messages, ...rest) => {
                said.push(JSON.stringify(messages))
                return notify(messages, ...rest)
            }
            document.querySelector("#NoteForm").requestSubmit()
            return true
        })
    },
    then() {
        page.waitFor(() => window.said.some(text => text.includes("Saved in PLACE_B"))) == true
    }
})

feature("a link that names another place opens a new page, and Back is the page of before", {
    when() {
        page.evaluate(() => {
            window.mine = true
            moqui.webrootVue.setUrl("/apps/pageParameterTest/Find?testPlaceId=PLACE_A")
            return true
        })
        shows(page, "#PlaceOfPage", "PLACE_A")
        const other = page.evaluate(() => window.mine === undefined && moqui.pageParameters.testPlaceId)
        page.evaluate(() => {
            history.back()
            return true
        })
        return {other}
    },
    then({other}) {
        other == "PLACE_A"
        shows(page, "#PlaceOfPage", "PLACE_B") == true
        address(page) == APP + "/Find?testPlaceId=PLACE_B"
    }
})

feature("two tabs on two places each stay on theirs, and one opened with none says the one it got", {
    when() {
        const second = open("/Page")
        shows(second, "#PlaceAsked", "PLACE_A")
        const told = {address: address(second), first: sends(page), second: sends(second)}
        second.close()
        return told
    },
    then({address, first, second}) {
        address == APP + "/Page?testPlaceId=PLACE_A"
        first == "PLACE_B,PLACE_B,leak.txt"
        second == "PLACE_A,PLACE_A,leak.txt"
    }
})

feature("the app is in the App List, though it takes a parameter", {
    expect() {
        // the page alone, as the menu of the pages around it lists the apps too
        session(PERSON).get("/apps/AppList?lastStandalone=true").text.includes("/apps/pageParameterTest") == true
    }
})

feature("a write that names no place, two, or one the user does not have, is refused and says what to do", {
    when() {
        const person = session(PERSON)
        const keep = (form, headers) => person.post("/apps/pageParameterTest/Page/keep", {form, accept: "json", headers}).text
        return {
            none: keep({note: "a"}),
            two: keep({note: "a", testPlaceId: "PLACE_A"}, {"X-Moqui-Page-Parameters": "testPlaceId=PLACE_B"}),
            gone: keep({note: "a"}, {"X-Moqui-Page-Parameters": "testPlaceId=PLACE_GONE"})
        }
    },
    then({none, two, gone}) {
        none.includes("Open this page again") == true
        two.includes("Open this page again") == true
        gone.includes("Open this page again") == true
    }
})
