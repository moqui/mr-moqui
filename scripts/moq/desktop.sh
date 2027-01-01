# shellcheck shell=bash
# moq's ./moq desktop, android, clean-desktop and clean-mobile: the Tauri apps' builds, signing, staging and cleaning. Sourced by moq, which holds the task table; bash 3.2, as moq is.

# ========== desktop and android tasks ==========
# The Tauri CLI version the desktop app is built with: the tauri crate's version in crates/moqui-desktop/Cargo.toml.
TAURI_CLI_VERSION=3.0.0-alpha.7

# cargo, and the Tauri CLI of TAURI_CLI_VERSION (on macOS run as cargo-tauri, tauri_cli).
need_tauri_cli() {
    need_cargo
    local version
    version=$(cargo tauri --version 2>/dev/null) \
        || die "the Tauri CLI is not installed: cargo install tauri-cli --version $TAURI_CLI_VERSION --locked"
    [ "${version##* }" = "$TAURI_CLI_VERSION" ] \
        || die "the Tauri CLI is ${version##* }, the app needs $TAURI_CLI_VERSION: cargo install tauri-cli --version $TAURI_CLI_VERSION --locked"
    if [ "$(uname -s)" = Darwin ]; then
        version=$(cargo-tauri tauri --version 2>/dev/null) || die "no cargo-tauri on PATH, the Tauri CLI cargo tauri runs"
        [ "${version##* }" = "$TAURI_CLI_VERSION" ] \
            || die "the cargo-tauri on PATH is ${version##* }, the app needs $TAURI_CLI_VERSION"
    fi
}

# cargo tauri "$@". On macOS the CLI is run as cargo-tauri with CARGO naming scripts/cef-helper-cargo.sh: the bundler
# builds the executable of the CEF helper apps with $CARGO, and that script builds the app's own
# (crates/moqui-desktop/cef-helper) in its place, which gives a web tab's render processes no window.ipc (SEC-CLI-132).
# A dev run bundles the app to launch it, so it gets the helper too. Through cargo tauri, cargo would set CARGO to
# itself.
tauri_cli() {
    if [ "$(uname -s)" = Darwin ]; then
        run_cmd env CARGO="$ROOT/scripts/cef-helper-cargo.sh" cargo-tauri tauri "$@"
    else
        run_cmd cargo tauri "$@"
    fi
}

# Each CEF helper executable of the macOS app bundles in $1 is the app's own (crates/moqui-desktop/cef-helper, which
# carries the web content key), not the bundler's (SEC-CLI-132).
check_desktop_cef_helpers() {
    local dir=$1 exe found=
    dry_run && return 0
    for exe in "$dir"/*.app/Contents/Frameworks/*" Helper"*.app/Contents/MacOS/*; do
        [ -f "$exe" ] || continue
        found=1
        LC_ALL=C grep -q -a 'mr-moqui:web-content' "$exe" \
            || die "$(rel "$exe") is the Tauri bundler's CEF helper, not the app's (crates/moqui-desktop/cef-helper)"
    done
    [ -n "$found" ] || die "no CEF helper in an app bundle in $(rel "$dir")"
}

# The --bundles of a build, $1, with the .app kept on macOS: the bundler removes the .app when only a dmg is asked for, and
# the checks of what was built (check_desktop_cef_helpers, check_desktop_signature) read it.
desktop_bundles() {
    local bundles=$1
    if [ "$(uname -s)" = Darwin ]; then
        case ",$bundles," in
            *,app,* | *,all,*) ;;
            *,dmg,*) bundles=app,$bundles ;;
        esac
    fi
    printf '%s\n' "$bundles"
}

# macOS: Finder lays out the dmg's window, and macOS asks the person once whether the terminal may control it. The
# bundler asks at the very end of the build, and fails when nobody answers in two minutes, so it is asked for before the
# build. $1 is the --bundles list (none: the config's, a dmg among them). With CI=true the bundler leaves the window's
# layout out and needs no Finder.
ask_finder_for_dmg() {
    [ "$(uname -s)" = Darwin ] && [ "${CI:-}" != true ] || return 0
    case ",${1:-dmg}," in *,dmg,* | *,all,*) ;; *) return 0 ;; esac
    info "Finder lays out the dmg's window: if macOS asks whether this terminal may control Finder, allow it"
    run_cmd osascript -e 'with timeout of 300 seconds' -e 'tell application "Finder" to get name of startup disk' \
        -e 'end timeout' >/dev/null || die "this terminal may not control Finder, which lays out the dmg's window: allow it in" \
        "System Settings > Privacy & Security > Automation (tccutil reset AppleEvents makes macOS ask again), or set CI=true" \
        "for a dmg with a plain window"
}

# Each app bundle in $1 has a signature that verifies, an ad hoc one too: macOS calls a downloaded app with a broken one
# damaged and offers no way to open it.
check_desktop_signature() {
    local dir=$1 app found=
    dry_run && return 0
    for app in "$dir"/*.app; do
        [ -d "$app" ] || continue
        found=1
        codesign --verify --deep --strict "$app" || die "the signature of $(rel "$app") does not verify"
    done
    [ -n "$found" ] || die "no app bundle in $(rel "$dir")"
}

# cef-dll-sys runs cmake with the Ninja generator. On Windows, download a pinned CMake once
# (scripts/cmake.sh) when none is on PATH, and prepend its bin. A dry run prints the curl and does not download.
# MOQUI_CMAKE, a directory or cmake.exe, is used as it is. Linux and macOS keep the cmake on PATH.
ensure_cmake() {
    local script=$ROOT/scripts/cmake.sh dir
    [ -f "$script" ] || die "missing $(rel "$script")"
    dir=$(bash "$script" ensure | tr -d '\r') || die "could not get CMake"
    [ -n "$dir" ] || return 0
    export PATH="$dir:$PATH"
}

# The same build needs ninja. On Windows, download a pinned Ninja once (scripts/ninja.sh) when none is on PATH.
# A dry run prints the curl and does not download. MOQUI_NINJA, a directory or ninja.exe, is used as it is.
ensure_ninja() {
    local script=$ROOT/scripts/ninja.sh dir
    [ -f "$script" ] || die "missing $(rel "$script")"
    dir=$(bash "$script" ensure | tr -d '\r') || die "could not get Ninja"
    [ -n "$dir" ] || return 0
    export PATH="$dir:$PATH"
}

# macOS: the cmake and ninja on PATH, which this script never downloads. cef-dll-sys builds CEF's C++ wrapper with them
# on Windows and macOS only; on Linux it links libcef.so and needs neither.
need_cef_build_tools() {
    local tool missing=
    for tool in cmake ninja; do
        command -v "$tool" >/dev/null 2>&1 || missing+="${missing:+ or }$tool"
    done
    [ -z "$missing" ] || die "the desktop build needs CMake and Ninja to build CEF's C++ wrapper, and the PATH has no $missing." \
        "Install them: brew install cmake ninja."
}

task_desktop() {
    local command=dev release= no_gpl_helper= bundles=
    local -a cargo_args
    cargo_args=()
    while [ $# -gt 0 ]; do
        case $1 in
            dev | build) command=$1 ;;
            --release) release=1 ;;
            --no-gpl-helper) no_gpl_helper=0 ;;
            --bundles)
                bundles=${2:-}
                [ -n "$bundles" ] || die "--bundles names the bundles: flatpak, deb, appimage, rpm, app or dmg, separated by commas"
                shift
                ;;
            --bundles=*) bundles=${1#--bundles=} ;;
            --)
                shift
                cargo_args+=("$@")
                break
                ;;
            *) cargo_args+=("$1") ;;
        esac
        shift
    done
    [ -z "$bundles" ] || [ "$command" = build ] || die "--bundles is for build"
    bundles=$(desktop_bundles "$bundles")
    local flatpak=
    case ",$bundles," in
        *,flatpak,*)
            need_flatpak_tools
            flatpak=1
            bundles=$(desktop_tauri_bundles "$bundles")
            ;;
    esac
    # whose app it is, and who signs it: a build takes the settings file too (./moq signing), a dev run the environment
    [ "$command" != build ] || signing_load
    desktop_identity_check
    need_tauri_cli
    [ "$command" != build ] || ask_finder_for_dmg "$bundles"
    # CMake and Ninja build CEF's C++ wrapper on Windows and macOS. On Windows they are downloaded when missing
    # (scripts/cmake.sh, scripts/ninja.sh); on macOS they have to be on PATH; Linux needs neither. The C++ compiler is
    # never fetched.
    ensure_cmake
    ensure_ninja
    [ "$(uname -s)" != Darwin ] || need_cef_build_tools
    ensure_pg_archive
    write_desktop_app_crate
    local app=$ROOT/crates/moqui-desktop
    if [ ! -f "$app/Cargo.lock" ] || [ "$ROOT/Cargo.lock" -nt "$app/Cargo.lock" ]; then
        run_cmd cp "$ROOT/Cargo.lock" "$app/Cargo.lock" || die "could not copy Cargo.lock"
        # The workspace's lock has none of the app's own crates (Tauri, CEF); resolve them now, since a build stages the
        # notices from the cef crate the lock names before cargo tauri runs.
        (cd "$app" && run_cmd cargo metadata --format-version 1 >/dev/null) || die "could not resolve $(rel "$app")/Cargo.lock"
    fi
    check_crate_sources "$app/Cargo.toml" "$app/Cargo.lock"
    use_cef_distribution "$app/Cargo.lock" ${cargo_args[@]+"${cargo_args[@]}"}
    local -a tauri_args bundle_args
    tauri_args=()
    # the bundles made: the config's targets (tauri.conf.json), or those --bundles names (./moq release-archives: deb, whose tree it packs as the Flatpak, and dmg)
    bundle_args=()
    [ -z "$bundles" ] || bundle_args=(--bundles "$bundles")
    if [ "$command" = dev ] && [ -n "$release" ]; then
        tauri_args+=(--release)
    fi
    local identity
    identity=$(desktop_identity_config)
    [ -z "$identity" ] || tauri_args+=(--config "$identity")
    signing_release_repo "$(desktop_app_id)"
    if [ "$command" = build ]; then
        stage_desktop_runtime "$ROOT/target/desktop-runtime"
        stage_client_shell "$ROOT/target/desktop-shell"
        stage_desktop_sidecar "$ROOT/target/desktop-bin"
        stage_desktop_notices "$app/Cargo.lock" "$ROOT/target/desktop-notices"
        # the GPL helper beside the sidecar, where the server looks for it, built as a package's (its media subcommand
        # too), with its source offer in the notices; unless --no-gpl-helper or MOQ_PACKAGE_GPL_HELPER=0
        # (plans/archive/Media.md D30)
        local external='"../../target/desktop-bin/moqui"'
        # the built-in engine's CPU helper (Metal on a Mac) beside the app's executable and the sidecar, where the node
        # in either looks for it (plans/archive/ML-Helper.md H-5)
        stage_desktop_ml_helper "$ROOT/target/desktop-bin"
        external="$external,\"../../target/desktop-bin/moqui-ml-helper\""
        if gpl_helper_packaged release "$no_gpl_helper"; then
            stage_desktop_gpl_helper "$ROOT/target/desktop-bin" "$ROOT/target/desktop-notices"
            external="$external,\"../../target/desktop-bin/moqui-gpl-helper\""
        else
            run_cmd rm -f "$ROOT/target/desktop-bin"/moqui-gpl-helper-* "$ROOT/target/desktop-notices/moqui-gpl-helper-SOURCE-OFFER.txt"
        fi
        tauri_args+=(--config '{"bundle":{"resources":{"../../target/desktop-runtime/":"runtime/","../../target/desktop-shell/":"shell-assets/","../../target/desktop-notices/":"notices/"},"externalBin":['"$external"']}}')
        local updater signing
        signing_read_passwords TAURI_SIGNING_PRIVATE_KEY_PASSWORD
        updater=$(desktop_updater_config) || exit 1
        [ -z "$updater" ] || tauri_args+=(--config "$updater")
        desktop_signing_info
        signing=$(desktop_adhoc_config)
        [ -z "$signing" ] || tauri_args+=(--config "$signing")
    fi
    # The repository's target directory, so the framework crates are built once for the server and the app.
    export_var CARGO_TARGET_DIR "$ROOT/target"
    if [ "$command" = build ] && [ "$(uname -s)" = Linux ]; then
        # Do not let quick-sharun start a node and its Postgres to discover libraries during packaging.
        export STRACE_MODE=0
    fi
    if [ "$command" = dev ] && [ "$(uname -s)" = Linux ]; then
        desktop_dev_sandbox "$app" "$release" ${cargo_args[@]+"${cargo_args[@]}"}
    fi
    if [ "$command" = dev ] && [ "${MOQ_ML_HELPER:-}" != 0 ]; then
        # the CPU ML helper beside the dev app's executable (target/debug, or target/release with --release), where its
        # node looks for it to run local models: a cargo no-op when it is fresh (MOQ_ML_HELPER=0 skips it)
        build_ml_helper "$([ -n "$release" ] && echo release || echo debug)" ${cargo_args[@]+"${cargo_args[@]}"}
    fi
    (cd "$app" && tauri_cli "$command" ${tauri_args[@]+"${tauri_args[@]}"} ${bundle_args[@]+"${bundle_args[@]}"} \
        -- ${cargo_args[@]+"${cargo_args[@]}"}) \
        || die "cargo tauri $command failed"
    if [ "$command" = build ] && [ "$(uname -s)" = Darwin ]; then
        local macos_bundle
        macos_bundle=$(desktop_bundle_dir ${cargo_args[@]+"${cargo_args[@]}"})/macos
        check_desktop_cef_helpers "$macos_bundle"
        check_desktop_signature "$macos_bundle"
    elif [ "$command" = build ] && [ "$(uname -s)" = Linux ]; then
        # Check the script the bundler downloaded against the first use of this CLI (SEC-OUT-91).
        case ",${bundles:-appimage}," in
            *,appimage,* | *,all,*)
                local quick_sharun=${XDG_CACHE_HOME:-$HOME/.cache}/tauri/quick-sharun.sh
                check_download_sum "$quick_sharun" "quick-sharun:$(cargo tauri --version 2>/dev/null | tr ' ' '-')"
                remake_appimage_without_apparmor_hook \
                    "$(desktop_bundle_dir ${cargo_args[@]+"${cargo_args[@]}"})/appimage" "$quick_sharun"
                ;;
        esac
        if [ -n "$flatpak" ]; then
            local bundle_dir version
            bundle_dir=$(desktop_bundle_dir ${cargo_args[@]+"${cargo_args[@]}"})
            version=$(desktop_version)
            desktop_flatpak "$(desktop_deb_tree "$bundle_dir/deb" "$version")" \
                "$bundle_dir/flatpak/$(desktop_flatpak_name "$version")" "$version"
        fi
    fi
}

# Chromium's sandbox for a Linux dev run. Where AppArmor restricts unprivileged user namespaces (Ubuntu 23.10 and
# later) or there are none, Chromium needs a root-owned setuid chrome-sandbox. A dev build places none beside the
# binary (crates/moqui-desktop/build.rs, remove_unusable_helper), so Chromium takes CHROME_DEVEL_SANDBOX: a usable one given, or
# an installed browser's helper. An earlier build's copy, which Chromium would take first and refuse, is removed. With
# no helper the run stops and says how to make one. $1 is the app's crate, $2 whether the run is --release, the rest
# the cargo arguments (for a --target).
desktop_dev_sandbox() {
    local app=$1 release=$2 dir restrict max helper= candidate triple=
    shift 2
    while [ $# -gt 0 ]; do
        case $1 in
            --target) triple=${2:-} && shift ;;
            --target=*) triple=${1#--target=} ;;
        esac
        shift
    done
    dir=$ROOT/target${triple:+/$triple}/$([ -n "$release" ] && echo release || echo debug)
    restrict=$(cat /proc/sys/kernel/apparmor_restrict_unprivileged_userns 2>/dev/null || echo 0)
    max=$(cat /proc/sys/user/max_user_namespaces 2>/dev/null || echo 1)
    [ "$restrict" = 1 ] || [ "$max" = 0 ] || return 0
    # a helper the developer made setuid root beside the binary is Chromium's first choice, and a good one
    ! setuid_root_helper "$dir/chrome-sandbox" || return 0
    [ ! -e "$dir/chrome-sandbox" ] || run_cmd rm -f "$dir/chrome-sandbox" || die "could not remove $(rel "$dir")/chrome-sandbox"
    if [ -n "${CHROME_DEVEL_SANDBOX:-}" ]; then
        if setuid_root_helper "$CHROME_DEVEL_SANDBOX"; then
            helper=$CHROME_DEVEL_SANDBOX
        else
            warn "CHROME_DEVEL_SANDBOX=$CHROME_DEVEL_SANDBOX is not a root-owned setuid helper: looking for an installed one"
        fi
    fi
    if [ -z "$helper" ]; then
        for candidate in /opt/google/chrome/chrome-sandbox /usr/lib/chromium/chrome-sandbox \
            /usr/lib/chromium-browser/chrome-sandbox /opt/microsoft/msedge/msedge-sandbox; do
            if setuid_root_helper "$candidate"; then helper=$candidate && break; fi
        done
    fi
    [ -n "$helper" ] || die "unprivileged user namespaces are restricted, and there is no setuid chrome-sandbox for" \
        "Chromium's sandbox, so it would not start. Install Chrome or Chromium (the dev run takes its helper), or make" \
        "one: sudo install -o root -g root -m 4755 $(cef_distribution_dir)/chrome-sandbox" \
        "/usr/local/lib/moqui-chrome-sandbox, then CHROME_DEVEL_SANDBOX=/usr/local/lib/moqui-chrome-sandbox"
    export_var CHROME_DEVEL_SANDBOX "$helper"
    info "Chromium's sandbox: unprivileged user namespaces are restricted, so the dev run uses the setuid helper $helper"
}

# Whether $1 is a chrome-sandbox Chromium takes: owned by root, setuid, executable.
setuid_root_helper() {
    [ -f "$1" ] && [ -u "$1" ] && [ "$(stat -c %u "$1")" = 0 ] && [ -x "$1" ]
}

# The bundle directory of a release build with the cargo arguments given: target/release/bundle, or
# target/<triple>/release/bundle for a --target.
desktop_bundle_dir() {
    local triple=
    while [ $# -gt 0 ]; do
        case $1 in
            --target) triple=${2:-} && shift ;;
            --target=*) triple=${1#--target=} ;;
        esac
        shift
    done
    printf '%s\n' "$ROOT/target${triple:+/$triple}/release/bundle"
}

# The SHA-256 of each CEF archive the desktop app was built from, by its file name (plans/archive/Security-Review.md
# SEC-CLI-104): download-cef checks an archive only against a SHA-1 from the index of the CDN it downloads it from, so the
# repository pins it. An archive with no entry yet (a new CEF version, another platform) is recorded on its first
# build here, for the developer to commit; one whose hash differs stops the build.
CEF_ARCHIVE_SUMS=crates/moqui-desktop/cef-archives.sha256

# The CEF distributions' directory: CEF_PATH, else tauri-cef's cache.
cef_distribution_dir() {
    if [ -n "${CEF_PATH:-}" ]; then
        printf '%s\n' "$CEF_PATH"
    elif [ "$(uname -s)" = Darwin ]; then
        printf '%s\n' "$HOME/Library/Caches/tauri-cef"
    else
        printf '%s\n' "${XDG_CACHE_HOME:-$HOME/.cache}/tauri-cef"
    fi
}

# The CEF version a build takes: the one of the cef crate the app's Cargo.lock ($1) names, or the newer build of its line
# that patches/download-cef takes for it (NEWER_BUILDS).
cef_version() {
    local version newer
    version=$(awk '$0 == "name = \"cef\"" { getline; sub(/.*\+/, ""); sub(/".*/, ""); print; exit }' "$1")
    newer=$(sed -n "s/^    (\"$version\", \"\(.*\)\"),\$/\1/p" "$ROOT/crates/moqui-desktop/patches/download-cef/src/lib.rs")
    printf '%s\n' "${newer:-$version}"
}

