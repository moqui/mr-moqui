# shellcheck shell=bash
# moq's the binary, the conf and properties of a run, the packages, features and embedding, and ./moq build. Sourced by moq, which holds the task table; bash 3.2, as moq is.

# ========== binary, conf, and properties ==========

# Set by parse_run_opts.
OPT_PACKAGE=
# Set by the --embed options (set_embed_opt) of build, run and archive: the level of the runtime built in, and the
# programs built in.
OPT_EMBED=
OPT_EMBED_OPENSEARCH=
OPT_EMBED_CHROMIUM=
OPT_CONF=
OPT_NOBUILD=
OPT_LOCATION=
# The last --https-port's number, empty for off or none: apply_run_env gives it as the port of the URLs too.
OPT_HTTPS_PORT=
OPT_PROPS=()
OPT_REST=()

valid_property() {
    case $1 in
        '' | [0-9]* | *[!A-Za-z0-9_]*) return 1 ;;
    esac
    return 0
}

add_property() {
    local name=${1%%=*}
    case $1 in *=*) ;; *) die "-D needs name=value, not '$1'" ;; esac
    if ! valid_property "$name"; then
        case $name in
            *.*) die "-D $name: use the underscore form of the property name ($(printf '%s' "$name" | tr . _))" ;;
            *) die "-D $name: not a valid property name" ;;
        esac
    fi
    OPT_PROPS+=("$1")
}

# $1 is "run" (the first word that is not an option starts the binary's arguments), "load" (options anywhere), or
# "test" (like load, but options moq does not know go to the binary, as moqui test's own --spec, --db, ...).
# Everything else lands in OPT_REST.
parse_run_opts() {
    local mode=$1 arg took
    shift
    OPT_PACKAGE=
    OPT_EMBED=
    OPT_EMBED_OPENSEARCH=
    OPT_EMBED_CHROMIUM=
    OPT_CONF=
    OPT_NOBUILD=
    OPT_LOCATION=
    OPT_HTTPS_PORT=
    OPT_PROPS=()
    OPT_REST=()
    while [ $# -gt 0 ]; do
        arg=$1
        took=$(set_embed_opt "$@") || exit 1
        if [ -n "$took" ]; then
            set_embed_opt "$@" >/dev/null
            shift "$took"
            continue
        fi
        case $arg in
            --lite) set_package lite ;;
            --debug) set_package debug ;;
            --release) set_package release ;;
            --enterprise) set_package enterprise ;;
            -c | --conf)
                [ $# -ge 2 ] || die "$arg needs a file"
                OPT_CONF=$2
                shift
                ;;
            --conf=*) OPT_CONF=${arg#--conf=} ;;
            -p | --port | --http-port | --port=* | --http-port=*)
                local port
                if [ "$arg" = "${arg#*=}" ]; then
                    [ $# -ge 2 ] || die "$arg needs a port number"
                    port=$2
                    shift
                else
                    port=${arg#*=}
                fi
                # off is the listener's switch, its port kept (plans/archive/Runtime-Config.md 3.2)
                case $port in
                    off) OPT_PROPS+=("moqui_conf__webapp_list__webapp__WEBROOT__http_listen_enabled=false") ;;
                    '' | *[!0-9]*) die "port '$port' is not a number or off" ;;
                    *)
                        OPT_PROPS+=("moqui_conf__webapp_list__webapp__WEBROOT__http_port=$port")
                        OPT_PROPS+=("moqui_conf__webapp_list__webapp__WEBROOT__http_listen_port=$port")
                        OPT_PROPS+=("moqui_conf__webapp_list__webapp__WEBROOT__http_listen_enabled=true")
                        ;;
                esac
                ;;
            --https-port | --https-port=*)
                local https_port
                if [ "$arg" = "${arg#--https-port=}" ]; then
                    [ $# -ge 2 ] || die "$arg needs a port number or off"
                    https_port=$2
                    shift
                else
                    https_port=${arg#--https-port=}
                fi
                case $https_port in
                    off)
                        OPT_HTTPS_PORT=
                        OPT_PROPS+=("moqui_conf__webapp_list__webapp__WEBROOT__https_listen_enabled=false")
                        ;;
                    '' | *[!0-9]*) die "https port '$https_port' is not a number or off" ;;
                    *)
                        OPT_HTTPS_PORT=$https_port
                        OPT_PROPS+=("moqui_conf__webapp_list__webapp__WEBROOT__https_listen_port=$https_port")
                        OPT_PROPS+=("moqui_conf__webapp_list__webapp__WEBROOT__https_listen_enabled=true")
                        ;;
                esac
                ;;
            -D)
                [ $# -ge 2 ] || die "-D needs name=value"
                add_property "$2"
                shift
                ;;
            -D?*) add_property "${arg#-D}" ;;
            --nobuild) OPT_NOBUILD=1 ;;
            -l | --location)
                [ "$mode" = load ] || die "unknown option $arg"
                [ $# -ge 2 ] || die "$arg needs a file"
                OPT_LOCATION=$2
                shift
                ;;
            --location=*)
                [ "$mode" = load ] || die "unknown option $arg"
                OPT_LOCATION=${arg#--location=}
                ;;
            --)
                shift
                OPT_REST+=("$@")
                return 0
                ;;
            -*)
                if [ "$mode" = test ]; then
                    OPT_REST+=("$arg")
                    shift
                    continue
                fi
                if [ "$mode" = run ]; then
                    die "unknown option $arg (moqui's own arguments go after its command, or after --)"
                fi
                die "unknown option $arg"
                ;;
            *)
                if [ "$mode" = run ]; then
                    OPT_REST+=("$@")
                    return 0
                fi
                OPT_REST+=("$arg")
                ;;
        esac
        shift
    done
}

# The packages (docs/Build-Test.md): release (the Maximal package with the dev tools, the default and --release), and
# lite, debug and enterprise from --lite, --debug and --enterprise. Each builds with its own cargo profile, so their
# artifacts and binaries stay apart, and with the package feature of crates/moqui (or of the generated crate in
# target/moqui-app). The debug package's profile is dev, cargo's own debug profile.
# The Dev package (default: the develop profile, -F dev, target/develop/moqui) is commented out: release is the default
# now, with everything Dev had; likely to be removed.
package_profile() {
    case $1 in
        # default) echo develop ;;
        debug) echo dev ;;
        *) echo "$1" ;;
    esac
}

package_features() {
    case $1 in
        # default) echo dev ;;
        lite) echo lite ;;
        debug) echo maximal,devtools ;;
        release) echo maximal,devtools ;;
        enterprise) echo enterprise ;;
    esac
}

# The profile's directory under target/: cargo puts the dev profile in target/debug.
package_dir() {
    case $1 in
        # default) echo develop ;;
        *) echo "$1" ;;
    esac
}

# Record the package an option asked for ($1: lite, debug, release, or enterprise). Two different ones are an error.
set_package() {
    [ -z "$OPT_PACKAGE" ] || [ "$OPT_PACKAGE" = "$1" ] || die "--$OPT_PACKAGE and --$1 ask for two packages"
    OPT_PACKAGE=$1
}

# An --embed option of build, run or archive: $1 is the option, $2 the word after it. Sets OPT_EMBED,
# OPT_EMBED_OPENSEARCH or OPT_EMBED_CHROMIUM and prints how many words it took (1 or 2); prints nothing when $1 is not
# one. Called in a subshell for the count and again for the setting.
set_embed_opt() {
    local level
    case $1 in
        --embed)
            [ $# -ge 2 ] || die "--embed needs a level: framework, production or all"
            level=$2
            ;;
        --embed=*) level=${1#--embed=} ;;
        --embed-opensearch)
            OPT_EMBED_OPENSEARCH=1
            echo 1
            return
            ;;
        --embed-chromium)
            OPT_EMBED_CHROMIUM=1
            echo 1
            return
            ;;
        *) return ;;
    esac
    case $level in
        framework | production | all) ;;
        *) die "--embed takes framework, production or all, not '$level'" ;;
    esac
    [ -z "$OPT_EMBED" ] || [ "$OPT_EMBED" = "$level" ] || die "--embed $OPT_EMBED and --embed $level ask for two levels"
    OPT_EMBED=$level
    case $1 in --embed) echo 2 ;; *) echo 1 ;; esac
}

# The cargo features the --embed options add, each after a comma.
embed_features() {
    case $OPT_EMBED in
        production) printf ',embed-production' ;;
        all) printf ',embed-all' ;;
    esac
    [ -z "$OPT_EMBED_OPENSEARCH" ] || printf ',embed-opensearch'
    [ -z "$OPT_EMBED_CHROMIUM" ] || printf ',embed-chromium'
}

# Where the program archives a build embeds are kept, as crates/moqui-embedded-data/build.rs finds them: MOQUI_EMBED_CACHE,
# else moqui/embed in the user's cache directory.
embed_cache_dir() {
    if [ -n "${MOQUI_EMBED_CACHE:-}" ]; then
        printf '%s\n' "$MOQUI_EMBED_CACHE"
    elif moq_on_windows && [ -n "${LOCALAPPDATA:-}" ]; then
        printf '%s\n' "$(cygpath -u "$LOCALAPPDATA" 2>/dev/null || printf '%s' "$LOCALAPPDATA")/moqui/embed"
    else
        printf '%s\n' "${XDG_CACHE_HOME:-$HOME/.cache}/moqui/embed"
    fi
}

# The Rust target of this host, which names the archives in the cache: rustc's, else from uname.
embed_host_target() {
    local target
    target=$(rustc -vV 2>/dev/null | sed -n 's/^host: //p')
    if [ -z "$target" ]; then
        case $(uname -s)/$(uname -m) in
            Linux/x86_64 | Linux/amd64) target=x86_64-unknown-linux-gnu ;;
            Linux/aarch64 | Linux/arm64) target=aarch64-unknown-linux-gnu ;;
            Darwin/arm64 | Darwin/aarch64) target=aarch64-apple-darwin ;;
            Darwin/x86_64) target=x86_64-apple-darwin ;;
            *) die "no Rust target known for $(uname -s) $(uname -m)" ;;
        esac
    fi
    printf '%s\n' "$target"
}

