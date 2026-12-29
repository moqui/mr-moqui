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

//! Deployments end to end (plans/Dogfood.md §8.6, DG10; docs/interfaces/Pipelines.md "Deployments"): a real push of a
//! component with a deploy pipeline, `request#GitDeployment`, the pipeline's job on the fake host type ended as a
//! runner would end it, the approval, and the deploy step's call over loopback to a target that verifies the
//! attestation with the same code the target's `deploy#AttestedComponent` uses (`ci::attest::verify`; the target's own
//! gate is tested in moqui-devkit, `deploy/git_tests.rs`). The token the target issued is an item of an operational
//! vault (plans/archive/Vault-Instances.md §4.6), signing under the environment's machine access, or under the deployment's
//! lease, which its approval opens.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use super::*;
use crate::ci::{attest, deploy};
use crate::server::hosting_tests::refusals;
use moqui_vault_server::testing::OperationalVault;

const TOKEN: &str = "the-target-issued-this-0123456789";
const FORGED_TOKEN: &str = "not-what-the-target-issued-0123456789";
const DEPLOYMENTS: &str = "org.moqui.git.GitCiServices";

/// What the fake target was sent: the whole request, and the attestation when it verified.
#[derive(Clone, Debug, Default)]
struct Received {
    request: String,
    attestation: Option<attest::Attestation>,
    /// What `git ls-remote` of the repository answered with the fetch token sent (a fetching target, DG13).
    fetched: Option<String>,
}

/// A target over loopback: it verifies each attestation with `secret`, answers 200 with what a deploy answers when it
/// does, else 400 with the refusal, and keeps what it was sent.
/// The word of a run's, job's, deployment's, step's or runner's status.
fn word(row: &moqui_core::entity::EntityValue) -> String {
    crate::ci::word_of(row).unwrap_or_default()
}

fn fake_target(secret: &'static str) -> (String, Arc<Mutex<Vec<Received>>>) {
    fake_target_fetching(secret, None)
}

/// [`fake_target`] that, given the source's repository URL, lists its refs with the fetch token it is sent, as a
/// target fetches while the source's deploy step waits for its answer.
fn fake_target_fetching(secret: &'static str, repository_url: Option<String>) -> (String, Arc<Mutex<Vec<Received>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let own = base.clone();
    let received: Arc<Mutex<Vec<Received>>> = Arc::default();
    let kept = Arc::clone(&received);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            let mut length = 0_usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse().unwrap_or(0);
                    }
                }
                head.push_str(&line);
            }
            let mut body = vec![0_u8; length];
            reader.read_exact(&mut body).unwrap();
            let body = String::from_utf8_lossy(&body).into_owned();
            let json: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
            let verified = attest::verify(
                secret,
                json["attestation"].as_str().unwrap_or_default(),
                json["signature"].as_str().unwrap_or_default(),
                crate::ci::now_millis(),
                300_000,
            )
            .and_then(|attestation| {
                attest::check_audience(&attestation, std::slice::from_ref(&own)).map(|()| attestation)
            });
            let (status, answer) = match &verified {
                Ok(attestation) => (
                    "200 OK",
                    serde_json::json!({
                        "componentName": attestation.component,
                        "commitId": attestation.commit_id,
                        "deployStatus": "deployed",
                        "deploymentId": attestation.deployment_id,
                        "report": {"problems": []},
                    }),
                ),
                Err(refusal) => (
                    "400 Bad Request",
                    serde_json::json!({"errorCode": 400, "errors": refusal.to_string()}),
                ),
            };
            let fetched = match (&repository_url, json["fetchToken"].as_str()) {
                (Some(url), Some(token)) => std::process::Command::new("git")
                    .args([
                        "-c",
                        &format!("http.extraHeader=Authorization: Bearer {token}"),
                        "-c",
                        "credential.helper=",
                        "ls-remote",
                        url,
                    ])
                    .env("GIT_TERMINAL_PROMPT", "0")
                    .env("GIT_ASKPASS", "false")
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .output()
                    .ok()
                    .map(|out| String::from_utf8_lossy(&out.stdout).into_owned()),
                _ => None,
            };
            moqui_lib::sync::lock(&kept).push(Received {
                request: format!("{head}\r\n{body}"),
                attestation: verified.ok(),
                fetched,
            });
            let answer = answer.to_string();
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    (base, received)
}

const SITE_CI: &str = r#"<ci>
    <pipeline name="release" on="deploy">
        <job name="build" image="moqui-build:1" pool="linux"><step run="./moq test site"/></job>
    </pipeline>
</ci>"#;

/// Protect main of `repository`: pushed to by its writers only.
fn protect_main(fixture: &Fixture, repository: &str) {
    ok(
        fixture,
        WRITER,
        "org.moqui.git.GitServices.store#GitBranchRule",
        &[
            ("repositoryId", s(repository)),
            ("refPattern", s("main")),
            ("pushUserGroupId", s("GIT_WRITERS")),
        ],
    );
}

/// A fixture whose deploy calls may reach loopback, and the repository `site`: a component with the release pipeline,
/// pushed to main (protected) by the writer. The work tree and main's commit.
fn site(name: &str) -> (Fixture, String, Work, String) {
    site_kept_by(name, None)
}

