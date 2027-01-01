# shellcheck shell=bash
# moq's ./moq archive. Sourced by moq, which holds the task table; bash 3.2, as moq is.

# ========== archive ==========

# The archive for a file name ($1, may be empty) and default extension ($2, .zip or .tgz): relative to the caller's
# directory, the extension added unless it has one, and the default name inside a directory.
archive_path() {
    local file=$1 default
    default=mr-moqui-$(date +%Y%m%d)$2
    if [ -z "$file" ]; then
        abs_path "$default"
        return
    fi
    file=$(abs_path "$file")
    case $file in
        */)
            printf '%s\n' "$file$default"
            return
            ;;
    esac
    if [ -d "$file" ]; then
        printf '%s/%s\n' "$file" "$default"
        return
    fi
    case $file in *.zip | *.tgz | *.tar.gz) ;; *) file=$file$2 ;; esac
    printf '%s\n' "$file"
}

package_name() {
    case $1 in
        # default) echo Default ;;
        lite) echo Lite ;;
        debug) echo Debug ;;
        release) echo Maximal ;;
        enterprise) echo Enterprise ;;
    esac
}

# The README.txt's part on starting: a first start, which makes the seal, the database and the first administrator, or
# with a database in the archive ($1 not empty) the unsealing of the one it has.
archive_readme_start() {
    if [ -n "$1" ]; then
        cat <<'EOF'

Start
  A production server starts sealed and opens no port until it is unsealed. Run ./moqui at a terminal and
  it asks for the passphrase of its seal, the one of the server this archive was made from.
EOF
        return 0
    fi
    cat <<'EOF'

First start
  1. To make the first administrator in the browser, put this line in a file named .env in this directory:
       moqui_conf__user_facade__login__initial_admin_enabled=true
  2. Run ./moqui at a terminal. A production server starts sealed and opens no port until its keys are
     made: it asks for a new passphrase, then shows five recovery shares, once. Any three of them open it
     without the passphrase, so write them down and keep them off this server.
  3. It makes its database and loads the first data, which takes about a minute. Unless MoquiConf.xml says
     otherwise it then listens on every address: HTTPS on port 8443, with a self-signed certificate the
     browser warns of, and SSH on port 2222.
  4. Open https://localhost:8443/Login and choose Create Initial Admin Account. From another machine it
     also asks for the setup secret, which is in log/moqui.log on the line "No user account exists yet".
     Then take the line out of .env.
  Each later start asks for the passphrase. To run it as a service, unsealed by a TPM or by an operator:
  https://github.com/moqui/mr-moqui/blob/master/docs/Run-Deploy.md
EOF
}

# README.txt of an archive. $1 file, $2 directory name, $3 binary, $4 package, $5 conf, then the runtime entries.
archive_readme() {
    local file=$1 name=$2 bin=$3 package=$4 conf=$5 commit version entry list='' secrets='' database=''
    shift 5
    for entry in "$@"; do
        list="$list ${entry#"$name"/}"
        [ "$entry" != "$name/.env" ] || secrets=1
        [ "$entry" != "$name/db" ] || ! archive_has_database || database=1
    done
    commit=$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null) || commit=
    if [ -n "$commit" ] && [ -n "$(git -C "$ROOT" status --porcelain --untracked-files=no 2>/dev/null)" ]; then
        commit="$commit, with local changes"
    fi
    version=$(run_moqui "$bin" version 2>/dev/null) || version=
    {
        printf '%s\n\n' "$name"
        printf 'MR Moqui, from ./moq archive on %s%s.\n' "$(date +%Y-%m-%d)" "${commit:+ (commit $commit)}"
        printf 'The %s package, built for %s.\n' "$(package_name "$package")" "$(uname -sm)"
        [ -z "$version" ] || printf '%s\n' "$version" | sed 's/^/  /'
        cat <<EOF

Run
  cd $name && ./moqui starts the server on the listeners selected by MoquiConf.xml: this directory is its
  runtime, found from the working directory. ./moqui help lists its other commands and options.

  MoquiConf.xml is this instance's conf, merged over the framework defaults, a copy of
  $(rel "$conf").
  Edit it for this host, or choose another conf with --conf or MOQUI_CONF.

  With the embedded Postgres, the first start unpacks it from the binary into install/postgres/.
$(archive_readme_start "$database")

Contents
  moqui, $(if [ -n "${ARCHIVE_ML_HELPER:-}" ]; then printf '%s, ' "$(basename "$ARCHIVE_ML_HELPER")"; fi)MoquiConf.xml, README.txt, LICENSE.md, and from the runtime:$list
  Left out: log, tmp, save, install, db/install, .git, component target/ directories,${ARCHIVE_LEFT_OUT}
  OpenSearch logs and pid files$(if [ -n "${ARCHIVE_GPL_HELPER:-}" ]; then
            printf ', and a copy of the GPL helper put in the runtime.\n'
            printf '  moqui-gpl-helper (GPL-3.0, a separate program moqui starts for mesh radios and media processing)\n'
            printf '  is beside moqui, with its source offer in moqui-gpl-helper-SOURCE-OFFER.txt.'
        else
            printf ', and the GPL helper (moqui-gpl-helper, left out by --no-gpl-helper: installed on its own,\n'
            printf '  docs/Run-Deploy.md, Optional services).'
        fi)
EOF
        if [ -n "${ARCHIVE_ML_HELPER:-}" ]; then
            cat <<EOF

  $(basename "$ARCHIVE_ML_HELPER") is the built-in engine's program (local models), which moqui starts
  beside it, with candle's Vulkan for a GPU when it was built where glslc is. The CUDA build,
  moqui-ml-helper-cuda, is installed beside it separately (docs/ai/Built-In-Models.md, The helper process).
EOF
        fi
        if [ -n "$secrets" ]; then
            cat <<EOF

  .env holds the generated secrets of this instance, among them the key of the database's
  encrypted fields. Keep it with the database, and keep this archive private.
EOF
        fi
    } >"$file"
}

# Whether the archive takes a database: the embedded Postgres cluster in the runtime, made (its data has PG_VERSION).
archive_has_database() {
    [ -f "$CLUSTER_DIR/data/PG_VERSION" ]
}

# The package whose target directory holds the binary $1 (with --nobuild the debug one may be taken), for the GPL helper
# beside it.
archive_binary_package() {
    case $(basename "$(dirname "$1")") in
        debug) echo debug ;;
        *) echo "${OPT_PACKAGE:-release}" ;;
    esac
}

# The exclude patterns of crates/moqui-embedded/archive-excludes.txt, which the runtime built into the binary leaves out
# too, for an archive whose top directory is $1: a name at any depth, a name ending in / at the top of a component. The
# GPL helper's names only below the top, where the archive puts its own copy (a tar applies its excludes to the top
# files too); task_archive leaves out the runtime's own copy at its top.
archive_excludes() {
    local name=$1 line set component dir
    while IFS= read -r line || [ -n "$line" ]; do
        case $line in
            '' | '#'*) continue ;;
            moqui-gpl-helper | moqui-gpl-helper.exe) printf '%s\n' "$name/*/$line" "$name/*/$line/*" ;;
            */)
                # named one by one, since a wildcard would also take a directory of that name deeper in a component
                for set in "${COMPONENT_SETS[@]}"; do
                    for component in "$RUNTIME_DIR/$set"/*/; do
                        [ -d "$component${line%/}" ] || continue
                        dir=$name/$set/$(basename "$component")/${line%/}
                        printf '%s\n' "$dir" "$dir/*"
                    done
                done
                ;;
            '*'*) printf '%s\n' "$line" ;;
            *) printf '%s\n' "*/$line" "*/$line/*" ;;
        esac
    done <"$ROOT/crates/moqui-embedded/archive-excludes.txt"
}

# Whether archive-excludes.txt leaves out the path $1, relative to its component's directory (or to conf/).
archive_leaves_out() {
    local path=$1 line
    while IFS= read -r line || [ -n "$line" ]; do
        case $line in
            '' | '#'*) ;;
            */) case $path/ in "$line"*) return 0 ;; esac ;;
            '*'*) case $path in *"${line#\*}") return 0 ;; esac ;;
            *) case /$path/ in */"$line"/*) return 0 ;; esac ;;
        esac
    done <"$ROOT/crates/moqui-embedded/archive-excludes.txt"
    return 1
}

# archive-excludes.txt as rsync's exclude patterns for a copy of components/ (or of conf/), one a line.
archive_rsync_excludes() {
    local line
    while IFS= read -r line || [ -n "$line" ]; do
        case $line in
            '' | '#'*) ;;
            */) printf '%s\n' "/*/*/$line" ;;
            *) printf '%s\n' "$line" ;;
        esac
    done <"$ROOT/crates/moqui-embedded/archive-excludes.txt"
}

