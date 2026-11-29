// Compare spec (moqui test-client framework --compare, docs/dev/JS-Test-Client.md#comparing-with-moqui-java): the life
// of an enumeration type and one enumeration through Tools > Service > Run, on Moqui Java and on MR Moqui. Each step
// compares the two servers' answers, then the rows the step left. The features run in order, each on the rows of the
// ones before it.

const TYPE = { enumTypeId: "COMPARE_TYPE" }
const ENUM = { enumId: "COMPARE_ENUM" }

// What an earlier run that stopped part way left behind, on each server.
const clean = () => {
    for (const side of Object.values(both.sides)) {
        side.service("delete#moqui.basic.Enumeration", ENUM)
        side.service("delete#moqui.basic.EnumerationType", TYPE)
    }
}

// Not stepwise: a step whose answers differ still ran on both, so the later steps compare what follows from it.
spec({
    setupSpec() {
        both.allowRows(["moqui.basic.EnumerationType", "moqui.basic.Enumeration"])
        clean()
    },
    cleanupSpec() {
        clean()
        both.endRows()
    },
})

feature("create an enumeration type", {
    expect() {
        both.service("create#moqui.basic.EnumerationType", { ...TYPE, description: "Compare enum type" })
        both.rows("moqui.basic.EnumerationType", TYPE)
    },
})

feature("create an enumeration of the type", {
    expect() {
        both.service("create#moqui.basic.Enumeration", { ...ENUM, ...TYPE, description: "Created", sequenceNum: "7" })
        both.rows("moqui.basic.Enumeration", ENUM)
    },
})

feature("a second create of the enumeration is refused and changes no row", {
    expect() {
        both.service("create#moqui.basic.Enumeration", { ...ENUM, ...TYPE, description: "Must not overwrite" })
        both.rows("moqui.basic.Enumeration", ENUM)
    },
})

feature("update the enumeration's description", {
    expect() {
        both.service("update#moqui.basic.Enumeration", { ...ENUM, description: "Updated" })
        both.rows("moqui.basic.Enumeration", ENUM)
    },
})

feature("store the enumeration", {
    expect() {
        both.service("store#moqui.basic.Enumeration", { ...ENUM, description: "Stored" })
        both.rows("moqui.basic.Enumeration", ENUM)
    },
})

feature("delete the enumeration", {
    expect() {
        both.service("delete#moqui.basic.Enumeration", ENUM)
        both.rows("moqui.basic.Enumeration", ENUM)
    },
})

feature("delete the enumeration type", {
    expect() {
        both.service("delete#moqui.basic.EnumerationType", TYPE)
        both.rows("moqui.basic.EnumerationType", TYPE)
    },
})
