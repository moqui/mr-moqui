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

use super::{
    check, conf_file_safe, environment, exec_parts_safe, setup_text, Account, Accounts, RunAsConf, RunSpec, SAFE_EXEC,
};

/// A system of three accounts and a group, for the checks without root.
struct Table;

impl Accounts for Table {
    fn account(&self, name: &str) -> Option<Account> {
        let account = |uid: u32, gid: u32, groups: Vec<u32>| Account {
            name: name.to_string(),
            uid,
            gid,
            home: format!("/home/{name}"),
            shell: "/bin/bash".to_string(),
            groups,
        };
        match name {
            "root" => Some(account(0, 0, vec![0])),
            "moqui" => Some(account(500, 500, vec![500])),
            "alice" => Some(account(1001, 1001, vec![1001, 2000])),
            "bob" => Some(account(1002, 1002, vec![1002])),
            "agent" => Some(account(1003, 1003, vec![1003])),
            _ => None,
        }
    }

    fn group(&self, name: &str) -> Option<(u32, Vec<String>)> {
        (name == "moqui-term").then(|| (2000, vec!["carol".to_string()]))
    }
}

#[test]
fn the_conf_file_is_read_strictly() {
    let conf = RunAsConf::parse("# who\ngroup = moqui-term\naccount = agent  # the agent's\nserver = moqui\n").unwrap();
    assert_eq!(conf.group.as_deref(), Some("moqui-term"));
    assert_eq!(conf.accounts, ["agent"]);
    assert_eq!(conf.server.as_deref(), Some("moqui"));
    assert!(RunAsConf::parse("groups = x").is_err(), "no such setting");
    assert!(RunAsConf::parse("group").is_err(), "not key = value");
    assert!(RunAsConf::parse("account = a b").is_err(), "not a name");
    assert!(RunAsConf::parse("account = $(id)").is_err());
    assert!(conf_file_safe(0, 0o100644).is_ok());
    assert!(conf_file_safe(500, 0o100644).is_err(), "not root's");
    assert!(conf_file_safe(0, 0o100664).is_err(), "group writable");
    assert!(conf_file_safe(0, 0o100646).is_err(), "anyone writable");
}

#[test]
fn an_account_is_one_the_file_allows_and_never_root_or_the_servers() {
    let conf = RunAsConf::parse("group = moqui-term\naccount = agent\nserver = moqui\n").unwrap();
    assert_eq!(
        check(&conf, "alice", Some(500), &Table).unwrap().uid,
        1001,
        "a member of the group"
    );
    assert_eq!(check(&conf, "agent", Some(500), &Table).unwrap().uid, 1003, "named");
    let refused = |name: &str, server_uid: Option<u32>| check(&conf, name, server_uid, &Table).unwrap_err();
    assert!(refused("bob", Some(500)).contains("not allowed"));
    assert!(refused("root", Some(500)).contains("root"));
    assert!(refused("moqui", None).contains("server's own"), "by the file's name");
    assert!(refused("alice", Some(1001)).contains("server's own"), "by sudo's uid");
    assert!(refused("nobody-here", Some(500)).contains("no such"));
    assert!(refused("../etc", Some(500)).contains("not an account name"));
    let no_group = RunAsConf::parse("account = agent").unwrap();
    assert!(
        check(&no_group, "alice", Some(500), &Table).is_err(),
        "no group, not named"
    );
}

