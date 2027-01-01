# shellcheck shell=bash
# moq's ./moq signing: the settings of a build someone signs and distributes as their own (docs/Signed-Builds.md), the
# development key of every other build, and the check that no production key signs one of the project's ids. Sourced by
# moq, which holds the task table; bash 3.2, as moq is.

# ========== the settings file ==========

# The settings a signing file may hold, each an environment variable the build tasks read; the environment wins. An
# unknown name is refused, as a mistyped one would otherwise build something else than asked for without a word.
SIGNING_KEYS='MOQUI_SIGNING_MAKER
MOQUI_DESKTOP_APP_ID MOQUI_DESKTOP_APP_NAME
MOQUI_ANDROID_APP_ID MOQUI_ANDROID_APP_LABEL MOQUI_ANDROID_PHONE_APP_ID MOQUI_ANDROID_PHONE_APP_LABEL MOQUI_ANDROID_RES
MOQUI_ANDROID_KEYSTORE MOQUI_ANDROID_KEYSTORE_PASSWORD MOQUI_ANDROID_KEYSTORE_PASSWORD_FILE
MOQUI_ANDROID_KEY_ALIAS MOQUI_ANDROID_KEY_PASSWORD MOQUI_ANDROID_KEY_PASSWORD_FILE
APPLE_SIGNING_IDENTITY APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_CERTIFICATE_PASSWORD_FILE
APPLE_ID APPLE_PASSWORD APPLE_PASSWORD_FILE APPLE_TEAM_ID APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH
MOQUI_DESKTOP_UPDATER_PUBKEY MOQUI_DESKTOP_UPDATER_ENDPOINT
TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD TAURI_SIGNING_PRIVATE_KEY_PASSWORD_FILE
MOQUI_RELEASE_REPO MOQUI_RELEASE_NAME MOQUI_RELEASE_SIGNER MOQUI_RELEASE_SIGNERS MOQUI_RELEASE_HOMES
MOQUI_RELEASE_DOWNLOADS'

# The ids of the project's own apps, and the names they go by.
SIGNING_DESKTOP_ID=org.moqui.desktop
SIGNING_DESKTOP_NAME=MR-Moqui
SIGNING_ANDROID_ID=org.moqui.mobile
SIGNING_ANDROID_PHONE_ID=org.moqui.phone

# The common name of the development key's certificate, which Android shows nobody but every tool that lists a signature
# does.
SIGNING_DEV_NAME='Development build from MR Moqui source (not a production signature)'
# Its password: the file is private to its user, and the key vouches for nothing.
SIGNING_DEV_PASSWORD=development

# The folder of the signing files: the settings, and the keys that ./moq signing init and a development build make.
signing_dir() {
    printf '%s/moqui\n' "${XDG_CONFIG_HOME:-$HOME/.config}"
}

# The settings file: MOQUI_SIGNING_CONF, or signing.conf in the folder. None (status 1) with MOQUI_SIGNING_CONF=none.
signing_conf_file() {
    case ${MOQUI_SIGNING_CONF:-} in
        none) return 1 ;;
        ?*) abs_path "$MOQUI_SIGNING_CONF" ;;
        *) printf '%s/signing.conf\n' "$(signing_dir)" ;;
    esac
}

# Whether someone other than the owner may read the file $1. Windows has no such modes.
signing_open_to_others() {
    local mode
    ! moq_on_windows || return 1
    mode=$(ls -ldL "$1" 2>/dev/null) || return 1
    [ "${mode:4:1}${mode:7:1}" != -- ]
}

# Read the settings file into the environment, once: KEY=value lines, never run as shell. A value is taken as it stands,
# less one pair of quotes around it; ~/ starts a path. What the environment has stays, a password there over the file's
# password file and the other way round.
signing_load() {
    local file line key value other number=0 secret=
    [ -z "${SIGNING_LOADED:-}" ] || return 0
    SIGNING_LOADED=1
    file=$(signing_conf_file) || return 0
    if [ ! -f "$file" ]; then
        [ -z "${MOQUI_SIGNING_CONF:-}" ] || die "MOQUI_SIGNING_CONF is not a file: $file"
        return 0
    fi
    while IFS= read -r line || [ -n "$line" ]; do
        number=$((number + 1))
        line=${line%$'\r'}
        line=${line#"${line%%[![:space:]]*}"}
        line=${line%"${line##*[![:space:]]}"}
        case $line in
            '' | '#'*) continue ;;
            *=*) ;;
            *) die "$(rel "$file"), line $number: not NAME=value" ;;
        esac
        key=${line%%=*}
        key=${key%"${key##*[![:space:]]}"}
        value=${line#*=}
        value=${value#"${value%%[![:space:]]*}"}
        # the name is shown only when it is one, as a line may be a password pasted alone
        case $key in
            '' | *[!A-Z0-9_]*) die "$(rel "$file"), line $number: not NAME=value" ;;
        esac
        case " $(printf '%s' "$SIGNING_KEYS" | tr '\n' ' ') " in
            *" $key "*) ;;
            *) die "$(rel "$file"), line $number: no setting $key (./moq help signing lists them)" ;;
        esac
        case $value in
            \"*\" | \'*\') [ ${#value} -lt 2 ] || value=${value:1:${#value}-2} ;;
        esac
        case $value in '~/'*) value=$HOME/${value#'~/'} ;; esac
        case $key in
            *_PASSWORD | APPLE_CERTIFICATE) [ -z "$value" ] || secret=1 ;;
            TAURI_SIGNING_PRIVATE_KEY) [ -z "$value" ] || [ -f "$value" ] || secret=1 ;;
            *_FILE | MOQUI_ANDROID_KEYSTORE | MOQUI_ANDROID_RES | APPLE_API_KEY_PATH | MOQUI_RELEASE_SIGNERS | \
                MOQUI_RELEASE_HOMES | MOQUI_RELEASE_DOWNLOADS)
                [ -z "$value" ] || [ "$value" = none ] || is_abs_path "$value" ||
                    die "$(rel "$file"), line $number: $key is a file: give its absolute path, or start it with ~/"
                ;;
        esac
        case $key in
            *_FILE) other=${key%_FILE} ;;
            *) other=${key}_FILE ;;
        esac
        [ -z "${!key+set}" ] && [ -z "${!other+set}" ] || continue
        export "$key=$value"
    done <"$file"
    if [ -n "$secret" ] && signing_open_to_others "$file"; then
        die "$file holds a password or a key, and others on this machine can read it: chmod 600 '$file'"
    fi
}

