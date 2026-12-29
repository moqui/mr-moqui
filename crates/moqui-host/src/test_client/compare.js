// The `both` global of a `moqui test-client --compare` run (docs/dev/JS-Test-Client.md#comparing-with-moqui-java),
// after the client prelude: each step runs on a Moqui Java server (--param java=URL) and on the run's server, and the
// step fails where the two answers differ. A spec holds no expected values: Java's answer is the expectation. The
// component's test/compare/rules.json masks what differs by design (stamps) and lists the reviewed differences.
(function (g) {
    const define = (name, value) => Object.defineProperty(g, name, { value, writable: true, configurable: true });
    const note = (text) => __moquiTestHost.call("case.note", JSON.stringify({ text: String(text) }));
    const ERROR_KEYS = ["errors", "errorMessages", "error"];
    const SIDES = ["java", "rust"];

    // rules.json: fields (masked wherever they are), entityFields ({ entity: [field] }, masked in its rows) and known
    // ([{ step, feature, path, reason }]: a difference at path or under it (anywhere with no path), in that step (any
    // with no step), in a feature whose name contains feature (any with no feature)).
    let rules = null;
    const rulesOf = () => {
        if (rules) return rules;
        let text = null;
        try { text = files.read("test/compare/rules.json"); } catch (e) { /* no rules: nothing masked */ }
        const read = text ? JSON.parse(text) : {};
        rules = { fields: read.fields || [], entityFields: read.entityFields || {}, known: read.known || [] };
        return rules;
    };

    // One session on each server, signed in through the login form, which both have.
    let signedIn = null;
    const sides = () => {
        if (signedIn) return signedIn;
        if (!params.java) {
            skip("needs a Moqui Java server to compare with: --param java=http://localhost:8080 " +
                "(docs/dev/JS-Test-Client.md#comparing-with-moqui-java)");
        }
        const user = params.user || "john.doe";
        const password = params.password || "moqui";
        const urls = { java: String(params.java), rust: server.url };
        const opened = {};
        for (const name of SIDES) {
            const s = name === "rust" ? session() : session({ server: urls[name] });
            s.formLogin(user, password);
            // a failed login redirects too: the screen the services run from must open
            const screen = s.get("/apps/tools/Service/ServiceRun");
            if (screen.status !== 200) {
                throw new Error(`${name} (${urls[name]}): ${user} could not open Tools > Service > Run after the login: ` +
                    `HTTP ${screen.status}${screen.location ? " to " + screen.location : ""}`);
            }
            const side = { name, url: urls[name], http: s, reader: s };
            if (name === "rust") {
                // rows are read over /rest/e1 as the fixtures' catch-all entity viewer (test/ClientFixtures.spec.js)
                const reader = session();
                const readerUser = params.rustRowsUser || "sec.ent.all";
                try {
                    reader.login(readerUser, params.rustRowsPassword || "Jasper-ridge-60!");
                } catch (e) {
                    throw new Error(`rust: ${e.message}: rows are read as ${readerUser}, a fixture of ` +
                        "framework/test/ClientFixtures.spec.js (--serve runs it; else moqui test framework --spec ClientFixtures --db existing)");
                }
                side.reader = reader;
            }
            // the side's own steps, not compared: a spec's setup and cleanup
            side.service = (service, parameters) => runService(side, String(service), parameters);
            side.rows = (entity, conditions) => readRows(side, String(entity), conditions);
            opened[name] = Object.freeze(side);
        }
        signedIn = opened;
        return signedIn;
    };

    // The body as JSON, else its text; null when empty. An empty object is null too: a service with no outputs
    // answers {} on one engine and an empty body on the other, and both say the same.
    const bodyOf = (res) => {
        const text = res.text || "";
        if (!text.trim()) return null;
        let body;
        try { body = JSON.parse(text); } catch (e) { return text.slice(0, 4000); }
        const empty = body && typeof body === "object" && !Array.isArray(body) && Object.keys(body).length === 0;
        return empty ? null : body;
    };
    const textParams = (parameters) => {
        const out = {};
        for (const [key, value] of Object.entries(parameters || {})) out[key] = value == null ? "" : String(value);
        return out;
    };

    // A copy without the masked fields and without null values (one engine leaves a null field out, the other
    // answers it as null).
    const masked = (value, fields) => {
        if (Array.isArray(value)) return value.map((item) => masked(item, fields));
        if (value && typeof value === "object") {
            const out = {};
            for (const key of Object.keys(value).sort()) {
                if (fields.has(key) || value[key] == null) continue;
                out[key] = masked(value[key], fields);
            }
            return out;
        }
        return value;
    };
    const differences = (a, b, path, out) => {
        if (out.length >= 20) return out;
        const isObject = (v) => v && typeof v === "object";
        if (Array.isArray(a) && Array.isArray(b)) {
            if (a.length !== b.length) out.push({ path: `${path}.length`, java: a.length, rust: b.length });
            for (let i = 0; i < Math.min(a.length, b.length); i++) differences(a[i], b[i], `${path}[${i}]`, out);
        } else if (isObject(a) && isObject(b) && !Array.isArray(a) && !Array.isArray(b)) {
            for (const key of [...new Set([...Object.keys(a), ...Object.keys(b)])].sort()) {
                differences(a[key], b[key], path ? `${path}.${key}` : key, out);
            }
        } else if (JSON.stringify(a) !== JSON.stringify(b)) {
            out.push({ path, java: a, rust: b });
        }
        return out;
    };
    // A redirect on the side's own server as a path, so that the two servers' origins do not differ.
    const locationOf = (side, location) => {
        if (!location) return null;
        const origin = side.url.replace(/^(https?:\/\/[^/]+).*$/, "$1");
        return location.startsWith(origin) ? location.slice(origin.length) || "/" : location;
    };
    const under = (path, prefix) => path === prefix || path.startsWith(prefix + ".") || path.startsWith(prefix + "[");
    const shown = (value) => value === undefined ? "(none)" : __moquiTest.display(value, 200);

    // The two answers of a step, masked and compared: a known difference is a note under the feature, any other fails
    // the feature with each path and both values.
    const check = (step, answers, extraFields) => {
        const r = rulesOf();
        const fields = new Set([...r.fields, ...(extraFields || [])]);
        const java = masked(answers.java, fields);
        const rust = masked(answers.rust, fields);
        const found = differences(java, rust, "", []);
        const unknown = [];
        const notes = new Map();
        for (const d of found) {
            const feature = String(__moquiTest.caseName || "");
            const known = r.known.find((k) => (!k.step || k.step === step) && (!k.feature || feature.includes(k.feature))
                && (k.path == null || under(d.path, String(k.path))));
            if (known) notes.set(known, [...(notes.get(known) || []), d.path || "(the answer)"]);
            else unknown.push(d);
        }
        for (const [known, paths] of notes) note(`known difference, ${step} (${paths.join(", ")}): ${known.reason}`);
        assert(unknown.length === 0, `${step}: Java and MR Moqui differ\n` +
            unknown.map((d) => `  ${d.path || "(the answer)"}: java ${shown(d.java)}, rust ${shown(d.rust)}`).join("\n"));
        return Object.freeze({ java: answers.java, rust: answers.rust });
    };

    // Run a service as Tools > Service > Run does (its runJson transition): { status, ok, body }, the body the
    // service's outputs or its errors, ok a 2xx answer without errors.
    const runService = (side, name, parameters) => {
        const s = side.http;
        s.get("/apps/tools/Service/ServiceRun", { params: { serviceName: name } });
        const form = Object.assign({ moquiFormName: "ServiceParameters", serviceName: name, submitButton: "submitButton" },
            textParams(parameters));
        const token = s.token();
        if (token) form.moquiSessionToken = token;
        const res = s.post("/apps/tools/Service/ServiceRun/runJson", { form, accept: "json",
            headers: { "X-Requested-With": "XMLHttpRequest" } });
        const body = bodyOf(res);
        const failed = res.status < 200 || res.status >= 300
            || (body && typeof body === "object" && ERROR_KEYS.some((key) => body[key]));
        const answer = { status: res.status, ok: !failed, body };
        if (res.location) answer.location = locationOf(side, res.location);
        return answer;
    };

    // The rows of an entity that match conditions, over the entity REST API, in a stable order.
    const readRows = (side, entity, conditions) => {
        const res = side.reader.get(`/rest/e1/${entity}`, { params: textParams(conditions), accept: "json" });
        const body = bodyOf(res);
        const rows = Array.isArray(body) ? body : body == null ? [] : [body];
        const sorted = rows.slice().sort((a, b) => JSON.stringify(masked(a, new Set())) < JSON.stringify(masked(b, new Set())) ? -1 : 1);
        // a full primary key reads one record, which is a 404 when there is none
        if (res.status === 404) return { rows: [] };
        return res.status === 200 ? { rows: sorted } : { status: res.status, body };
    };

    const each = (fn) => {
        const opened = sides();
        const answers = {};
        for (const name of SIDES) answers[name] = fn(opened[name]);
        return answers;
    };

    // View on the entities a spec reads over /rest/e1 on Java, for params.userGroup (ADMIN by default), which Java does
    // not grant: an artifact group of the spec's entities, removed by endRows. MR Moqui reads them as sec.ent.all.
    const ROWS_GROUP = "COMPARE_ROWS";
    let rowEntities = [];
    const endRows = () => {
        for (const side of [sides().java]) {
            side.service("delete#moqui.security.ArtifactAuthz", { artifactAuthzId: ROWS_GROUP });
            for (const entity of rowEntities) {
                side.service("delete#moqui.security.ArtifactGroupMember",
                    { artifactGroupId: ROWS_GROUP, artifactName: entity, artifactTypeEnumId: "AT_ENTITY" });
            }
            side.service("delete#moqui.security.ArtifactGroup", { artifactGroupId: ROWS_GROUP });
        }
    };
    const allowRows = (entities) => {
        rowEntities = (entities || []).map(String);
        for (const side of [sides().java]) {
            const ran = [side.service("store#moqui.security.ArtifactGroup",
                { artifactGroupId: ROWS_GROUP, description: "Read by the compare specs (moqui test-client --compare)" })];
            for (const entity of rowEntities) {
                ran.push(side.service("store#moqui.security.ArtifactGroupMember", { artifactGroupId: ROWS_GROUP,
                    artifactName: entity, artifactTypeEnumId: "AT_ENTITY", nameIsPattern: "N", inheritAuthz: "N" }));
            }
            ran.push(side.service("store#moqui.security.ArtifactAuthz", { artifactAuthzId: ROWS_GROUP,
                userGroupId: params.userGroup || "ADMIN", artifactGroupId: ROWS_GROUP, authzTypeEnumId: "AUTHZT_ALLOW",
                authzActionEnumId: "AUTHZA_VIEW" }));
            const refused = ran.find((answer) => !answer.ok);
            if (refused) throw new Error(`${side.name}: the view on ${rowEntities.join(", ")} was not granted: ` +
                JSON.stringify(refused.body).slice(0, 300));
        }
    };

    define("both", Object.freeze({
        // View over /rest/e1 on these entities for the user's group on Java (setupSpec), and its removal (cleanupSpec):
        // Java does not grant it to an admin.
        allowRows(entities) { allowRows(entities); },
        endRows() { endRows(); },
        // Sign in on both servers now (it happens on the first step otherwise): params.user, params.password
        // (MOQUI_TEST_PASSWORD), john.doe and moqui by default. Skips when there is no --param java.
        login() { return sides(); },
        // The servers: { java: { name, url, http, service(name, parameters), rows(entity, conditions) }, rust: {...} },
        // http a signed-in session; the side's service and rows are not compared, for a spec's setup and cleanup.
        get sides() { return sides(); },
        // A service on both; the answers compared.
        service(name, parameters) {
            const n = String(name);
            return check(`service ${n}`, each((side) => runService(side, n, parameters)));
        },
        // The rows of entity matching conditions on both, compared without rules.entityFields[entity].
        rows(entity, conditions) {
            const e = String(entity);
            return check(`rows ${e}`, each((side) => readRows(side, e, conditions)), rulesOf().entityFields[e]);
        },
        // GET path on both: the status, the redirect and the body (JSON, else text) compared.
        get(path, opts) {
            const p = String(path);
            return check(`get ${p}`, each((side) => {
                const res = side.http.get(p, opts);
                const answer = { status: res.status, body: bodyOf(res) };
                if (res.location) answer.location = locationOf(side, res.location);
                return answer;
            }));
        },
        // fn(side) on both, its answers compared under the step name label.
        same(label, fn) {
            if (typeof fn !== "function") throw new Error("both.same needs a label and a function");
            return check(String(label), each(fn));
        },
    }));
})(globalThis);
