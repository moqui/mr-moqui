#!/usr/bin/env bash
# Run at the MR root with the Java checkout next to it.
set -eu
export LC_ALL=C
binary=${1:-target/release/moqui}
[[ -d ../moqui/framework && -d ../moqui/runtime/component ]] || { echo "Missing Java source" >&2; exit 1; }
"$binary" version
sha256sum < "$binary"
sha256sum rust-toolchain.toml Cargo.lock .cargo/config.toml runtime/components/components.xml runtime/conf/MoquiDevConf.xml
for repo in . runtime/components/{addon,test}/* ../moqui ../moqui/runtime ../moqui/runtime/*component/*; do
    if [[ -e "$repo/.git" ]]; then
        printf '%s  %s\n' "$(git -C "$repo" rev-parse HEAD)" "${repo/#..\/moqui\/runtime\//java-runtime:}"
        git -C "$repo" status --porcelain --untracked-files=all -- "*.xml"
    fi
done