# Each password named whose <name>_FILE is set, read from that file (its first line).
signing_read_passwords() {
    local name file line
    for name in "$@"; do
        file=${name}_FILE
        file=${!file:-}
        [ -n "$file" ] || continue
        [ -f "$file" ] || die "${name}_FILE is not a file: $file"
        line=
        IFS= read -r line <"$file" || [ -n "$line" ] || die "${name}_FILE is empty: $file"
        ! signing_open_to_others "$file" || warn "others on this machine can read the password in $file: chmod 600 '$file'"
        export "$name=${line%$'\r'}"
    done
}

# ========== whose build it is ==========

# Whether $1 is one of the MR Moqui project's ids.
signing_project_id() {
    case $(printf '%s' "$1" | tr '[:upper:]' '[:lower:]') in
        org.moqui | org.moqui.*) return 0 ;;
        *) return 1 ;;
    esac
}

# Before a production key signs $1: its id $2 (the setting $3) is not the project's, which signs nothing for production
# and whose ids are no one else's to sign; and a name $4 (the setting $5) that could pass for the project's is said.
signing_gate() {
    local what=$1 id=$2 id_setting=$3 name=${4:-} name_setting=${5:-}
    ! signing_project_id "$id" ||
        die "$what would get a production signature under the id $id, and org.moqui ids are the MR Moqui project's, which" \
            "signs nothing for production. Set $id_setting to an id of your own, such as org.example.yourapp" \
            "(docs/Signed-Builds.md)"
    case $(printf '%s' "$name" | tr '[:upper:]' '[:lower:]' | tr -cd '[:lower:][:digit:]') in
        moqui* | mrmoqui*)
            warn "$what is named \"$name\" and gets your signature: people are told to trust no signed app that calls itself" \
                "Moqui or MR Moqui. Give it a name of its own with $name_setting"
            ;;
    esac
}

# The key an Android release build is signed with: production (MOQUI_ANDROID_KEYSTORE is set), none
# (MOQUI_ANDROID_KEYSTORE=none, an unsigned build for a signer elsewhere), else development. A keystore whose key says
# that it is no production key is a development one too: a test release's, which keeps its key from one to the next.
signing_android_kind() {
    case ${MOQUI_ANDROID_KEYSTORE:-} in
        '') printf 'development\n' ;;
        none) printf 'none\n' ;;
        *) if signing_android_test_key; then printf 'development\n'; else printf 'production\n'; fi ;;
    esac
}

# Whether the certificate of the key that MOQUI_ANDROID_KEYSTORE has says in its name that it is not for production,
# which whoever looks at the app's signature reads too. No when it cannot be read.
signing_android_test_key() {
    local certificate
    certificate=$(
        signing_read_passwords MOQUI_ANDROID_KEYSTORE_PASSWORD 2>/dev/null
        signing_android_certificate "$MOQUI_ANDROID_KEYSTORE" "${MOQUI_ANDROID_KEY_ALIAS:-}"
    ) || return 1
    case $(printf '%s\n' "$certificate" | sed -n 1p | tr '[:upper:]' '[:lower:]') in
        *'not a production signature'* | *'not a release key'*) return 0 ;;
        *) return 1 ;;
    esac
}

# The signature a macOS build gets: production with an Apple certificate for distribution, development with one of
# Apple's for development, else ad hoc, with no certificate.
signing_apple_kind() {
    case ${APPLE_SIGNING_IDENTITY:-} in
        '' | -) if [ -n "${APPLE_CERTIFICATE:-}" ]; then printf 'production\n'; else printf 'adhoc\n'; fi ;;
        'Apple Development'* | 'Mac Developer'*) printf 'development\n' ;;
        *) printf 'production\n' ;;
    esac
}

