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

//! The phone's contacts sync with the server's CardDAV books (plans/archive/Comms-Messaging2.md §4): the network part of one
//! sync of Android's sync adapter. Android's side (`ContactsSyncAdapter`) reads the account's groups and raw contacts as
//! JSON ([`LocalState`]), calls [`sync_account`] through JNI, and applies the [`Plan`] it answers to `ContactsContract`.
//!
//! - this module: the requests, on the crate's blocking client with Basic auth (the account's app password, scope
//!   `carddav`): PROPFIND Depth 1 of the home (`displayname`, `getctag`, `resourcetype`, `current-user-privilege-set`,
//!   no `write` being a read-only book) and of a book (`getetag`), `addressbook-multiget` of at most
//!   [`plan::MULTIGET`] hrefs, PUT with `If-Match` or `If-None-Match: *`, DELETE with `If-Match`. https only; a
//!   debug build also takes http to a loopback host (a development server, the tests), as
//!   [`crate::account::base_url`] does. A multistatus is read with `moqui_lib::node` by local names.
//! - [`plan`]: the algorithm, pure; [`rows`]: a card to Android's data rows and back.
//!
//! The app password is kept in the app's key store as `<account>.carddav` ([`Credentials`]), never in Android's
//! AccountManager.

pub mod plan;
pub mod rows;

use std::time::Duration;

use moqui_lib::error::Error;
use moqui_lib::node::MNode;
use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::keys::Keys;
pub use plan::{
    Answer, Book, CardWrite, Clean, Condition, Dav, DavError, Fetched, GroupAdd, GroupUpdate, Listing, LocalContact,
    LocalGroup, LocalState, PhotoWrite, Plan, Stats,
};

/// Seconds one CardDAV request may take, its body read included.
const TIMEOUT_SECONDS: u64 = 60;

/// The account's app password for its address books: `contactsAppPassword`'s answer, kept as `<account>.carddav`.
#[derive(Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Credentials {
    /// The server's `UserAppPassword` id, revoked when the sync is turned off and replaced when it is turned on again.
    pub app_password_id: String,
    pub password: String,
    pub username: String,
    /// The address-book home: `https://<host>/dav/addressbooks/<username>/`.
    pub address_books_url: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("app_password_id", &self.app_password_id)
            .field("username", &self.username)
            .field("address_books_url", &self.address_books_url)
            .finish_non_exhaustive()
    }
}

impl Credentials {
    /// The key store entry of an account's: an account id is a host and a hex digest, so it names no other entry.
    #[must_use]
    pub fn entry(account: &str) -> String {
        format!("{account}.carddav")
    }

    /// The account's kept credentials; none when the sync is off (or the entry does not parse, logged).
    #[must_use]
    pub fn load(keys: &Keys, account: &str) -> Option<Self> {
        let text = keys.get(&Self::entry(account))?;
        serde_json::from_str(&text)
            .map_err(|err| tracing::warn!("The contacts sync credentials of {account} do not parse: {err}"))
            .ok()
    }

    /// Keep them for `account`.
    ///
    /// # Errors
    ///
    /// Returns an error when the store does not take them.
    pub fn save(&self, keys: &Keys, account: &str) -> Result<(), Error> {
        let text = serde_json::to_string(self).map_err(|err| Error::new(err.to_string()))?;
        keys.set(&Self::entry(account), &text)
    }

    /// Forget `account`'s (the sync turned off, or the account signed out).
    ///
    /// # Errors
    ///
    /// Returns an error when the store cannot delete them.
    pub fn forget(keys: &Keys, account: &str) -> Result<(), Error> {
        keys.delete(&Self::entry(account))
    }
}

const PROPFIND_HOME: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:" xmlns:cs="http://calendarserver.org/ns/"><d:prop><d:displayname/><cs:getctag/><d:resourcetype/><d:current-user-privilege-set/></d:prop></d:propfind>"#;

