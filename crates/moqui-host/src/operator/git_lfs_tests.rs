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
use crate::operator::client::{git_lfs_lines, git_lfs_request};

#[test]
fn a_git_lfs_command_names_its_action_and_perhaps_a_repository() {
    assert_eq!(
        git_lfs_request("check", &[]).unwrap(),
        json!({"command": "git-lfs", "action": "check", "repository": "", "dry_run": false, "sizes": false})
    );
    let asked = |action: &str, options: &[&str]| git_lfs_request(action, options).map(|asked| Ask::of(&asked).unwrap());
    assert_eq!(
        asked("check", &["films", "--sizes"]).unwrap(),
        Ask {
            moves: false,
            repository_id: Some("films".to_string()),
            dry_run: false,
            sizes: true
        }
    );
    let moves = asked("move", &["--dry-run"]).unwrap();
    assert!(moves.moves && moves.dry_run && moves.repository_id.is_none());
    for (action, options) in [
        ("repair", &[][..]),
        ("check", &["--dry-run"]),
        ("move", &["--sizes"]),
        ("move", &["one", "two"]),
    ] {
        assert!(git_lfs_request(action, options).is_err(), "{action} {options:?}");
    }
    assert!(Ask::of(&json!({"command": "git-lfs"})).is_err());
}

#[test]
fn a_git_lfs_answer_names_what_is_wrong_and_what_is_not_backed_up_with_the_database() {
    let answer = json!({"ok": true, "moved": false, "dryRun": false, "results": [
        {"repositoryId": "films", "checkedCount": 3, "checkedBytes": 3_000_000, "missingCount": 1, "missingBytes": 5,
            "missingOidList": ["aa11"], "damagedCount": 0, "notNeededCount": 2, "notNeededBytes": 2048,
            "inDatabaseCount": 0, "notRecordedCount": 0},
        {"repositoryId": "maps", "checkedCount": 1, "checkedBytes": 10},
        {"repositoryId": "away", "error": "git repository away cannot be opened"},
    ]});
    let (lines, failed) = git_lfs_lines(&answer);
    assert_eq!(lines[0], "films: 3 large files checked, 3.0 MB");
    assert_eq!(lines[1], "  missing: 1, 5 bytes");
    assert_eq!(lines[2], "    aa11");
    assert!(
        lines[3].starts_with("  not needed") && lines[3].ends_with(": 2, 2.0 KB"),
        "{}",
        lines[3]
    );
    assert_eq!(lines[4], "maps: 1 large files checked, 10 bytes");
    assert_eq!(lines[5], "away: git repository away cannot be opened");
    assert!(lines.last().unwrap().contains("backup"));
    assert_eq!(failed, ["films", "away"]);

    let moved = json!({"ok": true, "moved": true, "dryRun": false, "results": [
        {"repositoryId": "films", "movedCount": 2, "movedBytes": 600_000, "failedCount": 1, "failedBytes": 7,
            "failedOidList": ["bb22"], "stopped": "the disk has no room for the rest"}]});
    let (lines, failed) = git_lfs_lines(&moved);
    assert_eq!(
        lines[..4],
        [
            "films: 2 large files moved to the disk, 600.0 KB",
            "  not moved, see the log: 1, 7 bytes",
            "    bb22",
            "  not all: the disk has no room for the rest",
        ]
    );
    assert_eq!(failed, ["films"]);
}
