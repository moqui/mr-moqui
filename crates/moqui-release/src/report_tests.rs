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

use super::*;

#[test]
fn the_worst_status_decides_and_cells_keep_one_line() {
    let mut report = Report::default();
    report.check("A", "one", Status::Pass, "");
    report.check("A", "two", Status::Warn, "a | b\nc");
    assert_eq!(report.worst(), Status::Warn);
    report.check("B", "three", Status::NotRun, "no tool");
    assert_eq!(report.worst(), Status::NotRun);
    report.check("B", "four", Status::Fail, "");
    assert_eq!(report.worst(), Status::Fail);
    let text = report.render("T", &[("Version".to_string(), "1.0.0".to_string())]);
    assert!(text.starts_with("# T\n\n- **Version:** 1.0.0\n"), "{text}");
    assert!(text.contains("| A | two | Warn | a \\| b c |"), "{text}");
    assert!(
        text.contains("4 checks: 1 failed, 1 not run, 1 warnings, 1 passed, 0 for information."),
        "{text}"
    );
}

#[test]
fn a_fenced_block_is_cut_and_keeps_its_fence() {
    let text = "a\n```\nc\nd\n";
    let out = fenced(text, 2);
    assert_eq!(out, "```text\na\n'''\n... 2 more lines\n```\n");
    assert_eq!(table(&["X"], &[]), "None.\n");
}
