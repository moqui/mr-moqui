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

//! The client against a fake CardDAV server on loopback that answers as moqui-dav does: PROPFIND, multiget, PUT,
//! DELETE and a 412.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use base64::Engine as _;

use super::*;
use crate::keys::FileKeyStore;

const HOME: &str = "/dav/addressbooks/joe/";
const MINE: &str = "/dav/addressbooks/joe/BOOK1/";
const SHARED: &str = "/dav/addressbooks/joe/SHARED/";
const NAMESPACES: &str =
    r#"xmlns:D="DAV:" xmlns:CR="urn:ietf:params:xml:ns:carddav" xmlns:CS="http://calendarserver.org/ns/""#;

/// The fake's cards by href (etag, text), the requests it saw (method, path, If-Match or If-None-Match), and the
/// ctag of its books, bumped on each change.
#[derive(Default)]
struct State {
    cards: BTreeMap<String, (String, String)>,
    seen: Vec<String>,
    version: u32,
}

fn privileges(writable: bool) -> String {
    let mut set = String::from("<D:privilege><D:read/></D:privilege>");
    if writable {
        set.push_str("<D:privilege><D:write/></D:privilege><D:privilege><D:bind/></D:privilege>");
    }
    format!("<D:current-user-privilege-set>{set}</D:current-user-privilege-set>")
}

fn ok(props: &str) -> String {
    format!("<D:propstat><D:prop>{props}</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>")
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn answer(
    state: &Mutex<State>,
    method: &str,
    path: &str,
    headers: &str,
    body: &str,
) -> (u16, Vec<(String, String)>, String) {
    let mut state = state.lock().unwrap();
    let header = |name: &str| {
        headers.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim().eq_ignore_ascii_case(name).then(|| value.trim().to_string())
        })
    };
    let expected = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode("joe:app-pass")
    );
    if header("authorization").as_deref() != Some(expected.as_str()) {
        return (401, Vec::new(), String::new());
    }
    let condition = header("if-match")
        .map(|tag| format!(" if-match {tag}"))
        .or_else(|| header("if-none-match").map(|tag| format!(" if-none-match {tag}")))
        .unwrap_or_default();
    state.seen.push(format!("{method} {path}{condition}"));
    let ctag = format!("ctag-{}", state.version);
    let multistatus = |responses: String| {
        format!(r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus {NAMESPACES}>{responses}</D:multistatus>"#)
    };
    match (method, path) {
        ("PROPFIND", HOME) => {
            let mut responses = format!(
                "<D:response><D:href>{HOME}</D:href>{}</D:response>",
                ok(&format!(
                    "<D:resourcetype><D:collection/></D:resourcetype><D:displayname>Address books</D:displayname>{}",
                    privileges(false)
                ))
            );
            for (href, name, writable) in [(MINE, "Contacts", true), (SHARED, "Team", false)] {
                responses.push_str(&format!(
                    "<D:response><D:href>{href}</D:href>{}</D:response>",
                    ok(&format!(
                        "<D:displayname>{name}</D:displayname><CS:getctag>{ctag}</CS:getctag><D:resourcetype><D:collection/><CR:addressbook/></D:resourcetype>{}",
                        privileges(writable)
                    ))
                ));
            }
            (207, Vec::new(), multistatus(responses))
        }
        ("PROPFIND", book) => {
            let mut responses = format!(
                "<D:response><D:href>{book}</D:href>{}</D:response>",
                ok(&format!("<CS:getctag>{ctag}</CS:getctag><D:getetag>&quot;{ctag}&quot;</D:getetag><D:resourcetype><D:collection/><CR:addressbook/></D:resourcetype>"))
            );
            for (href, (etag, _)) in state.cards.iter().filter(|(href, _)| href.starts_with(book)) {
                responses.push_str(&format!(
                    "<D:response><D:href>{href}</D:href>{}</D:response>",
                    ok(&format!("<D:getetag>{}</D:getetag><D:resourcetype/>", xml_escape(etag)))
                ));
            }
            (207, Vec::new(), multistatus(responses))
        }
        ("REPORT", _) => {
            let mut responses = String::new();
            for part in body.split("<d:href>").skip(1) {
                let href = part.split("</d:href>").next().unwrap_or_default();
                match state.cards.get(href) {
                    Some((etag, text)) => responses.push_str(&format!(
                        "<D:response><D:href>{href}</D:href>{}</D:response>",
                        ok(&format!(
                            "<D:getetag>{}</D:getetag><CR:address-data>{}</CR:address-data>",
                            xml_escape(etag),
                            xml_escape(text)
                        ))
                    )),
                    None => responses.push_str(&format!(
                        "<D:response><D:href>{href}</D:href><D:status>HTTP/1.1 404 Not Found</D:status></D:response>"
                    )),
                }
            }
            (207, Vec::new(), multistatus(responses))
        }
        ("PUT", href) => {
            if href.starts_with(SHARED) {
                return (403, Vec::new(), String::new());
            }
            let current = state.cards.get(href).map(|(etag, _)| etag.clone());
            if let Some(want) = header("if-match") {
                if current.as_deref() != Some(want.as_str()) {
                    return (412, Vec::new(), String::new());
                }
            }
            if header("if-none-match").is_some() && current.is_some() {
                return (412, Vec::new(), String::new());
            }
            state.version += 1;
            let etag = format!("\"v{}\"", state.version);
            state.cards.insert(href.to_string(), (etag.clone(), body.to_string()));
            let status = if current.is_some() { 204 } else { 201 };
            (status, vec![("ETag".into(), etag)], String::new())
        }
        ("DELETE", href) => {
            let current = state.cards.get(href).map(|(etag, _)| etag.clone());
            match (current, header("if-match")) {
                (None, _) => (404, Vec::new(), String::new()),
                (Some(have), Some(want)) if have != want => (412, Vec::new(), String::new()),
                _ => {
                    state.cards.remove(href);
                    state.version += 1;
                    (204, Vec::new(), String::new())
                }
            }
        }
        _ => (405, Vec::new(), String::new()),
    }
}

