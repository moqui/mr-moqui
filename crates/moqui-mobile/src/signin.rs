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

//! A sign-in to a known web site in a screen of the app's own (`moquiDesktop.siteSignIn(site)`, SiteSignIn.kt): the
//! app says which server gets the session, the user signs in on the site's own page in a separate WebView whose cookies
//! are gone afterwards, and the page that asked gets the site's session cookie, so its server can read the user's data on
//! that site for them. Only the sites named here, only a server page
//! (`moqui-app`) in the main webview (`commands::site_sign_in`), and one sign-in at a time: a new one ends the one
//! before, whose page hears none. The cookie goes only to the page that asked, as the answer of its command.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;
use std::time::Duration;

/// The longest a sign-in waits for the user.
pub(crate) const WAIT: Duration = Duration::from_secs(30 * 60);
/// The longest cookie value kept.
pub(crate) const COOKIE_MAX: usize = 4096;

/// The sites a page may ask for: the name the page gives.
pub(crate) const SITES: &[&str] = &["spotify"];

/// The site's name, if the app knows it.
pub(crate) fn site(given: &str) -> Result<&'static str, String> {
    SITES
        .iter()
        .copied()
        .find(|known| *known == given)
        .ok_or_else(|| format!("No sign-in for {given:?}"))
}

/// A cookie value as the site set it: printable ASCII with no space, quote, comma, semicolon or backslash, not empty,
/// not too long; else none.
pub(crate) fn cookie(given: &str) -> Option<String> {
    let ok = !given.is_empty()
        && given.len() <= COOKIE_MAX
        && given
            .bytes()
            .all(|b| (0x21..0x7f).contains(&b) && !matches!(b, b'"' | b',' | b';' | b'\\'));
    ok.then(|| given.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct SignedIn {
    pub(crate) cookie: String,
}

/// The site a sign-in was begun for, and where its answer goes.
type Waiting = Option<(&'static str, Sender<Option<String>>)>;

static WAITING: Mutex<Waiting> = Mutex::new(None);

/// A new sign-in: the answer comes on the receiver. The one before it, if any, ends with none.
pub(crate) fn begin(site: &'static str) -> Receiver<Option<String>> {
    let (tx, rx) = channel();
    *moqui_lib::sync::lock(&WAITING) = Some((site, tx));
    rx
}

/// The sign-in screen closed: the cookie, or none when the user left it. For another site than the one waiting,
/// nothing.
pub(crate) fn finish(site: &str, value: &str) {
    let mut waiting = moqui_lib::sync::lock(&WAITING);
    if waiting.as_ref().is_some_and(|(known, _)| *known == site) {
        if let Some((_, tx)) = waiting.take() {
            let _ = tx.send(cookie(value));
        }
    } else {
        log::info!("Sign-in: {site} closed, but no page waits for it");
    }
}

/// The answer on the receiver: the cookie; none when the user left, a newer sign-in came, or the wait ran out.
pub(crate) fn wait(rx: &Receiver<Option<String>>, most: Duration) -> Option<SignedIn> {
    rx.recv_timeout(most).ok().flatten().map(|cookie| SignedIn { cookie })
}

#[cfg(test)]
#[path = "signin_tests.rs"]
mod tests;
