# Reference tensors of Z-Image-Turbo from diffusers, for the opt-in tests/image_models.rs (plans/archive/Image-Generation.md).
# Run: python -I z_image.py <models dir> <out dir> <gguf name> <size> [float32], in a venv of torch, diffusers, gguf.
# CC0 1.0 Universal (see LICENSE.md).
#
# Saves the noise, prompt embeddings (the full bf16 encoder and the Q4_K_M one), each step's velocity, the final latent
# and the decoded image, as safetensors and PNG.
import sys, time, torch, gc
from pathlib import Path
from safetensors.torch import save_file
from diffusers import ZImageTransformer2DModel, AutoencoderKL, FlowMatchEulerDiscreteScheduler, GGUFQuantizationConfig
from transformers import AutoTokenizer, AutoModel
root, out, gguf, size = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3], int(sys.argv[4])
work = getattr(torch, sys.argv[5] if len(sys.argv) > 5 else "bfloat16")
M = root / "Tongyi-MAI/Z-Image-Turbo"
PROMPT = "A red fox reading a newspaper at a small cafe table in the rain, a sign behind it says \"OPEN LATE\", film photograph"
dev = "cuda:0"; keep = {}
@torch.no_grad()
def encode(model, tok):
    text = tok.apply_chat_template([{"role": "user", "content": PROMPT}], tokenize=False, add_generation_prompt=True, enable_thinking=True)
    ids = tok(text, return_tensors="pt").input_ids.to(model.device)
    return ids.cpu(), model(input_ids=ids, output_hidden_states=True).hidden_states[-2][0].float().cpu()
tok = AutoTokenizer.from_pretrained(M / "tokenizer")
enc = AutoModel.from_pretrained(M / "text_encoder", dtype=torch.bfloat16).to(dev)
keep["ids"], keep["text"] = encode(enc, tok); del enc; gc.collect(); torch.cuda.empty_cache()
g = torch.Generator("cpu").manual_seed(42)
x = torch.randn((1, 16, size // 8, size // 8), generator=g); keep["noise"] = x.clone()
tr = ZImageTransformer2DModel.from_single_file(str(root / "unsloth/Z-Image-Turbo-GGUF" / gguf), config=str(M / "transformer"),
    quantization_config=GGUFQuantizationConfig(compute_dtype=work) if "BF16" not in gguf else None, torch_dtype=work)
tr = tr.to(dev)
sch = FlowMatchEulerDiscreteScheduler.from_pretrained(M / "scheduler")
n = 8; sch.set_timesteps(sigmas=torch.linspace(1.0, 1 / n, n).tolist(), device=dev); keep["sigmas"] = sch.sigmas.float().cpu()
x = x.to(dev); emb = [keep["text"].to(dev, work)]
t0 = time.time()
with torch.no_grad():
    for i, t in enumerate(sch.timesteps):
        tt = ((1000 - t.expand(1)) / 1000)
        v = -tr([x[0].to(work).unsqueeze(1)], tt, emb, return_dict=False)[0][0].float().squeeze(1).unsqueeze(0)
        keep[f"velocity{i}"] = v.cpu(); x = sch.step(v, t, x, return_dict=False)[0]
torch.cuda.synchronize(); print("steps", time.time() - t0, "peak GiB", torch.cuda.max_memory_allocated() / 2**30)
keep["latent"] = x.cpu(); del tr; gc.collect(); torch.cuda.empty_cache(); torch.cuda.reset_peak_memory_stats()
vae = AutoencoderKL.from_pretrained(M / "vae", torch_dtype=torch.float32).to(dev)
with torch.no_grad():
    im = vae.decode(x / vae.config.scaling_factor + vae.config.shift_factor, return_dict=False)[0]
print("vae peak GiB", torch.cuda.max_memory_allocated() / 2**30)
keep["image"] = im.float().cpu(); name = f"zimage-{gguf.split('-')[-1][:-5]}-{size}{'-f32' if work == torch.float32 else ''}"
save_file({k: v.contiguous() for k, v in keep.items()}, str(out / f"{name}.safetensors"))
from PIL import Image
Image.fromarray(((im[0].clamp(-1, 1) + 1) * 127.5).round().byte().permute(1, 2, 0).cpu().numpy()).save(out / f"{name}.png")
print("saved", name)
