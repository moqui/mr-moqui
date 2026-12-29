# Reference tensors of FLUX.2 klein 4B from diffusers, for the opt-in tests/image_models.rs (plans/archive/Image-Generation.md).
# Run: python -I flux2_klein.py <models dir> <out dir> <gguf name> <size>, in a venv of torch, diffusers, gguf.
# CC0 1.0 Universal (see LICENSE.md).
#
# Saves the prompt's state, the noise, each step's velocity, the final latent and the image, then the same for an edit of
# that image ("edit." before each name), computed in f32, as safetensors and PNG.
import sys, torch, gc
from pathlib import Path
from safetensors.torch import save_file
from diffusers import Flux2Transformer2DModel, AutoencoderKLFlux2, FlowMatchEulerDiscreteScheduler, GGUFQuantizationConfig
from diffusers.pipelines.flux2.pipeline_flux2_klein import Flux2KleinPipeline as P, compute_empirical_mu
from transformers import AutoTokenizer, Qwen3ForCausalLM
from PIL import Image
root, out, gguf, size = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3], int(sys.argv[4])
M = root / "black-forest-labs/FLUX.2-klein-4B"
PROMPT = "A red fox reading a newspaper at a small cafe table in the rain, a sign behind it says \"OPEN LATE\", film photograph"
EDIT = "Make it a sunny day and change the sign to say \"OPEN EARLY\""
dev, f32, keep = "cuda:0", torch.float32, {}
torch.set_grad_enabled(False)
tok = AutoTokenizer.from_pretrained(M / "tokenizer")
# the encoder is Qwen3-4B as Z-Image has it: klein's own copy is not downloaded
enc = Qwen3ForCausalLM.from_pretrained(root / "Tongyi-MAI/Z-Image-Turbo/text_encoder", dtype=torch.bfloat16).to(dev)
text = {p: P._get_qwen3_prompt_embeds(enc, tok, q, dtype=f32) for p, q in (("", PROMPT), ("edit.", EDIT))}
del enc; gc.collect(); torch.cuda.empty_cache()
tr = Flux2Transformer2DModel.from_single_file(str(root / "unsloth/FLUX.2-klein-4B-GGUF" / gguf), config=str(M / "transformer"),
    quantization_config=GGUFQuantizationConfig(compute_dtype=f32), torch_dtype=f32).to(dev)
vae = AutoencoderKLFlux2.from_pretrained(M / "vae", torch_dtype=f32).to(dev)
mean = vae.bn.running_mean.view(1, -1, 1, 1).to(dev, f32)
std = torch.sqrt(vae.bn.running_var.view(1, -1, 1, 1).to(dev, f32) + vae.config.batch_norm_eps)
sch = FlowMatchEulerDiscreteScheduler.from_pretrained(M / "scheduler")
n, side = 4, size // 16
noise = torch.randn((1, 128, side, side), generator=torch.Generator("cpu").manual_seed(42)); keep["noise"] = noise
def make(prefix, reference):
    emb = text[prefix]; keep[prefix + "text"] = emb[0]
    x, ids = P._pack_latents(noise.to(dev)), P._prepare_latent_ids(noise).to(dev)
    all_ids, extra = ids, None
    if reference is not None:
        z = P._patchify_latents(vae.encode(reference).latent_dist.mode()); z = (z - mean) / std
        keep[prefix + "reference"] = z
        extra, all_ids = P._pack_latents(z), torch.cat([ids, P._prepare_image_ids([z]).to(dev)], 1)
    sch.set_timesteps(sigmas=torch.linspace(1.0, 1 / n, n).tolist(), mu=compute_empirical_mu(x.shape[1], n), device=dev)
    keep["sigmas"] = sch.sigmas.float()
    for i, t in enumerate(sch.timesteps):
        y = x if extra is None else torch.cat([x, extra], 1)
        v = tr(hidden_states=y, timestep=t.expand(1) / 1000, guidance=None, encoder_hidden_states=emb,
               txt_ids=P._prepare_text_ids(emb).to(dev), img_ids=all_ids, return_dict=False)[0][:, : x.shape[1]].float()
        keep[f"{prefix}velocity{i}"] = v.permute(0, 2, 1).reshape(1, 128, side, side)
        x = sch.step(v, t, x, return_dict=False)[0]
    keep[prefix + "latent"] = x.permute(0, 2, 1).reshape(1, 128, side, side)
    im = vae.decode(P._unpatchify_latents(keep[prefix + "latent"] * std + mean), return_dict=False)[0]
    keep[prefix + "image"] = im
    Image.fromarray(((im[0].clamp(-1, 1) + 1) * 127.5).round().byte().permute(1, 2, 0).cpu().numpy()).save(out / f"{name}{prefix and '-edit'}.png")
    return im.clamp(-1, 1)
name = f"klein-{gguf.split('-')[-1][:-5]}-{size}"
make("edit.", make("", None))
save_file({k: v.contiguous().cpu() for k, v in keep.items()}, str(out / f"{name}.safetensors"))
print("saved", name, "peak GiB", torch.cuda.max_memory_allocated() / 2**30)
