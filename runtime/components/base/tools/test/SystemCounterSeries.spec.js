// The System home's sparklines: moqui.tools.SystemHomeServices.get#CounterSeries, the series of each gauge from the
// otel_metrics dataset. Its script runs over report answers of its own, since no telemetry runs under moqui test. A
// utilization gauge's values are decimals and a count's are numbers: each comes back as a JavaScript number. Number() of
// a decimal threw ("decimal valueOf is not supported"), so the load, memory and disk series were left out and their
// cards showed no sparkline (the desktop exit checks, the KDE run).
// Run: ./moq test tools --spec SystemCounterSeries

feature("each gauge's series comes back as numbers, decimals and counts alike, with its gaps", {
    when() {
        const source = ec.resource.getLocationText("component://tools/service/moqui/tools/SystemHomeServices.xml")
        const service = source.slice(source.indexOf('noun="CounterSeries"'))
        const script = /<actions><script><!\[CDATA\[([\s\S]*?)\]\]><\/script><\/actions>/.exec(service)[1]
        // the bucket values the report engine answers for each gauge
        const values = {
            "moqui.system.cpu.load.utilization": [toDecimal("0.25"), null, toDecimal("0.5")],
            "moqui.process.memory.utilization": [toDecimal("0.0125"), toDecimal("0.02"), ""],
            "system.filesystem.utilization": [toDecimal("0.7"), toDecimal("0.71"), toDecimal("0.72")],
            "moqui.service.pool.active": [0, 2, 1],
            "moqui.db.pool.checked_out": [null, null, null]
        }
        const answer = (name, parameters) => {
            if (name === "org.moqui.report.ReportServices.list#Datasets") return {datasets: [{id: "otel_metrics"}]}
            const metric = /name:"([^"]+)"/.exec(parameters.query.queryString)[1]
            return {frames: [{fields: [{name: "time", values: [1, 2, 3]}, {name: "value", values: values[metric]}]}]}
        }
        const logged = []
        const state = {
            ec: {
                service: {sync: () => ({name: (name) => ({
                    parameters: (parameters) => ({call: () => answer(name, parameters)}),
                    call: () => answer(name, {})
                })})},
                message: {hasError: () => false, clearErrors: () => {}},
                logger: {warn: (message) => logged.push(String(message)), error: (message) => logged.push(String(message))}
            },
            context: {from: "now-1h"}, instanceId: null, series: null
        }
        runInContext(script, state)
        return {series: state.series || {}, logged: logged.join(" | ")}
    },
    then({series, logged}) {
        logged == ""
        JSON.stringify(series.load) == "[0.25,null,0.5]"
        JSON.stringify(series.memory) == "[0.0125,0.02,null]"
        JSON.stringify(series.disk) == "[0.7,0.71,0.72]"
        JSON.stringify(series.workers) == "[0,2,1]"
        // a gauge with no value in the period is left out
        series.pool === undefined
    }
})