# What the --embed options need before cargo runs: the OpenSearch and Chromium archives in the cache (downloaded when
# missing, unless MOQUI_OPENSEARCH_ARCHIVE or MOQUI_CHROMIUM_ARCHIVE names one), and for the production and all levels
# the runtime to pack (MOQUI_EMBED_RUNTIME) and its component directories (MOQUI_EMBED_COMPONENTS), so a component added
# since the last build is packed.
prepare_embed() {
    local cache='' target=''
    if [ -n "$OPT_EMBED_OPENSEARCH" ] || [ -n "$OPT_EMBED_CHROMIUM" ]; then
        cache=$(embed_cache_dir)
        target=$(embed_host_target) || exit 1
    fi
    if [ -n "$OPT_EMBED_OPENSEARCH" ] && [ -z "${MOQUI_OPENSEARCH_ARCHIVE:-}" ] &&
        [ ! -f "$cache/opensearch-$OPENSEARCH_VERSION-$target.tar.gz" ]; then
        [ "${CARGO_NET_OFFLINE:-}" != true ] || die "offline build needs the OpenSearch archive in $cache"
        info "The OpenSearch archive to embed is not in $cache yet; getting it" >&2
        (task_opensearch_download --cache-only) >&2 || die "could not get the OpenSearch archive"
    fi
    if [ -n "$OPT_EMBED_CHROMIUM" ] && [ -z "${MOQUI_CHROMIUM_ARCHIVE:-}" ] &&
        [ ! -f "$cache/chromium-$target.tar.gz" ]; then
        [ "${CARGO_NET_OFFLINE:-}" != true ] || die "offline build needs the Chromium archive in $cache"
        info "The Chromium archive to embed is not in $cache yet; getting it" >&2
        (task_chromium_download --cache-only) >&2 || die "could not get the Chromium archive"
    fi
    case $OPT_EMBED in
        production | all)
            js_report_fonts || return 1
            MOQUI_EMBED_RUNTIME=$RUNTIME_DIR
            MOQUI_EMBED_COMPONENTS=$(cd "$RUNTIME_DIR/components" 2>/dev/null && ls -d -- */*/ 2>/dev/null | tr '\n' ' ')
            export MOQUI_EMBED_RUNTIME MOQUI_EMBED_COMPONENTS
            ;;
    esac
}

binary_path() {
    local name=moqui
    if moq_on_windows; then
        name=moqui.exe
    fi
    printf '%s\n' "$ROOT/target/$(package_dir "$1")/$name"
}

# cargo build for a package ($1: lite, debug, release, or enterprise), with any more cargo arguments after it. With
# component crates in runtime/components/addon (a Cargo.toml beside a component.xml) the binary is the generated crate in
# target/moqui-app, which links them with the framework; without, it is crates/moqui. Either way it lands at
# binary_path.
build_binary() {
    local package=$1
    shift
    need_cargo
    [ "$package" = enterprise ] || ensure_pg_archive
    # before cargo: an --embed production or all build packs the whole webroot, the module with it
    ensure_js
    ensure_vault_wasm
    prepare_embed
    local -a package_args
    package_args=(--profile "$(package_profile "$package")" --no-default-features
        --features "$(package_features "$package")$(embed_features)")
    local -a addons
    local addon
    while IFS= read -r addon; do addons+=("$addon"); done < <(app_crate_dirs)
    if [ ${#addons[@]} -eq 0 ]; then
        run_cmd cargo build "${package_args[@]}" -p moqui "$@" >&2 || die "cargo build failed"
        return
    fi
    local app=$ROOT/target/moqui-app
    write_app_crate "$app" "${addons[@]}"
    local manifest=$app/Cargo.toml target_dir=$ROOT/target
    if moq_on_windows; then
        manifest=$(win_path "$manifest")
        target_dir=$(win_path "$target_dir")
    fi
    check_crate_sources "$manifest" "$app/Cargo.lock"
    run_cmd cargo build "${package_args[@]}" --manifest-path "$manifest" --target-dir "$target_dir" "$@" >&2 \
        || die "cargo build failed"
}

# Before a build that links component crates: every crate its lock ($2, brought up to date with the manifest $1) names is
# from crates.io or a git repository that deny.toml's [sources] allows, so a component's own dependency brings in no other
# source without the deployer naming it there (OWASP ASVS 15.2.4). cargo metadata downloads crates and runs none of them.
check_crate_sources() {
    if dry_run; then
        show_cmd cargo metadata --format-version 1 --manifest-path "$1"
        return
    fi
    [ -f "$ROOT/deny.toml" ] || die "no deny.toml, which names the sources the crates of a build may come from"
    cargo metadata --format-version 1 --manifest-path "$1" >/dev/null || die "cargo could not resolve the component crates"
    local refused
    refused=$(awk '
        # deny.toml: the quoted repositories of allow-git, one a line
        FNR == NR {
            sub(/#.*/, "")
            if ($0 ~ /^allow-git *=/) inside = 1
            if (inside && match($0, /"[^"]+"/)) allowed["git+" substr($0, RSTART + 1, RLENGTH - 2)]
            if (inside && $0 ~ /\]/) inside = 0
            next
        }
        $1 == "name" { gsub(/"/, "", $3); name = $3 }
        $1 == "source" {
            gsub(/"/, "", $3)
            from = $3
            sub(/[?#].*/, "", from)
            sub(/\.git$/, "", from)
            if (from != "registry+https://github.com/rust-lang/crates.io-index" && !(from in allowed)) print name " from " $3
        }' "$ROOT/deny.toml" "$2") || die "could not read the sources in $2"
    [ -z "$refused" ] || die "crates from a source that deny.toml does not name (allow-git under [sources]; add it only if you expect it):
$refused"
}

# The Postgres archive a package with embedded Postgres embeds (crates/moqui-drivers/build.rs): downloaded and stripped of
# psql by scripts/pg-payload.sh strip the first time, unless MOQUI_PG_ARCHIVE names one.
ensure_pg_archive() {
    local payload=$ROOT/scripts/pg-payload.sh archive
    [ -x "$payload" ] || return 0
    if [ -z "${MOQUI_PG_ARCHIVE:-}" ]; then
        archive=$("$payload" path) || die "could not find where the Postgres archive is kept"
        if [ ! -f "$archive" ]; then
            [ "${CARGO_NET_OFFLINE:-}" != true ] || die "offline build needs $archive"
            info "The embedded Postgres archive is not there yet; getting it ($(rel "$payload") strip)" >&2
            run_cmd "$payload" strip >&2 || die "could not get the embedded Postgres archive"
        fi
    fi
    ensure_pgvector "$payload"
}

# pgvector for the embedded Postgres (docs/data/Vector-Search.md): scripts/pg-payload.sh pgvector builds it beside the Postgres
# archive the first time, which takes a few seconds. A build without it still works, with no vector search on the embedded
# database, so a machine that cannot build it (no make, no C compiler, no network) gets a warning and goes on.
# MOQUI_PGVECTOR=0 turns the step off; MOQUI_PGVECTOR_ARCHIVE names the file (one built elsewhere, or where to build it).
ensure_pgvector() {
    local payload=$1 file
    [ "${MOQUI_PGVECTOR:-1}" != 0 ] || return 0
    file=${MOQUI_PGVECTOR_ARCHIVE:-$("$payload" pgvector-path)} || return 0
    [ ! -f "$file" ] || return 0
    if [ "${CARGO_NET_OFFLINE:-}" = true ] && [ -z "${MOQUI_PGVECTOR_SRC:-}" ]; then
        warn "offline build without the pgvector source: the embedded Postgres is built without vector search" >&2
        return 0
    fi
    info "pgvector for the embedded Postgres is not built yet; building it ($(rel "$payload") pgvector)" >&2
    run_cmd "$payload" pgvector >&2 \
        || warn "pgvector did not build: the embedded Postgres is built without vector search (MOQUI_PGVECTOR=0 skips this step)" >&2
}

ensure_js() {
    [ "${MOQ_JS_ENSURED:-}" != "$JS_LIBS" ] || return 0
    task_build_js >&2 || die "could not build browser libraries. Run ./moq build-js"
    MOQ_JS_ENSURED=$JS_LIBS
    export MOQ_JS_ENSURED
}

# The vault's browser module (js/vault/moqui_vault.wasm in the webroot), which is not kept in git: scripts/vault-wasm.sh
# builds it when it is missing or stale and says nothing when it is up to date, which takes well under a second. It runs
# once in a task and the moq tasks it starts (VAULT_WASM_ENSURED, exported). $1 soft: a failure is a warning (a task
# that runs moqui with --nobuild; the vault screens and the VaultModule spec then say the module is not built), else it
# ends the task. Nothing when the script is not there (a tree without the vault crate).
ensure_vault_wasm() {
    local script=$ROOT/scripts/vault-wasm.sh
    [ -z "${VAULT_WASM_ENSURED:-}" ] && [ -f "$script" ] || return 0
    if run_cmd bash "$script" --quiet >&2; then
        VAULT_WASM_ENSURED=1
        export VAULT_WASM_ENSURED
        return 0
    fi
    [ "${1:-}" = soft ] || die "could not build the vault's browser module ($(rel "$script"))"
    warn "could not build the vault's browser module ($(rel "$script")); the vault screens answer that it is not built"
}

# The component directories under each of $@ that have a Rust crate: a Cargo.toml beside the component.xml.
component_crate_dirs() {
    local base dir
    for base in "$@"; do
        [ -d "$base" ] || continue
        for dir in "$base"/*/; do
            dir=${dir%/}
            [ -f "$dir/component.xml" ] && [ -f "$dir/Cargo.toml" ] && printf '%s\n' "$dir"
        done
    done
}

# Components that require the generated application crate in addition to the workspace.
app_crate_dirs() {
    local addon
    component_crate_dirs "$RUNTIME_DIR/$ADDON_SET" "$RUNTIME_DIR/$TEST_SET"
    while IFS= read -r addon; do
        framework_dev_crate "$addon" || printf '%s\n' "$addon"
    done < <(component_crate_dirs "$ROOT/runtime/$DEV_SET")
}

# Whether the component crate in $1 is one of the framework's dev components, tracked in this repository and linked
# by crates/moqui under its devtools feature.
framework_dev_crate() {
    case $1 in
        "$ROOT/runtime/$DEV_SET/dev-aide" | "$ROOT/runtime/$DEV_SET/example") return 0 ;;
    esac
    return 1
}

# The [package] name in the Cargo.toml in $1.
crate_package_name() {
    sed -n '/^\[package\]/,/^\[/s/^name[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$1/Cargo.toml" | head -n 1
}

# Whether the crate in $1 declares the feature $2 in its [features] table.
crate_has_feature() {
    sed -n '/^\[features\]/,/^\[/p' "$1/Cargo.toml" | grep -q "^$2[[:space:]]*="
}

# Write $2 to the file $1 when its content differs, so cargo sees no change on a build with the same components.
write_if_changed() {
    if [ -f "$1" ] && [ "$(cat "$1")" = "$2" ]; then
        return 0
    fi
    if dry_run; then
        show_cmd write "$1"
        return 0
    fi
    printf '%s\n' "$2" >"$1" || die "could not write $1"
}

# The repository's [patch.crates-io] table, its paths made absolute, for a crate that is a workspace of its own: cargo
# takes patches only from the root manifest of the workspace it builds, so without these such a crate builds the
# crates.io releases the repository replaces, a security fix among them (docs/Build-Test.md Forks;
# plans/archive/Security-Review.md SEC-CLI-126).
root_patch_table() {
    [ -f "$ROOT/Cargo.toml" ] || return 0
    local root
    root=$(toml_path "$ROOT")
    awk -v root="$root" '
        /^\[/ { patches = ($0 == "[patch.crates-io]") }
        patches {
            gsub(/path = "/, "path = \"" root "/")
            print
        }' "$ROOT/Cargo.toml"
}

# Generate the crate in $1 that links the component crates in $2... with the framework: the components/base crates that
# crates/moqui links, then the add-on ones. The crates of runtime/components/dev (in $2... too, or the framework's own)
# are optional dependencies that the devtools feature turns on. Its Cargo.lock starts from the repository's, so the
# reviewed versions stay and only the component crates' own dependencies are added.
write_app_crate() {
    local app=$1 dir package deps="" uses="" unoptimized="" crate tui_features= devtools_features= dir_toml root_toml
    shift
    root_toml=$(toml_path "$ROOT")
    local -a dirs
    while IFS= read -r dir; do dirs+=("$dir"); done < <(component_crate_dirs "$ROOT/runtime/$BASE_SET")
    while IFS= read -r dir; do
        framework_dev_crate "$dir" && dirs+=("$dir")
    done < <(component_crate_dirs "$ROOT/runtime/$DEV_SET")
    dirs+=("$@")
    for dir in "${dirs[@]}"; do
        package=$(crate_package_name "$dir")
        [ -n "$package" ] || die "$(rel "$dir")/Cargo.toml has no [package] name"
        unoptimized+=$'\n'"[profile.dev.package.$package]"$'\n'"opt-level = 0"$'\n'"debug = true"$'\n'
        dir_toml=$(toml_path "$dir")
        case $dir in
            "$ROOT/runtime/$DEV_SET/"*)
                deps+="$package = { path = \"$dir_toml\", optional = true }"$'\n'
                devtools_features+=", \"dep:$package\""
                uses+="#[cfg(feature = \"devtools\")]"$'\n'"use ${package//-/_} as _;"$'\n'
                ;;
            *)
                deps+="$package = { path = \"$dir_toml\" }"$'\n'
                uses+="use ${package//-/_} as _;"$'\n'
                ;;
        esac
        # A component crate with its own terminal components (a tui feature, plans/Screen-TUI-Impl.md 2.9) has them
        # registered when the binary has the TUI.
        if crate_has_feature "$dir" tui; then
            tui_features+=", \"$package/tui\""
        fi
        info "Linking component crate $package ($(rel "$dir"))" >&2
    done
    if ! dry_run; then
        mkdir -p "$app/src" || die "could not create $(rel "$app")"
    fi
    for crate in moqui-lib moqui-db moqui-entity moqui-core moqui-llm moqui-git moqui-mail moqui-report moqui-collab moqui-tools moqui-calc moqui-maps moqui-audio moqui-rtc moqui-sip moqui-channels moqui-xmpp moqui-dav moqui-devkit moqui-embedded moqui-embedded-data moqui-drivers moqui-vault moqui-vault-server moqui-instance moqui-tui moqui-host; do
        unoptimized+=$'\n'"[profile.dev.package.$crate]"$'\n'"opt-level = 0"$'\n'"debug = true"$'\n'
    done
    write_if_changed "$app/Cargo.toml" "# Generated by ./moq build from the component crates in runtime. Written again on each build; do not edit.
# The moqui binary of crates/moqui, with the add-on component crates linked too.

[package]
name = \"moqui-app\"
version = \"0.1.0\"
edition = \"2021\"
publish = false

# The library names the component crates, so a program that hosts the node itself (crates/moqui-desktop) links them
# through this crate too.
[lib]
name = \"moqui_app\"
path = \"src/lib.rs\"

[[bin]]
name = \"moqui\"
path = \"src/main.rs\"

# The packages, as crates/moqui has them (docs/Build-Test.md). ./moq build picks one with --no-default-features.
[features]
default = [\"maximal\", \"devtools\"]
# dev = [\"moqui-host/dev\", \"tui\", \"devtools\"]
lite = [\"moqui-host/lite\", \"tui\"]
enterprise = [\"moqui-host/enterprise\", \"tui\"]
maximal = [\"moqui-host/maximal\", \"tui\"]
inbound-smtp = [\"moqui-host/inbound-smtp\"]
embed-production = [\"moqui-embedded-data/production\"]
embed-all = [\"moqui-embedded-data/all\"]
embed-opensearch = [\"moqui-embedded-data/opensearch\"]
embed-chromium = [\"moqui-embedded-data/chromium\"]
tui = [\"moqui-host/tui\"${tui_features}]
devtools = [\"moqui-host/devtools\"${devtools_features}]

[dependencies]
moqui-host = { path = \"$root_toml/crates/moqui-host\", default-features = false }
moqui-core = { path = \"$root_toml/crates/moqui-core\", default-features = false }
moqui-embedded-data = { path = \"$root_toml/crates/moqui-embedded-data\" }
${deps}
# The global allocator, as crates/moqui has it (src/main.rs); not on MSVC.
[target.'cfg(not(target_env = \"msvc\"))'.dependencies]
tikv-jemallocator = \"0.7\"
# Its background threads on Linux (glibc), as crates/moqui/Cargo.toml has them.
[target.'cfg(all(target_os = \"linux\", target_env = \"gnu\"))'.dependencies]
tikv-jemallocator = { version = \"0.7\", features = [\"background_threads\"] }

# Its own workspace: not a member of the repository's.
[workspace]

# The repository's crate patches: a workspace of its own takes none of the repository's (root_patch_table in
# scripts/moq/build.sh).
$(root_patch_table)

# As in the repository's workspace, a debug build leaves the framework and component crates at opt-level 0 with full
# debug info and optimizes the other dependencies, with line tables only (.cargo/config.toml). Here they are not workspace
# members, so they are named.
${unoptimized}"
    write_if_changed "$app/src/lib.rs" "// Generated by ./moq build. Written again on each build; do not edit. The component crates, each named so that its
// submit_component! entry stays in a binary that calls link(), and the built-in runtime files.

${uses}use moqui_embedded_data as _;

/// Keeps the component crates named above in the binary that calls it.
pub fn link() {}"
    write_if_changed "$app/src/main.rs" "// Generated by ./moq build. Written again on each build; do not edit. The same as crates/moqui/src/main.rs with
// the add-on component crates named too, through the library.

// jemalloc, as crates/moqui/src/main.rs has it (plans/archive/Profiling.md Round 37).
#[cfg(not(target_env = \"msvc\"))]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

fn main() {
    moqui_app::link();
    moqui_host::main();
}"
    local seed=$ROOT/Cargo.lock
    [ ! -f "$ROOT/vendor/app-Cargo.lock" ] || seed=$ROOT/vendor/app-Cargo.lock
    if [ ! -f "$app/Cargo.lock" ] || [ "$seed" -nt "$app/Cargo.lock" ]; then
        run_cmd cp "$seed" "$app/Cargo.lock" || die "could not copy Cargo.lock"
    fi
}

# The binary for a package, built first so it is not stale; with --nobuild only when it is not there. With --nobuild
# and no package option, the newer of the release and debug binaries. Which one is used goes to stderr, with a warning
# when a Rust source, Cargo.toml or Cargo.lock under crates or runtime/components is newer than it. When it builds moqui
# for a package with ml it builds the CPU ML helper beside it too (a cargo no-op when it is fresh), so ./moq run, test
# and the rest never start a new moqui beside an old helper: unless MOQ_ML_HELPER=0, and always when ML_HELPER_NEEDED
# (packaging, which puts the helper in).
moqui_binary() {
    local package=$1 bin newer built=
    if [ -n "$OPT_NOBUILD" ] && [ -z "$OPT_PACKAGE" ]; then
        local release debug
        release=$(binary_path release)
        debug=$(binary_path debug)
        if [ -x "$debug" ] && { [ ! -x "$release" ] || [ "$debug" -nt "$release" ]; }; then
            package=debug
        fi
    fi
    bin=$(binary_path "$package")
    if [ -z "$OPT_NOBUILD" ]; then
        build_binary "$package"
        built=1
    elif [ ! -x "$bin" ]; then
        info "$(rel "$bin") is not built, building it" >&2
        build_binary "$package"
        built=1
    else
        ensure_vault_wasm soft
    fi
    if [ -z "$built" ] && package_has_ml "$package"; then
        ml_helper_warn_no_vulkan "$(dirname "$bin")/$(ml_helper_name cpu)"
    fi
    if [ -n "$built" ] && package_has_ml "$package" &&
        { [ "${MOQ_ML_HELPER:-}" != 0 ] || [ -n "${ML_HELPER_NEEDED:-}" ]; }; then
        build_ml_helper "$package"
    fi
    if [ ! -x "$bin" ] && ! dry_run; then
        die "$(rel "$bin") is not there after the build"
    fi
    if [ -x "$bin" ]; then
        info "using $(rel "$bin")" >&2
        if [ -n "$OPT_NOBUILD" ]; then
            newer=$(find "$ROOT/crates" "$ROOT/runtime/components" -path '*/target' -prune -o \
                \( -name '*.rs' -o -name Cargo.toml -o -name Cargo.lock \) -newer "$bin" -print -quit 2>/dev/null)
            [ -z "$newer" ] || warn "$(rel "$bin") is older than $(rel "$newer"); drop --nobuild to build it again"
        fi
    fi
    printf '%s\n' "$bin"
}

# The binary for the package asked for (--lite, --debug, --release, --enterprise), else the Maximal package.
any_binary() {
    moqui_binary "${OPT_PACKAGE:-release}"
}

# MOQUI_CONF as an absolute path. A relative name is tried in the runtime directory, then from the caller's directory.
resolve_conf() {
    local conf=$1
    if is_abs_path "$conf"; then
        [ -f "$conf" ] || die "conf file $conf not found"
    elif [ -f "$RUNTIME_DIR/$conf" ]; then
        conf=$RUNTIME_DIR/$conf
    elif [ -f "$MOQ_CWD/$conf" ]; then
        conf=$MOQ_CWD/$conf
    else
        die "conf file $conf not found in $(rel "$RUNTIME_DIR") or $(rel "$MOQ_CWD")"
    fi
    printf '%s\n' "$conf"
}

# Exports the conf and properties from parse_run_opts. $1 is the default conf, or empty for the binary's default.
apply_run_env() {
    local conf=${OPT_CONF:-$1} prop
    if [ -n "$conf" ]; then
        conf=$(resolve_conf "$conf") || exit 1
        export_var MOQUI_CONF "$conf"
    fi
    for prop in "${OPT_PROPS[@]}"; do
        export_var "${prop%%=*}" "${prop#*=}"
    done
    # the port of the URLs and of the redirect to https, as a default of the start: over the conf files, while a -D, the
    # environment and runtime/.env win in any spelling (a proxy's port kept there)
    [ -z "$OPT_HTTPS_PORT" ] ||
        export_var moqui_conf_default__webapp_list__webapp__WEBROOT__https_port "$OPT_HTTPS_PORT"
}

# A target directory of its own ($1) for a helper's cargo build, made with the cache directory tag cargo writes in one
# it makes itself: cargo clean -p refuses a target directory without it, and moq makes this one before cargo runs.
cargo_target_dir() {
    run_cmd mkdir -p "$1" || return 1
    dry_run || [ -f "$1/CACHEDIR.TAG" ] || printf '%s\n' 'Signature: 8a477f597d28d172789f06886806bc55' \
        '# This file is a cache directory tag created by cargo.' \
        '# For information about cache directory tags see https://bford.info/cachedir/' >"$1/CACHEDIR.TAG"
}

# ========== the GPL helper ==========

# moqui-gpl-helper (GPL-3.0), the program the server starts as a process of its own for a radio running Meshtastic
# (docs/interfaces/Mesh-Helper.md) and for media processing (its media subcommand, which links FFmpeg;
# docs/interfaces/Media-Helper.md): a repository of its own, cloned into helpers/mr-gpl-helper (ignored by this
# repository's git) and built beside moqui by ./moq build, never linked into it, and packaged beside moqui with its
# source offer unless --no-gpl-helper (docs/Build-Test.md, The GPL helper).
# MOQ_GPL_HELPER_URL names another (a mirror, or moq-test.sh's local repository).
GPL_HELPER_URL=${MOQ_GPL_HELPER_URL:-https://github.com/moqui/mr-gpl-helper}
# The git source of moqui-mesh in the helper's Cargo.toml, which the build patches to this checkout's crate.
GPL_HELPER_MESH_SOURCE=https://github.com/moqui/mr-moqui
# The other crates of this repository the helper may name from that source (the media protocol, the helpers' shared
# framing), each patched to this checkout's crate when the helper's Cargo.toml names it: cargo warns of a patch the
# graph does not use, and writes it into the helper's lock. moqui-mesh is patched always.
GPL_HELPER_PATCHED_CRATES="moqui-media moqui-helper"

gpl_helper_dir() {
    printf '%s\n' "$ROOT/helpers/mr-gpl-helper"
}

# Whether the package $1 has the mesh (moqui-host's channels feature): Maximal, Debug and Enterprise; not Lite.
package_has_mesh() {
    case $1 in
        lite) return 1 ;;
    esac
    return 0
}

# Whether the package $1 has media processing (moqui-host's media feature): Maximal, Debug and Enterprise; not Lite.
package_has_media() {
    case $1 in
        lite) return 1 ;;
    esac
    return 0
}

# The helper's FFmpeg build script, in the helper's clone $1 (it may not have one yet).
gpl_helper_ffmpeg_script() {
    printf '%s\n' "$1/scripts/build-ffmpeg.sh"
}

# The FFmpeg version the script $1 pins (its FFMPEG_VERSION line).
gpl_helper_ffmpeg_version() {
    sed -n "s/^FFMPEG_VERSION=[\"']*\\([0-9A-Za-z._-]*\\).*/\\1/p" "$1" | head -n 1
}

# The tarballs the script $1 pins, one "<url> sha256:<sum>" a line: each NAME_URL with its NAME_SHA256, the script's
# own NAME_VERSION variables put in.
gpl_helper_ffmpeg_pins() {
    awk '
        /^[A-Z0-9_]+=/ {
            name = $0; sub(/=.*/, "", name)
            value = $0; sub(/^[^=]*=/, "", value); sub(/[[:space:]]+#.*$/, "", value); gsub(/["\047]/, "", value)
            vars[name] = value; order[++n] = name
        }
        END {
            for (i = 1; i <= n; i++) {
                name = order[i]
                if (name !~ /_URL$/) continue
                url = vars[name]
                for (var in vars) { gsub("\\$\\{" var "\\}", vars[var], url); gsub("\\$" var, vars[var], url) }
                base = name; sub(/_URL$/, "", base)
                printf "%s sha256:%s\n", url, vars[base "_SHA256"]
            }
        }' "$1"
}

# Whether bindgen can find libclang: LIBCLANG_PATH, llvm-config, the Xcode command line tools, or a usual library path.
gpl_helper_has_libclang() {
    local found
    [ -z "${LIBCLANG_PATH:-}" ] || return 0
    command -v llvm-config >/dev/null 2>&1 && return 0
    [ "$(uname -s)" != Darwin ] || ! xcode-select -p >/dev/null 2>&1 || return 0
    for found in /usr/lib/llvm-*/lib/libclang*.so* /usr/lib*/libclang*.so* /usr/lib/*/libclang*.so* \
        /usr/local/lib/libclang*.so* /opt/homebrew/opt/llvm/lib/libclang.dylib; do
        [ -e "$found" ] && return 0
    done
    return 1
}

# Whether the GPL helper in the clone $1 is built with its media subcommand for the package $2: the package has media,
# and the helper has the feature and its FFmpeg script (a helper of before has neither).
gpl_helper_media_wanted() {
    package_has_media "$2" || return 1
    [ -f "$(gpl_helper_ffmpeg_script "$1")" ] || return 1
    grep -Eq '^[[:space:]]*media[[:space:]]*=' "$1/Cargo.toml" 2>/dev/null
}

# The helper's media subcommand cannot be built ($1 explicit when the helper was asked for, then why): a stop when it
# was asked for (--gpl-helper, a package), since a package's helper has media; else a warning, and the helper is built
# without it.
gpl_helper_no_media() {
    local explicit=$1
    shift
    [ -z "$explicit" ] || die "$*: the GPL helper is not built without its media subcommand when it is asked for (--gpl-helper, a package); docs/Build-Test.md, The GPL helper"
    warn "$*: the GPL helper is built without its media subcommand"
}

# Build the FFmpeg the helper's media subcommand links, for the package $2, with the helper's clone $1's
# scripts/build-ffmpeg.sh into target/gpl-helper/ffmpeg-<version> (the script skips the build when its stamp there
# matches), and print that prefix. Nothing is printed for Lite or a helper with no media feature or no script (the
# helper of before). One that cannot be built (no pkg-config or libclang, or a script that fails: it needs nasm, meson
# and a C toolchain, docs/Build-Test.md) is a warning and nothing printed, or with $3 explicit a stop: the caller checks
# the status. The tarballs come from vendor/gpl-helper/ffmpeg-downloads in a source release, which builds offline.
gpl_helper_ffmpeg() {
    local dir=$1 package=$2 explicit=${3:-} script version prefix
    gpl_helper_media_wanted "$dir" "$package" || return 0
    script=$(gpl_helper_ffmpeg_script "$dir")
    version=$(gpl_helper_ffmpeg_version "$script")
    if [ -z "$version" ]; then
        gpl_helper_no_media "$explicit" "$(rel "$script") names no FFMPEG_VERSION"
        return 0
    fi
    # ffmpeg-sys-next finds the prefix's libraries with pkg-config and makes its bindings with bindgen, on libclang
    if ! command -v pkg-config >/dev/null 2>&1 && ! command -v pkgconf >/dev/null 2>&1; then
        gpl_helper_no_media "$explicit" "no pkg-config (or pkgconf) on the PATH"
        return 0
    fi
    if ! gpl_helper_has_libclang; then
        gpl_helper_no_media "$explicit" "no libclang found (bindgen's; LIBCLANG_PATH names it)"
        return 0
    fi
    local -a cache=()
    [ ! -d "$ROOT/vendor/gpl-helper/ffmpeg-downloads" ] || cache=(--cache "$ROOT/vendor/gpl-helper/ffmpeg-downloads")
    # the operator's H.264 build is scripts/build-ffmpeg.sh --h264 into ffmpeg-<version>-h264 and --features h264, by
    # hand (docs/Build-Test.md, The GPL helper); ./moq build makes the royalty-free one
    prefix=$ROOT/target/gpl-helper/ffmpeg-$version
    info "FFmpeg $version for the GPL helper's media subcommand, in $(rel "$prefix") (built once, again when its pins move)" >&2
    if ! run_cmd mkdir -p "$prefix" ||
        ! run_cmd env BUILD_JOBS="${CARGO_BUILD_JOBS:-$(nproc 2>/dev/null || sysctl -n hw.logicalcpu 2>/dev/null || echo 4)}" bash "$script" ${cache[@]+"${cache[@]}"} "$prefix" >&2; then
        gpl_helper_no_media "$explicit" "FFmpeg for the GPL helper did not build ($(rel "$script") $(rel "$prefix"))"
        return 0
    fi
    printf '%s\n' "$prefix"
}

# Whether a package (./moq archive, the desktop bundle) of the package $1 takes the GPL helper: one with the mesh or
# media does (not Lite), unless $2 is 0 (--no-gpl-helper) or, with $2 empty, MOQ_PACKAGE_GPL_HELPER=0. The user's
# decision of 2026-12-10 (plans/archive/Media.md D30): the helper goes beside moqui as a separate program, with its
# source offer.
gpl_helper_packaged() {
    local setting=${2:-${MOQ_PACKAGE_GPL_HELPER:-}}
    case $setting in
        0) return 1 ;;
        '' | 1) ;;
        *) die "MOQ_PACKAGE_GPL_HELPER is 0 or 1, not '$setting'" ;;
    esac
    package_has_mesh "$1" || package_has_media "$1"
}

# The GPL helper's path beside the package $1's moqui.
gpl_helper_path() {
    local name=moqui-gpl-helper
    ! moq_on_windows || name=moqui-gpl-helper.exe
    printf '%s\n' "$ROOT/target/$(package_dir "$1")/$name"
}

# The GPL helper of the package $1, for a package: built first, as asked for (a failure, its media subcommand's too,
# stops), or under --nobuild the one there, built when it is not; then checked: it has a build record, its tree had no
# local changes (no offer could name its source), and it has media when it was meant to. Its path, or a stop.
gpl_helper_for_package() {
    local package=$1 helper
    helper=$(gpl_helper_path "$package")
    if [ -z "${OPT_NOBUILD:-}" ] || [ ! -f "$helper" ]; then
        # its output to stderr: the caller takes the path from stdout
        build_gpl_helper "$package" explicit >&2
    fi
    if ! dry_run; then
        [ -f "$helper" ] || die "there is no GPL helper at $(rel "$helper") after its build"
        [ -f "$helper.rev" ] ||
            die "$(rel "$helper") has no build record ($(rel "$helper.rev")); build it again (./moq build --gpl-helper), or leave it out with --no-gpl-helper"
        ! grep -qx 'dirty=1' "$helper.rev" ||
            die "$(rel "$helper") was built from a helper tree with local changes, whose source no offer can name; build it from a commit, or leave it out with --no-gpl-helper"
        ! { grep -qx 'media=0' "$helper.rev" && grep -qx 'media-wanted=1' "$helper.rev"; } ||
            die "$(rel "$helper") was built without its media subcommand (docs/Build-Test.md, The GPL helper, for what FFmpeg's build needs); drop --nobuild to build it again"
    fi
    printf '%s\n' "$helper"
}

# The revision a source release (./moq source-archive) records for the tree $1 under this one (. for this one), from its
# vendor/revisions.txt; nothing, and a failure, outside a source release.
source_release_revision() {
    [ -f "$ROOT/vendor/revisions.txt" ] || return 1
    awk -v path="$1" '$2 == path { print $1; found = 1; exit } END { exit !found }' "$ROOT/vendor/revisions.txt"
}

# The build record of a GPL helper, into the file $1, beside the binary: the revision of the helper's clone $2 built
# (in a source release, the one it records), whether that tree had local changes, whether its media subcommand ($3
# media) was built against FFmpeg (its prefix's stamp $4) and whether it was meant to be ($5 1), and then the tarballs
# that FFmpeg was built from. A package's source offer is written from it, so it names what was built rather than what
# the clone holds later.
gpl_helper_write_record() {
    local file=$1 dir=$2 media=$3 stamp=$4 wanted=${5:-0} revision dirty=0 script ours
    dry_run && return 0
    if [ ! -e "$dir/.git" ] && revision=$(source_release_revision "$(rel "$dir")"); then
        ours=$(source_release_revision .) || ours=unknown
    else
        revision=$(git -C "$dir" rev-parse HEAD 2>/dev/null) || revision=unknown
        [ -z "$(git -C "$dir" status --porcelain --untracked-files=no 2>/dev/null)" ] || dirty=1
        ours=$(git -C "$ROOT" rev-parse HEAD 2>/dev/null) || ours=unknown
    fi
    {
        printf 'revision=%s\n' "$revision"
        printf 'dirty=%s\n' "$dirty"
        printf 'mr-moqui=%s\n' "$ours"
        printf 'media-wanted=%s\n' "$wanted"
        if [ "$media" = media ]; then
            printf 'media=1\n'
            printf 'ffmpeg-stamp=%s\n' "$(printf '%s' "$stamp" | tr '\n' ' ')"
            script=$(gpl_helper_ffmpeg_script "$dir")
            gpl_helper_ffmpeg_pins "$script" | sed 's/^/pin=/'
        else
            printf 'media=0\n'
        fi
    } >"$file"
}

# The source offer that goes with a packaged GPL helper (GPL-3.0 §6), into the file $1, for the helper binary $2: from
# its build record ($2.rev), the helper's repository and the revision built, this repository's revision (the protocol
# crates the build patched in), and, only when its media subcommand was built, the pinned tarballs of FFmpeg and each
# library built into it.
gpl_helper_source_offer() {
    local file=$1 record=$2.rev revision ours media pins
    revision=$(sed -n 's/^revision=//p' "$record" | head -n 1)
    ours=$(sed -n 's/^mr-moqui=//p' "$record" | head -n 1)
    media=$(sed -n 's/^media=//p' "$record" | head -n 1)
    pins=$(sed -n 's/^pin=/  /p' "$record")
    {
        cat <<EOF
moqui-gpl-helper: source offer

moqui-gpl-helper (moqui-gpl-helper.exe on Windows) is a separate program under the GNU General Public License,
version 3 (GPL-3.0), packaged beside moqui as an aggregate: moqui starts it as a process of its own and
nothing of it is linked into moqui.
EOF
        if [ "$media" = 1 ]; then
            cat <<EOF
Its media subcommand links FFmpeg (LGPL-3.0 as built by default; GPL-3.0 when built with --h264, which
adds x264) and the codec libraries listed below.
EOF
        fi
        cat <<EOF

The Corresponding Source of this moqui-gpl-helper is:
  the helper: $GPL_HELPER_URL at revision ${revision:-unknown}
  the protocol crates its build takes from mr-moqui (moqui-mesh, moqui-media, moqui-helper):
    $GPL_HELPER_MESH_SOURCE at revision ${ours:-unknown}
EOF
        if [ "$media" = 1 ] && [ -n "$pins" ]; then
            cat <<EOF
  FFmpeg and the libraries built into it, from these tarballs, checked by their SHA-256 and built by the
  helper's scripts/build-ffmpeg.sh at the revision above (x264 only in an --h264 build):
$pins
EOF
        fi
        cat <<EOF

All of it is also in mr-moqui's source release of the revision above (./moq source-archive,
mr-moqui-source.tar.gz): the helper in helpers/mr-gpl-helper, its Rust crates in vendor/cargo, and the
tarballs in vendor/gpl-helper/ffmpeg-downloads.

Whoever distributes this package offers that source as GPL-3.0 section 6 asks: from the places above
at no charge, and on written request, for at least three years from $(date +%Y-%m-%d), a copy of it on a
medium customarily used for software interchange for no more than the cost of making it.
EOF
    } >"$file"
}

# A step of the helper's build that failed ($1 explicit when it was asked for, then the message): the build stops when
# it was asked for (--gpl-helper, MOQ_GPL_HELPER=1), else a warning and the build goes on (the moqui binary is built).
gpl_helper_failed() {
    local explicit=$1
    shift
    [ -z "$explicit" ] || die "$*"
    warn "$* (the moqui binary is built; the GPL helper is not; --no-gpl-helper skips it)"
}

# The main checkout's clone of the GPL helper when this checkout is a git worktree of another and that one has it, for a
# local clone; nothing otherwise.
gpl_helper_main_clone() {
    local common main here
    common=$(git -C "$ROOT" rev-parse --git-common-dir 2>/dev/null) || return 0
    case $common in
        /* | [A-Za-z]:*) ;;
        *) common=$ROOT/$common ;;
    esac
    main=$(cd "$common/.." 2>/dev/null && pwd -P) || return 0
    here=$(cd "$ROOT" && pwd -P) || return 0
    [ "$main" != "$here" ] && [ -e "$main/helpers/mr-gpl-helper/.git" ] || return 0
    printf '%s\n' "$main/helpers/mr-gpl-helper"
}

# Put back the GPL helper's Cargo.lock in $1 as its repository has it (the moqui-mesh patch rewrites it), so its tree
# stays clean. Run from a trap, so an interrupted build puts it back too.
gpl_helper_restore_lock() {
    git -C "$1" diff --quiet -- Cargo.lock 2>/dev/null || git -C "$1" checkout --quiet -- Cargo.lock ||
        warn "could not put back $(rel "$1")/Cargo.lock (git -C $(rel "$1") checkout -- Cargo.lock)"
}

# The cargo arguments that patch the helper's mr-moqui crates in its clone $1 to the crates in the directory $2 (this
# checkout's crates/, or a source release's), one a line: moqui-mesh always, and each of GPL_HELPER_PATCHED_CRATES its
# Cargo.toml names. The paths may have no " or \, which a TOML string of cargo's --config cannot take as they are.
gpl_helper_patches() {
    local dir=$1 crates=$2 crate
    printf '%s\n' --config "patch.\"$GPL_HELPER_MESH_SOURCE\".moqui-mesh.path=\"$(toml_path "$crates/moqui-mesh")\""
    for crate in $GPL_HELPER_PATCHED_CRATES; do
        # named anywhere: `moqui-media = ...`, `[dependencies.moqui-media]`, `moqui-media.git = ...`,
        # `package = "moqui-media"` (a name with a letter, digit, - or _ beside it is another crate)
        if grep -Eq "(^|[^A-Za-z0-9_-])$crate([^A-Za-z0-9_-]|$)" "$dir/Cargo.toml" 2>/dev/null; then
            printf '%s\n' --config "patch.\"$GPL_HELPER_MESH_SOURCE\".$crate.path=\"$(toml_path "$crates/$crate")\""
        fi
    done
}

# Set the entries of the patched crates in the helper's Cargo.lock, in the directory $1, as the patches have them: the
# version of the crates in the directory $2 (their workspace's) and no source. The lock pins them at the version of the
# mr-moqui commit the helper's Cargo.toml names, and cargo takes a patch of another version (0.1.0-rc1, 0.1.1) for none:
# with a warning it builds that commit's protocol crates, or offline fails. Nothing without a lock or a version.
gpl_helper_lock_crates() {
    local dir=$1 crates=$2 version lock
    [ -f "$dir/Cargo.lock" ] || return 0
    version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version *= *"\([^"]*\)".*/\1/p' "$crates/../Cargo.toml" 2>/dev/null | head -1)
    [ -n "$version" ] || return 0
    lock=$(awk -v version="$version" -v names=" moqui-mesh $GPL_HELPER_PATCHED_CRATES " '
        /^\[\[package\]\]/ { patched = 0 }
        /^name = "/ { name = $3; gsub(/["\r]/, "", name); patched = index(names, " " name " ") > 0 }
        patched && /^version = "/ { print "version = \"" version "\""; next }
        patched && /^source = "/ { next }
        { print }' "$dir/Cargo.lock") || return 1
    write_if_changed "$dir/Cargo.lock" "$lock"
}

# Make sure of the GPL helper's clone, helpers/mr-gpl-helper: there already (in a source release, its tree as exported),
# else cloned from mr-gpl-helper's repository (https, no credentials prompt; in a git worktree from the main checkout's
# clone when it has one). $1 is explicit when the helper was asked for: a failure then stops. Otherwise a failure, or an
# offline build with no clone, is a warning or a note and a non-zero status.
gpl_helper_clone() {
    local explicit=$1 dir source=''
    dir=$(gpl_helper_dir)
    [ ! -e "$dir/.git" ] || return 0
    # a source release's tree, exported without its .git (vendor/revisions.txt names its revision)
    if [ -f "$dir/Cargo.toml" ] && source_release_revision "$(rel "$dir")" >/dev/null; then
        return 0
    fi
    if [ "${CARGO_NET_OFFLINE:-}" = true ] && [ -z "$explicit" ]; then
        info "An offline build: the GPL helper is not in $(rel "$dir"), so it is not built (--gpl-helper clones it)" >&2
        return 1
    fi
    need_tool git
    source=$(gpl_helper_main_clone)
    info "Cloning the GPL helper, ${source:-$GPL_HELPER_URL}, into $(rel "$dir")" >&2
    run_cmd mkdir -p "$ROOT/helpers" || { gpl_helper_failed "$explicit" "could not create $(rel "$ROOT/helpers")"; return 1; }
    # from the main checkout's clone, its master branch, whatever that clone has checked out
    local -a branch=()
    [ -z "$source" ] || branch=(--branch master)
    # a release's pipeline (a v tag's) takes the helper at the same tag, not its default branch (SEC-SUP-202)
    if [ -z "$source" ] && [ "${MOQUI_CI_EVENT:-}" = tag ] && [ -n "${MOQUI_CI_REF:-}" ]; then
        branch=(--branch "${MOQUI_CI_REF#refs/tags/}")
    fi
    if ! run_cmd env GIT_TERMINAL_PROMPT=0 GIT_ASKPASS= git -c credential.helper= clone --quiet \
        ${branch[@]+"${branch[@]}"} "${source:-$GPL_HELPER_URL}" "$dir" >&2; then
        gpl_helper_failed "$explicit" "could not clone the GPL helper, ${source:-$GPL_HELPER_URL}, into $(rel "$dir")"
        return 1
    fi
    # a clone of the main checkout's pulls from GitHub, as that one does, its origin/* GitHub's branches rather
    # than the main checkout's local ones (a fetch that fails is a warning: the build needs only the clone)
    if [ -n "$source" ]; then
        if ! run_cmd git -C "$dir" remote set-url origin "$GPL_HELPER_URL"; then
            gpl_helper_failed "$explicit" "could not set the origin of $(rel "$dir") to $GPL_HELPER_URL"
            return 1
        fi
        # every later fetch prunes too (./moq git-pull's plain pull), so the main checkout's local-only branches go
        run_cmd git -C "$dir" config remote.origin.prune true || true
        if [ "${CARGO_NET_OFFLINE:-}" = true ]; then
            warn "an offline build: $(rel "$dir") is not fetched from $GPL_HELPER_URL; its origin/* branches are the main checkout's until ./moq git-pull"
        else
            run_cmd env GIT_TERMINAL_PROMPT=0 GIT_ASKPASS= git -c credential.helper= -C "$dir" fetch --quiet --prune origin >&2 ||
                warn "could not fetch $GPL_HELPER_URL into $(rel "$dir"); its origin/* branches are the main checkout's until ./moq git-pull"
        fi
    fi
    return 0
}

# Build the GPL helper (cloned first by gpl_helper_clone) with the profile family of the package $1 (dev for Debug,
# else release) in its own target directory, target/gpl-helper, with its moqui-mesh patched to this checkout's
# crates/moqui-mesh, so both sides speak the same protocol, and put the binary beside the package's moqui. The patch
# rewrites the helper's tracked Cargo.lock, which a trap puts back when the build ends, however it ends; a lock with
# changes of its own is left alone. $2 is explicit when it was asked for (--gpl-helper, a package): a failure then
# stops the build, its media subcommand's too where the package has media.
build_gpl_helper() {
    local package=$1 explicit=$2 dir profile out_dir name=moqui-gpl-helper target_dir mesh restore='' status=0
    dir=$(gpl_helper_dir)
    gpl_helper_clone "$explicit" || return 0
    case $package in
        debug) profile=dev out_dir=debug ;;
        *) profile=release out_dir=release ;;
    esac
    ! moq_on_windows || name=moqui-gpl-helper.exe
    target_dir=$ROOT/target/gpl-helper
    mesh=$(toml_path "$ROOT/crates/moqui-mesh")
    # the path goes into a TOML string of cargo's --config
    case $mesh in
        *\"* | *\\*)
            gpl_helper_failed "$explicit" "the GPL helper is not built: this checkout's path ($mesh) has a \" or \\, which cargo's --config patch cannot name"
            return 0
            ;;
    esac
    info "Building the GPL helper ($(rel "$dir")) against $(rel "$ROOT/crates/moqui-mesh")" >&2
    cargo_target_dir "$target_dir" || { gpl_helper_failed "$explicit" "could not create $(rel "$target_dir")"; return 0; }
    # Only a tracked lock with no changes of its own is put back; one with changes is left as the build writes it.
    if dry_run; then
        restore=1
    elif git -C "$dir" ls-files --error-unmatch Cargo.lock >/dev/null 2>&1; then
        if git -C "$dir" diff --quiet -- Cargo.lock; then
            restore=1
        else
            warn "$(rel "$dir")/Cargo.lock has changes of its own: the build's moqui-mesh patch rewrites it and it is not put back"
        fi
    fi
    # the checkout's path has no " or \ (checked above), so its crates' paths have none either
    local -a patches=()
    local arg
    while IFS= read -r arg; do patches+=("$arg"); done < <(gpl_helper_patches "$dir" "$ROOT/crates")
    # The media subcommand, where the package has media and the helper the feature: its FFmpeg first. ffmpeg-sys-next
    # copies the static libraries into its own output and does not notice a prefix built again, so it is cleaned when
    # the prefix's stamp is not the one the last helper build of this profile used.
    local ffmpeg ffmpeg_stamp='' ffmpeg_used=$target_dir/ffmpeg-used-$profile wanted=0
    ! gpl_helper_media_wanted "$dir" "$package" || wanted=1
    ffmpeg=$(gpl_helper_ffmpeg "$dir" "$package" "$explicit") || exit 1
    if [ -n "$ffmpeg" ]; then
        ffmpeg_stamp="$ffmpeg $(cat "$ffmpeg/.build-ffmpeg-stamp" 2>/dev/null || true)"
        if [ "$(cat "$ffmpeg_used" 2>/dev/null || true)" != "$ffmpeg_stamp" ]; then
            info "FFmpeg changed since the GPL helper's last build: cleaning ffmpeg-sys-next" >&2
            (
                [ -z "$restore" ] || dry_run || trap "gpl_helper_restore_lock $(printf %q "$dir")" EXIT
                dry_run || gpl_helper_lock_crates "$dir" "$ROOT/crates" || exit 1
                cd "$dir" && run_cmd cargo clean --profile "$profile" --target-dir "$(win_path "$target_dir")" \
                    "${patches[@]}" -p ffmpeg-sys-next
            ) >&2 ||
                warn "could not clean ffmpeg-sys-next in $(rel "$target_dir"); a stale FFmpeg may be linked"
        fi
    fi
    # with media first, where it applies; a media build that fails is tried again without it
    local media
    for media in ${ffmpeg:+media} plain; do
        local -a cargo_cmd
        cargo_cmd=(cargo build --profile "$profile" --target-dir "$(win_path "$target_dir")" "${patches[@]}")
        [ "$media" = plain ] || cargo_cmd+=(--features media)
        status=0
        # in the helper's directory, so its own rust-toolchain.toml picks the toolchain; in a subshell whose trap puts
        # the lock back when cargo ends, fails or is interrupted
        if dry_run; then
            show_cmd cd "$dir"
            [ "$media" = plain ] || show_cmd export "PKG_CONFIG_PATH=$ffmpeg/lib/pkgconfig"
            show_cmd "${cargo_cmd[@]}"
            show_cmd git -C "$dir" checkout -- Cargo.lock
        else
            # Only an EXIT trap: bash runs it when a signal kills the subshell too (checked on bash 3.2.57 and 5.3, INT
            # and TERM), and the subshell still dies of the signal, so a Ctrl-C stops ./moq build as well. A trap on INT
            # or TERM would turn that death into a plain exit, and the build would go on.
            # The directory is written into it: bash runs it with this function's locals gone, where $dir is a caller's
            # (./moq archive has one of its own).
            (
                [ -z "$restore" ] || trap "gpl_helper_restore_lock $(printf %q "$dir")" EXIT
                gpl_helper_lock_crates "$dir" "$ROOT/crates" || exit 1
                cd "$dir" || exit 1
                if [ "$media" != plain ]; then
                    # FFMPEG_DIR would make ffmpeg-sys-next link FFmpeg's own libraries without the codec libraries
                    export PKG_CONFIG_PATH="$ffmpeg/lib/pkgconfig"
                    unset FFMPEG_DIR
                fi
                "${cargo_cmd[@]}"
                status=$?
                exit "$status"
            ) >&2 || status=$?
        fi
        # interrupted (SIGINT or SIGTERM): the build stops, as it would for moqui's own cargo run
        case $status in
            130 | 143)
                warn "the GPL helper's build ($(rel "$dir")) was interrupted"
                exit "$status"
                ;;
        esac
        if [ "$status" -eq 0 ]; then
            if [ "$media" = media ] && ! dry_run; then
                printf '%s\n' "$ffmpeg_stamp" >"$ffmpeg_used" ||
                    warn "could not write $(rel "$ffmpeg_used")"
            fi
            break
        fi
        [ "$media" = plain ] ||
            gpl_helper_no_media "$explicit" "cargo build of the GPL helper with its media subcommand failed"
    done
    if [ "$status" -ne 0 ]; then
        gpl_helper_failed "$explicit" "cargo build of the GPL helper ($(rel "$dir")) failed"
        return 0
    fi
    local built=$target_dir/$out_dir/$name dest=$ROOT/target/$(package_dir "$package")/$name
    if ! dry_run && [ ! -f "$built" ]; then
        gpl_helper_failed "$explicit" "$(rel "$built") is not there after the GPL helper's build"
        return 0
    fi
    run_cmd mkdir -p "$(dirname "$dest")" || { gpl_helper_failed "$explicit" "could not create $(rel "$(dirname "$dest")")"; return 0; }
    # a link where the file system allows it (a running helper keeps its old file), else a copy
    if dry_run; then
        show_cmd ln -f "$built" "$dest"
    elif ! ln -f "$built" "$dest" 2>/dev/null && ! cp -f "$built" "$dest"; then
        gpl_helper_failed "$explicit" "could not put $(rel "$built") at $(rel "$dest")"
        return 0
    fi
    gpl_helper_write_record "$dest.rev" "$dir" "$media" "$ffmpeg_stamp" "$wanted" || warn "could not write $(rel "$dest.rev")"
    # the executable's name before 2026-12-10, which nothing looks for now
    dry_run || rm -f "$(dirname "$dest")/mr-gpl-helper" "$(dirname "$dest")/mr-gpl-helper.exe" \
        "$(dirname "$dest")/mr-gpl-helper.rev" "$target_dir/$out_dir/mr-gpl-helper" "$target_dir/$out_dir/mr-gpl-helper.exe"
    info "The GPL helper is at $(rel "$dest")" >&2
}

