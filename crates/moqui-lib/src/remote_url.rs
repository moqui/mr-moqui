//! The address of a remote repository, read once: what is checked here (a deployer's list, an internal address) and what
//! `git`, `ssh` or gitoxide is then given are one text ([`RemoteUrl`]).
//!
//! Two parsers can read two hosts in one text: of `https://a\@b/r.git` the URL standard's reads `a` and curl's `b`. So the
//! program gets the address as it was read, written out again, never the text that came in, and a form that two of them may
//! read differently is refused.

use std::net::{IpAddr, Ipv6Addr};

const INFO_REFS: &str = "/info/refs?service=git-upload-pack";

/// The scheme of a [`RemoteUrl`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteScheme {
    Https,
    Http,
    /// `ssh://`, and the scp form `user@host:path`.
    Ssh,
    /// git's own protocol, `git://`.
    Git,
}

impl RemoteScheme {
    fn of(name: &str) -> Option<Self> {
        [
            ("https", Self::Https),
            ("http", Self::Http),
            ("ssh", Self::Ssh),
            ("git", Self::Git),
        ]
        .into_iter()
        .find_map(|(known, scheme)| name.eq_ignore_ascii_case(known).then_some(scheme))
    }

    fn default_port(self) -> u16 {
        match self {
            Self::Https => 443,
            Self::Http => 80,
            Self::Ssh => 22,
            Self::Git => 9418,
        }
    }
}

/// A remote repository's address: its parts, and the text written from them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteUrl {
    scheme: RemoteScheme,
    host: String,
    port: u16,
    text: String,
}

