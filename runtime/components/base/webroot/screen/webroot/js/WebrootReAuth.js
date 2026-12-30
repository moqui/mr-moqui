/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * The recent sign-in check of sensitive actions, in the browser: moqui.reauth (org.moqui.sso.RecentAuthServices over the
 * /ReAuth transitions; docs/security/Recent-Auth.md). An action the server guards with check#RecentAuth is refused with
 * reasonCode reauthRequired when the user did not sign in in the last five minutes; this asks the user to confirm who they
 * are and lets the caller try again.
 *
 * - check(): Promise<{recent, method, secondFactor, authFlowId, authFlowList}>.
 * - confirm(): asks for the password, then the code of the second factor when the account has one (offering to send it to
 *   an email or phone factor), in Quasar dialogs, or the page's own dialog element where there is no Quasar (the html
 *   render mode). Resolves when the server took them; rejects {reasonCode: 'cancelled'}
 *   when the user cancels, and {reasonCode: 'cancelled', left: true} when the page it was asked on is left (Back): the question
 *   closes with it. An account without a password goes to a fresh sign-in at its identity provider
 *   (a POST of /sso/reauth with the session token), which comes back to this page: the promise does not resolve, and the user does the
 *   action again there.
 * - ensure(): check(), then confirm() when the sign-in is not recent, or will not be in a minute: what follows may not
 *   reach the server at once.
 * - retry(fn): fn(); when it is refused with reauthRequired, confirm() and fn() once more.
 */
