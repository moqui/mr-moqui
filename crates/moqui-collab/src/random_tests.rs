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

//! Pages as people write them, by chance, and changes of them by every way there is: page_edit, a service that writes the page
//! while an edit is in no version yet, a file changed past the services and the document's own save. Each word is there once, so
//! that one that is lost, doubled or left as it was is seen, and what nobody changed has to be there byte for byte.
//!
//! The numbers are the same in each run. `COLLAB_RANDOM_CASES` has more cases run than a test needs, and `COLLAB_RANDOM_SEED`
//! others.

use serde_json::json;

use super::page::{as_changes, take_updates, team_page};
use super::page_save::{end_hold, write_outside};
use super::*;
use crate::markdown::{as_written, normal, render, seed, FRAGMENT};
use crate::page::{self, PageEdit};

/// Numbers that look like chance, the same for the same start (xorshift64*).
struct Chance(u64);

impl Chance {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn below(&mut self, count: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % count
    }

    fn one_in(&mut self, count: usize) -> bool {
        self.below(count) == 0
    }

    fn of<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }
}

/// How often `part` is in `text`.
fn count(text: &str, part: &str) -> usize {
    text.matches(part).count()
}

/// A page and its parts: a paragraph, an item, a row, a block of code or HTML.
struct Written {
    text: String,
    parts: Vec<Part>,
}

/// What changes as one: its words, and how many lines before and after them are its own.
#[derive(Default)]
struct Part {
    words: Vec<String>,
    before: usize,
    after: usize,
}

struct Writer {
    chance: Chance,
    words: usize,
    parts: Vec<Part>,
    addresses: Vec<String>,
}

impl Writer {
    fn word(&mut self) -> String {
        self.words += 1;
        let word = format!("w{}z", self.words);
        self.parts.last_mut().unwrap().words.push(word.clone());
        word
    }

    fn part(&mut self, before: usize, after: usize) {
        self.parts.push(Part {
            words: Vec::new(),
            before,
            after,
        });
    }

    /// Some words with marks, and what follows them.
    fn marked(&mut self) -> String {
        let (one, kind) = (self.word(), self.chance.below(22));
        match kind {
            0 => format!("**{one}**"),
            1 => format!("__{one}__"),
            2 => format!("*{one}*"),
            3 => format!("_{one}_"),
            4 => format!("`{one}`"),
            5 => format!("[{one}](/to/{} \"Title {}\")", self.words, self.words),
            6 => {
                self.addresses
                    .push(format!("[r{}]: /ref/{} \"Of {}\"", self.words, self.words, self.words));
                format!("[{one}][r{}]", self.words)
            }
            7 => format!("~~{one}~~"),
            8 => format!("*{one}***{}**", self.word()),
            9 => format!("**({one})**{}", self.word()),
            10 => format!("*{one}***<u>{}</u>**", self.word()),
            11 => format!("<b>{one}</b>"),
            12 => format!("{one} &amp;amp; &lt;"),
            13 => format!("\\*{one}\\*"),
            14 => format!("**[{one}](/bold)** {}_x", self.word()),
            15 => format!("**{one} *{}***", self.word()),
            16 => format!("\u{201c}{one}\u{201d}*{}*", self.word()),
            17 => format!("[[{one}]] 2 * 3"),
            _ => one,
        }
    }

    /// The lines of a paragraph, at most `most`.
    fn lines(&mut self, most: usize) -> Vec<String> {
        let count = 1 + self.chance.below(most);
        (0..count)
            .map(|at| {
                let words: Vec<String> = (0..1 + self.chance.below(4)).map(|_| self.marked()).collect();
                let end = if at + 1 == count {
                    ""
                } else {
                    self.chance.of(&["", "", "", "\\", "  "])
                };
                format!("{}{end}", words.join(" "))
            })
            .collect()
    }