const PROPFIND_BOOK: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:" xmlns:cs="http://calendarserver.org/ns/"><d:prop><d:getetag/><cs:getctag/><d:resourcetype/></d:prop></d:propfind>"#;

/// The CardDAV client of one account's home.
pub struct Client {
    http: reqwest::blocking::Client,
    /// The home's URL, which an href (a path) is resolved against.
    home: url::Url,
    username: String,
    password: String,
}

impl Client {
    /// A client of the credentials' home.
    ///
    /// # Errors
    ///
    /// Returns an error when the URL does not parse or is not https (in a debug build, http to a loopback host).
    pub fn new(credentials: &Credentials) -> Result<Self, Error> {
        let mut home = url::Url::parse(credentials.address_books_url.trim())
            .map_err(|err| Error::new(format!("the address books URL: {err}")))?;
        let loopback = match home.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
            None => false,
        };
        if home.scheme() != "https" && !(cfg!(debug_assertions) && home.scheme() == "http" && loopback) {
            return Err(Error::new("the address books URL is not https"));
        }
        if !home.path().ends_with('/') {
            let path = format!("{}/", home.path());
            home.set_path(&path);
        }
        Ok(Self {
            http: crate::http::client_with(Duration::from_secs(TIMEOUT_SECONDS))?,
            home,
            username: credentials.username.clone(),
            password: credentials.password.clone(),
        })
    }

    /// An href resolved against the home: on the home's own origin alone, so an href the server answers never sends the
    /// password to another host.
    fn url(&self, href: &str) -> Result<url::Url, DavError> {
        let url = self
            .home
            .join(href)
            .map_err(|err| DavError::Failed(format!("{href}: {err}")))?;
        if url.origin() != self.home.origin() {
            return Err(DavError::Failed(format!("{href}: not on the address books' host")));
        }
        Ok(url)
    }

    fn send(
        &self,
        method: &str,
        href: &str,
        headers: &[(&str, &str)],
        body: Option<String>,
    ) -> Result<reqwest::blocking::Response, DavError> {
        let method = Method::from_bytes(method.as_bytes()).map_err(|err| DavError::Failed(err.to_string()))?;
        let mut request = self
            .http
            .request(method.clone(), self.url(href)?)
            .basic_auth(&self.username, Some(&self.password));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        if let Some(body) = body {
            request = request.body(body);
        }
        let response = request
            .send()
            .map_err(|err| DavError::Failed(format!("{method} {href}: {}", crate::http::transport(err))))?;
        if response.status().as_u16() == 401 {
            return Err(DavError::Unauthorized);
        }
        Ok(response)
    }

    /// A PROPFIND or REPORT's multistatus.
    fn multistatus(
        &self,
        method: &str,
        href: &str,
        body: String,
        content_type: &str,
    ) -> Result<Vec<Response>, DavError> {
        let response = self.send(
            method,
            href,
            &[("Depth", "1"), ("Content-Type", content_type)],
            Some(body),
        )?;
        let status = response.status().as_u16();
        if status != 207 {
            return Err(DavError::Failed(format!("{method} {href}: {status}")));
        }
        let text = response
            .text()
            .map_err(|err| DavError::Failed(format!("{method} {href}: {}", crate::http::transport(err))))?;
        parse_multistatus(&text).map_err(|err| DavError::Failed(format!("{method} {href}: {err}")))
    }
}

