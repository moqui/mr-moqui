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

//! String helpers from `StringUtilities`.
//!
//! Groovy class-name cleanup, DOM element text, Elastic query helpers, and
//! `numberToWords` are not ported.

const SCALES: [&str; 8] = [
    "",
    "thousand",
    "million",
    "billion",
    "trillion",
    "quadrillion",
    "quintillion",
    "sextillion",
];
const SUBTWENTY: [&str; 20] = [
    "",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const DECADES: [&str; 10] = [
    "", "ten", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

/// A value from 0 to 999 in words, as Java's `tripleAsWords` writes it, down to its extra space after "hundred".
fn triple_as_words(value: usize, use_and: bool) -> String {
    if value < SUBTWENTY.len() {
        return SUBTWENTY[value].to_string();
    }
    let subhun = value % 100;
    let hun = value / 100;
    let mut out = String::new();
    if hun > 0 {
        out.push_str(SUBTWENTY[hun]);
        out.push_str(" hundred");
    }
    if subhun > 0 {
        if hun > 0 {
            out.push_str(if use_and { " and " } else { " " });
        }
        if subhun < SUBTWENTY.len() {
            out.push(' ');
            out.push_str(SUBTWENTY[subhun]);
        } else {
            let tens = subhun / 10;
            let units = subhun % 10;
            if tens > 0 {
                out.push_str(DECADES[tens]);
            }
            if units > 0 {
                out.push(' ');
                out.push_str(SUBTWENTY[units]);
            }
        }
    }
    out
}

/// `StringUtilities.numberToWords(value, useAnd)`: 0 is the empty text, as Java's (its first word is empty), and the
/// first letter is capital.
pub fn number_to_words(value: i64, use_and: bool) -> String {
    if value == 0 {
        return String::new();
    }
    let negative = value < 0;
    let mut remaining = i128::from(value);
    let mut thousands: Vec<usize> = Vec::new();
    while remaining != 0 {
        thousands.push(usize::try_from((remaining % 1000).abs()).unwrap_or(0));
        remaining /= 1000;
    }
    let mut out = String::new();
    if negative {
        out.push_str("negative ");
    }
    let mut first = true;
    for scale in (1..thousands.len()).rev() {
        if !first {
            out.push_str(", ");
        }
        first = false;
        if thousands[scale] > 0 {
            out.push_str(&triple_as_words(thousands[scale], use_and));
            out.push(' ');
            out.push_str(SCALES[scale]);
        }
    }
    if !first && thousands[0] != 0 {
        out.push_str(if use_and { " and " } else { " " });
    }
    out.push_str(&triple_as_words(thousands[0], use_and));
    let mut chars = out.chars();
    match chars.next() {
        Some(head) => head.to_uppercase().chain(chars).collect(),
        None => out,
    }
}

/// Encode text for an XML attribute. Characters above ASCII become decimal
/// character references. The control-character substitutions match
/// `StringUtilities.encodeForXmlAttribute`.
pub fn encode_for_xml_attribute(original: &str, add_zero_width_spaces: bool) -> String {
    let mut out = String::with_capacity(original.len());
    for ch in original.chars() {
        match ch {
            '\'' => out.push_str("&apos;"),
            '"' => out.push_str("&quot;"),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\u{0005}' => out.push_str("..."),
            '\u{0012}' => out.push_str("&apos;"),
            '\u{0013}' | '\u{0014}' => out.push_str("&quot;"),
            '\u{0016}' | '\u{0017}' => out.push('-'),
            '\u{0019}' => out.push_str("tm"),
            other => {
                let code = other as u32;
                if code < 0x20 && other != '\t' && other != '\n' && other != '\r' {
                    continue;
                }
                if code > 0x7F {
                    out.push_str("&#");
                    out.push_str(&code.to_string());
                    out.push(';');
                } else {
                    if add_zero_width_spaces {
                        out.push_str("&#8203;");
                    }
                    out.push(other);
                }
            }
        }
    }
    out
}

/// True when `URLDecoder` would leave the text unchanged: letters, digits,
/// `._-*+`, and well-formed `%HH` escapes.
fn is_url_decoder_safe(text: &str) -> bool {
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch.is_alphanumeric() || matches!(ch, '.' | '_' | '-' | '*' | '+') {
            continue;
        }
        if ch == '%' && chars.next().is_some_and(is_hex) && chars.next().is_some_and(is_hex) {
            continue;
        }
        return false;
    }
    true
}

/// [`url_encode`] when the text is not already decoder-safe: for text that may be encoded already, never for a value put
/// in a URL, where a `+` or a `%41` of the value would be read back as something else.
pub fn url_encode_if_needed(text: &str) -> String {
    if is_url_decoder_safe(text) {
        return text.to_string();
    }
    url_encode(text)
}

/// `URLEncoder.encode`: a name or a value of a query string. Space is `+`.
#[must_use]
pub fn url_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => out.push(*byte as char),
            b' ' => out.push('+'),
            _ => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(HEX[(byte >> 4) as usize] as char);
                out.push(HEX[(byte & 0x0F) as usize] as char);
            }
        }
    }
    out
}