/// The fake on a loopback port, answering until the test ends; its base URL.
fn serve(state: Arc<Mutex<State>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut seen = Vec::new();
            let mut buffer = [0_u8; 8192];
            let head_end = loop {
                if let Some(at) = seen.windows(4).position(|window| window == b"\r\n\r\n") {
                    break at + 4;
                }
                match stream.read(&mut buffer) {
                    Ok(0) | Err(_) => break 0,
                    Ok(read) => seen.extend_from_slice(&buffer[..read]),
                }
            };
            if head_end == 0 {
                continue;
            }
            let head = String::from_utf8_lossy(&seen[..head_end]).to_string();
            let length = head
                .lines()
                .find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())?
                })
                .unwrap_or(0);
            while seen.len() < head_end + length {
                match stream.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => seen.extend_from_slice(&buffer[..read]),
                }
            }
            let body = String::from_utf8_lossy(&seen[head_end..]).to_string();
            let mut request_line = head.lines().next().unwrap_or_default().split(' ');
            let method = request_line.next().unwrap_or_default().to_string();
            let path = request_line.next().unwrap_or_default().to_string();
            let (status, headers, text) = answer(&state, &method, &path, &head, &body);
            let mut out = format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n",
                text.len()
            );
            if status == 207 {
                out.push_str("Content-Type: application/xml; charset=utf-8\r\n");
            }
            for (name, value) in headers {
                out.push_str(&format!("{name}: {value}\r\n"));
            }
            out.push_str("\r\n");
            out.push_str(&text);
            let _ = stream.write_all(out.as_bytes());
        }
    });
    base
}

fn credentials(base: &str, password: &str) -> Credentials {
    Credentials {
        app_password_id: "UAP1".into(),
        password: password.into(),
        username: "joe".into(),
        address_books_url: format!("{base}{HOME}"),
    }
}

fn vcard(name: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{name}\r\nFN:{name}\r\nN:{name};;;;\r\nTEL;TYPE=CELL:555-0100\r\nEND:VCARD\r\n")
}

