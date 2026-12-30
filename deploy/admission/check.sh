#!/usr/bin/env bash
# The runner admission policies on the kind lab (deploy/admission/README.md, plan 02 §8.2, plan 09 M19 and M21).
#
#   deploy/admission/check.sh apply    apply base.yaml and the policies
#   deploy/admission/check.sh check    apply, then print one PASS or FAIL line per check
#   deploy/admission/check.sh clean    delete everything that apply and check made
#
# The lab must be up: deploy/lab/lab.sh up small.
# The script runs in a user scope capped at ADMISSION_SCRIPT_MEMORY (1G) and ADMISSION_SCRIPT_TASKS (256).
set -euo pipefail

if [[ -z "${ADMISSION_SCOPED:-}" ]] && command -v systemd-run >/dev/null; then
    export ADMISSION_SCOPED=1
    exec systemd-run --user --scope --quiet -p MemoryMax="${ADMISSION_SCRIPT_MEMORY:-1G}" \
        -p TasksMax="${ADMISSION_SCRIPT_TASKS:-256}" -- nice -n 10 "$0" "$@"
fi

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
versions="$root/deploy/helm/moqui/versions.yaml"
cluster="${LAB_CLUSTER:-moqui-lab}"
node="${LAB_NODE:-$cluster-control-plane}"
fx="$here/fixtures"

kubectl_bin() {
    local version path
    version="$(python3 -I -c 'import sys, yaml
print(next(p["version"] for p in yaml.safe_load(open(sys.argv[1]))["pins"] if p["name"] == "kubectl"))' "$versions")"
    path="$(type -P kubectl || true)"
    if [[ -n "$path" ]] && "$path" version --client 2>/dev/null | grep -q "v$version"; then
        echo "$path"
    else
        mise exec "kubectl@$version" -- bash -c 'type -P kubectl'
    fi
}
kbin="$(kubectl_bin)"
kubectl() { "$kbin" --context "kind-$cluster" "$@"; }

creator=(--as=system:serviceaccount:moqui-system:mr-moqui)
jobctl=(--as=system:serviceaccount:kube-system:job-controller)
agent=(--as=system:serviceaccount:moqui-system:moqui-node-agent "--as-user-extra=authentication.kubernetes.io/node-name=$node")
qualifier=(--as=system:serviceaccount:moqui-system:moqui-qualification)
policies=(moqui-runner-pods moqui-runner-jobs moqui-node-pv moqui-node-labels)

apply() {
    kubectl apply -f "$here/base.yaml" -f "$here/runner-pods.yaml" -f "$here/nodes.yaml" >/dev/null
    for p in "${policies[@]}"; do
        local gen
        gen="$(kubectl get validatingadmissionpolicy "$p" -o jsonpath='{.metadata.generation}')"
        kubectl wait --for=jsonpath="{.status.observedGeneration}=$gen" "validatingadmissionpolicy/$p" --timeout=60s >/dev/null
        local warn
        warn="$(kubectl get validatingadmissionpolicy "$p" -o jsonpath='{.status.typeChecking.expressionWarnings}')"
        [[ -z "$warn" ]] || { echo "admission: $p type check: $warn" >&2; exit 1; }
    done
    echo "admission: policies applied"
}

fails=0
pass() { echo "PASS $1"; }
fail() { echo "FAIL $1: $2"; fails=$((fails + 1)); }

# send <file> <patch> <who...>: a server dry-run create of the patched object; prints the server reply.
send() {
    local file="$1" patch="$2"
    shift 2
    if [[ "$patch" == "[]" ]]; then cat "$file"; else kubectl patch --local -f "$file" --type=json -p "$patch" -o yaml; fi |
        kubectl create --dry-run=server "$@" -f - 2>&1 || true
}
# admit <name> <file> <patch> <who...>
admit() {
    local name="$1" out
    out="$(send "${@:2}")"
    if [[ "$out" == *created* ]]; then pass "$name"; else fail "$name" "$out"; fi
}
# deny <name> <policy> <file> <patch> <who...>: the named policy must deny the request.
deny() {
    local name="$1" policy="$2" out
    out="$(send "${@:3}")"
    if [[ "$out" == *"ValidatingAdmissionPolicy '$policy'"*denied*"${expect:-}"* ]]; then pass "$name"; else fail "$name" "$out"; fi
}

