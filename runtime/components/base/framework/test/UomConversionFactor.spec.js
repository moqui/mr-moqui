// The conversion in effect between two units (org.moqui.impl.BasicServices.get#UomConversionFactor, which convert#Uom and
// the conversions of Mantle read; Big-Reviews1 3.9): the direct row, else the inverse one (reverse), the row's own factor
// and offset; of two rows that start at the same moment the one of the greater uomConversionId; a direct row before an
// inverse one; an ended row not at all; and nothing (all null) for units no row relates. The spec's own units, and the
// imperial volumes, the troy ounce and Mach of UnitData.xml.
// Run: ./moq test framework --spec UomConversionFactor
const S = "org.moqui.impl.BasicServices."
const units = ["UCF_M", "UCF_CM", "UCF_KM", "UCF_MM", "UCF_IN", "UCF_FT", "UCF_C", "UCF_F", "UCF_YD"]
const day = "2026-06-01 12:00:00"

function factor(uomId, toUomId, effectiveDate = day) {
    const out = call(S + "get#UomConversionFactor", {uomId, toUomId, effectiveDate}) || {}
    return {
        factor: out.factor == null ? null : String(out.factor),
        offset: out.offset == null ? null : String(out.offset),
        uomConversionId: out.uomConversionId ?? null,
        reverse: out.reverse,
        fromDate: out.fromDate ?? null
    }
}
function converted(uomId, toUomId, amount) {
    ec.message.pushErrors()
    try {
        const out = call(S + "convert#Uom", {uomId, toUomId, amount, effectiveDate: day}) || {}
        return ec.message.hasError() ? "error: " + ec.message.getErrorsString() : out.convertedAmount.toNumber()
    } catch (error) {
        return "error: " + (error.message || error)
    } finally {
        ec.message.clearErrors()
        ec.message.popErrors()
    }
}
function conversion(uomConversionId, uomId, toUomId, conversionFactor, more = {}) {
    call("create#moqui.basic.UomConversion", Object.assign({uomConversionId, uomId, toUomId, conversionFactor}, more))
}

spec({
    setupSpec() {
        login("john.doe")
        ec.artifactExecution.disableAuthz()
        for (const uomId of units)
            call("create#moqui.basic.Uom", {uomId, uomTypeEnumId: "UT_LENGTH_MEASURE", description: "Spec " + uomId})
        conversion("UCF_M_CM", "UCF_M", "UCF_CM", "100", {fromDate: "2020-01-01 00:00:00"})
        // two rows from the same moment: the greater id wins
        conversion("UCF_KM_A", "UCF_KM", "UCF_M", "1000", {fromDate: "2020-01-01 00:00:00"})
        conversion("UCF_KM_B", "UCF_KM", "UCF_M", "1001", {fromDate: "2020-01-01 00:00:00"})
        // a later start wins over an earlier one; an ended row is not read
        conversion("UCF_MM_OLD", "UCF_MM", "UCF_CM", "0.2", {fromDate: "2020-01-01 00:00:00"})
        conversion("UCF_MM_NEW", "UCF_MM", "UCF_CM", "0.1", {fromDate: "2025-01-01 00:00:00"})
        conversion("UCF_MM_ENDED", "UCF_MM", "UCF_CM", "0.3", {fromDate: "2026-01-01 00:00:00", thruDate: "2026-02-01 00:00:00"})
        // both ways: each direction reads its own row
        conversion("UCF_FT_IN", "UCF_FT", "UCF_IN", "12", {fromDate: "2020-01-01 00:00:00"})
        conversion("UCF_IN_FT", "UCF_IN", "UCF_FT", "0.0833", {fromDate: "2020-01-01 00:00:00"})
        // a factor and an offset
        conversion("UCF_C_F", "UCF_C", "UCF_F", "1.8", {conversionOffset: "32", fromDate: "2020-01-01 00:00:00"})
    },
    setup() {
        ec.artifactExecution.disableAuthz()
    },
    cleanup() {
        ec.artifactExecution.enableAuthz()
    }
})

