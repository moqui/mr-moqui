#!/usr/bin/env bash
# The PoC session Pod on the kind lab (deploy/poc/README.md, plan 11 §6.3 slice C).
#
#   deploy/poc/poc.sh image    build localhost/moqui-session:poc and load it into the lab
#   deploy/poc/poc.sh check    run the H4 checks; prints one PASS or FAIL line per check
#   deploy/poc/poc.sh clean    delete the session Pods
#
# Build the binaries first: cargo build -p moqui-code --bins. The lab must be up: deploy/lab/lab.sh up small.
# The script runs in a user scope capped at POC_SCRIPT_MEMORY (1G) and POC_SCRIPT_TASKS (256).
set -euo pipefail

if [[ -z "${POC_SCOPED:-}" ]] && command -v systemd-run >/dev/null; then
    export POC_SCOPED=1
    exec systemd-run --user --scope --quiet -p MemoryMax="${POC_SCRIPT_MEMORY:-1G}" -p TasksMax="${POC_SCRIPT_TASKS:-256}" \
        -- nice -n 10 "$0" "$@"
fi

root="$(cd "$(dirname "$0")/../.." && pwd)"
versions="$root/deploy/helm/moqui/versions.yaml"
cluster="${LAB_CLUSTER:-moqui-lab}"
image="localhost/moqui-session:poc"
bins="${POC_BINS:-$root/target/debug}"
export KIND_EXPERIMENTAL_PROVIDER="${KIND_EXPERIMENTAL_PROVIDER:-podman}"

pin() {
    python3 -I - "$versions" "$1" "$2" <<'EOF'
import sys, yaml
for p in yaml.safe_load(open(sys.argv[1]))["pins"]:
    if p["name"] == sys.argv[2]:
        print(p[sys.argv[3]]); break
else:
    sys.exit(f"poc: no pin {sys.argv[2]}")
EOF
}
tool() { # the pinned kind or kubectl
    local name="$1" version path
    version="$(pin "$name" version)"
    path="$(type -P "$name" || true)"
    if [[ -n "$path" ]] && "$path" version $([[ $name == kubectl ]] && echo --client) 2>/dev/null | grep -q "v$version"; then
        echo "$path"
    else
        mise exec "$name@$version" -- bash -c "type -P $name"
    fi
}
kubectl_bin="$(tool kubectl)"
kubectl() { "$kubectl_bin" --context "kind-$cluster" "$@"; }
kube() { KUBECTL="$kubectl_bin" KUBE_CONTEXT="kind-$cluster" MOQUI_SESSION_IMAGE="$image" "$bins/moqui-kube" "$@"; }

build_image() {
    local ctx
    ctx="$(mktemp -d)"
    trap 'rm -rf "$ctx"' RETURN
    for b in code-exec moqui-sh; do
        [[ -x "$bins/$b" ]] || { echo "poc: no $bins/$b; run cargo build -p moqui-code --bins" >&2; exit 1; }
        strip -o "$ctx/$b" "$bins/$b"
    done
    podman build -q --build-arg BASE="$(pin fedora-minimal image)@$(pin fedora-minimal digest)" \
        -f "$root/deploy/poc/Containerfile" -t "$image" "$ctx" >/dev/null
    podman save -q "$image" -o "$ctx/image.tar"
    "$(tool kind)" load image-archive "$ctx/image.tar" --name "$cluster"
    echo "poc: $image loaded"
}

fails=0
check() { # check <name> <expected> <actual>
    if [[ "$2" == "$3" ]]; then echo "PASS $1"; else echo "FAIL $1: want [$2] got [$3]"; fails=$((fails + 1)); fi
}
run() { kubectl exec "$1" -c "$2" -- "${@:3}" 2>&1 || true; }
code() { kubectl exec "$1" -c "$2" -- "${@:3}" >/dev/null 2>&1 && echo 0 || echo $?; }
ready() { kubectl wait --for=condition=Ready "pod/$1" --timeout=120s >/dev/null; }

