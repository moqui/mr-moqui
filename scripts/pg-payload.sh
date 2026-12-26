#!/usr/bin/env bash
# The theseus Postgres archive that the embedded-postgres feature embeds (plans/archive/License-Review.md,
# plans/archive/EmbeddedPostgres.md, docs/Build-Test.md).
#   scripts/pg-payload.sh strip [target]    download the archive into ~/.theseus/postgresql when it is not there (its
#                                           sha256 checked against the published one and the pin in
#                                           scripts/pg-payload.sha256), and repack it without psql, readline, Python, LLVM
#                                           and Berkeley DB (unwanted, below; the original stays as .orig)
#   scripts/pg-payload.sh check [archive...] fail on what strip takes out, or an ELF that NEEDs it
#   scripts/pg-payload.sh path [target]     print where the archive is kept
#   scripts/pg-payload.sh pgvector [archive] build pgvector (the version .cargo/config.toml pins, at the commit pinned
#                                           below) against the archive for this machine's platform and keep it beside the
#                                           archive as pgvector-<version>-pg<version>-<target>.tar.gz; nothing to do when
#                                           that file is there. Needs git, make and a C compiler (nmake and MSVC on
#                                           Windows). MOQUI_PGVECTOR_SRC names a source directory or tar.gz to build
#                                           from instead of fetching (an offline build)
#   scripts/pg-payload.sh pgvector-path [target]   print where that file is kept
#   scripts/pg-payload.sh pgvector-source <dir>    write the pinned pgvector source there as a tar.gz (a source release)
# crates/moqui-drivers/build.rs embeds ~/.theseus/postgresql/postgresql-<version>-<target>.tar.gz (or MOQUI_PG_ARCHIVE) and
# downloads nothing; it refuses an archive that still holds psql, readline or Berkeley DB, so strip runs before the first build
# (./moq build runs it when the archive is missing). check with no arguments reads that archive and every archive
# staged under target/. Run both on every POSTGRESQL_VERSION bump.
#
# pgvector (docs/data/Vector-Search.md) is not in the theseus archive. build.rs embeds the pgvector file beside the Postgres
# archive when it is there (or MOQUI_PGVECTOR_ARCHIVE), and the embedded install unpacks it over the Postgres install; a
# build without it has no vector search on the embedded database, and says so. ./moq build makes the file when it is
# missing (MOQUI_PGVECTOR=0 turns that off). It is built for the platform it is built on only: a release for another
# platform builds it there.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n 's/^POSTGRESQL_VERSION = { value = "=\([0-9.]*\)".*/\1/p' "$root/.cargo/config.toml")
[ -n "$version" ] || { echo "POSTGRESQL_VERSION is not an exact version in .cargo/config.toml" >&2; exit 1; }
host_target=$(rustc -vV | sed -n 's/^host: //p')
pgvector_version=$(sed -n 's/^PGVECTOR_VERSION = { value = "\([0-9.]*\)".*/\1/p' "$root/.cargo/config.toml")
# The commit of the pgvector tag v$pgvector_version (https://github.com/pgvector/pgvector). A tag can be moved, a commit
# cannot: the checkout is refused when it is not this one. Change both on a pgvector version bump.
pgvector_commit=5ffa949c3f286ec8fe3b37ec4c17dd24d2522afc
pgvector_url=https://github.com/pgvector/pgvector
# On Git Bash, HOME is an MSYS path of the same directory USERPROFILE names. The build script opens
# USERPROFILE, so the archive has to land there.
case $(uname -s) in
    MINGW*|MSYS*|CYGWIN*)
        if [ -n "${USERPROFILE:-}" ] && command -v cygpath >/dev/null 2>&1; then
            cache_dir=$(cygpath -u "$USERPROFILE")/.theseus/postgresql
        else
            cache_dir=${HOME}/.theseus/postgresql
        fi
        ;;
    *) cache_dir=${HOME}/.theseus/postgresql ;;
esac
work=$(mktemp -d)
# pg_config reports physical paths, even when TMPDIR uses a symlink such as /var on macOS.
work=$(cd "$work" && pwd -P)
trap 'rm -rf "$work"' EXIT

