#!/usr/bin/env bash
# Build the images from the Maximal package: the server's, localhost/moqui:latest, and the one pipeline jobs run in,
# localhost/moqui-build:latest (Containerfile.build; docs/interfaces/Pipelines.md "Images").
#   podman/build.sh                 ./moq build --release (Maximal with the dev tools), then the server image; for a
#                                   production image build Maximal without them first and use --nobuild
#                                   (docs/Run-Deploy.md, Production checklist)
#   podman/build.sh --nobuild       images only, using the existing target/release/moqui
#   podman/build.sh --in-build-image   the binary built in localhost/moqui-build (Debian 13) into target/build-image,
#                                   for a host whose glibc is newer than the images' (Ubuntu 26.04: 2.43, Debian 13:
#                                   2.41), where a binary built on the host does not start in them
#   podman/build.sh --build-image   the moqui-build image too
#   podman/build.sh --only-build-image   the moqui-build image and not the server's
#   podman/build.sh --chromium --java    with --build-image: Chromium (PDF, the browser tests) and a Java runtime
#                                        (OpenSearch, which ./moq opensearch-download gets) in moqui-build
#   podman/build.sh --desktop            with --build-image: what ./moq desktop build needs on Linux (GTK 4's headers,
#                                        patchelf, the Tauri CLI) in moqui-build, for ./moq release-archives
#   podman/build.sh --run-in-build-image CMD...   run CMD (./moq build --release, ...) in localhost/moqui-build on this
#                                   tree, as --in-build-image builds: target/build-image its target directory, the
#                                   host's cargo registry and git dependencies, Postgres archives, CEF and embed caches
#                                   shared
#   podman/build.sh --agent-image [--chromium] [--rust] [--engine docker]   only localhost/moqui-agent:latest, the image
#                                   the Dev AIDE runs an agent's specs and commands in (Containerfile.agent), on this
#                                   host's own release, with Chromium for the browser specs and with the Rust toolchain
#                                   for an agent's builds; it holds no moqui, so nothing is built
#   podman/build.sh ... --engine podman|docker   the engine that builds and keeps the image
# With no podman on PATH, docker is used.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
nobuild=0
in_build_image=0
run_in_image=0
desktop=0
server_image=1
build_image=0
chromium=0
java=0
agent_image=0
rust=0
engine=
while [ $# -gt 0 ]; do
    arg=$1
    shift
    case "$arg" in
        --nobuild) nobuild=1 ;;
        --in-build-image) in_build_image=1 ;;
        --run-in-build-image)
            run_in_image=1
            break
            ;;
        --desktop) desktop=1 ;;
        --build-image) build_image=1 ;;
        --only-build-image) build_image=1; server_image=0 ;;
        --chromium) chromium=1 ;;
        --java) java=1 ;;
        --agent-image) agent_image=1 ;;
        --rust) rust=1 ;;
        --engine)
            engine=${1:-}
            case "$engine" in podman | docker) shift ;; *) echo "--engine is podman or docker" >&2; exit 1 ;; esac
            ;;
        *)
            echo "Unknown argument: $arg" >&2
            echo "Usage: podman/build.sh [--nobuild | --in-build-image] [--build-image | --only-build-image] [--chromium] [--java] [--desktop] [--engine podman|docker]" >&2
            echo "       podman/build.sh [--engine podman|docker] --run-in-build-image CMD..." >&2
            echo "       podman/build.sh --agent-image [--chromium] [--rust] [--engine podman|docker]" >&2
            exit 1
            ;;
    esac
done

if [ -z "$engine" ]; then
    if command -v podman >/dev/null 2>&1; then
        engine=podman
    elif command -v docker >/dev/null 2>&1; then
        engine=docker
    fi
fi
if [ "$engine" = podman ] && command -v podman >/dev/null 2>&1; then
    # docker format keeps the image HEALTHCHECK. Podman's default OCI format drops it.
    format=(--format docker)
elif [ "$engine" = docker ] && command -v docker >/dev/null 2>&1; then
    format=()
else
    echo "${engine:-neither podman nor docker} is not on PATH" >&2
    exit 1
fi