# The desktop app's id and name.
desktop_app_id() { printf '%s\n' "${MOQUI_DESKTOP_APP_ID:-$SIGNING_DESKTOP_ID}"; }
desktop_app_name() { printf '%s\n' "${MOQUI_DESKTOP_APP_NAME:-$SIGNING_DESKTOP_NAME}"; }

# Dies unless the desktop app's id and name are ones every place that takes them does. The id is also the scheme of the
# app's links and the Flatpak's id: three parts or more of lower-case letters and digits. The name is also the names of
# files and folders.
desktop_identity_check() {
    local id name part
    id=$(desktop_app_id) name=$(desktop_app_name)
    case $id in
        *[!a-z0-9.]* | .* | *. | *..*) part=bad ;;
        *.*.*) part= ;;
        *) part=bad ;;
    esac
    case .$id in *.[0-9]*) part=bad ;; esac
    [ -z "$part" ] || die "MOQUI_DESKTOP_APP_ID '$id' is not an id for the desktop app: three or more parts separated by" \
        "dots, each of lower-case letters and digits and starting with a letter, such as org.example.yourapp"
    case $name in
        *[!A-Za-z0-9\ ._-]* | [!A-Za-z0-9]* | *[!A-Za-z0-9])
            die "MOQUI_DESKTOP_APP_NAME '$name' may have letters, digits, spaces, '.', '_' and '-', and starts and ends" \
                "with a letter or digit: files and folders are named by it"
            ;;
    esac
}

# The Tauri --config of a desktop app with an id or a name of its own, as JSON, else nothing. The app is built with the
# same two settings (crates/moqui-desktop/src/os/mod.rs).
desktop_identity_config() {
    local id name publisher=
    id=$(desktop_app_id) name=$(desktop_app_name)
    [ "$id" != "$SIGNING_DESKTOP_ID" ] || [ "$name" != "$SIGNING_DESKTOP_NAME" ] || return 0
    [ -z "${MOQUI_SIGNING_MAKER:-}" ] || publisher=",\"publisher\":\"$(signing_json "$MOQUI_SIGNING_MAKER")\""
    printf '{"productName":"%s","identifier":"%s","bundle":{"shortDescription":"%s on this computer"%s},"plugins":{"deep-link":{"desktop":{"schemes":["mailto","tel","sip","%s"]}}}}\n' \
        "$name" "$id" "$name" "$publisher" "$id"
}

