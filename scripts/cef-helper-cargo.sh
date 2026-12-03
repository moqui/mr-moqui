#!/usr/bin/env bash
# The cargo the Tauri bundler builds the macOS CEF helper apps' executable with (SEC-CLI-132). The bundler compiles its
# own helper (tauri-bundler 3.0.0-alpha.5, src/bundle/macos/cef_helper.rs) as
#   $CARGO build --release --manifest-path <dir>/Cargo.toml --bin tauri-cef-helper --target <triple>
# with CARGO_TARGET_DIR=<dir>/target, then copies <dir>/target/<triple>/release/tauri-cef-helper into every
# "<app> Helper*.app" of the bundle and signs them with the rest. ./moq desktop runs the CLI with CARGO set to this
# script (scripts/moq/desktop.sh, tauri_cli), so the bundle gets the app's own helper, crates/moqui-desktop/cef-helper,
# which gives a web tab's render processes no window.ipc, in a dev run and a build alike. A call that does not name
# tauri-cef-helper goes to cargo as it is; one that does but has another shape fails, so a CLI that builds its helper
# some other way does not bundle the bundler's.
set -euo pipefail

case " $* " in
    *tauri-cef-helper*) ;;
    *)
        unset CARGO
        exec cargo "$@"
        ;;
esac

die() {
    printf 'cef-helper-cargo.sh: %s\n' "$*" >&2
    exit 1
}

root=$(cd "$(dirname "$0")/.." && pwd)
release= manifest= bin= target= command=
while [ $# -gt 0 ]; do
    case $1 in
        build) command=build ;;
        --release) release=1 ;;
        --manifest-path | --bin | --target)
            [ $# -ge 2 ] || die "$1 has no value"
            case $1 in
                --manifest-path) manifest=$2 ;;
                --bin) bin=$2 ;;
                --target) target=$2 ;;
            esac
            shift
            ;;
        *) die "not the bundler's build of its CEF helper: $1" ;;
    esac
    shift
done
[ "$command" = build ] && [ -n "$release" ] && [ "$bin" = tauri-cef-helper ] && [ -n "$target" ] \
    && [ "${manifest##*/tauri-cef-helper/}" = Cargo.toml ] \
    || die "not the bundler's build of its CEF helper (build --release --manifest-path .../tauri-cef-helper/Cargo.toml --bin tauri-cef-helper --target <triple>)"
[ -n "${CARGO_TARGET_DIR:-}" ] || die "no CARGO_TARGET_DIR, where the bundler takes the helper from"
out=$CARGO_TARGET_DIR/$target/release/tauri-cef-helper

# The repository's target directory, so the cef crates are built once for the app and its helper. A build for the
# host leaves out --target and shares the app's release build of them.
build_dir=$root/target
host=$(rustc -vV | sed -n 's/^host: //p')
args=(build --release --manifest-path "$root/crates/moqui-desktop/cef-helper/Cargo.toml" --bin moqui-cef-helper)
built=$build_dir/release/moqui-cef-helper
if [ "$target" != "$host" ]; then
    args+=(--target "$target")
    built=$build_dir/$target/release/moqui-cef-helper
fi
printf 'Building the app'\''s CEF helper (crates/moqui-desktop/cef-helper) for %s\n' "$target" >&2
# cargo sets CARGO itself for what it runs; CEF_PATH, the distribution the app was built with, is the bundler's.
(unset CARGO && CARGO_TARGET_DIR=$build_dir cargo "${args[@]}") || die "cargo build of crates/moqui-desktop/cef-helper failed"
mkdir -p "$(dirname "$out")"
cp "$built" "$out" || die "could not put $built at $out"
