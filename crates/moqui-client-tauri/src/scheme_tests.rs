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

use tauri::http::{HeaderMap, HeaderValue};

use super::{
    check_key_in, document_request, forwarded_on_shell, header_policy, page_policies, upgraded_page,
    PAGE_PERMISSIONS_POLICY,
};
use crate::tests::{fixture, Fixture};
use crate::{APP_ORIGIN, SHELL_ORIGIN};

fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (name, value) in pairs {
        map.insert(*name, HeaderValue::from_static(value));
    }
    map
}

fn get(path: &str, pairs: &[(&'static str, &'static str)]) -> tauri::http::Request<Vec<u8>> {
    let mut request = tauri::http::Request::builder().uri(format!("http://moqui-shell.localhost{path}"));
    for (name, value) in pairs {
        request = request.header(*name, *value);
    }
    request.body(Vec::new()).unwrap()
}

#[test]
fn a_navigation_is_a_document_and_a_fetch_is_not() {
    assert!(document_request(&headers(&[("sec-fetch-dest", "document")])));
    assert!(document_request(&headers(&[("sec-fetch-dest", "iframe")])));
    assert!(!document_request(&headers(&[
        ("sec-fetch-dest", "empty"),
        ("accept", "text/html,application/xhtml+xml")
    ])));
    assert!(document_request(&headers(&[(
        "accept",
        "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"
    )])));
    // loadComponent's
    assert!(!document_request(&headers(&[(
        "accept",
        "text/html,application/javascript,*/*"
    )])));
    assert!(!document_request(&headers(&[])));
}

/// A policy stays a header only when the hashes the CEF runtime adds to its `script-src` leave the page's own scripts
/// running: not one with no script policy, nor one whose inline scripts run by `'unsafe-inline'`.
#[test]
fn a_servers_policy_is_a_header_only_when_the_runtimes_hashes_leave_it_as_it_is() {
    assert!(!header_policy("frame-ancestors 'none'; form-action 'self';"));
    assert!(header_policy("frame-ancestors 'none'; script-src 'self' 'unsafe-eval'"));
    assert!(header_policy("Default-Src 'self'"));
    assert!(!header_policy(""));
    assert!(!header_policy("script-src 'self' 'UNSAFE-INLINE'"));
    assert!(!header_policy(
        "script-src 'self'; script-src-elem 'self' 'unsafe-inline'"
    ));
    assert!(!header_policy("default-src 'self' 'unsafe-inline'"));
    // the script directive decides, not the one it stands in for, nor the styles'
    assert!(header_policy("default-src 'self' 'unsafe-inline'; script-src 'self'"));
    assert!(header_policy("script-src 'self'; style-src 'self' 'unsafe-inline'"));
    // a meta tag would lose the sandbox
    assert!(header_policy("sandbox allow-scripts; script-src 'unsafe-inline'"));
}

/// The policy a server ships (MoquiDefaultConf.xml `screen-render`), in an app's window: it is in the page, not the
/// header, so the runtime's hashes do not end its inline scripts; it comes in the head, so after the scripts the runtime
/// puts first there; and it names no `connect-src` or `default-src`, so the page's calls to the app
/// (`http://ipc.localhost`) go on.
#[test]
fn the_shipped_policy_reaches_the_page_and_leaves_the_apps_scripts_and_calls_alone() {
    let conf = include_str!("../../../runtime/components/base/framework/conf/MoquiDefaultConf.xml");
    let entry = conf
        .split("<response-header ")
        .find(|entry| entry.starts_with("type=\"screen-render\" name=\"Content-Security-Policy\""))
        .unwrap();
    let shipped = entry.split("value=\"").nth(1).unwrap().split('"').next().unwrap();
    assert!(!header_policy(shipped), "{shipped}");
    let policies = page_policies(&[shipped]);
    for kept in [
        "object-src 'none'",
        "base-uri 'none'",
        "script-src 'self' 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval'",
    ] {
        assert!(policies[0].contains(kept), "{kept} in {policies:?}");
    }
    assert!(!policies[0].contains("connect-src") && !policies[0].contains("default-src"));
    let page = String::from_utf8(upgraded_page(
        b"<html><head><script>app()</script></head></html>".to_vec(),
        &policies,
    ))
    .unwrap();
    assert!(
        page.starts_with("<html><head><meta http-equiv=\"Content-Security-Policy\""),
        "{page}"
    );
}