/// [`site`], its repository kept by the application whose services are given: `test.DeployApp.check#Write` is its
/// `rest-write-check-service`.
fn site_kept_by(name: &str, application: Option<&str>) -> (Fixture, String, Work, String) {
    let keeper = r#"/><git-server rest-write-check-service="test.DeployApp.check#Write""#;
    let conf = format!(r#"deploy-private-network="true"{}"#, application.map_or("", |_| keeper));
    let fixture = ci_fixture(name, "success", &conf);
    if let Some(services) = application {
        install_application(&fixture, "DeployApp", services);
    }
    let base = http_server(fixture.context.factory());
    define(&fixture, "site", "db");
    let work = Work::new(&fixture, &base, WRITER, "site");
    let commit = work.push(
        &fixture,
        &[("component.xml", r#"<component name="site"/>"#), ("ci.xml", SITE_CI)],
        "main",
    );
    protect_main(&fixture, "site");
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        // a second maintainer, to approve, and an account that does not view the repository
        crate::server::tests::user(&fixture.entity, "git.second");
        crate::server::tests::user(&fixture.entity, "git.nobody");
        let mut member = EntityValue::make(&fixture.entity, "moqui.security.UserGroupMember").unwrap();
        member.set("userId", s("git.second"));
        member.set("userGroupId", s("GIT_WRITERS"));
        member.set(
            "fromDate",
            moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
        );
        member.create(&fixture.entity).unwrap();
    }
    (fixture, base, work, commit)
}

fn environment(fixture: &Fixture, target: &str, token: &str, approval: bool) -> String {
    let out = ok(
        fixture,
        WRITER,
        &format!("{DEPLOYMENTS}.store#CiEnvironment"),
        &[
            ("repositoryId", s("site")),
            ("name", s("prod")),
            ("targetUrl", s(target)),
            ("requiredPipeline", s("release")),
            ("approvalRequired", Value::Bool(approval)),
            ("allowedRefs", s("main")),
        ],
    );
    let id = to_plain_string(&out["environmentId"]);
    token_vault(fixture, &id, token, "tok");
    id
}

/// The target's `token` as an item of a new operational vault (users named for `tag`), the environment's vault, and
/// the environment's machine access to it (given by its approver, as a VAULT_ADMIN turns it on).
fn token_vault(fixture: &Fixture, environment_id: &str, token: &str, tag: &str) -> OperationalVault {
    let _entered = fixture.context.enter();
    let binding = deploy::token_binding(environment_id);
    let mut vault = OperationalVault::new(&fixture.entity, tag);
    vault.item(
        "api-key",
        &binding,
        &serde_json::json!({ "keyId": "target", "secret": token }),
    );
    {
        let _authz = fixture.context.disable_authz();
        // the grant before: one vault's machine access signs
        let _ = fixture
            .entity
            .find("moqui.security.vault.VaultMachineAccess")
            .unwrap()
            .eq("environmentId", s(&deploy::machine_environment(environment_id)))
            .delete_all();
        let mut row = rows(
            fixture,
            crate::ci::CI_ENVIRONMENT,
            &[("gitCiEnvironmentId", environment_id)],
        )
        .remove(0);
        row.set("vaultId", s(&vault.vault_id));
        row.set("machineAccess", s("Y"));
        row.update(&fixture.entity).unwrap();
    }
    vault.give_machine_access(
        &fixture.entity,
        &deploy::machine_environment(environment_id),
        &[binding],
    );
    vault
}

fn deployment(fixture: &Fixture, id: &str) -> EntityValue {
    rows(fixture, "moqui.resource.GitDeployment", &[("deploymentId", id)]).remove(0)
}

/// Ask for a deployment of main as the writer, and end its run's one job as `status`. The deployment's id.
fn requested_and_run(fixture: &Fixture, status: &'static str) -> String {
    let out = ok(
        fixture,
        WRITER,
        &format!("{DEPLOYMENTS}.request#GitDeployment"),
        &[("repositoryId", s("site")), ("environment", s("prod"))],
    );
    assert_eq!(to_plain_string(&out["statusCode"]), deploy::WAITING_PIPELINE, "{out:?}");
    let id = to_plain_string(&out["deploymentId"]);
    let run_id = to_plain_string(&out["pipelineRunId"]);
    let run = rows(fixture, "moqui.resource.GitPipelineRun", &[("pipelineRunId", &run_id)]).remove(0);
    assert_eq!(
        (text(&run, "event"), text(&run, "pipelineName"), text(&run, "trusted")),
        ("deploy".into(), "release".into(), "Y".into())
    );
    start(fixture);
    let job = job_named(fixture, &run_id, "build");
    assert_eq!(word(&job), "running", "{}", text(&job, "statusMessage"));
    let _entered = fixture.context.enter();
    let outcome = engine::Outcome {
        status,
        exit_code: Some(i64::from(status != "success")),
        message: None,
    };
    assert!(engine::finish_job(&fixture.entity, &text(&job, "gitJobRunId"), &outcome).unwrap());
    id
}

fn step(fixture: &Fixture, id: &str) {
    let _entered = fixture.context.enter();
    deploy::step(&fixture.entity, id).unwrap();
}

#[test]
fn a_deployment_runs_its_pipeline_then_posts_a_signed_attestation_its_target_verifies() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let (fixture, _base, work, commit) = site("ci-deploy-run");
    let (target, received) = fake_target(TOKEN);
    let environment_id = environment(&fixture, &target, TOKEN, false);
    let request = format!("{DEPLOYMENTS}.request#GitDeployment");

    // the update right, and a repository the caller does not view is not found
    let (_, errors) = call(
        &fixture,
        READER,
        &request,
        &[("repositoryId", s("site")), ("environment", s("prod"))],
    );
    assert!(errors.contains("needs the update right"), "{errors}");
    let (_, errors) = call(
        &fixture,
        "git.nobody",
        &request,
        &[("repositoryId", s("site")), ("environment", s("prod"))],
    );
    assert!(errors.contains("not found"), "{errors}");
    // a branch neither protected nor in allowedRefs, and a commit that is not the branch's head
    let feature = work.push(&fixture, &[("notes.txt", "a feature")], "feature");
    let (_, errors) = call(
        &fixture,
        WRITER,
        &request,
        &[
            ("repositoryId", s("site")),
            ("environment", s("prod")),
            ("refName", s("feature")),
        ],
    );
    assert!(errors.contains("is neither"), "{errors}");
    let (_, errors) = call(
        &fixture,
        WRITER,
        &request,
        &[
            ("repositoryId", s("site")),
            ("environment", s("prod")),
            ("commitId", s(&feature)),
        ],
    );
    // DG13: a commit of the branch may be older than its head; one that is not on it is refused
    assert!(errors.contains("is not on refs/heads/main"), "{errors}");
    // the branch and the tag are refs themselves: a revision expression would make an ancestor the branch's head
    for (ref_name, branch) in [
        ("main~1", None),
        ("refs/tags/v1^1", None),
        ("refs/tags/v1", Some("main~1")),
    ] {
        let mut parameters = vec![
            ("repositoryId", s("site")),
            ("environment", s("prod")),
            ("refName", s(ref_name)),
        ];
        parameters.extend(branch.map(|branch| ("branch", s(branch))));
        let (_, errors) = call(&fixture, WRITER, &request, &parameters);
        assert!(errors.contains("is not a branch or tag name"), "{ref_name}: {errors}");
    }

    let id = requested_and_run(&fixture, "success");
    let row = deployment(&fixture, &id);
    assert_eq!(word(&row), deploy::DEPLOYING, "{}", text(&row, "errorText"));
    assert_eq!(
        text(&row, "approvalRequired"),
        "N",
        "main is protected and no approval is required"
    );
    assert!(received.lock().unwrap().is_empty(), "nothing is sent before the step");
    step(&fixture, &id);
    let row = deployment(&fixture, &id);
    assert_eq!(word(&row), deploy::DEPLOYED, "{}", text(&row, "errorText"));
    assert_eq!(text(&row, "componentName"), "site");
    assert!(
        text(&row, "deployResult").contains("\"deployed\""),
        "{}",
        text(&row, "deployResult")
    );
    // a second step of the same deployment calls nothing
    step(&fixture, &id);
    let sent = received.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "one call");
    let attestation = sent[0]
        .attestation
        .clone()
        .expect("the target verified the attestation");
    assert_eq!(
        (
            attestation.commit_id.as_str(),
            attestation.component.as_str(),
            attestation.pipeline.as_str(),
            attestation.ref_name.as_str(),
            attestation.environment.as_str(),
            attestation.deployment_id.as_str(),
            attestation.run_status.as_str(),
        ),
        (
            commit.as_str(),
            "site",
            "release",
            "refs/heads/main",
            "prod",
            id.as_str(),
            "success"
        )
    );
    assert!(
        attestation.repository_url.ends_with("/git/site.git"),
        "{}",
        attestation.repository_url
    );
    // addressed to the target it was posted to, the environment's data types signed with it (none named)
    assert_eq!(attestation.audience, attest::base_url(&target));
    assert!(attestation.data_types.is_empty());
    assert!(
        sent[0].request.starts_with("POST /rest/s1/moqui/components/deploy "),
        "{}",
        sent[0].request
    );
    // the token is in no request, no answer and no row a service reads, and was read under the machine access only
    assert!(!sent[0].request.contains(TOKEN));
    let got = ok(
        &fixture,
        WRITER,
        &format!("{DEPLOYMENTS}.get#GitDeployment"),
        &[("deploymentId", s(&id))],
    );
    let environments = ok(
        &fixture,
        WRITER,
        &format!("{DEPLOYMENTS}.find#CiEnvironments"),
        &[("repositoryId", s("site"))],
    );
    for answer in [format!("{got:?}"), format!("{environments:?}"), format!("{row:?}")] {
        assert!(!answer.contains(TOKEN), "{answer}");
    }
    assert!(format!("{environments:?}").contains("hasToken"));
    // the target's and clone URLs to a maintainer only
    assert!(format!("{environments:?}").contains(&target));
    let read = ok(
        &fixture,
        READER,
        &format!("{DEPLOYMENTS}.find#CiEnvironments"),
        &[("repositoryId", s("site"))],
    );
    assert!(!format!("{read:?}").contains("127.0.0.1"), "{read:?}");
    assert!(format!("{read:?}").contains("prod"));
    let environment = rows(
        &fixture,
        "moqui.resource.GitCiEnvironment",
        &[("gitCiEnvironmentId", &environment_id)],
    )
    .remove(0);
    assert_eq!(
        (
            text(&environment, "lastCommitId"),
            text(&environment, "lastDeploymentId")
        ),
        (commit.clone(), id.clone())
    );
    // the commit's status, under a context of its own
    let states = statuses(&fixture, "site", &commit);
    assert_eq!(states["deploy/prod"].0, "success", "{states:?}");
    // read with the view right; not found to one who does not view the repository
    let found = ok(
        &fixture,
        READER,
        &format!("{DEPLOYMENTS}.find#GitDeployments"),
        &[("repositoryId", s("site"))],
    );
    assert_eq!(found["deploymentCount"], Value::I64(1));
    // whether it went through, and of what; what the target reports of itself is a maintainer's to read
    let Value::List(list) = &found["deploymentList"] else {
        panic!("{found:?}")
    };
    let Value::Map(read) = &list[0] else { panic!("{list:?}") };
    let result: serde_json::Value =
        serde_json::from_str(&moqui_lib::object::to_plain_string(&read["deployResult"])).unwrap();
    assert_eq!(
        result,
        serde_json::json!({"status": "deployed", "component": "site", "commitId": commit})
    );
    assert!(text(&row, "deployResult").contains("problems"));
    let (_, errors) = call(
        &fixture,
        "git.nobody",
        &format!("{DEPLOYMENTS}.get#GitDeployment"),
        &[("deploymentId", s(&id))],
    );
    assert!(errors.contains("no deployment"), "{errors}");
    let (_, errors) = call(
        &fixture,
        "git.nobody",
        &format!("{DEPLOYMENTS}.find#GitDeployments"),
        &[("repositoryId", s("site"))],
    );
    assert!(errors.contains("not found"), "{errors}");

    // a token the target did not issue: the target refuses the forged attestation, and the deployment fails with its
    // answer, the token still in no row
    token_vault(&fixture, &environment_id, FORGED_TOKEN, "forged");
    let forged = requested_and_run(&fixture, "success");
    step(&fixture, &forged);
    let row = deployment(&fixture, &forged);
    assert_eq!(word(&row), deploy::FAILED);
    assert!(
        text(&row, "errorText").contains("signature does not verify"),
        "{}",
        text(&row, "errorText")
    );
    assert!(!format!("{row:?}").contains(FORGED_TOKEN));
    assert!(received.lock().unwrap()[1].attestation.is_none());
    // the target's words are on the row for a maintainer, not on the public status nor for a reader
    assert_eq!(statuses(&fixture, "site", &commit)["deploy/prod"].1, "Deploy failed");
    let get = format!("{DEPLOYMENTS}.get#GitDeployment");
    let got = ok(&fixture, WRITER, &get, &[("deploymentId", s(&forged))]);
    assert!(format!("{got:?}").contains("signature does not verify"));
    let got = ok(&fixture, READER, &get, &[("deploymentId", s(&forged))]);
    assert!(!format!("{got:?}").contains("signature"), "{got:?}");
    let found = ok(
        &fixture,
        READER,
        &format!("{DEPLOYMENTS}.find#GitDeployments"),
        &[("repositoryId", s("site"))],
    );
    assert!(!format!("{found:?}").contains("signature"), "{found:?}");
    // paged in the database, with the count of all
    let page = |index: i64| {
        ok(
            &fixture,
            READER,
            &format!("{DEPLOYMENTS}.find#GitDeployments"),
            &[
                ("repositoryId", s("site")),
                ("pageSize", Value::I64(1)),
                ("pageIndex", Value::I64(index)),
            ],
        )
    };
    let (first, second) = (page(0), page(1));
    assert_eq!(first["deploymentCount"], Value::I64(2));
    let ids = |answer: &BTreeMap<String, Value>| match &answer["deploymentList"] {
        Value::List(list) => list
            .iter()
            .map(|row| match row {
                Value::Map(row) => to_plain_string(&row["deploymentId"]),
                _ => String::new(),
            })
            .collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    assert_eq!((ids(&first), ids(&second)), (vec![forged.clone()], vec![id.clone()]));
}

/// decide#GitDeployment is the one approval step: a run an approver approved (its job in the environment) does not
/// approve the deployment; and a branch no rule protects, deployed because allowedRefs names it, waits for an approver
/// though the environment requires none.
#[test]
fn an_approved_run_still_waits_for_decide_and_an_unprotected_branch_waits_for_an_approver() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let (fixture, _base, work, _commit) = site("ci-deploy-decide");
    let (target, received) = fake_target(TOKEN);
    let environment_id = environment(&fixture, &target, TOKEN, false);
    let request = format!("{DEPLOYMENTS}.request#GitDeployment");
    ok(
        &fixture,
        WRITER,
        &format!("{DEPLOYMENTS}.store#CiEnvironment"),
        &[
            ("repositoryId", s("site")),
            ("environmentId", s(&environment_id)),
            ("allowedRefs", s("main feature")),
        ],
    );
    // feature: named by allowedRefs, protected by no rule
    work.push(&fixture, &[("notes.txt", "a feature")], "feature");
    let out = ok(
        &fixture,
        WRITER,
        &request,
        &[
            ("repositoryId", s("site")),
            ("environment", s("prod")),
            ("refName", s("feature")),
        ],
    );
    let unprotected = to_plain_string(&out["deploymentId"]);
    assert_eq!(text(&deployment(&fixture, &unprotected), "approvalRequired"), "Y");
    start(&fixture);
    let job = job_named(&fixture, &to_plain_string(&out["pipelineRunId"]), "build");
    {
        let _entered = fixture.context.enter();
        let outcome = engine::Outcome {
            status: "success",
            exit_code: Some(0),
            message: None,
        };
        assert!(engine::finish_job(&fixture.entity, &text(&job, "gitJobRunId"), &outcome).unwrap());
    }
    assert_eq!(word(&deployment(&fixture, &unprotected)), deploy::WAITING_APPROVAL);

    // an environment that requires approval, whose pipeline's job is in it: the run waits for its own approval
    ok(
        &fixture,
        WRITER,
        &format!("{DEPLOYMENTS}.store#CiEnvironment"),
        &[
            ("repositoryId", s("site")),
            ("environmentId", s(&environment_id)),
            ("approvalRequired", Value::Bool(true)),
        ],
    );
    let in_environment = SITE_CI.replace(r#"pool="linux">"#, r#"pool="linux" environment="prod">"#);
    work.push(&fixture, &[("ci.xml", &in_environment)], "main");
    let out = ok(
        &fixture,
        WRITER,
        &request,
        &[("repositoryId", s("site")), ("environment", s("prod"))],
    );
    let id = to_plain_string(&out["deploymentId"]);
    let run_id = to_plain_string(&out["pipelineRunId"]);
    let run = rows(&fixture, "moqui.resource.GitPipelineRun", &[("pipelineRunId", &run_id)]).remove(0);
    assert_eq!(
        text(&run, "approvalState"),
        "waiting",
        "{}",
        text(&run, "statusMessage")
    );
    ok(
        &fixture,
        "git.second",
        "org.moqui.git.GitCiServices.approve#PipelineRun",
        &[("pipelineRunId", s(&run_id))],
    );
    start(&fixture);
    let job = job_named(&fixture, &run_id, "build");
    assert_eq!(word(&job), "running", "{}", text(&job, "statusMessage"));
    {
        let _entered = fixture.context.enter();
        let outcome = engine::Outcome {
            status: "success",
            exit_code: Some(0),
            message: None,
        };
        assert!(engine::finish_job(&fixture.entity, &text(&job, "gitJobRunId"), &outcome).unwrap());
    }
    let row = deployment(&fixture, &id);
    assert_eq!(
        (word(&row), text(&row, "decidedByUserId")),
        (deploy::WAITING_APPROVAL.into(), String::new()),
        "the run's approval is not the deployment's"
    );
    ok(
        &fixture,
        "git.second",
        &format!("{DEPLOYMENTS}.decide#GitDeployment"),
        &[("deploymentId", s(&id)), ("decision", s("approve"))],
    );
    assert_eq!(word(&deployment(&fixture, &id)), deploy::DEPLOYING);
    assert!(received.lock().unwrap().is_empty());
}

/// The deploy step is claimed by one conditional update: two steps of one deployment at once call the target once.
/// `resume` starts a step nobody took, and fails one that began past its time and never ended.
#[test]
fn the_deploy_step_is_claimed_once_and_resume_starts_or_ends_a_step() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let (fixture, _base, _work, commit) = site("ci-deploy-step");
    let (target, received) = fake_target(TOKEN);
    environment(&fixture, &target, TOKEN, false);
    let id = requested_and_run(&fixture, "success");
    let factory = Arc::clone(fixture.context.factory());
    let steps: Vec<_> = (0..4)
        .map(|_| {
            let factory = Arc::clone(&factory);
            let id = id.clone();
            std::thread::spawn(move || {
                let context = factory.new_context();
                let _entered = context.enter();
                deploy::step(&factory.entity().unwrap(), &id).unwrap();
            })
        })
        .collect();
    for step in steps {
        step.join().unwrap();
    }
    assert_eq!(received.lock().unwrap().len(), 1, "one call of the target");
    assert_eq!(word(&deployment(&fixture, &id)), deploy::DEPLOYED);

    // a step nobody took (the server stopped before its thread ran): resume starts it
    let waiting = requested_and_run(&fixture, "success");
    let now = crate::ci::now_millis();
    {
        let _entered = fixture.context.enter();
        assert_eq!(deploy::resume(&fixture.entity, now + 120_000).unwrap(), (1, 0));
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while word(&deployment(&fixture, &waiting)) == deploy::DEPLOYING && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(word(&deployment(&fixture, &waiting)), deploy::DEPLOYED);
    assert_eq!(received.lock().unwrap().len(), 2);

    // a step that began and never ended (the server stopped while it ran): failed past its time, said generically
    let stuck = requested_and_run(&fixture, "success");
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let mut row = deployment(&fixture, &stuck);
        row.set("startedDate", moqui_core::user::stamp_value(now));
        row.update(&fixture.entity).unwrap();
        assert_eq!(deploy::resume(&fixture.entity, now + 16 * 60_000).unwrap(), (0, 1));
    }
    let row = deployment(&fixture, &stuck);
    assert_eq!(word(&row), deploy::FAILED);
    assert!(
        text(&row, "errorText").contains("never ended"),
        "{}",
        text(&row, "errorText")
    );
    assert_eq!(statuses(&fixture, "site", &commit)["deploy/prod"].1, "Deploy failed");
    assert_eq!(received.lock().unwrap().len(), 2);
}