session_checks() {
    local s="$fx/session.yaml"
    admit "session Pod from MR Moqui is admitted" "$s" '[]' "${creator[@]}"
    deny "session Pod from another identity" moqui-runner-pods "$s" '[]'
    deny "service account token automount" moqui-runner-pods "$s" '[{"op":"replace","path":"/spec/automountServiceAccountToken","value":true}]' "${creator[@]}"
    deny "secret volume" moqui-runner-pods "$s" '[{"op":"add","path":"/spec/volumes/-","value":{"name":"s","secret":{"secretName":"x"}}}]' "${creator[@]}"
    deny "token projection in a session" moqui-runner-pods "$s" '[{"op":"add","path":"/spec/volumes/-","value":{"name":"t","projected":{"sources":[{"serviceAccountToken":{"audience":"moqui-launch","path":"t"}}]}}}]' "${creator[@]}"
    deny "configMap volume" moqui-runner-pods "$s" '[{"op":"add","path":"/spec/volumes/-","value":{"name":"c","configMap":{"name":"x"}}}]' "${creator[@]}"
    deny "agent as the work UID" moqui-runner-pods "$s" '[{"op":"replace","path":"/spec/containers/0/securityContext/runAsUser","value":1002}]' "${creator[@]}"
    deny "writable root file system" moqui-runner-pods "$s" '[{"op":"replace","path":"/spec/containers/1/securityContext/readOnlyRootFilesystem","value":false}]' "${creator[@]}"
    deny "added capability" moqui-runner-pods "$s" '[{"op":"add","path":"/spec/containers/1/securityContext/capabilities/add","value":["NET_BIND_SERVICE"]}]' "${creator[@]}"
    deny "no memory limit" moqui-runner-pods "$s" '[{"op":"remove","path":"/spec/containers/1/resources"}]' "${creator[@]}"
    deny "image by tag" moqui-runner-pods "$s" '[{"op":"replace","path":"/spec/containers/0/image","value":"localhost/moqui-session:poc"}]' "${creator[@]}"
    deny "digest not on the allowlist" moqui-runner-pods "$s" '[{"op":"replace","path":"/spec/containers/0/image","value":"localhost/moqui-session@sha256:3333333333333333333333333333333333333333333333333333333333333333"}]' "${creator[@]}"
    deny "no node selector" moqui-runner-pods "$s" '[{"op":"remove","path":"/spec/nodeSelector"}]' "${creator[@]}"
    deny "no agent toleration" moqui-runner-pods "$s" '[{"op":"remove","path":"/spec/tolerations"}]' "${creator[@]}"
    deny "no RuntimeClass" moqui-runner-pods "$s" '[{"op":"remove","path":"/spec/runtimeClassName"}]' "${creator[@]}"
    deny "host user namespace" moqui-runner-pods "$s" '[{"op":"replace","path":"/spec/hostUsers","value":true}]' "${creator[@]}"
    deny "no fsGroup 1003" moqui-runner-pods "$s" '[{"op":"replace","path":"/spec/securityContext/fsGroup","value":1000}]' "${creator[@]}"
    deny "third container" moqui-runner-pods "$s" '[{"op":"add","path":"/spec/containers/-","value":{"name":"debug","image":"localhost/moqui-session@sha256:1111111111111111111111111111111111111111111111111111111111111111","securityContext":{"runAsUser":1001,"allowPrivilegeEscalation":false,"readOnlyRootFilesystem":true,"capabilities":{"drop":["ALL"]}},"resources":{"limits":{"memory":"64Mi"}}}}]' "${creator[@]}"
    deny "RuntimeDefault seccomp in a session" moqui-runner-pods "$s" '[{"op":"replace","path":"/spec/securityContext/seccompProfile","value":{"type":"RuntimeDefault"}}]' "${creator[@]}"
    deny "other Localhost seccomp profile" moqui-runner-pods "$s" '[{"op":"replace","path":"/spec/securityContext/seccompProfile/localhostProfile","value":"other.json"}]' "${creator[@]}"
    deny "no generation label" moqui-runner-pods "$s" '[{"op":"remove","path":"/metadata/labels/moqui.org~1generation"}]' "${creator[@]}"
    deny "wrong environment label" moqui-runner-pods "$s" '[{"op":"replace","path":"/metadata/labels/moqui.org~1env","value":"prod"}]' "${creator[@]}"
    deny "default service account" moqui-runner-pods "$s" '[{"op":"replace","path":"/spec/serviceAccountName","value":"default"}]' "${creator[@]}"
    deny "session Pod owned by a Job" moqui-runner-pods "$s" '[{"op":"add","path":"/metadata/ownerReferences","value":[{"apiVersion":"batch/v1","kind":"Job","name":"j","uid":"00000000-0000-0000-0000-000000000002","controller":true}]}]' "${jobctl[@]}"
    # D100: general-purpose GPU requests on work are admitted via device plugin/CDI, never via hostPath or privileged.
    admit "session work container with GPU request (D100)" "$s" '[{"op":"add","path":"/spec/containers/1/resources/limits/nvidia.com~1gpu","value":"1"}]' "${creator[@]}"
}