(function (root) {
    "use strict";
    const moqui = (root.moqui = root.moqui || {});
    const t = (text) => (moqui.t ? moqui.t(text) : text);
    // the html render mode keeps the session's token in the page's head
    const sessionToken = () => moqui.sessionToken || (root.document.querySelector("meta[name=moquiSessionToken]") || {}).content || "";
    const BASE = "/ReAuth/";
    const TRIES = 5;
    const ROOM_SECONDS = 60;
    const MAX_AGE_SECONDS = 300;

    function request(name, body) {
        const headers = Object.assign({ Accept: "application/json" }, moqui.tabHeaders && moqui.tabHeaders());
        const init = { method: body ? "POST" : "GET", headers, credentials: "same-origin" };
        if (body) {
            headers["Content-Type"] = "application/json";
            if (sessionToken()) headers["X-CSRF-Token"] = sessionToken();
            init.body = JSON.stringify(body);
        }
        return root.fetch(BASE + name, init).then((response) => {
            const token = response.headers.get("X-CSRF-Token");
            if (token && moqui.onSessionToken) moqui.onSessionToken(token);
            return response.json().catch(() => ({})).then((json) => {
                if (!response.ok) throw { reasonCode: response.status === 401 ? "notSignedIn" : "failed", errors: (json && json.errors) || String(response.status) };
                return json || {};
            });
        });
    }

    /** The dialogs below without Quasar: a dialog element with a prompt or a choice, OK and Cancel. */
    function nativeDialog(options) {
        const doc = root.document;
        const add = (parent, tag, attrs, text) => {
            const node = doc.createElement(tag);
            Object.keys(attrs || {}).forEach((name) => node.setAttribute(name, attrs[name]));
            if (text) node.textContent = text;
            parent.appendChild(node);
            return node;
        };
        return new Promise((resolve, reject) => {
            const box = add(doc.body, "dialog", { "aria-label": options.title });
            add(add(box, "header"), "h4", null, options.title);
            const form = add(add(box, "div", { class: "body" }), "form", { method: "dialog" });
            add(form, "p", null, options.message);
            let value = () => null;
            if (options.prompt) {
                const input = add(form, "input", { type: options.prompt.type, name: "reauth", required: "", "aria-label": options.message,
                    autocomplete: options.prompt.type === "password" ? "current-password" : "one-time-code" });
                value = () => input.value;
            } else if (options.options) {
                options.options.items.forEach((item) => {
                    const radio = add(add(form, "p"), "label");
                    const input = add(radio, "input", { type: "radio", name: "reauth", value: item.value });
                    input.checked = item.value === options.options.model;
                    radio.appendChild(doc.createTextNode(" " + item.label));
                });
                value = () => (form.querySelector("input:checked") || {}).value || "";
            }
            const buttons = add(form, "p");
            add(buttons, "button", { type: "submit", "data-btn": "primary" }, options.ok.label);
            const cancel = add(buttons, "button", { type: "button" }, t("Cancel"));
            cancel.addEventListener("click", () => box.close());
            let sent = false;
            form.addEventListener("submit", (event) => {
                event.preventDefault();
                sent = true;
                box.close();
            });
            box.addEventListener("close", () => {
                const given = value();
                box.remove();
                if (sent) resolve(given);
                else reject({ reasonCode: "cancelled" });
            });
            box.showModal();
        });
    }

    /** The page that is shown, as Quasar knows it for its own dialogs; "" where each page is a document of its own. */
    const place = () => { const vm = moqui.webrootVue; return (vm && vm.$route && vm.$route.fullPath) || ""; };

    /** at: the page (place) that the question is for. */
    function dialog(options, at) {
        const vm = moqui.webrootVue;
        const left = { reasonCode: "cancelled", left: true };
        if (place() !== at) return Promise.reject(left);
        const open = vm && vm.$q && vm.$q.dialog ? (o) => vm.$q.dialog(o) : root.Quasar && root.Quasar.Dialog ? (o) => root.Quasar.Dialog.create(o) : null;
        if (!open) return nativeDialog(options);
        return new Promise((resolve, reject) => {
            const box = open(Object.assign({ persistent: true, cancel: { label: t("Cancel"), flat: true, noCaps: true } }, options))
                .onOk((value) => resolve(value)).onCancel(() => reject({ reasonCode: "cancelled" }))
                .onDismiss(() => { if (unwatch) unwatch(); });
            // a persistent dialog stays when the page changes
            const unwatch = vm && vm.$watch ? vm.$watch(place, () => { reject(left); box.hide(); }) : null;
        });
    }

    const check = () => request("check");

    /** An account without a password: a code mailed to its verified address, whatever its provider does. */
    async function viaEmailCode(at) {
        const sent = await request("sendEmailCode", {});
        if (sent.errors) throw { reasonCode: "notConfirmed", errors: sent.errors };
        let text = t("Enter the code sent to your email address");
        for (let i = 0; i < TRIES; i++) {
            const code = await dialog({ title: t("Confirm it is you"), message: text, prompt: { model: "", type: "text", isValid: (v) => !!v },
                ok: { label: t("Confirm"), color: "primary", unelevated: true, noCaps: true } }, at);
            const out = await request("password", { code: String(code).trim() });
            if (out.reauthenticated) return true;
            text = out.errors || t("Authentication code is not valid");
        }
        throw { reasonCode: "notConfirmed", errors: t("Authentication code is not valid") };
    }

    /** The SSO sign-in again: this page is left for the provider, and comes back here; or a mailed code. */
    async function viaSso(info, at) {
        const flows = info.authFlowList || [];
        const flow = flows.find((f) => f.authFlowId === info.authFlowId) || flows[0];
        if (info.emailCode) {
            if (!flow) return viaEmailCode(at);
            const way = await dialog({ title: t("Confirm it is you"), message: t("How do you want to confirm it is you?"),
                options: { type: "radio", model: "email", items: [{ label: t("Send a code to my email address"), value: "email" },
                    { label: t("Sign in again with {provider}").replace("{provider}", flow.description || flow.authFlowId), value: "sso" }] },
                ok: { label: t("Next"), color: "primary", unelevated: true, noCaps: true } }, at);
            if (way === "email") return viaEmailCode(at);
        }
        if (!flow) return Promise.reject({ reasonCode: "noSso", errors: t("Sign out and sign in again to do this") });
        return dialog({ title: t("Confirm it is you"), message: t("Sign in again with {provider} to do this. You come back to this page; then do it again.").replace("{provider}", flow.description || flow.authFlowId),
            ok: { label: t("Sign in again"), color: "primary", unelevated: true, noCaps: true } }, at).then(() => {
            const back = root.location.pathname + root.location.search;
            // a POST with the session's token: a re-authentication no other site or link can start (SEC-WEB-84)
            const form = root.document.createElement("form");
            form.method = "post";
            form.action = "/sso/reauth";
            for (const [name, value] of [["authFlowId", flow.authFlowId], ["returnTo", back], ["moquiSessionToken", sessionToken()]]) {
                const input = root.document.createElement("input");
                input.type = "hidden";
                input.name = name;
                input.value = value;
                form.appendChild(input);
            }
            root.document.body.appendChild(form);
            form.submit();
            // the page is left; one that the browser brings back as it was has not confirmed anything
            return new Promise((_, reject) => root.addEventListener("pageshow", () => reject({ reasonCode: "cancelled" }), { once: true }));
        });
    }

    /** The code of the second factor: one to send first when the account has an email or phone factor, then the code. */
    async function withCode(answer, at) {
        let text = answer.codeText || t("Enter the authentication code");
        const sendable = answer.sendableFactors || [];
        if (sendable.length) {
            const items = [{ label: t("I have a code"), value: "" }].concat(sendable.map((f) => ({ label: t("Send a code to") + " " + f.label, value: f.factorId })));
            const factorId = await dialog({ title: t("Confirm it is you"), message: text, options: { type: "radio", model: "", items },
                ok: { label: t("Next"), color: "primary", unelevated: true, noCaps: true } }, at);
            if (factorId) {
                const sent = await request("sendCode", { factorId });
                if (sent.errors) text = sent.errors;
            }
        }
        for (let i = 0; i < TRIES; i++) {
            const code = await dialog({ title: t("Confirm it is you"), message: text, prompt: { model: "", type: "text", isValid: (v) => !!String(v || "").trim() },
                ok: { label: t("Confirm"), color: "primary", unelevated: true, noCaps: true } }, at);
            const out = await request("password", { code: String(code).trim() });
            if (out.reauthenticated) return true;
            if (out.errors && !out.codeNeeded) throw { reasonCode: out.reasonCode || "notConfirmed", errors: out.errors };
            text = out.codeText || t("Authentication code is not valid");
        }
        throw { reasonCode: "notConfirmed", errors: t("Authentication code is not valid") };
    }

    /** Asks the user to confirm who they are (see above); resolves when the server took it. */
    async function confirm(known, at = place()) {
        const info = known || await check();
        if (info.method === "sso") return viaSso(info, at);
        let message = t("Enter your password to do this.");
        for (let i = 0; i < TRIES; i++) {
            const password = await dialog({ title: t("Confirm it is you"), message, prompt: { model: "", type: "password", isValid: (v) => !!v },
                ok: { label: t("Confirm"), color: "primary", unelevated: true, noCaps: true } }, at);
            const out = await request("password", { password });
            if (out.reauthenticated) return true;
            if (out.codeNeeded) return withCode(out, at);
            message = out.errors || t("The password is not valid");
        }
        throw { reasonCode: "notConfirmed", errors: t("The password is not valid") };
    }

    async function ensure() {
        const at = place();
        const info = await check();
        if (info.recent && Number(info.authAgeSeconds) <= MAX_AGE_SECONDS - ROOM_SECONDS) return true;
        return confirm(info, at);
    }

    function retry(fn) {
        return Promise.resolve().then(fn).catch((err) => {
            if (!err || err.reasonCode !== "reauthRequired") throw err;
            return confirm().then(() => fn());
        });
    }

    moqui.reauth = { check, confirm, ensure, retry };
})(window);
