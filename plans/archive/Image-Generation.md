# Local image generation, and a video spike

> Archived 2026-12-25: built, with editing and video as jobs. Video from a first image, pages for people who are not
> administrators and Vulkan's group norm are in [ML-Helper-Initial](../ML-Helper-Initial.md#after-010); the guide is
> [Built-In-Models](../../docs/ai/Built-In-Models.md).

Status 2026-12-23: images and video are built. The built-in engine did embedding, reranking, speech and chat; this adds
images and short videos, on one 8 to 16 GB GPU of a mid-range desktop or laptop.

**The user's decisions, 2026-12-22**
- Images: Z-Image-Turbo first, then FLUX.2 klein 4B.
- Video: a measured spike, then decide. Decided 2026-12-23: build it now.
- The first version reaches users through a service and script API, an Assist tool, the gateway, and a screen.

**In 0.1.0**, both (the user, 2026-12-23).

## 1. What candle has

At our fork's a907b157 (2026-12-22):

| | Has | Lacks |
| --- | --- | --- |
| Image models | Stable Diffusion 1.5 to 3.5, FLUX.1, Würstchen, Z-Image | FLUX.2, Qwen-Image |
| Video models | none, and no upstream PR found | Wan and all others |
| Operations | conv2d, group norm, nearest and bilinear upsampling on every backend; T5 | conv3d on any backend (upstream #3537 and #3806 are CPU only) |

candle-transformers is not linked: its models are references for our `ec.ml` scripts.

## 2. Models

Checked on Hugging Face, 2026-12-22.

| Model | Licence | Size | Notes |
| --- | --- | --- | --- |
| **Z-Image-Turbo** (Alibaba Tongyi) | Apache-2.0 | 6B: Q8_0 7.2 GB, Q4_K_M 3.9 GB | 8 steps, text to image |
| **FLUX.2 klein 4B** | Apache-2.0 | 4B: Q8_0 4.3 GB, Q4_K_M 2.6 GB | 4 steps, generates and edits |
| **FastWan2.2-TI2V-5B** (spike) | Apache-2.0 | 5B: Q8_0 5.4 GB; UMT5 encoder 3.7 to 6 GB | 3 steps, trained at 1280x704, 121 frames |
| Qwen-Image-2.1 and Turbo | research or evaluation only | 7B, plus Qwen3-VL-8B | the newest Qwen image model; not offered |
| Wan 2.5 to 3.0 | hosted only | | Wan 2.2 is the last general-purpose open Wan |

Both image models take stock Qwen3-4B as their text encoder. Of Z-Image's three encoder shards two are byte-identical to
Qwen's, and in the third the two tensors sampled match; all 19 tensors sampled of klein's match. The rest were not
compared. The catalog's `qwen3-4b-q4_k_m` file therefore serves as the encoder, and the store shares it by its hash.

If these disappoint: MOSS-Image-SFT (Apache-2.0, 5B, 50 steps, a much larger encoder) for images; SANA-Video 2.0 5B
(Apache-2.0, its encoder and VAE under other terms) and Kandinsky 6.0 Lite (MIT, 3B) for video.

unsloth's GGUFs of Z-Image use its own mix. `Q8_0` leaves the four refiner blocks at bf16. `Q4_K_M` is smaller than its
`Q4_K_S` because it quantizes those too: 107 tensors at Q4_K, 71 at Q5_K, 15 at Q8_0, 10 at Q6_K.

## 3. Phases

1. **Bounded memory.** CUDA's conv2d laid out all of an input's im2col columns at once (by calculation 9 GiB in f32 for
   256 channels of 1024x1024), and attention held all of its scores (over 2 GiB for a 1024x1024 image). Both now go in
   blocks (`IM2COL_MAX_BYTES` in the fork's CUDA backend, `SCORES_BYTES` in `crates/moqui-ml/src/ops/attention.rs`), and
   the decoder can go in tiles (`lib/autoencoder_kl.js`).
2. **Z-Image-Turbo as a model script**, `ml/z_image.js`, with `lib/diffusion.js` and `lib/autoencoder_kl.js`;
   `lib/transformer.js` gives the states between its layers (`hidden_layers`).
3. **An `image` mode** through the catalog, the helper protocol, the worker and the server's engine.
4. **Where people use it**: `generate#Image` and `ec.llm.generateImage`, an Assist tool, `POST /v1/images/generations`
   on the gateway and the standalone helper, and a try-it screen beside Built-in models. A permission of its own, usage
   per image, and the file marked as made by AI with its model and seed. There is no content filter in this version.
5. **FLUX.2 klein 4B**, `ml/flux2_klein.js`, and editing with reference images: `ec.ml.read_image`, the decoder's other
   half in `lib/autoencoder_kl.js`, the images in the helper protocol, `/v1/images/edits`, and an image input on the
   service, the script API, the Assist tool and the page.
6. **The video spike**, opt-in test code only, ending in a report: UMT5 on the CPU, Wan's transformer with 3 steps, and
   its decoder. conv3d is not needed: a causal 3D convolution of temporal stride 1 is a conv2d with the neighbouring
   frames stacked as channels.

## 4. Verification

- Each stage agrees with diffusers' tensors (`crates/moqui-ml/testdata/gen/z_image.py`,
  `testdata/gen/flux2_klein.py`, `crates/moqui-ml/tests/image_models.rs`, opt-in) on CUDA and Vulkan, from the reference's own noise: our seeded `randn` is
  not PyTorch's.
- The yardstick for time and memory is stable-diffusion.cpp on the same files: within 1.3 times its time at 1024x1024 on
  one 16 GB card, and again within 8 GB.
- Speech keeps up during an image, an idle chat model comes back after it, and a cancel frees the GPU.

## 5. Results

Measured 2026-12-22 on the development machine (an RTX 5070 Ti and an RTX 5060 Ti, 16 GB each), 1024 by 1024, 8 steps, the
second image of a process. stable-diffusion.cpp is addada676a2a, the same files, all of it on the GPU.

| | stable-diffusion.cpp | Ours | Peak, theirs and ours |
| --- | --- | --- | --- |
| CUDA, 5070 Ti, Q4_K_M | 4.9 s | 6.7 s (encoder on the CPU) | 9.8 and 8.3 GB; tiled 5.5 GB, 7.3 s |
| CUDA, 5070 Ti, Q8_0 | 4.7 s | 6.4 s; 6.6 s with the encoder on the CPU | 13.0 and 13.5 GB; 11.6 GB |
| Vulkan, 5060 Ti, Q4_K_M | 11.7 s | 17.2 s (encoder on the CPU) | 9.1 and 15.2 GB; tiled 9.7 GB, 18.7 s |

- **The gap** is 1.35 to 1.4 times on CUDA and 1.5 on Vulkan, over the 1.3 aimed at. The steps are what is left of it (0.75 s
  a step against about 0.55); decoding is near (0.49 s against 0.40). A block's matrix products run at about 70% of the
  tensor cores' most, so what is left is in the attention (4 ms of a block's 20) and the f32 operations between them.
