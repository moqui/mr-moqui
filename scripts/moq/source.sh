# Source archives (a release one at a tag) and offline builds. Keep source replacement local to an extracted archive.
enable_offline_build() {
    export CARGO_NET_OFFLINE=true npm_config_offline=true npm_config_update_notifier=false
    if [ -f "$ROOT/vendor/cargo-config.toml" ]; then
        local home_dir=$ROOT/target/offline-cargo-home config
        mkdir -p "$home_dir" || die "could not prepare the offline Cargo home"
        config=$(cat "$ROOT/vendor/cargo-config.toml") || return 1
        # An env var in a TOML path is literal. A relative path in this CARGO_HOME config
        # resolves against its parent, target/.
        write_if_changed "$home_dir/config.toml" "$config"
        export CARGO_HOME="$home_dir"
        export npm_config_cache="$ROOT/vendor/npm"
        local pg
        pg=$("$ROOT/scripts/pg-payload.sh" path) || return 1
        pg=$ROOT/vendor/postgres/${pg##*/}
        [ -f "$pg.sha256" ] || die "source release has no Postgres payload for ${pg##*/}"
        (cd "$ROOT/vendor/postgres" && sha256_check "${pg##*/}.sha256") || die "Postgres checksum failed"
        export MOQUI_PG_ARCHIVE="$pg"
        # pgvector's source is in the release; ensure_pgvector builds it for this platform under target/
        local pgvector
        pgvector=$(find "$ROOT/vendor/pgvector" -maxdepth 1 -name 'pgvector-*.tar.gz' 2>/dev/null | head -n 1)
        if [ -n "$pgvector" ]; then
            (cd "$ROOT/vendor/pgvector" && sha256_check "${pgvector##*/}.sha256") || die "pgvector checksum failed"
            export MOQUI_PGVECTOR_SRC="$pgvector"
            pgvector=$("$ROOT/scripts/pg-payload.sh" pgvector-path) || return 1
            export MOQUI_PGVECTOR_ARCHIVE="$ROOT/target/offline-pgvector/${pgvector##*/}"
        fi
        # no .git in a source release: the server, the ML helper and the GPL helper's record name the released commit
        local revision
        if [ -z "${MOQUI_BUILD_REVISION:-}" ] && revision=$(source_release_revision .); then
            export MOQUI_BUILD_REVISION="$revision"
        fi
    fi
}

sha256_check() {
    if command -v sha256sum >/dev/null 2>&1; then sha256sum -c "$1"; else shasum -a 256 -c "$1"; fi
}

source_export() {
    local repo=$1 dest=$2
    [ -z "$(git -C "$repo" status --porcelain)" ] || die "source-archive needs a clean checkout: $repo"
    mkdir -p "$dest" || return 1
    git -C "$repo" archive HEAD | tar -xf - -C "$dest" || return 1
    printf '%s %s\n' "$(git -C "$repo" rev-parse HEAD)" "$(rel "$repo")" >>"$SOURCE_REVISIONS"
}

task_source_archive() (
    set -e
    # BSD tar otherwise stores AppleDouble files for macOS extended attributes.
    export COPYFILE_DISABLE=1
    [ $# -le 1 ] || die "source-archive takes an optional output file"
    local label out temp tree repo target payload app
    local -a sync addons
    # The label names the archive in SOURCE-RELEASE.txt: the tag at HEAD for a release, else the commit. The clean
    # checkouts and vendor/revisions.txt are what make the archive reproducible, with or without a tag.
    if label=$(git describe --tags --exact-match HEAD 2>/dev/null); then
        :
    elif [ "${MOQUI_CI_EVENT:-}" = tag ] && [ "${MOQUI_CI_COMMIT:-}" = "$(git rev-parse HEAD)" ]; then
        # The CI runner can have a shallow detached checkout of the tagged commit.
        label=${MOQUI_CI_REF#refs/tags/}
    else
        label="commit $(git rev-parse --short=12 HEAD)" || die "source-archive needs a git checkout"
    fi
    out=$(abs_path "${1:-mr-moqui-source.tar.gz}")
    [ ! -e "$out" ] || die "source archive exists: $out"
    [ -d "$(dirname "$out")" ] || die "output directory does not exist"
    dry_run && { info "Archive $label with locked npm, cargo and Postgres inputs in $out"; return; }
    js_node
    mkdir -p "$ROOT/target"
    temp=$(mktemp -d "$ROOT/target/source-archive.XXXXXX")
    local part=

    trap 'rm -rf -- "$temp"; [ -z "$part" ] || rm -f -- "$part"' EXIT
    tree=$temp/mr-moqui
    mkdir -p "$tree/vendor"
    SOURCE_REVISIONS=$tree/vendor/revisions.txt
    source_export "$ROOT" "$tree"
    for repo in "$RUNTIME_DIR"/components/*/*; do
        [ -e "$repo/.git" ] || continue
        source_export "$repo" "$tree/runtime/components/${repo#"$RUNTIME_DIR/components/"}"
    done
    # The GPL helper (GPL-3.0; docs/Build-Test.md, The GPL helper): the source release is its Corresponding Source, so
    # its clone at its revision, its crates vendored below, and the tarballs its FFmpeg is built from
    # (plans/archive/Media.md D30).
    local gpl
    gpl=$(gpl_helper_dir)
    gpl_helper_clone explicit
    source_export "$gpl" "$tree/helpers/mr-gpl-helper"
    sync=(--sync "$ROOT/crates/moqui-client-tauri/Cargo.toml" --sync "$ROOT/crates/moqui-mobile/Cargo.toml")
    addons=()
    while IFS= read -r repo; do addons+=("$repo"); done < <(component_crate_dirs "$RUNTIME_DIR/$ADDON_SET" "$RUNTIME_DIR/$TEST_SET")
    while IFS= read -r repo; do framework_dev_crate "$repo" || addons+=("$repo"); done < <(component_crate_dirs "$ROOT/runtime/$DEV_SET")
    if [ ${#addons[@]} -gt 0 ]; then
        app=$temp/app
        write_app_crate "$app" "${addons[@]}"
        check_crate_sources "$app/Cargo.toml" "$app/Cargo.lock"
        cargo fetch --manifest-path "$app/Cargo.toml"
        cp "$app/Cargo.lock" "$tree/vendor/app-Cargo.lock"
        sync+=(--sync "$app/Cargo.toml")
    fi
    cargo vendor --locked --versioned-dirs "${sync[@]}" "$tree/vendor/cargo" >"$temp/cargo-config"
    # The GPL helper's crates into the same directory, its mr-moqui crates patched to the tree's as ./moq build patches
    # them, so none comes from mr-moqui's git. Not --locked: the patch rewrites the helper's lock, which is done in a
    # copy of its manifest, so the tree keeps the helper's files as its revision has them.
    local -a gpl_patches=()
    local arg
    while IFS= read -r arg; do gpl_patches+=("$arg"); done < <(gpl_helper_patches "$tree/helpers/mr-gpl-helper" "$tree/crates")
    mkdir -p "$temp/gpl-helper"
    cp -R "$tree/helpers/mr-gpl-helper/." "$temp/gpl-helper/"
    gpl_helper_lock_crates "$temp/gpl-helper" "$tree/crates"
    (cd "$temp/gpl-helper" && cargo "${gpl_patches[@]}" vendor --versioned-dirs --no-delete "$tree/vendor/cargo" >/dev/null)
    sed 's|^directory = .*|directory = "../vendor/cargo"|' "$temp/cargo-config" >"$tree/vendor/cargo-config.toml"
    mkdir -p "$tree/vendor/gpl-helper/ffmpeg-downloads"
    # of the tarballs a build left here, those whose sums this revision's script pins; it downloads the others
    local ffmpeg file sum
    ffmpeg=$(gpl_helper_ffmpeg_script "$tree/helpers/mr-gpl-helper")
    for file in "$ROOT"/target/gpl-helper/ffmpeg-downloads/*; do
        [ -f "$file" ] || continue
        sum=$(sha256_line "$file")
        ! grep -qF -- "${sum%% *}" "$ffmpeg" || cp -p "$file" "$tree/vendor/gpl-helper/ffmpeg-downloads/"
    done
    bash "$ffmpeg" --fetch --cache "$tree/vendor/gpl-helper/ffmpeg-downloads"
    chmod 644 "$tree/vendor/gpl-helper/ffmpeg-downloads"/*
    # every component's npm projects (build/js-build.json), from the clean checkouts the tree was exported from; an
    # invalid js-build.json would leave its locks out of the archive, so it stops the archive
    local line lines project
    local -a projects
    projects=()
    js_configs || die "fix the JavaScript build of each component named above"
    lines=$(js_components) || die "could not list the components' JavaScript builds"
    while IFS= read -r line; do
        [ -n "$line" ] || continue
        js_use "$line"
        for project in ${JS_C_PROJECTS//,/ }; do projects+=("$JS_C_SOURCE/$project"); done
    done <<<"$lines"
    node "$JS_SOURCE/libs/source-cache.mjs" "$tree/vendor/npm" "${projects[@]}"
    mkdir -p "$tree/vendor/postgres"
    for target in aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu aarch64-apple-darwin x86_64-apple-darwin x86_64-pc-windows-msvc; do
        "$ROOT/scripts/pg-payload.sh" strip "$target"
        payload=$("$ROOT/scripts/pg-payload.sh" path "$target")
        cp "$payload" "$tree/vendor/postgres/"
        (cd "$tree/vendor/postgres" && sha256_line "${payload##*/}" >"${payload##*/}.sha256")
    done
    # pgvector's source at the pinned commit: an offline build builds it for its own platform (enable_offline_build)
    "$ROOT/scripts/pg-payload.sh" pgvector-source "$tree/vendor/pgvector"
    payload=$(find "$tree/vendor/pgvector" -maxdepth 1 -name 'pgvector-*.tar.gz' | head -n 1)
    (cd "$tree/vendor/pgvector" && sha256_line "${payload##*/}" >"${payload##*/}.sha256")
    cat >"$tree/SOURCE-RELEASE.txt" <<RELEASE
Source archive of $label. Install the Rust toolchain in rust-toolchain.toml, its wasm32-unknown-unknown target,
Node 22.13 or later with npm, and the system prerequisites in docs/Build-Test.md. Build with
./moq build --offline --release. Included revision and platform records are under vendor/.

Beside moqui the build makes the built-in engine's CPU helper, moqui-ml-helper (crates/moqui-ml-helper; --ml-helper
cuda or vulkan builds a GPU one too, with its toolkit installed first), and the GPL helper, moqui-gpl-helper, from
helpers/mr-gpl-helper (GPL-3.0, a separate program), with its media subcommand's FFmpeg built from the tarballs in
vendor/gpl-helper/ffmpeg-downloads (it needs nasm, meson, cmake, ninja, pkg-config, zlib's headers and libclang:
docs/Build-Test.md, The GPL helper). This archive is the GPL helper's Corresponding Source.
RELEASE
    part=$(mktemp "$out.XXXXXX")
    tar --no-xattrs -C "$temp" -cf - mr-moqui | gzip -1 >"$part"
    mv -- "$part" "$out"
    du -h "$out"
)

help_source_archive() { echo 'Package the sources of a clean checkout (labelled with its tag when HEAD has one), component revisions, the GPL helper at its revision with the tarballs its FFmpeg is built from, npm and Cargo sources (the ML and GPL helpers'"'"' included), and release-platform Postgres payloads for an offline build.'; }
