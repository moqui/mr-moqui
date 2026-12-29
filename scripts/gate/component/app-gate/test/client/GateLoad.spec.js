// The gate's load step (docs/tools/Gate.md): the app's top GET requests at a multiple of its production peak rate, as
// the walk's account. Only a status of 500 and up, or a transport error, counts as an error. The runner gives the
// request in MOQUI_TEST_GATE and reads the load result from <out>/load/.
const req = JSON.parse(params.gate ?? "{}")

spec({ setupSpec() { if (!req.requests) skip("no gate request: run this spec through ./moq gate") } })

feature("load", {
    timeout: 3600,
    when() {
        const ok = []
        for (let s = 200; s < 500; s++) ok.push(s)
        return load({
            rate: req.rate, users: req.users ?? 20, duration: req.durationSeconds ?? 300, rampUp: 10,
            label: "app gate",
            args: { user: req.user, password: req.password, requests: req.requests, ok },
            setup(user, args) { login(args.user, args.password) },
            scenario(user, args, iteration) {
                const r = args.requests[(user * 7 + iteration) % args.requests.length]
                http.get(r.path, { name: r.name, expect: args.ok, timeout: 60 })
            },
        })
    },
    then(stats) {
        output.write("load.json", stats)
        true
    },
})