# ========== the ML helpers ==========

# moqui-ml-helper (crates/moqui-ml-helper), the built-in engine's program, which a package with the ml feature starts
# and supervises (plans/archive/ML-Helper.md H1; docs/Build-Test.md, The ML helpers): the default helper beside every
# such package's moqui (Metal and Accelerate on macOS; candle's Vulkan elsewhere where glslc is found,
# plans/archive/Candle-Vulkan.md V6), and on request the CUDA build, moqui-ml-helper-cuda (candle's CUDA), which ml@helper auto
# looks for beside it.

# Whether the package $1 has the built-in engine (moqui-host's ml feature): Maximal, Debug and Enterprise; not Lite.
package_has_ml() {
    case $1 in
        lite) return 1 ;;
    esac
    return 0
}

# The helper's file name for the build $1 (cpu or cuda), .exe on Windows.
ml_helper_name() {
    local name=moqui-ml-helper
    [ "$1" = cpu ] || name=$name-$1
    ! moq_on_windows || name=$name.exe
    printf '%s\n' "$name"
}

# The helper's cargo features for the GPU build $1.
ml_helper_features() {
    case $1 in
        cuda) echo cuda ;;
    esac
}

# Whether the default helper is built with candle's Vulkan on this system: everywhere but macOS, where Metal is its GPU.
ml_helper_vulkan_system() {
    case $MOQ_UNAME in
        Darwin) return 1 ;;
    esac
    return 0
}