impl Dav for Client {
    fn books(&self) -> Result<Vec<Book>, DavError> {
        let home = self.home.path().to_string();
        let responses = self.multistatus(
            "PROPFIND",
            &home,
            PROPFIND_HOME.to_string(),
            "application/xml; charset=utf-8",
        )?;
        Ok(responses
            .into_iter()
            .filter(|response| response.href != home && response.has_type("addressbook"))
            .map(|response| Book {
                name: response
                    .text("displayname")
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| last_segment(&response.href)),
                ctag: response.text("getctag").unwrap_or_default(),
                read_only: !response.writable(),
                href: response.href,
            })
            .collect())
    }

    fn list(&self, book: &str) -> Result<Listing, DavError> {
        let responses = self.multistatus(
            "PROPFIND",
            book,
            PROPFIND_BOOK.to_string(),
            "application/xml; charset=utf-8",
        )?;
        let mut listing = Listing::default();
        for response in responses {
            if response.href == book || response.has_type("collection") {
                if response.href == book {
                    listing.ctag = response.text("getctag");
                }
                continue;
            }
            if let Some(etag) = response.text("getetag") {
                listing.etags.push((response.href, etag));
            }
        }
        Ok(listing)
    }

    fn has_book(&self, book: &str) -> Result<bool, DavError> {
        let headers = [("Depth", "0"), ("Content-Type", "application/xml; charset=utf-8")];
        let response = self.send("PROPFIND", book, &headers, Some(PROPFIND_BOOK.to_string()))?;
        match response.status().as_u16() {
            207 => Ok(true),
            404 | 410 => Ok(false),
            status => Err(DavError::Failed(format!("PROPFIND {book}: {status}"))),
        }
    }

    fn multiget(&self, book: &str, hrefs: &[String]) -> Result<Vec<Fetched>, DavError> {
        let named: String = hrefs
            .iter()
            .take(plan::MULTIGET)
            .map(|href| format!("<d:href>{}</d:href>", escape(href)))
            .collect();
        let body = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<c:addressbook-multiget xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:carddav"><d:prop><d:getetag/><c:address-data/></d:prop>{named}</c:addressbook-multiget>"#
        );
        let responses = self.multistatus("REPORT", book, body, "application/xml; charset=utf-8")?;
        Ok(responses
            .into_iter()
            .map(|response| Fetched {
                etag: response.text("getetag").unwrap_or_default(),
                data: (!response.missing).then(|| response.text("address-data")).flatten(),
                href: response.href,
            })
            .collect())
    }

    fn put(&self, href: &str, card: &str, condition: Condition<'_>) -> Result<Answer, DavError> {
        let mut headers = vec![("Content-Type", "text/vcard; charset=utf-8")];
        match condition {
            Condition::IfMatch(etag) => headers.push(("If-Match", etag)),
            Condition::IfNoneMatch => headers.push(("If-None-Match", "*")),
            Condition::None => {}
        }
        let response = self.send("PUT", href, &headers, Some(card.to_string()))?;
        Ok(Answer {
            status: response.status().as_u16(),
            etag: response
                .headers()
                .get("etag")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string),
        })
    }

    fn delete(&self, href: &str, etag: Option<&str>) -> Result<Answer, DavError> {
        let headers: Vec<(&str, &str)> = etag.map(|etag| ("If-Match", etag)).into_iter().collect();
        let response = self.send("DELETE", href, &headers, None)?;
        Ok(Answer {
            status: response.status().as_u16(),
            etag: None,
        })
    }
}

/// One `response` of a multistatus: its href (a path) and the props of its 200 propstats by local name.
struct Response {
    href: String,
    props: Vec<MNode>,
    /// The response's own status is not 2xx (a multiget's 404).
    missing: bool,
}

impl Response {
    fn prop(&self, name: &str) -> Option<&MNode> {
        self.props.iter().find(|prop| local_name(&prop.name()) == name)
    }

    fn text(&self, name: &str) -> Option<String> {
        self.prop(name)
            .map(|prop| prop.text().unwrap_or_default().trim().to_string())
    }

    fn has_type(&self, name: &str) -> bool {
        self.prop("resourcetype")
            .is_some_and(|types| types.children().iter().any(|kind| local_name(&kind.name()) == name))
    }

    /// No privilege set is taken as writable; one without `write` (or `all`) is read only.
    fn writable(&self) -> bool {
        let Some(set) = self.prop("current-user-privilege-set") else {
            return true;
        };
        set.children().iter().any(|privilege| {
            privilege.children().iter().any(|kind| {
                let name = kind.name();
                matches!(local_name(&name), "write" | "write-content" | "all")
            })
        })
    }
}

