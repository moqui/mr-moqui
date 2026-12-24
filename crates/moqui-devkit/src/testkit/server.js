// The server helpers of a spec file (`moqui test`): services, data checks, logins and screen tests in the entered
// execution context. The harness (testkit/run.rs) evaluates this after prelude.js when no client host runs the spec;
// a client spec (`moqui test-client`) gets the host's own globals instead.
(function (g) {
    const define = (name, value) => Object.defineProperty(g, name, { value, writable: true, configurable: true });
    const T = g.__moquiTest;

    // A service call that throws, naming the service and its errors, when the service fails.
    define("call", (name, params) => {
        const before = ec.message.errors.length;
        const out = ec.service.sync().name(name).parameters(params || {}).call();
        const after = ec.message.errors.length;
        if (after > before || out == null) {
            const errors = ec.message.getErrorsString();
            throw new Error(`service ${name} failed${errors ? ": " + errors : ""}`);
        }
        return out;
    });

    // A service as a `moqui operator` command of the system user uid runs it: in a context of its own, with nobody signed
    // in, authorization off and the operator's mark (ec.user.operatorUid()). Throws the service's errors.
    define("operatorCall", (name, params, uid = 0) =>
        JSON.parse(__moquiTestHost.operatorCall(String(name), JSON.stringify(params || {}), uid)));

    // Compare entity XML with the database; the messages of what did not match, which a failure also shows.
    define("checkData", (xml) => {
        const errors = ec.entity.makeDataLoader().xmlText(xml).check();
        for (const error of errors) {
            ec.logger.info(`checkData: ${error}`);
            T.dataErrors.push(error);
        }
        return errors;
    });

    define("login", (username, password) => {
        if (!ec.user.loginUser(username, password == null ? "moqui" : password)) {
            throw new Error(`login of ${username} failed: ${ec.message.getErrorsString() || "a second factor is required"}`);
        }
    });
    define("logout", () => { ec.user.logoutUser(); });

    define("screenTest", (baseScreenPath) => {
        const test = ec.screen.makeTest();
        return baseScreenPath ? test.baseScreenPath(baseScreenPath) : test;
    });

    // The tools for agents of the screen at path (from the webroot, its query the page's parameters), as the current user is
    // offered them: {location, title, skill, tools, size}.
    define("agentTools", (path) => JSON.parse(__moquiTestHost.agentTools(String(path))));
    // Run one, as an agent's call of it once it may run, and return its answer; its refusal or error is thrown. With
    // {preview: true} what its preview says, and null when it has none; with {untold: true} the names of the values given that
    // its preview does not tell whole, which the card of the call then says; with {inverse: true} {value, inverse, messages}, the
    // inverse being what undoes the call; and with {takeBack: inverse} the call is undone, with the answer of its take-back.
    define("agentTool", (path, name, params, options) => JSON.parse(__moquiTestHost.agentTool(String(path), String(name),
        JSON.stringify(params == null ? null : T.plain(params, 0)), JSON.stringify(options == null ? null : T.plain(options, 0)))));

    // Run fn(threadNum, args) on n threads, each with its own execution context. fn runs from its source text in each
    // thread's own engine, so it must not use variables of the spec file; args are copied as JSON.
    define("parallel", (n, fn, args, opts) => {
        if (typeof fn !== "function") throw new Error("parallel needs a function");
        const options = opts || {};
        const out = JSON.parse(__moquiTestHost.parallel(Number(n), String(fn), JSON.stringify(args === undefined ? null : T.plain(args, 0)),
            options.transaction !== false, options.timeout == null ? 120 : Number(options.timeout)));
        if (out.errors.length) throw new Error(`parallel: ${out.errors.length} of ${n} threads failed: ${out.errors.join("; ")}`);
        return out.results;
    });

    // An uploaded file with the text as its content, for the services that take a FileItem: uploadedFile("a.txt", "text", "text/plain").
    // binary true takes each character as a byte (0 to 255), for a picture: uploadedFile("a.png", "\x89PNG...", "image/png", true).
    define("uploadedFile", (fileName, text, contentType, binary) => __moquiTestHost.uploadedFile(String(fileName), String(text == null ? "" : text),
        contentType == null ? "text/plain" : String(contentType), binary === true));

    // A process property, as a conf property is (null clears it): a setting the code under test reads from its
    // properties, such as a feature's switch. Specs run one at a time in a run. Every property a spec changes is put
    // back as it was before the spec when the spec ends (T.restoreProperties, prelude.js); the value it had is kept
    // the first time the spec changes it. The property's value before this change, or null.
    const putProperty = (name, value) => {
        const key = String(name);
        const before = __moquiTestHost.setProperty(key, value == null ? null : String(value));
        if (!T.properties.has(key)) T.properties.set(key, before == null ? null : before);
        return before == null ? null : before;
    };
    // setProperty(name, value): for the rest of the spec, as for a policy switch the spec's features share
    define("setProperty", (name, value) => { putProperty(name, value); });
    // withProperty(name, value, fn): for fn only, then back to what it was (as in one feature of a spec)
    define("withProperty", (name, value, fn) => {
        const before = putProperty(name, value);
        try {
            return fn();
        } finally {
            putProperty(name, before);
        }
    });

    // A conf attribute by its selector, as its environment name sets it over the conf files (null puts back what the
    // files and the environment give): a setting the code under test reads from the conf (plans/archive/Conf-Paths.md §4). Put
    // back when the spec ends, as a property is (T.restoreProperties). What the attribute's environment name held
    // before as a process property, or null.
    const putConf = (selector, value) => {
        const key = String(selector);
        const before = __moquiTestHost.setConf(key, value == null ? null : String(value));
        if (!T.confs.has(key)) T.confs.set(key, before == null ? null : before);
        return before == null ? null : before;
    };
    // setConf(selector, value): for the rest of the spec
    define("setConf", (selector, value) => { putConf(selector, value); });
    // withConf(selector, value, fn): for fn only, then back to what it was
    define("withConf", (selector, value, fn) => {
        const before = putConf(selector, value);
        try {
            return fn();
        } finally {
            putConf(selector, before);
        }
    });

    // withWithheld({permissions, artifactGroups}, fn): fn with the signed-in user's session narrowed by what they would have
    // turned off for agents in Assist settings, as a drawer or terminal run of theirs is. Another user's login in fn is
    // whole, and a login of theirs again as narrow (internalLoginUser) or whole (a password, a key), as in such a run.
    define("withWithheld", (withheld, fn) => {
        const before = __moquiTestHost.setWithheld(JSON.stringify(T.plain(withheld, 0)));
        try {
            return fn();
        } finally {
            __moquiTestHost.setWithheld(before == null ? null : before);
        }
    });

    // signedInAgo(minutes = 0): the session's user signed in as by their password that many minutes ago (null: never), as an
    // operation that asks for a recent sign-in counts it (require#RecentAuth): for a spec's user with no password. An
    // internal login (ec.user.internalLoginUser) is none, and one as another user takes it away.
    define("signedInAgo", (minutes = 0) => {
        if (minutes == null) __moquiTestHost.setSignedInAgo();
        else __moquiTestHost.setSignedInAgo(Number(minutes) * 60000);
    });
    // closedFilters(fn): the entity filters that failed closed while fn ran, each entity and reason once: [{entityName, message}].
    // Such a find answers no records, and the server only logs why.
    define("closedFilters", (fn) => {
        __moquiTestHost.closedFilters(true);
        let closed = null;
        try {
            fn();
        } finally {
            closed = __moquiTestHost.closedFilters(false);
        }
        return JSON.parse(closed);
    });

    // A pause of the spec's thread for ms milliseconds (Atomics.wait on a buffer of its own, which nothing notifies), as
    // a client spec's sleep: a spec polling work on another thread, such as a ServiceJob's run, pauses between looks.
    // ec.factory.waitWorkerPoolEmpty is no pause there: it waits for the service worker pool only, and returns at once
    // while a job runs. A value that is not a finite number throws; a pause is at most a minute (a loop sleeps between
    // looks, it does not wait out its whole deadline in one call).
    define("sleep", (ms) => {
        const millis = Number(ms);
        if (!Number.isFinite(millis)) throw new TypeError(`sleep needs a finite number of milliseconds, not ${ms}`);
        Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, Math.min(60000, Math.max(0, millis)));
    });

    Object.defineProperty(g, "log", { get: () => ec.logger, configurable: true });

    // A spec with database: false sees no entity facade, service calls, or screen tests, even when this run opened a
    // database. ec.resource stays. The error names the option. The engine is one per thread and the next spec does not
    // install ec again, so the saved properties go back when the spec ends.
    T.denyDatabase = () => {
        if (T.databaseDenied) return;
        T.databaseDenied = {
            entity: Object.getOwnPropertyDescriptor(ec, "entity"),
            call: Object.getOwnPropertyDescriptor(g, "call"),
            screenTest: Object.getOwnPropertyDescriptor(g, "screenTest"),
            agentTools: Object.getOwnPropertyDescriptor(g, "agentTools"),
            agentTool: Object.getOwnPropertyDescriptor(g, "agentTool"),
        };
        const deny = (name) => { throw new Error(name + " is not available in a spec with database: false"); };
        Object.defineProperty(ec, "entity", { configurable: true, get() { deny("ec.entity"); } });
        define("call", () => { deny("call"); });
        for (const name of ["screenTest", "agentTools", "agentTool"]) define(name, () => { deny(name); });
    };
    T.restoreDatabase = () => {
        const saved = T.databaseDenied;
        if (!saved) return;
        T.databaseDenied = null;
        // A name that had no own property (one from a prototype) is deleted, so the deny goes and the inherited one shows.
        const put = (target, name, descriptor) => {
            if (descriptor) Object.defineProperty(target, name, descriptor);
            else delete target[name];
        };
        put(ec, "entity", saved.entity);
        put(g, "call", saved.call);
        for (const name of ["screenTest", "agentTools", "agentTool"]) put(g, name, saved[name]);
    };

    // Evaluate source with sandbox as its global. The spec global is the context-stack proxy and stores only data, so
    // a stub that holds a function (sri.write) cannot live there. This function is non-strict: with keeps the sandbox
    // on the scope chain of the functions the source creates, and the shadowed globalThis is what
    // Object.defineProperty(globalThis, ...) writes. A free name the sandbox lacks continues to the real global.
    // quickjs-oxide has no with statement, so it is compiled from text here, and null there.
    const withSandbox = (() => {
        try {
            return (0, eval)(`(function (source, sandbox) {
                const globalThis = sandbox;
                with (sandbox) { return eval(source); }
            })`);
        } catch (error) {
            return null;
        }
    })();
    const IDENTIFIER = /^[A-Za-z_$][\w$]*$/;
    const RESERVED = new Set(["arguments", "await", "break", "case", "catch", "class", "const", "continue", "debugger",
        "default", "delete", "do", "else", "enum", "eval", "export", "extends", "false", "finally", "for", "function",
        "globalThis", "if", "implements", "import", "in", "instanceof", "interface", "let", "new", "null", "package",
        "private", "protected", "public", "return", "static", "super", "switch", "this", "throw", "true", "try",
        "typeof", "var", "void", "while", "with", "yield"]);
    define("runInContext", (source, sandbox) => {
        const box = sandbox == null ? {} : sandbox;
        if (withSandbox) return withSandbox(source, box);
        // Without with (and with eval always indirect there): the source is the body of a function whose parameters
        // are the sandbox's own names (testkit/sandbox.rs), so a bare or var assignment to one binds the parameter,
        // and what the source changed is written back when it ends, however it ends. Its completion value is what
        // eval would give. A known limit: a function the source made sees the names as they were passed, and its
        // later assignments to them stay in it, where with would reach the sandbox.
        const names = Object.keys(box).filter((name) => IDENTIFIER.test(name) && !RESERVED.has(name) &&
            !name.startsWith("__moqui"));
        let body;
        try {
            body = __moquiTestHost.sandboxBody(String(source), names);
        } catch (error) {
            throw new SyntaxError(error.message);
        }
        const run = new Function(...names, "globalThis", "__moquiOut", body);
        const before = names.map((name) => box[name]);
        const out = { value: undefined, after: null };
        try {
            run(...before, box, out);
        } finally {
            // only what the source assigned: a write through globalThis (the sandbox itself) stays
            if (out.after) names.forEach((name, index) => {
                if (out.after[index] !== before[index]) box[name] = out.after[index];
            });
        }
        return out.value;
    });
})(globalThis);
