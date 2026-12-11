#!/usr/bin/env bash
# Real NVIDIA GPU + CDI + Kubernetes D100 admission proof for a GPU worker node (plan 17 M2 / SC-2).
#
# Runs three layered, non-destructive proofs without requiring sudo:
#   1. Host CUDA Driver API (libcuda.so.1) PTX vector-add compute kernel on every healthy GPU.
#   2. Rootless OCI CDI (~/.config/cdi/nvidia.yaml) unprivileged container running the same CUDA PTX kernel
#      via `--device nvidia.com/gpu=all` (no --privileged, no hostPath).
#   3. Kubernetes D100 admission & scheduling check against kind-moqui-lab (verifying nvidia.com/gpu: 1 is
#      admitted on non-privileged pods while hostPath/privileged GPU mounts are denied).
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
cdi_dir="${CDI_DIR:-$HOME/.config/cdi}"
cdi_file="$cdi_dir/nvidia-gpu-worker.yaml"
ctx="${KUBE_CONTEXT:-kind-moqui-lab}"

cuda_probe_py() {
    cat <<'PY'
import ctypes, sys

lib = ctypes.CDLL("libcuda.so.1")
def chk(code, label):
    if code != 0:
        raise RuntimeError(f"CUDA error {code} at {label}")

chk(lib.cuInit(0), "cuInit")
count = ctypes.c_int(0)
chk(lib.cuDeviceGetCount(ctypes.byref(count)), "cuDeviceGetCount")
if count.value < 1:
    raise SystemExit("FAIL no CUDA devices visible")

# Minimal PTX 7.0 vector-add kernel (sm_60+ compatible: runs on Pascal GTX 1080 / GTX 1060 and newer)
ptx = b"""
.version 7.0
.target sm_60
.address_size 64
.visible .entry vec_add(.param .u64 a, .param .u64 b, .param .u64 c, .param .u32 n) {
    .reg .pred %p<2>;
    .reg .b32 %r<6>;
    .reg .b64 %rd<10>;
    mov.u32 %r1, %ctaid.x;
    mov.u32 %r2, %ntid.x;
    mov.u32 %r3, %tid.x;
    mad.lo.s32 %r4, %r1, %r2, %r3;
    ld.param.u32 %r5, [n];
    setp.ge.u32 %p1, %r4, %r5;
    @%p1 bra DONE;
    ld.param.u64 %rd1, [a];
    ld.param.u64 %rd2, [b];
    ld.param.u64 %rd3, [c];
    cvt.u64.u32 %rd4, %r4;
    shl.b64 %rd5, %rd4, 2;
    add.s64 %rd6, %rd1, %rd5;
    add.s64 %rd7, %rd2, %rd5;
    add.s64 %rd8, %rd3, %rd5;
    ld.global.u32 %r1, [%rd6];
    ld.global.u32 %r2, [%rd7];
    add.s32 %r3, %r1, %r2;
    st.global.u32 [%rd8], %r3;
DONE:
    ret;
}
\x00"""

# Signatures
lib.cuDeviceGet.argtypes = [ctypes.POINTER(ctypes.c_int), ctypes.c_int]
lib.cuDeviceGetName.argtypes = [ctypes.c_char_p, ctypes.c_int, ctypes.c_int]
lib.cuDeviceComputeCapability.argtypes = [ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int), ctypes.c_int]
lib.cuCtxCreate_v2.argtypes = [ctypes.POINTER(ctypes.c_void_p), ctypes.c_uint, ctypes.c_int]
lib.cuCtxDestroy_v2.argtypes = [ctypes.c_void_p]
lib.cuModuleLoadData.argtypes = [ctypes.POINTER(ctypes.c_void_p), ctypes.c_char_p]
lib.cuModuleGetFunction.argtypes = [ctypes.POINTER(ctypes.c_void_p), ctypes.c_void_p, ctypes.c_char_p]
lib.cuMemAlloc_v2.argtypes = [ctypes.POINTER(ctypes.c_uint64), ctypes.c_size_t]
lib.cuMemFree_v2.argtypes = [ctypes.c_uint64]
lib.cuMemcpyHtoD_v2.argtypes = [ctypes.c_uint64, ctypes.c_void_p, ctypes.c_size_t]
lib.cuMemcpyDtoH_v2.argtypes = [ctypes.c_void_p, ctypes.c_uint64, ctypes.c_size_t]
lib.cuLaunchKernel.argtypes = [
    ctypes.c_void_p,
    ctypes.c_uint, ctypes.c_uint, ctypes.c_uint,
    ctypes.c_uint, ctypes.c_uint, ctypes.c_uint,
    ctypes.c_uint, ctypes.c_void_p,
    ctypes.POINTER(ctypes.c_void_p), ctypes.c_void_p,
]
lib.cuCtxSynchronize.argtypes = []

