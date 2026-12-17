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
fn plan_interaction_wins_over_the_runtime_mode() {
    assert_eq!(runtime_mode(Some("AgrmFull"), Some("AgimPlan")), RuntimeMode::Plan);
    assert_eq!(runtime_mode(Some("AgrmFull"), None), RuntimeMode::FullAccess);
    assert_eq!(
        runtime_mode(Some("AgrmAuto"), Some("AgimDefault")),
        RuntimeMode::Supervised
    );
    assert_eq!(runtime_mode(Some("AgrmAutoEdits"), None), RuntimeMode::AutoAcceptEdits);
    assert_eq!(runtime_mode(Some("AgrmReadOnly"), None), RuntimeMode::Plan);
    assert_eq!(runtime_mode(None, None), RuntimeMode::Supervised);
}

#[test]
fn launch_args_read_json_or_words() {
    assert_eq!(launch_args(Some(r#"["--a", "b c"]"#)), vec!["--a", "b c"]);
    assert_eq!(launch_args(Some(" --a  b ")), vec!["--a", "b"]);
    assert!(launch_args(Some("  ")).is_empty());
    assert!(launch_args(None).is_empty());
}

#[test]
fn each_driver_has_its_home_variable() {
    assert!(driver_of("AghdClaude").is_some());
    assert!(driver_of("AghdCodex").is_some());
    assert!(driver_of("AghdOther").is_none());
    assert_eq!(home_variable("AghdClaude"), Some("CLAUDE_CONFIG_DIR"));
    assert_eq!(home_variable("AghdCodex"), Some("CODEX_HOME"));
}

mod live {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use moqui_core::entity::{EntityFacade, EntityValue};
    use moqui_lib::object::Value;

    use super::super::*;
    use crate::run::mirror::{new_message, new_part};
    use crate::run::{APPROVAL, COMPLETED, INTERRUPTED, QUEUED, RUN, SUBMITTED};

    const WAIT: Duration = Duration::from_secs(20);

    fn facade() -> EntityFacade {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
        moqui_core::testing::open_groups_with_components("logging", &[dir])
    }

    #[test]
    fn user_message_parts_keep_indentation_and_whitespace_between_parts() {
        let facade = facade();
        let message = new_message(&facade, "C1", Some("R1"), "user", Some("U1"), now_millis()).unwrap();
        for (seq, text) in [(1, "  draft 🌐東京 "), (2, " \n  "), (3, "next line\n")] {
            new_part(&facade, &message, seq, "AgpkText", text, None).unwrap();
        }
        assert_eq!(run_text(&facade, "R1").unwrap(), "  draft 🌐東京  \n  next line\n");
    }

    fn work_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("moqui-code-sup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("codex");
        std::fs::write(&path, crate::driver::codex::tests::SERVER).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        dir
    }

    fn create(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
        let mut row = facade.make_value(entity).unwrap();
        for (name, value) in fields {
            row.set(*name, Value::string(*value));
        }
        row.create(facade).unwrap();
    }

    fn setup(facade: &EntityFacade, dir: &Path) {
        let binary = dir.join("codex").to_string_lossy().into_owned();
        let root = dir.to_string_lossy().into_owned();
        create(
            facade,
            PROVIDER,
            &[
                ("providerInstanceId", "P1"),
                ("driverEnumId", "AghdCodex"),
                ("binaryPath", &binary),
                ("enabled", "Y"),
            ],
        );
        create(facade, PROJECT, &[("projectId", "PR1"), ("rootLocation", &root)]);
        create(
            facade,
            crate::shell::CONVERSATION,
            &[
                ("conversationId", "C1"),
                ("userId", "U1"),
                ("statusId", "AgcActive"),
                ("engineEnumId", "AgengHarness"),
                ("providerInstanceId", "P1"),
                ("projectId", "PR1"),
            ],
        );
    }

    fn add_run(facade: &EntityFacade, run_id: &str, status: &str, text: &str) {
        let mut row = facade.make_value(RUN).unwrap();
        for (name, value) in [
            ("agentRunId", run_id),
            ("conversationId", "C1"),
            ("userId", "U1"),
            ("statusId", status),
            ("cancelRequested", "N"),
            ("providerInstanceId", "P1"),
            ("queueOrderKey", "a0"),
        ] {
            row.set(name, Value::string(value));
        }
        row.set("lastEventSeq", Value::I64(0));
        row.create(facade).unwrap();
        let message = new_message(facade, "C1", Some(run_id), "user", Some("U1"), 0).unwrap();
        new_part(facade, &message, 1, "AgpkText", text, None).unwrap();
    }

    fn run(facade: &EntityFacade, run_id: &str) -> EntityValue {
        facade
            .find(RUN)
            .unwrap()
            .eq("agentRunId", Value::string(run_id))
            .disable_authz()
            .one()
            .unwrap()
            .unwrap()
    }

    fn supervisor(dir: &Path) -> Arc<Supervisor> {
        Supervisor::new(ProcessHost::new(dir.join("logs"), 2), Duration::from_secs(5))
    }

    #[test]
    fn a_run_goes_through_the_harness_to_its_end() {
        let facade = facade();
        let dir = work_dir("turn");
        setup(&facade, &dir);
        add_run(&facade, "R1", SUBMITTED, "hello");
        let sup = supervisor(&dir);
        assert!(matches!(
            sup.start_run(&facade, "R1").unwrap(),
            Started::Sent { attempt_seq: 1 }
        ));
        assert!(sup.wait_for_ends(1, WAIT), "the run did not end");
        let row = run(&facade, "R1");
        assert_eq!(text_of(&row, "statusId").as_deref(), Some(COMPLETED));
        assert_eq!(int_of(&row, "inputTokens"), Some(4));
        let parts = facade
            .find(PART)
            .unwrap()
            .eq("harnessItemRef", Value::string("A1"))
            .disable_authz()
            .list()
            .unwrap();
        assert_eq!(
            parts
                .iter()
                .next()
                .and_then(|part| text_of(part, "textValue"))
                .as_deref(),
            Some("Hi")
        );
        let attempt = facade
            .find(ATTEMPT)
            .unwrap()
            .eq("runId", Value::string("R1"))
            .eq("attemptSeq", Value::I64(1))
            .disable_authz()
            .one()
            .unwrap()
            .unwrap();
        assert_eq!(text_of(&attempt, "harnessTurnRef").as_deref(), Some("U1"));
        // a run that ended is not started again
        assert!(matches!(sup.start_run(&facade, "R1").unwrap(), Started::Skipped));
        sup.stop_all();
    }

    #[test]
    fn an_interrupt_ends_the_run_interrupted() {
        let facade = facade();
        let dir = work_dir("interrupt");
        setup(&facade, &dir);
        add_run(&facade, "R1", SUBMITTED, "hang");
        let sup = supervisor(&dir);
        assert!(matches!(sup.start_run(&facade, "R1").unwrap(), Started::Sent { .. }));
        sup.interrupt(&facade, "R1").unwrap();
        assert!(sup.wait_for_ends(1, WAIT), "the run did not end");
        assert_eq!(text_of(&run(&facade, "R1"), "statusId").as_deref(), Some(INTERRUPTED));
        sup.stop_all();
    }

    #[test]
    fn the_queue_starts_the_next_run_after_an_end() {
        let facade = facade();
        let dir = work_dir("queue");
        setup(&facade, &dir);
        add_run(&facade, "R1", SUBMITTED, "hello");
        add_run(&facade, "R2", QUEUED, "again");
        let sup = supervisor(&dir);
        assert!(matches!(sup.start_run(&facade, "R1").unwrap(), Started::Sent { .. }));
        assert!(sup.wait_for_ends(2, WAIT), "the queued run did not end");
        assert_eq!(text_of(&run(&facade, "R1"), "statusId").as_deref(), Some(COMPLETED));
        assert_eq!(text_of(&run(&facade, "R2"), "statusId").as_deref(), Some(COMPLETED));
        sup.stop_all();
    }

    #[test]
    fn an_approval_waits_for_the_answer() {
        let facade = facade();
        let dir = work_dir("approval");
        setup(&facade, &dir);
        add_run(&facade, "R1", SUBMITTED, "ask");
        let sup = supervisor(&dir);
        assert!(matches!(sup.start_run(&facade, "R1").unwrap(), Started::Sent { .. }));
        let pending = || {
            facade
                .find(APPROVAL)
                .unwrap()
                .eq("agentRunId", Value::string("R1"))
                .eq("statusId", Value::string("AgaPending"))
                .disable_authz()
                .list()
                .unwrap()
                .iter()
                .find_map(|row| text_of(row, "harnessRequestRef"))
        };
        assert!(sup.wait_until(WAIT, || pending().is_some()), "no approval arrived");
        let request = pending().unwrap();
        let decision = Decision::Deny(String::new());
        assert!(sup.respond(&facade, "R1", &request, &decision).unwrap());
        assert!(sup.wait_for_ends(1, WAIT), "the run did not end");
        assert_eq!(text_of(&run(&facade, "R1"), "statusId").as_deref(), Some(COMPLETED));
        sup.stop_all();
    }

    #[test]
    fn a_steer_reaches_the_live_turn() {
        let facade = facade();
        let dir = work_dir("steer");
        setup(&facade, &dir);
        add_run(&facade, "R1", SUBMITTED, "hang");
        let sup = supervisor(&dir);
        assert!(matches!(sup.start_run(&facade, "R1").unwrap(), Started::Sent { .. }));
        create(
            &facade,
            INPUT,
            &[
                ("inputId", "I1"),
                ("agentRunId", "R1"),
                ("conversationId", "C1"),
                ("inputKindEnumId", "AgikSteer"),
                ("messageText", "more"),
            ],
        );
        // the turn ref arrives with the turn's first event
        let started = || {
            facade
                .find(ATTEMPT)
                .unwrap()
                .eq("runId", Value::string("R1"))
                .disable_authz()
                .list()
                .unwrap()
                .iter()
                .any(|row| text_of(row, "harnessTurnRef").is_some())
        };
        assert!(sup.wait_until(WAIT, started), "the turn did not start");
        sup.steer(&facade, "R1", "I1").unwrap();
        let input = facade
            .find(INPUT)
            .unwrap()
            .eq("inputId", Value::string("I1"))
            .disable_authz()
            .one()
            .unwrap()
            .unwrap();
        assert!(text_of(&input, "consumedDate").is_some());
        sup.interrupt(&facade, "R1").unwrap();
        assert!(sup.wait_for_ends(1, WAIT), "the run did not end");
        sup.stop_all();
    }
}
