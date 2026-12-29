# Z-Image-Turbo cut to its first layers in dense f32, and diffusers' first step on it, for the opt-in tests/image_models.rs.
# Run after z_image.py, whose recording gives the noise and the prompt: python -I z_image_cut.py <models> <out> <layers>
# CC0 1.0 Universal (see LICENSE.md).
import sys, torch
from pathlib import Path
import gguf, numpy as np
from safetensors.torch import save_file, load_file
from diffusers import ZImageTransformer2DModel, GGUFQuantizationConfig
root, out, n = Path(sys.argv[1]), Path(sys.argv[2]), int(sys.argv[3])
f = root / "unsloth/Z-Image-Turbo-GGUF/z-image-turbo-BF16.gguf"
sd = {}
for t in gguf.GGUFReader(f).tensors:
    if t.name.startswith("layers.") and int(t.name.split(".")[1]) >= n: continue
    raw = torch.from_numpy(np.array(t.data))
    shape = [int(d) for d in reversed(t.shape)]
    if t.tensor_type == gguf.GGMLQuantizationType.BF16: raw = raw.contiguous().view(torch.uint8).view(torch.bfloat16)
    else: assert t.tensor_type == gguf.GGMLQuantizationType.F32, t.tensor_type
    sd[t.name] = raw.reshape(shape).float().contiguous()
save_file(sd, str(out / f"cut{n}.safetensors")); del sd
tr = ZImageTransformer2DModel.from_single_file(str(f), config=str(root / "Tongyi-MAI/Z-Image-Turbo/transformer"), torch_dtype=torch.float32, quantization_config=GGUFQuantizationConfig(compute_dtype=torch.float32))
tr.layers = tr.layers[:n]; tr = tr.to("cuda:0")
ref = load_file(str(out / "zimage-Q8_0-512.safetensors"))
with torch.no_grad():
    for i, s in ((0, 0.0), (1, 0.3)):
        v = -tr([ref["noise"][0].cuda().unsqueeze(1)], torch.tensor([s], device="cuda:0"), [ref["text"].cuda()], return_dict=False)[0][0].float().squeeze(1).unsqueeze(0)
        ref[f"velocity{i}"] = v.cpu()
save_file({k: ref[k].contiguous() for k in ("noise", "text", "velocity0", "image")}, str(out / f"cut{n}-ref.safetensors")); print("done", v.std())
