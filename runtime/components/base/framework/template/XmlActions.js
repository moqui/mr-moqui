/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

// One function per concrete xml-actions element. The Rust walker calls
// macros[name](node, children). Node is {name, attrs, text, children}.
// Each child already has its rendered source. Statements use bare names.
//
// This file is a function of the support object from TemplateSupport.js,
// which describes the macro kinds (stmt, expr, chain, macro) and the js tag.
// A macro computes its pieces first, then returns one template. Multi-line
// statements use js so the template reads like the generated code; its
// nesting is by indentation of the template, not by spaces in the output.
(function (T) {
    "use strict";

    const { attr, has, attrOrNull, jsString, child, childrenNamed, sourcesOf, bodyOf, joinPresent, raw, unraw, js } = T;
    const { stmt, expr, chain, macro, noops } = T;

    // Localized, then expanded: what Java's template passes to ec.resource.expand (messages, asserts, log text).
    const expandExpr = (text) => `ec.resource.expand(${jsString(text)})`;

    // What Java's template writes as a GString (a set's value and default-value, a field-map value, a compare value,
    // a name): expanded with no localization, and a literal when there is nothing to expand
    // (plans/archive/Profiling3.md W14, D1). A text with no `$`, or only a trailing one, is unchanged by an expand.
    const literalOrExpand = (text) => {
        const value = text == null ? "" : String(text);
        if (value.indexOf("$") >= 0 && value.charAt(value.length - 1) !== "$") {
            return `ec.resource.expandNoL10n(${jsString(value)})`;
        }
        return jsString(value);
    };

    // A set's value, and the statement before it that a default-value needs: the value is read once, and the default
    // taken when Groovy's `?:` would take it (null, "", false, zero, an empty list or map), as Java's template does.
    const valueExpr = (node) => {
        const type = attr(node, "type");
        if (type === "NewList") return { before: "", value: "[]" };
        if (type === "NewMap") return { before: "", value: "{}" };
        let base;
        if (has(node, "from")) base = attr(node, "from");
        else if (has(node, "value")) base = literalOrExpand(attr(node, "value"));
        else base = "null";
        let before = "";
        if (has(node, "default-value")) {
            const fallback = literalOrExpand(attr(node, "default-value"));
            before = `var _temp_default = ${base};`;
            base = `(__isGroovyFalse(_temp_default) ? ${fallback} : _temp_default)`;
        }
        if (type) return { before, value: `basicConvert(${base}, ${jsString(type)})` };
        return { before, value: base };
    };

    const fieldExpr = (node) => {
        if (has(node, "from")) return attr(node, "from");
        if (has(node, "value")) return literalOrExpand(attr(node, "value"));
        return attr(node, "field-name");
    };

    // The `ignore` attribute is an expression: the condition is skipped when it is true (`ignore="!term"`).
    const ignoreExpr = (node) => has(node, "ignore") ? `!!(${attr(node, "ignore")})` : "false";

    const econditionFactory = (node) => {
        const fromExpr = has(node, "from") ? attr(node, "from") : fieldExpr(node);
        const value = has(node, "value") ? jsString(attr(node, "value")) : "null";
        const toField = has(node, "to-field-name") ? jsString(attr(node, "to-field-name")) : "null";
        return `ec.entity.conditionFactory.makeActionConditionDirect(${jsString(attr(node, "field-name"))}, ` +
            `${jsString(attr(node, "operator") || "equals")}, ${fromExpr}, ${value}, ${toField}, ` +
            `${attr(node, "ignore-case") === "true"}, ${attr(node, "ignore-if-empty") === "true"}, ` +
            `${attr(node, "or-null") === "true"}, ${ignoreExpr(node)})`;
    };

    const econditionSuffix = (node) => {
        const operator = attr(node, "operator") || "equals";
        const simple = operator === "equals" && attr(node, "ignore-case") !== "true" &&
            attr(node, "ignore-if-empty") !== "true" && attr(node, "or-null") !== "true" &&
            !has(node, "to-field-name") && !has(node, "ignore");
        // with the operator, not `condition(field, value)`: two econditions on one field are both ANDed, where a second
        // field value would replace the first (found while fixing SEC-BOS-97)
        if (simple) return `.condition(${jsString(attr(node, "field-name"))}, "equals", ${fieldExpr(node)})`;
        return `.condition(${econditionFactory(node)})`;
    };

    // The arguments shared by makeConditionDate, filterByDate and filterMapListByDate.
    const dateFilterArgs = (node) =>
        `${jsString(attr(node, "from-field-name") || "fromDate")}, ${jsString(attr(node, "thru-field-name") || "thruDate")}, ` +
        `${attrOrNull(node, "valid-date")}, ${attr(node, "ignore-if-empty") === "true"}`;

    const dateFilterExpr = (node) =>
        `ec.entity.conditionFactory.makeConditionDate(${dateFilterArgs(node)}, ${ignoreExpr(node)})`;

    const conditionObjectExpr = (node) => {
        const parts = node.children.map((kid) => {
            if (kid.name === "econdition") return econditionFactory(kid);
            if (kid.name === "date-filter") return dateFilterExpr(kid);
            if (kid.name === "econdition-object") return attr(kid, "field") || "null";
            // a nested econditions is a condition here, not the `.condition(...)` it is directly under a find
            if (kid.name === "econditions") return conditionObjectExpr(kid);
            return kid.source || "null";
        });
        return `ec.entity.conditionFactory.makeCondition([${parts.join(", ")}], ${jsString(attr(node, "combine") || "and")})`;
    };

    // A limit or offset: as written when it is a number, or expanded to text when it has ${}, as Java's
    // `ec.resource.expand(...) as Integer`; the host find reads the integer, and empty or non-numeric text is no limit.
    const countExpr = (text) => text.indexOf("$") >= 0 && text.charAt(text.length - 1) !== "$" ? expandExpr(text) : text;

    // for-update and for-no-key-update (an MR Moqui addition) are two modes of one lock, so an element may not set both.
    const oneLock = (node) => {
        if (attr(node, "for-update") === "true" && attr(node, "for-no-key-update") === "true") {
            throw new Error(`${node.name} cannot be both for-update and for-no-key-update`);
        }
    };

    // ec.entity.find(...) through the options that entity-find-one and the find-by-condition elements share.
    const findHead = (node, distinct) => {
        oneLock(node);
        return joinPresent([
            // An entity name with ${} is expanded, as the Groovy string of the Java template was.
            `ec.entity.find(${literalOrExpand(attr(node, "entity-name"))})`,
            has(node, "cache") && `.useCache(${attr(node, "cache")})`,
            has(node, "for-update") && `.forUpdate(${attr(node, "for-update")})`,
            has(node, "for-no-key-update") && `.forNoKeyUpdate(${attr(node, "for-no-key-update")})`,
            distinct && has(node, "distinct") && `.distinct(${attr(node, "distinct")})`,
            has(node, "use-clone") && `.useClone(${attr(node, "use-clone")})`,
            attr(node, "disable-authz") === "true" && ".disableAuthz()"
        ]);
    };

    // The for-no-key-update argument of findRelated and findRelatedOne, after for-update; left off when not set.
    const relatedNoKey = (node) => has(node, "for-no-key-update") ? `, ${attr(node, "for-no-key-update")}` : "";

    const findCondition = (kid, cached) => {
        switch (kid.name) {
        case "date-filter":
            return cached ? "" : (kid.source || `.condition(${dateFilterExpr(kid)})`);
        case "econdition":
            return kid.source || econditionSuffix(kid);
        case "econditions":
            return kid.source || `.condition(${conditionObjectExpr(kid)})`;
        case "econdition-object":
            return attr(kid, "field") ? `.condition(${attr(kid, "field")})` : "";
        case "having-econditions":
            return kid.source || "";
        default:
            return "";
        }
    };

    // <nearest field="embedding" text-from="queryText" limit="10" min-score="0.3" score-list="scores"/> in an
    // entity-find: the rows nearest to a text or a vector in a type="vector" field, nearest first, among the rows the
    // find's conditions leave (docs/data/Vector-Search.md). The find is then a list read only: it has no order of its
    // own, no page, no cursor and no cache.
    const nearestCall = (node) => {
        const near = child(node, "nearest");
        if (!near) return "";
        const refused = ["search-form-inputs", "order-by", "limit-range", "limit-view", "use-iterator"]
            .filter((name) => child(node, name));
        if (refused.length > 0) {
            throw new Error(`entity-find with nearest cannot have ${refused.join(", ")}: its rows come nearest first, up to its limit`);
        }
        if (attr(node, "cache") === "true") throw new Error("entity-find with nearest cannot be cached");
        if (has(near, "text-from") && has(near, "vector-from")) {
            throw new Error("nearest takes text-from or vector-from, not both");
        }
        if (!has(near, "text-from") && !has(near, "vector-from")) {
            throw new Error("nearest needs text-from or vector-from");
        }
        const options = joinPresent([
            has(near, "text-from") && `text: ${attr(near, "text-from")}, `,
            has(near, "vector-from") && `vector: ${attr(near, "vector-from")}, `,
            has(near, "limit") && `limit: ${countExpr(attr(near, "limit"))}, `,
            has(near, "min-score") && `minScore: ${countExpr(attr(near, "min-score"))}, `
        ]);
        return `.nearest(${literalOrExpand(attr(near, "field"))}, { ${options}})`;
    };

    const formFields = (node) => {
        const always = jsString(attr(node, "form-select-fields") || "");
        // the fields with a hide expression, each its name or ""
        return has(node, "form-select-shown") ? `[${always}, ${attr(node, "form-select-shown")}].join(",")` : always;
    };

    const findPrefix = (node) => {
        const cached = attr(node, "cache") === "true";
        return joinPresent([
            findHead(node, true),
            has(node, "offset") && `.offset(${countExpr(attr(node, "offset"))})`,
            has(node, "limit") && `.limit(${countExpr(attr(node, "limit"))})`,
            childrenNamed(node, "select-field").map((kid) => `.selectField(${literalOrExpand(attr(kid, "field-name"))})`).join(""),
            // The fields a form-list shows, set by the screen on the copy of its entity-find (not a schema attribute).
            (has(node, "form-select-fields") || has(node, "form-select-shown")) &&
                `.selectFormFields(${formFields(node)})`,
            childrenNamed(node, "order-by").map((kid) => `.orderBy(${literalOrExpand(attr(kid, "field-name"))})`).join(""),
            node.children.map((kid) => findCondition(kid, cached)).join(""),
            node.name === "entity-find" && nearestCall(node)
        ]);
    };

    // A find whose entity-name is expanded (a generic tool's ${aen}) has its entity named by the request: its search form
    // takes no condition on an encrypted field (EntityFind.generic_input, plans/archive/Security-Review-Medium.md SEC-DAT-01).
    const searchFormLines = (listName, node, findNode) => {
        const generic = String(attr(findNode, "entity-name") || "").includes("${") ? "true" : "false";
        const input = has(node, "input-fields-map") ? attr(node, "input-fields-map") : "context";
        let defs = "null";
        const defaults = child(node, "default-parameters");
        if (defaults) {
            const attrs = defaults.attrs || {};
            const parts = Object.keys(attrs).map((key) => `${jsString(key)}: ${expandExpr(String(attrs[key]))}`);
            defs = `{${parts.join(", ")}}`;
        }
        const paginate = has(node, "paginate") ? attr(node, "paginate") : "true";
        // The two with ${} are expanded when the find runs, as an entity-name is: what a list skips may go by who reads it.
        const skipFields = literalOrExpand(attr(node, "skip-fields"));
        const orderBy = literalOrExpand(attr(node, "default-order-by"));
        // A find method gives the next find, so the variable takes it.
        const requireLine = has(node, "require-parameters")
            ? `${listName}_xafind = ${listName}_xafind.requireSearchFormParameters(${expandExpr(attr(node, "require-parameters"))} === "true");`
            : "";
        return js`
            if (true) {
                ${requireLine}
                ${listName}_xafind = ${listName}_xafind.searchFormMap(${input}, ${defs}, ${skipFields}, ${orderBy}, ${paginate}, ${generic});
            }
        `;
    };

    const conditionExpr = (node) => {
        const parts = [];
        if (has(node, "condition") && attr(node, "condition") !== "") parts.push(attr(node, "condition"));
        const cond = child(node, "condition");
        if (cond) {
            const inner = sourcesOf(cond.children);
            if (inner) parts.push(inner);
        }
        if (!parts.length) return "true";
        return parts.join(" && ");
    };

    const blockBody = (node) => {
        const skipped = ["condition", "then", "else", "else-if"];
        const direct = node.children.filter((kid) => !skipped.includes(kid.name));
        return bodyOf(direct) + childrenNamed(node, "then").map((kid) => bodyOf(kid.children)).join("");
    };

    const compareCall = (node) => {
        const op = has(node, "operator") ? jsString(attr(node, "operator")) : `"equals"`;
        const value = has(node, "value") ? literalOrExpand(attr(node, "value")) : "null";
        const toField = attrOrNull(node, "to-field");
        const format = has(node, "format") ? jsString(attr(node, "format")) : "null";
        const type = has(node, "type") ? jsString(attr(node, "type")) : `"Object"`;
        return `compare(${attr(node, "field")}, ${op}, ${value}, ${toField}, ${format}, ${type})`;
    };

    // A success message is not written while an error stands: it would say "Access token revoked" beside the failure of
    // the call that was to revoke it (Big-Reviews1 A2-3). A type with `${}` is expanded, and tested so. A script's
    // addMessage(text, 'success') stays as written.
    const messageCall = (error, isPublic, type, text) => {
        const expanded = expandExpr(text);
        if (error) return `ec.message.addError(${expanded});`;
        const add = isPublic ? "addPublic" : "addMessage";
        const kind = type || "info";
        if (kind.indexOf("${") >= 0) return js`
            if (true) {
                const mq_message_type = ${literalOrExpand(kind)};
                if (mq_message_type !== "success" || !ec.message.hasError()) ec.message.${add}(${expanded}, mq_message_type);
            }
        `;
        const call = `ec.message.${add}(${expanded}, ${jsString(kind)});`;
        return kind === "success" ? `if (!ec.message.hasError()) ${call}` : call;
    };

    // Join the sources of an and/or/not group, or true when it is empty.
    const joinSources = (node, separator) => {
        const parts = node.children.map((kid) => kid.source || "true");
        return parts.length ? parts.join(separator) : "true";
    };

    // The loop over a list or map. The list is read from the context once. Each bare read of a list converts it.
    const iterateSource = (node) => {
        const list = attr(node, "list");
        const entry = attr(node, "entry");
        const key = attr(node, "key");
        const body = bodyOf(node.children);
        const local = `_${entry}_list`;
        let setup;
        let limit;
        let assign;
        if (key) {
            limit = `_${entry}Entries.length`;
            setup = `var _${entry}Entries = (typeof ${local}.entries === "function") ? Array.from(${local}.entries()) : Object.entries(${local});`;
            assign = js`
                var _${entry}Entry = _${entry}Entries[${entry}_index];
                ${key} = _${entry}Entry[0];
                ${entry} = _${entry}Entry[1];
                ${entry}_has_next = (${entry}_index + 1) < ${limit};
            `;
        } else {
            // An entity iterator (use-iterator) has no length: its rows are read one ahead, so has_next is known. Its
            // next() gives null after the last, as Java's; a JavaScript iterator (no hasNext) is not one.
            const cursor = `_${entry}_cursor`;
            const ahead = `_${entry}_ahead`;
            limit = `${entry}_len`;
            setup = js`
                var ${cursor} = typeof ${local}.length !== "number" && typeof ${local}.hasNext === "function" && typeof ${local}.next === "function";
                var ${ahead} = ${cursor} ? ${local}.next() : null;
                var ${entry}_len = ${cursor} ? Infinity : (typeof ${local}.length === "number") ? ${local}.length : 0;
            `;
            assign = js`
                if (${cursor}) {
                    if (${ahead} == null) break;
                    ${entry} = ${ahead};
                    ${ahead} = ${local}.next();
                    ${entry}_has_next = ${ahead} != null;
                } else {
                    ${entry} = (typeof ${local}.get === "function") ? ${local}.get(${entry}_index) : ${local}[${entry}_index];
                    ${entry}_has_next = (${entry}_index + 1) < ${limit};
                }
            `;
        }
        return js`
            if (${list} != null) {
                var ${local} = ${list};
                var ${entry}_index = 0;
                ${setup}
                for (; ${entry}_index < ${limit}; ${entry}_index = ${entry}_index + 1) {
                    ${assign}
                    ${body}
                }
            }
        `;
    };

    // A sync call is one host call, ec.service.callXml(name, flags, timeout, inMap, fields, outMap), with the options as the
    // bits of service.rs's call_xml (plans/archive/Profiling3.md S3a); an async call keeps the builder.
    const serviceCallXml = (node) => {
        const inMap = attr(node, "in-map");
        const tx = attr(node, "transaction");
        let flags = 0;
        if (attr(node, "disable-authz") === "true") flags |= 1;
        if (attr(node, "multi") === "true") flags |= 2;
        // optional="true": the call answers {out, failure} (service/optional.rs, Big-Reviews1 4.6)
        if (attr(node, "optional") === "true") flags |= 64;
        if (attr(node, "ignore-error") === "true") flags |= 128;
        if (has(node, "transaction")) {
            if (tx === "ignore") flags |= 4;
            if (tx === "force-new" || tx === "force-cache") flags |= 8;
            flags |= 16;
            if (tx === "cache" || tx === "force-cache") flags |= 32;
        }
        // multi="parameter" is a multi call when the request says _isMulti, as a multi form posts. A transition's
        // shortcut has it when written, or by default only when a multi form of its screen posts to it
        // (screen/definition.rs, SEC-RTE-81); a row is then taken only for the forms' fields, never for a name the screen pinned
        // (TransitionRows, service/call.rs).
        const flagsExpr = attr(node, "multi") === "parameter"
            ? `(${flags} | (ec.web && ec.web.parameters && ec.web.parameters._isMulti === 'true' ? 2 : 0))`
            : String(flags);
        const timeout = has(node, "transaction") && has(node, "transaction-timeout") ? attr(node, "transaction-timeout") : "null";
        const inMapExpr = (inMap === "true" || inMap === "context")
            ? "ec.context"
            : has(node, "in-map") && inMap !== "false" && inMap !== "" ? inMap : "null";
        const fieldMaps = childrenNamed(node, "field-map");
        const fieldsExpr = fieldMaps.length
            ? `{${fieldMaps.map((kid) => `${jsString(attr(kid, "field-name"))}: ${fieldExpr(kid)}`).join(", ")}}`
            : "null";
        // the out-map's name, whose value the call drops when it is still what the request sent (service.rs, drop_request)
        const outMap = attr(node, "out-map");
        const outMapArg = outMap ? `, ${jsString(outMap.split(".")[0])}` : "";
        return `ec.service.callXml(${literalOrExpand(attr(node, "name"))}, ${flagsExpr}, ${timeout}, ${inMapExpr}, ${fieldsExpr}${outMapArg})`;
    };

    const serviceCallChain = (node, isAsync) => {
        if (!isAsync) return serviceCallXml(node);
        const inMap = attr(node, "in-map");
        const tx = attr(node, "transaction");
        const syncOnly = !isAsync;
        // An async call is never a multi call. A name with ${} is expanded, as the Groovy string of the Java template was.
        return joinPresent([
            `ec.service.${isAsync ? "async()" : "sync()"}.name(${literalOrExpand(attr(node, "name"))})`,
            syncOnly && attr(node, "disable-authz") === "true" && ".disableAuthz()",
            syncOnly && attr(node, "multi") === "true" && ".multi(true)",
            syncOnly && attr(node, "multi") === "parameter" && ".multi(!!(ec.web && ec.web.parameters && ec.web.parameters._isMulti === 'true'))",
            syncOnly && has(node, "transaction") && joinPresent([
                tx === "ignore" && ".ignoreTransaction(true)",
                (tx === "force-new" || tx === "force-cache") && ".requireNewTransaction(true)",
                has(node, "transaction-timeout") && `.transactionTimeout(${attr(node, "transaction-timeout")})`,
                (tx === "cache" || tx === "force-cache") ? ".useTransactionCache(true)" : ".useTransactionCache(false)"
            ]),
            // The whole context is ec.context, which the host reads from the stack instead of a copy made in script.
            (inMap === "true" || inMap === "context") && ".parameters(ec.context)",
            has(node, "in-map") && inMap !== "true" && inMap !== "context" && inMap !== "false" && inMap !== "" && `.parameters(${inMap})`,
            childrenNamed(node, "field-map")
                .map((kid) => `.parameter(${jsString(attr(kid, "field-name"))}, ${fieldExpr(kid)})`).join(""),
            ".call()"
        ]);
    };

    // A statement that calls a method on the value-field entity value. With disable-authz="true" the call runs with
    // authorization disabled, as a script's `wasDisabled = disableAuthz(); ...; if (!wasDisabled) enableAuthz()`.
    const withoutAuthz = (node, line) => attr(node, "disable-authz") !== "true" ? line : js`
        var _xa_was_disabled = ec.artifactExecution.disableAuthz();
        try {
            ${line}
        } finally {
            if (!_xa_was_disabled) ec.artifactExecution.enableAuthz();
        }
    `;
    const valueCall = (call) => stmt((node) => withoutAuthz(node, `${attr(node, "value-field")}.${call};`));

    return {
        // Elements a parent macro reads directly render nothing themselves.
        ...noops([
            "condition", "then", "else", "else-if", "search-form-inputs", "default-parameters", "select-field",
            "order-by", "limit-range", "limit-view", "use-iterator", "field-map", "nearest"
        ]),
        "actions": stmt((node) => unraw(js`
            (function() {
                ${bodyOf(node.children)}
                return;
            })()
        `)),
        "service-call": stmt((node) => {
            const name = attr(node, "name");
            const isAsync = has(node, "async") && attr(node, "async") !== "false";
            const optional = attr(node, "optional") === "true" && !isAsync;
            // An optional call answers {out, failure}: its results when it worked, else why not, its errors taken back
            // (service/optional.rs). failure-field is set to the failure, null when it worked.
            const call = optional ? "mq_optional.out" : serviceCallChain(node, isAsync);
            const failureField = attr(node, "failure-field");
            const optionalLines = optional
                ? js`
                    var mq_optional = ${serviceCallChain(node, isAsync)};
                    ${failureField ? `${failureField} = mq_optional.failure;` : ""}
                `
                : "";
            const outMap = attr(node, "out-map");
            let callLines;
            if (outMap && !isAsync) {
                // A context name read is a copy, so the merged map is assigned back.
                const add = !has(node, "out-map-add-to-existing") || attr(node, "out-map-add-to-existing") === "true";
                // `context` is the stack itself (the default out-map of a transition's service-call): each result goes on it by name, as
                // Java's context.putAll. A name the script host owns (ec, sri) is not replaced.
                const assign = outMap === "context"
                    ? js`
                        if (call_service_result != null) for (const mq_key of Object.keys(call_service_result))
                            if (!Object.prototype.hasOwnProperty.call(globalThis, mq_key)) globalThis[mq_key] = call_service_result[mq_key];
                    `
                    : add
                    ? `if (call_service_result != null) ${outMap} = Object.assign({}, ${outMap} || {}, call_service_result);`
                    : optional
                    ? `if (call_service_result != null) ${outMap} = call_service_result;`
                    : `${outMap} = call_service_result;`;
                callLines = js`
                    var call_service_result = ${call};
                    ${assign}
                `;
            } else callLines = `${call};`;
            // web-send-json-response="resultList" sends that out-parameter; "true" sends the result map; "false" (the default) sends nothing.
            const jsonAttr = attr(node, "web-send-json-response");
            const jsonResponse = jsonAttr === "false" ? "" : jsonAttr;
            if (jsonResponse && !isAsync && !(outMap && !isAsync)) {
                callLines = `var call_service_result = ${call};`;
            }
            const sendJson = !jsonResponse || isAsync
                ? ""
                : jsonResponse === "true"
                    ? "ec.web.sendJsonResponse(call_service_result);"
                    : `ec.web.sendJsonResponse(call_service_result == null ? null : call_service_result[${jsString(jsonResponse)}]);`;
            // ignore-error takes back only the errors of its own call. With an error standing before it the call does not
            // run (`Found error(s) before service`), and that earlier error (a guard's refusal) stays (Big-Reviews1 NEW-1).
            const ignoreError = attr(node, "ignore-error") === "true";
            const before = ignoreError ? "const mq_error_before = ec.message.hasError();" : optionalLines;
            // an optional call leaves no error of its own, so an error now stood before it (a guard's refusal, which
            // kept it from running): the actions return there, as after a plain call, so nothing after it runs
            const errorLines = optional
                ? "if (ec.message.hasError()) return;"
                : ignoreError
                ? js`
                    if (!mq_error_before && ec.message.hasError()) {
                        ec.logger.warn(${jsString(`Ignoring error running service ${name}: `)} + ec.message.getErrorsString());
                        ec.message.clearErrors();
                    }
                `
                : "if (ec.message.hasError()) return;";
            // The JSON goes out before the error check, as in Java, so a failed call answers with its errors.
            return js`
                if (true) {
                    ${before}
                    ${callLines}
                    ${sendJson}
                    ${errorLines}
                }
            `;
        }),
        "script": stmt((node) => {
            const location = has(node, "location") && attr(node, "location") !== ""
                ? `ec.resource.script(${jsString(attr(node, "location"))});`
                : "";
            return js`
                ${location}
                // begin inline script
                ${raw(node.text || "")}
                // end inline script
            `;
        }),
        "set": stmt((node) => {
            const field = attr(node, "field");
            const { before, value } = valueExpr(node);
            // set-if-empty="false" skips what Java's ObjectUtilities.isEmpty calls empty: null, "", an empty list or map
            if (attr(node, "set-if-empty") === "false") {
                return js`
                    ${before}
                    var _temp_internal = ${value};
                    if (!__isEmpty(_temp_internal)) ${field} = _temp_internal;
                `;
            }
            return js`
                ${before}
                ${field} = ${value};
            `;
        }),
        "order-map-list": stmt((node) => {
            const fields = childrenNamed(node, "order-by").map((ob) => literalOrExpand(attr(ob, "field-name")));
            const list = attr(node, "list");
            // an entity list sorts only as a copy (see its prototype), so sort an array copy and set the name to it;
            // a plain array is sorted in place as Groovy does
            return js`
                if (${list} != null && !Array.isArray(${list})) {
                    var _listToOrder = Array.from(${list});
                    orderMapList(_listToOrder, [${fields.join(", ")}]);
                    ${list} = _listToOrder;
                } else orderMapList(${list}, [${fields.join(", ")}]);
            `;
        }),
        "filter-map-list": stmt((node) => {
            const list = attr(node, "list");
            // an entity list has no slice or splice, so the filter runs on an array copy. A context name holds a copy of
            // an array of entity values, so the name is set after the filter.
            const toList = `var _listToFilter = Array.from(${list});`;
            const assign = `${has(node, "to-list") ? attr(node, "to-list") : list} = _listToFilter;`;
            const maps = childrenNamed(node, "field-map");
            const fieldFilter = maps.length
                ? `filterMapList(_listToFilter, {${maps.map((kid) => `${jsString(attr(kid, "field-name"))}: ${fieldExpr(kid)}`).join(", ")}});`
                : "";
            const dateFilters = childrenNamed(node, "date-filter")
                .map((kid) => `filterMapListByDate(_listToFilter, ${dateFilterArgs(kid)});`).join("\n");
            return js`
                if (${list} != null) {
                    ${toList}
                    ${fieldFilter}
                    ${dateFilters}
                    ${assign}
                }
            `;
        }),
        "date-filter": chain((node) => `.condition(${dateFilterExpr(node)})`),
        "entity-data": stmt(() => `throw new Error("entity-data is not implemented");`),
        "entity-find-one": stmt((node) => {
            const maps = childrenNamed(node, "field-map");
            let autoCondition = "";
            if (has(node, "auto-field-map")) {
                const auto = attr(node, "auto-field-map");
                if (auto === "true") autoCondition = "context";
                else if (auto !== "false" && auto !== "") autoCondition = auto;
            } else if (!maps.length) autoCondition = "context";
            // One host call, ec.entity.findOneXml(name, flags, autoMap, fields, selectFields), with the options as the
            // bits of entities.rs's find_one_xml (plans/archive/Profiling3.md S3b), when each option is written as true
            // or false; an option that is an expression keeps the chain.
            const literal = (name) => !has(node, name) || attr(node, name) === "true" || attr(node, name) === "false";
            if (literal("cache") && literal("for-update") && literal("for-no-key-update") && literal("use-clone")) {
                oneLock(node);
                let flags = 0;
                if (has(node, "cache")) flags |= 1 | (attr(node, "cache") === "true" ? 2 : 0);
                if (has(node, "for-update")) flags |= 4 | (attr(node, "for-update") === "true" ? 8 : 0);
                if (has(node, "for-no-key-update")) flags |= 128 | (attr(node, "for-no-key-update") === "true" ? 256 : 0);
                if (has(node, "use-clone")) flags |= 16 | (attr(node, "use-clone") === "true" ? 32 : 0);
                if (attr(node, "disable-authz") === "true") flags |= 64;
                const autoExpr = autoCondition === "context" ? "ec.context" : autoCondition || "null";
                const fieldsExpr = maps.length
                    ? `{${maps.map((kid) => `${jsString(attr(kid, "field-name"))}: ${fieldExpr(kid)}`).join(", ")}}`
                    : "null";
                const selects = childrenNamed(node, "select-field");
                const selectExpr = selects.length
                    ? `[${selects.map((kid) => literalOrExpand(attr(kid, "field-name"))).join(", ")}]`
                    : "null";
                return `${attr(node, "value-field")} = ec.entity.findOneXml(${literalOrExpand(attr(node, "entity-name"))}, ${flags}, ${autoExpr}, ${fieldsExpr}, ${selectExpr});`;
            }
            const find = joinPresent([
                findHead(node, false),
                autoCondition && `.condition(${autoCondition})`,
                maps.map((kid) => `.condition(${jsString(attr(kid, "field-name"))}, ${fieldExpr(kid)})`).join(""),
                childrenNamed(node, "select-field").map((kid) => `.selectField(${literalOrExpand(attr(kid, "field-name"))})`).join("")
            ]);
            return `${attr(node, "value-field")} = ${find}.one();`;
        }),
        "entity-find": stmt((node) => {
            const list = attr(node, "list");
            const cached = attr(node, "cache") === "true";
            const sfi = child(node, "search-form-inputs");
            const limitRange = child(node, "limit-range");
            const limitView = child(node, "limit-view");
            // use-iterator reads the rows through the find's iterator (Java's EntityListIterator, forward only unless
            // the find scrolls), so a long result is not held whole; a cached find is in memory anyway, and a
            // paginated page is a list (docs/ui/Screen-Output.md)
            const iterate = !!child(node, "use-iterator") && !cached;
            const read = iterate ? "iterator()" : "list()";
            const paginate = sfi && attr(sfi, "paginate") !== "false" && !limitRange && !limitView;
            let run;
            if (limitRange && !cached) {
                run = `${list}_xafind.offset(${attr(limitRange, "start")}).limit(${attr(limitRange, "size")}).${read}`;
            } else if (limitView && !cached) {
                const index = attr(limitView, "view-index");
                const size = attr(limitView, "view-size");
                run = `${list}_xafind.offset((${index} - 1) * ${size}).limit(${size}).${read}`;
            } else if (iterate && paginate) {
                run = `${list}_xalimit == null ? ${list}_xafind.iterator() : ${list}_xafind.list()`;
            } else run = `${list}_xafind.${read}`;
            // A cached list cannot filter by date in the query, so it filters the result.
            const dateFilters = cached
                ? childrenNamed(node, "date-filter")
                    .map((kid) => `${list} = ${list}.filterByDate(${dateFilterArgs(kid)});`).join("\n")
                : "";
            // A paginated search sets the list's Count, PageIndex, PageSize, PageMaxIndex, PageRangeLow and PageRangeHigh, which the
            // form-list pagination reads (Java's XmlActions entity-find). The count of all rows runs only when the page is full,
            // or, for an iterator, which has no length, before it opens (on MySQL nothing else runs while one is open).
            const pageLines = paginate ? js`
                var ${list}_xalimit = ${list}_xafind.getLimit();
                var ${list}_xaoffset = ${list}_xafind.getOffset() || 0;
                var ${list}_xacount = ${list}_xalimit == null ? null : ${list}_xafind.copy();
                ${iterate ? `var ${list}_xaall = ${list}_xalimit == null ? ${list}_xafind.count() : null;` : ""}
            ` : "";
            const pageAfter = paginate ? js`
                if (${list}_xalimit == null) {
                    ${list}Count = ${iterate ? `${list}_xaall` : `${list}.length`};
                    ${list}PageIndex = 0;
                    ${list}PageSize = ${list}Count > 20 ? ${list}Count : 20;
                } else {
                    ${list}PageSize = ${list}_xalimit;
                    ${list}PageIndex = ${list}_xalimit > 0 ? Math.floor(${list}_xaoffset / ${list}_xalimit) : 0;
                    ${list}Count = ${list}.length < ${list}PageSize ? ${list}.length + ${list}PageIndex * ${list}PageSize : ${list}_xacount.count();
                }
                ${list}PageMaxIndex = ${list}PageSize > 0 && ${list}Count > 0 ? Math.trunc((${list}Count - 1) / ${list}PageSize) : 0;
                ${list}PageRangeLow = ${list}PageIndex * ${list}PageSize + 1;
                ${list}PageRangeHigh = Math.min(${list}PageIndex * ${list}PageSize + ${list}PageSize, ${list}Count);
            ` : "";
            // The scores of a nearest find's rows, in the rows' order, when its nearest element names a list for them.
            const near = child(node, "nearest");
            const scoreLines = near && has(near, "score-list")
                ? `${attr(near, "score-list")} = ${list}_xafind.nearestScores();` : "";
            // Keep the find in context too: later screen sections read its executed SQL.
            return js`
                ${list}_xafind = ${findPrefix(node)};
                ${sfi ? searchFormLines(list, sfi, node) : ""}
                ${pageLines}
                ${list} = ${run};
                ${scoreLines}
                ${dateFilters}
                ${pageAfter}
            `;
        }),
        "econditions": chain((node) => `.condition(${conditionObjectExpr(node)})`),
        "having-econditions": chain((node) => node.children.map((kid) => {
            if (kid.name === "econdition") return `.havingCondition(${econditionFactory(kid)})`;
            if (kid.name === "date-filter") return `.havingCondition(${dateFilterExpr(kid)})`;
            if (kid.name === "econditions") return `.havingCondition(${conditionObjectExpr(kid)})`;
            if (kid.name === "econdition-object" && attr(kid, "field")) return `.havingCondition(${attr(kid, "field")})`;
            return "";
        }).join("")),
        "econdition": chain((node) => econditionSuffix(node)),
        "econdition-object": chain((node) => {
            const field = attr(node, "field");
            return field ? `.condition(${field})` : "";
        }),
        "entity-find-count": stmt((node) => {
            const find = findPrefix(node);
            const sfi = child(node, "search-form-inputs");
            if (!sfi) return `${attr(node, "count-field")} = ${find}.count();`;
            return js`
                var _count_xafind = ${find};
                ${searchFormLines("_count", sfi, node)}
                ${attr(node, "count-field")} = _count_xafind.count();
            `;
        }),
        "entity-find-related-one": stmt((node) => {
            oneLock(node);
            const value = attr(node, "value-field");
            return `${attr(node, "to-value-field")} = (${value} == null) ? null : ${value}.findRelatedOne(${jsString(attr(node, "relationship-name"))}, ${attrOrNull(node, "cache")}, ${attrOrNull(node, "for-update")}${relatedNoKey(node)});`;
        }),
        "entity-find-related": stmt((node) => {
            oneLock(node);
            const value = attr(node, "value-field");
            return `${attr(node, "list")} = (${value} == null) ? null : ${value}.findRelated(${jsString(attr(node, "relationship-name"))}, ${attrOrNull(node, "map")}, ${attrOrNull(node, "order-by-list")}, ${attrOrNull(node, "cache")}, ${attrOrNull(node, "for-update")}${relatedNoKey(node)});`;
        }),
        "entity-make-value": stmt((node) => {
            const field = attr(node, "value-field");
            const setFields = has(node, "map") && attr(node, "map") !== ""
                ? `${field}.setFields(${attr(node, "map")}, true, null, null);`
                : "";
            return js`
                ${field} = ec.entity.makeValue(${literalOrExpand(attr(node, "entity-name"))});
                ${setFields}
            `;
        }),
        "entity-create": stmt((node) => withoutAuthz(node,
            `${attr(node, "value-field")}.${attr(node, "or-update") === "true" ? "createOrUpdate()" : "create()"};`)),
        "entity-update": valueCall("update()"),
        "entity-delete": valueCall("delete()"),
        "entity-delete-related": stmt((node) =>
            `${attr(node, "value-field")}.deleteRelated(${jsString(attr(node, "relationship-name"))});`),
        "entity-delete-by-condition": stmt((node) => `${findPrefix(node)}.deleteAll();`),
        "entity-set": stmt((node) => {
            const map = has(node, "map") ? attr(node, "map") : "context";
            const prefix = has(node, "prefix") && attr(node, "prefix") !== "" ? attr(node, "prefix") : "null";
            const include = attr(node, "include");
            const flag = include === "pk" ? "true" : (include === "nonpk" ? "false" : "null");
            return `${attr(node, "value-field")}.setFields(${map}, ${attr(node, "set-if-empty") === "true"}, ${prefix}, ${flag});`;
        }),
        "entity-sequenced-id-primary": valueCall("setSequencedIdPrimary()"),
        "entity-sequenced-id-secondary": valueCall("setSequencedIdSecondary()"),
        "break": stmt(() => "break;"),
        "continue": stmt(() => "continue;"),
        "iterate": stmt(iterateSource),
        // A message written across lines is one line: the break and the indentation around it are a space, as a browser
        // shows it, so the terminal's message line and history do not carry the XML's layout (ACC-UI-028).
        "message": stmt((node) =>
            messageCall(attr(node, "error") === "true", attr(node, "public") === "true", attr(node, "type"),
                (node.text || "").replace(/[ \t]*\r?\n\s*/g, " "))),
        "check-errors": stmt(() => "if (ec.message.hasError()) return;"),
        "return": stmt((node) => {
            // error="true" with no message still refuses: a generic error when none stands, so the guarded screen stops
            // and a refusal already said is not said twice (Big-Reviews1 A2-9)
            const isError = attr(node, "error") === "true";
            const message = has(node, "message") && attr(node, "message") !== ""
                ? messageCall(isError, attr(node, "public") === "true", attr(node, "type"), attr(node, "message"))
                : isError ? `if (!ec.message.hasError()) ec.message.addError(${expandExpr("This is not available to you")});` : "";
            return js`
                ${message}
                return;
            `;
        }),
        "assert": stmt((node) => {
            const title = attr(node, "title");
            const prefix = title ? `[${title}] ` : "";
            return node.children.map((kid) => {
                const src = kid.source || "true";
                return `if (!(${src})) ec.message.addError(${expandExpr(`${prefix}Assert failed: ${unraw(src)}`)});`;
            }).join("\n");
        }),
        "if": stmt((node) => {
            const elseIfs = childrenNamed(node, "else-if").map((kid) => js`
                } else if (${conditionExpr(kid)}) {
                    ${blockBody(kid)}
            `).join("\n");
            const elses = childrenNamed(node, "else");
            const elseBlock = elses.length ? js`
                } else {
                    ${bodyOf(elses[0].children)}
            ` : "";
            return js`
                if (${conditionExpr(node)}) {
                    ${blockBody(node)}
                ${elseIfs}
                ${elseBlock}
                }
            `;
        }),
        "while": stmt((node) => js`
            while (${conditionExpr(node)}) {
                ${blockBody(node)}
            }
        `),
        "or": expr((node) => `(${joinSources(node, " || ")})`),
        "and": expr((node) => `(${joinSources(node, " && ")})`),
        "not": expr((node) => `!(${node.children.length ? (node.children[0].source || "true") : "true"})`),
        // A statement when it has a body or an else, otherwise the call as an expression.
        "compare": macro((node) => {
            const call = compareCall(node);
            const elseNode = child(node, "else");
            const body = bodyOf(node.children.filter((kid) => kid.name !== "else"));
            if (!body && !elseNode) return call;
            const elseBlock = elseNode ? js`
                } else {
                    ${bodyOf(elseNode.children)}
            ` : "";
            return js`
                if (${call}) {
                    ${body}
                ${elseBlock}
                }
            `;
        }),
        // A statement when it has children, otherwise the text as an expression.
        "expression": macro((node) => {
            const text = node.text || "";
            if (!node.children.length) return raw(text);
            return js`
                if (${text || "true"}) {
                    ${bodyOf(node.children)}
                }
            `;
        }),
        "log": stmt((node) => {
            const level = has(node, "level") && attr(node, "level") !== "" ? attr(node, "level") : "info";
            return `ec.logger.log(${jsString(level)}, ${expandExpr(attr(node, "message"))}, null);`;
        })
    };
})
