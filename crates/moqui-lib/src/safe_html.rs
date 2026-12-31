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

//! HTML cleaned to the safe set: what an `allow-html="safe"` service parameter takes (`moqui_core::service`), and what
//! the desktop and mobile client's offline Compose quotes (`moqui_client::offline`), so both clean alike. Markdown's raw
//! HTML cleaned the same way ([`clean_markdown`]), for a wiki page of a space that does not allow any HTML.
//!
//! A text whose tree would take far more than its length is not parsed: it comes back as text ([`crate::html_bounds`]).

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashSet;
use std::sync::OnceLock;

use html5ever::tokenizer::{BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag};

/// `text` cleaned to the safe set: tags and attributes not on the list removed, script and style content gone with
/// its element, and links without unsafe URLs. Images of any `http` or `https` address stay: public pages, a shop's
/// descriptions, a theme and outgoing mail show them as written. App text read by signed-in users is [`clean_app`].
pub fn clean(text: &str) -> String {
    clean_with(cleaner(), text)
}

/// `html` within the bounds of a parser: a tag of too many attributes written as text, and the whole of it when its tree
/// would be too large.
fn parsed_text(html: &str) -> Cow<'_, str> {
    let html = crate::html_bounds::bounded(html);
    if crate::html_bounds::builds(&html) {
        html
    } else {
        Cow::Owned(html.replace('<', "&lt;"))
    }
}

fn clean_with(cleaner: &ammonia::Builder<'_>, html: &str) -> String {
    cleaner.clean(&parsed_text(html)).to_string()
}

/// `text` cleaned to the safe set for app text read by signed-in users (a note, a comment, a review, a chat-like
/// message): as [`clean`], and an image keeps its `src` only when it is a path of this server ([`own_image_src`]). An
/// outside image would tell its host each reader's address and when they read (plans/archive/Security-Review-Medium.md
/// SEC-CLI-82). What an `allow-html="app"` service parameter takes.
pub fn clean_app(text: &str) -> String {
    clean_with(app_cleaner(), text)
}

/// How many times [`clean_markdown`] cleans before it writes the raw HTML left as text: removing a tag joins the text
/// around it, which may make a new one (`<scr<!-- -->ipt>`), so it cleans again until nothing changes.
const MARKDOWN_PASSES: usize = 6;

/// Markdown `source` with the raw HTML the safe set would change cleaned to it, as [`clean`] cleans HTML
/// (plans/archive/Security-Review.md SEC-SCR-81). A source whose rendered HTML holds nothing the safe set takes out comes back
/// as it was, so a `<details>` block, a table, a link or `<b>` is kept as written; otherwise each piece of raw HTML
/// that holds something it takes out (a block whole, an inline tag in the context it needs, a table cell's in a
/// table) is cleaned, until the HTML holds nothing more and no piece ends in a tag or a comment, which what the page has
/// after it would end. Where the pieces do not show what the whole holds, and for raw HTML still changing after a few
/// passes, they are written as text (`&lt;`). The links the markdown itself makes are the renderer's
/// (`markdown::to_html_mapped`). A wiki page is cleaned again when it is rendered (`WikiServices.render#WikiPage`), but in
/// a space with allowAnyHtml: there this alone keeps the viewers of an imported or captured text safe.
pub fn clean_markdown(source: &str) -> String {
    // what is written after a piece that ends in a tag or a comment would end it, and be more of the tag
    let ended = |piece: &Piece<'_>| {
        if ends(&piece.html) {
            piece.raw.to_string()
        } else {
            as_text(piece.raw)
        }
    };
    let is_safe = |text: &str| markdown_edits(text, ended).is_none() && !holds_unsafe(&with_plain_marks(text));
    let mut text = source.to_string();
    for _ in 0..MARKDOWN_PASSES {
        if is_safe(&text) {
            return text;
        }
        // in a quote the lines of the piece have marks, whose `>` ends a tag that goes on in the HTML
        let as_rendered = |piece: &Piece<'_>| {
            if holds_unsafe(&piece.html) {
                as_text(piece.raw)
            } else {
                piece.raw.to_string()
            }
        };
        let next = markdown_edits(&text, |piece| clean_raw_html(piece.raw, piece.inline))
            .or_else(|| markdown_edits(&text, ended))
            .or_else(|| markdown_edits(&text, as_rendered));
        match next {
            Some(next) => text = next,
            None => break,
        }
    }
    if is_safe(&text) {
        return text;
    }
    if let Some(next) = markdown_edits(&text, |piece| as_text(piece.raw)) {
        text = next;
    }
    // text that was raw HTML may begin or end a block of code, and so make raw HTML of what was code
    if is_safe(&text) {
        text
    } else {
        as_text(&text)
    }
}