# The glslc to try, as candle-vulkan-kernels' build looks for it: GLSLC when it is set (a path, or a name on the PATH),
# else glslc on the PATH (glslc.exe on Windows, which the LunarG Vulkan SDK puts there). Nothing when there is none.
ml_helper_glslc_candidate() {
    if [ -n "${GLSLC:-}" ]; then
        printf '%s\n' "$GLSLC"
        return 0
    fi
    command -v glslc 2>/dev/null
}

# Whether the glslc $1 compiles a compute shader, from its standard input: what candle's Vulkan shaders need of it.
ml_helper_glslc_compiles() {
    printf '#version 450\nlayout(local_size_x = 1) in;\nvoid main() {}\n' |
        "$1" -fshader-stage=compute - -o - >/dev/null 2>&1
}

# The optional GLSL extensions of candle's Vulkan shaders that the glslc $1 lacks, each with the shader variants
# candle-vulkan-kernels' build leaves out without it (its OPTIONAL_EXTENSIONS), one a line as "<extension>|<variants>":
# GL_EXT_bfloat16 (shaderc 2026.1, glslang 16, or newer; Debian 13's 2025.2 has not) for the bf16 product on
# cooperative matrices, which the backend then runs on its other kernels.
ml_helper_glslc_missing() {
    printf '#version 450\n#extension GL_EXT_bfloat16 : require\nlayout(local_size_x = 1) in;\nvoid main() {}\n' |
        "$1" -fshader-stage=compute - -o - >/dev/null 2>&1 || echo 'GL_EXT_bfloat16|matmul_cm_bf16'
}