    fn list(&mut self, depth: usize) -> Vec<String> {
        let numbered = self.chance.one_in(2);
        let mark = if numbered {
            self.chance.of(&[".", ".", ")"])
        } else {
            self.chance.of(&["-", "*", "+"])
        };
        // only a list from 1 begins right after a line of text
        let first = if depth > 0 {
            1
        } else {
            [1, 1, 8, 3][self.chance.below(4)]
        };
        let (mut number, step) = (first, self.chance.below(3).min(1));
        let space = " ".repeat(1 + self.chance.below(3));
        let loose = self.chance.one_in(4);
        let mut out = Vec::new();
        for item in 0..1 + self.chance.below(4) {
            if loose && item > 0 {
                out.push(String::new());
            }
            let marks = if numbered {
                format!("{number}{mark}{space}")
            } else {
                format!("{mark}{space}")
            };
            number += step;
            let under = " ".repeat(marks.len());
            self.part(0, 0);
            for (at, line) in self.lines(2).into_iter().enumerate() {
                out.push(format!("{}{line}", if at == 0 { &marks } else { &under }));
            }
            if depth < 2 && self.chance.one_in(4) {
                out.extend(self.list(depth + 1).into_iter().map(|line| {
                    if line.is_empty() {
                        line
                    } else {
                        format!("{under}{line}")
                    }
                }));
            } else if self.chance.one_in(6) {
                self.part(0, 0);
                out.push(String::new());
                out.extend(self.lines(2).into_iter().map(|line| format!("{under}{line}")));
            }
        }
        out
    }

    fn block(&mut self) -> Vec<String> {
        match self.chance.below(16) {
            0 | 1 => {
                self.part(0, 0);
                let marks = "#".repeat(1 + self.chance.below(3));
                vec![format!("{marks} {}", self.marked())]
            }
            2 => {
                self.part(0, 1);
                vec![self.word(), self.chance.of(&["====", "---"]).to_string()]
            }
            3 | 4 => self.list(0),
            5 => {
                let columns = 1 + self.chance.below(3);
                let row = |writer: &mut Self| {
                    writer.part(0, 0);
                    let cell = |_| {
                        let words = writer.marked();
                        let image = if writer.chance.one_in(8) {
                            format!(" ![{}](/i.png \"An image\")", writer.word())
                        } else {
                            String::new()
                        };
                        format!("{words}{image}{}", " ".repeat(writer.chance.below(4)))
                    };
                    let cells: Vec<String> = (0..columns).map(cell).collect();
                    format!("| {} |", cells.join(" | "))
                };
                let head = row(self);
                let align: Vec<&str> = (0..columns)
                    .map(|_| self.chance.of(&[":--", "--:", ":---:", "-----"]))
                    .collect();
                let mut out = vec![head, format!("|{}|", align.join("|"))];
                out.extend((0..self.chance.below(4)).map(|_| row(self)));
                out
            }
            6 => {
                self.part(1, 2);
                let (fence, language) = (self.chance.of(&["```", "~~~"]), self.chance.of(&["", "js"]));
                let mut out = vec![format!("{fence}{language}")];
                out.push(format!("if ({}) {{", self.word()));
                if self.chance.one_in(2) {
                    out.push(String::new());
                }
                out.extend([format!("    * {}", self.word()), "}".to_string(), fence.to_string()]);
                out
            }
            7 => {
                self.part(0, 0);
                vec![
                    format!("    let {} = 1", self.word()),
                    format!("      - {}", self.word()),
                ]
            }
            8 | 9 => {
                self.part(1, 1);
                let indent = self.chance.of(&["", "", " ", "   "]);
                let word = [self.word(), self.word()];
                let text = match self.chance.below(4) {
                    0 => format!("<div>\n<p>{}</p>\n  *{}*\n</div>", word[0], word[1]),
                    1 => format!("<!-- {}\n\n- {} -->", word[0], word[1]),
                    2 => format!("<tr>\n    <td>{}</td>\n    <td>{}</td>\n  </tr>", word[0], word[1]),
                    _ => format!("<p>{}\n{}</p>", word[0], word[1]),
                };
                (indent.to_string() + &text).split('\n').map(str::to_string).collect()
            }
            10 | 11 => {
                self.part(0, 0);
                let mut inner = self.lines(2);
                if self.chance.one_in(2) {
                    inner.push(String::new());
                    inner.extend(self.list(1));
                }
                // with no space after the mark, one of an indent is taken for it
                let mark = if inner.iter().any(|line| line.starts_with(' ')) {
                    "> "
                } else {
                    self.chance.of(&["> ", ">"])
                };
                inner
                    .into_iter()
                    .map(|line| {
                        if line.is_empty() {
                            ">".to_string()
                        } else {
                            format!("{mark}{line}")
                        }
                    })
                    .collect()
            }
            12 => vec![self.chance.of(&["***", "- - -", "___", "---"]).to_string()],
            _ => {
                self.part(0, 0);
                self.lines(3)
            }
        }
    }
}