/// The raw HTML of `source` with the elements the markdown makes around it, and nothing else that is in them: text,
/// addresses, the name of a language and the side a column is on are written by the renderer as such, and some are not in
/// the safe set.
fn with_plain_marks(source: &str) -> String {
    let parser = Parser::new_ext(source, Options::ENABLE_TABLES).map(|event| match event {
        Event::Text(_) => Event::Text("a".into()),
        Event::Code(_) => Event::Code("a".into()),
        Event::Start(Tag::CodeBlock(_)) => Event::Start(Tag::CodeBlock(CodeBlockKind::Indented)),
        Event::Start(Tag::Table(columns)) => Event::Start(Tag::Table(vec![Alignment::None; columns.len()])),
        Event::Start(Tag::Link { link_type, .. }) => Event::Start(Tag::Link {
            link_type,
            dest_url: "#".into(),
            title: "".into(),
            id: "".into(),
        }),
        Event::Start(Tag::Image { link_type, .. }) => Event::Start(Tag::Image {
            link_type,
            dest_url: "#".into(),
            title: "".into(),
            id: "".into(),
        }),
        event => event,
    });
    let mut out = String::new();
    pulldown_cmark::html::push_html(&mut out, parser);
    out
}

/// Raw HTML as the text it is written with.
fn as_text(raw: &str) -> String {
    raw.replace('<', "&lt;")
}

/// Whether `raw` ends outside of a tag, a quoted value and a comment: a tag written after it is read as one.
fn ends(raw: &str) -> bool {
    struct Last(Cell<bool>);
    impl TokenSink for Last {
        type Handle = ();
        fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
            match token {
                Token::TagToken(tag) => self.0.set(&*tag.name == "hr" && tag.attrs.is_empty()),
                Token::EOFToken | Token::ParseError(_) => {}
                _ => self.0.set(false),
            }
            TokenSinkResult::Continue
        }
    }
    let input = BufferQueue::default();
    input.push_back(raw.into());
    input.push_back("<hr>".into());
    let tokenizer = Tokenizer::new(Last(Cell::new(false)), TokenizerOpts::default());
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    tokenizer.sink.0.get()
}

/// Whether `html` holds something the safe set takes out: it cleans to other HTML than a cleaner that keeps every
/// tag, attribute and URL scheme in it, which writes the same HTML ammonia's parser and serializer make. A tag name
/// longer than any there is counts as such a thing ([`tag_names`]), and so does a tag both cleaners lose
/// ([`has_lost_tag`]) and a text that takes too long to write ([`writes`]).
pub fn holds_unsafe(html: &str) -> bool {
    if !writes(html) {
        return true;
    }
    match parsed_text(html) {
        Cow::Owned(_) => true,
        Cow::Borrowed(html) if has_lost_tag(html) => true,
        Cow::Borrowed(html) => keep_all(html).is_none_or(|kept| cleaner().clean(html).to_string() != kept),
    }
}

/// Whether `html` has a tag with an event handler, or one that is not on the safe set's list. Most show in what the two
/// cleaners of [`holds_unsafe`] write, but some are lost in both: a `<body>`, whose attributes a browser gives to the page's
/// own, and an element such as `<mtext>` outside of its `<math>`, with all that is in it, which a browser makes an unknown
/// element. The tags of a page around its text do nothing without attributes, and stay.
fn has_lost_tag(html: &str) -> bool {
    static TAGS: OnceLock<HashSet<&'static str>> = OnceLock::new();
    struct Lost(Cell<bool>);
    impl TokenSink for Lost {
        type Handle = ();
        fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
            if let Token::TagToken(tag) = token {
                let is_kept = if matches!(&*tag.name, "html" | "head" | "body") {
                    tag.attrs.is_empty()
                } else {
                    TAGS.get_or_init(|| cleaner().clone_tags()).contains(&*tag.name)
                        && !tag.attrs.iter().any(|attr| attr.name.local.starts_with("on"))
                };
                if tag.kind == TagKind::StartTag && !is_kept {
                    self.0.set(true);
                }
            }
            TokenSinkResult::Continue
        }
    }
    let input = BufferQueue::default();
    input.push_back(html.into());
    let tokenizer = Tokenizer::new(Lost(Cell::new(false)), TokenizerOpts::default());
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    tokenizer.sink.0.get()
}