# The entries of runtime/ that ./moq archive --no-data takes: the program's, with the downloads and save/ as their own
# options say. A directory nobody listed stays out, and is named, unless --with-dir names it.
archive_program_entry() {
    case $1 in
        components | conf | README.md | opensearch* | chromium* | save) return 0 ;;
    esac
    return 1
}

# The SHA-256 of the file $1, in sha256sum's format with the file's base name.
sha256_line() {
    local sum
    if command -v sha256sum >/dev/null 2>&1; then
        sum=$(sha256sum "$1" | awk '{print $1}')
    else
        sum=$(shasum -a 256 "$1" | awk '{print $1}')
    fi
    printf '%s  %s\n' "$sum" "$(basename "$1")"
}

# ./moq archive --binary [file]: the binary alone, gzipped, with the runtime built in (--embed production unless another
# level is asked for), and beside it the checksums of its parts and of the .gz (moqui embedded checksum), which the
# binary checks at startup when the file is put where it looks; for a package with ml, the built-in engine's CPU helper
# gzipped beside it as <name>-ml-helper.gz (plans/archive/ML-Helper.md H-5); and the GPL helper as <name>-gpl-helper.gz
# with <name>-gpl-helper-SOURCE-OFFER.txt, unless $3 is 0 (--no-gpl-helper); with $4 (--ml-helper-downloads) the ML
# helpers' downloads beside it. $1 the file name, $2 force.
archive_binary() {
    local file=$1 force=$2 no_gpl=$3 ml_downloads=$4 out sums bin default helper='' helper_out='' gpl='' gpl_out='' gpl_offer=''
    need_tool gzip
    [ -n "$OPT_EMBED" ] || OPT_EMBED=production
    default=moqui-$(date +%Y%m%d).gz
    if [ -z "$file" ]; then
        out=$(abs_path "$default")
    elif [ -d "$file" ]; then
        out=$(abs_path "${file%/}")/$default
    else
        case $file in *.gz) out=$(abs_path "$file") ;; *) out=$(abs_path "$file.gz") ;; esac
    fi
    sums=${out%.gz}.sha256
    ! package_has_ml "${OPT_PACKAGE:-release}" || helper_out=${out%.gz}-ml-helper.gz
    if gpl_helper_packaged "${OPT_PACKAGE:-release}" "$no_gpl"; then
        gpl_out=${out%.gz}-gpl-helper.gz
        gpl_offer=${out%.gz}-gpl-helper-SOURCE-OFFER.txt
    fi
    [ -d "$(dirname "$out")" ] || die "no directory $(rel "$(dirname "$out")") for $(basename "$out")"
    if [ -z "$force" ]; then
        local there
        for there in "$out" "$sums" "$helper_out" "$gpl_out" "$gpl_offer"; do
            [ -z "$there" ] || [ ! -e "$there" ] || die "$(rel "$there") is there already; -f replaces it and the files written with it"
        done
    fi
    # the module is built in with the webroot, even with --nobuild
    ensure_js
    ensure_vault_wasm
    js_report_fonts || return 1
    # moqui built with its CPU ML helper beside it (ML_HELPER_NEEDED), or under --nobuild the newer binary: the helper is
    # the one in its directory
    bin=$(ML_HELPER_NEEDED=1 moqui_binary "${OPT_PACKAGE:-release}") || exit 1
    if [ -n "$helper_out" ]; then
        helper=$(ml_helper_beside "$bin") || exit 1
        archive_ml_helper_vulkan "$helper"
    fi
    if [ -n "$gpl_out" ]; then
        gpl=$(gpl_helper_for_package "$(archive_binary_package "$bin")") || exit 1
    fi
    [ -z "$ml_downloads" ] || archive_ml_helper_downloads "$(dirname "$out")" "$bin" "$force" check
    if dry_run; then
        show_cmd gzip -9 -c "$bin" ">" "$out"
        show_cmd "$bin" embedded checksum ">" "$sums"
        [ -z "$helper" ] || show_cmd gzip -9 -c "$helper" ">" "$helper_out"
        [ -z "$gpl" ] || show_cmd gzip -9 -c "$gpl" ">" "$gpl_out"
        [ -z "$ml_downloads" ] || archive_ml_helper_downloads "$(dirname "$out")" "$bin" "$force"
        return 0
    fi
    local bin_built=$bin gpl_built=$gpl
    if [ "$MOQ_UNAME" = Darwin ] && [ "$(signing_apple_kind)" != adhoc ]; then
        # the Developer ID signs copies: the build's own stay as they are
        ARCHIVE_SIGNED=$(mktemp -d "$(dirname "$out")/.moq-archive.XXXXXX") || die "could not make a temp directory"
        trap 'rm -rf -- "${ARCHIVE_SIGNED:?}"' EXIT
        local -a programs_signed
        programs_signed=("$ARCHIVE_SIGNED/moqui")
        archive_stage_program "$bin" "$ARCHIVE_SIGNED/moqui" server || die "could not copy $(rel "$bin")"
        bin=$ARCHIVE_SIGNED/moqui
        if [ -n "$helper" ]; then
            archive_stage_program "$helper" "$ARCHIVE_SIGNED/moqui-ml-helper" ml-helper || die "could not copy $(rel "$helper")"
            helper=$ARCHIVE_SIGNED/moqui-ml-helper
            programs_signed+=("$helper")
        fi
        if [ -n "$gpl" ]; then
            archive_stage_program "$gpl" "$ARCHIVE_SIGNED/moqui-gpl-helper" gpl-helper || die "could not copy $(rel "$gpl")"
            gpl=$ARCHIVE_SIGNED/moqui-gpl-helper
            programs_signed+=("$gpl")
        fi
        signing_server_notarize "${programs_signed[@]}"
    fi
    info "Writing $(rel "$out")"
    if ! gzip -9 -c "$bin" >"$out.part"; then
        rm -f -- "$out.part"
        die "could not write $(rel "$out")"
    fi
    mv -- "$out.part" "$out" || die "could not move $(rel "$out.part") to $(rel "$out")"
    if ! {
        printf '# The parts built into %s (moqui embedded checksum), checked at startup when this file is the\n' \
            "$(basename "$out" .gz)"
        printf '# runtime'"'"'s embedded.sha256 or moqui_embedded_checksums names it, and the .gz itself\n'
        printf '# (sha256sum -c --ignore-missing).\n'
        run_moqui "$bin" embedded checksum && sha256_line "$out"
    } >"$sums.part"; then
        rm -f -- "$sums.part"
        die "could not write $(rel "$sums")"
    fi
    mv -- "$sums.part" "$sums" || die "could not move $(rel "$sums.part") to $(rel "$sums")"
    local programs
    programs=$(embed_features | tr ',' '\n' | sed -n 's/^embed-\(opensearch\|chromium\)$/\1/p' | paste -sd, - | sed 's/,/ and /')
    info "Created $(rel "$out") ($(tidy_human_kb "$(du -sk "$out" | awk '{print $1}')")): the $(package_name "${OPT_PACKAGE:-release}") binary with the $OPT_EMBED runtime${programs:+ and $programs} built in, and $(rel "$sums")"
    info "To deploy: gunzip it into an empty directory and run ./moqui there; put $(basename "$sums") there as embedded.sha256 to check the binary at startup"
    if [ -n "$helper" ]; then
        if ! gzip -9 -c "$helper" >"$helper_out.part"; then
            rm -f -- "$helper_out.part"
            die "could not write $(rel "$helper_out")"
        fi
        mv -- "$helper_out.part" "$helper_out" || die "could not move $(rel "$helper_out.part") to $(rel "$helper_out")"
        info "Created $(rel "$helper_out") ($(tidy_human_kb "$(du -sk "$helper_out" | awk '{print $1}')")): the built-in engine's CPU helper; gunzip it beside moqui as moqui-ml-helper (mode 755) for local models"
    fi
    if [ -n "$gpl" ]; then
        if ! gzip -9 -c "$gpl" >"$gpl_out.part"; then
            rm -f -- "$gpl_out.part"
            die "could not write $(rel "$gpl_out")"
        fi
        mv -- "$gpl_out.part" "$gpl_out" || die "could not move $(rel "$gpl_out.part") to $(rel "$gpl_out")"
        gpl_helper_source_offer "$gpl_offer" "$gpl_built" || die "could not write $(rel "$gpl_offer")"
        info "Created $(rel "$gpl_out") ($(tidy_human_kb "$(du -sk "$gpl_out" | awk '{print $1}')")) and $(rel "$gpl_offer"): the GPL helper (GPL-3.0, a separate program) and its source offer; gunzip it beside moqui as $(basename "$gpl") (mode 755) for mesh radios and media processing"
    fi
    [ -z "$ml_downloads" ] || archive_ml_helper_downloads "$(dirname "$out")" "$bin_built" "$force"
}

