// Compare spec (moqui test-client framework --compare, docs/dev/JS-Test-Client.md#comparing-with-moqui-java): two units
// of length, a conversion between them, conversions both ways, a changed factor, and the deletes, on Moqui Java and on
// MR Moqui. Each step compares the two servers' answers (convertedAmount, for one), then the rows the step left. The
// features run in order.

const METRE = { uomId: "COMPARE_M" }
const CENTIMETRE = { uomId: "COMPARE_CM" }
const CONVERSION = { uomConversionId: "COMPARE_CONV" }

// What an earlier run that stopped part way left behind, on each server.
const clean = () => {
    for (const side of Object.values(both.sides)) {
        side.service("delete#moqui.basic.UomConversion", CONVERSION)
        side.service("delete#moqui.basic.Uom", CENTIMETRE)
        side.service("delete#moqui.basic.Uom", METRE)
    }
}

// Not stepwise: a step whose answers differ still ran on both, so the later steps compare what follows from it.
spec({
    setupSpec() {
        both.allowRows(["moqui.basic.Uom", "moqui.basic.UomConversion"])
        clean()
    },
    cleanupSpec() {
        clean()
        both.endRows()
    },
})

feature("create the unit #uomId", {
    where: [
        { uomId: METRE.uomId, description: "Compare metres" },
        { uomId: CENTIMETRE.uomId, description: "Compare centimetres" },
    ],
    expect({ uomId, description }) {
        both.service("create#moqui.basic.Uom", { uomId, uomTypeEnumId: "UT_LENGTH_MEASURE", description })
        both.rows("moqui.basic.Uom", { uomId })
    },
})

feature("create a conversion of 100 from metres to centimetres", {
    expect() {
        both.service("create#moqui.basic.UomConversion", { ...CONVERSION, uomId: METRE.uomId,
            toUomId: CENTIMETRE.uomId, conversionFactor: "100", fromDate: "2020-01-01 00:00:00" })
        both.rows("moqui.basic.UomConversion", CONVERSION)
    },
})

feature("convert #amount from #uomId to #toUomId", {
    where: [
        { amount: "2", uomId: METRE.uomId, toUomId: CENTIMETRE.uomId },
        { amount: "200", uomId: CENTIMETRE.uomId, toUomId: METRE.uomId },
    ],
    expect({ amount, uomId, toUomId }) {
        both.service("org.moqui.impl.BasicServices.convert#Uom", { uomId, toUomId, amount, effectiveDate: "2026-01-01 00:00:00" })
    },
})

feature("change the conversion factor to 200", {
    expect() {
        both.service("org.moqui.impl.BasicServices.update#UomConversion", { ...CONVERSION, conversionFactor: "200" })
        both.rows("moqui.basic.UomConversion", { uomId: METRE.uomId })
    },
})

feature("convert 2 metres with the new factor", {
    expect() {
        both.service("org.moqui.impl.BasicServices.convert#Uom",
            { ...METRE, toUomId: CENTIMETRE.uomId, amount: "2", effectiveDate: "2026-01-01 00:00:00" })
    },
})

feature("delete the conversion", {
    expect() {
        both.service("delete#moqui.basic.UomConversion", CONVERSION)
        both.rows("moqui.basic.UomConversion", { uomId: METRE.uomId })
    },
})

feature("delete the unit #uomId", {
    where: [CENTIMETRE, METRE],
    expect({ uomId }) {
        both.service("delete#moqui.basic.Uom", { uomId })
        both.rows("moqui.basic.Uom", { uomId })
    },
})