/// How far html5ever's serializer may search in one text, in bytes: about a third of a second.
const MAX_SEARCHED: u64 = 20_000_000_000;

/// Whether cleaned `html` is written in good time. For each `&`, and each character that may be a no-break space, the
/// serializer looks for the next `<` or `>` of the same text, to its end when it has none: seconds for a megabyte of `&`.
fn writes(html: &str) -> bool {
    let bytes = html.as_bytes();
    // of the text since the last `<` or `>`: how many of those characters, and the sum of where they are
    let (mut searched, mut count, mut places) = (0u64, 0u64, 0u64);
    for (at, byte) in bytes.iter().enumerate() {
        let place = at as u64; // 64 bits on a 32-bit phone too, where the products would not fit
        match byte {
            b'&' if !bytes[at..].starts_with(b"&lt;") && !bytes[at..].starts_with(b"&gt;") => {
                count += 1;
                places += place;
            }
            0xC2 => {
                count += 1;
                places += place;
            }
            b'<' | b'>' | b'&' => {
                searched = searched.saturating_add(count * place - places);
                (count, places) = (0, 0);
            }
            _ => {}
        }
    }
    searched.saturating_add(count * bytes.len() as u64 - places) <= MAX_SEARCHED
}

/// `html` through a cleaner that keeps every tag of it, every attribute and every URL scheme it names (also through
/// a character reference), with the safe set's link `rel` and comments taken out, so it differs from [`clean`] only by
/// what the safe set takes out. None with a name in it that is too long.
fn keep_all(html: &str) -> Option<String> {
    let mut tags = tag_names(html)?;
    // the parser adds these where a table needs them
    tags.extend(["tbody".to_string(), "colgroup".to_string()]);
    let schemes = url_schemes(html);
    const PREFIXES: &str = "!#$%&()*+,-.0123456789:;<?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~";
    let prefixes: HashSet<&str> = PREFIXES
        .char_indices()
        .map(|(at, ch)| &PREFIXES[at..at + ch.len_utf8()])
        .collect();
    let mut builder = ammonia::Builder::empty();
    builder
        .tags(tags.iter().map(String::as_str).collect())
        .clean_content_tags(HashSet::new())
        .generic_attribute_prefixes(prefixes)
        .url_schemes(schemes.iter().map(String::as_str).collect())
        .url_relative(ammonia::UrlRelative::PassThrough)
        // the safe set's, once also where the link has one, as in a text cleaned before
        .link_rel(None)
        .set_tag_attribute_value("a", "rel", "noopener noreferrer")
        .strip_comments(true);
    Some(builder.clean(html).to_string())
}

/// The longest name of a tag that is looked at, in characters; HTML's own have ten, and a custom element's a few dozen.
const MAX_TAG_NAME: usize = 100;

/// The element names of the tags in `html`, lower case: each `<` or `</` with a letter after it, to the next
/// space, `/` or `>`, as the HTML tokenizer reads a tag name: only ASCII white space ends one, and a NUL in it becomes
/// U+FFFD. None when one is longer than [`MAX_TAG_NAME`]: in a text of `<a<a<a` each `<` begins a name that goes to the
/// end.
fn tag_names(html: &str) -> Option<HashSet<String>> {
    let mut names = HashSet::new();
    for (at, _) in html.match_indices('<') {
        let rest = &html[at + 1..];
        let rest = rest.strip_prefix('/').unwrap_or(rest);
        if !rest.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
            continue;
        }
        let mut chars = rest.char_indices().take(MAX_TAG_NAME + 1);
        let end = match chars.find(|(_, ch)| matches!(ch, '\t' | '\n' | '\x0c' | '\r' | ' ' | '/' | '>')) {
            Some((end, _)) => end,
            None if rest.chars().nth(MAX_TAG_NAME).is_some() => return None,
            None => rest.len(),
        };
        names.insert(rest[..end].to_ascii_lowercase().replace('\0', "\u{fffd}"));
    }
    Some(names)
}

