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

use std::net::IpAddr;
use std::sync::Arc;

use axum::http::HeaderMap;
use moqui_core::web::address::{parse_cidrs, ClientAddressing};
use moqui_lib::node::MNode;

use super::{ci_credential, decode_path, Event, Glob, Guard, GuardConf};

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

pub(crate) fn guard(xml: &str, trusted: &str) -> Arc<Guard> {
    let node = MNode::parse_text("web-protection", xml).unwrap();
    let addressing = Arc::new(ClientAddressing::new("X-Forwarded-For", parse_cidrs(trusted, "test")));
    Arc::new(Guard::new(GuardConf::from_node(Some(&node), addressing)))
}

fn status(guard: &Guard, client: &str, method: &str, path: &str) -> u16 {
    let client = ip(client);
    match guard.check(client, client, "", method, path, &HeaderMap::new()) {
        Ok(()) => 200,
        Err(refused) => refused.response.status().as_u16(),
    }
}

#[test]
fn globs_match_url_patterns() {
    let glob = |pattern: &str| Glob::new(pattern).unwrap();
    assert!(glob("/.git/**").matches("/.git/config"));
    assert!(glob("/.git/**").matches("/.git"));
    assert!(!glob("/.git/**").matches("/x/.git/config"));
    assert!(glob("**/*.php").matches("/wp/xmlrpc.php"));
    assert!(glob("**/*.php").matches("/index.PHP"));
    assert!(!glob("**/*.php").matches("/apps/php"));
    assert!(glob("**/*.asp*").matches("/a/b/default.aspx"));
    assert!(glob("/Login/**").matches("/login/login"));
    assert!(glob("/rest/login").matches("/rest/login"));
    assert!(!glob("/rest/login").matches("/rest/login/x"));
    assert_eq!(decode_path("/%2e%67it/config"), "/.git/config");
    assert_eq!(decode_path("/a+b%zz"), "/a+b%zz");
}