# $1 inside a JSON string, and as XML text.
signing_json() { printf '%s' "$1" | tr -d '\000-\037' | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g'; }
signing_xml() { printf '%s' "$1" | tr -d '\000-\037' | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'; }

# The repository an app under the id $1 asks for newer releases (crates/moqui-client/src/release_check.rs): the
# project's releases are no update of someone else's app, so one that names none of its own does not ask.
signing_release_repo() {
    signing_project_id "$1" || [ -n "${MOQUI_RELEASE_REPO+set}" ] || export_var MOQUI_RELEASE_REPO ''
}

# ========== the Android keys ==========

# The JDK's keytool.
signing_keytool() {
    if [ -n "${JAVA_HOME:-}" ] && [ -x "$JAVA_HOME/bin/keytool" ]; then
        printf '%s\n' "$JAVA_HOME/bin/keytool"
    else
        command -v keytool 2>/dev/null
    fi
}

# Make the PKCS#12 keystore $1 with one RSA key of $2 bits under the alias $3, whose certificate says $4 (a
# distinguished name); its password is in SIGNING_NEW_PASSWORD, which the command line does not show.
signing_make_key() {
    local file=$1 bits=$2 alias=$3 name=$4 keytool part
    keytool=$(signing_keytool) || die "no keytool: a JDK has it (set JAVA_HOME, or put its bin on the PATH)"
    if dry_run; then
        show_cmd "$keytool" -genkeypair -keystore "$file" -alias "$alias" -keyalg RSA -keysize "$bits" -dname "$name"
        return 0
    fi
    part=$file.part
    (
        umask 077
        mkdir -p "$(dirname "$file")" && rm -f -- "$part" || exit 1
        export SIGNING_NEW_PASSWORD
        # Play asks for a key that is valid past 2033, and an app takes updates of this key alone for its whole life
        "$keytool" -genkeypair -keystore "$part" -storetype PKCS12 -storepass:env SIGNING_NEW_PASSWORD -alias "$alias" \
            -keyalg RSA -keysize "$bits" -validity 10950 -dname "$name" >/dev/null 2>"$part.log" || {
            cat "$part.log" >&2
            exit 1
        }
        mv -f -- "$part" "$file"
    ) || die "could not make the key $file"
    rm -f -- "$part.log"
}

# The development key's keystore.
signing_dev_keystore() {
    printf '%s/android-development.p12\n' "$(signing_dir)"
}

# Sign this build with the development key, made the first time: its certificate says what it is. One key for a machine,
# as Android takes an update only from the key that signed the app it has.
signing_use_dev_key() {
    local file SIGNING_NEW_PASSWORD=$SIGNING_DEV_PASSWORD
    file=$(signing_dev_keystore)
    if [ ! -f "$file" ]; then
        info "Making this machine's development key, $file"
        signing_make_key "$file" 2048 development "CN=$SIGNING_DEV_NAME"
    fi
    export MOQUI_ANDROID_KEYSTORE=$file MOQUI_ANDROID_KEYSTORE_PASSWORD=$SIGNING_DEV_PASSWORD \
        MOQUI_ANDROID_KEY_ALIAS=development MOQUI_ANDROID_KEY_PASSWORD=$SIGNING_DEV_PASSWORD
}

# The certificate of the alias $2 in the keystore $1, whose password is in MOQUI_ANDROID_KEYSTORE_PASSWORD: its owner,
# the last day it is valid and its SHA-256 fingerprint, one a line. Status 1 when it cannot be read.
signing_android_certificate() {
    local keytool text
    keytool=$(signing_keytool) || return 1
    text=$(export MOQUI_ANDROID_KEYSTORE_PASSWORD && "$keytool" -J-Duser.language=en -list -v -keystore "$1" \
        -storepass:env MOQUI_ANDROID_KEYSTORE_PASSWORD -alias "$2" 2>/dev/null) || return 1
    printf '%s\n' "$text" | awk '
        /^Owner: / && !owner { owner = 1; sub(/^Owner: /, ""); print }
        / until: / && !until { until = 1; sub(/^.* until: /, ""); print "valid until " $0 }
        /SHA256: / && !sum { sum = 1; sub(/^.*SHA256: /, ""); print "SHA-256 " $0 }'
}

# ========== the macOS server archive ==========

# Sign the server's program $1 (a copy the archive holds) on macOS with the Developer ID, when one is set, as the desktop
# bundle signs the same program: the hardened runtime, and the three entitlements the Tauri CLI gives it. $2 ends its
# identifier, which starts with the maker's id. Without a Developer ID the linker's ad hoc signature stays.
signing_server_binary() {
    local file=$1 suffix=$2 plist
    [ "$MOQ_UNAME" = Darwin ] && [ "$(signing_apple_kind)" != adhoc ] || return 0
    plist=$(mktemp "${TMPDIR:-/tmp}/moq-entitlements.XXXXXX") || die "could not make a temp file"
    cat >"$plist" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>com.apple.security.cs.allow-jit</key>
    <true/>
    <key>com.apple.security.cs.allow-unsigned-executable-memory</key>
    <true/>
    <key>com.apple.security.cs.disable-library-validation</key>
    <true/>
</dict>
</plist>
EOF
    run_cmd codesign --force --timestamp --options runtime --entitlements "$plist" \
        --identifier "$(desktop_app_id).$suffix" --sign "$APPLE_SIGNING_IDENTITY" "$file" || {
        rm -f -- "$plist"
        die "could not sign $(rel "$file") with $APPLE_SIGNING_IDENTITY"
    }
    rm -f -- "$plist"
}

# Before an archive is made on macOS with a Developer ID: the id is the maker's own, and what signs and notarizes is there.
signing_server_ready() {
    [ "$MOQ_UNAME" = Darwin ] || return 0
    case $(signing_apple_kind) in
        adhoc)
            info "The programs keep their ad hoc signatures, with no Apple Developer ID: APPLE_SIGNING_IDENTITY is not set"
            return 0
            ;;
        production) signing_gate "The server archive" "$(desktop_app_id)" MOQUI_DESKTOP_APP_ID ;;
    esac
    [ -n "${APPLE_SIGNING_IDENTITY:-}" ] && [ "$APPLE_SIGNING_IDENTITY" != - ] ||
        die "the archive is signed by codesign, which takes an identity of a keychain: import the certificate of" \
            "APPLE_CERTIFICATE there and set APPLE_SIGNING_IDENTITY"
    need_tool codesign
    signing_read_passwords APPLE_PASSWORD
    signing_notary_check || die "$SIGNING_MISSING"
    info "Signing the programs with $APPLE_SIGNING_IDENTITY"
}