/// Every word before a `:` in `html`, lower case, also with character references and the tabs and line ends a
/// browser takes out of a URL first, so each scheme a URL of it may have is there.
fn url_schemes(html: &str) -> HashSet<String> {
    let decoded = decode_references(html).replace(['\t', '\n', '\r'], "");
    let mut schemes = HashSet::new();
    for text in [html, decoded.as_str()] {
        let bytes = text.as_bytes();
        for (at, _) in text.match_indices(':') {
            let start = bytes[..at]
                .iter()
                .rposition(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-')))
                .map_or(0, |i| i + 1);
            if let Some(word) = text.get(start..at).filter(|word| !word.is_empty()) {
                schemes.insert(word.to_ascii_lowercase());
            }
        }
    }
    schemes
}

/// `text` with numeric character references (`&#58;`, `&#x3a;`) and `&colon;`, `&Tab;` and `&NewLine;` decoded, as the
/// HTML tokenizer does: a number has any count of digits, and needs no `;` after it.
fn decode_references(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let named = [("colon;", ':'), ("Tab;", '\t'), ("NewLine;", '\n')]
            .into_iter()
            .find_map(|(name, ch)| Some((ch, rest.strip_prefix(name)?)));
        match named.or_else(|| numeric_reference(rest)) {
            Some((ch, after)) => {
                out.push(ch);
                rest = after;
            }
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    out
}

/// The character of a numeric reference whose `&` is before `text`, and what follows it.
fn numeric_reference(text: &str) -> Option<(char, &str)> {
    let digits = text.strip_prefix('#')?;
    let (digits, radix) = digits
        .strip_prefix(['x', 'X'])
        .map_or((digits, 10), |digits| (digits, 16));
    let after = digits.trim_start_matches(|ch: char| ch.is_digit(radix));
    let number = &digits[..digits.len() - after.len()];
    if number.is_empty() {
        return None;
    }
    // one too large for a character is one the tokenizer replaces
    let ch = u32::from_str_radix(number, radix).ok().and_then(char::from_u32);
    Some((
        ch.unwrap_or(char::REPLACEMENT_CHARACTER),
        after.strip_prefix(';').unwrap_or(after),
    ))
}

/// Raw HTML of a markdown text: a block whole, or an inline tag.
struct Piece<'a> {
    /// As the source has it, with the marks of a quote or the indent of a list on its further lines.
    raw: &'a str,
    /// As it is rendered.
    html: String,
    inline: bool,
}

/// `source` with each raw HTML range replaced by `edit(piece)`, or None when no replacement changes anything.
fn markdown_edits(source: &str, edit: impl Fn(&Piece<'_>) -> String) -> Option<String> {
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    let mut events = Parser::new_ext(source, Options::ENABLE_TABLES).into_offset_iter();
    while let Some((event, range)) = events.next() {
        let (html, inline) = match event {
            Event::Start(Tag::HtmlBlock) => {
                let mut html = String::new();
                for (event, _) in events.by_ref().take_while(|(event, _)| !matches!(event, Event::End(_))) {
                    if let Event::Html(line) | Event::Text(line) = event {
                        html.push_str(&line);
                    }
                }
                (html, false)
            }
            Event::Html(html) | Event::InlineHtml(html) => (html.to_string(), true),
            _ => continue,
        };
        let Some(raw) = source.get(range.clone()) else {
            continue;
        };
        let mut cleaned = edit(&Piece { raw, html, inline });
        if !inline {
            // the block keeps its line end, so the markdown after it starts its own line
            if raw.ends_with('\n') && !cleaned.ends_with('\n') {
                cleaned.push('\n');
            }
        }
        if cleaned != raw {
            edits.push((range, cleaned));
        }
    }
    if edits.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(source.len());
    let mut at = 0;
    for (range, cleaned) in edits {
        out.push_str(source.get(at..range.start)?);
        out.push_str(&cleaned);
        at = range.end;
    }
    out.push_str(source.get(at..)?);
    Some(out)
}

/// The table elements a tag of that name needs around it to be parsed at all, as opening and closing text.
fn table_context(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "td" | "th" => Some(("<table><tbody><tr>", "</tr></tbody></table>")),
        "tr" => Some(("<table><tbody>", "</tbody></table>")),
        "tbody" | "thead" | "tfoot" | "caption" | "colgroup" | "col" => Some(("<table>", "</table>")),
        _ => None,
    }
}

/// One piece of raw HTML, kept as written when it holds nothing the safe set takes out (in the table context a table
/// part needs), else cleaned: a block as HTML; an inline comment or declaration taken out, a closing tag kept when its
/// element is on the list, an opening tag cleaned without the end tag the cleaner adds. One that takes too long to write
/// ([`writes`]) becomes text.
fn clean_raw_html(raw: &str, inline: bool) -> String {
    if !writes(raw) {
        return as_text(raw);
    }
    let element = |text: &str| -> String {
        text.chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '-')
            .collect::<String>()
            .to_ascii_lowercase()
    };
    let first = raw
        .strip_prefix('<')
        .map(|rest| element(rest.strip_prefix('/').unwrap_or(rest)))
        .unwrap_or_default();
    let (open, close) = table_context(&first).unwrap_or(("", ""));
    if !holds_unsafe(&format!("{open}{raw}{close}")) {
        return raw.to_string();
    }
    if !inline {
        return clean(raw);
    }
    if raw.starts_with("<!") || raw.starts_with("<?") {
        return String::new();
    }
    // the element cleaned alone (in its table context) keeps its start tag
    let allowed = |name: &str| {
        let (open, close) = table_context(name).unwrap_or(("", ""));
        !name.is_empty() && clean(&format!("{open}<{name}></{name}>{close}")).contains(&format!("</{name}>"))
    };
    if raw.starts_with("</") {
        return if allowed(&first) {
            format!("</{first}>")
        } else {
            String::new()
        };
    }
    let cleaned = clean(&format!("{open}{raw}{close}"));
    let inner = cleaned
        .strip_prefix(open)
        .and_then(|rest| rest.strip_suffix(close))
        .unwrap_or(if open.is_empty() { cleaned.as_str() } else { "" });
    match inner.strip_suffix(&format!("</{first}>")) {
        Some(start) if !first.is_empty() => start.to_string(),
        _ => inner.to_string(),
    }
}

