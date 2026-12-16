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
//! Reads a command line into its commands, for the rules of [`super::line`]: quotes, escapes, here-documents, groups and
//! the commands of a substitution, which are commands of the line too. Words keep whether all of their text is known. What
//! it cannot read it says so of the whole line ([`read`] answers `None`), which is then searched as text.

/// A word as the program gets it, its quotes taken off.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Word {
    pub text: String,
    /// A variable, a substitution, a brace or a pattern is in it: `text` is not all it comes to.
    pub open: bool,
}

/// One command of a line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Command {
    pub words: Vec<Word>,
    /// The files it writes by `>`.
    pub into: Vec<Word>,
    /// The text it is given as input: a here-document, or the word of `<<<`.
    pub input: Option<String>,
    /// It reads what the command before it writes.
    pub piped: bool,
    /// Its own text, as typed.
    pub raw: String,
}

impl Command {
    fn is_empty(&self) -> bool {
        self.words.is_empty() && self.into.is_empty() && self.input.is_none()
    }
}

/// How deep a substitution in a substitution is read.
const DEPTH: usize = 6;

/// The commands of `text`, those of a substitution among them; `None` when it does not
/// read: a quote or a here-document left open, or a form this does not know.
pub(super) fn read(text: &str) -> Option<Vec<Command>> {
    let chars: Vec<char> = text.replace("\r\n", "\n").replace('\r', "\n").chars().collect();
    let mut reader = Reader {
        chars: &chars,
        at: 0,
        out: Vec::new(),
        documents: Vec::new(),
        depth: 0,
    };
    reader.list(None)?;
    (reader.at >= chars.len()).then_some(reader.out)
}

struct Reader<'a> {
    chars: &'a [char],
    at: usize,
    out: Vec<Command>,
    /// The here-documents whose bodies come at the next line end: the end mark, whether tabs are taken off, whether what is
    /// in it is expanded, and the command in `out` it is for.
    documents: Vec<(String, bool, bool, usize)>,
    depth: usize,
}