/// An environment refuses a clone URL with credentials in it, an approver group that does not exist and a token
/// shorter than 32 characters. Its approver group is named to who maintains the repository; a reader is told that one is
/// set, and that read is no refused use. A change that names no group is taken whatever the stored one is.
#[test]
fn an_environment_refuses_a_clone_url_with_credentials_an_unknown_group_and_a_short_token() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let (fixture, _base, _work, _commit) = site("ci-deploy-environment");
    let store = format!("{DEPLOYMENTS}.store#CiEnvironment");
    let stored = |more: &[(&str, Value)]| {
        let mut parameters = vec![
            ("repositoryId", s("site")),
            ("name", s("prod")),
            ("targetUrl", s("https://target.example.com")),
        ];
        parameters.extend(more.iter().cloned());
        call(&fixture, WRITER, &store, &parameters).1
    };
    for url in [
        "https://user:secret@source.example.com/site.git",
        "https://token@source.example.com/site.git",
    ] {
        let errors = stored(&[("cloneUrl", s(url))]);
        assert!(errors.contains("no user or password"), "{url}: {errors}");
        assert!(!errors.contains("secret@"), "{errors}");
    }
    let errors = stored(&[("approverGroupId", s("NO_SUCH_GROUP"))]);
    assert!(errors.contains("no user group NO_SUCH_GROUP"), "{errors}");
    // a token is an item of the environment's vault, never a parameter or a row's (plans/archive/Vault-Instances.md §4.6)
    let errors = stored(&[("token", s(TOKEN))]);
    assert!(errors.contains("never a parameter"), "{errors}");
    assert!(!errors.contains(TOKEN), "{errors}");
    // naming managed instances is an INSTANCE_ADMIN's, and machine access to the token a VAULT_ADMIN's
    let errors = stored(&[("instanceEnvironmentId", s("prod-env"))]);
    assert!(errors.contains("INSTANCE_ADMIN"), "{errors}");
    let errors = stored(&[("machineAccess", Value::Bool(true))]);
    assert!(errors.contains("VAULT_ADMIN"), "{errors}");
    let errors = stored(&[("vaultId", s("no-such-vault"))]);
    assert!(errors.contains("no operational vault"), "{errors}");
    assert!(stored(&[
        ("cloneUrl", s("ssh://git@source.example.com/site.git")),
        ("dataTypes", s("seed, seed-initial")),
        ("approverGroupId", s("GIT_WRITERS")),
    ])
    .is_empty());
    let shown = |user: &str| {
        let found = ok(
            &fixture,
            user,
            &format!("{DEPLOYMENTS}.find#CiEnvironments"),
            &[("repositoryId", s("site"))],
        );
        let Value::List(environments) = &found["environmentList"] else {
            panic!("a list: {found:?}");
        };
        let Value::Map(environment) = &environments[0] else {
            panic!("a map: {found:?}");
        };
        ["dataTypes", "approverGroupSet", "approverGroupId"].map(|name| to_plain_string(&environment[name]))
    };
    assert_eq!(shown(WRITER), ["seed, seed-initial", "true", "GIT_WRITERS"]);
    assert_eq!(shown(READER), ["seed, seed-initial", "true", ""]);
    assert_eq!(refusals(&fixture, "site", READER), 0);
    // the stored group is gone since: another field is changed, and the group stays as it is
    let environment = &rows(&fixture, crate::ci::CI_ENVIRONMENT, &[("name", "prod")])[0];
    let id = text(environment, "gitCiEnvironmentId");
    set(
        &fixture,
        crate::ci::CI_ENVIRONMENT,
        "gitCiEnvironmentId",
        &id,
        &[("approverUserGroupId", s("GONE_GROUP"))],
    );
    assert_eq!(stored(&[("environmentId", s(&id)), ("dataTypes", s("seed"))]), "");
    assert_eq!(shown(WRITER), ["seed", "true", "GONE_GROUP"]);
}