# glslc, the GLSL to SPIR-V compiler candle's Vulkan shaders are compiled with when the helper builds
# (plans/archive/Candle-Vulkan.md VK2): the candidate (ml_helper_glslc_candidate) when it runs and compiles a compute shader
# (ml_helper_glslc_compiles). Nothing else: one that does not run, or does not compile, is none (ml_helper_glslc_warning
# says which). One without an optional extension still builds Vulkan, less the variants that need it
# (ml_helper_glslc_partial says which).
ml_helper_find_glslc() {
    local found
    found=$(ml_helper_glslc_candidate) || return 1
    "$found" --version >/dev/null 2>&1 || return 1
    ml_helper_glslc_compiles "$found" || return 1
    printf '%s\n' "$found"
}

# A warning when the glslc $1 lacks an optional extension of the shaders: which, and the variants candle's build leaves
# out without it (it says so too, as a cargo warning), which the Vulkan backend runs on its other kernels.
ml_helper_glslc_partial() {
    local line ext variants
    while IFS= read -r line; do
        ext=${line%%|*}
        variants=${line#*|}
        warn "$1 ($("$1" --version 2>/dev/null | head -n 1)) has no $ext: candle's Vulkan is built without its $variants shader variant, whose products run on the backend's other kernels; a newer glslc (shaderc 2026.1, glslang 16) builds it"
    done < <(ml_helper_glslc_missing "$1")
}

# Why there is no glslc for the helper's build: none, GLSLC naming one that does not run, or one that does not compile a
# compute shader (with its version).
ml_helper_glslc_why() {
    local found
    if ! found=$(ml_helper_glslc_candidate); then
        echo "no glslc here"
    elif ! "$found" --version >/dev/null 2>&1; then
        echo "GLSLC is set to $found, which does not run"
    else
        echo "$found ($("$found" --version 2>/dev/null | head -n 1)) does not compile a compute shader"
    fi
}

# How to install a glslc, on each system: the lines after a warning or refusal without one.
ml_helper_glslc_hint() {
    cat <<'EOF'
  glslc compiles candle's Vulkan shaders when the helper builds (docs/Build-Test.md, The ML helpers).
  To use a GPU through Vulkan, install one and build again (shaderc 2026.1, glslang 16, or newer builds every variant):
    Debian, Ubuntu:    sudo apt install glslc
    Fedora:            sudo dnf install glslc
    Arch:              sudo pacman -S shaderc
    openSUSE:          sudo zypper install shaderc
    Windows:           the LunarG Vulkan SDK (winget install KhronosGroup.VulkanSDK), which carries glslc
    elsewhere:         set GLSLC to the compiler's path
EOF
}

# The warning of a build without glslc: why (ml_helper_glslc_why), that the default helper is built without candle's
# Vulkan, and how to install one (ml_helper_glslc_hint).
ml_helper_glslc_warning() {
    warn "$(ml_helper_glslc_why): the ML helper is built without candle's Vulkan, so it computes on the CPU; the rest of the build goes on.
$(ml_helper_glslc_hint)"
}

# Whether the ML helper $1 says it was built with candle's Vulkan (its --version names what it was built with).
ml_helper_has_vulkan() {
    "$1" --version 2>/dev/null | grep -Eq 'built with (.*, )?vulkan[,)]'
}

# A warning when the ML helper $1, which this run did not build (--nobuild), was built without candle's Vulkan though
# glslc is here: a plain cargo build of it (without --features vulkan), which ./moq build replaces.
ml_helper_warn_no_vulkan() {
    local helper=$1
    ml_helper_vulkan_system && [ -x "$helper" ] && ! dry_run || return 0
    ml_helper_find_glslc >/dev/null || return 0
    ml_helper_has_vulkan "$helper" ||
        warn "$(rel "$helper") was built without candle's Vulkan though glslc is here (a plain cargo build?): it computes on the CPU; drop --nobuild, or ./moq build, to build it with Vulkan"
}

# The words of ./moq build's cargo arguments ($@) that also go to the helpers' builds, one a line: what says how cargo
# runs (offline, the lock, jobs, output), never what says what to build (the server's features, a package, a manifest).
ml_helper_cargo_args() {
    while [ $# -gt 0 ]; do
        case $1 in
            --offline | --locked | --frozen | -v | -vv | --verbose | -q | --quiet | --keep-going | --timings | --timings=* | \
                -j?* | --jobs=* | --color=*)
                printf '%s\n' "$1"
                ;;
            -j | --jobs | --color)
                [ $# -lt 2 ] || printf '%s\n%s\n' "$1" "$2"
                shift
                ;;
        esac
        [ $# -eq 0 ] || shift
    done
}

# Whether the version $1 (major.minor) is newer than $2.
ml_version_newer() {
    local a_major=${1%%.*} a_minor=${1#*.} b_major=${2%%.*} b_minor=${2#*.}
    a_minor=${a_minor%%.*}
    b_minor=${b_minor%%.*}
    [ "$a_major" -gt "$b_major" ] || { [ "$a_major" -eq "$b_major" ] && [ "$a_minor" -gt "$b_minor" ]; }
}

# The nvcc candle's kernels build with, found as cudaforge (candle-kernels' build) finds it: NVCC when it names a file,
# nvcc on the PATH, CUDA_HOME/bin/nvcc, CUDA_PATH/bin/nvcc.exe, then the usual install directories (MOQ_TEST_CUDA_DIRS
# in their place for moq's own tests). Nothing when there is none.
ml_helper_find_nvcc() {
    local dir exe=nvcc
    ! moq_on_windows || exe=nvcc.exe
    if [ -n "${NVCC:-}" ] && [ -f "$NVCC" ]; then
        printf '%s\n' "$NVCC"
        return 0
    fi
    command -v nvcc 2>/dev/null && return 0
    if [ -n "${CUDA_HOME:-}" ] && [ -f "$CUDA_HOME/bin/nvcc" ]; then
        printf '%s\n' "$CUDA_HOME/bin/nvcc"
        return 0
    fi
    if [ -n "${CUDA_PATH:-}" ] && [ -f "$CUDA_PATH/bin/nvcc.exe" ]; then
        printf '%s\n' "$CUDA_PATH/bin/nvcc.exe"
        return 0
    fi
    for dir in ${MOQ_TEST_CUDA_DIRS-/usr/local/cuda /opt/cuda /usr/lib/cuda /usr}; do
        if [ -f "$dir/bin/$exe" ]; then
            printf '%s\n' "$dir/bin/$exe"
            return 0
        fi
    done
    return 1
}

# What the CUDA helper's build needs, said before cargo runs (docs/Build-Test.md, A CUDA build): the nvcc cudaforge will
# take (ml_helper_find_nvcc), whose toolkit version is printed with the driver's CUDA version (nvidia-smi), and a
# toolkit no newer than the driver, whose PTX the driver would refuse. Prints the toolkit's version, for the build's
# stamp: the same toolkit found by another path is the same build.
ml_helper_cuda_check() {
    local nvcc toolkit driver
    nvcc=$(ml_helper_find_nvcc) ||
        die "--ml-helper cuda needs the CUDA toolkit's nvcc, one no newer than the driver's CUDA, found as candle's build finds it: NVCC, the PATH, CUDA_HOME/bin, then /usr/local/cuda/bin: PATH=/usr/local/cuda-<version>/bin:\$PATH ./moq build --ml-helper cuda (docs/Build-Test.md, A CUDA build)"
    toolkit=$("$nvcc" --version 2>/dev/null | sed -n 's/.*release \([0-9][0-9]*\.[0-9][0-9]*\).*/\1/p' | head -n 1)
    [ -n "$toolkit" ] || die "could not read the CUDA toolkit's version from $nvcc --version"
    driver=$(nvidia-smi 2>/dev/null | sed -n 's/.*CUDA Version: *\([0-9][0-9]*\.[0-9][0-9]*\).*/\1/p' | head -n 1)
    info "CUDA toolkit $toolkit ($nvcc); the driver's CUDA ${driver:-unknown (no nvidia-smi)}" >&2
    if [ -z "$driver" ]; then
        warn "no nvidia-smi answered: the toolkit is not checked against a driver; its PTX needs a driver of CUDA $toolkit or newer, and with no GPU here candle needs CUDA_COMPUTE_CAP (such as 120) for the one it runs on"
    elif ml_version_newer "$toolkit" "$driver"; then
        die "the CUDA toolkit ($toolkit, $nvcc) is newer than the driver's CUDA ($driver), which refuses its PTX (CUDA_ERROR_UNSUPPORTED_PTX_VERSION): put a toolkit no newer than $driver first on the PATH (PATH=/usr/local/cuda-$driver/bin:\$PATH, where it is installed) or update the driver (docs/Build-Test.md, A CUDA build)"
    fi
    printf '%s\n' "$toolkit"
}

# Build the default helper for the package $1 with the profile of its moqui, in the workspace's target directory, so
# it lands beside moqui at target/<package>/moqui-ml-helper: with candle's Vulkan (--features vulkan, GLSLC naming the
# glslc found) where glslc is found and the system is not macOS, else without it after a warning, the build going on
# (plans/archive/Candle-Vulkan.md VK2, VK3): a glslc that does not compile a compute shader is none, checked before cargo runs,
# and one without an optional extension is said (ml_helper_glslc_partial); then $2... are
# the cargo arguments of ./moq build, of which only those ml_helper_cargo_args keeps go to it. A failure stops the
# build.
build_ml_helper() {
    local package=$1 arg glslc=''
    shift
    local -a args
    args=()
    while IFS= read -r arg; do args+=("$arg"); done < <(ml_helper_cargo_args "$@")
    if ml_helper_vulkan_system; then
        glslc=$(ml_helper_find_glslc) || ml_helper_glslc_warning
        [ -z "$glslc" ] || ml_helper_glslc_partial "$glslc"
    fi
    local -a vulkan
    vulkan=()
    if [ -n "$glslc" ]; then
        vulkan=(env "GLSLC=$(win_path "$glslc")")
        args=(--features vulkan ${args[@]+"${args[@]}"})
    fi
    info "Building the ML helper (crates/moqui-ml-helper$([ -z "$glslc" ] || printf ', with Vulkan: glslc %s' "$glslc")) beside $(rel "$(binary_path "$package")")" >&2
    run_cmd ${vulkan[@]+"${vulkan[@]}"} cargo build --profile "$(package_profile "$package")" -p moqui-ml-helper \
        ${args[@]+"${args[@]}"} >&2 ||
        die "cargo build of the ML helper (crates/moqui-ml-helper) failed (--no-ml-helper skips it)"
    local built
    built=$ROOT/target/$(package_dir "$package")/$(ml_helper_name cpu)
    dry_run || [ -f "$built" ] || die "$(rel "$built") is not there after the ML helper's build"
    info "The ML helper is at $(rel "$built")" >&2
}

# Build the GPU helper $2 (cuda) for the package $1 with its moqui's profile, in a target directory of its own
# (target/ml-helper-<kind>: its features would otherwise rebuild the CPU helper's crates each time), and link it beside
# moqui as moqui-ml-helper-<kind>; then $3... are ./moq build's cargo arguments, as for build_ml_helper. A failure
# stops the build.
build_ml_helper_gpu() {
    local package=$1 kind=$2 arg profile target_dir stamp='' used
    shift 2
    local -a args
    args=()
    while IFS= read -r arg; do args+=("$arg"); done < <(ml_helper_cargo_args "$@")
    profile=$(package_profile "$package")
    target_dir=$ROOT/target/ml-helper-$kind
    case $kind in
        cuda) stamp=$(ml_helper_cuda_check) || exit 1 ;;
    esac
    cargo_target_dir "$target_dir" || die "could not create $(rel "$target_dir")"
    # candle compiles its kernels with nvcc in candle-kernels' build script, which cargo does not run again when only
    # the toolkit changed: its output is cleaned when the toolkit is not the one the last build of this profile used
    used=$target_dir/nvcc-used-$profile
    # (the stamp's last word: one of an earlier moq also named nvcc's path)
    if [ -n "$stamp" ] && [ -f "$used" ] && [ "$(awk '{ print $NF }' "$used" 2>/dev/null)" != "$stamp" ]; then
        info "The CUDA toolkit changed since the last CUDA helper build ($(cat "$used")): cleaning candle-kernels" >&2
        run_cmd cargo clean --profile "$profile" --target-dir "$(win_path "$target_dir")" -p candle-kernels >&2 ||
            warn "could not clean candle-kernels in $(rel "$target_dir"); kernels of the old toolkit may be linked"
    fi
    info "Building the $kind ML helper (crates/moqui-ml-helper, --features $(ml_helper_features "$kind")) in $(rel "$target_dir")" >&2
    run_cmd cargo build --profile "$profile" --target-dir "$(win_path "$target_dir")" -p moqui-ml-helper \
        --features "$(ml_helper_features "$kind")" ${args[@]+"${args[@]}"} >&2 ||
        die "cargo build of the $kind ML helper failed"
    if [ -n "$stamp" ] && ! dry_run; then
        printf '%s\n' "$stamp" >"$used" || warn "could not write $(rel "$used")"
    fi
    local built dest
    built=$target_dir/$(package_dir "$package")/$(ml_helper_name cpu)
    dest=$ROOT/target/$(package_dir "$package")/$(ml_helper_name "$kind")
    dry_run || [ -f "$built" ] || die "$(rel "$built") is not there after the $kind ML helper's build"
    run_cmd mkdir -p "$(dirname "$dest")" || die "could not create $(rel "$(dirname "$dest")")"
    # a link where the file system allows it (a running helper keeps its old file), else a copy
    if dry_run; then
        show_cmd ln -f "$built" "$dest"
    elif ! ln -f "$built" "$dest" 2>/dev/null && ! cp -f "$built" "$dest"; then
        die "could not put $(rel "$built") at $(rel "$dest")"
    fi
    info "The $kind ML helper is at $(rel "$dest")" >&2
}

# The CPU helper beside the moqui binary $1 (moqui_binary's, which built it with moqui unless --nobuild), for packaging
# (./moq archive, the desktop bundle): its path, nothing when the package of $1's directory has no ml. One that is not
# there is refused, never built here: under --nobuild nothing is built, and the helper has to be the one built with
# that moqui, in its directory, not another package's.
ml_helper_beside() {
    local bin=$1 helper
    package_has_ml "$(basename "$(dirname "$bin")")" || return 0
    helper=$(dirname "$bin")/$(ml_helper_name cpu)
    dry_run || [ -f "$helper" ] ||
        die "there is no ML helper beside $(rel "$bin") ($(rel "$helper")), which a package with the built-in engine carries: build them together (./moq build$([ "$(basename "$(dirname "$bin")")" = release ] || printf ' --%s' "$(basename "$(dirname "$bin")")"), without --no-ml-helper), or drop --nobuild"
    printf '%s\n' "$helper"
}

# The ML helpers beside the package $1's moqui that this build did not make ($2, the names it made, space separated)
# and that are older than moqui: a warning for each, since ml@helper auto takes the CUDA helper over the default one
# and a helper of an older build than the server says so at its hello (docs/Build-Test.md, The ML helpers). User-built
# helpers are not removed.
ml_helper_warn_stale() {
    local package=$1 made=$2 bin kind name helper how
    bin=$(binary_path "$package")
    dry_run || [ ! -f "$bin" ] || {
        for kind in cpu cuda; do
            name=$(ml_helper_name "$kind")
            helper=$(dirname "$bin")/$name
            case " $made " in *" $name "*) continue ;; esac
            [ -f "$helper" ] && [ "$bin" -nt "$helper" ] || continue
            case $kind in
                cpu) how="./moq build without --no-ml-helper" ;;
                *) how="./moq build --ml-helper $kind" ;;
            esac
            warn "$(rel "$helper") is older than $(rel "$bin") and was not built now: rebuild it ($how) or remove it"
        done
    }
}