#[test]
fn the_client_reads_the_books_and_cards_and_writes_back() {
    let state = Arc::new(Mutex::new(State::default()));
    {
        let mut state = state.lock().unwrap();
        state
            .cards
            .insert(format!("{MINE}a.vcf"), ("\"a1\"".into(), vcard("Ann")));
        state
            .cards
            .insert(format!("{MINE}b.vcf"), ("\"b1\"".into(), vcard("Bob")));
        state
            .cards
            .insert(format!("{SHARED}t.vcf"), ("\"t1\"".into(), vcard("Tom")));
    }
    let base = serve(Arc::clone(&state));
    let client = Client::new(&credentials(&base, "app-pass")).unwrap();
    let books = client.books().unwrap();
    assert_eq!(books.len(), 2, "the home itself is not a book: {books:?}");
    assert_eq!(
        (books[0].href.as_str(), books[0].name.as_str(), books[0].read_only),
        (MINE, "Contacts", false)
    );
    assert!(books[1].read_only, "no write privilege");
    assert_eq!(books[0].ctag, "ctag-0");
    let listing = client.list(MINE).unwrap();
    assert_eq!(listing.ctag.as_deref(), Some("ctag-0"));
    assert_eq!(
        listing.etags,
        vec![
            (format!("{MINE}a.vcf"), "\"a1\"".to_string()),
            (format!("{MINE}b.vcf"), "\"b1\"".to_string())
        ]
    );
    let fetched = client
        .multiget(MINE, &[format!("{MINE}a.vcf"), format!("{MINE}gone.vcf")])
        .unwrap();
    assert_eq!(fetched[0].etag, "\"a1\"");
    assert!(fetched[0].data.as_deref().unwrap().contains("FN:Ann"));
    assert_eq!(fetched[1].data, None, "a 404 in the multistatus");

    // a whole first sync, then an edit, a delete, a stale edit (412) and a read-only edit
    let first = sync(&credentials(&base, "app-pass"), &LocalState::default()).unwrap();
    assert_eq!(first.groups_add.len(), 2);
    assert_eq!(first.cards.len(), 3);
    let local = LocalState {
        groups: first
            .groups_add
            .iter()
            .enumerate()
            .map(|(index, group)| LocalGroup {
                id: index as i64 + 1,
                source_id: Some(group.source_id.clone()),
                ctag: Some(group.ctag.clone()),
                read_only: group.read_only,
                title: Some(group.title.clone()),
            })
            .collect(),
        contacts: first
            .cards
            .iter()
            .enumerate()
            .map(|(index, card)| LocalContact {
                id: 10 + index as i64,
                version: 1,
                source_id: Some(card.source_id.clone()),
                etag: Some(card.etag.clone()),
                book: Some(card.book.clone()),
                dirty: !card.source_id.ends_with("b.vcf"),
                deleted: card.source_id.ends_with("b.vcf"),
                rows: card.rows.clone(),
                ..LocalContact::default()
            })
            .collect(),
        ..LocalState::default()
    };
    // Ann changed on the server since: the phone's edit loses
    state
        .lock()
        .unwrap()
        .cards
        .insert(format!("{MINE}a.vcf"), ("\"a2\"".into(), vcard("Ann Server")));
    state.lock().unwrap().seen.clear();
    let second = sync(&credentials(&base, "app-pass"), &local).unwrap();
    let seen = state.lock().unwrap().seen.clone();
    assert!(seen.contains(&format!("PUT {MINE}a.vcf if-match \"a1\"")), "{seen:#?}");
    assert!(
        seen.contains(&format!("DELETE {MINE}b.vcf if-match \"b1\"")),
        "{seen:#?}"
    );
    assert!(
        !seen.iter().any(|request| request.starts_with(&format!("PUT {SHARED}"))),
        "a read-only book's edit is not sent: {seen:#?}"
    );
    assert_eq!(second.stats.conflicts, 1);
    assert_eq!(second.stats.put_back, 1);
    assert_eq!(second.stats.deleted_on_server, 1);
    assert!(!state.lock().unwrap().cards.contains_key(&format!("{MINE}b.vcf")));
    let ann = second
        .cards
        .iter()
        .find(|card| card.source_id.ends_with("a.vcf"))
        .unwrap();
    assert!(ann.clear_dirty && ann.etag == "\"a2\"");
    let tom = second
        .cards
        .iter()
        .find(|card| card.source_id.ends_with("t.vcf"))
        .unwrap();
    assert!(tom.read_only && tom.clear_dirty);

    // a new contact made on the phone goes to the writable book with If-None-Match
    let mut local = local;
    local.contacts.retain(|contact| !contact.deleted);
    for contact in &mut local.contacts {
        contact.dirty = false;
    }
    local.contacts.push(LocalContact {
        id: 99,
        version: 1,
        dirty: true,
        rows: rows::rows_of(&moqui_lib::pim::vcard::parse(&vcard("Neo")).remove(0), MINE),
        ..LocalContact::default()
    });
    state.lock().unwrap().seen.clear();
    let third = sync(&credentials(&base, "app-pass"), &local).unwrap();
    let new = third.clean.iter().find(|clean| clean.id == 99).unwrap();
    assert!(
        new.source_id.starts_with(MINE) && new.etag.starts_with("\"v"),
        "{new:?}"
    );
    let seen = state.lock().unwrap().seen.clone();
    assert!(
        seen.contains(&format!("PUT {} if-none-match *", new.source_id)),
        "{seen:#?}"
    );
}

