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

use super::{protocol_of, SocketSlot};
use moqui_code::ws::MAX_SOCKETS_PER_USER;

#[test]
fn the_protocol_of_the_query() {
    assert_eq!(protocol_of(None), Ok(None));
    assert_eq!(protocol_of(Some("a=b")), Ok(None));
    assert_eq!(protocol_of(Some("a=b&protocol=1")), Ok(Some(1)));
    assert_eq!(protocol_of(Some("protocol=x")), Err(()));
}

#[test]
fn a_user_holds_at_most_the_socket_cap_and_a_closed_socket_gives_its_place_back() {
    let user = "agentws-cap-test";
    let mut held: Vec<SocketSlot> = (0..MAX_SOCKETS_PER_USER)
        .map(|_| SocketSlot::take(user).unwrap())
        .collect();
    assert!(SocketSlot::take(user).is_none());
    assert!(SocketSlot::take("agentws-cap-other").is_some());
    held.pop();
    assert!(SocketSlot::take(user).is_some());
}

#[test]
fn browser_socket_negotiates_protocol_and_never_ignores_a_bad_ticket() {
    use super::t3::rpc_ticket;
    assert_eq!(rpc_ticket("orchestrationProtocol=2&ackWindow=4&frameParts=1"), Ok(None));
    assert_eq!(rpc_ticket("orchestrationProtocol=1"), Err(426));
    assert_eq!(rpc_ticket("wsTicket="), Err(401));
    assert_eq!(rpc_ticket("wsTicket=a&ws%54icket=b"), Err(401));
    assert_eq!(
        rpc_ticket("wsTicket=abc&orchestrationProtocol=2"),
        Ok(Some("abc".into()))
    );
}

#[test]
fn browser_rpc_ticket_is_bound_to_a_session_and_expires_once() {
    use super::t3::{Tickets, TTL};
    let now = std::time::Instant::now();
    let mut tickets = Tickets::default();
    let issued = tickets.issue("s".into(), now).unwrap();
    assert!(!tickets.consume(&issued, "other", now));
    let issued = tickets.issue("s".into(), now).unwrap();
    assert!(!tickets.consume(&issued, "s", now + TTL));
    let issued = tickets.issue("s".into(), now).unwrap();
    assert!(tickets.consume(&issued, "s", now));
    assert!(!tickets.consume(&issued, "s", now));
    for _ in 0..16 {
        tickets.issue("s".into(), now).unwrap();
    }
    assert_eq!(tickets.issue("s".into(), now), Err(429));
    assert!(tickets.issue("s".into(), now + TTL).is_ok());
}

#[test]
fn web_bundle_limits_paths_and_keeps_index_fresh() {
    use super::t3::asset;
    let root = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "agent-web").unwrap();
    let assets = root.join("assets");
    std::fs::create_dir(&assets).unwrap();
    std::fs::write(root.join("index.html"), "shell").unwrap();
    std::fs::write(assets.join("app-1234abcd.js"), "asset").unwrap();
    std::fs::write(assets.join("source.map"), "hidden").unwrap();
    for path in ["", "index.html", "project/thread", "project/thread/"] {
        let (mime, cache, data) = asset(&root, path).unwrap();
        assert!(mime.starts_with("text/html"));
        assert!(cache.contains("no-store"));
        assert_eq!(data, b"shell");
    }
    let (mime, cache, data) = asset(&root, "assets/app-1234abcd.js").unwrap();
    assert!(mime.starts_with("text/javascript"));
    assert!(cache.contains("immutable"));
    assert_eq!(data, b"asset");
    for path in [
        "/index.html",
        "assets/../index.html",
        "assets/%2e%2e/index.html",
        "assets/source.map",
        "assets/missing.js",
        ".env",
        "assets//file",
        "a\\b",
        "assets/bad",
    ] {
        assert!(asset(&root, path).is_none(), "{path}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("index.html"), assets.join("link.js")).unwrap();
        std::os::unix::fs::symlink(&assets, root.join("link")).unwrap();
        assert!(asset(&root, "assets/link.js").is_none());
        assert!(asset(&root, "link/app-1234abcd.js").is_none());
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn rpc_parts_keep_unicode_scalars_whole_and_mark_only_continuations() {
    let data = format!("{}{}", "a".repeat(48 * 1024 - 2), "🙂".repeat(30000));
    assert_eq!(super::parts(data.clone(), false), vec![data.clone()]);
    let parts = super::parts(data.clone(), true);
    assert!(parts.len() > 2);
    for (i, part) in parts.iter().enumerate() {
        assert!(part.len() <= 48 * 1024);
        assert_eq!(part.starts_with('\u{1e}'), i + 1 < parts.len());
    }
    let joined: String = parts.iter().map(|part| part.trim_start_matches('\u{1e}')).collect();
    assert_eq!(joined, data);
}