# Whether the ML helper $1 packaged has candle's Vulkan, said; one without it is refused except on macOS (Metal is its
# GPU) or with --cpu-ml-helper (ARCHIVE_CPU_ML_HELPER), so a release does not ship a CPU-only helper by accident
# (plans/archive/Candle-Vulkan.md VK3).
archive_ml_helper_vulkan() {
    local helper=$1
    ml_helper_vulkan_system && ! dry_run || return 0
    if ml_helper_has_vulkan "$helper"; then
        info "The ML helper packaged has candle's Vulkan" >&2
    elif [ -n "${ARCHIVE_CPU_ML_HELPER:-}" ]; then
        warn "the ML helper packaged has no candle's Vulkan (built without glslc): it computes on the CPU (--cpu-ml-helper)"
    else
        die "the ML helper $(rel "$helper") has no candle's Vulkan (built without a glslc; ./moq build said why): build it where one is, or package it so with --cpu-ml-helper
$(ml_helper_glslc_hint)"
    fi
}

# ========== the ML helpers' downloads ==========

# The helpers' downloads (plans/archive/Candle-Vulkan.md §6, RH5): with --ml-helper-downloads, beside the archive, one for each
# ML helper beside the binary $2 (the default one, and the CUDA one when it was built), each moqui-ml-helper-<version>-
# <os>-<arch>-<kind>.tar.gz (.zip on Windows) with its .sha256, in the directory $1; $3 force. A helper on its own: for
# a GPU in another machine (moqui-ml-helper serve), or beside a server built without glslc. With $4 (check), before
# the archive is written: the helpers checked, no download there already unless $3, and their notices made (in
# ARCHIVE_ML_NOTICES), so nothing is written when one of them fails; without it the downloads are written.
archive_ml_helper_downloads() {
    local dir=$1 bin=$2 force=$3 check=${4:-} helper cuda kind used
    package_has_ml "$(basename "$(dirname "$bin")")" ||
        die "--ml-helper-downloads: the $(package_name "${OPT_PACKAGE:-release}") package has no built-in engine, which the ML helpers are for"
    helper=$(ml_helper_beside "$bin") || exit 1
    cuda=$(dirname "$bin")/$(ml_helper_name cuda)
    [ -f "$cuda" ] || cuda=
    if [ -n "$cuda" ] && ! dry_run; then
        # the CUDA helper is built by ./moq build --ml-helper cuda only: one of another commit than the default helper
        # is an earlier build's, and one whose commit is not known cannot be said to be this one's
        local mine theirs
        mine=$(ml_helper_revision "$helper")
        theirs=$(ml_helper_revision "$cuda")
        [ -n "$mine" ] && [ "$mine" = "$theirs" ] ||
            die "$(rel "$cuda") is of another build (revision ${theirs:-unknown}) than $(rel "$helper") (${mine:-unknown}): build it again with ./moq build --ml-helper cuda, or remove it to leave its download out"
        # the toolkit it was built with (build_ml_helper_gpu's stamp), for the runtime packages its README names
        used=$ROOT/target/ml-helper-cuda/nvcc-used-$(package_profile "$(archive_binary_package "$bin")")
        ARCHIVE_ML_CUDA_TOOLKIT=$(awk '{ print $NF }' "$used" 2>/dev/null | grep -E '^[0-9]+\.[0-9]+$' || true)
    fi
    if [ -n "$check" ] && ! dry_run; then
        ARCHIVE_ML_NOTICES=$(mktemp -d "${TMPDIR:-/tmp}/moq-ml-notices.XXXXXX") || die "could not make a temp directory"
    fi
    kind=$(ml_helper_download_kind "$helper")
    archive_ml_helper_download "$dir" "$helper" "$kind" "$force" "$check"
    [ -z "$cuda" ] || archive_ml_helper_download "$dir" "$cuda" cuda "$force" "$check"
    if [ -z "$check" ] && [ -n "${ARCHIVE_ML_NOTICES:-}" ]; then
        rm -rf -- "$ARCHIVE_ML_NOTICES"
        ARCHIVE_ML_NOTICES=
    fi
}

# The revision the helper $1 was built from, as its --version says it.
ml_helper_revision() {
    "$1" --version 2>/dev/null | sed -n 's/.*(revision \([^,)]*\).*/\1/p' | head -n 1
}

# The kind of the default helper $1, in its download's name: metal on macOS, vulkan with candle's Vulkan, else cpu
# (packaged so with --cpu-ml-helper; archive_ml_helper_vulkan refuses it otherwise).
ml_helper_download_kind() {
    if ! ml_helper_vulkan_system; then
        echo metal
    elif dry_run || ml_helper_has_vulkan "$1"; then
        echo vulkan
    else
        echo cpu
    fi
}

# The OS and CPU of this build in a download's name: linux, macos or windows, and x86_64 or aarch64.
ml_helper_download_platform() {
    local os arch
    case $MOQ_UNAME in
        Linux) os=linux ;;
        Darwin) os=macos ;;
        MINGW* | MSYS* | CYGWIN*) os=windows ;;
        *) os=$(printf '%s' "$MOQ_UNAME" | tr '[:upper:]' '[:lower:]') ;;
    esac
    arch=$(uname -m)
    case $arch in
        x86_64 | amd64 | AMD64) arch=x86_64 ;;
        aarch64 | arm64 | ARM64) arch=aarch64 ;;
    esac
    printf '%s-%s\n' "$os" "$arch"
}