/// An environment names the vault of its target's token only for a current member of that operational vault (any
/// role) or a VAULT_ADMIN; a vault the caller is not in is refused in the same words as one that does not exist.
#[test]
fn an_environment_names_only_a_vault_its_caller_is_a_member_of() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let (fixture, _base, _work, _commit) = site("ci-deploy-env-vault");
    let store = format!("{DEPLOYMENTS}.store#CiEnvironment");
    // each a new environment, named `name`
    let stored = |name: &str, vault_id: &str| {
        call(
            &fixture,
            WRITER,
            &store,
            &[("repositoryId", s("site")), ("name", s(name)), ("vaultId", s(vault_id))],
        )
        .1
    };
    let (vault, other) = {
        let _entered = fixture.context.enter();
        (
            OperationalVault::new(&fixture.entity, "envvault"),
            OperationalVault::new(&fixture.entity, "envother"),
        )
    };
    let missing = stored("staging", "no-such-vault");
    assert!(missing.contains("no operational vault no-such-vault"), "{missing}");
    let not_in = stored("staging", &vault.vault_id);
    assert_eq!(not_in.replace(&vault.vault_id, "no-such-vault"), missing);
    // a member of an earlier key version only is no current member
    let member = |key_version: i64| {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let mut row = EntityValue::make(&fixture.entity, "moqui.security.vault.VaultMember").unwrap();
        row.set("vaultId", s(&vault.vault_id));
        row.set("userId", s(WRITER));
        row.set("keyVersion", Value::I64(key_version));
        row.set("roleEnumId", s("VrReveal"));
        row.create(&fixture.entity).unwrap();
    };
    member(0);
    assert_eq!(stored("staging", &vault.vault_id), not_in);
    member(1);
    assert!(stored("staging", &vault.vault_id).is_empty());
    let named = rows(&fixture, crate::ci::CI_ENVIRONMENT, &[("name", "staging")]).remove(0);
    assert_eq!(text(&named, "vaultId"), vault.vault_id);
    // a VAULT_ADMIN names any operational vault, and still none that does not exist
    assert!(stored("qa", &other.vault_id).contains("no operational vault"));
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let mut row = EntityValue::make(&fixture.entity, "moqui.security.UserGroupPermission").unwrap();
        row.set("userGroupId", s("GIT_WRITERS"));
        row.set("userPermissionId", s("VAULT_ADMIN"));
        row.set(
            "fromDate",
            moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
        );
        row.create(&fixture.entity).unwrap();
    }
    assert!(stored("qa", &other.vault_id).is_empty());
    assert!(stored("test", "no-such-vault").contains("no operational vault no-such-vault"));
}

#[test]
fn a_failed_pipeline_refuses_and_an_approval_is_another_approvers() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let (fixture, _base, _work, commit) = site("ci-deploy-approve");
    let (target, received) = fake_target(TOKEN);
    let environment_id = environment(&fixture, &target, TOKEN, true);
    let decide = format!("{DEPLOYMENTS}.decide#GitDeployment");

    // a run that fails fails the deployment, and nothing is sent
    let failed = requested_and_run(&fixture, "failure");
    let row = deployment(&fixture, &failed);
    assert_eq!(word(&row), deploy::FAILED);
    assert!(
        text(&row, "errorText").contains("ended failure"),
        "{}",
        text(&row, "errorText")
    );
    assert_eq!(statuses(&fixture, "site", &commit)["deploy/prod"].0, "failure");

    // a run that passes waits for an approver: not the requester, not a reader
    let waiting = requested_and_run(&fixture, "success");
    assert_eq!(word(&deployment(&fixture, &waiting)), deploy::WAITING_APPROVAL);
    assert_eq!(statuses(&fixture, "site", &commit)["deploy/prod"].0, "pending");
    let (_, errors) = call(
        &fixture,
        WRITER,
        &decide,
        &[("deploymentId", s(&waiting)), ("decision", s("approve"))],
    );
    assert!(errors.contains("another than who asked"), "{errors}");
    // reading it, its list and its run is no refused use of a reader's
    for (service, name, value) in [
        ("get#GitDeployment", "deploymentId", waiting.clone()),
        ("find#GitDeployments", "repositoryId", "site".to_string()),
        (
            "get#PipelineRun",
            "pipelineRunId",
            text(&deployment(&fixture, &waiting), "pipelineRunId"),
        ),
    ] {
        ok(
            &fixture,
            READER,
            &format!("{DEPLOYMENTS}.{service}"),
            &[(name, s(&value))],
        );
        assert_eq!(refusals(&fixture, "site", READER), 0, "{service}");
    }
    let refused_reader = || {
        let parameters = [("deploymentId", s(&waiting)), ("decision", s("approve"))];
        call(&fixture, READER, &decide, &parameters).1
    };
    let errors = refused_reader();
    assert!(errors.contains("delete right"), "{errors}");
    // with an approver group its members decide, and a refusal says that the environment names one, not which
    ok(
        &fixture,
        WRITER,
        &format!("{DEPLOYMENTS}.store#CiEnvironment"),
        &[
            ("repositoryId", s("site")),
            ("environmentId", s(&environment_id)),
            ("approverGroupId", s("GIT_WRITERS")),
        ],
    );
    let errors = refused_reader();
    assert!(
        errors.contains("a deployment is decided only by members of the approver group its environment names"),
        "{errors}"
    );
    let got = ok(
        &fixture,
        "git.second",
        &format!("{DEPLOYMENTS}.get#GitDeployment"),
        &[("deploymentId", s(&waiting))],
    );
    assert_eq!(got["canDecide"], Value::Bool(true));
    ok(
        &fixture,
        "git.second",
        &decide,
        &[("deploymentId", s(&waiting)), ("decision", s("approve"))],
    );
    let row = deployment(&fixture, &waiting);
    assert_eq!(
        (word(&row), text(&row, "decidedByUserId")),
        (deploy::DEPLOYING.into(), "git.second".into())
    );
    step(&fixture, &waiting);
    assert_eq!(word(&deployment(&fixture, &waiting)), deploy::DEPLOYED);
    assert_eq!(received.lock().unwrap().len(), 1);

    // refused, with its reason; and one cancelled by its requester while its run waits, with the run
    let refused = requested_and_run(&fixture, "success");
    ok(
        &fixture,
        "git.second",
        &decide,
        &[
            ("deploymentId", s(&refused)),
            ("decision", s("refuse")),
            ("reason", s("not on a Friday")),
        ],
    );
    let row = deployment(&fixture, &refused);
    assert_eq!(word(&row), deploy::REFUSED);
    assert!(text(&row, "errorText").contains("not on a Friday"));
    let out = ok(
        &fixture,
        WRITER,
        &format!("{DEPLOYMENTS}.request#GitDeployment"),
        &[("repositoryId", s("site")), ("environment", s("prod"))],
    );
    let cancelled = to_plain_string(&out["deploymentId"]);
    ok(
        &fixture,
        WRITER,
        &format!("{DEPLOYMENTS}.cancel#GitDeployment"),
        &[("deploymentId", s(&cancelled))],
    );
    assert_eq!(word(&deployment(&fixture, &cancelled)), deploy::CANCELLED);
    let run = rows(
        &fixture,
        "moqui.resource.GitPipelineRun",
        &[("pipelineRunId", &to_plain_string(&out["pipelineRunId"]))],
    )
    .remove(0);
    assert_eq!(word(&run), "cancelled");
    assert_eq!(received.lock().unwrap().len(), 1, "only the approved one was sent");
}

