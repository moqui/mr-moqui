#!/usr/bin/env bash
# Clippy, with warnings denied, on every feature set a build uses (docs/Build-Test.md), so a feature gate that only one
# package sees still compiles: the workspace on its defaults (the Maximal package with the dev tools, `cargo lint`), the
# Lite, Maximal (with and without the dev tools) and Enterprise packages of the binary, the host with no features (`cargo lint-min`) and with only
# the terminal client (the client-only build of `moqui tui --server`) and with only the SMTP listener (which shares the
# SSH server's request worker handoff and must build without SSH) and with only phone calls (sip, with the call media it
# joins) and with only XMPP (xmpp, without the call media) and with only the LAN path (lan) and with only media processing (media), the vault crate natively and as its wasm module (whose
# tree must hold no getrandom), and the framework with none (what the browser build links); the entity crate alone (without the test-support the workspace's tests turn on); the report crate without
# xlsx (as the browser links it); the dev kit without its file watcher (as Lite links it); the Tools crate alone (on
# moqui-core with only the features it asks for); the channels crate without mesh radios; the mesh crate with only its helper protocol; the helpers' crate on each feature and the media protocol alone and with its fake; the Overture crate alone (its tests, which no host feature set builds); the audio crate alone; the machine learning crate alone (its CPU build, candle's Vulkan where glslc is, and candle's CUDA where the CUDA toolkit is; its Burn engine on Flex, Vulkan, (on macOS) Metal and CUDA only with --burn); its metadata, helper protocol and OpenAI API crates alone, with no candle, Burn or gemm in their trees (nor a framework or server crate in the API's); the engine's helper binary on its CPU, default (candle's Vulkan, where glslc is) and (where the CUDA toolkit is) CUDA builds, and Burn's Vulkan only with --burn, and the server's packages and the host with ml, with no candle, Burn or gemm in their trees (the engine runs in the helper); the drivers with no
# database client, with their tests; the mail crate without imap (the send half alone, as Lite links it); the
# terminal client on its own feature sets (the model alone is what moqui-core's tests link); the lib crate with only its
# container driver and its fake engine (docker-fake), with its tests and opt-in test; then the scripted TUI
# screens on embedded Postgres, which `cargo test` leaves out.
#   scripts/check-packages.sh [--burn] [extra clippy args...]
# Burn's engine (plans/ML-Burn-Engine.md) is a build option in no package, so its clippy runs are opt-in: --burn, or
# MOQUI_CHECK_BURN=1 (plans/Candle-Vulkan.md V6). Its tree checks below run always, being resolved only.
set -euo pipefail
cd "$(dirname "$0")/.."
check_burn=${MOQUI_CHECK_BURN:-0}
clippy_args=()
for arg in "$@"; do
    case $arg in
        --burn) check_burn=1 ;;
        *) clippy_args+=("$arg") ;;
    esac
done
set -- ${clippy_args[@]+"${clippy_args[@]}"}
case $check_burn in
    0 | 1) ;;
    *) echo "MOQUI_CHECK_BURN is 0 or 1, not '$check_burn'" >&2; exit 2 ;;
