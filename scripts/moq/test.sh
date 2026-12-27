# shellcheck shell=bash
# moq's ./moq test, test-client, test-load, test-framework, test-apps, test-all, test-limits, test-clients, accept, accept-all and autodoc. Sourced by moq, which holds the task table; bash 3.2, as moq is.

# ========== test and accept tasks ==========

task_test() {
    parse_run_opts test "$@"
    ensure_js
    local bin
    bin=$(moqui_binary "${OPT_PACKAGE:-release}") || exit 1
    apply_run_env ""
    exec_moqui "$bin" test "${OPT_REST[@]}"
}

# The client reads no conf: -p N is the server at https://localhost:N, and -c and -D are not passed on.
task_test_client() {
    parse_run_opts test "$@"
    ensure_js
    local bin prop
    local -a server
    server=()
    for prop in "${OPT_PROPS[@]}"; do
        case $prop in
            moqui_conf__webapp_list__webapp__WEBROOT__http_listen_enabled=false) die 'client -p needs a numeric HTTPS port' ;;
            moqui_conf__webapp_list__webapp__WEBROOT__http_port=*) server=(--server "https://localhost:${prop#moqui_conf__webapp_list__webapp__WEBROOT__http_port=}") ;;
        esac
    done
    bin=$(moqui_binary "${OPT_PACKAGE:-release}") || exit 1
    exec_moqui "$bin" test-client "${server[@]}" "${OPT_REST[@]}"
}

# The app gate (docs/tools/Gate.md): scripts/gate/gate.py with the moqui binary. Paths are the caller's.
task_gate() {
    parse_run_opts test "$@"
    command -v python3 >/dev/null || die 'the gate needs python3'
    local -a args
    local arg bin
    args=()
    while [ ${#OPT_REST[@]} -gt 0 ]; do
        arg=${OPT_REST[0]}
        OPT_REST=("${OPT_REST[@]:1}")
        case $arg in
            --data | --out | --runtime | --chromium | --components)
                args+=("$arg")
                if [ ${#OPT_REST[@]} -gt 0 ]; then
                    args+=("$(abs_path "${OPT_REST[0]}")")
                    OPT_REST=("${OPT_REST[@]:1}")
                fi
                ;;
            -*) args+=("$arg") ;;
            *)
                if [ -e "$MOQ_CWD/$arg" ] || is_abs_path "$arg"; then
                    args+=("$(abs_path "$arg")")
                else
                    args+=("$arg")
                fi
                ;;
        esac
    done
    bin=$(moqui_binary "${OPT_PACKAGE:-release}") || exit 1
    exec_cmd python3 "$ROOT/scripts/gate/gate.py" --binary "$bin" "${args[@]}"
}

# As test-client: the client reads no conf, so -p N is the server at https://localhost:N.
task_test_load() {
    parse_run_opts test "$@"
    local bin prop
    local -a server
    server=()
    for prop in "${OPT_PROPS[@]}"; do
        case $prop in
            moqui_conf__webapp_list__webapp__WEBROOT__http_listen_enabled=false) die 'client -p needs a numeric HTTPS port' ;;
            moqui_conf__webapp_list__webapp__WEBROOT__http_port=*) server=(--server "https://localhost:${prop#moqui_conf__webapp_list__webapp__WEBROOT__http_port=}") ;;
        esac
    done
    # moq runs from the repo root: --out, the --compare files and a path target are the caller's, made absolute
    local -a args
    local arg comparing=''
    args=()
    while [ ${#OPT_REST[@]} -gt 0 ]; do
        arg=${OPT_REST[0]}
        OPT_REST=("${OPT_REST[@]:1}")
        case $arg in
            --out)
                args+=("$arg")
                if [ ${#OPT_REST[@]} -gt 0 ]; then
                    args+=("$(abs_path "${OPT_REST[0]}")")
                    OPT_REST=("${OPT_REST[@]:1}")
                fi
                comparing=''
                ;;
            --compare) args+=("$arg"); comparing=1 ;;
            --script | --server | --ssh | --param | --users | --ramp-up | --duration | --iterations | --rate | --scenario | \
                --label | --log-level | --timeout)
                args+=("$arg")
                if [ ${#OPT_REST[@]} -gt 0 ]; then
                    args+=("${OPT_REST[0]}")
                    OPT_REST=("${OPT_REST[@]:1}")
                fi
                comparing=''
                ;;
            -*) args+=("$arg"); comparing='' ;;
            *)
                if [ -n "$comparing" ] || [ -e "$MOQ_CWD/$arg" ] || is_abs_path "$arg"; then
                    args+=("$(abs_path "$arg")")
                else
                    args+=("$arg")
                fi
                ;;
        esac
    done
    bin=$(moqui_binary "${OPT_PACKAGE:-release}") || exit 1
    exec_moqui "$bin" test-load "${server[@]}" "${args[@]}"
}

# moqui autodoc with the caller's directory as the base: --out defaults to ./autodoc there, and the path options are
# made absolute from it, since moq runs the binary from ROOT.
task_autodoc() {
    local arg flag value has_out='' bin
    local -a args
    args=()
    OPT_PACKAGE=
    OPT_NOBUILD=
    while [ $# -gt 0 ]; do
        arg=$1
        case $arg in
            --lite) set_package lite ;;
            --debug) set_package debug ;;
            --release) set_package release ;;
            --enterprise) set_package enterprise ;;
            --nobuild) OPT_NOBUILD=1 ;;
            --)
                shift
                args+=("$@")
                break
                ;;
            --out | --templates | --project | --java | --out=* | --templates=* | --project=* | --java=*)
                if [ "$arg" = "${arg#*=}" ]; then
                    flag=$arg
                    [ $# -ge 2 ] && [ -n "$2" ] || die "$flag needs a directory"
                    value=$2
                    shift
                else
                    flag=${arg%%=*}
                    value=${arg#*=}
                    [ -n "$value" ] || die "$flag needs a directory"
                fi
                [ "$flag" != --out ] || has_out=1
                args+=("$flag" "$(abs_path "$value")")
                ;;
            *) args+=("$arg") ;;
        esac
        shift
    done
    [ -n "$has_out" ] || args+=(--out "$MOQ_CWD/autodoc")
    bin=$(moqui_binary "${OPT_PACKAGE:-release}") || exit 1
    exec_moqui "$bin" autodoc "${args[@]}"
}

# The suites of test-framework, test-apps and test-all: each runs whatever the last did, then a summary lists them
# and the task exits 1 when any failed. SUITE_RESULTS and SUITE_FAILED are the run's. Those tasks and accept build the
# vault's browser module first (ensure_vault_wasm), once for the moq runs they start.
# With SUITE_LOG_DIR set (release-test), each step's output is also written to logs/NN-<step>.log there, and a line
# per step to suites.tsv: name, passed/FAILED/skipped, exit, seconds, and the log (a skipped step's reason), which
# crates/moqui-release/src/test_report.rs reads.
suite() {
    local name=$1 status start log=''
    shift
    heading "== $name"
    start=$SECONDS
    if [ -n "${SUITE_LOG_DIR:-}" ] && ! dry_run; then
        SUITE_STEP=$((${SUITE_STEP:-0} + 1))
        log="$SUITE_LOG_DIR/logs/$(printf '%02d' "$SUITE_STEP")-$(suite_slug "$name").log"
        mkdir -p "$SUITE_LOG_DIR/logs"
        run_cmd "$@" 2>&1 | tee "$log"
        status=${PIPESTATUS[0]}
    else
        run_cmd "$@"
        status=$?
    fi
    local elapsed=$((SECONDS - start))
    if [ $status -eq 0 ]; then
        SUITE_RESULTS+=("passed  $name (${elapsed}s)")
        suite_record "$name" passed 0 "$elapsed" "$log"
    else
        SUITE_RESULTS+=("FAILED  $name (exit $status, ${elapsed}s)")
        SUITE_FAILED=1
        suite_record "$name" FAILED "$status" "$elapsed" "$log"
    fi
}

# suite_skip <name> <reason>: a step not run (a tool it needs is missing, or it was skipped), in the summary and
# suites.tsv; it does not fail the run.
suite_skip() {
    heading "== $1"
    info "not run: $2"
    SUITE_RESULTS+=("skipped $1 ($2)")
    suite_record "$1" skipped - 0 "$2"
}

# suite_record <name> <status> <exit> <seconds> <log or reason>: a line of SUITE_LOG_DIR/suites.tsv, when it is set.
suite_record() {
    [ -n "${SUITE_LOG_DIR:-}" ] && ! dry_run || return 0
    mkdir -p "$SUITE_LOG_DIR"
    printf '%s\t%s\t%s\t%s\t%s\n' "$1" "$2" "$3" "$4" "${5//$'\t'/ }" >>"$SUITE_LOG_DIR/suites.tsv"
}

# suite_slug <name>: a step's directory name: lowercase, each run of other characters one dash (slug in
# crates/moqui-release/src/test_report.rs makes the same).
suite_slug() {
    printf '%s' "$1" | tr 'A-Z' 'a-z' | tr -cs 'a-z0-9' '-' | sed 's/^-//; s/-$//'
}

