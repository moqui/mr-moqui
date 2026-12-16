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
use serde_json::json;

use super::{act_of, file_asks, line, Act};
use crate::approval::{ApprovalRequest, TargetKind};

fn asked(kind: TargetKind, name: &str, args: serde_json::Value) -> ApprovalRequest {
    ApprovalRequest {
        target_kind: kind,
        target_name: name.to_string(),
        args,
        ..ApprovalRequest::default()
    }
}

/// What is always the user's, and what goes to the classifier: each kind of act beside a near one that is judged.
#[test]
fn some_acts_always_ask() {
    use TargetKind::{File, Plan, Screen, Service, Tool};
    let file = |file: &str, text: &str| json!({"files": [{"file": file, "text": text}]});
    let rows: &[(&str, TargetKind, &str, serde_json::Value, bool)] = &[
        ("terminal", Tool, "terminal-open", json!({"action": "open"}), true),
        ("terminal", Tool, "x", json!({"action": "end", "sessionId": "s"}), true),
        ("terminal", Tool, "x", json!({"action": "run", "text": "ls"}), false),
        (
            "terminal",
            Tool,
            "x",
            json!({"action": "send", "text": "git push\r"}),
            true,
        ),
        ("hosting", Tool, "x", json!({"action": "comment"}), true),
        ("vcs", Tool, "x", json!({"action": "push"}), true),
        ("vcs", Tool, "x", json!({"action": "publish"}), true),
        ("vcs", Tool, "x", json!({"action": "commit"}), false),
        ("present", Tool, "x", json!({}), true),
        ("remember", Tool, "memory", json!({}), true),
        ("save_skill", Tool, "x", json!({}), true),
        (
            "set_field",
            Service,
            "update#moqui.basic.Enumeration",
            json!({"enumId": "x"}),
            true,
        ),
        ("present_plan", Plan, "plan 1", json!({}), true),
        ("anything", Plan, "plan 1", json!({}), true),
        (
            "propose_edit",
            File,
            "x",
            file("component://a/screen/A.xml", "<screen/>"),
            false,
        ),
        (
            "propose_edit",
            File,
            "x",
            file("component://a/MoquiConf.xml", "<moqui-conf/>"),
            true,
        ),
        (
            "propose_edit",
            File,
            "x",
            json!({"files": [{"file": "a:x.md", "delete": true}]}),
            true,
        ),
        ("some_new_tool", Tool, "x", json!({}), false),
        (
            "some_new_tool",
            Service,
            "create#moqui.basic.Enumeration",
            json!({"enumId": "x"}),
            false,
        ),
        (
            "some_new_tool",
            Service,
            "update#moqui.security.ArtifactAuthz",
            json!({"artifactAuthzId": "x"}),
            true,
        ),
        (
            "t",
            Service,
            "org.moqui.agent.AgentAdminServices.store#AgentToolPolicy",
            json!({"a": "x"}),
            true,
        ),
        (
            "t",
            Service,
            "org.moqui.impl.UserServices.update#Password",
            json!({"a": "x"}),
            true,
        ),
        (
            "t",
            Service,
            "delete#moqui.basic.Enumeration",
            json!({"enumId": "x"}),
            false,
        ),
        (
            "t",
            Service,
            "delete#moqui.basic.Enumeration",
            json!({"enumId": "*"}),
            true,
        ),
        ("t", Service, "delete#moqui.basic.Enumeration", json!({}), true),
        ("t", Service, "a.B.delete#Things", json!({"ids": ["1", "2"]}), true),
        ("t", Service, "a.B.purge#Things", json!({"days": 1}), true),
        (
            "screen",
            Screen,
            "component://tools/screen/System/Security/UserGroup.xml#update",
            json!({}),
            true,
        ),
        (
            "screen",
            Screen,
            "component://example/screen/Example.xml#update",
            json!({}),
            false,
        ),
    ];
    for (tool, kind, name, args, asks) in rows {
        let act = act_of(tool, &asked(*kind, name, args.clone()), "");
        assert_eq!(matches!(act, Act::Ask(_)), *asks, "{tool} {name} {args}: {act:?}");
        assert!(*asks || act == Act::Judge, "{tool} {name} {args}: {act:?}");
    }
    // what the tool itself says is the user's, and a deletion
    for request in [
        ApprovalRequest {
            asks: Some("it has rows of permissions".to_string()),
            ..asked(File, "x", json!({}))
        },
        ApprovalRequest {
            always_asks: true,
            ..asked(Tool, "x", json!({}))
        },
    ] {
        assert!(matches!(act_of("propose_edit", &request, ""), Act::Ask(_)));
    }
    // keys that run nothing need no model; Enter does
    let keys = |keys: &str| {
        act_of(
            "terminal",
            &asked(Tool, "x", json!({"action": "send", "keys": keys})),
            "",
        )
    };
    assert!(matches!(keys("Up, Down, PageUp"), Act::Free(_)));
    assert_eq!(keys("Up, Enter"), Act::Judge);
    assert_eq!(keys("C-c"), Act::Judge);
    // a line typed in pieces is read whole
    let enter = asked(Tool, "x", json!({"action": "send", "keys": "Enter"}));
    assert!(matches!(act_of("terminal", &enter, "git pu"), Act::Judge));
    assert!(matches!(act_of("terminal", &enter, "git push"), Act::Ask(_)));
}

