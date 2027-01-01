#!/usr/bin/env bash
# Tests for ./moq in a throwaway copy of the repo layout: a stub moqui binary, a small runtime, and local git and zip
# "remotes" for the component tasks. Nothing outside the temp directory is touched.
#   scripts/moq-test.sh
# Runs under bash 3.2 too:
#   docker run --rm -v "$PWD":/w -w /w bash:3.2 bash scripts/moq-test.sh
# Parts that need git, zip, unzip, or curl are skipped when those are missing.
set -o pipefail

# Every command below belongs to the throwaway fixture. A caller's runtime can contain directory symlinks into a
# live workspace, and its worker override changes the defaults these checks exercise. Explicit env overrides on
# individual checks still work; unsetting these here affects only this self-test process and its children.
unset MOQUI_TEST_TEMPLATE_DIR MOQUI_TEST_SNAPSHOT_DIR MOQ_TEST_DB_LOG
unset MOQUI_RUNTIME MOQ_TEST_WORKERS MOQ_TEST_PARALLEL MOQUI_TEST_SPEED VAULT_WASM_ENSURED MOQ_GPL_HELPER_URL
# Nor the offline mode a source release's ./moq sets for what it runs, where a build clones no GPL helper: the checks of
# an offline build set it themselves.
unset CARGO_NET_OFFLINE npm_config_offline
# A build here never clones the GPL helper from GitHub: the checks that build it set MOQ_GPL_HELPER= (the default rule)
# and give it a local repository or a dry run.
export MOQ_GPL_HELPER=0
# Nor the CPU ML helper unless a check asks (MOQ_ML_HELPER=, the default rule), so the checks of moqui's own build see
# its cargo run alone.
export MOQ_ML_HELPER=0

# Nor what this machine signs its builds with (./moq signing): the checks of signing give settings of their own.
export MOQUI_SIGNING_CONF=none
unset MOQUI_ANDROID_KEYSTORE MOQUI_ANDROID_APP_ID MOQUI_ANDROID_APP_LABEL MOQUI_DESKTOP_APP_ID MOQUI_DESKTOP_APP_NAME
unset APPLE_SIGNING_IDENTITY APPLE_CERTIFICATE APPLE_ID APPLE_API_KEY MOQUI_RELEASE_REPO MOQUI_RELEASE_NAME \
    MOQUI_RELEASE_SIGNER MOQUI_RELEASE_SIGNERS MOQUI_RELEASE_HOMES MOQUI_RELEASE_DOWNLOADS

SRC=$(cd "$(dirname "$0")/.." && pwd)
# The physical path: moq resolves its root with cd -P, so its output names /private/var/... on macOS, where TMPDIR is
# /var/folders/.../T/ (a symlink, and a trailing slash).
# A mktemp that fails (a full disk) prints nothing, and `cd ""` stays where it is, so FIX would name the current
# directory, the checkout, and the trap below would remove it: stop unless FIX is a new directory of its own.
FIX=$(mktemp -d "${TMPDIR:-/tmp}/moq-test.XXXXXX") && [ -n "$FIX" ] && [ -d "$FIX" ] && FIX=$(cd "$FIX" && pwd -P) || {
    echo "moq-test.sh: could not make a temp directory (is the disk full?)" >&2
    exit 1
}
case "$FIX" in
    "" | / | "$SRC" | "$SRC"/* | "$HOME" | "$(pwd -P)")
        echo "moq-test.sh: refusing temp directory $FIX" >&2
        exit 1
        ;;
esac
trap 'rm -rf "$FIX"' EXIT
# glslc is a stub here, with every extension candle's shaders take, so the ML helper's builds have candle's Vulkan (and
# the archive takes them); the checks of the build's own cargo runs (mlh) name none: the lookup takes GLSLC alone when
# it is set (docs/Build-Test.md, The ML helpers). The old one (Debian 13's) compiles a compute shader but not one with
# GL_EXT_bfloat16; the broken one compiles none.
mkdir -p "$FIX/glslc/bin" "$FIX/glslc-old" "$FIX/glslc-broken"
# it reads the shader, as glslc does: else the printf that pipes it may get a broken pipe, which pipefail takes as a failure
printf '#!/bin/sh\n[ "$1" != -fshader-stage=compute ] || cat >/dev/null\necho "shaderc v2026.1 glslc"\n' >"$FIX/glslc/bin/glslc"
printf '#!/bin/sh\nif [ "$1" = -fshader-stage=compute ]; then ! grep -q GL_EXT_bfloat16; exit; fi\necho "shaderc v2025.2"\n' >"$FIX/glslc-old/glslc"
printf '#!/bin/sh\n[ "$1" != -fshader-stage=compute ] || exit 1\necho "shaderc v1"\n' >"$FIX/glslc-broken/glslc"
chmod +x "$FIX/glslc/bin/glslc" "$FIX/glslc-old/glslc" "$FIX/glslc-broken/glslc"
export GLSLC=$FIX/glslc/bin/glslc
pass=0
fail=0
skipped=

ok() {
    pass=$((pass + 1))
}

bad() {
    fail=$((fail + 1))
    printf 'FAIL: %s\n' "$1"
    [ -z "${2:-}" ] || printf '%s\n' "$2" | sed 's/^/    | /'
}

# check <name> <expected exit> <grep -E pattern for the output, or ""> -- command...
# The output is no pipe: grep -q ends at its match, and pipefail would take the broken pipe for no match.
check() {
    local name=$1 want=$2 pattern=$3 out status
    shift 4
    out=$("$@" 2>&1)
    status=$?
    if [ "$status" != "$want" ]; then
        bad "$name: exit $status, wanted $want" "$out"
    elif [ -n "$pattern" ] && ! grep -Eq -- "$pattern" <<<"$out"; then
        bad "$name: no match for /$pattern/" "$out"
    else
        ok
    fi
}

# lacks <name> <grep -E pattern> -- command...: the output must not match.
lacks() {
    local name=$1 pattern=$2 out
    shift 3
    out=$("$@" 2>&1)
    if grep -Eq -- "$pattern" <<<"$out"; then
        bad "$name: unwanted match for /$pattern/" "$out"
    else
        ok
    fi
}

have() {
    command -v "$1" >/dev/null 2>&1
}

# Run a shell command with stdout on a pseudo-terminal, so git will page. Prints the output.
# Returns 127 when script cannot provide a terminal (GNU script, then the macOS one).
run_on_tty() {
    local probe
    if ! have script; then
        return 127
    fi
    probe=$(script -q -c 'tty' /dev/null 2>&1) || probe=
    if printf '%s\n' "$probe" | grep -Eq '/dev/(pts|ttys|pty)/'; then
        script -q -c "$1" /dev/null
        return $?
    fi
    probe=$(script -q /dev/null tty 2>&1) || probe=
    if printf '%s\n' "$probe" | grep -Eq '/dev/(pts|ttys|pty)/'; then
        script -q /dev/null bash -c "$1"
        return $?
    fi
    return 127
}

# ========== fixture ==========

R=$FIX/root
mkdir -p "$R/target/release" "$R/runtime/components/base/framework/data" "$R/runtime/components/base/framework/conf" \
    "$R/runtime/conf" "$R/runtime/components/addon" \
    "$R/runtime/install/postgres/18.7.0" "$R/runtime/db/install/18.7.0" "$R/runtime/log" "$R/runtime/tmp" "$R/runtime/opensearch/data/nodes" "$R/runtime/opensearch/logs"
cp "$SRC/moq" "$R/moq"
chmod +x "$R/moq"
mkdir -p "$R/scripts/moq"
cp "$SRC"/scripts/moq/*.sh "$SRC"/scripts/moq/*.txt "$R/scripts/moq/"
cp "$SRC/scripts/js-state.pl" "$R/scripts/"
# need_cargo downloads NASM on Windows (scripts/nasm.sh), and the desktop task CMake and Ninja (cmake.sh, ninja.sh), all
# with scripts/win-tool.sh. The fixture is this tree, so the scripts have to be here.
cp "$SRC/scripts/nasm.sh" "$SRC/scripts/cmake.sh" "$SRC/scripts/ninja.sh" "$SRC/scripts/win-tool.sh" "$R/scripts/"
# Minimal verified webroot; CLI command tests run offline with the stub binary.
webroot="$R/runtime/components/base/webroot"
mkdir -p "$webroot/build" "$webroot/screen/webroot/libs"
touch "$webroot/screen/webroot/libs/NOTICES.md"
printf '{"output": "screen/webroot/libs", "projects": [], "script": "noop.sh"}\n' >"$webroot/build/js-build.json"
: >"$webroot/build/noop.sh"
echo '{"notices":{"path":"NOTICES.md","sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"},"libraries":[]}' >"$webroot/screen/webroot/libs/MANIFEST.json"
mkdir -p "$R/crates/moqui-embedded" "$R/crates/moqui-ml-helper" "$R/.cargo"
cp "$SRC/crates/moqui-embedded/archive-excludes.txt" "$R/crates/moqui-embedded/"
# the sample settings the ML helper's downloads carry (archive --ml-helper-downloads)
cp "$SRC/crates/moqui-ml-helper/helper.sample.toml" "$R/crates/moqui-ml-helper/"
cp "$SRC/.cargo/config.toml" "$R/.cargo/"
cat >"$R/target/release/moqui" <<'EOF'
#!/bin/sh
# moqui stub: records its arguments and env, and fakes save-db / load-save.
if [ -n "${MOQ_TEST_DB_LOG:-}" ]; then
    [ -n "${MOQUI_TEST_SNAPSHOT_DIR:-}" ] && [ -d "$(dirname "$MOQUI_TEST_SNAPSHOT_DIR")" ] || exit 9
    echo "$MOQUI_TEST_SNAPSHOT_DIR" >>"$MOQ_TEST_DB_LOG"
fi
echo "stub: $* conf=${MOQUI_CONF:-}" >>"$(dirname "$0")/calls.log"
case $1 in
    embedded) [ "$2" = checksum ] && echo "0000000000000000000000000000000000000000000000000000000000000000  runtime" ;;
    save-db) echo "dump of $2" >"$3" ;;
    conf) [ "$2" = env ] && printf '%s\n' moqui_conf__instance__purpose moqui_conf__entity_facade__datasource__TRANSACTIONAL__database_conf_name ;;
    load-save)
        [ -f "$3" ] || exit 3
        mkdir -p "$2/data"
        # a restore that fails, or is interrupted with moq as Ctrl-C does
        case ${MOQ_TEST_LOAD_SAVE:-} in fail) exit 4 ;; interrupt) kill -INT 0; exit 130 ;; esac
        cp "$3" "$2/data/restored"
        ;;
esac
EOF
chmod +x "$R/target/release/moqui"
mkdir -p "$R/bin"
cat >"$R/bin/cargo" <<'EOF'
#!/bin/sh
# cargo stub: records its arguments, builds the stub moqui for the profile, and fails when CARGO_STUB_FAIL is set.
echo "cargo: $*" >>"$(dirname "$0")/../cargo.log"
echo "wrapper: ${RUSTC_WRAPPER-unset}" >>"$(dirname "$0")/../wrapper.log"
[ -z "${CARGO_STUB_FAIL:-}" ] || exit 1
[ "$1" != clean ] || exit 0
all="$*"
p=debug
t=
pkg=
features=
out=
while [ $# -gt 0 ]; do
    case $1 in --release) p=release ;; --profile) p=$2; shift ;; --target-dir) t=$2; shift ;; -p) pkg=$2; shift ;; --features) features=$2; shift ;; --out) out=$2; shift ;; esac
    shift
done
[ "$p" != dev ] || p=debug
if [ "$pkg" = moqui-release ]; then
    # the release tools: a report or the notices written where --out says, naming the command, and a torrent's bytes
    # beside each file it is asked for
    [ -z "${CARGO_STUB_NOTICES_FAIL:-}" ] || exit 1
    case $all in
        *' torrent '*)
            [ -z "${CARGO_STUB_TORRENT_FAIL:-}" ] || exit 1
            for file in ${all#* torrent }; do [ ! -f "$file" ] || printf 'torrent of %s: %s\n' "$file" "$all" >"$file.torrent"; done
            exit 0
            ;;
    esac
    [ -z "$out" ] || printf 'moqui-release stub: %s\n' "$all" >"$out"
    exit 0
fi
if [ "$pkg" = moqui-ml-helper ]; then
    # the ML helper: in the workspace's target (the CPU one) or a target directory of its own (a GPU one)
    [ -z "${CARGO_STUB_ML_FAIL:-}" ] || exit 1
    d=${t:-$(dirname "$0")/../target}/$p
    mkdir -p "$d"
    # its --version names what it was built with, as the helper's does
    built=cpu
    [ -z "$features" ] || built="cpu, $features"
    printf '#!/bin/sh\necho "moqui-ml-helper 0.1.0 (revision stub, built with %s)"\n' "$built" >"$d/moqui-ml-helper"
    chmod +x "$d/moqui-ml-helper"
    exit 0
fi
if [ "${t##*/}" = gpl-helper ]; then
    # the GPL helper's build, in its clone: the moqui-mesh patch rewrites its lock, and the binary lands in target/gpl-helper
    cp Cargo.lock "$(dirname "$0")/../gpl-lock.seen"
    echo patched >>Cargo.lock
    [ -z "${CARGO_STUB_HELPER_FAIL:-}" ] || exit 1
    # an interrupted build: the signal (INT or TERM) to the subshell that started cargo and to cargo, as a Ctrl-C to
    # them both would be
    if [ -n "${CARGO_STUB_HELPER_KILL:-}" ]; then
        if [ "$CARGO_STUB_HELPER_KILL" = group ]; then
            # Ctrl-C: SIGINT to the whole process group, moq among them
            kill -INT 0
        else
            kill -"$CARGO_STUB_HELPER_KILL" "$PPID"
            kill -"$CARGO_STUB_HELPER_KILL" $$
        fi
        sleep 1
        exit 1
    fi
    mkdir -p "$t/$p"
    printf '#!/bin/sh\necho helper\n' >"$t/$p/moqui-gpl-helper"
    chmod +x "$t/$p/moqui-gpl-helper"
    exit 0
fi
mkdir -p "$(dirname "$0")/../target/$p"
cp "$(dirname "$0")/../target/release/moqui.keep" "$(dirname "$0")/../target/$p/moqui"
EOF
chmod +x "$R/bin/cargo"
cp "$R/target/release/moqui" "$R/target/release/moqui.keep"
export PATH="$R/bin:$PATH"
echo '<moqui-conf/>' >"$R/runtime/conf/MoquiDevConf.xml"
echo '<moqui-conf/>' >"$R/runtime/conf/MoquiProductionConf.xml"
echo '<moqui-conf/>' >"$R/runtime/components/base/framework/conf/MoquiDefaultConf.xml"
echo '<entity-facade-xml type="seed">' >"$R/runtime/components/base/framework/data/A.xml"
echo '<entity-facade-xml type="seed-initial,demo">' >"$R/runtime/components/base/framework/data/B.xml"
echo 'log' >"$R/runtime/log/moqui.log"
echo 'index' >"$R/runtime/opensearch/data/nodes/x"
echo 'gc' >"$R/runtime/opensearch/logs/gc.log"
echo 'id' >"$R/runtime/db/instance_id"

M=$R/moq
dry() {
    MOQ_DRY_RUN=1 "$@"
}
CALLS=$R/target/release/calls.log

# ========== matching and help ==========

check "no args lists tasks" 1 'run-production' -- "$M"
check "help" 0 'component-zip' -- "$M" help
check "exact" 0 'exec .*/target/release/moqui$' -- dry "$M" run
check "segment prefix r-p" 0 'target/release/moqui' -- dry "$M" r-p
check "camelCase runProduction" 0 'MOQUI_CONF=.*MoquiProductionConf.xml' -- dry "$M" runProduction
check "upper case RUN" 0 'target/release/moqui' -- dry "$M" RUN
check "ambiguous l" 2 'ambiguous: load load-production load-save' -- "$M" l
check "unknown task" 1 'no task zzz' -- "$M" zzz
check "suggestion" 1 'did you mean: .*opensearch-start' -- "$M" open-stat
check "alias moqui" 0 'target/release/moqui$' -- dry "$M" moqui
check "alias with args loadSeed" 0 'load types=seed' -- dry "$M" loadSeed
check "gradle abbreviation gPA" 0 './moq git-pull' -- "$M" gPA --help
check "gradle abbreviation zC" 0 './moq component-zip' -- "$M" zC --help
check "ambiguous alias gC" 2 'ambiguous: .*get-component' -- "$M" gC
check "task --help" 0 'Options:' -- "$M" run --help
check "help partial" 0 './moq component-create' -- "$M" help c-cr

# A trust dry run and removal without an existing issuer touch no store or runtime.
check "trust supports system removal" 0 'untrust' -- "$M" help trust-dev-cert
# a real --untrust with no root removes development roots by name from this user's stores, so only its dry run here
check "missing shared root is untrusted by name" 0 'every dev CA root named' -- \
    env MOQ_DRY_RUN=1 MOQUI_SHARED_RUNTIME="$FIX/no-signer" "$M" trust-dev-cert --untrust
check "missing shared root stays absent" 1 '' -- test -e "$FIX/no-signer"
check "a relative shared path cannot install trust" 1 'absolute directory' -- \
    env MOQUI_SHARED_RUNTIME=relative "$M" trust-dev-cert
check "trust dry run" 0 'would update dev CA trust' -- \
    env MOQ_DRY_RUN=1 MOQUI_SHARED_RUNTIME="$FIX/no-signer" "$M" trust-dev-cert --system
# Linux system removal refreshes with --fresh, which drops the removed root's /etc/ssl/certs links; sudo, certutil and
# update-ca-certificates are stubs that change nothing, and HOME has no NSS store
if [ "$(uname -s)" = Linux ] && command -v openssl >/dev/null; then
    mkdir -p "$FIX/trust/bin" "$FIX/trust/home" "$FIX/trust/shared/cert/dev-ca"
    printf '#!/bin/sh\necho "sudo: $*"\n' > "$FIX/trust/bin/sudo"
    printf '#!/bin/sh\nexit 0\n' > "$FIX/trust/bin/certutil"
    cp "$FIX/trust/bin/certutil" "$FIX/trust/bin/update-ca-certificates"
    chmod +x "$FIX/trust/bin/"*
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout "$FIX/trust/root.key" \
        -subj '/CN=MR Moqui development root' -days 1 -out "$FIX/trust/shared/cert/dev-ca/ca.crt" 2>/dev/null
    check "system untrust refreshes the store fresh" 0 'sudo: update-ca-certificates --fresh' -- \
        env HOME="$FIX/trust/home" PATH="$FIX/trust/bin:$PATH" MOQUI_SHARED_RUNTIME="$FIX/trust/shared" \
        "$M" trust-dev-cert --system --untrust
fi