fn is_hex(ch: char) -> bool {
    ch.is_ascii_hexdigit()
}

/// `camelCaseToPretty`. A part equal to `id` in any case becomes `ID`.
pub fn camel_case_to_pretty(camel: &str) -> String {
    if camel.is_empty() {
        return String::new();
    }
    let mut raw_parts = Vec::new();
    let mut current = String::new();
    for (index, ch) in camel.chars().enumerate() {
        if index > 0
            && (ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '.' || ch == '#')
            && !current.is_empty()
        {
            raw_parts.push(std::mem::take(&mut current));
        }
        current.push(ch);
    }
    if !current.is_empty() {
        raw_parts.push(current);
    }
    let mut pretty = String::new();
    let mut last: Option<String> = None;
    for part in raw_parts {
        let mut part = match part.chars().next() {
            Some('.' | '#') => part.chars().skip(1).collect(),
            _ => part,
        };
        if part.is_empty() {
            continue;
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next().filter(|first| first.is_lowercase()) {
            part = format!("{}{}", first.to_ascii_uppercase(), chars.as_str());
        }
        if part.eq_ignore_ascii_case("id") {
            part = "ID".to_string();
        }
        if last.as_ref().is_some_and(|prev| prev == &part) {
            continue;
        }
        last = Some(part.clone());
        if !pretty.is_empty() {
            pretty.push(' ');
        }
        pretty.push_str(&part);
    }
    pretty
}

/// `prettyToCamelCase`. Characters that are not letters or digits start a new word.
pub fn pretty_to_camel_case(pretty: &str, first_upper: bool) -> String {
    let mut out = String::new();
    let mut upper_next = first_upper;
    for ch in pretty.chars() {
        if ch.is_alphanumeric() {
            if upper_next {
                out.extend(ch.to_uppercase());
            } else {
                out.extend(ch.to_lowercase());
            }
            upper_next = false;
        } else {
            upper_next = true;
        }
    }
    out
}

/// Whether a url is a path on this server: one leading `/`, and no backslash, whitespace or control character anywhere
/// (a browser reads `/\host` and `/<tab>/host` as another host).
#[must_use]
pub fn local_path(url: &str) -> bool {
    url.starts_with('/')
        && !url.starts_with("//")
        && !url.chars().any(|c| c == '\\' || c.is_whitespace() || c.is_control())
}

/// A component's name as the class part of its files' names, as the component template names them: `my-site` as
/// `MySite`, `acme_site` as `AcmeSite` (each part's first letter upper case, the rest as written).
#[must_use]
pub fn component_class_name(name: &str) -> String {
    name.split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_ascii_uppercase().to_string() + chars.as_str()
            })
        })
        .collect()
}

