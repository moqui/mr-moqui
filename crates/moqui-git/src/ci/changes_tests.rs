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

//! Which ref a run's changes are read against.

use super::base_ref;

#[test]
fn a_run_is_compared_with_its_target_or_the_default_branch_or_nothing() {
    assert_eq!(
        base_ref("refs/heads/main", true, "merge-request", "main").as_deref(),
        Some("refs/heads/main")
    );
    assert_eq!(
        base_ref("refs/heads/feature", false, "push", "main").as_deref(),
        Some("refs/heads/main")
    );
    // the default branch, a tag and a schedule run everything
    assert_eq!(base_ref("refs/heads/main", false, "push", "main"), None);
    assert_eq!(base_ref("refs/tags/v1", false, "tag", "main"), None);
    assert_eq!(base_ref("refs/heads/feature", false, "schedule", "main"), None);
}