# Windows user-store trust goes through System32 certutil.exe. A stub stands in, so the real store is untouched.
# Trusting also runs dev-cert --shared: true.exe stands in for moqui.exe, and the JS and NASM steps are skipped.
case $(uname -s) in
    MINGW* | MSYS* | CYGWIN*)
        win_true=$(command -v true.exe 2>/dev/null || true)
        [ -n "$win_true" ] || win_true=/usr/bin/true.exe
        if command -v openssl >/dev/null && [ -x "$win_true" ]; then
            mkdir -p "$FIX/trust/bin" "$FIX/trust/shared/cert/dev-ca"
            # Git Bash rewrites an argument that starts with /; /CN= would become a Windows path.
            MSYS2_ARG_CONV_EXCL='/CN' openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
                -keyout "$FIX/trust/shared/cert/dev-ca/ca.key" -subj '/CN=MR Moqui development root' -days 1 \
                -out "$FIX/trust/shared/cert/dev-ca/ca.crt" 2>/dev/null
            win_fp=$(openssl x509 -in "$FIX/trust/shared/cert/dev-ca/ca.crt" -noout -fingerprint -sha256)
            win_fp=${win_fp#*=}
            win_fp=${win_fp//:/}
            win_fp=$(printf '%s' "$win_fp" | tr '[:lower:]' '[:upper:]')
            cat >"$FIX/trust/bin/certutil" <<'EOF'
#!/bin/sh
echo "certutil: $*"
case " $* " in
    *" -store "*) [ -f "${MOQ_WIN_STORE:-}" ] && cat "$MOQ_WIN_STORE" ;;
esac
exit 0
EOF
            chmod +x "$FIX/trust/bin/certutil"
            cp "$win_true" "$R/target/release/moqui.exe"
            printf 'Cert Hash(sha1): 1111111111111111111111111111111111111111\nCert Hash(sha256): %s\n' \
                'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA' >"$FIX/trust/store.txt"
            check "windows user trust drops a replaced root" 0 \
                '-user -delstore Root 1111111111111111111111111111111111111111' -- \
                env MOQ_NASM_CHECKED=1 MOQ_JS_ENSURED="$R/runtime/components/base/webroot/screen/webroot/libs" \
                MOQ_WIN_CERTUTIL="$FIX/trust/bin/certutil" MOQ_WIN_STORE="$FIX/trust/store.txt" \
                MOQUI_SHARED_RUNTIME="$FIX/trust/shared" "$M" trust-dev-cert
            check "windows user trust adds the root" 0 '-user -addstore Root' -- \
                env MOQ_NASM_CHECKED=1 MOQ_JS_ENSURED="$R/runtime/components/base/webroot/screen/webroot/libs" \
                MOQ_WIN_CERTUTIL="$FIX/trust/bin/certutil" MOQ_WIN_STORE="$FIX/trust/store.txt" \
                MOQUI_SHARED_RUNTIME="$FIX/trust/shared" "$M" trust-dev-cert
            printf 'Cert Hash(sha1): 2222222222222222222222222222222222222222\nCert Hash(sha256): %s\n' \
                "$win_fp" >"$FIX/trust/store.txt"
            check "windows untrust deletes the current root" 0 \
                '-user -delstore Root 2222222222222222222222222222222222222222' -- \
                env MOQ_NASM_CHECKED=1 MOQ_WIN_CERTUTIL="$FIX/trust/bin/certutil" \
                MOQ_WIN_STORE="$FIX/trust/store.txt" MOQUI_SHARED_RUNTIME="$FIX/trust/shared" \
                "$M" trust-dev-cert --untrust
            lacks "windows untrust does not add" '-user -addstore' -- \
                env MOQ_NASM_CHECKED=1 MOQ_WIN_CERTUTIL="$FIX/trust/bin/certutil" \
                MOQ_WIN_STORE="$FIX/trust/store.txt" MOQUI_SHARED_RUNTIME="$FIX/trust/shared" \
                "$M" trust-dev-cert --untrust
            rm -f "$R/target/release/moqui.exe"
        else
            skipped="$skipped windows-trust"
        fi
        ;;
esac

# ========== run and load ==========

check "run options" 0 'export moqui_conf__webapp_list__webapp__WEBROOT__http_port=8081' -- dry "$M" run -p 8081 -D moqui_conf__instance__purpose=test lint --screens
check "run -p turns HTTP on" 0 'export moqui_conf__webapp_list__webapp__WEBROOT__http_listen_enabled=true' -- dry "$M" run -p 8081 lint --screens
check "run -p off is the switch" 0 'export moqui_conf__webapp_list__webapp__WEBROOT__http_listen_enabled=false' -- dry "$M" run -p off lint --screens
lacks "run -p off keeps the port" 'http_listen_port=' -- dry "$M" run -p off lint --screens
check "run --https-port turns HTTPS on" 0 'export moqui_conf__webapp_list__webapp__WEBROOT__https_listen_enabled=true' -- dry "$M" run --https-port 9443 lint --screens
check "run --https-port is the port of the redirect too" 0 'export moqui_conf_default__webapp_list__webapp__WEBROOT__https_port=9443' -- dry "$M" run --https-port 9443 lint --screens
lacks "run --https-port leaves the port a -D names" 'moqui_conf__webapp_list__webapp__WEBROOT__https_port=9443' -- dry "$M" run -D moqui_conf__webapp_list__webapp__WEBROOT__https_port=443 --https-port 9443 lint --screens
check "run --https-port twice listens on the last" 0 'export moqui_conf__webapp_list__webapp__WEBROOT__https_listen_port=9444' -- dry "$M" run --https-port 9443 --https-port 9444 lint
check "run --https-port twice redirects to the last" 0 'export moqui_conf_default__webapp_list__webapp__WEBROOT__https_port=9444' -- dry "$M" run --https-port 9443 --https-port 9444 lint
lacks "run --https-port twice redirects to one" '__https_port=9443' -- dry "$M" run --https-port 9443 --https-port 9444 lint
check "run --https-port off is the switch" 0 'export moqui_conf__webapp_list__webapp__WEBROOT__https_listen_enabled=false' -- dry "$M" run --https-port off lint --screens
check "run -D" 0 'export moqui_conf__entity_facade__datasource__TRANSACTIONAL__database_conf_name=postgres' -- dry "$M" run -D moqui_conf__entity_facade__datasource__TRANSACTIONAL__database_conf_name=postgres
check "run -Dname=value" 0 'export a_b=c' -- dry "$M" run -Da_b=c
check "run passthrough" 0 'moqui lint --screens$' -- dry "$M" run -p 8081 lint --screens
check "run -- passthrough" 0 'moqui -x$' -- dry "$M" run -- -x
check "run unknown option" 1 'unknown option -x' -- dry "$M" run -x
check "run dotted property" 1 'underscore form.*a_b' -- dry "$M" run -D a.b=1
check "run bad port" 1 'not a number' -- dry "$M" run -p abc
check "conf in runtime" 0 "MOQUI_CONF=$R/runtime/conf/MoquiProductionConf.xml" -- dry "$M" run -c conf/MoquiProductionConf.xml
check "conf from cwd" 0 "MOQUI_CONF=$R/runtime/conf/MoquiDevConf.xml" -- \
    sh -c "cd '$R/runtime/conf' && MOQ_DRY_RUN=1 '$M' run --conf=MoquiDevConf.xml"
mkdir -p "$FIX/override-runtime/conf"
cp "$R/runtime/conf/MoquiDevConf.xml" "$FIX/override-runtime/conf/Override.xml"
check "explicit runtime override resolves its conf" 0 "MOQUI_CONF=$FIX/override-runtime/conf/Override.xml" -- \
    env MOQUI_RUNTIME="$FIX/override-runtime" MOQ_DRY_RUN=1 "$M" run -c conf/Override.xml
check "conf missing" 1 'conf file nope.xml not found' -- dry "$M" run -c nope.xml
check "run-production --debug" 0 'target/debug/moqui$' -- dry "$M" run-production --debug
check "build default" 0 'cargo build --profile release --no-default-features --features maximal\\?,devtools -p moqui$' -- dry "$M" build
check "build --debug" 0 'cargo build --profile dev --no-default-features --features maximal\\?,devtools -p moqui$' -- dry "$M" build --debug
check "build --lite" 0 'cargo build --profile lite --no-default-features --features lite -p moqui$' -- dry "$M" build --lite
check "run --lite" 0 'target/lite/moqui$' -- dry "$M" run --lite
check "build --release" 0 'cargo build --profile release --no-default-features --features maximal\\?,devtools -p moqui$' -- dry "$M" build --release
check "build --enterprise" 0 'cargo build --profile enterprise --no-default-features --features enterprise -p moqui$' -- \
    dry "$M" build --enterprise
check "build two packages" 1 'ask for two packages' -- dry "$M" build --release --enterprise
check "build passes cargo args" 0 'moqui --features x$' -- dry "$M" build --debug -- --features x
# The GPL helper (docs/Build-Test.md, The GPL helper): a package with the mesh clones it when it is not there, builds it
# against this checkout's moqui-mesh, puts its lock back and links it beside moqui; Lite and --no-gpl-helper do not.
gplh() {
    env MOQ_GPL_HELPER= MOQ_DRY_RUN=1 "$@"
}
check "build clones the GPL helper" 0 "env GIT_TERMINAL_PROMPT=0 GIT_ASKPASS= git -c credential.helper= clone --quiet https://github.com/moqui/mr-gpl-helper $R/helpers/mr-gpl-helper" -- \
    gplh "$M" build
check "build builds the GPL helper against this moqui-mesh" 0 \
    "cargo build --profile release --target-dir [^ ]*gpl-helper --config .*patch.*https://github.com/moqui/mr-moqui.*moqui-mesh.path=.*$R/crates/moqui-mesh" -- \
    gplh "$M" build
check "build puts the GPL helper's lock back" 0 "git -C $R/helpers/mr-gpl-helper checkout -- Cargo.lock" -- \
    gplh "$M" build
check "build links the GPL helper beside moqui" 0 "ln -f $R/target/gpl-helper/release/moqui-gpl-helper(\.exe)? $R/target/release/moqui-gpl-helper" -- \
    gplh "$M" build
check "build --debug builds a debug GPL helper" 0 "ln -f $R/target/gpl-helper/debug/moqui-gpl-helper(\.exe)? $R/target/debug/moqui-gpl-helper" -- \
    gplh "$M" build --debug
check "build --enterprise puts a release GPL helper beside it" 0 \
    "ln -f $R/target/gpl-helper/release/moqui-gpl-helper(\.exe)? $R/target/enterprise/moqui-gpl-helper" -- gplh "$M" build --enterprise
lacks "build --lite has no GPL helper" 'gpl-helper' -- gplh "$M" build --lite
lacks "build --no-gpl-helper skips it" 'gpl-helper' -- gplh "$M" build --no-gpl-helper
lacks "MOQ_GPL_HELPER=0 skips it" 'gpl-helper' -- env MOQ_GPL_HELPER=0 MOQ_DRY_RUN=1 "$M" build
check "build --lite --gpl-helper builds it" 0 "ln -f $R/target/gpl-helper/release/moqui-gpl-helper(\.exe)? $R/target/lite/moqui-gpl-helper" -- \
    gplh "$M" build --lite --gpl-helper
check "MOQ_GPL_HELPER takes 0 or 1" 1 'MOQ_GPL_HELPER is 0' -- env MOQ_GPL_HELPER=yes MOQ_DRY_RUN=1 "$M" build
check "an offline build does not clone the GPL helper" 0 'An offline build: the GPL helper' -- \
    gplh env CARGO_NET_OFFLINE=true "$M" build
lacks "an offline build shows no clone" 'git clone' -- gplh env CARGO_NET_OFFLINE=true "$M" build
check "help build tells of --no-gpl-helper" 0 'no-gpl-helper' -- "$M" help build
# The ML helpers (docs/Build-Test.md, The ML helpers): the CPU one beside moqui in its profile for a package with ml,
# with only the cargo arguments that say how cargo runs; the GPU ones asked for, each in a target directory of its own
# and linked beside moqui by its name; the CUDA one only with nvcc no newer than the driver.
mlh() {
    env MOQ_ML_HELPER= MOQ_DRY_RUN=1 GLSLC="$FIX/no-glslc" "$@"
}
check "build builds the ML helper beside moqui" 0 'cargo build --profile release -p moqui-ml-helper$' -- mlh "$M" build
check "build --debug builds a debug ML helper" 0 'cargo build --profile dev -p moqui-ml-helper$' -- mlh "$M" build --debug
check "build --enterprise builds the ML helper in its profile" 0 'cargo build --profile enterprise -p moqui-ml-helper$' -- \
    mlh "$M" build --enterprise
lacks "build --lite has no ML helper" 'ml-helper' -- mlh "$M" build --lite
lacks "build --no-ml-helper skips it" 'moqui-ml-helper' -- mlh "$M" build --no-ml-helper
lacks "MOQ_ML_HELPER=0 skips it" 'moqui-ml-helper' -- env MOQ_ML_HELPER=0 MOQ_DRY_RUN=1 "$M" build
check "MOQ_ML_HELPER takes 0 or 1" 1 'MOQ_ML_HELPER is 0' -- env MOQ_ML_HELPER=yes MOQ_DRY_RUN=1 "$M" build
check "the ML helper gets how cargo runs" 0 'cargo build --profile release -p moqui-ml-helper --offline -j 2 --locked$' -- \
    mlh "$M" build -- --features x --offline -j 2 -p y --locked
lacks "the ML helper gets none of the server's features" 'moqui-ml-helper.*(--features|-p y)' -- \
    mlh "$M" build -- --features x --offline -j 2 -p y --locked
check "build --ml-helper vulkan is gone, naming the default helper's Vulkan" 1 \
    'ml-helper vulkan is gone: the default helper has candle.s Vulkan where glslc is found' -- mlh "$M" build --ml-helper vulkan
check "build --ml-helper takes cuda" 1 'takes cuda \(the default helper' -- mlh "$M" build --ml-helper gpu
check "build --ml-helper needs a kind" 1 'needs cuda' -- mlh "$M" build --ml-helper
check "build --lite --ml-helper is refused" 1 'Lite package has no built-in engine' -- mlh "$M" build --lite --ml-helper cuda
# candle's Vulkan in the default helper where glslc is found (plans/archive/Candle-Vulkan.md VK2): GLSLC when set, else the
# PATH; without it a warning naming each system's package, and the helper without Vulkan
if [ "$(uname -s)" != Darwin ]; then
    check "build gives the ML helper Vulkan with GLSLC" 0 \
        "env GLSLC=$FIX/glslc/bin/glslc cargo build --profile release -p moqui-ml-helper --features vulkan$" -- \
        mlh env GLSLC="$FIX/glslc/bin/glslc" "$M" build
    check "build finds glslc on the PATH" 0 \
        "env GLSLC=$FIX/glslc/bin/glslc cargo build --profile release -p moqui-ml-helper --features vulkan$" -- \
        mlh env -u GLSLC PATH="$FIX/glslc/bin:$PATH" "$M" build
    check "a bare GLSLC is looked for on the PATH" 0 \
        "env GLSLC=glslc cargo build --profile release -p moqui-ml-helper --features vulkan$" -- \
        mlh env GLSLC=glslc PATH="$FIX/glslc/bin:$PATH" "$M" build
    check "the ML helper with Vulkan still gets how cargo runs" 0 \
        'cargo build --profile release -p moqui-ml-helper --features vulkan --offline -j 2$' -- \
        mlh env GLSLC="$FIX/glslc/bin/glslc" "$M" build -- --offline -j 2
    check "run builds the ML helper with Vulkan too" 0 'cargo build --profile release -p moqui-ml-helper --features vulkan$' -- \
        mlh env GLSLC="$FIX/glslc/bin/glslc" "$M" run
    check "without glslc the build warns how to install it" 0 'sudo apt install glslc' -- mlh "$M" build
    check "the warning names each system" 0 'Debian, Ubuntu: *sudo apt install glslc.*sudo dnf install glslc.*sudo pacman -S shaderc.*sudo zypper install shaderc.*winget install KhronosGroup.VulkanSDK.*set GLSLC' -- \
        sh -c "env MOQ_ML_HELPER= MOQ_DRY_RUN=1 GLSLC='$FIX/no-glslc' '$M' build 2>&1 | paste -sd' ' -"
    check "a GLSLC that does not run is named" 0 "GLSLC is set to $FIX/no-glslc, which does not run" -- mlh "$M" build
    lacks "a GLSLC that does not run is not passed over for the PATH" 'features vulkan' -- \
        mlh env PATH="$FIX/glslc/bin:$PATH" "$M" build
    check "a glslc that compiles no compute shader is named with its version" 0 \
        "$FIX/glslc-broken/glslc \\(shaderc v1\\) does not compile a compute shader" -- \
        mlh env GLSLC="$FIX/glslc-broken/glslc" "$M" build
    lacks "a glslc that compiles no compute shader builds the helper without Vulkan" 'features vulkan' -- \
        mlh env GLSLC="$FIX/glslc-broken/glslc" "$M" build
    # Debian 13's glslc has no GL_EXT_bfloat16: Vulkan all the same, less the variant that needs it, said
    check "a glslc without GL_EXT_bfloat16 still builds Vulkan" 0 \
        "env GLSLC=$FIX/glslc-old/glslc cargo build --profile release -p moqui-ml-helper --features vulkan$" -- \
        mlh env GLSLC="$FIX/glslc-old/glslc" "$M" build
    check "it names the variant left out" 0 \
        "$FIX/glslc-old/glslc \\(shaderc v2025.2\\) has no GL_EXT_bfloat16: candle.s Vulkan is built without its matmul_cm_bf16 shader variant" -- \
        mlh env GLSLC="$FIX/glslc-old/glslc" "$M" build
    lacks "a glslc with every extension names no variant" 'shader variant' -- mlh env GLSLC="$FIX/glslc/bin/glslc" "$M" build
    # a helper of a plain cargo build (no Vulkan) beside moqui, which --nobuild runs: said, glslc being here
    rm -f "$R/cargo.log"
    env MOQ_ML_HELPER= GLSLC="$FIX/no-glslc" "$M" build >/dev/null 2>&1
    check "--nobuild names a helper built without Vulkan though glslc is here" 0 \
        'moqui-ml-helper was built without candle.s Vulkan though glslc is here' -- "$M" run --nobuild
    env MOQ_ML_HELPER= "$M" build >/dev/null 2>&1
    lacks "--nobuild says nothing of a helper with Vulkan" 'built without candle.s Vulkan' -- "$M" run --nobuild
fi
lacks "a lite build says nothing of glslc" 'glslc' -- mlh "$M" build --lite
lacks "--no-ml-helper says nothing of glslc" 'glslc' -- mlh "$M" build --no-ml-helper
# nvcc and nvidia-smi stubs: a toolkit's release line, and the driver's CUDA version
cuda_stubs() {
    mkdir -p "$FIX/cuda-$1/bin"
    printf '#!/bin/sh\necho "Cuda compilation tools, release %s, V%s.80"\n' "$1" "$1" >"$FIX/cuda-$1/bin/nvcc"
    printf '#!/bin/sh\necho "| NVIDIA-SMI 595.00    Driver Version: 595.00    CUDA Version: 13.2 |"\n' >"$FIX/cuda-$1/bin/nvidia-smi"
    chmod +x "$FIX/cuda-$1/bin/nvcc" "$FIX/cuda-$1/bin/nvidia-smi"
}
cuda_stubs 13.1
cuda_stubs 13.0
cuda_stubs 13.3
# the PATH without any directory that has an nvcc, so the lookup's later places are the ones tried
nonvcc_path=
for dir in $(printf '%s\n' "$PATH" | tr ':' ' '); do
    [ -e "$dir/nvcc" ] || nonvcc_path=${nonvcc_path:+$nonvcc_path:}$dir
done
check "build --ml-helper cuda needs nvcc" 1 'needs the CUDA toolkit.s nvcc' -- \
    env -u CUDA_HOME -u CUDA_PATH NVCC="$FIX/no-nvcc" MOQ_TEST_CUDA_DIRS= PATH="$nonvcc_path" MOQ_DRY_RUN=1 "$M" build --ml-helper cuda
check "build --ml-helper cuda finds nvcc in CUDA_HOME, as candle's build does" 0 "CUDA toolkit 13\.1 \($FIX/cuda-13\.1/bin/nvcc\)" -- \
    mlh env -u NVCC -u CUDA_PATH CUDA_HOME="$FIX/cuda-13.1" MOQ_TEST_CUDA_DIRS= PATH="$nonvcc_path" "$M" build --ml-helper cuda
check "build --ml-helper cuda finds nvcc in the usual directories" 0 "CUDA toolkit 13\.0 \($FIX/cuda-13\.0/bin/nvcc\)" -- \
    mlh env -u NVCC -u CUDA_HOME -u CUDA_PATH MOQ_TEST_CUDA_DIRS="$FIX/no-cuda $FIX/cuda-13.0" PATH="$nonvcc_path" "$M" build --ml-helper cuda
check "build --ml-helper cuda takes NVCC first" 0 "CUDA toolkit 13\.0 \($FIX/cuda-13\.0/bin/nvcc\)" -- \
    mlh env NVCC="$FIX/cuda-13.0/bin/nvcc" PATH="$FIX/cuda-13.1/bin:$PATH" "$M" build --ml-helper cuda
check "build --ml-helper cuda says the toolkit and the driver" 0 'CUDA toolkit 13\.1 .*the driver.s CUDA 13\.2' -- \
    mlh env PATH="$FIX/cuda-13.1/bin:$PATH" "$M" build --ml-helper cuda
check "build --ml-helper cuda builds it in its own target" 0 \
    "cargo build --profile release --target-dir $R/target/ml-helper-cuda -p moqui-ml-helper --features cuda$" -- \
    mlh env PATH="$FIX/cuda-13.1/bin:$PATH" "$M" build --ml-helper cuda
check "build --ml-helper cuda refuses a toolkit newer than the driver" 1 'toolkit \(13\.3.*newer than the driver.s CUDA \(13\.2\)' -- \
    mlh env PATH="$FIX/cuda-13.3/bin:$PATH" "$M" build --ml-helper cuda
check "help build tells of --ml-helper" 0 'ml-helper cuda' -- "$M" help build
check "complete build --ml-helper" 0 '^cuda$' -- "$M" __complete 3 build --ml-helper c
rm -f "$R/cargo.log"
check "build puts the ML helper beside moqui" 0 'The ML helper is at target/release/moqui-ml-helper' -- \
    env MOQ_ML_HELPER= "$M" build
check "the ML helper is there" 0 '' -- test -x "$R/target/release/moqui-ml-helper"
check "a failed ML helper build stops the build" 1 'cargo build of the ML helper' -- \
    env MOQ_ML_HELPER= CARGO_STUB_ML_FAIL=1 "$M" build
check "build --ml-helper cuda puts it beside moqui" 0 'The cuda ML helper is at target/release/moqui-ml-helper-cuda' -- \
    env PATH="$FIX/cuda-13.1/bin:$PATH" "$M" build --ml-helper cuda
check "the CUDA helper is there" 0 '' -- test -x "$R/target/release/moqui-ml-helper-cuda"
check "another toolkit cleans candle's kernels" 0 'cleaning candle-kernels' -- \
    env PATH="$FIX/cuda-13.0/bin:$PATH" "$M" build --ml-helper cuda
check "cargo cleaned candle's kernels in the CUDA helper's target" 0 \
    "cargo: clean --profile release --target-dir $R/target/ml-helper-cuda -p candle-kernels" -- cat "$R/cargo.log"
lacks "the same toolkit cleans nothing" 'cleaning candle-kernels' -- env PATH="$FIX/cuda-13.0/bin:$PATH" "$M" build --ml-helper cuda
check "the CUDA helper's stamp is the toolkit's version alone" 0 '^13\.0$' -- cat "$R/target/ml-helper-cuda/nvcc-used-release"
mkdir -p "$FIX/cuda-other"
cp -R "$FIX/cuda-13.0/bin" "$FIX/cuda-other/bin"
lacks "the same toolkit by another path cleans nothing" 'cleaning candle-kernels' -- \
    env PATH="$FIX/cuda-other/bin:$PATH" "$M" build --ml-helper cuda
printf '%s 13.0\n' "$FIX/cuda-13.0/bin/nvcc" >"$R/target/ml-helper-cuda/nvcc-used-release"
lacks "an earlier moq's stamp of the same toolkit cleans nothing" 'cleaning candle-kernels' -- \
    env PATH="$FIX/cuda-13.0/bin:$PATH" "$M" build --ml-helper cuda
rm -rf "$R/target/ml-helper-cuda" "$R/target/release/moqui-ml-helper-cuda" "$R/cargo.log" "$FIX/cuda-other"
# helpers beside moqui that a build did not make and that are older than moqui are named; a GPU one is not removed
touch -t 200001010000 "$R/target/release/moqui-ml-helper"
check "build --no-ml-helper names the older CPU helper" 0 \
    'target/release/moqui-ml-helper is older than target/release/moqui and was not built now: rebuild it \(./moq build without --no-ml-helper\)' -- \
    env MOQ_ML_HELPER= "$M" build --no-ml-helper
lacks "a build that makes the CPU helper does not name it" 'moqui-ml-helper is older' -- env MOQ_ML_HELPER= "$M" build
printf '#!/bin/sh\n' >"$R/target/release/moqui-ml-helper-cuda"
touch -t 200001010000 "$R/target/release/moqui-ml-helper-cuda"
check "build names an older GPU helper and how to rebuild it" 0 \
    'target/release/moqui-ml-helper-cuda is older than target/release/moqui .*\(./moq build --ml-helper cuda\) or remove it' -- \
    env MOQ_ML_HELPER= "$M" build
check "the older GPU helper is kept" 0 '' -- test -f "$R/target/release/moqui-ml-helper-cuda"
lacks "a dry run names no helper" 'is older than' -- mlh "$M" build
rm -f "$R/target/release/moqui-ml-helper-cuda"
# run, test and the rest build the CPU helper with moqui (not with --nobuild or MOQ_ML_HELPER=0)
check "run builds the ML helper with moqui" 0 'cargo build --profile release -p moqui-ml-helper$' -- mlh "$M" run
check "run --debug builds a debug ML helper" 0 'cargo build --profile dev -p moqui-ml-helper$' -- mlh "$M" run --debug
lacks "run --nobuild builds no ML helper" 'moqui-ml-helper' -- mlh "$M" run --nobuild
lacks "run --lite builds no ML helper" 'moqui-ml-helper' -- mlh "$M" run --lite
lacks "MOQ_ML_HELPER=0 run builds no ML helper" 'moqui-ml-helper' -- env MOQ_ML_HELPER=0 MOQ_DRY_RUN=1 "$M" run
# the desktop bundle's helper: moqui-ml-helper-<triple>, .exe for a Windows triple, the one beside the release moqui
mkdir -p "$FIX/rustc-win"
printf '#!/bin/sh\necho "host: x86_64-pc-windows-msvc"\n' >"$FIX/rustc-win/rustc"
chmod +x "$FIX/rustc-win/rustc"
# moq's own functions, run alone: the scripts sourced as moq sources them, with this fixture as the root
cat >"$FIX/moq-fn.sh" <<'EOF'
ROOT=$1
RUNTIME_DIR=$1/runtime
shift
# what moq itself defines before its parts
set -o pipefail
MOQ_CWD=$(pwd)
MOQ_UNAME=$(uname -s)
eval "$(sed -n -e '/^moq_on_windows() {/,/^}/p' -e '/^is_abs_path() {/,/^}/p' -e '/^abs_path() {/,/^}/p' "$ROOT/moq")"
for part in core build release signing desktop; do . "$ROOT/scripts/moq/$part.sh" || exit 1; done
# a command run with the settings file read, and a password as a build reads it
signing_loaded() { signing_load && "$@"; }
signing_password() { signing_load && signing_read_passwords "$1" && printf '%s\n' "${!1}"; }
"$@"
EOF
check "the desktop bundle stages the ML helper by its triple, .exe on Windows" 0 '' -- \
    env PATH="$FIX/rustc-win:$PATH" bash "$FIX/moq-fn.sh" "$R" stage_desktop_ml_helper "$FIX/desktop-bin"
check "the staged ML helper is the release moqui's" 0 '' -- \
    cmp "$FIX/desktop-bin/moqui-ml-helper-x86_64-pc-windows-msvc.exe" "$R/target/release/moqui-ml-helper"
check "the desktop helper's name on Linux" 0 '^moqui-ml-helper-x86_64-unknown-linux-gnu$' -- \
    bash "$FIX/moq-fn.sh" "$R" desktop_ml_helper_name x86_64-unknown-linux-gnu
check "the desktop helper's name on macOS" 0 '^moqui-ml-helper-aarch64-apple-darwin$' -- \
    bash "$FIX/moq-fn.sh" "$R" desktop_ml_helper_name aarch64-apple-darwin
mv "$R/target/release/moqui-ml-helper" "$FIX/mlh.keep"
check "the desktop bundle refuses a missing ML helper" 1 'no ML helper beside target/release/moqui' -- \
    env PATH="$FIX/rustc-win:$PATH" bash "$FIX/moq-fn.sh" "$R" stage_desktop_ml_helper "$FIX/desktop-bin"
mv "$FIX/mlh.keep" "$R/target/release/moqui-ml-helper"
rm -rf "$FIX/desktop-bin"
# the desktop app's CEF: the newer build of the line patches/download-cef names, one distribution for every tool, and the
# archive's pinned hash whatever its compression
cef_app=$R/crates/moqui-desktop
cef_file=cef_binary_1.0.9+gabc_linux64_minimal.tar.xz
mkdir -p "$cef_app/patches/download-cef/src" "$FIX/cef/1.0.9/cef_linux_x86_64" "$FIX/cef/1.0.3/cef_linux_x86_64"
printf 'const NEWER_BUILDS: &[(&str, &str)] = &[\n    ("1.0.3", "1.0.9"),\n];\n' >"$cef_app/patches/download-cef/src/lib.rs"
printf '[[package]]\nname = "cef"\nversion = "1.5.0+1.0.3"\n' >"$FIX/cef.lock"
printf '[[package]]\nname = "cef"\nversion = "1.6.0+1.1.0"\n' >"$FIX/cef-new.lock"
printf archive >"$FIX/cef/1.0.9/$cef_file"
cat >"$FIX/cef-use.sh" <<'EOF'
ROOT=$1
RUNTIME_DIR=$1/runtime
for part in core build archive desktop; do . "$ROOT/scripts/moq/$part.sh" || exit 1; done
use_cef_distribution "$2" --target x86_64-unknown-linux-gnu
echo "CEF_PATH=$CEF_PATH"
EOF
use_cef() { env CEF_PATH="$FIX/cef" bash "$FIX/cef-use.sh" "$R" "$FIX/cef.lock"; }
check "CEF is the newer build of its line" 0 '^1\.0\.9$' -- bash "$FIX/moq-fn.sh" "$R" cef_version "$FIX/cef.lock"
check "a cef crate that names another build decides" 0 '^1\.1\.0$' -- bash "$FIX/moq-fn.sh" "$R" cef_version "$FIX/cef-new.lock"
check "CEF's directory for an Intel Mac" 0 '^cef_macos_x86_64$' -- bash "$FIX/moq-fn.sh" "$R" cef_target_dir x86_64-apple-darwin
check "CEF's directory for 32-bit Windows" 0 '^cef_windows_x86$' -- bash "$FIX/moq-fn.sh" "$R" cef_target_dir i686-pc-windows-msvc
printf '%s  %s\n' "$( (sha256sum 2>/dev/null || shasum -a 256) <"$FIX/cef/1.0.9/$cef_file" | awk '{print $1}')" "$cef_file" \
    >"$cef_app/cef-archives.sha256"
check "the build's tools get that one distribution" 0 '^CEF_PATH=.*/cef/1\.0\.9/cef_linux_x86_64$' -- use_cef
printf '%064d  %s\n' 0 "$cef_file" >"$cef_app/cef-archives.sha256"
check "a .tar.xz of another hash stops the build" 1 'is not the CEF archive' -- use_cef
rm -rf "$FIX/cef" "$cef_app/patches/download-cef" "$cef_app/cef-archives.sha256"
# the macOS bundle, with a uname and tools of its own: the .app kept beside a dmg, ad hoc signing, Finder asked first
mkdir -p "$FIX/mac-bin" "$FIX/mac-bundle/MR-Moqui.app"
printf '#!/bin/sh\necho Darwin\n' >"$FIX/mac-bin/uname"
printf '#!/bin/sh\necho "osascript: $*" >&2\nexit "${OSASCRIPT_STUB_STATUS:-0}"\n' >"$FIX/mac-bin/osascript"
printf '#!/bin/sh\nexit "${CODESIGN_STUB_STATUS:-0}"\n' >"$FIX/mac-bin/codesign"
chmod +x "$FIX"/mac-bin/*
mac_fn() {
    env -u CI -u APPLE_SIGNING_IDENTITY -u APPLE_CERTIFICATE -u APPLE_CERTIFICATE_PASSWORD PATH="$FIX/mac-bin:$PATH" \
        ${MAC_ENV:+"$MAC_ENV"} bash "$FIX/moq-fn.sh" "$R" "$@"
}
check "a dmg keeps its app on macOS" 0 '^app,dmg$' -- mac_fn desktop_bundles dmg
check "bundles with the app stay as they are" 0 '^dmg,app$' -- mac_fn desktop_bundles dmg,app
check "no bundles named stay none" 0 '^$' -- mac_fn desktop_bundles ''
check "a deb is no macOS bundle" 0 '^deb$' -- mac_fn desktop_bundles deb
# a Flatpak is packed from the .deb's tree, so Tauri is asked for that one, once
check "Tauri makes a deb for a Flatpak" 0 '^deb$' -- mac_fn desktop_tauri_bundles flatpak
check "a deb asked for too is made once" 0 '^deb,appimage$' -- mac_fn desktop_tauri_bundles flatpak,deb,appimage
check "a Flatpak is made on Linux only" 1 'a Flatpak is made on Linux' -- mac_fn need_flatpak_tools
check "the macOS app is signed ad hoc by default" 0 '"signingIdentity":"-"' -- mac_fn desktop_adhoc_config
MAC_ENV=APPLE_SIGNING_IDENTITY=me
lacks "an identity given is the one that signs" 'signingIdentity' -- mac_fn desktop_adhoc_config
MAC_ENV=APPLE_CERTIFICATE=x
check "a certificate needs its password" 1 'needs APPLE_CERTIFICATE_PASSWORD' -- mac_fn desktop_signing_info
MAC_ENV=APPLE_SIGNING_IDENTITY=me
check "a Developer ID signs none of the project's ids" 1 'id org\.moqui\.desktop, and org\.moqui ids are' -- mac_fn desktop_signing_info
MAC_ENV='APPLE_SIGNING_IDENTITY=Apple Development: me'
check "a certificate for development does" 0 'Signing the app' -- mac_fn desktop_signing_info
MAC_ENV=
check "a dmg asks for Finder first" 0 'osascript: .*application "Finder"' -- mac_fn ask_finder_for_dmg dmg
check "the config's bundles have a dmg" 0 'osascript: ' -- mac_fn ask_finder_for_dmg ''
lacks "an app alone needs no Finder" 'osascript' -- mac_fn ask_finder_for_dmg app
MAC_ENV=CI=true
lacks "CI=true asks for no Finder" 'osascript' -- mac_fn ask_finder_for_dmg dmg
MAC_ENV=OSASCRIPT_STUB_STATUS=1
check "no permission for Finder stops the build" 1 'Privacy & Security > Automation' -- mac_fn ask_finder_for_dmg dmg
MAC_ENV=
check "the app's signature is checked" 0 '' -- mac_fn check_desktop_signature "$FIX/mac-bundle"
MAC_ENV=CODESIGN_STUB_STATUS=1
check "a signature that does not verify stops the build" 1 'does not verify' -- mac_fn check_desktop_signature "$FIX/mac-bundle"
MAC_ENV=
check "a build that left no app stops" 1 'no app bundle' -- mac_fn check_desktop_signature "$FIX/mac-bin"
rm -rf "$FIX/mac-bin" "$FIX/mac-bundle"
# the security proof of OWASP MASVS v2.1.0 MASVS-CRYPTO-1 (docs/security/proofs/clients/README.md): an update must be
# signed with its version, so an older release signed with the same key is not served as a newer one (SEC-CLI-98)
updater_fn() {
    env MOQUI_DESKTOP_UPDATER_PUBKEY="$1" MOQUI_DESKTOP_UPDATER_ENDPOINT="$2" TAURI_SIGNING_PRIVATE_KEY="$3" \
        bash "$FIX/moq-fn.sh" "$R" desktop_updater_config
}
check "an update feed takes only updates signed with their version" 0 \
    '^\{"bundle":\{"createUpdaterArtifacts":true\},"plugins":\{"updater":\{"pubkey":"cHVi","endpoints":\["https://updates\.example\.com/a\.json"\],"requireSignedVersion":true\}\}\}$' -- \
    updater_fn cHVi https://updates.example.com/a.json key
check "an update feed is https" 1 'is not an https:// URL' -- updater_fn cHVi http://updates.example.com/a.json key
check "an update feed needs its public key" 1 'set both MOQUI_DESKTOP_UPDATER_PUBKEY' -- updater_fn '' https://updates.example.com/a.json key
check "an update feed needs the signing key" 1 'need TAURI_SIGNING_PRIVATE_KEY' -- updater_fn cHVi https://updates.example.com/a.json ''
# the app asks the feed once its release check finds a newer version, which an app of someone's own has to be told where
own_updater() {
    env MOQUI_DESKTOP_APP_ID=org.example.biziwork MOQUI_DESKTOP_UPDATER_PUBKEY=cHVi TAURI_SIGNING_PRIVATE_KEY=key \
        MOQUI_DESKTOP_UPDATER_ENDPOINT=https://updates.example.com/a.json "$@" bash "$FIX/moq-fn.sh" "$R" desktop_updater_config
}
check "an update feed of someone's own needs their releases" 1 'updates need MOQUI_RELEASE_REPO' -- own_updater A=b
check "which an empty one does not name" 1 'updates need MOQUI_RELEASE_REPO' -- own_updater MOQUI_RELEASE_REPO=
check "and with them it is theirs" 0 '"pubkey":"cHVi"' -- own_updater MOQUI_RELEASE_REPO=https://git.example.org/biziwork.git

# ========== signing: the settings file, the development key and the project's ids (docs/Signed-Builds.md) ==========

signing_home=$FIX/signing-home
mkdir -p "$signing_home"
# ./moq "$@" of someone whose home has the settings file, and a function of moq's with that file read
signer() { env -u MOQUI_SIGNING_CONF -u XDG_CONFIG_HOME HOME="$signing_home" "$@"; }
signer_fn() { signer bash "$FIX/moq-fn.sh" "$R" signing_loaded "$@"; }
signing_conf=$signing_home/.config/moqui/signing.conf
signing_settings() {
    mkdir -p "$(dirname "$signing_conf")"
    printf '%s\n' "$@" >"$signing_conf"
    chmod 600 "$signing_conf"
}
check "with no settings a build is a development build" 0 'Android .*: a development signature' -- signer "$M" signing
check "and its app says so" 0 'id org\.moqui\.mobile, named "MR Moqui Dev"' -- signer "$M" signing
check "signing init --android-key wants to know who signs" 1 'needs --maker' -- signer "$M" signing init --android-key
check "signing init takes no id of the project's" 1 'is the MR Moqui project.s' -- signer "$M" signing init --id org.moqui.mine
check "nor one the desktop app cannot have" 1 'three or more parts' -- signer "$M" signing init --id example.app
check "a dry run writes nothing" 0 'Would write' -- dry signer "$M" signing init --id org.example.biziwork
check "signing init writes the settings" 0 'Wrote .*signing\.conf' -- \
    signer "$M" signing init --maker 'Example Co' --id org.example.biziwork --name Biziwork
check "which others cannot read" 0 '^-rw-------' -- ls -l "$signing_conf"
check "and which are not written over" 1 'is there already' -- signer "$M" signing init --maker Other
check "the settings name the app" 0 'id org\.example\.biziwork, named "Biziwork"' -- signer "$M" signing
check "and its address for a server" 0 'org\.example\.biziwork:/sso' -- signer "$M" signing
check "and its release's files" 0 'release-archives\): biziwork-<version>' -- signer "$M" signing
check "a name with no letter of a file name's gives them none" 0 '^#MOQUI_RELEASE_NAME=yourapp$' -- \
    bash "$FIX/moq-fn.sh" "$R" signing_conf_template 'Example Co' org.example.app '应用'
check "one with spaces has dashes" 0 '^MOQUI_RELEASE_NAME=bizi-work-2$' -- \
    bash "$FIX/moq-fn.sh" "$R" signing_conf_template 'Example Co' org.example.app ' Bizi Work (2)'
check "the environment wins" 0 'id org\.example\.other, named' -- signer env MOQUI_ANDROID_APP_ID=org.example.other "$M" signing
check "MOQUI_SIGNING_CONF=none reads none" 0 'id org\.moqui\.desktop' -- signer env MOQUI_SIGNING_CONF=none "$M" signing
check "a settings file named must be there" 1 'is not a file' -- signer env MOQUI_SIGNING_CONF="$FIX/none.conf" "$M" signing
# read as text: quotes, spaces, a path in the home, and nothing of it is run
signing_settings '# a comment' '' "MOQUI_SIGNING_MAKER = \"Example \$(touch $FIX/ran) Co\"" \
    'MOQUI_ANDROID_KEYSTORE_PASSWORD=a=b #c' 'MOQUI_ANDROID_KEYSTORE=~/key.p12'
check "a value is taken as it stands" 1 'Made by: Example \$\(touch .*\) Co$' -- signer "$M" signing
check "and never run" 1 '' -- test -e "$FIX/ran"
check "with its = and #" 0 '^a=b #c$' -- signer_fn printenv MOQUI_ANDROID_KEYSTORE_PASSWORD
check "a path may start in the home" 0 "^$signing_home/key\\.p12\$" -- signer_fn printenv MOQUI_ANDROID_KEYSTORE
chmod 644 "$signing_conf"
case $(uname -s) in
    MINGW* | MSYS* | CYGWIN*) ;;
    *) check "a password others can read is refused" 1 'others on this machine can read it: chmod 600' -- signer "$M" signing ;;
esac
signing_settings 'APPLE_CERTIFICATE=cHVi' 'MOQUI_DESKTOP_APP_ID=org.example.biziwork' 'MOQUI_DESKTOP_APP_NAME=Biziwork'
chmod 600 "$signing_conf"
check "signing says when a certificate has no password" 1 '! APPLE_CERTIFICATE needs APPLE_CERTIFICATE_PASSWORD' -- signer "$M" signing
signing_settings 'MOQUI_ANDROID_KEYSTORE='
check "a keystore's empty line is not added to" 1 'names a keystore already' -- signer "$M" signing init --android-key
signing_settings 'MOQUI_ANDROID_APP_ID=org.example.biziwork'
check "a key for a settings file wants its maker there" 1 'set MOQUI_SIGNING_MAKER in' -- signer "$M" signing init --android-key
signing_settings 'MOQUI_ANDROID_APP_IDD=org.example.biziwork'
check "a mistyped setting is refused" 1 'line 1: no setting MOQUI_ANDROID_APP_IDD' -- signer "$M" signing
signing_settings 'aSecret=='
lacks "a line that is no setting is not shown" 'aSecret' -- signer "$M" signing
signing_settings 'MOQUI_RELEASE_SIGNERS=release-signers'
check "a file is an absolute path" 1 'give its absolute path' -- signer "$M" signing
printf 'from-file\n' >"$FIX/android.password"
chmod 600 "$FIX/android.password"
signing_settings "MOQUI_ANDROID_KEYSTORE_PASSWORD_FILE=$FIX/android.password"
check "a password may be in a file of its own" 0 '^from-file$' -- \
    signer bash "$FIX/moq-fn.sh" "$R" signing_password MOQUI_ANDROID_KEYSTORE_PASSWORD
check "one in the environment wins over it" 0 '^mine$' -- \
    signer env MOQUI_ANDROID_KEYSTORE_PASSWORD=mine bash "$FIX/moq-fn.sh" "$R" signing_password MOQUI_ANDROID_KEYSTORE_PASSWORD
# the gate: a production key signs none of the project's ids, and a name like the project's is warned of
: >"$FIX/some.p12"
android_info() {
    signer env "$@" bash "$FIX/moq-fn.sh" "$R" android_signing_info MOQUI_ANDROID_APP_ID MOQUI_ANDROID_APP_LABEL
}
android_key="MOQUI_ANDROID_KEYSTORE=$FIX/some.p12 MOQUI_ANDROID_KEYSTORE_PASSWORD=p MOQUI_ANDROID_KEY_ALIAS=a"
rm -f "$signing_conf"
check "a production key does not sign the project's default id" 1 'under the id org\.moqui\.mobile' -- android_info $android_key
check "nor another of its ids, however written" 1 'under the id Org\.Moqui\.shop' -- \
    android_info $android_key MOQUI_ANDROID_APP_ID=Org.Moqui.shop
check "it signs the maker's own" 0 'Signing the release build with the key a of' -- \
    android_info $android_key MOQUI_ANDROID_APP_ID=org.example.biziwork MOQUI_ANDROID_APP_LABEL=Biziwork
lacks "without a word about its name" 'named' -- \
    android_info $android_key MOQUI_ANDROID_APP_ID=org.example.biziwork MOQUI_ANDROID_APP_LABEL=Biziwork
check "a name like the project's is warned of" 0 'named "MR-Moqui Shop" and gets your signature' -- \
    android_info $android_key MOQUI_ANDROID_APP_ID=org.example.biziwork 'MOQUI_ANDROID_APP_LABEL=MR-Moqui Shop'
check "a production key needs its password" 1 'needs MOQUI_ANDROID_KEYSTORE_PASSWORD' -- \
    android_info MOQUI_ANDROID_KEYSTORE="$FIX/some.p12" MOQUI_ANDROID_APP_ID=org.example.biziwork
check "MOQUI_ANDROID_KEYSTORE=none leaves the build unsigned" 0 'is not signed' -- android_info MOQUI_ANDROID_KEYSTORE=none
if have keytool && keytool -help >/dev/null 2>&1; then
    check "a build with no key gets this machine's development key" 0 'with the development key' -- android_info A=b
    check "whose certificate says what it is" 0 'CN=Development build from MR Moqui source \(not a production signature\)' -- \
        keytool -J-Duser.language=en -list -v -keystore "$signing_home/.config/moqui/android-development.p12" -storepass development
    check "and which is made once" 0 '^0$' -- sh -c \
        "cp '$signing_home/.config/moqui/android-development.p12' '$FIX/dev.p12'; env -u XDG_CONFIG_HOME HOME='$signing_home' MOQUI_SIGNING_CONF=none bash '$FIX/moq-fn.sh' '$R' android_signing_info A B >/dev/null; cmp '$FIX/dev.p12' '$signing_home/.config/moqui/android-development.p12'; echo \$?"
    # a test release's own key, kept from one to the next: its certificate says that it is no release key
    keytool -genkeypair -keystore "$FIX/test-release.p12" -storetype PKCS12 -storepass testing -alias test -keyalg RSA \
        -keysize 2048 -validity 30 -dname 'CN=Example TEST ONLY - not a release key, OU=Test releases' >/dev/null 2>&1
    test_key="MOQUI_ANDROID_KEYSTORE=$FIX/test-release.p12 MOQUI_ANDROID_KEY_ALIAS=test MOQUI_ANDROID_KEYSTORE_PASSWORD=testing"
    check "a test key signs the project's ids" 0 'not for production' -- \
        android_info $test_key MOQUI_ANDROID_APP_ID=org.moqui.mobile.rc
    check "with that key and no other" 0 'Signing the release build with the key test of .*test-release\.p12' -- \
        android_info $test_key MOQUI_ANDROID_APP_ID=org.moqui.mobile.rc
    check "signing calls it a development signature" 0 'Android .*: a development signature' -- signer env $test_key "$M" signing
    check "and shows its certificate" 0 'CN=Example TEST ONLY - not a release key' -- signer env $test_key "$M" signing
    check "its app is labelled as one" 0 'named "MR Moqui Dev"' -- signer env $test_key "$M" signing
    check "a test key whose password is wrong gets no such leave" 1 'would get a production signature' -- \
        android_info $test_key MOQUI_ANDROID_KEYSTORE_PASSWORD=wrong1 MOQUI_ANDROID_APP_ID=org.moqui.mobile.rc
    rm -f "$FIX/test-release.p12"
    # the maker is read as a build reads it: quotes, spaces and a Windows line end are no part of the name
    printf 'MOQUI_SIGNING_MAKER = "Ex Co"\r\n' >"$signing_conf" && chmod 600 "$signing_conf"
    check "a key added to a settings file" 0 'Keep a copy of both' -- signer "$M" signing init --android-key
    check "has the maker's name as it is" 0 'CN=Ex Co$' -- \
        signer env MOQUI_ANDROID_APP_ID=org.example.biziwork MOQUI_ANDROID_APP_LABEL=Biziwork "$M" signing
    rm -f "$signing_home"/.config/moqui/android-production.* "$signing_conf"
    check "signing init makes a production key" 0 'Keep a copy of both' -- \
        signer "$M" signing init --maker 'Example, Co' --id org.example.biziwork --name Biziwork --android-key
    check "in the maker's name" 0 'CN="Example, Co"' -- signer "$M" signing
    check "and the apps are signed with it" 0 'Android .*: signed with your production key' -- signer "$M" signing
    check "a second is refused" 1 'names a keystore already' -- signer "$M" signing init --android-key
    check "signing says when a build would stop" 1 '! The Android app would get a production signature under the id org\.moqui\.mobile' -- \
        signer env MOQUI_ANDROID_APP_ID=org.moqui.mobile "$M" signing
else
    skipped="$skipped signing-keytool"
fi
# the desktop app's own id and name: Tauri's config, and the Flatpak's files
check "the project's desktop app needs no config" 0 '^$' -- bash "$FIX/moq-fn.sh" "$R" desktop_identity_config
desktop_own() {
    env MOQUI_DESKTOP_APP_ID=org.example.biziwork 'MOQUI_DESKTOP_APP_NAME=Bizi Work' 'MOQUI_SIGNING_MAKER=Smith & "Co"' \
        bash "$FIX/moq-fn.sh" "$R" "$@"
}
check "one of someone's own has its id, name and link scheme" 0 \
    '^\{"productName":"Bizi Work","identifier":"org\.example\.biziwork","bundle":\{"shortDescription":"Bizi Work on this computer","publisher":"Smith & \\"Co\\""\},"plugins":\{"deep-link":\{"desktop":\{"schemes":\["mailto","tel","sip","org\.example\.biziwork"\]\}\}\}\}$' -- \
    desktop_own desktop_identity_config
for bad in example.app Org.example.app org.example.my-app org.example.1app org..app; do
    check "the desktop app's id is not $bad" 1 'is not an id for the desktop app' -- \
        env MOQUI_DESKTOP_APP_ID=$bad bash "$FIX/moq-fn.sh" "$R" desktop_identity_check
done
check "nor its name a path" 1 'may have letters' -- env MOQUI_DESKTOP_APP_NAME=a/b bash "$FIX/moq-fn.sh" "$R" desktop_identity_check
mkdir -p "$R/crates/moqui-desktop/linux"
cp -R "$SRC/crates/moqui-desktop/linux/flatpak" "$R/crates/moqui-desktop/linux/"
check "the Flatpak's entry has the name" 0 '^Name=Bizi Work$' -- desktop_own desktop_flatpak_file org.moqui.desktop.desktop
check "its metadata says who made it, and that the project did not" 0 \
    'Built by Smith &amp; "Co" from MR Moqui, which is open source\. It is not a release' -- \
    desktop_own desktop_flatpak_file org.moqui.desktop.metainfo.xml
for file in desktop yml metainfo.xml; do
    lacks "no id, page or issue list of the project's in the Flatpak's $file" 'org\.moqui|github\.com/moqui|www\.moqui\.org' -- \
        desktop_own desktop_flatpak_file "org.moqui.desktop.$file"
done
check "a test release's Flatpak has its own id" 0 '<id>org\.moqui\.desktop\.rc<' -- \
    env MOQUI_DESKTOP_APP_ID=org.moqui.desktop.rc bash "$FIX/moq-fn.sh" "$R" desktop_flatpak_file org.moqui.desktop.metainfo.xml
check "a Flatpak of someone's own is not named for the project" 0 '^org\.example\.biziwork-1\.0-linux-' -- desktop_own desktop_flatpak_name 1.0
check "but for their release, when that has a name" 0 '^biziwork-desktop-1\.0-linux-' -- \
    env MOQUI_RELEASE_NAME=biziwork MOQUI_DESKTOP_APP_ID=org.example.biziwork bash "$FIX/moq-fn.sh" "$R" desktop_flatpak_name 1.0
check "the project's has the project's" 0 '^mr-moqui-desktop-1\.0-linux-' -- bash "$FIX/moq-fn.sh" "$R" desktop_flatpak_name 1.0
check "the project's Flatpak says it is a development build" 0 'This is a development build' -- \
    bash "$FIX/moq-fn.sh" "$R" desktop_flatpak_file org.moqui.desktop.metainfo.xml
rm -rf "$R/crates/moqui-desktop/linux" "$signing_home" "$FIX/some.p12" "$FIX/dev.p12" "$FIX/android.password"

check "run --enterprise" 0 'target/enterprise/moqui$' -- dry "$M" run --enterprise
check "build --embed" 0 'features maximal\\?,devtools\\?,embed-production -p moqui$' -- dry "$M" build --embed production
check "build --embed=all with the programs" 0 'features lite\\?,embed-all\\?,embed-opensearch\\?,embed-chromium -p moqui$' -- \
    dry env MOQUI_OPENSEARCH_ARCHIVE=/x MOQUI_CHROMIUM_ARCHIVE=/y "$M" build --lite --embed=all --embed-opensearch --embed-chromium
check "build --embed framework adds no feature" 0 'features enterprise -p moqui$' -- dry "$M" build --enterprise --embed framework
check "build --embed needs a known level" 1 'takes framework, production or all' -- dry "$M" build --embed most
check "build two embed levels" 1 'ask for two levels' -- dry "$M" build --embed all --embed production
check "run --embed" 0 'embed-production -p moqui$' -- dry "$M" run --embed production
if [ "$(uname -s)" = Darwin ]; then
    check "build --embed-opensearch explains the missing macOS archive" 1 'OpenSearch publishes no macOS tarball' -- \
        env CARGO_NET_OFFLINE=false MOQUI_EMBED_CACHE="$FIX/embed-cache" MOQ_DRY_RUN=1 "$M" build --embed-opensearch
else
    check "build --embed-opensearch gets the archive first" 0 'opensearch-3\.[0-9.]*-.*\.tar\.gz' -- \
        env CARGO_NET_OFFLINE=false MOQUI_EMBED_CACHE="$FIX/embed-cache" MOQ_DRY_RUN=1 "$M" build --embed-opensearch
fi
check "offline build names the missing OpenSearch archive" 1 'offline build needs the OpenSearch archive' -- \
    env MOQUI_EMBED_CACHE="$FIX/embed-cache" MOQ_DRY_RUN=1 "$M" build --offline --embed-opensearch
check "complete build --embed" 0 '^production$' -- "$M" __complete 3 build --embed p
rm -f "$R/cargo.log"
check "run --debug builds first" 0 '' -- "$M" run --debug
check "cargo saw the debug build" 0 'cargo: build --profile dev --no-default-features --features maximal,devtools -p moqui$' -- cat "$R/cargo.log"
check "debug binary exists now" 0 '' -- test -x "$R/target/debug/moqui"
rm -f "$R/cargo.log"
check "run builds first with the binary there" 0 '' -- "$M" run
check "cargo saw the default build" 0 'cargo: build --profile release --no-default-features --features maximal,devtools -p moqui$' -- cat "$R/cargo.log"
rm -f "$R/cargo.log"
check "run --nobuild with the binary there does not build" 0 '' -- "$M" run --nobuild
check "no cargo call" 1 '' -- test -f "$R/cargo.log"
check "--nobuild says which binary it uses" 0 'using target/release/moqui' -- "$M" run --nobuild
# Bash 3.2 compares whole seconds for -nt. Give the mock binaries distinct mtimes.
touch -t 202001010000 "$R/target/release/moqui"
touch -t 202001010001 "$R/target/debug/moqui"
check "--nobuild with no package takes the newer debug binary" 0 'using target/debug/moqui' -- "$M" run --nobuild
check "--release takes the release binary whatever is newer" 0 'using target/release/moqui' -- "$M" run --nobuild --release
mkdir -p "$R/crates/stale-check/src"
touch "$R/crates/stale-check/src/lib.rs"
check "--nobuild warns of a source newer than the binary" 0 'older than crates/stale-check/src/lib.rs' -- "$M" run --nobuild
rm -rf "$R/crates/stale-check"
touch "$R/target/release/moqui"
check "run --build is gone" 1 'unknown option --build' -- "$M" run --build
rm -f "$R/target/release/moqui" "$R/target/debug/moqui" "$R/cargo.log"
check "--nobuild still builds a missing binary" 0 'is not built, building it' -- "$M" run --nobuild
check "cargo saw the missing build" 0 'cargo: build --profile release --no-default-features --features maximal,devtools -p moqui$' -- cat "$R/cargo.log"
rm -f "$R/target/release/moqui" "$R/cargo.log"
check "dry run shows the build" 0 'cargo build --profile release --no-default-features --features maximal\\?,devtools -p moqui' -- dry "$M" load
check "dry run does not call cargo" 1 '' -- test -f "$R/cargo.log"
check "failed build" 1 'cargo build failed' -- env CARGO_STUB_FAIL=1 "$M" load
"$R/bin/cargo" build --profile release -p moqui
rm -f "$R/cargo.log"

# The vault's browser module, built on demand by scripts/vault-wasm.sh: a stub that records its call in cargo.log, so
# its order against cargo shows, and fails when VAULT_STUB_FAIL is set. Without the script (the fixture above) nothing.
cat >"$R/scripts/vault-wasm.sh" <<'EOF2'
#!/bin/sh
echo "vault-wasm: $*" >>"$(dirname "$0")/../cargo.log"
[ -z "${VAULT_STUB_FAIL:-}" ] || { echo "vault-wasm.sh: no target" >&2; exit 1; }
EOF2
check "build makes the vault module before cargo" 0 '' -- "$M" build --debug
check "the vault module first, then cargo" 0 '^vault-wasm: --quiet cargo: build --profile dev ' -- \
    sh -c "paste -sd' ' '$R/cargo.log'"
check "dry build shows the vault module" 0 'vault-wasm\.sh --quiet' -- dry "$M" build --embed production
check "build stops when the vault module does not build" 1 "could not build the vault's browser module" -- \
    env VAULT_STUB_FAIL=1 "$M" build --debug
rm -f "$R/cargo.log"
check "run --nobuild warns when the vault module does not build" 0 "could not build the vault's browser module" -- \
    env VAULT_STUB_FAIL=1 "$M" run --nobuild
check "run --nobuild makes the vault module" 0 '^vault-wasm: --quiet$' -- cat "$R/cargo.log"
check "test-framework makes the vault module once" 0 '^1$' -- \
    sh -c "MOQ_DRY_RUN=1 '$M' test-framework 2>&1 | grep -c 'vault-wasm\.sh'"
check "archive stops when the vault module does not build" 1 "could not build the vault's browser module" -- \
    sh -c "cd '$FIX' && VAULT_STUB_FAIL=1 '$M' archive --binary --nobuild '$FIX/vault-archive.gz'"
check "no archive without the vault module" 1 '' -- test -e "$FIX/vault-archive.gz"
rm -f "$R/scripts/vault-wasm.sh" "$R/cargo.log"

# sccache as the rustc wrapper, opt-in with MOQ_SCCACHE=1: a stub sccache on the PATH, a cargo home of its own, and
# no wrapper from the caller.
mkdir -p "$FIX/sccache-bin" "$FIX/cargo-home"
printf '#!/bin/sh\nexec "$@"\n' >"$FIX/sccache-bin/sccache"
chmod +x "$FIX/sccache-bin/sccache"
nowrap() {
    env -u RUSTC_WRAPPER -u CARGO_BUILD_RUSTC_WRAPPER -u MOQ_SCCACHE CARGO_HOME="$FIX/cargo-home" "$@"
}
withsc() {
    nowrap PATH="$FIX/sccache-bin:$PATH" "$@"
}
lacks "sccache is off by default" 'RUSTC_WRAPPER|sccache' -- withsc MOQ_DRY_RUN=1 "$M" build
lacks "MOQ_SCCACHE=0 is off" 'RUSTC_WRAPPER|sccache' -- withsc MOQ_SCCACHE=0 MOQ_DRY_RUN=1 "$M" build
rm -f "$R/wrapper.log"
check "build without MOQ_SCCACHE" 0 '' -- withsc "$M" build --debug
check "cargo saw no wrapper" 0 '^wrapper: unset$' -- cat "$R/wrapper.log"
check "MOQ_SCCACHE=1 makes sccache the wrapper" 0 "export RUSTC_WRAPPER=$FIX/sccache-bin/sccache" -- \
    withsc MOQ_SCCACHE=1 MOQ_DRY_RUN=1 "$M" build
rm -f "$R/wrapper.log"
check "build with MOQ_SCCACHE=1" 0 '' -- withsc MOQ_SCCACHE=1 "$M" build --debug
check "cargo saw sccache" 0 "^wrapper: $FIX/sccache-bin/sccache$" -- cat "$R/wrapper.log"
lacks "RUSTC_WRAPPER kept" 'export RUSTC_WRAPPER' -- withsc MOQ_SCCACHE=1 RUSTC_WRAPPER=other MOQ_DRY_RUN=1 "$M" build
lacks "empty RUSTC_WRAPPER kept" 'export RUSTC_WRAPPER' -- withsc MOQ_SCCACHE=1 RUSTC_WRAPPER= MOQ_DRY_RUN=1 "$M" build
lacks "CARGO_BUILD_RUSTC_WRAPPER kept" 'export RUSTC_WRAPPER' -- \
    withsc MOQ_SCCACHE=1 CARGO_BUILD_RUSTC_WRAPPER=other MOQ_DRY_RUN=1 "$M" build
mkdir -p "$FIX/cargo-home-wrapped"
printf '[build]\nrustc-wrapper = "other"\n' >"$FIX/cargo-home-wrapped/config.toml"
lacks "rustc-wrapper in the cargo config kept" 'export RUSTC_WRAPPER' -- \
    withsc MOQ_SCCACHE=1 CARGO_HOME="$FIX/cargo-home-wrapped" MOQ_DRY_RUN=1 "$M" build
if have sccache; then
    skipped="$skipped sccache-missing"
else
    rm -f "$R/wrapper.log"
    check "MOQ_SCCACHE=1, no sccache: the build goes on with a warning" 0 'cargo binstall sccache' -- \
        nowrap MOQ_SCCACHE=1 "$M" build --debug
    check "MOQ_SCCACHE=1, no sccache: no wrapper" 0 '^wrapper: unset$' -- cat "$R/wrapper.log"
    lacks "no sccache, not asked for: no warning" 'sccache' -- nowrap "$M" build --debug
    lacks "no sccache, a wrapper set: no warning" 'sccache' -- nowrap MOQ_SCCACHE=1 RUSTC_WRAPPER=other "$M" build --debug
fi
rm -f "$R/cargo.log" "$R/wrapper.log"
# An add-on component crate builds through the generated crate, a workspace of its own, which takes the repository's
# crate patches (cargo reads them only from the root of the workspace it builds; plans/archive/Security-Review.md SEC-CLI-126).
mkdir -p "$R/runtime/components/addon/crate-x" "$R/patches/crate-p"
printf '<component name="crate-x"/>\n' >"$R/runtime/components/addon/crate-x/component.xml"
printf '[package]\nname = "crate-x"\n' >"$R/runtime/components/addon/crate-x/Cargo.toml"
printf '[workspace]\n\n[patch.crates-io]\n# a patched crate\ncrate-p = { path = "patches/crate-p" }\n\n[profile.release]\nlto = true\n' \
    >"$R/Cargo.toml"
: >"$R/Cargo.lock"
check "single build refuses to omit a Rust component" 1 'generated application crate' -- dry "$M" test-framework --single-build
lacks "a native component selects the package build by default" 'CARGO_PROFILE_TEST_OPT_LEVEL' -- dry "$M" test-framework
cp "$SRC/deny.toml" "$R/deny.toml"
check "build links an add-on component crate" 0 'Linking component crate crate-x' -- "$M" build --debug
# On Windows the path in that Cargo.toml is a forward-slash drive path (D:/...), which cargo.exe can open. A Git Bash
# /d/... path is not: cargo.exe looks for D:\d\... and does not find the crate. A backslash in a TOML basic string is
# an escape. Linux and macOS keep the path the shell already uses.
patch_root=$R
case $(uname -s) in
    MINGW*|MSYS*|CYGWIN*) patch_root=$(cygpath -m "$R") ;;
esac
check "the generated crate takes the repository's patches" 0 "^crate-p = \\{ path = \"$patch_root/patches/crate-p\" \\}\$" -- \
    cat "$R/target/moqui-app/Cargo.toml"
check "the generated crate's component path is one cargo can open" 0 \
    "^crate-x = \\{ path = \"$patch_root/runtime/components/addon/crate-x\" \\}\$" -- \
    cat "$R/target/moqui-app/Cargo.toml"
case $(uname -s) in
    MINGW*|MSYS*|CYGWIN*)
        if [ ! -f "$R/target/moqui-app/Cargo.toml" ]; then
            bad "generated Cargo.toml is missing"
        elif grep -Eq 'path = "/[A-Za-z]/' "$R/target/moqui-app/Cargo.toml"; then
            bad "generated Cargo.toml has an MSYS drive path" "$(grep 'path =' "$R/target/moqui-app/Cargo.toml")"
        elif grep -Eq 'path = "[^"]*\\' "$R/target/moqui-app/Cargo.toml"; then
            bad "generated Cargo.toml has a backslash in a path" "$(grep 'path =' "$R/target/moqui-app/Cargo.toml")"
        else
            ok
        fi
        ;;
esac
# what the component crates bring in comes from crates.io or a repository that deny.toml names (ASVS 15.2.4)
lock_from() {
    printf '[[package]]\nname = "serde"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n\n'
    printf '[[package]]\nname = "crate-x"\nversion = "0.1.0"\n\n[[package]]\nname = "its-dependency"\nsource = "%s"\n' "$1"
}
for from in 'git+https://github.com/moqui/candle?rev=abc#abc' 'registry+https://github.com/rust-lang/crates.io-index'; do
    lock_from "$from" >"$R/target/moqui-app/Cargo.lock"
    check "a build takes a component's crate from $from" 0 '' -- "$M" build --debug
done
for from in 'git+https://github.com/moqui/candle-2?rev=abc#abc' 'git+https://git.example.com/moqui/candle#abc' \
    'registry+https://crates.example.com/index' 'sparse+https://crates.example.com/index/'; do
    lock_from "$from" >"$R/target/moqui-app/Cargo.lock"
    rm -f "$R/cargo.log"
    check "a build refuses a component's crate from $from" 1 "its-dependency from " -- "$M" build --debug
    lacks "and builds nothing" ' build ' -- cat "$R/cargo.log"
done
rm -f "$R/deny.toml"
lacks "the generated crate takes no other table of the repository's" '^lto = true' -- cat "$R/target/moqui-app/Cargo.toml"
rm -rf "$R/runtime/components/addon/crate-x" "$R/patches" "$R/Cargo.toml" "$R/Cargo.lock" "$R/target/moqui-app" "$R/cargo.log"
check "release flag is gone" 1 'unknown option -r' -- "$M" run -r
check "load default all" 0 'moqui load types=all$' -- dry "$M" load
check "load types" 0 'load types=seed\\?,demo components=x$' -- dry "$M" load seed demo components=x
check "load types twice" 1 'not both' -- dry "$M" load seed types=demo
echo '<entity-facade-xml type="seed">' >"$FIX/data.xml"
check "load location from other cwd" 0 "location=$FIX/data.xml" -- sh -c "cd '$FIX' && MOQ_DRY_RUN=1 '$M' load -l data.xml"
check "load location default types" 0 'types=all location=' -- sh -c "cd '$FIX' && MOQ_DRY_RUN=1 '$M' load -l data.xml"
check "load location missing" 1 'data file nope.xml not found' -- dry "$M" load -l nope.xml
# autodoc: the caller's directory is the base, as moq runs the binary from the root.
check "autodoc default out" 0 "moqui autodoc --out $FIX/autodoc$" -- sh -c "cd '$FIX' && MOQ_DRY_RUN=1 '$M' autodoc"
check "autodoc relative out" 0 "autodoc --out $FIX/docs$" -- sh -c "cd '$FIX' && MOQ_DRY_RUN=1 '$M' autodoc --out docs"
check "autodoc out=" 0 "autodoc --out $FIX/docs$" -- sh -c "cd '$FIX' && MOQ_DRY_RUN=1 '$M' autodoc --out=docs"
check "autodoc absolute out" 0 'autodoc --out /x/docs$' -- dry "$M" autodoc --out /x/docs
check "autodoc paths and pass-through" 0 \
    "autodoc --templates $FIX/t --project $FIX/p --kinds entity --clean --out $FIX/autodoc$" \
    -- sh -c "cd '$FIX' && MOQ_DRY_RUN=1 '$M' autodoc --templates t --project=p --kinds entity --clean"
check "autodoc out needs a value" 1 '--out needs a directory' -- dry "$M" autodoc --out
check "load-production default" 0 'moqui load$' -- dry "$M" load-production --debug
check "load-production conf" 0 'MOQUI_CONF=.*MoquiProductionConf.xml' -- dry "$M" load-production --debug seed

# A real (stub) run: env and arguments reach the binary.
rm -f "$CALLS"
"$M" run -c conf/MoquiProductionConf.xml types --out x >/dev/null 2>&1
check "stub saw run" 0 "stub: types --out x conf=$R/runtime/conf/MoquiProductionConf.xml" -- cat "$CALLS"

# ========== completion ==========

check "complete task prefix" 0 'reload-save' -- "$M" __complete 1 r
check "complete task segments" 0 '^run-production$' -- "$M" __complete 1 r-p
lacks "complete task segments only" '^run$' -- "$M" __complete 1 r-p
check "complete conf" 0 '^conf/MoquiProductionConf.xml$' -- "$M" __complete 3 run -c ''
check "complete conf filtered" 0 '^conf/MoquiDevConf.xml$' -- "$M" __complete 3 run -c conf/MoquiD
check "complete conf falls back to files" 0 '^@files' -- "$M" __complete 3 run -c x/y
check "complete location" 0 '^@files' -- "$M" __complete 3 load -l ''
check "complete load types" 0 '^seed-initial$' -- "$M" __complete 2 load se
check "complete load demo" 0 '^demo$' -- "$M" __complete 2 load d
check "complete run binary commands" 0 '^lint$' -- "$M" __complete 2 run ''
check "complete run options" 0 '^--debug$' -- "$M" __complete 2 run --d
check "complete -D property" 0 '^moqui_conf__entity_facade__datasource__TRANSACTIONAL__database_conf_name=$' -- "$M" __complete 3 run -D moqui_conf__ent
check "complete alias task" 0 '^seed$' -- "$M" __complete 2 lP se

# ========== agent harness setups ==========

mkdir -p "$R/.agents/skills/sk1"
printf -- '---\nname: sk1\ndescription: x\n---\n' >"$R/.agents/skills/sk1/SKILL.md"
check "complete harness task" 0 '^claude-code$' -- "$M" __complete 1 claude-c
check "help heading" 0 '^moq: MR Moqui tasks$' -- "$M" help
check "task list has the harnesses on one line" 0 'agent harnesses +claude-code, claude-desktop, codex-cli, codex-desktop' -- "$M" help
for harness in codex-cli codex-desktop; do
    check "$harness explains project discovery" 0 'AGENTS\.md.*\.agents/skills' -- "$M" "$harness"
    check "$harness rejects arguments" 1 "$harness takes no arguments" -- "$M" "$harness" extra
done
check "claude-code links a skill" 0 'claude/skills/sk1 -> ../../.agents/skills/sk1' -- "$M" claude-code
check "claude-code made the link" 0 '^../../.agents/skills/sk1$' -- readlink "$R/.claude/skills/sk1"
ln -s ../../.agents/skills/gone "$R/.claude/skills/gone"
check "claude-code removes a link to a gone skill" 0 'removed .claude/skills/gone' -- "$M" claude-code
check "complete help" 0 '^git-status$' -- "$M" __complete 2 help git-s
check "complete autodoc kinds" 0 '^entity$' -- "$M" __complete 3 autodoc --kinds ''
check "complete autodoc options" 0 '^--components$' -- "$M" __complete 2 autodoc --c
check "complete autodoc out" 0 '^@dirs$' -- "$M" __complete 3 autodoc --out ''

# The bash wrapper, driven as readline would.
out=$(cd "$R" && bash -c '
    eval "$(./moq completion bash)"
    COMP_WORDS=(./moq r-p); COMP_CWORD=1; _moq_complete; printf "%s\n" "${COMPREPLY[@]}"
    COMP_WORDS=(./moq load se); COMP_CWORD=2; _moq_complete; printf "%s\n" "${COMPREPLY[@]}"
    COMP_WORDS=(./moq run -c ""); COMP_CWORD=3; _moq_complete; printf "%s\n" "${COMPREPLY[@]}"
    complete -p moq' 2>&1)
for want in '^run-production$' '^seed-initial$' '^conf/MoquiDevConf.xml$' 'complete -F _moq_complete moq'; do
    if printf '%s\n' "$out" | grep -Eq -- "$want"; then ok; else bad "bash completion wrapper: /$want/" "$out"; fi
done
check "zsh script" 0 'compdef _moq_complete moq' -- "$M" completion zsh
check "completion install dry run" 0 "append $FIX/home/.bashrc" -- env HOME="$FIX/home" MOQ_DRY_RUN=1 "$M" completion bash --install
mkdir -p "$FIX/home"
env HOME="$FIX/home" "$M" completion bash --install >/dev/null
env HOME="$FIX/home" "$M" completion bash --install >/dev/null
check "completion install once" 0 '^1$' -- grep -c 'completion bash' "$FIX/home/.bashrc"

# ========== database and files ==========

mkdir -p "$R/runtime/db/embedded/data"
check "save-db" 0 'Saved runtime/save/t1' -- "$M" save-db t1
sleep 30 &
live=$!
echo "$live" >"$R/runtime/db/embedded/data/postmaster.pid"
check "clean-db refuses while running" 1 'is running \(pid' -- "$M" clean-db
check "reload-save refuses while running" 1 'is running \(pid' -- "$M" reload-save t1
kill "$live" 2>/dev/null
wait "$live" 2>/dev/null
check "save-db dump" 0 'dump of' -- cat "$R/runtime/save/t1/moqui.dump"
check "save-db opensearch tar" 0 '' -- test -f "$R/runtime/save/t1/opensearch-data.tar.gz"
check "save-db bad name" 1 'may use only' -- "$M" save-db ../x
check "load-save builds once, with the package of its load" 0 '^1 .*target/debug/moqui save-db' -- \
    sh -c "out=\$(MOQ_DRY_RUN=1 '$M' load-save --debug -n t2 seed 2>&1); printf '%s ' \"\$(printf '%s\n' \"\$out\" | grep -c 'cargo build')\"; printf '%s\n' \"\$out\" | grep ' save-db '"
check "complete save names" 0 '^t1$' -- "$M" __complete 2 reload-save ''
check "clean-db" 0 'Deleting runtime/db/embedded' -- "$M" clean-db
check "clean-db removed cluster" 1 '' -- test -e "$R/runtime/db/embedded"
check "clean-db removed opensearch data" 1 '' -- test -e "$R/runtime/opensearch/data"
check "clean-db removed opensearch logs" 1 '' -- test -e "$R/runtime/opensearch/logs/gc.log"
check "clean-db kept install" 0 '' -- test -d "$R/runtime/db/install/18.7.0"
check "clean-db kept runtime/install" 0 '' -- test -d "$R/runtime/install/postgres/18.7.0"
check "clean-db kept instance_id" 0 '' -- test -f "$R/runtime/db/instance_id"
check "reload-save" 0 'Restored t1' -- "$M" reload-save t1
check "reload-save restored db" 0 'dump of' -- cat "$R/runtime/db/embedded/data/restored"
check "reload-save restored opensearch" 0 'index' -- cat "$R/runtime/opensearch/data/nodes/x"
check "reload-save deleted the database from before" 1 '' -- test -e "$R/runtime/db/reload-save-old"
echo before >"$R/runtime/db/embedded/data/before"
mkdir -p "$R/runtime/txlog"
echo before >"$R/runtime/txlog/before"
check "reload-save that fails" 1 'load-save failed' -- env MOQ_TEST_LOAD_SAVE=fail "$M" reload-save t1
check "reload-save that fails puts the database back" 0 '^before before$' -- \
    sh -c "echo \$(cat '$R/runtime/db/embedded/data/before' '$R/runtime/txlog/before')"
if have setsid && setsid -w true 2>/dev/null; then
    check "reload-save stopped by a Ctrl-C" 130 'is back in runtime/db/embedded' -- \
        setsid -w env MOQ_TEST_LOAD_SAVE=interrupt "$M" reload-save t1
    check "a Ctrl-C puts the database back" 0 '^before$' -- cat "$R/runtime/db/embedded/data/before"
else
    skipped="$skipped reload-save-ctrl-c"
fi
check "reload-save that failed leaves nothing aside" 1 '' -- test -e "$R/runtime/db/reload-save-old"
mkdir -p "$R/runtime/db/reload-save-old/embedded"
check "reload-save keeps what an interrupted one left" 1 'move its embedded/ and txlog/ back' -- "$M" reload-save t1
check "reload-save touched nothing then" 0 '^before$' -- cat "$R/runtime/db/embedded/data/before"
rm -rf "$R/runtime/db/reload-save-old"
check "reload-save missing" 1 'no save named nope' -- "$M" reload-save nope
# ========== reuse-build, one-build ==========
# Hold a lock file of cargo's as a running build does, in the background: LOCK_PID.
hold_lock() {
    touch "$1"
    perl -MFcntl=:flock -e 'open(my $f, "<", $ARGV[0]) or die; flock($f, LOCK_EX) or die; sleep 60' "$1" &
    LOCK_PID=$!
    sleep 1
}

release_lock() {
    kill "$LOCK_PID" 2>/dev/null
    wait "$LOCK_PID" 2>/dev/null
    rm -f "$1"
}

# Another checkout with a build of Cargo 1.100's layout: a third-party crate in two units, and a crate of the workspace.
# cp is a stub that copies where the file system of the temp directory cannot clone (ext4 on CI).
WARM=$FIX/warm
mkdir -p "$WARM" "$FIX/clone" "$FIX/noclone"
printf '#!/bin/sh\n[ "$1" != -a ] || shift\nshift\nexec /bin/cp -Rp "$@"\n' >"$FIX/clone/cp"
printf '#!/bin/sh\necho "cp: clone failed: not supported" >&2\nexit 1\n' >"$FIX/noclone/cp"
chmod +x "$FIX/clone/cp" "$FIX/noclone/cp"
reuse_unit() {
    mkdir -p "$1/target/debug/build/$2/$3/out" && echo "$4" >"$1/target/debug/build/$2/$3/out/lib$2.rlib"
}
reuse_lock() {
    printf '[[package]]\nname = "serde"\nversion = "1.0.0"\nsource = "registry+https://example.org"\n\n[[package]]\nname = "%s"\nversion = "0.1.0"\n' "$2" >"$1/Cargo.lock"
}
[ ! -e "$R/Cargo.lock" ] || cp "$R/Cargo.lock" "$FIX/cargo.lock.kept"
[ ! -e "$R/target" ] || mv "$R/target" "$FIX/target-kept"
mkdir -p "$R/target"
reuse_lock "$WARM" warm-only
reuse_lock "$R" moqui-core
check "reuse-build of a checkout with no build" 1 'has no build of Cargo 1.100' -- "$M" reuse-build "$WARM"
reuse_unit "$WARM" serde 1111111111111111 warm
reuse_unit "$WARM" serde 2222222222222222 warm
reuse_unit "$WARM" moqui-core 3333333333333333 warm
reuse_unit "$WARM" warm-only 4444444444444444 warm
mkdir -p "$WARM/target/release/build/serde/5555555555555555/out" "$WARM/target/lite/build/serde/6666666666666666/out" "$WARM/target/js/build"
touch "$WARM/target/debug/.cargo-build-lock"
check "help reuse-build" 0 'never taken' -- "$M" help reuse-build
check "reuse-build of this checkout" 1 'is this checkout' -- "$M" reuse-build "$R"
check "reuse-build of no directory" 1 'no directory' -- "$M" reuse-build "$FIX/none"
check "reuse-build takes one argument" 1 'one argument' -- "$M" reuse-build a b
check "reuse-build dry run" 0 'would clone .*warm/target/debug' -- dry "$M" reuse-build "$WARM"
check "reuse-build dry run cloned nothing" 1 '' -- test -e "$R/target/debug/build"
PATH="$FIX/noclone:$PATH" check "reuse-build where files cannot be cloned" 1 'could not clone .*not supported' -- "$M" reuse-build "$WARM"
check "reuse-build that failed leaves no part of a crate" 1 '' -- test -e "$R/target/debug/build/serde"
check "reuse-build that failed leaves nothing in target" 1 '' -- grep -q . <(ls -d "$R"/target/.reuse-build.* 2>/dev/null)
reuse_unit "$R" serde 1111111111111111 here
PATH="$FIX/clone:$PATH" check "reuse-build" 0 'cloned 3 third-party' -- "$M" reuse-build "$WARM"
check "reuse-build brought the unit that was missing" 0 warm -- cat "$R/target/debug/build/serde/2222222222222222/out/libserde.rlib"
check "reuse-build took each profile" 0 '' -- test -d "$R/target/release/build/serde/5555555555555555" -a -d "$R/target/lite/build/serde"
check "reuse-build kept the unit that was here" 0 here -- cat "$R/target/debug/build/serde/1111111111111111/out/libserde.rlib"
check "reuse-build took no crate of this workspace" 1 '' -- test -e "$R/target/debug/build/moqui-core"
check "reuse-build took no crate of the other's workspace" 1 '' -- test -e "$R/target/debug/build/warm-only"
PATH="$FIX/clone:$PATH" check "reuse-build again has nothing to do" 0 'cloned 0 third-party' -- "$M" reuse-build "$WARM"
hold_lock "$WARM/target/debug/.cargo-build-lock"
rm -rf "${R:?}/target/debug/build"
PATH="$FIX/clone:$PATH" "$M" reuse-build "$WARM" >"$FIX/reuse-out" 2>&1 &
reuse_pid=$!
sleep 1
check "reuse-build waits for a build there" 0 'waiting for the build in .*/warm' -- cat "$FIX/reuse-out"
check "reuse-build cloned nothing while it waits" 1 '' -- test -e "$R/target/debug/build/serde"
release_lock "$WARM/target/debug/.cargo-build-lock"
wait "$reuse_pid"
check "reuse-build goes on when that build ends" 0 'cloned 1 third-party' -- cat "$FIX/reuse-out"
rm -rf "${R:?}/target" "$R/Cargo.lock"
[ ! -e "$FIX/target-kept" ] || mv "$FIX/target-kept" "$R/target"
[ ! -e "$FIX/cargo.lock.kept" ] || mv "$FIX/cargo.lock.kept" "$R/Cargo.lock"

# this script may run in a one-build itself, whose mark would keep the ones here from taking the lock
unset MOQ_ONE_BUILD
# cargo is a stub that says what it was given and whether the lock is held
mkdir -p "$FIX/onebuild"
cat >"$FIX/onebuild/cargo" <<'SH'
#!/bin/sh
perl -MFcntl=:flock -e 'open(my $f, "<", $ARGV[0]) or exit 0; exit(flock($f, LOCK_EX | LOCK_NB) ? 0 : 1)' "$XDG_CACHE_HOME/moqui/one-build.lock" \
    && held=free || held=held
echo "cargo $* [$held]"
[ "$1" != fail ] || exit 7
SH
chmod +x "$FIX/onebuild/cargo"
one() {
    XDG_CACHE_HOME="$FIX/cache" PATH="$FIX/onebuild:$PATH" "$M" one-build "$@"
}
check "help one-build" 0 'one at a time on this machine' -- "$M" help one-build
check "one-build needs a command" 1 'needs a command' -- one
check "one-build holds the lock" 0 '^cargo lint -p demo \[held\]$' -- one cargo lint -p demo
check "one-build gives the command's status" 7 'cargo fail .held.' -- one cargo fail
check "one-build of a command that is not there" 127 'no-such-command' -- one no-such-command
check "one-build compiles a test under the lock" 0 '^cargo test -p demo --no-run \[held\]$' -- one cargo test -p demo -- user:: --nocapture
check "one-build runs a test without the lock" 0 '^cargo test -p demo -- user:: --nocapture \[free\]$' -- one cargo test -p demo -- user:: --nocapture
check "one-build of a test that is only compiled" 0 '^cargo test --no-run \[held\]$' -- one cargo test --no-run
lacks "one-build compiles it once" '\[free\]' -- one cargo test --no-run
check "one-build builds, then runs a program" 0 '^cargo build -p demo \[held\]$' -- one cargo run -p demo -- serve
check "one-build runs the program without the lock" 0 '^cargo run -p demo -- serve \[free\]$' -- one cargo run -p demo -- serve
check "one-build in a one-build does not wait for itself" 0 'cargo build .held.' -- one "$M" one-build cargo build
check "one-build dry run" 0 'cargo build' -- dry "$M" one-build cargo build
one sleep 3 &
one_pid=$!
sleep 1
check "one-build waits for the one before it and names it" 0 "waiting for sleep 3 in $R" -- one cargo build
wait "$one_pid"
one sh -c 'trap "echo ended >\"$1\"; exit 0" TERM; sleep 30 & wait' sh "$FIX/one-ended" &
sleep 1
kill "$(pgrep -f "one-build.lock $R sh -c" | head -1)"
wait
check "one-build passes a signal to its command" 0 ended -- cat "$FIX/one-ended"
check "one-build is free after it was ended" 0 'cargo build .held.' -- one cargo build
lacks "one-build after that waits for nobody" 'waiting for' -- one cargo build

# ========== tidy-cargo ==========
# Two generations of one unit, an older unit with the same features and a different profile, an
# unreadable fingerprint, an incremental crate with no deps file, and build-script runs whose
# fingerprints carry no profile. Stamps are the mtimes tidy compares.

tidy_json() {
    # $1 file, $2 profile number. features and path match; only the profile distinguishes the unit.
    printf '%s\n' '{"rustc":1,"features":"[\"http\"]","declared_features":"[\"http\"]","target":2,"profile":'"$2"',"path":3,"deps":[[1,"libc",false,4]],"local":[],"rustflags":[],"config":5,"compile_kind":0}' >"$1"
}

tidy_unit() {
    # $1 hash, $2 profile, $3 stamp, $4 crate name
    local hash=$1 profile=$2 stamp=$3 crate=$4
    local fp=$R/target/debug/.fingerprint/$crate-$hash
    mkdir -p "$fp" "$R/target/debug/deps" "$R/target/debug/build/$crate-$hash" "$R/target/debug/incremental/$crate-id$hash"
    tidy_json "$fp/lib-$crate.json" "$profile"
    echo stamp >"$fp/invoked.timestamp"
    echo rlib >"$R/target/debug/deps/lib$crate-$hash.rlib"
    echo built >"$R/target/debug/build/$crate-$hash/out"
    echo session >"$R/target/debug/incremental/$crate-id$hash/session"
    touch -d "$stamp" "$fp/invoked.timestamp" "$fp/lib-$crate.json" \
        "$R/target/debug/deps/lib$crate-$hash.rlib" \
        "$R/target/debug/build/$crate-$hash" \
        "$R/target/debug/incremental/$crate-id$hash"
}

# $1 hash, $2 profile, $3 stamp, $4 dep fingerprint (decimal). A library cargo kept.
tidy_bs_lib() {
    local hash=$1 profile=$2 stamp=$3 dep3=$4
    local fp=$R/target/debug/.fingerprint/bs-$hash
    mkdir -p "$fp" "$R/target/debug/deps"
    printf '%s\n' '{"rustc":1,"features":"[\"http\"]","declared_features":"[\"http\"]","target":2,"profile":'"$profile"',"path":3,"deps":[[1,"build_script_build",false,'"$dep3"']],"local":[],"rustflags":[],"config":5,"compile_kind":0}' >"$fp/lib-bs.json"
    echo stamp >"$fp/invoked.timestamp"
    echo rlib >"$R/target/debug/deps/libbs-$hash.rlib"
    touch -d "$stamp" "$fp/invoked.timestamp" "$fp/lib-bs.json" "$R/target/debug/deps/libbs-$hash.rlib"
}

# $1 hash, $2 stamp, $3 16 hex digits. Cargo's run-build-script fingerprint: profile and features are 0.
# The hex is the little-endian fingerprint file a library's build_script dep names.
tidy_bs_run() {
    local hash=$1 stamp=$2 hex=$3
    local fp=$R/target/debug/.fingerprint/bs-$hash
    mkdir -p "$fp" "$R/target/debug/build/bs-$hash"
    printf '%s\n' '{"rustc":1,"features":"","declared_features":"","target":0,"profile":0,"path":0,"deps":[],"local":[],"rustflags":[],"config":0,"compile_kind":0}' >"$fp/run-build-script-build-script-build.json"
    printf '%s' "$hex" >"$fp/run-build-script-build-script-build"
    echo out >"$R/target/debug/build/bs-$hash/output"
    touch -d "$stamp" "$fp/run-build-script-build-script-build.json" "$R/target/debug/build/bs-$hash"
}

OLD=aaaaaaaaaaaaaaaa
NEW=bbbbbbbbbbbbbbbb
OTHER=cccccccccccccccc
BAD=dddddddddddddddd
# Two live libraries, different profiles, each naming its own build-script run. The unreferenced
# run is newer than both, which is the one newest-wins would have kept.
BS1=1111111111111111
BS2=2222222222222222
RUN1=eeeeeeeeeeeeeeee
RUN1B=4444444444444444
RUN2=ffffffffffffffff
RUNX=3333333333333333
tidy_unit "$OLD" 9 '2020-01-01 00:00:00' demo
tidy_unit "$NEW" 9 '2020-06-01 00:00:00' demo
tidy_unit "$OTHER" 8 '2020-03-01 00:00:00' demo
mkdir -p "$R/target/debug/.fingerprint/weird-$BAD" "$R/target/debug/deps"
echo 'not json' >"$R/target/debug/.fingerprint/weird-$BAD/lib-weird.json"
echo bad >"$R/target/debug/deps/libweird-$BAD.rlib"
echo notes >"$R/target/debug/deps/notes.txt"
echo debug-bin >"$R/target/debug/moqui"
mkdir -p "$R/target/moqui-app/src" "$R/target/debug/incremental/orphan-older" "$R/target/debug/incremental/orphan-newer"
echo app >"$R/target/moqui-app/src/main.rs"
echo old >"$R/target/debug/incremental/orphan-older/x"
echo new >"$R/target/debug/incremental/orphan-newer/x"
touch -d '2020-07-01 00:00:00' "$R/target/debug/incremental/orphan-older"
touch -d '2020-08-01 00:00:00' "$R/target/debug/incremental/orphan-newer"
tidy_bs_lib "$BS1" 9 '2020-06-01 00:00:00' 1
tidy_bs_lib "$BS2" 8 '2020-03-01 00:00:00' 2
tidy_bs_run "$RUN1" '2020-01-01 00:00:00' 0100000000000000
# Same fingerprint value as RUN1, different metadata hash. Both outputs belong to that library.
tidy_bs_run "$RUN1B" '2020-02-01 00:00:00' 0100000000000000
tidy_bs_run "$RUN2" '2020-06-01 00:00:00' 0200000000000000
tidy_bs_run "$RUNX" '2020-09-01 00:00:00' 0300000000000000

check "help tidy-cargo" 0 'keeps the current build' -- "$M" help tidy-cargo
check "tidy-cargo args" 1 'takes no arguments' -- "$M" tidy-cargo extra

# The agents' build slots: those with this runtime's label go, and one in use stays.
mkdir -p "$FIX/engines/bin"
cat >"$FIX/engines/bin/podman" <<'SH'
#!/bin/sh
echo "$@" >>"$ENGINE_LOG"
case "$1 $2" in
    "volume ls") printf 'moqui-agent-build-1\nmoqui-agent-build-2\n' ;;
    "volume rm") [ "$3" != moqui-agent-build-2 ] ;;
