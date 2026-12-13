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

//! The `present` tool's own rules; over MCP, with the presenter and the screen faked, in `tests/mcp_present.rs`.

use serde_json::{json, Map};

use super::{command_of, may_write, page_path, screen_url};
use crate::browser::BrowserCommand;

const ORIGIN: &str = "https://localhost:8443";

#[test]
fn only_a_press_may_write() {
    assert!(may_write(&json!({"action": "do", "press": "Save"})));
    for reads in [
        json!({"action": "do", "ref": "e3"}),
        json!({"action": "look"}),
        json!({"action": "go", "path": "/qapps"}),
        json!({"action": "start", "callSessionId": "C1"}),
        json!({"action": "do", "press": "  "}),
    ] {
        assert!(!may_write(&reads), "{reads}");
    }
}

#[test]
fn the_reading_actions_are_the_browsers_commands() {
    assert_eq!(
        command_of("go", &json!({"path": "/qapps/system"})),
        Ok(BrowserCommand::Open {
            url: "/qapps/system".into()
        })
    );
    assert_eq!(
        command_of("look", &json!({"max_chars": 500})),
        Ok(BrowserCommand::Read { max_chars: Some(500) })
    );
    assert_eq!(
        command_of("do", &json!({"ref": "e3"})),
        Ok(BrowserCommand::Act {
            reference: "e3".into(),
            kind: "click".into(),
            value: None
        })
    );
    assert!(command_of("go", &json!({})).is_err());
    assert!(command_of("do", &json!({})).is_err());
    assert!(command_of("point", &json!({"ref": "e3"}))
        .unwrap_err()
        .contains("unknown action"));
}

#[test]
fn a_press_runs_on_the_content_tabs_screen_and_the_tab_follows_the_screen() {
    assert_eq!(
        page_path(
            "https://localhost:8443/qapps/system/Users?userId=U1#top",
            "https://LOCALHOST:8443/"
        )
        .as_deref(),
        Some("/qapps/system/Users?userId=U1")
    );
    assert_eq!(page_path("/qapps", ORIGIN).as_deref(), Some("/qapps"));
    assert_eq!(page_path("about:blank", ORIGIN), None);
    // a page of another origin is not one of this server's screens, whatever its path
    assert_eq!(page_path("https://example.com/qapps/system", ORIGIN), None);
    assert_eq!(page_path("https://localhost:9443/qapps", ORIGIN), None);
    assert_eq!(page_path("https://localhost:8443.example.com/qapps", ORIGIN), None);
    // a default port is no port
    assert_eq!(
        page_path("https://erp.example.com/qapps", "https://ERP.example.com:443").as_deref(),
        Some("/qapps")
    );
    assert_eq!(
        page_path("http://erp.example.com:80/qapps", "http://erp.example.com").as_deref(),
        Some("/qapps")
    );
    assert_eq!(
        page_path("https://erp.example.com:80/qapps", "https://erp.example.com"),
        None
    );
    let mut parameters = Map::new();
    parameters.insert("userId".into(), json!("U 1"));
    assert_eq!(
        screen_url("/qapps/system/Users", Some(&parameters)),
        "/qapps/system/Users?userId=U%201"
    );
    assert_eq!(screen_url("/qapps", None), "/qapps");
}