esac
run() {
    echo "== cargo clippy $*" >&2
    cargo clippy "$@" -- -D warnings
}
run --workspace --all-targets "$@"
# The client without its mesh and speech features (mesh_off.rs, no src/speech): the workspace's run builds it with both,
# which its own tests turn on (the speech as the desktop app builds it, plans/archive/Machine-Learning.md §2.10); the
# library alone is the build the mobile app links until CM10.
run -p moqui-client --lib "$@"
# The Dev package, commented out: the release build (Maximal with the dev tools) is the default now.
# run -p moqui --no-default-features --features dev --all-targets "$@"
run -p moqui --no-default-features --features maximal,devtools --all-targets "$@"
run -p moqui --no-default-features --features lite --all-targets "$@"
run -p moqui --no-default-features --features maximal --all-targets "$@"
run -p moqui --no-default-features --features enterprise --all-targets "$@"
run -p moqui-host --no-default-features --all-targets "$@"
run -p moqui-host --no-default-features --features tui --all-targets "$@"
run -p moqui-host --no-default-features --features inbound-smtp --all-targets "$@"
run -p moqui-host --no-default-features --features sip --all-targets "$@"
run -p moqui-host --no-default-features --features xmpp --all-targets "$@"
run -p moqui-host --no-default-features --features vault --all-targets "$@"
run -p moqui-host --no-default-features --features instances --all-targets "$@"
run -p moqui-host --no-default-features --features manage --all-targets "$@"
run -p moqui-host --no-default-features --features lan --all-targets "$@"
# the Assist presenter alone (rtc, llm and pdf, no server package around it)
run -p moqui-host --no-default-features --features presenter --all-targets "$@"
# the built-in machine learning engine alone (ml, with llm; plans/archive/Machine-Learning.md D18)
run -p moqui-host --no-default-features --features ml --all-targets "$@"
# media processing alone (media: the media helpers' pool on moqui-helper and moqui-media; plans/archive/Media.md §2.3)
run -p moqui-host --no-default-features --features media --all-targets "$@"
# the agent runtime and its tests without the engine (the workspace lint builds it with ml, as the host does)
run -p moqui-llm --all-targets "$@"
run -p moqui-vault --no-default-features --all-targets "$@"
run -p moqui-vault --no-default-features --features wasm --lib --target wasm32-unknown-unknown "$@"
# The vault's browser module takes its randomness from the page: no getrandom and no wasm-bindgen in its tree
# (scripts/vault-wasm.sh refuses to build one that has either).
echo "== cargo tree -p moqui-vault --target wasm32-unknown-unknown --features wasm: no getrandom or wasm-bindgen" >&2
vault_tree=$(cargo tree -p moqui-vault --target wasm32-unknown-unknown --no-default-features --features wasm -e normal \
    --prefix none --format '{p}')
if grep -E '^(getrandom|wasm-bindgen) ' <<<"$vault_tree"; then
    echo "the vault's wasm module links the crates above; it must take its randomness from the page" >&2
    exit 1
fi
# The deserializers moqui-core's lock guard lets Burn's crates name (untrusted_data_is_deserialized_only_into_plain_
# values_and_fixed_types; plans/ML-Burn-Engine.md §5, open point 6) stay as it allows them, in the graph of every
# feature on every target (resolved only, so the CUDA and Vulkan features need no SDK here): rmp-serde never built
# (Burn's remote backend off), ciborium built only under burn-pack, burn-cubecl-fusion and cubecl-environment.
echo "== cargo tree --workspace --all-features --target all: no rmp-serde; ciborium by Burn's crates alone" >&2
rmp_tree=$(cargo tree --workspace --all-features --target all -e normal -i rmp-serde 2>/dev/null || true)
if grep -q '^rmp-serde v' <<<"$rmp_tree"; then
    echo "$rmp_tree" >&2
    echo "rmp-serde is built (above): Burn's remote backend, or another crate, brings it in" >&2
    exit 1
fi
cbor_by=$(cargo tree --workspace --all-features --target all -e normal -i ciborium --depth 1 --prefix none --format '{p}' \
    2>/dev/null | sed 1d | awk '{print $1}' | sort -u)
if grep -vxE 'burn-pack|burn-cubecl-fusion|cubecl-environment' <<<"$cbor_by" | grep .; then
    echo "ciborium is built by the crates above, not only by Burn's (burn-pack, burn-cubecl-fusion, cubecl-environment)" >&2
    exit 1
