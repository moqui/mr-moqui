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
use crate::run::context::TurnContext;
use crate::tools::{Classification, ToolOutcome, ToolSpec};

fn line(name: &str, args: &Json) -> Option<String> {
    of_call(name, registered(name), args, &["ssn".to_string()])
}

/// The framework tools' lines, from arguments as a model gives them.
#[test]
fn a_call_says_what_it_works_on() {
    let table = [
        (
            "data",
            json!({"entity": "moqui.basic.StatusItem", "where": {"statusTypeId": "Order"}}),
            "data · moqui.basic.StatusItem by statusTypeId",
        ),
        (
            "data",
            json!({"artifact": "A12", "grep": "Closed"}),
            "data · grep \"Closed\" in A12",
        ),
        (
            "screen",
            json!({"go": "/apps/Orders/Edit", "set": {"Name": "A"}, "do": "Save"}),
            "screen · fill Name, Save on /apps/Orders/Edit",
        ),
        // arguments written as text and by another name are read as the call reads them
        (
            "data",
            json!({"table": "moqui.basic.StatusItem", "where": "{\"statusId\": 1}"}),
            "data · moqui.basic.StatusItem by statusId",
        ),
        (
            "discover",
            json!({"what": "services", "text": "ship"}),
            "discover · services \"ship\"",
        ),
        (
            "describe_tools",
            json!({"names": ["a_b", "c_d"]}),
            "describe_tools · a_b, c_d",
        ),
        ("skill", json!({"find": "orders"}), "skill · find \"orders\""),
        // run_tool is named as what it runs, its parameters also as text
        (
            "run_tool",
            json!({"name": "skill", "parameters": "{\"name\": \"data-reads\"}"}),
            "skill · data-reads",
        ),
    ];
    for (name, args, wanted) in table {
        assert_eq!(line(name, &args).as_deref(), Some(wanted), "{name} {args}");
    }
    // a tool with no title, a service and arguments that say nothing leave the line to the client
    assert_eq!(line("ask", &json!({"question": "Which?"})), None);
    assert_eq!(
        line("run_tool", &json!({"name": "create_order", "parameters": {}})),
        None
    );
    assert_eq!(line("skill", &json!("not an object")), None);
    assert_eq!(line("no_such_tool", &json!({})), None);
}

struct Typed(ToolSpec);

impl AgentTool for Typed {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn call(&self, _ctx: &mut TurnContext<'_>, _args: Json) -> ToolOutcome {
        ToolOutcome::text("")
    }

    fn title(&self, args: &Json) -> Option<String> {
        assert!(args.get("panic").is_none(), "asked to");
        let given = |key| text(args, key).map(str::to_string);
        Some(
            [given("text"), given("password")]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" "),
        )
    }
}