esac
SH
printf '#!/bin/sh\n' >"$FIX/engines/bin/docker"
chmod +x "$FIX/engines/bin/podman" "$FIX/engines/bin/docker"
mv "$R/target" "$R/target-kept"
ENGINE_LOG=$FIX/engines/dry PATH="$FIX/engines/bin:$PATH" dry "$M" tidy-cargo >/dev/null 2>&1
check "tidy-cargo dry run empties no build slot" 1 '' -- grep 'volume rm' "$FIX/engines/dry"
ENGINE_LOG=$FIX/engines/log PATH="$FIX/engines/bin:$PATH" "$M" tidy-cargo >"$FIX/engines/out" 2>&1
mv "$R/target-kept" "$R/target"
slots_key=$(cd "$R/runtime" && printf '%s' "$(pwd -P)" | sha256sum | cut -c1-16)
check "tidy-cargo lists the build slots of its own runtime" 0 "--filter label=moqui.devaide.builds --filter label=moqui.devaide.runtime=$slots_key" \
    -- cat "$FIX/engines/log"
check "tidy-cargo empties the build slots" 0 "emptied the agents' build slots on podman .1." -- cat "$FIX/engines/out"
check "tidy-cargo keeps a build slot in use" 0 'kept moqui-agent-build-2 on podman' -- cat "$FIX/engines/out"