/// SEC-CLI-105: a server's page in an app window gets `upgrade-insecure-requests` as a meta tag at the start of its
/// head, so its `http://` loads of other hosts go over https (the app's own `http://*.localhost` origins are not
/// upgraded, which Chromium 156 was seen to keep), and a page with no head still gets it before its content and after
/// its doctype, so it stays in standards mode.
#[test]
fn a_servers_page_has_its_loads_of_other_hosts_upgraded_in_its_head() {
    let meta = "<meta http-equiv=\"Content-Security-Policy\" content=\"upgrade-insecure-requests\">";
    let page = |html: &str| String::from_utf8(upgraded_page(html.as_bytes().to_vec(), &page_policies(&[]))).unwrap();
    assert_eq!(
        page("<!DOCTYPE html><html lang=\"en\"><HEAD><title>t</title></HEAD><body><header>h</header></body></html>"),
        format!("<!DOCTYPE html><html lang=\"en\"><HEAD>{meta}<title>t</title></HEAD><body><header>h</header></body></html>")
    );
    assert_eq!(
        page("<html><head data-x=\"1\"></head></html>"),
        format!("<html><head data-x=\"1\">{meta}</head></html>")
    );
    // no head: after the html tag, else the doctype, else first; a <header> is not a head
    assert_eq!(
        page("<html><body>x</body></html>"),
        format!("<html>{meta}<body>x</body></html>")
    );
    assert_eq!(
        page("<!doctype html><header>x</header>"),
        format!("<!doctype html>{meta}<header>x</header>")
    );
    assert_eq!(page("<p>x</p>"), format!("{meta}<p>x</p>"));
}

/// SEC-CLI-124 and SEC-CLI-90: a server's page gives the camera, microphone and location to its own origin only, so a
/// frame of another origin it embeds with `allow="camera"` does not get them by the window's grant.
#[test]
fn a_servers_page_keeps_its_media_to_its_own_origin() {
    for feature in ["camera", "microphone", "geolocation"] {
        assert!(
            PAGE_PERMISSIONS_POLICY
                .split(", ")
                .any(|directive| directive == format!("{feature}=(self)")),
            "{feature}"
        );
    }
}

#[test]
fn the_shell_takes_the_servers_data_not_its_pages_or_scripts() {
    assert!(forwarded_on_shell(&headers(&[("sec-fetch-dest", "empty")])));
    assert!(forwarded_on_shell(&headers(&[("sec-fetch-dest", "image")])));
    assert!(forwarded_on_shell(&headers(&[("accept", "*/*")])));
    for dest in [
        "document",
        "iframe",
        "script",
        "style",
        "worker",
        "sharedworker",
        "serviceworker",
        "object",
    ] {
        assert!(!forwarded_on_shell(&headers(&[("sec-fetch-dest", dest)])), "{dest}");
    }
    assert!(!forwarded_on_shell(&headers(&[(
        "accept",
        "text/html,application/xhtml+xml"
    )])));
}

/// SEC-CLI-81: every account's server pages share the app's origin, so no server's worker runs there: a service
/// worker one server's page registered would answer the next account's requests.
#[test]
fn no_servers_worker_runs_on_the_apps_origin() {
    use super::worker_request;
    for dest in ["worker", "sharedworker", "serviceworker", "ServiceWorker"] {
        assert!(worker_request(&headers(&[("sec-fetch-dest", dest)])), "{dest}");
    }
    assert!(worker_request(&headers(&[("service-worker", "script")])));
    for dest in ["document", "iframe", "script", "style", "image", "empty", ""] {
        assert!(!worker_request(&headers(&[("sec-fetch-dest", dest)])), "{dest}");
    }
}