# The name download-cef gives the CEF directory of the Rust target $1 (its OsAndArch).
cef_target_dir() {
    local arch=${1%%-*}
    case $1 in
        *-apple-darwin) printf 'cef_macos_%s\n' "$arch" ;;
        *-windows-*) printf 'cef_windows_%s\n' "${arch/i686/x86}" ;;
        *) printf 'cef_linux_%s\n' "$arch" ;;
    esac
}

# Set CEF_PATH to the one distribution of the app's version and target (the cargo arguments $2... may name one), downloaded
# when it is not there, with its archive checked before anything is built from it. The Tauri CLI looks for the version the
# cef crate names, and would bundle a distribution of that version left in the cache; given one distribution it takes that,
# as cef-dll-sys does. A CEF_PATH that is a distribution already is left as it is.
use_cef_distribution() {
    local lock=$1 version dir host target=
    shift
    version=$(cef_version "$lock" 2>/dev/null)
    if [ -z "$version" ]; then
        # a dry run in a fresh tree has not resolved the lock
        ! dry_run || return 0
        die "no cef crate in $(rel "$lock")"
    fi
    dir=$(cef_distribution_dir)
    [ ! -f "$dir/include/cef_version.h" ] || return 0
    while [ $# -gt 0 ]; do
        case $1 in
            --target) target=${2:-} && shift ;;
            --target=*) target=${1#--target=} ;;
        esac
        shift
    done
    host=$(rustc -vV | sed -n 's/^host: //p')
    [ -n "$target" ] || target=$host
    if [ ! -d "$dir/$version/$(cef_target_dir "$target")" ]; then
        info "Downloading CEF $version into $(rel "$dir")"
        # cef-dll-sys's own build script does it, with CEF_PATH, so it is not left in target/
        local -a build=(cargo build --release -p cef-dll-sys)
        [ "$target" = "$host" ] || build+=(--target "$target")
        (cd "$ROOT/crates/moqui-desktop" && export CEF_PATH=$dir CARGO_TARGET_DIR=$ROOT/target && run_cmd "${build[@]}") \
            || die "could not download CEF into $dir"
    fi
    check_cef_archives "$lock"
    export_var CEF_PATH "$dir/$version/$(cef_target_dir "$target")"
}

