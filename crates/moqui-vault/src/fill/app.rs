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

//! The fill rules for an app on Android (plans/archive/Autofill-Tools.md §3.12): the OS names to an autofill service the app
//! that asks (its package) and, from the package manager, the SHA-256 of its signing certificates; a web view or a
//! browser may also say the web domain of what it shows.
//!
//! - An app is matched by an item URI `androidapp://<package>#sha256=<fingerprint>`, with the certificate's
//!   fingerprint in it: a package name alone can be taken by another app installed from elsewhere, its signature not.
//!   A URI with no fingerprint matches nothing ([`app_matches`]); the service adds the full URI to the item at its
//!   first fill there, on the person's act ([`app_uri`]).
//! - A web domain is taken from a browser on [`KNOWN_BROWSERS`] only, by its package and one of its release
//!   signatures (Google's list of the browsers privileged to speak for a site,
//!   gstatic.com/gpm-passkeys-privileged-apps/apps.json); any other app's web domain is ignored, so an app cannot say it
//!   shows a bank's site and get the bank's sign-in ([`trusted_web_domain`]).

use super::{Candidate, ItemUri, Match};

/// The scheme of an app's item URI.
pub const APP_SCHEME: &str = "androidapp://";

/// A browser that may name the site it shows: its package and the SHA-256 fingerprints of its release signing
/// certificates, upper-case hex with colons, as Google lists them.
pub struct KnownBrowser {
    pub package: &'static str,
    pub signatures: &'static [&'static str],
}

/// The browsers whose web domain is taken (their release builds).
pub const KNOWN_BROWSERS: &[KnownBrowser] = &[
    KnownBrowser {
        package: "com.android.chrome",
        signatures: &[
            "F0:FD:6C:5B:41:0F:25:CB:25:C3:B5:33:46:C8:97:2F:AE:30:F8:EE:74:11:DF:91:04:80:AD:6B:2D:60:DB:83",
        ],
    },
    KnownBrowser {
        package: "com.chrome.beta",
        signatures: &[
            "DA:63:3D:34:B6:9E:63:AE:21:03:B4:9D:53:CE:05:2F:C5:F7:F3:C5:3A:AB:94:FD:C2:A2:08:BD:FD:14:24:9C",
            "3D:7A:12:23:01:9A:A3:9D:9E:A0:E3:43:6A:B7:C0:89:6B:FB:4F:B6:79:F4:DE:5F:E7:C2:3F:32:6C:8F:99:4A",
        ],
    },
    KnownBrowser {
        package: "com.chrome.dev",
        signatures: &[
            "90:44:EE:5F:EE:4B:BC:5E:21:DD:44:66:54:31:C4:EB:1F:1F:71:A3:27:16:A0:BC:92:7B:CB:B3:92:33:CA:BF",
            "3D:7A:12:23:01:9A:A3:9D:9E:A0:E3:43:6A:B7:C0:89:6B:FB:4F:B6:79:F4:DE:5F:E7:C2:3F:32:6C:8F:99:4A",
        ],
    },
    KnownBrowser {
        package: "com.chrome.canary",
        signatures: &[
            "20:19:DF:A1:FB:23:EF:BF:70:C5:BC:D1:44:3C:5B:EA:B0:4F:3F:2F:F4:36:6E:9A:C1:E3:45:76:39:A2:4C:FC",
        ],
    },
    KnownBrowser {
        package: "org.chromium.chrome",
        signatures: &[
            "C6:AD:B8:B8:3C:6D:4C:17:D2:92:AF:DE:56:FD:48:8A:51:D3:16:FF:8F:2C:11:C5:41:02:23:BF:F8:A7:DB:B3",
        ],
    },
    KnownBrowser {
        package: "org.mozilla.firefox",
        signatures: &[
            "A7:8B:62:A5:16:5B:44:94:B2:FE:AD:9E:76:A2:80:D2:2D:93:7F:EE:62:51:AE:CE:59:94:46:B2:EA:31:9B:04",
        ],
    },
    KnownBrowser {
        package: "org.mozilla.firefox_beta",
        signatures: &[
            "A7:8B:62:A5:16:5B:44:94:B2:FE:AD:9E:76:A2:80:D2:2D:93:7F:EE:62:51:AE:CE:59:94:46:B2:EA:31:9B:04",
        ],
    },
    KnownBrowser {
        package: "org.mozilla.fenix",
        signatures: &[
            "50:04:77:90:88:E7:F9:88:D5:BC:5C:C5:F8:79:8F:EB:F4:F8:CD:08:4A:1B:2A:46:EF:D4:C8:EE:4A:EA:F2:11",
        ],
    },
    KnownBrowser {
        package: "com.microsoft.emmx",
        signatures: &[
            "01:E1:99:97:10:A8:2C:27:49:B4:D5:0C:44:5D:C8:5D:67:0B:61:36:08:9D:0A:76:6A:73:82:7C:82:A1:EA:C9",
        ],
    },
    KnownBrowser {
        package: "com.brave.browser",
        signatures: &[
            "9C:2D:B7:05:13:51:5F:DB:FB:BC:58:5B:3E:DF:3D:71:23:D4:DC:67:C9:4F:FD:30:63:61:C1:D7:9B:BF:18:AC",
        ],
    },
    KnownBrowser {
        package: "com.opera.browser",
        signatures: &[
            "5D:6A:FB:F8:7F:65:2A:F0:46:47:AD:A0:DF:63:4C:F2:23:70:90:0B:16:4B:09:D5:0B:D2:3A:A2:CB:52:85:B8",
        ],
    },
    KnownBrowser {
        package: "com.sec.android.app.sbrowser",
        signatures: &[
            "34:DF:0E:7A:9F:1C:F1:89:2E:45:C0:56:B4:97:3C:D8:1C:CF:14:8A:40:50:D1:1A:EA:4A:C5:A6:5F:90:0A:42",
        ],
    },
    KnownBrowser {
        package: "com.vivaldi.browser",
        signatures: &[
            "E8:A7:85:44:65:5B:A8:C0:98:17:F7:32:76:8F:56:89:B1:66:2E:C4:B2:BC:5A:0B:C0:EC:13:8D:33:CA:3D:1E",
        ],
    },
    KnownBrowser {
        package: "com.duckduckgo.mobile.android",
        signatures: &[
            "BB:7B:B3:1C:57:3C:46:A1:DA:7F:C5:C5:28:A6:AC:F4:32:10:84:56:FE:EC:50:81:0C:7F:33:69:4E:B3:D2:D4",
        ],
    },
];