impl RemoteUrl {
    /// Read `text`, without the white space around it: an https, http, ssh or git URL, or the scp form of an ssh one.
    ///
    /// # Errors
    ///
    /// Why it is not one, for a message: another scheme or a path, no host, a backslash, a control character or white
    /// space, a query or fragment, or in an ssh address a user or host with a character that a shell, `ssh` or a
    /// second decoding may read otherwise.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.chars().any(|ch| ch == '\\' || ch.is_control()) {
            return Err("the URL has a backslash or a control character in it".into());
        }
        if text.chars().any(char::is_whitespace) {
            return Err(
                "the URL has white space in it: write a space in the repository's path as %20, in an https:// or \
                        ssh:// URL"
                    .into(),
            );
        }
        let Some((scheme, rest)) = text.split_once("://") else {
            return Self::parse_scp(text);
        };
        let scheme = RemoteScheme::of(scheme).ok_or("the URL is not https, http, ssh or git")?;
        // a URL parser takes `https:///r.git` as the host r.git
        if rest.is_empty() || rest.starts_with('/') {
            return Err("the URL has no host".into());
        }
        if rest.contains(['?', '#']) {
            return Err("the URL has a query or a fragment, which a repository's address does not".into());
        }
        let parsed = url::Url::parse(text).map_err(|err| format!("the URL does not parse: {err}"))?;
        let host = parsed.host_str().unwrap_or_default();
        if host.is_empty() {
            return Err("the URL has no host".into());
        }
        // the parser of a web URL has decoded its host and put it in ASCII; any other it keeps as it was written, and git
        // decodes that once more
        if !matches!(scheme, RemoteScheme::Https | RemoteScheme::Http) {
            check_host(host)?;
            check_user(parsed.username())?;
            if parsed.password().is_some() {
                return Err("the URL has a password in it; give the credential apart".into());
            }
        }
        Ok(Self {
            scheme,
            host: bare(host).to_string(),
            port: parsed.port().unwrap_or(scheme.default_port()),
            text: parsed.to_string(),
        })
    }

    /// `[user@]host:path`, an IPv6 host in brackets.
    fn parse_scp(text: &str) -> Result<Self, String> {
        const NONE: &str = "the URL is not https, http, ssh or git, or user@host:path";
        let first = text.find(':').ok_or(NONE)?;
        let host_at = text[..first].find('@').map_or(0, |at| at + 1);
        let end = if text[host_at..].starts_with('[') {
            host_at + text[host_at..].find("]:").ok_or(NONE)? + 1
        } else {
            first
        };
        let (host, path) = (&text[host_at..end], &text[end + 1..]);
        let user = text[..host_at].strip_suffix('@');
        if host.contains('@') {
            return Err("the URL has more than one @ before its path: a user name with an @ in it is not taken".into());
        }
        // `https:/host/path` and git's `<helper>::<address>`
        if path.is_empty() || path.starts_with(':') || (user.is_none() && RemoteScheme::of(host).is_some()) {
            return Err(NONE.into());
        }
        check_host(host)?;
        if let Some(user) = user {
            if user.is_empty() {
                return Err(NONE.into());
            }
            check_user(user)?;
        }
        Ok(Self {
            scheme: RemoteScheme::Ssh,
            host: bare(host).to_string(),
            port: RemoteScheme::Ssh.default_port(),
            text: text.to_string(),
        })
    }

    pub fn scheme(&self) -> RemoteScheme {
        self.scheme
    }

    /// The host, an IPv6 one without its brackets.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The port, the scheme's own when none is written.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The address written out from what was read: what to give a program.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Whether it is fetched over HTTP, with TLS or not.
    pub fn is_web(&self) -> bool {
        matches!(self.scheme, RemoteScheme::Https | RemoteScheme::Http)
    }

    /// Why it may not be fetched from here: its host is not on the deployer's list
    /// ([`outbound_refusal`](crate::net::outbound_refusal)). A web address is held to the list's URL entries too, asked
    /// about without its user, which none of them has.
    pub fn list_refusal(&self) -> Option<String> {
        let plain = self
            .is_web()
            .then(|| url::Url::parse(&self.text).ok())
            .flatten()
            .map(|mut parsed| {
                let _ = parsed.set_username("");
                let _ = parsed.set_password(None);
                parsed.to_string()
            });
        crate::net::outbound_refusal(&self.host, self.port, plain.as_deref())
    }

    /// Where a fetch over HTTP asks first, without the address's user: the request a renamed repository's server answers
    /// with a redirect.
    pub fn info_refs(&self) -> Option<String> {
        let mut parsed = url::Url::parse(&self.text).ok().filter(|_| self.is_web())?;
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
        Some(format!("{}{INFO_REFS}", parsed.as_str().trim_end_matches('/')))
    }

    /// The repository's address that `location`, the redirect [`Self::info_refs`] was answered with, stands for; where it
    /// leads when that is no repository's. Without a user, a query or a fragment.
    pub fn redirected(&self, location: &str) -> Option<String> {
        let mut next = url::Url::parse(&self.info_refs()?).ok()?.join(location).ok()?;
        let _ = next.set_username("");
        let _ = next.set_password(None);
        let repository = next.as_str().strip_suffix(INFO_REFS).map(str::to_string);
        next.set_query(None);
        next.set_fragment(None);
        Some(repository.unwrap_or_else(|| next.to_string()))
    }

    /// The text with `address` in place of the host, for a protocol that has no other way to be held to the address
    /// that was checked (`git://`). `None` for the scp form.
    pub fn at_address(&self, address: IpAddr) -> Option<String> {
        let mut parsed = url::Url::parse(&self.text).ok()?;
        parsed.set_ip_host(address).ok()?;
        Some(parsed.to_string())
    }
}

fn bare(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host)
}

/// A host that `ssh` and git take as it is: a name, an IPv4 address, or an IPv6 one in brackets with no zone.
fn check_host(host: &str) -> Result<(), String> {
    let plain = |host: &str| {
        !host.is_empty()
            && !host.starts_with('-')
            && host
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    };
    let known = if host.starts_with('[') {
        bare(host).parse::<Ipv6Addr>().is_ok()
    } else {
        plain(host)
    };
    known
        .then_some(())
        .ok_or_else(|| "the URL's host is not a host name or an address".into())
}

fn check_user(user: &str) -> Result<(), String> {
    let plain = !user.starts_with('-')
        && user
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'+' | b'~'));
    plain
        .then_some(())
        .ok_or_else(|| "the URL's user name has a character that is not a letter, a digit or one of .-_+~".into())
}

#[cfg(test)]
#[path = "remote_url_tests.rs"]
mod tests;