# Each CEF archive of the version the app takes (its Cargo.lock $1), in the distributions' directory, against
# CEF_ARCHIVE_SUMS.
check_cef_archives() {
    local lock=$1 version dir archive name sum pinned
    [ -f "$lock" ] || return 0
    version=$(cef_version "$lock")
    [ -n "$version" ] || return 0
    dir=$(cef_distribution_dir)/$version
    for archive in "$dir"/cef_binary_*.tar.*; do
        [ -f "$archive" ] || continue
        name=$(basename "$archive")
        sum=$(sha256_line "$archive" | awk '{print $1}')
        pinned=$(awk -v name="$name" '$2 == name { print $1 }' "$ROOT/$CEF_ARCHIVE_SUMS" 2>/dev/null)
        if [ -z "$pinned" ]; then
            if ! dry_run; then
                printf '%s  %s\n' "$sum" "$name" >>"$ROOT/$CEF_ARCHIVE_SUMS" || die "could not write $CEF_ARCHIVE_SUMS"
            fi
            warn "$name has no pinned SHA-256: $sum is recorded in $CEF_ARCHIVE_SUMS; commit it"
        elif [ "$pinned" != "$sum" ]; then
            die "$name is not the CEF archive $CEF_ARCHIVE_SUMS pins (SHA-256 $sum, pinned $pinned): delete it and its \
extracted directory from $dir, and build again"
        fi
    done
}

# target/moqui-app, the crate that links the framework and the component crates, which the desktop app depends on: the
# component crates as build_binary finds them; the generated crate is written even when there are none.
write_desktop_app_crate() {
    local -a addons
    local addon
    addons=()
    while IFS= read -r addon; do addons+=("$addon"); done \
        < <(component_crate_dirs "$RUNTIME_DIR/$ADDON_SET" "$RUNTIME_DIR/$TEST_SET")
    while IFS= read -r addon; do
        framework_dev_crate "$addon" || { addons+=("$addon"); }
    done < <(component_crate_dirs "$ROOT/runtime/$DEV_SET")
    write_app_crate "$ROOT/target/moqui-app" ${addons[@]+"${addons[@]}"}
}

# The emulator's AVD and the API of the system image it is made from (with Play services, for FCM).
ANDROID_AVD_DEFAULT=moqui-36
ANDROID_AVD_API=36

task_android() {
    local command= release= window= phone= nospeech=
    local id_setting=MOQUI_ANDROID_APP_ID label_setting=MOQUI_ANDROID_APP_LABEL
    local -a tauri_args
    tauri_args=()
    while [ $# -gt 0 ]; do
        case $1 in
            --release) release=1 ;;
            --window) window=1 ;;
            --phone) phone=1 ;;
            --speech) ;; # the default since D40
            --no-speech) nospeech=1 ;;
            --)
                shift
                tauri_args+=("$@")
                break
                ;;
            -*) tauri_args+=("$1") ;;
            *)
                if [ -z "$command" ]; then
                    case $1 in
                        emulator | init | dev | build) command=$1 ;;
                        *) die "unknown android command '$1': emulator, init, dev or build (./moq help android)" ;;
                    esac
                else
                    tauri_args+=("$1")
                fi
                ;;
        esac
        shift
    done
    command=${command:-dev}
    case $command in emulator | init) [ -z "$release" ] || warn "--release is ignored for $command" ;; esac
    [ "$command" = emulator ] || [ -z "$window" ] || warn "--window is ignored for $command"
    case $command in emulator | init) [ -z "$phone" ] || warn "--phone is ignored for $command" ;; esac
    case $command in emulator | init) [ -z "$nospeech" ] || warn "--no-speech is ignored for $command" ;; esac
    # The SDK, the JDK, and for a build the NDK and its compilers; the emulator needs only the SDK.
    local ANDROID_ENV_NO_NDK=
    [ "$command" != emulator ] || ANDROID_ENV_NO_NDK=1
    # shellcheck source=scripts/android-env.sh
    . "$ROOT/scripts/android-env.sh" || exit 1
    [ -n "${ANDROID_HOME:-}" ] \
        || die "no Android SDK: set ANDROID_HOME, or install one in ~/Android/Sdk (see ./moq help android)"
    if [ "$command" = emulator ]; then
        android_emulator "$window"
        return
    fi
    # a build takes the settings file too (./moq signing); dev starts the project's own id, so it takes the environment
    [ "$command" != build ] || signing_load
    need_tauri_cli
    [ -n "${JAVA_HOME:-}" ] || die "no JDK: set JAVA_HOME, or put a JDK's javac on the PATH"
    local app=$ROOT/crates/moqui-mobile
    # its committed lock, with the repository's versions of the crates they share (./moq update-app-locks)
    seed_app_lock crates/moqui-mobile
    export_var CARGO_TARGET_DIR "$ROOT/target"
    # The app's wry is its patched copy, whose IPC is the main frame's only (crates/moqui-mobile/patches/README.md): a
    # Tauri or wry update that the patch no longer applies to fails here, never builds with the unpatched wry.
    case $command in dev | build) android_wry_patched "$app" ;; esac
    # The shell the app embeds (its frontendDist), from the same files as the desktop's.
    [ "$command" = init ] || stage_client_shell "$ROOT/target/mobile-shell"
    # Optional trusted assets for a branded Android entry page, kept out of the shared shell.
    if [ "$command" != init ] && [ -n "${MOQUI_ANDROID_SHELL:-}" ]; then
        [ -f "$MOQUI_ANDROID_SHELL/index.html" ] || die "MOQUI_ANDROID_SHELL needs an index.html"
        run_cmd rsync -a "$MOQUI_ANDROID_SHELL/" "$ROOT/target/mobile-shell/shell/" || die "could not stage Android entry page"
    fi
    if [ "$command" = dev ]; then
        local adb=$ANDROID_HOME/platform-tools/adb serial
        serial=$(android_emulator_serial "$adb")
        # cargo-mobile2 would wait for the boot animation forever (android_emulator).
        if [ -n "$serial" ] && [ -z "$("$adb" -s "$serial" shell getprop init.svc.bootanim 2>/dev/null | tr -d '\r')" ]; then
            die "the emulator $serial has no boot animation (started with -no-window or -no-boot-anim), so" \
                "cargo tauri android dev would wait for it forever: adb -s $serial emu kill, then ./moq android emulator"
        fi
    fi
    local -a args
    args=()
    case $command in
        init) args=(--ci) ;;
        dev) [ -z "$release" ] || args=(--release) ;;
        build) [ -n "$release" ] || args=(--debug) ;;
    esac
    if [ "$command" != init ]; then
        # The version name, and the version code made from it (major*1000000 + minor*1000 + patch), are the crate's.
        local version version_code_shared=''
        version=$(android_app_version "$app/Cargo.toml") || exit 1
        # The version code has no place for a prerelease: 0.2.0-beta.1 has 0.2.0's, which Play then refuses for 0.2.0. An
        # APK alone does not go to Play, and Android installs the release over it (the same code is no downgrade).
        case $version in
            *[-+]*)
                if [ "$command" = build ] && [ -n "$release" ]; then
                    case " ${tauri_args[*]-} " in
                        *" --aab "*) ;;
                        *" --apk "*) version_code_shared=1 ;;
                    esac
                    [ -n "$version_code_shared" ] \
                        || die "a release bundle for Play needs a plain version (major.minor.patch), not $version: its" \
                            "version code would be the same as the release's (--apk builds the APK alone)"
                    warn "$version has the version code of its release: for a direct download, not for Play"
                fi
                ;;
        esac
        args+=(--config "{\"version\":\"$version\"}")
        info "The app's version: $version"
    fi
    if [ -n "$phone" ] && [ "$command" != init ]; then
        # The phone APK (plans/archive/Comms-Messaging2.md §2): the SIM texts and the default phone app (crates/tauri-plugin-sim-*),
        # whose Android libraries only this build merges, under its own id and name through the "Another app" variables
        # (unless they are set), so it installs beside the default APK; the default APK's id goes to the
        # sim-sms library's <queries>, so the phone APK sees one installed beside it. MOQUI_ANDROID_PHONE_APP_ID and
        # _LABEL are for settings that name both APKs: the other two are then the default APK's.
        tauri_args+=(--features phone)
        if [ -n "${MOQUI_ANDROID_PHONE_APP_ID:-}" ]; then
            export_var MOQUI_ANDROID_DEFAULT_APP_ID "${MOQUI_ANDROID_DEFAULT_APP_ID:-${MOQUI_ANDROID_APP_ID:-$SIGNING_ANDROID_ID}}"
            id_setting=MOQUI_ANDROID_PHONE_APP_ID label_setting=MOQUI_ANDROID_PHONE_APP_LABEL
            export_var MOQUI_ANDROID_APP_ID "$MOQUI_ANDROID_PHONE_APP_ID"
            export_var MOQUI_ANDROID_APP_LABEL "${MOQUI_ANDROID_PHONE_APP_LABEL:-}"
        elif [ -n "${MOQUI_ANDROID_APP_ID:-}" ]; then
            warn "the phone APK gets the id $MOQUI_ANDROID_APP_ID, so on a phone it replaces an app that has it:" \
                "MOQUI_ANDROID_PHONE_APP_ID gives it one of its own, and the two install beside each other"
        fi
        export_var MOQUI_ANDROID_APP_ID "${MOQUI_ANDROID_APP_ID:-$SIGNING_ANDROID_PHONE_ID}"
        export_var MOQUI_ANDROID_DEFAULT_APP_ID "${MOQUI_ANDROID_DEFAULT_APP_ID:-$SIGNING_ANDROID_ID}"
        export_var MOQUI_ANDROID_APP_LABEL "$(android_app_label "$([ -n "$release" ] && signing_android_kind)" phone)"
        info "The phone APK: $MOQUI_ANDROID_APP_ID (\"$MOQUI_ANDROID_APP_LABEL\"), with the SIM texts and the phone app"
        # cargo tauri android dev starts the Tauri identifier's package (org.moqui.mobile), not this one
        [ "$command" != dev ] || warn "dev starts org.moqui.mobile: for the phone APK use build, then adb install"
    fi
    if [ -n "$nospeech" ] && [ "$command" != init ]; then
        # Dictation and reading aloud on the phone (plans/archive/Machine-Learning.md §2.10, M9) are the app's default
        # feature (D40); this leaves the built-in engine out (the app has no other default feature)
        tauri_args+=(--no-default-features)
        info "Without speech on the device (the shell uses the server's)"
    fi
    [ -n "$phone" ] || [ "$command" = init ] || android_without_phone "$app"
    signing_release_repo "${MOQUI_ANDROID_APP_ID:-$SIGNING_ANDROID_ID}"
    # Gradle signs each release variant, a dev run's too
    if [ "$command" != init ] && [ -n "$release" ]; then
        export_var MOQUI_ANDROID_APP_LABEL "$(android_app_label "$(signing_android_kind)" "$phone")"
        android_signing_info "$id_setting" "$label_setting"
        # no Gradle daemon left running with the signing passwords in its environment
        export GRADLE_OPTS="${GRADLE_OPTS:+$GRADLE_OPTS }-Dorg.gradle.daemon=false"
    fi
    (cd "$app" && run_cmd cargo tauri android "$command" ${args[@]+"${args[@]}"} \
        ${tauri_args[@]+"${tauri_args[@]}"}) || die "cargo tauri android $command failed"
}

