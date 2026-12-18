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

//! Plan 11 §6.3 rows on a fake API: one Pod per conversation, revoke, and the Pod shape that SEC-01 and SEC-09 read.

use std::collections::BTreeMap;

use serde_json::Value;

use super::*;

#[derive(Default)]
struct Fake {
    pods: BTreeMap<String, Value>,
    creates: usize,
    calls: Vec<String>,
}

impl PodApi for Fake {
    fn get(&mut self, name: &str) -> Result<Option<PodInfo>, KubeError> {
        Ok(self.pods.get(name).map(PodInfo::from_pod))
    }
    fn create(&mut self, manifest: &Value) -> Result<(), KubeError> {
        let name = manifest["metadata"]["name"].as_str().unwrap().to_owned();
        if self.pods.contains_key(&name) {
            return Err(KubeError::Api("AlreadyExists".to_owned()));
        }
        self.creates += 1;
        self.pods.insert(name, manifest.clone());
        Ok(())
    }
    fn delete(&mut self, name: &str) -> Result<(), KubeError> {
        self.calls.push(format!("delete {name}"));
        if let Some(pod) = self.pods.get_mut(name) {
            pod["metadata"]["deletionTimestamp"] = Value::from("now");
        }
        Ok(())
    }
    fn annotate_attempt(&mut self, name: &str, run_id: &str) -> Result<(), KubeError> {
        self.pods.get_mut(name).unwrap()["metadata"]["annotations"][ATTEMPT] = Value::from(run_id);
        Ok(())
    }
    fn exec(&mut self, name: &str, container: &str, argv: &[&str]) -> Result<String, KubeError> {
        self.calls.push(format!("exec {name} {container} {}", argv.join(" ")));
        Ok(String::new())
    }
}

impl Fake {
    /// The kubelet finishes a delete.
    fn reap(&mut self) {
        self.pods
            .retain(|_, pod| pod["metadata"]["deletionTimestamp"].is_null());
    }
}

fn sessions() -> Sessions<Fake> {
    Sessions::new(Fake::default(), "localhost/moqui-session:poc".to_owned())
}

#[test]
fn kube_one_pod_per_conversation_and_a_new_attempt_reuses_it() {
    let mut s = sessions();
    let a = s.ensure("conv-a", "run-1").unwrap();
    let b = s.ensure("conv-b", "run-9").unwrap();
    assert!(a.created && b.created && a.pod != b.pod, "two conversations, two Pods");
    let again = s.ensure("conv-a", "run-1").unwrap();
    assert_eq!(
        (again.pod.as_str(), again.created),
        (a.pod.as_str(), false),
        "a second message uses its Pod"
    );
    assert!(s.api.calls.is_empty(), "the same attempt needs no control call");
    let next = s.ensure("conv-a", "run-2").unwrap();
    assert!(!next.created);
    assert_eq!(s.api.calls, [format!("exec {} runner code-exec attempt run-2", a.pod)]);
    assert_eq!(PodInfo::from_pod(&s.api.pods[&a.pod]).attempt, "run-2");
    assert_eq!(s.api.creates, 2);
}

#[test]
fn kube_revoke_deletes_the_pod_and_fences_late_events() {
    let mut s = sessions();
    let first = s.ensure("conv-a", "run-1").unwrap();
    assert!(s.accepts("conv-a", first.generation));
    assert_eq!(s.revoke("conv-a").unwrap(), 1);
    assert_eq!(s.api.calls, [format!("delete {}", first.pod)]);
    assert!(
        !s.accepts("conv-a", first.generation),
        "a late event of the old generation is refused"
    );
    assert_eq!(
        s.ensure("conv-a", "run-2"),
        Err(KubeError::Terminating),
        "wait for the old Pod to go"
    );
    s.api.reap();
    let second = s.ensure("conv-a", "run-2").unwrap();
    assert_eq!((second.created, second.generation), (true, 1));
    assert_eq!(PodInfo::from_pod(&s.api.pods[&second.pod]).generation, 1);
    assert!(s.accepts("conv-a", 1));

    // After a restart, a stored generation wins over an old Pod that the delete did not reach.
    let mut restarted = Sessions::new(Fake::default(), "img".to_owned());
    restarted.ensure("conv-a", "run-1").unwrap();
    let mut fresh = Sessions::new(std::mem::take(&mut restarted.api), "img".to_owned());
    fresh.restore("conv-a", 3);
    assert_eq!(fresh.ensure("conv-a", "run-4"), Err(KubeError::Terminating));
    assert_eq!(fresh.api.calls, [format!("delete {}", pod_name("conv-a"))]);
}

