// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, '../../..');
const bridgePath = path.join(repoRoot, 'crates/moqui-mobile/src/bridge.js');
const signInPath = path.join(repoRoot, 'crates/moqui-desktop/shell/screens/SignIn.qvue');
const shellCssPath = path.join(repoRoot, 'crates/moqui-desktop/shell/shell.css');
const shellJsPath = path.join(repoRoot, 'crates/moqui-desktop/shell/js/shell.js');

function makeStorage(initial = {}) {
    const map = new Map(Object.entries(initial));
    return {
        get length() { return map.size; },
        key(i) { return Array.from(map.keys())[i] ?? null; },
        getItem(k) { return map.has(k) ? map.get(k) : null; },
        setItem(k, v) { map.set(String(k), String(v)); },
        removeItem(k) { map.delete(String(k)); },
        clear() { map.clear(); },
        _dump() { return Object.fromEntries(map.entries()); }
    };
}

function loadBridge({ origin = 'http://moqui-app.localhost', pathname = '/apps/work', search = '', hash = '', ipcHandler, localInitial = {}, sessionInitial = {}, shellApi = null } = {}) {
    const code = fs.readFileSync(bridgePath, 'utf8');
    const calls = [];
    const events = [];
    const localStorage = makeStorage(localInitial);
    const sessionStorage = makeStorage(sessionInitial);
    const location = {
        origin,
        pathname,
        search,
        hash,
        href: origin + pathname + search + hash
    };

    class FakeXHR {
        open(method, url) { this.method = method; this.url = url; }
        setRequestHeader() {}
        send() {
            if (this.url === '/__moqui-app/page') {
                this.status = 200;
                this.responseText = JSON.stringify({ storageScope: 'acct-1', clearScopes: [], home: false });
            } else {
                this.status = 404;
                this.responseText = '';
            }
        }
    }

    class FakeCustomEvent {
        constructor(type, init = {}) {
            this.type = type;
            this.detail = init.detail;
        }
    }

    const windowObj = {
        location,
        localStorage,
        sessionStorage,
        ipc: {},
        __TAURI_INTERNALS__: {
            invoke(cmd, args) {
                calls.push({ cmd, args });
                if (ipcHandler) return ipcHandler(cmd, args);
                return Promise.resolve({ status: 'ok' });
            }
        },
        fetch: async () => new Response('', { status: 200 }),
        addEventListener() {},
        dispatchEvent(ev) { events.push(ev); return true; },
        CustomEvent: FakeCustomEvent,
        moquiShell: shellApi,
        document: {
            readyState: 'complete',
            hidden: false,
            body: { appendChild() {} },
            getElementById() { return null; },
            createElement() { return { setAttribute() {}, style: {}, addEventListener() {} }; },
            addEventListener() {}
        }
    };
    windowObj.window = windowObj;
    windowObj.self = windowObj;
    windowObj.top = windowObj;

    const sandbox = {
        window: windowObj,
        location,
        document: windowObj.document,
        XMLHttpRequest: FakeXHR,
        CustomEvent: FakeCustomEvent,
        URL,
        Headers,
        Request,
        Response,
        FileReader: class {},
        HTMLElement: class { click() {} },
        HTMLAnchorElement: class { click() {} },
        console: { info() {}, warn() {}, error() {} },
        setTimeout,
        clearTimeout,
        btoa: (s) => Buffer.from(s, 'binary').toString('base64'),
        atob: (s) => Buffer.from(s, 'base64').toString('binary')
    };

    vm.runInNewContext(code, sandbox, { filename: 'bridge.js' });
    if (origin === 'http://moqui-shell.localhost' && typeof windowObj.__moquiShellNonce === 'function') {
        windowObj.__moquiShellNonce('test-nonce');
    }
    return { window: windowObj, moquiDesktop: windowObj.moquiDesktop, calls, events, localStorage, sessionStorage };
}