# A build without --phone ($1 the app's crate directory) after a --phone one or scripts/check-android.sh: gen/android's
# Gradle settings (written by tauri-build in the cargo run before Gradle) may still name the phone APK's plugins, and
# tauri-build writes them again only when its build script runs, which cargo may not ask for: the APK would then merge
# the SIM libraries and their permissions. So the two files go, and the app's build script is marked changed (its
# build.rs touched: cargo clean -p refuses a target/ that has no CACHEDIR.TAG, as this one), so it runs and writes them
# for this build; a Gradle run without them fails, never merging the plugins.
android_without_phone() {
    local android=$1/gen/android
    grep -qs "':tauri-plugin-sim-" "$android/tauri.settings.gradle" || return 0
    warn "gen/android's Gradle settings name the phone APK's plugins (a --phone build or scripts/check-android.sh):" \
        "written again for this build"
    run_cmd rm -f "$android/tauri.settings.gradle" "$android/app/tauri.build.gradle.kts" \
        || die "could not remove gen/android's Gradle settings"
    run_cmd touch "$1/build.rs" || die "could not mark the app's build script changed"
}

# Dies unless every wry in the mobile app's dependency tree ($1, its crate directory) is its patched copy
# (patches/wry, through [patch.crates-io]): cargo builds a wry the patch no longer matches from crates.io, with a warning only.
android_wry_patched() {
    local tree line
    dry_run && return 0
    tree=$(cd "$1" && cargo tree -i wry --target all -e normal --depth 0 2>/dev/null) \
        || die "cargo tree -i wry failed in $(rel "$1"): is wry still a dependency of the app?"
    [ -n "$tree" ] || die "no wry in the dependency tree of $(rel "$1")"
    while IFS= read -r line; do
        case $line in
            "wry v"*"/patches/wry)"*) ;;
            "wry v"*) die "the mobile app's wry is not its patched copy ($line): port patches/wry to it" \
                "(crates/moqui-mobile/patches/README.md)" ;;
        esac
    done <<<"$tree"
}

# The version of the crate whose Cargo.toml is $1 ([package] version), which the Android app's version name and code
# come from.
android_app_version() {
    local version
    version=$(sed -n '/^\[package\]/,/^\[/s/^version *= *"\([^"]*\)".*/\1/p' "$1" | head -1)
    case $version in
        [0-9]*.[0-9]*.[0-9]*) printf '%s\n' "$version" ;;
        *) die "no version in the [package] of $(rel "$1")" ;;
    esac
}

# The name under the app's icon, for a build whose signature is of the kind $1 (signing_android_kind; none for a debug
# build), of the phone APK when $2: MOQUI_ANDROID_APP_LABEL, else the project's, which says Dev with the development key.
# Nothing where the app's own resources name it.
android_app_label() {
    local kind=$1 phone=$2 name='MR Moqui'
    [ -z "$phone" ] || name='MR Moqui Phone'
    if [ -n "${MOQUI_ANDROID_APP_LABEL:-}" ]; then
        printf '%s\n' "$MOQUI_ANDROID_APP_LABEL"
    elif [ "$kind" = development ]; then
        printf '%s Dev\n' "$name"
    elif [ -n "$kind$phone" ]; then
        printf '%s\n' "$name"
    fi
}

# Say how a release build of the Android app is signed, and set the variables that Gradle reads
# (gen/android/app/build.gradle.kts): MOQUI_ANDROID_KEYSTORE (a .jks or .p12), MOQUI_ANDROID_KEYSTORE_PASSWORD,
# MOQUI_ANDROID_KEY_ALIAS and MOQUI_ANDROID_KEY_PASSWORD (the store's password when not set), the passwords also from
# files (MOQUI_ANDROID_KEYSTORE_PASSWORD_FILE, MOQUI_ANDROID_KEY_PASSWORD_FILE: the first line). Without
# MOQUI_ANDROID_KEYSTORE the development key signs; with none the APK and AAB are unsigned. $1 and $2 are the settings
# that name this APK's id and its label.
android_signing_info() {
    local id=${MOQUI_ANDROID_APP_ID:-$SIGNING_ANDROID_ID}
    case $(signing_android_kind) in
        none)
            warn "The release build is not signed (MOQUI_ANDROID_KEYSTORE=none): it does not install until someone signs it"
            unset MOQUI_ANDROID_KEYSTORE
            return 0
            ;;
        development)
            if [ -z "${MOQUI_ANDROID_KEYSTORE:-}" ]; then
                signing_use_dev_key
                info "Signing the release build with the development key: a build for trying out, not for a store" \
                    "(./moq help signing for a production key of your own)"
                return 0
            fi
            info "The key's certificate says that it is not for production: a build for trying out, not for a store"
            ;;
    esac
    signing_android_ready "The Android app" "$id" "$1" "$(android_app_label production '')" "$2"
    export MOQUI_ANDROID_KEYSTORE MOQUI_ANDROID_KEYSTORE_PASSWORD MOQUI_ANDROID_KEY_ALIAS
    [ -z "${MOQUI_ANDROID_KEY_PASSWORD:-}" ] || export MOQUI_ANDROID_KEY_PASSWORD
    info "Signing the release build with the key $MOQUI_ANDROID_KEY_ALIAS of $(rel "$MOQUI_ANDROID_KEYSTORE")"
}

# Dies unless the key set for the Android app is whole and, when it is a production key, the app's id someone's own:
# signing_gate's arguments.
signing_android_ready() {
    local keystore=${MOQUI_ANDROID_KEYSTORE:-}
    [ "$(signing_android_kind)" != production ] || signing_gate "$@"
    case $keystore in
        /*) ;;
        *) die "MOQUI_ANDROID_KEYSTORE must be an absolute path (Gradle reads it from the app's project): $keystore" ;;
    esac
    [ -f "$keystore" ] || die "MOQUI_ANDROID_KEYSTORE is not a file: $keystore"
    signing_read_passwords MOQUI_ANDROID_KEYSTORE_PASSWORD MOQUI_ANDROID_KEY_PASSWORD
    [ -n "${MOQUI_ANDROID_KEYSTORE_PASSWORD:-}" ] && [ -n "${MOQUI_ANDROID_KEY_ALIAS:-}" ] \
        || die "signing with MOQUI_ANDROID_KEYSTORE needs MOQUI_ANDROID_KEYSTORE_PASSWORD and MOQUI_ANDROID_KEY_ALIAS" \
            "(and MOQUI_ANDROID_KEY_PASSWORD when the key's password is not the store's)"
}

# The serial of the first emulator adb lists (in any state), or nothing. $1 is adb.
android_emulator_serial() {
    "$1" devices 2>/dev/null | sed -n 's/^\(emulator-[0-9]*\)[[:space:]].*/\1/p' | head -1
}

