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

"""The reference of tests/live.rs: AmphionLive over a recording with the makers' own frame loop, heads and prompt layout
(AmphionTeam/AmphionLive at d6449ca0e, its model_serving directory), and transformers' encoder in the place of NeMo's.

    python -I -B amphionlive.py <model_serving> <model directory> <16 kHz mono 16-bit wav> <out.json> [bfloat16]

The model directory is the release's, with nvidia/nemotron-3.5-asr-streaming-0.6b in `encoder`. Everything runs at f32, the
language model over the GPUs there are, or at bf16 when asked (the 9B, whose 36 GB at f32 two cards of 16 GB do not hold). Set USE_HUB_KERNELS=NO, or transformers fetches compiled kernels and runs them. Speech is found by loudness, as the script does with no voice detector, and a
reply counts as heard when it is written.
"""
import json
import sys
import types
import wave
from pathlib import Path

import numpy as np
import torch

serving, model_dir, wav_file, out_file = map(Path, sys.argv[1:5])
DTYPE = getattr(torch, sys.argv[5]) if len(sys.argv) > 5 else torch.float32
sys.path.insert(0, str(serving))

from amphionlive1 import engine as eng  # noqa: E402
from amphionlive1 import model as dx  # noqa: E402
from amphionlive1.checkpoint import read_hf_heads  # noqa: E402
from amphionlive1.layout import MimoSessionLayout, load_contract  # noqa: E402
from safetensors.torch import load_file  # noqa: E402
from transformers import AutoFeatureExtractor, AutoModelForCausalLM, AutoTokenizer, Nemotron3_5AsrForRNNT  # noqa: E402

FRAME, PRIME, LAG = 1280, 76, 1
INSTRUCTIONS = 'You are a helpful voice assistant. You talk with the user by voice and answer their questions directly.'


class Quiet:
    """In the place of the voice detector, which nothing here asks."""

    def push(self, _pcm):
        return []


class Heard:
    """In the place of the talker: a reply is over when its text is, or when it is stopped."""

    def __init__(self):
        self.items = []

    def send(self, message):
        if message[0] in ('finished', 'yield'):
            self.items.append(('done', message[1], 'eos' if message[0] == 'finished' else 'yield'))

    def poll(self):
        items, self.items = self.items, []
        return items


@torch.no_grad()
def encode(pcm):
    """The rows a stream gives: of the sound after the silence before it, whole at once."""
    device = 'cuda:0'
    enc = Nemotron3_5AsrForRNNT.from_pretrained(model_dir / 'encoder', dtype=torch.float32).encoder.to(device).eval()
    sound = np.concatenate([np.zeros((PRIME + LAG) * FRAME, np.float32), pcm, np.zeros(4 * FRAME, np.float32)])
    fe = AutoFeatureExtractor.from_pretrained(model_dir / 'encoder')
    feats = fe(sound, sampling_rate=16000, return_tensors='pt', return_attention_mask=False)['input_features']
    # The last chunk's sound is not all there: drop it, as a stream has not made it.
    rows = enc(feats.to(device), num_lookahead_tokens=1).last_hidden_state[0].float().cpu()
    ready = (len(pcm) + LAG * FRAME - 256) // FRAME
    return rows[PRIME:PRIME + ready // 2 * 2]


def main():
    with wave.open(str(wav_file)) as w:
        assert w.getframerate() == 16000 and w.getnchannels() == 1 and w.getsampwidth() == 2
        pcm = np.frombuffer(w.readframes(w.getnframes()), np.int16).astype(np.float32) / 32768
    rows = encode(pcm)
    torch.cuda.empty_cache()

    tokenizer = AutoTokenizer.from_pretrained(model_dir)
    lm = AutoModelForCausalLM.from_pretrained(model_dir, dtype=DTYPE, device_map='auto').eval()
    # What the heads, at f32, take and give: the language model's layers alone are at another dtype.
    lm.get_input_embeddings().float()
    lm.lm_head.float()
    device = lm.get_input_embeddings().weight.device

    def bring(_module, _args, out):
        out.last_hidden_state = out.last_hidden_state.to(device).float()
        return out

    def take(_module, args, kwargs):
        kwargs['inputs_embeds'] = kwargs['inputs_embeds'].to(DTYPE)
        return args, kwargs

    # The last layers are on another GPU than the heads.
    lm.model.register_forward_hook(bring)
    lm.model.register_forward_pre_hook(take, with_kwargs=True)
    heads = read_hf_heads(model_dir / 'heads.safetensors')
    projector = dx.AudioProjector(1024, lm.config.hidden_size)
    projector.load_state_dict(load_file(model_dir / 'audio_proj.safetensors'))
    projector.to(device).eval()

    class Thinker(torch.nn.Module):
        """What the makers' model asks of its thinker."""

        def __init__(self):
            super().__init__()
            self.lm, self.audio_proj, self.encoder = lm, projector, types.SimpleNamespace(dim=1024)

        def _causal(self):
            return self.lm

    model = dx.AmphionLiveDuplex(Thinker(), None, tokenizer, fusion_window=dx.checkpoint_fusion_window(heads),
                                 yield_audio_config=heads['yield_audio_config'],
                                 yield_audio_banded=dx.audio_yield_is_banded(heads))
    for name in ('fusion', 'control_embedding', 'control_head', 'audio_yield_head'):
        part = getattr(model, name)
        part.load_state_dict(heads[name])
        part.to(device).float()
    model.eval()
    model.call_after_reply = True

    contract = load_contract(serving / 'config/frontend_contract_v5_1.json')
    layout = MimoSessionLayout(tokenizer, contract, prompt_profile='training')
    tools = [t for t in layout.frontend_tools if t['function']['name'] == 'delegate']
    instructions = contract['system_prompt']
    eng.SpeechBlocks = Quiet
    session = eng.LiveDuplexSession(
        model, layout, mode='delegation', talker=Heard(), offline=True, header_tail=layout.header_ids[1:],
        decision_with_word=True, speech_delay=1, yield_threshold=0.005, yield_window=3, min_user_speech_frames=3,
        yield_speech_grace_frames=3, start_pad_bias=-1.5, bias_window=(10, 38), force_reply_after=1.6,
        system_ids=layout.render_system_ids(instructions, tools))
    del session.block_prob
    session.trace = []
    whole = len(pcm) // FRAME * FRAME
    session.block_rms = np.sqrt((pcm[:whole].reshape(-1, FRAME) ** 2).mean(1)).tolist()

    # How far the token chosen was from the next one, the least of a step's choices: below a few tenths another device's
    # rounding may choose the other.
    gaps, logits_of = [], session._reply_logits

    def reply_logits(hidden):
        logits = logits_of(hidden)
        best = logits.float().flatten().topk(2).values
        gaps[-1] = min(gaps[-1], float(best[0] - best[1]))
        return logits

    session._reply_logits = reply_logits
    events = []
    with torch.no_grad():
        for row in rows:
            gaps.append(100.0)
            events += session._step(row)
    steps = [{'step': t['f'], 'token': t['tok'], 'p': t['p_yield'], 'closed': t['closed'], 'forced': t['forced'],
              'gap': round(gap, 3)} for t, gap in zip(session.trace, gaps)]
    out_file.write_text(json.dumps({'instructions': instructions, 'tools': tools, 'steps': steps, 'events': events}, ensure_ascii=False, indent=1))
    print(len(session.system_ids), 'tokens of instructions;', len(steps), 'steps')
    for e in events:
        print(e)


main()
