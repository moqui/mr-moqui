# shellcheck shell=bash
# moq's release tasks (docs/Build-Test.md, Releasing; the Governance proposal's Addendum 2): release-audit,
# release-test, release-version and release-tag, with mirror-sets. The work is crates/moqui-release's; these build and
# run it, and release-test runs the suites of scripts/moq/test.sh with their output kept for its report.

# The steps release-test can leave out, by --skip.
RELEASE_TEST_STEPS='lints regression limits compatibility old-writers acceptance clients android build source'

# The entity model of each release, frozen at its release (plans/archive/Data-Model-Review.md §7 F2; docs/Build-Test.md, Entity
# compatibility): compatibility/<version>/framework.json (base and dev) and apps.json (with the add-ons addons.xml
# names), written once by compat-check --freeze and never changed. Each version there is one whose members may still
# write beside this one; removing its directory ends that support.
COMPAT_DIR=compatibility
COMPAT_SETS='framework apps'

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
    # the apps' crates and the GPL helper's are outside the workspace: their locks seeded and the generated crates
    # written, as deny-apps does, so cargo deny and cargo metadata can read them
    apps=()
    for line in $DENY_APP_TARGETS; do
        dir=${line%%|*}
        target=${line#*|}
        deny_app_ready "$dir"
        apps+=(--app "$dir=$target")
    done
    local status=0 out="$MOQ_CWD/release-audit-$version.md" log compat
    release_tool audit --root "$ROOT" --version "$version" --moq "$MOQ" --out "$out" "${apps[@]}" || status=1
    # the entity model against each frozen release's (F2), as a section of the report
    log=$(mktemp "${TMPDIR:-/tmp}/moq-compat.XXXXXX")
    if (task_compat_check --nobuild) >"$log" 2>&1; then compat=passed; else compat=failed; status=1; fi
    if ! dry_run; then
        {
            printf '\n## Entity compatibility\n\n'
            printf '%s: ./moq compat-check against %s/ (plans/archive/Data-Model-Review.md §7 F2).\n\n```\n' "$compat" "$COMPAT_DIR"
            grep -v '^20[0-9][0-9]-' "$log"
            printf '```\n'
        } >>"$out"
    else
        cat "$log"
    fi
    rm -f "$log"
    return $status
}

# The targets of the release's server archives (release_archive_files), whose crates its inventory lists.
SBOM_TARGETS=x86_64-unknown-linux-gnu,aarch64-apple-darwin

task_sbom() {
    local version='' file='' dir helper=helpers/mr-gpl-helper
    local -a outside=()
    while [ $# -gt 0 ]; do
        case $1 in
            --version)
                [ $# -ge 2 ] || die "--version needs a value"
                version=$2
                shift
                ;;
            -*) die "unknown option $1 (sbom takes --version and a file)" ;;
            *)
                [ -z "$file" ] || die "sbom takes one file name"
                file=$1
                ;;
        esac
        shift
    done
    version=${version:-$(workspace_version)}
    [ -n "$version" ] || die "no [workspace.package] version in Cargo.toml: give --version"
    file=$(abs_path "${file:-mr-moqui-$version.cdx.json}")
    # what is built outside the workspace: the apps, and the GPL helper with its FFmpeg, when its clone is here
    for dir in $LOCKED_APPS; do outside+=(--lock "$dir/Cargo.lock"); done
    if [ -f "$ROOT/$helper/Cargo.lock" ]; then
        outside+=(--lock "$helper/Cargo.lock" --pins "$helper/scripts/build-ffmpeg.sh")
    else
        warn "no $helper here (./moq build clones it): the inventory has nothing of the GPL helper"
    fi
    release_tool sbom --root "$ROOT" --version "$version" --build "moqui=$(package_features release)" \
        --build "moqui-ml-helper=vulkan" --target "$SBOM_TARGETS" "${outside[@]}" --out "$file" || return 1
    dry_run || info "Created $(rel "$file")"
}

task_advisories() {
    local line dir release='' helper=helpers/mr-gpl-helper
    local -a apps pins
    while [ $# -gt 0 ]; do
        case $1 in
            --release) release=1 ;;
            *) die "unknown argument $1 (advisories takes --release)" ;;
        esac
        shift
    done
    need_cargo
    command -v cargo-deny >/dev/null 2>&1 || dry_run || die "no cargo-deny: cargo install --locked cargo-deny"
    apps=()
    for line in $DENY_APP_TARGETS; do
        dir=${line%%|*}
        deny_app_ready "$dir"
        apps+=(--app "$dir=${line#*|}")
    done
    pins=()
    [ ! -f "$ROOT/$helper/scripts/build-ffmpeg.sh" ] || pins=(--pins "$helper/scripts/build-ffmpeg.sh")
    release_tool advisories --root "$ROOT" ${release:+--release} "${apps[@]}" ${pins[@]+"${pins[@]}"}
}

# The project's open issues in the file that a self audit reads (docs/ai/Self-Audit.md), before the tag; it asks GitHub
# through the gh command.
task_release_known_issues() {
    [ $# -le 1 ] || die "release-known-issues takes a repository (owner/name)"
    release_tool known-issues --root "$ROOT" "$@"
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
    local version='' dir='' arg step reason status archive source prior='' prior_ref='' earlier
    local -a package
    package=()
    RELEASE_SKIP=
    while [ $# -gt 0 ]; do
        arg=$1
        case $arg in
            --version | --dir | --skip | --prior-binary | --prior-ref)
                [ $# -ge 2 ] || die "$arg needs a value"
                case $arg in
                    --version) version=$2 ;;
                    --dir) dir=$(abs_path "$2") ;;
                    --skip) RELEASE_SKIP=$2 ;;
                    --prior-binary) prior=$(abs_path "$2") ;;
                    --prior-ref) prior_ref=$2 ;;
                esac
                shift
                ;;
            --lite | --debug | --release | --enterprise | --nobuild) package+=("$arg") ;;
            *) die "unknown argument $arg (release-test takes --version, --skip, --dir, --prior-binary, --prior-ref and a package option)" ;;
        esac
        shift
    done
    for step in ${RELEASE_SKIP//,/ }; do
        case " $RELEASE_TEST_STEPS " in
            *" $step "*) ;;
            *) die "no step $step to skip: $RELEASE_TEST_STEPS" ;;
        esac
    done
    # a release's ML helper has candle's Vulkan (plans/archive/Candle-Vulkan.md VK2, RH5): refused before hours of suites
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
    # the limits on one client, against a server of their own that is not on loopback
    if release_skipped limits; then suite_skip "moq test-limits" "--skip limits"; else
        suite_report_args "moq test-limits" client
        suite "moq test-limits" "$MOQ" test-limits ${package[@]+"${package[@]}"} --nobuild \
            ${SUITE_REPORT_ARGS[@]+"${SUITE_REPORT_ARGS[@]}"}
    fi
    # the model against each frozen release's (F2), and a prior release's binary writing beside this one
    if release_skipped compatibility; then suite_skip "entity compatibility" "--skip compatibility"; else
        suite "entity compatibility" "$MOQ" compat-check ${package[@]+"${package[@]}"} --nobuild
    fi
    earlier=$(compat_earlier "$version")
    if release_skipped old-writers; then suite_skip "old writers" "--skip old-writers"
    elif [ -z "$prior" ] && [ -n "$earlier" ]; then
        # a release frozen before this one has members that may write beside it: its binary must be tried
        suite "old writers" old_writers_missing "$earlier"
    elif [ -z "$prior" ]; then suite_skip "old writers" "no --prior-binary (the prior release's moqui)"; else
        suite "old writers" "$MOQ" old-writers --prior "$prior" ${prior_ref:+--prior-ref "$prior_ref"} \
            ${package[@]+"${package[@]}"} --nobuild
    fi
    if release_skipped acceptance; then suite_skip "acceptance suite" "--skip acceptance"; else
        ACCEPT_NAMES=()
        ACCEPT_SPECS=
        ACCEPT_JUNIT=
        accept_suites
        # the import evidence may not pass by saying what it lacks: a skip fails here
        export MOQUI_REQUIRE_IMPORT_EVIDENCE=1
        accept_cargo_suites
        unset MOQUI_REQUIRE_IMPORT_EVIDENCE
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

# The generated lists of the components' git-mirrors.xml. The desktop app's lock is not committed: it is made as
# deny-apps makes it, then brought up to date from the crates cargo has here, so its own crates are in it.
task_mirror_sets() {
    local arg urls=
    for arg in "$@"; do
        case $arg in
            --check-urls) urls=1 ;;
            --check) ;;
            -*) die "unknown option $arg (mirror-sets takes component names, --check and --check-urls)" ;;
        esac
    done
    need_tool curl
    need_cargo
    if [ -z "$urls" ]; then
        deny_app_ready crates/moqui-desktop
        run_cmd cargo metadata --format-version 1 --offline --all-features \
            --manifest-path "$ROOT/crates/moqui-desktop/Cargo.toml" >/dev/null 2>&1 ||
            warn "the lock of crates/moqui-desktop could not be brought up to date offline: it is read as it is"
    fi
    release_tool mirror-sets --root "$ROOT" "$@"
}

