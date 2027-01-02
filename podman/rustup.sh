#!/bin/sh
# Install Rust in an image with the rustup-init program of the version pinned here, compared with its SHA-256 before it
# runs: Containerfile.build and Containerfile.agent copy this script in and run it with rustup-init's arguments.
# To take a newer rustup, change the version and both sums: each is at
# https://static.rust-lang.org/rustup/archive/<version>/<target>/rustup-init.sha256
set -eu
version=1.29.4
case $(uname -m) in
    x86_64)
        target=x86_64-unknown-linux-gnu
        sum=dd881cd289f588cae10e098b675fe77e2dc66cba7246a2ef2381f33a0f363c13
        ;;
    aarch64 | arm64)
        target=aarch64-unknown-linux-gnu
        sum=62688ed6e38d7331725d3d7d6029811188350be85d74f07f6edf22929a8a9125
        ;;
    *)
        echo "podman/rustup.sh pins no rustup-init for $(uname -m)" >&2
        exit 1
        ;;
esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl --proto '=https' --tlsv1.2 -sSf -o "$work/rustup-init" \
    "https://static.rust-lang.org/rustup/archive/$version/$target/rustup-init"
echo "$sum  $work/rustup-init" | sha256sum -c - >/dev/null || {
    echo "The rustup-init $version of $target is not the one pinned in podman/rustup.sh" >&2
    exit 1
}
chmod 755 "$work/rustup-init"
"$work/rustup-init" "$@"