# What the helper of the kind $1 is built with, in words.
ml_helper_kind_words() {
    case $1 in
        vulkan) echo "the CPU and a GPU through candle's Vulkan" ;;
        cuda) echo "the CPU and an NVIDIA GPU through candle's CUDA" ;;
        metal) echo "the CPU and Apple's GPU through Metal" ;;
        *) echo "the CPU alone (built without glslc)" ;;
    esac
}

# The cargo features the helper of the kind $1 was built with, for its notices.
ml_helper_kind_features() {
    case $1 in
        vulkan | cuda) echo "$1" ;;
    esac
}

# The notices of the helper of the kind $1, version $2, for the platform $3, written to $4 (moqui-release notices, from
# the crates that build links).
ml_helper_download_notices() {
    release_tool notices --root "$ROOT" --package moqui-ml-helper --features "$(ml_helper_kind_features "$1")" \
        --title "Third-party notices of moqui-ml-helper $2 for $3, built with $(ml_helper_kind_words "$1")" \
        --out "$4" >&2
}

# Strip the staged helper $1, as the sizes in docs/Build-Test.md are: symbols only a debugger reads. On macOS with -x
# and signed again (ad hoc, as the linker signed it), since stripping breaks the signature; on Windows nothing, the
# debug info being in a PDB beside the .exe. A file that is not an ELF or Mach-O binary (a test's stand-in) is left.
ml_helper_strip() {
    local file=$1 magic
    magic=$(od -An -tx1 -N4 "$file" 2>/dev/null | tr -d ' \n')
    case $MOQ_UNAME:$magic in
        Darwin:cffaedfe | Darwin:cafebabe)
            if ! command -v strip >/dev/null 2>&1 || ! command -v codesign >/dev/null 2>&1; then
                warn "no strip or codesign here: the ML helper's download carries its symbols"
                return 0
            fi
            strip -x "$file" && codesign --force --sign - "$file" >/dev/null 2>&1 ||
                die "could not strip and sign $(rel "$file")"
            signing_server_binary "$file" ml-helper
            signing_server_notarize "$file"
            ;;
        Linux:7f454c46 | *BSD:7f454c46)
            if ! command -v strip >/dev/null 2>&1; then
                warn "no strip here (binutils): the ML helper's download carries its symbols"
                return 0
            fi
            strip "$file" || die "could not strip $(rel "$file")"
            ;;
    esac
}