/// No secret is in a line: not a token, the value of a secret argument, nor one named in what is typed; and a line is
/// one line, cut, whatever the tool gives.
#[test]
fn a_line_holds_no_secret_and_is_one_line() {
    let tool = Typed(ToolSpec::new("typed", "", Json::Null, Classification::Read));
    let of = |args: Json| of_call("typed", Some(&tool), &args, &["ssn".to_string()]);
    for (typed, wanted) in [
        ("push with ghp_abcdefghijklmnop1234", "push with [redacted]"),
        ("mysql --password hunter2 -h db", "mysql --password [redacted] -h db"),
        (
            "DB_PASSWORD=hunter2 ./run --max_tokens=5",
            "DB_PASSWORD=[redacted] ./run --max_tokens=5",
        ),
        (
            "curl -H 'Authorization: Basic aHVudGVy' x",
            "curl -H 'Authorization: [redacted]' x",
        ),
        ("Authorization: token abcdef1234 x", "Authorization: [redacted] x"),
        (
            r#"curl -d '{"user":"joe","password":"hunter2"}' x"#,
            r#"curl -d '{"user":"joe","password":[redacted]}' x"#,
        ),
        (
            r#"curl -d "{\"password\": \"hunter2\"}" x"#,
            r#"curl -d "{\"password\": [redacted]}" x"#,
        ),
        (
            "get /x?user=joe&token=abc123&page=2",
            "get /x?user=joe&token=[redacted]&page=2",
        ),
        ("X=1;DB_PASSWORD=hunter2", "X=1;DB_PASSWORD=[redacted]"),
        (r#"PASSWORD="correct horse" ./run"#, "PASSWORD=[redacted] ./run"),
        (
            "psql postgres://joe:hunter2@db:5432/x",
            "psql postgres://joe:[redacted]@db:5432/x",
        ),
        ("see http://localhost:8080/a@b", "see http://localhost:8080/a@b"),
        ("ssn: 123 is", "ssn: [redacted] is"),
        ("a\u{1b}[31m red\u{1b}[0m\n\tb\u{202e}", "a red b"),
        ("\u{1b}(Bok\u{1b}Phidden\u{1b}\\ done", "ok done"),
    ] {
        assert_eq!(of(json!({"text": typed})), Some(format!("typed · {wanted}")));
    }
    assert_eq!(
        of(json!({"text": "log in", "password": "hunter2"})).as_deref(),
        Some("typed · log in [redacted]")
    );
    // cut after its secrets are out, so no half of one is left
    let long = of(json!({"text": format!("{} sk-{}", "x".repeat(100), "k".repeat(40))})).unwrap();
    assert!(!long.contains("sk-") && long.chars().count() <= LINE_MAX, "{long}");
    let long = of(json!({"text": "word ".repeat(60)})).unwrap();
    assert!(long.chars().count() <= LINE_MAX && long.ends_with('…'), "{long}");
    assert_eq!(of(json!({"panic": true})), None, "a title never fails a call");
}

#[test]
fn a_long_path_keeps_its_component_and_its_file() {
    for (named, wanted) in [
        (
            "component://mr-mantle/service/mantle/order/OrderServices.xml",
            "mr-mantle/…/OrderServices.xml",
        ),
        ("component://example/entity/Example.xml", "example/entity/Example.xml"),
        ("mr-mantle:service/", "mr-mantle/service"),
        ("my-site:", "my-site:"),
        (
            "/home/me/moqui/runtime/components/addon/mr-boss/screen/BossRoot/Order/OrderDetail.xml",
            "mr-boss/…/OrderDetail.xml",
        ),
        (
            "/home/me/somewhere/else/entirely/that/is/long/File.xml",
            "…/long/File.xml",
        ),
    ] {
        assert_eq!(path(named), wanted);
    }
    assert_eq!(
        artifact("screen:component://mr-boss/screen/Boss/Order/OrderDetail.xml"),
        "screen:mr-boss/…/OrderDetail.xml"
    );
    assert_eq!(
        artifact("entity:mantle.order.OrderHeader"),
        "entity:mantle.order.OrderHeader"
    );
}

/// A page's text as an outline or a picture has it: the value under or beside a secret's label is taken out, and text about
/// secrets keeps its words.
#[test]
fn a_secret_under_or_beside_its_label_is_taken_out_of_a_page() {
    let read = |text: &str| without_secrets(text, &["badgeNo".to_string()]);
    for (shown, wanted) in [
        (
            "* text \"Access token\"\n  * text \"ab12cd\"",
            "* text \"Access token\"\n  * text \"[redacted]\"",
        ),
        ("Token\n\nab12cd\nCreated", "Token\n\n[redacted]\nCreated"),
        ("badgeNo\n77", "badgeNo\n[redacted]"),
        (
            "[e5] row \"API key | ab12cd | 2026-12-01\" selected",
            "[e5] row \"API key | [redacted] | 2026-12-01\" selected",
        ),
    ] {
        assert_eq!(read(shown), wanted);
        assert_eq!(read(wanted), wanted, "once");
    }
    for kept in [
        "Change your password every 90 days\nIt has 12 characters",
        "text \"Password\"\ntext \"Last changed 2026-12-01\"",
        "[e1] row \"Name | Token | Created\" header\n[e2] row \"ab1 | none | 2026-12-01\"",
        "Token economy\n2026",
        "Order\nab12cd",
    ] {
        assert_eq!(read(kept), kept);
    }
}

/// A shell's script and a file of environment settings lose what they assign to a secret's name, quoted or not; code loses
/// what is in quotes.
#[test]
fn a_file_is_read_by_its_kind() {
    for path in [
        "bin/deploy.sh",
        "run.PS1",
        ".env",
        "conf/.env.local",
        "a/build.cmd",
        "x.yml",
    ] {
        assert_eq!(
            file_as_read(path, "+DB_PASSWORD=correct\n+PORT=80"),
            "+DB_PASSWORD=[redacted]\n+PORT=80",
            "{path}"
        );
    }
    let code = "let token = read();\nlet password = \"correct\";";
    assert_eq!(
        file_as_read("src/main.rs", code),
        "let token = read();\nlet password = [redacted];"
    );
}