hold_lock "$R/target/debug/.cargo-lock"
: >"$FIX/engines/locked"
ENGINE_LOG=$FIX/engines/locked PATH="$FIX/engines/bin:$PATH" \
    check "tidy-cargo refuses a running build" 1 'a cargo build is using target/debug .*nothing was removed' -- "$M" tidy-cargo
release_lock "$R/target/debug/.cargo-lock"
check "tidy-cargo deleted nothing while locked" 0 '' -- test -f "$R/target/debug/deps/libdemo-$OLD.rlib"
check "tidy-cargo emptied no build slot while locked" 1 '' -- grep 'volume rm' "$FIX/engines/locked"

check "tidy-cargo dry run" 0 'would remove .* of old artifacts under target/' -- dry "$M" tidy-cargo
check "tidy-cargo dry run kept the old rlib" 0 '' -- test -f "$R/target/debug/deps/libdemo-$OLD.rlib"
check "tidy-cargo" 0 'removed .* of old artifacts under target/' -- "$M" tidy-cargo
check "tidy-cargo warned on a bad fingerprint" 0 'not cargo fingerprint json' -- "$M" tidy-cargo
check "tidy-cargo removed the old rlib" 1 '' -- test -e "$R/target/debug/deps/libdemo-$OLD.rlib"
check "tidy-cargo removed the old fingerprint" 1 '' -- test -e "$R/target/debug/.fingerprint/demo-$OLD"
check "tidy-cargo removed the old build dir" 1 '' -- test -e "$R/target/debug/build/demo-$OLD"
check "tidy-cargo removed the old incremental dir" 1 '' -- test -e "$R/target/debug/incremental/demo-id$OLD"
check "tidy-cargo kept the new rlib" 0 '' -- test -f "$R/target/debug/deps/libdemo-$NEW.rlib"
check "tidy-cargo kept the new fingerprint" 0 '' -- test -d "$R/target/debug/.fingerprint/demo-$NEW"
check "tidy-cargo kept the new incremental dir" 0 '' -- test -d "$R/target/debug/incremental/demo-id$NEW"
check "tidy-cargo kept the other profile" 0 '' -- test -f "$R/target/debug/deps/libdemo-$OTHER.rlib"
check "tidy-cargo kept the bad fingerprint" 0 '' -- test -f "$R/target/debug/deps/libweird-$BAD.rlib"
check "tidy-cargo kept a deps file with no hash" 0 '' -- test -f "$R/target/debug/deps/notes.txt"
check "tidy-cargo kept the newest orphan incremental dir" 0 '' -- test -d "$R/target/debug/incremental/orphan-newer"
check "tidy-cargo removed the older orphan incremental dir" 1 '' -- test -e "$R/target/debug/incremental/orphan-older"
check "tidy-cargo kept the debug binary" 0 'debug-bin' -- cat "$R/target/debug/moqui"
check "tidy-cargo kept the default binary" 0 'stub:' -- head -n 5 "$R/target/release/moqui"
check "tidy-cargo kept moqui-app" 0 'app' -- cat "$R/target/moqui-app/src/main.rs"
check "tidy-cargo kept an older build-script run" 0 '' -- test -d "$R/target/debug/build/bs-$RUN1"
check "tidy-cargo kept a run with the same fingerprint" 0 '' -- test -d "$R/target/debug/build/bs-$RUN1B"
check "tidy-cargo kept the other build-script run" 0 '' -- test -d "$R/target/debug/build/bs-$RUN2"
check "tidy-cargo kept the older run fingerprint" 0 '' -- test -d "$R/target/debug/.fingerprint/bs-$RUN1"
check "tidy-cargo removed the unreferenced build-script run" 1 '' -- test -e "$R/target/debug/build/bs-$RUNX"
check "tidy-cargo removed the unreferenced run fingerprint" 1 '' -- test -e "$R/target/debug/.fingerprint/bs-$RUNX"
check "tidy-cargo kept both build-script libraries" 0 '' -- test -f "$R/target/debug/deps/libbs-$BS1.rlib" -a -f "$R/target/debug/deps/libbs-$BS2.rlib"
check "tidy-cargo again" 0 'no old cargo artifacts' -- "$M" tidy-cargo

# Cargo 1.100's build directory layout: each unit in build/<package>/<hash>/, its fingerprint in
# fingerprint/ and its files in out/. Once debug has such a unit, the earlier layout there goes.

# $1 hash, $2 profile, $3 stamp, $4 crate name
tidy_new_unit() {
    local hash=$1 profile=$2 stamp=$3 crate=$4
    local unit=$R/target/debug/build/$crate/$hash inc=$R/target/debug/incremental/$crate-idn$hash
    mkdir -p "$unit/fingerprint" "$unit/out" "$inc"
    tidy_json "$unit/fingerprint/lib-$crate.json" "$profile"
    echo stamp >"$unit/fingerprint/invoked.timestamp"
    echo rlib >"$unit/out/lib$crate-$hash.rlib"
    echo session >"$inc/session"
    touch -d "$stamp" "$unit/fingerprint/invoked.timestamp" "$unit/fingerprint/lib-$crate.json" "$unit/out/lib$crate-$hash.rlib" "$inc"
}

# $1 hash, $2 stamp, $3 dep fingerprint (decimal)
tidy_new_bs_lib() {
    local hash=$1 stamp=$2 dep3=$3
    local unit=$R/target/debug/build/nbs/$hash
    mkdir -p "$unit/fingerprint" "$unit/out"
    printf '%s\n' '{"rustc":1,"features":"[\"http\"]","declared_features":"[\"http\"]","target":2,"profile":9,"path":3,"deps":[[1,"build_script_build",false,'"$dep3"']],"local":[],"rustflags":[],"config":5,"compile_kind":0}' >"$unit/fingerprint/lib-nbs.json"
    echo stamp >"$unit/fingerprint/invoked.timestamp"
    echo rlib >"$unit/out/libnbs-$hash.rlib"
    touch -d "$stamp" "$unit/fingerprint/invoked.timestamp" "$unit/fingerprint/lib-nbs.json"
}

# $1 hash, $2 stamp, $3 16 hex digits
tidy_new_bs_run() {
    local hash=$1 stamp=$2 hex=$3
    local unit=$R/target/debug/build/nbs/$hash
    mkdir -p "$unit/fingerprint" "$unit/run" "$unit/out"
    printf '%s\n' '{"rustc":1,"features":"","declared_features":"","target":0,"profile":0,"path":0,"deps":[],"local":[],"rustflags":[],"config":0,"compile_kind":0}' >"$unit/fingerprint/run-build-script-build-script-build.json"
    printf '%s' "$hex" >"$unit/fingerprint/run-build-script-build-script-build"
    echo out >"$unit/run/output"
    touch -d "$stamp" "$unit/fingerprint/run-build-script-build-script-build.json"
}

NOLD=5555555555555555
NNEW=6666666666666666
NBS=7777777777777777
NRUN=8888888888888888
NRUNX=9999999999999999
tidy_new_unit "$NOLD" 9 '2021-01-01 00:00:00' newdemo
tidy_new_unit "$NNEW" 9 '2021-06-01 00:00:00' newdemo
tidy_new_bs_lib "$NBS" '2021-06-01 00:00:00' 5
tidy_new_bs_run "$NRUN" '2021-01-01 00:00:00' 0500000000000000
tidy_new_bs_run "$NRUNX" '2021-09-01 00:00:00' 0600000000000000

# Two hashes of one library that compare equal, as when its own dependencies were built with other features: the older
# one stays while a kept unit was compiled against it (through another), and goes when none was.
# $1 crate, $2 hash, $3 stamp, $4 its own fingerprint (16 hex digits), $5 a dependency, $6 that one's fingerprint (decimal)
tidy_new_dep() {
    local unit=$R/target/debug/build/$1/$2
    mkdir -p "$unit/fingerprint" "$unit/out"
    printf '%s\n' '{"rustc":1,"features":"[]","declared_features":"[]","target":2,"profile":9,"path":3,"deps":[[1,"'"$5"'",false,'"$6"']],"local":[],"rustflags":[],"config":5,"compile_kind":0}' >"$unit/fingerprint/lib-$1.json"
    printf '%s' "$4" >"$unit/fingerprint/lib-$1"
    echo stamp >"$unit/fingerprint/invoked.timestamp"
    echo rlib >"$unit/out/lib$1-$2.rlib"
    touch -d "$3" "$unit/fingerprint/invoked.timestamp" "$unit/fingerprint/lib-$1.json" "$unit/out/lib$1-$2.rlib"
}
tidy_new_dep ndtop aaaaaaaaaaaaaa01 '2021-06-01 00:00:00' 0a00000000000000 ndmid 11
tidy_new_dep ndmid aaaaaaaaaaaaaa02 '2021-01-01 00:00:00' 0b00000000000000 ndlow 12
tidy_new_dep ndmid aaaaaaaaaaaaaa03 '2021-05-01 00:00:00' 0d00000000000000 ndlow 14
tidy_new_dep ndlow aaaaaaaaaaaaaa04 '2021-01-01 00:00:00' 0c00000000000000 libc 4
tidy_new_dep ndlow aaaaaaaaaaaaaa05 '2021-05-01 00:00:00' 0e00000000000000 libc 4
tidy_new_dep ndlow aaaaaaaaaaaaaa06 '2021-02-01 00:00:00' 0f00000000000000 libc 4
# An incremental directory is written last when its unit's compile ends, long after a large crate's first artifact.
tidy_new_unit aaaaaaaaaaaaaa07 9 '2021-06-01 00:00:00' slowdemo
touch -d '2021-06-01 00:01:00' "$R/target/debug/build/slowdemo/aaaaaaaaaaaaaa07/fingerprint/lib-slowdemo.json"
touch -d '2021-06-01 00:00:40' "$R/target/debug/incremental/slowdemo-idnaaaaaaaaaaaaaa07"
mkdir -p "$R/target/debug/incremental/slowdemo-stale"
touch -d '2021-06-01 00:02:00' "$R/target/debug/incremental/slowdemo-stale"

hold_lock "$R/target/debug/.cargo-build-lock"
check "tidy-cargo refuses a build holding the build directory" 1 'a cargo build is using' -- "$M" tidy-cargo
release_lock "$R/target/debug/.cargo-build-lock"

check "tidy-cargo with the build directory layout" 0 'removed .* of old artifacts under target/' -- "$M" tidy-cargo
check "tidy-cargo removed the older unit directory" 1 '' -- test -e "$R/target/debug/build/newdemo/$NOLD"
check "tidy-cargo kept the newer unit directory" 0 '' -- test -f "$R/target/debug/build/newdemo/$NNEW/out/libnewdemo-$NNEW.rlib"
check "tidy-cargo removed the older unit's incremental dir" 1 '' -- test -e "$R/target/debug/incremental/newdemo-idn$NOLD"
check "tidy-cargo kept the newer unit's incremental dir" 0 '' -- test -d "$R/target/debug/incremental/newdemo-idn$NNEW"
check "tidy-cargo kept the build-script run a unit names" 0 '' -- test -f "$R/target/debug/build/nbs/$NRUN/run/output"
check "tidy-cargo removed the unreferenced unit run" 1 '' -- test -e "$R/target/debug/build/nbs/$NRUNX"
check "tidy-cargo kept the older library a kept unit was compiled against" 0 '' -- test -d "$R/target/debug/build/ndmid/aaaaaaaaaaaaaa02"
check "tidy-cargo kept what that library was compiled against" 0 '' -- test -d "$R/target/debug/build/ndlow/aaaaaaaaaaaaaa04"
check "tidy-cargo removed the older library no unit names" 1 '' -- test -e "$R/target/debug/build/ndlow/aaaaaaaaaaaaaa06"
check "tidy-cargo kept the incremental dir of a slow compile" 0 '' -- test -d "$R/target/debug/incremental/slowdemo-idnaaaaaaaaaaaaaa07"
check "tidy-cargo removed an incremental dir written outside it" 1 '' -- test -e "$R/target/debug/incremental/slowdemo-stale"
check "tidy-cargo removed the earlier layout's rlib" 1 '' -- test -e "$R/target/debug/deps/libdemo-$NEW.rlib"
check "tidy-cargo removed the earlier layout's fingerprint" 1 '' -- test -e "$R/target/debug/.fingerprint/demo-$NEW"
check "tidy-cargo removed the earlier layout's build-script run" 1 '' -- test -e "$R/target/debug/build/bs-$RUN2"
check "tidy-cargo kept a deps file with no hash in the earlier layout" 0 '' -- test -f "$R/target/debug/deps/notes.txt"
check "tidy-cargo with the build directory layout again" 0 'no old cargo artifacts' -- "$M" tidy-cargo

rm -f "$R/cargo.log"
mkdir -p "$R/runtime"/{types,tmp,drive-export,git-export,cert,worktrees}
touch "$R/runtime"/{MoquiConf.xml,.env}
check "exact clean" 0 'tidy-cargo:' -- "$M" clean
check "clean-all dry run" 0 'runtime/types' -- "$M" clean-all --dry-run
check "clean-all needs confirmation" 1 'terminal or --yes' -- "$M" clean-all </dev/null
check "refusal kept data" 0 '' -- test -f "$R/runtime/log/moqui.log"
mkdir -p "$R/runtime/db/embedded/data"
echo $$ >"$R/runtime/db/embedded/data/postmaster.pid"
check "running instance refuses clean-dev" 1 'stop the server' -- "$M" clean-dev
check "running instance refuses clean-all" 1 'stop the server' -- "$M" clean-all --yes
rm "$R/runtime/db/embedded/data/postmaster.pid"
check "clean-dev" 0 'Deleting runtime/tmp' -- "$M" clean-dev
check "clean-dev kept the generated types" 0 '' -- test -d "$R/runtime/types"
check "clean-dev kept build" 0 '' -- test -x "$R/target/release/moqui"
check "clean-dev kept cargo untouched" 1 '' -- test -f "$R/cargo.log"
# Components with browser libraries: a build/js-build.json each. A stub node runs the build script with bash, so these
# checks need neither Node nor the network; the Node tests that verify-js runs beside the libraries pass on it.
JSBIN=$FIX/js-bin
mkdir -p "$JSBIN"
printf '#!/usr/bin/env bash\ncase "$1" in -e) exit 0 ;; --version) echo v24.0.0; exit 0 ;; --test | *.test.mjs) exit 0 ;; esac\nexec bash "$@"\n' >"$JSBIN/node"
printf '#!/usr/bin/env bash\necho 11.0.0\n' >"$JSBIN/npm"
chmod +x "$JSBIN/node" "$JSBIN/npm"
js_component() { # name script-body
    local root="$R/runtime/components/addon/$1"
    mkdir -p "$root/build" "$root/screen/Js/libs"
    printf '{"output": "screen/Js/libs", "projects": [], "script": "build.sh"}\n' >"$root/build/js-build.json"
    printf '%s\n' "$2" >"$root/build/build.sh"
    HELLO_SHA=$(printf 'hello\n' | shasum -a 256 | cut -d' ' -f1)
    printf '{"libraries": [{"id": "hello", "files": [{"path": "hello.js", "sha256": "%s"}]}]}\n' "$HELLO_SHA" \
        >"$root/screen/Js/libs/MANIFEST.json"
}
js_component js-a 'case "$1" in --build) printf "hello\n" >"$JS_OUTPUT/hello.js"; echo "a built" ;; *) echo "a verified" ;; esac'
check "js components in load order" 0 '^webroot js-a $' -- \
    sh -c "perl '$R/scripts/js-state.pl' components '$R/runtime/components' | cut -f1 | tr '\\n' ' '"
check "build-js builds a component" 0 'a built' -- env PATH="$JSBIN:$PATH" "$M" build-js
check "build-js wrote the component's output" 0 '' -- test -f "$R/runtime/components/addon/js-a/screen/Js/libs/hello.js"
check "build-js stamps the component apart" 0 '' -- test -f "$R/target/js/js-a/stamp.json"
lacks "build-js is current after a build" 'built' -- env PATH="$JSBIN:$PATH" "$M" build-js
# A manifest asset and a license text the manifest does not list are current, so build-js does not rebuild. A license
# path the manifest lists still has to match its sha256.
js_component js-assets 'echo "assets built"'
# Git Bash has perl, which js-state.pl hashes with, and not always shasum.
HELLO_SHA=$(printf 'hello\n' | perl -MDigest::SHA=sha256_hex -e 'binmode STDIN; local $/; print sha256_hex(<>)')
ASSET_SHA=$(printf 'asset\n' | perl -MDigest::SHA=sha256_hex -e 'binmode STDIN; local $/; print sha256_hex(<>)')
LICENSE_SHA=$(printf 'license\n' | perl -MDigest::SHA=sha256_hex -e 'binmode STDIN; local $/; print sha256_hex(<>)')
js_libs=$R/runtime/components/addon/js-assets/screen/Js/libs
printf '{"libraries":[{"id":"hello","files":[{"path":"hello.js","sha256":"%s"},{"path":"licenses/kept.txt","sha256":"%s"}]}],"assets":[{"path":"diagram.css","sha256":"%s"}]}\n' \
    "$HELLO_SHA" "$LICENSE_SHA" "$ASSET_SHA" >"$js_libs/MANIFEST.json"
mkdir -p "$js_libs/licenses"
printf 'hello\n' >"$js_libs/hello.js"
printf 'asset\n' >"$js_libs/diagram.css"
printf 'license\n' >"$js_libs/licenses/kept.txt"
printf 'extra\n' >"$js_libs/licenses/extra.txt"
lacks "an asset and an unlisted license stay current" 'assets built' -- env PATH="$JSBIN:$PATH" "$M" build-js js-assets
printf 'tampered\n' >"$js_libs/licenses/kept.txt"
check "a listed license must match its sha256" 1 '' -- \
    perl "$R/scripts/js-state.pl" check "$R/runtime/components/addon/js-assets/build" "$js_libs" "$R/target/js/js-assets"
rm -rf "$R/runtime/components/addon/js-assets"
check "build-js names a component" 0 'a built' -- env PATH="$JSBIN:$PATH" "$M" build-js --force js-a
check "build-js refuses an unknown component" 1 'no component nope' -- env PATH="$JSBIN:$PATH" "$M" build-js nope
check "verify-js runs each component" 0 'a verified' -- env PATH="$JSBIN:$PATH" "$M" verify-js js-a
js_component js-b 'exit 3'
check "one component failing still builds the others" 1 'could not build the JavaScript libraries of js-b' -- \
    env PATH="$JSBIN:$PATH" "$M" build-js --force
check "the other component was built" 0 'a built' -- env PATH="$JSBIN:$PATH" "$M" build-js --force js-a
rm -rf "$R/runtime/components/addon/js-b"
# A component whose build ends by a signal (Ctrl-C) ends the task: js-0 comes before js-a.
js_component js-0 'kill -INT $$'
check "a build ended by SIGINT stops build-js" 130 '' -- env PATH="$JSBIN:$PATH" "$M" build-js --force
lacks "the next component was not built" 'a built' -- env PATH="$JSBIN:$PATH" "$M" build-js --force js-0
rm -rf "$R/runtime/components/addon/js-0"
# An invalid js-build.json is named and left out; the others still build and the task fails.
for output in ../escape screen/ screen/Js/libs/ screen/./libs; do
    js_component js-b 'echo "b built"'
    printf '{"output": "%s", "projects": [], "script": "build.sh"}\n' "$output" >"$R/runtime/components/addon/js-b/build/js-build.json"
    check "the output $output is refused" 1 'js-b/build/js-build.json: output must be a directory under screen/' -- \
        perl "$R/scripts/js-state.pl" configs "$R/runtime/components"
    lacks "the output $output leaves the component out" 'js-b' -- \
        perl "$R/scripts/js-state.pl" components "$R/runtime/components"
done
check "an invalid component fails build-js" 1 'Invalid JavaScript build: .*js-b' -- env PATH="$JSBIN:$PATH" "$M" build-js --force
check "and the others still build" 1 'a built' -- env PATH="$JSBIN:$PATH" "$M" build-js --force
rm -rf "$R/runtime/components/addon/js-b"
# The stamp is written when target/js is gone (cargo clean) and the outputs match their manifest.
rm -rf "$R/target/js"
check "build-js with target/js gone" 0 '' -- env PATH="$JSBIN:$PATH" "$M" build-js
check "the stamp was written again" 0 '' -- test -f "$R/target/js/js-a/stamp.json"
# A locked task puts back a tree a killed publish left aside, and removes its staged tree and temporary installs.
js_out=$R/runtime/components/addon/js-a/screen/Js
mv "$js_out/libs" "$js_out/.libs-previous"
mkdir -p "$js_out/.libs-stage-x" "$R/target/js/js-a/build-x"
check "build-js recovers an interrupted publish" 0 '' -- env PATH="$JSBIN:$PATH" "$M" build-js js-a
check "the output tree is back" 0 '' -- test -f "$js_out/libs/hello.js"
check "the staged tree is gone" 1 '' -- test -e "$js_out/.libs-stage-x"
check "the temporary install is gone" 1 '' -- test -e "$R/target/js/js-a/build-x"
# The journal of a component that is not checked out is named and left; a day-old add-js review is dropped.
mkdir -p "$R/target/js/gone"
echo '{}' >"$R/target/js/gone/rollback.json"
: >"$R/target/js/js-a/review-old.json"
touch -t 202001010000 "$R/target/js/js-a/review-old.json"
: >"$R/target/js/js-a/review-new.json"
check "a journal of a component not checked out is left in place" 0 'gone, which is not checked out here' -- \
    env PATH="$JSBIN:$PATH" "$M" build-js js-a
check "the journal is kept" 0 '' -- test -f "$R/target/js/gone/rollback.json"
check "an old review is dropped" 1 '' -- test -e "$R/target/js/js-a/review-old.json"
check "a new review is kept" 0 '' -- test -f "$R/target/js/js-a/review-new.json"
rm -rf "$R/target/js/gone" "$R/target/js/js-a/review-new.json"
mkdir -p "$webroot/build/fonts" "$webroot/screen/webroot/libs/demo"
: >"$webroot/build/fonts/selected.txt"
touch "$webroot/screen/webroot/libs/demo/demo.js"
check "clean-js" 0 '' -- "$M" clean-js
check "clean-js removed built libraries" 1 '' -- test -e "$webroot/screen/webroot/libs/demo"
check "clean-js removed a component's output" 1 '' -- test -e "$R/runtime/components/addon/js-a/screen/Js/libs/hello.js"
check "clean-js kept a component's manifest" 0 '' -- test -f "$R/runtime/components/addon/js-a/screen/Js/libs/MANIFEST.json"
check "clean-js kept the manifest" 0 '' -- test -f "$webroot/screen/webroot/libs/MANIFEST.json"
check "clean-js kept the font selection" 0 '' -- test -f "$webroot/build/fonts/selected.txt"
mkdir -p "$webroot/screen/webroot/libs/demo"
touch "$webroot/screen/webroot/libs/demo/demo.js"
# clean-desktop and clean-mobile: first the cargo units of each package of the app's lock that the repository's lacks
# (cargo clean -p, so the server's build stays), then the app's other build output; the local and signing files stay.
lock_of() { # name@version...: a Cargo.lock with those packages
    local spec
    for spec in "$@"; do
        printf '[[package]]\nname = "%s"\nversion = "%s"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n\n' \
            "${spec%@*}" "${spec#*@}"
    done
}
lock_of serde@1.0.1 >"$R/Cargo.lock"
mkdir -p "$R/crates/moqui-desktop/gen/schemas" "$R/crates/moqui-client-tauri/target/debug" "$R/target/moqui-app" \
    "$R/target/desktop-shell" "$R/target/release/bundle/deb"
: >"$R/target/moqui-app/Cargo.toml"
lock_of serde@1.0.1 serde@1.0.9 tauri@3.0.0 moqui-app@0.1.0 >"$R/crates/moqui-desktop/Cargo.lock"
rm -f "$R/cargo.log"
check "clean-desktop dry run" 0 'target/desktop-shell' -- "$M" clean-desktop --dry-run
check "clean-desktop dry run removed nothing" 0 '' -- test -d "$R/target/desktop-shell"
check "clean-desktop dry run called no cargo" 1 '' -- test -f "$R/cargo.log"
check "clean-desktop" 0 'Keeping target/moqui-app' -- "$M" clean-desktop
check "clean-desktop cleaned the app's own units" 0 \
    'cargo: clean --offline --release --manifest-path .*/crates/moqui-desktop/Cargo.toml --target-dir .*/target -p tauri$' \
    -- cat "$R/cargo.log"
lacks "clean-desktop left the shared packages, at any version, and moqui-app" 'serde|moqui-app' -- cat "$R/cargo.log"
for gone in target/desktop-shell target/release/bundle crates/moqui-desktop/gen crates/moqui-desktop/Cargo.lock \
    crates/moqui-client-tauri/target; do
    check "clean-desktop removed $gone" 1 '' -- test -e "$R/$gone"