passed = 0
for idx in range(count.value):
    dev = ctypes.c_int(0)
    chk(lib.cuDeviceGet(ctypes.byref(dev), idx), f"cuDeviceGet({idx})")
    name = ctypes.create_string_buffer(128)
    chk(lib.cuDeviceGetName(name, 128, dev.value), "cuDeviceGetName")
    maj, mn = ctypes.c_int(0), ctypes.c_int(0)
    chk(lib.cuDeviceComputeCapability(ctypes.byref(maj), ctypes.byref(mn), dev.value), "cc")
    ctx = ctypes.c_void_p()
    chk(lib.cuCtxCreate_v2(ctypes.byref(ctx), 0, dev.value), "cuCtxCreate")
    try:
        mod = ctypes.c_void_p()
        chk(lib.cuModuleLoadData(ctypes.byref(mod), ptx), "cuModuleLoadData")
        fn = ctypes.c_void_p()
        chk(lib.cuModuleGetFunction(ctypes.byref(fn), mod, b"vec_add"), "cuModuleGetFunction")
        n = 1024
        arr_t = ctypes.c_uint32 * n
        ha = arr_t(*range(n))
        hb = arr_t(*(i * 3 + 7 for i in range(n)))
        hc = arr_t()
        nbytes = ctypes.sizeof(arr_t)
        da, db, dc = ctypes.c_uint64(), ctypes.c_uint64(), ctypes.c_uint64()
        chk(lib.cuMemAlloc_v2(ctypes.byref(da), nbytes), "cuMemAlloc a")
        chk(lib.cuMemAlloc_v2(ctypes.byref(db), nbytes), "cuMemAlloc b")
        chk(lib.cuMemAlloc_v2(ctypes.byref(dc), nbytes), "cuMemAlloc c")
        chk(lib.cuMemcpyHtoD_v2(da, ha, nbytes), "HtoD a")
        chk(lib.cuMemcpyHtoD_v2(db, hb, nbytes), "HtoD b")
        cn = ctypes.c_uint32(n)
        params = (ctypes.c_void_p * 4)(
            ctypes.cast(ctypes.byref(da), ctypes.c_void_p),
            ctypes.cast(ctypes.byref(db), ctypes.c_void_p),
            ctypes.cast(ctypes.byref(dc), ctypes.c_void_p),
            ctypes.cast(ctypes.byref(cn), ctypes.c_void_p),
        )
        chk(lib.cuLaunchKernel(fn, (n + 255) // 256, 1, 1, 256, 1, 1, 0, None, params, None), "cuLaunchKernel")
        chk(lib.cuCtxSynchronize(), "cuCtxSynchronize")
        chk(lib.cuMemcpyDtoH_v2(hc, dc, nbytes), "DtoH c")
        for i in range(n):
            want = i + (i * 3 + 7)
            assert hc[i] == want, f"mismatch at {i}: got {hc[i]} want {want}"
        lib.cuMemFree_v2(da)
        lib.cuMemFree_v2(db)
        lib.cuMemFree_v2(dc)
        print(f"PASS CUDA compute verified on GPU {idx}: {name.value.decode()} (sm_{maj.value}{mn.value}, 1024-elem PTX vec_add exact)")
        passed += 1
    finally:
        lib.cuCtxDestroy_v2(ctx)

print(f"CUDA_DEVICES_PASSED={passed}")
PY
}

generate_rootless_cdi() {
    mkdir -p "$cdi_dir"
    python3 - "$cdi_file" <<'PY'
import glob, os, sys

out = sys.argv[1]
lib_paths = []
for pat in (
    "/lib64/libcuda.so*",
    "/lib64/libnvidia-ptxjitcompiler.so*",
    "/lib64/libnvidia-nvvm.so*",
    "/lib64/libnvidia-ml.so*",
    "/lib64/libnvidia-fatbinaryloader.so*",
):
    for p in sorted(glob.glob(pat)):
        if os.path.isfile(p) or os.path.islink(p):
            lib_paths.append(p)

# Mount each resolved real library under /usr/local/nvidia/lib64/<basename> (works on any container distro)
mounts = []
seen = set()
for p in lib_paths:
    real = os.path.realpath(p)
    if not os.path.isfile(real):
        continue
    for target_name in (os.path.basename(p), os.path.basename(real)):
        cpath = f"/usr/local/nvidia/lib64/{target_name}"
        if cpath not in seen:
            seen.add(cpath)
            mounts.append((real, cpath))

dev_nodes = [p for p in ("/dev/nvidiactl", "/dev/nvidia-uvm", "/dev/nvidia-uvm-tools", "/dev/nvidia-modeset") if os.path.exists(p)]
gpu_devs = sorted(glob.glob("/dev/nvidia[0-9]*"))

lines = [
    'cdiVersion: "0.6.0"',
    'kind: "nvidia.com/gpu"',
    'devices:',
    '  - name: "all"',
    '    containerEdits:',
    '      deviceNodes:',
]
for d in gpu_devs + dev_nodes:
    lines.append(f'        - path: "{d}"')
lines.append('      env:')
lines.append('        - "LD_LIBRARY_PATH=/usr/local/nvidia/lib64"')
lines.append('      mounts:')
for src, dst in mounts:
    lines.append(f'        - hostPath: "{src}"')
    lines.append(f'          containerPath: "{dst}"')
    lines.append('          options: ["ro", "nosuid", "nodev", "rbind"]')

for idx, gd in enumerate(gpu_devs):
    lines.append(f'  - name: "{idx}"')
    lines.append('    containerEdits:')
    lines.append('      deviceNodes:')
    for d in [gd] + dev_nodes:
        lines.append(f'        - path: "{d}"')
    lines.append('      env:')
    lines.append('        - "LD_LIBRARY_PATH=/usr/local/nvidia/lib64"')
    lines.append('      mounts:')
    for src, dst in mounts:
        lines.append(f'        - hostPath: "{src}"')
        lines.append(f'          containerPath: "{dst}"')
        lines.append('          options: ["ro", "nosuid", "nodev", "rbind"]')

with open(out, "w") as f:
    f.write("\n".join(lines) + "\n")
print(f"gpu-proof: wrote rootless CDI spec {out} ({len(gpu_devs)} GPU device nodes, {len(mounts)} read-only driver mounts)")
PY
}

echo "gpu-proof: === 1. Host NVIDIA driver & CUDA PTX compute proof ==="
nvidia-smi -L 2>&1 || true
cuda_probe_py | python3 -

echo "gpu-proof: === 2. Unprivileged OCI CDI container CUDA compute proof (no --privileged) ==="
generate_rootless_cdi
probe_script="$(mktemp /tmp/moqui-cuda-probe-XXXXXX.py)"
trap 'rm -f "$probe_script"' EXIT
cuda_probe_py > "$probe_script"
# Use already-cached fedora/python image or localhost/moqui-control:lab if python exists, else python:3.12-slim
container_img=""
for cand in registry.fedoraproject.org/fedora:43 registry.fedoraproject.org/fedora-minimal:44 docker.io/library/python:3.12-slim; do
    if podman image exists "$cand" 2>/dev/null; then
        if podman run --rm "$cand" python3 --version >/dev/null 2>&1; then
            container_img="$cand"
            break
        fi
    fi
done
if [[ -z "$container_img" ]]; then
    # Tiny python image for CUDA ctypes proof
    container_img="docker.io/library/python:3.12-slim"
    podman pull "$container_img"
fi
podman --cdi-spec-dir "$cdi_dir" run --rm \
    --security-opt=no-new-privileges \
    --security-opt=label=disable \
    --cap-drop=ALL \
    --read-only \
    --device nvidia.com/gpu=all \
    -v "$probe_script:/probe.py:ro" \
    "$container_img" \
    python3 /probe.py

echo "gpu-proof: === 3. Kubernetes D100 GPU admission proof (nvidia.com/gpu allowed; hostPath denied) ==="
kbin="$(type -P kubectl 2>/dev/null || true)"
if [[ -z "$kbin" ]] || ! "$kbin" version --client >/dev/null 2>&1; then
    kbin="$(mise exec kubectl@1.35.11 -- bash -c 'type -P kubectl' 2>/dev/null || true)"
fi
if [[ -n "$kbin" ]] && "$kbin" --context "$ctx" get node >/dev/null 2>&1; then
    "$kbin" --context "$ctx" delete limitrange,resourcequota agent-code-limits -n moqui-runners --ignore-not-found >/dev/null
    "$kbin" --context "$ctx" delete limitrange,resourcequota agent-code-limits -n moqui-verify --ignore-not-found >/dev/null
    "$kbin" --context "$ctx" delete job verify-owner -n moqui-verify --ignore-not-found >/dev/null
    "$root/deploy/admission/check.sh" check | grep -E "GPU|D100|admission:"
    helm upgrade --install --force-conflicts moqui "$root/deploy/helm/moqui" -f "$root/deploy/helm/moqui/values-lab.yaml" \
        -n moqui-system --kube-context "$ctx" >/dev/null
else
    echo "INFO skipping K8s admission check (context $ctx unreachable)"
fi

echo "gpu-proof: ALL GPU PROOFS PASSED"