# One helper's download: the helper $2 of the kind $3 in the directory $1, $4 force, $5 check only (that it is not
# there already, and its notices made). Its top directory holds the binary (stripped), helper.toml
# (crates/moqui-ml-helper/helper.sample.toml), README.txt, LICENSE.md and THIRD-PARTY-NOTICES.txt; beside it the
# archive's SHA-256 in sha256sum's format. The files' modes, owners and times are the same whoever builds it (the
# times the commit's), and a macOS tar carries no extended attributes.
archive_ml_helper_download() {
    local dir=$1 helper=$2 kind=$3 force=$4 check=$5 version platform name ext out stage top exe notices
    if dry_run; then
        version=VERSION
    else
        version=$("$helper" --version 2>/dev/null | sed -n 's/^moqui-ml-helper \([^ ]*\) .*/\1/p' | head -n 1)
        [ -n "$version" ] || die "$(rel "$helper") --version did not say its version"
    fi
    platform=$(ml_helper_download_platform)
    name=moqui-ml-helper-$version-$platform-$kind
    ext=tar.gz
    if moq_on_windows; then
        ext=zip
        need_tool zip
    else
        need_tool tar gzip
    fi
    out=$dir/$name.$ext
    if [ -z "$force" ]; then
        [ ! -e "$out" ] && [ ! -e "$out.sha256" ] || die "$(rel "$out") is there already; -f replaces it and its .sha256"
    fi
    if dry_run; then
        [ -z "$check" ] && show_cmd tar -czf "$out" "$name" ||
            show_cmd cargo run -q -p moqui-release -- notices --package moqui-ml-helper --features "$(ml_helper_kind_features "$kind")" --out "$name/THIRD-PARTY-NOTICES.txt"
        return 0
    fi
    notices=${ARCHIVE_ML_NOTICES:-}/$kind.txt
    if [ -n "$check" ]; then
        ml_helper_download_notices "$kind" "$version" "$platform" "$notices" || die "could not write the notices of $name"
        return 0
    fi
    exe=$(basename "$helper")
    stage=$(mktemp -d "$dir/.moq-ml-helper.XXXXXX") || die "could not make a temp directory in $(rel "$dir")"
    (
        trap 'rm -rf "$stage"' EXIT
        top=$stage/$name
        mkdir "$top" || die "could not stage $name"
        cp "$helper" "$top/$exe" && chmod 755 "$top/$exe" || die "could not stage $name/$exe"
        ml_helper_strip "$top/$exe"
        cp "$ROOT/crates/moqui-ml-helper/helper.sample.toml" "$top/helper.toml" || die "could not stage $name/helper.toml"
        [ ! -f "$ROOT/LICENSE.md" ] || cp "$ROOT/LICENSE.md" "$top/LICENSE.md" || die "could not stage $name/LICENSE.md"
        if [ -f "$notices" ]; then
            cp "$notices" "$top/THIRD-PARTY-NOTICES.txt"
        else
            ml_helper_download_notices "$kind" "$version" "$platform" "$top/THIRD-PARTY-NOTICES.txt"
        fi || die "could not write the notices of $name"
        ml_helper_download_readme "$top/README.txt" "$name" "$helper" "$kind" "$ext" || die "could not write $name/README.txt"
        # the same modes whatever the umask, the commit's time, and in a tar no owner of this machine's
        chmod 755 "$top" && chmod 644 "$top/helper.toml" "$top/README.txt" "$top/THIRD-PARTY-NOTICES.txt" &&
            { [ ! -f "$top/LICENSE.md" ] || chmod 644 "$top/LICENSE.md"; } || die "could not stage $name"
        local stamp
        stamp=$(git -C "$ROOT" log -1 --format=%cd --date=format-local:%Y%m%d%H%M.%S 2>/dev/null) || stamp=
        [ -z "$stamp" ] || touch -t "$stamp" "$top" "$top"/* || die "could not stage $name"
        local -a flags
        flags=()
        if tar --version 2>/dev/null | grep -q 'GNU tar'; then
            flags=(--owner=0 --group=0 --numeric-owner --sort=name)
        elif tar --version 2>/dev/null | grep -q bsdtar; then
            flags=(--uid 0 --gid 0)
        fi
        if [ "$MOQ_UNAME" = Darwin ]; then
            # BSD tar otherwise stores AppleDouble files for macOS extended attributes, as source-archive says
            export COPYFILE_DISABLE=1
            flags+=(--no-xattrs)
        fi
        rm -f -- "$out.part"
        if [ "$ext" = zip ]; then
            (cd "$stage" && zip -qrX "$out.part" "$name")
        else
            tar -cf - ${flags[@]+"${flags[@]}"} -C "$stage" "$name" | gzip -9 -n >"$out.part"
        fi || {
            rm -f -- "$out.part"
            die "could not write $(rel "$out")"
        }
        mv -f -- "$out.part" "$out" || die "could not move $(rel "$out.part") to $(rel "$out")"
        sha256_line "$out" >"$out.sha256.part" && mv -f -- "$out.sha256.part" "$out.sha256" ||
            die "could not write $(rel "$out.sha256")"
    ) || exit $?
    info "Created $(rel "$out") ($(tidy_human_kb "$(du -sk "$out" | awk '{print $1}')")) and its .sha256: moqui-ml-helper $version on its own, built with $(ml_helper_kind_words "$kind")"
}

# README.txt of a helper's download. $1 file, $2 its top directory's name, $3 the binary, $4 its kind, $5 the archive's
# extension.
ml_helper_download_readme() {
    local file=$1 name=$2 bin=$3 kind=$4 ext=$5 exe commit check run=./ needs ported cuda=${ARCHIVE_ML_CUDA_TOOLKIT:-}
    exe=$(basename "$bin")
    commit=$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null) || commit=
    case $ext in
        zip)
            check="  PowerShell: (Get-FileHash $name.zip -Algorithm SHA256).Hash, the hash in $name.zip.sha256"
            run=.\\
            ;;
        *) check="  sha256sum -c $name.tar.gz.sha256
  macOS: shasum -a 256 -c $name.tar.gz.sha256" ;;
    esac
    case $kind in
        vulkan)
            needs="The Vulkan loader (libvulkan.so.1: libvulkan1 on Debian and Ubuntu; vulkan-1.dll comes with
  a Windows GPU driver) and the GPU's driver (mesa-vulkan-drivers for AMD and Intel on Linux, NVIDIA's
  own). Without them it starts, finds no GPU and computes on the CPU."
            ported="ggml's for the Vulkan shaders and quantized code"
            ;;
        cuda)
            if [ -n "$cuda" ]; then
                needs="The NVIDIA driver, and the CUDA $cuda runtime libraries it was built with, or a later ${cuda%%.*}.x
  (cudart, cuBLAS and cuRAND: on Debian and Ubuntu, from NVIDIA's repository, cuda-cudart-${cuda%%.*}-${cuda#*.},
  libcublas-${cuda%%.*}-${cuda#*.} and libcurand-${cuda%%.*}-${cuda#*.}). Without the driver it does not start."
            else
                needs="The NVIDIA driver, and the CUDA runtime libraries (cudart, cuBLAS and cuRAND) matching the
  toolkit it was built with. Without the driver it does not start."
            fi
            ported="ggml's for the CUDA kernels and quantized code"
            ;;
        metal)
            needs="Nothing more: Metal and Accelerate are macOS's own."
            ported="ggml's for the Metal kernels and quantized code"
            ;;
        *)
            needs="Nothing more: it computes on the CPU."
            ported="ggml's for the quantized code"
            ;;
    esac
    {
        printf '%s\n\n' "$name"
        printf "MR Moqui's machine learning helper, built with %s,\n" "$(ml_helper_kind_words "$kind")"
        printf 'from ./moq archive on %s%s.\n' "$(date +%Y-%m-%d)" "${commit:+ (commit $commit)}"
        "$bin" --version 2>/dev/null | sed 's/^/  /'
        cat <<EOF

It runs local models (chat, embeddings, reranking, speech to text and text to speech) and serves them over
HTTP in OpenAI's API, so a machine with a GPU serves an MR Moqui server, or any OpenAI client, on another. It
also serves as the local helper beside an MR Moqui server, which starts it itself when it is beside moqui as
$exe.

Contents
  $exe$(printf '%*s' $((26 - ${#exe})) '')the program
  helper.toml               its settings, commented: the models location, the models offered, the
                            device, where it listens, keys and TLS
  README.txt                this file
  LICENSE.md                MR Moqui's licence: CC0 1.0 Universal plus a Grant of Patent License
  THIRD-PARTY-NOTICES.txt   the licences and notices of the crates it links (candle's, and
                            $ported, among them)

Check the download, before unpacking it, against the .sha256 beside it
$check

Run (edit helper.toml first: models-location, the [[model]]s to offer, device and listen)
  ${run}$exe list --config helper.toml
      the catalog's models, and which of them are here
  ${run}$exe pull qwen3-4b-q4_k_m --config helper.toml
      downloads a model into models-location (resumed, SHA-256 checked)
  ${run}$exe serve --config helper.toml
      serves the models there on helper.toml's listen: OpenAI's API under /v1
  ${run}$exe --version
      its version, the commit it was built from and what it was built with

Keys and TLS
  On loopback (127.0.0.1:8090, the sample's listen) it serves without keys, to this machine alone. Off
  loopback it needs keys: a file of one key a line, each at least 16 characters (openssl rand -hex 32),
  named by keys = in helper.toml or --keys; clients send one as "Authorization: Bearer <key>". Give each
  server its own line. Serve HTTPS with tls-cert and tls-key (PEM), or put a reverse proxy that terminates
  TLS in front of it. On Linux it serves off loopback only when Landlock and seccomp hold it; on macOS
  and Windows, which have neither, only with --allow-unconfined.

The server's side
  An MR Moqui server uses it as an endpoint of the chat-completions protocol in its conf's llm-facade,
  each model by the helper's model id, and binds features to them:
    <endpoint id="gpu-box" protocol="chat-completions" url="https://gpu-box.lan:8090"
            allow-private-network="true"/>
    <model id="qwen3-remote" endpoint="gpu-box" name="qwen3-4b-q4_k_m" tier="balanced"/>
    <bind feature="assist" model="qwen3-remote"/>
  with its key, one line of the helper's keys file, in the server's runtime/.env:
    moqui_conf__llm_facade__endpoint__GPU_BOX__api_key=<the key>

Needs
  $needs

More: https://github.com/moqui/mr-moqui/blob/master/docs/interfaces/Ml-Helper.md (Serve mode, Standalone,
A server on a remote helper), and docs/ai/Built-In-Models.md there for the models and devices.
EOF
    } >"$file"
}

task_archive() {
    local file='' conf=$PRODUCTION_CONF force='' with_save='' no_data='' named='' tgz='' with_tests='' with_dev='' no_downloads=''
    local no_gpl_helper='' ml_downloads=''
    local binary='' conf_given='' took
    local -a with_dirs=()
    ARCHIVE_CPU_ML_HELPER=
    ARCHIVE_ML_NOTICES=
    ARCHIVE_ML_CUDA_TOOLKIT=
    OPT_PACKAGE=
    OPT_NOBUILD=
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
            --binary) binary=1 ;;
            --lite) set_package lite ;;
            --debug) set_package debug ;;
            --release) set_package release ;;
            --enterprise) set_package enterprise ;;
            --nobuild) OPT_NOBUILD=1 ;;
            -c | --conf)
                [ $# -ge 2 ] || die "$1 needs a file"
                conf=$2
                conf_given=1
                shift
                ;;
            --conf=*)
                conf=${1#--conf=}
                conf_given=1
                ;;
            --tgz) tgz=1 ;;
            --with-save) with_save=1 ;;
            --with-tests) with_tests=1 ;;
            --with-dev) with_dev=1 ;;
            --no-gpl-helper) no_gpl_helper=0 ;;
            --cpu-ml-helper) ARCHIVE_CPU_ML_HELPER=1 ;;
            --ml-helper-downloads) ml_downloads=1 ;;
            --no-data) no_data=1 ;;
            --with-dir)
                [ $# -ge 2 ] || die "--with-dir needs the name of an entry of $(rel "$RUNTIME_DIR")"
                with_dirs+=("$2")
                shift
                ;;
            --with-dir=*) with_dirs+=("${1#--with-dir=}") ;;
            --no-downloads) no_downloads=1 ;;
            -f | --force) force=1 ;;
            -*) die "unknown option $1" ;;
            *)
                [ -z "$named" ] || die "archive takes one file name"
                file=$1
                named=1
                ;;
        esac
        shift
    done
    # on a Mac with a Developer ID the programs in the archive get its signature (./moq signing)
    if [ "$MOQ_UNAME" = Darwin ]; then
        signing_load
        signing_server_ready
    fi
    if [ -n "$binary" ]; then
        [ -z "$tgz$with_save$no_data$no_downloads$conf_given" ] && [ ${#with_dirs[@]} -eq 0 ] ||
            die "--binary writes the binary alone; --tgz, --with-save, --no-data, --with-dir, --no-downloads and --conf are for a runtime archive"
        if [ -n "$with_tests$with_dev" ]; then
            [ -z "$OPT_EMBED" ] || [ "$OPT_EMBED" = all ] || die "--with-tests and --with-dev build in --embed all"
            OPT_EMBED=all
        fi
        archive_binary "$file" "$force" "$no_gpl_helper" "$ml_downloads"
        return
    fi
    local out name dir
    for dir in ${with_dirs[@]+"${with_dirs[@]}"}; do
        [ -n "$no_data" ] || die "--with-dir is for --no-data: without it all of $(rel "$RUNTIME_DIR") goes in"
        case $dir in
            '' | . | .. | */*) die "--with-dir takes the name of an entry of $(rel "$RUNTIME_DIR"), not '$dir'" ;;
            db | txlog | .env* | cert | log | tmp | install) die "--no-data leaves out $dir, and --with-dir does not put it in" ;;
            save) die "--with-save puts in save/" ;;
        esac
        [ -e "$RUNTIME_DIR/$dir" ] || die "--with-dir $dir: no $(rel "$RUNTIME_DIR/$dir")"
    done
    if [ -n "$tgz" ]; then
        out=$(archive_path "$file" .tgz)
    else
        out=$(archive_path "$file" .zip)
    fi
    case $out in
        *.tar.gz)
            name=$(basename "$out" .tar.gz)
            tgz=1
            ;;
        *.tgz)
            name=$(basename "$out" .tgz)
            tgz=1
            ;;
        *)
            [ -z "$tgz" ] || die "--tgz writes a .tgz or .tar.gz, not $(basename "$out")"
            name=$(basename "$out" .zip)
            ;;
    esac
    if [ -n "$tgz" ]; then
        need_tool tar gzip
        if tar --help 2>&1 | grep -q BusyBox; then
            die "--tgz needs GNU or BSD tar; BusyBox tar takes only one -C"
        fi
    else
        need_tool zip
    fi
    valid_name "$name" || die "archive name '$name' may use only letters, digits, '.', '_' and '-'"
    [ -d "$(dirname "$out")" ] || die "no directory $(rel "$(dirname "$out")") for $(basename "$out")"
    # compared as physical paths: the runtime through a symlink, or a path with //, is still inside it
    local out_dir runtime_dir
    out_dir=$(cd -P "$(dirname "$out")" && pwd)
    runtime_dir=$(cd -P "$RUNTIME_DIR" 2>/dev/null && pwd) || runtime_dir=$RUNTIME_DIR
    case $out_dir/ in
        "$runtime_dir"/*) die "$(rel "$out") is inside $(rel "$RUNTIME_DIR"), which the archive holds" ;;
    esac
    if [ -e "$out" ] && [ -z "$force" ]; then
        die "$(rel "$out") is there already; -f replaces it"
    fi
    conf=$(resolve_conf "$conf") || exit 1
    [ -n "$no_data" ] || require_server_stopped archive
    # the runtime's webroot carries the vault's browser module, even with --nobuild
    ensure_js
    ensure_vault_wasm
    js_report_fonts || return 1
    local bin
    bin=$(ML_HELPER_NEEDED=1 moqui_binary "${OPT_PACKAGE:-release}") || exit 1
    # the built-in engine's program, for a package with ml (plans/archive/ML-Helper.md H-5): the one beside that moqui,
    # which moqui_binary built with it (under --nobuild, the debug binary's when that is the newer)
    ARCHIVE_ML_HELPER=$(ml_helper_beside "$bin") || exit 1
    [ -z "$ARCHIVE_ML_HELPER" ] || archive_ml_helper_vulkan "$ARCHIVE_ML_HELPER"
    [ -z "$ml_downloads" ] || archive_ml_helper_downloads "$(dirname "$out")" "$bin" "$force" check
    # the GPL helper beside moqui, for a package with the mesh or media, unless --no-gpl-helper (plans/archive/Media.md
    # D30): built now, as a package's (its media subcommand too), or under --nobuild the one there
    ARCHIVE_GPL_HELPER=
    if gpl_helper_packaged "${OPT_PACKAGE:-release}" "$no_gpl_helper"; then
        ARCHIVE_GPL_HELPER=$(gpl_helper_for_package "$(archive_binary_package "$bin")") || exit 1
    fi

    # The archive's own files take the place of runtime entries with their names.
    local entry base left=''
    local -a entries excludes
    entries=()
    for entry in "$RUNTIME_DIR"/* "$RUNTIME_DIR"/.[!.]*; do
        [ -e "$entry" ] || [ -h "$entry" ] || continue
        base=${entry##*/}
        case $base in
            log | tmp | install | .git | moqui | moqui-ml-helper | moqui-gpl-helper | moqui-gpl-helper.exe | \
                moqui-gpl-helper-SOURCE-OFFER.txt | MoquiConf.xml | README.txt | LICENSE.md) continue ;;
            save) [ -n "$with_save" ] || continue ;;
            # models: the built-in engine's, tens of GB an instance downloads as it needs them
            opensearch* | chromium* | models) [ -z "$no_downloads" ] || continue ;;
        esac
        if [ -n "$no_data" ] && ! archive_program_entry "$base"; then
            case " ${with_dirs[*]-} " in
                *" $base "*) ;;
                *)
                    left="$left${left:+, }$base"
                    continue
                    ;;
            esac
        fi
        entries+=("$name/$base")
    done
    excludes=("$name/cert/dev-ca/signer" "$name/cert/dev-ca/signer/*" "$name/cert/dev-ca/*.key" "$name/cert/dev-ca/.*" "$name/db/install" "$name/db/install/*" "$name/db/reload-save-old" "$name/db/reload-save-old/*" "$name/opensearch/logs/*" "$name/opensearch/pid")
    while IFS= read -r entry; do excludes+=("$entry"); done < <(archive_excludes "$name")
    # a copy of .env beside a conf or in a component is an instance's secrets too
    [ -z "$no_data" ] || excludes+=("$name/opensearch/data/*" "$name/*/.env" "$name/*/.env.*")
    # A production archive carries no tests, plans and dev set unless asked (plans/archive/Components-Dir.md 3.6): each
    # component's test/ (its suites, agent replays and load scripts), plan/ and plans/, the test set, and the dev set. Its
    # hemp/ goes in: the documentation of what is built, which applications may read.
    # Named one by one, since a wildcard would also take a directory of that name deeper in a component.
    local set component part
    ARCHIVE_LEFT_OUT=
    if [ -n "$no_downloads" ]; then
        ARCHIVE_LEFT_OUT=" the downloads (OpenSearch, Chromium and the local models: --no-downloads),"
    elif [ -n "$no_data" ]; then
        ARCHIVE_LEFT_OUT=" the local models (models: --no-data),"
    fi
    [ -z "$no_data" ] || ARCHIVE_LEFT_OUT="$ARCHIVE_LEFT_OUT the instance's data and secrets (--no-data),"
    if [ -z "$with_dev" ]; then
        excludes+=("$name/$DEV_SET" "$name/$DEV_SET/*")
        ARCHIVE_LEFT_OUT="$ARCHIVE_LEFT_OUT the dev set ($DEV_SET; --with-dev keeps it),"
    fi
    if [ -z "$with_tests" ]; then
        excludes+=("$name/$TEST_SET" "$name/$TEST_SET/*")
        for set in "${COMPONENT_SETS[@]}"; do
            for component in "$RUNTIME_DIR/$set"/*/; do
                for part in test plan plans; do
                    [ -d "$component$part" ] || continue
                    dir=$name/$set/$(basename "$component")/$part
                    excludes+=("$dir" "$dir/*")
                done
            done
        done
        ARCHIVE_LEFT_OUT="$ARCHIVE_LEFT_OUT the test set ($TEST_SET) and each component's test/, plan/ and plans/
  (--with-tests keeps them),"
    fi
    # The seal goes with the database whose keys it keeps (plans/archive/Sealed-Secrets.md §3.3): an archive with no
    # database in it (an external one, none made yet, or --no-data) carries no seal of this runtime's, whatever its
    # method, and its first start makes its own (moqui operator init, or moqui at a terminal).
    local seal_left=''
    if [ -z "$no_data" ] && ! archive_has_database; then
        excludes+=("$name/db/seal.json" "$name/db/seal.json.*" "$name/db/sealed-by-operator" "$name/db/operator.sock")
        ARCHIVE_LEFT_OUT="$ARCHIVE_LEFT_OUT the seal (db/seal.json: no database goes in with it),"
        if [ -e "$RUNTIME_DIR/db/seal.json" ]; then
            seal_left=1
        fi
    fi

    if [ -n "$no_data" ]; then
        [ -z "$left" ] || info "Left out as data of this instance (--no-data; --with-dir NAME puts one in): $left"
        # conf/ goes in whole, as an instance's own conf is kept there: what is not the program's is named
        local own
        own=$(git -C "$RUNTIME_DIR" ls-files --others -- conf 2>/dev/null | grep -Ev '(^|/)\.env' | tr '\n' ' ')
        [ -z "$own" ] || warn "the archive holds these files of conf/, which the repository does not have: $own"
    fi

    # Beside the archive, so the binary is linked or copied onto the disk the archive goes to.
    local stage
    stage=$(mktemp -d "$(dirname "$out")/.moq-archive.XXXXXX") || die "could not make a temp directory"
    (
        trap 'rm -rf "$stage"' EXIT
        archive_write "$stage" "$out" "$name" "$bin" "$conf" "$no_data" "$tgz" "${#entries[@]}" "${entries[@]}" \
            "${excludes[@]}"
    ) || exit $?
    [ -z "$ml_downloads" ] || ! dry_run || archive_ml_helper_downloads "$(dirname "$out")" "$bin" "$force"
    dry_run && return 0
    info "Created $(rel "$out") ($(tidy_human_kb "$(du -sk "$out" | awk '{print $1}')")), which expands to $name/"
    if [ -n "$seal_left" ]; then
        info "Left out db/seal.json: the archive holds no database ($(rel "$CLUSTER_DIR") has none), so its first start makes its own seal"
    fi
    if [ -z "$no_data" ] && { [ -e "$RUNTIME_DIR/.env" ] || [ -d "$RUNTIME_DIR/cert" ]; }; then
        warn "the archive holds .env and cert/, the secrets of this instance; keep it private"
    fi
    [ -z "$ml_downloads" ] || archive_ml_helper_downloads "$(dirname "$out")" "$bin" "$force"
}

# Put the program $1 in the archive's stage as $2: a link to it, or a copy that the Developer ID signs (a signature is
# written into the file, and the build's own stays as it is). $3 ends its identifier (signing_server_binary).
archive_stage_program() {
    if [ "$MOQ_UNAME" = Darwin ] && [ "$(signing_apple_kind)" != adhoc ]; then
        run_cmd cp -p "$1" "$2" || return 1
        signing_server_binary "$2" "$3"
        return
    fi
    ln "$1" "$2" 2>/dev/null || run_cmd cp -p "$1" "$2"
}

# Stage the archive's top directory in $1 and write it to $2. Then: name, binary, conf, no_data, tgz, the number of
# runtime entries, the entries, and the exclude patterns. The archive's own files are in $1/top/<name>; the runtime
# entries are read through $1/rt/<name>, a link to the runtime, so the archive holds the links inside it as links.
archive_write() {
    local stage=$1 out=$2 name=$3 bin=$4 conf=$5 no_data=$6 tgz=$7 count=$8 status
    shift 8
    local -a entries excludes top
    entries=("${@:1:count}")
    excludes=("${@:count+1}")
    local dir=$stage/top/$name
    mkdir -p "$dir" "$stage/rt" || die "could not stage $name"
    # the moqui binary, with ml the CPU ML helper, and the GPL helper unless --no-gpl-helper: nothing else of its
    # target/ directory goes in, the GPU ML helpers among them (archive-excludes.txt keeps a copy of the GPL helper put
    # in the runtime out either way)
    local -a programs
    programs=("$dir/moqui")
    archive_stage_program "$bin" "$dir/moqui" server || die "could not stage $name/moqui"
    cp "$conf" "$dir/MoquiConf.xml" && ln -s "$RUNTIME_DIR" "$stage/rt/$name" || die "could not stage $name"
    top=("$name/moqui" "$name/MoquiConf.xml" "$name/README.txt")
    if [ -n "${ARCHIVE_ML_HELPER:-}" ]; then
        local ml_name
        ml_name=$(basename "$ARCHIVE_ML_HELPER")
        archive_stage_program "$ARCHIVE_ML_HELPER" "$dir/$ml_name" ml-helper || die "could not stage $name/$ml_name"
        programs+=("$dir/$ml_name")
        top+=("$name/$ml_name")
    fi
    if [ -n "${ARCHIVE_GPL_HELPER:-}" ]; then
        local helper=$ARCHIVE_GPL_HELPER helper_name
        helper_name=$(basename "$helper")
        archive_stage_program "$helper" "$dir/$helper_name" gpl-helper || die "could not stage $name/$helper_name"
        programs+=("$dir/$helper_name")
        gpl_helper_source_offer "$dir/moqui-gpl-helper-SOURCE-OFFER.txt" "$helper" || die "could not write the GPL helper's source offer"
        top+=("$name/$helper_name" "$name/moqui-gpl-helper-SOURCE-OFFER.txt")
    fi
    signing_server_notarize "${programs[@]}"
    if [ -f "$ROOT/LICENSE.md" ]; then
        cp "$ROOT/LICENSE.md" "$dir/LICENSE.md" || die "could not stage $name"
        top+=("$name/LICENSE.md")
    fi
    archive_readme "$dir/README.txt" "$name" "$bin" "${OPT_PACKAGE:-release}" "$conf" "${entries[@]}"
    local part=$out.part
    rm -f -- "$part"
    if [ -e "$out" ]; then
        run_cmd rm -f -- "$out" || die "could not replace $(rel "$out")"
    fi
    info "Writing $(rel "$out")"
    if [ -z "$no_data" ] && [ -d "$OS_DIR/data" ]; then
        opensearch_pause
    fi
    if [ -n "$tgz" ]; then
        local pattern
        local -a tar_excludes
        tar_excludes=()
        for pattern in "${excludes[@]}"; do
            tar_excludes+=("--exclude=$pattern")
        done
        if [ "$MOQ_UNAME" = Darwin ]; then
            # BSD tar otherwise stores an AppleDouble file (._name) for each file with macOS extended attributes, which
            # every other tar unpacks beside it
            export COPYFILE_DISABLE=1
            tar_excludes+=(--no-xattrs)
        fi
        # The exclusions go before the files, as GNU tar wants them.
        run_cmd tar -czf "$part" "${tar_excludes[@]}" -C "$stage/top" "${top[@]}" -C "$stage/rt" "${entries[@]}"
        status=$?
    else
        if dry_run; then
            show_cmd cd "$stage/top"
        fi
        (cd "$stage/top" && run_cmd zip -q "$part" "${top[@]}")
        status=$?
        if [ "$status" -eq 0 ]; then
            if dry_run; then
                show_cmd cd "$stage/rt"
            fi
            # -y keeps the links inside the runtime as links; the rt/<name> link is only a directory on the way in.
            (cd "$stage/rt" && run_cmd zip -qry "$part" "${entries[@]}" -x "${excludes[@]}")
            status=$?
        fi
    fi
    opensearch_resume
    case $tgz:$status in
        *:0) ;;
        :18) warn "zip could not read some files, and the archive leaves them out" ;;
        *)
            rm -f -- "$part"
            die "writing $(basename "$out") failed (exit $status)"
            ;;
    esac
    run_cmd mv -- "$part" "$out" || die "could not move $(rel "$part") to $(rel "$out")"
}


# ========== help ==========

help_archive() {
    cat <<EOF
Writes a zip, or with --tgz a gzipped tar, that expands to one directory named for the file
without .zip or .tgz. That directory is a runtime directory with the binary in it:
  moqui           the binary of the package asked for (the Maximal package unless --lite, --debug
                  or --enterprise)
  moqui-ml-helper the built-in engine's program (local models), built beside moqui by ./moq build,
                  in every package but Lite: the one in the binary's directory (with --nobuild, the
                  debug one when the debug binary is taken), refused when it is not there; with
                  candle's Vulkan when it was built where glslc is; the CUDA helper (./moq build
                  --ml-helper cuda) is not put in
  moqui-gpl-helper the GPL helper (GPL-3.0, a separate program moqui starts for mesh radios and
                  media processing), in every package but Lite, unless --no-gpl-helper: built
                  first with its media subcommand (FFmpeg; a failure stops the archive), or with
                  --nobuild the one there; refused when built from a helper tree with local changes
  moqui-gpl-helper-SOURCE-OFFER.txt  its source offer (GPL-3.0 section 6): the helper's
                  revision, this repository's, and the FFmpeg tarballs, all also in the source
                  release (./moq source-archive)
  MoquiConf.xml   the instance conf, merged over the framework defaults: a copy of
                  conf/MoquiProductionConf.xml, or the --conf file
  README.txt      how to run it, the package, and what went in
  LICENSE.md
  and all of runtime/ (.env, components, conf, db, ...) except log/, tmp/, save/ and
  install/, with Chromium, OpenSearch and the embedded database when they are there. The
  seal (db/seal.json) goes in only with the embedded database: with none in the runtime (an
  external database, or none made yet) it is left out, and the archive's first start makes
  its own (moqui operator init, or moqui at a terminal)
Started in that directory (cd <dir> && ./moqui), the binary uses it as the runtime, since it
has components/base/, and merges the MoquiConf.xml there; the runtime is found from the working
directory, never from the binary. On its first start it unpacks the embedded Postgres into
<dir>/install.

On macOS, with an Apple Developer ID in the signing settings (./moq help signing), the programs in the
archive are signed with it and notarized; otherwise they keep their ad hoc signatures.

The file goes in the current directory unless named elsewhere, with .zip (or .tgz) added when
the name lacks it; a name ending in .tgz or .tar.gz means --tgz. A directory gets the default
name inside it. The archive also leaves out .git, the target/ of component crates, OpenSearch
logs, pid files, and any copy of the GPL helper in the runtime. A production archive carries no tests, plans or dev tools: it leaves out each
component's test/ (its regression and acceptance suites, agent replays and load scripts), plan/
and plans/, and the test set, components/test, unless --with-tests, and the dev set, components/dev,
unless --with-dev. Each component's hemp/ goes in: the requirements and designs of what it does, which
document it and which applications may read. The database is copied as files, so the embedded Postgres must be stopped;
an OpenSearch daemon with a pid file is stopped for the copy and started again after. Needs zip,
or tar and gzip.
  ./moq archive
  ./moq archive --release /backups/shop.zip
  ./moq archive --tgz --no-data dist/

With --binary it writes the binary alone instead, gzipped (moqui-YYYYMMDD.gz), built with the same
file set inside it (--embed production, or --embed all with --with-tests or --with-dev), and beside
it moqui-YYYYMMDD.sha256: the checksums of the parts built in (moqui embedded checksum) and of the
.gz; for a package with the built-in engine, its CPU helper too, gzipped as
moqui-YYYYMMDD-ml-helper.gz, to unpack beside it as moqui-ml-helper; and unless --no-gpl-helper the
GPL helper, moqui-YYYYMMDD-gpl-helper.gz (to unpack beside it as moqui-gpl-helper) with
moqui-YYYYMMDD-gpl-helper-SOURCE-OFFER.txt. Unpacked into an empty
directory, ./moqui runs from the runtime built in, unpacking Postgres (and OpenSearch and Chromium
with --embed-opensearch and --embed-chromium) into install/ when first needed; the .sha256 put there as embedded.sha256 makes it check itself at startup and refuse to
start when a part differs (docs/Run-Deploy.md, Deploy a single binary).
  ./moq archive --binary --embed-opensearch --embed-chromium dist/

With --ml-helper-downloads it also writes, in the archive's directory, a download of each ML helper
beside the binary, for a machine that runs the helper on its own (moqui-ml-helper serve) or a server
built without glslc: moqui-ml-helper-<version>-<os>-<arch>-<kind>.tar.gz (.zip on Windows), kind
vulkan (cpu with --cpu-ml-helper, metal on macOS), and -cuda when ./moq build --ml-helper cuda built
that one (of the same commit). Each expands to a directory of its name with the binary, helper.toml
(sample settings), README.txt, LICENSE.md and THIRD-PARTY-NOTICES.txt (the crates it links, from
moqui-release notices), and has its SHA-256 beside it, <file>.sha256 (sha256sum -c).
  ./moq archive --ml-helper-downloads dist/mr-moqui.zip

Options:
$PACKAGE_OPTIONS_HELP
$EMBED_OPTIONS_HELP
      --binary         The binary alone, gzipped, with the runtime built in, and its checksums (and
                       the CPU ML helper and the GPL helper, gzipped, for a package with them)
      --nobuild        Skip the build that runs first. A binary that is not there is still built
  -c, --conf FILE      The conf put in the archive as MoquiConf.xml (default
                       conf/MoquiProductionConf.xml); relative to the runtime directory, or a path
      --tgz            A gzipped tar (.tgz) instead of a zip
      --with-save      Include runtime/save (the save-db copies)
      --with-tests     Keep each component's test/, plan/ and plans/, and the test set (an archive for a
                       staging server that runs moqui test or client specs against itself)
      --with-dev       Keep the dev set (the dev tools still load only on a dev instance)
      --no-data        Leave out the instance data and secrets: of runtime/ only components/, conf/ and
                       the programs downloaded there (OpenSearch without its data, Chromium) go in, and
                       every other entry (db, .env, cert, git, terminal, models, sftp, the exports and
                       any other directory) is left out and named, as is a .env or .env.* file deeper in
      --with-dir NAME  With --no-data, put in this entry of runtime/ too, such as a directory of the
                       site's own; may be given more than once
      --no-downloads   Leave out what this machine downloaded into the runtime: OpenSearch, Chromium
                       and the local models (a release's archive, the same whoever makes it)
      --no-gpl-helper  Leave the GPL helper and its source offer out, and do not build it; also
                       MOQ_PACKAGE_GPL_HELPER=0
      --cpu-ml-helper  Package an ML helper built without candle's Vulkan (no glslc), which
                       is refused otherwise except on macOS
      --ml-helper-downloads  The ML helpers' downloads beside the archive, each with its .sha256 (a
                       release's)
  -f, --force          Replace the file when it is there
EOF
}