# suite_report_args <step name> [client]: with SUITE_LOG_DIR set, the step's --junit directory, and for test-client its
# --out too (where the security proofs write proofs.json), into SUITE_REPORT_ARGS; empty otherwise.
suite_report_args() {
    SUITE_REPORT_ARGS=()
    [ -n "${SUITE_LOG_DIR:-}" ] || return 0
    local slug
    slug=$(suite_slug "$1")
    SUITE_REPORT_ARGS=(--junit "$SUITE_LOG_DIR/junit/$slug")
    [ "${2:-}" != client ] || SUITE_REPORT_ARGS+=(--out "$SUITE_LOG_DIR/out/$slug")
}

# suite_summary <title>: the list of the suites run, and the exit status.
suite_summary() {
    local elapsed file
    printf '\n'
    heading "$1"
    printf '  %s\n' "${SUITE_RESULTS[@]}"
    if [ -n "${SUITE_START:-}" ]; then
        elapsed=$((SECONDS - SUITE_START))
        printf '  Wall time %ss\n' "$elapsed"
        if ! dry_run && [ -z "${SUITE_LOG_DIR:-}" ]; then
            # Successful runs remove the worker logs. Keep just the last summary for this task.
            file="$ROOT/target/$1-times.txt"
            if ! { mkdir -p "$ROOT/target" && printf '%s\n' "${SUITE_RESULTS[@]}" "Wall time ${elapsed}s" >"$file"; }; then
                warn "could not save the timing summary to $file"
            fi
        fi
    fi
    return $SUITE_FAILED
}

# The speed file of the test budgets (moqui_lib::test_budget): the last baseline's, which every test run of these tasks
# reads. test-framework and test-all write it first (speed_baseline); test-apps reads the last one.
export MOQUI_TEST_SPEED_FILE="$ROOT/target/test-speed.json"

# The test that measures this machine's speed for the test budgets, alone: moqui-host's ignored baseline test.
# Select the workspace even for this one target. A package selection gives the host a different
# set of dependency features and builds a second copy of the it binary and its dependencies.
WORKSPACE_TEST=(cargo test --workspace --no-fail-fast)
BASELINE_ARGS=(--test it baseline:: -- --ignored --test-threads=1 --nocapture)

# speed_baseline: the first step of test-framework and test-all, run before anything else loads the machine; with
# MOQUI_TEST_SPEED set (a CI runner's pinned factor) it is skipped.
speed_baseline() {
    if [ -n "${MOQUI_TEST_SPEED:-}" ]; then
        suite_skip "speed baseline" "MOQUI_TEST_SPEED is $MOQUI_TEST_SPEED"
        return 0
    fi
    suite "speed baseline" "${WORKSPACE_TEST[@]}" "${BASELINE_ARGS[@]}"
}

task_test_baseline() {
    local record=''
    while [ $# -gt 0 ]; do
        case $1 in
            --record) record=1 ;;
            *) die "unknown option $1 (test-baseline takes --record)" ;;
        esac
        shift
    done
    need_cargo
    if [ -n "$record" ]; then
        MOQUI_TEST_BASELINE_RECORD=1 run_cmd "${WORKSPACE_TEST[@]}" "${BASELINE_ARGS[@]}"
    else
        run_cmd "${WORKSPACE_TEST[@]}" "${BASELINE_ARGS[@]}"
    fi
}

# The workers of moqui test in test-framework, test-apps and test-all: MOQ_TEST_WORKERS, 4 by default.
TEST_WORKERS=${MOQ_TEST_WORKERS:-4}

# parse_suite_opts <task> <args...>: the package options and --nobuild into SUITE_MOQ_OPTS.
parse_suite_opts() {
    SUITE_START=$SECONDS
    # Every invocation owns its seed databases. Child processes share them, even across
    # the two halves of test-all. Concurrent suites never remove one another's snapshots.
    if ! dry_run; then
        mkdir -p "$ROOT/target" || die "cannot create target/"
        SUITE_DB_DIR=$(mktemp -d "$ROOT/target/test-db.XXXXXXXX") || die "cannot create a test database directory"
        trap 'rm -rf -- "$SUITE_DB_DIR"' EXIT
        MOQUI_TEST_TEMPLATE_DIR=$(win_path "$SUITE_DB_DIR/template") || die "cannot resolve the test template directory"
        export MOQUI_TEST_TEMPLATE_DIR
        SUITE_SNAPSHOTS=$(win_path "$SUITE_DB_DIR/snapshots") || die "cannot resolve the snapshot directory"
    fi
    SINGLE_BUILD=
    local task=$1 arg
    shift
    SUITE_MOQ_OPTS=()
    SUITE_RESULTS=()
    SUITE_FAILED=0
    while [ $# -gt 0 ]; do
        arg=$1
        case $arg in
            --lite | --debug | --release | --enterprise | --nobuild) SUITE_MOQ_OPTS+=("$arg") ;;
            --single-build)
                case $task in
                    test-framework | test-apps | test-all) SINGLE_BUILD=1 ;;
                    *) die "unknown option $arg (./moq help $task)" ;;
                esac
                ;;
            *) die "unknown option $arg (./moq help $task)" ;;
        esac
        shift
    done
    if [ -n "$SINGLE_BUILD" ]; then
        [ ${#SUITE_MOQ_OPTS[@]} -eq 0 ] || die "--single-build takes no package option or --nobuild"
        [ -z "$(app_crate_dirs)" ] || die "Rust components need the generated application crate, drop --single-build"
    elif [ "$task" != release-test ] && [ ${#SUITE_MOQ_OPTS[@]} -eq 0 ] && [ -z "$(app_crate_dirs)" ]; then
        # Application-only checkouts may already have a release server. Keep using it until
        # test-framework has built the shared server, or when another build replaced it.
        if [ "$task" != test-apps ] || has_test_server || [ ! -x "$(binary_path release)" ]; then
            SINGLE_BUILD=1
        fi
    fi
    if [ -n "$SINGLE_BUILD" ]; then
        # Cargo builds both moqui and the CPU ML helper for the workspace integration tests.
        # Keep the test assertions and the dev dependency cache, optimizing the workspace too
        # so the server can run the specs within their budgets.
        WORKSPACE_TEST=(env CARGO_PROFILE_TEST_OPT_LEVEL=1 CARGO_PROFILE_TEST_DEBUG=line-tables-only "${WORKSPACE_TEST[@]}")
        SUITE_MOQ_OPTS=(--debug)
        return
    fi
    # Outside the shared build, pin the package across steps: release, which the first step
    # builds, or with --nobuild the newer binary as the suite starts. Each step's own choice would be the newer binary
    # when it runs, and the suite's cargo test writes target/debug/moqui, so the specs after it ran on the unoptimized
    # debug binary, twice as slow, and failed their time budgets.
    local opt nobuild='' package=''
    for opt in ${SUITE_MOQ_OPTS[@]+"${SUITE_MOQ_OPTS[@]}"}; do
        case $opt in
            --nobuild) nobuild=1 ;;
            *) package=$opt ;;
        esac
    done
    if [ -z "$package" ]; then
        package=--release
        if [ -n "$nobuild" ]; then
            local release debug
            release=$(binary_path release)
            debug=$(binary_path debug)
            if [ -x "$debug" ] && { [ ! -x "$release" ] || [ "$debug" -nt "$release" ]; }; then
                package=--debug
            fi
        fi
        SUITE_MOQ_OPTS=("$package" ${SUITE_MOQ_OPTS[@]+"${SUITE_MOQ_OPTS[@]}"})
    fi
}

# Cargo replaces target/debug/moqui when switching profiles. A hard link identifies the
# optimized test server even when Cargo switches back to an older cached executable.
has_test_server() {
    local server
    server=$(binary_path debug)
    [ -x "$server" ] && [ "$server" -ef "$server.test" ]
}

build_test_server() {
    need_cargo
    ensure_pg_archive
    suite "workspace build" "${WORKSPACE_TEST[@]}" --no-run "$@"
    # A failed build may have left an older server. No suite can use that safely.
    [ "$SUITE_FAILED" -eq 0 ] || return 1
    dry_run && return 0
    local server
    server=$(binary_path debug)
    [ -x "$server" ] || die "workspace tests did not build $server"
    has_test_server || ln -f "$server" "$server.test" || warn "cannot mark $server for reuse by test-apps"
}

# The framework's suites: cargo test, the tests of this script, and the specs, client specs and security proofs of
# components/base and components/dev.
framework_suites() {
    export MOQUI_SHARED_RUNTIME=off
    if [ -n "$SINGLE_BUILD" ]; then
        build_test_server || return 1
    else
        need_cargo
    fi
    speed_baseline
    local cpus
    cpus=$(nproc 2>/dev/null || sysctl -n hw.logicalcpu 2>/dev/null || echo 1)
    if parallel_framework "$cpus"; then
        framework_parallel "$cpus"
    else
        suite "cargo test --workspace" "${WORKSPACE_TEST[@]}"
        suite "scripts/moq-test.sh" bash scripts/moq-test.sh
        framework_specs
    fi
    # Individual test failures are tracked in SUITE_FAILED. Only a missing build blocks test-all's apps.
    return 0
}

# The Rust tests write the debug binary. Keep debug runs, dry runs and the numbered release
# report serial. On small machines leave the CPUs and memory to one set of databases at a time.
parallel_framework() {
    ! dry_run && [ -z "${SUITE_LOG_DIR:-}" ] || return 1
    [ -n "$SINGLE_BUILD" ] || [ "$(suite_package)" != debug ] || return 1
    case ${MOQ_TEST_PARALLEL:-auto} in
        0) return 1 ;;
        1) return 0 ;;
    esac
    [ "$1" -ge 8 ]
}

