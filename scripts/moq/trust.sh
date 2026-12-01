# shellcheck shell=bash
# Trust the public root of the per-user dev CA. Keys stay with the Rust issuer.

# The common name of every development root, and the start of its NSS nickname (`<prefix> <sha-256>`).
DEV_ROOT_PREFIX='MR Moqui development root'

task_trust_dev_cert() {
    local system='' remove='' arg shared root bin digest nick os
    for arg in "$@"; do
        case $arg in --system) system=1 ;; --untrust) remove=1 ;; *) die "unknown trust-dev-cert option: $arg" ;; esac
    done
    os=$(uname -s)
    shared=$(dev_ca_shared_dir)
    is_abs_path "$shared" || die 'MOQUI_SHARED_RUNTIME must name an absolute directory to install trust'
    root=$shared/cert/dev-ca/ca.crt
    if dry_run; then
        if [ -n "$remove" ] && [ ! -f "$root" ]; then
            info "would remove every dev CA root named '$DEV_ROOT_PREFIX ...' (no shared dev CA at $root)"
        else
            info "would update dev CA trust for $root"
        fi
        return 0
    fi
    if [ -z "$remove" ]; then
        bin=$(moqui_binary "${OPT_PACKAGE:-release}") || return 1
        if ! issue_shared_dev_cert "$bin" "$shared"; then
            echo 'An older self-signed runtime/cert/localhost certificate is moved aside, and a managed one issued, by:' >&2
            echo "  $(moq_trust_cmd) moqui dev-cert --replace   (then $(moq_trust_cmd) trust-dev-cert again)" >&2
            return 1
        fi
    fi
    # with no root left to compare, --untrust removes every development root by its name
    digest=
    if [ -f "$root" ]; then
        digest=$(dev_root_fingerprint "$root") || return 1
    elif [ -n "$remove" ]; then
        echo "No shared dev CA at $root: removing every root named '$DEV_ROOT_PREFIX ...'"
    else
        die "missing dev CA $root"
    fi
    nick="$DEV_ROOT_PREFIX $digest"
    if moq_on_windows; then
        trust_windows || return 1
        return
    fi
    case $os in
        Darwin | Linux) ;;
        *) die 'per-user dev certificate trust is supported on macOS, Linux and Windows' ;;
    esac
    if [ "$os" = Darwin ]; then
        local keychain hash
        if [ -n "$system" ]; then
            keychain=/Library/Keychains/System.keychain
        else
            # A login keychain can exist without a login-keychain preference.
            keychain=$(security login-keychain -d user) || keychain=
            if [ -z "$keychain" ]; then
                keychain=$HOME/Library/Keychains/login.keychain-db
                [ -f "$keychain" ] || die "no macOS login keychain at $keychain"
            fi
            keychain=${keychain#*\"}
            keychain=${keychain%\"*}
        fi
        if [ -n "$remove" ]; then
            while IFS= read -r hash; do
                [ -n "$hash" ] || continue
                [ -z "$digest" ] || [ "$hash" = "$digest" ] || continue
                if [ -n "$system" ]; then
                    if [ -n "$digest" ]; then sudo security remove-trusted-cert -d "$root" || return 1; fi
                    sudo security delete-certificate -Z "$hash" "$keychain" || return 1
                else
                    security delete-certificate -t -Z "$hash" "$keychain" || return 1
                fi
            done < <(keychain_dev_roots "$keychain")
        elif [ -n "$system" ]; then
            sudo security add-trusted-cert -d -r trustRoot -p ssl -k "$keychain" "$root" || return 1
        else
            security add-trusted-cert -r trustRoot -p ssl -k "$keychain" "$root" || return 1
            # a root an earlier --rotate replaced
            while IFS= read -r hash; do
                [ -z "$hash" ] || [ "$hash" = "$digest" ] || security delete-certificate -t -Z "$hash" "$keychain" || return 1
            done < <(keychain_dev_roots "$keychain")
        fi
        echo "Checked $keychain for ${digest:-$DEV_ROOT_PREFIX}"
        return
    fi
    local db profile failed=0
    if command -v certutil >/dev/null 2>&1; then
        # Chromium and Chrome read ~/.pki/nssdb on Linux; their snap and Flatpak builds and Firefox keep their own
        db=$HOME/.pki/nssdb
        if [ -z "$remove" ] && [ ! -f "$db/cert9.db" ]; then
            mkdir -p "$db" && certutil -N -d "sql:$db" --empty-password || return 1
        fi
        while IFS= read -r profile; do
            [ -f "$profile/cert9.db" ] || continue
            trust_nss_db "$profile" "$nick" "$root" "$digest" "$remove" || failed=1
        done < <({
            printf '%s\n' "$db" "$HOME/.local/share/pki/nssdb" "$HOME/snap/chromium/current/.pki/nssdb" \
                "$HOME/.var/app/org.chromium.Chromium/.pki/nssdb" "$HOME/.var/app/com.google.Chrome/.pki/nssdb"
            for profile in "$HOME/.mozilla/firefox" "$HOME/snap/firefox/common/.mozilla/firefox" \
                "$HOME/.var/app/org.mozilla.firefox/.mozilla/firefox"; do
                firefox_nss_profiles "$profile"
            done
        } | sort -u)
    else
        echo 'NSS stores skipped. Install certutil to configure Chromium and Firefox.' >&2
        failed=1
    fi
    local anchor_dir refresh anchor stale
    if command -v update-ca-certificates >/dev/null 2>&1; then
        anchor_dir=/usr/local/share/ca-certificates
        refresh=(update-ca-certificates)
    elif command -v update-ca-trust >/dev/null 2>&1; then
        anchor_dir=/etc/pki/ca-trust/source/anchors
        refresh=(update-ca-trust extract)
    else
        [ -z "$system" ] || die 'no supported Linux system trust command found'
        echo "System store unchanged. Use the public root at $root for clients with a custom CA file."
        return "$failed"
    fi
    anchor="$anchor_dir/mr-moqui-$digest.crt"
    if [ -n "$system" ]; then
        if [ -n "$digest" ] && [ -f "$anchor" ] && [ "$(dev_root_fingerprint "$anchor")" != "$digest" ]; then
            die "different certificate at $anchor"
        fi
        if [ -n "$remove" ] && [ -n "$digest" ]; then
            if [ -f "$anchor" ]; then sudo rm -- "$anchor" || return 1; fi
        elif [ -z "$remove" ]; then
            sudo install -m 0644 "$root" "$anchor" || return 1
        fi
        # with no root, every development root's anchor; when trusting, the ones an earlier --rotate replaced
        if [ -z "$digest" ] || [ -z "$remove" ]; then
            for stale in "$anchor_dir"/mr-moqui-*.crt; do
                [ -f "$stale" ] && [ "$stale" != "$anchor" ] || continue
                sudo rm -- "$stale" || return 1
            done
        fi
        # without --fresh, update-ca-certificates keeps the /etc/ssl/certs links of a removed local root, dangling
        if [ -n "$remove" ] && [ "${refresh[0]}" = update-ca-certificates ]; then refresh+=(--fresh); fi
        sudo "${refresh[@]}" || return 1
        echo "Checked system trust in $anchor_dir for ${digest:-$DEV_ROOT_PREFIX}"
    elif [ -n "$remove" ]; then
        printf 'To remove system trust, run ./moq trust-dev-cert --system --untrust\n'
    else
        printf 'System trust: sudo install -m 0644 %q %q && sudo' "$root" "$anchor"
        printf ' %q' "${refresh[@]}"
        printf '\n'
    fi
    return "$failed"
}

# The SHA-256 hash of each development root in a macOS keychain, by its common name.
keychain_dev_roots() {
    security find-certificate -a -c "$DEV_ROOT_PREFIX" -Z "$1" 2>/dev/null | awk '/^SHA-256 hash:/ { print $3 }'
}

# An existing Firefox NSS database, including a custom absolute Path in profiles.ini.
firefox_nss_profiles() {
    local base=$1 database
    for database in "$base"/*/cert9.db; do
        [ ! -f "$database" ] || printf '%s\n' "${database%/*}"
    done
    [ -f "$base/profiles.ini" ] || return 0
    awk -v base="$base" '
        function emit() {
            if (profile && path != "") print (relative == 0 ? path : base "/" path)
        }
        { sub(/\r$/, "") }
        /^\[/ { emit(); profile = /^\[Profile[0-9]+\]$/; path = ""; relative = 1; next }
        /^Path=/ { path = substr($0, 6) }
        /^IsRelative=/ { relative = substr($0, 12) }
        END { emit() }
    ' "$base/profiles.ini"
}

dev_root_fingerprint() {
    local fingerprint
    fingerprint=$(openssl x509 -in "$1" -noout -fingerprint -sha256) || return 1
    fingerprint=${fingerprint#*=}
    printf '%s\n' "${fingerprint//:/}"
}

# The nicknames of the development roots in an NSS database.
nss_dev_roots() {
    certutil -L -d "sql:$1" 2>/dev/null | grep -oE "^$DEV_ROOT_PREFIX [0-9A-Fa-f]{64}"
}

# Trust, or with remove untrust, the root under nick in one NSS database. With no digest (the root is gone), remove
# every development root by its nickname; when trusting, also the roots an earlier --rotate replaced.
trust_nss_db() {
    local db=$1 nick=$2 root=$3 digest=$4 remove=$5 found other
    if [ -n "$digest" ] && certutil -L -d "sql:$db" -n "$nick" >/dev/null 2>&1; then
        found=$(certutil -L -d "sql:$db" -n "$nick" -a | openssl x509 -noout -fingerprint -sha256) || return 1
        found=${found#*=}
        [ "${found//:/}" = "$digest" ] || { echo "Different root under $nick in $db" >&2; return 1; }
        if [ -n "$remove" ]; then certutil -D -d "sql:$db" -n "$nick" || return 1
        else certutil -M -d "sql:$db" -n "$nick" -t 'C,,' || return 1; fi
    elif [ -z "$remove" ]; then
        certutil -A -d "sql:$db" -n "$nick" -t 'C,,' -i "$root" || return 1
    fi
    if [ -z "$digest" ] || [ -z "$remove" ]; then
        while IFS= read -r other; do
            [ -n "$other" ] && [ "$other" != "$nick" ] || continue
            certutil -D -d "sql:$db" -n "$other" || return 1
        done < <(nss_dev_roots "$db")
    fi
    echo "Checked NSS trust in $db for ${digest:-$DEV_ROOT_PREFIX}"
}

# ./moq on macOS and Linux, moq.cmd on Windows.
moq_trust_cmd() {
    if moq_on_windows; then
        printf '%s\n' 'moq.cmd'
    else
        printf '%s\n' './moq'
    fi
}

# The per-user directory that holds cert/dev-ca. On Windows that is %USERPROFILE%\.mr-moqui: Git Bash's HOME is
# /c/Users/... and is not the path moqui.exe reads. A Windows path in MOQUI_SHARED_RUNTIME is converted for this shell.
dev_ca_shared_dir() {
    local shared=${MOQUI_SHARED_RUNTIME:-} base
    if [ -z "$shared" ]; then
        if moq_on_windows; then
            base=${USERPROFILE:-$HOME}
            if command -v cygpath >/dev/null 2>&1; then
                base=$(cygpath -u "$base")
            fi
            shared=$base/.mr-moqui
        else
            shared=$HOME/.mr-moqui
        fi
    elif moq_on_windows && command -v cygpath >/dev/null 2>&1; then
        case $shared in
            [A-Za-z]:* | \\\\*) shared=$(cygpath -u "$shared") ;;
        esac
    fi
    printf '%s\n' "$shared"
}

# moqui dev-cert --shared. On Windows the child gets Windows paths (apply_win_env covers MOQUI_RUNTIME).
issue_shared_dev_cert() {
    local bin=$1 shared=$2
    if moq_on_windows; then
        (
            apply_win_env
            MOQUI_SHARED_RUNTIME=$(win_path "$shared")
            export MOQUI_SHARED_RUNTIME
            "$bin" dev-cert --shared
        )
    else
        MOQUI_RUNTIME="$RUNTIME_DIR" "$bin" dev-cert --shared
    fi
}

upper() {
    printf '%s\n' "$1" | tr '[:lower:]' '[:upper:]'
}

# Windows certutil.exe, never an NSS certutil earlier on PATH. MOQ_WIN_CERTUTIL is the regression test's stand-in.
win_certutil_bin() {
    local sys
    if [ -n "${MOQ_WIN_CERTUTIL:-}" ]; then
        printf '%s\n' "$MOQ_WIN_CERTUTIL"
        return 0
    fi
    sys=${SYSTEMROOT:-${WINDIR:-}}
    [ -n "$sys" ] || die 'SYSTEMROOT is unset; cannot find certutil.exe'
    if command -v cygpath >/dev/null 2>&1; then
        cygpath -u "$sys/System32/certutil.exe"
    else
        printf '%s\n' "$sys/System32/certutil.exe"
    fi
}

win_is_elevated() {
    net.exe session >/dev/null 2>&1
}

# "sha256 sha1" for each development root in the store, hashes without spaces. A missing name is an empty list.
win_store_dev_roots() {
    local bin=$1 scope=$2 out
    if [ -n "$scope" ]; then
        out=$("$bin" "$scope" -store Root "$DEV_ROOT_PREFIX" 2>/dev/null) || true
    else
        out=$("$bin" -store Root "$DEV_ROOT_PREFIX" 2>/dev/null) || true
    fi
    printf '%s\n' "$out" | awk '
        function emit() {
            if (sha1 != "" && sha256 != "") print sha256, sha1
        }
        { sub(/\r$/, "") }
        /^================/ { emit(); sha1 = ""; sha256 = ""; next }
        /^Cert Hash\(sha1\):/ {
            sha1 = $0
            sub(/^Cert Hash\(sha1\):[ \t]*/, "", sha1)
            gsub(/[ \t]/, "", sha1)
            next
        }
        /^Cert Hash\(sha256\):/ {
            sha256 = $0
            sub(/^Cert Hash\(sha256\):[ \t]*/, "", sha256)
            gsub(/[ \t]/, "", sha256)
            next
        }
        END { emit() }
    '
}