# Whether the variables that notarize are whole: status 1, and why in SIGNING_MISSING, when one is missing.
signing_notary_check() {
    SIGNING_MISSING=
    if [ -n "${APPLE_ID:-}" ]; then
        [ -n "${APPLE_PASSWORD:-}${APPLE_PASSWORD_FILE:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ] ||
            SIGNING_MISSING="notarizing with APPLE_ID needs APPLE_PASSWORD (an app-specific password) and APPLE_TEAM_ID"
    elif [ -n "${APPLE_API_KEY:-}" ]; then
        [ -n "${APPLE_API_ISSUER:-}" ] || SIGNING_MISSING="notarizing with APPLE_API_KEY needs APPLE_API_ISSUER"
    fi
    [ -z "$SIGNING_MISSING" ]
}

# Have Apple notarize the signed programs "$@", which the archive holds, and wait for its answer. A program on its own has
# nowhere to keep the ticket: macOS asks Apple for it the first time the program starts.
signing_server_notarize() {
    local stage status
    [ "$MOQ_UNAME" = Darwin ] && [ "$(signing_apple_kind)" = production ] || return 0
    local -a login
    if [ -n "${APPLE_ID:-}" ]; then
        login=(--apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID")
    elif [ -n "${APPLE_API_KEY:-}" ]; then
        login=(--key "${APPLE_API_KEY_PATH:-$HOME/.appstoreconnect/private_keys/AuthKey_$APPLE_API_KEY.p8}" \
            --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER")
    else
        warn "signed, not notarized: neither APPLE_ID nor APPLE_API_KEY is set"
        return 0
    fi
    if dry_run; then
        show_cmd xcrun notarytool submit programs.zip --wait
        return 0
    fi
    stage=$(mktemp -d "${TMPDIR:-/tmp}/moq-notarize.XXXXXX") || die "could not make a temp directory"
    info "Waiting for Apple to notarize the programs"
    zip -qj "$stage/programs.zip" "$@" && xcrun notarytool submit "$stage/programs.zip" --wait "${login[@]}" >"$stage/log" 2>&1
    status=$?
    sed 's/^/  /' "$stage/log" 2>/dev/null
    # notarytool ends with 0 for a submission it answered, whatever the answer
    [ "$status" -ne 0 ] || grep -q 'status: Accepted' "$stage/log" || status=1
    rm -rf -- "${stage:?}"
    [ "$status" -eq 0 ] || die "Apple did not notarize the programs (xcrun notarytool log <id> says why)"
}

# ========== the task ==========

task_signing() {
    case ${1:-} in
        init)
            shift
            signing_init "$@"
            ;;
        '') signing_status ;;
        *) die "signing: unknown argument $1 (./moq help signing)" ;;
    esac
}

# How a build made now is signed, for each app, what is missing, and the address a server has to allow for each id.
# Status 1 when a build would stop.
signing_status() {
    local file name line id kind wrong=0
    signing_load
    if file=$(signing_conf_file) && [ -f "$file" ]; then
        info "Settings: $file, and the environment"
    elif [ -n "$file" ]; then
        info "Settings: the environment alone (no $file; ./moq signing init writes one)"
    else
        info "Settings: the environment alone (MOQUI_SIGNING_CONF=none)"
    fi
    [ -z "${MOQUI_SIGNING_MAKER:-}" ] || info "Made by: $MOQUI_SIGNING_MAKER"

    info ''
    kind=$(signing_android_kind)
    id=${MOQUI_ANDROID_APP_ID:-$SIGNING_ANDROID_ID}
    heading "Android (./moq android build --release): $(signing_kind_words "$kind")"
    info "  id $id, named \"$(android_app_label "$kind" '')\""
    case $kind${MOQUI_ANDROID_KEYSTORE:+ key} in
        'production key' | 'development key')
            if ! signing_try signing_android_ready "The Android app" "$id" MOQUI_ANDROID_APP_ID \
                "$(android_app_label "$kind" '')" MOQUI_ANDROID_APP_LABEL; then
                wrong=1
            else
                signing_read_passwords MOQUI_ANDROID_KEYSTORE_PASSWORD 2>/dev/null
                if name=$(signing_android_certificate "$MOQUI_ANDROID_KEYSTORE" "$MOQUI_ANDROID_KEY_ALIAS"); then
                    while IFS= read -r line; do info "  $line"; done <<<"$name"
                else
                    info "  ! keytool could not read the key $MOQUI_ANDROID_KEY_ALIAS of $MOQUI_ANDROID_KEYSTORE (the password, the alias, or no JDK here)"
                    wrong=1
                fi
            fi
            ;;
        development*)
            if [ -f "$(signing_dev_keystore)" ]; then
                info "  with $(signing_dev_keystore)"
            else
                info "  with a key the first such build makes, $(signing_dev_keystore)"
            fi
            ;;
    esac

    info ''
    kind=$(signing_apple_kind)
    id=$(desktop_app_id)
    heading "macOS (./moq desktop build, ./moq archive): $(signing_kind_words "$kind")"
    info "  id $id, named \"$(desktop_app_name)\""
    signing_try desktop_identity_check || wrong=1
    if [ "$kind" != adhoc ]; then
        [ "$kind" != production ] || signing_try signing_gate "The desktop app" "$id" MOQUI_DESKTOP_APP_ID \
            "$(desktop_app_name)" MOQUI_DESKTOP_APP_NAME || wrong=1
        info "  identity ${APPLE_SIGNING_IDENTITY:-in APPLE_CERTIFICATE}"
        if [ -n "${APPLE_CERTIFICATE:-}" ] && [ -z "${APPLE_CERTIFICATE_PASSWORD:-}${APPLE_CERTIFICATE_PASSWORD_FILE:-}" ]; then
            info "  ! APPLE_CERTIFICATE needs APPLE_CERTIFICATE_PASSWORD"
            wrong=1
        fi
        [ -n "${APPLE_SIGNING_IDENTITY:-}" ] ||
            info "  for the desktop app alone: ./moq archive needs the certificate in a keychain, and APPLE_SIGNING_IDENTITY"
        if ! signing_notary_check; then
            info "  ! $SIGNING_MISSING"
            wrong=1
        elif [ -n "${APPLE_ID:-}${APPLE_API_KEY:-}" ]; then
            info "  notarized with $([ -n "${APPLE_ID:-}" ] && echo APPLE_ID || echo APPLE_API_KEY)"
        else
            info "  not notarized: neither APPLE_ID nor APPLE_API_KEY is set, and macOS then warns whoever opens it"
        fi
        signing_apple_certificate | sed 's/^/  /'
    fi

    info ''
    heading "Linux (./moq desktop build --bundles flatpak): no signature"
    info "  id $id, named \"$([ "$(desktop_app_name)" = "$SIGNING_DESKTOP_NAME" ] && echo 'MR Moqui' || desktop_app_name)\""

    info ''
    heading "Updates inside the desktop app: $([ -n "${MOQUI_DESKTOP_UPDATER_ENDPOINT:-}" ] && echo "from $MOQUI_DESKTOP_UPDATER_ENDPOINT" || echo none)"
    if [ -n "${MOQUI_DESKTOP_UPDATER_PUBKEY:-}${MOQUI_DESKTOP_UPDATER_ENDPOINT:-}" ]; then
        signing_try signing_updater_check || wrong=1
    fi
    heading "A release's files (./moq release-archives): $(release_name)-<version>-..."
    info "  SHA256SUMS signed by $(release_signer), with the public key in $(rel "$(release_signers_file)")"

    signing_redirects
    return "$wrong"
}

