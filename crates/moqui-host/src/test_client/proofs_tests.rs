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

use std::time::Duration;

use moqui_devkit::testkit::{CaseResult, Failure, SpecResult};

use super::*;

#[test]
fn a_proof_is_filed_by_the_id_its_name_starts_with() {
    assert_eq!(
        requirement_of("v5.0.0-7.2.4: a sign-in issues a new session id"),
        Some("v5.0.0-7.2.4")
    );
    assert_eq!(requirement_of("v5.0.0-1.10.12:x"), Some("v5.0.0-1.10.12"));
    for name in [
        "A07 a sign-in issues a new session id",
        "v5.0.0-7.2: two parts",
        "v5.0-7.2.4: a short version",
        "v5.0.0-7.2.x: not a number",
        "5.0.0-7.2.4: no v",
        "v5.0.0-7.2.4 no colon",
        "(every feature)",
    ] {
        assert_eq!(requirement_of(name), None, "{name}");
    }
    let mut ids = vec!["v5.0.0-1.10.1", "v5.0.0-1.9.1", "v5.0.0-10.1.1", "v5.0.0-2.1.1"];
    ids.sort_by_key(|id| id_key(id));
    assert_eq!(
        ids,
        vec!["v5.0.0-1.9.1", "v5.0.0-1.10.1", "v5.0.0-2.1.1", "v5.0.0-10.1.1"]
    );
}

#[test]
fn matrix_rows_are_read_by_their_header() {
    let text = "\
# V3 Web Frontend Security

| Column | Holds |
| --- | --- |
| Requirement | The id |

## V3.4 Browser Security Mechanism Headers

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-3.4.1 | 1 | Strict transport on every answer | Framework | `headers.rs` with a \\| pipe | SecurityHeaders \"A05\" |
| v5.0.0-3.4.2 | 1 | Origins allowed by a list | Configuration | `webapp@allow-origins` | - |
| V3.4.3 | 2 | not an id of ours | Gap | - | - |

| Status | Meaning |
| --- | --- |
| Framework | Met by default |
";
    assert_eq!(
        matrix_rows(text),
        vec![
            Row {
                id: "v5.0.0-3.4.1".to_string(),
                level: "1".to_string(),
                topic: "Strict transport on every answer".to_string(),
                status: "Framework".to_string(),
            },
            Row {
                id: "v5.0.0-3.4.2".to_string(),
                level: "1".to_string(),
                topic: "Origins allowed by a list".to_string(),
                status: "Configuration".to_string(),
            },
        ]
    );
    assert_eq!(
        cells("| a | b \\| c | `d` |"),
        vec!["a".to_string(), "b \\| c".to_string(), "`d`".to_string()]
    );
}

fn case(name: &str, outcome: Outcome) -> CaseResult {
    CaseResult {
        name: name.to_string(),
        outcome,
        duration: Duration::from_millis(20),
        output: String::new(),
    }
}

fn spec(component: &str, name: &str, cases: Vec<CaseResult>) -> ComponentSpec {
    ComponentSpec {
        component: component.to_string(),
        result: SpecResult {
            name: name.to_string(),
            display: format!("{component}/test/proofs/{name}.spec.js"),
            cases,
            setup_failure: None,
            cleanup_failure: None,
            duration: Duration::from_millis(60),
        },
    }
}

fn failure(message: &str) -> Failure {
    Failure {
        kind: "assertion".to_string(),
        block: "then".to_string(),
        message: message.to_string(),
        location: None,
        stack: String::new(),
        details: Vec::new(),
        attachments: Vec::new(),
    }
}