/// The cleaner. ammonia's defaults are a maintained, conservative allow-list, so there is no
/// list of our own to keep up to date, with three additions on a `span`: `data-mention-id` (a person,
/// `<span data-mention-id="john.doe">@John Doe</span>`), and `data-record-entity` with `data-record-id`
/// (a record, `<span data-record-entity="moqui.test.Order" data-record-id="100050">#SO100050</span>`).
/// A record span is not a mention. The values are only ever text: ammonia escapes them. Tables (`table`,
/// `thead`, `tbody`, `tr`, `th`, `td`, with `colspan` and `rowspan`) are in ammonia's defaults. A `class` on `code`,
/// `pre` and `span` keeps only a code block's language and highlighting names (`language-js`, `lang-rust`, `hljs`,
/// `hljs-keyword`, [`code_class`]), what markdown writes for a fenced block, so a wiki page keeps them when it is
/// cleaned; any other class (a layout class of the page's own CSS) is taken out, and `style` and `id` stay out.
fn cleaner() -> &'static ammonia::Builder<'static> {
    static CLEANER: OnceLock<ammonia::Builder<'static>> = OnceLock::new();
    CLEANER.get_or_init(|| safe_builder(false))
}

fn app_cleaner() -> &'static ammonia::Builder<'static> {
    static CLEANER: OnceLock<ammonia::Builder<'static>> = OnceLock::new();
    CLEANER.get_or_init(|| safe_builder(true))
}

/// The safe set's builder; with `own_images` an image keeps only a `src` of this server ([`clean_app`]).
fn safe_builder(own_images: bool) -> ammonia::Builder<'static> {
    let mut builder = ammonia::Builder::default();
    builder.add_tag_attributes("span", &["data-mention-id", "data-record-entity", "data-record-id"]);
    for tag in ["code", "pre", "span"] {
        builder.add_tag_attributes(tag, &["class"]);
    }
    builder.attribute_filter(move |element, attribute, value| {
        if own_images && element == "img" && attribute == "src" {
            return own_image_src(value).then(|| value.into());
        }
        if attribute != "class" {
            return Some(value.into());
        }
        let kept: Vec<&str> = value.split_ascii_whitespace().filter(|name| code_class(name)).collect();
        (!kept.is_empty()).then(|| kept.join(" ").into())
    });
    builder
}

/// Whether an image `src` of [`clean_app`] is this server's: a path with no scheme or host (`/apps/...`,
/// `/richTextImage/1`, `a.png`), never `https://`, `//host` or a backslash. A browser's URL parser takes tabs and line
/// ends out anywhere and spaces and C0 controls off both ends before it reads a URL, so `/\t/evil.example/x.png` would be
/// another host's: a `src` with any control or white space character is refused whole (plans/archive/Security-Review-Medium.md
/// SEC-CLI-82). A path of this server is a same-origin GET, which a transition that writes refuses when the browser
/// loads it as an image (`moqui_core::web::loaded_as_subresource`).
fn own_image_src(src: &str) -> bool {
    if src.is_empty() || src.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return false;
    }
    let before_path = src.split(['/', '?', '#']).next().unwrap_or_default();
    !src.starts_with("//") && !src.contains('\\') && !before_path.contains(':')
}

