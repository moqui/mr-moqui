# This software is in the public domain under CC0 1.0 Universal plus a
# Grant of Patent License.
#
# To the extent possible under law, the author(s) have dedicated all
# copyright and related and neighboring rights to this software to the
# public domain worldwide. This software is distributed without any
# warranty.
#
# You should have received a copy of the CC0 Public Domain Dedication
# along with this software (see the LICENSE.md file). If not, see
# <http://creativecommons.org/publicdomain/zero/1.0/>.

"""Records what diffusers computes with FastWan2.2-TI2V-5B, for tests/video_spike.rs (plans/Image-Generation.md, phase 6).

    python -I fastwan.py <FastWan2.2-TI2V-5B-FullAttn-Diffusers> <out.safetensors> [width height frames]

On the CPU, the text encoder in bf16, the transformer and the decoder in f32: about 25 GB of RAM. The three steps are
FastVideo's DMD sampling: each step's clean video from the velocity, then noise again for the next step's time.
"""

import gc
import sys

import torch
from diffusers import AutoencoderKLWan, WanTransformer3DModel
from safetensors.torch import save_file
from transformers import AutoTokenizer, UMT5EncoderModel

PROMPT = "A red fox trots through fresh snow at the edge of a pine forest, morning light, the camera follows from the side"
TIMES = [1000, 757, 522]

model, out = sys.argv[1:3]
width, height, frames = (int(x) for x in sys.argv[3:6]) if len(sys.argv) > 3 else (480, 256, 17)
kept = {}
with torch.no_grad():
    tok = AutoTokenizer.from_pretrained(model, subfolder="tokenizer")
    ids = tok(PROMPT, return_tensors="pt").input_ids
    kept["ids"] = ids[0].to(torch.int64)
    encoder = UMT5EncoderModel.from_pretrained(model, subfolder="text_encoder", torch_dtype=torch.bfloat16)
    state = encoder(ids).last_hidden_state[0].float()
    del encoder
    gc.collect()
    kept["text"] = state
    text = torch.zeros(1, 512, state.shape[1])
    text[0, : state.shape[0]] = state

    transformer = WanTransformer3DModel.from_pretrained(model, subfolder="transformer", torch_dtype=torch.float32)
    shape = (1, 48, (frames - 1) // 4 + 1, height // 16, width // 16)
    noise = torch.Generator().manual_seed(42)
    x = torch.randn(shape, generator=noise)
    for i, t in enumerate(TIMES):
        kept[f"noise{i}"] = (x if i == 0 else fresh)[0].transpose(0, 1).contiguous()
        velocity = transformer(x, torch.tensor([float(t)]), text, return_dict=False)[0]
        kept[f"velocity{i}"] = velocity[0].transpose(0, 1).contiguous()
        clean = x - t / 1000 * velocity
        if i + 1 < len(TIMES):
            fresh = torch.randn(shape, generator=noise)
            s = TIMES[i + 1] / 1000
            x = (1 - s) * clean + s * fresh
    del transformer
    gc.collect()
    kept["latent"] = clean[0].transpose(0, 1).contiguous()

    vae = AutoencoderKLWan.from_pretrained(model, subfolder="vae", torch_dtype=torch.float32)
    c = vae.config
    mean, std = (torch.tensor(v).view(1, -1, 1, 1, 1) for v in (c.latents_mean, c.latents_std))
    video = vae.decode(clean * std + mean, return_dict=False)[0]
    kept["video"] = video[0].transpose(0, 1).contiguous()
save_file(kept, out)
for name, x in kept.items():
    print(name, tuple(x.shape), f"{x.float().mean():.4f} {x.float().std():.4f}")