cached_archive() {
    echo "$cache_dir/postgresql-$version-$1.tar.gz"
}

# theseus publishes sha256sum lines for the Unix archives and certutil output for the Windows
# archive (`SHA256 hash of <name>:` then a 64-hex line). Accept either.
verify_sha256() {
    local file=$1 sumfile=$2 expected actual
    if (cd "$(dirname "$file")" && sha256sum -c "$(basename "$sumfile")") >/dev/null 2>&1; then
        return 0
    fi
    expected=$(tr -d '\r' < "$sumfile" | grep -E '^[0-9a-fA-F]{64}$' | head -n 1 | tr 'A-F' 'a-f')
    if [ -z "$expected" ]; then
        echo "no SHA256 in $sumfile" >&2
        return 1
    fi
    actual=$(sha256sum "$file" | awk '{print $1}')
    if [ "$actual" != "$expected" ]; then
        echo "SHA256 mismatch for $file" >&2
        echo "expected $expected" >&2
        echo "actual   $actual" >&2
        return 1
    fi
}

# The archive $1 against the SHA-256 the repository pins for its name $2 (scripts/pg-payload.sha256), besides the sum
# published beside it at the same address (plans/archive/Security-Review-Low.md SEC-OUT-91). A name with no pin stops the
# download: on a POSTGRESQL_VERSION bump, add the new archives' sums there once they are checked.
verify_pinned() {
    local file=$1 name=$2 pins=$root/scripts/pg-payload.sha256 pinned actual
    pinned=$(awk -v name="$name" '$2 == name {print $1; exit}' "$pins" 2>/dev/null)
    actual=$(sha256sum "$file" | awk '{print $1}')
    if [ -z "$pinned" ]; then
        echo "$name has no SHA-256 pinned in $pins; add \"$actual  $name\" there once it is checked" >&2
        return 1
    fi
    if [ "$actual" != "$pinned" ]; then
        echo "$name does not match the SHA-256 pinned in $pins" >&2
        echo "pinned $pinned" >&2
        echo "actual $actual" >&2
        return 1
    fi
}

# find, with the action $2, what the payload in $1 does not carry: psql and readline (GPL); and what theseus bundles since
# 18.7.0 for parts the server does not use: PL/Python with a whole Python, its libraries and Berkeley DB (AGPL), and the
# LLVM of the JIT, which is not used without its library. Each comes with its notices, which go too. The libraries the
# programs and the other extensions need stay: OpenSSL, ICU, lz4, zstd, libxml2, libxslt, OSSP uuid, Kerberos.
unwanted() {
    find "$1" -mindepth 2 \( -path '*/bin/psql' -o -path '*/bin/psql.exe' \
        -o -name 'libreadline*' -o -name 'libhistory*' -o -path '*/dependency-notices/readline*' \
        -o -name '*plpython*' -o -path '*/lib/python3*' -o -path '*/lib/Python' -o -name 'libpython*' -o -path '*/dependency-notices/python*' \
        -o -path '*/lib/bitcode' -o -name 'llvmjit*' -o -name 'libLLVM*' -o -name 'libunwind*' -o -path '*/dependency-notices/llvm*' \
        -o -name 'libdb-*' -o -name 'libdb5*' -o -name 'libsqlite3*' -o -path '*/dependency-notices/sqlite*' \
        -o -name 'libmpdec*' -o -path '*/dependency-notices/mpdecimal*' -o -name 'libexpat*' -o -name 'libffi*' -o -name 'libbz2*' \
        -o -name 'libcrypt.so*' -o -name 'libcrypt1*' -o -name 'libnsl*' -o -name 'libtirpc*' -o -name 'libuuid.so*' -o -name 'libuuid1*' \
        -o -name 'libncurses*' -o -name 'libtinfo*' -o -name 'libpanel*' \) -prune "$2"
}