fn a_page(seed: u64) -> Written {
    let mut writer = Writer {
        chance: Chance::new(seed),
        words: 0,
        parts: Vec::new(),
        addresses: Vec::new(),
    };
    let mut lines: Vec<String> = Vec::new();
    if writer.chance.one_in(4) {
        writer.part(1, 2);
        lines.extend([
            "---".to_string(),
            format!("title: {}", writer.word()),
            "tags: [a, b]".to_string(),
            "---".to_string(),
        ]);
    }
    for _ in 0..2 + writer.chance.below(8) {
        if !lines.is_empty() {
            lines.extend((0..1 + writer.chance.below(5) / 4).map(|_| String::new()));
        }
        let mut block = writer.block();
        // code by its indent after such code is one with it
        if block[0].starts_with("    ")
            && lines
                .iter()
                .rev()
                .find(|line| !line.is_empty())
                .is_some_and(|line| line.starts_with("    "))
        {
            block[0] = block[0].trim_start().to_string();
        }
        lines.extend(block);
        if writer.chance.one_in(3) && !writer.addresses.is_empty() {
            lines.push(String::new());
            lines.append(&mut writer.addresses);
        }
    }
    writer.part(0, 0);
    lines.extend([String::new(), format!("Last {}.", writer.word())]);
    if !writer.addresses.is_empty() {
        lines.push(String::new());
        lines.append(&mut writer.addresses);
    }
    let end = if writer.chance.one_in(6) { "\r\n" } else { "\n" };
    writer.parts.retain(|part| !part.words.is_empty());
    Written {
        text: lines.join(end) + end,
        parts: writer.parts,
    }
}

/// What a word of a part becomes.
fn other(word: &str) -> String {
    word.replace('z', "y")
}

/// Whether `now` is `file` byte for byte but for the lines of the parts `changed`.
fn as_was(file: &str, now: &str, changed: &[&Part]) -> Result<(), String> {
    let lines: Vec<&str> = file.split_inclusive('\n').collect();
    let mut own = vec![false; lines.len()];
    for part in changed {
        let has = |line: &&str| part.words.iter().any(|word| line.contains(word.as_str()));
        let first = lines.iter().position(has).ok_or("the page is not as it was made")?;
        let last = lines.iter().rposition(has).unwrap_or(first);
        let end = (last + part.after).min(lines.len() - 1);
        own[first.saturating_sub(part.before)..=end].fill(true);
    }
    let mut at = 0;
    let mut from = 0;
    while from < lines.len() {
        if own[from] {
            from += 1;
            continue;
        }
        let end = (from..lines.len()).find(|line| own[*line]).unwrap_or(lines.len());
        let held = lines[from..end].concat();
        let found = if from == 0 {
            now.starts_with(&held).then_some(0)
        } else if end == lines.len() {
            now[at..].ends_with(&held).then(|| now.len() - held.len())
        } else {
            now[at..].find(&held).map(|place| at + place)
        };
        at = found.ok_or_else(|| format!("not as it was: {held:?}"))? + held.len();
        from = end;
    }
    Ok(())
}

/// Each word of the page once in `now`, those `changed` as they became and not as they were.
fn all_there(page: &Written, now: &str, changed: &[String]) -> Result<(), String> {
    for word in page.parts.iter().flat_map(|part| &part.words) {
        let is_changed = changed.contains(word);
        let (old, new) = (count(now, word), count(now, &other(word)));
        if (old, new) != (usize::from(!is_changed), usize::from(is_changed)) {
            return Err(format!("{word} is there {old} times, and {new} times as it became"));
        }
    }
    Ok(())
}

/// What a case came to, for the message of a test.
fn run(cases: usize, case: impl Fn(u64) -> Result<(), String>) {
    let number = |name: &str| std::env::var(name).ok().and_then(|value| value.parse::<u64>().ok());
    let from = number("COLLAB_RANDOM_SEED").unwrap_or(1);
    let cases = number("COLLAB_RANDOM_CASES").unwrap_or(cases as u64);
    let mut failed: Vec<String> = (from..from + cases)
        .filter_map(|seed| case(seed).err().map(|why| format!("case {seed}: {why}")))
        .collect();
    // the shortest says it best
    failed.sort_by_key(String::len);
    let first = failed.iter().take(6).cloned().collect::<Vec<_>>().join("\n\n");
    assert!(failed.is_empty(), "{} of {cases} cases failed\n{first}", failed.len());
}