#[test]
fn a_refused_password_stops_the_sync_and_only_https_or_loopback_is_reached() {
    let state = Arc::new(Mutex::new(State::default()));
    let base = serve(state);
    assert_eq!(
        sync(&credentials(&base, "revoked"), &LocalState::default()),
        Err(DavError::Unauthorized)
    );
    let answer: serde_json::Value = serde_json::from_str(&sync_json(&credentials(&base, "revoked"), "{}")).unwrap();
    assert_eq!(answer["error"], "unauthorized");
    let answer: serde_json::Value = serde_json::from_str(&sync_json(&credentials(&base, "app-pass"), "{}")).unwrap();
    assert_eq!(answer["plan"]["groupsAdd"].as_array().unwrap().len(), 2, "{answer}");
    let answer: serde_json::Value =
        serde_json::from_str(&sync_json(&credentials(&base, "app-pass"), "not json")).unwrap();
    assert_eq!(answer["error"], "failed");
    assert!(Client::new(&credentials("http://moqui.example.com", "app-pass")).is_err());
    assert!(Client::new(&credentials("https://moqui.example.com", "app-pass")).is_ok());
    assert!(Client::new(&credentials("http://localhost:1", "app-pass")).is_ok());
    // an href the server answers is resolved on the home's host alone: the password goes to no other
    let client = Client::new(&credentials(
        "https://moqui.example.com/dav/addressbooks/pat/",
        "app-pass",
    ))
    .unwrap();
    assert!(client.url("/dav/addressbooks/pat/B1/c.vcf").is_ok());
    for href in [
        "https://evil.example/dav/addressbooks/pat/B1/c.vcf",
        "//evil.example/c.vcf",
        "http://moqui.example.com/dav/addressbooks/pat/B1/c.vcf",
    ] {
        assert!(client.url(href).is_err(), "{href}");
    }
}

#[test]
fn the_credentials_are_kept_per_account_and_never_printed() {
    let dir = std::env::temp_dir().join(format!("moqui-client-carddav-keys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let keys = Keys::new(Box::new(FileKeyStore::new(&dir)), "file");
    let kept = credentials("https://moqui.example.com", "secret-pass");
    assert_eq!(Credentials::entry("acct1"), "acct1.carddav");
    assert_eq!(Credentials::load(&keys, "acct1"), None);
    kept.save(&keys, "acct1").unwrap();
    assert_eq!(Credentials::load(&keys, "acct1"), Some(kept.clone()));
    let json: serde_json::Value = serde_json::from_str(&keys.get("acct1.carddav").unwrap()).unwrap();
    assert_eq!(json["appPasswordId"], "UAP1");
    assert_eq!(
        json["addressBooksUrl"],
        "https://moqui.example.com/dav/addressbooks/joe/"
    );
    assert!(!format!("{kept:?}").contains("secret-pass"));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&sync_account(&keys, "acct2", "{}")).unwrap()["error"],
        "off"
    );
    Credentials::forget(&keys, "acct1").unwrap();
    assert_eq!(Credentials::load(&keys, "acct1"), None);
    let _ = std::fs::remove_dir_all(&dir);
}
