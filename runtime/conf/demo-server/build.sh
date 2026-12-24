#!/bin/bash
# Builds the demo server's image, moqui-mr-demo:<version> and :latest, from a published release:
#   ./build.sh <version> [--archive FILE] [--overlay PATH]...
# The release's Linux archive is downloaded from its GitHub page and checked against SHA256SUMS there, whose signature
# by the release's key (docs/release-signers) is checked first (--archive takes one that is here). The demo component,
# which a release archive leaves out, and each --overlay (a file or directory under runtime/, of this repository or a
# component's, newer than the release) come from this checkout, as committed. The image's label "overlays" has the
# list: an image built later without one of them takes it off the demo.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(git -C "$here" rev-parse --show-toplevel)
version= archive= overlays=()
while [ $# -gt 0 ]; do
    case $1 in
        --archive) archive=$(realpath "${2:?--archive needs a file}"); shift ;;
        --overlay) overlays+=("${2:?--overlay needs a path}"); shift ;;
        -*) echo "unknown option $1" >&2; exit 1 ;;
        *) version=${1#v} ;;
    esac
    shift
done
[ -n "$version" ] || { sed -n '2,8s/^# //p' "$0" >&2; exit 1; }
work=$root/target/demo-server
name=mr-moqui-$version-linux-x86_64
mkdir -p "$work"
if [ -z "$archive" ]; then
    url=https://github.com/moqui/mr-moqui/releases/download/v$version
    archive=$work/$name.tar.gz
    [ -f "$archive" ] || curl -fL --progress-bar -o "$archive" "$url/$name.tar.gz"
    sums=$work/SHA256SUMS signers=$root/docs/release-signers
    curl -fsSL -o "$sums" "$url/SHA256SUMS"
    if grep -q '^[^#[:space:]]' "$signers"; then
        curl -fsSL -o "$sums.sig" "$url/SHA256SUMS.sig"
        ssh-keygen -Y verify -f "$signers" -I mr-moqui -n mr-moqui-release -s "$sums.sig" <"$sums"
    else
        echo "note: docs/release-signers has no key, so the sums are checked and not who made them" >&2
    fi
    (cd "$work" && grep " $name.tar.gz\$" "$sums" | sha256sum -c -)
fi
image=$(mktemp -d "$work/image.XXXXXX")
trap 'rm -rf -- "$image"' EXIT
mkdir "$image/app"
tar -xzf "$archive" -C "$image/app" --strip-components=1
for path in runtime/components/dev/demo ${overlays[@]+"${overlays[@]}"}; do
    case $path in runtime/*) ;; *) echo "--overlay takes a path under runtime/: $path" >&2; exit 1 ;; esac
    # an add-on component is a repository of its own, which holds the path from its root
    [ -e "$root/$path" ] || { echo "no $path here" >&2; exit 1; }
    dir=$root/$path
    [ -d "$dir" ] || dir=$(dirname "$dir")
    repo=$(git -C "$dir" rev-parse --show-toplevel)
    at=${repo#"$root"}
    [ -z "$(git -C "$repo" status --porcelain -- "$root/$path")" ] || echo "note: $path has changes that are not committed, which are left out"
    within=${path#"${at#/}"} within=${within#/} # nothing: all of the component
    tree=$image/app${at#/runtime}
    mkdir -p "$tree"
    if [ -n "$at" ]; then git -C "$repo" archive HEAD ${within:+"$within"} | tar -xf - -C "$tree"
    else git -C "$repo" archive HEAD "$path" | tar -xf - -C "$image/app" --strip-components=1; fi
done
cp "$here/DemoServerData.json" "$image/app/components/dev/demo/data/"
cp "$here/MoquiDemoServerConf.xml" "$image/MoquiConf.xml"
cp "$here/Containerfile" "$here/entrypoint.sh" "$image/"
docker build --label "overlays=${overlays[*]:-none}" -t "moqui-mr-demo:$version" -t moqui-mr-demo:latest -f "$image/Containerfile" "$image"
echo "Built moqui-mr-demo:$version with ${#overlays[@]} overlays, the demo component of $(git -C "$root" rev-parse --short HEAD)"