#[test]
fn a_repository_that_is_not_a_component_is_not_deployable_here() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = ci_fixture("ci-deploy-framework", "success", r#"deploy-private-network="true""#);
    let base = http_server(fixture.context.factory());
    define(&fixture, "site", "db");
    let work = Work::new(&fixture, &base, WRITER, "site");
    work.push(&fixture, &[("Cargo.toml", "[workspace]"), ("ci.xml", SITE_CI)], "main");
    protect_main(&fixture, "site");
    let (target, received) = fake_target(TOKEN);
    environment(&fixture, &target, TOKEN, false);
    let id = requested_and_run(&fixture, "success");
    step(&fixture, &id);
    let row = deployment(&fixture, &id);
    assert_eq!(word(&row), deploy::FAILED);
    assert!(
        text(&row, "errorText").contains("not deployable here"),
        "{}",
        text(&row, "errorText")
    );
    assert!(received.lock().unwrap().is_empty());
}

/// Call `name` as `user` inside a transaction with the transaction cache on (as `service-facade@tx-cache` makes an
/// operation's transaction once an XML service runs in it), so its entity writes are held until the commit.
fn call_cached(fixture: &Fixture, user: &str, name: &str, parameters: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let _entered = fixture.context.enter();
    moqui_core::user::internal_login_user(user).unwrap();
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    let options = moqui_core::service::call::CallOptions {
        use_transaction_cache: Some(true),
        ..moqui_core::service::call::CallOptions::default()
    };
    let out = moqui_core::service::call::sync_with(name, &parameters, &options).unwrap();
    let errors = moqui_core::context::ExecutionContext::with_current(|ec| {
        let text = ec.message().errors_text().join("\n");
        ec.message().clear();
        text
    })
    .unwrap_or_default();
    moqui_core::user::logout().unwrap();
    assert!(errors.trim().is_empty(), "{name}: {errors}");
    out
}

/// A deployment's moves are right inside a transaction with the transaction cache on: its row is written before the
/// conditional updates that move it (they are SQL of their own, which reads no held row), so a request leaves it
/// waiting for its pipeline as it answers, and a refusal ends it refused, its notice saying so.
#[test]
fn a_deployment_moves_on_inside_a_cached_transaction() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let (fixture, _base, _work, _commit) = site("ci-deploy-cached");
    let (target, _received) = fake_target(TOKEN);
    environment(&fixture, &target, TOKEN, true);
    let out = call_cached(
        &fixture,
        WRITER,
        &format!("{DEPLOYMENTS}.request#GitDeployment"),
        &[("repositoryId", s("site")), ("environment", s("prod"))],
    );
    assert_eq!(to_plain_string(&out["statusCode"]), deploy::WAITING_PIPELINE, "{out:?}");
    let id = to_plain_string(&out["deploymentId"]);
    let run_id = to_plain_string(&out["pipelineRunId"]);
    let row = deployment(&fixture, &id);
    assert_eq!(
        (word(&row), text(&row, "pipelineRunId")),
        (deploy::WAITING_PIPELINE.into(), run_id.clone())
    );
    // its run passes: it waits for approval; refused in a cached transaction, it ends refused, and so does its notice
    start(&fixture);
    let job = job_named(&fixture, &run_id, "build");
    {
        let _entered = fixture.context.enter();
        let outcome = engine::Outcome {
            status: "success",
            exit_code: Some(0),
            message: None,
        };
        assert!(engine::finish_job(&fixture.entity, &text(&job, "gitJobRunId"), &outcome).unwrap());
    }
    assert_eq!(word(&deployment(&fixture, &id)), deploy::WAITING_APPROVAL);
    let out = call_cached(
        &fixture,
        "git.second",
        &format!("{DEPLOYMENTS}.decide#GitDeployment"),
        &[
            ("deploymentId", s(&id)),
            ("decision", s("refuse")),
            ("reason", s("not today")),
        ],
    );
    assert_eq!(to_plain_string(&out["statusCode"]), deploy::REFUSED);
    assert_eq!(word(&deployment(&fixture, &id)), deploy::REFUSED);
    let notices = rows(
        &fixture,
        "moqui.security.user.NotificationMessage",
        &[("topic", deploy::TOPIC)],
    );
    let refused: Vec<String> = notices
        .iter()
        .map(|notice| text(notice, "messageJson"))
        .filter(|json| json.contains(&id) && json.contains(deploy::REFUSED))
        .collect();
    assert!(
        !refused.is_empty(),
        "the refusal's notice carries its final state: {notices:?}"
    );
    let titles: Vec<String> = notices.iter().map(|notice| text(notice, "titleText")).collect();
    for (title, json) in titles
        .iter()
        .zip(notices.iter().map(|notice| text(notice, "messageJson")))
    {
        if title.contains("was refused") {
            assert!(json.contains(deploy::REFUSED), "{title}: {json}");
        }
    }
}

/// SEC-GIT-91: who widens which runs an environment gives its secrets to (a ref `allowedRefs` did not name, approval
/// no longer required) gives them again: their values are cleared, as a secret moved to another environment takes a
/// new value; and a new target URL takes no token given for the old one. A change that widens nothing keeps them.
#[test]
fn widening_an_environment_clears_its_secrets_and_a_new_target_its_token() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let (fixture, _base, _work, _commit) = site("ci-deploy-widen");
    let id = environment(&fixture, "https://target.example.com", TOKEN, true);
    let store = format!("{DEPLOYMENTS}.store#CiEnvironment");
    let secret = |secret_id: Option<&str>| {
        let mut parameters = vec![
            ("repositoryId", s("site")),
            ("name", s("PROD_KEY")),
            ("scope", s("environment")),
            ("environmentId", s(&id)),
            ("value", s("the-prod-key")),
        ];
        if let Some(secret_id) = secret_id {
            parameters.push(("secretId", s(secret_id)));
        }
        let out = ok(&fixture, WRITER, &format!("{DEPLOYMENTS}.store#CiSecret"), &parameters);
        to_plain_string(&out["secretId"])
    };
    let value = || {
        let row = rows(&fixture, crate::ci::CI_SECRET, &[("gitCiEnvironmentId", &id)]).remove(0);
        text(&row, "secretValue")
    };
    let machine = || {
        text(
            &rows(&fixture, crate::ci::CI_ENVIRONMENT, &[("gitCiEnvironmentId", &id)])[0],
            "machineAccess",
        )
    };
    let change = |fields: &[(&str, Value)]| {
        let mut parameters = vec![("repositoryId", s("site")), ("environmentId", s(&id))];
        parameters.extend(fields.iter().cloned());
        to_plain_string(&ok(&fixture, WRITER, &store, &parameters)["cleared"])
    };
    let secret_id = secret(None);
    assert_eq!(
        change(&[("dataTypes", s("seed")), ("allowedRefs", s("main"))]),
        "",
        "nothing cleared"
    );
    assert_eq!(value(), "the-prod-key", "narrowing or keeping nothing new keeps it");
    let cleared = change(&[("allowedRefs", s("main feature/*"))]);
    assert!(cleared.contains("the values of its 1 secrets"), "{cleared}");
    assert_eq!(value(), "", "a ref allowedRefs did not name");
    secret(Some(&secret_id));
    // another group may approve the runs that are given the secrets
    change(&[("approverGroupId", s("GIT_WRITERS"))]);
    assert_eq!(value(), "", "another approver group");
    secret(Some(&secret_id));
    // a caller with no groups sends null on every save: the stored group stays, and so do the secrets
    assert_eq!(change(&[("approverGroupId", Value::Null)]), "", "nothing cleared");
    assert_eq!(value(), "the-prod-key");
    assert_eq!(
        text(
            &rows(&fixture, crate::ci::CI_ENVIRONMENT, &[("gitCiEnvironmentId", &id)])[0],
            "approverUserGroupId"
        ),
        "GIT_WRITERS"
    );
    change(&[("approvalRequired", Value::Bool(false))]);
    assert_eq!(value(), "", "approval no longer required");
    assert_eq!(machine(), "Y");
    let cleared = change(&[("targetUrl", s("https://elsewhere.example.com"))]);
    assert!(cleared.contains("machine access to the target's token"), "{cleared}");
    assert_eq!(
        machine(),
        "N",
        "a new target takes no machine access given for the old one"
    );
    // nor does one who is not a VAULT_ADMIN keep it on by asking for it with the new target
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let mut row = rows(&fixture, crate::ci::CI_ENVIRONMENT, &[("gitCiEnvironmentId", &id)]).remove(0);
        row.set("machineAccess", s("Y"));
        row.update(&fixture.entity).unwrap();
    }
    let cleared = change(&[
        ("targetUrl", s("https://third.example.com")),
        ("machineAccess", Value::Bool(true)),
    ]);
    assert!(cleared.contains("machine access"), "{cleared}");
    assert_eq!(machine(), "N");
}

