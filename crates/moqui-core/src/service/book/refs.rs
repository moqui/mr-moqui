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

//! What an address in a book leads to: a member of the package by its manifest, a place in the same member, or somewhere else.
//!
//! **The form a member is named in** wherever cleaned markup or CSS refers to one is `book:<path>` and `#<fragment>` when there
//! is one, each part of both percent-encoded: `book:OEBPS/images/a%20map.png`, `book:OEBPS/ch02.xhtml#note-3`. The path is the
//! member's in the zip, which `get#BookMember` takes. No browser knows the scheme, so an address that the reader's page
//! left as it is loads nothing.

use std::cell::RefCell;
use std::collections::HashMap;

use base64::prelude::{Engine, BASE64_STANDARD};
use serde::{Deserialize, Serialize};

use super::archive::plain;

/// The scheme of a member's address.
const SCHEME: &str = "book:";
/// The longest address that is looked at, and the longest picture or font that is written in the address itself.
const MOST_ADDRESS: usize = 4096;
const MOST_DATA: usize = 4 << 20;
/// The sheets that one page or sheet names itself.
const MOST_SHEETS: usize = 64;

/// What a member is by the manifest and its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Kind {
    Markup,
    /// An SVG picture, which is markup too.
    Drawing,
    Style,
    Picture,
    Font,
    Other,
}

impl Kind {
    pub(super) fn of(media_type: &str, path: &str) -> Self {
        let media_type = media_type.split(';').next().unwrap_or_default().trim();
        match media_type.to_ascii_lowercase().as_str() {
            "application/xhtml+xml" | "text/html" | "text/x-oeb1-document" => return Self::Markup,
            "image/svg+xml" => return Self::Drawing,
            "text/css" | "text/x-oeb1-css" => return Self::Style,
            _ => {}
        }
        let end = path.rsplit_once('.').map(|(_, end)| end.to_ascii_lowercase());
        match end.as_deref().unwrap_or_default() {
            "xhtml" | "html" | "htm" => Self::Markup,
            "svg" => Self::Drawing,
            "css" => Self::Style,
            "jpg" | "jpeg" | "png" | "gif" | "webp" => Self::Picture,
            "ttf" | "otf" | "woff" | "woff2" => Self::Font,
            _ if media_type.starts_with("image/") => Self::Picture,
            _ if media_type.contains("font") || media_type.contains("opentype") => Self::Font,
            _ => Self::Other,
        }
    }

    /// Whether it is shown as a picture.
    pub(super) fn is_picture(self) -> bool {
        matches!(self, Self::Picture | Self::Drawing)
    }
}