/// Drop a leading UTF-8 BOM and decode. Invalid sequences become U+FFFD,
/// which is what `new String(bytes, "UTF-8")` does.
pub fn to_string_clean_bom(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

/// A CSV cell's text that a spreadsheet will not run as a formula: text that starts with a tab, a CR or a NUL, or whose first
/// character after leading white space is `=`, `+`, `-` or `@` and that is not a plain number such as `-12.50` or
/// `+1,234`, gets a leading apostrophe (CSV injection). The one rule of every CSV made for a person to open: the screen
/// csv render mode's `$csv` (`ScreenCsv.js`), the report exports, the data grid; a CSV that is a data format to load
/// back (the entity writers) keeps its text as it is.
pub fn csv_formula_guarded(text: &str) -> std::borrow::Cow<'_, str> {
    let lead = text.trim_start();
    let plain_number = || {
        let rest = lead.strip_prefix(['+', '-']).unwrap_or(lead);
        let (whole, last) = rest.split_once('.').unwrap_or(("", rest));
        let decimal = rest.contains('.');
        whole.bytes().all(|byte| byte.is_ascii_digit() || byte == b',')
            && last
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (byte == b',' && !decimal))
            && last.ends_with(|ch: char| ch.is_ascii_digit())
    };
    if text.starts_with(['\t', '\r', '\0']) || (lead.starts_with(['=', '+', '-', '@']) && !plain_number()) {
        std::borrow::Cow::Owned(format!("'{text}"))
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

/// Whether `word` (letters, digits and `-_.`) has the shape of a known kind of key or token: an API key of a model's or a
/// payment provider, a GitHub, GitLab or Slack token, an AWS access key id, a JWT, or with `after_bearer` any word of
/// sixteen characters or more. By its shape alone: what the log of model calls leaves out, and what the HEMP check warns
/// of in a deployment plan.
#[must_use]
pub fn token_shaped(word: &str, after_bearer: bool) -> bool {
    let long = |min: usize| word.len() >= min;
    (after_bearer && long(16))
        || (word.starts_with("sk-") && long(20))
        || (word.starts_with("sk_live_") && long(20))
        || [
            "ghp_",
            "gho_",
            "ghs_",
            "ghu_",
            "github_pat_",
            "xoxb-",
            "xoxp-",
            "xoxa-",
            "glpat-",
        ]
        .iter()
        .any(|prefix| word.starts_with(prefix) && long(prefix.len() + 12))
        || (word.len() == 20
            && word.starts_with("AKIA")
            && word.chars().all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit()))
        || (word.starts_with("eyJ") && word.matches('.').count() == 2 && long(30))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_csv_formula_is_guarded_and_a_plain_number_is_not() {
        for (text, guarded) in [
            ("=HYPERLINK(\"http://x\")", "'=HYPERLINK(\"http://x\")"),
            ("+A1", "'+A1"),
            ("@SUM(A1)", "'@SUM(A1)"),
            ("-cmd", "'-cmd"),
            ("\t=1", "'\t=1"),
            ("\0=1", "'\0=1"),
            ("-", "'-"),
            (" =1+1", "' =1+1"),
            ("\n@SUM(A1)", "'\n@SUM(A1)"),
            ("-1.", "'-1."),
            ("-12.50", "-12.50"),
            ("+1", "+1"),
            ("-1,234.50", "-1,234.50"),
            ("-.5", "-.5"),
            ("plain", "plain"),
            ("", ""),
        ] {
            assert_eq!(csv_formula_guarded(text), guarded, "{text:?}");
        }
    }

    #[test]
    fn url_decoder_safe_needs_whole_escapes() {
        assert!(is_url_decoder_safe("a%2Fb.c_d-e*f+g"));
        assert!(is_url_decoder_safe("é"));
        assert!(!is_url_decoder_safe("a%2"));
        assert!(!is_url_decoder_safe("%"));
        assert!(!is_url_decoder_safe("%zz"));
        assert!(!is_url_decoder_safe("a b"));
        assert_eq!(url_encode_if_needed("a%2Fb"), "a%2Fb");
        assert_eq!(url_encode_if_needed("a b%2"), "a+b%252");
    }

    #[test]
    fn xml_attribute_encoding_and_decoding() {
        assert_eq!(
            encode_for_xml_attribute(r#"a&b<c>"d'e"#, false),
            "a&amp;b&lt;c&gt;&quot;d&apos;e"
        );
        assert_eq!(encode_for_xml_attribute("\u{0005}\u{0001}A", false), "...A");
        assert_eq!(encode_for_xml_attribute("é", false), "&#233;");
    }

    #[test]
    fn urls_paths_and_pretty_names() {
        assert_eq!(url_encode_if_needed("a b"), "a+b");
        assert_eq!(url_encode_if_needed("a-b_c.d*e"), "a-b_c.d*e");
        assert_eq!(url_encode_if_needed("%20"), "%20");
        assert_eq!(url_encode_if_needed("%2"), "%252");
        assert_eq!(url_encode("a+b%2F é&=#"), "a%2Bb%252F+%C3%A9%26%3D%23");
        assert_eq!(camel_case_to_pretty("orderId"), "Order ID");
        assert_eq!(camel_case_to_pretty("foo.bar"), "Foo Bar");
        // The browser copy in WebrootVue.qvt.js (qvt.StringUtilities) is checked against the same vectors.
        assert_eq!(camel_case_to_pretty("productStoreId"), "Product Store ID");
        assert_eq!(camel_case_to_pretty("toFieldNameAlias"), "To Field Name Alias");
        assert_eq!(camel_case_to_pretty("aaAa"), "Aa");
        assert_eq!(camel_case_to_pretty("item2Id"), "Item 2 ID");
        assert_eq!(camel_case_to_pretty("#hash"), "Hash");
        assert_eq!(camel_case_to_pretty(""), "");
        assert_eq!(pretty_to_camel_case("Order ID", false), "orderId");
        assert_eq!(pretty_to_camel_case("order id", true), "OrderId");
    }

    #[test]
    fn clean_bom() {
        let bom = b"\xEF\xBB\xBFhi";
        assert_eq!(to_string_clean_bom(bom), "hi");
    }
}