# Add the GPU helpers named in $1 (cuda) to ML_HELPER_GPUS, each once.
add_ml_helper_gpus() {
    local kind
    [ -n "$1" ] || die "--ml-helper needs cuda"
    for kind in $(printf '%s\n' "$1" | tr ',' ' '); do
        case $kind in
            cuda) ;;
            vulkan) die "--ml-helper vulkan is gone: the default helper has candle's Vulkan where glslc is found (docs/Build-Test.md, The ML helpers)" ;;
            *) die "--ml-helper takes cuda (the default helper is built anyway), not '$kind'" ;;
        esac
        case " $ML_HELPER_GPUS " in
            *" $kind "*) ;;
            *) ML_HELPER_GPUS="${ML_HELPER_GPUS:+$ML_HELPER_GPUS }$kind" ;;
        esac
    done
}

# ========== build task ==========
task_build() {
    local -a cargo_args
    local took gpl_helper=${MOQ_GPL_HELPER:-} ml_helper=${MOQ_ML_HELPER:-}
    cargo_args=()
    ML_HELPER_GPUS=
    OPT_PACKAGE=
    OPT_EMBED=
    OPT_EMBED_OPENSEARCH=
    OPT_EMBED_CHROMIUM=
    while [ $# -gt 0 ]; do
        took=$(set_embed_opt "$@") || exit 1
        if [ -n "$took" ]; then
            set_embed_opt "$@" >/dev/null
            shift "$took"
            continue
        fi
        case $1 in
            --offline) enable_offline_build || return 1; cargo_args+=(--offline) ;;
            --lite) set_package lite ;;
            --debug) set_package debug ;;
            --release) set_package release ;;
            --enterprise) set_package enterprise ;;
            --no-gpl-helper) gpl_helper=0 ;;
            --gpl-helper) gpl_helper=1 ;;
            --no-ml-helper) ml_helper=0 ;;
            --ml-helper)
                [ $# -ge 2 ] || die "--ml-helper needs cuda"
                add_ml_helper_gpus "$2"
                shift
                ;;
            --ml-helper=*) add_ml_helper_gpus "${1#--ml-helper=}" ;;
            --)
                shift
                cargo_args+=("$@")
                break
                ;;
            *) cargo_args+=("$1") ;;
        esac
        shift
    done
    case $gpl_helper in
        '' | 0 | 1) ;;
        *) die "MOQ_GPL_HELPER is 0 (skip the GPL helper) or 1 (build it, a failure stopping the build), not '$gpl_helper'" ;;
    esac
    case $ml_helper in
        '' | 0 | 1) ;;
        *) die "MOQ_ML_HELPER is 0 (skip the CPU ML helper) or 1 (build it, the default), not '$ml_helper'" ;;
    esac
    local package=${OPT_PACKAGE:-release} kind
    if [ -n "$ML_HELPER_GPUS" ] && ! package_has_ml "$package"; then
        die "--ml-helper: the $(package_name "$package") package has no built-in engine (ml), which the ML helpers are for"
    fi
    build_binary "$package" ${cargo_args[@]+"${cargo_args[@]}"}
    # the engine's helpers beside moqui, in its profile (plans/archive/ML-Helper.md H-5): the CPU one for a package with
    # ml, and the GPU ones asked for
    local made=''
    if [ "$ml_helper" != 0 ] && package_has_ml "$package"; then
        build_ml_helper "$package" ${cargo_args[@]+"${cargo_args[@]}"}
        made=$(ml_helper_name cpu)
    fi
    for kind in $ML_HELPER_GPUS; do
        build_ml_helper_gpu "$package" "$kind" ${cargo_args[@]+"${cargo_args[@]}"}
        made="$made $(ml_helper_name "$kind")"
    done
    ml_helper_warn_stale "$package" "$made"
    case $gpl_helper in
        1) build_gpl_helper "${OPT_PACKAGE:-release}" explicit ;;
        '') ! package_has_mesh "${OPT_PACKAGE:-release}" || build_gpl_helper "${OPT_PACKAGE:-release}" '' ;;
    esac
}


