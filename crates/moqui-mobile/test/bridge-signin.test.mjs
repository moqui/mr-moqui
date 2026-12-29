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
const desktopBridgePath = path.join(repoRoot, 'crates/moqui-desktop/src/bridge.js');
const signInPath = path.join(repoRoot, 'crates/moqui-desktop/shell/screens/SignIn.qvue');
const shellCssPath = path.join(repoRoot, 'crates/moqui-desktop/shell/shell.css');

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

function loadBridge({ origin = 'http://moqui-app.localhost', pathname = '/apps/work', search = '', hash = '', ipcHandler, localInitial = {}, sessionInitial = {}, bridge = bridgePath } = {}) {
    const code = fs.readFileSync(bridge, 'utf8');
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
        navigator: { userAgent: 'Linux' },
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

const APP = 'http://moqui-app.localhost';
const SHELL = 'http://moqui-shell.localhost';
const plain = (value) => JSON.parse(JSON.stringify(value));

test('requireSignIn asks the app with a reason and the page to come back to, and keeps nothing in the page', async () => {
    for (const bridge of [bridgePath, desktopBridgePath]) {
        const env = loadBridge({ bridge, origin: APP, pathname: '/qapps/notes', search: '?tab=editor', hash: '#draft-1',
            localInitial: { 'acct-1:localDraft': 'keep-me-intact' }, sessionInitial: { 'acct-1:unsent': 'still-here' },
            ipcHandler: async () => ({ status: 'signin' }) });
        assert.deepEqual(plain(await env.moquiDesktop.requireSignIn({ reason: 'session_expired', server: 'https://other.example' })), { status: 'signin' });
        assert.deepEqual(plain(env.calls), [{ cmd: 'client_require_sign_in',
            args: { reason: 'session_expired', returnPath: '/qapps/notes?tab=editor#draft-1' } }]);
        assert.deepEqual(env.localStorage._dump(), { 'acct-1:localDraft': 'keep-me-intact' });
        assert.deepEqual(env.sessionStorage._dump(), { 'acct-1:unsent': 'still-here' });
    }
});

test('requireSignIn tells the page why the app refused', async () => {
    const env = loadBridge({ origin: APP, ipcHandler: async () => { throw 'This page has no account to sign in to'; } });
    await assert.rejects(() => env.moquiDesktop.requireSignIn(), /no account to sign in to/);
});

test('requireSignIn takes a path, query, hash or URL of its own origin alone', async () => {
    const env = loadBridge({ origin: APP, pathname: '/qapps/work', ipcHandler: async () => ({ status: 'signin' }) });
    for (const bad of ['https://evil.example/phish', 'http://other.localhost/steal', '//evil.example/steal', '/.//evil.example/steal',
        'javascript:alert(1)', 'JAVASCRIPT:void(0)', 'data:text/html,<script>alert(1)</script>', 'file:///etc/passwd', '/\\evil.example',
        '\\\\evil.example', '/apps/ok\r\nInjected: 1', 'evil.example/no-leading-slash', 12345]) {
        await assert.rejects(() => env.moquiDesktop.requireSignIn({ returnPath: bad }), /Invalid returnPath/, `returnPath=${JSON.stringify(bad)}`);
    }
    assert.equal(env.calls.length, 0);
    for (const [given, path] of [['#people', '/qapps/work#people'], ['?view=list', '/qapps/work?view=list'],
        ['/qapps/work/detail?id=7#top', '/qapps/work/detail?id=7#top'], [APP + '/qapps/work#section', '/qapps/work#section']]) {
        await env.moquiDesktop.requireSignIn({ returnPath: given });
        assert.equal(env.calls.at(-1).args.returnPath, path);
    }
});

test("the shell's own ask carries its load's nonce, and only the shell closes a sign-in", async () => {
    for (const bridge of [bridgePath, desktopBridgePath]) {
        const env = loadBridge({ bridge, origin: SHELL, pathname: '/' });
        await env.moquiDesktop.requireSignIn({ reason: 'unauthorized' });
        await env.moquiDesktop.signInClosed();
        assert.deepEqual(plain(env.calls), [
            { cmd: 'client_require_sign_in', args: { reason: 'unauthorized', returnPath: null, nonce: 'test-nonce' } },
            { cmd: 'client_sign_in_closed', args: { nonce: 'test-nonce' } }]);
        assert.equal(loadBridge({ bridge, origin: APP }).moquiDesktop.signInClosed, undefined);
    }
});

test('shell.css supports prefers-color-scheme: dark and 420px responsive card', () => {
    const css = fs.readFileSync(shellCssPath, 'utf8');
    assert.match(css, /color-scheme:\s*light dark/);
    assert.match(css, /@media\s*\(prefers-color-scheme:\s*dark\)/);
    assert.match(css, /\.m-shell-sign-in\s*\{[^}]*max-width:\s*420px/);
    assert.match(css, /overflow-wrap:\s*anywhere/);
    assert.match(css, /env\(safe-area-inset-bottom\)/);
});

// Sign in (SignIn.qvue) as its component: its state, computed values and methods, with a host that notes what it is asked.
function signInScreen(state, asked = false) {
    const src = fs.readFileSync(signInPath, 'utf8');
    const calls = [];
    const note = (name, answer) => async (...args) => { calls.push([name, ...args]); return answer; };
    const moqui = { t: (text) => text, shellPrivacy() {}, back: { base: null } };
    const sandbox = { module: { exports: {} }, moqui, WeakMap, window: { moquiDesktop: { signIn: note('signIn', { status: 'signed-in' }),
        openRemote: note('openRemote'), switchAccount: note('switchAccount'), signInClosed: note('signInClosed'), reportIssue: note('reportIssue') } } };
    vm.runInNewContext(src.match(/<script>([\s\S]*?)<\/script>/)[1], sandbox, { filename: 'SignIn.qvue' });
    const component = sandbox.module.exports;
    const screen = { state, failed: '', asked, retryServer: '' };
    Object.assign(screen, component.data.call(screen));
    for (const [name, get] of Object.entries(component.computed)) Object.defineProperty(screen, name, { get: () => get.call(screen) });
    for (const [name, method] of Object.entries(component.methods)) screen[name] = method.bind(screen);
    component.mounted.call(screen);
    return { screen, calls, back: moqui.back, unmount: () => component.beforeUnmount.call(screen) };
}
const ALICE = { id: 'a1', username: 'alice', server: 'https://erp.example.com:8443', signedIn: true };
const BOB = { id: 'b1', username: 'bob', server: 'https://other.example.com', signedIn: true };
const ASKED = { account: 'a1', server: 'erp.example.com:8443', reason: 'session_expired' };

test('the password leaves the field as it is sent, and the host alone goes on after the sign-in', async () => {
    const { screen, calls } = signInScreen({ accounts: [{ ...ALICE, signedIn: false }], current: 'a1', deviceMode: 'personal' });
    assert.equal(screen.askedBy, null);
    assert.equal(screen.canCancel, false);
    screen.password = 'secret-pass-value';
    screen.submit();
    assert.equal(screen.password, '');
    await new Promise((resolve) => setTimeout(resolve, 5));
    assert.equal(calls.length, 1);
    assert.equal(calls[0][1].password, 'secret-pass-value');
    screen.reportIssue();
    assert.equal(calls[1][0], 'reportIssue');
});

test('a sign-in a page asked for names its server, has its account filled in, and closing it goes back to the page', async () => {
    const { screen, calls, back, unmount } = signInScreen({ accounts: [BOB, ALICE], current: 'a1', deviceMode: 'personal', signedIn: true, signInAsked: ASKED });
    assert.equal(screen.askedText, 'erp.example.com:8443 asks you to sign in.');
    assert.equal(screen.reasonText, 'Your session expired. Sign in again to continue.');
    assert.deepEqual([screen.server, screen.username], [ALICE.server, 'alice']);
    // its own account in the list is the one to sign in to, another is switched to
    screen.choose(ALICE);
    assert.deepEqual(calls, []);
    assert.equal(screen.canCancel, true);
    assert.equal(back.base(), true, "Android's Back closes it");
    assert.deepEqual(calls, [['signInClosed']]);
    screen.choose(BOB);
    assert.deepEqual(calls[1], ['switchAccount', 'b1']);
    unmount();
    assert.equal(back.base, null);
    // Add an account goes back as before, and an account signed out has nothing to go back to
    const added = signInScreen({ accounts: [ALICE], current: 'a1', signedIn: true }, true);
    added.screen.cancel();
    assert.deepEqual([added.screen.username, added.back.base, added.calls], ['', null, [['switchAccount', 'a1']]]);
    const out = signInScreen({ accounts: [{ ...ALICE, signedIn: false }], current: 'a1', signedIn: false, signInAsked: ASKED });
    assert.deepEqual([out.screen.canCancel, out.back.base()], [false, false]);
});
