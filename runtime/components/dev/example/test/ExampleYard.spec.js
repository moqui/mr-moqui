// The app of the example mod (mod/example-yard): its source counts the rows of the list it leads to, for who may open that list, and what mod.json, the room
// and the walk name is there. That the town takes the mod is mr-three's to test, where both are installed (ModsVisit of its acceptance suite).
const MOD = "component://example/mod/example-yard/"
const json = path => JSON.parse(ec.resource.getLocationReference(MOD + path).getText())
const call = (name, parameters) =>
    ec.service
        .sync()
        .name("org.moqui.ui.ShellServices." + name)
        .parameters({hook: "world-source", ...parameters})
        .disableAuthz()
        .call()
const sources = () =>
    Array.from(call("get#Providers", {})?.providerList || [], ({sourceId}) => sourceId).filter(id =>
        id.startsWith("exampleyard.")
    )

spec({
    setupSpec() {
        login("john.doe")
    }
})

feature("a reading of the yard is the number of rows of the list it opens, and nobody without the app is asked", {
    when() {
        const {results} = call("call#Providers", {sourceId: "exampleyard.door.open"}),
            [
                {
                    readings: [reading]
                }
            ] = Array.from(results),
            [page, shown] = ["csv", "html"].map(renderMode =>
                ec.screen
                    .makeTest()
                    .baseScreenPath("apps/exampleYard")
                    .render("Work", {...reading.parameters, renderMode}, null)
            ),
            mine = sources()
        login("joe@public.com")
        const theirs = sources()
        login("john.doe")
        return {reading, page: page.output, all: /<a [^>]*>\s*Show all/.exec(shown.output)?.[0], mine, theirs}
    },
    then({reading, page, all, mine, theirs}) {
        assert.deepEqual(
            mine,
            ["door", "room", "hud"].map(place => `exampleyard.${place}.open`)
        )
        assert.deepEqual(theirs, [])
        assert.equal(reading.state, "ok")
        assert.equal(reading.value, page.trim().split("\n").length - 1)
        assert.equal(reading.rows.length, 3)
        assert.ok(!page.includes("Legacy import"))
        // the way out of the filter does not take it along
        assert.match(all, /href="[^"]*Work/)
        assert.ok(!all.includes("isOpen=Y"), all)
    }
})

feature(
    "what the mod's files name is there: the sources, the pages, the station of the walk and of who stands there, and the files of the browser",
    {
        expect() {
            const manifest = json("mod.json"),
                room = json("world/exampleyard.json"),
                walk = json("walks/example-yard.json"),
                station = json("cast/folding-rule/station.json"),
                told = ec.resource.script(MOD + "rooms/exampleyard.js"),
                stations = room.stations.map(({id}) => id),
                pages = [
                    ...room.stations.flatMap(({screens}) => screens).map(name => "exampleYard/" + name),
                    ...walk.stops.flatMap(stop => (stop.try ? [stop.try.screen] : [])),
                    station.fallback
                ]
            assert.deepEqual([room.space, room.of], [manifest.houses[0].id, manifest.app])
            assert.deepEqual(
                manifest.sources.filter(name => !sources().includes(name)),
                []
            )
            assert.deepEqual(
                Object.keys(told.sources).filter(name => !sources().includes(name)),
                []
            )
            assert.deepEqual(
                pages.filter(path => ec.screen.pathTarget("", "apps/" + path) !== "screen"),
                []
            )
            assert.deepEqual(
                walk.stops.filter(stop => stop.station && !stations.includes(stop.station)),
                []
            )
            assert.ok(room.characters.some(({id}) => id === station.at.character))
            // each reading that lies on a station has its words
            assert.deepEqual(
                room.decorations.filter(({reading}) => !told.words[reading]),
                []
            )
            assert.deepEqual(
                manifest.client.filter(
                    path => !ec.resource.getLocationReference("component://example/screen/exampleyardstatic/" + path).exists
                ),
                []
            )
            const agent = ec.entity.find("moqui.agent.AgentDefinition").condition("agentId", station.agentId).disableAuthz().one()
            assert.deepEqual([agent.instructionsLocation, agent.isListed], [MOD + "cast/folding-rule/AGENT.md", "N"])
        }
    }
)