# Run a check that dies, and show what it says among the status's lines; its status.
signing_try() {
    ("$@") 2>&1 | sed 's/^moq: /  ! /'
    return "${PIPESTATUS[0]}"
}

signing_updater_check() { desktop_updater_config >/dev/null; }

# What a kind of signature is, for the status.
signing_kind_words() {
    case $1 in
        production) printf 'signed with your production key\n' ;;
        development) printf 'a development signature\n' ;;
        adhoc) printf 'ad hoc, no certificate (a development build)\n' ;;
        none) printf 'not signed (MOQUI_ANDROID_KEYSTORE=none)\n' ;;
    esac
}

# On a Mac, the certificate of APPLE_SIGNING_IDENTITY in its keychains.
signing_apple_certificate() {
    [ "$MOQ_UNAME" = Darwin ] && [ -n "${APPLE_SIGNING_IDENTITY:-}" ] || return 0
    security find-certificate -c "$APPLE_SIGNING_IDENTITY" -p 2>/dev/null |
        openssl x509 -noout -enddate -fingerprint -sha256 2>/dev/null ||
        printf '! no certificate %s in the keychains here\n' "$APPLE_SIGNING_IDENTITY"
}

# The redirect URIs of the ids that a server does not allow by default (crates/moqui-core/src/service/sso_app.rs), for
# the sign-in through an identity provider.
signing_redirects() {
    local desktop android=$SIGNING_ANDROID_ID
    desktop=$(desktop_app_id)
    [ "$desktop" != "$SIGNING_DESKTOP_ID" ] || return 0
    info ''
    heading "On each server the desktop app signs in to"
    info "  For the sign-in through an identity provider, allow the app's address in the instance conf:"
    info "  <webapp name=\"webroot\" app-redirect-uris=\"$SIGNING_DESKTOP_ID:/sso $android:/sso $desktop:/sso\"/>"
}