# Run "$@" in localhost/moqui-build on this tree, with a target directory of its own (the host's target/ stays the
# host's: target/build-image), the host's cargo registry and git dependencies (else each run clones every fork again
# from GitHub), Postgres archives, CEF distributions (tauri-cef) and embed cache shared; as the container's root, which
# rootless Podman maps to this user, so what it writes is this user's.
run_in_build_image() {
    "$engine" image inspect localhost/moqui-build:latest >/dev/null 2>&1 || {
        echo "no localhost/moqui-build:latest: podman/build.sh --only-build-image first (on a host it runs on), or pull one" >&2
        exit 1
    }
    local cache=${XDG_CACHE_HOME:-$HOME/.cache}
    mkdir -p "$root/target/build-image" "$HOME/.cargo/registry" "$HOME/.cargo/git" "$HOME/.theseus" "$cache/tauri-cef" "$cache/moqui"
    "$engine" run --rm -u 0 -v "$root:/src" -v "$root/target/build-image:/src/target" \
        -v "$HOME/.cargo/registry:/workspace/.cargo/registry" -v "$HOME/.cargo/git:/workspace/.cargo/git" \
        -v "$HOME/.theseus:/workspace/home/.theseus" \
        -v "$cache/tauri-cef:/workspace/home/.cache/tauri-cef" -v "$cache/moqui:/workspace/home/.cache/moqui" \
        -w /src localhost/moqui-build:latest "$@"
}

if [ "$run_in_image" -eq 1 ]; then
    [ $# -gt 0 ] || { echo "--run-in-build-image needs the command to run" >&2; exit 1; }
    run_in_build_image "$@"
    exit $?
fi

if [ "$agent_image" -eq 1 ]; then
    # a release of its own for the base: the host's moqui runs in the image, so its glibc may not be older
    os_id=$(. /etc/os-release && printf %s "${ID:-}")
    os_version=$(. /etc/os-release && printf %s "${VERSION_ID:-}")
    # an older release has other package names and no tzdata-legacy: the first that has these is the base there, whose glibc
    # is newer than the host's, which the host's moqui runs on
    case "$os_id" in
        ubuntu) least=24.04 ;;
        debian) least=13 ;;
        *) least=$os_version ;;
    esac
    if [ -n "$os_version" ] && [ "$(printf '%s\n' "$least" "$os_version" | sort -V | head -1)" != "$least" ]; then
        echo "The image's packages are of $os_id $least or newer: that is the base here, on $os_version." >&2
        os_version=$least
    fi
    case "$os_id:$os_version" in
        ubuntu:?*) base=docker.io/library/ubuntu:$os_version ;;
        debian:?*) base=docker.io/library/debian:$os_version-slim ;;
        *)
            # another distribution, or Debian testing, which has no version: its newest, when that runs the host's moqui
            base=docker.io/library/debian:testing-slim
            echo "No base for ${os_id:-this system} $os_version: $base is used. The Dev AIDE's Settings say whether the" \
                "server's moqui runs in the image." >&2
            ;;
    esac
    stage=$(mktemp -d)
    trap 'rm -rf "$stage"' EXIT
    mkdir "$stage/chromium" "$stage/theseus"
    cp -a "$root/podman/rustup.sh" "$stage/rustup.sh"
    rust_version=
    if [ "$rust" -eq 1 ]; then
        rust_version=$(sed -n 's/^channel *= *"\(.*\)"$/\1/p' "$root/rust-toolchain.toml")
        [ -n "$rust_version" ] || { echo "rust-toolchain.toml names no channel" >&2; exit 1; }
        # where crates/moqui-drivers/build.rs looks for it, by the version .cargo/config.toml pins
        pg_version=$(sed -n 's/^POSTGRESQL_VERSION *=.*"=\([0-9.]*\)".*/\1/p' "$root/.cargo/config.toml")
        pg_archive=postgresql-$pg_version-$(uname -m)-unknown-linux-gnu.tar.gz
        "$root/scripts/pg-payload.sh" strip "$(uname -m)-unknown-linux-gnu"
        mkdir "$stage/theseus/postgresql"
        cp "$HOME/.theseus/postgresql/$pg_archive" "$stage/theseus/postgresql/"
    fi
    with_chromium=0
    chromium_at=
    if [ "$chromium" -eq 1 ]; then
        case "$base" in
            */debian:*)
                with_chromium=package
                chromium_at=/opt/chromium/chromium
                ;;
            *)
                # Ubuntu's chromium package is a snap, which no container installs: the snapshot ./moq chromium-download
                # keeps in its cache
                with_chromium=snapshot
                chromium_at=/opt/chromium/chrome
                cache=${MOQUI_EMBED_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/moqui/embed}
                archive=$(ls "$cache"/chromium-*-linux-gnu.tar.gz 2>/dev/null | head -1 || true)
                if [ -z "$archive" ]; then
                    "$root/moq" chromium-download --cache-only
                    archive=$(ls "$cache"/chromium-*-linux-gnu.tar.gz | head -1)
                fi
                tar -xzf "$archive" -C "$stage/chromium" --strip-components=1
                ;;
        esac
    fi
    "$engine" build "${format[@]}" -f "$root/podman/Containerfile.agent" --build-arg "BASE=$base" \
        --build-arg "WITH_CHROMIUM=$with_chromium" --build-arg "CHROMIUM=$chromium_at" \
        --build-arg "RUST_VERSION=$rust_version" -t localhost/moqui-agent:latest "$stage"
    echo "Built localhost/moqui-agent:latest on $base with $engine${rust_version:+, with Rust $rust_version}"
    exit 0
