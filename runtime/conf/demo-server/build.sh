#!/bin/bash
# Builds the demo server's image, moqui-mr-demo:<version> and :latest, from a published release:
#   ./build.sh <version> [--archive FILE] [--overlay PATH]...
# The release's Linux archive is downloaded from its GitHub page and checked against SHA256SUMS there (--archive takes
# one that is here). The demo component, which a release archive leaves out, and each --overlay (a file or directory
# of this repository that fixes something in the release) come from this checkout's HEAD.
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
[ -n "$version" ] || { sed -n '2,6s/^# //p' "$0" >&2; exit 1; }
work=$root/target/demo-server
name=mr-moqui-$version-linux-x86_64
mkdir -p "$work"
if [ -z "$archive" ]; then
    url=https://github.com/moqui/mr-moqui/releases/download/v$version
    archive=$work/$name.tar.gz
    [ -f "$archive" ] || curl -fL --progress-bar -o "$archive" "$url/$name.tar.gz"
    (cd "$work" && curl -fsSL "$url/SHA256SUMS" | grep " $name.tar.gz\$" | sha256sum -c -)
fi
image=$(mktemp -d "$work/image.XXXXXX")
trap 'rm -rf -- "$image"' EXIT
mkdir "$image/app"
tar -xzf "$archive" -C "$image/app" --strip-components=1
for path in runtime/components/dev/demo ${overlays[@]+"${overlays[@]}"}; do
    case $path in runtime/*) ;; *) echo "--overlay takes a path under runtime/: $path" >&2; exit 1 ;; esac
    git -C "$root" archive HEAD "$path" | tar -xf - -C "$image/app" --strip-components=1
done
cp "$here/DemoServerData.json" "$image/app/components/dev/demo/data/"
cp "$here/MoquiDemoServerConf.xml" "$image/MoquiConf.xml"
cp "$here/Containerfile" "$here/entrypoint.sh" "$image/"
docker build -t "moqui-mr-demo:$version" -t moqui-mr-demo:latest -f "$image/Containerfile" "$image"
echo "Built moqui-mr-demo:$version${overlays[*]:+ with ${overlays[*]}}, the demo component of $(git -C "$root" rev-parse --short HEAD)"