# ========== help ==========

help_build() {
    cat <<EOF
Builds a moqui package with cargo in this repo (docs/Build-Test.md): the Maximal package with the
dev tools by default, or Lite, Debug or Enterprise. Each has its own cargo profile, features and binary:
  Maximal     cargo build --profile release --no-default-features -F maximal,devtools -p moqui
                                                                                 target/release/moqui
  Lite        cargo build --profile lite --no-default-features -F lite -p moqui        target/lite/moqui
  Debug       cargo build --profile dev --no-default-features -F maximal,devtools -p moqui
                                                                                 target/debug/moqui
  Enterprise  cargo build --profile enterprise --no-default-features -F enterprise -p moqui
                                                                                 target/enterprise/moqui
Other words go to cargo as they are. The tasks that run moqui (run, load, test, save-db, ...) build
the binary they need first, so it is never stale; --nobuild skips that when the binary is there.

Before cargo, every build makes the vault's browser module (webroot js/vault/moqui_vault.wasm, not
kept in git) with scripts/vault-wasm.sh when it is missing or stale, adding the wasm32-unknown-unknown
target with rustup when that is missing; it is quick when the module is up to date. archive, the test
and accept tasks, and the tasks that run moqui with --nobuild do the same.

A component in runtime/components/addon with a Cargo.toml beside its component.xml is a Rust crate: the
build generates target/moqui-app, a crate that links those crates with the framework, and builds
it to the same binary path. See runtime/components/addon/README.md. A crate of a dev component in
runtime/components/dev is linked only into the packages with the dev tools (Maximal and Debug).
  ./moq build
  ./moq build --lite
  ./moq build --enterprise -- --timings