fi
run -p moqui-core --no-default-features --all-targets "$@"
# the image module without its HEIC reader (images_heic_off.rs)
run -p moqui-core --no-default-features --features image --all-targets "$@"
run -p moqui-entity --all-targets "$@"
run -p moqui-report --no-default-features --all-targets "$@"
run -p moqui-devkit --all-targets "$@"
run -p moqui-tools --all-targets "$@"
run -p moqui-maps --all-targets "$@"
# The shared audio crate, checked alone (plans/archive/Machine-Learning.md §2.1.1).
run -p moqui-audio --all-targets "$@"
# The machine learning engine's native core alone, CPU only as the packages build it (plans/archive/Machine-Learning.md
# §2.1.1).
run -p moqui-ml --all-targets "$@"
# its Burn engine (plans/ML-Burn-Engine.md BE5: build options in no package), with --burn: Flex alone, with CubeCL's
# Vulkan, and on macOS with its Metal
if [ "$check_burn" = 1 ]; then
    run -p moqui-ml --features burn --all-targets "$@"
    # Vulkan on macOS needs the Vulkan SDK (MoltenVK) to build: there it is linted where VULKAN_SDK is set
    if [ "$(uname -s)" != Darwin ] || [ -n "${VULKAN_SDK:-}" ]; then
        run -p moqui-ml --features burn-vulkan --all-targets "$@"
    fi
    if [ "$(uname -s)" = Darwin ]; then
        run -p moqui-ml --features burn-metal --all-targets "$@"
    fi
else
    echo "== skipped: Burn's builds of moqui-ml and moqui-ml-helper (--burn or MOQUI_CHECK_BURN=1 runs them)" >&2
fi
# its CUDA build (an operator's own, plans/archive/Machine-Learning.md D19) where the CUDA toolkit is: candle's kernels
# and cudarc's build need nvcc on the PATH
nvcc_dir=""
if command -v nvcc >/dev/null 2>&1; then
    nvcc_dir=$(dirname "$(command -v nvcc)")
elif [ -x "${CUDA_HOME:-/nonexistent}/bin/nvcc" ]; then
    nvcc_dir=$CUDA_HOME/bin
elif [ -x /usr/local/cuda/bin/nvcc ]; then
    nvcc_dir=/usr/local/cuda/bin
fi
if [ -n "$nvcc_dir" ]; then
    PATH="$nvcc_dir:$PATH" run -p moqui-ml --features cuda --all-targets "$@"
    # Burn's CUDA (compiled at run time with NVRTC; its LLVM is downloaded prebuilt at build time)
    if [ "$check_burn" = 1 ]; then
        PATH="$nvcc_dir:$PATH" run -p moqui-ml --features burn-cuda --all-targets "$@"
    fi
fi
# candle's Vulkan (plans/Candle-Vulkan.md: the default helper's where glslc is, ./moq build) where glslc is (GLSLC when
# set, else on the PATH, as ./moq build looks): its shaders are compiled when candle builds; skipped, saying so, without
# it
# (GLSLC a path or a name on the PATH; one that does not compile a compute shader is none, and one without the optional
# GL_EXT_bfloat16 builds all but the variants that need it)
glslc_found=""
glslc_candidate=${GLSLC:-glslc}
if "$glslc_candidate" --version >/dev/null 2>&1 &&
    printf '#version 450\nlayout(local_size_x = 1) in;\nvoid main() {}\n' |
    "$glslc_candidate" -fshader-stage=compute - -o - >/dev/null 2>&1; then
    glslc_found=$glslc_candidate
fi
if [ -n "$glslc_found" ]; then
    GLSLC=$glslc_found run -p moqui-ml --features vulkan --all-targets "$@"
else
    echo "== skipped: moqui-ml and moqui-ml-helper with candle's vulkan (no glslc that compiles a compute shader; GLSLC names one)" >&2
fi
# The engine's helper binary (plans/archive/ML-Helper.md §2.1, H-4) on each of its builds: the CPU (Metal and Accelerate
# on macOS), the default helper's candle Vulkan where glslc is, candle's CUDA (moqui-ml-helper-cuda) where nvcc is, and
# with --burn Burn's Vulkan, a developer's build option.
run -p moqui-ml-helper --all-targets "$@"
if [ "$check_burn" = 1 ] && { [ "$(uname -s)" != Darwin ] || [ -n "${VULKAN_SDK:-}" ]; }; then
    run -p moqui-ml-helper --features burn-vulkan --all-targets "$@"