/// Two components, one inheriting from the other, with a matrix each: the results join the rows, an inherited row
/// takes the other component's proofs, and a passing feature filed under no requirement fails the run.
#[test]
fn the_summary_joins_the_results_to_the_matrix() {
    let dir = std::env::temp_dir().join(format!("moqui-proofs-summary-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let framework = dir.join("framework");
    let app = dir.join("app");
    std::fs::create_dir_all(framework.join("test/proofs")).unwrap();
    std::fs::create_dir_all(framework.join("docs")).unwrap();
    std::fs::create_dir_all(app.join("test/proofs")).unwrap();
    std::fs::write(
        framework.join("test/proofs/suite.js"),
        "suite(['V3Web'], { server: { components: ['framework'] }, matrix: 'docs' })\n",
    )
    .unwrap();
    std::fs::write(
        framework.join("docs/V3.md"),
        "| Requirement | L | Topic | Status | Evidence | Proof |\n| --- | --- | --- | --- | --- | --- |\n\
         | v5.0.0-3.4.1 | 1 | Strict transport | Framework | x | y |\n\
         | v5.0.0-3.4.2 | 1 | Allowed origins | Configuration | x | - |\n\
         | v5.0.0-3.3.1 | 1 | Cookie attributes | Framework | x | y |\n",
    )
    .unwrap();
    std::fs::write(
        app.join("test/proofs/suite.js"),
        "suite(['Shop'], { matrix: ['Matrix.md', 'Gone.md'] })\n",
    )
    .unwrap();
    std::fs::write(
        app.join("Matrix.md"),
        "| Requirement | L | Topic | Status | Evidence | Proof |\n| --- | --- | --- | --- | --- | --- |\n\
         | v5.0.0-3.4.1 | 1 | Strict transport | Inherited | framework | - |\n\
         | v5.0.0-2.1.1 | 1 | Business rules documented | PASS | x | - |\n",
    )
    .unwrap();
    let components = vec![
        TestComponent {
            name: "framework".to_string(),
            dir: framework.clone(),
            specs: Vec::new(),
        },
        TestComponent {
            name: "app".to_string(),
            dir: app.clone(),
            specs: Vec::new(),
        },
    ];
    let results = vec![
        spec(
            "framework",
            "V3Web",
            vec![
                case("v5.0.0-3.4.1: every answer has HSTS", Outcome::Passed),
                case(
                    "v5.0.0-3.4.1: and on an error page",
                    Outcome::Skipped("needs a fixture".to_string()),
                ),
                case(
                    "v5.0.0-3.3.1: the session cookie is HttpOnly",
                    Outcome::Failed(failure("no HttpOnly")),
                ),
                case("v5.0.0-3.9.9: a mistyped id", Outcome::Passed),
                case("a feature with no id", Outcome::Passed),
            ],
        ),
        spec(
            "app",
            "Shop",
            vec![case(
                "v5.0.0-2.1.1: the rules are written down",
                Outcome::Skipped("deployment".to_string()),
            )],
        ),
    ];
    let out = dir.join("out");
    let run = Run {
        server: "https://test.example.com",
        profile: "deployment",
    };
    let written = write_summary(&out, &components, &results, &run).unwrap();
    assert_eq!(written.unfiled, 1);
    let text = written.lines.join("\n");
    assert!(
        text.contains(
            "Proofs of framework: 3 requirements with proofs: 1 passed, 1 partial, 1 failed, 0 skipped; 3 requirements in its matrix"
        ),
        "{text}"
    );
    assert!(text.contains("v5.0.0-3.9.9 is not in the component's matrix"), "{text}");
    assert!(
        text.contains("the matrix Gone.md its suite.js names is not there"),
        "{text}"
    );
    assert!(text.contains("  framework/V3Web > a feature with no id"), "{text}");

    let summary: Value = serde_json::from_str(&std::fs::read_to_string(out.join("proofs.json")).unwrap()).unwrap();
    assert_eq!(summary["profile"], "deployment");
    assert_eq!(summary["server"], "https://test.example.com");
    let framework_rows = &summary["components"][0]["requirements"];
    let ids: Vec<&str> = framework_rows
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        vec!["v5.0.0-3.3.1", "v5.0.0-3.4.1", "v5.0.0-3.4.2", "v5.0.0-3.9.9"]
    );
    assert_eq!(framework_rows[0]["result"], "failed");
    assert_eq!(framework_rows[0]["proofs"][0]["reason"], "no HttpOnly");
    assert_eq!(framework_rows[1]["result"], "partial");
    assert_eq!(framework_rows[1]["level"], 1);
    assert_eq!(framework_rows[2]["result"], "none");
    assert_eq!(framework_rows[3]["status"], Value::Null);
    let app_rows = &summary["components"][1]["requirements"];
    assert_eq!(app_rows[0]["id"], "v5.0.0-2.1.1");
    assert_eq!(app_rows[0]["result"], "skipped");
    // the inherited row takes the framework's proofs of it
    assert_eq!(app_rows[1]["id"], "v5.0.0-3.4.1");
    assert_eq!(app_rows[1]["result"], "partial");
    assert_eq!(app_rows[1]["via"], json!(["framework"]));
    assert_eq!(summary["unfiled"][0]["feature"], "a feature with no id");

    let markdown = std::fs::read_to_string(out.join("proofs.md")).unwrap();
    assert!(markdown.starts_with("# Security proofs\n"), "{markdown}");
    assert!(
        markdown.contains("| v5.0.0-3.4.1 | 1 | Strict transport | Inherited | partial | in framework: V3Web › every answer has HSTS: passed<br>V3Web › and on an error page: skipped (needs a fixture) |"),
        "{markdown}"
    );
    assert!(
        markdown.contains("| v5.0.0-3.9.9 |  |  | not in the matrix | passed |"),
        "{markdown}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The repository of this checkout; none where the crate is built away from its docs (a source archive of the crate).
fn repository() -> Option<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    root.join("docs/security/proofs/README.md").is_file().then_some(root)
}

/// The chapter files of the framework's matrix, by file name.
fn chapters(root: &Path) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = std::fs::read_dir(root.join("docs/security/proofs"))
        .unwrap()
        .filter_map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_name()?.to_str()?.to_string();
            (name.starts_with('V') && name.ends_with(".md")).then(|| (name, std::fs::read_to_string(&path).unwrap()))
        })
        .collect();
    files.sort();
    files
}