feature("the direct row's factor, and convert#Uom multiplies by it", {
    when() {
        return {direct: factor("UCF_M", "UCF_CM"), amount: converted("UCF_M", "UCF_CM", 2)}
    },
    then({direct, amount}) {
        direct.factor == "100"
        direct.reverse == false
        direct.uomConversionId == "UCF_M_CM"
        direct.fromDate != null
        amount == 200
    }
})

feature("the inverse row's own factor with reverse, and convert#Uom divides by it", {
    when() {
        return {inverse: factor("UCF_CM", "UCF_M"), amount: converted("UCF_CM", "UCF_M", 250)}
    },
    then({inverse, amount}) {
        inverse.factor == "100"
        inverse.reverse == true
        inverse.uomConversionId == "UCF_M_CM"
        amount == 2.5
    }
})

feature("a tie: the greater id of two rows from the same moment, a later start, a direct row before an inverse one", {
    when() {
        return {
            tie: factor("UCF_KM", "UCF_M"),
            tieBack: factor("UCF_M", "UCF_KM"),
            tieAmount: converted("UCF_KM", "UCF_M", 1),
            later: factor("UCF_MM", "UCF_CM"),
            ended: factor("UCF_MM", "UCF_CM", "2026-01-15 00:00:00"),
            earlier: factor("UCF_MM", "UCF_CM", "2021-01-01 00:00:00"),
            forward: factor("UCF_FT", "UCF_IN"),
            backward: factor("UCF_IN", "UCF_FT")
        }
    },
    then({tie, tieBack, tieAmount, later, ended, earlier, forward, backward}) {
        tie.uomConversionId == "UCF_KM_B"
        tieBack.uomConversionId == "UCF_KM_B"
        tieBack.reverse == true
        tieAmount == 1001
        later.uomConversionId == "UCF_MM_NEW"
        // the row ended on Feb 1 is in effect on Jan 15 and the latest start then
        ended.uomConversionId == "UCF_MM_ENDED"
        earlier.uomConversionId == "UCF_MM_OLD"
        forward.uomConversionId == "UCF_FT_IN"
        forward.reverse == false
        backward.uomConversionId == "UCF_IN_FT"
        backward.reverse == false
    }
})

feature("an offset: forward adds it after the factor, reverse takes it off before dividing", {
    when() {
        return {forward: factor("UCF_C", "UCF_F"), hot: converted("UCF_C", "UCF_F", 100), back: converted("UCF_F", "UCF_C", 212)}
    },
    then({forward, hot, back}) {
        forward.factor == "1.8"
        forward.offset == "32"
        hot == 212
        back == 100
    }
})

feature("none: all empty for units no row relates, the same unit a factor of 1, and convert#Uom refuses", {
    when() {
        return {none: factor("UCF_M", "UCF_YD"), same: factor("UCF_M", "UCF_M"), amount: converted("UCF_M", "UCF_YD", 1)}
    },
    then({none, same, amount}) {
        none.factor == null
        none.offset == null
        none.uomConversionId == null
        none.reverse == false
        none.fromDate == null
        same.factor == "1"
        same.uomConversionId == null
        amount.startsWith("error: ")
    }
})

feature("the imperial volumes shipped: a gallon is 4.54609 litres, also in cubic metres and as its 160 fluid ounces", {
    when() {
        return {
            cubicMetres: converted("VLIQ_galUK", "VDRY_m3", 1000),
            ounces: converted("VLIQ_ozUK", "VLIQ_L", 160)
        }
    },
    then({cubicMetres, ounces}) {
        cubicMetres == 4.54609
        ounces == 4.54609
    }
})

feature("the troy ounce shipped: 175 are 12 pounds (avoirdupois), and as many grams by either row", {
    when() {
        return {
            pounds: converted("WT_oz_tr", "WT_lb", 175),
            grams: converted("WT_oz_tr", "WT_g", 175)
        }
    },
    then({pounds, grams}) {
        Math.abs(pounds - 12) < 0.000001
        Math.abs(grams - 12 * 453.59237) < 0.0001
    }
})

feature("Mach 1 shipped: the speed of sound at sea level, 340.29 metres a second", {
    when() {
        return {mach: converted("VEL_M", "VEL_m_s", 1)}
    },
    then({mach}) {
        mach == 340.29
    }
})