/// `D:href` as `href`.
fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// An href as a path: a full URL's path, kept as the server encoded it.
fn href_path(text: &str) -> String {
    let text = text.trim();
    match text.split_once("://") {
        Some((_, after)) => after.find('/').map_or("/", |slash| &after[slash..]).to_string(),
        None => text.to_string(),
    }
}

/// The last segment of an href, a book's name when it has no `displayname`.
fn last_segment(href: &str) -> String {
    href.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_string()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn is_ok_status(text: &str) -> bool {
    text.split_whitespace().nth(1).is_some_and(|code| code.starts_with('2'))
}

/// The responses of a multistatus.
fn parse_multistatus(text: &str) -> Result<Vec<Response>, Error> {
    let root = MNode::parse_text("multistatus", text)?;
    if local_name(&root.name()) != "multistatus" {
        return Err(Error::new("the answer is not a multistatus"));
    }
    let mut responses = Vec::new();
    for response in root.children() {
        if local_name(&response.name()) != "response" {
            continue;
        }
        let mut href = None;
        let mut props = Vec::new();
        let mut missing = false;
        for part in response.children() {
            match local_name(&part.name()) {
                "href" if href.is_none() => href = part.text().map(|text| href_path(&text)),
                "status" => missing = !is_ok_status(&part.text().unwrap_or_default()),
                "propstat" => {
                    let children = part.children();
                    let ok = children
                        .iter()
                        .find(|child| local_name(&child.name()) == "status")
                        .is_none_or(|status| is_ok_status(&status.text().unwrap_or_default()));
                    if !ok {
                        continue;
                    }
                    for prop in children.iter().filter(|child| local_name(&child.name()) == "prop") {
                        props.extend(prop.children());
                    }
                }
                _ => {}
            }
        }
        if let Some(href) = href {
            responses.push(Response { href, props, missing });
        }
    }
    Ok(responses)
}

/// One sync of an account's contacts: its plan.
///
/// # Errors
///
/// [`DavError::Unauthorized`] when the app password is refused (revoked, or ended with its device key): the phone
/// says to turn the sync on again. [`DavError::Failed`] when the home cannot be read.
pub fn sync(credentials: &Credentials, local: &LocalState) -> Result<Plan, DavError> {
    let client = Client::new(credentials).map_err(|err| DavError::Failed(err.to_string()))?;
    plan::plan(&client, local)
}

/// [`sync`] as JSON, for the phone: `local_json` a [`LocalState`]; the answer `{"plan": Plan}`, or
/// `{"error": "unauthorized"}`, or `{"error": "failed", "message": ...}`.
#[must_use]
pub fn sync_json(credentials: &Credentials, local_json: &str) -> String {
    let local: LocalState = match serde_json::from_str(local_json) {
        Ok(local) => local,
        Err(err) => return failed(&format!("the phone's contacts do not parse: {err}")),
    };
    match sync(credentials, &local) {
        Ok(plan) => serde_json::json!({ "plan": plan }).to_string(),
        Err(DavError::Unauthorized) => serde_json::json!({ "error": "unauthorized" }).to_string(),
        Err(DavError::Failed(err)) => failed(&err),
    }
}

/// [`sync_json`] of `account`'s kept credentials; `{"error": "off"}` when it has none (the sync is not on).
#[must_use]
pub fn sync_account(keys: &Keys, account: &str, local_json: &str) -> String {
    match Credentials::load(keys, account) {
        Some(credentials) => sync_json(&credentials, local_json),
        None => serde_json::json!({ "error": "off" }).to_string(),
    }
}

fn failed(message: &str) -> String {
    tracing::warn!("contacts sync: {message}");
    serde_json::json!({ "error": "failed", "message": message }).to_string()
}

#[cfg(test)]
mod tests;
