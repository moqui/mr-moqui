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

//! The `vcs` tool's arguments.

use super::*;

#[test]
fn publish_names_activities_checked_as_publish_site_checks_them() {
    // a list or text, each once, in order
    let args = json!({"activities": ["my-site:story/Pack#a1b2", "my-site:story/Ship#a3c4", "my-site:story/Pack#a1b2"]});
    assert_eq!(
        activities_arg(&args, true).unwrap(),
        ["my-site:story/Pack#a1b2", "my-site:story/Ship#a3c4"]
    );
    let text = json!({"activities": "my-site:story/Pack#a1b2, my-site:story/Ship#a3c4"});
    assert_eq!(activities_arg(&text, true).unwrap().len(), 2);
    assert!(activities_arg(&json!({}), false).unwrap().is_empty());
    // not an activity: no component, not a story, no id
    for bad in ["story/Pack#a1b2", "my-site:outline/Pack#e1b2", "my-site:story/Pack"] {
        let refused = activities_arg(&json!({ "activities": [bad] }), true).unwrap_err();
        assert_eq!(refused.code, "bad_arguments");
        assert!(
            refused.instruction.contains("is not an activity's reference"),
            "{}",
            refused.instruction
        );
    }
    // a plain push makes no commit to name them in
    let refused = activities_arg(&args, false).unwrap_err();
    assert!(
        refused.instruction.contains("only by Publish"),
        "{}",
        refused.instruction
    );
    // the tool says it takes them
    let spec = VcsTool::default();
    assert!(spec.spec().parameters.to_string().contains("\"activities\""));
}