/// The index's table of the chapters counts what the chapter files hold: both are edited by hand, and they had drifted.
#[test]
fn the_index_counts_the_rows_of_the_chapter_files() {
    let Some(root) = repository() else { return };
    let index = std::fs::read_to_string(root.join("docs/security/proofs/README.md")).unwrap();
    let statuses = ["Framework", "Configuration", "Application", "Gap", "N/A"];
    let counts_of = |rows: &[Row]| -> Vec<String> {
        std::iter::once(rows.len())
            .chain(
                statuses
                    .iter()
                    .map(|status| rows.iter().filter(|row| row.status == *status).count()),
            )
            .map(|count| count.to_string())
            .collect()
    };
    let shown = |start: &str| -> Vec<String> {
        let line = index
            .lines()
            .find(|line| line.starts_with('|') && line.contains(start))
            .unwrap_or_else(|| panic!("no line of {start} in the index"));
        cells(line).split_off(1)
    };
    let mut all = Vec::new();
    for (name, text) in chapters(&root) {
        let rows = matrix_rows(&text);
        for row in &rows {
            assert!(
                statuses.contains(&row.status.as_str()),
                "{}: status '{}'",
                row.id,
                row.status
            );
            assert!(
                ["1", "2", "3"].contains(&row.level.as_str()),
                "{}: level '{}'",
                row.id,
                row.level
            );
        }
        assert_eq!(
            shown(&format!("({name})")),
            counts_of(&rows),
            "the index's counts of {name}"
        );
        all.extend(rows);
    }
    let mut ids: Vec<&str> = all.iter().map(|row| row.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), all.len(), "a requirement has one row");
    assert_eq!(shown("**All**"), counts_of(&all), "the index's totals");
}

