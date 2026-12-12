# shellcheck shell=bash
# moq's release tasks (docs/Build-Test.md, Releasing; the Governance proposal's Addendum 2): release-audit,
# release-test, release-version and release-tag. The work is crates/moqui-release's; these build and run it, and
# release-test runs the suites of scripts/moq/test.sh with their output kept for its report.

# The steps release-test can leave out, by --skip.
RELEASE_TEST_STEPS='lints regression acceptance clients android build source'

# release_tool <args...>: crates/moqui-release, built first (a small crate of its own, outside the moqui binary).
release_tool() {
    need_cargo
    run_cmd cargo run -q -p moqui-release -- "$@"
}

# The workspace's [workspace.package] version.
workspace_version() {
    sed -n '/^\[workspace\.package\]/,/^\[/s/^version *= *"\([^"]*\)".*/\1/p' "$ROOT/Cargo.toml" | head -1
}

task_release_audit() {
    local version='' line dir target
    local -a apps
    while [ $# -gt 0 ]; do
        case $1 in
            --version)
                [ $# -ge 2 ] || die "--version needs a value"
                version=$2
                shift
                ;;
            *) die "unknown argument $1 (release-audit takes --version)" ;;
        esac
        shift
    done
    [ -n "$version" ] || version=$(workspace_version)
    [ -n "$version" ] || die "no [workspace.package] version in Cargo.toml: give --version"
    command -v cargo-deny >/dev/null 2>&1 || dry_run ||
        warn "no cargo-deny (cargo install --locked cargo-deny): its checks are reported as not run"
    # the apps' crates are outside the workspace: their locks seeded and the desktop's generated crate written, as
    # deny-apps does, so cargo deny and cargo metadata can read them
    apps=()
    for line in $DENY_APP_TARGETS; do
        dir=${line%%|*}
        target=${line#*|}
        seed_app_lock "$dir"
        [ "$dir" != crates/moqui-desktop ] || write_desktop_app_crate
        apps+=(--app "$dir=$target")
    done
    release_tool audit --root "$ROOT" --version "$version" --moq "$MOQ" --out "$MOQ_CWD/release-audit-$version.md" \
        "${apps[@]}"
}

# release_skipped <step>: whether --skip named it.
release_skipped() {
    case ",$RELEASE_SKIP," in
        *",$1,"*) return 0 ;;
    esac
    return 1
}

# Why scripts/check-android.sh cannot run here, or nothing when it can.
android_unready() {
    local target
    command -v rustup >/dev/null 2>&1 || { echo "no rustup"; return; }
    for target in aarch64-linux-android x86_64-linux-android; do
        rustup target list --installed 2>/dev/null | grep -qxF "$target" ||
            { echo "the $target target is not installed"; return; }
    done
    (. "$ROOT/scripts/android-env.sh") >/dev/null 2>&1 || echo "no Android NDK (scripts/android-env.sh)"
}

# Why scripts/test-source-archive.sh cannot run here, or nothing when it can: a container engine and the build image.
source_check_unready() {
    local engine image=${MOQUI_BUILD_IMAGE:-localhost/moqui-build:latest}
    if command -v podman >/dev/null 2>&1; then engine=podman; elif command -v docker >/dev/null 2>&1; then engine=docker; else
        echo "no podman or docker"
        return
    fi
    "$engine" image inspect "$image" >/dev/null 2>&1 || echo "no build image $image ($engine)"
}

task_release_test() {
    local version='' dir='' arg step reason status archive source
    local -a package
    package=()
    RELEASE_SKIP=
    while [ $# -gt 0 ]; do
        arg=$1
        case $arg in
            --version | --dir | --skip)
                [ $# -ge 2 ] || die "$arg needs a value"
                case $arg in
                    --version) version=$2 ;;
                    --dir) dir=$(abs_path "$2") ;;
                    --skip) RELEASE_SKIP=$2 ;;
                esac
                shift
                ;;
            --lite | --debug | --release | --enterprise | --nobuild) package+=("$arg") ;;
            *) die "unknown argument $arg (release-test takes --version, --skip, --dir and a package option)" ;;
        esac
        shift
    done
    for step in ${RELEASE_SKIP//,/ }; do
        case " $RELEASE_TEST_STEPS " in
            *" $step "*) ;;
            *) die "no step $step to skip: $RELEASE_TEST_STEPS" ;;
        esac
    done
    # a release's ML helper has candle's Vulkan (plans/Candle-Vulkan.md VK2, RH5): refused before hours of suites
    # rather than by the archive at the end
    if ! release_skipped build && ml_helper_vulkan_system && ! ml_helper_find_glslc >/dev/null; then
        die "release-test builds the release's ML helper, which must have candle's Vulkan: $(ml_helper_glslc_why) (--skip build runs the rest).
