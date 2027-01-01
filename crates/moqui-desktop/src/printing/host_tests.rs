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
fn printing_is_local_node_or_current_signed_in_app_window_only() {
    let node = "http://127.0.0.1:8080";
    for origin in [node, crate::node::scheme::NODE_ORIGIN] {
        assert!(permitted("main", origin, Some(origin), None));
        assert!(permitted("page-3", origin, Some(origin), None));
        assert!(!permitted("web-5", origin, Some(origin), None));
    }
    assert!(!permitted("main", "http://127.0.0.1:8081", Some(node), None));
    assert!(permitted("remote-1", APP_ORIGIN, None, Some(("a", "a"))));
    assert!(!permitted("remote-1", APP_ORIGIN, None, Some(("a", "b"))));
    assert!(!permitted("remote-1", "https://example.org", None, Some(("a", "a"))));
    assert!(!permitted("web-5", APP_ORIGIN, None, Some(("a", "a"))));
    assert!(!permitted("main", crate::client::SHELL_ORIGIN, None, Some(("a", "a"))));
    assert_ne!(remote_scope("a"), remote_scope("b"));
}

#[test]
fn rejected_or_redirected_fetch_is_never_a_document() {
    for status in [204, 301, 302, 401, 403, 404, 500] {
        assert!(read(status, sample(true).as_slice()).is_err());
    }
    let data = sample(false);
    assert_eq!(read(200, data.as_slice()), Ok(data));
}