strip_archive() {
    local target=${1:-$host_target}
    local archive name url
    archive=$(cached_archive "$target")
    name=postgresql-$version-$target
    if [ ! -f "$archive" ]; then
        url=https://github.com/theseus-rs/postgresql-binaries/releases/download/$version/$name.tar.gz
        echo "downloading $url"
        mkdir -p "$cache_dir"
        # curl does not read git's proxy. Pass it on the command line: mingw curl does not
        # always honor an https_proxy exported in this script.
        proxy=${https_proxy:-${HTTPS_PROXY:-}}
        if [ -z "$proxy" ] && command -v git >/dev/null 2>&1; then
            proxy=$(git config --get https.proxy || git config --get http.proxy || true)
            proxy=${proxy//$'\r'/}
        fi
        if [ -n "$proxy" ]; then
            curl -fsSL --proxy "$proxy" -o "$work/$name.tar.gz" "$url"
            curl -fsSL --proxy "$proxy" -o "$work/$name.tar.gz.sha256" "$url.sha256"
        else
            curl -fsSL -o "$work/$name.tar.gz" "$url"
            curl -fsSL -o "$work/$name.tar.gz.sha256" "$url.sha256"
        fi
        verify_sha256 "$work/$name.tar.gz" "$work/$name.tar.gz.sha256"
        verify_pinned "$work/$name.tar.gz" "$name.tar.gz"
        mv "$work/$name.tar.gz" "$archive"
    fi
    mkdir "$work/unpack"
    tar -xzf "$archive" -C "$work/unpack"
    local removed=0
    while IFS= read -r -d '' file; do
        echo "removing ${file#"$work/unpack/"}"
        rm -rf "$file"
        removed=1
    done < <(unwanted "$work/unpack" -print0)
    if [ "$removed" = 0 ]; then
        echo "$archive has nothing to strip"
    else
        # Entries keep the archive's own top directory; theseus drops that first component on extract.
        # macOS's tar otherwise adds AppleDouble files (._pgcrypto.control), which the build refuses.
        (cd "$work/unpack" && COPYFILE_DISABLE=1 tar --no-xattrs -czf "$work/stripped.tar.gz" -- *)
        [ -f "$archive.orig" ] || cp -p "$archive" "$archive.orig"
        mv "$work/stripped.tar.gz" "$archive"
        echo "wrote $archive ($(du -h "$archive" | cut -f1))"
    fi
    check_archive "$archive"
}

# 0 when clean. Prints the NEEDED libraries of the archive's ELF files for review.
check_archive() {
    local archive=$1 dir status=0
    dir=$(mktemp -d -p "$work")
    tar -xzf "$archive" -C "$dir"
    if unwanted "$dir" -print | sed "s|^$dir/[^/]*/|  |" | grep . >&2; then
        echo "FAIL $archive: the files above are in the payload; run scripts/pg-payload.sh strip" >&2
        status=1
    fi
    local needed
    needed=$(find "$dir" -type f -print0 | while IFS= read -r -d '' file; do
        # PE files (the Windows archive) have no ELF NEEDED entries. readelf does not run on them.
        if head -c 4 "$file" | grep -q $'\x7fELF'; then
            readelf -d "$file" 2>/dev/null | sed -n "s|.*(NEEDED).*\[\(.*\)\]|${file#"$dir/"*/} \1|p"
        fi
    done)
    if printf '%s\n' "$needed" | grep -E ' lib(readline|history|python|LLVM|db-)' >&2; then
        echo "FAIL $archive: the files above NEED readline, Python, LLVM or Berkeley DB, which the payload does not carry" >&2
        status=1
    fi
    echo "$archive NEEDED:"
    printf '%s\n' "$needed" | awk '{print $2}' | sort -u | sed 's/^/  /'
    [ "$status" = 0 ] && echo "ok $archive"
    return "$status"
}

pgvector_archive() {
    echo "$cache_dir/pgvector-$pgvector_version-pg$version-$1.tar.gz"
}

# The pinned pgvector source in the new directory $1: MOQUI_PGVECTOR_SRC (a directory or a tar.gz of it, as
# pgvector-source writes), else that one commit fetched from GitHub.
pgvector_source() {
    local dir=$1 from=${MOQUI_PGVECTOR_SRC:-} head
    mkdir -p "$dir"
    if [ -n "$from" ]; then
        if [ -d "$from" ]; then
            cp -R "$from/." "$dir/"
        else
            tar -xzf "$from" -C "$dir"
        fi
        [ -f "$dir/vector.control" ] || { echo "$from is not a pgvector source tree (no vector.control)" >&2; return 1; }
        return 0
    fi
    command -v git >/dev/null 2>&1 || { echo "git is needed to fetch pgvector (or set MOQUI_PGVECTOR_SRC)" >&2; return 1; }
    git -C "$dir" init -q
    git -C "$dir" fetch -q --depth 1 "$pgvector_url" "$pgvector_commit"
    git -C "$dir" -c advice.detachedHead=false checkout -q FETCH_HEAD
    head=$(git -C "$dir" rev-parse HEAD)
    [ "$head" = "$pgvector_commit" ] || { echo "pgvector checkout is $head, not the pinned $pgvector_commit" >&2; return 1; }
}

# The version the source in $1 builds, from its control file.
pgvector_source_version() {
    sed -n "s/^default_version *= *'\(.*\)'.*/\1/p" "$1/vector.control"
}

build_pgvector() {
    local archive=${1:-} out src top pg_config libdir sharedir stage built
    [ -n "$pgvector_version" ] || { echo "PGVECTOR_VERSION is not a version in .cargo/config.toml" >&2; return 1; }
    [ -n "$archive" ] || archive=${MOQUI_PG_ARCHIVE:-$(cached_archive "$host_target")}
    out=${MOQUI_PGVECTOR_ARCHIVE:-$(pgvector_archive "$host_target")}
    if [ -f "$out" ]; then
        echo "$out is there; nothing to build"
        return 0
    fi
    [ -f "$archive" ] || { echo "no Postgres archive at $archive; run scripts/pg-payload.sh strip first" >&2; return 1; }
    src=$work/pgvector-src
    pgvector_source "$src"
    built=$(pgvector_source_version "$src")
    [ "$built" = "$pgvector_version" ] || {
        echo "the pgvector source is version ${built:-unknown}, not the $pgvector_version .cargo/config.toml pins" >&2
        return 1
    }
    mkdir "$work/pgvector-pg"
    tar -xzf "$archive" -C "$work/pgvector-pg"
    top=$(find "$work/pgvector-pg" -mindepth 1 -maxdepth 1 -type d | head -n 1)
    [ -n "$top" ] || { echo "$archive has no top directory" >&2; return 1; }
    echo "building pgvector $pgvector_version for Postgres $version ($host_target)"
    case $(uname -s) in
        MINGW*|MSYS*|CYGWIN*)
            # Makefile.win, with MSVC's nmake (run from a shell that has the MSVC environment). PGROOT is the Postgres
            # install; MSYS must not rewrite nmake's slash options into paths.
            command -v nmake >/dev/null 2>&1 || { echo "nmake (MSVC) is needed to build pgvector on Windows" >&2; return 1; }
            (cd "$src" && export PGROOT && PGROOT=$(cygpath -w "$top") && export MSYS2_ARG_CONV_EXCL='*' \
                && nmake /NOLOGO /F Makefile.win && nmake /NOLOGO /F Makefile.win install) >"$work/pgvector-build.log" 2>&1 \
                || { tail -n 40 "$work/pgvector-build.log" >&2; echo "pgvector did not build" >&2; return 1; }
            libdir=$top/lib
            sharedir=$top/share
            ;;
        *)
            pg_config=$top/bin/pg_config
            [ -x "$pg_config" ] || { echo "$archive has no bin/pg_config" >&2; return 1; }
            command -v make >/dev/null 2>&1 || { echo "make is needed to build pgvector" >&2; return 1; }
            # OPTFLAGS empty: pgvector's default is -march=native, which a binary for other machines must not have.
            # No rpath to this temporary directory, and no LLVM bitcode (it would need the clang Postgres was built with).
            local make_args=(-C "$src" PG_CONFIG="$pg_config" OPTFLAGS= enable_rpath=no with_llvm=no)
            # The archive's PGXS points at the SDK on the machine that built Postgres.
            if [ "$(uname -s)" = Darwin ]; then
                local sdk
                sdk=$(xcrun --sdk macosx --show-sdk-path) || return 1
                make_args+=("PG_SYSROOT=$sdk")
            fi
            if ! make "${make_args[@]}" >"$work/pgvector-build.log" 2>&1 \
                || ! make "${make_args[@]}" install >>"$work/pgvector-build.log" 2>&1; then
                tail -n 40 "$work/pgvector-build.log" >&2
                echo "pgvector did not build" >&2
                return 1
            fi
            libdir=$("$pg_config" --pkglibdir)
            sharedir=$("$pg_config" --sharedir)
            if [[ $libdir/ != "$top"/lib/* || $sharedir/ != "$top"/share/* ]]; then
                echo "pg_config returned unexpected extension paths: $libdir and $sharedir" >&2
                return 1
            fi
            ;;
    esac
    # The files of the extension alone, at their paths inside the Postgres install, which the embedded install unpacks
    # over it: the library, the control file, the SQL scripts, and pgvector's license.
    stage=$work/pgvector-stage
    mkdir -p "$stage/${libdir#"$top/"}" "$stage/${sharedir#"$top/"}/extension" "$stage/share/doc/pgvector"
    find "$libdir" -maxdepth 1 -type f -name 'vector.*' -exec cp -p {} "$stage/${libdir#"$top/"}/" \;
    find "$sharedir/extension" -maxdepth 1 -type f \( -name 'vector.control' -o -name 'vector--*.sql' \) \
        -exec cp -p {} "$stage/${sharedir#"$top/"}/extension/" \;
    cp "$src/LICENSE" "$stage/share/doc/pgvector/LICENSE"
    find "$stage/${libdir#"$top/"}" -type f -name 'vector.*' | grep -q . \
        || { echo "the pgvector build left no library in $libdir" >&2; return 1; }
    [ -f "$stage/${sharedir#"$top/"}/extension/vector.control" ] \
        || { echo "the pgvector build left no vector.control" >&2; return 1; }
    mkdir -p "$(dirname "$out")"
    # macOS tar otherwise inserts AppleDouble files that the embedded archive check rightly refuses.
    (cd "$stage" && COPYFILE_DISABLE=1 tar --no-xattrs -czf "$work/pgvector.tar.gz" -- *)
    mv "$work/pgvector.tar.gz" "$out"
    echo "wrote $out ($(du -h "$out" | cut -f1))"
    tar -tzf "$out" | grep -v -e '/$' -e 'vector--' | sed 's/^/  /'
}

case "${1:-}" in
    pgvector)
        build_pgvector "${2:-}"
        ;;
    pgvector-path)
        pgvector_archive "${2:-$host_target}"
        ;;
    pgvector-source)
        [ -n "${2:-}" ] || { echo "pgvector-source needs a directory" >&2; exit 2; }
        pgvector_source "$work/pgvector-export"
        rm -rf "$work/pgvector-export/.git"
        mkdir -p "$2"
        (cd "$work/pgvector-export" && tar -czf "$work/pgvector-source.tar.gz" -- *)
        mv "$work/pgvector-source.tar.gz" "$2/pgvector-$pgvector_version.tar.gz"
        echo "wrote $2/pgvector-$pgvector_version.tar.gz"
        ;;
    strip)
        strip_archive "${2:-}"
        ;;
    check)
        shift
        archives=("$@")
        if [ "${#archives[@]}" = 0 ]; then
            [ -f "$(cached_archive "$host_target")" ] && archives+=("$(cached_archive "$host_target")")
            while IFS= read -r -d '' staged; do
                archives+=("$staged")
            done < <(find "${CARGO_TARGET_DIR:-$root/target}" -path '*/build/moqui-drivers-*/out/postgresql.tar.gz' -print0 2>/dev/null)
        fi
        [ "${#archives[@]}" -gt 0 ] || { echo "no archive to check" >&2; exit 1; }
        failed=0
        for archive in "${archives[@]}"; do
            check_archive "$archive" || failed=1
        done
        exit "$failed"
        ;;
    path)
        cached_archive "${2:-$host_target}"
        ;;
    *)
        sed -n '2,19p' "$0" | sed 's/^# //'
        exit 2
        ;;
esac