/// The framework proof a row names is there: each Rust test (a name of five words or more in backquotes in the Proof
/// column) and each feature of the framework's and dev-aide's specs that is named by its id (and the words before an ellipsis). Tests of
/// the applications' repositories, which this one may be without, are not looked for.
#[test]
fn the_tests_the_matrix_names_as_proofs_exist() {
    fn gather(dir: &Path, end: &str, out: &mut String) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() && !["target", "node_modules", "gen"].contains(&name.as_str()) {
                gather(&path, end, out);
            } else if kind.is_file() && name.ends_with(end) {
                out.push_str(&std::fs::read_to_string(&path).unwrap_or_default());
                out.push('\n');
            }
        }
    }
    let Some(root) = repository() else { return };
    let mut rust = String::new();
    for dir in ["crates", "runtime/components/base", "runtime/components/dev"] {
        gather(&root.join(dir), ".rs", &mut rust);
    }
    let functions: std::collections::HashSet<&str> = rust
        .split("fn ")
        .skip(1)
        .map(|rest| {
            rest.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                .next()
                .unwrap_or("")
        })
        .collect();
    let mut specs = String::new();
    for dir in ["base/framework/test", "dev/dev-aide/test"] {
        gather(&root.join("runtime/components").join(dir), ".spec.js", &mut specs);
    }
    let mut missing = Vec::new();
    for (_, text) in chapters(&root) {
        for line in text.lines().filter(|line| line.starts_with("| v5.0.0-")) {
            let cells = cells(line);
            let (id, proof) = (&cells[0], &cells[5]);
            for name in proof.split('`').skip(1).step_by(2) {
                let name = name.rsplit("::").next().unwrap_or(name);
                let words = name
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
                if words && name.split('_').count() >= 5 && !functions.contains(name) {
                    missing.push(format!("{id}: no test {name}"));
                }
            }
            // a proof of an application's, or of Mantle's, follows its own word, to the next proof
            for part in proof.split("; ").filter(|part| {
                !["mr-pass", "mr-boss", "mr-marble", "mr-mantle"]
                    .iter()
                    .any(|application| part.contains(application))
            }) {
                for name in part
                    .split('"')
                    .skip(1)
                    .step_by(2)
                    .filter(|name| name.starts_with("v5.0.0-"))
                {
                    let start = name.split(" ...").next().unwrap_or(name);
                    if !specs.contains(&format!("feature(\"{start}")) {
                        missing.push(format!("{id}: no feature {name}"));
                    }
                }
            }
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

/// A time or a count of the code that `docs/security/External-Systems.md` gives for a system: the system's row (how it
/// begins), the source file, the code that says it, and the document's words for it.
type Documented = (&'static str, &'static str, &'static str, &'static str);

const DOCUMENTED: &[Documented] = &[
    (
        "Postgres (external)",
        "crates/moqui-drivers/src/pgwire.rs",
        "CONNECT_TIMEOUT: Duration = Duration::from_secs(10);",
        "10 s, with TLS and startup",
    ),
    (
        "Postgres (external)",
        "crates/moqui-drivers/src/pgwire.rs",
        "CANCEL_TIMEOUT: Duration = Duration::from_secs(5);",
        "a cancel 5 s",
    ),
    (
        "MySQL",
        "crates/moqui-drivers/src/mysql.rs",
        "CONNECT_TIMEOUT: Duration = Duration::from_secs(10);",
        "| 10 s;",
    ),
    (
        "MySQL",
        "crates/moqui-drivers/src/mysql.rs",
        "READ_TIMEOUT: Duration = Duration::from_secs(600);",
        "a read 600 s",
    ),
    (
        "MySQL",
        "crates/moqui-drivers/src/mysql.rs",
        "WRITE_TIMEOUT: Duration = Duration::from_secs(60);",
        "a write 60 s",
    ),
    (
        "MySQL",
        "crates/moqui-drivers/src/mysql.rs",
        "CANCEL_TIMEOUT: Duration = Duration::from_secs(5);",
        "a cancel 5 s",
    ),
    (
        "Malware scanner (clamd)",
        "crates/moqui-core/src/resource/malware/clamd.rs",
        "CONNECT: Duration = Duration::from_secs(5);",
        "| 5 s, the lookup",
    ),
    (
        "SMTP server of an `EmailServer`",
        "crates/moqui-mail/src/implementation.rs",
        "SMTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(60);",
        "60 s to connect",
    ),
    (
        "SMTP server of an `EmailServer`",
        "crates/moqui-mail/src/implementation.rs",
        "SMTP_SESSION_LIMIT: Duration = Duration::from_secs(120);",
        "120 s a session",
    ),
    (
        "Mail to MX hosts",
        "crates/moqui-mail/src/mx.rs",
        "SMTP_TIMEOUT: Duration = Duration::from_secs(60);",
        "60 s a command",
    ),
    (
        "Mail to MX hosts",
        "crates/moqui-mail/src/mx.rs",
        "SESSION_DEADLINE: Duration = Duration::from_secs(10 * 60);",
        "10 minutes a domain",
    ),
    (
        "Mail to MX hosts",
        "crates/moqui-mail/src/mx.rs",
        "MAX_RETRY: Duration = Duration::from_secs(4 * 3600);",
        "doubling to 4 hours",
    ),
    (
        "IMAP and POP",
        "crates/moqui-mail/src/idle.rs",
        "FIRST_BACKOFF: Duration = Duration::from_secs(30);",
        "IDLE after 30 s",
    ),
    (
        "IMAP and POP",
        "crates/moqui-mail/src/idle.rs",
        "MAX_BACKOFF: Duration = Duration::from_secs(15 * 60);",
        "doubling to 15 minutes",
    ),
    (
        "Mail OAuth provider",
        "crates/moqui-mail/src/oauth.rs",
        "HTTP_TIMEOUT: Duration = Duration::from_secs(20);",
        "| 20 s |",
    ),
    (
        "Sign-in provider (OIDC)",
        "crates/moqui-host/src/sso.rs",
        "TIMEOUT: Duration = Duration::from_secs(30);",
        "| 30 s |",
    ),
    (
        "PASS authority over gRPC",
        "crates/moqui-host/src/pass_authority/client.rs",
        "CONNECT_TIMEOUT: Duration = Duration::from_secs(10);",
        "| 10 s;",
    ),
    (
        "PASS authority over gRPC",
        "crates/moqui-host/src/pass_authority/client.rs",
        "CALL_TIMEOUT: Duration = Duration::from_secs(30);",
        "; 30 s |",
    ),
    (
        "Edge link",
        "crates/moqui-host/src/edge_link/mod.rs",
        "connect_timeout: Duration::from_secs(10),",
        "| 10 s;",
    ),
    (
        "Edge link",
        "crates/moqui-host/src/edge_link/mod.rs",
        "ping_every: Duration::from_secs(15),",
        "a ping each 15 s",
    ),
    (
        "Cluster members",
        "crates/moqui-core/src/cluster/mod.rs",
        "RETRIES: u32 = 3;",
        "3 tries",
    ),
    (
        "Cluster members",
        "crates/moqui-core/src/cluster/mod.rs",
        "[Duration::from_millis(100), Duration::from_millis(500)];",
        "100 and 500 ms apart",
    ),
    (
        "Cluster members",
        "crates/moqui-core/src/cluster/mod.rs",
        "PEER_BACKOFF: Duration = Duration::from_secs(5);",
        "left out for 5 s",
    ),
    (
        "Model provider",
        "crates/moqui-llm/src/provider/classify.rs",
        "MAX_ATTEMPTS: u32 = 3;",
        "3 attempts",
    ),
    (
        "Model provider",
        "crates/moqui-llm/src/provider/classify.rs",
        "MAX_RETRY_AFTER: Duration = Duration::from_secs(60);",
        "`Retry-After` up to 60 s",
    ),
    (
        "A2A push",
        "crates/moqui-llm/src/a2a/push.rs",
        "BACKOFF: [i64; 4] = [60_000, 300_000, 1_800_000, 7_200_000];",
        "After 1, 5 and 30 minutes, then 2 hours",
    ),
    (
        "AI task webhook",
        "crates/moqui-llm/src/ai_task.rs",
        ".timeout(std::time::Duration::from_secs(15))",
        "| 15 s |",
    ),
    (
        "Web Push and FCM",
        "crates/moqui-core/src/service/web_push.rs",
        "TIMEOUT: Duration = Duration::from_secs(3);",
        "| 3 s;",
    ),
    (
        "Web Push and FCM",
        "crates/moqui-core/src/service/fcm.rs",
        "TIMEOUT: Duration = Duration::from_secs(10);",
        "FCM 10 s",
    ),
    (
        "Web Push and FCM",
        "crates/moqui-core/src/service/chat_push.rs",
        "FIRST_WAIT_MILLIS: i64 = 10_000;",
        "From 10 s",
    ),
    (
        "Web Push and FCM",
        "crates/moqui-core/src/service/chat_push.rs",
        "MAX_WAIT_MILLIS: i64 = 3_600_000;",
        "doubling to an hour",
    ),
    (
        "Web Push and FCM",
        "crates/moqui-core/src/service/chat_push.rs",
        "MAX_ATTEMPTS: i64 = 12;",
        "12 attempts",
    ),
    (
        "SMS and RCS providers",
        "crates/moqui-channels/src/sms.rs",
        ".connect_timeout(Duration::from_secs(10))",
        "| 10 s;",
    ),
    (
        "SMS and RCS providers",
        "crates/moqui-channels/src/sms.rs",
        ".timeout(Duration::from_secs(30))",
        "; 30 s |",
    ),
    (
        "SMS and RCS providers",
        "crates/moqui-core/src/service/chat_bridge.rs",
        "BACKOFF: [i64; 6] = [5_000, 30_000, 120_000, 600_000, 1_800_000, 3_600_000];",
        "after 5 and 30 s, 2, 10 and 30 minutes, then an hour",
    ),
    (
        "GroupMe",
        "crates/moqui-channels/src/groupme/api.rs",
        "timeout: Some(Duration::from_secs(60)),",
        "an upload 60 s",
    ),
    (
        "GroupMe",
        "crates/moqui-channels/src/groupme/mod.rs",
        ".timeout(Duration::from_secs(20))",
        "a file 20 s",
    ),
    (
        "GroupMe",
        "crates/moqui-channels/src/groupme/mod.rs",
        "RETRY_ATTEMPTS: i64 = 3;",
        "3 times at most",
    ),
    (
        "GroupMe",
        "crates/moqui-channels/src/groupme/push.rs",
        "MAX_BACKOFF: Duration = Duration::from_secs(300);",
        "doubling to 5 minutes",
    ),
    (
        "BlueBubbles (iMessage)",
        "crates/moqui-channels/src/bluebubbles/mod.rs",
        ".connect_timeout(Duration::from_secs(10))",
        "| 10 s;",
    ),
    (
        "BlueBubbles (iMessage)",
        "crates/moqui-channels/src/bluebubbles/mod.rs",
        ".timeout(Duration::from_secs(90))",
        "90 s for the text",
    ),
    (
        "BlueBubbles (iMessage)",
        "crates/moqui-channels/src/bluebubbles/api.rs",
        ".timeout(Duration::from_secs(60))",
        "a file read 60 s",
    ),
    (
        "BlueBubbles (iMessage)",
        "crates/moqui-channels/src/bluebubbles/sync.rs",
        "SYNC_AGAIN: Duration = Duration::from_secs(60);",
        "what was missed after 60 s",
    ),
    (
        "JMP (XMPP)",
        "crates/moqui-channels/src/jmp_commands.rs",
        "ANSWER_WAIT: Duration = Duration::from_secs(20);",
        "an answer 20 s",
    ),
    (
        "JMP (XMPP)",
        "crates/moqui-channels/src/jmp_client.rs",
        "UPLOAD_PUT: Duration = Duration::from_secs(120);",
        "a file sent 120 s",
    ),
    (
        "JMP (XMPP)",
        "crates/moqui-channels/src/jmp.rs",
        "FETCH_TIMEOUT: Duration = Duration::from_secs(30);",
        "a file read 30 s",
    ),
    (
        "JMP (XMPP)",
        "crates/moqui-channels/src/jmp_client.rs",
        "BACKOFF: [u64; 5] = [2, 5, 15, 30, 60];",
        "after 2, 5, 15 and 30 s, then each 60 s",
    ),
    (
        "A mesh radio",
        "crates/moqui-mesh/src/link.rs",
        "connect_timeout: Duration::from_secs(5),",
        "5 s to connect",
    ),
    (
        "SIP trunk",
        "crates/moqui-sip/src/ua.rs",
        "CONNECT_WAIT: Duration = Duration::from_secs(5);",
        "| 5 s;",
    ),
    (
        "SIP trunk",
        "crates/moqui-sip/src/ua.rs",
        "TLS_HANDSHAKE: Duration = Duration::from_secs(10);",
        "TLS 10 s",
    ),
    (
        "SIP trunk",
        "crates/moqui-sip/src/ua.rs",
        "REGISTER_WAIT: Duration = Duration::from_secs(32);",
        "registration 32 s",
    ),
    (
        "SIP trunk",
        "crates/moqui-sip/src/ua.rs",
        "MAX_BACKOFF: Duration = Duration::from_secs(300);",
        "doubling to 5 minutes",
    ),
    (
        "Git webhooks",
        "crates/moqui-git/src/service/hosting.rs",
        "WEBHOOK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);",
        "| 10 s |",
    ),
    (
        "Git mirrors",
        "crates/moqui-git/src/server/smart_http.rs",
        "ADVERTISEMENT_TIMEOUT: Duration = Duration::from_secs(60);",
        "60 s to the first answer",
    ),
    (
        "Git mirrors",
        "crates/moqui-git/src/server/smart_http.rs",
        "TRANSFER_TIMEOUT: Duration = Duration::from_secs(30 * 60);",
        "30 minutes to transfer",
    ),
    (
        "ACME authority",
        "crates/moqui-host/src/acme/order.rs",
        "START_LIMIT: Duration = Duration::from_secs(60);",
        "60 s to start",
    ),
    (
        "ACME authority",
        "crates/moqui-host/src/acme/order.rs",
        "FINISH_LIMIT: Duration = Duration::from_secs(180);",
        "180 s to finish",
    ),
    (
        "ACME authority",
        "crates/moqui-host/src/acme/order.rs",
        "RETRY_AFTER_MILLIS: i64 = 6 * 60 * 60 * 1000;",
        "6 hours after a failure",
    ),
    (
        "Federated XMPP servers",
        "crates/moqui-xmpp/src/s2s/stream.rs",
        "HANDSHAKE: Duration = Duration::from_secs(10);",
        "10 s for a handshake",
    ),
    (
        "Federated XMPP servers",
        "crates/moqui-xmpp/src/s2s/stream.rs",
        "AUTHENTICATE_WITHIN: Duration = Duration::from_secs(60);",
        "60 s to authenticate",
    ),
    (
        "Cloud KMS and Vault Transit",
        "crates/moqui-core/src/seal/methods/kms.rs",
        ".connect_timeout(Duration::from_secs(10))",
        "| 10 s;",
    ),
    (
        "Cloud KMS and Vault Transit",
        "crates/moqui-core/src/seal/methods/kms.rs",
        ".timeout(Duration::from_secs(30))",
        "; 30 s |",
    ),
    (
        "Remote agents and MCP servers",
        "crates/moqui-llm/src/remote.rs",
        "CONNECT_TIMEOUT: Duration = Duration::from_secs(5);",
        "| 5 s;",
    ),
    (
        "Report alert webhook",
        "crates/moqui-report/src/alert.rs",
        "timeout: Some(std::time::Duration::from_secs(10)),",
        "| 10 s;",
    ),
    (
        "Recovery webhook",
        "crates/moqui-report/src/recovery/execute.rs",
        "timeout: Some(std::time::Duration::from_secs(10)),",
        "| 10 s |",
    ),
    (
        "Recovery webhook",
        "crates/moqui-report/src/recovery/execute.rs",
        "MAX_ATTEMPTS: i64 = 5;",
        "5 attempts",
    ),
    (
        "S3 for backups",
        "crates/moqui-lib/src/s3.rs",
        "Duration::from_secs(60 + (len / 100_000) as u64)",
        "60 s a request, and a second more for each 100 KB",
    ),
    (
        "S3 for backups",
        "crates/moqui-lib/src/s3.rs",
        "request.timeout = Duration::from_secs(3600);",
        "an hour to complete or copy",
    ),
    (
        "S3 for backups",
        "crates/moqui-lib/src/s3.rs",
        "ATTEMPTS: u32 = 4;",
        "4 tries",
    ),
    (
        "S3 for backups",
        "crates/moqui-lib/src/s3.rs",
        "retry_wait: Duration::from_secs(4),",
        "4, 16 and 64 s apart",
    ),
    (
        "S3 for backups",
        "crates/moqui-lib/src/s3.rs",
        "self.retry_wait.saturating_mul(4_u32.saturating_pow(attempt - 1))",
        "4, 16 and 64 s apart",
    ),
    (
        "S3 object stores",
        "crates/moqui-core/src/service/object_store.rs",
        ".max_attempts(2)",
        "2 tries",
    ),
    (
        "S3 object stores",
        "crates/moqui-core/src/service/object_store.rs",
        ".retry_wait(std::time::Duration::from_millis(250))",
        "250 ms apart",
    ),
    (
        "SFTP servers",
        "crates/moqui-host/src/ssh/client.rs",
        "TIMEOUT: Duration = Duration::from_secs(120);",
        "120 s for a connection",
    ),
    (
        "SFTP servers",
        "crates/moqui-host/src/ssh/client.rs",
        "EXEC_DEADLINE: Duration = Duration::from_secs(30 * 60);",
        "a command 30 minutes",
    ),
    (
        "A CI runner's server",
        "crates/moqui-git/src/ci/runner/http.rs",
        "CALL_TIMEOUT: Duration = Duration::from_secs(120);",
        "120 s a call",
    ),
    (
        "A CI runner's server",
        "crates/moqui-git/src/ci/runner/http.rs",
        "TRANSFER_TIMEOUT: Duration = Duration::from_secs(60 * 60);",
        "an hour a transfer",
    ),
    (
        "A CI runner's server",
        "crates/moqui-git/src/ci/runner/http.rs",
        "ATTEMPTS: u32 = 4;",
        "4 tries",
    ),
    (
        "OpenTelemetry collector",
        "crates/moqui-core/src/telemetry/otlp.rs",
        ".connect_timeout(Duration::from_secs(2))",
        "| 2 s;",
    ),
    (
        "OpenTelemetry collector",
        "crates/moqui-core/src/telemetry/otlp.rs",
        "timeout: Some(Duration::from_secs(5)),",
        "; 5 s |",
    ),
    (
        "OpenTelemetry collector",
        "crates/moqui-core/src/telemetry/otlp.rs",
        "DEFAULT_MAX_RETRIES: u32 = 2;",
        "2 retries",
    ),
    (
        "OpenTelemetry collector",
        "crates/moqui-core/src/telemetry/otlp.rs",
        "DEFAULT_MAX_RETRY_AFTER: Duration = Duration::from_secs(15);",
        "at most 15 s",
    ),
    (
        "Docker or Podman host",
        "crates/moqui-lib/src/docker/mod.rs",
        "CALL_TIMEOUT: Duration = Duration::from_secs(60);",
        "| 60 s;",
    ),
    (
        "Docker or Podman host",
        "crates/moqui-lib/src/docker/mod.rs",
        "PULL_TIMEOUT: Duration = Duration::from_secs(5 * 60);",
        "a pull 5 minutes",
    ),
    (
        "Printers over IPP",
        "crates/moqui-host/src/ipp.rs",
        "TIMEOUT: Duration = Duration::from_secs(60);",
        "| 60 s |",
    ),
    (
        "Map providers",
        "runtime/components/base/framework/service/org/moqui/maps/MapProviders.js",
        ".timeout(10)",
        "| 10 s |",
    ),
    (
        "Map providers",
        "runtime/components/base/framework/service/org/moqui/maps/MapGeocoders.js",
        ".timeout(10)",
        "| 10 s |",
    ),
];

/// The systems whose row has no time of the code's own: settings, fields of their records, or the default client.
const BY_SETTING: &[&str] = &[
    "An external database a developer connects",
    "OpenSearch",
    "System messages to a remote",
    "Media helper",
];

/// v5.0.0-13.2.6: the times and retries that are constants of the code are the ones the document gives, and a system added
/// to the document is looked for in the code. It reads the source, so it does not prove that a call uses its constant: the
/// tests of each client do (`http_tests.rs`).
#[test]
fn the_times_of_connections_to_other_systems_are_the_documented_ones() {
    let Some(root) = repository() else { return };
    let text = std::fs::read_to_string(root.join("docs/security/External-Systems.md")).unwrap();
    let source = |file: &str| std::fs::read_to_string(root.join(file)).unwrap_or_else(|err| panic!("{file}: {err}"));
    let default_client = source("crates/moqui-lib/src/http.rs");
    for code in [
        "CONNECT_TIMEOUT: Duration = Duration::from_secs(10);",
        "DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);",
    ] {
        assert!(default_client.contains(code), "the default client: {code}");
    }
    assert!(
        text.contains("10 seconds to connect, 30 in all"),
        "the default client's times"
    );
    let (_, table) = text.split_once("| System |").expect("the table of systems");
    let rows: Vec<&str> = table.lines().skip(2).take_while(|line| line.starts_with('|')).collect();
    assert!(rows.len() > 35, "{} systems", rows.len());
    for (system, file, code, said) in DOCUMENTED {
        let row = rows
            .iter()
            .find(|row| row.starts_with(&format!("| {system}")))
            .unwrap_or_else(|| panic!("no row of {system}"));
        assert!(row.contains(said), "{system}: the document does not say '{said}'");
        assert!(
            source(file).contains(code),
            "{system}: '{said}' is documented, and {file} has no '{code}'"
        );
    }
    for row in rows {
        let known = DOCUMENTED.iter().map(|item| item.0).chain(BY_SETTING.iter().copied());
        assert!(
            known.into_iter().any(|system| row.starts_with(&format!("| {system}"))),
            "a system whose times nobody compares with the code: {row}"
        );
    }
}