verifier_checks() {
    local v="$fx/verifier.yaml"
    admit "verifier Pod from the Job controller is admitted" "$v" '[]' "${jobctl[@]}"
    admit "verifier workload with GPU request (D100)" "$v" '[{"op":"add","path":"/spec/containers/0/resources/limits/nvidia.com~1gpu","value":"1"}]' "${jobctl[@]}"
    deny "GPU hostPath device mount is denied (D100)" moqui-runner-pods "$v" '[{"op":"add","path":"/spec/volumes/-","value":{"name":"gpu","hostPath":{"path":"/dev/nvidia0"}}}]' "${jobctl[@]}"
    deny "RAM-backed Memory emptyDir on scratch volume is denied" moqui-runner-pods "$v" '[{"op":"add","path":"/spec/volumes/-","value":{"name":"big-tmpfs","emptyDir":{"medium":"Memory","sizeLimit":"256Mi"}}}]' "${jobctl[@]}"
    expect="moqui.org/heavy: 1" deny "heavy Pod without moqui.org/heavy: 1 is denied" moqui-runner-pods "$v" '[{"op":"replace","path":"/metadata/labels/moqui.org~1role","value":"heavy"},{"op":"replace","path":"/spec/serviceAccountName","value":"code-heavy"}]' "${jobctl[@]}"
    admit "heavy Pod with moqui.org/heavy: 1 is admitted" "$v" '[{"op":"replace","path":"/metadata/labels/moqui.org~1role","value":"heavy"},{"op":"replace","path":"/spec/serviceAccountName","value":"code-heavy"},{"op":"add","path":"/spec/containers/0/resources/limits/moqui.org~1heavy","value":"1"}]' "${jobctl[@]}"
    deny "Job Pod from MR Moqui" moqui-runner-pods "$v" '[]' "${creator[@]}"
    deny "Job role Pod with no owner Job" moqui-runner-pods "$v" '[{"op":"remove","path":"/metadata/ownerReferences"}]' "${creator[@]}"
    # The API server refuses host namespaces with hostUsers: false, so these variants also set hostUsers.
    expect="host namespaces" deny "host network" moqui-runner-pods "$v" '[{"op":"add","path":"/spec/hostNetwork","value":true},{"op":"remove","path":"/spec/hostUsers"}]' "${jobctl[@]}"
    expect="host namespaces" deny "host PID" moqui-runner-pods "$v" '[{"op":"add","path":"/spec/hostPID","value":true},{"op":"remove","path":"/spec/hostUsers"}]' "${jobctl[@]}"
    deny "shared process namespace" moqui-runner-pods "$v" '[{"op":"add","path":"/spec/shareProcessNamespace","value":true}]' "${jobctl[@]}"
    deny "privileged collect" moqui-runner-pods "$v" '[{"op":"add","path":"/spec/containers/1/securityContext/privileged","value":true},{"op":"remove","path":"/spec/containers/1/securityContext/allowPrivilegeEscalation"}]' "${jobctl[@]}"
    deny "host port" moqui-runner-pods "$v" '[{"op":"add","path":"/spec/containers/0/ports","value":[{"containerPort":80,"hostPort":8080}]}]' "${jobctl[@]}"
    deny "hostPath volume" moqui-runner-pods "$v" '[{"op":"add","path":"/spec/volumes/-","value":{"name":"h","hostPath":{"path":"/"}}}]' "${jobctl[@]}"
    deny "workload adds SYS_ADMIN" moqui-runner-pods "$v" '[{"op":"add","path":"/spec/containers/0/securityContext/capabilities/add/-","value":"SYS_ADMIN"}]' "${jobctl[@]}"
    deny "collect adds SETUID" moqui-runner-pods "$v" '[{"op":"add","path":"/spec/containers/1/securityContext/capabilities/add","value":["SETUID"]}]' "${jobctl[@]}"
    deny "workload mounts a token" moqui-runner-pods "$v" '[{"op":"add","path":"/spec/containers/0/volumeMounts/-","value":{"name":"input-token","mountPath":"/t"}}]' "${jobctl[@]}"
    deny "token with the API audience" moqui-runner-pods "$v" '[{"op":"replace","path":"/spec/volumes/3/projected/sources/0/serviceAccountToken/audience","value":"https://kubernetes.default.svc"}]' "${jobctl[@]}"
    deny "Secret in a projection" moqui-runner-pods "$v" '[{"op":"replace","path":"/spec/volumes/3/projected/sources/0","value":{"secret":{"name":"grant"}}}]' "${jobctl[@]}"
    deny "workload as UID 1000" moqui-runner-pods "$v" '[{"op":"replace","path":"/spec/containers/0/securityContext/runAsUser","value":1000}]' "${jobctl[@]}"
    deny "extra init container" moqui-runner-pods "$v" '[{"op":"add","path":"/spec/initContainers/-","value":{"name":"shell","image":"localhost/moqui-runner@sha256:1111111111111111111111111111111111111111111111111111111111111111"}}]' "${jobctl[@]}"
    expect="seccomp" deny "unconfined workload" moqui-runner-pods "$v" '[{"op":"add","path":"/spec/containers/0/securityContext/seccompProfile","value":{"type":"Unconfined"}}]' "${jobctl[@]}"

    # A debug container on a live Job Pod. moqui-verify has no Pod Security label, so only the policy can refuse it.
    # A suspended Job owns the Pod, so the garbage collector keeps it. The Pod stays Pending: no node has the agent-ready label.
    kubectl patch --local -f "$fx/job.yaml" --type=json -o yaml \
        -p '[{"op":"replace","path":"/metadata/name","value":"verify-owner"},{"op":"add","path":"/spec/suspend","value":true}]' |
        kubectl create "${creator[@]}" -f - >/dev/null
    local uid out
    uid="$(kubectl get -n moqui-verify job verify-owner -o jsonpath='{.metadata.uid}')"
    kubectl patch --local -f "$v" --type=json -o yaml \
        -p "[{\"op\":\"replace\",\"path\":\"/metadata/ownerReferences/0\",\"value\":{\"apiVersion\":\"batch/v1\",\"kind\":\"Job\",\"name\":\"verify-owner\",\"uid\":\"$uid\",\"controller\":true}}]" |
        kubectl create "${jobctl[@]}" -f - >/dev/null
    out="$(kubectl debug -n moqui-verify verify-ok --profile=general --image=localhost/moqui-session:poc -- true 2>&1 || true)"
    if [[ "$out" == *"ValidatingAdmissionPolicy 'moqui-runner-pods'"*denied* ]]; then pass "debug container on a Job Pod"; else fail "debug container on a Job Pod" "$out"; fi
    kubectl delete -n moqui-verify job verify-owner --wait=false >/dev/null
}

