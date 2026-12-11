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

use std::path::PathBuf;

use super::{check_launch, AccountKind};
use crate::host::{HostError, LaunchSpec, ProcessHost};

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agent-code-account-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn spec(home: &std::path::Path, env: &[(&str, &str)]) -> LaunchSpec {
    let mut all = vec![("HOME".to_string(), home.display().to_string())];
    all.extend(env.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())));
    LaunchSpec {
        program: "/bin/true".into(),
        args: vec![],
        cwd: home.to_path_buf(),
        env: all,
        pass_env: vec![],
    }
}

/// CO-AUTH-POD: a subscription token in the launch environment gives no start, under any name.
#[test]
fn co_auth_pod_a_subscription_token_in_the_environment_gives_no_start() {
    let home = dir("pod");
    let host = ProcessHost::new(home.join("logs"), 4);
    for env in [
        vec![("CLAUDE_CODE_OAUTH_TOKEN", "anything")],
        vec![("ANTHROPIC_API_KEY", "sk-ant-oat01-abc")],
        vec![("SOME_NAME", "  sk-ant-oat01-abc")],
    ] {
        let launch = spec(&home, &env);
        assert!(check_launch(&launch).is_err(), "{env:?}");
        assert!(
            matches!(host.spawn(&launch, "s1"), Err(HostError::Account(_))),
            "{env:?}"
        );
        assert_eq!(host.running(), 0, "a refused launch takes no slot");
    }
    let mut passes = spec(&home, &[]);
    passes.pass_env = vec!["CLAUDE_*"];
    assert!(check_launch(&passes).is_err(), "a prefix that covers the token name");
    passes.pass_env = vec!["CLAUDE_CODE_OAUTH_TOKEN"];
    assert!(check_launch(&passes).is_err());
    let api = spec(&home, &[("ANTHROPIC_API_KEY", "sk-ant-api03-abc")]);
    assert_eq!(check_launch(&api), Ok(()), "an API key starts");
}

/// CO-AUTH-POD: a subscription sign-in file in the account home gives no start.
#[test]
fn a_subscription_sign_in_file_in_the_account_home_gives_no_start() {
    let home = dir("file");
    assert_eq!(check_launch(&spec(&home, &[])), Ok(()));
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(home.join(".claude/.credentials.json"), "{}").unwrap();
    assert!(check_launch(&spec(&home, &[])).is_err());
    std::fs::remove_file(home.join(".claude/.credentials.json")).unwrap();
    let codex = home.join("codex");
    std::fs::create_dir_all(&codex).unwrap();
    std::fs::write(codex.join("auth.json"), "{}").unwrap();
    let launch = spec(&home, &[("CODEX_HOME", codex.to_str().unwrap())]);
    assert!(check_launch(&launch).is_err());
}

/// CO-AUTH-LOCAL: no account kind, setting or setting value exists for a subscription sign-in.
#[test]
fn co_auth_local_no_subscription_account_kind_or_setting_exists() {
    assert_eq!(AccountKind::parse("api_key"), Ok(AccountKind::ApiKey));
    for name in ["subscription_local", "subscription", "oauth", ""] {
        assert!(AccountKind::parse(name).is_err(), "{name}");
    }
    let schema = crate::settings::schema().to_string().to_lowercase();
    for word in ["subscription", "oauth"] {
        assert!(!schema.contains(word), "the settings schema has {word}");
    }
}