fi
if [ -n "$nvcc_dir" ]; then
    PATH="$nvcc_dir:$PATH" run -p moqui-ml-helper --features cuda --all-targets "$@"
fi
if [ -n "$glslc_found" ]; then
    GLSLC=$glslc_found run -p moqui-ml-helper --features vulkan --all-targets "$@"
fi
# The server links no engine: the packages with the ml feature and the host with it alone hold no candle, Burn or gemm
# on any target (moqui-llm's ml is the helper protocol and the supervisor; the engine is moqui-ml-helper's).
for args in "-p moqui" "-p moqui --no-default-features --features enterprise" "-p moqui-host --no-default-features --features ml"; do
    echo "== cargo tree $args: no candle, Burn or gemm" >&2
    # shellcheck disable=SC2086 # the arguments are words
    server_tree=$(cargo tree $args --target all -e normal --prefix none --format '{p}')
    if grep -E '^(candle|burn|gemm|cubecl|moqui-ml) ' <<<"$server_tree"; then
        echo "cargo tree $args links the crates above; the engine belongs in moqui-ml-helper" >&2
        exit 1
    fi
done
# The engine's catalog, store, need and hardware detection, the helper protocol, and OpenAI's API (the gateway's and the
# helper's serve mode's translation), alone (plans/archive/ML-Helper.md §2.1, plans/Candle-Vulkan.md §6): the server
# links them without the engine, so none may bring candle, Burn or gemm into its tree.
run -p moqui-ml-meta --all-targets "$@"
run -p moqui-ml-proto --all-targets "$@"
run -p moqui-ml-api --all-targets "$@"
for crate in moqui-ml-meta moqui-ml-proto moqui-ml-api; do
    echo "== cargo tree -p $crate: no candle, Burn or gemm" >&2
    ml_tree=$(cargo tree -p "$crate" --target all -e normal --prefix none --format '{p}')
    if grep -E '^(candle|burn|gemm|cubecl)' <<<"$ml_tree"; then
        echo "$crate links the crates above; it must build without the engine" >&2
        exit 1
    fi
done
# OpenAI's API is linked by the helper too: no other moqui crate and no server or HTTP client (or their families) in
# its tree.
echo "== cargo tree -p moqui-ml-api: no other moqui crate, server or HTTP client" >&2
api_tree=$(cargo tree -p moqui-ml-api --target all -e normal --prefix none --format '{p}')
if grep -E '^((tokio|axum|hyper|reqwest|ureq)(-[a-z-]+)?|moqui(-[a-z0-9-]+)?) ' <<<"$api_tree" | grep -v '^moqui-ml-api '; then
    echo "moqui-ml-api links the crates above; the helper links it without the framework or a server" >&2
    exit 1
fi
run -p moqui-channels --no-default-features --all-targets "$@"
# The iMessage adapter alone (plans/archive/Comms-Messaging2.md §5).
run -p moqui-channels --no-default-features --features imessage --all-targets "$@"
# The mesh helper protocol alone, as the helper (moqui-gpl-helper) links it.
run -p moqui-mesh --no-default-features --features helper-proto --lib "$@"
# The helpers' shared crate on each feature: the lookup alone, the framing (as the protocol crates link it for the
# helper), and the supervisor.
run -p moqui-helper --no-default-features --lib "$@"
run -p moqui-helper --no-default-features --features proto --lib "$@"
run -p moqui-helper --no-default-features --features process --all-targets "$@"
# The media helper protocol alone, as the helper links it, and with its fake.
run -p moqui-media --no-default-features --features helper-proto --lib "$@"
run -p moqui-media --no-default-features --features fake --all-targets "$@"
run -p moqui-drivers --all-targets "$@"
run -p moqui-mail --no-default-features --all-targets "$@"
run -p moqui-tui --no-default-features --features model --all-targets "$@"
run -p moqui-lib --features docker-fake --all-targets "$@"
echo "== cargo test -p moqui-host --test tui_screens" >&2
cargo test -p moqui-host --test tui_screens
echo "All package feature sets pass" >&2