job_checks() {
    local j="$fx/job.yaml"
    admit "runner Job from MR Moqui is admitted" "$j" '[]' "${creator[@]}"
    deny "runner Job from another identity" moqui-runner-jobs "$j" '[]'
    deny "runner Job with backoffLimit 1" moqui-runner-jobs "$j" '[{"op":"replace","path":"/spec/backoffLimit","value":1}]' "${creator[@]}"
    deny "runner Job without activeDeadlineSeconds" moqui-runner-jobs "$j" '[{"op":"remove","path":"/spec/activeDeadlineSeconds"}]' "${creator[@]}"
    deny "runner Job with activeDeadlineSeconds over 14400" moqui-runner-jobs "$j" '[{"op":"replace","path":"/spec/activeDeadlineSeconds","value":20000}]' "${creator[@]}"
    deny "runner Job that replaces terminating Pods" moqui-runner-jobs "$j" '[{"op":"replace","path":"/spec/podReplacementPolicy","value":"TerminatingOrFailed"}]' "${creator[@]}"

    # The Job controller's Pod for a bad template is denied by the Pod policy.
    kubectl create "${creator[@]}" -f "$j" >/dev/null
    local out
    out="$(timeout 60 "$kbin" --context "kind-$cluster" get events -n moqui-verify --watch \
        --field-selector involvedObject.name=verify-bad-pod,reason=FailedCreate -o jsonpath='{.message}{"\n"}' 2>&1 |
        grep -m1 "moqui-runner-pods" || true)"
    if [[ -n "$out" ]]; then pass "Job controller Pod with hostPath is denied"; else fail "Job controller Pod with hostPath is denied" "no FailedCreate event from the policy"; fi
    kubectl delete -n moqui-verify job verify-bad-pod --wait=false >/dev/null
}

