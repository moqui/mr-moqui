#!/usr/bin/env bash
# Build an operator-supplied T3 Code checkout under the Agent Code path.
# The checkout must already have its locked dependencies. Do not run on a live source tree.
set -euo pipefail
if [[ $# != 2 ]]; then
    echo "usage: $0 SOURCE NEW_OUTPUT_DIRECTORY" >&2
    exit 2
fi
web=$(cd -- "$1/apps/web" && pwd -P)
out=$(cd -- "$(dirname -- "$2")" && pwd -P)/$(basename -- "$2")
if [[ ! -x "$web/node_modules/.bin/vp" || ! -f "$web/src/router.ts" || -L "$web/src/router.ts" ]]; then
    echo "Expected a prepared T3 Code checkout with apps/web and its locked dependencies." >&2
    exit 1
fi
mkdir -- "$out"
cd -- "$web"
backup=$(mktemp)
cp -- src/router.ts "$backup"
restore_router() {
    cp -- "$backup" src/router.ts
    rm -f -- "$backup"
}
trap restore_router EXIT
node --input-type=module <<'JS'
import {readFileSync, writeFileSync} from "node:fs";
const file = "src/router.ts";
const source = readFileSync(file, "utf8");
const start = "return createRouter({";
if (source.split(start).length !== 2 || source.includes("basepath:")) {
    throw new Error("Review the upstream router before adapting its base path.");
}
writeFileSync(file, source.replace(start, start + '\n    basepath: "/agent-code",'));
JS
T3CODE_SINGLE_ORIGIN_DEV=1 node_modules/.bin/vp build --base /agent-code/ --outDir "$out"
test -f "$out/index.html"
grep -q '/agent-code/assets/' "$out/index.html"
node --input-type=module - "$out/manifest.webmanifest" <<'JS'
import {readFileSync, writeFileSync} from "node:fs";
const path = process.argv[2];
const manifest = JSON.parse(readFileSync(path, "utf8"));
manifest.id = manifest.start_url = manifest.scope = "/agent-code/";
for (const icon of manifest.icons) {
    if (!/^\/[A-Za-z0-9_.-]+$/.test(icon.src)) throw new Error("Review upstream manifest icons.");
    icon.src = "/agent-code" + icon.src;
}
writeFileSync(path, JSON.stringify(manifest, null, 2) + "\n");
JS
test -f "$out/third-party-licenses.json"
cp -- ../../LICENSE "$out/LICENSE"
printf 'Built Agent Code browser assets in %s\n' "$out"