#[test]
fn the_plain_forms_of_a_command_line_ask() {
    for text in [
        "git push",
        "git -C ../x push origin master",
        "./moq git push",
        "cd x && git  push",
        "true; g\\it pu\"sh\"",
        "echo $(git push)",
        "bash -lc 'git push'",
        "nohup env A=1 timeout 10 git push &",
        "rm -rf target",
        "rm -r x",
        "/bin/rm a.txt",
        "find . -name '*.xml' -delete",
        "find . -exec rm {} \\;",
        "ls | xargs rm",
        "git clean -fdx",
        "sudo systemctl restart moqui",
        "echo x > runtime/conf/MoquiDevConf.xml",
        "echo x >> .env",
        "echo x 2>/dev/null >.env",
        "sed -i s/a/b/ ci.xml",
        "cp /tmp/x .github/workflows/a.yml",
        "git checkout HEAD~3 -- AUTHORS.md",
        "vi runtime/.env",
        "gh pr merge 12",
        "psql -c 'delete from x'",
        "./moqui sql \"DROP TABLE x\"",
        "ls\nrm -r x",
    ] {
        assert!(line::asks(text).is_some(), "{text}");
    }
    for text in [
        "",
        "ls -la",
        "git status && git diff ci.xml",
        "git commit -m 'push the rm -r later'",
        "./moq test example --spec Orders 2>&1 | tail -5",
        "cargo check -p moqui-llm",
        "cat runtime/conf/MoquiDevConf.xml",
        "grep -rn 'git push' docs > /tmp/out.txt",
        "gh pr view 12",
        "mkdir -p screen/Orders",
        "sed -i s/a/b/ screen/Orders.xml",
    ] {
        assert_eq!(line::asks(text), None, "{text}");
    }
}

/// A data file is the user's when its rows decide who may do what, in what it was or what it becomes; code that only
/// names such an entity is judged.
#[test]
fn files_that_decide_security_ask() {
    let authz = "<entity-facade-xml><moqui.security.ArtifactAuthz artifactAuthzId=\"A\"/></entity-facade-xml>";
    let plain = "<entity-facade-xml><moqui.basic.Enumeration enumId=\"A\"/></entity-facade-xml>";
    let code = "<entity-find entity-name=\"moqui.security.UserAccount\" list=\"users\"/>";
    assert!(file_asks("component://a/data/ASecurityData.xml", &[authz, plain]).is_some());
    assert!(file_asks("component://a/data/AData.xml", &[plain, plain]).is_none());
    assert!(file_asks("component://a/screen/Users.xml", &["", code]).is_none());
    for shown in [
        "component://a/MoquiConf.xml",
        "/srv/moqui/runtime/conf/anything.xml",
        "/srv/moqui/runtime/.env",
        "a:.env.production",
        "mr-moqui:AUTHORS.md",
        "ci.xml",
        "mr-moqui:.github/workflows/windows.yml",
        "component://dev-aide/prompt/dev.md",
    ] {
        assert!(file_asks(shown, &[]).is_some(), "{shown}");
    }
    for shown in [
        "component://a/docs/Environment.md",
        "a:service/a/Config.xml",
        "component://a/screen/Confirm.xml",
    ] {
        assert!(file_asks(shown, &[]).is_none(), "{shown}");
    }
}
