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

//! A journey's transcript (`<name>.<viewport>.transcript.txt`): one block a step, `## step N: name` and then the
//! step's lines. Text only. Any difference from the recorded transcript fails the journey: there is no minor change
//! of a transcript.

/// One step's block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Block {
    pub number: usize,
    pub name: String,
    pub lines: Vec<String>,
}

impl Block {
    pub(crate) fn header(&self) -> String {
        format!("## step {}: {}", self.number, self.name)
    }
}

/// The text of a transcript: each block's header and lines, a blank line between blocks.
pub(crate) fn format(blocks: &[Block]) -> String {
    let mut out = String::new();
    for (index, block) in blocks.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&block.header());
        out.push('\n');
        for line in &block.lines {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The blocks of a transcript's text. A line before the first header is left out.
pub(crate) fn parse(text: &str) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("## step ") {
            let (number, name) = rest.split_once(": ").unwrap_or((rest, ""));
            blocks.push(Block {
                number: number.trim().parse().unwrap_or(blocks.len() + 1),
                name: name.to_string(),
                lines: Vec::new(),
            });
        } else if let Some(block) = blocks.last_mut() {
            if !line.is_empty() {
                block.lines.push(line.to_string());
            }
        }
    }
    blocks
}

/// The differences of `new` from `old`, block by block: `step N: - line` for a line only in the recorded block,
/// `step N: + line` for one only in the new; a header that changed, a step only in one of them. Empty when they are
/// the same.
pub(crate) fn compare(old: &[Block], new: &[Block]) -> Vec<String> {
    let mut out = Vec::new();
    for index in 0..old.len().max(new.len()) {
        match (old.get(index), new.get(index)) {
            (Some(old), Some(new)) => {
                if old.header() != new.header() {
                    out.push(format!("step {}: - {}", old.number, old.header()));
                    out.push(format!("step {}: + {}", new.number, new.header()));
                }
                for line in diff_lines(&old.lines, &new.lines) {
                    out.push(format!("step {}: {line}", new.number));
                }
            }
            (Some(old), None) => out.push(format!("step {}: - the step is gone ({})", old.number, old.header())),
            (None, Some(new)) => out.push(format!("step {}: + a new step ({})", new.number, new.header())),
            (None, None) => {}
        }
    }
    out
}

/// A line diff by the longest common subsequence: `- line` and `+ line` in order, the common lines left out.
fn diff_lines(old: &[String], new: &[String]) -> Vec<String> {
    let (n, m) = (old.len(), new.len());
    let mut common = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            common[i][j] = if old[i] == new[j] {
                common[i + 1][j + 1] + 1
            } else {
                common[i + 1][j].max(common[i][j + 1])
            };
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && old[i] == new[j] {
            i += 1;
            j += 1;
        } else if j < m && (i == n || common[i][j + 1] >= common[i + 1][j]) {
            out.push(format!("+ {}", new[j]));
            j += 1;
        } else {
            out.push(format!("- {}", old[i]));
            i += 1;
        }
    }
    out
}