# Already present is success: certutil says so and may still exit non-zero.
win_certutil_add() {
    local bin=$1 scope=$2 file=$3 out status=0 winfile=$3
    if command -v cygpath >/dev/null 2>&1; then
        winfile=$(cygpath -w "$file")
    fi
    if [ -n "$scope" ]; then
        out=$("$bin" "$scope" -addstore Root "$winfile" 2>&1) || status=$?
    else
        out=$("$bin" -addstore Root "$winfile" 2>&1) || status=$?
    fi
    if [ "$status" -eq 0 ]; then
        [ -z "$out" ] || printf '%s\n' "$out"
        return 0
    fi
    case $out in
        *[Aa]lready\ in\ *)
            [ -z "$out" ] || printf '%s\n' "$out"
            return 0
            ;;
    esac
    printf '%s\n' "$out" >&2
    return "$status"
}

win_certutil_del() {
    local bin=$1 scope=$2 thumb=$3
    if [ -n "$scope" ]; then
        "$bin" "$scope" -delstore Root "$thumb"
    else
        "$bin" -delstore Root "$thumb"
    fi
}

# The current-user root store, or with --system the local-machine store (an elevated shell). $digest, $remove,
# $system and $root are the caller's.
trust_windows() {
    local bin scope sha256 sha1 present=0 store
    bin=$(win_certutil_bin)
    [ -n "$bin" ] && [ -f "$bin" ] || die "no certutil at ${bin:-certutil.exe}"
    if [ -n "$system" ] && ! win_is_elevated; then
        if [ -n "$remove" ]; then
            die "system trust needs an elevated shell: open PowerShell as Administrator and run $(moq_trust_cmd) trust-dev-cert --system --untrust"
        fi
        die "system trust needs an elevated shell: open PowerShell as Administrator and run $(moq_trust_cmd) trust-dev-cert --system"
    fi
    scope=
    store='LocalMachine\Root'
    if [ -z "$system" ]; then
        scope=-user
        store='CurrentUser\Root'
    fi
    if [ -z "$remove" ]; then
        # Default IFS splits the "sha256 sha1" line. An empty IFS would leave sha1 empty.
        while read -r sha256 sha1; do
            [ -n "$sha1" ] || continue
            if [ "$(upper "$sha256")" = "$(upper "$digest")" ]; then
                present=1
            else
                win_certutil_del "$bin" "$scope" "$sha1" || return 1
            fi
        done < <(win_store_dev_roots "$bin" "$scope")
        if [ "$present" -eq 0 ]; then
            win_certutil_add "$bin" "$scope" "$root" || return 1
        fi
    else
        while read -r sha256 sha1; do
            [ -n "$sha1" ] || continue
            if [ -z "$digest" ] || [ "$(upper "$sha256")" = "$(upper "$digest")" ]; then
                win_certutil_del "$bin" "$scope" "$sha1" || return 1
            fi
        done < <(win_store_dev_roots "$bin" "$scope")
    fi
    echo "Checked $store for ${digest:-$DEV_ROOT_PREFIX}"
}

help_trust_dev_cert() {
    echo 'moq trust-dev-cert [--system] [--untrust]
Trust the shared localhost dev CA for the current user: the macOS login keychain, the Windows current-user root
store, and on Linux the Chromium, Chrome and Firefox NSS stores, including their snap and Flatpak builds.
--system selects system trust (the macOS System keychain, the Windows local-machine root store, or the Linux
system CA store). Firefox on macOS and Windows keeps its own store. A root an earlier moqui dev-cert --rotate
replaced is removed. Use --untrust to remove the root from the selected stores; with no shared dev CA left, it
removes every root named "MR Moqui development root". Windows asks before it adds a root certificate.'
}