task_release_tag() {
    release_tool tag --root "$ROOT" "$@"
}

# compat_names <snapshot>: the components a snapshot names, one a line.
compat_names() {
    python3 -c 'import json, sys; print("\n".join(json.load(open(sys.argv[1]))["components"]))' "$1"
}

# compat_addons: the add-on components addons.xml names (the release's set, not what is checked out here).
compat_addons() {
    local ADDONS_FILES
    ADDONS_FILES=("$ROOT/addons.xml")
    addons_names component
}

# compat_runtime <dir> <set> [component...]: a disposable runtime of a set's components: base and dev, and for apps
# the named components of runtime/components/addon, each of which must be there.
compat_runtime() {
    local dir=$1 set=$2 name
    shift 2
    rm -rf "$dir"
    mkdir -p "$dir/components/addon" || die "could not make $(rel "$dir")"
    ln -s "$ROOT/runtime/components/base" "$dir/components/base"
    ln -s "$ROOT/runtime/components/dev" "$dir/components/dev"
    cp "$ROOT/runtime/components/components.xml" "$dir/components/"
    cp -R "$ROOT/runtime/conf" "$dir/conf"
    [ "$set" = apps ] || return 0
    for name in "$@"; do
        if [ -e "$ROOT/runtime/components/base/$name" ] || [ -e "$ROOT/runtime/components/dev/$name" ]; then continue; fi
        [ -f "$ROOT/runtime/components/addon/$name/component.xml" ] ||
            die "the apps set names $name, which is not in runtime/components/addon: ./moq component-get"
        ln -s "$ROOT/runtime/components/addon/$name" "$dir/components/addon/$name"
    done
}

# compat_lint <set> <flag> <file> [more lint arguments]: moqui lint --entities with the flag on the set's disposable
# runtime, with the add-ons the snapshot names (--compare) or addons.xml names (--snapshot).
compat_lint() {
    local set=$1 flag=$2 file=$3 runtime="$ROOT/target/compat/$1" line
    local -a names
    shift 3
    names=()
    if ! dry_run && [ "$set" = apps ]; then
        if [ "$flag" = --compare ]; then
            while IFS= read -r line; do names+=("$line"); done < <(compat_names "$file")
        else
            while IFS= read -r line; do names+=("$line"); done < <(compat_addons)
        fi
    fi
    dry_run || compat_runtime "$runtime" "$set" ${names[@]+"${names[@]}"}
    run_cmd env MOQUI_RUNTIME="$runtime" MOQUI_SHARED_RUNTIME=off "$COMPAT_BIN" lint --entities "$flag" "$file" "$@"
}

# compat_required <version>: whether a snapshot must be there: a release is tagged (v*), or the version is past 0.1.0,
# the release that freezes the first. A prerelease freezes nothing: its tag (v0.1.0-rc1) does not count, and its version
# counts as its release's.
compat_required() {
    local version=${1%%-*}
    [ -n "$(git -C "$ROOT" tag -l 'v*' 2>/dev/null | grep -v -e - | head -1)" ] && return 0
    [ "$version" != 0.1.0 ] &&
        [ "$(printf '%s\n%s\n' 0.1.0 "$version" | sort -t. -k1,1n -k2,2n -k3,3n | tail -1)" = "$version" ]
}

# compat_earlier <version>: the releases frozen in compatibility/ other than this one, space separated.
compat_earlier() {
    local snapshot name found=''
    for snapshot in "$ROOT/$COMPAT_DIR"/*/; do
        [ -d "$snapshot" ] || continue
        name=$(basename "$snapshot")
        [ "$name" = "$1" ] || found="${found:+$found }$name"
    done
    printf '%s\n' "$found"
}

# old_writers_missing <versions>: release-test's old-writers step when a release is frozen and no prior binary given.
old_writers_missing() {
    warn "compatibility/ holds $1, whose members may write beside this release: give --prior-binary (its moqui)"
    return 1
}

task_compat_check() {
    local dir="$ROOT/$COMPAT_DIR" sets=$COMPAT_SETS freeze='' version='' set snapshot found='' status=0
    OPT_PACKAGE=
    OPT_NOBUILD=
    while [ $# -gt 0 ]; do
        case $1 in
            --set)
                [ $# -ge 2 ] || die "--set needs framework or apps"
                sets=${2//,/ }
                shift
                ;;
            --dir)
                [ $# -ge 2 ] || die "--dir needs a directory"
                dir=$(abs_path "$2")
                shift
                ;;
            --freeze)
                freeze=1
                if [ $# -ge 2 ] && [ "${2#-}" = "$2" ]; then
                    version=$2
                    shift
                fi
                ;;
            --lite) set_package lite ;;
            --debug) set_package debug ;;
            --release) set_package release ;;
            --enterprise) set_package enterprise ;;
            --nobuild) OPT_NOBUILD=1 ;;
            *) die "unknown argument $1 (compat-check takes --set, --dir, --freeze [version] and a package option)" ;;
        esac
        shift
    done
    for set in $sets; do
        case " $COMPAT_SETS " in *" $set "*) ;; *) die "no set $set: $COMPAT_SETS" ;; esac
    done
    if [ -n "$freeze" ]; then
        [ -n "$version" ] || version=$(workspace_version)
        [ -n "$version" ] || die "no [workspace.package] version in Cargo.toml: give the version"
        for set in $sets; do
            [ ! -e "$dir/$version/$set.json" ] || die "$(rel "$dir/$version/$set.json") is frozen already: a snapshot is never written again"
        done
        case " $sets " in
            *" framework "*) ;;
            *) [ -f "$dir/$version/framework.json" ] || dry_run ||
                die "freeze the framework set first: apps.json holds only what differs from it" ;;
        esac
        COMPAT_BIN=$(moqui_binary "${OPT_PACKAGE:-release}") || exit 1
        run_cmd mkdir -p "$dir/$version" || die "could not make $(rel "$dir/$version")"
        # the framework first: apps.json holds only the entities that differ from framework.json beside it
        for set in $COMPAT_SETS; do
            case " $sets " in *" $set "*) ;; *) continue ;; esac
            info "Freezing the $set model of $version in $(rel "$dir/$version/$set.json")"
            if [ "$set" = apps ]; then
                compat_lint apps --snapshot "$dir/$version/apps.json" --base "$dir/$version/framework.json" ||
                    die "the apps snapshot failed"
            else
                compat_lint "$set" --snapshot "$dir/$version/$set.json" || die "the $set snapshot failed"
            fi
        done
        info "Commit $(rel "$dir/$version") with the release: compat-check compares every later model with it"
        return 0
    fi
    for snapshot in "$dir"/*/*.json; do
        [ -f "$snapshot" ] && found=1 && break
    done
    if [ -z "$found" ]; then
        version=$(workspace_version)
        if compat_required "$version"; then
            warn "Entity compatibility: no snapshot in $(rel "$dir")/, though a release was made (a v* tag, or version $version past 0.1.0): freeze it (./moq compat-check --freeze <version>)"
            return 1
        fi
        info "Entity compatibility: no snapshot yet in $(rel "$dir")/ (the release of 0.1.0 freezes the first: ./moq compat-check --freeze)"
        return 0
    fi
    COMPAT_BIN=$(moqui_binary "${OPT_PACKAGE:-release}") || exit 1
    for snapshot in "$dir"/*/; do
        for set in $sets; do
            [ -f "$snapshot$set.json" ] || continue
            heading "== the $set model against $(rel "$snapshot$set.json")"
            compat_lint "$set" --compare "$snapshot$set.json" || status=1
        done
    done
    return $status
}

task_old_writers() {
    local prior='' ref='' version apps=''
    local -a pass
    OPT_PACKAGE=
    OPT_NOBUILD=
    while [ $# -gt 0 ]; do
        case $1 in
            --prior | --prior-ref | --apps)
                [ $# -ge 2 ] || die "$1 needs a value"
                case $1 in
                    --prior) prior=$(abs_path "$2") ;;
                    --prior-ref) ref=$2 ;;
                    --apps) apps=$2 ;;
                esac
                shift
                ;;
            --lite) set_package lite ;;
            --debug) set_package debug ;;
            --release) set_package release ;;
            --enterprise) set_package enterprise ;;
            --nobuild) OPT_NOBUILD=1 ;;
            *) die "unknown argument $1 (old-writers takes --prior, --prior-ref, --apps and a package option)" ;;
        esac
        shift
    done
    if [ -z "$prior" ]; then
        info "Old writers: no --prior binary given, nothing to run"
        return 0
    fi
    [ -x "$prior" ] || dry_run || die "$prior is not an executable moqui"
    if [ -z "$ref" ]; then
        version=$("$prior" version 2>/dev/null | sed -n 's/^moqui \([^ ]*\) .*/\1/p')
        [ -n "$version" ] || dry_run || die "could not read the version of $prior: give --prior-ref"
        ref=v${version:-0.0.0}
    fi
    git -C "$ROOT" rev-parse --verify -q "$ref^{commit}" >/dev/null || dry_run ||
        die "no $ref in this repository (git fetch --tags), or give --prior-ref"
    COMPAT_BIN=$(moqui_binary "${OPT_PACKAGE:-release}") || exit 1
    pass=()
    [ -z "$apps" ] || pass=(--apps "$apps")
    run_cmd python3 "$ROOT/scripts/data-model/compatibility.py" --old "$prior" --new "$COMPAT_BIN" --old-ref "$ref" \
        ${pass[@]+"${pass[@]}"}
}

