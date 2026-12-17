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

//! The one reader of `Authentication-Results` (RFC 8601): the mail listener's (moqui-mail's delivery), and the verdict
//! on a message's From that scripts ask with `ec.mail.authVerdict` (the mail client's remote images, the apps' "the
//! gateway authenticated this sender"). Quoted strings and comments are read as RFC 8601 has them, so what a sender
//! writes inside a quoted property (`smtp.mailfrom="x; dmarc=pass header.from=a.org"`) is never read as a result.

/// The parts of an `Authentication-Results` value between its `;`: the authserv-id first, then one result each. A `;`
/// inside a quoted string (a property's value, such as a quoted `smtp.mailfrom`) or a comment separates nothing.
#[must_use]
pub fn entries(value: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut quoted, mut escaped, mut comment) = (false, false, 0usize);
    let mut start = 0;
    for (index, ch) in value.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if quoted || comment > 0 => escaped = true,
            '"' if comment == 0 => quoted = !quoted,
            '(' if !quoted => comment += 1,
            ')' if !quoted => comment = comment.saturating_sub(1),
            ';' if !quoted && comment == 0 => {
                parts.push(&value[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&value[start..]);
    parts
}

/// `text` with its RFC 5322 comments (parenthesized, nested, outside quoted strings) taken out, each a space.
#[must_use]
pub fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut quoted, mut escaped, mut comment) = (false, false, 0usize);
    for ch in text.chars() {
        if escaped {
            escaped = false;
            if comment == 0 {
                out.push(ch);
            }
            continue;
        }
        match ch {
            '\\' if quoted || comment > 0 => {
                escaped = true;
                if comment == 0 {
                    out.push(ch);
                }
                continue;
            }
            '"' if comment == 0 => quoted = !quoted,
            '(' if !quoted => {
                comment += 1;
                out.push(' ');
                continue;
            }
            ')' if !quoted && comment > 0 => {
                comment -= 1;
                continue;
            }
            _ => {}
        }
        if comment == 0 {
            out.push(ch);
        }
    }
    out
}

/// The authserv-id of an `Authentication-Results` value, lower case: the first token of its first part (a word, or a
/// quoted string's text), comments out; a version after it (`mx.example.com 1`) is not part of it.
#[must_use]
pub fn authserv_id(value: &str) -> String {
    entries(value)
        .first()
        .and_then(|first| {
            tokens(&without_comments(first))
                .first()
                .map(|token| token.text().to_ascii_lowercase())
        })
        .unwrap_or_default()
}

/// A token of one result: a word, `=`, or a quoted string's text.
#[derive(Debug, PartialEq, Eq)]
enum Token {
    Word(String),
    Equals,
    Quoted(String),
}

impl Token {
    fn text(&self) -> &str {
        match self {
            Self::Word(text) | Self::Quoted(text) => text,
            Self::Equals => "=",
        }
    }
}

/// The tokens of one result (a part from [`entries`], comments already out): a quoted string is one token, `=` is one,
/// and a property's name written with white space around its dot (`header . from`) is one word.
fn tokens(entry: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let mut word = String::new();
    let mut chars = entry.chars();
    let end = |word: &mut String, out: &mut Vec<Token>| {
        if word.is_empty() {
            return;
        }
        let taken = std::mem::take(word);
        match out.last_mut() {
            Some(Token::Word(last)) if last.ends_with('.') || taken.starts_with('.') => last.push_str(&taken),
            _ => out.push(Token::Word(taken)),
        }
    };
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                end(&mut word, &mut out);
                let mut quoted = String::new();
                while let Some(inner) = chars.next() {
                    match inner {
                        '"' => break,
                        '\\' => quoted.extend(chars.next()),
                        _ => quoted.push(inner),
                    }
                }
                out.push(Token::Quoted(quoted));
            }
            '=' => {
                end(&mut word, &mut out);
                out.push(Token::Equals);
            }
            _ if ch.is_whitespace() => end(&mut word, &mut out),
            _ => word.push(ch),
        }
    }
    end(&mut word, &mut out);
    out
}

/// One result of an `Authentication-Results` value, read: its method (lower case, no version: `dkim`), its result
/// (lower case: `pass`), and its properties in order (names lower case: `header.from`; a quoted value unquoted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthResult {
    pub method: String,
    pub result: String,
    pub properties: Vec<(String, String)>,
}

fn read_result(entry: &str) -> Option<AuthResult> {
    let tokens = tokens(&without_comments(entry));
    let (Some(Token::Word(method)), Some(Token::Equals), Some(result)) = (tokens.first(), tokens.get(1), tokens.get(2))
    else {
        return None;
    };
    let mut properties = Vec::new();
    let mut index = 3;
    while index < tokens.len() {
        match (tokens.get(index), tokens.get(index + 1), tokens.get(index + 2)) {
            (Some(Token::Word(name)), Some(Token::Equals), Some(value)) if *value != Token::Equals => {
                properties.push((name.to_ascii_lowercase(), value.text().to_string()));
                index += 3;
            }
            _ => index += 1,
        }
    }
    Some(AuthResult {
        method: method.split('/').next().unwrap_or_default().to_ascii_lowercase(),
        result: result.text().to_ascii_lowercase(),
        properties,
    })
}