$(ml_helper_glslc_hint)"
    fi
    [ -n "$version" ] || version=$(workspace_version)
    [ -n "$version" ] || die "no [workspace.package] version in Cargo.toml: give --version"
    [ -n "$dir" ] || dir="$ROOT/target/release-test/$version-$(date +%Y%m%d-%H%M%S)"
    parse_suite_opts release-test ${package[@]+"${package[@]}"}
    # every suite's output, its JUnit and test-client output under the results directory (suite in test.sh)
    SUITE_LOG_DIR=$dir
    SUITE_STEP=0
    if ! dry_run; then
        mkdir -p "$dir" || die "could not create $dir"
        : >"$dir/suites.tsv"
    fi
    info "release-test $version: results in $(rel "$dir")"
    release_stale_shm
    ensure_js
    ensure_vault_wasm

    if release_skipped lints; then suite_skip "lints" "--skip lints"; else
        suite "cargo lint" cargo lint
        suite "cargo lint-min" cargo lint-min
        suite "scripts/check-packages.sh" bash scripts/check-packages.sh
    fi
    if release_skipped regression; then suite_skip "regression suite" "--skip regression"; else
        framework_suites
        apps_suites
    fi
    if release_skipped acceptance; then suite_skip "acceptance suite" "--skip acceptance"; else
        ACCEPT_NAMES=()
        ACCEPT_SPECS=
        ACCEPT_JUNIT=
        accept_suites
        accept_cargo_suites
    fi
    if release_skipped clients; then suite_skip "client crates" "--skip clients"; else
        CLIENT_NAMES=()
        client_suites
    fi
    if release_skipped android; then suite_skip "scripts/check-android.sh" "--skip android"; else
        reason=$(android_unready)
        if [ -n "$reason" ]; then suite_skip "scripts/check-android.sh" "$reason"; else
            suite "scripts/check-android.sh" bash scripts/check-android.sh
        fi
    fi
    archive="$dir/mr-moqui-$version.zip"
    if release_skipped build; then suite_skip "release build" "--skip build"; else
        suite "moq build --release" "$MOQ" build --release
        suite "moq archive" "$MOQ" archive --ml-helper-downloads "$archive"
        suite "moqui embedded checksum" "$(binary_path release)" embedded checksum
    fi
    source="$dir/mr-moqui-source-$version.tar.gz"
    if release_skipped source; then suite_skip "source archive" "--skip source"; else
        suite "moq source-archive" "$MOQ" source-archive "$source"
        reason=$(source_check_unready)
        if [ -n "$reason" ]; then suite_skip "scripts/test-source-archive.sh" "$reason"; else
            suite "scripts/test-source-archive.sh" bash scripts/test-source-archive.sh "$source"
        fi
    fi
    suite_summary release-test
    status=$?
    SUITE_LOG_DIR=
    release_tool test-report --root "$ROOT" --dir "$dir" --version "$version" \
        --out "$MOQ_CWD/release-test-$version.md" || status=1
    return $status
}