/// The content type of a picture or a font of a known type, by its first bytes: what the manifest says of it is not asked.
pub(super) fn type_of(bytes: &[u8]) -> Option<(Kind, &'static str)> {
    let known = match bytes {
        [0xff, 0xd8, 0xff, ..] => (Kind::Picture, "image/jpeg"),
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => (Kind::Picture, "image/png"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => (Kind::Picture, "image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => (Kind::Picture, "image/webp"),
        [0, 1, 0, 0, ..] | [b't', b'r', b'u', b'e', ..] => (Kind::Font, "font/ttf"),
        [b'O', b'T', b'T', b'O', ..] => (Kind::Font, "font/otf"),
        [b'w', b'O', b'F', b'F', ..] => (Kind::Font, "font/woff"),
        [b'w', b'O', b'F', b'2', ..] => (Kind::Font, "font/woff2"),
        _ => return None,
    };
    Some(known)
}

/// The path that `address`, with no scheme, query or fragment, names from the member `base`; none for one above the package.
fn joined(base: &str, address: &str) -> Option<String> {
    let mut parts: Vec<&str> = match address.strip_prefix('/') {
        Some(_) => Vec::new(),
        None => base.split('/').collect(),
    };
    parts.pop();
    for part in address.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/")).filter(|path| plain(path))
}

/// The one of the names `known` that `address` in the member `base` leads to: as it is written, else with its `%20` and the like
/// read.
pub(super) fn located(base: &str, address: &str, known: impl Fn(&str) -> bool) -> Option<String> {
    let path = address.split(['#', '?']).next().unwrap_or_default();
    joined(base, path)
        .filter(|path| known(path))
        .or_else(|| joined(base, &decoded(path)?).filter(|path| known(path)))
}

fn decoded(text: &str) -> Option<String> {
    text.contains('%').then(|| crate::web::percent_decode_path(text))
}

/// The fragment of an address, read; none for an empty one.
pub(super) fn fragment(address: &str) -> Option<String> {
    let (_, fragment) = address.split_once('#')?;
    let fragment = decoded(fragment).unwrap_or_else(|| fragment.to_string());
    (!fragment.is_empty()).then_some(fragment)
}

fn encode(text: &str, out: &mut String) {
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
}

/// The address of a member, and of a place in it.
pub(super) fn written(path: &str, fragment: Option<&str>) -> String {
    let mut out = SCHEME.to_string();
    encode(path, &mut out);
    if let Some(fragment) = fragment {
        out.push('#');
        encode(fragment, &mut out);
    }
    out
}

/// What an address leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Found {
    /// A place in the same member, by its id.
    Own(String),
    /// A member, by its address in the form of this module.
    Member(Kind, String),
    /// Out of the book: an address of the web, of mail or of a telephone, as a browser would show it.
    Outside(String),
    Nothing,
}

/// The members that one of them may name.
pub(super) struct Refs {
    own: String,
    members: HashMap<String, Kind>,
    sheets: RefCell<Vec<String>>,
    /// Whether what names them is a page of a fixed layout, or a style sheet of one.
    pub(super) is_fixed: bool,
}

impl Refs {
    pub(super) fn new(own: &str, members: HashMap<String, Kind>) -> Self {
        Self {
            own: own.to_string(),
            members,
            sheets: RefCell::default(),
            is_fixed: false,
        }
    }

    pub(super) fn fixed(self, is_fixed: bool) -> Self {
        Self { is_fixed, ..self }
    }

    pub(super) fn find(&self, address: &str) -> Found {
        // as a browser reads one: no blanks around it, no line breaks or tabs in it
        let address: String = address
            .trim_matches(|c: char| c <= ' ')
            .chars()
            .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
            .collect();
        if address.is_empty() || address.len() > MOST_ADDRESS {
            return Found::Nothing;
        }
        if address.starts_with('#') {
            return fragment(&address).map_or(Found::Nothing, Found::Own);
        }
        if let Some(scheme) = scheme(&address) {
            let outside = ["http", "https", "mailto", "tel"].contains(&scheme.as_str());
            return url::Url::parse(&address)
                .ok()
                .filter(|_| outside)
                .map_or(Found::Nothing, |url| Found::Outside(url.to_string()));
        }
        // the server that a browser would take the place of
        if address.starts_with("//") || address.contains('\\') {
            return Found::Nothing;
        }
        let Some(path) = located(&self.own, &address, |path| self.members.contains_key(path)) else {
            return Found::Nothing;
        };
        let place = fragment(&address);
        if path == self.own {
            return place.map_or_else(|| Found::Member(self.kind(&path), written(&path, None)), Found::Own);
        }
        Found::Member(self.kind(&path), written(&path, place.as_deref()))
    }

    /// The address of a style sheet to take in, which a page or a sheet does once however often it names it.
    pub(super) fn sheet(&self, address: &str) -> Option<String> {
        let Found::Member(Kind::Style, written) = self.find(address) else {
            return None;
        };
        let path = written.strip_prefix(SCHEME)?.split('#').next()?;
        let path = crate::web::percent_decode_path(path);
        let mut sheets = self.sheets.borrow_mut();
        if sheets.contains(&path) || sheets.len() >= MOST_SHEETS {
            return None;
        }
        sheets.push(path);
        Some(written)
    }

    /// The paths of the sheets that were taken in, in their order.
    pub(super) fn sheets(self) -> Vec<String> {
        self.sheets.into_inner()
    }

    fn kind(&self, path: &str) -> Kind {
        self.members.get(path).copied().unwrap_or(Kind::Other)
    }

    /// The address of a picture or a font (`want`) to load, a member or one written in the address itself; none for any other.
    pub(super) fn load(&self, address: &str, want: Kind) -> Option<String> {
        if let Some(data) = address
            .trim()
            .get(..5)
            .filter(|start| start.eq_ignore_ascii_case("data:"))
        {
            return inline(address.trim().strip_prefix(data)?, want);
        }
        match self.find(address) {
            Found::Member(kind, written) if kind == want || (want.is_picture() && kind.is_picture()) => Some(written),
            _ => None,
        }
    }
}

fn scheme(address: &str) -> Option<String> {
    let (scheme, _) = address.split_once(':')?;
    let is_one = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    is_one.then(|| scheme.to_ascii_lowercase())
}

/// A picture or a font that an address holds in base64, written again as what its bytes are.
fn inline(data: &str, want: Kind) -> Option<String> {
    let (head, body) = data.split_once(',')?;
    if data.len() > MOST_DATA || !head.to_ascii_lowercase().ends_with(";base64") {
        return None;
    }
    let body = decoded(body).unwrap_or_else(|| body.to_string());
    let body: String = body.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let bytes = BASE64_STANDARD.decode(body).ok()?;
    let (kind, content_type) = type_of(&bytes)?;
    (kind == want).then(|| format!("data:{content_type};base64,{}", BASE64_STANDARD.encode(bytes)))
}