fn container<'a>(pod: &'a Value, name: &str) -> &'a Value {
    pod["spec"]["containers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap()
}

fn env(container: &Value, name: &str) -> Option<String> {
    container["env"]
        .as_array()?
        .iter()
        .find(|e| e["name"] == name)
        .map(|e| e["value"].as_str().unwrap().to_owned())
}

fn mounts(container: &Value) -> Vec<&str> {
    container["volumeMounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap())
        .collect()
}

#[test]
fn kube_session_pod_has_three_locked_roles_and_no_credential_path() {
    let pod = session_pod(&SessionSpec {
        conversation_id: "conv-a".to_owned(),
        run_id: "run-1".to_owned(),
        generation: 4,
        image: "img".to_owned(),
    });
    let name = pod["metadata"]["name"].as_str().unwrap();
    assert!(
        name.len() <= 63
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    );
    assert!(!name.contains("conv"), "the conversation ID stays out of the cluster");
    assert_eq!(pod_name("conv-a"), name);
    let spec = &pod["spec"];
    assert_eq!(
        spec["automountServiceAccountToken"], false,
        "SEC-01: no service account token"
    );
    assert_eq!(spec["enableServiceLinks"], false, "no service env");
    for key in ["shareProcessNamespace", "hostNetwork", "hostPID", "hostIPC"] {
        assert_eq!(spec[key], false, "{key}");
    }
    let text = pod.to_string();
    for banned in ["hostPath", "secret", "serviceAccountName", "projected", "privileged"] {
        assert!(!text.contains(banned), "{banned} in {text}");
    }
    for (role, uid) in [("agent", AGENT_UID), ("work", WORK_UID), ("runner", RUNNER_UID)] {
        let c = container(&pod, role);
        let sc = &c["securityContext"];
        assert_eq!(sc["runAsUser"], uid, "{role}");
        assert_eq!(
            (
                sc["allowPrivilegeEscalation"].clone(),
                sc["readOnlyRootFilesystem"].clone()
            ),
            (false.into(), true.into())
        );
        assert_eq!(sc["capabilities"]["drop"][0], "ALL");
        assert!(
            c["resources"]["limits"]["memory"].is_string(),
            "{role} has a memory cap"
        );
        for e in c["env"].as_array().into_iter().flatten() {
            let n = e["name"].as_str().unwrap();
            assert!(
                !["TOKEN", "KEY", "SECRET", "PASSWORD"].iter().any(|w| n.contains(w)),
                "{role} env {n}"
            );
        }
    }
    let agent = container(&pod, "agent");
    assert!(
        env(agent, "PATH").unwrap().starts_with(SHIM_DIR),
        "moqui-sh is first on PATH"
    );
    assert_eq!(env(agent, "SHELL").unwrap(), format!("{SHIM_DIR}/bash"));
    assert_eq!(env(agent, "MOQUI_RUN_ID").unwrap(), "run-1");
    let work = container(&pod, "work");
    assert_eq!(env(work, "CODE_EXEC_TASK_UIDS").unwrap(), AGENT_UID.to_string());
    assert_eq!(
        env(work, "CODE_EXEC_CONTROL_UIDS").unwrap(),
        RUNNER_UID.to_string(),
        "the agent is not a control peer"
    );
    assert_eq!(env(work, "CODE_EXEC_RUN_ID").unwrap(), "run-1");
    assert_eq!(
        mounts(container(&pod, "runner")),
        ["exec-sock"],
        "the runner sees no workspace"
    );
    assert_eq!(mounts(agent), ["workspace", "exec-sock"]);
    assert_eq!(
        PodInfo::from_pod(&pod),
        PodInfo {
            generation: 4,
            attempt: "run-1".to_owned(),
            terminating: false
        }
    );
}