/// Signing needs the deployment's lease when the environment has no machine access (plans/archive/Vault-Instances.md §4.6):
/// once the pipeline passed, the lease of the target's token is asked and the deployment waits for approval whatever
/// approvalRequired says; approving it is opening the lease (one decision, with the approver's client's approval of
/// it), the step signs under it, and the lease ends with the step.
#[test]
fn a_deployment_whose_token_is_leased_is_approved_by_opening_its_lease() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let (fixture, _base, _work, _commit) = site("ci-deploy-lease");
    let (target, received) = fake_target(TOKEN);
    let environment_id = environment(&fixture, &target, TOKEN, false);
    let mut vault = token_vault_leased(&fixture, &environment_id);
    let id = requested_and_run(&fixture, "success");
    let row = deployment(&fixture, &id);
    assert_eq!(word(&row), deploy::WAITING_APPROVAL, "{}", text(&row, "errorText"));
    let lease_id = text(&row, "leaseId");
    assert!(!lease_id.is_empty());
    // the lease names the deployment, whose attestation it signs
    let lease = rows(&fixture, "moqui.security.vault.VaultLease", &[("leaseId", &lease_id)]).remove(0);
    assert!(
        text(&lease, "operation").contains(&format!("GitDeployment {id}")),
        "{lease:?}"
    );
    let decide = format!("{DEPLOYMENTS}.decide#GitDeployment");
    // approving with no approval of the lease, the lease still waiting: refused, and nothing is sent
    let (_, errors) = call(
        &fixture,
        "git.second",
        &decide,
        &[("deploymentId", s(&id)), ("decision", s("approve"))],
    );
    assert!(errors.contains("approved by opening its lease"), "{errors}");
    assert_eq!(word(&deployment(&fixture, &id)), deploy::WAITING_APPROVAL);
    // the vault's approver, who also decides the repository's deployments, approves both in one decision
    {
        let _entered = fixture.context.enter();
        let approval = vault.approval(&lease_id);
        let user = vault.approver.user.clone();
        moqui_core::user::login_external_user(&user, Some(moqui_core::user::now_millis())).unwrap();
        let parameters: BTreeMap<String, Value> = [
            ("deploymentId".to_string(), s(&id)),
            ("decision".to_string(), s("approve")),
            ("leaseApproval".to_string(), moqui_lib::json::from_json(&approval)),
        ]
        .into();
        let answer = moqui_core::service::sync(&decide, &parameters);
        let errors = moqui_core::context::ExecutionContext::with_current(|ec| ec.message().errors_text().join("\n"))
            .unwrap_or_default();
        assert!(answer.is_ok() && errors.is_empty(), "{answer:?} {errors}");
        moqui_core::user::logout().unwrap();
    }
    let row = deployment(&fixture, &id);
    assert_eq!(word(&row), deploy::DEPLOYING, "{}", text(&row, "errorText"));
    assert_eq!(text(&row, "decidedByUserId"), vault.approver.user);
    step(&fixture, &id);
    let row = deployment(&fixture, &id);
    assert_eq!(word(&row), deploy::DEPLOYED, "{}", text(&row, "errorText"));
    assert!(
        received.lock().unwrap()[0].attestation.is_some(),
        "the target verified it"
    );
    // the lease was used for the token once, and ended with the step
    let lease = rows(&fixture, "moqui.security.vault.VaultLease", &[("leaseId", &lease_id)]).remove(0);
    assert_eq!(word(&lease), "VlsEnded");
    let used = rows(
        &fixture,
        "moqui.security.vault.VaultEvent",
        &[("leaseId", &lease_id), ("eventTypeEnumId", "VeLeaseUsed")],
    );
    assert_eq!(used.len(), 1);
    // a decision that crosses the lease dialog's changes nothing the second time
    {
        let _entered = fixture.context.enter();
        let row = deployment(&fixture, &id);
        let again = deploy::decide(
            &fixture.entity,
            &row,
            Some(vault.approver.user.clone()),
            true,
            None,
            None,
        )
        .unwrap();
        assert_eq!(again, deploy::DEPLOYED);
    }
    // a deployment whose lease ended before it deployed is failed by the sweep (end#OverdueJobRuns)
    let stale = {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let mut row = EntityValue::make(&fixture.entity, "moqui.resource.GitDeployment").unwrap();
        row.set_sequenced_id_primary(&fixture.entity).unwrap();
        let stale = text(&row, "deploymentId");
        for (name, value) in [
            ("repositoryId", "site"),
            ("gitCiEnvironmentId", environment_id.as_str()),
            ("environmentName", "prod"),
            ("statusId", "GdpWaitingApproval"),
            ("leaseId", lease_id.as_str()),
        ] {
            row.set(name, s(value));
        }
        row.create(&fixture.entity).unwrap();
        deploy::resume(&fixture.entity, crate::ci::now_millis()).unwrap();
        stale
    };
    let row = deployment(&fixture, &stale);
    assert_eq!(word(&row), deploy::FAILED);
    assert!(
        text(&row, "errorText").contains("its lease"),
        "{}",
        text(&row, "errorText")
    );
}

/// The sweep (`resume`) keeps a deployment whose lease is open and not past its `expireMillis` (the signed end, epoch
/// millis), and fails the one whose lease passed its time.
#[test]
fn a_waiting_deployment_with_a_live_lease_survives_the_sweep() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let (fixture, _base, _work, _commit) = site("ci-deploy-lease-live");
    let (target, _received) = fake_target(TOKEN);
    let environment_id = environment(&fixture, &target, TOKEN, true);
    let now = crate::ci::now_millis();
    let waiting = |tag: &str, expire: i64| {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let lease_id = format!("LEASE_{tag}");
        let mut lease = EntityValue::make(&fixture.entity, "moqui.security.vault.VaultLease").unwrap();
        lease.set("leaseId", s(&lease_id));
        lease.set("statusId", s("VlsOpen"));
        lease.set("expireMillis", Value::I64(expire));
        lease.create(&fixture.entity).unwrap();
        let mut row = EntityValue::make(&fixture.entity, "moqui.resource.GitDeployment").unwrap();
        row.set_sequenced_id_primary(&fixture.entity).unwrap();
        for (name, value) in [
            ("repositoryId", "site"),
            ("gitCiEnvironmentId", environment_id.as_str()),
            ("environmentName", "prod"),
            ("statusId", "GdpWaitingApproval"),
            ("requestedByUserId", WRITER),
            ("leaseId", lease_id.as_str()),
        ] {
            row.set(name, s(value));
        }
        row.create(&fixture.entity).unwrap();
        text(&row, "deploymentId")
    };
    let live = waiting("LIVE", now + 60 * 60_000);
    let past = waiting("PAST", now - 60_000);
    {
        let _entered = fixture.context.enter();
        assert_eq!(deploy::resume(&fixture.entity, now).unwrap(), (0, 1));
    }
    assert_eq!(word(&deployment(&fixture, &live)), deploy::WAITING_APPROVAL);
    assert_eq!(word(&deployment(&fixture, &past)), deploy::FAILED);
}

/// A lease opened in the lease dialog is the approval of whoever opened it, when a decision comes after it as well as
/// in the lease's watch: one opened by the deployment's requester refuses the deployment when another maintainer then
/// decides it, and ends the lease; one opened by another maintainer is the approval.
#[test]
fn a_lease_opened_by_the_requester_refuses_the_deployment_another_decides() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let (fixture, _base, _work, _commit) = site("ci-deploy-lease-requester");
    let (target, _received) = fake_target(TOKEN);
    let environment_id = environment(&fixture, &target, TOKEN, true);
    // a deployment waiting for approval, asked for by the writer, its lease opened by `approver` (rows as the engine and
    // approve#VaultLease leave them, with no watch of the lease)
    let waiting = |tag: &str, approver: &str| {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let lease_id = format!("LEASE_{tag}");
        let mut lease = EntityValue::make(&fixture.entity, "moqui.security.vault.VaultLease").unwrap();
        lease.set("leaseId", s(&lease_id));
        lease.set("statusId", s("VlsOpen"));
        lease.set("approvedByUserId", s(approver));
        lease.create(&fixture.entity).unwrap();
        let mut row = EntityValue::make(&fixture.entity, "moqui.resource.GitDeployment").unwrap();
        row.set_sequenced_id_primary(&fixture.entity).unwrap();
        for (name, value) in [
            ("repositoryId", "site"),
            ("gitCiEnvironmentId", environment_id.as_str()),
            ("environmentName", "prod"),
            ("statusId", "GdpWaitingApproval"),
            ("requestedByUserId", WRITER),
            ("leaseId", lease_id.as_str()),
        ] {
            row.set(name, s(value));
        }
        row.create(&fixture.entity).unwrap();
        text(&row, "deploymentId")
    };
    let decide = format!("{DEPLOYMENTS}.decide#GitDeployment");
    let by_requester = waiting("REQ", WRITER);
    let (out, errors) = call(
        &fixture,
        "git.second",
        &decide,
        &[("deploymentId", s(&by_requester)), ("decision", s("approve"))],
    );
    assert!(errors.is_empty(), "{errors}");
    assert_eq!(to_plain_string(&out["statusCode"]), deploy::REFUSED, "{out:?}");
    let row = deployment(&fixture, &by_requester);
    assert_eq!(word(&row), deploy::REFUSED);
    assert!(text(&row, "decidedByUserId").is_empty());
    assert!(
        text(&row, "errorText").contains(&format!("approved by {WRITER}")),
        "{}",
        text(&row, "errorText")
    );
    // opened by another maintainer, who decides the repository's deployments: the application's decision deploys it
    let by_maintainer = waiting("MNT", "git.second");
    let state = {
        let _entered = fixture.context.enter();
        let row = deployment(&fixture, &by_maintainer);
        deploy::decide(&fixture.entity, &row, None, true, None, None).unwrap()
    };
    assert_eq!(state, deploy::DEPLOYING);
}

