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
//! The files a landing changes: between the commit a tree is on and the tree the merge gives, both in git's own store, so nothing
//! of a working tree is read and no attribute or marking of one is asked.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use moqui_lib::error::Error;

use super::marks::Mark;
use crate::container_run::tree::secret_name;
use crate::git::{Git, Mode};

/// The most bytes of a file, as it was and as it lands, whose change is shown, and of all those of one repository.
const FILE_BYTES: u64 = 4 * 1024 * 1024;
const ALL_BYTES: u64 = 64 * 1024 * 1024;
/// The most lines and characters that are shown of one file, and characters of all.
const FILE_LINES: usize = 800;
const FILE_CHARS: usize = 40_000;
const ALL_CHARS: usize = 400_000;
/// How many paths one git command is given.
const PATHS: usize = 200;
/// Around a change as a diff has it, and the whole file.
const AROUND: u32 = 3;
const WHOLE: u32 = 100_000_000;

pub(super) const LINK: &str = "120000";
pub(super) const SUBMODULE: &str = "160000";
pub(super) const EXECUTABLE: &str = "100755";

/// A file that a landing changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in super::super) struct File {
    pub path: String,
    /// The mode and blob it has in the tree it lands in, `None` for a new one.
    pub before: Option<(String, String)>,
    /// What it has then, `None` for one that is deleted.
    pub after: Option<(String, String)>,
    pub mark: Option<Mark>,
    /// Lines added and removed, where git counts them.
    pub lines: Option<(usize, usize)>,
    /// The change as a diff's lines.
    pub diff: String,
    /// What of the change is not in `diff`, and why.
    pub cut: Option<String>,
}

impl File {
    /// What becomes of it, in a few words.
    pub(super) fn word(&self) -> String {
        let kind = |mode: &str| match mode {
            LINK => "a link",
            SUBMODULE => "a submodule",
            EXECUTABLE => "an executable file",
            _ => "a file",
        };
        match (&self.before, &self.after) {
            (_, None) => "deleted".into(),
            (None, Some((mode, _))) if *mode == "100644" => "new".into(),
            (None, Some((mode, _))) => format!("new, {}", kind(mode)),
            (Some((before, _)), Some((after, _))) if before == after => "changed".into(),
            (Some((before, _)), Some((after, _))) => format!("changed from {} to {}", kind(before), kind(after)),
        }
    }

    /// `+3 −1`, or nothing where it has no lines.
    pub(super) fn count(&self) -> String {
        match self.lines {
            Some((added, removed)) => format!("+{added} −{removed}"),
            None => String::new(),
        }
    }
}

/// The files that differ between the commits or trees `from` and `to`, in git's order.
pub(super) fn changed(git: &Git, dir: &Path, from: &str, to: &str) -> Result<Vec<File>, Error> {
    let listed = git.read(dir, &["diff-tree", "-r", "-z", "--raw", "--no-renames", from, to])?;
    let mut parts = listed.split('\0');
    let mut files = Vec::new();
    while let (Some(what), Some(path)) = (parts.next(), parts.next()) {
        let what: Vec<&str> = what.trim_start_matches(':').split(' ').collect();
        let [before, after, before_id, after_id, _] = what[..] else {
            return Err(Error::new("git diff-tree answered what is not read"));
        };
        let side = |mode: &str, id: &str| (mode != "000000").then(|| (mode.to_string(), id.to_string()));
        files.push(File {
            path: path.to_string(),
            before: side(before, before_id),
            after: side(after, after_id),
            ..File::default()
        });
    }
    Ok(files)
}

/// The sides of a landing's diff, and where git finds them.
pub(super) struct Between<'a> {
    pub git: &'a Git,
    pub dir: &'a Path,
    pub from: &'a str,
    pub to: &'a str,
}