fi
binary=$root/target/release/moqui
# --no-gpl-helper: the images carry moqui alone, never the GPL helper (docs/Build-Test.md, The GPL helper)
if [ "$in_build_image" -eq 1 ]; then
    # ./moq build --release in the build image, on this tree (run_in_build_image)
    run_in_build_image ./moq build --release --no-gpl-helper
    binary=$root/target/build-image/release/moqui
elif [ "$nobuild" -eq 0 ]; then
    (cd "$root" && ./moq build --release --no-gpl-helper)
fi
# The vault's browser module, which both images carry under components/base and git does not keep: ./moq build made it;
# with --nobuild it is built here when it is missing or stale.
"$root/moq" build-js || exit 1
"$root/scripts/vault-wasm.sh" --quiet || {
    echo "could not build the vault's browser module (scripts/vault-wasm.sh)" >&2
    exit 1
}

if [ ! -x "$binary" ]; then
    echo "No release binary at $binary. Run ./moq build --release, or drop --nobuild." >&2
    exit 1
fi
# The built-in engine's CPU helper, which ./moq build puts beside the binary (plans/archive/ML-Helper.md H-5): both
# images carry it beside moqui, where the server looks for it. The GPU helpers are not in the images.
ml_helper=$(dirname "$binary")/moqui-ml-helper
if [ ! -x "$ml_helper" ]; then
    echo "No ML helper at $ml_helper. Run ./moq build --release (without --no-ml-helper), or drop --nobuild." >&2
    exit 1
fi
# The binary must start on the images' base: one built on a host with a newer glibc than it fails there with "version
# `GLIBC_2.xx' not found", and the images would be made anyway. Asked of the base itself, which also finds a library it
# lacks.
base=$(sed -n 's/^FROM \([^ ]*\).*/\1/p' "$root/podman/Containerfile" | head -1)
if ! started=$("$engine" run --rm -v "$binary:/moqui:ro" "$base" /moqui version 2>&1); then
    echo "$binary does not run on the images' base $base:" >&2
    printf '%s\n' "$started" | sed 's/^/    /' | head -5 >&2
    echo "Build it there: podman/build.sh --in-build-image (it needs localhost/moqui-build)." >&2
    exit 1
fi
if ! started=$("$engine" run --rm -v "$ml_helper:/moqui-ml-helper:ro" "$base" /moqui-ml-helper --version 2>&1); then
    echo "$ml_helper does not run on the images' base $base:" >&2
    printf '%s\n' "$started" | sed 's/^/    /' | head -5 >&2
    echo "Build it there: podman/build.sh --in-build-image (it needs localhost/moqui-build)." >&2
    exit 1
fi

copy_tree() {
    local src=$1 dest=$2
    mkdir -p "$dest"
    tar -C "$src" --exclude=.git --exclude=target --exclude=node_modules --exclude=moqui-gpl-helper \
        --exclude=moqui-gpl-helper.exe -cf - . | tar -C "$dest" -xf -
}

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

