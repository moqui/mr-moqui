/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * The page side of the vault module (plans/archive/Vault-Instances.md §3.6; docs/security/Vaults.md). It starts
 * VaultWorker.js, which holds moqui_vault.wasm and every key; the page asks it for one item at a time.
 *
 *   const vault = new MoquiVaultClient({ wasmIntegrity: "sha256-...", workerIntegrity: "sha256-..." });
 *   await vault.start();
 *   const opened = await vault.personalOpen({ personal_key_id, user_id, public, passphrase_wrap, passphrase });
 *   const { body } = await vault.itemOpen({ vault_id, key_version, item_id, wrapped_item_key, sealed_body });
 *   const { code, next, remaining_ms } = await vault.itemOtp({ ...sameArgs, now: Date.now() });   // the seed stays in the module
 *   await vault.copy(secretText);   // cleared from the clipboard after 30 s
 *   const stream = await vault.streamEncrypt({ vault_id, key_version, item_id, wrapped_item_key, aad });   // a large file
 *   send(stream.header); send(await stream.update(bytes)); send(await stream.finish());   // see MoquiVaultStream
 *
 * The page fetches the worker's script and the module itself, each with its integrity hash when one is given (and that
 * hash in its URL, ?v=, so a copy cached before an upgrade is not taken), then starts the worker from a blob: URL (the
 * vault screens' policy, vault@screen-policy, allows worker-src blob: and 'wasm-unsafe-eval') and
 * hands it the module's bytes. The vault locks after `idleMinutes` with no call (15 by default) and on lock(); a lock
 * zeroes the module's memory in the worker.
 *
 * In the desktop and mobile apps (plans/archive/Vault-Instances.md V5) the page bridge has window.moquiDesktop.vault: the app
 * runs the same module natively, one session per account, and the client calls it there with the same ops. It then
 * loads no worker and no module from the server (the app refuses them), the app keeps what it has seen of each vault
 * (rollback memory), and device memory (deviceMemory, remember, restore, forget) can keep the personal key open for a
 * time under a key in the device's key store.
 */
"use strict";
(function (global) {
    // the app's native vault, when the page runs in the desktop or mobile app
    const nativeVault = () => {
        const bridge = global.moquiDesktop;
        return bridge && bridge.vault && typeof bridge.vault.call === "function" ? bridge.vault : null;
    };
    const here = (global.document && global.document.currentScript && global.document.currentScript.src) || "/js/vault/VaultClient.js";
    // A file beside this one, named by its integrity hash when it has one (?v=<hash>): a copy the browser cached before an
    // upgrade is then never asked for under the new hash, which it would fail.
    const beside = (file, integrity) => {
        const url = new URL(file, typeof location !== "undefined" && location.href ? new URL(here, location.href) : here);
        if (integrity) url.searchParams.set("v", String(integrity).replace(/^sha256-/, ""));
        return url.href;
    };

    // The app's answer to a page that may not call its vault (moqui-client-tauri vault.rs): a vault screen whose page loaded
    // another screen since its document (the app's menu, then back) gets the vault again only as a new document.
    const REFUSED_HERE = "Only the vault's own screens may use the vault";
    // a page loaded anew for that within this long is not loaded again: a refusal that a new document does not end
    const RELOAD_GAP_MS = 10000;

    const toHex = (value) => typeof value === "string" ? value
        : Array.from(new Uint8Array(value.buffer || value, value.byteOffset || 0, value.byteLength), (byte) => byte.toString(16).padStart(2, "0")).join("");
    const fromHex = (text) => Uint8Array.from({ length: text.length / 2 }, (_, at) => parseInt(text.substr(at * 2, 2), 16));

    /**
     * A large file sealed or opened piece by piece (streamEncrypt, streamDecrypt). The module holds it, with its key, under an id
     * of its own, so a page may have several at once. update(bytes) takes the next bytes, as many as there are, and finish(bytes)
     * the last, if any are left; each resolves to the bytes to send on (a Uint8Array, often empty). They are made one after the other
     * in the order they are called, awaited or not. What streamDecrypt gives before its finish resolved is only the beginning of the
     * file: do not take it for all of it. A stream ends with its finish, an error, drop(), a lock, the page, or when 16 others were
     * used since. It cannot be taken up again: send the pieces already sealed again, or begin anew, which has another header.
     */
    class MoquiVaultStream {
        constructor(client, op, started) {
            this.client = client;
            this.op = op;
            this.id = started.stream;
            /** The 40 bytes that go in front of the ciphertext. */
            this.header = fromHex(started.header);
            this.last = Promise.resolve();
        }
        step(name, bytes) {
            const [from, to] = this.op === "stream_encrypt" ? ["plaintext", "ciphertext"] : ["ciphertext", "plaintext"];
            const args = { stream: this.id, [from]: bytes ? toHex(bytes) : "" };
            // the app may answer calls made at once in any order; an earlier error is this call's too
            this.last = this.last.then(() => this.client.call(this.op + "_" + name, args)).then((out) => fromHex(out[to]));
            return this.last;
        }
        update(bytes) { return this.step("update", bytes); }
        finish(bytes) { return this.step("finish", bytes); }
        /** Gives the stream up; its keys are dropped. Never rejects. */
        async drop() {
            await this.last.catch(() => {});
            await this.client.call("stream_drop", { stream: this.id }).catch(() => {});
        }
    }

    class MoquiVaultClient {
        constructor(options) {
            const o = options || {};
            this.workerIntegrity = o.workerIntegrity || null;
            this.wasmIntegrity = o.wasmIntegrity || null;
            this.workerUrl = o.workerUrl || beside("VaultWorker.js", this.workerIntegrity);
            this.wasmUrl = o.wasmUrl || beside("moqui_vault.wasm", this.wasmIntegrity);
            this.idleMs = (o.idleMinutes == null ? 15 : o.idleMinutes) * 60000;
            this.clipboardMs = (o.clipboardSeconds == null ? 30 : o.clipboardSeconds) * 1000;
            this.onLock = o.onLock || null;
            this.worker = null;
            this.nextId = 1;
            this.waiting = new Map();
            this.idleTimer = null;
            this.native = nativeVault();
            this.nativeReady = false;
            this.reload = o.reload || (() => global.location.reload());
            // the highest revision of each item opened, as its body holds it: the app keeps it; a browser in this client, and in
            // localStorage per user (options.userId) and vault, so a page loaded anew keeps it too (§3.12)
            this.revisions = new Map();
            this.userId = o.userId || "";
            if (!this.native && this.userId && global.addEventListener) global.addEventListener("storage", (event) => this.storeChanged(event));
        }

        async fetchChecked(url, integrity) {
            const response = await fetch(url, integrity ? { integrity, credentials: "same-origin" } : { credentials: "same-origin" });
            if (!response.ok) throw new Error("could not load " + url + ": " + response.status);
            return response;
        }

        /**
         * A call of the app's native vault (call or memory); when the app answers that this page may not call it, the page
         * loads itself again, as a new document the app lets call (once in RELOAD_GAP_MS, so a refusal that persists is
         * shown instead), and the refusal still goes to the caller.
         */
        async nativeDo(kind, ...args) {
            try {
                return await this.native[kind](...args);
            } catch (err) {
                if (String((err && err.message) || err) === REFUSED_HERE) {
                    let last = 0;
                    try { last = Number(global.sessionStorage.getItem("moqui.vault.reloadedAt")) || 0; } catch (e) { last = 0; }
                    if (Date.now() - last > RELOAD_GAP_MS) {
                        try { global.sessionStorage.setItem("moqui.vault.reloadedAt", String(Date.now())); } catch (e) { /* none kept */ }
                        this.reload();
                    }
                }
                throw err;
            }
        }

        /** Loads the worker and the module; resolves once the module is ready. */
        async start() {
            if (this.native) {
                if (!this.nativeReady) {
                    await this.nativeDo("call", "configure", { idle_minutes: Math.max(1, Math.round(this.idleMs / 60000)) });
                    this.nativeReady = true;
                }
                return;
            }
            if (this.worker) return;
            const script = await (await this.fetchChecked(this.workerUrl, this.workerIntegrity)).text();
            const blobUrl = URL.createObjectURL(new Blob([script], { type: "text/javascript" }));
            this.worker = new Worker(blobUrl, { type: "module" });
            URL.revokeObjectURL(blobUrl);
            this.worker.onmessage = (event) => {
                const { id, ok, result, error } = event.data || {};
                const pending = this.waiting.get(id);
                if (!pending) return;
                this.waiting.delete(id);
                if (ok) pending.resolve(result);
                else pending.reject(new Error(error));
            };
            this.worker.onerror = (event) => {
                for (const pending of this.waiting.values()) pending.reject(new Error(event.message || "the vault worker failed"));
                this.waiting.clear();
            };
            const bytes = await (await this.fetchChecked(this.wasmUrl, this.wasmIntegrity)).arrayBuffer();
            await this.post({ op: "init", bytes }, [bytes]);
        }

        post(message, transfer) {
            const id = this.nextId++;
            return new Promise((resolve, reject) => {
                this.waiting.set(id, { resolve, reject });
                this.worker.postMessage(Object.assign({ id }, message), transfer || []);
            });
        }

        /**
         * One call of the module (crates/moqui-vault/src/ops.rs); each resets the idle timer but a passive one (options.passive),
         * which a page makes on a timer rather than on the user's word, so a list of codes left open still locks.
         */
        async call(op, args, options) {
            const active = !(options && options.passive);
            if (this.native) {
                await this.start();
                if (active) this.touch();
                return this.nativeDo("call", op, args || {});
            }
            if (!this.worker) await this.start();
            if (active) this.touch();
            return this.post({ op, args: args || {} });
        }

        touch() {
            if (this.idleTimer) clearTimeout(this.idleTimer);
            // lock() does not reject; a timer has no one to report to
            if (this.idleMs > 0) this.idleTimer = setTimeout(() => this.lock(), this.idleMs);
        }

        /**
         * Drops every key: the module forgets them and the worker zeroes its memory. When the worker cannot answer, it is
         * ended, which drops its memory with it. Never rejects.
         */
        async lock(options) {
            if (this.idleTimer) clearTimeout(this.idleTimer);
            this.idleTimer = null;
            if (this.native) {
                // with {forget: true} (the page's Lock), the app's device memory of the key goes too
                try {
                    await this.native.call("lock", { forget: !!(options && options.forget) });
                } catch (e) {
                    // the app locks the account's session on its own as well (idle, sign-out, the device's lock)
                }
            } else if (!this.worker) {
                return;
            } else {
                try {
                    await this.post({ op: "lock" });
                } catch (e) {
                    this.terminate();
                }
            }
            if (this.onLock) {
                try {
                    this.onLock();
                } catch (e) {
                    // the page's callback failing does not undo the lock
                }
            }
        }

        /** Ends the worker; a later call starts a new one. */
        terminate() {
            if (this.idleTimer) clearTimeout(this.idleTimer);
            if (this.native) {
                this.native.call("lock", {}).catch(() => {});
                return;
            }
            if (this.worker) this.worker.terminate();
            this.worker = null;
            for (const pending of this.waiting.values()) pending.reject(new Error("the vault worker was ended"));
            this.waiting.clear();
        }

        /** Copies a value, and clears the clipboard after clipboardSeconds when it still holds that value. */
        async copy(text) {
            await navigator.clipboard.writeText(text);
            setTimeout(async () => {
                try {
                    if ((await navigator.clipboard.readText()) !== text) return;
                } catch (e) {
                    // reading needs a permission the page may not have; clear anyway
                }
                try {
                    await navigator.clipboard.writeText("");
                } catch (e) {
                    // a page without focus may not write the clipboard: clear it when the window has focus again
                    const clear = async () => {
                        window.removeEventListener("focus", clear);
                        try {
                            if ((await navigator.clipboard.readText()) !== text) return;
                        } catch (e2) {
                            // no permission to read: clear anyway
                        }
                        try { await navigator.clipboard.writeText(""); } catch (e3) { /* nothing more to do */ }
                    };
                    if (typeof window !== "undefined") window.addEventListener("focus", clear);
                }
            }, this.clipboardMs);
        }

        /** Where a browser keeps the revisions of `vault`'s items it opened; null without a userId (this client only). */
        revisionsKey(vault) { return this.userId ? "moquiVault.revisions." + this.userId + "." + vault : null; }

        /**
         * The highest revision opened of each item of `vault` ({itemId: revision} as a Map), read from localStorage at each call:
         * another tab may have opened a later one since. The higher of the two stays; what was kept there and is gone was forgotten.
         */
        revisionsKept(vault) {
            let seen = this.revisions.get(vault);
            if (!seen) this.revisions.set(vault, seen = new Map());
            try {
                const key = this.revisionsKey(vault);
                const kept = key && global.localStorage ? global.localStorage.getItem(key) : null;
                // the same text as last time is not read again: a list opens many items
                if (kept === (seen.kept || null)) return seen;
                if (kept == null) seen.clear();
                for (const [itemId, revision] of Object.entries(JSON.parse(kept || "{}") || {})) {
                    if ((Number(revision) || 0) > (seen.get(itemId) || 0)) seen.set(itemId, Number(revision));
                }
                seen.kept = kept;
            } catch (e) {
                // a private window or a refused store keeps it for this client only
            }
            return seen;
        }

        /** Another tab had a vault forgotten (forgetSeen), or the site's data was cleared: this one forgets it too. */
        storeChanged(event) {
            if (event.newValue != null) return;
            for (const vault of Array.from(this.revisions.keys())) {
                if (event.key == null || event.key === this.revisionsKey(vault)) this.revisions.delete(vault);
            }
        }

        /**
         * One of the calls that open an item. Its answer's `revision` is the one sealed in the body, so a browser tells an older
         * copy whatever the server's row says: `older` is true when a later one was opened before. The app refuses such a copy by
         * itself. With {current: false} the body is not the item's current row (an earlier version, an export) and nothing is
         * compared or kept.
         */
        async opened(op, args, options) {
            const out = await this.call(op, args, options);
            if (this.native || !args || args.current === false || !out || !out.revision) return out;
            const vault = args.vault_id || "";
            const seen = this.revisionsKept(vault);
            const kept = seen.get(args.item_id) || 0;
            if (out.revision < kept) return Object.assign(out, { older: true });
            if (out.revision > kept) {
                seen.set(args.item_id, out.revision);
                try {
                    const key = this.revisionsKey(vault);
                    const text = JSON.stringify(Object.fromEntries(seen));
                    if (key && global.localStorage) {
                        global.localStorage.setItem(key, text);
                        seen.kept = text;
                    }
                } catch (e) {
                    // as above
                }
            }
            return out;
        }

        /**
         * The items of a list ({vault_id, items: [{item_id, revision}]}) whose row names a lower revision than the highest body
         * opened before ({older: [item_id]}), kept by the app across runs, in a browser in localStorage under the client's userId.
         */
        async revisionsSeen(args) {
            if (this.native) return this.call("revisions_seen", args);
            const seen = this.revisionsKept((args && args.vault_id) || "");
            return { older: ((args && args.items) || []).filter((row) => (seen.get(row.item_id) || 0) > (row.revision || 0)).map((row) => row.item_id) };
        }

        /**
         * A browser forgets the revisions it kept of a vault's items ({vault_id}), on the user's word that the server was restored
         * from a backup. The app forgets only when its account is taken off the device and added again, never on a page's word.
         */
        async forgetSeen(args) {
            const vault = (args && args.vault_id) || "";
            if (this.native) return { forgotten: false };
            this.revisions.delete(vault);
            try {
                const key = this.revisionsKey(vault);
                if (key && global.localStorage) global.localStorage.removeItem(key);
            } catch (e) {
                // nothing was kept there
            }
            return { forgotten: true };
        }

        /** Device memory in the app: {available, kind, until, open, maxMinutes}; a browser has none. */
        async deviceMemory() {
            if (!this.native) return { available: false, kind: null, until: null, open: false };
            return this.nativeDo("memory", "state");
        }
        /** The app remembers the open personal key for minutes (at most what the server allows): {until, kind}. */
        remember(minutes) { return this.native ? this.nativeDo("memory", "remember", minutes) : Promise.reject(new Error((global.moqui && global.moqui.l10n && global.moqui.l10n.localize) ? global.moqui.l10n.localize("Only the desktop and mobile apps remember the key") : "Only the desktop and mobile apps remember the key")); }
        /**
         * The personal key opened from the app's memory, once the server confirms it (and, on a phone, the device's lock
         * or biometrics): {opened: true, result} as personalOpen answers, or {opened: false, reason: none, ended,
         * unlock or unconfirmed}.
         */
        restore() { return this.native ? this.nativeDo("memory", "restore") : Promise.resolve({ opened: false, reason: "none" }); }
        /** The app forgets the key it remembers, and the server's record of it. */
        forget() { return this.native ? this.nativeDo("memory", "forget") : Promise.resolve({ forgotten: false }); }

        vectors() { return this.call("vectors"); }
        status() { return this.call("status"); }
        personalMake(args) { return this.call("personal_make", args); }
        personalOpen(args) { return this.call("personal_open", args); }
        personalOpenRecovery(args) { return this.call("personal_open_recovery", args); }
        /** A new key passphrase for the open personal key ({passphrase}): its new wrap to store (rewrap#PersonalKey). */
        personalRewrap(args) { return this.call("personal_rewrap", args); }
        fingerprint(args) { return this.call("fingerprint", args); }
        /** A signed check of a key, made only with the fingerprint the user compared ({fingerprint, ...}). */
        keyCheckMake(args) { return this.call("key_check_make", args); }
        verify(args) { return this.call("verify", args); }
        /** Each call that trusts a member list or wraps to a key takes the user's key_checks rows. */
        chainVerify(args) { return this.call("chain_verify", args); }
        keyVersionFirst(args) { return this.call("key_version_first", args); }
        keyVersionNext(args) { return this.call("key_version_next", args); }
        vaultKeyNew(args) { return this.call("vault_key_new", args); }
        vaultKeyWrapMember(args) { return this.call("vault_key_wrap_member", args); }
        vaultKeyOpen(args) { return this.call("vault_key_open", args); }
        vaultKeyPasswordWrap(args) { return this.call("vault_key_password_wrap", args); }
        vaultKeyPasswordOpen(args) { return this.call("vault_key_password_open", args); }
        /** A single-secret vault's generated key (HKDF, no Argon2id): made in the module unless given; answers {generated, wrap}. */
        vaultKeyGeneratedWrap(args) { return this.call("vault_key_generated_wrap", args); }
        vaultKeyGeneratedOpen(args) { return this.call("vault_key_generated_open", args); }
        /** Forgets one opened vault key version ({vault_id, key_version}): undoes a vault_rotate whose server call failed. */
        vaultKeyForget(args) { return this.call("vault_key_forget", args); }
        /** A personal vault's header (its name) sealed by, or opened with, the vault key of a version. */
        headerSeal(args) { return this.call("header_seal", args); }
        headerOpen(args) { return this.call("header_open", args); }
        vaultRotate(args) { return this.call("vault_rotate", args); }
        depositKeyNew(args) { return this.call("deposit_key_new", args); }
        /** A deposited item taken in: its key rewrapped by the vault key ({vault_id, item_id, key_version, label, deposit_wrapped_private, wrapped_item_key}). */
        depositAdopt(args) { return this.call("deposit_adopt", args); }
        /** Seals an item's body ({..., revision, opened_revision, body}): `revision` is the one this write makes, 1 for a new
         * item, else one above the row's; `opened_revision` is what the open of the item's body answered. */
        itemSeal(args) {
            // the app gives its own; a browser's is the highest it kept
            if (this.native || !args) return this.call("item_seal", args);
            const seen = this.revisionsKept(args.vault_id || "").get(args.item_id) || 0;
            return this.call("item_seal", Object.assign({}, args, { seen_revision: seen }));
        }
        /** An item's {body, revision}; see opened. */
        itemOpen(args) { return this.opened("item_open", args); }
        /** An item's name, type, URIs, tags and unmasked fields for a list ({...item_open's args, masked: [field names],
         *  otp_fields: [the TOTP field names]}), and `otp`, what its one-time code seed is (issuer, account, digits, period), never the seed. */
        itemSummary(args) { return this.opened("item_summary", args); }
        /** An item's one-time codes at `now` (epoch ms): {code, next, remaining_ms, period, digits}; the seed stays in the module.
         *  Passive: a page refreshing its codes does not hold the vault open past its idle time. */
        itemOtp(args) { return this.opened("item_otp", args, { passive: true }); }
        /** What a user scanned or pasted ({text, now}: an otpauth URI, a bare secret, or a Google Authenticator export):
         *  {entries: [{issuer, account, algorithm, digits, period, seed, code, next, remaining_ms}]}, seed the otpauth URI to seal. */
        otpParse(args) { return this.call("otp_parse", args); }
        /**
         * Begins to seal a large file: {vault_id, key_version, item_id, wrapped_item_key, label?} of an item, or {key}; aad, which says
         * what the file is (its record, name and version); chunk_size? and total_plaintext_len?. A MoquiVaultStream, whose new
         * header goes in front of what it gives.
         */
        async streamEncrypt(args) { return new MoquiVaultStream(this, "stream_encrypt", await this.call("stream_encrypt_start", this.streamArgs(args))); }
        /** Begins to open one, from its first chunk: as streamEncrypt, with its {header}. */
        async streamDecrypt(args) { return new MoquiVaultStream(this, "stream_decrypt", await this.call("stream_decrypt_start", this.streamArgs(args))); }
        /** The part of the ciphertext to fetch for the bytes {offset, len} of a file ({header, offset, len}): byte_offset_start and
         *  byte_offset_end, the header counted, and is_final, null when the header has no length. */
        streamRange(args) { return this.call("stream_range", this.streamArgs(args)); }
        /** Those bytes, of that ciphertext: streamDecrypt's args with {offset, len, ciphertext}, and is_final when the header has no length. */
        async streamDecryptRange(args) { return fromHex((await this.call("stream_decrypt_range", this.streamArgs(args))).plaintext); }
        /** The bytes among a stream's args, as the hex the module takes. */
        streamArgs(args) {
            const out = Object.assign({}, args);
            for (const name of ["header", "aad", "ciphertext"]) if (out[name] != null) out[name] = toHex(out[name]);
            return out;
        }
        deliverySend(args) { return this.call("delivery_send", args); }
        deliveryOpen(args) { return this.call("delivery_open", args); }
        leaseApprove(args) { return this.call("lease_approve", args); }
        recoveryMake(args) { return this.call("recovery_make", args); }
        recoveryMember(args) { return this.call("recovery_member", args); }
        recoverySessionStart(args) { return this.call("recovery_session_start", args); }
        recoveryShareDeliver(args) { return this.call("recovery_share_deliver", args); }
        recoveryCombine(args) { return this.call("recovery_combine", args); }
        recoveryOpenVault(args) { return this.call("recovery_open_vault", args); }
        recoveryRekey(args) { return this.call("recovery_rekey", args); }
    }

    global.MoquiVaultClient = MoquiVaultClient;
})(typeof window !== "undefined" ? window : self);