# Run both sides in the foreground so Ctrl-C reaches both. The pipe just lets bash run both
# groups at once and wait for both. Keep their output together and merge the summaries in order.
framework_parallel() {
    local dir line result
    mkdir -p "$ROOT/target" || die "cannot create target/"
    dir=$(mktemp -d "$ROOT/target/framework.XXXXXXXX") || die "cannot create a directory for the framework logs"
    info "Running workspace and component tests in parallel (output in $dir/specs.log)"
    (
        SUITE_RESULTS=()
        SUITE_FAILED=0
        # When the server is already built, overlap its database workers with the shell
        # checks first. Running Rust's own server tests at the same time can exhaust spec budgets.
        if [ -n "$SINGLE_BUILD" ]; then suite "scripts/moq-test.sh" bash scripts/moq-test.sh >&3 2>&1; fi
        suite "cargo test --workspace" "${WORKSPACE_TEST[@]}" >&3 2>&1
        printf '%s\n' "${SUITE_RESULTS[@]}" >"$dir/cargo"
        exit "$SUITE_FAILED"
    ) | (
        SUITE_RESULTS=()
        SUITE_FAILED=0
        {
            if [ -z "$SINGLE_BUILD" ]; then suite "scripts/moq-test.sh" bash scripts/moq-test.sh; fi
            # Each worker boots its own PostgreSQL and script runtimes. On eight CPUs or fewer leave
            # room for the other branch. The subshell keeps this default local to the framework specs.
            if [ "$1" -le 8 ] && [ -z "${MOQ_TEST_WORKERS:-}" ]; then TEST_WORKERS=2; fi
            framework_specs
        } </dev/null >"$dir/specs.log" 2>&1
        printf '%s\n' "${SUITE_RESULTS[@]}" >"$dir/specs"
        exit "$SUITE_FAILED"
    ) || SUITE_FAILED=1  # moq sets pipefail, so either branch can fail the run
    cat "$dir/specs.log" || SUITE_FAILED=1
    for line in cargo specs; do
        if [ ! -s "$dir/$line" ]; then
            SUITE_RESULTS+=("FAILED  $line ended without a summary")
            SUITE_FAILED=1
            continue
        fi
        while IFS= read -r result; do SUITE_RESULTS+=("$result"); done <"$dir/$line"
    done
    rm -f "$dir/cargo" "$dir/specs" "$dir/specs.log"
    rmdir "$dir"
} 3>&1