impl Reader<'_> {
    /// The text from there to here; an escape at the very end is one past it.
    fn since(&self, from: usize) -> &[char] {
        self.chars.get(from..self.at.min(self.chars.len())).unwrap_or_default()
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    /// Commands up to `close` (the end of a substitution), or to the end of the text.
    fn list(&mut self, close: Option<char>) -> Option<()> {
        let mut command = Command::default();
        let mut start = self.at;
        let mut piped = false;
        // the here-documents of the command being read
        let mut waits: Vec<(String, bool, bool)> = Vec::new();
        loop {
            let Some(ch) = self.peek(0) else {
                self.end(&mut command, start, piped, &mut waits);
                return (close.is_none() && self.documents.is_empty()).then_some(());
            };
            match ch {
                _ if Some(ch) == close => {
                    self.end(&mut command, start, piped, &mut waits);
                    self.at += 1;
                    return self.documents.is_empty().then_some(());
                }
                ' ' | '\t' => self.at += 1,
                '\\' if self.peek(1) == Some('\n') => self.at += 2,
                '#' => {
                    let from = self.at;
                    while self.peek(0).is_some_and(|ch| ch != '\n') {
                        self.at += 1;
                    }
                    // an interactive zsh knows no comments, and runs what is after a `;` in one
                    let said: String = self.since(from).iter().collect();
                    if said.contains([';', '&', '|', '`', '(']) {
                        return None;
                    }
                }
                '\n' | ';' | '|' | '&' | '(' | ')' => {
                    let redirects = ch == '&' && self.peek(1) == Some('>');
                    if redirects {
                        self.at += 1;
                        self.redirect(&mut command, &mut waits)?;
                        continue;
                    }
                    self.end(&mut command, start, piped, &mut waits);
                    piped = ch == '|' && self.peek(1) != Some('|');
                    self.at += 1;
                    if matches!((ch, self.peek(0)), ('|', Some('|' | '&')) | ('&', Some('&'))) {
                        self.at += 1;
                    }
                    if ch == '\n' {
                        self.bodies()?;
                    }
                    start = self.at;
                }
                '<' | '>' => self.redirect(&mut command, &mut waits)?,
                _ => {
                    let word = self.word()?;
                    // `2>` names what is sent, and is no word
                    let sends = matches!(self.peek(0), Some('<' | '>'))
                        && !word.open
                        && word.text.chars().all(|ch| ch.is_ascii_digit())
                        && !word.text.is_empty();
                    if !sends {
                        command.words.push(word);
                    }
                }
            }
        }
    }

    fn end(&mut self, command: &mut Command, start: usize, piped: bool, waits: &mut Vec<(String, bool, bool)>) {
        let mut done = std::mem::take(command);
        // the words of a group or a block are none of its commands'
        done.words
            .retain(|word| word.open || !matches!(word.text.as_str(), "{" | "}"));
        done.raw = self.since(start).iter().collect();
        done.piped = piped;
        if !done.is_empty() || !waits.is_empty() {
            self.out.push(done);
            let of = self.out.len() - 1;
            self.documents
                .extend(waits.drain(..).map(|(end, tabs, expands)| (end, tabs, expands, of)));
        }
    }

    /// A redirection: the file it writes, the text it gives, or the here-document to come.
    fn redirect(&mut self, command: &mut Command, waits: &mut Vec<(String, bool, bool)>) -> Option<()> {
        let sign: String = {
            let mut sign = String::new();
            while let Some(ch) = self.peek(0).filter(|ch| matches!(ch, '<' | '>' | '&' | '|')) {
                // `<(...)` and `>(...)` are read as words
                sign.push(ch);
                self.at += 1;
                if sign.len() == 3 {
                    break;
                }
            }
            sign
        };
        if self.peek(0) == Some('(') {
            self.at += 1;
            self.nested(Some(')'))?;
            command.words.push(Word {
                text: "<(...)".to_string(),
                open: true,
            });
            return Some(());
        }
        let tabs = sign == "<<" && self.peek(0) == Some('-');
        if tabs {
            self.at += 1;
        }
        while matches!(self.peek(0), Some(' ' | '\t')) {
            self.at += 1;
        }
        let from = self.at;
        let word = self.word()?;
        match sign.as_str() {
            "<<" => {
                let quoted = self.since(from).iter().any(|ch| matches!(ch, '\'' | '"' | '\\'));
                waits.push((word.text, tabs, !quoted));
            }
            "<<<" => {
                if word.open {
                    return None;
                }
                command.input = Some(word.text);
            }
            "<" => {}
            // `2>&1` writes no file
            ">&" | "&>" | ">" | ">>" | ">|" | "&>>" => {
                let channel = sign == ">&" && word.text.chars().all(|ch| ch.is_ascii_digit() || ch == '-');
                if !channel {
                    command.into.push(word);
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// The bodies of the here-documents of the line that ended.
    fn bodies(&mut self) -> Option<()> {
        for (mark, tabs, expands, of) in std::mem::take(&mut self.documents) {
            let mut body = String::new();
            loop {
                self.peek(0)?;
                let mut line = String::new();
                while let Some(ch) = self.peek(0).filter(|ch| *ch != '\n') {
                    line.push(ch);
                    self.at += 1;
                }
                let ended = self.peek(0).is_none();
                self.at += 1;
                if (if tabs { line.trim_start_matches('\t') } else { &line }) == mark {
                    break;
                }
                if ended {
                    return None;
                }
                body.push_str(&line);
                body.push('\n');
            }
            if expands {
                self.expanded(&body)?;
            }
            self.out[of].input = Some(body);
        }
        Some(())
    }

    /// The commands of the substitutions in a text that is expanded.
    fn expanded(&mut self, text: &str) -> Option<()> {
        let chars: Vec<char> = text.chars().collect();
        let mut inner = Reader {
            chars: &chars,
            at: 0,
            out: Vec::new(),
            documents: Vec::new(),
            depth: self.depth,
        };
        while let Some(ch) = inner.peek(0) {
            match ch {
                '\\' => inner.at += 2,
                '$' | '`' => drop(inner.dollar()?),
                _ => inner.at += 1,
            }
        }
        self.out.extend(inner.out);
        Some(())
    }

    fn nested(&mut self, close: Option<char>) -> Option<()> {
        if self.depth >= DEPTH {
            return None;
        }
        self.depth += 1;
        // the here-documents of the line around it are not the substitution's
        let outside = std::mem::take(&mut self.documents);
        let read = self.list(close);
        self.documents = outside;
        self.depth -= 1;
        read
    }

    /// What a `$` or a backtick begins: read past, its commands added. Out: its text as typed.
    fn dollar(&mut self) -> Option<String> {
        let from = self.at;
        let first = self.peek(0)?;
        self.at += 1;
        if first == '`' {
            let start = self.at;
            while self.peek(0)? != '`' {
                self.at += if self.peek(0) == Some('\\') { 2 } else { 1 };
            }
            let inner: String = self.since(start).iter().collect();
            self.at += 1;
            let commands = read(&inner.replace("\\`", "`"))?;
            self.out.extend(commands);
            return Some("`...`".to_string());
        }
        match self.peek(0) {
            Some('(') if self.peek(1) == Some('(') => {
                // arithmetic runs nothing but the substitutions in it, which are not looked for: none is read here
                let mut deep = 0;
                loop {
                    match self.peek(0)? {
                        '(' => deep += 1,
                        ')' => deep -= 1,
                        '$' if self.peek(1) == Some('(') => return None,
                        '`' => return None,
                        _ => {}
                    }
                    self.at += 1;
                    if deep == 0 {
                        break;
                    }
                }
            }
            Some('(') => {
                self.at += 1;
                self.nested(Some(')'))?;
                return Some("$(...)".to_string());
            }
            Some('{') => {
                while self.peek(0)? != '}' {
                    if matches!(self.peek(0), Some('$' | '`')) {
                        return None;
                    }
                    self.at += 1;
                }
                self.at += 1;
            }
            // `$'...'` has escapes of its own
            Some('\'') => return None,
            Some(ch) if ch.is_alphanumeric() || matches!(ch, '_' | '?' | '$' | '!' | '#' | '@' | '*' | '-') => {
                self.at += 1;
                if ch.is_alphabetic() || ch == '_' {
                    while self.peek(0).is_some_and(|ch| ch.is_alphanumeric() || ch == '_') {
                        self.at += 1;
                    }
                }
            }
            _ => return Some("$".to_string()),
        }
        Some(self.since(from).iter().collect())
    }

    fn word(&mut self) -> Option<Word> {
        let mut word = Word::default();
        let mut any = false;
        while let Some(ch) = self.peek(0) {
            match ch {
                ' ' | '\t' | '\n' | ';' | '|' | '&' | '(' | ')' | '<' | '>' => break,
                '\'' => {
                    self.at += 1;
                    while self.peek(0)? != '\'' {
                        word.text.push(self.peek(0)?);
                        self.at += 1;
                    }
                    self.at += 1;
                }
                '"' => {
                    self.at += 1;
                    loop {
                        match self.peek(0)? {
                            '"' => break,
                            '\\' => {
                                let next = self.peek(1)?;
                                if !matches!(next, '"' | '\\' | '$' | '`' | '\n') {
                                    word.text.push('\\');
                                }
                                if next != '\n' {
                                    word.text.push(next);
                                }
                                self.at += 2;
                            }
                            '$' | '`' => {
                                let text = self.dollar()?;
                                word.open |= text != "$";
                                word.text.push_str(&text);
                            }
                            '!' if self.peek(1).is_some_and(|next| next.is_alphanumeric() || next == '!') => {
                                return None
                            }
                            ch => {
                                word.text.push(ch);
                                self.at += 1;
                            }
                        }
                    }
                    self.at += 1;
                }
                '\\' => {
                    if let Some(next) = self.peek(1).filter(|next| *next != '\n') {
                        word.text.push(next);
                    }
                    self.at += 2;
                }
                '$' | '`' => {
                    let text = self.dollar()?;
                    word.open |= text != "$";
                    word.text.push_str(&text);
                }
                // an interactive shell puts a line of its history here
                '!' if self
                    .peek(1)
                    .is_some_and(|next| next.is_alphanumeric() || matches!(next, '!' | '?' | '-')) =>
                {
                    return None
                }
                ch if ch.is_control() => return None,
                ch => {
                    // a pattern or a brace makes other words of it
                    word.open |= matches!(ch, '*' | '?' | '[')
                        || (ch == '{' && self.peek(1) != Some('}') && any)
                        || (ch == '{' && !any && !matches!(self.peek(1), None | Some(' ' | '\t' | '\n' | '}')));
                    word.text.push(ch);
                    self.at += 1;
                }
            }
            any = true;
        }
        // nothing was read where a word must be
        any.then_some(word)
    }
}