#[test]
fn a_page_by_chance_is_written_with_what_changed_and_no_more() {
    run(300, |seed_of| {
        let page = a_page(seed_of);
        let mut chance = Chance::new(seed_of ^ 0xABCD);
        let doc = Doc::new();
        seed(&doc, &page.text);
        let text = render(&doc)?;
        let told =
            |why: String, now: &str| format!("{why}\n--- file\n{}\n--- document\n{text}\n--- now\n{now}", page.text);
        all_there(&page, &text, &[]).map_err(|why| told(why, ""))?;
        let wanted = normal(&text);
        if normal(&wanted) != wanted {
            return Err(told("it is another each time it is read".into(), &wanted));
        }
        // one word
        let part = &page.parts[chance.below(page.parts.len())];
        let word = &part.words[chance.below(part.words.len())];
        let changed = text.replace(word, &other(word));
        let now = as_written(&page.text, &changed);
        all_there(&page, &now, std::slice::from_ref(word))
            .and_then(|()| as_was(&page.text, &now, &[part]))
            .map_err(|why| told(format!("{word}: {why}"), &now))?;
        if normal(&now) != normal(&changed) {
            return Err(told(format!("{word}: it says something else"), &now));
        }
        // a block taken out
        let fragment = doc.get_or_insert_xml_fragment(FRAGMENT);
        let blocks = fragment.len(&doc.transact());
        let gone = u32::try_from(chance.below(blocks as usize)).unwrap();
        fragment.remove_range(&mut doc.transact_mut(), gone, 1);
        let less = render(&doc)?;
        let now = as_written(&page.text, &less);
        if normal(&now) != normal(&less) {
            return Err(told(format!("without block {gone}: it says something else"), &now));
        }
        // the lines that are left are as they were, but for the marks of a list and the indent of code
        let bare = |line: &str| {
            line.trim_start_matches(|ch: char| " >-*+.)".contains(ch) || ch.is_ascii_digit())
                .trim_end()
                .to_string()
        };
        let words = |line: &str| {
            page.parts
                .iter()
                .flat_map(|part| &part.words)
                .filter(|word| line.contains(word.as_str()))
                .cloned()
                .collect::<Vec<_>>()
        };
        let left = |text: &str| -> Vec<String> {
            let kept = |line: &&str| words(line).iter().any(|word| less.contains(word.as_str()));
            text.lines().filter(kept).map(bare).collect()
        };
        if left(&page.text) != left(&now) {
            return Err(told(format!("without block {gone}: other lines changed"), &now));
        }
        Ok(())
    });
}

/// A service writes the page: what it is told of the text that it wrote, or why it wrote none.
fn save_page(space: &str, page_id: &str, text: &str) -> Result<Option<String>, String> {
    let parameters: BTreeMap<String, Value> = [
        ("wikiSpaceId", space),
        ("wikiPageId", page_id),
        ("pageName", "Plan"),
        ("pageText", text),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_string(), Value::string(value)))
    .collect();
    let out = moqui_core::service::sync("org.moqui.resource.WikiServices.update#WikiPage", &parameters);
    let errors = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors().join("\n");
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default();
    let out = out.map_err(|err| err.to_string())?;
    if !errors.is_empty() {
        return Err(errors);
    }
    let told = out.get("mergedText").filter(|text| !moqui_lib::object::is_empty(text));
    Ok(told.map(to_plain_string))
}