test('requireSignIn handles 401 recovery on appPage and preserves local drafts', async () => {
    const draftStore = new Map([['draft:entry-1', '{"text":"unsent local draft"}']]);
    const env = loadBridge({
        origin: 'http://moqui-app.localhost',
        pathname: '/apps/notes',
        search: '?tab=editor',
        hash: '#draft-1',
        localInitial: { 'acct-1:localDraft': 'keep-me-intact' },
        sessionInitial: { 'acct-1:unsent': 'still-here' },
        ipcHandler: async (cmd, args) => {
            if (cmd === 'draft_get') return draftStore.get(args.key) ?? null;
            if (cmd === 'client_require_sign_in') return { status: 'signin_opened', ...args };
            return null;
        }
    });

    // Simulate HTTP 401 recovery calling requireSignIn with reason and returnPath.
    const result = await env.moquiDesktop.requireSignIn({
        reason: 'session_expired',
        returnPath: '/apps/notes?tab=editor#draft-1'
    });

    assert.equal(result.status, 'signin_opened');
    assert.equal(env.calls.length, 1);
    assert.equal(env.calls[0].cmd, 'client_require_sign_in');
    assert.deepEqual(JSON.parse(JSON.stringify(env.calls[0].args)), {
        reason: 'session_expired',
        returnPath: '/apps/notes?tab=editor#draft-1'
    });

    // Pending metadata recorded for SignIn.qvue without wiping local drafts.
    const pending = JSON.parse(env.sessionStorage.getItem('moqui.shell.pendingSignIn'));
    assert.deepEqual(pending, { reason: 'session_expired', returnPath: '/apps/notes?tab=editor#draft-1' });
    assert.equal(env.localStorage.getItem('acct-1:localDraft'), 'keep-me-intact');
    assert.equal(env.sessionStorage.getItem('acct-1:unsent'), 'still-here');
    assert.equal(await env.moquiDesktop.drafts.get('draft:entry-1'), '{"text":"unsent local draft"}');
});

test('requireSignIn falls back to client_show_shell on older hosts', async () => {
    const env = loadBridge({
        origin: 'http://moqui-app.localhost',
        pathname: '/apps/inbox',
        ipcHandler: async (cmd) => {
            if (cmd === 'client_require_sign_in') throw new Error('Command client_require_sign_in not found');
            if (cmd === 'client_show_shell') return null;
            return null;
        }
    });

    const result = await env.moquiDesktop.requireSignIn({ reason: 'unauthorized' });
    assert.equal(result.status, 'shell');
    assert.equal(result.returnPath, '/apps/inbox');
    assert.deepEqual(env.calls.map((c) => c.cmd), ['client_require_sign_in', 'client_show_shell']);
});

test('requireSignIn rejects external, protocol-relative, javascript, data, and malformed returnPath values', async () => {
    const env = loadBridge({ origin: 'http://moqui-app.localhost', pathname: '/apps/home' });
    const malicious = [
        'https://evil.example/phish',
        'http://other.localhost/steal',
        '//evil.example/steal',
        'javascript:alert(1)',
        'JAVASCRIPT:void(0)',
        'data:text/html,<script>alert(1)</script>',
        'vbscript:msgbox(1)',
        'file:///etc/passwd',
        '/\\evil.example',
        '\\\\evil.example',
        '/apps/ok\r\nInjected: 1',
        'evil.example/no-leading-slash',
        12345
    ];

    for (const bad of malicious) {
        await assert.rejects(
            () => env.moquiDesktop.requireSignIn({ reason: 'session_expired', returnPath: bad }),
            /Invalid returnPath/,
            `Expected rejection for returnPath=${JSON.stringify(bad)}`
        );
    }
    // No IPC calls must happen for rejected returnPath values.
    assert.equal(env.calls.length, 0);
});

test('requireSignIn accepts valid relative, hash, query, and same-origin URLs', async () => {
    const env = loadBridge({
        origin: 'http://moqui-app.localhost',
        ipcHandler: async (cmd, args) => ({ cmd, args })
    });

    const cases = [
        ['#people', '#people'],
        ['?view=list', '?view=list'],
        ['/apps/work/detail?id=7#top', '/apps/work/detail?id=7#top'],
        ['http://moqui-app.localhost/apps/work#section', '/apps/work#section']
    ];

    for (const [input, expected] of cases) {
        const res = await env.moquiDesktop.requireSignIn({ reason: 'account_required', returnPath: input });
        assert.equal(res.args.returnPath, expected);
    }
});

test('requireSignIn on shell origin notifies moquiShell and dispatches custom event', async () => {
    const received = [];
    const env = loadBridge({
        origin: 'http://moqui-shell.localhost',
        shellApi: {
            requireSignIn(detail) {
                received.push(detail);
                return { status: 'signin', ...detail };
            }
        }
    });

    const out = await env.moquiDesktop.requireSignIn({ reason: 'session_expired', returnPath: '#section' });
    assert.equal(out.status, 'signin');
    assert.deepEqual(JSON.parse(JSON.stringify(received)), [{ reason: 'session_expired', returnPath: '#section' }]);
    assert.equal(env.events.length, 1);
    assert.equal(env.events[0].type, 'moqui:require-sign-in');
});

