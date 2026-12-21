#!/bin/sh
# Build locally from one downloaded or compiled Linux helper. No push or deployment.
set -eu
usage() {
    echo "usage: $0 {vulkan|cuda} [path-to-helper] [image:tag]" >&2
    exit 2
}
cd "$(dirname "$0")/.."
[ "$#" -le 3 ] || usage
case ${1:-} in
    vulkan) default=target/release/moqui-ml-helper; base=docker.io/library/ubuntu:26.04 ;;
    cuda) default=target/release/moqui-ml-helper-cuda; base=docker.io/nvidia/cuda:13.3.0-runtime-ubuntu26.04 ;;
    *) usage ;;
esac
engine=${ENGINE:-podman}
binary=${2:-$default}
image=${3:-ghcr.io/moqui/moqui-ml-helper:$1}
[ -f "$binary" ] || { echo "Missing $binary" >&2; exit 1; }
stage=$(mktemp -d)
trap 'rm -f "$stage/moqui-ml-helper" "$stage/Containerfile"; rmdir "$stage"' EXIT
install -m 0755 "$binary" "$stage/moqui-ml-helper"
cp podman/Containerfile.ml-helper "$stage/Containerfile"
"$engine" build --build-arg "BASE=$base" --build-arg "FLAVOR=$1" -t "$image" -f "$stage/Containerfile" "$stage"
# The CUDA executable needs a host driver, made available by the engine's GPU request.
if [ "$1" = vulkan ]; then
    "$engine" run --rm --network none "$image" --version
fi