#[test]
fn off_without_trusted_proxies_unless_enabled() {
    assert!(!guard(r#"<web-protection/>"#, "").conf().enabled);
    assert!(guard(r#"<web-protection/>"#, "10.0.0.0/8").conf().enabled);
    assert!(guard(r#"<web-protection enabled="true"/>"#, "").conf().enabled);
    assert!(
        !guard(r#"<web-protection enabled="false"/>"#, "10.0.0.0/8")
            .conf()
            .enabled
    );
    let off = guard(
        r#"<web-protection><rate-limit name="all" requests="1" burst="1"/></web-protection>"#,
        "",
    );
    for _ in 0..5 {
        assert_eq!(status(&off, "203.0.113.5", "GET", "/"), 200);
    }
}

/// SEC-WEB-07: a rate limit and a path rule match the screen path a request reaches as well as the path as sent, so a
/// `.`, `..`, empty, `~name=value` or escaped name does not take the request around them.
#[test]
fn a_limit_and_a_path_rule_match_the_screen_path_a_request_reaches() {
    let guard = guard(
        r#"<web-protection enabled="true">
                <rate-limit name="login" path="/Login/**" methods="POST" requests="1" seconds="60" burst="1"/>
                <path-rule name="tools" action="deny" path="/tools/**"/>
            </web-protection>"#,
        "",
    );
    for (client, path) in [
        ("203.0.113.11", "/Login/./login"),
        ("203.0.113.12", "/x/../Login/login"),
        ("203.0.113.13", "//Login//login"),
        ("203.0.113.14", "/~a=b/Login/login"),
        ("203.0.113.15", "/%4Cogin/login"),
    ] {
        assert_eq!(status(&guard, client, "POST", "/Login/login"), 200, "{path}");
        assert_eq!(status(&guard, client, "POST", path), 429, "{path}");
    }
    assert_eq!(status(&guard, "203.0.113.16", "GET", "/apps/../tools/x"), 404);
    assert_eq!(status(&guard, "203.0.113.16", "GET", "/~x=1/tools"), 404);
    assert_eq!(status(&guard, "203.0.113.16", "GET", "/tools-not/x"), 200);
}

#[test]
fn a_rate_limit_answers_429_past_its_burst_and_only_where_it_applies() {
    let guard = guard(
        r#"<web-protection enabled="true">
                <rate-limit name="all" requests="1" seconds="60" burst="3"/>
                <rate-limit name="login" path="/Login/**" methods="POST" requests="1" seconds="60" burst="1"/>
            </web-protection>"#,
        "",
    );
    assert_eq!(status(&guard, "203.0.113.5", "POST", "/Login/login"), 200);
    // the login limit refuses the second POST, and its refusal takes no token from the other limit
    assert_eq!(status(&guard, "203.0.113.5", "POST", "/Login/login"), 429);
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/Login/login"), 200);
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/apps"), 200);
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/apps"), 429);
    // another client has its own tokens
    assert_eq!(status(&guard, "203.0.113.6", "GET", "/apps"), 200);
    let client = ip("203.0.113.5");
    let refused = guard
        .check(client, client, "", "GET", "/", &HeaderMap::new())
        .err()
        .unwrap();
    let retry: u64 = refused.response.headers()["retry-after"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=60).contains(&retry), "{retry}");
}

/// An `anonymous="true"` limit counts only the requests with no `Authorization`, `api_key` or `login_key` header: a
/// clone of a public repository, not a signed-in client's (docs/interfaces/Git-Hosting.md, Access).
#[test]
fn an_anonymous_rate_limit_counts_only_requests_without_credentials() {
    let guard = guard(
        r#"<web-protection enabled="true">
                <rate-limit name="git-anonymous" path="/git/**,**/info/refs" anonymous="true" requests="1"
                        seconds="60" burst="2"/>
            </web-protection>"#,
        "",
    );
    let client = ip("203.0.113.5");
    let with = |name: &'static str, value: &'static str| {
        let mut headers = HeaderMap::new();
        headers.insert(name, value.parse().unwrap());
        guard
            .check(client, client, "", "GET", "/git/code.git/info/refs", &headers)
            .map_or_else(|refused| refused.response.status().as_u16(), |()| 200)
    };
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/git/code.git/info/refs"), 200);
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/moqui/mr-moqui/info/refs"), 200);
    assert_eq!(
        status(&guard, "203.0.113.5", "POST", "/git/code.git/git-upload-pack"),
        429
    );
    // the same client with credentials is not counted, whatever kind they are
    for _ in 0..3 {
        assert_eq!(with("authorization", "Basic am9objpzZWNyZXQ="), 200);
    }
    assert_eq!(with("api_key", "k"), 200);
    assert_eq!(with("login_key", "k"), 200);
    // and its requests took no token: it is still refused without them, and other paths are not limited
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/git/code.git/info/refs"), 429);
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/apps"), 200);
}

/// A path rule is asked again for the path a request is served at when that is not the path it came with (git at a
/// page's URL, served under `/git/`): an operator's deny of `/git/**` stops it too.
#[test]
fn a_path_rule_denies_the_path_a_request_is_served_at() {
    let guard = guard(
        r#"<web-protection enabled="true">
                <path-rule name="no-git" action="deny" path="/git/**"/>
                <client-rule name="office" action="exempt" cidr="198.51.100.0/24"/>
            </web-protection>"#,
        "",
    );
    let served = |client: &str, path: &str| {
        guard
            .check_served_path(ip(client), "", path)
            .map_or_else(|refused| refused.response.status().as_u16(), |()| 200)
    };
    // the page's URL passes the rules by its own path
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/moqui/mr-moqui/info/refs"), 200);
    assert_eq!(served("203.0.113.5", "/git/moqui/mr-moqui/info/refs"), 404);
    assert_eq!(served("203.0.113.5", "/%67it/moqui/mr-moqui/info/refs"), 404);
    assert_eq!(served("203.0.113.5", "/moqui/mr-moqui"), 200);
    assert_eq!(served("198.51.100.7", "/git/moqui/mr-moqui/info/refs"), 200);
    assert_eq!(guard.counts.denied.load(std::sync::atomic::Ordering::Relaxed), 2);
}

#[test]
fn rules_deny_by_client_method_path_and_agent_and_exempt_skips_them() {
    let guard = guard(
        r#"<web-protection enabled="true">
                <requests methods="GET,POST"/>
                <client-rule action="exempt" cidr="127.0.0.0/8"/>
                <client-rule action="deny" cidr="198.51.100.0/24, nope"/>
                <path-rule action="deny" path="/.env,/.git/**,**/*.php"/>
                <user-agent-rule action="deny" contains="sqlmap"/>
            </web-protection>"#,
        "",
    );
    assert_eq!(status(&guard, "198.51.100.9", "GET", "/"), 403);
    assert_eq!(status(&guard, "203.0.113.5", "DELETE", "/"), 405);
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/%2Eenv"), 404);
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/x/index.php"), 404);
    assert_eq!(status(&guard, "127.0.0.1", "GET", "/x/index.php"), 200);
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/apps"), 200);
    let mut headers = HeaderMap::new();
    headers.insert("user-agent", "sqlmap/1.7".parse().unwrap());
    let client = ip("203.0.113.5");
    let refused = guard.check(client, client, "", "GET", "/apps", &headers).err().unwrap();
    assert_eq!(refused.response.status(), 403);
    assert_eq!(refused.response.headers()["connection"], "close");
}

#[test]
fn events_past_a_threshold_ban_the_client_and_its_connections() {
    let guard = guard(
        r#"<web-protection enabled="true">
                <ban name="auth-failure" events="auth-failure" threshold="3" window-seconds="600" duration-seconds="900"/>
            </web-protection>"#,
        "",
    );
    let client = ip("203.0.113.5");
    guard.record(client, Event::AuthFailure);
    guard.record(client, Event::AuthFailure);
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/"), 200);
    assert!(guard.admit(client).is_some());
    guard.record(client, Event::AuthFailure);
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/"), 403);
    assert!(guard.admit(client).is_none());
    // a rate-limited event does not count toward this ban
    assert_eq!(status(&guard, "203.0.113.6", "GET", "/"), 200);
    assert!(
        guard.metrics().contains("edge_banned_clients 1\n"),
        "{}",
        guard.metrics()
    );
}

#[test]
fn connections_per_client_are_capped_and_given_back() {
    let guard = guard(
        r#"<web-protection enabled="true"><connections max-per-client="2"/></web-protection>"#,
        "10.0.0.0/8",
    );
    let client = ip("203.0.113.5");
    let first = guard.admit(client).unwrap();
    let _second = guard.admit(client).unwrap();
    assert!(guard.admit(client).is_none());
    drop(first);
    assert!(guard.admit(client).is_some());
    // a trusted proxy carries many clients and is not capped
    let proxy = ip("10.0.0.2");
    let held: Vec<_> = (0..5).map(|_| guard.admit(proxy).unwrap()).collect();
    assert_eq!(held.len(), 5);
}

#[test]
fn ipv6_clients_share_their_prefix() {
    let guard = guard(
        r#"<web-protection enabled="true"><rate-limit name="all" requests="1" seconds="60" burst="1"/></web-protection>"#,
        "",
    );
    assert_eq!(status(&guard, "2001:db8:1:2::10", "GET", "/"), 200);
    assert_eq!(status(&guard, "2001:db8:1:2::99", "GET", "/"), 429);
    assert_eq!(status(&guard, "2001:db8:1:3::10", "GET", "/"), 200);
}

/// SEC-WEB-83: a new client takes the place of an idle one when the table is full, so it is still limited; with no
/// idle client to drop (each has a connection or a ban) it is refused, never served without the limits.
#[test]
fn a_full_table_drops_an_idle_client_and_refuses_when_none_is_idle() {
    let guard = guard(
        r#"<web-protection enabled="true" max-tracked-clients="1">
                <rate-limit name="all" requests="1" seconds="60" burst="1"/>
            </web-protection>"#,
        "",
    );
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/"), 200);
    assert_eq!(status(&guard, "203.0.113.6", "GET", "/"), 200);
    assert_eq!(status(&guard, "203.0.113.6", "GET", "/"), 429);
    // 203.0.113.6 is idle, so the next new client takes its place and is limited in turn
    let slot = guard.admit(ip("203.0.113.7")).expect("admitted");
    assert_eq!(status(&guard, "203.0.113.7", "GET", "/"), 200);
    assert_eq!(status(&guard, "203.0.113.7", "GET", "/"), 429);
    // 203.0.113.7 holds a connection: no client is idle, so a new one is refused
    assert_eq!(status(&guard, "203.0.113.8", "GET", "/"), 503);
    assert!(guard.admit(ip("203.0.113.8")).is_none());
    assert!(guard.metrics().contains("edge_untracked 2\n"), "{}", guard.metrics());
    drop(slot);
    assert_eq!(status(&guard, "203.0.113.8", "GET", "/"), 200);
}

/// SEC-WEB-83: a table full of bans makes room for a new client by a ban (the one that ends soonest in the first shard
/// that has one), so bans of many addresses do not refuse every other client; the new client is limited as any is.
#[test]
fn a_table_full_of_bans_drops_a_ban_for_a_new_client() {
    let guard = guard(
        r#"<web-protection enabled="true" max-tracked-clients="2">
                <rate-limit name="all" requests="1" seconds="60" burst="1"/>
                <ban name="auth-failure" events="auth-failure" threshold="1" window-seconds="600" duration-seconds="900"/>
                <ban name="denied" events="denied" threshold="1" window-seconds="600" duration-seconds="60"/>
            </web-protection>"#,
        "",
    );
    // 203.0.113.30 is banned for 900 seconds, 203.0.113.31 for 60: the table holds only bans
    guard.record(ip("203.0.113.30"), Event::AuthFailure);
    guard.record(ip("203.0.113.31"), Event::Denied);
    assert_eq!(status(&guard, "203.0.113.30", "GET", "/"), 403);
    assert_eq!(status(&guard, "203.0.113.31", "GET", "/"), 403);
    // a new client is served, limited, in the place of one ban; the other stays
    assert_eq!(status(&guard, "203.0.113.32", "GET", "/"), 200);
    assert_eq!(status(&guard, "203.0.113.32", "GET", "/"), 429);
    let banned = ["203.0.113.30", "203.0.113.31"]
        .iter()
        .filter(|client| {
            guard
                .check(ip(client), ip(client), "", "GET", "/", &HeaderMap::new())
                .is_err()
        })
        .count();
    assert!(banned >= 1, "one ban stays");
    // a second new client within the second goes straight to the bans
    assert!(guard.admit(ip("203.0.113.33")).is_some());
    assert!(guard.metrics().contains("edge_untracked 0\n"), "{}", guard.metrics());
}

/// SSH through web protection (plans/archive/Runtime-Config.md §3.9): its password sign-ins count toward the rate limits of a
/// POST of the web sign-in form (not a host's own, and not another path's), its refused ones toward `auth-failure`'s
/// ban, and a banned or denied address is refused at accept and at each sign-in, while another address is not. They run
/// with the web's per-client parts off (no trusted proxies, `enabled` empty), and only `enabled="false"` turns them
/// off; an exempt address and a trusted proxy's are never limited or banned.
#[test]
fn ssh_sign_ins_count_toward_the_login_limit_and_the_auth_failure_ban() {
    let guard = guard(
        r#"<web-protection enabled="">
                <rate-limit name="login" methods="POST" path="/Login/**" requests="3" seconds="60" burst="3"/>
                <rate-limit name="git" path="/git/**" requests="1" seconds="60" burst="1"/>
                <rate-limit name="shop" host="shop.example.com" requests="1" seconds="60" burst="1"/>
                <ban name="auth-failure" events="auth-failure" threshold="3" window-seconds="600" duration-seconds="900"/>
                <client-rule name="office" action="exempt" cidr="198.51.100.0/24"/>
                <client-rule name="blocked" action="deny" cidr="192.0.2.0/24"/>
            </web-protection>"#,
        "",
    );
    let client = ip("203.0.113.40");
    assert!(guard.ssh_admits(client));
    for _ in 0..3 {
        assert_eq!(
            guard.ssh_login(client),
            Ok(()),
            "within the login limit; git's and the shop's do not count"
        );
    }
    let Err(wait) = guard.ssh_login(client) else {
        panic!("past the login limit");
    };
    assert!(wait >= 1, "{wait}");
    // refused sign-ins ban the address: refused at accept and at a sign-in, for the ban's time
    assert!(!guard.conf().enabled, "the web's per-client parts are off");
    let other = ip("203.0.113.41");
    for _ in 0..3 {
        guard.ssh_auth_failure(other);
    }
    assert!(!guard.ssh_admits(other));
    let Err(left) = guard.ssh_login(other) else {
        panic!("a banned address signs in");
    };
    assert!(left > 800 && left <= 900, "{left}");
    // a denied address is refused at accept; an exempt one is never limited
    assert!(!guard.ssh_admits(ip("192.0.2.9")));
    let office = ip("198.51.100.7");
    for _ in 0..10 {
        guard.ssh_auth_failure(office);
        assert_eq!(guard.ssh_login(office), Ok(()));
    }
    assert!(guard.ssh_admits(office));
    // a TCP load balancer in front of SSH, named in trusted-proxies: its users share its address, so it is neither
    // limited nor banned, by SSH or the web
    let behind = self::guard(
        r#"<web-protection>
                <rate-limit name="login" methods="POST" path="/Login/**" requests="1" seconds="60" burst="1"/>
                <ban name="auth-failure" events="auth-failure" threshold="2" window-seconds="600" duration-seconds="900"/>
            </web-protection>"#,
        "10.0.0.0/8",
    );
    let balancer = ip("10.0.0.5");
    for _ in 0..5 {
        assert_eq!(behind.ssh_login(balancer), Ok(()));
        behind.ssh_auth_failure(balancer);
        behind.record(balancer, Event::AuthFailure);
    }
    assert!(behind.ssh_admits(balancer));
    // written off: nothing
    let off = self::guard(
        r#"<web-protection enabled="false">
                <ban name="auth-failure" events="auth-failure" threshold="1" window-seconds="600" duration-seconds="900"/>
            </web-protection>"#,
        "",
    );
    for _ in 0..10 {
        off.ssh_auth_failure(client);
        assert_eq!(off.ssh_login(client), Ok(()));
    }
    assert!(off.ssh_admits(client));
}

#[test]
fn the_default_conf_is_off_until_there_are_trusted_proxies() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime/components/base/framework/conf/MoquiDefaultConf.xml"
    ))
    .unwrap();
    let node = super::protection_node(&text);
    assert!(node.is_some(), "MoquiDefaultConf.xml has a web-protection");
    let off = GuardConf::from_node(node.as_ref(), Arc::new(ClientAddressing::default()));
    assert!(!off.enabled);
    let behind = Arc::new(ClientAddressing::new("X-Real-IP", parse_cidrs("10.0.0.0/8", "test")));
    let on = GuardConf::from_node(node.as_ref(), behind);
    assert!(on.enabled);
    let names: Vec<&str> = on.rate_limits.iter().map(|limit| limit.name.as_str()).collect();
    assert_eq!(names, ["all", "login", "git-anonymous"]);
    // git with no credentials, under /git/ and at a page's URL; a page is not counted
    let git = &on.rate_limits[2];
    assert!(git.anonymous);
    for path in [
        "/git/moqui/mr-moqui.git/info/refs",
        "/moqui/mr-moqui/info/refs",
        "/moqui/mr-moqui.git/git-upload-pack",
        "/moqui/mr-moqui.git/info/lfs/objects/batch",
    ] {
        assert!(git.applies("", "POST", path, false), "{path}");
        assert!(!git.applies("", "POST", path, true), "{path}");
    }
    assert!(!git.applies("", "GET", "/moqui/mr-moqui/-/issues", false));
    // the password and code checks, a second factor's code and its sending included, with the extra path a screen
    // walk keeps (SEC-WEB-87)
    let login = &on.rate_limits[1];
    for path in [
        "/rest/login",
        "/rest/verifyOtp",
        "/rest/verifyOtp/x",
        "/rest/sendOtp",
        "/rest/sendOtp/x",
        "/SecondFactor/verifyUserAuthcFactor",
        "/SecondFactor/useRecoveryCode",
        "/FactorRecovery/cancelRecovery",
        "/rest/s1/pass/v1/sites/100/account/factorrecovery",
    ] {
        assert!(login.applies("", "POST", path, false), "{path}");
    }
    assert!(!login.applies("", "GET", "/rest/verifyOtp", false));
    assert_eq!(on.bans.len(), 3);
    assert!(on
        .bans
        .iter()
        .any(|ban| ban.name == "ci-token-failure" && ban.events == [Event::CiTokenFailure]));
    let exempt = |address: &str| {
        on.client_rules
            .iter()
            .any(|rule| !rule.deny && rule.cidrs.iter().any(|range| range.contains(ip(address))))
    };
    assert!(exempt("127.0.0.1"));
    assert!(exempt("::1"));
    let denied = |path: &str| {
        on.path_rules
            .iter()
            .any(|rule| rule.globs.iter().any(|glob| glob.matches(path)))
    };
    assert!(denied("/.env"));
    assert!(!denied("/apps/system"));
    // the standard methods and those /dav serves (SEC-WEB-89)
    assert_eq!(on.methods.len(), 15);
    assert!(on.methods.iter().any(|method| method == "PROPFIND"));
    assert!(!on.methods.iter().any(|method| method == "TRACE"));
    assert_eq!(on.max_per_client, 64);
    assert_eq!(on.queue_timeout, Some(std::time::Duration::from_secs(10)));
    assert_eq!(on.retry_after, 5);
    let limits = crate::http::ListenLimits::from_node(node.as_ref());
    assert_eq!(limits.max_uri, 8192);
    assert_eq!(limits.max_header_bytes, 65536);
    assert_eq!(limits.max_headers, 100);
}

#[test]
fn bad_entries_are_left_out_and_the_rest_apply() {
    let guard = guard(
        r#"<web-protection enabled="true">
                <rate-limit name="bad" requests="many"/>
                <rate-limit name="off" requests="1" burst="1" enabled="false"/>
                <rate-limit name="good" requests="1" seconds="60" burst="1"/>
                <ban name="bad" events="nonsense" threshold="1" window-seconds="1" duration-seconds="1"/>
            </web-protection>"#,
        "",
    );
    assert_eq!(guard.conf().rate_limits.len(), 1);
    assert!(guard.conf().bans.is_empty());
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/"), 200);
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/"), 429);
}

/// A conf reload gives the guard new rules in place (plans/archive/Component-Deploy.md): a client seen before counts against
/// the new rate limit, whose window starts again, with no index past the old rule count.
#[test]
fn replaced_rules_apply_to_clients_already_seen() {
    let guard = guard(
        r#"<web-protection enabled="true"><rate-limit name="all" requests="1" seconds="60" burst="1"/></web-protection>"#,
        "",
    );
    assert_eq!(status(&guard, "203.0.113.9", "GET", "/"), 200);
    assert_eq!(status(&guard, "203.0.113.9", "GET", "/"), 429);
    let node = MNode::parse_text(
        "web-protection",
        r#"<web-protection enabled="true">
                <rate-limit name="all" requests="100" seconds="60" burst="100"/>
                <rate-limit name="form" path="/r/*/submit" methods="POST" requests="1" seconds="60" burst="1"/>
            </web-protection>"#,
    )
    .unwrap();
    let addressing = Arc::new(ClientAddressing::new("X-Forwarded-For", parse_cidrs("", "test")));
    guard.replace_conf(GuardConf::from_node(Some(&node), addressing));
    assert_eq!(guard.conf().rate_limits.len(), 2);
    assert_eq!(status(&guard, "203.0.113.9", "GET", "/"), 200);
    assert_eq!(status(&guard, "203.0.113.9", "POST", "/r/a/submit"), 200);
    assert_eq!(status(&guard, "203.0.113.9", "POST", "/r/a/submit"), 429);
}

fn status_for(guard: &Guard, host: &str, client: &str, path: &str) -> u16 {
    let client = ip(client);
    match guard.check(client, client, host, "GET", path, &HeaderMap::new()) {
        Ok(()) => 200,
        Err(refused) => refused.response.status().as_u16(),
    }
}

/// A rule with `host` applies to that host's requests only, on top of the rules without one, so one site is stricter
/// than another (plans/archive/Edge-Node2.md §4.3); each rule counts what it refused.
#[test]
fn a_rule_for_a_host_makes_that_site_stricter() {
    let guard = guard(
        r#"<web-protection enabled="true">
                <rate-limit name="all" requests="1" seconds="60" burst="5"/>
                <rate-limit name="shop" host="shop.example.com" requests="1" seconds="60" burst="1"/>
                <path-rule name="shop-admin" host="*.example.com" action="deny" path="/admin/**"/>
                <client-rule name="shop-office" host="shop.example.com" action="deny" cidr="198.51.100.0/24"/>
                <user-agent-rule host="forum.example.com" action="deny" contains="crawler"/>
            </web-protection>"#,
        "",
    );
    // the shop's limit refuses its second request; another host has only the general limit
    assert_eq!(status_for(&guard, "shop.example.com", "203.0.113.5", "/"), 200);
    assert_eq!(status_for(&guard, "shop.example.com", "203.0.113.5", "/"), 429);
    assert_eq!(status_for(&guard, "forum.example.com", "203.0.113.6", "/"), 200);
    assert_eq!(status_for(&guard, "forum.example.com", "203.0.113.6", "/"), 200);
    // a wildcard host: any name under it, not the parent itself nor a name that only ends the same
    assert_eq!(status_for(&guard, "forum.example.com", "203.0.113.7", "/admin/x"), 404);
    assert_eq!(status_for(&guard, "example.com", "203.0.113.7", "/admin/x"), 200);
    assert_eq!(status_for(&guard, "badexample.com", "203.0.113.8", "/admin/x"), 200);
    // a client rule for one host refuses there only, and not the connection, which names no host yet
    assert_eq!(status_for(&guard, "shop.example.com", "198.51.100.4", "/"), 403);
    assert_eq!(status_for(&guard, "forum.example.com", "198.51.100.4", "/"), 200);
    assert!(guard.admit(ip("198.51.100.4")).is_some());
    let mut headers = HeaderMap::new();
    headers.insert("user-agent", "SomeCrawler/1".parse().unwrap());
    let client = ip("203.0.113.20");
    assert!(guard
        .check(client, client, "forum.example.com", "GET", "/", &headers)
        .is_err());
    assert!(guard
        .check(client, client, "shop.example.com", "GET", "/", &headers)
        .is_ok());
    // what each refused, in the report
    let report = guard.report();
    let count = |name: &str| {
        report["rules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|rule| rule["name"] == name)
            .unwrap_or_else(|| panic!("{name}: {report}"))["count"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(count("shop"), 1);
    assert_eq!(count("all"), 0);
    assert_eq!(count("path-rule shop-admin"), 1);
    assert_eq!(count("client-rule shop-office"), 1);
    assert_eq!(count("user-agent-rule #1"), 1);
    let shop = report["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|rule| rule["name"] == "shop")
        .unwrap()
        .clone();
    assert_eq!(shop["hosts"], "shop.example.com");
}

#[test]
fn the_request_host_is_read_without_its_port() {
    assert_eq!(super::request_host("Shop.Example.com:8443"), "shop.example.com");
    assert_eq!(super::request_host("shop.example.com."), "shop.example.com");
    assert_eq!(super::request_host("[2001:db8::1]:443"), "[2001:db8::1]");
    assert_eq!(super::request_host(""), "");
}

/// A `Host` whose port is not digits is refused before the rules read it: the rules would take `shop.example:x` for a
/// host of its own, and the screens cut it at the colon and serve `shop.example` (SEC-WEB-82).
#[test]
fn a_host_whose_port_is_not_digits_is_refused() {
    for good in [
        "shop.example",
        "shop.example:8443",
        "shop.example:",
        "[2001:db8::1]",
        "[2001:db8::1]:443",
        "",
    ] {
        assert!(super::host_port_valid(good), "{good}");
    }
    for bad in [
        "shop.example:x",
        "shop.example:80x",
        "shop.example:80:81",
        "[2001:db8::1]x",
        "[2001:db8::1]:a",
        "[::1",
    ] {
        assert!(!super::host_port_valid(bad), "{bad}");
    }
}

/// A ban started here is told ([`super::Guard::set_notifier`]); one told by another node is applied, never to a
/// trusted proxy or an exempt client; one a paired node told holds for its hosts only; a lift ends them.
#[test]
fn shared_bans_are_told_applied_scoped_and_lifted() {
    let guard = guard(
        r#"<web-protection enabled="true">
                <ban name="denied" events="denied" threshold="1" window-seconds="60" duration-seconds="600"/>
                <path-rule action="deny" path="/.env"/>
                <client-rule action="exempt" cidr="192.0.2.0/24"/>
            </web-protection>"#,
        "10.0.0.0/8",
    );
    let told = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let telling = std::sync::Arc::clone(&told);
    guard.set_notifier(std::sync::Arc::new(move |notice: &super::BanNotice| {
        telling.lock().unwrap().push(notice.clone());
    }));
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/.env"), 404);
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/"), 403);
    {
        let told = told.lock().unwrap();
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].address, ip("203.0.113.5"));
        assert_eq!(told[0].seconds, 600);
        assert!(!told[0].lift);
    }
    // another member's ban: applied here, and not told on
    assert!(guard.apply_shared(ip("203.0.113.6"), 60, "member m-2: auth", None));
    assert_eq!(status(&guard, "203.0.113.6", "GET", "/"), 403);
    assert!(guard.admit(ip("203.0.113.6")).is_none());
    assert_eq!(told.lock().unwrap().len(), 1);
    // never a trusted proxy or an exempt client, and not for no time
    assert!(!guard.apply_shared(ip("10.1.2.3"), 60, "member m-2: auth", None));
    assert!(!guard.apply_shared(ip("192.0.2.9"), 60, "member m-2: auth", None));
    assert!(!guard.apply_shared(ip("203.0.113.7"), 0, "member m-2: auth", None));
    // a paired node's ban holds for its own hosts only
    assert!(guard.apply_shared(ip("203.0.113.8"), 60, "node local-1: auth", Some("local-1")));
    assert!(guard.banned_for("local-1", ip("203.0.113.8")));
    assert!(!guard.banned_for("local-2", ip("203.0.113.8")));
    assert_eq!(status(&guard, "203.0.113.8", "GET", "/"), 200);
    let report = guard.report();
    let bans = report["bans"].as_array().unwrap();
    assert_eq!(bans.len(), 3, "{report}");
    assert!(bans
        .iter()
        .any(|ban| ban["address"] == "203.0.113.8" && ban["node"] == "local-1"));
    assert!(bans
        .iter()
        .any(|ban| ban["address"] == "203.0.113.6" && ban["source"] == "member m-2: auth"));
    // the node's lift ends only its own; an operator's lift ends every ban of the address and is told
    assert!(!guard.lift(ip("203.0.113.6"), Some("local-1"), false));
    assert!(guard.lift(ip("203.0.113.8"), Some("local-1"), false));
    assert!(!guard.banned_for("local-1", ip("203.0.113.8")));
    assert!(guard.lift(ip("203.0.113.5"), None, true));
    assert_eq!(status(&guard, "203.0.113.5", "GET", "/"), 200);
    let told = told.lock().unwrap();
    assert_eq!(told.len(), 2);
    assert!(told[1].lift);
}

/// A CI token found good (by the CI endpoints or the git server, [`Guard::ci_token_verified`]) is counted by its token,
/// not its address: no rate limit applies to its requests to the runner REST or git HTTP on that host. A made-up
/// well-formed token is limited by address as any request; so is a good one at another host, on another path, at a
/// path the router does not send to those handlers (`%` escapes, `.` and `..` segments), and once it was refused.
#[test]
fn only_a_ci_token_found_good_passes_the_rate_limits_by_its_token() {
    let guard = guard(
        r#"<web-protection enabled="true"><rate-limit name="all" requests="1" seconds="60" burst="1"/></web-protection>"#,
        "",
    );
    let hex = "0123456789abcdef".repeat(4);
    let with = |authorization: &str| {
        let mut headers = HeaderMap::new();
        headers.insert(axum::http::header::AUTHORIZATION, authorization.parse().unwrap());
        headers
    };
    let check = |client: &str, host: &str, path: &str, headers: &HeaderMap| match guard.check(
        ip(client),
        ip(client),
        host,
        "POST",
        path,
        headers,
    ) {
        Ok(()) => 200,
        Err(refused) => refused.response.status().as_u16(),
    };
    // a made-up token, well formed, is counted by its address
    let fake = with(&format!("Bearer mqcr_{}", "f".repeat(64)));
    assert_eq!(check("203.0.113.10", "ci.example.com", "/ci/runner/claim", &fake), 200);
    assert_eq!(check("203.0.113.10", "ci.example.com", "/ci/runner/claim", &fake), 429);

    for (index, prefix) in ["mqcj_", "mqcr_", "mqcp_"].into_iter().enumerate() {
        let token = format!("{prefix}{hex}");
        let bearer = with(&format!("Bearer {token}"));
        guard.ci_token_verified("ci.example.com", &token);
        let client = format!("203.0.113.{}", 20 + index);
        for _ in 0..5 {
            assert_eq!(
                check(&client, "ci.example.com", "/ci/runner/jobs/j1/log", &bearer),
                200,
                "{prefix}"
            );
        }
    }
    // git's Basic, the job token as its password, for the job's fetch
    use base64::Engine as _;
    let job = format!("mqcj_{hex}");
    let basic = with(&format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("x:{job}"))
    ));
    assert_eq!(
        ci_credential("/git/acme/widget.git/git-upload-pack", &basic).as_deref(),
        Some(job.as_str())
    );
    for _ in 0..3 {
        assert_eq!(
            check(
                "203.0.113.30",
                "ci.example.com",
                "/git/acme/widget.git/git-upload-pack",
                &basic
            ),
            200
        );
    }
    // another host, another path, a path a screen resolves elsewhere: by address
    let bearer = with(&format!("Bearer {job}"));
    for (index, (host, path)) in [
        ("other.example.com", "/ci/runner/jobs/j1/log"),
        ("ci.example.com", "/apps/x"),
        ("ci.example.com", "/ci%2Frunner/../Login/login"),
        ("ci.example.com", "/ci/runner/../Login/login"),
        ("ci.example.com", "/ci/runner/./jobs/j1/log"),
        ("ci.example.com", "/git/%2e%2e/Login/login"),
    ]
    .into_iter()
    .enumerate()
    {
        let client = format!("203.0.113.{}", 40 + index);
        assert_eq!(check(&client, host, path, &bearer), 200, "{host}{path}: the first");
        assert_eq!(check(&client, host, path, &bearer), 429, "{host}{path}");
    }
    // a token refused since (its job ended) is counted by address again
    guard.ci_token_failed("ci.example.com", &job);
    assert_eq!(
        check("203.0.113.50", "ci.example.com", "/ci/runner/jobs/j1/log", &bearer),
        200
    );
    assert_eq!(
        check("203.0.113.50", "ci.example.com", "/ci/runner/jobs/j1/log", &bearer),
        429
    );
    // not a CI token: none
    for header in [
        format!("Bearer mqcx_{hex}"),
        format!("Bearer mqcj_{}", &hex[1..]),
        format!("Bearer mqcj_{}", hex.to_uppercase()),
        "Bearer mqcj_".to_string(),
    ] {
        assert_eq!(ci_credential("/ci/runner/claim", &with(&header)), None, "{header}");
    }
    assert_eq!(ci_credential("/ci/runner/claim", &HeaderMap::new()), None);
}

/// A well-formed CI token that was not known counts toward a ban of its own (`ci-token-failure`), apart from the
/// `auth-failure` ban.
#[test]
fn unknown_ci_tokens_count_toward_their_own_ban() {
    let guard = guard(
        r#"<web-protection enabled="true">
            <ban name="auth-failure" events="auth-failure" threshold="2" window-seconds="600" duration-seconds="900"/>
            <ban name="ci-token-failure" events="ci-token-failure" threshold="4" window-seconds="600" duration-seconds="900"/>
        </web-protection>"#,
        "",
    );
    let client = ip("203.0.113.60");
    for _ in 0..3 {
        guard.record(client, Event::CiTokenFailure);
    }
    assert_eq!(status(&guard, "203.0.113.60", "GET", "/"), 200, "three, under four");
    guard.record(client, Event::CiTokenFailure);
    assert_eq!(status(&guard, "203.0.113.60", "GET", "/"), 403, "banned at four");
}

#[test]
fn load_shedding_enforces_503_with_headers_exempts_probes_and_never_bans() {
    let guard = guard(
        r#"<web-protection enabled="true">
            <load-shedding mode="enforce" cpu-trip="0.85" cpu-release="0.65" cpu-alpha="1.0"
                queue-wait-trip-ms="2000" queue-wait-release-ms="500" step-seconds="7" retry-after="9"/>
            <ban name="abuse" events="rate-limited,denied" threshold="2" window-seconds="60" duration-seconds="300"/>
            <client-rule name="loopback" action="exempt" cidr="127.0.0.0/8,::1"/>
        </web-protection>"#,
        "",
    );
    let surger = ip("203.0.113.71");
    let steady = ip("203.0.113.72");
    let loopback = ip("127.0.0.1");
    let headers = HeaderMap::new();
    for _ in 0..50 {
        assert!(guard.check_load(surger, "", "/apps", &headers).is_ok());
    }
    for _ in 0..5 {
        assert!(guard.check_load(steady, "", "/apps", &headers).is_ok());
    }
    guard.tick_shedder(std::time::Instant::now(), Some(0.95));

    // Surger is shed with 503 + Retry-After + X-Moqui-Overload, while steady passes.
    let Err(refused) = guard.check_load(surger, "", "/apps", &headers) else {
        panic!("surger should be shed");
    };
    assert_eq!(refused.response.status(), 503);
    assert_eq!(
        refused.response.headers().get(axum::http::header::RETRY_AFTER).unwrap(),
        "9"
    );
    assert_eq!(
        refused.response.headers().get(crate::shed::OVERLOAD_HEADER).unwrap(),
        crate::shed::OVERLOAD_VALUE
    );
    assert!(guard.check_load(steady, "", "/apps", &headers).is_ok());

    // Probes and exempt loopback clients are never shed here; the OTLP receiver's paths are when it does not take the
    // request (`http/serve.rs` asks it first).
    for path in ["/health", "/metrics"] {
        assert!(guard.check_load(surger, "", path, &headers).is_ok(), "{path}");
    }
    assert!(guard.check_load(loopback, "", "/apps", &headers).is_ok());
    // A request to the OTLP receiver that shows no key known to be good is its client's.
    #[cfg(feature = "telemetry")]
    {
        use crate::shed::Decision;
        assert!(matches!(guard.client_load(surger, 0), Decision::Shed { .. }));
        assert!(matches!(guard.client_load(steady, 0), Decision::Allow));
        assert!(matches!(guard.client_load(loopback, 0), Decision::Allow));
    }
    // SEC-CLU-201: the cluster's paths are its own listener's, so here they shed as any other does
    for path in ["/cluster/cache", "/cluster/none", "/v1/traces"] {
        assert!(guard.check_load(surger, "", path, &headers).is_err(), "{path}");
    }

    // Repeated load shedding never triggers a ban.
    for _ in 0..5 {
        assert!(guard.check_load(surger, "", "/apps", &headers).is_err());
    }
    assert_eq!(status(&guard, "203.0.113.71", "GET", "/apps"), 200);

    // Shadow mode notes the decision without refusing.
    let shadow = guard_conf(
        r#"<web-protection enabled="true">
            <load-shedding mode="shadow" cpu-trip="0.85" cpu-release="0.65" cpu-alpha="1.0"/>
        </web-protection>"#,
        "",
    );
    guard.replace_conf(shadow);
    guard.tick_shedder(
        std::time::Instant::now() + std::time::Duration::from_secs(1),
        Some(0.95),
    );
    let note = guard
        .check_load(surger, "", "/apps", &headers)
        .ok()
        .flatten()
        .expect("shadow mode annotates shed decision without refusing");
    assert!(note.cpu_ewma >= 0.85);
}

fn guard_conf(protection: &str, proxies: &str) -> GuardConf {
    let addressing = Arc::new(moqui_core::web::address::ClientAddressing::new(
        "",
        moqui_core::web::address::parse_cidrs(proxies, "test"),
    ));
    let node = moqui_lib::node::MNode::parse_shared("web-protection", protection).unwrap();
    GuardConf::from_node(Some(&node), addressing)
}