/// The token's vault for a lease: a new vault whose approver also decides the repository's deployments (a member of
/// its writers, a maintainer), as the environment's vault, with no machine access.
fn token_vault_leased(fixture: &Fixture, environment_id: &str) -> OperationalVault {
    let _entered = fixture.context.enter();
    let binding = deploy::token_binding(environment_id);
    let mut vault = OperationalVault::new(&fixture.entity, "lease");
    vault.item(
        "api-key",
        &binding,
        &serde_json::json!({ "keyId": "target", "secret": TOKEN }),
    );
    let _authz = fixture.context.disable_authz();
    let mut row = rows(
        fixture,
        crate::ci::CI_ENVIRONMENT,
        &[("gitCiEnvironmentId", environment_id)],
    )
    .remove(0);
    row.set("vaultId", s(&vault.vault_id));
    row.set("machineAccess", s("N"));
    row.update(&fixture.entity).unwrap();
    let mut member = EntityValue::make(&fixture.entity, "moqui.security.UserGroupMember").unwrap();
    member.set("userId", s(&vault.approver.user));
    member.set("userGroupId", s("GIT_WRITERS"));
    member.set(
        "fromDate",
        moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
    );
    member.create(&fixture.entity).unwrap();
    vault
}

/// A deployment to managed instances is decided only by a member of their environment's approver group, checked as
/// the decider (plans/archive/Vault-Instances.md §4.6): a maintainer who may decide the repository's deployments is refused
/// without it, and decides with it.
#[test]
fn a_deployment_to_managed_instances_is_decided_by_their_environments_approver_group() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let (fixture, _base, _work, commit) = site("ci-deploy-managed");
    let (target, _received) = fake_target(TOKEN);
    let environment_id = environment(&fixture, &target, TOKEN, true);
    let deployment_id = {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        create(
            &fixture.entity,
            "moqui.security.UserGroup",
            &[("userGroupId", "PROD_APPROVERS")],
        );
        create(
            &fixture.entity,
            "moqui.server.instance.InstanceEnvironment",
            &[
                ("environmentId", "prod-managed"),
                ("approverUserGroupId", "PROD_APPROVERS"),
            ],
        );
        let mut row = rows(
            &fixture,
            crate::ci::CI_ENVIRONMENT,
            &[("gitCiEnvironmentId", &environment_id)],
        )
        .remove(0);
        row.set("instanceEnvironmentId", s("prod-managed"));
        row.update(&fixture.entity).unwrap();
        // a deployment whose pipeline passed and that waits for its decision (no lease: the managed side is not
        // linked into this test)
        let mut deployment = EntityValue::make(&fixture.entity, "moqui.resource.GitDeployment").unwrap();
        deployment.set_sequenced_id_primary(&fixture.entity).unwrap();
        let id = text(&deployment, "deploymentId");
        for (name, value) in [
            ("repositoryId", "site"),
            ("gitCiEnvironmentId", environment_id.as_str()),
            ("environmentName", "prod"),
            ("commitId", commit.as_str()),
            ("refName", "refs/heads/main"),
            ("statusId", "GdpWaitingApproval"),
            ("requestedByUserId", WRITER),
            ("approvalRequired", "Y"),
        ] {
            deployment.set(name, s(value));
        }
        deployment.create(&fixture.entity).unwrap();
        id
    };
    let decide = format!("{DEPLOYMENTS}.decide#GitDeployment");
    let (_, errors) = call(
        &fixture,
        "git.second",
        &decide,
        &[("deploymentId", s(&deployment_id)), ("decision", s("refuse"))],
    );
    assert!(
        errors.contains("decided only by members of the approver group their environment names"),
        "{errors}"
    );
    assert_eq!(word(&deployment(&fixture, &deployment_id)), deploy::WAITING_APPROVAL);
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let mut member = EntityValue::make(&fixture.entity, "moqui.security.UserGroupMember").unwrap();
        member.set("userId", s("git.second"));
        member.set("userGroupId", s("PROD_APPROVERS"));
        member.set(
            "fromDate",
            moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
        );
        member.create(&fixture.entity).unwrap();
    }
    ok(
        &fixture,
        "git.second",
        &decide,
        &[("deploymentId", s(&deployment_id)), ("decision", s("refuse"))],
    );
    assert_eq!(word(&deployment(&fixture, &deployment_id)), deploy::REFUSED);
}

/// DG13: a tag deploys along its branch at the tag's commit, older than the branch's head. The deploy step sends a
/// fetch token beside the attestation (not in it), with which the target is given the branch at that commit and
/// nothing else of the repository; the token is cleared when the step ends. An environment that fetches from
/// elsewhere (a cloneUrl) deploys a branch's head only.
#[test]
fn a_tag_deploys_its_commit_through_the_steps_fetch_token() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let (fixture, base, work, tagged) = site("ci-deploy-tag");
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.create#GitRef",
        &[
            ("repositoryId", s("site")),
            ("refName", s("v1")),
            ("refType", s("tag")),
            ("revision", s(&tagged)),
        ],
    );
    let head = work.push(&fixture, &[("marker.txt", "after the tag")], "main");
    assert_ne!(head, tagged);
    let (target, received) = fake_target_fetching(TOKEN, Some(format!("{base}/git/site.git")));
    let environment_id = environment(&fixture, &target, TOKEN, false);
    ok(
        &fixture,
        WRITER,
        &format!("{DEPLOYMENTS}.store#CiEnvironment"),
        &[
            ("repositoryId", s("site")),
            ("environmentId", s(&environment_id)),
            ("allowedRefs", s("main refs/tags/v*")),
        ],
    );
    let request = format!("{DEPLOYMENTS}.request#GitDeployment");
    let out = ok(
        &fixture,
        WRITER,
        &request,
        &[
            ("repositoryId", s("site")),
            ("environment", s("prod")),
            ("refName", s("refs/tags/v1")),
        ],
    );
    let id = to_plain_string(&out["deploymentId"]);
    let row = deployment(&fixture, &id);
    assert_eq!(
        (text(&row, "commitId"), text(&row, "refName"), text(&row, "tagName")),
        (tagged.clone(), "refs/heads/main".into(), "refs/tags/v1".into())
    );
    // no branch rule protects the tag: it waits for an approver
    assert_eq!(text(&row, "approvalRequired"), "Y");
    start(&fixture);
    let job = job_named(&fixture, &to_plain_string(&out["pipelineRunId"]), "build");
    {
        let _entered = fixture.context.enter();
        let outcome = engine::Outcome {
            status: "success",
            exit_code: Some(0),
            message: None,
        };
        assert!(engine::finish_job(&fixture.entity, &text(&job, "gitJobRunId"), &outcome).unwrap());
    }
    ok(
        &fixture,
        "git.second",
        &format!("{DEPLOYMENTS}.decide#GitDeployment"),
        &[("deploymentId", s(&id)), ("decision", s("approve"))],
    );
    step(&fixture, &id);
    let row = deployment(&fixture, &id);
    assert_eq!(word(&row), deploy::DEPLOYED, "{}", text(&row, "errorText"));
    let sent = received.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    let attestation = sent[0]
        .attestation
        .clone()
        .expect("the target verified the attestation");
    assert_eq!(
        (attestation.commit_id.as_str(), attestation.ref_name.as_str()),
        (tagged.as_str(), "refs/heads/main")
    );
    // the token went beside the attestation, not in its signed text
    let body: serde_json::Value = serde_json::from_str(sent[0].request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let token = body["fetchToken"].as_str().unwrap().to_string();
    assert!(token.starts_with(crate::ci::token::DEPLOY_PREFIX));
    assert!(!body["attestation"].as_str().unwrap().contains(&token));
    // with it the target was shown main at the tag's commit, and no other ref
    let fetched = sent[0].fetched.clone().unwrap_or_default();
    assert_eq!(
        fetched.trim(),
        format!("{tagged}\tHEAD\n{tagged}\trefs/heads/main"),
        "{fetched}"
    );
    // and it ended with the step
    assert_eq!(text(&row, "fetchTokenHash"), "");
    {
        let _entered = fixture.context.enter();
        assert_eq!(
            crate::ci::token::deploy_token(&fixture.entity, &token).unwrap(),
            crate::ci::token::DeployToken::Unknown
        );
    }

    // a tag's commit is on the branch named (branch), else the default branch's
    let feature = work.push(&fixture, &[("notes.txt", "a feature")], "feature");
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitServices.create#GitRef",
        &[
            ("repositoryId", s("site")),
            ("refName", s("v2")),
            ("refType", s("tag")),
            ("revision", s(&feature)),
        ],
    );
    let tag_of = |branch: Option<&str>| {
        let mut parameters = vec![
            ("repositoryId", s("site")),
            ("environment", s("prod")),
            ("refName", s("refs/tags/v2")),
        ];
        if let Some(branch) = branch {
            parameters.push(("branch", s(branch)));
        }
        call(&fixture, WRITER, &request, &parameters).1
    };
    let errors = tag_of(None);
    assert!(errors.contains("is not on refs/heads/main"), "{errors}");
    let errors = tag_of(Some("feature"));
    assert!(errors.contains("refs/heads/feature is neither"), "{errors}");

    // an environment that fetches from elsewhere deploys a branch's head only
    ok(
        &fixture,
        WRITER,
        &format!("{DEPLOYMENTS}.store#CiEnvironment"),
        &[
            ("repositoryId", s("site")),
            ("environmentId", s(&environment_id)),
            ("cloneUrl", s("https://mirror.example.com/site.git")),
        ],
    );
    let (_, errors) = call(
        &fixture,
        WRITER,
        &request,
        &[
            ("repositoryId", s("site")),
            ("environment", s("prod")),
            ("commitId", s(&tagged)),
        ],
    );
    assert!(errors.contains("deploys a branch's"), "{errors}");
}