/// Whether `name` is a code block's language or highlighting class: `language-` or `lang-` and a name of letters,
/// digits and `+#_.-`, or `hljs` and its token classes.
fn code_class(name: &str) -> bool {
    let language = name.strip_prefix("language-").or_else(|| name.strip_prefix("lang-"));
    if let Some(language) = language {
        return !language.is_empty()
            && language.len() <= 40
            && language
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+#_.-".contains(&b));
    }
    name == "hljs"
        || name.strip_prefix("hljs-").is_some_and(|token| {
            !token.is_empty()
                && token
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        })
}

/// `text` cleaned for a chat message (SEC-COM-02): the safe set, and an image only when its `src` is this server's own
/// rich-text image route (`/richTextImage/<id>`, what the composer's image upload answers). Any other image loses its
/// `src`, so a reader's browser fetches nothing from a host the sender names, which would tell the sender each reader's
/// address and when they read.
pub fn clean_chat(text: &str) -> String {
    clean_with(chat_cleaner(), text)
}

/// Whether `src` is an image path of this server that a chat message may show: `/richTextImage/` and an id of letters,
/// digits, `-` and `_`.
pub fn chat_image_src(src: &str) -> bool {
    src.strip_prefix("/richTextImage/")
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
}

fn chat_cleaner() -> &'static ammonia::Builder<'static> {
    static CLEANER: OnceLock<ammonia::Builder<'static>> = OnceLock::new();
    CLEANER.get_or_init(|| {
        let mut builder = ammonia::Builder::default();
        builder.add_tag_attributes("span", &["data-mention-id", "data-record-entity", "data-record-id"]);
        builder.attribute_filter(|element, attribute, value| {
            if element == "img" && attribute == "src" && !chat_image_src(value) {
                None
            } else {
                Some(value.into())
            }
        });
        builder
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_message_keeps_only_this_servers_images() {
        let own = r#"<p><img src="/richTextImage/100123" alt="chart"></p>"#;
        assert_eq!(clean_chat(own), own);
        for outside in [
            "https://host.example/x.png?u=1",
            "http://host.example/x.png",
            "//host.example/x.png",
            "/richTextImage/../apps/x",
            "/richTextImage/1?x=2",
            "/apps/report/export",
        ] {
            let cleaned = clean_chat(&format!(r#"<p>hi <img src="{outside}" alt="a"></p>"#));
            assert!(!cleaned.contains("src="), "{outside}: {cleaned}");
            assert!(cleaned.contains("hi"), "{cleaned}");
        }
        // mentions survive
        let mention = r#"<p><span data-mention-id="john.doe">@John</span></p>"#;
        assert_eq!(clean_chat(mention), mention);
    }

    /// SEC-CLI-82: app text keeps an image only from this server: an outside one, which would tell the writer who
    /// read the text and when, loses its `src`, also one a browser would read as another host's once it takes tabs,
    /// line ends and end controls out; a path of this server is kept (a transition that writes refuses it as an image,
    /// `moqui_core::web::loaded_as_subresource`). The public safe set keeps an outside image.
    #[test]
    fn app_text_keeps_only_this_servers_images() {
        for own in [
            "/richTextImage/100123",
            "/apps/wiki/attachment?name=a.png",
            "a.png",
            "Page/_attachments/b.png",
        ] {
            let html = format!(r#"<p><img src="{own}" alt="a"></p>"#);
            assert!(clean_app(&html).contains("src="), "{own}: {}", clean_app(&html));
        }
        for outside in [
            "https://host.example/x.png?u=1",
            "http://host.example/x.png",
            "//host.example/x.png",
            "HTTPS://host.example/x.png",
            "\\\\host.example\\x.png",
            "data:image/png;base64,AAAA",
            "/&#9;/evil.example/x.png",
            "/&#10;/evil.example/x.png",
            "&#1;//evil.example/x.png",
            " //evil.example/x.png",
            "&#0;https://evil.example/x.png",
        ] {
            let cleaned = clean_app(&format!(r#"<p>hi <img src="{outside}" alt="a"></p>"#));
            assert!(!cleaned.contains("src="), "{outside}: {cleaned}");
        }
        // public HTML (a shop's description, a theme, an outgoing mail) keeps an outside image
        assert!(clean(r#"<img src="https://host.example/x.png">"#).contains(r#"src="https://host.example/x.png""#));
    }

    /// A code block keeps its language and highlighting classes; any other class, a `style` and an `id` go.
    #[test]
    fn a_code_block_keeps_its_language_class_only() {
        assert_eq!(
            clean(r#"<pre><code class="language-rust">fn x()</code></pre>"#),
            r#"<pre><code class="language-rust">fn x()</code></pre>"#
        );
        assert_eq!(
            clean(r#"<span class="hljs-keyword fixed-full z-max">fn</span>"#),
            r#"<span class="hljs-keyword">fn</span>"#
        );
        assert_eq!(clean(r#"<span class="fixed-full">x</span>"#), "<span>x</span>");
        assert_eq!(
            clean(r#"<p class="language-js" id="a" style="position:fixed">x</p>"#),
            "<p>x</p>"
        );
        assert_eq!(
            clean(r#"<code class="language-x&quot;onclick">x</code>"#),
            "<code>x</code>"
        );
    }

    /// Markdown's raw HTML is cleaned and the markdown around it kept; one with none comes back as it was.
    #[test]
    fn markdown_raw_html_is_cleaned_and_the_markdown_kept() {
        let plain = "# Title\n\n> a < b && c\n\n```\n<script>kept in code</script>\n```\n\n- `<b>` [x](Page)\n";
        assert_eq!(clean_markdown(plain), plain);
        let source = "# Hi\n\n<script>alert(1)</script>\n\ntext <b onclick=\"x()\">bold</b> <img src=\"a.png\" onerror=\"x()\">\n";
        let cleaned = clean_markdown(source);
        assert!(cleaned.starts_with("# Hi\n\n"), "{cleaned}");
        assert!(
            !cleaned.contains("script") && !cleaned.contains("onclick") && !cleaned.contains("onerror"),
            "{cleaned}"
        );
        assert!(
            cleaned.contains("<b>bold</b>") && cleaned.contains(r#"<img src="a.png">"#),
            "{cleaned}"
        );
        // a tag made by joining the text around one taken out is cleaned too
        let joined = clean_markdown("x <scr<!-- -->ipt>alert(1)</script>\n");
        assert!(!joined.contains("<script"), "{joined}");
        let block = "<div onmouseover=\"x()\">\n<a href=\"javascript:x()\">a</a>\n</div>\n";
        let html = crate::markdown::to_html(&clean_markdown(block));
        assert!(!html.contains("onmouseover") && !html.contains("javascript"), "{html}");
        // a scheme written as a character reference is still a scheme
        let encoded = clean_markdown("x <a href=\"java&#115;cript:alert(1)\">a</a>\n");
        assert!(!encoded.contains("href"), "{encoded}");
    }

    /// What the cleaners compared do not show, and a browser runs: a name goes on over white space that is not ASCII, a
    /// reference needs no `;`, a tag left open at the end of a block goes on in the next one, the page's own `body` takes
    /// the attributes of one in the text, and `mtext` with no `math` around it is an element like any.
    #[test]
    fn what_a_browser_reads_in_markdown_is_what_is_cleaned() {
        for (source, cleaned) in [
            ("<div>\n<a\u{3000}b onclick=x()>a</a>\n</div>\n", "<div>\na\n</div>\n"),
            ("<div>\n<a\u{b}b onclick=x()>a</a>\n</div>\n", "<div>\na\n</div>\n"),
            ("<div>\n<a\0 onclick=x()>a</a>\n</div>\n", "<div>\na\n</div>\n"),
            ("a <body onclick=x()> b\n", "a  b\n"),
            ("<div>\n<HTML/onclick=x()>\n</div>\n", "<div>\n\n</div>\n"),
            ("a <mtext onclick=x()>b</mtext>\n", "a b</mtext>\n"),
            ("a <mtext><script>b</script></mtext>\n", "a b</script></mtext>\n"),
            ("<div>\n<a onclick=x()\n\nb\n", "&lt;div>\n&lt;a onclick=x()\n\nb\n"),
            (
                "<div>\n<a title='\n\nb ' onclick=x()\n",
                "&lt;div>\n&lt;a title='\n\nb ' onclick=x()\n",
            ),
            (
                "a <a href=\"javascript&#58x()\">b</a>\n",
                "a <a rel=\"noopener noreferrer\">b</a>\n",
            ),
            (
                "a <a href=\"java&#115cript:x()\">b</a>\n",
                "a <a rel=\"noopener noreferrer\">b</a>\n",
            ),
            (
                "a <a href=\"javascript&#x0000000000003a;x()\">b</a>\n",
                "a <a rel=\"noopener noreferrer\">b</a>\n",
            ),
        ] {
            assert_eq!(clean_markdown(source), cleaned, "{source:?}");
        }
        for kept in [
            "<html>\n<body>\n<p>x</p>\n</body>\n</html>\n",
            "x <a href=\"/a?b=1&#38;c&copy=2\">a</a>\n",
        ] {
            assert_eq!(clean_markdown(kept), kept);
        }
        assert_eq!(
            decode_references("a&#x3A;b&#058c&colon;&#;&#x;&amp;#58;&#99999999999;&"),
            "a:b:c:&#;&#x;&amp;#58;\u{fffd}&"
        );
    }

    /// A page has HTML after its text, which ends a tag the text leaves open; a quote's marks are in the source and not in the
    /// HTML; and raw HTML written as text may end a block of code, and so make raw HTML of what was code.
    #[test]
    fn what_the_whole_holds_and_no_piece_shows_is_cleaned() {
        for (source, cleaned) in [
            ("a\n\n<iframe src=//b ", "a\n\n&lt;iframe src=//b "),
            ("<div>\n<img src=b onerror=x() ", "&lt;div>\n&lt;img src=b onerror=x() "),
            (
                "<div>\n<a title=\"\n\n[b](/onclick=x()//)\n",
                "&lt;div>\n&lt;a title=\"\n\n[b](/onclick=x()//)\n",
            ),
            ("a\n\n<!-- b\n", "a\n\n&lt;!-- b\n"),
            ("> <div\n> onclick=x()>\n", "> &lt;div\n> onclick=x()>\n"),
            (
                "> a <b\n> onclick=x()>c</b>\n\n<i>d</i>\n",
                "> a &lt;b\n> onclick=x()>c</b>\n\n<i>d</i>\n",
            ),
        ] {
            assert_eq!(clean_markdown(source), cleaned, "{source:?}");
        }
        for turns in 1..12 {
            let source = "<form>\n```\n\n```\n\n".repeat(turns) + "```\n<img src=a onerror=x()>\n```\n";
            let cleaned = clean_markdown(&source);
            let html = crate::markdown::to_html(&cleaned);
            assert!(!holds_unsafe(&html), "{turns}: {html}");
            assert_eq!(clean_markdown(&cleaned), cleaned);
        }
        // what the markdown itself gives is the renderer's, and no reason to change the text
        for kept in [
            "```rust,ignore\na < b\n```\n\n![a](data:image/png;base64,AA) <b>c</b>\n\n|a|b|\n|:-:|-:|\n|<i>c</i>|d|\n",
            "a <a href=\"/b\" rel=\"noopener noreferrer\">c</a>\n",
            "> <p>\n> a <b\n> title=\"c\">d</b>\n",
        ] {
            assert_eq!(clean_markdown(kept), kept);
        }
    }

    /// The HTML the safe set keeps is kept as written: a block split by markdown, a table, a link (which the cleaner
    /// would give a `rel`), table cells inline, a line break.
    #[test]
    fn markdown_with_safe_html_comes_back_as_it_was() {
        for kept in [
            "<details>\n<summary>More</summary>\n\nSome *markdown* here.\n\n</details>\n",
            "A [link](https://x.example), <a href=\"https://x.example/p\">a raw one</a> and <b>bold</b> <i>text</i>.\n",
            "<table>\n<tr><th>a</th><td>b</td></tr>\n</table>\n",
            "| a | b |\n|---|---|\n| <b>1</b> | <code>2</code> |\n",
            "<table>\n<tr>\n<td>\n\n*cell markdown*\n\n</td>\n</tr>\n</table>\n",
            "one<br>\ntwo<br/>\n<!-- a note -->\n",
        ] {
            assert_eq!(clean_markdown(kept), kept);
        }
    }

    /// The work grows with the text and not with its square: each of these took from 10 seconds to many minutes.
    #[test]
    fn a_megabyte_made_to_be_slow_is_cleaned_in_good_time() {
        let million = "&".repeat(1_000_000);
        let started = std::time::Instant::now();
        assert_eq!(clean_markdown(&million), million);
        assert_eq!(
            clean_markdown(&format!("{million} <b onclick=x()>b</b>")),
            format!("{million} <b>b</b>")
        );
        // raw HTML that would take too long to write is text
        assert_eq!(
            clean_markdown(&format!("<p onclick=x()>{million}")),
            format!("&lt;p onclick=x()>{million}")
        );
        let names = format!("<p>\n{}", "<a".repeat(500_000));
        assert!(!holds_unsafe(&crate::markdown::to_html(&clean_markdown(&names))));
        assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
        let digits = "&#0".repeat(300_000);
        assert_eq!(decode_references(&digits).chars().count(), 300_000);
    }
}