/// Everything that changes a page, one after the other and in any order, each another part of it, and nothing saved between
/// but by chance. In the end the page has all of it, and the rest is as the file was.
#[test]
fn a_page_by_chance_that_changes_by_every_way_has_all_of_it_and_the_rest_as_it_was() {
    let _serial = serial();
    let (context, facade) = setup();
    let _entered = context.enter();
    for id in ["alice", "bob"] {
        user(&facade, id);
    }
    login("alice");
    run(12, |seed_of| {
        let page = a_page(seed_of);
        let mut chance = Chance::new(seed_of ^ 0x5EED);
        let space = format!("R{seed_of:03}");
        let (key, page_id) = team_page(&space, &page.text);
        let mut did: Vec<String> = Vec::new();
        let mut changed: Vec<String> = Vec::new();
        let mut parts: Vec<usize> = Vec::new();
        let mut typed: Vec<String> = Vec::new();
        let mut bob: Option<Doc> = None;
        // a caller's own way of writing stays too, so of a page saved as a document writes it only the words are known
        let as_read = chance.one_in(4);
        let mut step = |changed: &mut Vec<String>, did: &mut Vec<String>| -> Result<(), String> {
            let free: Vec<usize> = (0..page.parts.len()).filter(|at| !parts.contains(at)).collect();
            if free.is_empty() {
                return Ok(());
            }
            let part = free[chance.below(free.len())];
            parts.push(part);
            let words = &page.parts[part].words;
            let word = words[chance.below(words.len())].clone();
            let file = page_text(&space, "Plan");
            let way = match chance.below(7) {
                3 if !as_read => 2,
                way => way,
            };
            did.push(format!("{word} by {way}"));
            match way {
                // an agent
                0 | 1 => {
                    let changes = as_changes(&json!([{"find": word, "replace": other(&word)}]));
                    match page::edit_page(&key, "alice", &changes, None) {
                        Ok(PageEdit::Written { .. }) => {}
                        Ok(moved) => return Err(format!("moved: {moved:?}")),
                        Err(refusal) => return Err(format!("refused: {}", refusal.message)),
                    }
                    changed.push(word);
                }
                // a text area or a service, with the page's text as the file has it or as an agent reads it
                2 | 3 => {
                    let text = if way == 2 {
                        file
                    } else {
                        page::read_page_text(&key, "alice")
                            .map_err(|refusal| refusal.message)?
                            .text
                    };
                    save_page(&space, &page_id, &text.replace(&word, &other(&word)))?;
                    changed.push(word);
                }
                // past the services
                4 => {
                    write_outside(&space, "Plan", &file.replace(&word, &other(&word)));
                    changed.push(word);
                }
                // someone at a browser
                5 => {
                    let doc = match bob.take() {
                        Some(doc) => doc,
                        None => client(&crate::join(&key, "bob", &[]).map_err(|refusal| refusal.message)?),
                    };
                    take_updates(&key, &doc);
                    let words = format!("Typed t{}z.", typed.len());
                    crate::apply(&key, "bob", &type_paragraph(&doc, &words)).map_err(|refusal| refusal.message)?;
                    typed.push(words);
                    bob = Some(doc);
                }
                // the document's own save
                _ => crate::save(&key, None).map_err(|refusal| refusal.message).map(|_| ())?,
            }
            Ok(())
        };
        let mut done = Ok(());
        for _ in 0..6 {
            done = done.and_then(|()| step(&mut changed, &mut did));
        }
        if bob.is_some() {
            crate::leave_as(&key, Some("bob"));
        }
        if crate::room_of(&key).is_some() {
            end_hold(&key);
        }
        let now = page_text(&space, "Plan");
        let own: Vec<&Part> = page
            .parts
            .iter()
            .filter(|part| part.words.iter().any(|word| changed.contains(word)))
            .collect();
        done.and_then(|()| all_there(&page, &now, &changed))
            .and_then(|()| match typed.iter().find(|words| count(&now, words) != 1) {
                Some(words) => Err(format!("{words} is there {} times", count(&now, words))),
                None => Ok(()),
            })
            .and_then(|()| {
                // what was typed is a paragraph after the others, before the addresses that end the file
                let end = if page.text.contains("\r\n") { "\r\n" } else { "\n" };
                let less = |text: String, words: &String| text.replacen(&format!("{end}{end}{words}"), "", 1);
                let less = typed.iter().fold(now.clone(), less);
                if as_read {
                    Ok(())
                } else {
                    as_was(&page.text, &less, &own)
                }
            })
            .and_then(|()| match page::read_page_text(&key, "alice") {
                Ok(read) if normal(&read.text) == normal(&now) => Ok(()),
                Ok(read) => Err(format!("it is read as\n{}", read.text)),
                Err(refusal) => Err(refusal.message),
            })
            .map_err(|why| format!("{why}\n--- did {did:?}\n--- file\n{}\n--- now\n{now}", page.text))
    });
}