impl Between<'_> {
    /// Which of `files` are small enough to look into, the first before the others.
    fn within(&self, files: &[&File]) -> Result<Vec<bool>, Error> {
        let ids: Vec<&str> = files
            .iter()
            .flat_map(|file| [&file.before, &file.after])
            .flatten()
            .filter(|(mode, _)| mode != SUBMODULE)
            .map(|(_, id)| id.as_str())
            .collect();
        let mut sizes: HashMap<&str, u64> = HashMap::new();
        let args = ["cat-file", "--batch-check=%(objectname) %(objectsize)"];
        let out = self
            .git
            .run(self.dir, Mode::Read, &args, &[], Some(&(ids.join("\n") + "\n")))?
            .checked("cat-file")?;
        for line in out.stdout.lines() {
            if let Some((id, size)) = line.split_once(' ') {
                sizes.insert(id, size.parse().unwrap_or(u64::MAX));
            }
        }
        let mut left = ALL_BYTES;
        Ok(files
            .iter()
            .map(|file| {
                let of = |side: &Option<(String, String)>| match side {
                    Some((mode, id)) if mode != SUBMODULE => sizes.get(id.as_str()).copied().unwrap_or(u64::MAX),
                    _ => 0,
                };
                let size = of(&file.before).saturating_add(of(&file.after));
                let fits = size <= FILE_BYTES && size <= left;
                if fits {
                    left -= size;
                }
                fits
            })
            .collect())
    }

    /// The hunks of `files`, with `around` lines around each change, by their paths.
    fn hunks(&self, files: &[&File], around: u32) -> Result<BTreeMap<String, String>, Error> {
        let around = format!("-U{around}");
        let mut found: BTreeMap<String, String> = BTreeMap::new();
        for some in files.chunks(PATHS) {
            let mut args = vec![
                "diff-tree",
                "-r",
                "-p",
                "--text",
                "--no-renames",
                "--no-color",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                &around,
                self.from,
                self.to,
                "--",
            ];
            args.extend(some.iter().map(|file| file.path.as_str()));
            hunks_of(&self.git.read(self.dir, &args)?, &mut found);
        }
        Ok(found)
    }

    /// The whole text of each of `files`, as it was and as it lands, in one; `None` for one too large to look into.
    pub(super) fn texts(&self, files: &[&File]) -> Result<Vec<Option<String>>, Error> {
        let fits = self.within(files)?;
        let some: Vec<&File> = files
            .iter()
            .zip(&fits)
            .filter(|(_, fits)| **fits)
            .map(|(file, _)| *file)
            .collect();
        let mut texts = self.hunks(&some, WHOLE)?;
        let each = files.iter().zip(fits);
        Ok(each
            .map(|(file, fits)| fits.then(|| texts.remove(&file.path).unwrap_or_default()))
            .collect())
    }

    /// Give each of `files` its lines and its diff, the first before the others where not all is shown.
    pub(super) fn show(&self, files: &mut [File]) -> Result<(), Error> {
        let counted = self.counted()?;
        let (fits, mut hunks) = {
            let all: Vec<&File> = files.iter().collect();
            let fits = self.within(&all)?;
            let some: Vec<&File> = all
                .iter()
                .zip(&fits)
                .filter(|(_, fits)| **fits)
                .map(|(file, _)| *file)
                .collect();
            let hunks = self.hunks(&some, AROUND)?;
            (fits, hunks)
        };
        let mut left = ALL_CHARS;
        for (file, fits) in files.iter_mut().zip(fits) {
            file.lines = counted.get(&file.path).copied();
            let text = hunks.remove(&file.path).unwrap_or_default();
            if secret_name(&file.path) {
                file.cut = Some("not shown: its name is usually a secret's".into());
            } else if !fits {
                file.cut = Some("too large to show".into());
            } else if text.contains('\0') {
                file.cut = Some("not a text".into());
            } else {
                file.lines = Some(count(&text));
                (file.diff, file.cut) = bounded(&text, left);
                left -= file.diff.chars().count().min(left);
            }
        }
        Ok(())
    }

    /// The lines each text file adds and removes, by its path.
    fn counted(&self) -> Result<HashMap<String, (usize, usize)>, Error> {
        let args = ["diff-tree", "-r", "-z", "--numstat", "--no-renames", self.from, self.to];
        let listed = self.git.read(self.dir, &args)?;
        let each = listed.split('\0').filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let (added, removed) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
            Some((parts.next()?.to_string(), (added, removed)))
        });
        Ok(each.collect())
    }
}