/// Call `name` as the application does: with no user, and authorization disabled. Its result and its errors.
fn as_application(fixture: &Fixture, name: &str, parameters: &[(&str, Value)]) -> (BTreeMap<String, Value>, String) {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    let out = moqui_core::service::sync(name, &parameters).unwrap();
    let errors = moqui_core::context::ExecutionContext::with_current(|ec| {
        let text = ec.message().errors_text().join("\n");
        ec.message().clear();
        text
    })
    .unwrap_or_default();
    (out, errors)
}

/// An application that keeps its repositories and takes no decision from the account `git.third`.
const DECISIONS_SERVICE: &str = r#"<services>
    <service verb="check" noun="Write">
        <implements service="org.moqui.git.GitServices.check#GitRestWrite"/>
        <actions><script><![CDATA[
            allowed = !(operation === 'deployment.approver' && userId === 'git.third')
            if (!allowed) message = 'Confirm your email address'
        ]]></script></actions>
    </service>
</services>"#;

/// `find#GitDeploymentDeciders` tells the application who decides a deployment, and who is told that one waits are the
/// same accounts: with no approver group the maintainers but the requester, with one its members who view the repository
/// and did not ask, and no maintainer outside it; and in either case none from whom the application that keeps the
/// repository takes no decision, who is told why. A caller with authorization on is not told.
#[test]
fn who_decides_a_deployment_is_told_to_the_application_and_is_told_that_it_waits() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let (fixture, _base, _work, _commit) = site_kept_by("ci-deploy-deciders", Some(DECISIONS_SERVICE));
    let (target, _received) = fake_target(TOKEN);
    let environment_id = environment(&fixture, &target, TOKEN, true);
    // the group: a reader, the requester, an account that does not view the repository, one that was a member before and
    // one from whom the application takes no decision, a maintainer too
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        crate::server::tests::user(&fixture.entity, "git.third");
        create(
            &fixture.entity,
            "moqui.security.UserGroup",
            &[("userGroupId", "SITE_APPROVERS")],
        );
        let at = |millis: i64| moqui_lib::object::basic_convert(&Value::I64(millis), "Timestamp").value;
        for (user, group, thru) in [
            (READER, "SITE_APPROVERS", None),
            (WRITER, "SITE_APPROVERS", None),
            ("git.nobody", "SITE_APPROVERS", None),
            ("git.second", "SITE_APPROVERS", Some(2_000)),
            ("git.third", "SITE_APPROVERS", None),
            ("git.third", "GIT_WRITERS", None),
        ] {
            let mut member = EntityValue::make(&fixture.entity, "moqui.security.UserGroupMember").unwrap();
            member.set("userId", s(user));
            member.set("userGroupId", s(group));
            member.set("fromDate", at(1_000));
            member.set("thruDate", thru.map_or(Value::Null, at));
            member.create(&fixture.entity).unwrap();
        }
    }
    let name = format!("{DEPLOYMENTS}.find#GitDeploymentDeciders");
    let everybody = || {
        Value::List(
            [WRITER, READER, "git.second", "git.third", "git.nobody", "git.gone"]
                .map(s)
                .to_vec(),
        )
    };
    let deciders = |deployment_id: &str| {
        let asked = [("deploymentId", s(deployment_id)), ("userIds", everybody())];
        let (out, errors) = as_application(&fixture, &name, &asked);
        assert!(errors.is_empty(), "{errors}");
        let Value::List(users) = &out["userIds"] else {
            panic!("a list: {out:?}");
        };
        users.iter().map(to_plain_string).collect::<Vec<String>>()
    };
    let no_group = requested_and_run(&fixture, "success");
    assert_eq!(deciders(&no_group), ["git.second"]);
    let asked = [("deploymentId", s(&no_group)), ("userIds", everybody())];
    let (out, errors) = call(&fixture, "git.second", &name, &asked);
    assert!(errors.contains("the application only"), "{errors}");
    assert!(!out.contains_key("userIds"), "{out:?}");

    ok(
        &fixture,
        WRITER,
        &format!("{DEPLOYMENTS}.store#CiEnvironment"),
        &[
            ("repositoryId", s("site")),
            ("environmentId", s(&environment_id)),
            ("approverGroupId", s("SITE_APPROVERS")),
        ],
    );
    let waiting = requested_and_run(&fixture, "success");
    assert_eq!(deciders(&waiting), [READER]);
    let decision = [("deploymentId", s(&waiting)), ("decision", s("refuse"))];
    let (_, errors) = call(
        &fixture,
        "git.third",
        &format!("{DEPLOYMENTS}.decide#GitDeployment"),
        &decision,
    );
    assert!(errors.contains("Confirm your email address"), "{errors}");
    let mut told: Vec<String> = rows(
        &fixture,
        "moqui.security.user.NotificationMessage",
        &[("topic", deploy::TOPIC)],
    )
    .iter()
    .filter(|notice| text(notice, "messageJson").contains(&waiting))
    .flat_map(|notice| {
        let id = text(notice, "notificationMessageId");
        rows(
            &fixture,
            "moqui.security.user.NotificationMessageUser",
            &[("notificationMessageId", &id)],
        )
    })
    .map(|user| text(&user, "userId"))
    .collect();
    told.sort();
    let mut expected = vec![READER.to_string(), WRITER.to_string()];
    expected.sort();
    assert_eq!(told, expected, "who decides it, and its requester");
    // asking left no refused use behind
    assert_eq!(refusals(&fixture, "site", "git.second"), 0);
}

/// DG13: an owner's environment (a group's, which the application keeps) is used by a repository with none of that
/// name, when the application asks with the owner (authorization disabled); a caller with authorization on names no
/// owner, so finds none.
#[test]
fn a_repository_deploys_to_its_owners_environment_when_the_application_asks() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let (fixture, _base, _work, commit) = site("ci-deploy-owner");
    let (target, _received) = fake_target(TOKEN);
    const OWNER: &str = "group:SITE_GROUP";
    let as_application = |name: &str, parameters: &[(&str, Value)]| as_application(&fixture, name, parameters);
    let (stored, errors) = as_application(
        &format!("{DEPLOYMENTS}.store#CiEnvironment"),
        &[
            ("ownerId", s(OWNER)),
            ("name", s("stage")),
            ("targetUrl", s(&target)),
            ("requiredPipeline", s("release")),
            ("allowedRefs", s("main")),
        ],
    );
    assert!(errors.is_empty(), "{errors}");
    let owners = to_plain_string(&stored["environmentId"]);
    token_vault(&fixture, &owners, TOKEN, "owner");
    let request = format!("{DEPLOYMENTS}.request#GitDeployment");
    // a caller with authorization on: no owner, so no environment of that name
    let (_, errors) = call(
        &fixture,
        WRITER,
        &request,
        &[
            ("repositoryId", s("site")),
            ("environment", s("stage")),
            ("ownerId", s(OWNER)),
        ],
    );
    assert!(errors.contains("no such environment"), "{errors}");
    // the application, with the owner: the owner's environment, by name and by id
    let (out, errors) = as_application(
        &request,
        &[
            ("repositoryId", s("site")),
            ("environment", s("stage")),
            ("ownerId", s(OWNER)),
        ],
    );
    assert!(errors.is_empty(), "{errors}");
    let row = deployment(&fixture, &to_plain_string(&out["deploymentId"]));
    assert_eq!(
        (
            text(&row, "gitCiEnvironmentId"),
            text(&row, "repositoryId"),
            text(&row, "commitId")
        ),
        (owners.clone(), "site".to_string(), commit.clone())
    );
    let (_, errors) = as_application(
        &request,
        &[
            ("repositoryId", s("site")),
            ("environmentId", s(&owners)),
            ("ownerId", s("group:ANOTHER")),
        ],
    );
    assert!(errors.contains("no such environment"), "{errors}");
}