done
check "clean-desktop kept target/moqui-app" 0 '' -- test -f "$R/target/moqui-app/Cargo.toml"
check "clean-desktop kept the server build" 0 '' -- test -x "$R/target/release/moqui"
android=crates/moqui-mobile/gen/android
mkdir -p "$R/$android/app/build" "$R/$android/.gradle" "$R/$android/app/src/main/java/org/x/generated" \
    "$R/$android/app/src/main/jniLibs/x86_64" "$R/$android/app/src/main/assets" "$R/target/x86_64-linux-android/debug" \
    "$R/target/mobile-shell" "$R/crates/moqui-mobile/target/debug"
touch "$R/$android"/{local.properties,key.properties,keystore.properties,tauri.settings.gradle} \
    "$R/$android/app/google-services.json" "$R/$android/app/src/main/assets/tauri.conf.json" \
    "$R/$android/app/src/main/java/org/x/Main.kt"
ln -s "$R/target/x86_64-linux-android/debug/libapp.so" "$R/$android/app/src/main/jniLibs/x86_64/libapp.so"
lock_of serde@1.0.1 wry@0.50.0 >"$R/crates/moqui-mobile/Cargo.lock"
rm -f "$R/cargo.log"
check "clean-mobile" 0 'Keeping local.properties' -- "$M" clean-mobile
check "clean-mobile cleaned the app's own units by its committed lock" 0 \
    'cargo: clean --offline --locked --release --manifest-path .*/crates/moqui-mobile/Cargo.toml .* -p wry$' \
    -- cat "$R/cargo.log"
for gone in target/x86_64-linux-android target/mobile-shell crates/moqui-mobile/target $android/app/build $android/.gradle \
    $android/tauri.settings.gradle $android/app/src/main/java/org/x/generated $android/app/src/main/jniLibs \
    $android/app/src/main/assets; do
    check "clean-mobile removed $gone" 1 '' -- test -e "$R/$gone"
done
for kept in local.properties key.properties keystore.properties app/google-services.json app/src/main/java/org/x/Main.kt; do
    check "clean-mobile kept $kept" 0 '' -- test -f "$R/$android/$kept"
done
check "clean-mobile kept the app's committed lock" 0 '' -- test -f "$R/crates/moqui-mobile/Cargo.lock"
check "clean-mobile kept the server build" 0 '' -- test -x "$R/target/release/moqui"
rm "$R/crates/moqui-mobile/Cargo.lock"
check "clean-mobile with no app lock goes on" 0 'no crates/moqui-mobile/Cargo.lock' -- "$M" clean-mobile
mv "$R/target" "$R/target.keep"
rm -f "$R/cargo.log"
check "clean-desktop with no target/" 0 '' -- "$M" clean-desktop
check "clean-desktop with no target/ called no cargo" 1 '' -- test -f "$R/cargo.log"
mv "$R/target.keep" "$R/target"
rm "$R/Cargo.lock"
# clean-all removes the apps' output outside target/ too, a target/ or tmp/ left in a crate, runtime/install, ./autodoc and
# the socket a stopped server left, and keeps the instance's identity and seal
mkdir -p "$R/crates/moqui-core/tmp/preview" "$R/crates/moqui-x/target/debug" "$R/autodoc" "$R/$android/build" \
    "$R/crates/moqui-desktop/gen"
touch "$R/runtime/db/operator.sock" "$R/runtime/db/seal.json"
check "clean-all confirmed" 0 'Keeping downloads' -- "$M" clean-all --yes
for gone in crates/moqui-core/tmp crates/moqui-x/target autodoc $android/build crates/moqui-desktop/gen runtime/install \
    runtime/db/operator.sock; do
    check "clean-all removed $gone" 1 '' -- test -e "$R/$gone"
done
check "clean-all kept the seal" 0 '' -- test -f "$R/runtime/db/seal.json"
check "clean-all kept the instance id" 0 '' -- test -f "$R/runtime/db/instance_id"
check "clean-all kept the app's local files" 0 '' -- test -f "$R/$android/local.properties"
rm -rf "$R/crates/moqui-mobile" "$R/crates/moqui-desktop" "$R/crates/moqui-core" "$R/crates/moqui-x" "$R/runtime/db/seal.json"
check "clean-all removed built libraries" 1 '' -- test -e "$webroot/screen/webroot/libs/demo"
check "clean-all removed the generated types" 1 '' -- test -e "$R/runtime/types"
rm -rf "$R/runtime/components/addon/js-a"
check "clean-all kept the font selection" 0 '' -- test -f "$webroot/build/fonts/selected.txt"
check "clean-all ran cargo clean" 0 'cargo: clean --target-dir' -- cat "$R/cargo.log"
check "clean-all removed log" 1 '' -- test -e "$R/runtime/log/moqui.log"
for kept in save/t1/moqui.dump drive-export git-export MoquiConf.xml .env worktrees cert; do
    check "clean-all kept $kept" 0 '' -- test -e "$R/runtime/$kept"
done
check "load-save dry run" 0 'save-db .*runtime/save/demo/moqui.dump.part' -- dry "$M" load-save -n demo seed
check "opensearch-start without install" 1 'no OpenSearch' -- "$M" opensearch-start
check "opensearch-stop without pid" 0 'not running' -- "$M" opensearch-stop
if [ "$(uname -s)" = Darwin ]; then
    check "opensearch-download refused on macOS" 1 'no macOS tarball' -- "$M" opensearch-download
else
    check "opensearch-download needs force" 1 'add --force' -- "$M" opensearch-download
fi
check "help chromium-download" 0 'AppArmor profile' -- "$M" help chromium-download
check "help test-all" 0 'whole regression suite' -- "$M" help test-all
check "test-all dry run offline webroot" 0 'moqui test-client webroot --offline$' -- dry "$M" test-all
check "test-all dry run offline dev-aide" 0 'moqui test-client runtime/components/dev/dev-aide --offline$' -- dry "$M" test-all
check "test-all dry run turns the demo component on" 0 'moq test --debug --nobuild -D demo_disabled=false demo$' -- dry "$M" test-all
check "test-all dry run runs cargo test" 0 'cargo test --workspace --no-fail-fast$' -- dry "$M" test-all
lacks "test-all dry run has no node suite" 'node --test' -- dry "$M" test-all
lacks "test-all dry run runs no acceptance test" 'gate3|client_browser|tui_screens|test-slow|--slow|--acceptance' -- dry "$M" test-all
check "test-all has no --slow" 1 'unknown option --slow' -- "$M" test-all --slow
check "test-all passes the package on" 0 'moq test-client --debug --nobuild -- webroot --offline' -- dry "$M" test-all --debug
check "test-all unknown option" 1 'unknown option --fast' -- "$M" test-all --fast
check "help test-apps" 0 'runtime/components/addon' -- "$M" help test-apps
check "help test-framework" 0 'components/base and components/dev' -- "$M" help test-framework
check "test-apps with no app component" 0 'No application component' -- dry "$M" test-apps
lacks "test-apps runs no cargo" 'cargo|moq-test.sh' -- dry "$M" test-apps
lacks "test-framework runs no app suite" '\(apps\)' -- dry "$M" test-framework
# the client crates: moqui-client in the workspace, the others each in a workspace of its own
check "help test-clients" 0 'crates/moqui-client-tauri' -- "$M" help test-clients
check "help test-baseline" 0 'baseline-reference.json' -- "$M" help test-baseline
check "test-baseline runs the baseline test alone" 0 \
    'cargo test --workspace --no-fail-fast --test it baseline:: -- --ignored --test-threads=1 --nocapture$' -- dry "$M" test-baseline
# test-limits: the server's address, by the machine. Stubs answer for the network tools; none runs.
mkdir -p "$FIX/net-mac" "$FIX/net-linux" "$FIX/net-none"
printf '#!/bin/sh\necho Darwin\n' >"$FIX/net-mac/uname"
printf '#!/bin/sh\necho "  interface: en7"\n' >"$FIX/net-mac/route"
printf '#!/bin/sh\n[ "$*" = "getifaddr en7" ] && echo 192.0.2.77\n' >"$FIX/net-mac/ipconfig"
printf '#!/bin/sh\necho Linux\n' >"$FIX/net-linux/uname"
printf '#!/bin/sh\n[ -z "${NO_NAMESPACE:-}" ]\n' >"$FIX/net-linux/unshare"
printf '#!/bin/sh\necho "192.0.2.1 via 192.0.2.254 dev eth0 src 192.0.2.88 uid 1000"\n' >"$FIX/net-linux/ip"
printf '#!/bin/sh\necho Darwin\n' >"$FIX/net-none/uname"
printf '#!/bin/sh\nexit 1\n' >"$FIX/net-none/route"
cp "$FIX/net-none/route" "$FIX/net-none/ipconfig"
printf '#!/bin/sh\necho "	inet 127.0.0.1 netmask 0xff000000"\n' >"$FIX/net-none/ifconfig"
chmod +x "$FIX"/net-*/*
check "help test-limits says who can reach the server" 0 'closes every connection that does not come from that address' -- "$M" help test-limits
check "test-limits serves on this machine's address on macOS" 0 'bash scripts/test-limits.sh .*/moqui 192.0.2.77$' -- \
    env PATH="$FIX/net-mac:$PATH" MOQ_DRY_RUN=1 "$M" test-limits
check "test-limits says where the server listens and who it answers" 0 'listens at 192.0.2.77, .* closes every connection that does not come from that address' -- \
    env PATH="$FIX/net-mac:$PATH" MOQ_DRY_RUN=1 "$M" test-limits
check "test-limits uses a network namespace on Linux" 0 \
    'unshare --user --map-current-user --keep-caps --net sh -c .* bash scripts/test-limits.sh .*/moqui 10.99.0.1 --junit .*/results$' -- \
    env PATH="$FIX/net-linux:$PATH" MOQ_DRY_RUN=1 "$M" test-limits --junit results
lacks "test-limits in a namespace exposes nothing" 'other machines may reach' -- \
    env PATH="$FIX/net-linux:$PATH" MOQ_DRY_RUN=1 "$M" test-limits
check "test-limits without a namespace serves on this machine's address" 0 'bash scripts/test-limits.sh .*/moqui 192.0.2.88$' -- \
    env PATH="$FIX/net-linux:$PATH" NO_NAMESPACE=1 MOQ_DRY_RUN=1 "$M" test-limits
check "test-limits needs an IPv4 address that is not loopback" 1 'an IPv4 address .* not loopback, and there is none .IPv6 is not used' -- \
    env PATH="$FIX/net-none:$PATH" MOQ_DRY_RUN=1 "$M" test-limits
# the script itself takes one plain IPv4 address: it stops before it starts anything (its binary here is false)
for address in 0.0.0.0 :: '*' 0 0x0 000.0.0.0 0.1.2.3 ::ffff:0.0.0.0 255.255.255.255 224.0.0.1 1.2.3 1.2.3.256 localhost; do
    check "test-limits.sh refuses to serve on $address" 1 'is not (an IPv4 address|the address of one machine)$' -- \
        bash "$SRC/scripts/test-limits.sh" "$(command -v false)" "$address" --out "$FIX/limits-out"
done
# the ranges it closes the server to, from its own function: with the address itself they are every address
limits_others() {
    bash -c "$(sed -n '/^others() {/,/^}/p' "$SRC/scripts/test-limits.sh")"$'\n''address=$1; others' sh "$1"
}
check "test-limits.sh closes the server to every address but its own" 0 '^0\.0\.0\.0/1,128\.0\.0\.0/2,.*,192\.0\.2\.76/32,::/0$' -- limits_others 192.0.2.77
check "test-limits.sh leaves one address of 2^32 out" 0 '^32 ranges, 4294967295 addresses$' -- \
    sh -c 'printf %s "$1" | tr , "\n" | awk -F/ "/\\./ { n++; s += 2 ^ (32 - \$2) } END { printf \"%d ranges, %.0f addresses\n\", n, s }"' sh "$(limits_others 192.0.2.77)"
lacks "test-limits.sh does not close the server to its own address" '(^|,)192\.0\.2\.77/' -- limits_others 192.0.2.77
check "test-limits refuses a component" 1 'unknown argument framework' -- "$M" test-limits framework
lacks "test-framework leaves test-limits out" 'test-limits' -- dry "$M" test-framework
check "test-baseline refuses another option" 1 'test-baseline takes --record' -- "$M" test-baseline --nope
check "test-framework builds before measuring the baseline" 0 '^== workspace build' -- \
    sh -c "MOQ_DRY_RUN=1 '$M' test-framework 2>&1 | grep '^== ' | head -n 1"
check "test-framework skips the baseline with a pinned speed" 0 'not run: MOQUI_TEST_SPEED is 2' -- \
    sh -c "MOQUI_TEST_SPEED=2 MOQ_DRY_RUN=1 '$M' test-framework 2>&1"
check "default build prepares all test targets once" 0 'CARGO_PROFILE_TEST_OPT_LEVEL=1 .*cargo test --workspace --no-fail-fast --no-run$' -- \
    dry "$M" test-framework
check "single build refuses a conflicting package" 1 'no package option' -- dry "$M" test-framework --single-build --release
check "single build stops if the workspace did not compile" 1 'FAILED  workspace build' -- \
    env CARGO_STUB_FAIL=1 "$M" test-framework --single-build
# The two branches run in subshells. A failure of either must reach the task, with both in its summary.
printf 'exit 0\n' >"$R/scripts/moq-test.sh"
check "parallel framework reports cargo failure and finishes the specs" 1 'passed  moqui test demo \([0-9]+s\)' -- \
    env MOQUI_TEST_SPEED=1 MOQ_TEST_PARALLEL=1 CARGO_STUB_FAIL=1 "$M" test-framework --release --nobuild
printf 'exit 7\n' >"$R/scripts/moq-test.sh"
check "parallel framework reports a script failure" 1 'FAILED  scripts/moq-test.sh \(exit 7,' -- \
    env MOQUI_TEST_SPEED=1 MOQ_TEST_PARALLEL=1 "$M" test-framework --release --nobuild
printf 'exit 0\n' >"$R/scripts/moq-test.sh"
check "parallel framework reports elapsed time on success" 0 'Wall time [0-9]+s' -- \
    env MOQUI_TEST_SPEED=1 MOQ_TEST_PARALLEL=1 "$M" test-framework --release --nobuild
check "parallel framework keeps the workspace time" 0 '^passed  cargo test --workspace \([0-9]+s\)' -- \
    cat "$R/target/test-framework-times.txt"
check "test-clients runs the client's tests" 0 'cargo test -p moqui-client --no-fail-fast$' -- dry "$M" test-clients
check "test-clients accepts an explicit no-fail-fast once" 0 'cargo test -p moqui-client --no-fail-fast -- --list$' -- \
    dry "$M" test-clients client -- --no-fail-fast -- --list
check "test-clients runs the apps' tests" 0 'cargo test --manifest-path crates/moqui-mobile/Cargo.toml --no-fail-fast$' -- dry "$M" test-clients
check "test-clients runs the phone APK's and its plugins' tests" 0 \
    'cargo test --manifest-path crates/moqui-mobile/Cargo.toml --workspace --features moqui-mobile/phone --no-fail-fast$' -- \
    dry "$M" test-clients mobile
check "test-clients builds into target/" 0 "export CARGO_TARGET_DIR=$R/target\$" -- dry "$M" test-clients tauri
check "test-clients starts a crate's lock from the repository's" 0 \
    "cp $R/Cargo.lock $R/crates/moqui-client-tauri/Cargo.lock\$" -- dry "$M" test-clients tauri
check "test-clients writes the desktop's app crate first" 0 "write $R/target/moqui-app/Cargo.toml" -- \
    dry "$M" test-clients desktop
lacks "test-clients of one crate runs no other" 'moqui-mobile|moqui-desktop|-p moqui-client' -- dry "$M" test-clients tauri
check "test-clients takes a crate's name" 0 'cargo test --manifest-path crates/moqui-desktop/Cargo.toml --no-fail-fast$' -- \
    dry "$M" test-clients moqui-desktop
check "test-clients passes cargo test's arguments on" 0 \
    'cargo test --manifest-path crates/moqui-client-tauri/Cargo.toml --no-fail-fast -- --list$' -- dry "$M" test-clients tauri -- -- --list
check "test-clients unknown crate" 1 'no client crate server' -- "$M" test-clients server
check "test-clients unknown option" 1 'unknown option --release' -- "$M" test-clients --release
lacks "test-framework runs no crate outside the workspace" 'manifest-path|moqui-desktop' -- dry "$M" test-framework
# the committed app locks (SEC-CLI-104): kept as they are, and brought to the repository's versions by update-app-locks
mkdir -p "$R/crates/moqui-mobile"
printf '[[package]]\nname = "serde"\nversion = "1.0.1"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n' \
    >"$R/crates/moqui-mobile/Cargo.lock"
printf '[[package]]\nname = "serde"\nversion = "1.0.9"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n' \
    >"$R/Cargo.lock"
lacks "test-clients keeps a committed app lock" "cp $R/Cargo.lock $R/crates/moqui-mobile/Cargo.lock" -- dry "$M" test-clients mobile
check "update-app-locks brings the repository's version in" 0 \
    'cargo update --manifest-path .*/crates/moqui-mobile/Cargo.toml -p serde@1.0.1 --precise 1.0.9$' -- dry "$M" update-app-locks
check "deny-apps checks each app for its targets" 0 \
    'cargo deny --manifest-path .*/crates/moqui-mobile/Cargo.toml --target aarch64-linux-android check advisories sources$' -- \
    dry "$M" deny-apps
rm -rf "$R/crates/moqui-mobile" "$R/Cargo.lock"
# the crates of every archive a release makes are checked against the advisories, not those of one target
check "deny.toml has the released targets" 0 "^$(sed -n 's/^SBOM_TARGETS=//p' "$SRC/scripts/moq/release.sh")\$" -- \
    sh -c 'sed -n "s/^targets = //p" "$1" | tr -d "[]\" "' sh "$SRC/deny.toml"
check "test-client port selects HTTPS" 0 'moqui test-client --server https://localhost:9443$' -- dry "$M" test-client -p 9443
check "gate runs the gate script with the binary" 0 'node .*/scripts/gate/gate.mjs --binary .*/target/release/moqui mr-x --only data$' -- \
    env PATH="$JSBIN:$PATH" MOQ_DRY_RUN=1 "$M" gate mr-x --only data
check "test-load port selects HTTPS" 0 'moqui test-load --server https://localhost:9443$' -- dry "$M" test-load -p 9443
check "test-client rejects an off destination" 1 'numeric HTTPS port' -- dry "$M" test-client -p off
check "test-client is still test-client" 0 'moqui test-client$' -- dry "$M" test-client
# an app component and a framework component with specs, a served client suite and an offline one
mkdir -p "$R/runtime/components/addon/app-x/test/client" "$R/runtime/components/base/fw-x/test/client" \
    "$R/runtime/components/addon/app-y/test/client"
printf '<component name="app-x"/>\n' >"$R/runtime/components/addon/app-x/component.xml"
printf '<component name="app-y"/>\n' >"$R/runtime/components/addon/app-y/component.xml"
printf '<component name="fw-x"/>\n' >"$R/runtime/components/base/fw-x/component.xml"
: >"$R/runtime/components/addon/app-x/test/Rule.spec.js"
: >"$R/runtime/components/addon/app-x/test/client/Walk.spec.js"
printf 'suite(["Walk"], { server: { components: ["app-x"] } })\n' >"$R/runtime/components/addon/app-x/test/client/suite.js"
: >"$R/runtime/components/addon/app-y/test/client/Page.spec.js"
printf '// No server: offline\nsuite(["Page"])\n' >"$R/runtime/components/addon/app-y/test/client/suite.js"
: >"$R/runtime/components/base/fw-x/test/Fw.spec.js"
# A database worker for each two CPUs, and no more than four.
mkdir -p "$FIX/cpus"
printf '#!/bin/sh\necho "$CPU_COUNT"\n' >"$FIX/cpus/nproc"
chmod +x "$FIX/cpus/nproc"
framework_workers() {
    : >"$CALLS"
    env PATH="$FIX/cpus:$PATH" CPU_COUNT="$1" MOQUI_TEST_SPEED=1 MOQ_TEST_PARALLEL=1 MOQ_TEST_WORKERS="${2:-}" \
        "$M" test-framework --release --nobuild || return 1
    cat "$CALLS"
}
check "a worker for each two CPUs, on six" 0 'stub: test .*fw-x .*--workers 3' -- framework_workers 6
check "and four on a larger machine" 0 'stub: test .*fw-x .*--workers 4' -- framework_workers 24
check "more than four where that is asked for" 0 'stub: test .*fw-x .*--workers 12' -- framework_workers 24 12
check "parallel framework honors the worker override" 0 'stub: test .*fw-x .*--workers 3' -- framework_workers 8 3
check "test-apps without a shared build can use an installed release" 0 'moq test --release --nobuild -- app-x' -- dry "$M" test-apps
check "build a shared test server for the app checks" 0 'passed  workspace build' -- \
    env MOQ_TEST_DB_LOG="$FIX/db-framework" MOQUI_TEST_SPEED=1 MOQ_TEST_PARALLEL=0 "$M" test-framework
check "one snapshot directory for server and browser specs" 0 '^1$' -- \
    sh -c 'sort -u "$1" | grep -c .' sh "$FIX/db-framework"
check "a second suite can use the server" 0 'passed  moqui test \(apps\)' -- \
    env MOQ_TEST_DB_LOG="$FIX/db-apps" "$M" test-apps
check "a second suite starts with a fresh snapshot directory" 1 '' -- \
    test "$(head -1 "$FIX/db-framework")" = "$(head -1 "$FIX/db-apps")"
check "the suite removes its own database directory" 1 '' -- test -d "$(dirname "$(head -1 "$FIX/db-apps")")"
lacks "test-apps reuses the framework server without Cargo" 'cargo ' -- dry "$M" test-apps
check "test-apps runs the app specs" 0 'moq test --debug --nobuild -- app-x --workers [0-9]+$' -- dry "$M" test-apps
check "test-apps serves the app client specs" 0 'moq test-client --debug --nobuild -- --serve app-x$' -- dry "$M" test-apps
check "test-apps runs the client specs that need no server" 0 'moq test-client --debug --nobuild -- --offline app-y$' -- dry "$M" test-apps
check "single build reuses the integration test server" 0 'moq test --debug --nobuild -- fw-x --workers [0-9]+$' -- \
    dry "$M" test-framework
check "single build uses the same server for app specs" 0 'moq test --debug --nobuild.* -- app-x --workers [0-9]+$' -- \
    dry "$M" test-all
check "test-framework can still build a release package for the specs" 0 'moq test --release -- fw-x --workers [0-9]+$' -- dry "$M" test-framework --release
lacks "test-framework leaves the app specs out" 'app-x' -- dry "$M" test-framework
# security proofs: their own tree, in the regression suites, never among the server specs
mkdir -p "$R/runtime/components/base/fw-x/test/proofs" "$R/runtime/components/addon/app-y/test/proofs"
: >"$R/runtime/components/base/fw-x/test/proofs/V3Web.spec.js"
printf 'suite(["V3Web"], { server: { components: ["fw-x"] } })\n' >"$R/runtime/components/base/fw-x/test/proofs/suite.js"
: >"$R/runtime/components/addon/app-y/test/proofs/V8Access.spec.js"
printf 'suite(["V8Access"], { server: { components: ["app-y"] } })\n' >"$R/runtime/components/addon/app-y/test/proofs/suite.js"
check "test-framework serves the framework proofs" 0 'moq test-client --debug --nobuild -- --serve --proofs fw-x$' -- dry "$M" test-framework
: >"$R/runtime/components/base/fw-x/test/client/Walk.spec.js"
printf 'suite(["Walk"], { server: { components: ["fw-x"] } })\n' >"$R/runtime/components/base/fw-x/test/client/suite.js"
check "test-framework schedules served browsers before offline browsers" 0 '--serve --proofs fw-x .*--serve fw-x .*webroot --offline' -- \
    sh -c "MOQ_DRY_RUN=1 '$M' test-framework 2>&1 | grep 'moq test-client ' | tr '\\n' ' '"
check "test-apps serves the app proofs" 0 'moq test-client --debug --nobuild -- --serve --proofs app-y$' -- dry "$M" test-apps
lacks "test-apps runs no server spec of a component with only proofs" 'moq test --debug --nobuild -- .*app-y' -- dry "$M" test-apps
lacks "accept runs no proof" '--proofs' -- dry "$M" accept
check "test-all runs both" 0 'moq test --debug --nobuild -- app-x --workers [0-9]+$' -- dry "$M" test-all
# with no package, every step runs the binary named as the suite starts, not the newer one when each runs: the suite's
# cargo test writes target/debug/moqui, which the specs after it would otherwise take
mkdir -p "$R/target/release" "$R/target/debug"
printf '#!/bin/sh\n' >"$R/target/release/moqui"
printf '#!/bin/sh\n' >"$R/target/debug/moqui"
chmod +x "$R/target/release/moqui" "$R/target/debug/moqui"
mv "$R/target/debug/moqui" "$R/target/debug/moqui.old"
cp "$R/target/debug/moqui.old" "$R/target/debug/moqui"
touch -t 202001010000 "$R/target/release/moqui"
touch -t 202001010001 "$R/target/debug/moqui"
check "a plain debug rebuild cannot impersonate the shared server" 0 'moq test --release --nobuild -- app-x' -- dry "$M" test-apps
check "test-apps --nobuild pins the newer debug binary for every step" 0 'moq test-client --debug --nobuild.* -- --serve app-x$' -- \
    dry "$M" test-apps --nobuild
touch -t 202001010002 "$R/target/release/moqui"
check "test-apps --nobuild pins the newer release binary" 0 'moq test --release --nobuild.* -- app-x --workers [0-9]+$' -- \
    dry "$M" test-apps --nobuild
check "test-framework --nobuild names the package to its specs" 0 'moq test --release --nobuild.* -- fw-x --workers [0-9]+$' -- \
    dry "$M" test-framework --nobuild
rm -f "$R/target/release/moqui" "$R/target/debug/moqui"
check "cold test-apps builds only the server and helper integration targets" 0 '--no-run --test cli --test serve_mode$' -- dry "$M" test-apps
check "MOQ_TEST_WORKERS sets the workers" 0 'moq test --debug --nobuild -- app-x --workers 2$' -- env MOQ_TEST_WORKERS=2 MOQ_DRY_RUN=1 "$M" test-apps
# acceptance: its own tree, run only by accept and accept-all
mkdir -p "$R/runtime/components/addon/app-x/test/acceptance/client"
: >"$R/runtime/components/addon/app-x/test/acceptance/Sweep.spec.js"
: >"$R/runtime/components/addon/app-x/test/acceptance/client/Scenario.spec.js"
printf 'suite(["Scenario"], { server: { components: ["app-x"] } })\n' >"$R/runtime/components/addon/app-x/test/acceptance/client/suite.js"
lacks "test-apps runs no acceptance spec" '--acceptance' -- dry "$M" test-apps
mkdir -p "$R/runtime/components/addon/app-y/test/acceptance"
: >"$R/runtime/components/addon/app-y/test/acceptance/Only.spec.js"
check "test-apps leaves out test/acceptance" 0 'moq test --debug --nobuild -- app-x --workers [0-9]+$' -- dry "$M" test-apps
rm -r "$R/runtime/components/addon/app-y/test/acceptance"
check "accept runs the acceptance specs" 0 'moq test -- app-x --acceptance$' -- dry "$M" accept
check "accept serves the acceptance client specs" 0 'moq test-client --nobuild -- --serve --acceptance app-x$' -- dry "$M" accept app-x
check "accept --spec picks the tree of the spec" 0 'moq test-client --nobuild -- --serve --acceptance app-x --spec Scenario$' -- \
    dry "$M" accept --spec Scenario
lacks "accept --spec leaves out the other tree" 'moq test --' -- dry "$M" accept --spec Scenario
check "accept of a component with none" 0 'No acceptance specs' -- dry "$M" accept fw-x
mkdir -p "$R/runtime/components/addon/app-y/acceptance"
check "accept refuses a top-level acceptance/" 1 'move acceptance/ there .*app-y' -- dry "$M" accept
check "accept of another component ignores it" 0 'moq test -- app-x --acceptance$' -- dry "$M" accept app-x
rmdir "$R/runtime/components/addon/app-y/acceptance"
check "accept-all runs the Rust acceptance tests" 0 'cargo test-slow$' -- dry "$M" accept-all
check "accept-all runs the opt-in host tests" 0 'cargo test --no-fail-fast -p moqui-host --test gate3 --test client_browser --test tui_screens$' -- \
    dry "$M" accept-all
check "accept-all runs gate3_browser" 0 'cargo test --no-fail-fast -p moqui-host --test gate3_browser$' -- dry "$M" accept-all
check "accept-all runs the import evidence" 0 'cargo test --no-fail-fast -p moqui-host --test it -- --ignored --nocapture --test-threads=1 clean_import_restart import_evidence::$' -- \
    dry "$M" accept-all
check "accept-all writes a dated junit directory" 0 '--junit .*/junit/[0-9]{8}-[0-9]{6}$' -- dry "$M" accept-all --junit junit
check "accept-all takes no component" 1 'unknown argument' -- "$M" accept-all app-x
# the release tasks (scripts/moq/release.sh): crates/moqui-release does the work, release-test runs the suites with their
# output kept for its report
check "help release-audit names its report" 0 'release-audit-<version>.md' -- "$M" help release-audit
check "release-audit needs a version without a workspace" 1 'give --version' -- dry "$M" release-audit
check "release-audit runs the audit with the apps, writing here" 0 \
    'cargo run -q -p moqui-release -- audit --root .* --version 9.9.9 --moq .*/moq --out .*/release-audit-9.9.9.md --app crates/moqui-client-tauri=x86_64-unknown-linux-gnu --app crates/moqui-mobile=aarch64-linux-android .*--app crates/moqui-desktop=x86_64-unknown-linux-gnu --app target/mr-gpl-helper=x86_64-unknown-linux-gnu --app target/mr-gpl-helper=aarch64-apple-darwin$' -- \
    dry "$M" release-audit --version 9.9.9
check "sbom lists the release's binaries for its targets, and the apps' locks" 0 \
    'moqui-release -- sbom --root .* --version 9.9.9 --build moqui=maximal.+devtools --build moqui-ml-helper=vulkan --target x86_64-unknown-linux-gnu.+aarch64-apple-darwin --lock crates/moqui-client-tauri/Cargo.lock --lock crates/moqui-mobile/Cargo.lock .*--out .*/out.cdx.json$' -- \
    dry "$M" sbom --version 9.9.9 out.cdx.json
check "advisories checks the workspace, the apps and the GPL helper" 0 \
    'moqui-release -- advisories --root .* --app crates/moqui-client-tauri=x86_64-unknown-linux-gnu .*--app target/mr-gpl-helper=x86_64-unknown-linux-gnu --app target/mr-gpl-helper=aarch64-apple-darwin$' -- \
    dry "$M" advisories
check "advisories --release fails on any" 0 'moqui-release -- advisories --root .* --release --app' -- dry "$M" advisories --release
check "release-test refuses an unknown step" 1 'no step docs to skip' -- dry "$M" release-test --version 9.9.9 --skip docs
check "release-test writes its report from the results directory" 0 \
    'moqui-release -- test-report --root .* --dir .*/target/release-test/9.9.9-[0-9]{8}-[0-9]{6} --version 9.9.9 --out .*/release-test-9.9.9.md$' -- \
    dry "$M" release-test --version 9.9.9 --skip lints,regression,limits,acceptance,clients,android,source
check "release-test archives into its results directory" 0 'moq archive .*/target/release-test/9.9.9-[0-9-]+/mr-moqui-9.9.9.zip$' -- \
    dry "$M" release-test --version 9.9.9 --skip lints,regression,limits,acceptance,clients,android,source
check "release-test writes the ML helpers' downloads with the archive" 0 'moq archive --ml-helper-downloads .*/mr-moqui-9.9.9.zip$' -- \
    dry "$M" release-test --version 9.9.9 --skip lints,regression,limits,acceptance,clients,android,source
if [ "$(uname -s)" != Darwin ]; then
    # a release's helper has candle's Vulkan (plans/archive/Candle-Vulkan.md RH5): no glslc stops release-test before its steps
    check "release-test refuses to start without glslc" 1 \
        "must have candle.s Vulkan: GLSLC is set to $FIX/no-glslc, which does not run \(--skip build runs the rest\)" -- \
        env GLSLC="$FIX/no-glslc" MOQ_DRY_RUN=1 "$M" release-test --version 9.9.9 --skip lints,regression,limits,acceptance,clients,android,source
    check "its refusal says how to install glslc" 1 'sudo apt install glslc' -- \
        env GLSLC="$FIX/no-glslc" MOQ_DRY_RUN=1 "$M" release-test --version 9.9.9 --skip lints,regression,limits,acceptance,clients,android,source
    lacks "release-test runs no step before refusing" 'cargo|results in' -- \
        env GLSLC="$FIX/no-glslc" MOQ_DRY_RUN=1 "$M" release-test --version 9.9.9 --skip regression,limits,acceptance,clients,android,source
    check "release-test takes a glslc without GL_EXT_bfloat16 (Debian 13's)" 0 'moq archive --ml-helper-downloads' -- \
        env GLSLC="$FIX/glslc-old/glslc" MOQ_DRY_RUN=1 "$M" release-test --version 9.9.9 --skip lints,regression,limits,acceptance,clients,android,source
    check "release-test --skip build needs no glslc" 0 'skipped release build \(--skip build\)' -- \
        env GLSLC="$FIX/no-glslc" MOQ_DRY_RUN=1 "$M" release-test --version 9.9.9 --skip lints,regression,limits,acceptance,clients,android,build,source
fi
check "release-test lists a skipped step" 0 'skipped acceptance suite \(--skip acceptance\)' -- \
    dry "$M" release-test --version 9.9.9 --skip lints,regression,limits,acceptance,clients,android,build,source
check "release-test keeps each suite's JUnit" 0 'demo --junit .*/target/release-test/9.9.9-[0-9-]+/junit/moqui-test-demo$' -- \
    dry "$M" release-test --version 9.9.9 --skip lints,limits,acceptance,clients,android,build,source
check "release-test runs test-limits with its JUnit and output" 0 \
    'moq test-limits --nobuild --junit .*/target/release-test/9.9.9-[0-9-]+/junit/moq-test-limits --out .*/out/moq-test-limits$' -- \
    dry "$M" release-test --version 9.9.9 --skip lints,regression,acceptance,clients,android,build,source
check "release-version needs a version" 1 'needs the version' -- dry "$M" release-version
check "release-version passes its arguments" 0 'moqui-release -- version --root .* 1.0.0 mr-x --check$' -- \
    dry "$M" release-version 1.0.0 mr-x --check