framework_specs() {
    local name step
    # Only the component commands use these snapshots. Cargo's CLI tests have their own runtimes.
    local -x MOQUI_TEST_SNAPSHOT_DIR=${SUITE_SNAPSHOTS:-}
    local -a server client proofs
    server=()
    client=()
    proofs=()
    while IFS= read -r name; do
        [ "$name" = demo ] || server+=("$name")
    done < <(spec_components test "$BASE_SET" "$DEV_SET")
    while IFS= read -r name; do
        client+=("$name")
    done < <(served_components test/client "$BASE_SET" "$DEV_SET")
    while IFS= read -r name; do
        proofs+=("$name")
    done < <(served_components test/proofs "$BASE_SET" "$DEV_SET")
    if [ ${#server[@]} -gt 0 ]; then
        step="moqui test (framework)"
        suite_report_args "$step"
        suite "$step" "$MOQ" test "${SUITE_MOQ_OPTS[@]}" ${SINGLE_BUILD:+--nobuild} -- "${server[@]}" --workers "$TEST_WORKERS" \
            ${SUITE_REPORT_ARGS[@]+"${SUITE_REPORT_ARGS[@]}"}
    fi
    # Run the served suites first so their database and Chromium startups overlap less with
    # the host integration tests, which start many servers in parallel later in the workspace run.
    if [ ${#proofs[@]} -gt 0 ]; then
        step="moqui test-client --serve --proofs (framework)"
        suite_report_args "$step" client
        suite "$step" "$MOQ" test-client "${SUITE_MOQ_OPTS[@]}" --nobuild -- --serve --proofs "${proofs[@]}" \
            ${SUITE_REPORT_ARGS[@]+"${SUITE_REPORT_ARGS[@]}"}
    fi
    if [ ${#client[@]} -gt 0 ]; then
        step="moqui test-client --serve (framework)"
        suite_report_args "$step" client
        suite "$step" "$MOQ" test-client "${SUITE_MOQ_OPTS[@]}" --nobuild -- --serve "${client[@]}" \
            ${SUITE_REPORT_ARGS[@]+"${SUITE_REPORT_ARGS[@]}"}
    fi
    # SSH off as on a demo server: the demo component turns it off, and the dev conf sets only its host
    step="moqui test demo"
    suite_report_args "$step"
    suite "$step" "$MOQ" test "${SUITE_MOQ_OPTS[@]}" --nobuild -D demo_disabled=false demo \
        ${SUITE_REPORT_ARGS[@]+"${SUITE_REPORT_ARGS[@]}"}
    # The offline specs open no server.
    step="moqui test-client webroot --offline"
    suite_report_args "$step" client
    suite "$step" "$MOQ" test-client "${SUITE_MOQ_OPTS[@]}" --nobuild -- webroot --offline \
        ${SUITE_REPORT_ARGS[@]+"${SUITE_REPORT_ARGS[@]}"}
    step="moqui test-client runtime/$DEV_SET/dev-aide --offline"
    suite_report_args "$step" client
    suite "$step" "$MOQ" test-client "${SUITE_MOQ_OPTS[@]}" --nobuild -- "runtime/$DEV_SET/dev-aide" --offline \
        ${SUITE_REPORT_ARGS[@]+"${SUITE_REPORT_ARGS[@]}"}
}

# The applications' suites: the specs, client specs and security proofs of the components under
# runtime/components/addon. The binary is built only when it is missing.
apps_suites() {
    local name step
    local -x MOQUI_TEST_SNAPSHOT_DIR=${SUITE_SNAPSHOTS:-}
    local -a server client offline proofs
    server=()
    client=()
    offline=()
    proofs=()
    while IFS= read -r name; do
        server+=("$name")
    done < <(spec_components test "$ADDON_SET" "$TEST_SET")
    while IFS= read -r name; do
        client+=("$name")
    done < <(served_components test/client "$ADDON_SET" "$TEST_SET")
    while IFS= read -r name; do
        offline+=("$name")
    done < <(offline_components test/client "$ADDON_SET" "$TEST_SET")
    while IFS= read -r name; do
        proofs+=("$name")
    done < <(served_components test/proofs "$ADDON_SET" "$TEST_SET")
    if [ ${#server[@]} -eq 0 ] && [ ${#client[@]} -eq 0 ] && [ ${#offline[@]} -eq 0 ] && [ ${#proofs[@]} -eq 0 ]; then
        info "No application component under runtime/components/addon has specs."
        return 0
    fi
    # On a clean checkout request just the integration targets that produce the server
    # and helper. This uses the same workspace features and runs no Rust tests.
    if [ "${1:-}" = standalone ] && [ -n "$SINGLE_BUILD" ] && ! has_test_server; then
        build_test_server --test cli --test serve_mode || return 1
    fi
    if [ ${#server[@]} -gt 0 ]; then
        step="moqui test (apps)"
        suite_report_args "$step"
        suite "$step" "$MOQ" test "${SUITE_MOQ_OPTS[@]}" --nobuild -- "${server[@]}" --workers "$TEST_WORKERS" \
            ${SUITE_REPORT_ARGS[@]+"${SUITE_REPORT_ARGS[@]}"}
    fi
    if [ ${#client[@]} -gt 0 ]; then
        step="moqui test-client --serve (apps)"
        suite_report_args "$step" client
        suite "$step" "$MOQ" test-client "${SUITE_MOQ_OPTS[@]}" --nobuild -- --serve "${client[@]}" \
            ${SUITE_REPORT_ARGS[@]+"${SUITE_REPORT_ARGS[@]}"}
    fi
    if [ ${#proofs[@]} -gt 0 ]; then
        step="moqui test-client --serve --proofs (apps)"
        suite_report_args "$step" client
        suite "$step" "$MOQ" test-client "${SUITE_MOQ_OPTS[@]}" --nobuild -- --serve --proofs "${proofs[@]}" \
            ${SUITE_REPORT_ARGS[@]+"${SUITE_REPORT_ARGS[@]}"}
    fi
    if [ ${#offline[@]} -gt 0 ]; then
        step="moqui test-client --offline (apps)"
        suite_report_args "$step" client
        suite "$step" "$MOQ" test-client "${SUITE_MOQ_OPTS[@]}" --nobuild -- --offline "${offline[@]}" \
            ${SUITE_REPORT_ARGS[@]+"${SUITE_REPORT_ARGS[@]}"}
    fi
}

task_test_framework() {
    parse_suite_opts test-framework "$@"
    release_stale_shm
    ensure_js
    ensure_vault_wasm
    framework_suites
    suite_summary test-framework
}

task_test_apps() {
    parse_suite_opts test-apps "$@"
    release_stale_shm
    ensure_js
    ensure_vault_wasm
    apps_suites standalone
    suite_summary test-apps
}

# parse_accept_opts <task> <args...>: the components into ACCEPT_NAMES, --spec into ACCEPT_SPECS, --junit (a dated
# directory under it) into ACCEPT_JUNIT, and the package options and --nobuild into SUITE_MOQ_OPTS.
parse_accept_opts() {
    local task=$1 arg
    shift
    ACCEPT_NAMES=()
    ACCEPT_SPECS=
    ACCEPT_JUNIT=
    SUITE_MOQ_OPTS=()
    SUITE_RESULTS=()
    SUITE_FAILED=0
    while [ $# -gt 0 ]; do
        arg=$1
        case $arg in
            --lite | --debug | --release | --enterprise | --nobuild) SUITE_MOQ_OPTS+=("$arg") ;;
            --spec)
                [ $# -ge 2 ] && [ "$task" = accept ] || die "$task: --spec needs a name (accept only)"
                ACCEPT_SPECS=$2
                shift
                ;;
            --junit)
                [ $# -ge 2 ] || die "--junit needs a directory"
                ACCEPT_JUNIT="$(abs_path "$2")/$(date +%Y%m%d-%H%M%S)"
                shift
                ;;
            -*) die "unknown option $arg ($task takes --spec, --junit, a package option and --nobuild)" ;;
            *)
                [ "$task" = accept ] || die "unknown argument $arg (accept-all runs every component)"
                ACCEPT_NAMES+=("$arg")
                ;;
        esac
        shift
    done
}

# in_names <name>: whether ACCEPT_NAMES is empty or holds the name.
in_names() {
    local name
    [ ${#ACCEPT_NAMES[@]} -gt 0 ] || return 0
    for name in "${ACCEPT_NAMES[@]}"; do
        [ "$name" != "$1" ] || return 0
    done
    return 1
}

# has_spec_file <tree> <component>: whether the component's <tree> holds one of the ACCEPT_SPECS files.
has_spec_file() {
    local tree=$1 name=$2 d spec
    local set
    for set in "${COMPONENT_SETS[@]}"; do for d in "$RUNTIME_DIR/$set"/*/; do
        [ -f "${d}component.xml" ] && [ "$(component_name_of "${d%/}")" = "$name" ] || continue
        for spec in ${ACCEPT_SPECS//,/ }; do
            if [ "$tree" = test/acceptance ]; then
                [ -z "$(find "${d}$tree" -path "${d}$tree/client" -prune -o -name "$spec.spec.js" -print -quit)" ] || return 0
            else
                [ -z "$(find "${d}$tree" -name "$spec.spec.js" -print -quit 2>/dev/null)" ] || return 0
            fi
        done
    done; done
    return 1
}

# spec_is_offline <file>: whether the spec's own spec({ ... }) call sets server: false (comment lines left out)
spec_is_offline() {
    perl -e 'local $/; my $s = <> // ""; $s =~ s{^\s*//.*$}{}mg; exit($s =~ /\bspec\(\s*\{[^{}]*?\bserver\s*:\s*false\b/s ? 0 : 1)' "$1"
}

# named_specs_offline <name>: whether every spec of ACCEPT_SPECS in the component's test/acceptance/client is an offline
# one (server: false), so a suite that declares a server runs them with --offline (its --serve run skips them).
named_specs_offline() {
    local name=$1 d spec file set found=0
    for set in "${COMPONENT_SETS[@]}"; do for d in "$RUNTIME_DIR/$set"/*/; do
        [ -f "${d}component.xml" ] && [ "$(component_name_of "${d%/}")" = "$name" ] || continue
        for spec in ${ACCEPT_SPECS//,/ }; do
            file=$(find "${d}test/acceptance/client" -name "$spec.spec.js" -print -quit 2>/dev/null)
            [ -n "$file" ] || continue
            spec_is_offline "$file" || return 1
            found=1
        done
    done; done
    [ "$found" = 1 ]
}

# Refuses a component of ACCEPT_NAMES (all when empty) that still has its acceptance suite in a top-level acceptance/,
# which moved to test/acceptance/ (plans/archive/Components-Dir.md), so its specs are not left out without a word.
refuse_stale_acceptance() {
    local set d
    for set in "${COMPONENT_SETS[@]}"; do for d in "$RUNTIME_DIR/$set"/*/; do
        [ -d "${d}acceptance" ] && [ -f "${d}component.xml" ] || continue
        in_names "$(component_name_of "${d%/}")" || continue
        die "the acceptance suite is in test/acceptance/ now; move acceptance/ there (git mv acceptance test/acceptance) in $(rel "${d%/}")"
    done; done
}

# The acceptance suites of the components of ACCEPT_NAMES (all when empty).
accept_suites() {
    local name step
    local -a server client offline spec junit demo
    refuse_stale_acceptance
    server=()
    client=()
    offline=()
    spec=()
    junit=()
    demo=()
    [ -z "$ACCEPT_SPECS" ] || spec=(--spec "$ACCEPT_SPECS")
    [ -z "$ACCEPT_JUNIT" ] || junit=(--junit "$ACCEPT_JUNIT")
    while IFS= read -r name; do
        in_names "$name" || continue
        [ -z "$ACCEPT_SPECS" ] || has_spec_file test/acceptance "$name" || continue
        server+=("$name")
        [ "$name" != demo ] || demo=(-D demo_disabled=false)
    done < <(spec_components test/acceptance "${COMPONENT_SETS[@]}")
    while IFS= read -r name; do
        in_names "$name" || continue
        [ -z "$ACCEPT_SPECS" ] || has_spec_file test/acceptance/client "$name" || continue
        if [ -n "$ACCEPT_SPECS" ] && named_specs_offline "$name"; then offline+=("$name"); continue; fi
        client+=("$name")
    done < <(served_components test/acceptance/client "${COMPONENT_SETS[@]}")
    while IFS= read -r name; do
        in_names "$name" || continue
        [ -z "$ACCEPT_SPECS" ] || has_spec_file test/acceptance/client "$name" || continue
        offline+=("$name")
    done < <(offline_components test/acceptance/client "${COMPONENT_SETS[@]}")
    if [ ${#server[@]} -eq 0 ] && [ ${#client[@]} -eq 0 ] && [ ${#offline[@]} -eq 0 ]; then
        info "No acceptance specs${ACCEPT_SPECS:+ named $ACCEPT_SPECS} in ${ACCEPT_NAMES[*]:-any component}."
        return 0
    fi
    # with SUITE_LOG_DIR and no --junit, each step's own directories (suite_report_args)
    if [ ${#server[@]} -gt 0 ]; then
        step="moqui test --acceptance"
        suite_report_args "$step"
        [ -n "$ACCEPT_JUNIT" ] || junit=(${SUITE_REPORT_ARGS[@]+"${SUITE_REPORT_ARGS[@]}"})
        suite "$step" "$MOQ" test "${SUITE_MOQ_OPTS[@]}" "${demo[@]}" -- "${server[@]}" --acceptance \
            "${spec[@]}" "${junit[@]}"
    fi
    if [ ${#client[@]} -gt 0 ]; then
        step="moqui test-client --serve --acceptance"
        suite_report_args "$step" client
        [ -n "$ACCEPT_JUNIT" ] || junit=(${SUITE_REPORT_ARGS[@]+"${SUITE_REPORT_ARGS[@]}"})
        suite "$step" "$MOQ" test-client "${SUITE_MOQ_OPTS[@]}" --nobuild -- --serve \
            --acceptance "${client[@]}" "${spec[@]}" "${junit[@]}"
    fi
    if [ ${#offline[@]} -gt 0 ]; then
        step="moqui test-client --offline --acceptance"
        suite_report_args "$step" client
        [ -n "$ACCEPT_JUNIT" ] || junit=(${SUITE_REPORT_ARGS[@]+"${SUITE_REPORT_ARGS[@]}"})
        suite "$step" "$MOQ" test-client "${SUITE_MOQ_OPTS[@]}" --nobuild -- --offline \
            --acceptance "${offline[@]}" "${spec[@]}" "${junit[@]}"
    fi
}

task_accept() {
    parse_accept_opts accept "$@"
    release_stale_shm
    ensure_js
    ensure_vault_wasm
    accept_suites
    suite_summary accept
}

task_accept_all() {
    parse_accept_opts accept-all "$@"
    release_stale_shm
    ensure_js
    ensure_vault_wasm
    accept_suites
    accept_cargo_suites
    suite_summary accept-all
}

# The package of the suites' package option (SUITE_MOQ_OPTS): release unless --lite, --debug or --enterprise.
suite_package() {
    local opt package=release
    for opt in ${SUITE_MOQ_OPTS[@]+"${SUITE_MOQ_OPTS[@]}"}; do
        case $opt in --lite) package=lite ;; --debug) package=debug ;; --enterprise) package=enterprise ;; esac
    done
    printf '%s\n' "$package"
}

# The Rust acceptance tests of accept-all (and release-test): the opt-in and ignored tests.
accept_cargo_suites() {
    need_cargo
    suite "opt-in host tests" cargo test --no-fail-fast -p moqui-host --test gate3 --test client_browser --test tui_screens
    suite "gate3_browser" cargo test --no-fail-fast -p moqui-host --test gate3_browser
    suite "cargo test-slow" cargo test-slow
    suite "moqui cli ignored tests" cargo test --no-fail-fast -p moqui --test cli -- --ignored
    # the import evidence of plans/archive/Data-Model-Review.md §9 (steps 3 to 9): each says what it lacks and passes without its
    # Java checkout, Java source or prior release
    # with the binary the suites above built (MOQUI_TEST_BINARY), which the tests check against this checkout
    suite "the import evidence" env MOQUI_TEST_BINARY="$(binary_path "$(suite_package)")" \
        cargo test --no-fail-fast -p moqui-host --test it -- --ignored --nocapture --test-threads=1 clean_import_restart import_evidence::
    # the voice agent on local: with the real speech models (plans/archive/Machine-Learning.md M6), and the assistant's
    # name heard through them (docs/ai/Assist.md); each skips without the models. A process each: the engine is
    # registered once a process. The engine runs in the workspace's helper binary (plans/archive/ML-Helper.md H-4),
    # built first.
    suite "the ML helper for the voice agent" cargo build -p moqui-ml-helper
    suite "the voice agent on local:" cargo test --no-fail-fast -p moqui-host --lib -- --ignored --nocapture --exact \
        rtc::agent::tests::acceptance_the_voice_agent_on_local_with_the_qwen3_models
    suite "the assistant's name through local speech" cargo test --no-fail-fast -p moqui-host --lib -- --ignored --nocapture --exact \
        rtc::agent::tests::acceptance_the_name_wakes_through_the_local_speech_models
    if [ -n "${MOQUI_TEST_MYSQL:-}" ]; then
        suite "mysql driver network bounds" cargo test --no-fail-fast -p moqui-drivers --features mysql --lib -- --ignored mysql::
    fi
}

# macOS allows 32 SysV shared memory segments (kern.sysv.shmmni). Each Postgres takes one 56-byte interlock segment
# and removes it when it stops, but one killed between creating and attaching it leaves the segment for good, and
# enough of those stop every later cluster from starting ("could not create shared memory segment"). Free this user's
# 56-byte segments that nothing has attached and whose creator is gone. A running postmaster keeps its own attached.
release_stale_shm() {
    [ "$(uname -s)" = Darwin ] && command -v ipcs >/dev/null 2>&1 || return 0
    local me id owner nattch size cpid freed=0
    me=$(id -un)
    # m ID KEY MODE OWNER GROUP CREATOR CGROUP NATTCH SEGSZ CPID LPID ATIME DTIME CTIME
    while read -r _ id _ _ owner _ _ _ nattch size cpid _; do
        [ "$owner" = "$me" ] && [ "$nattch" = 0 ] && [ "$size" = 56 ] || continue
        case $cpid in '' | *[!0-9]*) continue ;; esac
        ! kill -0 "$cpid" 2>/dev/null || continue
        if dry_run; then show_cmd ipcrm -m "$id"; elif ipcrm -m "$id" 2>/dev/null; then freed=$((freed + 1)); fi
    done < <(ipcs -m -a 2>/dev/null | grep '^m ')
    [ "$freed" -eq 0 ] || info "Freed $freed stale shared memory segments left by Postgres processes that are gone" >&2
}

# Every regression suite: the framework's, then the applications'.
task_test_all() {
    parse_suite_opts test-all "$@"
    release_stale_shm
    ensure_js
    ensure_vault_wasm
    framework_suites && apps_suites
    suite_summary test-all
}

# This machine's own IPv4 address that is not loopback, for test-limits: the one of the default route's interface, else
# the first there is. Fails when there is none.
own_address() {
    local found=
    if [ "$(uname -s)" = Darwin ]; then
        found=$(ipconfig getifaddr "$(route -n get default 2>/dev/null | sed -n 's/^ *interface: //p')" 2>/dev/null)
        [ -n "$found" ] || found=$(ifconfig 2>/dev/null | awk '$1 == "inet" && $2 !~ /^127\./ { print $2; exit }')
    else
        # the source address of a route out, which sends nothing; a container's image may have hostname alone
        found=$(ip -4 route get 192.0.2.1 2>/dev/null | sed -n 's/.* src \([0-9.]*\).*/\1/p' | head -n 1)
        [ -n "$found" ] || found=$(hostname -I 2>/dev/null | tr ' ' '\n' | awk '/^[0-9.]+$/ && !/^127\./ { print; exit }')
    fi
    [ -n "$found" ] && printf '%s\n' "$found"
}

# The address test-limits serves on in a network namespace of its own, on that namespace's loopback interface but not a
# loopback address, so web protection counts its clients and nothing outside the namespace reaches it.
LIMITS_PRIVATE_ADDRESS=10.99.0.1
LIMITS_PRIVATE_SETUP="ip link set lo up && ip addr add $LIMITS_PRIVATE_ADDRESS/32 dev lo"

# The unshare command for that namespace into LIMITS_UNSHARE; fails where it is not permitted (or not Linux). The user
# stays who they are in it, as Postgres refuses to run as root, and keeps the capability to set the address.
limits_namespace() {
    [ "$(uname -s)" = Linux ] && command -v unshare >/dev/null 2>&1 && command -v ip >/dev/null 2>&1 || return 1
    LIMITS_UNSHARE=(unshare --user --map-current-user --keep-caps --net)
    "${LIMITS_UNSHARE[@]}" sh -c "$LIMITS_PRIVATE_SETUP" >/dev/null 2>&1
}

# The limits on one client from outside (docs/Build-Test.md, The limits on one client): picks the address, and
# scripts/test-limits.sh does the rest.
task_test_limits() {
    local bin address
    local -a report opts
    report=()
    opts=()
    while [ $# -gt 0 ]; do
        case $1 in
            --lite | --debug | --release | --nobuild) opts+=("$1") ;;
            --junit | --out)
                [ $# -ge 2 ] || die "$1 needs a directory"
                report+=("$1" "$(abs_path "$2")")
                shift
                ;;
            *) die "unknown argument $1 (test-limits takes --junit, --out, --lite, --debug, --release and --nobuild)" ;;
        esac
        shift
    done
    ! moq_on_windows || die "test-limits runs on Linux and macOS"
    parse_run_opts test ${opts[@]+"${opts[@]}"}
    # found before a build, which takes minutes
    if ! limits_namespace; then
        LIMITS_UNSHARE=()
        address=$(own_address) || die "test-limits needs an IPv4 address of this machine that is not loopback, and there is none (IPv6 is not used): connect it to a network"
    fi
    release_stale_shm
    ensure_js
    bin=$(moqui_binary "${OPT_PACKAGE:-release}") || exit 1
    if [ ${#LIMITS_UNSHARE[@]} -gt 0 ]; then
        info "The test server runs in a network namespace of its own: nothing else reaches it."
        # shellcheck disable=SC2016 # the inner shell expands "$@"
        exec_cmd "${LIMITS_UNSHARE[@]}" sh -c "$LIMITS_PRIVATE_SETUP && exec \"\$@\"" sh \
            bash scripts/test-limits.sh "$bin" "$LIMITS_PRIVATE_ADDRESS" ${report[@]+"${report[@]}"}
    fi
    # in place of this process, so that a signal to it reaches the script, which stops the server
    info "The test server listens at $address, which other machines may reach, and closes every connection that does not come from that address."
    exec_cmd bash scripts/test-limits.sh "$bin" "$address" ${report[@]+"${report[@]}"}
}

# The client crates test-clients runs, in its order: name|directory. moqui-client is a workspace member; the others are
# workspaces of their own (Tauri and CEF stay out of the server builds), which cargo test --workspace does not reach.
CLIENT_CRATES='client|crates/moqui-client
tauri|crates/moqui-client-tauri
mobile|crates/moqui-mobile
desktop|crates/moqui-desktop'

# client_crate_named <name> <directory>: whether CLIENT_NAMES is empty or names the crate, by its short name or its
# crate's.
client_crate_named() {
    local name
    [ ${#CLIENT_NAMES[@]} -gt 0 ] || return 0
    for name in "${CLIENT_NAMES[@]}"; do
        [ "$name" != "$1" ] && [ "$name" != "${2##*/}" ] || return 0
    done
    return 1
}

# The app crates whose Cargo.lock is committed (SEC-CLI-104): the mobile app and the Tauri glue. The desktop app's is
# not, as it links the generated target/moqui-app, which differs from one checkout to the next.
LOCKED_APPS="crates/moqui-client-tauri crates/moqui-mobile"

# Whether the app crate in $1 (a path under the root) keeps a committed lock.
locked_app() {
    case " $LOCKED_APPS " in *" $1 "*) return 0 ;; esac
    return 1
}

# The lock of the app crate in $1 (a path under the root), before a build: a committed one as it is, seeded from the
# repository's only when it is missing (./moq update-app-locks brings the repository's versions in); the desktop app's
# copied from the repository's whenever that is newer, so the crates it shares are the reviewed versions.
seed_app_lock() {
    local dir=$1
    if locked_app "$dir"; then
        [ -f "$ROOT/$dir/Cargo.lock" ] || run_cmd cp "$ROOT/Cargo.lock" "$ROOT/$dir/Cargo.lock" \
            || die "could not copy Cargo.lock to $dir"
        return 0
    fi
    if [ ! -f "$ROOT/$dir/Cargo.lock" ] || [ "$ROOT/Cargo.lock" -nt "$ROOT/$dir/Cargo.lock" ]; then
        run_cmd cp "$ROOT/Cargo.lock" "$ROOT/$dir/Cargo.lock" || die "could not copy Cargo.lock to $dir"
    fi
}

# Each package of the lock file $1, one a line: name, version and source (- for a path).
lock_packages() {
    awk '/^\[\[package\]\]/ { if (n != "") print n, v, s; n = ""; v = ""; s = "-" }
         /^name = / { n = $3; gsub(/"/, "", n) }
         /^version = / { v = $3; gsub(/"/, "", v) }
         /^source = / { s = $3; gsub(/"/, "", s) }
         END { if (n != "") print n, v, s }' "$1"
}

# The crates.io packages of the app lock $1 at another version than the repository's lock has in the same semver
# range: name, the app's version and the repository's, one a line. crates/moqui-client/tests/app_workspaces.rs makes
# the same check on every push.
app_lock_drift() {
    awk 'function range(version, part) {
             split(version, part, /[.+-]/)
             return part[1] > 0 ? part[1] : (part[2] > 0 ? "0." part[2] : "0.0." part[3])
         }
         FNR == NR { if ($3 ~ /^registry/) root[$1 " " range($2)] = $2; next }
         $3 ~ /^registry/ { key = $1 " " range($2); if ((key in root) && root[key] != $2) print $1, $2, root[key] }' \
        <(lock_packages "$ROOT/Cargo.lock") <(lock_packages "$1")
}

# The repository's versions of the crates the committed app locks share with it, each brought in by cargo update
# --precise, so the apps build what the workspace reviewed and the rest of their locks stays (SEC-CLI-104).
task_update_app_locks() {
    [ $# -eq 0 ] || die "update-app-locks takes no arguments"
    need_cargo
    local dir name old new changed=
    for dir in $LOCKED_APPS; do
        seed_app_lock "$dir"
        while read -r name old new; do
            [ -n "$name" ] || continue
            # an earlier --precise in this lock may have moved it already (cc takes find-msvc-tools with it)
            lock_packages "$ROOT/$dir/Cargo.lock" | awk -v n="$name" -v v="$old" '$1 == n && $2 == v { f = 1 } END { exit !f }' \
                || continue
            info "$dir: $name $old -> $new" >&2
            run_cmd cargo update --manifest-path "$ROOT/$dir/Cargo.toml" -p "$name@$old" --precise "$new" \
                || die "could not update $name in $dir/Cargo.lock"
            changed=1
        done < <(app_lock_drift "$ROOT/$dir/Cargo.lock")
    done
    [ -n "$changed" ] || info "The app locks have the repository's versions of the crates they share"
}

help_update_app_locks() {
    cat <<EOF
Brings the repository's versions of the crates the committed app locks share with it into them:
crates/moqui-client-tauri/Cargo.lock and crates/moqui-mobile/Cargo.lock, each crates.io package that
the repository's Cargo.lock has at another version in the same semver range, by cargo update
--precise, so the apps build the versions the workspace reviewed and the rest of their locks stays.
crates/moqui-client/tests/app_workspaces.rs fails on every push while one differs. Run it after the
repository's Cargo.lock changes, then commit the app locks. The desktop app's lock is not committed
(it links the generated target/moqui-app) and is copied from the repository's at each build.
  ./moq update-app-locks
EOF
}

# The GPL helper's crates as cargo deny reads them, in a generated directory (write_deny_helper_crate).
DENY_HELPER=target/mr-gpl-helper

# The app crates outside the workspace, and the GPL helper's, and the targets each builds for: directory|target, one a
# word. deny-apps, advisories and release-audit check each.
DENY_APP_TARGETS="crates/moqui-client-tauri|x86_64-unknown-linux-gnu crates/moqui-mobile|aarch64-linux-android
crates/moqui-desktop|aarch64-apple-darwin crates/moqui-desktop|x86_64-unknown-linux-gnu
$DENY_HELPER|x86_64-unknown-linux-gnu $DENY_HELPER|aarch64-apple-darwin"

# What cargo deny needs to read the crate in $1, a directory of DENY_APP_TARGETS: its lock, or the generated crate.
deny_app_ready() {
    if [ "$1" = "$DENY_HELPER" ]; then
        [ -n "${DENY_HELPER_WRITTEN:-}" ] || write_deny_helper_crate
        DENY_HELPER_WRITTEN=1
        return 0
    fi
    seed_app_lock "$1"
    [ "$1" != crates/moqui-desktop ] || write_desktop_app_crate
}

# Write the GPL helper's crates to DENY_HELPER from its clone (cloned first when it is not there): its manifest and
# lock with its media feature on, as ./moq build builds it, and its mr-moqui crates this checkout's, so nothing is taken
# from mr-moqui's git and the clone stays as it is. With no clone nothing is there, and the check reports it as not run.
write_deny_helper_crate() {
    local dir=$ROOT/$DENY_HELPER helper part arg patches=''
    helper=$(gpl_helper_dir)
    run_cmd rm -rf "$dir" || die "could not remove $DENY_HELPER"
    [ "${MOQ_GPL_HELPER:-}" = 0 ] || gpl_helper_clone '' || true
    if dry_run; then
        show_cmd cp "$helper/Cargo.toml" "$helper/Cargo.lock" "$dir/"
        return 0
    fi
    if [ ! -f "$helper/Cargo.toml" ]; then
        warn "no $(rel "$helper"): the GPL helper's crates are not checked"
        return 0
    fi
    mkdir -p "$dir" || die "could not make $DENY_HELPER"
    for part in Cargo.lock build.rs src; do
        [ ! -e "$helper/$part" ] || cp -R "$helper/$part" "$dir/" || die "could not copy $(rel "$helper/$part")"
    done
    while IFS= read -r arg; do [ "$arg" = --config ] || patches=$patches$arg$'\n'; done < <(gpl_helper_patches "$helper" "$ROOT/crates")
    {
        printf '%s' "$patches"
        awk '{ print } /^\[features\]/ { print "default = [\"media\"]" }' "$helper/Cargo.toml"
    } >"$dir/Cargo.toml" || die "could not write $DENY_HELPER/Cargo.toml"
    gpl_helper_lock_crates "$dir" "$ROOT/crates" || die "could not write $DENY_HELPER/Cargo.lock"
}

# The apps' and the GPL helper's dependencies checked against the RustSec advisory database (cargo deny), for the targets
# they build for: their crates are outside the workspace, whose own check has the server archives' targets (SEC-CLI-104).
task_deny_apps() {
    [ $# -eq 0 ] || die "deny-apps takes no arguments"
    need_cargo
    command -v cargo-deny >/dev/null 2>&1 || dry_run || die "no cargo-deny: cargo install --locked cargo-deny"
    local line dir target failed=
    for line in $DENY_APP_TARGETS; do
        dir=${line%%|*}
        target=${line#*|}
        deny_app_ready "$dir"
        info "cargo deny: $dir for $target" >&2
        run_cmd cargo deny --manifest-path "$ROOT/$dir/Cargo.toml" --target "$target" check advisories sources \
            || failed="$failed $dir ($target)"
    done
    [ -z "$failed" ] || die "cargo deny found advisories, or a source it does not take, in:$failed"
}

help_deny_apps() {
    cat <<EOF
Checks the dependencies of the mobile app, the desktop app, the Tauri glue and the GPL helper (cloned
when it is not there; without it the check fails) against the RustSec advisory database and the allowed sources (cargo deny check advisories sources, with the repository's
deny.toml), each for the targets it builds for: their crates are outside the workspace, whose own
check covers the repository's crates. Needs cargo-deny (cargo install --locked cargo-deny) and the
network. Not the bans or licenses checks: the apps' Tauri stack brings ring and MPL-2.0 crates that
the workspace refuses.
  ./moq deny-apps
EOF
}

# The tests of the client crates, the clients' MASVS proofs among them (docs/security/proofs/clients/README.md).
task_test_clients() {
    ensure_js
    local arg line known
    local -a cargo_args
    CLIENT_NAMES=()
    cargo_args=()
    SUITE_RESULTS=()
    SUITE_FAILED=0
    while [ $# -gt 0 ]; do
        arg=$1
        case $arg in
            --nobuild) ;;
            --)
                shift
                cargo_args+=("$@")
                break
                ;;
            -*) die "unknown option $arg (test-clients takes crate names, --nobuild, and cargo test's arguments after --)" ;;
            *)
                known=
                while IFS= read -r line; do
                    [ "$arg" != "${line%%|*}" ] && [ "$arg" != "${line##*/}" ] || known=1
                done <<<"$CLIENT_CRATES"
                [ -n "$known" ] || die "no client crate $arg: client, tauri, mobile or desktop"
                CLIENT_NAMES+=("$arg")
                ;;
        esac
        shift
    done
    client_suites ${cargo_args[@]+"${cargo_args[@]}"}
    suite_summary test-clients
}

# The suites of test-clients for the crates of CLIENT_NAMES (all when empty), with cargo test's arguments; release-test
# runs them too.
client_suites() {
    local line name dir arg
    local -a crates cargo_args
    # Keep a caller's explicit flag just once. Everything after Cargo's -- belongs to the test binary.
    cargo_args=(--no-fail-fast)
    for arg in "$@"; do
        case $arg in
            --) break ;;
            --no-fail-fast) cargo_args=(); break ;;
        esac
    done
    cargo_args+=("$@")
    crates=()
    while IFS= read -r line; do
        client_crate_named "${line%%|*}" "${line#*|}" && crates+=("$line")
    done <<<"$CLIENT_CRATES"
    need_cargo
    # the crates outside the workspace build into the repository's target/ too, as ./moq desktop and android build them
    export_var CARGO_TARGET_DIR "$ROOT/target"
    for line in "${crates[@]}"; do
        name=${line%%|*}
        dir=${line#*|}
        if [ "$name" = client ]; then
            # its tests turn on its mesh and speech features (its dev-dependency on itself), so the device speech's run here
            suite "cargo test -p moqui-client" cargo test -p moqui-client ${cargo_args[@]+"${cargo_args[@]}"}
            continue
        fi
        # a committed lock as it is (the shared crates' versions are the repository's, ./moq update-app-locks); the
        # desktop app's from the repository's, and cargo adds what the crate alone needs
        seed_app_lock "$dir"
        if [ "$name" = desktop ]; then
            # the desktop app links the framework and the component crates through target/moqui-app, with the
            # embedded Postgres of its node
            ensure_pg_archive
            write_desktop_app_crate
        fi
        suite "cargo test in $dir" cargo test --manifest-path "$dir/Cargo.toml" ${cargo_args[@]+"${cargo_args[@]}"}
        if [ "$name" = mobile ]; then
            # the phone APK (plans/archive/Comms-Messaging2.md §2): the app with its plugins, and the plugin crates' own tests
            # (members of the app's workspace, crates/tauri-plugin-sim-*); with speech on the device too (its feature, the
            # app's default since D40: plans/archive/Machine-Learning.md §2.10, src/speech.rs)
            suite "cargo test in $dir --features phone" cargo test --manifest-path "$dir/Cargo.toml" --workspace \
                --features moqui-mobile/phone ${cargo_args[@]+"${cargo_args[@]}"}
        fi
        if [ "$name" = tauri ]; then
            # speech on the device (plans/archive/Machine-Learning.md §2.10): the commands on moqui-client's speech, as the desktop
            # app builds them; the run above has their stub
            suite "cargo test in $dir --features speech" cargo test --manifest-path "$dir/Cargo.toml" \
                --features speech ${cargo_args[@]+"${cargo_args[@]}"}
        fi
    done
}


# ========== help ==========

help_test() {
    cat <<EOF
Runs moqui test, the JavaScript specs in each component's test/ directory, with the Default
binary (or the package asked for) and the dev conf. A spec that requires a feature the binary
leaves out (spec({ requires: [...] })) is reported as skipped. A regression spec over 15 seconds is
named at the end of a run; --acceptance runs the acceptance suite (test/acceptance/) instead, only when
asked (./moq accept). Arguments go to moqui test; the moq options below are read first and any other option is
passed on, so moqui's own options work as they are:
  ./moq test mr-mantle
  ./moq test mr-mantle --db snapshot
  ./moq test mr-mantle --spec OrderToCashBasicFlow --feature "ship Sales Order"
  ./moq test mr-mantle --junit build/test-results
  ./moq test mr-mantle mr-marble --spec SimpleScreensRender --serve 127.0.0.1:18081
                                    after the specs pass, serve their database until Ctrl-C

Options (as for run): --lite, --debug, --release, --enterprise, -c FILE, -p, -D name=value, --nobuild, and
  --  End of moq options; everything after it goes to moqui test
EOF
}

help_test_client() {
    cat <<EOF
Runs moqui test-client, the client specs in each component's test/client/ directory, against a
server that is already running (./moq run in another terminal), over HTTP, WebSocket and headless
Chromium (moqui_conf__screen_facade__pdf__chromium_path, else the one of ./moq chromium-download,
else an installed one). It opens no database, binds no port and writes only its output directory,
so it runs beside the server in
the same runtime directory. Arguments go to moqui test-client; the moq options below are read first
and any other option is passed on:
  ./moq test-client framework
  ./moq test-client framework -p 8081          the server at https://localhost:8081
  ./moq test-client framework --spec SecurityAuthn --param user=john.doe
  ./moq test-client --server https://test.example.com --insecure
  ./moq test-client framework --serve          start the server its test/client/suite.js declares
                                               (a child moqui test --serve), run, then stop it
  ./moq test-client mr-marble --serve --spec FindScreens --param screen=Order/FindOrder --headed
--acceptance runs the acceptance client specs (test/acceptance/client/) instead, only when asked
(./moq accept). --proofs runs the security proofs (test/proofs/) instead and writes proofs.json and
proofs.md, the results by requirement; against a server it did not start the profile is deployment
(no fixture user signs in), with --serve fixtures (docs/security/proofs/README.md):
  ./moq test-client framework --proofs --serve
  ./moq test-client framework --proofs --server https://test.example.com --param user=auditor

Options: --lite, --debug, --release, --enterprise, --nobuild, and
  -p, --port N  The server at https://localhost:N (--server); the default is https://localhost:8443
  --            End of moq options; everything after it goes to moqui test-client
EOF
}

help_gate() {
    cat <<EOF
Runs the app gate on a component at a commit: a gate runtime of its own with a copy of the gate data
(a stopped embedded cluster, --data or MOQUI_GATE_DATA), each ServiceJob once, the services of
test/perf/gate.json, a web vitals walk on mobile and desktop (median of 3), a load at 2.5x the peak,
the server errors new against --base, the script heap and the asks ledgers. Writes gate-result.json
and prints PASS or FAIL per row; exits 1 when a row fails. The rules are scripts/gate/standard.json;
the app's values are its test/perf/. The guide is docs/tools/Gate.md.
  ./moq gate mr-example --data ~/gate-data/cluster
  ./moq gate mr-example --commit origin/master --base v1.4 --only data,jobs
  ./moq gate mr-example --write-ratchet        after a run you accept: its values become the ratchet

Options: --lite, --debug, --release, --enterprise, --nobuild, and the options of scripts/gate/gate.py:
  --commit sha  --base sha  --data dir  --runs N  --profiles mobile,desktop  --only data,jobs,walk,load,asks
  --load-seconds N  --allow-outbound  --write-ratchet  --out dir  --keep  --chromium path
EOF
}

help_test_load() {
    cat <<EOF
Runs moqui test-load, a load script of a component (test/load/<Name>.load.js), against a server that
is already running (./moq run in another terminal, on conf/MoquiLoadTestConf.xml for the demo data's
tarpits). With no --script it lists the component's scripts. The result goes to
runtime/tmp/test-load/<run>/result.json, where Tools > Load > Runs lists it; Ctrl-C stops the users,
writes the result and exits 130. --out, the --compare files and a path target are read from the
directory moq runs in. The guide is docs/tools/Load-Runner.md. Arguments go to moqui test-load; the
moq options below are read first and any other option is passed on:
  ./moq test-load mr-marble                                  list the scripts and their params
  ./moq test-load mr-marble --script OrderToCash -p 8081     against https://localhost:8081
  ./moq test-load mr-marble --script OrderToCash --param pdf=false --users 20 --label "MR"
  ./moq test-load --compare a/result.json b/result.json

Options: --lite, --debug, --release, --enterprise, --nobuild, and
  -p, --port N  The server at https://localhost:N (--server); the default is https://localhost:8443
  --            End of moq options; everything after it goes to moqui test-load
EOF
}

help_test_framework() {
    cat <<EOF
Runs the framework's regression tests, lists which passed with elapsed times and exits 1 when any
failed. For work on the framework (crates/, runtime/components/base, runtime/components/dev, moq or
the scripts), once at the end of a batch or work session (docs/Build-Test.md#the-full-run), not before
each commit: that takes the crate tests and specs you touched. It runs:
  workspace build                   tests, server and CPU ML helper together by default
  speed baseline                    this machine's speed for the test budgets, alone, first (./moq help
                                    test-baseline); skipped with MOQUI_TEST_SPEED set
  cargo test --workspace            the unit and integration tests of every crate
  scripts/moq-test.sh               the tests of this script
  moqui test <components> --workers N
                                    the specs of components/base and components/dev (test/*.spec.js),
                                    4 workers, 2 when overlapping on up to 8 CPUs (MOQ_TEST_WORKERS)
  moqui test-client --serve --proofs <components>
                                    their security proofs (test/proofs/), each against the server its
                                    test/proofs/suite.js declares, with the summary by requirement
  moqui test-client --serve <components>
                                    the client specs of components/base and components/dev whose
                                    test/client/suite.js declares a server, each against it
  moqui test demo                   the demo component's specs, with -D demo_disabled=false (it is off
                                    by default) and SSH off, as on a demo server
  moqui test-client webroot --offline
  moqui test-client runtime/components/dev/dev-aide --offline
                                    the offline client specs: pages at https://moqui.test, no server
Cargo continues after a failing test binary (--no-fail-fast) and reports all failed targets.
After the baseline, on 8 or more CPUs the workspace tests run alongside the component tests.
MOQ_TEST_PARALLEL=0 runs them in turn, 1 overlaps them on fewer CPUs too. Explicit --debug runs stay serial.
None of them runs an acceptance test (docs/Build-Test.md#the-two-suites). The Chromium is the one PDF
and moqui test-client use: moqui_conf__screen_facade__pdf__chromium_path, else runtime/chromium
(./moq chromium-download), else an installed Chromium, Google Chrome or Edge.
Left out: the timings (cargo test --release --test entity_speed and the other *_speed tests) and
Clippy over every feature set (scripts/check-packages.sh, which runs tui_screens too).

Options:
      --lite, --debug, --release, --enterprise
                       Select a package instead of the shared build (./moq help build).
      --single-build   Require the default shared test build at opt-level 1. Use alone.
                       Extra Rust component crates select the release package by default.
      --nobuild        Skip the build before moqui test and test-client
EOF
}

help_test_apps() {
    cat <<EOF
Runs the application tests, the regression suite of the components under runtime/components/addon, then lists
which passed and exits 1 when any failed. For application work, once at the end of a batch or work session
(docs/Build-Test.md#the-full-run), not before each commit: that takes the specs you touched (./moq test
COMPONENT --spec ...). It runs:
  moqui test <components> --workers 4
                                    the specs (test/*.spec.js) of each component under
                                    runtime/components/addon that has them, on 4 workers
                                    (MOQ_TEST_WORKERS)
  moqui test-client --serve <components>
                                    their client specs, each against the server its
                                    test/client/suite.js declares
  moqui test-client --serve --proofs <components>
                                    their security proofs (test/proofs/), each against the server
                                    its test/proofs/suite.js declares
  moqui test-client --offline <components>
                                    the client specs of those whose test/client/suite.js declares
                                    no server
Reuses the test-framework server by default, or an existing release server if there is no shared
build. With neither, builds just the targets needed for the server and helper. Runs no Rust tests,
moq-test.sh or framework specs.

Options:
      --lite, --debug, --release, --enterprise
                       Select a package instead of the shared build (./moq help build).
      --single-build   Require the shared test build. Use alone, without extra Rust component crates.
      --nobuild        With no package option, use the newer debug or release binary
EOF
}

help_test_all() {
    cat <<EOF
Runs the whole regression suite: the suites of test-framework, then those of test-apps (./moq help
test-framework, ./moq help test-apps), each whatever the ones before it did, then lists which passed
and exits 1 when any failed. Before a release or when asked; the full run at the end of a batch or work
session takes test-framework and test-apps by what changed (docs/Build-Test.md#the-full-run). The
acceptance suite is not part of it (./moq accept-all).

Options:
      --lite, --debug, --release, --enterprise
                       Select a package instead of the shared build (./moq help build).
      --single-build   Require the default shared test build at opt-level 1. Use alone.
                       Extra Rust component crates select the release package by default.
      --nobuild        Skip the build before moqui test and test-client
EOF
}

help_test_limits() {
    cat <<EOF
Runs the tests of web protection's limits on one client, about a minute: the security proofs of the
request and sign-in limits, the client's address and the status pages (ASVS 2.4.1, 6.3.1, 13.4.5,
15.3.4), and the client specs of the connection, upload and anonymous git limits, the methods
refused, the ban for failed sign-ins and the tarpits. Not part of test-framework: a client on
loopback, as the suites' is, is exempt from the limits. The nightly pipeline and release-test run it.
It starts a scratch server with the test users under conf/MoquiLimitTestConf.xml, at an address that
is not loopback, and stops it however the run ends:
  Linux    in a network namespace of its own (unshare), which nothing outside reaches; where that is
           not permitted, as on macOS
  macOS    at this machine's own network address (IPv4), on a free port. The server has users with
           known passwords, so it closes every connection that does not come from that address, and
           nothing runs until that has been seen to hold
The output goes to target/test-limits, replaced by each run (docs/Build-Test.md, The limits on one client).

Options:
      --junit dir      JUnit XML into <dir>/<run>/
      --out dir        The runs' output and the server's log here instead
      --lite, --debug, --release
                       The package to build and run (./moq help build); release by default
      --nobuild        Skip the build
EOF
}

help_test_baseline() {
    cat <<EOF
Measures this machine's speed for the test budgets: moqui-host's baseline test, alone (a test server's
boot and sign-in, entity writes and reads, screen renders), against the reference machine's times in
crates/moqui-host/tests/baseline-reference.json. It writes target/test-speed.json, whose factor (at
least 1) stretches the 15-second limit of a Rust test and a spec and the components' test/budget on a
slower machine; test-framework and test-all run it first. MOQUI_TEST_SPEED pins the factor instead
(a CI runner). docs/Build-Test.md#the-regression-budget.

Options:
      --record         Write this machine's times as the reference (on the reference machine, the
                       Linux desktop), for a commit
EOF
}

help_test_clients() {
    cat <<EOF
Runs the tests of the client crates on this machine, each whatever the ones before it did, then lists
which passed and exits 1 when any failed: the desktop and mobile apps, the Tauri glue they share and
the client under all three, the clients' MASVS proofs among them (docs/security/proofs/clients/README.md).
All four by default, or those named:
  client    cargo test -p moqui-client          a workspace member, which test-framework runs too
  tauri     cargo test in crates/moqui-client-tauri
  mobile    cargo test in crates/moqui-mobile   the app's host logic, on this machine's webview; then
                                                with --workspace --features moqui-mobile/phone: the phone
                                                APK's and its plugin crates' (crates/tauri-plugin-sim-*)
  desktop   cargo test in crates/moqui-desktop  after writing target/moqui-app (the crate that links the
                                                framework and the component crates), as ./moq desktop does
Cargo runs with --no-fail-fast so a failing binary does not stop the remaining test targets.
The last three are workspaces of their own, outside the repository's, so cargo test --workspace and
test-framework do not reach them. The glue's and the mobile app's Cargo.lock are committed and used as
they are (./moq update-app-locks brings the repository's versions in); the desktop app's starts from the
repository's when it has none or an older one. Each builds into target/. A run of its own, not part of test-framework or test-all: it
builds Tauri, and for the desktop app CEF and the framework again; the first run downloads CEF (about
1 GB) and needs the desktop app's prerequisites (docs/Build-Test.md#desktop-app). For a change to these
crates, or to what they use of moqui-client: once at the end of a batch or work session
(docs/Build-Test.md#the-full-run), and before a commit one crate with a filter.
  ./moq test-clients
  ./moq test-clients mobile tauri
  ./moq test-clients desktop -- updates       a cargo test filter, for each crate run
Not run: the Android build (./moq android, scripts/check-android.sh), the Kotlin tests and the device
tests (crates/moqui-mobile/README.md).

Options:
      --nobuild        Accepted; cargo test builds what changed in any case
      --               End of moq options; the rest goes to each cargo test
EOF
}

help_accept() {
    cat <<EOF
Runs the acceptance suite of the components named, or of every component: moqui test --acceptance
over those with test/acceptance/*.spec.js, then moqui test-client --serve --acceptance over those whose
test/acceptance/client/suite.js declares a server, and moqui test-client --offline --acceptance over those whose suite.js
declares none. Then it lists which passed and exits 1 when any failed.
Acceptance tests run on a schedule, before a release, or when asked; an agent runs them only when
the user asks, or when it adds or changes one (AGENTS.md).
  ./moq accept mr-boss
  ./moq accept mr-boss --spec AppStructure     one spec (with what its dependsOn names), in
                                               the tree it is in
  ./moq accept --junit build/acceptance        a dated directory of JUnit XML under it

Options:
  --spec Name[,Name]   Only these specs
  --junit dir          JUnit XML into <dir>/<yyyyMMdd-HHmmss>
$PACKAGE_OPTIONS_HELP
      --nobuild        Skip the build before moqui test and test-client
EOF
}

help_accept_all() {
    cat <<EOF
Runs every acceptance test: ./moq accept over every component, then the framework's Rust acceptance
tests, which no regression command runs:
  cargo test -p moqui-host --test gate3 --test client_browser --test tui_screens
                                    the opt-in host tests (each builds its own feature set first)
  cargo test -p moqui-host --test gate3_browser
  cargo test-slow                   the host's #[ignore] tests
  cargo test -p moqui --test cli -- --ignored
  cargo test -p moqui-host --test it -- --ignored clean_import_restart import_evidence::
                                    the import evidence of plans/archive/Data-Model-Review.md §9, steps 3 to 9
                                    (each passes, saying what it lacks, without its Java checkout,
                                    Java source or prior release)
  cargo test -p moqui-drivers --features mysql --lib -- --ignored mysql::
                                    only with MOQUI_TEST_MYSQL=user:pass@host:port/database: the network
                                    bounds of the MySQL driver against that MySQL or MariaDB server
For a scheduled runner and before a release, or when the user asks.

Options:
  --junit dir          JUnit XML of the specs into <dir>/<yyyyMMdd-HHmmss>
$PACKAGE_OPTIONS_HELP
      --nobuild        Skip the build before moqui test and test-client
EOF
}

help_autodoc() {
    cat <<EOF
Runs moqui autodoc: the Markdown docs of the artifacts, with Mermaid diagrams, written from a model-only
boot (no database) into a directory, by default ./autodoc in the directory moq is run from. The paths
of --out, --templates, --project and --java are read from that directory too; every other option goes
to moqui autodoc as it is (moqui help autodoc has them all, and docs/dev/Autodoc.md the tree).
  ./moq autodoc                                   every artifact, into ./autodoc
  ./moq autodoc --components my-site --clean      one component; --clean removes docs it wrote before
                                                  whose artifacts are gone
  ./moq autodoc --kinds entity --packages mantle.order --out order-docs

Options:
$PACKAGE_OPTIONS_HELP
      --nobuild        Skip the build (./moq build) that runs first. A binary that is not there is still built
      --               End of moq options; the rest goes to moqui autodoc, its paths as given
EOF
}