checks() {
    # One Pod per conversation.
    local a b
    read -r a _ how < <(kube ensure conv-a run-1); check "conversation A makes a Pod" created "$how"
    read -r b _ how < <(kube ensure conv-b run-9); check "conversation B makes a second Pod" created "$how"
    read -r _ _ how < <(kube ensure conv-a run-1); check "a second message in A reuses its Pod" reused "$how"
    ready "$a"; ready "$b"

    # Commands in work: a shell-tool spawn runs as UID 1002 in the work container.
    check "bash through the shim runs as 1002" 1002 "$(run "$a" agent bash -c 'id -u')"
    check "sh through the shim runs as 1002" 1002 "$(run "$a" agent /opt/moqui/shim/sh -c 'id -u')"
    check "the spawn sees code-exec's environment, not the agent's" none \
        "$(run "$a" agent bash -c 'echo ${MOQUI_EXEC_SOCK:-none}')"
    check "direct execution stays in agent as 1001" 1001 "$(run "$a" agent /usr/bin/id -u)"

    # Edits: the agent role reads what work wrote; a cwd outside the root is refused.
    run "$a" agent bash -c 'echo fixture > /workspace/known.txt' >/dev/null
    check "agent reads a file in the checkout" fixture "$(run "$a" agent /usr/bin/cat /workspace/known.txt)"
    check "a spawn from another root is refused" 126 "$(code "$a" agent /usr/bin/env -C / /opt/moqui/shim/bash -c true)"

    # Peers: work and runner cannot spawn; agent cannot control.
    check "work (1002) cannot spawn" 126 "$(code "$a" work /usr/local/bin/moqui-sh -c true)"
    check "agent (1001) cannot revoke" 1 "$(code "$a" agent /usr/local/bin/code-exec revoke)"

    # No credential (SEC-01 part, D86 inventory).
    local role
    for role in agent work runner; do
        check "$role has no service account token" 1 "$(code "$a" "$role" /usr/bin/test -e /var/run/secrets/kubernetes.io)"
        echo "INFO $role env names: $(run "$a" "$role" /usr/bin/env | cut -d= -f1 | sort | tr '\n' ' ')"
    done

    # A new attempt in the same Pod: the old attempt is refused, the new one runs.
    read -r _ _ how < <(kube ensure conv-a run-2); check "a new attempt reuses the Pod" reused "$how"
    check "the old attempt is refused" 126 "$(code "$a" agent bash -c true)"
    check "the new attempt runs" 1002 "$(run "$a" agent /usr/bin/env MOQUI_RUN_ID=run-2 /opt/moqui/shim/bash -c 'id -u')"

    # Revoke during a tool call: the Pod is deleted and the call ends.
    local fifo pid line next
    fifo="$(mktemp -u)"; mkfifo "$fifo"
    kubectl exec "$a" -c agent -- /usr/bin/env MOQUI_RUN_ID=run-2 /opt/moqui/shim/bash -c 'echo started; sleep 120' >"$fifo" 2>&1 &
    pid=$!
    read -r line <"$fifo"
    check "the tool call started" started "$line"
    next="$(kube revoke conv-a 0)"
    check "revoke moves to generation 1" 1 "$next"
    kubectl wait --for=delete "pod/$a" --timeout=120s >/dev/null
    local status=0; wait "$pid" || status=$?
    rm -f "$fifo"
    check "the tool call ended with the Pod" yes "$([[ $status != 0 ]] && echo yes || echo no)"
    check "the Pod is gone" "" "$(kubectl get pod "$a" --ignore-not-found -o name)"
    read -r _ gen how < <(kube ensure conv-a run-3 1); check "the next message makes a new Pod" "created 1" "$how $gen"

    echo "poc: $fails failed"
    [[ $fails == 0 ]]
}

clean() { kubectl delete pod -l app.kubernetes.io/name=moqui-session --wait=false --ignore-not-found; }

case "${1:-}" in
    image) build_image ;;
    check) checks ;;
    clean) clean ;;
    *) sed -n '2,10p' "$0" >&2; exit 2 ;;
esac