test('shell.css supports prefers-color-scheme: dark and 420px responsive card', () => {
    const css = fs.readFileSync(shellCssPath, 'utf8');
    assert.match(css, /color-scheme:\s*light dark/);
    assert.match(css, /@media\s*\(prefers-color-scheme:\s*dark\)/);
    assert.match(css, /\.m-shell-sign-in\s*\{[^}]*max-width:\s*420px/);
    assert.match(css, /overflow-wrap:\s*anywhere/);
    assert.match(css, /env\(safe-area-inset-bottom\)/);
});

test('SignIn.qvue clears password into WeakMap, shows reason, exposes overflow report item, and validates returnPath', async () => {
    const src = fs.readFileSync(signInPath, 'utf8');
    assert.match(src, /Report an issue/);
    assert.match(src, /Remove from this computer/);
    assert.match(src, /Accounts on this computer/);
    assert.match(src, /m-shell-sign-in-reason/);
    assert.match(src, /new WeakMap\(\)/);

    const scriptMatch = src.match(/<script>([\s\S]*?)<\/script>/);
    assert.ok(scriptMatch, 'SignIn.qvue must have <script>');

    const signInCalls = [];
    const openRemoteCalls = [];
    let reported = false;
    const mod = { exports: {} };
    const sandbox = {
        module: mod,
        moqui: { t: (s) => s, shellPrivacy() {} },
        location: { hash: '' },
        window: {
            moquiDesktop: {
                signIn: async (payload) => { signInCalls.push(payload); return { status: 'ok' }; },
                openRemote: async (p) => { openRemoteCalls.push(p); },
                reportIssue: async () => { reported = true; }
            }
        },
        WeakMap
    };
    vm.runInNewContext(scriptMatch[1], sandbox, { filename: 'SignIn.qvue' });
    const comp = mod.exports;

    const vmInst = Object.assign(
        {
            state: { accounts: [{ id: 'a1', username: 'alice', server: 'https://erp.example.com', signedIn: false }], current: 'a1', deviceMode: 'personal' },
            failed: '',
            asked: false,
            retryServer: '',
            reason: 'session_expired',
            returnPath: '/apps/work#draft'
        },
        comp.data.call({
            state: { accounts: [{ id: 'a1', username: 'alice', server: 'https://erp.example.com', signedIn: false }], current: 'a1', deviceMode: 'personal' },
            asked: false,
            retryServer: ''
        })
    );
    for (const [k, fn] of Object.entries(comp.computed)) {
        Object.defineProperty(vmInst, k, { get() { return fn.call(vmInst); }, configurable: true });
    }
    for (const [k, fn] of Object.entries(comp.methods)) {
        vmInst[k] = fn.bind(vmInst);
    }

    assert.equal(vmInst.reasonText, 'Your session expired. Sign in again to continue.');
    assert.equal(vmInst.safeReturnPath, '/apps/work#draft');

    // External returnPath is rejected by SignIn.qvue too.
    vmInst.returnPath = 'https://evil.example/hijack';
    assert.equal(vmInst.safeReturnPath, '');
    vmInst.returnPath = 'javascript:alert(1)';
    assert.equal(vmInst.safeReturnPath, '');
    vmInst.returnPath = '/apps/work#draft';

    vmInst.password = 'secret-pass-value';
    vmInst.submit();
    // Password is cleared from component state immediately on submit.
    assert.equal(vmInst.password, '');
    await new Promise((r) => setTimeout(r, 10));
    assert.equal(signInCalls.length, 1);
    assert.equal(signInCalls[0].password, 'secret-pass-value');
    assert.deepEqual(openRemoteCalls, ['/apps/work#draft']);

    vmInst.reportIssue();
    assert.equal(reported, true);

    // shell.js exposes requireSignIn, and is dark as the system is until the user's own choice is known
    const shellJs = fs.readFileSync(shellJsPath, 'utf8');
    assert.match(shellJs, /dark: config && config\.darkMode[^\n]*"auto"/);
    assert.match(shellJs, /moqui\.shell\.pendingSignIn/);
});