/// The results of one `Authentication-Results` value, in order; a part that is no `method=result` is left out.
#[must_use]
pub fn results(value: &str) -> Vec<AuthResult> {
    entries(value).into_iter().skip(1).filter_map(read_result).collect()
}

/// The first result of `method` (lower case) in these values, the first value that has one: a later one of the same
/// method, which a sender can add after it, counts for nothing.
#[must_use]
pub fn first_result(values: &[String], method: &str) -> Option<AuthResult> {
    values
        .iter()
        .find_map(|value| results(value).into_iter().find(|read| read.method == method))
}

impl AuthResult {
    /// The first property `name` (lower case), unquoted.
    #[must_use]
    pub fn property(&self, name: &str) -> Option<&str> {
        self.properties
            .iter()
            .find(|(property, _)| property == name)
            .map(|(_, value)| value.as_str())
    }
}

/// The values of the fields named `name` in a header block, topmost first, unfolded (a line that starts with white
/// space continues the field before it). The block ends at its first empty line.
#[must_use]
pub fn field_values(head: &str, name: &str) -> Vec<String> {
    let mut values: Vec<String> = Vec::new();
    let mut current: Option<String> = None;
    for line in head.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            break;
        }
        if line.starts_with([' ', '\t']) {
            if let Some(value) = current.as_mut() {
                value.push(' ');
                value.push_str(line.trim());
            }
            continue;
        }
        values.extend(current.take());
        current = line
            .split_once(':')
            .filter(|(field, _)| field.trim().eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim().to_string());
    }
    values.extend(current);
    values
}

/// What the receiving server's check says of a message's From.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FromVerdict {
    /// The topmost field is of a trusted authserv-id and says DMARC passed for the From domain, or a DKIM signature
    /// passed for that very domain.
    Pass,
    /// A field says DMARC failed.
    Fail,
}

impl FromVerdict {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
        }
    }
}

/// The verdict on `from` (an address) of these `Authentication-Results` values, topmost first. `Fail` when any field's
/// first DMARC result is `fail` for the From domain (whoever wrote it, a failure only withholds trust): its
/// `header.from` that domain, or none named; a failure for another domain is no verdict on this From (a mailing list
/// that rewrites From keeps the upstream field of the author's domain). `Pass` only from the topmost field,
/// which the receiving server wrote last, when its authserv-id is one of `trusted` (lower case) and its first DMARC
/// result passed with `header.from` the From domain, or its first DKIM result passed with `header.d` (or the domain of
/// `header.i`) the From domain itself: strict alignment, since a parent domain's signature is not the subdomain's and
/// relaxed alignment needs the public suffix list. A lower field of a trusted authserv-id is no proof: a sender can
/// write one. Otherwise none.
#[must_use]
pub fn from_verdict(values: &[String], from: &str, trusted: &[String]) -> Option<FromVerdict> {
    let domain = domain_of(from);
    // a failure that names no domain, or with no From domain to compare, counts: it fails closed
    let failed_for_from = |dmarc: &AuthResult| {
        dmarc.result == "fail"
            && match (dmarc.property("header.from").and_then(domain_of_name), &domain) {
                (Some(named), Some(domain)) => named == *domain,
                _ => true,
            }
    };
    if values
        .iter()
        .any(|value| first_result(std::slice::from_ref(value), "dmarc").is_some_and(|dmarc| failed_for_from(&dmarc)))
    {
        return Some(FromVerdict::Fail);
    }
    let domain = domain?;
    let topmost = values.first()?;
    let id = authserv_id(topmost);
    if id.is_empty() || !trusted.contains(&id) {
        return None;
    }
    let names_from = |name: Option<&str>| name.and_then(domain_of_name).is_some_and(|named| named == domain);
    let topmost = std::slice::from_ref(topmost);
    let dmarc_passed = first_result(topmost, "dmarc")
        .is_some_and(|dmarc| dmarc.result == "pass" && names_from(dmarc.property("header.from")));
    let dkim_passed = first_result(topmost, "dkim").is_some_and(|dkim| {
        dkim.result == "pass" && names_from(dkim.property("header.d").or_else(|| dkim.property("header.i")))
    });
    (dmarc_passed || dkim_passed).then_some(FromVerdict::Pass)
}

/// The domain of an address (`Ann <ann@a.org>` too), lower case, with no trailing dot; none without an `@`.
fn domain_of(address: &str) -> Option<String> {
    let address = address.trim();
    let address = match (address.rfind('<'), address.rfind('>')) {
        (Some(open), Some(close)) if open < close => &address[open + 1..close],
        _ => address,
    };
    let (_, domain) = address.rsplit_once('@')?;
    domain_of_name(domain)
}

/// A domain as a property names it (`a.org`, or `@a.org` and `x@a.org` for `header.i`), lower case, with no trailing
/// dot; none for an empty one.
fn domain_of_name(name: &str) -> Option<String> {
    let name = name.rsplit_once('@').map_or(name, |(_, domain)| domain);
    let name = name.trim().trim_end_matches('.').to_ascii_lowercase();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
#[path = "mail_auth_tests.rs"]
mod tests;