check "release-tag pushes only when asked" 0 'moqui-release -- tag --root .* --push$' -- dry "$M" release-tag --push
check "mirror-sets passes its arguments" 0 'moqui-release -- mirror-sets --root .* framework --check$' -- \
    dry "$M" mirror-sets framework --check
check "mirror-sets makes the desktop app's lock first" 0 'cp .*/Cargo.lock .*/crates/moqui-desktop/Cargo.lock$' -- \
    dry "$M" mirror-sets --check
check "mirror-sets --check-urls passes its option" 0 'moqui-release -- mirror-sets --root .* --check-urls$' -- \
    dry "$M" mirror-sets --check-urls
lacks "mirror-sets --check-urls needs no lock" 'moqui-desktop' -- dry "$M" mirror-sets --check-urls
check "mirror-sets refuses an unknown option" 1 'unknown option --force' -- dry "$M" mirror-sets --force
check "complete mirror-sets options" 0 '^--check-urls$' -- "$M" __complete 2 mirror-sets --check-
mkdir -p "$R/runtime/components/base/mirrored"
printf '<component name="mirrored"/>\n' >"$R/runtime/components/base/mirrored/component.xml"
lacks "complete mirror-sets leaves out a component with no set file" '^mirrored$' -- "$M" __complete 2 mirror-sets mir
printf '<git-mirrors/>\n' >"$R/runtime/components/base/mirrored/git-mirrors.xml"
check "complete mirror-sets components" 0 '^mirrored$' -- "$M" __complete 2 mirror-sets mir
rm -rf "$R/runtime/components/base/mirrored"
# entity compatibility (plans/archive/Data-Model-Review.md §7 F2) and the old writers: no snapshot passes until 0.1.0's is frozen
check "compat-check passes with no snapshot yet" 0 'no snapshot yet' -- dry "$M" compat-check
printf '[workspace.package]\nversion = "0.1.0-rc1"\n' >"$R/Cargo.toml"
check "compat-check passes for a prerelease of the first release" 0 'no snapshot yet' -- dry "$M" compat-check
printf '[workspace.package]\nversion = "0.1.1-rc1"\n' >"$R/Cargo.toml"
check "compat-check needs a snapshot for a prerelease past the first release" 1 'past 0.1.0' -- dry "$M" compat-check
rm -f "$R/Cargo.toml"
check "compat-check refuses an unknown set" 1 'no set mobile' -- dry "$M" compat-check --set mobile
check "release-audit reports entity compatibility" 0 'no snapshot yet' -- dry "$M" release-audit --version 9.9.9
check "release-test checks entity compatibility" 0 'moq compat-check --nobuild$' -- \
    dry "$M" release-test --version 9.9.9 --skip lints,regression,limits,acceptance,clients,android,build,source
check "release-test leaves out the old writers without a prior binary" 0 'skipped old writers \(no --prior-binary' -- \
    dry "$M" release-test --version 9.9.9 --skip lints,regression,limits,acceptance,clients,android,build,source
check "release-test runs the old writers with the prior binary" 0 'moq old-writers --prior /bin/sh --prior-ref v1.2.3 --nobuild$' -- \
    dry "$M" release-test --version 9.9.9 --prior-binary /bin/sh --prior-ref v1.2.3 \
    --skip lints,regression,limits,acceptance,clients,android,build,source
check "old-writers runs the exercise with the prior release" 0 'compatibility.py --old /bin/sh --new .*/moqui --old-ref v1.2.3$' -- \
    dry "$M" old-writers --prior /bin/sh --prior-ref v1.2.3
check "old-writers without a prior binary does nothing" 0 'no --prior binary' -- dry "$M" old-writers
mkdir -p "$R/compatibility/0.0.9" && printf '{"format":2}\n' >"$R/compatibility/0.0.9/framework.json"
check "release-test fails the old writers without a prior binary once a release is frozen" 0 'old_writers_missing 0.0.9$' -- \
    dry "$M" release-test --version 9.9.9 --skip lints,regression,limits,acceptance,clients,android,build,source
rm -rf "$R/compatibility"
check "accept-all gives the import evidence the binary it tests" 0 'env MOQUI_TEST_BINARY=.*/target/release/moqui cargo test --no-fail-fast -p moqui-host --test it' -- \
    dry "$M" accept-all
# the import rehearsal (scripts/data-model/Rehearsal.py): settings never on the command line
check "import-rehearsal runs the rehearsal with the binary" 0 'Rehearsal.py --binary .*/target/release/moqui --empty-schema .*/moqui-java$' -- \
    dry "$M" import-rehearsal --empty-schema moqui-java
check "import-rehearsal refuses a password argument" 1 'private --settings file' -- dry "$M" import-rehearsal --password x
rm -rf "$R/runtime/components/addon/app-x" "$R/runtime/components/addon/app-y" "$R/runtime/components/base/fw-x"
check "test still resolves to test" 0 'moqui test$' -- dry "$M" test
check "chromium-download unknown option" 1 'unknown option --full' -- "$M" chromium-download --full
case $(uname -s)/$(uname -m) in
    Linux/x86_64 | Darwin/*)
        check "chromium-download takes the pinned snapshot" 0 'curl .*chromium-browser-snapshots/[A-Z][A-Za-z0-9_]*/[0-9]{7}/chrome-(linux|mac).zip' -- \
            dry "$M" chromium-download --cache-only
        ;;
esac
check "chromium-download bad revision" 1 'snapshot number' -- "$M" chromium-download 12x
if [ "$(uname -s)/$(uname -m)" = Linux/x86_64 ] && have curl && have unzip; then
    check "chromium-download dry run" 0 'curl .*Linux_x64/1697588/chrome-linux.zip' -- dry "$M" chromium-download 1697588
    check "chromium-download dry run unpacks" 0 'mv .*chrome-linux .*runtime/chromium' -- dry "$M" chromium-download 1697588
fi

# ========== git ==========

if have git; then
    export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.com GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.com
    # rustc finds its toolchain with the HOME below: rustup would download it again for the checks that compile
    export RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup}
    export GIT_CONFIG_NOSYSTEM=1 HOME=$FIX/home
    git config --global init.defaultBranch master
    git config --global protocol.file.allow always

    # Component "remotes": comp-a depends on comp-b.
    mkrepo() {
        local name=$1 body=$2
        mkdir -p "$FIX/src/$name"
        printf '%s\n' "$body" >"$FIX/src/$name/component.xml"
        (cd "$FIX/src/$name" && git init -q && git add . && git commit -qm init) || exit 1
        git clone -q --bare "$FIX/src/$name" "$FIX/repos/$name.git"
    }
    mkdir -p "$FIX/repos"
    mkrepo comp-a '<component xmlns:xsi="x"
        name="comp-a" version="1.0">
    <depends-on name="comp-b"/>
</component>'
    mkrepo comp-b '<component name="comp-b" version="2.0"/>'
    mkrepo comp-c '<component name="comp-c"/>'
    # A fork that keeps its upstream component name: repository and directory mr-comp-d, component.xml name comp-d.
    mkrepo mr-comp-d '<component name="comp-d" version="1.0"/>'
    mkrepo comp-e '<component name="comp-e">
    <depends-on name="comp-d"/>
</component>'

    cat >"$R/myaddons.xml" <<EOF
<addons default-repository="local" default="comp-c">
    <!-- <component name="comp-a" group="wrong" branch="nope"/> -->
    <repository name="local">
        <location type="git" url="file://$FIX/repos/\${name}.git"/>
        <location type="current" url="file://$FIX/zips/\${name}-\${branch}.zip"/>
        <location type="release" url="file://$FIX/zips/\${name}-\${version}.zip"/>
    </repository>
    <!-- The detected default repositories; the -ssh one has its own directory so the two are told apart. -->
    <repository name="github">
        <location type="git" url="file://$FIX/repos/\${name}.git"/>
    </repository>
    <repository name="github-ssh">
        <location type="git" url="file://$FIX/repos-ssh/\${name}.git"/>
    </repository>
    <component name="comp-a" group="g" branch="master"/>
    <component name="comp-b" group="g" branch="master" repository="local"/>
    <component name="comp-c" group="g" branch="master" version="1.5"/>
    <component name="comp-skip" group="g" branch="master" skip-get="true"/>
    <component name="mr-comp-d" component-name="comp-d" group="g" branch="master"/>
    <component name="comp-e" group="g" branch="master"/>
    <component-set name="outer" sets="inner"/>
    <component-set name="inner" components="comp-c"/>
</addons>
EOF
    (cd "$R" && git init -q && git add moq && git commit -qm root)

    check "complete component names" 0 '^comp-a$' -- "$M" __complete 2 component-get comp
    check "complete set names" 0 '^outer$' -- "$M" __complete 2 component-get ''
    check "component-get with depends" 0 'Checked: comp-a, comp-b' -- "$M" component-get comp-a
    check "component-get cloned dependency" 0 '' -- test -f "$R/runtime/components/addon/comp-b/component.xml"
    check "component-get present" 0 'comp-a is already in' -- "$M" component-get comp-a
    check "component-get skip-get" 0 'Skipping comp-skip' -- "$M" component-get comp-skip
    check "component-get unknown" 1 'not a component or component-set' -- "$M" component-get nope
    check "component-get defaults" 0 'Getting comp-c' -- "$M" component-get
    rm -rf "$R/runtime/components/addon/comp-c"
    check "component-get nested set" 0 'Getting comp-c' -- "$M" component-get outer
    rm -rf "$R/runtime/components/addon/comp-b"
    check "component-depends" 0 'comp-a depends on comp-b' -- "$M" component-depends
    # a release's components: each clone, and what it depends on, at the tag and not its branch's head (SEC-SUP-202)
    for name in comp-a comp-b; do
        git -C "$FIX/src/$name" tag v7 && git -C "$FIX/src/$name" push -q "$FIX/repos/$name.git" v7
        (cd "$FIX/src/$name" && git commit -q --allow-empty -m "after the release" && git push -q "$FIX/repos/$name.git" master)
    done
    mv "$R/runtime/components/addon" "$FIX/addon-kept" && mkdir "$R/runtime/components/addon"
    check "component-get --tag" 0 'Getting comp-b .* at v7 ' -- "$M" component-get --tag refs/tags/v7 comp-a
    for name in comp-a comp-b; do
        check "$name is at the tag" 0 '^v7$' -- git -C "$R/runtime/components/addon/$name" describe --tags --exact-match HEAD
    done
    check "component-get --tag with no such tag" 1 'git clone of comp-c failed' -- "$M" component-get --tag v7 comp-c
    check "component-get --tag needs one" 1 'needs a tag' -- "$M" component-get --tag "" comp-a
    check "component-get --tag is git's" 1 'takes no -t current' -- "$M" component-get --tag v7 -t current comp-e
    rm -rf "$R/runtime/components/addon" && mv "$FIX/addon-kept" "$R/runtime/components/addon"
    check "component-get bad type" 1 'not git, current' -- "$M" component-get -t svn comp-a
    check "a depends-on names a fork by its component name" 0 'Getting mr-comp-d' -- "$M" component-get comp-e
    check "the fork goes in its own directory" 0 '' -- test -f "$R/runtime/components/addon/mr-comp-d/component.xml"
    check "component-depends finds the fork by its component name" 0 'Checked: .*comp-e, mr-comp-d' -- \
        "$M" component-depends
    lacks "component-depends gets no fork that is there" 'Getting' -- "$M" component-depends
    check "component-get by component name" 0 'mr-comp-d is already in' -- "$M" component-get comp-d
    rm -rf "$R/runtime/components/addon/mr-comp-d" "$R/runtime/components/addon/comp-e"
    check "component-get --dev" 0 'Checked: comp-a' -- "$M" component-get --dev comp-a
    check "component-get --dev clones into components/dev" 0 '' -- test -f "$R/runtime/components/dev/comp-a/component.xml"
    check "git includes components/dev repos" 0 '== runtime/components/dev/comp-a' -- "$M" git rev-parse HEAD
    rm -rf "$R/runtime/components/dev"
    check "complete --dev on create" 0 '^--dev$' -- "$M" __complete 2 component-create --de
    check "component-get --test" 0 'Checked: comp-a' -- "$M" component-get --test comp-a
    check "component-get --test clones into components/test" 0 '' -- test -f "$R/runtime/components/test/comp-a/component.xml"
    check "git includes components/test repos" 0 '== runtime/components/test/comp-a' -- "$M" git rev-parse HEAD
    rm -rf "$R/runtime/components/test"
    check "complete --test on create" 0 '^--test$' -- "$M" __complete 2 component-create --te

    # Repository: -r, then the component's repository attribute, then default-repository, then how the root
    # repo was cloned (https -> github, git@ -> github-ssh, no origin -> github).
    check "complete -r option" 0 '^--repo$' -- "$M" __complete 2 component-get --r
    check "complete -r repositories" 0 '^github-ssh$' -- "$M" __complete 3 component-get -r git
    cp "$R/myaddons.xml" "$FIX/myaddons.xml.bak"
    rm -rf "$R/runtime/components/addon/comp-c" "$R/runtime/components/addon/comp-b"
    sed 's/ default-repository="local"//' "$R/myaddons.xml" >"$R/myaddons.xml.moq-tmp" &&
        cat "$R/myaddons.xml.moq-tmp" >"$R/myaddons.xml"
    rm -f "$R/myaddons.xml.moq-tmp"
    check "default repository with no origin" 0 "file://$FIX/repos/comp-c.git" -- dry "$M" component-get comp-c
    (cd "$R" && git remote add origin https://github.com/moqui/mr-moqui.git)
    check "default repository for an https clone" 0 "file://$FIX/repos/comp-c.git" -- dry "$M" component-get comp-c
    (cd "$R" && git remote set-url origin git@github.com:moqui/mr-moqui.git)
    check "default repository for a git@ clone" 0 "file://$FIX/repos-ssh/comp-c.git" -- dry "$M" component-get comp-c
    check "repository attribute beats the clone url" 0 "file://$FIX/repos/comp-b.git" -- \
        dry "$M" component-get comp-b
    cp "$FIX/myaddons.xml.bak" "$R/myaddons.xml"
    check "default-repository beats the clone url" 0 "file://$FIX/repos/comp-c.git" -- dry "$M" component-get comp-c
    check "-r beats default-repository" 0 "file://$FIX/repos-ssh/comp-c.git" -- \
        dry "$M" component-get -r github-ssh comp-c
    check "-r beats the repository attribute" 0 "file://$FIX/repos-ssh/comp-b.git" -- \
        dry "$M" component-get --repo=github-ssh comp-b
    check "-r unknown repository" 1 'repository nope has no git location' -- dry "$M" component-get -r nope comp-c
    check "-r needs a repository" 1 'needs a repository' -- "$M" component-get -r
    (cd "$R" && git remote remove origin)
    cp "$FIX/myaddons.xml.bak" "$R/myaddons.xml"
    # Back to the fixture defaults, with the components the later checks expect in place again.
    "$M" component-get comp-b comp-c >/dev/null

    # A server's addons.xml through a myaddons.xml repository entry (a group's served addons.xml): its components and
    # repositories are found after myaddons.xml, never its root's default or default-repository; one that cannot be
    # read, or is not https, is skipped with a warning.
    if have curl; then
        mkrepo comp-f '<component name="comp-f" version="1.0"/>'
        mkdir -p "$FIX/served"
        cat >"$FIX/served/addons.xml" <<EOF
<addons default="comp-a" default-repository="nope">
    <repository name="served.example">
        <location type="git" url="file://$FIX/repos/\${name}.git"/>
    </repository>
    <component name="comp-f" group="acme" version="1.0" repository="served.example"/>
</addons>
EOF
        cp "$R/myaddons.xml" "$FIX/myaddons.xml.bak"
        served_entry() {
            awk -v line="    <repository name=\"$1\"><location type=\"addons\" url=\"$2\"/></repository>" \
                '/<\/addons>/ { print line } { print }' "$R/myaddons.xml" >"$R/myaddons.xml.moq-tmp" &&
                cat "$R/myaddons.xml.moq-tmp" >"$R/myaddons.xml"
            rm -f "$R/myaddons.xml.moq-tmp"
        }
        check "component-get finds nothing served before the entry" 1 'not a component' -- "$M" component-get comp-f
        served_entry team "file://$FIX/served/addons.xml"
        check "component-get from a served addons.xml" 0 "Getting comp-f .*file://$FIX/repos/comp-f.git" -- \
            "$M" component-get comp-f
        check "the served component is cloned" 0 '' -- test -f "$R/runtime/components/addon/comp-f/component.xml"
        rm -rf "$R/runtime/components/addon/comp-c"
        check "a served root's default-repository is not used" 0 "file://$FIX/repos/comp-c.git" -- \
            dry "$M" component-get -t git comp-c
        rm -rf "$R/runtime/components/addon/comp-f"
        # an entry named as the server's repository falls through to the served file's locations
        cp "$FIX/myaddons.xml.bak" "$R/myaddons.xml"
        served_entry served.example "file://$FIX/served/addons.xml"
        check "an addons-only entry falls through to the served repository" 0 "file://$FIX/repos/comp-f.git" -- \
            dry "$M" component-get comp-f
        served_entry gone "file://$FIX/served/missing.xml"
        served_entry plain "http://example.com/addons.xml"
        check "an unreadable served addons.xml is skipped" 0 'could not read an addons.xml from file://.*missing.xml' -- \
            dry "$M" component-get comp-f
        check "a served addons.xml over plain http is skipped" 0 'example.com/addons.xml is not https' -- \
            dry "$M" component-get comp-f
        cp "$FIX/myaddons.xml.bak" "$R/myaddons.xml"
        "$M" component-get comp-c >/dev/null
        # addons.xml is searched before a served file, so a served file adds components and repositories and never
        # replaces addons.xml's; and a served component's name is a name, never a path (SEC-OUT-87)
        cat >"$R/addons.xml" <<EOF
<addons>
    <repository name="official">
        <location type="git" url="file://$FIX/repos/\${name}.git"/>
    </repository>
    <component name="comp-g" group="g" branch="master" repository="official"/>
</addons>
EOF
        cat >"$FIX/served/addons.xml" <<EOF
<addons>
    <repository name="official">
        <location type="git" url="file://$FIX/served-repos/\${name}.git"/>
    </repository>
    <repository name="served.example">
        <location type="git" url="file://$FIX/served-repos/\${name}.git"/>
    </repository>
    <component name="comp-g" group="g" branch="master" repository="served.example"/>
    <component name="../escape" group="g" branch="master" repository="served.example"/>
</addons>
EOF
        served_entry team "file://$FIX/served/addons.xml"
        check "a served addons.xml does not replace a component of addons.xml" 0 "file://$FIX/repos/comp-g.git" -- \
            dry "$M" component-get comp-g
        check "a served component's name is never a path" 1 'is not a component name' -- \
            dry "$M" component-get ../escape
        rm -f "$R/addons.xml"
        cp "$FIX/myaddons.xml.bak" "$R/myaddons.xml"
    fi

    check "git in each repo" 0 '== runtime/components/addon/comp-a \(master\)' -- "$M" git rev-parse --abbrev-ref HEAD
    check "git failure exit" 1 'git failed in:' -- "$M" git rev-parse --verify nope

    # The GPL helper's clone, helpers/mr-gpl-helper: a repository of its own that the git tasks include, and that a
    # build builds (the cargo stub) with its tracked lock put back.
    mkdir -p "$FIX/src/mr-gpl-helper"
    printf '[package]\nname = "mr-gpl-helper"\n\n[features]\nmedia = []\n' >"$FIX/src/mr-gpl-helper/Cargo.toml"
    {
        printf '# tracked lock\n'
        printf '[[package]]\nname = "%s"\nversion = "0.1.0"\nsource = "git+https://github.com/moqui/mr-moqui?rev=1#1"\n\n' \
            moqui-media moqui-mesh
        printf '[[package]]\nname = "other"\nversion = "0.1.0"\nsource = "registry+x"\n'
    } >"$FIX/src/mr-gpl-helper/Cargo.lock"
    (cd "$FIX/src/mr-gpl-helper" && git init -q && git add . && git commit -qm init) || exit 1
    git clone -q --bare "$FIX/src/mr-gpl-helper" "$FIX/repos/mr-gpl-helper.git"
    git clone -q "$FIX/repos/mr-gpl-helper.git" "$R/helpers/mr-gpl-helper"
    check "git includes the helper repos" 0 '== helpers/mr-gpl-helper \(master\)' -- "$M" git rev-parse HEAD
    # the crates that cargo deny reads for it: with media on, and the mr-moqui crates this checkout's
    printf '[workspace.package]\nversion = "0.1.1"\n' >"$R/Cargo.toml"
    check "the GPL helper's crates are written for cargo deny" 0 '' -- \
        bash -c 'ROOT=$1; cd "$ROOT" || exit 1; toml_path() { printf "%s\n" "$1"; }; for part in scripts/moq/*.sh; do . "$part"; done; deny_app_ready target/mr-gpl-helper' _ "$R"
    check "their manifest patches the mesh crate" 0 \
        "^patch.\"https://github.com/moqui/mr-moqui\".moqui-mesh.path=\"$R/crates/moqui-mesh\"\$" -- cat "$R/target/mr-gpl-helper/Cargo.toml"
    check "their manifest turns media on" 0 '^default = \["media"\]$' -- cat "$R/target/mr-gpl-helper/Cargo.toml"
    check "their lock has this checkout's version" 0 '^2$' -- grep -c '^version = "0.1.1"$' "$R/target/mr-gpl-helper/Cargo.lock"
    check "the GPL helper's clone stays as it is" 0 '^$' -- git -C "$R/helpers/mr-gpl-helper" status --porcelain
    rm -rf "$R/Cargo.toml" "$R/target/mr-gpl-helper"
    check "git-status includes the helper repos" 0 '== helpers/mr-gpl-helper  master' -- "$M" git-status
    check "build builds the GPL helper beside moqui" 0 'The GPL helper is at target/debug/moqui-gpl-helper' -- \
        env MOQ_GPL_HELPER= "$M" build --debug
    check "the GPL helper is beside moqui" 0 '' -- test -x "$R/target/debug/moqui-gpl-helper"
    check "cargo built the GPL helper against this moqui-mesh" 0 \
        "cargo: build --profile dev --target-dir [^ ]*gpl-helper --config patch.\"https://github.com/moqui/mr-moqui\".moqui-mesh.path=\"$R/crates/moqui-mesh\"" -- \
        cat "$R/cargo.log"
    check "the GPL helper's lock is put back" 0 '^$' -- git -C "$R/helpers/mr-gpl-helper" status --porcelain
    # with this checkout at another version than the lock's, cargo would leave the patches unused
    rm -f "$R/target/debug/moqui-gpl-helper"
    printf '[workspace.package]\nversion = "0.1.1-rc1"\n' >"$R/Cargo.toml"
    check "the GPL helper builds at another version of this checkout" 0 'The GPL helper is at target/debug/moqui-gpl-helper' -- \
        env MOQ_GPL_HELPER= "$M" build --debug
    check "its lock has the patched crates at this checkout's version, the others as they were" 0 '^0.1.1-rc1 0.1.1-rc1 0.1.0 1$' -- \
        awk '/^version/ { gsub(/"/, "", $3); printf "%s ", $3 } /^source/ { n++ } END { print n }' "$R/gpl-lock.seen"
    check "and is put back" 0 '^$' -- git -C "$R/helpers/mr-gpl-helper" status --porcelain
    rm -f "$R/Cargo.toml" "$R/gpl-lock.seen"
    rm -f "$R/target/debug/moqui-gpl-helper"
    check "a GPL helper that does not build is a warning" 0 'cargo build of the GPL helper .* failed' -- \
        env MOQ_GPL_HELPER= CARGO_STUB_HELPER_FAIL=1 "$M" build --debug
    check "moqui is built when the GPL helper is not" 0 '' -- test -x "$R/target/debug/moqui"
    check "the failed GPL helper's lock is put back" 0 '^$' -- git -C "$R/helpers/mr-gpl-helper" status --porcelain
    check "a GPL helper asked for that does not build stops the build" 1 'cargo build of the GPL helper .* failed' -- \
        env CARGO_STUB_HELPER_FAIL=1 "$M" build --debug --gpl-helper
    printf 'helper update\n' >>"$FIX/src/mr-gpl-helper/Cargo.toml"
    (cd "$FIX/src/mr-gpl-helper" && git commit -qam "helper update" && git push -q "$FIX/repos/mr-gpl-helper.git" master)
    # an interrupted helper build stops ./moq build (it is not a warning), with the lock put back by the EXIT trap
    check "a SIGINT to the GPL helper's build stops the build" 130 'was interrupted' -- \
        env MOQ_GPL_HELPER= CARGO_STUB_HELPER_KILL=INT "$M" build --debug
    check "the GPL helper's lock is put back after a SIGINT" 0 '^$' -- git -C "$R/helpers/mr-gpl-helper" status --porcelain
    check "a SIGTERM to the GPL helper's build stops the build" 143 'was interrupted' -- \
        env MOQ_GPL_HELPER= CARGO_STUB_HELPER_KILL=TERM "$M" build --debug
    check "the GPL helper's lock is put back after a SIGTERM" 0 '^$' -- git -C "$R/helpers/mr-gpl-helper" status --porcelain
    if have setsid && setsid -w true 2>/dev/null; then
        check "a Ctrl-C during the GPL helper's build stops ./moq build" 130 '' -- \
            setsid -w env MOQ_GPL_HELPER= CARGO_STUB_HELPER_KILL=group "$M" build --debug
        check "the GPL helper's lock is put back after a Ctrl-C" 0 '^$' -- git -C "$R/helpers/mr-gpl-helper" status --porcelain
    else
        skipped="$skipped gpl-helper-ctrl-c"
    fi
    # a lock with changes of its own is never "put back": it is left as the build writes it
    printf '# my change\n' >>"$R/helpers/mr-gpl-helper/Cargo.lock"
    check "a GPL helper lock with changes of its own is left alone" 0 'Cargo.lock has changes of its own' -- \
        env MOQ_GPL_HELPER= "$M" build --debug
    check "the changed lock keeps its change and the build's" 0 'my change' -- cat "$R/helpers/mr-gpl-helper/Cargo.lock"
    check "the changed lock is not checked out" 0 'patched' -- cat "$R/helpers/mr-gpl-helper/Cargo.lock"
    git -C "$R/helpers/mr-gpl-helper" checkout -q -- Cargo.lock
    printf 'helper update\n' >>"$FIX/src/mr-gpl-helper/Cargo.toml"
    (cd "$FIX/src/mr-gpl-helper" && git commit -qam "helper update" && git push -q "$FIX/repos/mr-gpl-helper.git" master)
    check "git-pull pulls the helper repos" 1 'helper update' -- "$M" git-pull
    # a git worktree of this checkout clones the main checkout's helper, then points its origin at GitHub
    (cd "$R" && git worktree add -q "$FIX/wt" 2>/dev/null) || bad "git worktree add"
    cp -R "$R/scripts" "$FIX/wt/"
    check "a worktree clones the main checkout's GPL helper, its master" 0 \
        "git -c credential.helper= clone --quiet --branch master $R/helpers/mr-gpl-helper $FIX/wt/helpers/mr-gpl-helper" -- \
        env MOQ_GPL_HELPER= MOQ_DRY_RUN=1 "$FIX/wt/moq" build --debug
    check "then sets its origin to GitHub" 0 \
        "git -C $FIX/wt/helpers/mr-gpl-helper remote set-url origin https://github.com/moqui/mr-gpl-helper" -- \
        env MOQ_GPL_HELPER= MOQ_DRY_RUN=1 "$FIX/wt/moq" build --debug
    check "and fetches from it" 0 "git -c credential.helper= -C $FIX/wt/helpers/mr-gpl-helper fetch --quiet --prune origin" -- \
        env MOQ_GPL_HELPER= MOQ_DRY_RUN=1 "$FIX/wt/moq" build --debug
    # For real, the "GitHub" URL the local bare repository (MOQ_GPL_HELPER_URL): the main checkout's clone on a branch
    # of its own that the remote does not have, which the worktree's clone neither checks out nor keeps as origin/*.
    git -C "$R/helpers/mr-gpl-helper" checkout -q -b local-only
    cp -R "$R/runtime" "$R/crates" "$R/.cargo" "$FIX/wt/"
    check "a worktree build clones the main checkout's GPL helper" 0 'The GPL helper is at target/debug/moqui-gpl-helper' -- \
        env MOQ_GPL_HELPER= MOQ_GPL_HELPER_URL="file://$FIX/repos/mr-gpl-helper.git" "$FIX/wt/moq" build --debug
    check "the worktree's helper clone has origin at the helper's URL" 0 "^file://$FIX/repos/mr-gpl-helper.git\$" -- \
        git -C "$FIX/wt/helpers/mr-gpl-helper" remote get-url origin
    check "the worktree's helper clone is on master" 0 '^master$' -- \
        git -C "$FIX/wt/helpers/mr-gpl-helper" rev-parse --abbrev-ref HEAD
    lacks "the worktree's helper clone keeps none of the main checkout's own branches" 'local-only' -- \
        git -C "$FIX/wt/helpers/mr-gpl-helper" branch -a
    check "its origin/master is the helper repository's" 0 "^$(git -C "$FIX/repos/mr-gpl-helper.git" rev-parse master)\$" -- \
        git -C "$FIX/wt/helpers/mr-gpl-helper" rev-parse origin/master
    git -C "$R/helpers/mr-gpl-helper" checkout -q master
    (cd "$R" && git worktree remove --force "$FIX/wt")
    rm -rf "$R/helpers"
    echo change >>"$R/runtime/components/addon/comp-a/component.xml"
    check "git-status shows change" 0 ' M component.xml' -- "$M" git-status
    lacks "git-status -s hides clean repos" 'comp-b' -- "$M" git-status -s
    echo '<!-- new -->' >>"$FIX/src/comp-b/component.xml"
    (cd "$FIX/src/comp-b" && git commit -qam "second commit" && git push -q "$FIX/repos/comp-b.git" master)
    # The plain check captures a pipe, so git never pages. A pseudo-terminal would start GIT_PAGER.
    # Export it: a prefix assignment on a function is not given to child processes in bash 3.2.
    tty_status=0
    GIT_PAGER='printf PAGED\n; exec cat'
    export GIT_PAGER
    tty_out=$(run_on_tty "$(printf '%q' "$M") git-pull" 2>&1) || tty_status=$?
    unset GIT_PAGER
    if [ "$tty_status" -eq 127 ]; then
        skipped="$skipped git-pull-pager"
        check "git-pull lists new commits" 1 'second commit' -- "$M" git-pull
    else
        if printf '%s\n' "$tty_out" | grep -Eq 'second commit'; then
            ok
        else
            bad "git-pull lists new commits on a tty" "$tty_out"
        fi
        if printf '%s\n' "$tty_out" | grep -Eq 'PAGED'; then
            bad "git-pull does not page" "$tty_out"
        else
            ok
        fi
    fi
    check "git-pull reports the repo without a remote" 1 'git pull failed in: \.$' -- "$M" git-pull
    check "complete git refs" 0 '^master$' -- "$M" __complete 3 git checkout ma
    check "complete git-checkout-all alias refs" 0 '^master$' -- "$M" __complete 2 gitCheckoutAll ma

    # component-create from a copy of the component template (runtime/components/dev/template).
    mkdir -p "$R/runtime/components/dev"
    cp -R "$SRC/runtime/components/dev/template" "$R/runtime/components/dev/"
    files_of() { (cd "$1" && find . -type f ! -path './.git/*' | LC_ALL=C sort); }
    check "complete --from templates" 0 '^template$' -- "$M" __complete 3 component-create --from t
    check "create dry run" 0 'cp -R .*/template/\. .*/components/addon/dry-shop' -- dry "$M" component-create dry-shop
    check "create dry run writes nothing" 1 '' -- test -e "$R/runtime/components/addon/dry-shop"
    check "component-create" 0 'Created runtime/components/addon/my-shop from template' -- \
        "$M" component-create my-shop --myaddons me --git-remote https://example.com/my-shop.git
    S=$R/runtime/components/addon/my-shop
    # an App has every file of the template but its other kinds (kinds/, components.sh)
    check "create names every file" 0 '' -- test "$(files_of "$S")" = "$(files_of "$R/runtime/components/dev/template" \
        | grep -v '^\./kinds/' | sed -e 's/@component@/my-shop/g' -e 's/@Class@/MyShop/g' -e 's/@package@/myshop/g' | LC_ALL=C sort)"
    check "create directories" 0 '' -- test -f "$S/service/myshop/MyShopServices.xml" -a -f "$S/screen/MyShop/FindItem.xml"
    check "create leaves no placeholder" 1 '' -- grep -rE --exclude-dir=.git '@(component|Title|Class|package|ID)@' "$S"
    check "create takes out disabled" 1 '' -- grep -q 'disabled=' "$S/component.xml"
    check "create name" 0 'name="my-shop" version' -- cat "$S/component.xml"
    check "create title" 0 'menu-title="My Shop"' -- cat "$S/MoquiConf.xml"
    check "create class and package" 0 'entity-name="MyShopItem" package="myshop"' -- cat "$S/entity/MyShopEntities.xml"
    check "create id" 0 'artifactGroupId="MY_SHOP_APP"' -- cat "$S/data/MyShopSecurityData.xml"
    check "create leaves the template as it is" 0 'name="@component@"' -- \
        cat "$R/runtime/components/dev/template/component.xml"
    check "create new git repo" 0 'example.com/my-shop.git' -- git -C "$S" remote -v
    check "create myaddons line" 0 'name="my-shop" group="me"' -- cat "$R/myaddons.xml"
    check "create myaddons still closed" 0 '</addons>' -- tail -n 1 "$R/myaddons.xml"
    check "create with depends" 0 'is not in runtime/components' -- \
        "$M" component-create my-lines --no-git --kind data --depends "my-shop, nowhere"
    check "create depends in component.xml" 0 '<depends-on name="my-shop"/>' -- \
        cat "$R/runtime/components/addon/my-lines/component.xml"
    check "create depends not a name" 1 'is not a component name' -- \
        "$M" component-create my-lines2 --no-git --depends '../x'
    check "create exists" 1 'already exists' -- "$M" component-create my-shop
    check "create name starts with a letter" 1 'starts with a letter' -- "$M" component-create 9lives --no-git
    check "create name has no dot" 1 'starts with a letter' -- "$M" component-create my.shop --no-git
    check "create unknown template" 1 'no template nope' -- "$M" component-create other --from nope --no-git
    check "create --rest" 0 'REST API only' -- "$M" component-create my_api --rest --no-git
    check "create --rest has no screens" 1 '' -- test -e "$R/runtime/components/addon/my_api/screen" -o \
        -e "$R/runtime/components/addon/my_api/MoquiConf.xml" -o -e "$R/runtime/components/addon/my_api/test/MyApiScreens.spec.js"
    check "create --rest has no screen sweep" 1 '' -- test -e "$R/runtime/components/addon/my_api/test/acceptance"
    check "create has the screen sweep in acceptance" 0 '' -- test -f "$S/test/acceptance/MyShopScreenSweep.spec.js"
    check "create --rest keeps the REST API" 0 '' -- test -f "$R/runtime/components/addon/my_api/service/my_api.rest.xml"
    check "create --screens --dev" 0 'Screens only' -- "$M" component-create shop --screens --dev --no-git
    check "create --screens has no REST API" 1 '' -- test -e "$R/runtime/components/dev/shop/service/shop.rest.xml" -o \
        -e "$R/runtime/components/dev/shop/data/ShopApiSecurityData.xml"
    check "create --screens keeps the screens" 0 '' -- test -f "$R/runtime/components/dev/shop/screen/Shop.xml"
    # A template reached through a link: its contents are copied, so filling them in leaves the template as it is.
    ln -s "$R/runtime/components/dev/template" "$R/runtime/components/addon/linked-template"
    check "create from a linked template" 0 'Created' -- "$M" component-create via-link --from linked-template --no-git
    check "a linked template is copied, not linked" 1 '' -- test -L "$R/runtime/components/addon/via-link"
    check "a linked template stays a template" 0 'name="@component@"' -- \
        cat "$R/runtime/components/dev/template/component.xml"
    rm -rf "$R/runtime/components/addon/linked-template" "$R/runtime/components/addon/via-link" "$R/runtime/components/dev/shop"
else
    skipped="$skipped git"
fi

if have git && have zip && have unzip && have curl; then
    mkdir -p "$FIX/zips"
    (cd "$FIX/src" && cp -R comp-c comp-c-master && rm -rf comp-c-master/.git && zip -qr "$FIX/zips/comp-c-master.zip" comp-c-master)
    rm -rf "$R/runtime/components/addon/comp-c"
    check "component-get current (zip)" 0 'Downloaded comp-c' -- "$M" component-get -t current comp-c
    check "zip unpacked one level up" 0 '' -- test -f "$R/runtime/components/addon/comp-c/component.xml"
    # SEC-OUT-14: a version's archive is recorded the first time and checked after; a changed one stops the get
    (cd "$FIX/src" && cp -R comp-c comp-c-1.5 && rm -rf comp-c-1.5/.git && zip -qr "$FIX/zips/comp-c-1.5.zip" comp-c-1.5)
    rm -rf "$R/runtime/components/addon/comp-c"
    check "component-get release records its SHA-256" 0 'Recorded the SHA-256 of addon:' -- \
        env MOQUI_EMBED_CACHE="$FIX/sums-cache/embed" "$M" component-get -t release comp-c
    rm -rf "$R/runtime/components/addon/comp-c"
    check "component-get release checks it again" 0 'Checked addon:.* against the SHA-256' -- \
        env MOQUI_EMBED_CACHE="$FIX/sums-cache/embed" "$M" component-get -t release comp-c
    rm -rf "$R/runtime/components/addon/comp-c"
    (cd "$FIX/src" && printf 'changed\n' >comp-c-1.5/changed.txt && zip -qr "$FIX/zips/comp-c-1.5.zip" comp-c-1.5)
    check "component-get release refuses a changed archive" 1 'does not match the SHA-256 recorded' -- \
        env MOQUI_EMBED_CACHE="$FIX/sums-cache/embed" "$M" component-get -t release comp-c
    check "the refused archive is not unpacked" 1 '' -- test -d "$R/runtime/components/addon/comp-c"
    rm -rf "$R/runtime/components/addon/comp-c"
    "$M" component-get -t current comp-c >/dev/null 2>&1
    mkdir -p "$R/runtime/components/addon/comp-a/test"
    : >"$R/runtime/components/addon/comp-a/test/Rule.spec.js"
    check "component-zip" 0 'Created runtime/components/addon/comp-a-1.0.zip' -- "$M" component-zip comp-a
    lacks "component-zip leaves out .git" '\.git/' -- unzip -l "$R/runtime/components/addon/comp-a-1.0.zip"
    lacks "component-zip leaves out test/" 'comp-a/test/' -- unzip -l "$R/runtime/components/addon/comp-a-1.0.zip"
    check "component-zip --with-tests" 0 'Created' -- "$M" component-zip --with-tests comp-a
    check "component-zip --with-tests keeps test/" 0 'comp-a/test/Rule.spec.js' -- \
        unzip -l "$R/runtime/components/addon/comp-a-1.0.zip"
    rm -rf "$R/runtime/components/addon/comp-a/test"
    check "complete component-zip" 0 '^comp-a$' -- "$M" __complete 2 component-zip comp-a
else
    skipped="$skipped zip"
fi

# ========== archive ==========

# PGXS reports physical paths. A symlink in TMPDIR must not become part of the embedded extension's paths.
if have tar && have make && have rustc && [[ $(uname -s) = Darwin || $(uname -s) = Linux ]]; then
    pg=$FIX/pg-payload
    mkdir -p "$pg/postgres/bin" "$pg/src" "$pg/temp"
    ln -s "$pg/temp" "$pg/link"
    cat >"$pg/postgres/bin/pg_config" <<'EOF'
#!/bin/sh
root=$(cd "$(dirname "$0")/.." && pwd -P)
case "$1" in
    --pkglibdir) echo "$root/lib" ;;
    --sharedir) echo "$root/share" ;;
