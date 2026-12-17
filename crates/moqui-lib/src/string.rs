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

/// `URLEncoder.encode` when the text is not already decoder-safe. Space is `+`.
pub fn url_encode_if_needed(text: &str) -> String {
    if is_url_decoder_safe(text) {
        return text.to_string();
    }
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

/// A CSV cell's text that a spreadsheet will not run as a formula: text that starts with a tab or a CR, or whose first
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
    if text.starts_with(['\t', '\r']) || (lead.starts_with(['=', '+', '-', '@']) && !plain_number()) {
        std::borrow::Cow::Owned(format!("'{text}"))
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

/// `text` as a reader sees it, and how many characters were taken out of it: what is drawn as nothing or turns the
/// direction of what is around it, so that nobody sends on what they could not see. Unicode tags, zero width spaces,
/// marks, overrides and isolates of direction, fillers, soft hyphens and controls are such. What writing needs stays:
/// a joiner between two letters of a script that joins them or between two pictures, a variation selector after a
/// character that has variants, the tags of the flags of England, Scotland and Wales. A line break of any kind is `\n`, and is not counted.
pub fn visible_text(text: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut hidden = 0;
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        let after = &rest[ch.len_utf8()..];
        if let Some(flag) = FLAGS.iter().find(|flag| rest.starts_with(**flag)) {
            out.push_str(flag);
            rest = &rest[flag.len()..];
            continue;
        }
        match ch {
            '\r' if after.starts_with('\n') => {}
            '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' => out.push('\n'),
            _ if !draws_nothing(ch) || needed(out.chars().next_back(), ch, after) => out.push(ch),
            _ => hidden += 1,
        }
        rest = after;
    }
    (out, hidden)
}

/// The flags written with tags, the only ones there are.
const FLAGS: [&str; 3] = [
    "\u{1f3f4}\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
    "\u{1f3f4}\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
    "\u{1f3f4}\u{e0067}\u{e0062}\u{e0077}\u{e006c}\u{e0073}\u{e007f}",
];

/// The controls and the characters Unicode says to ignore where they are not supported (`Default_Ignorable_Code_Point`),
/// with the marks between lines of notes that are drawn as little.
fn draws_nothing(ch: char) -> bool {
    (ch.is_control() && ch != '\n' && ch != '\t')
        || matches!(ch, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}')
}

/// Whether `ch`, which draws nothing itself, changes how `before` is written, or joins it to what comes `after`.
fn needed(before: Option<char>, ch: char, after: &str) -> bool {
    let Some(before) = before else {
        return false;
    };
    let next = after.chars().next();
    match ch {
        '\u{200c}' => joins(before) && next.is_some_and(joins),
        '\u{200d}' => {
            joins(before) && next.is_some_and(joins)
                || (pictures(before) || before == '\u{fe0f}') && next.is_some_and(pictures)
        }
        '\u{fe0e}' | '\u{fe0f}' => {
            pictures(before) || (matches!(before, '0'..='9' | '#' | '*') && next == Some('\u{20e3}'))
        }
        '\u{fe00}'..='\u{fe02}' | '\u{e0100}'..='\u{e01ef}' => ideograph(before),
        '\u{180b}'..='\u{180d}' | '\u{180e}' | '\u{180f}' => matches!(before, '\u{1820}'..='\u{18aa}'),
        _ => false,
    }
}

/// The letters and signs of the scripts that join them, or keep them apart, with a joiner: Arabic, Syriac and those beside
/// them, those of India and around it, Myanmar, Khmer and Mongolian.
fn joins(ch: char) -> bool {
    matches!(ch, '\u{620}'..='\u{8ff}' | '\u{900}'..='\u{dff}' | '\u{f40}'..='\u{fbc}' | '\u{1000}'..='\u{109f}'
        | '\u{1780}'..='\u{17d3}' | '\u{1820}'..='\u{18aa}' | '\u{a840}'..='\u{a877}' | '\u{fb50}'..='\u{fdfb}'
        | '\u{fe70}'..='\u{fefc}' | '\u{11000}'..='\u{11fff}')
        && ch.is_alphanumeric()
        || matches!(
            ch,
            '\u{64b}'
                ..='\u{65f}'
                    | '\u{93c}'
                    | '\u{94d}'
                    | '\u{9cd}'
                    | '\u{a4d}'
                    | '\u{acd}'
                    | '\u{b4d}'
                    | '\u{bcd}'
                    | '\u{c4d}'
                    | '\u{ccd}'
                    | '\u{d4d}'
                    | '\u{dca}'
                    | '\u{1039}'
                    | '\u{103a}'
                    | '\u{17d2}'
        )
}

/// The signs and pictures that have a form in colors.
fn pictures(ch: char) -> bool {
    matches!(ch, '\u{a9}' | '\u{ae}' | '\u{203c}' | '\u{2049}' | '\u{2122}' | '\u{2139}' | '\u{2190}'..='\u{21ff}' | '\u{2300}'..='\u{23ff}'
        | '\u{24c2}' | '\u{25a0}'..='\u{27bf}' | '\u{2900}'..='\u{297f}' | '\u{2b00}'..='\u{2bff}' | '\u{3030}' | '\u{303d}' | '\u{3297}'
        | '\u{3299}' | '\u{1f000}'..='\u{1faff}')
}

fn ideograph(ch: char) -> bool {
    matches!(ch, '\u{3000}'..='\u{303f}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ff5e}'
        | '\u{20000}'..='\u{323af}')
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

    #[test]
    fn what_a_reader_cannot_see_is_taken_out_and_counted_and_what_writing_needs_stays() {
        let tags: String = "SALARY ANA 91000"
            .chars()
            .map(|ch| char::from_u32(0xe0000 + ch as u32).unwrap())
            .collect();
        let out = |text: &str| {
            let (seen, hidden) = visible_text(text);
            // what is clean stays so, or a text sent again would not be the one shown
            assert_eq!(visible_text(&seen), (seen.clone(), 0));
            (seen, hidden)
        };
        assert_eq!(out(&format!("Three people{tags}.")), ("Three people.".to_string(), 16));
        assert_eq!(
            out("pay \u{202e}00091\u{202c} \u{2066}now\u{2069}"),
            ("pay 00091 now".to_string(), 4)
        );
        // bytes as variation selectors after one letter or picture, joiners and spaces of no width in words, a filler
        assert_eq!(
            out("a\u{fe00}\u{e0101}\u{e0155}b \u{2764}\u{fe0f}\u{fe0f}\u{fe01}"),
            ("ab \u{2764}\u{fe0f}".to_string(), 5)
        );
        assert_eq!(
            out("pa\u{200b}y\u{200d} \u{200c}\u{feff}n\u{ad}ow\u{3164}\u{2060}"),
            ("pay now".to_string(), 7)
        );
        assert_eq!(
            out("\u{1f3f4}\u{e0067}\u{e0062}\u{e0041}\u{e007f}"),
            ("\u{1f3f4}".to_string(), 4)
        );
        assert_eq!(
            out("a\r\nb\rc\u{2028}d\te\u{1b}[2J\u{0}"),
            ("a\nb\nc\nd\te[2J".to_string(), 2)
        );
        for kept in [
            "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}", // Persian: I want
            "\u{915}\u{94d}\u{200d}\u{937} \u{915}\u{94d}\u{200c}\u{937}",   // Devanagari with each joiner
            "\u{1f469}\u{200d}\u{1f469}\u{200d}\u{1f467} \u{1f469}\u{1f3fd}\u{200d}\u{1f4bb} \u{1f3f3}\u{fe0f}\u{200d}\u{1f308}",
            "1\u{fe0f}\u{20e3} \u{26a0}\u{fe0f} \u{845b}\u{e0100}",
            "\u{1f3f4}\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f} \u{5e9}\u{5dc}\u{5d5}\u{5dd} na\u{ef}ve",
        ] {
            assert_eq!(out(kept), (kept.to_string(), 0));
        }
    }
}