# Starts the AVD (MOQUI_ANDROID_AVD, default moqui-36), in a hidden window unless $1, and waits for it to boot; creates
# it from the installed system image when missing. An emulator already running is used as it is. Every adb call names
# the emulator's serial, so a phone connected too does not get in the way.
android_emulator() {
    local window=$1 avd=${MOQUI_ANDROID_AVD:-$ANDROID_AVD_DEFAULT}
    local emulator=$ANDROID_HOME/emulator/emulator adb=$ANDROID_HOME/platform-tools/adb
    local avdmanager=$ANDROID_HOME/cmdline-tools/latest/bin/avdmanager
    local log=$ROOT/target/android-emulator.log
    [ -x "$emulator" ] || die "no emulator in $ANDROID_HOME: sdkmanager emulator"
    [ -x "$adb" ] || die "no adb in $ANDROID_HOME: sdkmanager platform-tools"
    if ! "$emulator" -list-avds 2>/dev/null | grep -qxF "$avd"; then
        local abi=x86_64
        [ "$(uname -m)" = x86_64 ] || abi=arm64-v8a
        local image="system-images;android-$ANDROID_AVD_API;google_apis_playstore;$abi"
        [ -d "$ANDROID_HOME/system-images/android-$ANDROID_AVD_API/google_apis_playstore/$abi" ] \
            || die "no system image for the AVD: sdkmanager '$image'"
        [ -x "$avdmanager" ] || die "no avdmanager in $ANDROID_HOME: sdkmanager 'cmdline-tools;latest'"
        info "Creating the AVD $avd from $image"
        echo no | run_cmd "$avdmanager" create avd -n "$avd" -k "$image" -d pixel_7 >/dev/null \
            || die "could not create the AVD $avd"
    fi
    local serial pid=
    serial=$(android_emulator_serial "$adb")
    if [ -n "$serial" ]; then
        info "An emulator is already running ($serial)"
    else
        # The first free console port, so the serial is known: emulator-<port>.
        local port=5554
        while "$adb" devices 2>/dev/null | grep -q "^emulator-$port[[:space:]]"; do port=$((port + 2)); done
        serial=emulator-$port
        local -a emulator_args
        # cargo tauri android dev (cargo-mobile2) waits for an emulator's init.svc.bootanim to be "stopped", which it
        # never is without the boot animation, and -no-window (like -no-boot-anim) turns that off. So headless is a
        # hidden window where there is a display, and -no-window only where there is none.
        emulator_args=(-avd "$avd" -port "$port" -no-audio)
        if [ -z "$window" ]; then
            if android_has_display; then
                emulator_args+=(-qt-hide-window)
            else
                emulator_args+=(-no-window)
                warn "no display: the emulator runs with -no-window, where ./moq android dev cannot install the app" \
                    "(use ./moq android build --target x86_64 --apk and adb install)"
            fi
        fi
        if dry_run; then
            show_cmd "$emulator" "${emulator_args[@]}"
            return 0
        fi
        mkdir -p "$ROOT/target"
        info "Starting $avd as $serial (its output in $(rel "$log"))"
        nohup "$emulator" "${emulator_args[@]}" >"$log" 2>&1 &
        pid=$!
    fi
    # Not adb wait-for-device, which waits forever when the emulator dies: its state and boot polled in one budget.
    local start=$SECONDS
    until [ "$("$adb" -s "$serial" get-state 2>/dev/null)" = device ] \
        && [ "$("$adb" -s "$serial" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ]; do
        if [ -n "$pid" ] && ! kill -0 "$pid" 2>/dev/null; then
            die "the emulator exited before it booted: see $(rel "$log")"
        fi
        [ $((SECONDS - start)) -lt 300 ] || die "the emulator did not boot in 300 seconds: see $(rel "$log")"
        sleep 2
    done
    info "The emulator is up ($serial); stop it with: adb -s $serial emu kill"
}

# Whether the emulator can open a window: a GUI session on macOS, an X or Wayland display elsewhere.
android_has_display() {
    if [ "$(uname -s)" = Darwin ]; then
        [ "$(launchctl managername 2>/dev/null)" = Aqua ]
    else
        [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]
    fi
}

# The --config of a bundle with an update feed, as JSON: the updater plugin's public key and endpoints, and the
# updater artifacts. MOQUI_DESKTOP_UPDATER_PUBKEY is the public key of `cargo tauri signer generate` (the .pub file's
# text, or the file) and MOQUI_DESKTOP_UPDATER_ENDPOINT the feed's HTTPS URLs, separated by spaces, which may use
# Tauri's {{target}}, {{arch}} and {{current_version}}. The Tauri CLI signs the artifacts with
# TAURI_SIGNING_PRIVATE_KEY (the key, or its file) and TAURI_SIGNING_PRIVATE_KEY_PASSWORD. Prints nothing when neither
# variable is set: the app is built without updates (crates/moqui-desktop/src/updates.rs).
desktop_updater_config() {
    local pubkey=${MOQUI_DESKTOP_UPDATER_PUBKEY:-} endpoint list=
    local -a endpoints
    read -r -a endpoints <<<"${MOQUI_DESKTOP_UPDATER_ENDPOINT:-}"
    [ -z "$pubkey" ] && [ ${#endpoints[@]} -eq 0 ] && return 0
    [ -n "$pubkey" ] && [ ${#endpoints[@]} -gt 0 ] \
        || die "set both MOQUI_DESKTOP_UPDATER_PUBKEY and MOQUI_DESKTOP_UPDATER_ENDPOINT for updates, or neither"
    [ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ] \
        || die "updates need TAURI_SIGNING_PRIVATE_KEY (and TAURI_SIGNING_PRIVATE_KEY_PASSWORD) to sign the artifacts"
    # the app reads the feed only after its release check finds a newer version (crates/moqui-desktop/src/updates.rs)
    if [ -z "${MOQUI_RELEASE_REPO:-}" ]; then
        [ -z "${MOQUI_RELEASE_REPO+set}" ] && signing_project_id "$(desktop_app_id)" \
            || die "updates need MOQUI_RELEASE_REPO, the git repository of your releases: the app asks the feed once that" \
                "repository has a newer v<version> tag, and otherwise never"
    fi
    if [ -f "$pubkey" ]; then
        pubkey=$(cat -- "$pubkey") || die "could not read the updater public key $pubkey"
    fi
    pubkey=$(printf '%s' "$pubkey" | tr -d '[:space:]')
    case $pubkey in
        '' | *[!A-Za-z0-9+/=]*) die "MOQUI_DESKTOP_UPDATER_PUBKEY is not a public key of cargo tauri signer generate (base64)" ;;
    esac
    for endpoint in "${endpoints[@]}"; do
        case $endpoint in
            *'"'* | *'\'*) die "the updater endpoint $endpoint has a quote or backslash" ;;
            https://?*) ;;
            *) die "the updater endpoint $endpoint is not an https:// URL; the updater refuses another scheme" ;;
        esac
        list="${list:+$list,}\"$endpoint\""
    done
    # requireSignedVersion: an update's signature must name its version, so an older release signed with the same key is
    # never taken as a newer one (plans/archive/Security-Review.md SEC-CLI-98); the bundle signs with the app's version
    printf '{"bundle":{"createUpdaterArtifacts":true},"plugins":{"updater":{"pubkey":"%s","endpoints":[%s],"requireSignedVersion":true}}}\n' \
        "$pubkey" "$list"
}

# Say how a macOS bundle is signed. The Tauri CLI reads the variables itself: APPLE_SIGNING_IDENTITY (or
# APPLE_CERTIFICATE and APPLE_CERTIFICATE_PASSWORD, a base64 .p12 for a keychain of its own) signs the app, the moqui
# sidecar, the CEF helpers and framework with the hardened runtime and entitlements.plist; APPLE_ID, APPLE_PASSWORD
# and APPLE_TEAM_ID, or APPLE_API_KEY and APPLE_API_ISSUER (and APPLE_API_KEY_PATH), notarize the signed app.
desktop_signing_info() {
    [ "$(uname -s)" = Darwin ] || return 0
    signing_read_passwords APPLE_CERTIFICATE_PASSWORD APPLE_PASSWORD
    [ "${APPLE_SIGNING_IDENTITY:-}" != - ] || unset APPLE_SIGNING_IDENTITY
    if [ -z "${APPLE_SIGNING_IDENTITY:-}${APPLE_CERTIFICATE:-}" ]; then
        info "The app is signed ad hoc, with no Apple Developer ID: APPLE_SIGNING_IDENTITY is not set"
        if [ -n "${APPLE_ID:-}${APPLE_API_KEY:-}" ]; then
            warn "not notarized: Apple notarizes no app signed ad hoc"
            unset APPLE_ID APPLE_API_KEY
        fi
        return 0
    fi
    [ -z "${APPLE_CERTIFICATE:-}" ] || [ -n "${APPLE_CERTIFICATE_PASSWORD+set}" ] \
        || die "signing with APPLE_CERTIFICATE needs APPLE_CERTIFICATE_PASSWORD"
    [ "$(signing_apple_kind)" != production ] || signing_gate "The desktop app" "$(desktop_app_id)" MOQUI_DESKTOP_APP_ID \
        "$(desktop_app_name)" MOQUI_DESKTOP_APP_NAME
    signing_notary_check || die "$SIGNING_MISSING"
    if [ -n "${APPLE_ID:-}" ]; then
        info "Signing and notarizing the app (APPLE_ID)"
    elif [ -n "${APPLE_API_KEY:-}" ]; then
        info "Signing and notarizing the app (APPLE_API_KEY)"
    else
        info "Signing the app; it is not notarized: neither APPLE_ID nor APPLE_API_KEY is set"
    fi
}

# The Tauri config that signs the macOS app ad hoc when no identity is given, else nothing. With no signing at all the
# executables keep the linker's own signatures, which do not verify for the bundle (check_desktop_signature). The hardened
# runtime is for notarizing, which an ad hoc signature cannot have.
desktop_adhoc_config() {
    [ "$(uname -s)" = Darwin ] && [ -z "${APPLE_SIGNING_IDENTITY:-}${APPLE_CERTIFICATE:-}" ] || return 0
    printf '%s\n' '{"bundle":{"macOS":{"signingIdentity":"-","hardenedRuntime":false}}}'
}

# Sourced at the AppImage's start: quick-sharun rewrites /usr/share in the binaries to the AppImage's own share/, which has no
# time zones (it leaves them out), so the node found none, not even UTC. TZDIR names the system's.
APPIMAGE_ZONEINFO_HOOK='#!/bin/sh
for zoneinfo in /usr/share/zoneinfo /usr/share/lib/zoneinfo /etc/zoneinfo; do
    [ -z "$TZDIR" ] && [ -d "$zoneinfo" ] && export TZDIR="$zoneinfo"
done
unset zoneinfo'

# Remake the AppImage in $1 from the AppDir the bundler leaves beside it, without its AppArmor hook and with
# APPIMAGE_ZONEINFO_HOOK. Tauri adds the AppArmor one to every CEF AppImage: where AppArmor restricts unprivileged user
# namespaces (Ubuntu 23.10 and later) it asks, before the app starts, to install a profile as root, with the password.
# The app needs none: it starts without Chromium's process sandbox and says so once
# (crates/moqui-desktop/src/os/sandbox.rs), and the .deb keeps the sandbox. The bundler has no setting for it.
# quick-sharun.sh --make-appimage is the bundler's own last step; the script is checked before this (SEC-OUT-91).
remake_appimage_without_apparmor_hook() {
    local dir=$1 quick_sharun=$2 appdir image hook
    for appdir in "$dir"/*.AppDir; do
        hook=$appdir/bin/fix-namespaces-apparmor.hook
        [ -d "$appdir" ] || continue
        [ -f "$hook" ] || die "no $(rel "$hook"): see whether the bundler still asks for root at the AppImage's start"
        for image in "$dir"/*.AppImage; do
            [ -f "$image" ] || die "no AppImage beside $(rel "$appdir")"
            run_cmd rm -f -- "$hook" "$image" || die "could not remove the AppArmor hook"
            # quick-sharun takes the host's /usr/share folder of the app's name with it: the .deb's, installed here
            run_cmd rm -rf -- "${appdir:?}/share/$(basename "$appdir" .AppDir)" || die "could not remove the installed app's copy"
            printf '%s\n' "$APPIMAGE_ZONEINFO_HOOK" >"$appdir/bin/02-zoneinfo.hook" || die "could not write the time zone hook"
            (cd "$dir" && APPDIR=$appdir OUTNAME=${image##*/} run_cmd sh "$quick_sharun" --make-appimage) \
                || die "could not remake $(rel "$image")"
            # The bundle step signed the image it made, for the updater: sign the remade one.
            if [ -f "$image.sig" ]; then resign_desktop_update "$image"; fi
        done
    done
}

# Sign the update artifact $1 again, as the bundle step did before it was remade, with the app's version in the
# signature: TAURI_SIGNING_PRIVATE_KEY is the key or its file, and TAURI_SIGNING_PRIVATE_KEY_PASSWORD its password.
resign_desktop_update() {
    local file=$1 version key=${TAURI_SIGNING_PRIVATE_KEY:-}
    version=$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "$ROOT/crates/moqui-desktop/tauri.conf.json")
    [ -n "$version" ] || die "no version in crates/moqui-desktop/tauri.conf.json"
    [ -n "$key" ] || die "no TAURI_SIGNING_PRIVATE_KEY to sign $(rel "$file") again"
    run_cmd rm -f -- "$file.sig" || die "could not remove the signature of $(rel "$file")"
    if [ -f "$key" ]; then
        # The CLI's signer takes a key file only as TAURI_SIGNING_PRIVATE_KEY_PATH, and not with the key's variable.
        (unset TAURI_SIGNING_PRIVATE_KEY && export TAURI_SIGNING_PRIVATE_KEY_PATH=$key \
            && run_cmd cargo tauri signer sign --app-version "$version" "$file")
    else
        run_cmd cargo tauri signer sign --app-version "$version" "$file"
    fi || die "could not sign $(rel "$file") again"
}

# ========== the Flatpak ==========

# The Flatpak's files (docs/Build-Test.md, "The Flatpak"): the manifest, the launcher and the desktop's metadata.
# They name the project's app; desktop_flatpak_tree puts in the id and the name of this build.
FLATPAK_FILES=crates/moqui-desktop/linux/flatpak
# The programs the dev tools take from the computer around the sandbox when they may (linux/flatpak/outside.sh); the
# runtime has none of them.
FLATPAK_OUTSIDE='git gh podman docker cargo rustc rustup node npm npx'
# Where the runtime the app names comes from: for the build here, and in the bundle for the person who installs it.
FLATPAK_RUNTIME_REPO=https://dl.flathub.org/repo/flathub.flatpakrepo

# The --bundles that Tauri makes for the list $1: a Flatpak is packed from the .deb's tree, as Tauri has no bundler for it.
desktop_tauri_bundles() {
    local item list=
    for item in ${1//,/ }; do
        [ "$item" != flatpak ] || item=deb
        case ",$list," in *",$item,"*) ;; *) list=${list:+$list,}$item ;; esac
    done
    printf '%s\n' "$list"
}

# What packs a Flatpak here, or how to get it; asked before a build that takes minutes.
need_flatpak_tools() {
    [ "$(uname -s)" = Linux ] || die "a Flatpak is made on Linux"
    dry_run && return 0
    command -v flatpak >/dev/null 2>&1 && command -v flatpak-builder >/dev/null 2>&1 \
        || die "the Flatpak needs flatpak and flatpak-builder: sudo apt install flatpak flatpak-builder (or your distribution's)"
    flatpak remotes --columns=name 2>/dev/null | grep -qx flathub \
        || die "the Flatpak's runtime comes from Flathub, which is no remote here:" \
            "flatpak remote-add --user --if-not-exists flathub $FLATPAK_RUNTIME_REPO"
}

