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
fn plan_interaction_wins_over_the_runtime_mode() {
    assert_eq!(runtime_mode(Some("AgrmFull"), Some("AgimPlan")), RuntimeMode::Plan);
    assert_eq!(runtime_mode(Some("AgrmFull"), None), RuntimeMode::FullAccess);
    assert_eq!(runtime_mode(Some("AgrmAuto"), Some("AgimDefault")), RuntimeMode::AutoAcceptEdits);
    assert_eq!(runtime_mode(Some("AgrmReadOnly"), None), RuntimeMode::Plan);
    assert_eq!(runtime_mode(None, None), RuntimeMode::Supervised);
}

#[test]
fn launch_args_read_json_or_words() {
    assert_eq!(launch_args(Some(r#"["--a", "b c"]"#)), vec!["--a", "b c"]);
    assert_eq!(launch_args(Some(" --a  b ")), vec!["--a", "b"]);
    assert!(launch_args(Some("  ")).is_empty());
    assert!(launch_args(None).is_empty());
}

#[test]
fn each_driver_has_its_home_variable() {
    assert!(driver_of("AghdClaude").is_some());
    assert!(driver_of("AghdCodex").is_some());
    assert!(driver_of("AghdOther").is_none());
    assert_eq!(home_variable("AghdClaude"), Some("CLAUDE_CONFIG_DIR"));
    assert_eq!(home_variable("AghdCodex"), Some("CODEX_HOME"));
}