if [ "$server_image" -eq 1 ]; then
    server=$stage/server
    mkdir -p "$server"
    cp -a "$binary" "$server/moqui"
    chmod 755 "$server/moqui"
    cp -a "$ml_helper" "$server/moqui-ml-helper"
    chmod 755 "$server/moqui-ml-helper"
    cp -a "$root/podman/entrypoint.sh" "$server/entrypoint.sh"
    chmod 755 "$server/entrypoint.sh"
    cp -a "$root/LICENSE.md" "$server/LICENSE.md"
    cp -a "$root/runtime/conf/MoquiProductionConf.xml" "$server/MoquiConf.xml"
    mkdir -p "$server/conf"
    cp -a "$root/runtime/conf/." "$server/conf/"
    mkdir -p "$server/components/addon"
    cp -a "$root/runtime/components/components.xml" "$server/components/components.xml"
    copy_tree "$root/runtime/components/base" "$server/components/base"
    if [ -d "$root/runtime/components/addon" ] && [ -n "$(ls -A "$root/runtime/components/addon")" ]; then
        copy_tree "$root/runtime/components/addon" "$server/components/addon"
    fi
    "$engine" build "${format[@]}" -f "$root/podman/Containerfile" -t localhost/moqui:latest "$server"
    echo "Built localhost/moqui:latest"
fi

if [ "$build_image" -eq 1 ]; then
    build=$stage/build
    mkdir -p "$build/tree"
    cp -a "$root/podman/rustup.sh" "$build/rustup.sh"
    cp -a "$binary" "$build/moqui"
    chmod 755 "$build/moqui"
    cp -a "$ml_helper" "$build/moqui-ml-helper"
    chmod 755 "$build/moqui-ml-helper"
    # The tree the built-in pipeline of a component tests in: what is tracked, with no add-on components (a job gets
    # the ones its component depends on), no databases, logs or build output.
    (cd "$root" && git archive --format=tar HEAD) | tar -C "$build/tree" -xf -
    # with the vault's browser module and its stamp, which are not tracked, so ./moq test there finds it up to date
    libs=runtime/components/base/webroot/screen/webroot/libs
    cp -a "$root/$libs/." "$build/tree/$libs/"
    # Reuse the staged selection when a component job verifies the read-only /opt/moqui tree.
    perl -MJSON::PP -0777 -ne 'print join(" ", @{decode_json($_)}), "\n"' \
        "$root/$libs/fonts-extra/installed.json" >"$build/tree/runtime/components/base/webroot/build/fonts/selected.txt"
    vault=runtime/components/base/webroot/screen/webroot/js/vault
    cp -a "$root/$vault/moqui_vault.wasm" "$root/$vault/moqui_vault.wasm.json" "$build/tree/$vault/"
    rust_version=$(sed -n 's/^channel *= *"\(.*\)"$/\1/p' "$root/rust-toolchain.toml")
    if [ -z "$rust_version" ]; then
        echo "rust-toolchain.toml names no channel" >&2
        exit 1
    fi
    version=$("$binary" version | sed -n 's/^moqui \([^ ]*\).*/\1/p')
    # the Tauri CLI of ./moq desktop (scripts/moq/desktop.sh), with --desktop
    tauri_cli=
    if [ "$desktop" -eq 1 ]; then
        tauri_cli=$(sed -n 's/^TAURI_CLI_VERSION=\(.*\)$/\1/p' "$root/scripts/moq/desktop.sh")
        [ -n "$tauri_cli" ] || { echo "scripts/moq/desktop.sh names no TAURI_CLI_VERSION" >&2; exit 1; }
    fi
    "$engine" build "${format[@]}" -f "$root/podman/Containerfile.build" \
        --build-arg "RUST_VERSION=$rust_version" \
        --build-arg "WITH_CHROMIUM=$chromium" \
        --build-arg "WITH_JAVA=$java" \
        --build-arg "WITH_DESKTOP=$desktop" \
        --build-arg "TAURI_CLI_VERSION=$tauri_cli" \
        -t localhost/moqui-build:latest ${version:+-t "localhost/moqui-build:$version"} "$build"
    echo "Built localhost/moqui-build:latest${version:+ and localhost/moqui-build:$version} (Rust $rust_version)"
fi