/// A fingerprint as 64 lower-case hex digits, from any of the forms people and tools write (colons or not, any case).
/// `None` for anything that is not 32 bytes of hex.
pub fn fingerprint(text: &str) -> Option<String> {
    let hex: String = text
        .trim()
        .chars()
        .filter(|ch| *ch != ':')
        .map(|ch| ch.to_ascii_lowercase())
        .collect();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hex)
}

/// A package name as Android allows one: dotted segments of letters, digits and `_`, each starting with a letter, two
/// segments at least.
pub fn valid_package(package: &str) -> bool {
    let segments: Vec<&str> = package.split('.').collect();
    segments.len() >= 2
        && package.len() <= 255
        && segments.iter().all(|segment| {
            segment.chars().next().is_some_and(|ch| ch.is_ascii_alphabetic())
                && segment.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        })
}

/// The item URI of an app and its signing certificate: `androidapp://<package>#sha256=<fingerprint>`. `None` for a
/// package or a fingerprint that is not one.
pub fn app_uri(package: &str, certificate: &str) -> Option<String> {
    let package = package.trim();
    let certificate = fingerprint(certificate)?;
    valid_package(package).then(|| format!("{APP_SCHEME}{package}#sha256={certificate}"))
}

/// The package and the fingerprint (if it has one) of an app's item URI.
pub fn parse_app_uri(uri: &str) -> Option<(String, Option<String>)> {
    let rest = uri.trim().strip_prefix(APP_SCHEME)?;
    let (package, fragment) = match rest.split_once('#') {
        Some((package, fragment)) => (package, Some(fragment)),
        None => (rest, None),
    };
    let package = package.trim_end_matches('/');
    if !valid_package(package) {
        return None;
    }
    let certificate = fragment
        .and_then(|fragment| fragment.strip_prefix("sha256="))
        .and_then(fingerprint);
    Some((package.to_string(), certificate))
}

