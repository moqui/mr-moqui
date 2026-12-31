#!/bin/bash
# Builds the demo server's image of the latest, as committed in this checkout and its components', with -head after the
# version (0.1.0-head), where it is not there already:
#   ./build-head.sh
# The version is set in clones under target/demo-server/head, made anew each time but for their build output, so no
# repository here changes. The server is built in the build image (podman/build.sh --build-image), as a release's is.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(git -C "$here" rev-parse --show-toplevel)
head=$root/target/demo-server/head
version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version *= *"\([^"]*\)".*/\1/p' "$root/Cargo.toml" | head -1)
version=${version%-head}-head
repositories=(.)
while read -r name; do repositories+=("runtime/components/addon/$name"); done \
    < <(sed -n 's/.*<component name="\([^"]*\)".*/\1/p' "$root/addons.xml")
repositories+=(helpers/mr-gpl-helper)
mkdir -p "$head"
for path in "${repositories[@]}"; do
    [ -e "$root/$path/.git" ] || { echo "no clone at $path (./moq component-get)" >&2; exit 1; }
    [ -z "$(git -C "$root/$path" status --porcelain)" ] || echo "note: $path has changes that are not committed, which are left out"
    [ -e "$head/$path/.git" ] || { git init -q "$head/$path"; }
    git -C "$head/$path" fetch -q "$root/$path" HEAD
    git -C "$head/$path" checkout -q --force --detach FETCH_HEAD
done
cd "$head"
./moq release-version "$version" >/dev/null
for path in "${repositories[@]}"; do
    # nothing to commit where the version is that already
    git -C "$path" diff --quiet HEAD || git -C "$path" commit -qam "Version $version, for the demo server"
done
./moq release-archives --version "$version" --untagged --skip source,desktop,android
"$here/build.sh" "$version" --archive "$head/target/release-archives/$version/mr-moqui-$version-linux-x86_64.tar.gz"
