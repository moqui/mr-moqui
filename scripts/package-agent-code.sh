#!/usr/bin/env bash
# Build a local, first-run archive from a compiled server and a trusted V2 browser bundle.
set -euo pipefail
[[ $# == 3 ]] || { echo "usage: $0 BINARY WEB_DIST NEW_ARCHIVE.tar.gz" >&2; exit 2; }
binary=$(realpath "$1")
web=$(realpath "$2")
out=$(realpath -m "$3")
[[ -x "$binary" && -f "$web/index.html" && -f "$web/LICENSE" && -f "$web/third-party-licenses.json" ]]
[[ ! -e "$out" && ! -L "$out" && -d "$(dirname "$out")" ]]
cd "$(dirname "$0")/.."
libs=runtime/components/base/webroot/screen/webroot/libs
[[ -z "$(find "$web" "$libs" -type l -print -quit)" ]] || { echo "Bundle contains a symbolic link" >&2; exit 1; }
grep -q '/agent-code/assets/' "$web/index.html"
grep -q 'MR Code' "$web/index.html" || { echo "Supply a browser build branded for MR Code." >&2; exit 1; }
stage=$(mktemp -d "$(dirname "$out")/.mr-code.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
app="$stage/mr-code"
mkdir -p "$app/components/"{addon,test} "$app/docs"
# Select only tracked runtime files. Never copy instance data, local add-ons, secrets or workspace files.
git ls-files -z -- runtime/components/{base,dev,components.xml} runtime/conf |
    tar --null -T - -cf - | tar -xf - --strip-components=1 -C "$app"
cp -a "$libs/." "$app/components/base/webroot/screen/webroot/libs/"
vault=components/base/webroot/screen/webroot/js/vault
install -m644 "runtime/$vault/moqui_vault.wasm" "$app/$vault/"
mkdir "$app/browser"
tar -C "$web" --exclude="*.map" --exclude=".vite" --exclude=".well-known" -cf - . | tar -xf - -C "$app/browser"
install -m755 "$binary" "$app/moqui"
cp LICENSE.md "$app/"
cp docs/ai/{Assist,Agent-Code}.md plans/Durable-Services.md "$app/docs/"
cat > "$app/MoquiConf.xml" <<'XML'
<moqui-conf>
    <instance purpose="dev"/>
    <tools empty-db-load="seed,seed-initial,install"/>
    <user-facade><login initial-admin-enabled="true"/></user-facade>
    <client-lan enabled="false" discovery="false"/>
    <ssh-server enabled="false"/>
    <webapp-list>
        <webapp name="webroot" http-bind="127.0.0.1" allowed-hosts="127.0.0.1:8181,localhost:8181"
                http-listen-enabled="true" http-listen-port="8181" http-port="8181"
                https-enabled="false" https-listen-enabled="false">
            <endpoint path="/agentws" enabled="true"/>
        </webapp>
    </webapp-list>
</moqui-conf>
XML
# Enable the headless surface only for this local distribution.
mkdir -p "$app/components/addon/code-local/data"
echo '<component name="code-local" version="1.0.0"/>' > "$app/components/addon/code-local/component.xml"
cat > "$app/components/addon/code-local/data/CodeLocal.xml" <<'XML'
<entity-facade-xml type="install">
    <moqui.agent.AgentDefinition agentId="assist" surfaces="drawer,chat,tui,code"/>
</entity-facade-xml>
XML
cat > "$app/start" <<'LAUNCH'
#!/usr/bin/env bash
set -euo pipefail
umask 077
cd "$(dirname "$0")"
export MOQUI_RUNTIME="$PWD" MOQUI_FRAMEWORK="$PWD/components/base/framework"
export MOQUI_AGENT_WEB_DIST="$PWD/browser" MOQUI_CONF=MoquiConf.xml
echo 'Sign in at http://127.0.0.1:8181/Login and open http://127.0.0.1:8181/agent-code/'
exec ./moqui "$@"
LAUNCH
chmod 755 "$app/start"
cat > "$app/README.txt" <<'GUIDE'
MR Code | Local developer build for Linux x86-64

This is an unofficial client derived from T3 Code. T3 Tools, Inc. does not maintain or endorse it.
See browser/LICENSE and browser/third-party-licenses.json.

1. Extract into a private, writable directory. Run ./start as your regular user.
2. Wait for PostgreSQL and the first database load. Open http://127.0.0.1:8181/Login.
3. Select Create Initial Admin Account. Sign in with your new account.
4. In System > LLM, configure a model and bind it to the assist feature.
   Use a model with tool support and at least 65,536 tokens of context.
5. Open http://127.0.0.1:8181/agent-code/ in the same browser.
6. Start a scratch thread. Select Assist with manual approval and the default interaction mode.
7. Use the Assist drawer in Moqui for page-aware actions. A code conversation has no drawer context.

Use Ctrl+C to stop. Restart with ./start in the same directory to keep your data.
Keep db, seal files and agent-projects private. Back them up before replacing the installation.
The web application binds to loopback. Use this developer build only on a trusted, single-user machine.
It includes no account, model weights, provider key or sample database.
A model connection is required for generated responses. Host paths require AgentCodeHost.
Remote pairing, desktop integration, attachments and structured output are outside this build.
GUIDE
git rev-parse HEAD > "$app/REVISION"
tar -C "$stage" --owner=0 --group=0 -cf - mr-code | gzip -1 > "$stage/package"
ln "$stage/package" "$out"
sha256sum "$out"