/// V5: the app runs its own vault module, so the server's (its worker's script and its wasm) is refused on the app's
/// origins before any account is looked at, however the path is cased or encoded; the rest of the server's scripts pass.
#[test]
fn the_servers_vault_module_is_never_loaded_in_the_app() {
    use super::vault_module_path;
    for path in [
        "/js/vault/VaultWorker.js",
        "/js/vault/moqui_vault.wasm",
        "/js/vault/MOQUI_VAULT.WASM",
        "/js/vault/%56aultWorker.js",
        "/other/mount/vaultworker.js",
        "/js/vault/VaultWorker.js/",
    ] {
        assert!(vault_module_path(path), "{path}");
    }
    for path in [
        "/js/vault/VaultClient.js",
        "/js/WebrootVue.js",
        "/qapps/boss/Commons/Vault",
    ] {
        assert!(!vault_module_path(path), "{path}");
    }
    let Fixture { state, dir, .. } = fixture("vault-module", false);
    for path in ["/js/vault/VaultWorker.js", "/js/vault/moqui_vault.wasm"] {
        let refused = super::answer(
            &state,
            "remote-1",
            get(path, &[("sec-fetch-dest", "empty")]),
            APP_ORIGIN,
            &super::NoHooks,
        );
        assert_eq!(refused.status(), 403, "{path}");
        // the shell's origin too, before its own files are looked at
        let on_shell = super::answer(&state, "main", get(path, &[]), SHELL_ORIGIN, &super::NoHooks);
        assert_eq!(on_shell.status(), 403, "{path} on the shell");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_chat_store_key_is_kept_from_the_servers_answer_and_dropped_on_revocation() {
    use super::{store_key_change, store_key_device};
    assert_eq!(store_key_device(br#"{"deviceId":"ABCDEF"}"#).as_deref(), Some("ABCDEF"));
    assert_eq!(store_key_device(br#"{"deviceId":""}"#), None);
    assert_eq!(store_key_device(b"deviceId=ABCDEF"), None);
    assert_eq!(
        store_key_change(br#"{"storeKey":"k-43"}"#),
        Some(Some("k-43".to_string()))
    );
    assert_eq!(
        store_key_change(br#"{"reasonCode":"revoked","errors":"x"}"#),
        Some(None)
    );
    assert_eq!(store_key_change(br#"{"reasonCode":"notFound"}"#), Some(None));
    // another refusal, or no key: no change
    assert_eq!(store_key_change(br#"{"reasonCode":"failed"}"#), None);
    assert_eq!(store_key_change(br#"{"storeKey":null}"#), None);
}

#[test]
fn the_hosts_own_unreachable_answer_is_marked_offline() {
    let answer = super::unreachable("connection refused");
    assert_eq!(answer.status(), 502);
    assert_eq!(answer.headers().get("X-Moqui-Offline").unwrap(), "unreachable");
    assert!(String::from_utf8_lossy(answer.body()).contains("connection refused"));
}

#[test]
fn the_shell_is_served_from_its_files_under_its_policy_and_never_forwarded() {
    let Fixture { state, dir, .. } = fixture("shell-files", false);
    let page = super::answer(&state, "main", get("/", &[]), SHELL_ORIGIN, &super::NoHooks);
    assert_eq!(page.status(), 200);
    assert_eq!(page.body(), b"<html>shell</html>");
    assert_eq!(
        page.headers().get("Content-Security-Policy").unwrap(),
        &moqui_client::assets::configured_shell_csp()
    );
    // one of the shell's paths with no such file: not found, not the server's
    let missing = super::answer(
        &state,
        "main",
        get("/js/Nothing.js", &[]),
        SHELL_ORIGIN,
        &super::NoHooks,
    );
    assert_eq!(missing.status(), 404);
    // the server's page on the shell's origin is refused before any account is looked at
    let document = super::answer(
        &state,
        "main",
        get("/qapps/system", &[("sec-fetch-dest", "document")]),
        SHELL_ORIGIN,
        &super::NoHooks,
    );
    assert_eq!(document.status(), 403);
    // with no account signed in, the server's data is not asked for
    let data = super::answer(
        &state,
        "main",
        get("/qapps/clientConfig", &[]),
        SHELL_ORIGIN,
        &super::NoHooks,
    );
    assert_eq!(data.status(), 401);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn with_no_secure_connection_the_pages_answer_from_the_store_or_as_offline() {
    let Fixture {
        state, dir, account, ..
    } = fixture("no-network", true);
    // what the store keeps of the shell's settings is answered, marked offline, and nothing else is asked for
    state
        .core
        .with_store(&account, |store| {
            store.put_answer("/qapps/clientConfig", "", "application/json", br#"{"server":{}}"#)
        })
        .unwrap()
        .unwrap();
    let kept = super::answer(
        &state,
        "main",
        get("/qapps/clientConfig", &[]),
        SHELL_ORIGIN,
        &super::NoHooks,
    );
    assert_eq!(kept.status(), 200);
    assert_eq!(kept.headers().get("X-Moqui-Offline").unwrap(), "1");
    let other = super::answer(
        &state,
        "main",
        get("/qapps/Other/data", &[]),
        APP_ORIGIN,
        &super::NoHooks,
    );
    assert_eq!(other.status(), 502);
    assert_eq!(other.headers().get("X-Moqui-Offline").unwrap(), "unreachable");
    let _ = std::fs::remove_dir_all(&dir);
}

/// SEC-CLI-04: the CSP of the server's that its header could not carry keeps all a meta tag takes (`form-action`
/// among them; `frame-ancestors`, `report-uri` and `sandbox` it ignores), each policy its own tag, before the upgrade.
#[test]
fn a_servers_policy_with_no_script_policy_is_kept_in_the_page() {
    assert_eq!(
        page_policies(&["frame-ancestors 'none'; form-action 'self';"]),
        ["form-action 'self'", "upgrade-insecure-requests"]
    );
    assert_eq!(
        page_policies(&[
            "form-action 'self'; img-src https:; report-uri /csp",
            "sandbox; frame-ancestors 'none'"
        ]),
        ["form-action 'self'; img-src https:", "upgrade-insecure-requests"]
    );
    let page = String::from_utf8(upgraded_page(
        b"<html><head></head></html>".to_vec(),
        &page_policies(&["form-action 'self' https://sso.example.com/?a=1&b=\"2\""]),
    ))
    .unwrap();
    assert_eq!(
        page,
        "<html><head><meta http-equiv=\"Content-Security-Policy\" content=\"form-action 'self' https://sso.example.com/?a=1&amp;b=&quot;2&quot;\"><meta http-equiv=\"Content-Security-Policy\" content=\"upgrade-insecure-requests\"></head></html>"
    );
}

/// A server on a local port that answers one request with each status of `statuses`, in turn; its base URL, and the
/// heads of the requests it got once all are answered.
fn answering(statuses: &'static [&'static str]) -> (String, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let heads = std::thread::spawn(move || {
        let mut heads = Vec::new();
        for status in statuses {
            let (mut stream, _) = listener.accept().unwrap();
            let mut head = Vec::new();
            let mut buffer = [0u8; 4096];
            while !head.windows(4).any(|at| at == b"\r\n\r\n") {
                match stream.read(&mut buffer).unwrap() {
                    0 => break,
                    read => head.extend_from_slice(&buffer[..read]),
                }
            }
            let answer = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            );
            stream.write_all(answer.as_bytes()).unwrap();
            heads.push(String::from_utf8_lossy(&head).to_ascii_lowercase());
        }
        heads
    });
    (base, heads)
}

/// The security proof of OWASP MASVS v2.1.0 MASVS-AUTH-1 (docs/security/proofs/clients/README.md): a 401 to a page's
/// request with the account's key has the host check the key; the check asks the server for its client config with that
/// key, and only its 401 forgets the key and signs the account out here. A key the server still takes, an error of the
/// server's and a server that does not answer leave it signed in.
#[test]
fn a_401_checks_the_key_and_one_that_no_longer_signs_in_is_forgotten_and_signed_out() {
    let Fixture {
        state,
        dir,
        account,
        host,
    } = fixture("dead-key", true);
    let at = |server: &str| {
        let mut accounts = moqui_lib::sync::lock(state.core.accounts());
        let mut kept = accounts.get(&account).unwrap().clone();
        kept.server = server.to_string();
        accounts.put(kept.clone());
        accounts.set_current(&account);
        kept
    };
    let signed_out = || moqui_lib::sync::lock(&host.signed_out).clone();
    // the page's request: the 401 asks for the check
    *moqui_lib::sync::lock(&host.network) = true;
    let (base, heads) = answering(&["401 Unauthorized"]);
    at(&base);
    let page = get("/qapps/shell.json", &[("sec-fetch-dest", "empty")]);
    assert_eq!(
        super::answer(&state, "main", page, SHELL_ORIGIN, &super::NoHooks).status(),
        401
    );
    assert!(heads.join().unwrap()[0].contains("login_key: the-key"));
    assert_eq!(moqui_lib::sync::lock(&host.checked).clone(), vec![account.clone()]);
    assert!(
        state.core.keys().get(&account).is_some(),
        "the 401 alone forgets nothing"
    );
    // the check: the key still signs in, or the server fails
    let (base, heads) = answering(&["200 OK", "500 Internal Server Error", "403 Forbidden"]);
    let kept = at(&base);
    for _ in 0..3 {
        check_key_in(&state, &kept);
    }
    for head in heads.join().unwrap() {
        assert!(
            head.starts_with("get /qapps/clientconfig ") && head.contains("login_key: the-key"),
            "{head}"
        );
    }
    // the server gone: nothing listens on its port now
    check_key_in(&state, &kept);
    assert_eq!(state.core.keys().get(&account).as_deref(), Some("the-key"));
    assert!(signed_out().is_empty());
    // the key refused
    let (base, heads) = answering(&["401 Unauthorized"]);
    check_key_in(&state, &at(&base));
    heads.join().unwrap();
    assert!(state.core.keys().get(&account).is_none(), "the dead key is forgotten");
    assert_eq!(signed_out(), vec![account.clone()], "and the account signed out");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A film of any size plays: the server is asked for a part, with the account's key and the version that the page has, and
/// the page hears which part it got.
#[test]
fn a_page_plays_a_film_in_parts() {
    use std::io::{BufRead as _, Write as _};
    const PART: u64 = moqui_client::ranges::PART_MOST;
    let Fixture {
        state,
        dir,
        account,
        host,
    } = fixture("film", true);
    *moqui_lib::sync::lock(&host.network) = true;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    {
        let mut accounts = moqui_lib::sync::lock(state.core.accounts());
        let mut kept = accounts.get(&account).unwrap().clone();
        kept.server = format!("http://{}", listener.local_addr().unwrap());
        accounts.put(kept);
        accounts.set_current(&account);
    }
    // a server that would send 9 GB
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let head: Vec<String> = std::io::BufReader::new(&stream)
            .lines()
            .map_while(Result::ok)
            .take_while(|line| !line.is_empty())
            .map(|line| line.to_ascii_lowercase())
            .collect();
        let told =
            "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nETag: \"v1\"\r\nContent-Length: 8999999000\r\n\
             Content-Range: bytes 1000-8999999999/9000000000\r\nConnection: close\r\n\r\n";
        stream.write_all(told.as_bytes()).unwrap();
        // until the app takes no more
        while stream.write_all(&[7; 65536]).is_ok() {}
        head
    });
    let film = get(
        "/apps/mediaFile?mediaFileId=1",
        &[("range", "bytes=1000-"), ("if-range", "\"v1\"")],
    );
    let answered = super::answer(&state, "main", film, APP_ORIGIN, &super::NoHooks);
    assert_eq!(answered.status(), 206);
    let range = format!("bytes 1000-{}/9000000000", 999 + answered.body().len());
    assert_eq!(answered.headers()["content-range"], range.as_str());
    assert!(!answered.body().is_empty() && answered.body().len() as u64 <= PART);
    let head = server.join().unwrap();
    for line in [
        format!("range: bytes=1000-{}", 999 + PART).as_str(),
        "if-range: \"v1\"",
        "login_key: the-key",
    ] {
        assert!(head.iter().any(|sent| sent == line), "{line}: {head:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The security proof of OWASP MASVS v2.1.0 MASVS-CODE-2 (docs/security/proofs/clients/README.md): the shell hears with its
/// account's settings that the server takes no app this old, whether the server refused the request or a kept answer says
/// so; the server's pages get the refusal's text, and the account stays signed in here.
#[test]
fn the_shell_hears_that_its_server_takes_no_app_this_old() {
    let Fixture {
        state,
        dir,
        account,
        host,
    } = fixture("outdated", true);
    *moqui_lib::sync::lock(&host.network) = true;
    let (base, heads) = answering(&["426 Upgrade Required\r\nX-Moqui-Oldest-Client: 99.0.0"; 2]);
    {
        let mut accounts = moqui_lib::sync::lock(state.core.accounts());
        let mut kept = accounts.get(&account).unwrap().clone();
        kept.server = base;
        accounts.put(kept);
        accounts.set_current(&account);
    }
    let settings = |path: &str, origin: &str| super::answer(&state, "main", get(path, &[]), origin, &super::NoHooks);
    let refused = settings("/qapps/clientConfig", SHELL_ORIGIN);
    assert_eq!(refused.headers().get("X-Moqui-Outdated").unwrap(), "99.0.0");
    let page = settings("/qapps/Other/data", APP_ORIGIN);
    assert_eq!(page.status(), 502);
    assert!(page.headers().get("X-Moqui-Outdated").is_none());
    assert!(String::from_utf8_lossy(page.body()).contains("update the app"));
    heads.join().unwrap();
    assert!(state.core.keys().get(&account).is_some(), "the account stays signed in");
    assert!(moqui_lib::sync::lock(&host.signed_out).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// MASVS-NETWORK-2: the shell hears that the server's key is not one the app was built for, and nothing when it is. (The
/// refusal itself: moqui-client's tests/key_pin.rs.)
#[test]
fn the_shell_hears_that_its_servers_key_is_refused() {
    let mut answer = super::unreachable("the key");
    super::say_refused(&mut answer, None, false);
    assert!(answer.headers().get("X-Moqui-Wrong-Key").is_none() && answer.headers().get("X-Moqui-Outdated").is_none());
    super::say_refused(&mut answer, None, true);
    assert_eq!(answer.headers().get("X-Moqui-Wrong-Key").unwrap(), "1");
}