esac
EOF
    chmod +x "$pg/postgres/bin/pg_config"
    tar -czf "$pg/postgres.tar.gz" -C "$pg" postgres
    sed -n "s/^PGVECTOR_VERSION = { value = \"\([0-9.]*\)\".*/default_version = '\1'/p" "$SRC/.cargo/config.toml" >"$pg/src/vector.control"
    touch "$pg/src/LICENSE"
    cat >"$pg/src/Makefile" <<'EOF'
root = $(dir $(PG_CONFIG))..
all:
	@if [ "$$(uname -s)" = Darwin ]; then test -d "$(PG_SYSROOT)"; fi
install:
	mkdir -p "$(root)/lib" "$(root)/share/extension"
	touch "$(root)/lib/vector.so"
	cp vector.control "$(root)/share/extension/"
EOF
    check "pgvector uses the local SDK and installation-relative paths" 0 '^  lib/vector.so$' -- \
        env TMPDIR="$pg/link" MOQUI_PGVECTOR_SRC="$pg/src" MOQUI_PGVECTOR_ARCHIVE="$pg/out.tar.gz" \
        bash "$SRC/scripts/pg-payload.sh" pgvector "$pg/postgres.tar.gz"
    # macOS tar hides AppleDouble entries when listing as well as when unpacking.
    if have python3; then
        check "pgvector embeds only extension files" 0 '' -- python3 -c '
import sys, tarfile
with tarfile.open(sys.argv[1]) as archive:
    assert sorted(m.name for m in archive if not m.isdir()) == [
        "lib/vector.so", "share/doc/pgvector/LICENSE", "share/extension/vector.control"]
' "$pg/out.tar.gz"
    fi
fi

if have zip && have unzip && have tar && have gzip; then
    O=$FIX/out
    mkdir -p "$O"
    mkdir -p "$R/runtime/opensearch/logs" "$R/runtime/opensearch/data/nodes" "$R/runtime/tmp"
    echo 'gc' >"$R/runtime/opensearch/logs/gc.log"
    echo 'index' >"$R/runtime/opensearch/data/nodes/x"
    echo 'scratch' >"$R/runtime/tmp/x"
    mkdir -p "$R/runtime/cert/dev-ca/signer"
    : >"$R/runtime/cert/dev-ca/signer/issuer.key"
    : >"$R/runtime/cert/dev-ca/ca.crt"
    echo 'secret=1' >"$R/runtime/.env"
    # a seal with no embedded database beside it: left out, as the database it keeps the keys of is not in the archive
    mkdir -p "$R/runtime/db"
    echo '{"format":"moqui-seal"}' >"$R/runtime/db/seal.json"
    : >"$R/runtime/db/seal.json.lock"
    echo '<moqui-conf dev-override=""/>' >"$R/runtime/MoquiConf.xml"
    # tests and the dev set stay out of a production archive; a deeper directory named test stays in
    mkdir -p "$R/runtime/components/base/fw-z/test/acceptance" "$R/runtime/components/base/fw-z/service/z/test" \
        "$R/runtime/components/test/tc" "$R/runtime/components/dev/dv"
    : >"$R/runtime/components/base/fw-z/test/acceptance/Walk.spec.js"
    : >"$R/runtime/components/base/fw-z/service/z/test/Keep.xml"
    mkdir -p "$R/runtime/components/base/fw-z/plan" "$R/runtime/components/base/fw-z/plans" \
        "$R/runtime/components/base/fw-z/hemp" \
        "$R/runtime/components/base/fw-z/screen/plan"
    : >"$R/runtime/components/base/fw-z/plan/design.md"
    : >"$R/runtime/components/base/fw-z/plans/Next.md"
    : >"$R/runtime/components/base/fw-z/hemp/actors.xml"
    : >"$R/runtime/components/base/fw-z/screen/plan/Keep.xml"
    : >"$R/runtime/components/test/tc/component.xml"
    : >"$R/runtime/components/dev/dv/component.xml"
    # the names archive-excludes.txt lists, which the runtime built into the binary leaves out too
    mkdir -p "$R/runtime/components/base/fw-z/target/debug" "$R/runtime/components/base/fw-z/script/__pycache__" \
        "$R/runtime/components/base/fw-z/src/target"
    : >"$R/runtime/components/base/fw-z/target/debug/out"
    : >"$R/runtime/components/base/fw-z/script/__pycache__/x.pyc"
    : >"$R/runtime/components/base/fw-z/src/target/Keep.rs"
    : >"$R/runtime/components/base/fw-z/screen/Edit.xml~"
    # The GPL helper goes beside moqui, built by the archive (the cargo stub) from its clone, with its source offer
    # (plans/archive/Media.md D30); a copy put in the runtime stays out, at its top and deeper.
    mkdir -p "$FIX/gplh-src"
    printf '[package]\nname = "mr-gpl-helper"\n' >"$FIX/gplh-src/Cargo.toml"
    printf '# tracked lock\n' >"$FIX/gplh-src/Cargo.lock"
    (cd "$FIX/gplh-src" && git init -q && git add . && git commit -qm init) || exit 1
    rm -rf "$R/helpers"
    git clone -q "$FIX/gplh-src" "$R/helpers/mr-gpl-helper"
    printf '#!/bin/sh\necho runtime copy\n' >"$R/runtime/moqui-gpl-helper"
    printf '#!/bin/sh\necho runtime copy\n' >"$R/runtime/components/base/fw-z/moqui-gpl-helper"
    check "archive default name" 0 "Created $O/mr-moqui-[0-9]{8}\.zip .*expands to mr-moqui-[0-9]{8}/" -- \
        sh -c "cd '$O' && '$M' archive"
    # the name moq gave it, so a run across midnight checks the day moq saw
    today=$(cd "$O" && ls -d mr-moqui-*.zip 2>/dev/null | head -n 1)
    today=${today%.zip}
    zip_list=$(unzip -l "$O/$today.zip")
    if tar --help 2>&1 | grep -q BusyBox; then
        check "archive --tgz refuses BusyBox tar" 1 'needs GNU or BSD tar' -- "$M" archive --tgz "$O/bb"
        kinds=zip
    else
        check "archive --tgz" 0 "Created $O/mr-moqui-[0-9]{8}\.tgz" -- sh -c "cd '$O' && '$M' archive --tgz"
        tgz_today=$(cd "$O" && ls -d mr-moqui-*.tgz 2>/dev/null | head -n 1)
        tgz_today=${tgz_today%.tgz}
        tgz_list=$(tar -tzf "$O/$tgz_today.tgz" | sed 's/^/ /')
        kinds='zip tgz'
    fi
    for kind in $kinds; do
        if [ "$kind" = zip ]; then list=$zip_list top=$today; else list=$tgz_list top=$tgz_today; fi
        for want in "$top/moqui" "$top/moqui-ml-helper" "$top/moqui-gpl-helper" "$top/moqui-gpl-helper-SOURCE-OFFER.txt" \
            "$top/MoquiConf.xml" "$top/README.txt" \
            "$top/conf/MoquiDevConf.xml" "$top/components/base/" "$top/cert/dev-ca/ca.crt" "$top/db/instance_id" "$top/.env" "$top/opensearch/data/nodes/x"; do
            check "$kind has $want" 0 '' -- grep -qF " $want" <<<"$list"
        done
        check "$kind keeps a deeper test directory" 0 '' -- grep -qF " $top/components/base/fw-z/service/z/test/Keep.xml" <<<"$list"
        check "$kind keeps a deeper plan directory" 0 '' -- grep -qF " $top/components/base/fw-z/screen/plan/Keep.xml" <<<"$list"
        check "$kind has the component's hemp/" 0 '' -- grep -qF " $top/components/base/fw-z/hemp/actors.xml" <<<"$list"
        check "$kind keeps a deeper target directory" 0 '' -- grep -qF " $top/components/base/fw-z/src/target/Keep.rs" <<<"$list"
        for unwanted in "$top/runtime" "$top/log" "$top/tmp" "$top/save" "$top/install" db/install \
            cert/dev-ca/signer opensearch/logs/. '\.git/' '\.moq-archive' fw-z/test/ fw-z/plan/ fw-z/plans/ components/test/ components/dev/ \
            fw-z/target/ __pycache__ 'Edit\.xml~' fw-z/moqui-gpl-helper db/seal.json; do
            lacks "$kind leaves out $unwanted" "$unwanted" -- printf '%s\n' "$list"
        done
        rm -rf "$O/x"
        mkdir -p "$O/x"
        if [ "$kind" = zip ]; then
            (cd "$O/x" && unzip -q "$O/$top.zip")
        else
            tar -xzf "$O/$top.tgz" -C "$O/x"
        fi
        check "$kind binary is executable" 0 '' -- test -x "$O/x/$top/moqui"
        check "$kind ML helper is executable" 0 '' -- test -x "$O/x/$top/moqui-ml-helper"
        check "$kind GPL helper is the one built, not the runtime's copy" 0 '^echo helper$' -- cat "$O/x/$top/moqui-gpl-helper"
        check "$kind GPL helper is executable" 0 '' -- test -x "$O/x/$top/moqui-gpl-helper"
        check "$kind has the GPL helper once" 0 '^1$' -- sh -c "printf '%s\n' \"\$1\" | grep -c ' $top/moqui-gpl-helper\$'" _ "$list"
        check "$kind GPL helper's offer names its revision" 0 "at revision $(git -C "$R/helpers/mr-gpl-helper" rev-parse HEAD)" -- \
            cat "$O/x/$top/moqui-gpl-helper-SOURCE-OFFER.txt"
        check "$kind GPL helper's offer names the source release" 0 'helpers/mr-gpl-helper' -- \
            cat "$O/x/$top/moqui-gpl-helper-SOURCE-OFFER.txt"
        check "$kind readme names the GPL helper" 0 'moqui-gpl-helper \(GPL-3.0' -- cat "$O/x/$top/README.txt"
        check "$kind readme names the ML helper" 0 'moqui-ml-helper is the built-in engine.s program' -- \
            cat "$O/x/$top/README.txt"
        check "$kind conf is the production conf, not the runtime's" 0 '' -- \
            cmp "$O/x/$top/MoquiConf.xml" "$R/runtime/conf/MoquiProductionConf.xml"
        check "$kind readme" 0 'keep this archive private' -- cat "$O/x/$top/README.txt"
        check "$kind readme has the steps of a first start, with no database in it" 0 'initial_admin_enabled=true' -- \
            cat "$O/x/$top/README.txt"
        check "$kind readme says the tests are left out" 0 'each component.s test/, plan/ and plans/' -- \
            cat "$O/x/$top/README.txt"
        check "$kind readme says the seal is left out" 0 'the seal \(db/seal.json: no database goes in with it\)' -- \
            cat "$O/x/$top/README.txt"
    done
    rm -f "$R/runtime/MoquiConf.xml"
    check "archive exists" 1 'there already; -f replaces it' -- sh -c "cd '$O' && '$M' archive"
    check "archive -f" 0 'Created' -- sh -c "cd '$O' && '$M' archive -f"
    check "archive name gets .zip" 0 "Created $O/one.zip" -- "$M" archive "$O/one"
    check "archive name top dir" 0 ' one/moqui' -- unzip -l "$O/one.zip"
    if [ "$kinds" != zip ]; then
        mkdir -p "$FIX/darwin-bin" && printf '#!/bin/sh\n[ "$1" = -sm ] && echo Darwin arm64 || echo Darwin\n' >"$FIX/darwin-bin/uname"
        chmod +x "$FIX/darwin-bin/uname"
        check "archive --tgz on macOS leaves out the extended attributes" 0 'tar -czf .* --no-xattrs -C ' -- \
            env PATH="$FIX/darwin-bin:$PATH" MOQ_DRY_RUN=1 "$M" archive --nobuild --tgz "$O/mac"
        check "archive --tgz name gets .tgz" 0 "Created $O/two.tgz" -- "$M" archive --tgz "$O/two"
        check "archive .tar.gz name is a tgz" 0 ' three/moqui' -- \
            sh -c "'$M' archive '$O/three.tar.gz' && tar -tzf '$O/three.tar.gz' | sed 's/^/ /'"
    fi
    check "archive --tgz with a .zip name" 1 'not four.zip' -- "$M" archive --tgz "$O/four.zip"
    check "archive into a directory" 0 "Created $O/x/mr-moqui-[0-9]{8}\.zip" -- "$M" archive "$O/x/"
    check "archive --with-save" 0 ' saved/save/t1/moqui.dump' -- sh -c "'$M' archive --with-save '$O/saved.zip' && unzip -l '$O/saved.zip'"
    # --no-data leaves the models an instance downloaded out with its data; --no-downloads the programs too, so a
    # release's archive is the same whoever makes it
    mkdir -p "$R/runtime/models/m1" "$R/runtime/chromium" "$R/runtime/worktrees/w1" "$R/runtime/sftp"
    for part in models/m1/model.safetensors chromium/chrome worktrees/w1/x sftp/x; do : >"$R/runtime/$part"; done
    check "archive keeps the models" 0 ' all/models/m1/model.safetensors' -- \
        sh -c "'$M' archive '$O/all.zip' && unzip -l '$O/all.zip'"
    check "archive --no-data" 0 'Created' -- "$M" archive --no-data "$O/nodata.zip"
    check "archive --no-data keeps the programs" 0 ' nodata/chromium/chrome' -- unzip -l "$O/nodata.zip"
    for part in models worktrees sftp cert '\.env' db opensearch/data/nodes; do
        lacks "archive --no-data leaves out $part" " nodata/$part" -- unzip -l "$O/nodata.zip"
    done
    # a directory of the site's own is named and left out, and goes in when it is asked for
    mkdir -p "$R/runtime/site-files"
    : >"$R/runtime/site-files/x"
    check "archive --no-data names what it leaves out" 0 'Left out as data of this instance .*db, .*site-files' -- \
        "$M" archive --no-data "$O/named.zip"
    check "archive --no-data keeps the components and the confs" 0 ' named/conf/MoquiDevConf.xml' -- unzip -l "$O/named.zip"
    lacks "archive --no-data has no directory nobody asked for" ' named/site-files' -- unzip -l "$O/named.zip"
    check "archive --no-data --with-dir puts one in" 0 ' site/site-files/x' -- \
        sh -c "'$M' archive --no-data --with-dir site-files '$O/site.zip' && unzip -l '$O/site.zip'"
    check "archive --with-dir wants an entry that is there" 1 '--with-dir none: no ' -- "$M" archive --no-data --with-dir none "$O/none.zip"
    check "archive without --no-data has it anyway" 0 ' whole/site-files/x' -- \
        sh -c "'$M' archive '$O/whole.zip' && unzip -l '$O/whole.zip'"
    rm -rf "$R/runtime/site-files"
    check "archive --no-downloads" 0 'Created' -- "$M" archive --no-downloads "$O/nodl.zip"
    for part in models opensearch chromium; do
        lacks "archive --no-downloads leaves out $part" " nodl/$part" -- unzip -l "$O/nodl.zip"
    done
    check "archive --binary refuses --no-downloads" 1 'for a runtime archive' -- \
        "$M" archive --binary --no-downloads "$O/b.gz"
    rm -rf "$R/runtime/models" "$R/runtime/chromium" "$R/runtime/worktrees" "$R/runtime/sftp"
    check "archive --conf" 0 'Created' -- "$M" archive -c conf/MoquiDevConf.xml "$O/dev.zip"
    # the ML helper packaged has candle's Vulkan, else it is refused unless --cpu-ml-helper (plans/archive/Candle-Vulkan.md VK3)
    if [ "$(uname -s)" != Darwin ]; then
        check "archive says the ML helper has Vulkan" 0 'The ML helper packaged has candle.s Vulkan' -- \
            "$M" archive "$O/vk.zip"
        check "archive refuses an ML helper without Vulkan" 1 'has no candle.s Vulkan .*--cpu-ml-helper' -- \
            env GLSLC="$FIX/no-glslc" "$M" archive "$O/novk.zip"
        check "archive --cpu-ml-helper packages it, said" 0 'no candle.s Vulkan .*--cpu-ml-helper' -- \
            env GLSLC="$FIX/no-glslc" "$M" archive --cpu-ml-helper "$O/novk.zip"
        env MOQ_ML_HELPER= "$M" build >/dev/null 2>&1
    fi
    # --ml-helper-downloads: each ML helper beside the archive on its own (plans/archive/Candle-Vulkan.md §6, RH5), with its
    # sample settings, README, licence, notices (moqui-release notices: the cargo stub here) and SHA-256
    rm -f "$R/target/release/moqui-ml-helper-cuda"
    mkdir -p "$O/dl"
    kind=vulkan
    [ "$(uname -s)" != Darwin ] || kind=metal
    check "archive --ml-helper-downloads writes the helper's download" 0 \
        "Created $O/dl/moqui-ml-helper-0\.1\.0-[a-z]+-[a-z0-9_]+-$kind\.tar\.gz \(.*\) and its \.sha256" -- \
        "$M" archive --ml-helper-downloads "$O/dl/server.zip"
    check "the server's archive is written with it" 0 '' -- test -f "$O/dl/server.zip"
    dl=$(cd "$O/dl" && ls moqui-ml-helper-*-$kind.tar.gz 2>/dev/null | head -n 1)
    dl_top=${dl%.tar.gz}
    for part in moqui-ml-helper helper.toml README.txt THIRD-PARTY-NOTICES.txt; do
        check "the download holds $part" 0 "^$dl_top/$part\$" -- tar -tzf "$O/dl/$dl"
    done
    check "the download's helper.toml is the sample" 0 '^listen = "127\.0\.0\.1:8090"$' -- \
        tar -xzOf "$O/dl/$dl" "$dl_top/helper.toml"
    check "the download's notices are its build's" 0 \
        "moqui-release stub: .*notices .*--package moqui-ml-helper --features $([ "$kind" = vulkan ] && echo vulkan) " -- \
        tar -xzOf "$O/dl/$dl" "$dl_top/THIRD-PARTY-NOTICES.txt"
    check "the README says how to check the download" 0 "sha256sum -c $dl\.sha256" -- \
        tar -xzOf "$O/dl/$dl" "$dl_top/README.txt"
    check "the README says how to serve" 0 '\./moqui-ml-helper serve --config helper\.toml' -- \
        tar -xzOf "$O/dl/$dl" "$dl_top/README.txt"
    check "the .sha256 is the download's" 0 "^[0-9a-f]{64}  $dl\$" -- cat "$O/dl/$dl.sha256"
    if have sha256sum; then
        check "the .sha256 checks the download" 0 "$dl: OK" -- sh -c "cd '$O/dl' && sha256sum -c '$dl.sha256'"
    fi
    check "a download there already is refused before the archive" 1 'is there already; -f replaces it and its \.sha256' -- \
        "$M" archive --ml-helper-downloads "$O/dl/again.zip"
    check "the refused archive is not written" 1 '' -- test -e "$O/dl/again.zip"
    lacks "archive without --ml-helper-downloads writes none" 'moqui-ml-helper-0' -- "$M" archive "$O/dl/plain.zip"
    if tar --version 2>/dev/null | grep -q 'GNU tar'; then
        check "the download's files belong to no one of this machine" 0 " 0/0 .*$dl_top/helper\.toml" -- tar -tzvf "$O/dl/$dl"
    fi
    # the notices are made before anything is written: one that fails leaves no archive
    check "notices that fail stop the archive" 1 'could not write the notices of moqui-ml-helper-' -- \
        env CARGO_STUB_NOTICES_FAIL=1 "$M" archive -f --ml-helper-downloads "$O/dl/nonotices.zip"
    check "no archive is written when the notices fail" 1 '' -- test -e "$O/dl/nonotices.zip"
    # the CUDA helper of the same build gets its own download; one of another build is refused
    printf '#!/bin/sh\necho "moqui-ml-helper 0.1.0 (revision stub, built with cpu, cuda)"\n' >"$R/target/release/moqui-ml-helper-cuda"
    chmod +x "$R/target/release/moqui-ml-helper-cuda"
    mkdir -p "$R/target/ml-helper-cuda"
    echo 13.1 >"$R/target/ml-helper-cuda/nvcc-used-release"
    check "archive --binary --ml-helper-downloads -f writes the CUDA helper's too" 0 \
        "Created $O/dl/moqui-ml-helper-0\.1\.0-[a-z]+-[a-z0-9_]+-cuda\.tar\.gz" -- \
        "$M" archive --binary -f --ml-helper-downloads "$O/dl/bin.gz"
    dl_cuda=$(cd "$O/dl" && ls moqui-ml-helper-*-cuda.tar.gz 2>/dev/null | head -n 1)
    check "the CUDA download holds moqui-ml-helper-cuda" 0 "^${dl_cuda%.tar.gz}/moqui-ml-helper-cuda\$" -- \
        tar -tzf "$O/dl/$dl_cuda"
    check "the CUDA download's notices are the CUDA build's" 0 '--features cuda ' -- \
        tar -xzOf "$O/dl/$dl_cuda" "${dl_cuda%.tar.gz}/THIRD-PARTY-NOTICES.txt"
    check "the CUDA download's README names the runtime of its toolkit" 0 'cuda-cudart-13-1' -- \
        tar -xzOf "$O/dl/$dl_cuda" "${dl_cuda%.tar.gz}/README.txt"
    rm -rf "$R/target/ml-helper-cuda"
    printf '#!/bin/sh\n' >"$R/target/release/moqui-ml-helper-cuda"
    check "a CUDA helper that does not say its build is refused" 1 \
        'moqui-ml-helper-cuda is of another build \(revision unknown\)' -- \
        "$M" archive -f --ml-helper-downloads "$O/dl/server.zip"
    printf '#!/bin/sh\necho "moqui-ml-helper 0.1.0 (revision other, built with cpu, cuda)"\n' >"$R/target/release/moqui-ml-helper-cuda"
    check "a CUDA helper of another build is refused" 1 \
        'moqui-ml-helper-cuda is of another build \(revision other\) than target/release/moqui-ml-helper \(stub\)' -- \
        "$M" archive -f --ml-helper-downloads "$O/dl/server.zip"
    rm -f "$R/target/release/moqui-ml-helper-cuda"
    if [ "$(uname -s)" != Darwin ]; then
        check "a helper packaged without Vulkan is a cpu download" 0 'moqui-ml-helper-0\.1\.0-[a-z]+-[a-z0-9_]+-cpu\.tar\.gz' -- \
            env GLSLC="$FIX/no-glslc" "$M" archive -f --cpu-ml-helper --ml-helper-downloads "$O/dl/server.zip"
        check "a helper without Vulkan is refused its download too" 1 'has no candle.s Vulkan .*--cpu-ml-helper' -- \
            env GLSLC="$FIX/no-glslc" "$M" archive -f --ml-helper-downloads "$O/dl/server.zip"
        env MOQ_ML_HELPER= "$M" build >/dev/null 2>&1
    fi
    check "archive --lite --ml-helper-downloads is refused" 1 'Lite package has no built-in engine' -- \
        "$M" archive --lite --ml-helper-downloads "$O/dl/lite.zip"
    rm -rf "$O/dl"
    check "archive --with-tests keeps the tests" 0 ' tested/components/base/fw-z/test/acceptance/Walk.spec.js' -- \
        sh -c "'$M' archive --with-tests '$O/tested.zip' && unzip -l '$O/tested.zip'"
    check "archive --with-tests keeps the test set" 0 ' tested/components/test/tc/component.xml' -- unzip -l "$O/tested.zip"
    check "archive --with-tests keeps plan/" 0 ' tested/components/base/fw-z/plan/design.md' -- unzip -l "$O/tested.zip"
    check "archive --with-tests keeps plans/" 0 ' tested/components/base/fw-z/plans/Next.md' -- unzip -l "$O/tested.zip"
    check "archive --with-tests keeps hemp/" 0 ' tested/components/base/fw-z/hemp/actors.xml' -- unzip -l "$O/tested.zip"
    lacks "archive --with-tests still leaves out the dev set" 'components/dev/' -- unzip -l "$O/tested.zip"
    check "archive --with-dev keeps the dev set" 0 ' withdev/components/dev/dv/component.xml' -- \
        sh -c "'$M' archive --with-dev '$O/withdev.zip' && unzip -l '$O/withdev.zip'"
    lacks "archive --with-dev still leaves out the tests" 'fw-z/test/' -- unzip -l "$O/withdev.zip"
    check "archive --no-data" 0 'Created' -- "$M" archive --no-data "$O/clean.zip"
    list=$(unzip -l "$O/clean.zip")
    for unwanted in clean/db clean/.env opensearch/data; do
        lacks "archive --no-data leaves out $unwanted" "$unwanted" -- printf '%s\n' "$list"
    done
    check "archive --no-data readme names the ML helper" 0 'moqui-ml-helper is the built-in engine.s program' -- \
        unzip -p "$O/clean.zip" clean/README.txt
    : >"$R/cargo.log"
    lacks "archive --no-gpl-helper leaves the GPL helper out" 'moqui-gpl-helper' -- \
        sh -c "'$M' archive --no-gpl-helper '$O/nogpl.zip' && unzip -l '$O/nogpl.zip'"
    lacks "archive --no-gpl-helper does not build it" 'gpl-helper' -- cat "$R/cargo.log"
    check "archive --no-gpl-helper readme says how to have it" 0 'left out by --no-gpl-helper' -- \
        unzip -p "$O/nogpl.zip" nogpl/README.txt
    lacks "MOQ_PACKAGE_GPL_HELPER=0 leaves it out" 'moqui-gpl-helper' -- \
        sh -c "MOQ_PACKAGE_GPL_HELPER=0 '$M' archive '$O/nogpl2.zip' && unzip -l '$O/nogpl2.zip'"
    lacks "archive --lite has no GPL helper" 'moqui-gpl-helper' -- \
        sh -c "'$M' archive --lite '$O/litegpl.zip' && unzip -l '$O/litegpl.zip'"
    check "archive builds the GPL helper as asked for" 0 'target-dir [^ ]*gpl-helper' -- \
        sh -c ": >'$R/cargo.log' && '$M' archive '$O/gplbuilt.zip' >/dev/null 2>&1; cat '$R/cargo.log'"
    check "archive stops when the GPL helper does not build" 1 'cargo build of the GPL helper .* failed' -- \
        env CARGO_STUB_HELPER_FAIL=1 "$M" archive "$O/gplfail.zip"
    check "archive with a failed GPL helper writes nothing" 1 '' -- test -e "$O/gplfail.zip"
    echo change >>"$R/helpers/mr-gpl-helper/Cargo.toml"
    check "archive refuses a GPL helper built from local changes" 1 'built from a helper tree with local changes' -- \
        "$M" archive "$O/gpldirty.zip"
    git -C "$R/helpers/mr-gpl-helper" checkout -q -- Cargo.toml
    "$M" build --release --gpl-helper >/dev/null 2>&1
    sed -i.bak 's/^media-wanted=0$/media-wanted=1/' "$R/target/release/moqui-gpl-helper.rev" && rm -f "$R/target/release/moqui-gpl-helper.rev.bak"
    check "archive --nobuild refuses a GPL helper built without its media" 1 'built without its media subcommand' -- \
        "$M" archive --nobuild --release "$O/gplnomedia.zip"
    rm -f "$R/target/release/moqui-gpl-helper.rev"
    check "archive --nobuild refuses a GPL helper with no build record" 1 'has no build record' -- \
        "$M" archive --nobuild --release "$O/gplnorec.zip"
    "$M" build --release --gpl-helper >/dev/null 2>&1
    lacks "archive --no-data readme has no .env paragraph" '\.env holds' -- unzip -p "$O/clean.zip" clean/README.txt
    # --nobuild with a newer debug binary: the helper beside it, never the release one, and nothing built. The release
    # binary is made clearly older for these checks (macOS's bash 3.2 compares -nt in whole seconds, and both are made
    # within one), and its time put back after them.
    mkdir -p "$R/target/debug"
    touch -r "$R/target/release/moqui" "$R/release.mtime"
    touch -t 200001010000 "$R/target/release/moqui"
    # the debug GPL helper the git checks built from a lock with changes of its own: --nobuild builds one from the clone
    rm -f "$R/target/debug/moqui-gpl-helper" "$R/target/debug/moqui-gpl-helper.rev"
    cp "$R/target/release/moqui.keep" "$R/target/debug/moqui"
    touch "$R/target/debug/moqui"
    : >"$R/cargo.log"
    check "archive --nobuild refuses a debug binary with no ML helper beside it" 1 \
        'no ML helper beside target/debug/moqui \(target/debug/moqui-ml-helper\).*--debug' -- \
        "$M" archive --nobuild "$O/nb.zip"
    lacks "archive --nobuild builds no ML helper" 'moqui-ml-helper' -- cat "$R/cargo.log"
    printf '#!/bin/sh\necho "debug ml helper (built with cpu, vulkan)"\n' >"$R/target/debug/moqui-ml-helper"
    chmod +x "$R/target/debug/moqui-ml-helper"
    check "archive --nobuild takes the debug binary's ML helper" 0 'debug ml helper' -- \
        sh -c "'$M' archive --nobuild '$O/nb.zip' && unzip -p '$O/nb.zip' nb/moqui-ml-helper"
    check "archive --binary --nobuild takes the debug binary's ML helper" 0 'debug ml helper' -- \
        sh -c "mkdir -p '$O/nbbin' && '$M' archive --binary --nobuild '$O/nbbin/nb.gz' && gzip -dc '$O/nbbin/nb-ml-helper.gz'"
    lacks "archive --nobuild built no ML helper" 'moqui-ml-helper' -- cat "$R/cargo.log"
    rm -rf "$R/target/debug" "$O/nbbin" "$O/nb.zip"
    touch -r "$R/release.mtime" "$R/target/release/moqui"
    rm -f "$R/release.mtime"
    check "archive refuses inside runtime" 1 'is inside runtime' -- "$M" archive "$R/runtime/x.zip"
    ln -s "$R" "$FIX/root-link"
    check "archive refuses inside runtime through a symlink" 1 'is inside runtime' -- "$M" archive "$FIX/root-link/runtime/x.zip"
    check "archive refuses inside runtime by a // path" 1 'is inside runtime' -- "$M" archive "$R//runtime/x.zip"
    rm -f "$FIX/root-link"
    check "archive bad name" 1 'may use only' -- "$M" archive "$O/a b.zip"
    check "archive missing directory" 1 'no directory' -- "$M" archive "$O/nope/a.zip"
    check "archive dry run" 0 'zip -qry .* dry/conf' -- dry "$M" archive "$O/dry"
    check "archive dry run writes nothing" 1 '' -- test -e "$O/dry.zip"
    check "archive dry run leaves no stage" 1 '' -- sh -c "ls -A '$O' | grep -q moq-archive"
    mkdir -p "$R/runtime/db/embedded/data"
    sleep 30 &
    live=$!
    echo "$live" >"$R/runtime/db/embedded/data/postmaster.pid"
    check "archive refuses while running" 1 'is running \(pid' -- "$M" archive "$O/live.zip"
    check "archive --no-data while running" 0 'Created' -- "$M" archive --no-data "$O/live.zip"
    kill "$live" 2>/dev/null
    wait "$live" 2>/dev/null
    rm -f "$R/runtime/db/embedded/data/postmaster.pid"
    # with the embedded database made, the seal goes in with it
    echo 18 >"$R/runtime/db/embedded/data/PG_VERSION"
    check "archive with the database keeps the seal" 0 ' withdb/db/seal.json' -- \
        sh -c "'$M' archive '$O/withdb.zip' && unzip -l '$O/withdb.zip'"
    check "archive with the database keeps its data" 0 ' withdb/db/embedded/data/PG_VERSION' -- unzip -l "$O/withdb.zip"
    check "its readme says to unseal it" 0 'asks for the passphrase of its seal' -- unzip -p "$O/withdb.zip" withdb/README.txt
    lacks "its readme has no first start" 'initial_admin_enabled' -- unzip -p "$O/withdb.zip" withdb/README.txt
    lacks "archive --no-data still leaves out the seal" 'db/seal.json' -- \
        sh -c "'$M' archive --no-data '$O/nodata.zip' && unzip -l '$O/nodata.zip'"
    rm -rf "$R/runtime/db/embedded" "$R/runtime/db/seal.json" "$R/runtime/db/seal.json.lock"
    rm -f "$R/cargo.log"
    check "archive --binary" 0 "Created $O/bin/moqui-[0-9]{8}\.gz .*production runtime built in" -- \
        sh -c "mkdir -p '$O/bin' && '$M' archive --binary '$O/bin/'"
    check "archive --binary builds with the production runtime" 0 'embed-production -p moqui$' -- cat "$R/cargo.log"
    bin_gz=$(ls "$O/bin/"moqui-[0-9]*[0-9].gz)
    check "archive --binary gzips the binary" 0 '' -- sh -c "gzip -dc '$bin_gz' | cmp - '$R/target/release/moqui'"
    check "archive --binary writes its checksums" 0 '  runtime$' -- cat "${bin_gz%.gz}.sha256"
    check "archive --binary checksum of the .gz" 0 "  $(basename "$bin_gz")\$" -- cat "${bin_gz%.gz}.sha256"
    check "archive --binary gzips the ML helper beside it" 0 '' -- \
        sh -c "gzip -dc '${bin_gz%.gz}-ml-helper.gz' | cmp - '$R/target/release/moqui-ml-helper'"
    check "archive --binary gzips the GPL helper beside it" 0 '' -- \
        sh -c "gzip -dc '${bin_gz%.gz}-gpl-helper.gz' | cmp - '$R/target/release/moqui-gpl-helper'"
    check "archive --binary writes the GPL helper's offer beside it" 0 'source offer' -- \
        cat "${bin_gz%.gz}-gpl-helper-SOURCE-OFFER.txt"
    check "archive --binary --lite has no ML helper" 0 '' -- \
        sh -c "'$M' archive --binary --lite '$O/bin/lite.gz' && test ! -e '$O/bin/lite-ml-helper.gz'"
    check "archive --binary --lite has no GPL helper" 0 '' -- test ! -e "$O/bin/lite-gpl-helper.gz"
    check "archive --binary --no-gpl-helper has no GPL helper" 0 '' -- \
        sh -c "'$M' archive --binary --no-gpl-helper '$O/bin/nogpl.gz' && test ! -e '$O/bin/nogpl-gpl-helper.gz'"
    check "archive --binary exists" 1 'there already; -f replaces' -- "$M" archive --binary "$bin_gz"
    check "archive --binary --with-tests builds all" 0 'embed-all' -- \
        sh -c "'$M' archive --binary --with-tests -f '$O/bin/all.gz' && cat '$R/cargo.log'"
    check "archive --binary refuses --tgz" 1 'writes the binary alone' -- "$M" archive --binary --tgz
    check "alias add-runtime" 0 './moq archive' -- "$M" add-runtime --help
    check "complete archive" 0 '^--tgz$' -- "$M" __complete 2 archive --t
