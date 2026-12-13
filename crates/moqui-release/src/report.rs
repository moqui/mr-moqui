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

//! The reports' Markdown: a summary table of checks, each Pass, Warn, Fail, Not run or Info, and the sections after
//! it. A check that could not run is a line of the report with its reason, never a stopped audit.

use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Info,
    Pass,
    Warn,
    NotRun,
    Fail,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Info => "Info",
            Status::Pass => "Pass",
            Status::Warn => "Warn",
            Status::NotRun => "Not run",
            Status::Fail => "**FAIL**",
        }
    }
}

/// One line of the summary.
#[derive(Debug, Clone)]
pub struct Check {
    pub area: String,
    pub name: String,
    pub status: Status,
    pub detail: String,
}

/// A report: its checks, then its sections in order.
#[derive(Debug, Default)]
pub struct Report {
    pub checks: Vec<Check>,
    pub sections: Vec<(String, String)>,
}

impl Report {
    pub fn check(&mut self, area: &str, name: impl Into<String>, status: Status, detail: impl Into<String>) {
        self.checks.push(Check {
            area: area.to_string(),
            name: name.into(),
            status,
            detail: detail.into(),
        });
    }

    pub fn section(&mut self, title: impl Into<String>, body: String) {
        self.sections.push((title.into(), body));
    }

    /// The worst status of the checks.
    pub fn worst(&self) -> Status {
        self.checks.iter().map(|c| c.status).max().unwrap_or(Status::Pass)
    }

    pub fn count(&self, status: Status) -> usize {
        self.checks.iter().filter(|c| c.status == status).count()
    }

    /// The summary line and table of the checks.
    pub fn summary(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "{} checks: {} failed, {} not run, {} warnings, {} passed, {} for information.\n",
            self.checks.len(),
            self.count(Status::Fail),
            self.count(Status::NotRun),
            self.count(Status::Warn),
            self.count(Status::Pass),
            self.count(Status::Info)
        );
        let rows: Vec<Vec<String>> = self
            .checks
            .iter()
            .map(|c| {
                vec![
                    c.area.clone(),
                    c.name.clone(),
                    c.status.label().to_string(),
                    c.detail.clone(),
                ]
            })
            .collect();
        out.push_str(&table(&["Area", "Check", "Result", "Detail"], &rows));
        out
    }

    /// The whole document: a title, the header lines, the summary, then the sections.
    pub fn render(&self, title: &str, header: &[(String, String)]) -> String {
        let mut out = format!("# {title}\n\n");
        for (name, value) in header {
            let _ = writeln!(out, "- **{name}:** {value}");
        }
        out.push_str("\n## Summary\n\n");
        out.push_str(&self.summary());
        for (title, body) in &self.sections {
            let _ = write!(out, "\n## {title}\n\n{}", body.trim_end());
            out.push('\n');
        }
        out
    }
}

/// A Markdown table; cells have their pipes escaped and their line breaks made spaces.
pub fn table(head: &[&str], rows: &[Vec<String>]) -> String {
    if rows.is_empty() {
        return "None.\n".to_string();
    }
    let mut out = String::new();
    let _ = writeln!(out, "| {} |", head.join(" | "));
    let _ = writeln!(out, "|{}", " --- |".repeat(head.len()));
    for row in rows {
        let cells: Vec<String> = row.iter().map(|c| cell(c)).collect();
        let _ = writeln!(out, "| {} |", cells.join(" | "));
    }
    out
}

/// A table cell's text.
pub fn cell(text: &str) -> String {
    let one_line = text.trim().replace("\r\n", " ").replace(['\n', '\r'], " ");
    one_line.replace('|', "\\|")
}

/// Text in a fenced block, its lines cut to `max_lines` with a note of how many were left out.
pub fn fenced(text: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let mut out = String::from("```text\n");
    for line in lines.iter().take(max_lines) {
        out.push_str(&line.replace("```", "'''"));
        out.push('\n');
    }
    if lines.len() > max_lines {
        let _ = writeln!(out, "... {} more lines", lines.len() - max_lines);
    }
    out.push_str("```\n");
    out
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