A package with the mesh (Maximal, Debug and Enterprise; not Lite) also gets the GPL helper beside its
moqui binary: moqui-gpl-helper (GPL-3.0), the program the server starts as a process of its own for a
radio running Meshtastic and for media processing. The build clones https://github.com/moqui/mr-gpl-helper into
helpers/mr-gpl-helper when it is not there (a repository of its own, which this one's git ignores
and ./moq git-pull pulls; a git worktree clones its main checkout's), builds it in target/gpl-helper against this checkout's crates/moqui-mesh
(debug for Debug, else release), puts its Cargo.lock back as its repository has it, and links the
binary to target/<package>/moqui-gpl-helper. For its media subcommand (a helper with the media
feature) it first builds FFmpeg with the helper's scripts/build-ffmpeg.sh into
target/gpl-helper/ffmpeg-<version> (once; again when its pins move; it needs nasm, meson, cmake,
ninja, a C toolchain, pkg-config and libclang) and builds the helper with --features media; when
FFmpeg does not build, the helper is built without media. Nothing of it is linked into moqui;
./moq archive and the desktop app build it themselves and carry it, with its source offer, unless
--no-gpl-helper; the container images leave it out.
When it cannot be cloned or built, the build warns and goes on. --no-gpl-helper (or MOQ_GPL_HELPER=0) skips it, touching no GPL code;
--gpl-helper (or MOQ_GPL_HELPER=1) builds it for any package, a failure stopping the build (its
media subcommand's too, for a package with media).

A package with the built-in engine (ml: Maximal, Debug and Enterprise; not Lite) also gets the ML
helper beside its moqui binary: moqui-ml-helper (crates/moqui-ml-helper), the program the server
runs the engine in, on the CPU, with Metal and Accelerate on macOS and elsewhere candle's Vulkan for
a GPU when glslc is found (GLSLC, then the PATH): cargo build --profile <profile> -p moqui-ml-helper
--features vulkan, with GLSLC naming it. Without glslc it warns, naming the package to install for
each system, and builds the helper without Vulkan; the rest of the build goes on. It lands at
target/<package>/moqui-ml-helper; of the cargo arguments after -- only those that say how cargo runs
(--offline, --locked, --frozen, -j, -v, -q, --timings, --keep-going, --color) go to it, never the
server's features. A failure stops the build; --no-ml-helper (or MOQ_ML_HELPER=0) skips it.
--ml-helper cuda builds the optional CUDA helper too, in a target directory of its own
(target/ml-helper-cuda), linked beside moqui as moqui-ml-helper-cuda (candle's CUDA), which
ml@helper auto takes when its GPU works (docs/Build-Test.md, The ML helpers). It needs nvcc, found as
candle's build finds it (NVCC, the PATH, CUDA_HOME/bin, then /usr/local/cuda/bin), and refuses a
toolkit newer than the driver's CUDA (nvidia-smi):
  PATH=/usr/local/cuda-13.1/bin:\$PATH ./moq build --ml-helper cuda
A helper beside moqui that this build did not make and that is older than moqui is named in a
warning (the CUDA one from an earlier --ml-helper, or the default one with --no-ml-helper), with how
to rebuild it; it is not removed. ./moq run, test and the other tasks that build moqui build the CPU
helper with it (not with --nobuild or MOQ_ML_HELPER=0), and the server warns at the helper's hello
when it is of another build.

A build for distribution also strips psql from the bundled Postgres first; see README.md
(scripts/pg-payload.sh strip, then check).

With MOQ_SCCACHE=1 (opt-in; off by default) the cargo runs of moq (build, desktop, test-all, and
the builds of the tasks that run moqui) use sccache as the rustc wrapper, so worktrees of this repo
share compiled dependencies; incremental builds of the workspace crates work as before. When sccache
is not on the PATH, moq warns, says how to install it, and builds without it. A wrapper you set
(RUSTC_WRAPPER, CARGO_BUILD_RUSTC_WRAPPER, or rustc-wrapper in a cargo config) is kept. The cache
directory and size are sccache's own settings, SCCACHE_DIR and SCCACHE_CACHE_SIZE
(docs/Build-Test.md, Compile cache).

A binary can carry more than the framework: --embed production builds in every component of the
runtime that ./moq archive would put in, so the binary alone (gzipped, ./moq archive --binary) is
the deployment, and --embed-opensearch and --embed-chromium build in those programs, which unpack
into install/ and run as their own processes, as the embedded Postgres does. Their archives come
from the cache ./moq opensearch-download and ./moq chromium-download fill (got when missing).
  ./moq build --embed production --embed-opensearch --embed-chromium

Options:
$PACKAGE_OPTIONS_HELP
$EMBED_OPTIONS_HELP
      --no-gpl-helper  Do not clone or build the GPL helper (MOQ_GPL_HELPER=0)
      --gpl-helper     Build the GPL helper whatever the package, a failure stopping the build
                       (MOQ_GPL_HELPER=1)
      --no-ml-helper   Do not build the default ML helper, moqui-ml-helper (MOQ_ML_HELPER=0)
      --ml-helper cuda Build the CUDA ML helper too (moqui-ml-helper-cuda)
      --               End of moq options; the rest goes to cargo
EOF
}