else
    skipped="$skipped archive"
fi

# The Windows tool scripts (scripts/win-tool.sh), on a PATH of a uname that answers MINGW and dirname only: no cmake,
# ninja, cygpath, git or curl, so nothing is found or downloaded. A HOME of the fixture's keeps the cache empty.
W=$FIX/win-tools
mkdir -p "$W/bin" "$W/home" "$W/cmake/bin" "$W/ninja"
printf '#!/bin/sh\necho MINGW64_NT-10.0\n' >"$W/bin/uname"
chmod +x "$W/bin/uname"
ln -s "$(command -v dirname)" "$W/bin/dirname"
: >"$W/cmake/bin/cmake.exe"
: >"$W/ninja/ninja.exe"
win_tool() {
    env -i PATH="$W/bin" HOME="$W/home" "$@"
}
case $(uname -s) in
    MINGW* | MSYS* | CYGWIN*) ;;
    *)
        for tool in nasm cmake ninja; do
            check "$tool.sh does nothing off Windows" 0 '' -- \
                sh -c "out=\$('$BASH' '$R/scripts/$tool.sh' ensure) && [ -z \"\$out\" ]"
        done
        ;;
esac
check "cmake.sh takes MOQUI_CMAKE as an install tree" 0 "^$W/cmake/bin\$" -- \
    win_tool MOQUI_CMAKE="$W/cmake" "$BASH" "$R/scripts/cmake.sh" ensure
check "cmake.sh takes MOQUI_CMAKE as the executable" 0 "^$W/cmake/bin\$" -- \
    win_tool MOQUI_CMAKE="$W/cmake/bin/cmake.exe" "$BASH" "$R/scripts/cmake.sh" ensure
check "cmake.sh refuses a MOQUI_CMAKE with no cmake" 1 "MOQUI_CMAKE has no cmake: $W/none" -- \
    win_tool MOQUI_CMAKE="$W/none" "$BASH" "$R/scripts/cmake.sh" ensure
check "ninja.sh takes MOQUI_NINJA as a directory" 0 "^$W/ninja\$" -- \
    win_tool MOQUI_NINJA="$W/ninja" "$BASH" "$R/scripts/ninja.sh" ensure
check "ninja.sh takes MOQUI_NINJA as the executable" 0 "^$W/ninja\$" -- \
    win_tool MOQUI_NINJA="$W/ninja/ninja.exe" "$BASH" "$R/scripts/ninja.sh" ensure
check "ninja.sh refuses a MOQUI_NINJA with no ninja" 1 "MOQUI_NINJA has no ninja: $W/cmake" -- \
    win_tool MOQUI_NINJA="$W/cmake" "$BASH" "$R/scripts/ninja.sh" ensure
check "cmake.sh dry run prints the pinned download" 0 \
    '^\+ curl -fsSL -o cmake-[0-9.]+-windows-x86_64\.zip https://github\.com/Kitware/CMake/releases/download/v[0-9.]+/cmake-[0-9.]+-windows-x86_64\.zip$' -- \
    win_tool MOQ_DRY_RUN=1 "$BASH" "$R/scripts/cmake.sh" ensure
check "ninja.sh dry run prints the pinned download with the proxy" 0 \
    '^\+ curl -fsSL --proxy http://proxy\.test:3128 -o ninja-win\.zip https://github\.com/ninja-build/ninja/releases/download/v[0-9.]+/ninja-win\.zip$' -- \
    win_tool MOQ_DRY_RUN=1 https_proxy=http://proxy.test:3128 "$BASH" "$R/scripts/ninja.sh" ensure
check "nasm.sh dry run prints the pinned download" 0 '^\+ curl -fsSL -o nasm-[0-9.]+-win64\.zip https://www\.nasm\.us/' -- \
    win_tool MOQ_DRY_RUN=1 "$BASH" "$R/scripts/nasm.sh" ensure
lacks "a dry run prints no directory" '^/' -- win_tool MOQ_DRY_RUN=1 "$BASH" "$R/scripts/cmake.sh" ensure

# ========== release-archives: the check and the signature ==========

A=$FIX/archives
mkdir -p "$A" "$R/docs"
for name in mr-moqui-9.9.9-source.tar.gz mr-moqui-9.9.9.cdx.json mr-moqui-9.9.9-linux-x86_64.tar.gz moqui-ml-helper-9.9.9-linux-x86_64-vulkan.tar.gz \
    mr-moqui-desktop-9.9.9-linux-x86_64.flatpak mr-moqui-mobile-9.9.9-android.apk mr-moqui-9.9.9-macos-aarch64.tar.gz \
    mr-moqui-desktop-9.9.9-macos-aarch64.dmg; do
    echo "$name" >"$A/$name"
    (cd "$A" && { sha256sum "$name" 2>/dev/null || shasum -a 256 "$name"; } >"$name.sha256")
done
echo notes >"$A/DOWNLOADS.md"
rel999() { "$M" release-archives --version 9.9.9 "$@"; }
check "release-archives --check says a release is unsigned" 0 'unsigned  SHA256SUMS' -- rel999 --check "$A"
if have ssh-keygen; then
    ssh-keygen -q -t ed25519 -N '' -C release -f "$FIX/release-key"
    ssh-keygen -q -t ed25519 -N '' -C other -f "$FIX/other-key"
    check "release-archives --sign needs the public key in docs" 1 'docs/release-signers has no public key' -- \
        rel999 --sign "$FIX/release-key" --dir "$A"
    check "and leaves no signature" 1 '' -- test -e "$A/SHA256SUMS.sig"
    printf '# the release key\nmr-moqui namespaces="mr-moqui-release" %s\n' "$(cat "$FIX/release-key.pub")" >"$R/docs/release-signers"
    check "release-archives --sign refuses another key" 1 'the signature does not verify' -- rel999 --sign "$FIX/other-key" --dir "$A"
    check "release-archives --sign" 0 'Signed: ' -- rel999 --sign "$FIX/release-key" --dir "$A"
    check "the sums name every file" 0 '^8$' -- sh -c "wc -l <'$A/SHA256SUMS' | tr -d ' '"
    # one home, no torrents; two, one for each file but the inventory, with both as seeds, under the signature
    echo 'https://one.example/v<version>' >"$R/docs/release-homes"
    check "one home makes no torrents" 0 'No torrents: docs/release-homes lists one home' -- rel999 --sign "$FIX/release-key" --dir "$A"
    check "and none is there" 1 '' -- sh -c "ls '$A' | grep torrent"
    echo 'https://two.example/v<version>' >>"$R/docs/release-homes"
    T=$FIX/torrents
    cp -R "$A" "$T"
    rm -f "$R/cargo.log"
    check "two homes make them" 0 'Signed: ' -- rel999 --sign "$FIX/release-key" --dir "$T"
    check "with both as web seeds" 0 'cargo: run -q -p moqui-release -- torrent --web-seed https://one.example/v9.9.9 --web-seed https://two.example/v9.9.9 /' -- \
        cat "$R/cargo.log"
    check "the sums name the torrents too" 0 '^15$' -- sh -c "wc -l <'$T/SHA256SUMS' | tr -d ' '"
    check "but none of the inventory" 1 '' -- grep 'cdx.json.torrent' "$T/SHA256SUMS"
    check "release-archives --check takes the torrents" 0 'ok        mr-moqui-9.9.9-source.tar.gz.torrent' -- rel999 --check "$T"
    echo tampered >"$T/mr-moqui-9.9.9-source.tar.gz.torrent"
    check "a changed torrent" 1 'mismatch  mr-moqui-9.9.9-source.tar.gz.torrent' -- rel999 --check "$T"
    rm -f "$T/mr-moqui-9.9.9-source.tar.gz.torrent"
    check "a missing torrent" 1 'missing   mr-moqui-9.9.9-source.tar.gz.torrent' -- rel999 --check "$T"
    check "signing makes it again" 0 'Signed: ' -- rel999 --sign "$FIX/release-key" --dir "$T"
    check "a dry run says what --sign would do" 0 'Would check the release in ' -- \
        env MOQ_DRY_RUN=1 "$M" release-archives --version 9.9.9 --sign "$FIX/release-key" --dir "$T"
    check "and leaves the release signed" 0 'signed    SHA256SUMS' -- rel999 --check "$T"
    check "nothing is signed without the torrents" 1 'not signed: the torrents could not be made' -- \
        env CARGO_STUB_TORRENT_FAIL=1 "$M" release-archives --version 9.9.9 --sign "$FIX/release-key" --dir "$T"
    check "so no signature is left" 1 '' -- test -e "$T/SHA256SUMS.sig"
    rm -rf "$T" "$R/docs/release-homes"
    check "release-archives --check takes the signature" 0 'signed    SHA256SUMS' -- rel999 --check "$A"
    # the published release at its homes, here directories: whole, then each thing that can be wrong at one of them
    if have curl; then
        homes=$FIX/homes
        for name in one two; do
            mkdir -p "$homes/$name/v9.9.9" && cp "$A"/* "$homes/$name/v9.9.9/" && echo notes >"$homes/$name/v9.9.9/DOWNLOADS.md"
        done
        # the last line with a slash and no newline at its end
        printf '# the homes\nfile://%s/v<version>\n\nfile://%s/v<version>/' "$homes/one" "$homes/two" >"$R/docs/release-homes"
        check "release-archives --check-homes" 0 'release-archives 9.9.9: all files at 2 homes' -- rel999 --check-homes
        lacks "with nothing wrong" 'missing|mismatch|unsigned|no parts' -- rel999 --check-homes
        rm -f "$homes/two/v9.9.9/SHA256SUMS.sig"
        check "a home with no signature, after one with it" 1 'unsigned  SHA256SUMS .no SHA256SUMS.sig' -- rel999 --check-homes
        cp "$A/SHA256SUMS.sig" "$homes/two/v9.9.9/"
        rm -f "$homes/two/v9.9.9/DOWNLOADS.md"
        check "a home without DOWNLOADS.md" 1 'missing   DOWNLOADS.md' -- rel999 --check-homes
        echo notes >"$homes/two/v9.9.9/DOWNLOADS.md"
        name=mr-moqui-9.9.9-source.tar.gz
        echo wrong >"$homes/two/v9.9.9/$name.sha256"
        check "a wrong .sha256 at a home" 1 "mismatch  $name.sha256" -- rel999 --check-homes
        rm -f "$homes/two/v9.9.9/$name.sha256"
        check "a missing .sha256 at a home" 1 "missing   $name.sha256" -- rel999 --check-homes
        cp "$A/$name.sha256" "$homes/two/v9.9.9/"
        # a line no release has: said, and its name neither asked for nor written to
        printf '%s  ../../planted\n' "$(cut -d' ' -f1 "$A/$name.sha256")" >>"$homes/two/v9.9.9/SHA256SUMS"
        check "a list with another file" 1 'mismatch  SHA256SUMS .it has lines that are not of the files' -- rel999 --check-homes
        lacks "whose name is not used" 'planted' -- rel999 --check-homes
        # another release of the same version, whole and signed
        T=$FIX/again
        cp -R "$A" "$T"
        echo rebuilt >"$T/$name"
        (cd "$T" && { sha256sum "$name" 2>/dev/null || shasum -a 256 "$name"; } >"$name.sha256")
        mv "$R/docs/release-homes" "$FIX/two-homes"
        rm -f "$T/SHA256SUMS" "$T/SHA256SUMS.sig"
        check "the version is signed again" 0 'Signed: ' -- rel999 --sign "$FIX/release-key" --dir "$T"
        mv "$FIX/two-homes" "$R/docs/release-homes"
        cp "$T"/* "$homes/two/v9.9.9/"
        check "two homes with two signed releases" 1 "mismatch  SHA256SUMS .another list than at file://$homes/one/v9.9.9" -- rel999 --check-homes
        lacks "though each is whole" '^  (missing|unsigned|no parts|mismatch  mr-)' -- rel999 --check-homes
        cp "$A"/* "$homes/two/v9.9.9/"
        rm -rf "$T"
        echo tampered >"$homes/one/v9.9.9/mr-moqui-9.9.9.cdx.json"
        check "a changed file at a home" 1 'mismatch  mr-moqui-9.9.9.cdx.json' -- rel999 --check-homes
        check "is of one home of the two" 1 '1 of 2 homes' -- rel999 --check-homes
        rm -f "$homes/one/v9.9.9/mr-moqui-9.9.9.cdx.json"
        check "a missing file at a home" 1 'missing   mr-moqui-9.9.9.cdx.json' -- rel999 --check-homes
        check "goes on with the files after it" 1 'ok        mr-moqui-9.9.9-linux-x86_64.tar.gz' -- rel999 --check-homes
        if have python3; then
            # a server that ignores the range asked for and says no length
            python3 -I - "$homes/two" "$FIX/port" <<'EOF' &
import http.server, os, shutil, sys
class Handler(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        path = os.path.join(sys.argv[1], self.path.lstrip("/"))
        self.send_response(200 if os.path.isfile(path) else 404)
        self.end_headers()
        if os.path.isfile(path):
            with open(path, "rb") as file:
                shutil.copyfileobj(file, self.wfile)
    def log_message(self, *args):
        pass
server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
with open(sys.argv[2] + ".new", "w") as file:
    file.write(str(server.server_port))
os.rename(sys.argv[2] + ".new", sys.argv[2])
server.serve_forever()
EOF
            server=$!
            for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do [ -f "$FIX/port" ] && break; sleep 0.25; done
            mv "$R/docs/release-homes" "$FIX/two-homes"
            echo "http://127.0.0.1:$(cat "$FIX/port")/v<version>" >"$R/docs/release-homes"
            check "a home that serves no parts" 1 'no parts  mr-moqui-9.9.9-source.tar.gz ' -- rel999 --check-homes
            kill "$server"
            wait "$server" 2>/dev/null
            mv "$FIX/two-homes" "$R/docs/release-homes"
        fi
        rm -rf "$homes/one"
        check "a home without the release" 1 'missing   SHA256SUMS$' -- rel999 --check-homes
        echo '# none' >"$R/docs/release-homes"
        check "no home listed" 1 'docs/release-homes lists no home' -- rel999 --check-homes
        rm -f "$R/docs/release-homes"
    else
        skipped="$skipped release-homes"
    fi
    # a file replaced with its own .sha256 beside it: only the signed list tells
    echo tampered >"$A/mr-moqui-mobile-9.9.9-android.apk"
    (cd "$A" && { sha256sum mr-moqui-mobile-9.9.9-android.apk 2>/dev/null || shasum -a 256 mr-moqui-mobile-9.9.9-android.apk; } \
        >mr-moqui-mobile-9.9.9-android.apk.sha256)
    check "a replaced file is not in the signed sums" 1 'signed without mr-moqui-mobile-9.9.9-android.apk' -- rel999 --check "$A"
    cat "$A"/*.sha256 >"$A/SHA256SUMS"
    check "nor may the sums change after they are signed" 1 'mismatch  SHA256SUMS.sig' -- rel999 --check "$A"
    rm -f "$A/mr-moqui-mobile-9.9.9-android.apk"
    check "release-archives --sign wants every file" 1 'not signed' -- rel999 --sign "$FIX/release-key" --dir "$A"
    # a release of someone else's (./moq help release-archives): names, signer and public key of its own
    biz() { env MOQUI_RELEASE_NAME=biziwork MOQUI_SIGNING_MAKER='Example Co' "$@" "$M" release-archives --version 9.9.9 ${BIZ_ARGS[@]+"${BIZ_ARGS[@]}"}; }
    B=$FIX/biziwork
    mkdir "$B"
    for name in biziwork-9.9.9-source.tar.gz biziwork-9.9.9.cdx.json biziwork-9.9.9-linux-x86_64.tar.gz \
        moqui-ml-helper-9.9.9-linux-x86_64-vulkan.tar.gz biziwork-desktop-9.9.9-linux-x86_64.flatpak \
        biziwork-mobile-9.9.9-android.apk biziwork-9.9.9-macos-aarch64.tar.gz biziwork-desktop-9.9.9-macos-aarch64.dmg; do
        echo "$name" >"$B/$name"
        (cd "$B" && { sha256sum "$name" 2>/dev/null || shasum -a 256 "$name"; } >"$name.sha256")
    done
    echo notes >"$B/DOWNLOADS.md"
    BIZ_ARGS=(--sign "$FIX/other-key" --dir "$B")
    check "someone else's release is not checked with the project's key" 1 'the file MOQUI_RELEASE_SIGNERS names has no public key' -- biz
    printf 'biziwork namespaces="biziwork-release" %s\n' "$(cat "$FIX/other-key.pub")" >"$FIX/biz-signers"
    check "it is signed with its own" 0 'Signed: .*biz-signers verifies' -- biz MOQUI_RELEASE_SIGNERS="$FIX/biz-signers"
    BIZ_ARGS=(--check "$B")
    check "and checked" 0 'release-archives 9.9.9: all 8 files' -- biz MOQUI_RELEASE_SIGNERS="$FIX/biz-signers"
    BIZ_ARGS=()
    rm -rf "$B" "$FIX/biz-signers"
    rm -f "$R/docs/release-signers"
else
    skipped="$skipped release-sign"
fi
# SEC-SUP-201: an add-on unpacked from a zip, or a GPL helper that is not there, has no tag to be at
case $(uname -s)-$(uname -m) in
    Linux-x86_64 | Darwin-arm64)
        if have git; then
            mkdir -p "$R/runtime/components/addon/zipped"
            echo '<component name="zipped"/>' >"$R/runtime/components/addon/zipped/component.xml"
            echo '<addons><component name="zipped" group="g" version="9.9.9"/></addons>' >"$R/addons.xml"
            # the fixture's own files are no change of the release's
            echo '*' >>"$R/.git/info/exclude"
            git -C "$R" commit -q --allow-empty -am release && git -C "$R" tag v9.9.9
            check "release-archives takes no add-on without git" 1 'addon/zipped is no git clone' -- rel999 --dir "$FIX/made"
            (cd "$R/runtime/components/addon/zipped" && git init -q && git add . && git commit -qm init && git tag v9.9.9)
            rm -rf "$R/helpers"
            check "nor a GPL helper that is not cloned" 1 'helpers/mr-gpl-helper is no git clone' -- rel999 --dir "$FIX/made"
            rm -rf "$R/addons.xml" "$R/runtime/components/addon/zipped"
            # a release from clean clones, the build's output beside them, and a rehearsal with a component of one's own
            L=$FIX/release
            mkdir -p "$L/scripts" "$L/docs" "$L/crates/moqui-embedded" "$L/runtime/conf" "$L/runtime/components/base/fw" "$L/helpers"
            cp "$R/moq" "$L/" && cp -R "$R/scripts/moq" "$L/scripts/"
            cp "$SRC/crates/moqui-embedded/archive-excludes.txt" "$L/crates/moqui-embedded/"
            cp "$SRC/.gitignore" "$L/" && cp "$SRC/docs/Downloads.md" "$L/docs/"
            echo '<addons><component name="ours" group="g" version="9.9.9"/></addons>' >"$L/addons.xml"
            echo '<component name="fw"/>' >"$L/runtime/components/base/fw/component.xml"
            echo '<moqui-conf/>' >"$L/runtime/conf/MoquiProductionConf.xml"
            for repo in "$L" "$L/runtime/components/addon/ours" "$L/helpers/mr-gpl-helper"; do
                mkdir -p "$repo"
                [ "$repo" = "$L" ] || echo '<component name="ours"/>' >"$repo/component.xml"
                (cd "$repo" && git init -q && git add . && git commit -qm init && git tag v9.9.9)
            done
            mkdir -p "$L/runtime/components/base/webroot/screen/webroot/libs/vue" "$L/runtime/components/addon/ours/target"
            : >"$L/runtime/components/base/webroot/screen/webroot/libs/vue/vue.js"
            rehearse() { "$L/moq" release-archives --version 9.9.9 --skip source,server,desktop,android --dir "$FIX/made" "$@"; }
            rehearse_as() { env "$@" "$L/moq" release-archives --version 9.9.9 --skip source,server,desktop,android --dir "$FIX/made"; }
            check "release-archives takes clean clones at the tag, built" 0 'release-archives 9.9.9, made here' -- rehearse
            check "its page is the project's" 0 '^# Downloads$' -- cat "$FIX/made/DOWNLOADS.md"
            check "an app of someone's own is not in the project's release" 1 'MOQUI_RELEASE_NAME gives the release a name' -- \
                rehearse_as MOQUI_ANDROID_APP_ID=org.example.biziwork
            check "nor a desktop app" 1 'MOQUI_RELEASE_NAME gives the release a name' -- rehearse_as MOQUI_DESKTOP_APP_ID=org.example.biziwork
            # someone else's release has their page, or one that says whose it is
            check "release-archives of someone else" 0 'biziwork-9\.9\.9-' -- env MOQUI_RELEASE_NAME=biziwork "$L/moq" \
                release-archives --version 9.9.9 --skip source,server,desktop,android --dir "$FIX/made"
            check "whose page says it is not the project's" 0 'It is not a$' -- cat "$FIX/made/DOWNLOADS.md"
            echo 'Biziwork <version>, by us' >"$FIX/biz.md"
            check "or is their own" 0 '^Biziwork 9\.9\.9, by us$' -- sh -c "MOQUI_RELEASE_NAME=biziwork MOQUI_RELEASE_DOWNLOADS='$FIX/biz.md' \
                '$L/moq' release-archives --version 9.9.9 --skip source,server,desktop,android --dir '$FIX/made' >/dev/null && cat '$FIX/made/DOWNLOADS.md'"
            # a Firebase project's file, which git ignores, is never in a release's APK
            firebase=crates/moqui-mobile/gen/android/app
            mkdir -p "$L/$firebase" && echo '{}' >"$L/$firebase/google-services.json"
            echo "/$firebase/google-services.json" >>"$L/.git/info/exclude"
            # (Linux makes the APK, so only there is it asked)
            [ "$(uname -s)" != Linux ] ||
                check "a release's APK has no Firebase" 1 'google-services.json is here, and a release.s APK has no Firebase' -- \
                    "$L/moq" release-archives --version 9.9.9 --skip source,server,desktop --dir "$FIX/made"
            check "which is of no matter without the APK" 0 'release-archives 9.9.9, made here' -- rehearse
            rm -rf "$L/crates/moqui-mobile"
            mkdir -p "$L/runtime/components/addon/mine"
            echo '<component name="mine"/>' >"$L/runtime/components/addon/mine/component.xml"
            check "a rehearsal names a component that is not of the release, and goes on" 0 '^  runtime/components/addon/mine$' -- \
                rehearse --untagged
        fi
        ;;
esac

# The deploy files (SEC-OUT-13): the unit leaves only the runtime and its components writable and keeps the binary and
# the conf read-only in it; the image gives the moqui user neither the binary, the conf nor the runtime directory.
unit=$SRC/systemd/moqui.service
check "unit ProtectSystem strict" 0 '' -- grep -qx 'ProtectSystem=strict' "$unit"
check "unit writes the runtime and its components" 0 '' -- grep -qx 'ReadWritePaths=/opt/moqui /opt/moqui/components' "$unit"
check "unit keeps the binary, its helpers and the conf read-only" 0 '' -- \
    grep -qx 'ReadOnlyPaths=/opt/moqui/moqui -/opt/moqui/moqui-ml-helper -/opt/moqui/moqui-gpl-helper -/opt/moqui/MoquiConf.xml -/opt/moqui/conf' "$unit"
# SEC-OUT-203: the browser worker's socket is plain ws, so its unit does not publish it on every address
check "the browser worker is published on this machine alone" 0 '^PublishPort=127\.0\.0\.1:9480:9480$' -- \
    grep '^PublishPort=' "$SRC/podman/quadlet/moqui-browser-worker.container"
# ASVS 13.2.2: the postgres image makes POSTGRES_USER its superuser, so no stack gives it the server's role, and each
# makes that role with the init script
for stack in "$SRC"/podman/*postgres*-compose.yml; do
    lacks "the server is no superuser in $(basename "$stack")" 'POSTGRES_USER:' -- cat "$stack"
    check "$(basename "$stack") makes the server's role" 0 '^1$' -- \
        grep -c 'postgres-init\.sh:/docker-entrypoint-initdb\.d/' "$stack"
done
check "the init script's role is no superuser" 0 '^1$' -- \
    grep -c '^CREATE ROLE :"owner" .*NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;$' "$SRC/podman/postgres-init.sh"
# SEC-SUP-202: a pipeline names the components it gets (with no names a clean checkout has no list to take), and the
# release's are at its tag
lacks "ci.xml names the components it gets" 'component-get"' -- cat "$SRC/ci.xml"
check "the release pipeline's components are at its tag" 0 '^1$' -- \
    sh -c "sed -n '/pipeline name=\"release\"/,/<\/pipeline>/p' '$SRC/ci.xml' | grep -c 'component-get --tag .*MOQUI_CI_REF.* apps mr-l10n'"
check "image runtime directory root's and sticky" 0 '' -- \
    sh -c "grep -q 'chown root:moqui /opt/moqui ' '$SRC/podman/Containerfile' && grep -q 'chmod 1775 /opt/moqui\$' '$SRC/podman/Containerfile'"
lacks "image gives moqui no binary or runtime directory" 'chown (-R )?moqui:moqui /opt/moqui( |$)|chown .*moqui:moqui .*/opt/moqui/moqui' -- \
    cat "$SRC/podman/Containerfile"
lacks "entrypoint leaves the runtime directory's owner" 'chown .*"\$runtime"' -- cat "$SRC/podman/entrypoint.sh"
# the entrypoint as root, on a volume and a runtime of the fixture's, with a chown that prints what it is given
E=$FIX/entrypoint
mkdir -p "$E/bin" "$E/opt" "$E/elsewhere"
sed -e "s#/var/lib/moqui#$E/data#g" -e "s#/opt/moqui#$E/opt#g" "$SRC/podman/entrypoint.sh" >"$E/run.sh"
printf '#!/bin/sh\necho 0\n' >"$E/bin/id"
printf '#!/bin/sh\necho "chown $*"\n' >"$E/bin/chown"
printf '#!/bin/sh\necho "started $*"\n' >"$E/opt/moqui"
chmod +x "$E/bin/id" "$E/bin/chown" "$E/opt/moqui"
entrypoint() { PATH="$E/bin:$PATH" sh "$E/run.sh"; }
check "the entrypoint gives a new volume to the moqui user and starts the server" 0 '^started operator bind ' -- entrypoint
check "with its directories linked into the runtime" 0 '' -- test -d "$E/opt/db/" -a -f "$E/opt/.env"
check "and an env file of its user's alone" 0 '^-rw-------' -- ls -l "$E/data/env"
check "a volume restored by root is the moqui user's again" 0 "^chown -h moqui:moqui $E/data/env\$" -- entrypoint
rm -rf "$E/data/log" "$E/data/env"
ln -s "$E/elsewhere" "$E/data/log" && ln -s "$E/elsewhere/env" "$E/data/env"
: >"$E/elsewhere/env"
lacks "what a link in the volume names keeps its owner" 'data/(log|env)' -- entrypoint
check "and the server still starts" 0 '^started operator bind ' -- entrypoint
# an env file mounted read only, which chown cannot give away
rm -f "$E/data/env" && : >"$E/data/env"
printf '#!/bin/sh\ncase "$*" in */env) exit 1 ;; esac\n' >"$E/bin/chown"
printf '#!/bin/sh\nshift 3\nexec "$@"\n' >"$E/bin/setpriv"
chmod +x "$E/bin/setpriv"
check "an env file mounted read only that the moqui user reads is enough" 0 '^started operator bind ' -- entrypoint
printf '#!/bin/sh\nexit 1\n' >"$E/bin/setpriv"
check "one that it cannot read stops the start, and says so" 1 'cannot read .*/data/env' -- entrypoint
# the browser worker has the program and nothing else of the server's
worker=$SRC/systemd/moqui-browser-worker.service
check "the browser worker's unit has an empty runtime directory" 0 '' -- grep -qx 'TemporaryFileSystem=/opt/moqui:ro' "$worker"
check "with the program alone in it" 0 '^BindReadOnlyPaths=/opt/moqui/moqui$' -- grep '^Bind' "$worker"

# The Windows tool scripts (cmake.sh, ninja.sh, nasm.sh) are kept without the executable bit, and moq runs them on every
# OS (they print nothing off Windows): run through bash, never as a command (a macOS desktop build stopped on it).
lacks "the tool scripts are run through bash" '\$\("\$script" ' -- cat "$SRC/scripts/moq/desktop.sh" "$SRC/scripts/moq/core.sh"

printf '%d passed, %d failed%s (bash %s)\n' "$pass" "$fail" "${skipped:+, skipped:$skipped}" "$BASH_VERSION"
[ "$fail" -eq 0 ]