pv() { # pv <name> <path> <node>... prints a local PV
    local name="$1" path="$2" nodes
    shift 2
    nodes="$(printf '"%s",' "$@")"
    cat <<EOF
{"apiVersion":"v1","kind":"PersistentVolume","metadata":{"name":"$name"},
 "spec":{"capacity":{"storage":"1Gi"},"accessModes":["ReadWriteOnce"],"storageClassName":"moqui-local",
  "local":{"path":"$path"},
  "nodeAffinity":{"required":{"nodeSelectorTerms":[{"matchExpressions":[{"key":"kubernetes.io/hostname","operator":"In","values":[${nodes%,}]}]}]}}}}
EOF
}
pv_case() { # pv_case <name> <admit|deny> <pv json> <who...>
    local name="$1" want="$2" body="$3" out
    shift 3
    out="$(printf '%s' "$body" | kubectl create --dry-run=server "$@" -f - 2>&1 || true)"
    if [[ "$want" == admit && "$out" == *created* ]] ||
        [[ "$want" == deny && "$out" == *"ValidatingAdmissionPolicy 'moqui-node-pv'"*denied* ]]; then
        pass "$name"
    else
        fail "$name" "$out"
    fi
}

pv_checks() { # M19
    local own="mq-$node-a" base=/var/lib/moqui/pv
    pv_case "M19 node agent PV for its own node" admit "$(pv "$own" "$base/$own" "$node")" "${agent[@]}"
    pv_case "M19 PV for another node" deny "$(pv "$own" "$base/$own" other-node)" "${agent[@]}"
    pv_case "M19 PV for two nodes" deny "$(pv "$own" "$base/$own" "$node" other-node)" "${agent[@]}"
    pv_case "M19 PV at another path" deny "$(pv "$own" /var/lib/other "$node")" "${agent[@]}"
    pv_case "M19 PV with another name prefix" deny "$(pv mq-other-node-a "$base/mq-other-node-a" "$node")" "${agent[@]}"
    pv_case "M19 PV with no node identity" deny "$(pv "$own" "$base/$own" "$node")" --as=system:serviceaccount:moqui-system:moqui-node-agent
    pv_case "M19 mq- PV from another identity" deny "$(pv "$own" "$base/$own" "$node")"
    local hp
    hp="$(pv "$own" "$base/$own" "$node" | python3 -I -c 'import json, sys
d = json.load(sys.stdin); del d["spec"]["local"]; d["spec"]["hostPath"] = {"path": sys.argv[1]}; print(json.dumps(d))' "$base/$own")"
    pv_case "M19 hostPath PV" deny "$hp" "${agent[@]}"
}

label() { # label <who...> -- <label args>: prints the server reply
    local who=()
    while [[ "$1" != -- ]]; do who+=("$1"); shift; done
    shift
    kubectl label node "$node" "${who[@]}" --overwrite "$@" 2>&1 || true
}
label_case() { # label_case <name> <admit|deny> <who...> -- <label args>
    local name="$1" want="$2" out
    shift 2
    out="$(label "$@")"
    if [[ "$want" == admit && "$out" == *labeled* ]] ||
        [[ "$want" == deny && "$out" == *"ValidatingAdmissionPolicy 'moqui-node-labels'"*denied* ]]; then
        pass "$name"
    else
        fail "$name" "$out"
    fi
}