- **8 GB.** With all but 7.9 GB of each card taken, Q4_K_M with the encoder on the CPU and tiles of 512 makes the image at the
  same speed on CUDA and Vulkan. Vulkan's higher peak is freed memory it keeps until an allocation fails.
- **Larger images** on CUDA: 1536 by 1536 in 18 s (Q4_K_M, 7.2 GB), 2048 by 2048 in 40 s (Q8_0, 12.6 GB).
- **Sharing one card of 16 GB**: Q8_0 decoded in tiles of 512, the 0.6B text to speech and the 4B chat model fit together
  (13.8 GB). Speech beside an image starts in 0.3 s on CUDA and 0.9 s on Vulkan and stalls no more than alone; the image
  takes as much longer. A chat reply beside an image comes at about a token a step until the image is done: letting an
  image wait for chat too would stop images on a busy server, so it is left so.
- **Every surface** made a real image: the page (with its steps, Cancel and a second image), the gateway with a gateway key,
  the standalone helper by `curl` on both cards, and Assist with the 4B chat model on the same card. The 4B model had to be
  told to look for the tool.
- **Looked at** beside stable-diffusion.cpp's, the same prompt, Q8_0 and Q4_K_M: as sharp, the lettering right, no seams
  between tiles.

Agreement with diffusers 0.43 at 512 by 512, by the relative difference (the norm of it over the reference's norm):

| | Bound | CPU | CUDA | Vulkan |
| --- | --- | --- | --- | --- |
| The first step of a four-layer cut in f32 | 1e-4 | 9e-7 | 1.6e-5 | 1.6e-5 |
| The decoder in f32 | cosine 0.9999 | | 1.8e-4 | 1.8e-4 |
| The decoder in f16 (the default on a GPU) | one level of 255 | | 3.9e-4 | 3.8e-4 |

The whole Q8_0 model's first step has a cosine of 0.9993 to diffusers' own in f32, where diffusers' in bf16 has 0.998: the
rounding of the weights' products, not the script. The encoder at Q4_K_M gives a prompt's state with a cosine of 0.9989 to the
full one's.

### FLUX.2 klein

The same day and machine, 1024 by 1024, 4 steps, as the catalog has them, through the standalone helper:

| | A new image | One image changed | Four, at 1536 by 1536 |
| --- | --- | --- | --- |
| Q4_K_M, CUDA, 5070 Ti | 5.2 s, 5.0 GB | 8.0 s, 5.6 GB | 27 s, 9.1 GB (the entry allows two: 17 s, 7.0 GB) |
| Q8_0, CUDA, 5070 Ti | 3.0 s, 10.7 GB | 5.8 s, 11.2 GB | 25 s, 13.1 GB |
| Q4_K_M, Vulkan, 5060 Ti | 9.9 s | 17 s | |
| Q8_0, Vulkan, 5060 Ti | 7.2 s | 14 s | 67 s |

- **Against stable-diffusion.cpp**, Q4_K_M with everything on the GPU and the image decoded whole, without the helper around it:
  2.8 s on CUDA to its 1.9 (steps 2.2 to 1.5, decoding 0.5 to 0.6), and 7.1 s on Vulkan to its 3.8 (steps 5.4 to 3.1,
  decoding 1.6 to 0.7). That is 1.5 and 1.9 times its time, over the 1.3 aimed at; the steps are most of it.
- **8 GB**: with 7.9 GB free on each card Q4_K_M makes and changes images up to 1536 by 1536 with two given.
- **Agreement with diffusers**, Q8_0 at 512 by 512, the cosine of the first step: 0.99985 on CUDA and 0.99998 on Vulkan;
  changing an image 0.99982 and 0.99997, and the image it ends with 0.99997 and 0.99999.
- **Beside Z-Image** on six prompts, two seeds each (klein Q8_0, Z-Image Q4_K_M): klein misspelled a sign's words in both and
  drew three apples for five in both; Z-Image wrote the sign right in both and drew five once. So Z-Image is recommended for
  new images and klein for changes and speed ([Which model](../../docs/ai/Built-In-Models.md#making-images)).

A server with one feature had either Z-Image's new images or klein's changes, hence `image-edit` ([below](#the-edits-own-model)).

### The video spike

FastWan2.2-TI2V-5B at Q8_0 (the spike's script and test are in commit a03d4af67, the whole decoder with them;
what came of them is `ml/wan_video.js` and `crates/moqui-ml/tests/video_model.rs`), its UMT5 encoder at Q4_K_M on the CPU, 3 steps, 24 frames a second, 2026-12-22 and 23, one run each with no memory limit
on the session. Seconds, with the models already on disk's cache:

| | 832x480, 81 frames (3.4 s) | 1280x704, 121 frames (5 s) |
| --- | --- | --- |
| The prompt, on the CPU | 2 | 2 |
| Steps, CUDA, RTX 5070 Ti | 4.9 | 24 |
| Steps, Vulkan, RTX 5060 Ti | 10.9 | 59 |
| The tiny decoder (`taew2_2`), CUDA and Vulkan | 0.4 to 1.0, 0.7 | 1.3, 2.2 |
| The whole decoder, CUDA and Vulkan | 17, 52 | about 50 by five latent frames of 31; not run |
| The file, WebM (VP9), by the media helper | 1.9 | 2.8 to 5.2 |
| GPU memory at most, tiny decoder, CUDA and Vulkan | 7.1 and 8.4 GB | 9.2 and 11.6 GB |
| GPU memory at most, the whole decoder alone, CUDA | 7.4 GB | 11.8 GB |

Loading takes 3 to 7 s more. The encoder stays in RAM (3.7 GB).

- **The port agrees with diffusers** at 480x256, 17 frames: the whole decoder to 4e-7 in f32 and 6e-4 in f16; the first step's
  cosine is 0.9994 on CUDA and 0.9999 on Vulkan. The later steps, each from the reference's own input, have 0.95 and 0.97:
  diffusers' own weights rounded to 8 bits give 0.958 and 0.988 there, so it is the model that is sensitive to rounding.
- **conv3d is not needed**, as expected: one conv2d over three frames as channels gives the reference's result.
- **The tiny decoder is the one to use**: 33 dB to the whole one's frames and hard to tell from them by eye, in a fraction of
  the time and memory.
- **MJPEG in an AVI goes through the media helper as it is**: `transcode` with `web-video` made each clip a WebM of 1 to 4 MB.
- **Looked at**, five clips: a fox in snow, hands pouring milk and a forklift in a warehouse are steady and follow the
  prompt, in strong colours and smooth texture. A kettle asked to turn on the spot tilted and changed its shape, and a worker
  who walks fast smears. Good for a mood or a background, not for showing a real product.
- **6 bits for 8 GB**: `fastwan2.2-5b-q6_k` makes 832x480, 81 frames in 9.0 s on CUDA and 19 s on Vulkan, with 6.0 and 7.2 GB at
  most.
- **Not tried**: a video from a first image, which the model was made for too; sound, which it has none of; 4 bit weights, for
  room on 8 GB; stable-diffusion.cpp's time, whose loader does not take this file of the decoder.

**Decided, 2026-12-23** (the user): build it now, for 0.1.0, from the tools there are; and a model of its own for changing
images.

### The edit's own model

`image-edit` is a feature beside `image`: a request with images to change goes to its model, and to `image`'s where nothing is
bound to it. So Z-Image can make images and klein change them. The two are models of their own in the engine's memory, each
loaded when it is asked for.

### Video

A job kept in a row, made as a call recording's export is (`moqui-host/src/media/drain.rs`, `CallRecordings.js`):

1. `request#Video` checks the permission (`VideoGenerate`), the quotas, the model bound to `video` and the media helper, and
   keeps an `LlmVideo` row. The drain, woken after the commit, claims one at a time; the users take turns. A server that
   cannot make it puts it back.
2. The engine's mode `video` streams steps and then frames, a latent frame's at a time, over protocol 1.6 (unreleased, so
   no new version). The server writes each as a JPEG into an AVI in the job's directory. The frames that wait for
   that are in its memory, at most the clip (327 MB for 5 seconds of 1280x704).
3. `transcode#Media` makes it a WebM (VP9) beside it, with a tag that a model made it, and `upload#Resource` puts that into the
   user's own Files under "Videos": the quota, the versions, the search index and the recent files are its work.
   The media helper's protocol 2 has `tags` for that; an older helper makes no video.
4. The row has the progress; cancel ends the model at its next step. A notification says when it is done, or why not. A row
   with no progress for 15 minutes is one whose server stopped: it is begun once more, then marked failed.

Asked for from the services, a page beside Images, and Assist's `make_video`, which starts the job and does not wait; as
it leaves a file in Files it is a write, asked about as other writes are. The page is an administrator's, as all of LLM and Agents: a
page for others is open, and so is a cancel from Assist. The built-in
engine only: no endpoint and no gateway route in this version. Sizes 832x480 and 1280x704, either way up, 1 to 5 seconds. No
first image, no sound. Usage is the tokens the transformer works on, one for each 32 by 32 pixels of four frames.

## 6. Found on the way

- The time of the fork's CUDA conv2d was in laying out its columns, by the number of memory requests and not of bytes: a
  warp must write whole lines. With that a convolution in f16 went from 47 to 14 ms. Neither fewer divisions nor reading
  neighbours helped by itself.
- A group norm of seven operations took 16 ms for 128 channels of 1024 by 1024; in three launches (`candle_nn::fused::group_norm`)
  it takes 2.7, and the decoder holds 2 GB less. Vulkan has no such kernel yet (28 ms).
- Attention of every key on CUDA's tensor cores (`candle_nn::fused::sdpa_half`, `half: true` in `ec.ml.F`) takes 4 ms for 4160
  tokens of 30 heads. A caller must know that its keys, values and queries stay under f16's most.
- The MLP's gated values pass f16's most, so its last layer takes them divided by 128 (`ROOM` in `z_image.js`).
- Two requests in a row were refused for memory: the second came while the model was given its fresh state, so a second
  copy was tried. One loaded image model now serves its callers in turn.
- A model's `gpu_working_mb` above its `working_memory_mb` is cut to that without a word: the first Q8_0 entry was admitted
  beside speech and chat, and its decoder ran out of memory. A test holds the catalog to it.
- The decoder in f16 gave no numbers at all until its one attention ran in f32: its scores pass f16's most.
- The fork's CUDA `conv1d` copied a non-contiguous kernel and then multiplied by the original, so its result was wrong;
  its own test failed. Fixed with the conv2d change.
- candle's Z-Image masks the padding of the prompt; diffusers fills it with a learned token that takes part in the
  attention, with no mask for one image. The script follows diffusers.
- A script's tensors count toward its session's memory by their whole storage, each view again. klein's blocks take queries, keys,
  values and the MLP's halves as views of one wide output, so an edit passed the limit at half of what it held. Its layers now
  take the tokens in pieces, and each part gets a storage of its own.