# ./moq signing init: the settings file, with the values given and the rest as comments, and with --android-key the
# Android key.
signing_init() {
    local file dir maker='' id='' name='' android_key='' keystore password_file
    while [ $# -gt 0 ]; do
        case $1 in
            --android-key) android_key=1 ;;
            --maker | --id | --name)
                [ -n "${2:-}" ] || die "$1 needs a value"
                case $1 in --maker) maker=$2 ;; --id) id=$2 ;; --name) name=$2 ;; esac
                shift
                ;;
            --maker=*) maker=${1#--maker=} ;;
            --id=*) id=${1#--id=} ;;
            --name=*) name=${1#--name=} ;;
            *) die "signing init: unknown option $1 (./moq help signing)" ;;
        esac
        shift
    done
    file=$(signing_conf_file) || die "MOQUI_SIGNING_CONF=none names no settings file to write"
    dir=$(signing_dir)
    keystore=$dir/android-production.p12
    password_file=$dir/android-production.password
    case $maker$name in *[[:cntrl:]]*) die "--maker and --name are one line each" ;; esac
    if [ -n "$id$name" ]; then
        (
            [ -z "$id" ] || MOQUI_DESKTOP_APP_ID=$id
            [ -z "$name" ] || MOQUI_DESKTOP_APP_NAME=$name
            desktop_identity_check
        ) || exit 1
        [ -z "$id" ] || ! signing_project_id "$id" || die "--id $id is the MR Moqui project's: give an id of your own, such as org.example.yourapp"
    fi
    if [ -e "$file" ]; then
        [ -n "$android_key" ] && [ -z "$maker$id$name" ] ||
            die "$file is there already: edit it (./moq help signing lists the settings)"
        ! grep -q '^[[:space:]]*MOQUI_ANDROID_KEYSTORE[[:space:]]*=' "$file" || die "$file names a keystore already (MOQUI_ANDROID_KEYSTORE)"
    fi
    if [ -n "$android_key" ]; then
        [ ! -e "$keystore" ] && [ ! -e "$password_file" ] ||
            die "$keystore is there already: an app takes updates of its first key alone, so it is never replaced here"
        if [ -z "$maker" ] && [ -f "$file" ]; then
            maker=$(signing_load && printf '%s' "${MOQUI_SIGNING_MAKER:-}") || exit 1
            [ -n "$maker" ] || die "--android-key needs the maker, whom the key's certificate names: set MOQUI_SIGNING_MAKER in $file"
        fi
        [ -n "$maker" ] || die "--android-key needs --maker: the key's certificate names who signs"
    fi
    if dry_run; then
        info "Would write $file${android_key:+ and make $keystore}"
        return 0
    fi
    (umask 077 && mkdir -p "$dir" "$(dirname "$file")") || die "could not make $dir"
    if [ ! -e "$file" ]; then
        (umask 077 && signing_conf_template "$maker" "$id" "$name" >"$file") || die "could not write $file"
        info "Wrote $file"
    fi
    if [ -n "$android_key" ]; then
        local SIGNING_NEW_PASSWORD
        SIGNING_NEW_PASSWORD=$(LC_ALL=C tr -dc 'A-Za-z0-9' </dev/urandom 2>/dev/null | head -c 40)
        [ ${#SIGNING_NEW_PASSWORD} -eq 40 ] || die "could not make a password"
        signing_make_key "$keystore" 4096 production "CN=$(signing_dname "$maker")"
        (umask 077 && printf '%s\n' "$SIGNING_NEW_PASSWORD" >"$password_file") || die "could not write $password_file"
        printf '\nMOQUI_ANDROID_KEYSTORE=%s\nMOQUI_ANDROID_KEYSTORE_PASSWORD_FILE=%s\nMOQUI_ANDROID_KEY_ALIAS=production\n' \
            "$keystore" "$password_file" >>"$file" || die "could not write $file"
        info "Made the Android key $keystore, its password in $password_file"
        info "Keep a copy of both where you will not lose it: Android takes an update only from the key that signed the app."
    fi
    info "./moq signing shows how a build is signed now."
}

# A name inside a certificate's distinguished name.
signing_dname() { printf '%s' "$1" | sed 's/[\\,+"<>;=#]/\\&/g'; }

# The settings file's text, with the maker $1, the id $2 and the name $3 when given.
signing_conf_template() {
    local maker=$1 id=$2 name=$3
    cat <<EOF
# How this machine signs its builds of MR Moqui: docs/Signed-Builds.md, and ./moq help signing for every setting.
# NAME=value lines, read as text and never run; the environment wins. A file is an absolute path, or starts with ~/.
# Keep it out of any repository. Each password can be in a file of its own instead: <NAME>_FILE.

# Who makes and signs these builds, as they say it
$(signing_conf_line MOQUI_SIGNING_MAKER "$maker" 'Example Co')

# The apps' own ids and names, without which no production key signs them
$(signing_conf_line MOQUI_DESKTOP_APP_ID "$id" org.example.yourapp)
$(signing_conf_line MOQUI_DESKTOP_APP_NAME "$name" 'Your App')
$(signing_conf_line MOQUI_ANDROID_APP_ID "$id" org.example.yourapp)
$(signing_conf_line MOQUI_ANDROID_APP_LABEL "$name" 'Your App')
# The phone APK (./moq android build --phone), when you make both
#MOQUI_ANDROID_PHONE_APP_ID=${id:-org.example.yourapp}.phone
#MOQUI_ANDROID_PHONE_APP_LABEL=${name:-Your App} Phone

# Android: the upload or signing key (./moq signing init --android-key makes one)
#MOQUI_ANDROID_KEYSTORE=~/.config/moqui/android-production.p12
#MOQUI_ANDROID_KEYSTORE_PASSWORD_FILE=~/.config/moqui/android-production.password
#MOQUI_ANDROID_KEY_ALIAS=production

# macOS: the Developer ID certificate in the keychain, and the account that notarizes
#APPLE_SIGNING_IDENTITY=Developer ID Application: Example Co (TEAMID)
#APPLE_ID=
#APPLE_PASSWORD_FILE=
#APPLE_TEAM_ID=

# Updates inside the desktop app: the feed and the keys of cargo tauri signer generate
#MOQUI_DESKTOP_UPDATER_ENDPOINT=https://downloads.example.org/latest.json
#MOQUI_DESKTOP_UPDATER_PUBKEY=
#TAURI_SIGNING_PRIVATE_KEY=
#TAURI_SIGNING_PRIVATE_KEY_PASSWORD_FILE=

# Your releases: the git repository whose tags the apps check, the start of the files' names, who signs SHA256SUMS with
# which public key, and your page about the downloads
#MOQUI_RELEASE_REPO=https://git.example.org/yourapp.git
$(signing_conf_line MOQUI_RELEASE_NAME "$(signing_file_name "$name")" yourapp)
#MOQUI_RELEASE_SIGNER=yourapp
#MOQUI_RELEASE_SIGNERS=~/yourapp/release-signers
#MOQUI_RELEASE_DOWNLOADS=~/yourapp/Downloads.md
EOF
}

# The name $1 as the files of a release start with it: lower case, a dash for what is no letter or digit; nothing when it has
# none of them.
signing_file_name() {
    printf '%s' "$1" | tr '[:upper:]' '[:lower:]' | LC_ALL=C sed -e 's/[^a-z0-9][^a-z0-9]*/-/g' -e 's/^-//' -e 's/-$//'
}

# One line of it: $1 set to $2, else a comment with the example $3.
signing_conf_line() {
    if [ -n "$2" ]; then printf '%s=%s\n' "$1" "$2"; else printf '#%s=%s\n' "$1" "$3"; fi
}

# ========== help ==========

help_signing() {
    cat <<'EOF'
Shows how the builds made on this machine are signed, and sets up a production signature of your own.

Every build is a development build unless you give it a production key: an Android release is signed with a
development key made on this machine, whose certificate says so, and a macOS build ad hoc, with no
certificate. The MR Moqui project makes no other kind. To give people a signed app, sign your own build under
your own name and id (docs/Signed-Builds.md):

    ./moq signing                   how each build is signed now, what is missing, the certificate and until
                                    when it is valid, and the address servers have to allow; exit 1 when
                                    something would stop a build
    ./moq signing init              writes the settings file, with the usual settings in it, those not given
                                    as comments
      --maker NAME                  who signs: the certificate's and the packages' name
      --id ID                       your apps' id, such as org.example.yourapp
      --name NAME                   your apps' name
      --android-key                 makes the Android key too, with a password of its own, or adds one to a
                                    settings file that has none

The settings file is ~/.config/moqui/signing.conf (under XDG_CONFIG_HOME when set), or MOQUI_SIGNING_CONF; none
there builds without one. It has NAME=value lines, read as text and never run. What the environment sets wins,
and each password may be in a file instead (<NAME>_FILE, its first line). A settings file with a password in it
that others on the machine can read is refused. ./moq desktop build, android build, archive and release-archives
read it; dev runs do not.

A production key signs no app whose id is org.moqui.*, and one named like Moqui or MR Moqui gets a warning.
A key whose certificate's name has "not a release key" or "not a production signature" counts as a development key.

    MOQUI_SIGNING_MAKER             who makes and signs the builds
    MOQUI_DESKTOP_APP_ID, MOQUI_DESKTOP_APP_NAME
                                    the desktop app's id and name (default org.moqui.desktop, MR-Moqui)
    MOQUI_ANDROID_APP_ID, MOQUI_ANDROID_APP_LABEL, MOQUI_ANDROID_RES
                                    the Android app's id, name and icon (a res folder)
    MOQUI_ANDROID_PHONE_APP_ID, MOQUI_ANDROID_PHONE_APP_LABEL
                                    the phone APK's (android build --phone)
    MOQUI_ANDROID_KEYSTORE, MOQUI_ANDROID_KEYSTORE_PASSWORD, MOQUI_ANDROID_KEY_ALIAS, MOQUI_ANDROID_KEY_PASSWORD
                                    the Android key (./moq help android); MOQUI_ANDROID_KEYSTORE=none builds
                                    unsigned, for a signer elsewhere
    APPLE_SIGNING_IDENTITY          macOS: the certificate's name in the keychain (or APPLE_CERTIFICATE and
                                    APPLE_CERTIFICATE_PASSWORD, for the desktop app)
    APPLE_ID, APPLE_PASSWORD, APPLE_TEAM_ID
                                    macOS: notarize (or APPLE_API_KEY, APPLE_API_ISSUER, APPLE_API_KEY_PATH)
    MOQUI_DESKTOP_UPDATER_PUBKEY, MOQUI_DESKTOP_UPDATER_ENDPOINT, TAURI_SIGNING_PRIVATE_KEY,
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD
                                    updates inside the desktop app (./moq help desktop)
    MOQUI_RELEASE_REPO              the git repository whose v<version> tags the apps check for a newer release;
                                    an app with an id of its own asks nobody unless this is set
    MOQUI_RELEASE_NAME, MOQUI_RELEASE_SIGNER, MOQUI_RELEASE_SIGNERS, MOQUI_RELEASE_HOMES, MOQUI_RELEASE_DOWNLOADS
                                    a release of your own (./moq help release-archives)

Examples:
  ./moq signing init --maker "Example Co" --id org.example.yourapp --name "Your App" --android-key
  MOQUI_SIGNING_CONF=none ./moq android build --release --apk     a development build, whatever the file says
EOF
}