#[test]
fn the_spec_rides_in_a_file_of_its_own_and_the_environment_is_the_accounts() {
    let spec = RunSpec {
        argv: vec!["claude".to_string(), "--resume".to_string()],
        arg0: None,
        env: vec![
            ("HOME".to_string(), "/srv/moqui".to_string()),
            ("EDITOR".to_string(), "vi".to_string()),
        ],
        directory: "/work/project".to_string(),
        account_shell: false,
    };
    assert_eq!(RunSpec::decode(&spec.encode()).unwrap(), spec);
    assert!(RunSpec::decode("not JSON !").is_err());
    let dir = std::env::temp_dir().join(format!("moqui-term-run-as-{}", std::process::id()));
    let file = spec.write(&dir).unwrap();
    assert_eq!(RunSpec::decode(&std::fs::read_to_string(&file).unwrap()).unwrap(), spec);
    std::fs::remove_dir_all(&dir).unwrap();
    let account = Table.account("alice").unwrap();
    let env = environment(&spec.env, &account);
    let get = |name: &str| env.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
    assert_eq!(get("HOME"), Some("/home/alice"), "the account's home, not the server's");
    assert_eq!(get("USER"), Some("alice"));
    assert_eq!(get("SHELL"), Some("/bin/bash"));
    assert_eq!(get("EDITOR"), Some("vi"));
    let helper = super::helper("sudo", None, "alice", &file).unwrap();
    assert_eq!(helper.0, "sudo");
    assert_eq!(&helper.1[..2], ["-n", "--"]);
    assert_eq!(&helper.1[3..6], ["term-exec", "--run-as", "alice"]);
    assert_eq!(
        helper.1[6..],
        ["--spec-file".to_string(), file.to_string_lossy().into_owned()]
    );
    let named = super::helper("sudo", Some(SAFE_EXEC), "alice", &file).unwrap();
    assert_eq!(
        &named.1[2..4],
        [SAFE_EXEC, "term-exec"],
        "terminal@run-as-exec is what sudo runs"
    );
    let setup = setup_text("moqui", "/usr/local/bin/moqui", None);
    assert!(
        setup.contains("moqui ALL=(root) NOPASSWD: /usr/local/bin/moqui term-exec --run-as *"),
        "{setup}"
    );
    assert!(
        setup.contains("!use_pty") && setup.contains("server = moqui"),
        "{setup}"
    );
    assert!(
        !setup.contains("install -o root"),
        "a safe binary needs no copy: {setup}"
    );
    // a binary in the server's own directory: a copy only root can change, named in the conf and in the sudoers line
    let setup = setup_text("moqui", "/opt/moqui/moqui", Some("/opt/moqui is not root's"));
    assert!(
        setup.contains(&format!("install -o root -g root -m 0755 /opt/moqui/moqui {SAFE_EXEC}"))
            && setup.contains(&format!("run-as-exec=\"{SAFE_EXEC}\""))
            && setup.contains(&format!("moqui ALL=(root) NOPASSWD: {SAFE_EXEC} term-exec --run-as *"))
            && !setup.contains("NOPASSWD: /opt/moqui/moqui"),
        "{setup}"
    );
}

/// The binary sudo runs as root: refused when its file or a directory above it is not root's or is writable by anyone
/// else, as the server's own directory is in the usual deploy (`/opt/moqui`, the moqui user's).
#[test]
fn only_a_binary_root_alone_can_change_runs_as_root() {
    let part = |path: &str, owner: u32, mode: u32| (path.to_string(), owner, mode);
    let safe = [
        part(SAFE_EXEC, 0, 0o100755),
        part("/usr/local/libexec/moqui", 0, 0o40755),
        part("/usr/local/libexec", 0, 0o40755),
        part("/", 0, 0o40755),
    ];
    assert!(exec_parts_safe(&safe).is_ok());
    let deploy = [
        part("/opt/moqui/moqui", 0, 0o100755),
        part("/opt/moqui", 500, 0o40755),
        part("/", 0, 0o40755),
    ];
    let refused = exec_parts_safe(&deploy).unwrap_err();
    assert!(refused.starts_with("/opt/moqui is not root's"), "{refused}");
    assert!(
        exec_parts_safe(&[part("/opt/moqui/moqui", 500, 0o100755)]).is_err(),
        "the file not root's"
    );
    assert!(
        exec_parts_safe(&[part("/x/moqui", 0, 0o100775)]).is_err(),
        "group writable"
    );
    assert!(
        exec_parts_safe(&[part("/x", 0, 0o41777)]).is_err(),
        "a sticky directory anyone writes, as /tmp"
    );
}