# ========== help ==========

help_release_audit() {
    cat <<EOF
Writes release-audit-<version>.md in the current directory: what a Board member checks before a
release (the Governance proposal's Addendum 2) and what a customized build's owner checks before
theirs. The version is the workspace's (Cargo.toml) unless --version names another. It reports:
  Security advisories  cargo deny check advisories for the workspace, the apps' targets and the GPL
                       helper's crates, and ./moq audit-js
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
  Mirror sets          the generated lists of each git-mirrors.xml against the locks, a warning
                       when one is out of date (./moq mirror-sets)
The exit is 1 when a check failed or could not run; the report is written either way. Needs
cargo-deny (cargo install --locked cargo-deny); the advisories and npm audit reach the network.
  ./moq release-audit
  ./moq release-audit --version 2.1.0-acme.3
EOF
}

help_sbom() {
    cat <<EOF
Writes the inventory of the release's third-party components as CycloneDX 1.6 JSON, to
mr-moqui-<version>.cdx.json in the current directory or the file named: each crate the server and the
ML helper link on Linux x86-64 and macOS (Cargo.lock, with its checksum and license), those that only
run while building (scope excluded), every library of the components' MANIFEST.json, the pinned
Postgres, pgvector and OpenSearch, and every crate the locks of the mobile and desktop apps and of the
GPL helper name, with the archives of the helper's FFmpeg. Not a Chromium that is downloaded.
A release has it beside its downloads (./moq release-archives, and the release pipeline in ci.xml).
  ./moq sbom
  ./moq sbom --version 2.1.0-acme.3 dist/acme.cdx.json
EOF
}

help_advisories() {
    cat <<EOF
Lists the security advisories against the crates of the workspace, of the apps and of the GPL helper
(helpers/mr-gpl-helper, cloned when it is not there; without it they are named as not checked, and the
exit is 1), by cargo deny check advisories, each vulnerability with the day that is the goal for its fix: 14 days after its publication
when it is critical, 30 when it is high, by its CVSS 3 score or what the advisory says. One that says
nothing, as about half do, is taken as high and listed as "no score, look at it". The goal for everything
else is the next release. These are goals of a volunteer project, not commitments. As a reminder to the maintainers the exit is 1 when one is past its goal, and with --release
when there is any; CI runs it every night (ci.xml), not on a push. The libraries of npm are
./moq audit-js's.

The crates taken from git forks are looked up by name and version at api.osv.dev. The programs a build
carries or downloads (Postgres, OpenSearch, the browser engines, and the FFmpeg the GPL helper links)
publish their fixes as the newest release of a line: each has 30 days from the day a newer one of its
line came out, or its line ended (endoflife.date), whatever that release fixes. pgvector and the
codecs beside FFmpeg are in no check.
Needs cargo-deny (cargo install --locked cargo-deny), curl and the network.
  ./moq advisories
  ./moq advisories --release
EOF
}

help_release_known_issues() {
    cat <<EOF
Writes the numbers and titles of the project's open issues to
runtime/components/base/framework/docs/Upstream.json, before a release is tagged: a finding of a self
audit (docs/ai/Self-Audit.md) that is like one becomes an addition to it. It asks GitHub through the
gh command, which must be signed in; the repository is moqui/mr-moqui unless one is named.
  ./moq release-known-issues
EOF
}

help_mirror_sets() {
    cat <<EOF
Brings the generated lists of each component's git-mirrors.xml, or of the named components', up to
date with their locks: the sets of git repositories the System application adds as mirrors
(docs/interfaces/Git-Hosting.md). A set with a generated element has one repository line for each
repository its locked packages come from. The packages no line names are looked up: a crate's
repository by cargo metadata, offline, an npm package's in the npm registry. Each new address is
asked for its refs, for the one it is served at, since a mirror follows no redirect. A line whose
package is still locked stays as it is, so one corrected by hand does too; one with no locked
package is dropped, and the packages with no repository go in the element's none. The sets without
a generated element, and the rest of the file, are left alone. Nothing is committed. A package or
address that fails is named, the others are done, and the exit is 1; run it again for those.
  --check       Compare by package name, offline, and write nothing: the locked packages in no
                line and the lines no locked package needs. The exit is 1 when there are any.
                release-audit does this too, as a warning.
  --check-urls  Try the address of every set, the hand-written ones too, a few at a time, and
                name those that fail or redirect
It needs curl, and the crates of the locks in cargo's registry (a build or cargo fetch).
  ./moq mirror-sets
  ./moq mirror-sets --check
  ./moq mirror-sets framework --check-urls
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
  limits       test-limits: the limits on one client, against a server that answers this machine alone
  compatibility  compat-check: the entity model against each frozen release's
  old-writers  old-writers: with --prior-binary FILE (the prior release's moqui; its source is
               --prior-ref, v<its version> by default); without one, not run, or failed once
               compatibility/ holds an earlier release
  acceptance   the suites of accept-all: every test/acceptance spec and the Rust opt-in and ignored
               tests (hours, not minutes); an import evidence test that lacks its Java checkout,
               Java source or prior release fails here rather than skips
               (MOQUI_REQUIRE_IMPORT_EVIDENCE=1)
  clients      the suites of test-clients
  android      scripts/check-android.sh, not run without the Android targets and NDK
  build        build --release, archive --ml-helper-downloads (the helpers' downloads beside it;
               refused before any step runs without a glslc, except on macOS: a
               release's helper has candle's Vulkan), moqui embedded checksum
  source       source-archive (a clean checkout), then scripts/test-source-archive.sh, not run
               without podman or docker and its build image
--skip leaves steps out (--skip acceptance,android). Each step's log, JUnit and test-client output
go under --dir, by default target/release-test/<version>-<time>/. The package option (the Maximal
package by default) and --nobuild are as for test-all.
  ./moq release-test
  ./moq release-test --skip acceptance,source
  ./moq release-test --prior-binary ~/moqui-0.1.0/moqui
EOF
}

help_compat_check() {
    cat <<EOF
Compares the entity model with the model of each release frozen in compatibility/<version>/
(docs/Build-Test.md, Changing the model after 0.1.0): moqui lint --entities --compare, for the framework set
(base and dev; framework.json) and the application set (with the add-ons apps.json names, each of
which must be in runtime/components/addon), each on a disposable runtime under target/compat/. A
snapshot keeps the logical model once (keys, fields and types, required marks, indexes,
relationships) and each dialect's SQL type of each dictionary type and its table options, so a
changed type map or option is caught too; apps.json holds only the entities that differ from
framework.json beside it. It reports a key, type or storage change, a removed entity, field or
index, a new required field, a new unique index, a new foreign key on an existing table or a
changed dialect option, and lists new plain indexes for review; it exits 1 on any of the first.
With no snapshot it says "no snapshot yet" and passes, until a release is made (a v* tag, or a
version past 0.1.0): then it fails. release-test, release-audit and CI's pipelines run it.
--freeze [version] writes the snapshots of the version (the workspace's by default) once, at its
release: the framework set, then the apps set of the add-ons addons.xml names (./moq component-get
first; one that is not there refuses the freeze). Commit compatibility/<version>/ with the release.
  --set framework,apps  the sets (both by default)
  --dir DIR             the snapshots' directory (default compatibility/)
$PACKAGE_OPTIONS_HELP
      --nobuild        Use the binary as it is built
  ./moq compat-check
  ./moq compat-check --set framework --nobuild
  ./moq compat-check --freeze 0.1.0
EOF
}

help_old_writers() {
    cat <<EOF
Runs a prior release's binary beside this one on one disposable database
(scripts/data-model/compatibility.py; docs/Build-Test.md, Changing the model after 0.1.0): the prior
release makes the database from its own framework and application components (the --prior-ref
tree of this repository and of each add-on's, v<its version> by default), this binary upgrades it,
the prior one inserts and updates rows of a probe entity that gained a field and a deprecation;
after a save-db and load-save of the result, this binary loads its seed data (seed, seed-initial
and install) and the prior one loads its own again into the upgraded tables. It runs under
target/data-model/ and exits 1 on a write the older release could not make. Without --prior it
does nothing. release-test runs it with --prior-binary, and fails without one once compatibility/
holds an earlier release.
  --prior FILE      the prior release's moqui
  --prior-ref REF   the git ref of its source (default v<its version>; git fetch --tags first, in
                    each add-on's repository too)
  --apps LIST       the add-ons to run beside the framework, or none (default: every one of
                    runtime/components/addon, each of which must have the ref)
$PACKAGE_OPTIONS_HELP
      --nobuild        Use the binary as it is built
  ./moq old-writers --prior ~/moqui-0.1.0/moqui
EOF
}

help_release_version() {
    cat <<EOF
Sets a version in each place a release keeps one (the Governance proposal's Addendum 2, step 2):
with no component names, the framework and every add-on addons.xml lists, in step: the workspace's
[workspace.package] version, the app crates outside it and tauri.conf.json, the helpers' Cargo.toml,
each component.xml, every depends-on naming a changed component, and addons.xml; with names, only
those components, their depends-on and their addons.xml lines. An add-on addons.xml does not list is
not in the release and is left as it is. The version can be a prerelease (1.0.0-rc1). Each edit changes the one value in place and fails when it is not there. The locks that exist are then
brought up to date (cargo metadata, offline). Nothing is committed: read the diffs and commit in
each repository just before tagging. --check lists the changes without writing them.
  ./moq release-version 1.0.0 --check
  ./moq release-version 1.0.0
  ./moq release-version 1.0.0-rc1
  ./moq release-version 1.0.0-head     between releases: the git head leading up to 1.0.0
  ./moq release-version 1.0.1 mr-mantle
EOF
}

help_release_tag() {
    cat <<EOF
Tags v<version> (the workspace's, or --version) in each repository at that version: the root, the
helpers and the components addons.xml lists whose component.xml has it (the Governance proposal's
Addendum 2, step 3). A major or minor release (patch 0) also gets its release<major>.<minor> branch at
the tag; a prerelease (1.0.0-rc1) gets only the tag, and the git head's version (1.0.0-head) is refused. It refuses, tagging nothing, unless the version checks of release-audit pass and each of those
repositories is clean, on its default branch, even with its upstream (as of the last fetch: run
./moq git fetch first), and without the tag or branch yet. Each tag's message is the repository's
name and version and its ReleaseNotes.md section. --sign makes signed tags (git tag -s). Nothing is
pushed without --push, which pushes the tag and branch of each repository; a v tag starts CI's
release pipeline.
  ./moq release-tag
  ./moq release-tag --push
EOF
}

# ========== release-archives ==========

# The release's downloads (docs/Downloads.md, docs/Build-Test.md "Release archives"): the files, by the parts that make
# them and the system each is made on. Every other system, package or option is built from the source archive.
RELEASE_ARCHIVE_PARTS='source server desktop android'
# A Firebase project's file, with which the Android app is built with Firebase (gen/android/app/build.gradle.kts).
RELEASE_FIREBASE=crates/moqui-mobile/gen/android/app/google-services.json

# The newest glibc symbol version a Linux binary of the release may need: Ubuntu 24.04's. The build image (Debian 13)
# makes binaries that need 2.39 at most; one built on a newer host (Ubuntu 26.04: 2.43) does not start there.
RELEASE_GLIBC_MAX=2.39

# Whose release it is (./moq signing, docs/Signed-Builds.md): the start of its files' names, the name its key signs under
# and the use it signs for (ssh-keygen -Y), the file with its public key, and the file with the addresses that have it.
# The project's own, unless MOQUI_RELEASE_NAME names another's, which then has files of its own or none.
release_name() { printf '%s\n' "${MOQUI_RELEASE_NAME:-mr-moqui}"; }
release_is_ours() { [ "$(release_name)" = mr-moqui ]; }
release_signer() { printf '%s\n' "${MOQUI_RELEASE_SIGNER:-$(release_name)}"; }
release_namespace() { printf '%s-release\n' "$(release_name)"; }
release_signers_file() {
    if [ -n "${MOQUI_RELEASE_SIGNERS:-}" ]; then
        printf '%s\n' "$MOQUI_RELEASE_SIGNERS"
    elif release_is_ours; then
        printf '%s\n' "$ROOT/docs/release-signers"
    else
        printf 'the file MOQUI_RELEASE_SIGNERS names\n'
    fi
}
release_homes_file() {
    if [ -n "${MOQUI_RELEASE_HOMES:-}" ]; then
        printf '%s\n' "$MOQUI_RELEASE_HOMES"
    elif release_is_ours; then
        printf '%s\n' "$ROOT/docs/release-homes"
    else
        printf 'the file MOQUI_RELEASE_HOMES names\n'
    fi
}

# release_archive_files <version> [linux|macos]: the release's file names, one a line, all of them or one system's.
release_archive_files() {
    local version=$1 system=${2:-} name
    name=$(release_name)
    if [ "$system" != macos ]; then
        printf '%s\n' "$name-$version-source.tar.gz" "$name-$version.cdx.json" "$name-$version-linux-x86_64.tar.gz" \
            "moqui-ml-helper-$version-linux-x86_64-vulkan.tar.gz" "$name-desktop-$version-linux-x86_64.flatpak" \
            "$name-mobile-$version-android.apk"
    fi
    if [ "$system" != linux ]; then
        printf '%s\n' "$name-$version-macos-aarch64.tar.gz" "$name-desktop-$version-macos-aarch64.dmg"
    fi
}

# release_archives_repos: the repositories of the release: the root's, those of the add-ons addons.xml names, and the
# GPL helper's, whose program and source the archives carry; one a line.
release_archives_repos() {
    local name
    printf '%s\n' "$ROOT"
    while IFS= read -r name; do
        printf '%s\n' "$ROOT/runtime/components/addon/$name"
    done < <(compat_addons)
    gpl_helper_dir
}

# release_archives_ready <version> <untagged>: each add-on of addons.xml and the GPL helper checked out, and each
# repository of the release clean and at its tag v<version>, with nothing of another beside them that would be packed
# too; with <untagged> (a rehearsal) a repository not at the tag, with changes, or with no git to tell by (an unpacked
# zip), is a warning (SEC-SUP-201).
release_archives_ready() {
    local version=$1 untagged=$2 name repo tag
    while IFS= read -r name; do
        [ -f "$ROOT/runtime/components/addon/$name/component.xml" ] ||
            die "addons.xml names $name, which is not in runtime/components/addon: ./moq component-get $name"
    done < <(compat_addons)
    while IFS= read -r repo; do
        if [ ! -e "$repo/.git" ]; then
            if [ -n "$untagged" ]; then warn "$(rel "$repo") is no git clone: a rehearsal goes on"; else
                die "$(rel "$repo") is no git clone, so nothing says what is in it: clone it at v$version (./moq component-get --tag v$version, or ./moq build for the GPL helper)"
            fi
            continue
        fi
        if [ -n "$(git -C "$repo" status --porcelain 2>/dev/null)" ]; then
            if [ -n "$untagged" ]; then warn "$(rel "$repo") has changes: a rehearsal goes on"; else
                die "$(rel "$repo") has changes: a release is made from clean repositories (./moq git-status)"
            fi
        fi
        tag=$(git -C "$repo" describe --tags --exact-match HEAD 2>/dev/null || true)
        if [ "$tag" != "v$version" ]; then
            if [ -n "$untagged" ]; then warn "$(rel "$repo") is not at v$version${tag:+ (it is at $tag)}: a rehearsal"; else
                die "$(rel "$repo") is not at its tag v$version${tag:+ (it is at $tag)}: ./moq release-tag first, or --untagged for a rehearsal"
            fi
        fi
    done < <(release_archives_repos)
    release_archives_beside "$version" "$untagged"
}

# release_beside <repository> [path...]: what lies in a repository of the release, in the paths given, that git ignores
# and the archives would still pack: a component that addons.xml does not name, a copy of .env, an instance's own file.
# Not the build's output, nor what archive-excludes.txt leaves out of every archive. One path a line, under the root.
release_beside() {
    local repo=$1 line path within addons
    shift
    addons=" $(compat_addons | tr '\n' ' ')"
    while IFS= read -r -d '' line; do
        case $line in '!! '*) path=${line#'!! '} ;; *) continue ;; esac
        path=${path%/}
        [ "$repo" = "$ROOT" ] || path=${repo#"$ROOT"/}/$path
        within=${path#runtime/components/*/*/}
        case $path in
            runtime/components/base/webroot/screen/webroot/libs/* | runtime/components/base/webroot/build/fonts/selected.txt | \
                runtime/components/base/webroot/screen/webroot/js/vault/moqui_vault.wasm | \
                runtime/components/base/webroot/screen/webroot/js/vault/moqui_vault.wasm.json) continue ;;
            runtime/components/addon/*/*) ;;
            # an add-on of the release is looked at as a repository of its own
            runtime/components/addon/*) case $addons in *" ${path##*/} "*) continue ;; esac ;;
        esac
        ! archive_leaves_out "$within" || continue
        printf '%s\n' "$path"
    done < <(git -C "$repo" status --porcelain -z --untracked-files=all --ignored=matching -- "$@" 2>/dev/null)
}

# release_all_beside: release_beside for each repository whose tree the archives pack.
release_all_beside() {
    local repo
    while IFS= read -r repo; do
        [ -e "$repo/.git" ] || continue
        case $repo in
            "$ROOT") release_beside "$repo" runtime/components runtime/conf ;;
            "$ROOT"/runtime/components/*) release_beside "$repo" ;;
        esac
    done < <(release_archives_repos)
}

# release_archives_beside <version> <untagged>: nothing lies beside the release's repositories, in what the archives
# pack, that no tag names; with <untagged> a warning.
release_archives_beside() {
    local version=$1 untagged=$2 path found=''
    while IFS= read -r path; do
        found=$found$'\n'"  $path"
    done < <(release_all_beside)
    [ -n "$found" ] || return 0
    if [ -n "$untagged" ]; then
        warn "not of the release, and in the archives this rehearsal makes:$found"
    else
        die "not of the release, and would go into its archives: move these out of the checkout, or make the release from fresh clones at v$version:$found"
    fi
}

# release_glibc_needed <file>: the newest GLIBC_ symbol version an ELF file needs, or nothing.
release_glibc_needed() {
    readelf --dyn-syms --wide "$1" 2>/dev/null | grep -o 'GLIBC_[0-9][0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -1
}

# release_glibc_check <file or directory>...: each ELF file in them needs no glibc newer than RELEASE_GLIBC_MAX.
release_glibc_check() {
    local path file needed checked=0
    command -v readelf >/dev/null 2>&1 || die "readelf (binutils) checks the Linux binaries' glibc"
    for path in "$@"; do
        while IFS= read -r -d '' file; do
            [ "$(head -c 4 "$file" 2>/dev/null | od -An -c | tr -d ' \n')" = '177ELF' ] || continue
            needed=$(release_glibc_needed "$file")
            checked=$((checked + 1))
            [ -z "$needed" ] || [ "$(printf '%s\n' "$needed" "$RELEASE_GLIBC_MAX" | sort -V | tail -1)" = "$RELEASE_GLIBC_MAX" ] ||
                die "$(rel "$file") needs glibc $needed, newer than $RELEASE_GLIBC_MAX (Ubuntu 24.04): build it in the build image (podman/build.sh --run-in-build-image)"
        done < <(find "$path" -type f -print0)
    done
    [ "$checked" -gt 0 ] || die "no Linux binary to check in $*"
    info "glibc: $checked binaries need $RELEASE_GLIBC_MAX or older"
}

# release_in_image <command...>: run a command in the build image (podman/build.sh --run-in-build-image), whose target
# directory is target/build-image.
release_in_image() {
    run_cmd "$ROOT/podman/build.sh" --run-in-build-image "$@" || die "in the build image: $* failed"
}

# release_archives_linux_server <version> <dir>: the server archive and the ML helper's download, built and archived in
# the build image, their binaries' glibc checked, and moqui started on Debian 13.
release_archives_linux_server() {
    local version=$1 dir=$2 stage=$ROOT/target/build-image/release-archives name engine
    run_cmd rm -rf "$stage" && run_cmd mkdir -p "$stage" || die "could not make $(rel "$stage")"
    release_in_image ./moq build --release
    release_in_image ./moq archive --nobuild --tgz --no-data --no-downloads --ml-helper-downloads \
        "/src/target/release-archives/$(release_name)-$version-linux-x86_64.tar.gz"
    release_glibc_check "$ROOT/target/build-image/release/moqui" "$ROOT/target/build-image/release/moqui-ml-helper" \
        $([ -f "$ROOT/target/build-image/release/moqui-gpl-helper" ] && echo "$ROOT/target/build-image/release/moqui-gpl-helper")
    if command -v podman >/dev/null 2>&1; then engine=podman; else engine=docker; fi
    run_cmd "$engine" run --rm -v "$ROOT/target/build-image/release/moqui:/moqui:ro" docker.io/library/debian:13-slim \
        /moqui version || die "the release's moqui does not start on Debian 13"
    for name in "$(release_name)-$version-linux-x86_64.tar.gz" "moqui-ml-helper-$version-linux-x86_64-vulkan.tar.gz"; do
        [ -f "$stage/$name" ] || die "the build image made no $name (in $(rel "$stage"))"
        run_cmd mv -f "$stage/$name" "$dir/$name" || die "could not move $name"
    done
}

# release_archives_linux_desktop <version> <dir>: the desktop app's Flatpak. The app is built in the build image as Tauri's
# .deb, the glibc of every binary in its tree checked, and the tree packed here (desktop_flatpak): flatpak-builder has a
# sandbox of its own, which a container does not let it make.
release_archives_linux_desktop() {
    local version=$1 dir=$2 bundle=$ROOT/target/build-image/release/bundle/deb tree
    tree=$(desktop_deb_tree "$bundle" "$version")
    # an earlier build's is not taken for this one's
    run_cmd rm -rf -- "${tree%/data}" || die "could not remove the last build of $version"
    # the image has neither this environment nor the settings file: whose app it is goes along
    local setting
    local -a identity
    identity=()
    for setting in MOQUI_SIGNING_MAKER MOQUI_DESKTOP_APP_ID MOQUI_DESKTOP_APP_NAME MOQUI_RELEASE_REPO; do
        [ -z "${!setting+set}" ] || identity+=("$setting=${!setting}")
    done
    release_in_image ${identity[@]+env "${identity[@]}"} ./moq desktop build --bundles deb
    if ! dry_run; then
        [ -d "$tree" ] || die "the build image left no tree of the app's .deb of $version ($(rel "$tree"))"
        release_glibc_check "$tree"
    fi
    desktop_flatpak "$tree" "$dir/$(release_name)-desktop-$version-linux-x86_64.flatpak" "$version"
}

# release_archives_android <version> <dir>: the Android app's universal APK, signed with the development key unless a
# production key is set (./moq signing).
release_archives_android() {
    local version=$1 dir=$2 reason apk
    reason=$(android_unready)
    [ -z "$reason" ] || die "the Android app is not built here: $reason (--skip android, and build it where it can be)"
    [ "$(signing_android_kind)" != none ] ||
        die "MOQUI_ANDROID_KEYSTORE=none builds an unsigned APK, which does not install: leave it out, or --skip android"
    run_cmd "$MOQ" android build --release --apk || die "./moq android build --release --apk failed"
    apk=$ROOT/crates/moqui-mobile/gen/android/app/build/outputs/apk/universal/release/app-universal-release.apk
    [ -f "$apk" ] || die "no universal APK at $(rel "$apk")"
    run_cmd cp -f "$apk" "$dir/$(release_name)-mobile-$version-android.apk" || die "could not copy $(rel "$apk")"
}

# release_archives_macos <part> <version> <dir>: the server archive, or the desktop app's dmg (signed ad hoc unless
# the APPLE_ variables are set).
release_archives_macos() {
    local part=$1 version=$2 dir=$3 dmg
    case $part in
        server)
            run_cmd "$MOQ" build --release || die "./moq build --release failed"
            run_cmd "$MOQ" archive --nobuild --tgz --no-data --no-downloads "$dir/$(release_name)-$version-macos-aarch64.tar.gz" ||
                die "./moq archive failed"
            ;;
        desktop)
            # an earlier build's is not taken for this one's
            run_cmd rm -f "$ROOT"/target/release/bundle/dmg/*_"$version"_aarch64.dmg || die "could not remove the last dmg of $version"
            run_cmd "$MOQ" desktop build --bundles dmg || die "./moq desktop build failed"
            dmg=$(ls -t "$ROOT"/target/release/bundle/dmg/*_"$version"_aarch64.dmg 2>/dev/null | head -1)
            [ -n "$dmg" ] || die "no dmg of $version in target/release/bundle/dmg"
            run_cmd cp -f "$dmg" "$dir/$(release_name)-desktop-$version-macos-aarch64.dmg" || die "could not copy $(rel "$dmg")"
            ;;
    esac
}

# release_torrent_files <version>: the files of a release that get a torrent: all but the inventory, which is small.
release_torrent_files() {
    release_archive_files "$1" | grep -v '\.cdx\.json$'
}

# release_archives_torrents <dir> <version>: <file>.torrent beside each file of the release, with the release's homes as
# its web seeds (docs/release-homes). None while there is one home: such a torrent adds no address to the download it
# names, and a slow one from GitHub alone can stop for good in some clients, once GitHub's link to the file has expired
# (plans/Distribution.md).
release_archives_torrents() {
    local dir=$1 version=$2 name home
    local -a seeds files
    seeds=() files=()
    # none of an earlier run stays
    while IFS= read -r name; do
        rm -f "$dir/$name.torrent"
        files+=("$dir/$name")
    done < <(release_torrent_files "$version")
    while IFS= read -r home; do seeds+=(--web-seed "$home"); done < <(release_homes "$version")
    if [ ${#seeds[@]} -le 2 ]; then
        info "No torrents: $(rel "$(release_homes_file)") lists $([ ${#seeds[@]} -eq 0 ] && echo 'no home' || echo 'one home'), and they are made once it lists two"
        return 0
    fi
    release_tool torrent "${seeds[@]}" "${files[@]}" || die "not signed: the torrents could not be made"
    for name in "${files[@]}"; do
        [ -s "$name.torrent" ] || die "not signed: no $(rel "$name.torrent") was made"
    done
}

# release_archives_sums <dir> <version>: <file>.sha256 for each file of the release there, and SHA256SUMS of them all, with
# the torrents that are there.
release_archives_sums() {
    local dir=$1 version=$2 name
    : >"$dir/SHA256SUMS"
    while IFS= read -r name; do
        [ -f "$dir/$name" ] || continue
        sha256_line "$dir/$name" >"$dir/$name.sha256"
        cat "$dir/$name.sha256" >>"$dir/SHA256SUMS"
    done < <(release_archive_files "$version")
    while IFS= read -r name; do
        [ ! -f "$dir/$name.torrent" ] || sha256_line "$dir/$name.torrent" >>"$dir/SHA256SUMS"
    done < <(release_torrent_files "$version")
}

# release_signers: the file with the release's public key, when it has one.
release_signers() {
    local file
    file=$(release_signers_file)
    grep -q '^[^#[:space:]]' "$file" 2>/dev/null && printf '%s\n' "$file"
}

# release_archives_verify <dir>: SHA256SUMS.sig there is the release key's signature of SHA256SUMS. Non-zero with
# what is wrong on standard output.
release_archives_verify() {
    local dir=$1 signers
    signers=$(release_signers) || { printf '%s has no public key\n' "$(rel "$(release_signers_file)")"; return 1; }
    [ -f "$dir/SHA256SUMS.sig" ] || { printf 'no SHA256SUMS.sig\n'; return 1; }
    ssh-keygen -Y verify -f "$signers" -I "$(release_signer)" -n "$(release_namespace)" -s "$dir/SHA256SUMS.sig" \
        <"$dir/SHA256SUMS" 2>&1 >/dev/null
}

# release_archives_sign <dir> <version> <key>: once all the release's files are there and match, their torrents, SHA256SUMS
# of them all and its signature by the SSH key <key> (a private key file, or the public key of one an agent holds),
# SHA256SUMS.sig (SEC-SUP-203).
release_archives_sign() {
    local dir=$1 version=$2 key=$3 said
    command -v ssh-keygen >/dev/null 2>&1 || die "ssh-keygen (OpenSSH 8.0 or later) signs the release"
    [ -f "$key" ] || die "--sign: no key file $key"
    need_cargo # for the torrents: said before the signature that is there goes
    if dry_run; then
        info "Would check the release in $(rel "$dir"), make its torrents and SHA256SUMS, and sign that with $key"
        return 0
    fi
    rm -f "$dir/SHA256SUMS.sig"
    (release_archives_check "$dir" "$version") || die "not signed: every file of the release must be there and match"
    release_archives_torrents "$dir" "$version"
    release_archives_sums "$dir" "$version"
    ssh-keygen -Y sign -f "$key" -n "$(release_namespace)" "$dir/SHA256SUMS" || die "ssh-keygen could not sign SHA256SUMS"
    if said=$(release_archives_verify "$dir"); then
        info "Signed: $(rel "$dir")/SHA256SUMS.sig, which $(rel "$(release_signers_file)") verifies"
    else
        rm -f "$dir/SHA256SUMS.sig"
        die "the signature does not verify, so it is removed: ${said:-ssh-keygen refused it}. $(rel "$(release_signers_file)") needs the key's line: $(release_signer) namespaces=\"$(release_namespace)\" <the public key>"
    fi
}

# release_archives_notes <dir> <version> <untagged>: DOWNLOADS.md, docs/Downloads.md with the version and the commit. A
# release of someone else's has their page (MOQUI_RELEASE_DOWNLOADS, with <version> in it), or a line that says whose it
# is: the project's page is about the project's builds.
release_archives_notes() {
    local dir=$1 version=$2 untagged=$3 commit page=${MOQUI_RELEASE_DOWNLOADS:-}
    commit=$(git -C "$ROOT" rev-parse HEAD)
    if [ -n "$page" ]; then
        sed "s/<version>/$version/g" "$page" >"$dir/DOWNLOADS.md" || die "could not read MOQUI_RELEASE_DOWNLOADS, $page"
        return
    elif ! release_is_ours; then
        {
            printf '# %s %s\n\n' "$(release_name)" "$version"
            printf 'Made%s from MR Moqui, which is open source (https://github.com/moqui/mr-moqui), at commit %s. It is not a\n' \
                "${MOQUI_SIGNING_MAKER:+ by $MOQUI_SIGNING_MAKER}" "$commit"
            printf 'release of the MR Moqui project, which has not checked it.\n'
        } >"$dir/DOWNLOADS.md"
        return
    fi
    {
        printf '<!-- MR Moqui %s, commit %s -->\n' "$version" "$commit"
        if [ -n "$untagged" ]; then
            printf '\n> A rehearsal, not a release: made at commit %s, which is not the tag v%s.\n\n' "$commit" "$version"
        fi
        sed -e '/^`<version>` below is/d' -e "s/<version>/$version/g" \
            -e 's|](\.\./\([A-Za-z][A-Za-z/-]*\.md\)|](https://github.com/moqui/mr-moqui/blob/v'"$version"'/\1|g' -e 's|](\([A-Za-z][A-Za-z/-]*\.md\)|](https://github.com/moqui/mr-moqui/blob/v'"$version"'/docs/\1|g' \
            "$ROOT/docs/Downloads.md"
    } >"$dir/DOWNLOADS.md"
}

# release_archives_check <dir> <version>: each file of the release there, matching its .sha256, and a signature there
# is the release key's, over sums that name every file; exit 1 naming what is missing or does not match.
release_archives_check() {
    local dir=$1 version=$2 name sum said missing=0 bad=0
    [ -d "$dir" ] || die "no directory $dir"
    while IFS= read -r name; do
        if [ ! -f "$dir/$name" ]; then
            printf '  missing   %s\n' "$name"
            missing=$((missing + 1))
            continue
        fi
        sum=$(sha256_line "$dir/$name")
        if [ -f "$dir/$name.sha256" ] && [ "$sum" = "$(cat "$dir/$name.sha256")" ]; then
            printf '  ok        %s\n' "$name"
        else
            printf '  mismatch  %s (no .sha256, or another sum)\n' "$name"
            bad=$((bad + 1))
        fi
    done < <(release_archive_files "$version")
    [ -f "$dir/DOWNLOADS.md" ] || { printf '  missing   DOWNLOADS.md\n'; missing=$((missing + 1)); }
    if [ ! -f "$dir/SHA256SUMS.sig" ]; then
        printf '  unsigned  SHA256SUMS (./moq release-archives --sign <key> --dir %s)\n' "$(rel "$dir")"
    elif ! said=$(release_archives_verify "$dir"); then
        printf '  mismatch  SHA256SUMS.sig (%s)\n' "${said:-not by the release key}"
        bad=$((bad + 1))
    else
        while IFS= read -r name; do
            grep -qxF "$(cat "$dir/$name.sha256" 2>/dev/null)" "$dir/SHA256SUMS" && continue
            printf '  mismatch  SHA256SUMS (signed without %s as it is here)\n' "$name"
            bad=$((bad + 1))
        done < <(release_archive_files "$version")
        while read -r sum name; do
            case $name in *.torrent) ;; *) continue ;; esac
            if [ ! -f "$dir/$name" ]; then
                printf '  missing   %s\n' "$name"
                missing=$((missing + 1))
            elif [ "$(sha256_line "$dir/$name")" = "$sum  $name" ]; then
                printf '  ok        %s\n' "$name"
            else
                printf '  mismatch  %s (another sum than the one signed)\n' "$name"
                bad=$((bad + 1))
            fi
        done <"$dir/SHA256SUMS"
        printf '  signed    SHA256SUMS\n'
    fi
    if [ "$missing" -gt 0 ] || [ "$bad" -gt 0 ]; then
        printf 'release-archives %s: %d missing, %d not matching their sums, in %s\n' "$version" "$missing" "$bad" "$(rel "$dir")"
        exit 1
    fi
    printf 'release-archives %s: all %d files, in %s\n' "$version" "$(release_archive_files "$version" | wc -l | tr -d ' ')" "$(rel "$dir")"
}

# release_homes <version>: the addresses with the files of a release (docs/release-homes), in the order to try them, one a
# line with no slash at its end. runtime/conf/demo-server/build.sh reads the list the same way.
release_homes() {
    awk -v version="$1" '/^[^#[:space:]]/ { gsub(/<version>/, version); sub(/[\/[:space:]]*$/, ""); print }' \
        "$(release_homes_file)" 2>/dev/null
}

# release_home_get <curl's options> <url>: a file of a home. It fails when nothing comes for a minute, and is not tried
# again, as what came of it may have gone down a pipe.
release_home_get() {
    curl -fsSL --connect-timeout 20 --speed-limit 1 --speed-time 60 "$@"
}

# release_home_sum <url>: the SHA-256 of a file of a home, read as it comes and kept nowhere.
release_home_sum() {
    if command -v sha256sum >/dev/null 2>&1; then
        release_home_get "$1" | sha256sum | awk '{print $1}'
    else
        release_home_get "$1" | shasum -a 256 | awk '{print $1}'
    fi
}

# release_home_file <home> <name> <sum>: one file there, against its sum in the list; whether it is served by parts, which
# a resumed download and a torrent's web seed need; and its .sha256, which a torrent has none of. One line; it starts with
# ok when nothing is wrong. Needs pipefail.
release_home_file() {
    local url=$1/$2 got
    if ! got=$(release_home_sum "$url"); then
        printf 'missing   %s\n' "$2"
    elif [ "$got" != "$3" ]; then
        printf 'mismatch  %s (another sum than in SHA256SUMS)\n' "$2"
    # a server that ignores the range sends more than the one byte, which stops curl with an error
    elif ! got=$(release_home_get -r 0-0 --max-filesize 1 -o /dev/null -w '%{size_download}' "$url") || [ "$got" != 1 ]; then
        printf 'no parts  %s (a Range request is not answered with that range)\n' "$2"
    elif [ "${2%.torrent}" != "$2" ]; then
        printf 'ok        %s\n' "$2"
    elif ! got=$(release_home_get --max-filesize 1000 "$url.sha256"); then
        printf 'missing   %s.sha256\n' "$2"
    elif [ "$got" != "$3  $2" ]; then
        printf 'mismatch  %s.sha256 (another sum than in SHA256SUMS)\n' "$2"
    else
        printf 'ok        %s\n' "$2"
    fi
}

# release_home_check <home> <version> <dir>: SHA256SUMS there, its signature by the release's key, a line in it for every
# file of the release and none for another, and each of those files, read whole, several at a time. <dir> is empty, and
# this home's alone: a signature another home left there would be taken for this one's. Non-zero when anything is wrong.
release_home_check() {
    local home=$1 version=$2 dir=$3 name sum said bad=0
    printf '%s\n' "$home"
    if ! release_home_get -o "$dir/SHA256SUMS" "$home/SHA256SUMS"; then
        printf '  missing   SHA256SUMS\n'
        return 1
    fi
    release_home_get -o "$dir/SHA256SUMS.sig" "$home/SHA256SUMS.sig" || rm -f "$dir/SHA256SUMS.sig"
    if said=$(release_archives_verify "$dir"); then
        printf '  signed    SHA256SUMS\n'
    else
        printf '  unsigned  SHA256SUMS (%s)\n' "${said:-not by the release key}"
        bad=1
    fi
    if ! release_home_get -o /dev/null "$home/DOWNLOADS.md"; then
        printf '  missing   DOWNLOADS.md\n'
        bad=1
    fi
    while IFS= read -r name; do
        awk -v name="$name" '$2 == name { found = 1 } END { exit !found }' "$dir/SHA256SUMS" && continue
        printf '  missing   %s (not in SHA256SUMS)\n' "$name"
        bad=1
    done < <(release_archive_files "$version")
    # only the names a release has are asked for: a list no one signed can say anything
    { release_archive_files "$version"; release_torrent_files "$version" | sed 's/$/.torrent/'; } >"$dir/names"
    awk 'NR == FNR { known[$1] = 1; next } NF == 2 && known[$2] && !seen[$2]++' "$dir/names" "$dir/SHA256SUMS" >"$dir/listed"
    if ! cmp -s "$dir/listed" "$dir/SHA256SUMS"; then
        printf '  mismatch  SHA256SUMS (it has lines that are not of the files of %s)\n' "$version"
        bad=1
    fi
    # by xargs and not as jobs of this shell, which a Ctrl-C would leave running
    export -f release_home_file release_home_get release_home_sum
    xargs -P 16 -n 2 "$BASH" -o pipefail -c 'release_home_file "$0" "$3" "$2" >"$1/$3.said"' "$home" "$dir" <"$dir/listed"
    while read -r sum name; do
        said=$(cat "$dir/$name.said" 2>/dev/null)
        printf '  %s\n' "${said:-missing   $name (it could not be checked)}"
        case $said in ok*) ;; *) bad=1 ;; esac
    done <"$dir/listed"
    return $bad
}

# release_homes_check <version>: release_home_check for each home, and the same SHA256SUMS at all of them: each could be a
# whole signed release, and not the same one. Exit 1 when one has anything missing or wrong.
release_homes_check() (
    version=$1 homes=0 wrong=0 first=
    need_tool curl ssh-keygen
    work=$(mktemp -d "${TMPDIR:-/tmp}/moq-release-homes.XXXXXX") || die "could not make a temp directory"
    trap 'rm -rf "${work:?}"' EXIT
    while IFS= read -r home; do
        homes=$((homes + 1)) bad=0
        dir=$work/$homes
        mkdir "$dir"
        release_home_check "$home" "$version" "$dir" || bad=1
        if [ -z "$first" ]; then
            [ ! -f "$dir/SHA256SUMS" ] || first=$home sums=$dir/SHA256SUMS
        elif [ -f "$dir/SHA256SUMS" ] && ! cmp -s "$sums" "$dir/SHA256SUMS"; then
            printf '  mismatch  SHA256SUMS (another list than at %s)\n' "$first"
            bad=1
        fi
        wrong=$((wrong + bad))
    done < <(release_homes "$version")
    [ "$homes" -gt 0 ] || die "$(rel "$(release_homes_file)") lists no home"
    if [ "$wrong" -gt 0 ]; then
        printf 'release-archives %s: %d of %d homes have something missing or wrong\n' "$version" "$wrong" "$homes"
        exit 1
    fi
    printf 'release-archives %s: all files at %d homes\n' "$version" "$homes"
)

task_release_archives() {
    local version='' dir='' check='' check_homes='' sign='' untagged='' system part
    RELEASE_SKIP=
    while [ $# -gt 0 ]; do
        case $1 in
            --version) version=${2:-} && shift ;;
            --version=*) version=${1#--version=} ;;
            --dir) dir=${2:-} && shift ;;
            --dir=*) dir=${1#--dir=} ;;
            --skip) RELEASE_SKIP=${2:-} && shift ;;
            --skip=*) RELEASE_SKIP=${1#--skip=} ;;
            --check) check=${2:-} && shift ;;
            --check=*) check=${1#--check=} ;;
            --check-homes) check_homes=1 ;;
            --sign) sign=${2:-} && shift ;;
            --sign=*) sign=${1#--sign=} ;;
            --untagged) untagged=1 ;;
            *) die "release-archives: unknown option $1 (./moq help release-archives)" ;;
        esac
        shift
    done
    version=${version:-$(workspace_version)}
    [ -n "$version" ] || die "no version: --version X, or the workspace's in Cargo.toml"
    # whose release it is, and who signs it
    signing_load
    valid_name "$(release_name)" || die "MOQUI_RELEASE_NAME '$(release_name)' may use only letters, digits, '.', '_' and '-'"
    if [ -n "$check" ]; then
        release_archives_check "$check" "$version"
        return
    fi
    if [ -n "$check_homes" ]; then
        release_homes_check "$version"
        return
    fi
    if [ -n "$sign" ]; then
        dir=${dir:-$ROOT/target/release-archives/$version}
        [ -d "$dir" ] || die "no directory $dir"
        release_archives_sign "$dir" "$version" "$sign"
        return
    fi
    for part in ${RELEASE_SKIP//,/ }; do
        case " $RELEASE_ARCHIVE_PARTS " in *" $part "*) ;; *) die "--skip: no part $part ($RELEASE_ARCHIVE_PARTS)" ;; esac
    done
    case "$(uname -s)-$(uname -m)" in
        Linux-x86_64) system=linux ;;
        Darwin-arm64) system=macos ;;
        *) die "the release's files are made on Linux x86-64 and macOS on Apple silicon (docs/Downloads.md); here, build from the source archive" ;;
    esac
    dir=${dir:-$ROOT/target/release-archives/$version}
    # before the builds, which take an hour
    desktop_identity_check
    if [ "$system" = macos ] && [ "$(signing_apple_kind)" = production ]; then
        signing_gate "The desktop app" "$(desktop_app_id)" MOQUI_DESKTOP_APP_ID
    elif [ "$system" = linux ] && ! release_skipped android && [ "${MOQUI_ANDROID_KEYSTORE:-none}" != none ]; then
        (signing_android_ready "The Android app" "${MOQUI_ANDROID_APP_ID:-$SIGNING_ANDROID_ID}" MOQUI_ANDROID_APP_ID) || exit 1
    fi
    if release_is_ours && ! { signing_project_id "$(desktop_app_id)" && signing_project_id "${MOQUI_ANDROID_APP_ID:-$SIGNING_ANDROID_ID}"; }; then
        die "an app in this release has an id of your own, but the files' names (mr-moqui-*) and DOWNLOADS.md would be the" \
            "MR Moqui project's: MOQUI_RELEASE_NAME gives the release a name of its own (docs/Signed-Builds.md)"
    fi
    release_archives_ready "$version" "$untagged"
    # git ignores the file, so a clean clone can have one, and the build takes it without a word
    if [ "$system" = linux ] && release_is_ours && ! release_skipped android && [ -f "$ROOT/$RELEASE_FIREBASE" ]; then
        die "$RELEASE_FIREBASE is here, and a release's APK has no Firebase, which is for custom builds (docs/Build-Test.md, Release builds): move it away, or --skip android"
    fi
    # now, while someone is there to answer or install, not after the server's build
    [ "$system" != macos ] || release_skipped desktop || ask_finder_for_dmg dmg
    [ "$system" != linux ] || release_skipped desktop || need_flatpak_tools
    run_cmd mkdir -p "$dir" || die "could not make $(rel "$dir")"
    dir=$(cd "$dir" && pwd)
    if [ "$system" = linux ]; then
        release_skipped source || run_cmd "$MOQ" source-archive "$dir/$(release_name)-$version-source.tar.gz" ||
            die "./moq source-archive failed"
        release_skipped source || run_cmd "$MOQ" sbom --version "$version" "$dir/$(release_name)-$version.cdx.json" ||
            die "./moq sbom failed"
        release_skipped server || release_archives_linux_server "$version" "$dir"
        release_skipped desktop || release_archives_linux_desktop "$version" "$dir"
        release_skipped android || release_archives_android "$version" "$dir"
    else
        for part in server desktop; do
            release_skipped "$part" || release_archives_macos "$part" "$version" "$dir"
        done
    fi
    release_archives_sums "$dir" "$version"
    release_archives_notes "$dir" "$version" "$untagged"
    info "release-archives $version, made here ($system):"
    while IFS= read -r part; do
        if [ -f "$dir/$part" ]; then printf '  %s\n' "$part"; else printf '  (not made) %s\n' "$part"; fi
    done < <(release_archive_files "$version" "$system")
    info "Copy the other system's files beside them, then: ./moq release-archives --check $(rel "$dir"), and --sign <key> --dir $(rel "$dir")"
}

help_release_archives() {
    cat <<'HELP'
Makes the release's downloads (docs/Downloads.md) on this machine, into target/release-archives/<version>/:

  on Linux x86-64            mr-moqui-<version>-source.tar.gz         ./moq source-archive
                             mr-moqui-<version>.cdx.json              ./moq sbom (with the source part)
                             mr-moqui-<version>-linux-x86_64.tar.gz   ./moq build --release and archive --tgz
                             moqui-ml-helper-<version>-linux-x86_64-vulkan.tar.gz   --no-data --no-downloads
                                                                      --ml-helper-downloads,
                                                                      in the build image (Debian 13's glibc)
                             mr-moqui-desktop-<version>-linux-x86_64.flatpak   ./moq desktop build --bundles deb in the
                                                                      image, packed here with flatpak-builder
                             mr-moqui-mobile-<version>-android.apk    ./moq android build --release --apk, signed with
                                                                      the development key unless a production key is set
  on macOS (Apple silicon)   mr-moqui-<version>-macos-aarch64.tar.gz  ./moq build --release and archive --tgz --no-data
                                                                      --no-downloads
                             mr-moqui-desktop-<version>-macos-aarch64.dmg   ./moq desktop build --bundles dmg (signed ad
                                                                      hoc unless the APPLE_ variables are set)

with <file>.sha256 beside each, SHA256SUMS, and DOWNLOADS.md (docs/Downloads.md with the version and the
commit). Every other system, package or option is built from the source archive.

Each repository of the release (mr-moqui, the add-ons addons.xml names and helpers/mr-gpl-helper, which must
be git clones) must be clean and at its tag v<version> (./moq release-tag), with no other component in
runtime/components and no file git ignores there or in runtime/conf but the build's output (each is named: they
would be packed too, so make a release from fresh clones), unless --untagged. The Linux binaries are built in
localhost/moqui-build (podman/build.sh --build-image --desktop), whose target directory is
target/build-image, and each must need glibc 2.39 (Ubuntu 24.04) or older; the Flatpak needs flatpak,
flatpak-builder and the Flathub remote on this machine (./moq help desktop); the APK needs the Android SDK
(./moq help android), and the project's is made without Firebase (no google-services.json).

The project's own builds are development builds: with no settings, the APK is signed with the development key and
the macOS files ad hoc. A release of your own takes the apps' ids, names and keys from your signing settings
(./moq help signing, docs/Signed-Builds.md), and these:

    MOQUI_RELEASE_NAME        the start of the files' names, in place of mr-moqui; the rest below is then yours too
    MOQUI_RELEASE_SIGNER      the name SHA256SUMS is signed under (default: MOQUI_RELEASE_NAME)
    MOQUI_RELEASE_SIGNERS     the file with that name and your public key, as docs/release-signers has the project's:
                              <signer> namespaces="<name>-release" <public key>
    MOQUI_RELEASE_HOMES       the file with the addresses of your releases, as docs/release-homes has the project's
    MOQUI_RELEASE_DOWNLOADS   your page for DOWNLOADS.md, with <version> in it; without one it says who made the
                              files and that they are no release of the project

Options:
      --version X      The release's version (default: the workspace's, Cargo.toml)
      --dir DIR        Where the files go (default target/release-archives/<version>)
      --skip PARTS     Leave out parts, separated by commas: source, server, desktop, android
      --untagged       A rehearsal: repositories not at the tag or with changes, and what is not of the
                       release beside them, are warnings
      --check DIR      Check that DIR has all the release's files and each matches its .sha256 (after
                       copying the other system's files beside these), and that a SHA256SUMS.sig there is
                       the release key's; exit 1 naming what is missing or wrong
      --check-homes    Check the published release at each address of docs/release-homes, with no local files:
                       SHA256SUMS and its signature, and every file it names, each read whole and kept
                       nowhere; exit 1 naming what is missing or wrong. A release published before a home
                       was added is missing there
      --sign KEY       With every file in the release's directory (--dir): check them, make <file>.torrent
                       of each but the inventory (once docs/release-homes lists two addresses, which are
                       its web seeds; it builds crates/moqui-release, so it needs cargo), write SHA256SUMS
                       of them all and sign it with the SSH key file KEY (ssh-keygen -Y sign), as
                       SHA256SUMS.sig. The public key is in docs/release-signers

Examples:
  ./moq release-archives --untagged --skip android
  ./moq release-archives --check target/release-archives/0.1.0
  ./moq release-archives --check-homes --version 0.1.0
  ./moq release-archives --sign ~/.ssh/mr-moqui-release --dir target/release-archives/0.1.0
HELP
}
