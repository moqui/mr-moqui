// The globals of a journey file (moqui journey, journey.rs, docs/dev/JS-Test-Client.md "Journeys"), evaluated after the
// client prelude: journey(opts, fn) is the file's one feature, a page opened at the run's viewport; step(name, fn) is
// one user action, after which the host settles the page and records what it shows; volatile(value) marks a value that
// changes from run to run, and generatedName(prefix) makes a name unique to the run. Both are written as placeholders.
(function (g) {
    const define = (name, value) => Object.defineProperty(g, name, { value, writable: true, configurable: true });
    const host = (name, args) => JSON.parse(__moquiTestHost.call(name, JSON.stringify(args === undefined ? null : args)));
    const STOP = Object.freeze({ journeyStop: true });
    const patternOf = (value) => value instanceof RegExp ? { re: value.source, flags: value.flags } : { s: String(value) };
    let current = null;

    // journey({ user, password, expectErrors }, (page) => { step(...); ... }): expectErrors are the page problems
    // (text or patterns) the journey expects, which then fail nothing.
    define("journey", (opts, fn) => {
        if (typeof opts === "function") { fn = opts; opts = {}; }
        if (typeof fn !== "function") throw new Error("journey needs a function of the page");
        const o = opts && typeof opts === "object" ? opts : {};
        const config = host("journey.config");
        feature(config.name, {
            "expect$pa"() {
                const pageOpts = { user: o.user == null ? null : String(o.user),
                    password: o.password == null ? null : String(o.password), viewport: config.viewport,
                    colorScheme: config.colorScheme || "light" };
                if (config.reducedMotion) pageOpts.reducedMotion = "reduce";
                const page = browser.newPage(pageOpts);
                host("journey.begin", { page: page.id });
                for (const error of Array.from(o.expectErrors || [])) host("journey.allow", Object.assign({ page: page.id }, patternOf(error)));
                current = { page };
                let failed = true;
                try {
                    fn(page);
                    failed = false;
                } catch (e) {
                    if (e !== STOP) throw e;
                    failed = false;
                } finally {
                    current = null;
                    host("journey.end", { failed });
                }
            },
        });
    });

    // step(name, fn): fn(page) is one user action; then the host settles the page and records the step.
    define("step", (name, fn) => {
        if (!current) throw new Error("step() runs inside journey()");
        if (typeof fn !== "function") throw new Error("step needs a name and a function");
        const begun = host("journey.stepBegin", { page: current.page.id, name: String(name) });
        if (begun.stop) throw STOP;
        fn(current.page);
        host("journey.stepEnd", { page: current.page.id });
    });

    define("volatile", (value) => { host("journey.volatile", patternOf(value)); return value; });
    define("generatedName", (prefix) => host("journey.name", { prefix: prefix == null ? "" : String(prefix) }));
})(globalThis);