/// Whether an item URI is for the app `package` signed by one of `certificates` (fingerprints in any form): the same
/// package and a fingerprint among them. A URI with no fingerprint, or of the `never` mode, matches nothing.
pub fn app_matches(uri: &ItemUri, package: &str, certificates: &[String]) -> bool {
    if uri.mode == Match::Never {
        return false;
    }
    let Some((item_package, Some(item_certificate))) = parse_app_uri(&uri.uri) else {
        return false;
    };
    item_package == package
        && certificates
            .iter()
            .filter_map(|certificate| fingerprint(certificate))
            .any(|certificate| certificate == item_certificate)
}

/// The items for the app `package` signed by `certificates`, in the order given, each with the URI that matched.
pub fn for_app(package: &str, certificates: &[String], items: &[Vec<ItemUri>]) -> Vec<Candidate> {
    items
        .iter()
        .enumerate()
        .filter_map(|(item, uris)| {
            uris.iter()
                .find(|uri| app_matches(uri, package, certificates))
                .map(|uri| Candidate {
                    item,
                    uri: uri.uri.clone(),
                    rank: 0,
                    insecure: false,
                })
        })
        .collect()
}

/// The web domain an app's request names, when the app is a known browser by its package and a release signature;
/// `None` for any other app, whatever it says.
pub fn trusted_web_domain(package: &str, certificates: &[String], web_domain: Option<&str>) -> Option<String> {
    let domain = web_domain.map(str::trim).filter(|domain| !domain.is_empty())?;
    known_browser(package, certificates).then(|| domain.to_ascii_lowercase())
}

/// Whether `package` signed by one of `certificates` (fingerprints in any form) is a browser of [`KNOWN_BROWSERS`] by
/// one of its release signatures: the app whose word on the site it shows is taken, by the autofill service and by the
/// Credential Manager provider (a browser's WebAuthn origin, plans/archive/Autofill-Tools.md §3.13).
pub fn known_browser(package: &str, certificates: &[String]) -> bool {
    let Some(browser) = KNOWN_BROWSERS.iter().find(|browser| browser.package == package) else {
        return false;
    };
    certificates
        .iter()
        .filter_map(|certificate| fingerprint(certificate))
        .any(|certificate| {
            browser
                .signatures
                .iter()
                .filter_map(|known| fingerprint(known))
                .any(|known| known == certificate)
        })
}

/// What a browser says of the connection its page came over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection {
    Https,
    Http,
    /// The browser named the site and not its scheme.
    Unknown,
}

impl Connection {
    /// Of the scheme a request names: only a stated `https` is https.
    pub fn of(web_scheme: Option<&str>) -> Self {
        match web_scheme {
            Some("https") => Connection::Https,
            Some("http") => Connection::Http,
            _ => Connection::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Connection::Https => "https",
            Connection::Http => "http",
            Connection::Unknown => "unknown",
        }
    }
}

/// The sign-ins for an app's request (§3.12): for a known browser that names its site, the items for that site
/// ([`super::sign_in`]), of the scheme it says; where it says none, those of the https site, each marked `insecure`, so
/// the picker says that the connection is not known before the person picks one; else the items for the app itself. The site is that of the page or frame whose fields
/// the request fills, and no other's (`AutofillRules.kt` `inFocus`), so it is the top document and the frame here.
pub fn for_request(
    package: &str,
    certificates: &[String],
    web_domain: Option<&str>,
    web_scheme: Option<&str>,
    items: &[Vec<ItemUri>],
) -> Vec<Candidate> {
    match trusted_web_domain(package, certificates, web_domain) {
        Some(domain) => {
            let connection = Connection::of(web_scheme);
            let scheme = match connection {
                Connection::Http => "http",
                Connection::Https | Connection::Unknown => "https",
            };
            let url = format!("{scheme}://{domain}/");
            let mut found = super::sign_in(&url, &url, items);
            for candidate in &mut found {
                candidate.insecure |= connection == Connection::Unknown;
            }
            found
        }
        None => for_app(package, certificates, items),
    }
}