# Lay out the tree Tauri's deb bundler made, $1 (its data directory), in $2 as the Flatpak's /app: the executables, CEF
# and the helpers in one directory, desktop/, where each finds the others beside it, and the resources in lib/<product>,
# where Tauri looks for them from there. $3 is the version.
desktop_flatpak_tree() {
    local data=$1 tree=$2 version=$3 product id files=$ROOT/$FLATPAK_FILES icon size date name
    product=$(desktop_app_name) id=$(desktop_app_id)
    [ -x "$data/usr/share/$product/moqui-desktop" ] && [ -f "$data/usr/share/$product/libcef.so" ] \
        || die "$(rel "$data") is not the desktop app's .deb tree: no usr/share/$product/moqui-desktop with libcef.so"
    rm -rf -- "${tree:?}" || return 1
    mkdir -p "$tree/bin" "$tree/desktop" "$tree/lib/outside" "$tree/share/applications" "$tree/share/metainfo" \
        "$tree/share/licenses/$id" || return 1
    cp -a --reflink=auto "$data/usr/share/$product/." "$tree/desktop/" || return 1
    # the sidecar and the helpers; the app's own executable there is a link to the one above
    find "$data/usr/bin" -maxdepth 1 -type f -exec cp -a --reflink=auto -t "$tree/desktop" {} + || return 1
    cp -a --reflink=auto "$data/usr/lib/$product" "$tree/lib/$product" || return 1
    install -m 755 "$files/moqui-desktop.sh" "$tree/bin/moqui-desktop" || return 1
    install -m 755 "$files/outside.sh" "$tree/lib/outside/.outside" || return 1
    for name in $FLATPAK_OUTSIDE; do ln -s .outside "$tree/lib/outside/$name" || return 1; done
    desktop_flatpak_file "$SIGNING_DESKTOP_ID.desktop" >"$tree/share/applications/$id.desktop" || return 1
    install -m 644 "$ROOT/LICENSE.md" "$tree/share/licenses/$id/" || return 1
    date=$(git -C "$ROOT" log -1 --format=%cs 2>/dev/null) || date=
    desktop_flatpak_file "$SIGNING_DESKTOP_ID.metainfo.xml" \
        | sed -e "s/@VERSION@/$version/" -e "s/@DATE@/${date:-$(date +%F)}/" \
            >"$tree/share/metainfo/$id.metainfo.xml" || return 1
    for icon in 32x32:32x32 64x64:64x64 128x128:128x128 256x256:128x128@2x; do
        size=${icon%%:*}
        install -Dm 644 "$ROOT/crates/moqui-desktop/icons/${icon#*:}.png" \
            "$tree/share/icons/hicolor/$size/apps/$id.png" || return 1
    done
}

# The Flatpak's file $1 (FLATPAK_FILES) as this build's: its id, its name, who made it, and what kind of build it is. The
# project's pages and issues are none of someone else's app.
desktop_flatpak_file() {
    local id name maker notice
    id=$(desktop_app_id) name=$(desktop_app_name)
    if signing_project_id "$id"; then
        maker='The Moqui project'
        notice='This is a development build, for trying MR Moqui out. It has no production signature, and the project gives no assurance that it is fit or safe for any use.'
        [ "$name" != "$SIGNING_DESKTOP_NAME" ] || name='MR Moqui'
        sed -e "s/@NOTICE@/$notice/" -e "s/MR Moqui on this computer/$name on this computer/" \
            -e "s/^Name=.*/Name=$name/" -e "s/<name>MR Moqui</<name>$name</" -e "s/org\.moqui\.desktop/$id/g" \
            "$ROOT/$FLATPAK_FILES/$1"
        return
    fi
    maker=$(signing_xml "${MOQUI_SIGNING_MAKER:-$name}" | sed -e 's/[\\&/]/\\&/g')
    notice="Built by $maker from MR Moqui, which is open source. It is not a release of the MR Moqui project."
    sed -e "s/@NOTICE@/$notice/" -e '/<url type=/d' -e "s/<developer id=\"org\.moqui\">/<developer id=\"${id%.*}\">/" \
        -e "s/The Moqui project</$maker</" -e "s/MR Moqui on this computer/$name on this computer/" \
        -e "s/^Name=.*/Name=$name/" -e "s/<name>MR Moqui</<name>$name</" -e "s/org\.moqui\.desktop/$id/g" \
        "$ROOT/$FLATPAK_FILES/$1"
}

# Pack the .deb's tree $1 as the Flatpak file $2, of the version $3. The work is in target/flatpak: the tree and the
# manifest (app), what flatpak-builder keeps of the other modules (state), and the repository the file is made from.
desktop_flatpak() {
    local data=$1 out=$2 version=$3 work=$ROOT/target/flatpak id
    id=$(desktop_app_id)
    need_flatpak_tools
    if dry_run; then
        show_cmd flatpak-builder "$work/build" "$work/app/$id.yml"
        show_cmd flatpak build-bundle "$work/repo" "$out" "$id" stable
        return 0
    fi
    mkdir -p "$work/app" "$(dirname "$out")" || die "could not make $(rel "$work")"
    desktop_flatpak_tree "$data" "$work/app/tree" "$version" || die "could not lay out the Flatpak from $(rel "$data")"
    desktop_flatpak_file "$SIGNING_DESKTOP_ID.yml" >"$work/app/$id.yml" || die "could not write the Flatpak's manifest"
    # only this build's app in the repository
    run_cmd rm -rf -- "$work/repo" "$out" || die "could not remove the last Flatpak"
    run_cmd flatpak-builder --user --install-deps-from=flathub --force-clean --state-dir="$work/state" --repo="$work/repo" \
        "$work/build" "$work/app/$id.yml" || die "flatpak-builder failed"
    run_cmd flatpak build-bundle --runtime-repo="$FLATPAK_RUNTIME_REPO" "$work/repo" "$out" "$id" stable \
        || die "could not write $(rel "$out")"
    # the tree and the build are copies of what the bundle has, gigabytes of them
    run_cmd rm -rf -- "$work/app" "$work/build" "$work/repo"
    info "The Flatpak: $(rel "$out") (flatpak install --user $(rel "$out"))"
}

# The desktop app's version, tauri.conf.json's.
desktop_version() {
    sed -n 's/^  "version": "\(.*\)",$/\1/p' "$ROOT/crates/moqui-desktop/tauri.conf.json"
}

# The tree of the .deb of the version $2 in $1, which the bundler leaves beside it.
desktop_deb_tree() {
    printf '%s\n' "$1/$(desktop_app_name)_$2_$(case $(uname -m) in aarch64) echo arm64 ;; *) echo amd64 ;; esac)/data"
}

# The Flatpak's file name for the version $1 on this machine's architecture: the release's name, or the app's id for an
# app of someone's own that has no release name, as the project's would say that it is the project's.
desktop_flatpak_name() {
    local id name
    id=$(desktop_app_id) name=$(release_name)-desktop
    if release_is_ours && ! signing_project_id "$id"; then name=$id; fi
    printf '%s-%s-linux-%s.flatpak\n' "$name" "$1" "$(uname -m)"
}

# The notices of what a bundled desktop app ships beside the framework, in $2 (plans/archive/License-Review.md, "Servo,
# Chromium, OpenSearch"): Chromium's, as CEF's distribution has them (CREDITS.html), since the app's window and its PDF
# engine are Chromium. The distribution is the one of the app's Cargo.lock ($1), at CEF_PATH (use_cef_distribution).
stage_desktop_notices() {
    local lock=$1 stage=$2 version source credits
    version=$(cef_version "$lock")
    # one distribution, use_cef_distribution's: the app's version, or its notices are another's
    source=$(cef_distribution_dir)
    credits=$source/CREDITS.html
    [ -f "$credits" ] || dry_run || die "no CREDITS.html of CEF $version in $source"
    grep -qsF -- "$version" "$source/include/cef_version.h" "$source/archive.json" || dry_run ||
        die "the CEF in $source is not $version, the version the app takes ($(rel "$lock"))"
    run_cmd mkdir -p "$stage" || die "could not create $(rel "$stage")"
    run_cmd cp "$credits" "$stage/chromium-credits.html" || die "could not stage $credits"
}

# The moqui binary a bundled desktop app runs as its sidecar node (crates/moqui-desktop/src/node/sidecar.rs), in $1 as
# moqui-<host triple>, the name bundle.externalBin looks for; the bundle puts it beside the app's executable as moqui,
# and the .deb installs it as /usr/bin/moqui.
# It is the Maximal package's binary, the package the app links, built first so it is not stale, with the CPU ML helper
# beside it (stage_desktop_ml_helper).
stage_desktop_sidecar() {
    local stage=$1 bin triple
    bin=$(ML_HELPER_NEEDED=1 moqui_binary release) || exit 1
    triple=$(rustc -vV | sed -n 's/^host: //p')
    [ -n "$triple" ] || die "could not get the host target triple from rustc -vV"
    run_cmd mkdir -p "$stage" || die "could not create $(rel "$stage")"
    run_cmd cp "$bin" "$stage/moqui-$triple" || die "could not stage $(rel "$bin") for the bundle"
}

# The ML helper (the Maximal package's CPU helper, built with the sidecar by stage_desktop_sidecar; Metal and Accelerate
# on macOS) in $1 as moqui-ml-helper-<host triple> (.exe on Windows), the name bundle.externalBin looks for, so the
# bundle puts it beside the app's executable and the sidecar moqui: the node in either runs the built-in engine in it,
# found beside its executable.
stage_desktop_ml_helper() {
    local stage=$1 helper triple
    helper=$(ml_helper_beside "$(binary_path release)") || exit 1
    triple=$(rustc -vV | sed -n 's/^host: //p')
    [ -n "$triple" ] || die "could not get the host target triple from rustc -vV"
    run_cmd mkdir -p "$stage" || die "could not create $(rel "$stage")"
    run_cmd cp "$helper" "$stage/$(desktop_ml_helper_name "$triple")" || die "could not stage $(rel "$helper") for the bundle"
}

# The helper's name in the bundle's staging for the target triple $1: moqui-ml-helper-<triple>, .exe for Windows.
desktop_ml_helper_name() {
    case $1 in
        *-windows-*) printf 'moqui-ml-helper-%s.exe\n' "$1" ;;
        *) printf 'moqui-ml-helper-%s\n' "$1" ;;
    esac
}

# The GPL helper (the Maximal package's, built by gpl_helper_for_package) in $1 as moqui-gpl-helper-<host triple>,
# the name bundle.externalBin looks for, so the bundle puts it beside the sidecar moqui, which looks for it there; its source
# offer (GPL-3.0 §6) in the notices $2.
stage_desktop_gpl_helper() {
    local stage=$1 notices=$2 helper triple suffix=''
    helper=$(gpl_helper_for_package release) || exit 1
    triple=$(rustc -vV | sed -n 's/^host: //p')
    [ -n "$triple" ] || die "could not get the host target triple from rustc -vV"
    ! moq_on_windows || suffix=.exe
    run_cmd mkdir -p "$stage" "$notices" || die "could not create $(rel "$stage")"
    run_cmd cp "$helper" "$stage/moqui-gpl-helper-$triple$suffix" || die "could not stage $(rel "$helper") for the bundle"
    dry_run || gpl_helper_source_offer "$notices/moqui-gpl-helper-SOURCE-OFFER.txt" "$helper" ||
        die "could not write the GPL helper's source offer"
}