node_checks() {
    local q=node-restriction.kubernetes.io/moqui-rc-mq-job-lab1
    label_case "cluster admin adds a qualification label" deny -- "$q=q1"
    label_case "cluster admin adds a provisional label" deny -- moqui.org/qualification-provisional=q1
    label_case "qualification controller adds a qualification label" admit "${qualifier[@]}" -- "$q=q1"
    label_case "cluster admin changes a qualification label" deny -- "$q=q2"
    label_case "cluster admin removes a qualification label" deny -- "$q-"
    label_case "cluster admin changes another label" admit -- moqui.org/lab-check=1
    label_case "cluster admin removes another label" admit -- moqui.org/lab-check-
    label_case "qualification controller removes a qualification label" admit "${qualifier[@]}" -- "$q-"
    local out
    out="$(printf '{"apiVersion":"v1","kind":"Node","metadata":{"name":"lab-fake","labels":{"%s":"q1"}}}' "$q" |
        kubectl create --dry-run=server -f - 2>&1 || true)"
    if [[ "$out" == *"ValidatingAdmissionPolicy 'moqui-node-labels'"*denied* ]]; then pass "Node CREATE with a qualification label"; else fail "Node CREATE with a qualification label" "$out"; fi
}

m21_case() { # m21_case <delete|evict>
    local how="$1" job="m21-$1" pod uid
    sed "s/NAME/$job/" "$fx/m21.yaml" | kubectl apply -f - >/dev/null
    kubectl wait -n moqui-m21 --for=jsonpath='{.status.ready}'=1 "job/$job" --timeout=120s >/dev/null
    pod="$(kubectl get pods -n moqui-m21 -l "job-name=$job" -o jsonpath='{.items[0].metadata.name}')"
    if [[ "$how" == delete ]]; then
        kubectl delete -n moqui-m21 pod "$pod" >/dev/null
    else
        printf '{"apiVersion":"policy/v1","kind":"Eviction","metadata":{"name":"%s","namespace":"moqui-m21"}}' "$pod" |
            kubectl create --raw "/api/v1/namespaces/moqui-m21/pods/$pod/eviction" -f - >/dev/null
    fi
    kubectl wait -n moqui-m21 --for=condition=Failed "job/$job" --timeout=120s >/dev/null
    local made left
    made="$(kubectl get events -n moqui-m21 --field-selector "involvedObject.name=$job,reason=SuccessfulCreate" -o name | wc -l)"
    left="$(kubectl get pods -n moqui-m21 -l "job-name=$job" -o name | wc -l)"
    if [[ "$made" == 1 && "$left" == 0 ]]; then pass "M21 no second Pod after $how"; else fail "M21 no second Pod after $how" "created $made Pods, $left left"; fi
}

m21_checks() {
    kubectl delete namespace moqui-m21 --ignore-not-found >/dev/null
    kubectl create namespace moqui-m21 >/dev/null
    m21_case delete
    m21_case evict
}

fail_closed_checks() {
    kubectl delete -n moqui-system configmap moqui-admission-params >/dev/null
    local out
    out="$(send "$fx/session.yaml" '[]' "${creator[@]}")"
    if [[ "$out" != *created* && "$out" == *moqui-runner-pods* ]]; then pass "no parameters denies a good Pod"; else fail "no parameters denies a good Pod" "$out"; fi
    kubectl apply -f "$here/base.yaml" >/dev/null
}

clean() {
    kubectl delete validatingadmissionpolicybinding "${policies[@]}" --ignore-not-found >/dev/null
    kubectl delete validatingadmissionpolicy "${policies[@]}" --ignore-not-found >/dev/null
    kubectl label node "$node" node-restriction.kubernetes.io/moqui-rc-mq-job-lab1- moqui.org/qualification-provisional- \
        moqui.org/lab-check- >/dev/null 2>&1 || true
    kubectl delete namespace moqui-m21 --ignore-not-found --wait=false >/dev/null
    kubectl delete -f "$here/base.yaml" --ignore-not-found --wait=false >/dev/null
    echo "admission: cleaned"
}

case "${1:-}" in
    apply) apply ;;
    check)
        apply
        session_checks
        verifier_checks
        job_checks
        pv_checks
        node_checks
        m21_checks
        fail_closed_checks
        echo "admission: $fails failed"
        [[ $fails == 0 ]]
        ;;
    clean) clean ;;
    *) echo "usage: $0 apply|check|clean" >&2; exit 2 ;;
esac