task_release_version() {
    [ $# -gt 0 ] || die "release-version needs the version: ./moq release-version 1.0.0 [component...] [--check]"
    release_tool version --root "$ROOT" "$@"
}

task_release_tag() {
    release_tool tag --root "$ROOT" "$@"
}

# ========== help ==========

help_release_audit() {
    cat <<EOF
Writes release-audit-<version>.md in the current directory: what a Board member checks before a
release (the Governance proposal's Addendum 2) and what a customized build's owner checks before
theirs. The version is the workspace's (Cargo.toml) unless --version names another. It reports:
  Security advisories  cargo deny check advisories for the workspace and the apps' targets, and
                       ./moq audit-js
  Repositories         each one's origin, branch, HEAD, last v tag, and whether it is clean and
                       even with its upstream (as of the last fetch: nothing is fetched)
  AUTHORS signatures   each commit author of each repository against both lists of its AUTHORS.md,
                       joined by the Git History Authors block at its bottom, then a noreply
                       address, then the legal name (docs/dev/Contributions.md, At a release)
  Versions             the framework, the app crates, tauri.conf.json, each component.xml and its
                       depends-on, and addons.xml (empty there fails: ./moq release-version)
  Licenses             each repository's LICENSE; cargo deny's licenses, bans and sources; every
                       crate of the locks and every library of the components' MANIFEST.json by the
                       Contribution Policy (permissive or weak copyleft, never GPL or AGPL)
  Release notes        each repository's ReleaseNotes.md section for its version, with the commits
                       since its last tag
The exit is 1 when a check failed or could not run; the report is written either way. Needs
cargo-deny (cargo install --locked cargo-deny); the advisories and npm audit reach the network.
  ./moq release-audit
  ./moq release-audit --version 2.1.0-acme.3
EOF
}

help_release_test() {
    cat <<EOF
Runs the release validation and writes release-test-<version>.md in the current directory, with
the security proofs first (the ASVS proofs of test/proofs and the clients' MASVS tests), then each
step's result, time and counts, each failure with its message and log, the budget lines, the steps
not run and the archives' SHA-256. The steps, in order; one that fails does not stop the rest:
  lints        cargo lint, cargo lint-min, scripts/check-packages.sh
  regression   the suites of test-all
  acceptance   the suites of accept-all: every test/acceptance spec and the Rust opt-in and ignored
               tests (hours, not minutes)
  clients      the suites of test-clients
  android      scripts/check-android.sh, not run without the Android targets and NDK
  build        build --release, archive --ml-helper-downloads (the helpers' downloads beside it;
               refused before any step runs without a glslc new enough, except on macOS: a
               release's helper has candle's Vulkan), moqui embedded checksum
  source       source-archive (a clean checkout), then scripts/test-source-archive.sh, not run
               without podman or docker and its build image
--skip leaves steps out (--skip acceptance,android). Each step's log, JUnit and test-client output
go under --dir, by default target/release-test/<version>-<time>/. The package option (the Maximal
package by default) and --nobuild are as for test-all.
  ./moq release-test
  ./moq release-test --skip acceptance,source
EOF
}

help_release_version() {
    cat <<EOF
Sets a version in each place a release keeps one (the Governance proposal's Addendum 2, step 2):
with no component names, the framework and every component that is a repository of its own, in
step: the workspace's [workspace.package] version, the app crates outside it and tauri.conf.json,
the helpers' Cargo.toml, each component.xml, every depends-on naming a changed component, and
addons.xml; with names, only those components, their depends-on and their addons.xml lines. Each
edit changes the one value in place and fails when it is not there. The locks that exist are then
brought up to date (cargo metadata, offline). Nothing is committed: read the diffs and commit in
each repository just before tagging. --check lists the changes without writing them.
  ./moq release-version 1.0.0 --check
  ./moq release-version 1.0.0
  ./moq release-version 1.0.1 mr-mantle
EOF
}

help_release_tag() {
    cat <<EOF
Tags v<version> (the workspace's, or --version) in each repository at that version: the root, the
helpers and the components whose component.xml has it (the Governance proposal's Addendum 2, step
3). A major or minor release (patch 0) also gets its release<major>.<minor> branch at the tag. It
refuses, tagging nothing, unless the version checks of release-audit pass and each of those
repositories is clean, on its default branch, even with its upstream (as of the last fetch: run
./moq git fetch first), and without the tag or branch yet. Each tag's message is the repository's
name and version and its ReleaseNotes.md section. --sign makes signed tags (git tag -s). Nothing is
pushed without --push, which pushes the tag and branch of each repository; a v tag starts CI's
release pipeline.
  ./moq release-tag
  ./moq release-tag --push
EOF
}