/// The lines of a patch's hunks that add and remove.
fn count(hunks: &str) -> (usize, usize) {
    let of = |sign: char| hunks.lines().filter(|line| line.starts_with(sign)).count();
    (of('+'), of('-'))
}

/// Take the hunks of each file of `patch` in `found`, by its path: a line of a file's text never begins as a header does.
fn hunks_of(patch: &str, found: &mut BTreeMap<String, String>) {
    let mut at: Option<String> = None;
    let mut in_hunks = false;
    for line in patch.split_inclusive('\n') {
        if let Some(names) = line.strip_prefix("diff --git ") {
            at = named(names.trim_end_matches('\n'));
            in_hunks = false;
            continue;
        }
        in_hunks |= line.starts_with("@@ ");
        if let Some(path) = at.as_ref().filter(|_| in_hunks) {
            found.entry(path.clone()).or_default().push_str(line);
        }
    }
}

/// The path of `a/<path> b/<path>`, which git writes in quotes where it has a character of C's escapes.
fn named(names: &str) -> Option<String> {
    let Some(quoted) = names.strip_prefix('"') else {
        let length = names.len().checked_sub(5)? / 2;
        return names.get(2..2 + length).map(str::to_string);
    };
    let mut bytes = Vec::new();
    let mut rest = quoted.bytes();
    loop {
        match rest.next()? {
            b'"' => break,
            b'\\' => {
                let next = rest.next()?;
                bytes.push(match next {
                    b'a' => 7,
                    b'b' => 8,
                    b't' => b'\t',
                    b'n' => b'\n',
                    b'v' => 11,
                    b'f' => 12,
                    b'r' => b'\r',
                    b'0'..=b'3' => {
                        let digit = |byte: u8| byte.wrapping_sub(b'0') & 7;
                        digit(next) << 6 | digit(rest.next()?) << 3 | digit(rest.next()?)
                    }
                    other => other,
                });
            }
            byte => bytes.push(byte),
        }
    }
    String::from_utf8_lossy(&bytes).strip_prefix("a/").map(str::to_string)
}

/// `text` as it is shown, within the limits of a file and of `left` characters, and what is not.
fn bounded(text: &str, left: usize) -> (String, Option<String>) {
    // a line ends with a newline alone: what else is there is shown
    let each = || {
        text.strip_suffix('\n')
            .unwrap_or(text)
            .split('\n')
            .filter(|_| !text.is_empty())
    };
    let all = each().count();
    let most = FILE_CHARS.min(left);
    let mut shown = String::new();
    let (mut lines, mut chars) = (0, 0);
    for line in each().take(FILE_LINES) {
        let line = plain(line);
        chars += line.chars().count() + 1;
        if chars > most {
            break;
        }
        shown.push_str(&line);
        shown.push('\n');
        lines += 1;
    }
    let cut = match all - lines {
        0 => None,
        _ if lines == 0 && left < FILE_CHARS => Some(format!("not shown, as the card is full: {all} lines")),
        more => Some(format!("{more} more lines of its change are not shown")),
    };
    (shown, cut)
}

/// `text` with each character that shows nothing, or changes how those around it are read, by its number: a change never looks
/// like another one.
pub(in super::super) fn plain(text: &str) -> String {
    let hides = |ch: char| {
        (ch.is_control() && ch != '\t')
            || matches!(ch, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
    };
    if !text.contains(hides) {
        return text.to_string();
    }
    let mut shown = String::new();
    for ch in text.chars() {
        if hides(ch) {
            shown.push_str(&format!("<U+{:04X}>", u32::from(ch)));
        } else {
            shown.push(ch);
        }
    }
    shown
}