# The client's shell, in $1, in the layout moqui_client::assets reads (crates/moqui-client/src/assets.rs): the shell's
# page and scripts as shell/, and the webroot's client and the libraries the shell loads as webroot/js, webroot/css and
# webroot/libs/<id>; and the framework's model scripts with their catalog as ml/, which speech on the device runs
# (moqui_client::speech, plans/archive/Machine-Learning.md §2.10): versioned with the app, only the weights are
# downloaded. Both apps carry it: a desktop bundle in its resources (target/desktop-shell), the mobile app embedded as
# its Tauri assets (target/mobile-shell, its frontendDist).
stage_client_shell() {
    ensure_js
    js_report_fonts || return 1
    local stage=$1 webroot=$ROOT/runtime/$BASE_SET/webroot/screen/webroot lib
    need_tool rsync
    # the libraries of shell/libs.txt only: one dropped from the list goes from the stage too
    run_cmd rm -rf -- "${stage:?}/webroot/libs"
    run_cmd mkdir -p "$stage/webroot/libs" || die "could not create $(rel "$stage")"
    run_cmd rsync -a --delete --exclude '.DS_Store' --exclude bundled-screens.txt --exclude screens \
        "$ROOT/crates/moqui-desktop/shell/" "$stage/shell/" || die "could not stage the shell"
    # not the browser's vault module (js/vault): the apps run the vault natively (moqui_client::vault, V5), and the
    # shell's pages never load it
    for lib in js css; do
        run_cmd rsync -a --delete --delete-excluded --exclude '.DS_Store' --exclude '/vault/' "$webroot/$lib/" "$stage/webroot/$lib/" \
            || die "could not stage webroot/$lib"
    done
    run_cmd rsync -a --delete --exclude '.DS_Store' "$ROOT/runtime/$BASE_SET/framework/ml/" "$stage/ml/" \
        || die "could not stage the framework's model scripts"
    local part files
    while IFS= read -r lib; do
        case $lib in '' | '#'*) continue ;; esac
        # "<lib> <part>": only the files the library's parts.json lists for that part (OpenLayers' main part,
        # plans/archive/Maps-Offline.md §2.5), else the whole library
        part=${lib#* }
        [ "$part" != "$lib" ] || part=
        lib=${lib%% *}
        if [ -n "$part" ]; then
            files=$(node -e 'const parts = JSON.parse(require("fs").readFileSync(process.argv[1], "utf8"));
                const list = parts[process.argv[2]];
                if (!Array.isArray(list) || !list.length || list.some((name) => typeof name !== "string" || name.split("/").some((seg) => !seg || seg === "." || seg === "..")))
                    process.exit(1);
                process.stdout.write(list.join("\n") + "\n");' "$webroot/libs/$lib/parts.json" "$part") \
                || die "webroot/libs/$lib/parts.json names no part $part"
            run_cmd rm -rf -- "${stage:?}/webroot/libs/$lib"
            run_cmd mkdir -p "$stage/webroot/libs/$lib" || die "could not create $(rel "$stage")"
            printf '%s' "$files" | run_cmd rsync -a --files-from=- "$webroot/libs/$lib/" "$stage/webroot/libs/$lib/" \
                || die "could not stage the $part part of webroot/libs/$lib"
        else
            run_cmd rsync -a --delete --exclude '.DS_Store' "$webroot/libs/$lib/" "$stage/webroot/libs/$lib/" \
                || die "could not stage webroot/libs/$lib"
        fi
    done < "$ROOT/crates/moqui-desktop/shell/libs.txt"
}

# The runtime a bundled desktop app carries in its resources, in $1: what ./moq archive --no-data puts in, less the
# binary and the data, with the production conf as MoquiConf.xml. The app links these from its runtime in the app data
# directory (crates/moqui-desktop/src/runtime_dir.rs), so only the read-only parts are staged.
stage_desktop_runtime() {
    local stage=$1 name line
    need_tool rsync
    run_cmd mkdir -p "$stage" || die "could not create $(rel "$stage")"
    # components/dev: the Dev AIDE and the example, which load only on a dev instance (the tray's Developer tools). No
    # tests or plans, as in ./moq archive: the test set and each component's test/, plan/ and plans/.
    local -a excludes no_tests
    # what no archive takes, the GPL helper (docs/Build-Test.md, The GPL helper) among it, nor an instance's secrets
    excludes=(--exclude .env --exclude '.env.*')
    while IFS= read -r line; do excludes+=(--exclude "$line"); done < <(archive_rsync_excludes)
    for name in components conf; do
        no_tests=()
        [ "$name" != components ] || no_tests=(--exclude "/${TEST_SET#components/}/" --exclude '/*/*/test/'
            --exclude '/*/*/plan/' --exclude '/*/*/plans/')
        if [ -d "$RUNTIME_DIR/$name" ]; then
            run_cmd rsync -a --delete --delete-excluded "${excludes[@]}" ${no_tests[@]+"${no_tests[@]}"} \
                "$RUNTIME_DIR/$name/" "$stage/$name/" || die "could not stage runtime/$name"
        else
            run_cmd rm -rf -- "${stage:?}/$name"
        fi
    done
    run_cmd cp "$RUNTIME_DIR/$PRODUCTION_CONF" "$stage/MoquiConf.xml" || die "could not stage MoquiConf.xml"
}

# ========== clean-desktop and clean-mobile ==========

# Each of the paths given that is there, one a line.
existing_paths() {
    local path
    for path in "$@"; do
        if [ -e "$path" ] || [ -L "$path" ]; then printf '%s\n' "$path"; fi
    done
}

# The desktop app's build output but its cargo units in target/'s host profiles (app_clean_units), one path a line:
# what ./moq desktop stages and bundles in target/, what tauri-build generates in the crate, the lock ./moq desktop
# copies there, and a target/ that a cargo run left in the crate or in the glue's. target/moqui-app stays, since ./moq
# build links the add-on components through it too.
desktop_clean_paths() {
    existing_paths "$ROOT"/target/desktop-runtime "$ROOT"/target/desktop-shell "$ROOT"/target/desktop-bin \
        "$ROOT"/target/desktop-notices "$ROOT"/target/flatpak "$ROOT"/target/debug/bundle \
        "$ROOT"/target/release/bundle "$ROOT"/crates/moqui-desktop/gen "$ROOT"/crates/moqui-desktop/Cargo.lock \
        "$ROOT"/crates/moqui-desktop/target "$ROOT"/crates/moqui-client-tauri/target
}

# The Android app's build output but its cargo units in target/'s host profiles (app_clean_units), one path a line:
# cargo's output for the Android targets, the staged shell, the emulator's log, a target/ that a cargo run left in the
# crate or in the glue's, tauri-build's schemas, and in gen/android what its .gitignore files leave out as build
# output: Gradle's, and what the Tauri CLI writes on each build (so no android init is needed after). The local and
# signing files those .gitignore files also leave out stay: local.properties, key.properties, keystore.properties and
# google-services.json. The list is written out rather than taken from git, as a source archive has no .git.
mobile_clean_paths() {
    local android=$ROOT/crates/moqui-mobile/gen/android
    existing_paths "$ROOT"/target/*-linux-android* "$ROOT"/target/mobile-shell "$ROOT"/target/android-emulator.log \
        "$ROOT"/crates/moqui-mobile/target "$ROOT"/crates/moqui-mobile/gen/schemas "$ROOT"/crates/moqui-client-tauri/target \
        "$android"/.gradle "$android"/build "$android"/.kotlin "$android"/.tauri "$android"/tauri.settings.gradle \
        "$android"/buildSrc/.gradle "$android"/buildSrc/build "$android"/buildSrc/.kotlin \
        "$android"/app/build "$android"/app/.cxx "$android"/app/.externalNativeBuild "$android"/app/.kotlin \
        "$android"/app/tauri.build.gradle.kts "$android"/app/proguard-tauri.pro "$android"/app/tauri.properties \
        "$android"/app/src/main/assets/tauri.conf.json
    # the generated Kotlin, and the links to the app's libraries in target/
    [ ! -d "$android/app/src/main" ] \
        || find "$android/app/src/main" -type d -name generated -prune -print -o -path '*/jniLibs/*' -name '*.so' -print
}

# The directories mobile_clean_paths leaves empty, which gen/android has none of in git.
remove_mobile_empty_dirs() {
    local dir
    for dir in "$ROOT"/crates/moqui-mobile/gen/android/app/src/main/jniLibs \
        "$ROOT"/crates/moqui-mobile/gen/android/app/src/main/assets; do
        [ ! -d "$dir" ] || run_cmd find "$dir" -depth -type d -empty -delete || return 1
    done
}

# The cargo units of the app crate $1 (crates/moqui-desktop or crates/moqui-mobile) in target/debug and target/release:
# each package of its Cargo.lock whose name the repository's lock does not have (Tauri, CEF, wry and the rest, the app
# and its glue), by cargo clean -p, so the server's build stays. cargo clean -p takes a name only (it cleans every
# version of it), so a package the server builds at another version is left, for clean-all. moqui-app is left out,
# since ./moq build links the add-on components through target/moqui-app too. $2 is --locked for an app whose lock is committed, so the clean never
# rewrites it. A failure is reported and the clean goes on; clean-all removes the rest.
app_clean_units() {
    local dir=$1 locked=${2:-} lock=$ROOT/$1/Cargo.lock spec profile
    local -a specs flags
    [ -d "$ROOT/target/debug" ] || [ -d "$ROOT/target/release" ] || return 0
    if [ ! -f "$lock" ] || [ ! -f "$ROOT/Cargo.lock" ]; then
        warn "no $( [ -f "$lock" ] && echo Cargo.lock || echo "$dir/Cargo.lock"), so the app's cargo units in target/" \
            "stay (clean-all removes them)"
        return 0
    fi
    if [ "$dir" = crates/moqui-desktop ] && [ ! -f "$ROOT/target/moqui-app/Cargo.toml" ]; then
        warn "no target/moqui-app, which the desktop app links, so its cargo units in target/ stay (clean-all removes them)"
        return 0
    fi
    specs=()
    while IFS= read -r spec; do
        [ -z "$spec" ] || specs+=(-p "$spec")
    done < <(awk 'FNR == NR { root[$1]; next } !($1 in root) && $1 != "moqui-app" && !($1 in seen) { seen[$1]; print $1 }' \
        <(lock_packages "$ROOT/Cargo.lock") <(lock_packages "$lock"))
    [ ${#specs[@]} -gt 0 ] || return 0
    need_tool cargo
    for profile in debug release; do
        [ -d "$ROOT/target/$profile" ] || continue
        flags=(--offline)
        [ -z "$locked" ] || flags+=("$locked")
        [ "$profile" = debug ] || flags+=(--release)
        run_cmd cargo clean "${flags[@]}" --manifest-path "$ROOT/$dir/Cargo.toml" --target-dir "$ROOT/target" \
            "${specs[@]}" \
            || warn "cargo clean of the $dir units in target/$profile failed: they stay (clean-all removes them)"
    done
}

task_clean_desktop() { clean_app desktop "$@"; }

task_clean_mobile() { clean_app mobile "$@"; }

# clean-desktop or clean-mobile ($1): the app's cargo units first, while the desktop's lock and target/moqui-app are
# there to resolve them, then its other build output.
clean_app() {
    local app=$1 arg path
    shift
    for arg in "$@"; do
        case "$arg" in --dry-run) local MOQ_DRY_RUN=1 ;; *) die "unknown clean-$app option: $arg" ;; esac
    done
    local -a paths
    paths=()
    while IFS= read -r path; do
        [ -z "$path" ] || paths+=("$path")
    done < <("${app}_clean_paths")
    info "Removing the $app app's cargo units in target/debug and target/release, and:"
    for path in ${paths[@]+"${paths[@]}"}; do du -sh "$path" || return 1; done
    if [ "$app" = desktop ]; then
        info "Keeping target/moqui-app, which ./moq build uses too, and the CEF download in $(cef_distribution_dir)."
        app_clean_units crates/moqui-desktop
    else
        info "Keeping local.properties, the signing files and google-services.json in crates/moqui-mobile/gen/android."
        app_clean_units crates/moqui-mobile --locked
    fi
    for path in ${paths[@]+"${paths[@]}"}; do run_cmd rm -rf -- "$path" || return 1; done
    [ "$app" = desktop ] || remove_mobile_empty_dirs
}

# ========== help ==========

help_desktop() {
    cat <<'EOF'
Runs (dev, the default) or bundles (build) the desktop app in crates/moqui-desktop: Tauri 3 (alpha)
on Chromium (CEF). The node runs in the app's own process, or as the moqui binary in a child process
(the sidecar) with MOQUI_DESKTOP_NODE=sidecar or the tray's node item (plans/archive/Mobile-Desktop.md,
configurations 1 and 2). With MOQUI_DESKTOP_NODE=client, or the tray's client item, there is no node:
the app is a client of a remote server, with its bundled shell in crates/moqui-desktop/shell
(configuration 3), whose files build stages in the bundle too. dev's sidecar is target/release/moqui, else target/debug/moqui (./moq build);
build puts the Maximal binary in the bundle, with the built-in engine's CPU helper, moqui-ml-helper
(Metal on a Mac), beside it and the app, and the GPL helper, moqui-gpl-helper, beside it; dev builds that helper beside the dev app in target/debug
(target/release with --release), unless MOQ_ML_HELPER=0. It first writes target/moqui-app, the crate that links
the framework and the component crates, which the app depends on. It needs the Tauri CLI of the same
version, from cargo:

    cargo install tauri-cli --version 3.0.0-alpha.7 --locked

The first build downloads CEF (about 1 GB) into the tauri-cef cache (CEF_PATH to use another).
On Windows it also downloads CMake and Ninja into %USERPROFILE%\.moqui when they are not on PATH
(MOQUI_CMAKE and MOQUI_NINJA to use another). The C++ compiler is still Visual Studio Build Tools.
dev runs on this repository's runtime (MOQUI_RUNTIME to use another); a bundled app keeps its
runtime in the app data directory. See crates/moqui-desktop/README.md.

build makes a development build, with no production signature (the macOS app signed ad hoc), no updates
and the project's id. To sign and distribute the app as yours, set these in the environment or in the
settings file of ./moq signing (docs/Signed-Builds.md); a production key signs no org.moqui id:

    MOQUI_DESKTOP_APP_ID          the app's id, its links' scheme and the Flatpak's id (default
                                  org.moqui.desktop): three or more parts of lower-case letters and digits
    MOQUI_DESKTOP_APP_NAME        its name (default MR-Moqui)

    APPLE_SIGNING_IDENTITY        macOS: sign the app, the moqui sidecar and the CEF helpers
                                  (or APPLE_CERTIFICATE and APPLE_CERTIFICATE_PASSWORD, a .p12)
    APPLE_ID, APPLE_PASSWORD, APPLE_TEAM_ID
                                  macOS: notarize the signed app (or APPLE_API_KEY,
                                  APPLE_API_ISSUER and APPLE_API_KEY_PATH)
    MOQUI_DESKTOP_UPDATER_PUBKEY    the update feed's public key (cargo tauri signer generate)
    MOQUI_DESKTOP_UPDATER_ENDPOINT  the feed's https:// URLs, separated by spaces
    TAURI_SIGNING_PRIVATE_KEY       the key that signs the updates, or its file; with
                                    TAURI_SIGNING_PRIVATE_KEY_PASSWORD

Options:
      --release        Optimized (build always is)
      --no-gpl-helper  build: leave out the GPL helper, which the bundle otherwise carries beside the
                       sidecar (target/release/moqui-gpl-helper, built with its media subcommand) with
                       its source offer in the notices; also MOQ_PACKAGE_GPL_HELPER=0
      --bundles LIST   build: only these bundles, separated by commas (flatpak, deb, appimage, rpm on
                       Linux; app, dmg on macOS, where a dmg keeps its app too), not all of
                       tauri.conf.json's targets, which have no flatpak

--bundles flatpak has Tauri make the .deb and packs its tree as a Flatpak, the Linux download of a
release, in target/<...>/release/bundle/flatpak (crates/moqui-desktop/linux/flatpak). It needs flatpak,
flatpak-builder and Flathub, from which the first build gets the GNOME runtime and SDK (about 3 GB):

    sudo apt install flatpak flatpak-builder
    flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo

On macOS Finder lays out the dmg's window, so build first asks for the terminal's permission to
control it; CI=true makes a dmg with a plain window and does not ask.
EOF
}

help_android() {
    cat <<'EOF'
The Android app in crates/moqui-mobile: Tauri on Android's WebView (the wry runtime), with the
client crate (plans/archive/Mobile-Desktop.md, MD6). Commands:

    emulator   Start the emulator (the AVD in MOQUI_ANDROID_AVD, default moqui-36) and wait for
               it to boot: in a hidden window, or shown with --window (with no display,
               -no-window, where dev cannot install: it waits for a boot animation that
               never runs). Creates the AVD from the installed system image
               (system-images;android-36;google_apis_playstore;<arch>) when missing.
               It needs only the SDK. Stop it with: adb -s <its serial> emu kill
    init       cargo tauri android init: regenerates what gen/android does not keep in git
    dev        cargo tauri android dev, on the running emulator or a phone over adb (the default)
    build      cargo tauri android build: an APK and an AAB for each target, debug unless
               --release (e.g. ./moq android build --target x86_64 --apk)

dev and build stage the client's shell, which the app embeds, in target/mobile-shell first. The
app's version name is the crate's version (crates/moqui-mobile/Cargo.toml), and its version code
major*1000000 + minor*1000 + patch.

--phone builds the phone APK, a direct download: the default APK and the phone's SIM texts and
default phone app (cargo feature phone, crates/tauri-plugin-sim-sms and -sim-dialer), as
org.moqui.phone, "MR Moqui Phone" (MOQUI_ANDROID_PHONE_APP_ID and MOQUI_ANDROID_PHONE_APP_LABEL when set,
else MOQUI_ANDROID_APP_ID and MOQUI_ANDROID_APP_LABEL), so it installs beside the default APK, whose id (MOQUI_ANDROID_DEFAULT_APP_ID, default
org.moqui.mobile) it looks for. A release makes both: build --release, then build --release
--phone. Native push needs the phone APK's id in google-services.json too.

Speech on the device is in every build (cargo feature speech, the app's default; plans/archive/Machine-Learning.md
§2.10, D40): dictation and reading aloud by the built-in engine on the CPU while the app is in front,
its models downloaded as the person allows. --no-speech leaves it out (about 20 MB less in the APK);
the shell then uses the server's speech.

A release build is signed with this machine's development key, which is made the first time
(~/.config/moqui/android-development.p12) and whose certificate says that it is no production
signature; the app is then named "MR Moqui Dev". For a production key of your own, set these in the
environment or in the settings file of ./moq signing (docs/Signed-Builds.md), with an app id of your own
(MOQUI_ANDROID_APP_ID): a production key signs no org.moqui id.

    MOQUI_ANDROID_KEYSTORE           the keystore (.jks or .p12), an absolute path; none for an unsigned
                                     build, which someone else signs
    MOQUI_ANDROID_KEYSTORE_PASSWORD  its password
    MOQUI_ANDROID_KEY_ALIAS          the key's alias
    MOQUI_ANDROID_KEY_PASSWORD       the key's password, when it is not the store's

or the passwords' files (their first line): MOQUI_ANDROID_KEYSTORE_PASSWORD_FILE and
MOQUI_ANDROID_KEY_PASSWORD_FILE. A release build runs Gradle with no daemon, so none is left
running with the passwords. A prerelease version (0.2.0-rc1) is built only as an APK (--release --apk):
its version code is its release's, which Play then refuses for the release. Android installs no update
signed by another key: an app signed with the development key of another machine, or with your production
key, installs only once the one there is removed, with its data.

Other arguments go to the Tauri CLI. The Android SDK is ANDROID_HOME, else ~/Android/Sdk or
~/Library/Android/sdk; the NDK the newest under its ndk/ (or ANDROID_NDK_HOME); the JDK JAVA_HOME,
else the javac on the PATH (scripts/android-env.sh). It needs the Tauri CLI of the desktop app
and the Rust targets:

    cargo install tauri-cli --version 3.0.0-alpha.7 --locked
    rustup target add x86_64-linux-android aarch64-linux-android

The Gradle project downloads Gradle, the Android Gradle plugin and the SDK platform it compiles
against on its first build. See crates/moqui-mobile/README.md.

Options:
      --release        Optimized, for dev and build
      --phone          dev and build: the phone APK (the SIM texts and the default phone app)
      --speech         dev and build: speech on the device (dictation and reading aloud, off by default)
      --window         emulator: show the emulator's window
EOF
}

help_clean_desktop() {
    cat <<'EOT'
Removes the desktop app's build output and keeps the server's build. First, by cargo clean -p in
target/debug and target/release, the units of each package of crates/moqui-desktop/Cargo.lock
whose name the repository's Cargo.lock does not have (Tauri, CEF, the app and the Tauri glue;
cargo cleans by name, so one the server builds at another version stays for clean-all). Then
what ./moq desktop stages and bundles (target/desktop-*, target/*/bundle), what tauri-build
generates (crates/moqui-desktop/gen), the copied crates/moqui-desktop/Cargo.lock, and a target/
that a cargo run left in crates/moqui-desktop or crates/moqui-client-tauri.

It keeps target/moqui-app, through which ./moq build links the add-on components too, and the CEF
download (about 1 GB) in the tauri-cef cache. clean-all removes all of this too. Preview with
--dry-run.
EOT
}

help_clean_mobile() {
    cat <<'EOT'
Removes the Android app's build output and keeps the server's build. First, by cargo clean -p in
target/debug and target/release, the host units (build scripts, macros) of each package of
crates/moqui-mobile/Cargo.lock whose name the repository's Cargo.lock does not have. Then cargo's
output for the Android targets (target/*-linux-android*), target/mobile-shell, the emulator's
log, tauri-build's schemas, a target/ that a cargo run left in crates/moqui-mobile or
crates/moqui-client-tauri, and in crates/moqui-mobile/gen/android what Gradle builds and what
the Tauri CLI writes on each build, so the next android dev or build needs no init.

It keeps local.properties, key.properties, keystore.properties and google-services.json in
gen/android, Gradle's caches in ~/.gradle, and the emulator. clean-all removes all of this too.
Preview with --dry-run.
EOT
}
