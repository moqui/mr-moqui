# ML helper and local models for 0.1.0

What the built-in engine, its helpers and the local models have in 0.1.0, what comes after, and where work resumes. It
replaces the ten plans listed [at the end](#the-archived-plans), archived 2026-12-25. The guides are
[Built-In-Models](../docs/ai/Built-In-Models.md) and [Ml-Helper](../docs/interfaces/Ml-Helper.md).

## Decisions (the user, 2026-12-25)

- In: faster i-quant experts on the CPU, a draft count that follows acceptance, the local helper in a container.
- Larger Qwen4 files (UD-Q6_K_XL, Q8_0) are planned and deferred: the user tests them later on a machine with 48 GB
  of GPU memory.
- NemoChonk ships as a preview with the MXFP4 and Q3_K files. IQ1_M goes: it passed 1 of 25 Assist tasks.
- One bounded round of GPU speed work on two gaps, then the fork takes only correctness and memory fixes until 0.1.0.
- Assist's evaluation checks are corrected and screens described in the search results before the local models are
  measured again.

## In 0.1.0

| Work | State |
|---|---|
| A setting for how long a call may take, on every kind of helper | done: a 125,658-token prompt to Glimmer IQ3_XXS on a standalone Vulkan helper took 226 s (2026-12-25) |
| The CPU's repacked weights counted when a model is admitted | done |
| What the server holds of a helper's answers bounded | done |
| Free memory read on Android and Windows | done; compiled for both, and to be read once on Windows ([Testing-Needed](Testing-Needed.md)) |
| Qwen4 on one Vulkan card with four contexts or 32k: a context that does not fit refused, not out of memory | done: the plan counts every context's caches since; four contexts of 16k and two of 32k ran on the 5070 Ti alone with 10 GB of experts in RAM, and 16 of 256k are refused with the numbers (2026-12-25) |
| The tests recorded as failing on Vulkan fixed or explained | done: two pass now, one is of a CPU's time limit, and the logits differ by 0.0022 where NVIDIA's cooperative matrices multiply f32 at f16 |
| The kernel cache kept where the models' folder cannot be written | done |
| A video canceled from Assist | done |
| Candle: `half_matmul.rs` without slices of unwritten memory; conv2d's kernel widened once | done |
| Candle: Metal's conv2d in blocks (needs the Mac) | open; until then the docs say `vae_tile` 512 |
| NemoChonk without IQ1_M, labelled as a preview | done |
| The i-quants' expert kernels for a CPU prompt, x86 and arm64 | done, IQ1_M's too: Qwen4 IQ3_S's 512-token prompt on the CPU went from 60 to 150 tok/s, and one of 5,251 tokens on one Vulkan card, 5 layers' experts in RAM, from 9.0 to 2.4 s (2026-12-25). The arm64 form is compiled, not run ([Testing-Needed](Testing-Needed.md)) |
| The draft count that follows acceptance | done, on in UD-Q4_K_XL. Tokens a second on two Vulkan cards with no drafts, two always, and up to three as they pay: prose 102, 93, 110; code 103, 143, 144; a list 104, 162, 169; reasoning 103, 140, 141. GSQ-RCO IQ3_S keeps none by default: prose 104 to 101 on two cards, and 94 to 81 on one, where the block moves three layers' experts to RAM. Nano keeps none, as its block takes 1.6 to 1.9 GiB (2026-12-25) |
| One round each: Glimmer IQ3's 512-token prompt and Nano Q3_K's decode, on Vulkan | done (2026-12-25). Nano: the router's scores and the experts' input come to the host in one read, 40.5 to 41.4 tokens a second with the same logits (llama.cpp 42.3). Glimmer: no change, at 1,362 tokens a second. llama.cpp's 1,804 comes from products that add up in FP16, which reached 1,483 here and changed the logits; FP16 inputs shared by gate and up could give 0.5% at most, as converting them takes 16 us a layer. The kernels now take only fixes until 0.1.0 |
| The local helper in a container, from the Built-in page | done: on Docker, an administrator switched the chat models to a container and back twice on the page, and the server's own helper kept the embeddings (2026-12-25). `auto` takes the CPU over this machine's integrated GPU; with the GPU named, the image answered on it. NVIDIA and Podman are in [Testing-Needed](Testing-Needed.md) |
| Assist's checks corrected, screens described in search, new baselines, a chat model guide | done (2026-12-25), 84 runs each: Glimmer IQ3_XXS and INT4 at `low` 0.99, NemoChonk Q3_K at `low` 0.89, Qwen4 IQ3_S with no reasoning 0.75 ([Which chat model](../docs/ai/Built-In-Models.md#which-chat-model)). The Claude models and Qwen4 UD-Q4_K_XL have not been run on the corrected checks |
| Small speech models for a weak CPU: TinyASR, Phonon 31M and Pocket TTS | done (2026-12-30), measured on a fast CPU only: [below](#small-speech-models-for-a-weak-cpu) |
| Live conversation (AmphionLive, then MiniCPM-o 5.5) and video for the models | started 2026-12-30: [below](#live-conversation-and-video) |
| The helper's images published to GitHub's registry, which the seed data names (a release step, the user's) | open |
| A last look at upstream Candle | open |

## After 0.1.0

- **Larger Qwen4 files**, on the 48 GB machine: [the plan](#larger-qwen4-files).
- **NVFP4 and checkpoints read straight from safetensors** (compressed-tensors' and ModelOpt's formats, FP8 with its
  scales, MXFP8): QV4 to QV6 of [Qwen4-Local](archive/Qwen4-Local.md#phases). QV4, a comparison on llama.cpp, comes first
  and decides whether the kernels are written. Glimmer's NVFP4 file goes with it.
- **NemoChonk**: images, CUDA and Metal. **Glimmer**: video.
- **Speed**: drafting under a schema, pinned memory for parked conversations, smaller sparse-attention keys, CUDA graphs,
  FP8 attention past 128k in segments, a group norm kernel on Vulkan (28 ms against CUDA's 2.7), attention with no score
  matrix for a large image, and Metal's prompt attention past 2,048 positions, which runs a token at a time.
- **Images and video**: video from a first image, and pages for people who are not administrators.
- **Helpers**: one set up over SSH without a container, routing by group, placement of models across helpers by itself.
  Hardware detection on Windows beyond cores, SIMD features and memory.
- **Small vision models**: photo search and tags for mr-home (CLIP or SigLIP), OCR, and one for phones
  ([Candle-Upstream](archive/Candle-Upstream.md#later-vision-and-image-generation)).
- **Upstream Candle** is watched, not followed: the lazy backend and `wax`, CUDA loaded at run time, older NVIDIA cards on
  request ([Candle-Upstream](archive/Candle-Upstream.md#backends-and-direction-watch)). The fork's own workflow is unchanged:
  tested commits are pushed to `moqui/candle` and pinned in all four manifests.

Security findings of the engine and its helpers are kept with the others, in [Security-Review2](Security-Review2.md); the
attack surface is in [Attack-Surface-AI](../docs/security/Attack-Surface-AI.md).

### Small speech models for a weak CPU

The user, 2026-12-30: add TinyASR on its own Rust runtime, and Phonon 31M and Pocket TTS with the `ptts` crate, for systems
with no GPU and a CPU much weaker than ours. The guide is
[Built-In-Models](../docs/ai/Built-In-Models.md#small-speech-models), with the speeds and memory.

| Work | State |
|---|---|
| `tinyasr-en-es-it-pt`: recordings and live, with words' times and the language told from the speech | done |
| `phonon-31m-en`, twelve voices | done |
| `pocket-tts-en`, `-fr`, `-de`, `-es`, `-it`, `-pt`, with numbers put in words | done. French and German were checked by hearing numbers back with Qwen3-ASR; the opt-in tests cover the four languages TinyASR hears |
| Each measured on a weak machine (two to four old cores, 4 GB) | open: only the Ryzen 9 9900X held to one and four cores |

Decided while building:

- They are native models with a script each, not ports to candle, which would be slower and add nothing on a CPU.
- They are in a feature of moqui-ml, `small-speech`, which only the helper turns on, so the apps are no larger.
- The weights are held at f32: `q8_0` takes half the memory and up to four times as long on this CPU.
- Left out: Phonon 40M (CC BY-NC); Pocket TTS's voices `cosette` and `jean` (CC BY-NC), `rafael` and `juergen` (no clear
  source); TinyASR's paragraph model, which nothing here needs.

Later:

- TinyASR's other packs (38 and 75 languages), and choosing the pack by the language.
- The Set up page suggesting these where there is no GPU, and one copy of TinyASR shared by its sessions.
- The apps, once their size with the feature is judged; phones have their own speech now.
- A speaking rate, which neither voice model has.
- Qwen3-ASR ran about 12 times slower with the helper held to four cores (`taskset`), more than the cores explain. Cause not
  found; it matters for containers with a CPU limit.

**TinyASR's licence and source.** The project moved from GPL-3.0 to Apache-2.0 on 2026-12-29 (`ded454fb8`). The release on
crates.io is still the GPL one, and the git repository is 1.3 GB with every model, so `crates/moqui-ml/vendor` holds a copy of
the source at `c2e03f264`, from after the change. Back to crates.io at its next release. To know: four commits from the GPL
time are by three outside contributors, and the repository records no consent of theirs to the change. Its owner made the
change and says the code is Apache-2.0; asking upstream would settle it.

### Live conversation and video

Decided by the user, 2026-12-30: first AmphionLive, for sound alone. Then MiniCPM-o 5.5, with sound both ways and
vision. And video for the models: files in Drive and in HOME's Media, and conference calls. The parts are built for
those who have the hardware, and for better models and machines later, so what this machine manages does not decide what
is built.

**How it fits together**

- A **live model** hears while it speaks and decides itself when to talk, stop or stay silent. It replaces the chain of
  voice activity, speech to text, a run and text to speech for the talking only. Assist does the work: the live model
  has one tool, which starts an ordinary run of the person's own. Progress and the answer go back to it as
  text, and it says them. Any chat model, local or not, can be behind it.
- Approvals stay cards on the screen, never by voice, as now.
- One contract for every live model, so that they can be exchanged. In: 16 kHz sound, pictures, text, and what Assist
  answered. Out: 24 or 48 kHz sound, the words said, the words heard, stop playing, a tool call. The model's own step
  (80 ms for AmphionLive, 1 s for MiniCPM-o) stays inside its script.
- Voices are those shipped with a model. Cloning one waits for its own design ([Future-Plans](Future-Plans.md)).

**The models**

| | AmphionLive 1.0 | MiniCPM-o 5.5 |
|---|---|---|
| Takes, gives | sound and text; text, which a voice model reads | sound, pictures and text; text and its own speech |
| Language model | 4B: Qwen3, which `lib/transformer.js` runs. 9B: Qwen3.5, 24 Gated DeltaNet layers and 8 of full attention | Qwen3.5 MoE, 40 layers, 256 experts, 21.2 GB at Q4_K_M |
| New besides | Nemotron's streaming encoder (a FastConformer of 0.6B), a projector, a fusion window of 38 frames, the stop head | a streaming Whisper encoder, SigLIP, a 20-layer speech decoder, a flow-matching vocoder |
| Memory | about 9 GB for either size with a voice, estimated: 9B at 4 bits (the makers' Mac build peaks at 7.1 GB), 4B at 4 bits with 2.4 GB of cache for 20 minutes | the two 16 GB cards, some experts in RAM |
| Tool use, FDB v3 | 38% (4B), 52% (9B), the makers' figures | 60%, the makers' figure |
| Licence | Apache-2.0; its 9B base MIT; the encoder OpenMDW-1.1 | Apache-2.0 |

What was learned from AmphionLive's source (`d6449ca0e`):

- It writes one token for each 80 ms frame, and text only. Any voice can read it (their Mac build uses Kokoro), so the
  first version speaks with Qwen3-TTS, which is here. Their Talker (dots.tts, 2.2B parameters, 48 kHz) reads the words
  as they come and so starts sooner; it is a step of its own.
- A session's cache is full after about 20 minutes at 16,384 slots. Old slots cannot be dropped on the 9B, whose
  DeltaNet state keeps no positions. They start it again with a summary of the talk, off by default, as it is not yet
  good.
- It answered 80 to 88% of speech that was not meant for it. In a call it must hear only those who may direct Assist.

**LC1, measured**

- On the 5070 Ti at bf16, a step takes 21.7 ms of its 80, and one that writes a whole tool call about 500, which the
  sound behind it catches up. On the CPU (Ryzen 9 9900X, f32) it takes more than the sound lasts: a GPU is needed for
  the 4B.
- The same words as the makers' code for the first 224 steps of a 40 s conversation, a reply, an interruption and two
  tool calls in them, up to a choice between two words 0.16 apart. In a second recording 53 steps, up to one 0.19 apart.
  The encoder's rows are within 0.003 of transformers'.
- It heard four spoken questions word for word, and handed them to its tool with a few words of its own.
- Seen in the makers' own run: with a tool that never answers, the 4B asks it again and again, once with a question
  nobody asked. Here a call takes up what was asked, which stops one cause of it. `ask_assist` must also refuse a
  request with no voice since the last one (LC3).
- The tool keeps the name and the description it was trained with, `delegate`; the server maps it to `ask_assist`.

**LC2, measured**

- At 8 bits a step takes 16 ms on the 5070 Ti with CUDA and 21 ms with Vulkan, and it writes the same as at bf16 up to the
  same near ties. It loads in 4 to 9 s. A full conversation peaks at 10.3 GB on the card.
- At 4 bits on the 5060 Ti a step takes 18 ms and it holds 2 GB less, but it called its tool with no words and asked for
  something nobody had said. 8 bits is the default.
- Left as the makers have it, it answered a silence at the start and repeated its calls. The script now lets it do
  neither (`unasked`). The server's own check in `ask_assist` stays for LC3.
- A long text was read in one pass, whose attention took more memory than the session has. It is read 128 tokens at a
  time. A text with no room left for it ends the conversation, so LC3 must cut a long result.
- With no tool it says that it cannot look things up. With one, it called it and said the result it was given.

**LC3, tried**

- In Chrome with recordings as the microphone, the 4B at 8 bits, Pocket TTS and Qwen4 35B behind Assist, all on this machine
  with Vulkan: requests were heard word for word. The voice's first sound came about 1.5 s after the last word, and the
  request was sent about 2 s after it. A reply that began while the user spoke again was stopped 0.2 s into its sound.
- The script took no voice for one unless the sound came in whole blocks of 80 ms, which a browser does not send. It now
  makes blocks of what comes.
- The voice said twice that it looks into a request. Now it says so once.
- It marked "stop please, how many legs does a spider have?" as a stop alone. More than six words are a new request.
- Not tried: a person at a loudspeaker and a microphone, so the browser's echo canceling is untested.

**LC4, decided and tried**

- The model does not hear all directors at once, as planned: a small model cannot be relied on to stay out of what people say
  to each other, or to know who asked. The assistant's name, heard through the captions, opens a conversation with that one
  person, who needs no name until 20 s of quiet (`calls/assist@follow-seconds`).
- Talking over a running request: a barge stops the speech only. A correction or "stop" stops the run, and its end is not told.
- In Chrome with recordings, alone in a call, on this machine with Vulkan: the first word came 2 to 3 s after the request by
  name. A request for the user's tasks was answered after 40 s, with the chat model loading. A follow-up with no name was
  answered within 2 s, and a voice over a reply stopped it.
- Once, with a large build running beside it, the live model stalled over 12 s while the chat model loaded, and the
  conversation ended. It now ends only when it is that far behind twice in a row, or over 30 s.
- "Stop, never mind" stopped the run once. Another time the 4B said "Okay, stopping" and did not ask for it, so the answer
  was told after all. It also answered a follow-up from the answer before, wrongly, and then told the agent's.
- TinyASR once lost the name at the start ("Pip, how many tasks", heard without it), and nothing was opened. A larger model for
  `transcribe-live` helps where there is room.
- Not tried on real models: two directors in one call, a phone, an edge node.

**LC5, measured**

- Qwen3.5's layers are `ec.ml.nn.DeltaLayer` and options of `nn.DecoderLayer`, chosen by `lib/transformer.js` from the
  config. A tiny random model gives transformers' logits within 0.0002.
- Over 300 tokens of text the real 9B at 8 bits is 0.06 from transformers at f32 on average, where transformers itself at
  bf16 is 0.025 away. At 4 bits it is 0.49 away. Leaving the small `in_proj_a` and `in_proj_b` unquantized changed nothing.
- Against the makers' code (at bf16, as f32 does not fit here) it writes the same for 56 steps, up to two words 0.49 apart.
  In the second recording 48 steps, up to 0.25.
- A step takes 20 ms on the 5070 Ti with CUDA, also at the end of a full conversation, and 21 to 26 ms with Vulkan.
- In calls (Chrome, recordings) it answered small talk and follow-ups well. In two calls the answer still came after
  "Stop, never mind", once after it had said "I'll stop there". So a plain "stop" in the captions now stops the run whatever
  the voice makes of it, which worked in the one call tried since. The drawer does not
  have that rule: there the captions are optional, and the Stop button is beside it.
- There are also a 1.7B and a 0.6B of the same make, for a smaller GPU. The script takes them; they are not in the catalog.

**MO1, measured**

- The mixers, the attention and the experts are Qwen4's. What differs: an ordinary residual with a norm, no n-gram table,
  no sparse attention, no drafting block. So it has Qwen4's placement, contexts, batching and room for other models.
- The makers' Q4_K_M (21.2 GB) against transformers with the same weights at f32, over 86 tokens: 0.02 off on average with
  Vulkan, the first choice the same at each. With CUDA 0.11 and on the CPU 0.15, the first choice the same at 81, since
  those round what goes into a product to 8 bits, as llama.cpp does.
- Over the two 16 GB cards it is all on GPUs: 6.3 ms a token with CUDA and 6.6 with Vulkan, a prompt of 1024 in 0.2 to 0.3 s.
  On the 5070 Ti alone, 12 layers' experts in RAM, 8.8 ms and 0.4 s. On the CPU alone 46 ms and 3 s.
- It loads in 9 s. As a chat model it answered, went on from its kept context and called a tool in Qwen's format.

**MO2, measured**

- The two encoders are scripts on `ec.ml`, checked against the makers' code on their weights: at full precision the same to
  0.00001, on CUDA, Vulkan and the CPU. At half precision, as a GPU has them, the least alike of 700 tokens is 0.996 of the same
  direction, in half the memory and 1.6 times as fast.
- How 14 shapes of picture are cut, and where each token lies on the canvas they share, is the makers' to the token.
- The engine takes tokens with positions of their own now (`Layout::Placed`), so a picture with its marks, or a sound, is one
  image of a conversation: kept, parked and told apart from another as Qwen4's images are.
- It copied a page of text without a mistake, wrote down a recording with "Phileas" and "Saville Row" right, answered a
  question that was only spoken, told what happens in a video from 9 frames, and called a tool with a number read off a picture.
- It is not measured on the evaluation tasks for agents, nor against Glimmer and Qwen4 for what it reads.

**MO3, measured**

- Its voice is a script on `ec.ml` too, checked against the makers' code: the speech tokens equal on CUDA, Vulkan and the CPU, and
  the mel at most 0.00001 off on CUDA and 0.001 on Vulkan. At half precision, as a GPU has it, it is 0.002 off on average and
  0.01 at most.
- Its makers' example of a camera (say how many spectators there are whenever they are shown) goes as they have it.
- In the drawer, with a camera: it told what it saw, handed on a question about orders, told a story, stopped when asked to,
  and told what the agent came back with (which organization's orders?). The agent ran on the same loaded model. A chat beside a conversation changes nothing of either.
- It once told a made-up number while the agent was still looking. How that is held off is in
  [Built-In-Models](../docs/ai/Built-In-Models.md#live-conversation).
- A correction that only says to stop ("Stop the story.") counts as a stop. So a short request to stop something in the
  applications ("Stop the shipment") is taken for one too, and has to be said another way.
- Not tried: a real loudspeaker, microphone and camera, and Chinese.

**VI1 and VI2, measured**

- The helper gives 8 frames of a two-hour film in 1080p (9.7 GB) in 0.1 s, 32 in 1.7 s, and 16 of a part of 30 s in 0.4 s. A film
  with one keyframe, which cannot be sought, takes up to 0.6 s for 5 minutes. A frame is some 18 KB.
- MiniCPM-o in the drawer, of a test film of 48 s with a subtitle file: it told of the skier, read the sign at the end and
  quoted what was said with its times.
- An agent's read tool writes nothing, so what the helper says of a film is kept, and the subtitles inside it are taken out,
  as the user sends the film. Such subtitles of a long film may not be there yet at the first question.
- Not tried: a film of somebody's own, and an outside model.
- VI3: 39 s of speech in the sound of a film were written down by TinyASR in 3 s with the start of the model, each sentence
  right and with its time.
- The sound of a film (`ModelRequest.sounds`): how it is laid out decides what MiniCPM-o hears. With a system prompt of 20,000
  characters and its usual sampling, the two sentences spoken in a film of 48 seconds were given word for word in 5 of 5 answers
  with the sound alone, in 1 of 5 with all sounds after the pictures, in 12 of 13 with both in the order of time, and in 8 of 8
  with a line after them that asks for what is heard and not what the pictures suggest. With that line a sound read after the
  pictures was right in 8 of 8, without it in 2 of 5. Pieces of 30, 15, 10 and 6 seconds were heard alike; 10 was taken for its
  times. In the drawer, 4 of 6 answers were wholly right, about that film and the end of one of 6 minutes. One gave a sentence of
  the two, and one said that it could not listen, and did not try.

**Steps**

| | Work | State |
|---|---|---|
| LC1 | The 4B offline, on `ec.ml`: the encoder, projector, fusion, stop head and frame loop, checked against the makers' code on a recording | done (2026-12-30): `ml/amphionlive.js`, with a voice detector and quantizing left to LC2 |
| LC2 | A `live` mode: a session that takes sound at any time and sends events at any time, in the engine, the protocol, the helper and `LocalEngine`; the catalog entry, the `live` binding, its place in memory beside the others. The time of each step, and falling behind, in its status. A voice detector (Silero's), as loudness alone takes noise for speech. The language model held at 8 or 4 bits on a GPU: the release is bf16, 8 GB, and quantizing at load is for a CPU only | done (2026-12-30): `crates/moqui-llm/src/local/live.rs`, the catalog's `amphionlive-1.0-4b`; how it works is in [Built-In-Models](../docs/ai/Built-In-Models.md#live-conversation) |
| LC3 | Talking in the Assist drawer: sound both ways between page and server, `ask_assist`, captions of both sides, the browser's echo canceling, one conversation a person, a limit for each server | done (2026-12-30): `crates/moqui-llm/src/assist/live.rs`, `GET /assist/live`, `WebrootAssistLive.js`; how it works is in [Assist](../docs/ai/Assist.md#talking) |
| LC4 | Assist in a call through the live model, in place of the chain where the host picks it: it hears the leg of the director who called it, and its words become captions | done (2026-12-30): `crates/moqui-llm/src/call_live.rs`, `rtc/worker/talking.rs`; how it works is in [Assist](../docs/ai/Assist.md#talking-in-a-call) |
| LC5 | The 9B: Qwen3.5's layers. MiniCPM-o's language model needs the same | done (2026-12-30): `crates/moqui-ml/src/ops/delta_layer.rs`, the catalog's `amphionlive-1.0-9b` |
| LC6 | Their Talker, if Qwen3-TTS starts too late | open |
| VI1 | The media helper gives the frames of a file at chosen times, small JPEGs, and the sound beside them (protocol 6). `pcm` gives the sound already | done (2026-12-30): command `frames`, a part of a sound by `pcm`, and `MediaServices.get#VideoFrames`; how it works is in [Media-Helper](../docs/interfaces/Media-Helper.md#frames-for-a-model) |
| VI2 | A video as a part of a message, for any model that sees pictures: frames with their times, and the transcript. A long file is sampled evenly, and a tool looks closer at a part of it. In Drive's files, and one item at a time in HOME's Media | done (2026-12-30, its sound 2026-12-31): a video of Files or HOME's Media is read by `document_read` as pictures and what is said, for any model that sees ([Assist](../docs/ai/Assist.md#reading-documents)). A built-in model that hears (the setting `hears`) has the sound of a part of up to 5 minutes too, by `MediaServices.get#SoundPart` and the view `sound` |
| VI3 | Transcribing a video in HOME's Media, as Files does | done (2026-12-31): **Write down what is said** on a video's page, the same job with `mediaItemId`; Assist reads its words with the pictures |
| MO1 | MiniCPM-o 5.5's language model, from the makers' GGUF | done (2026-12-30): Qwen4's engine runs it (`crates/moqui-ml/src/ops/qwen4/arch.rs`), and `ml/qwen4.js` chats with it; no catalog entry until MO2 |
| MO2 | Its vision and hearing: pictures, sound, and a video's frames with its sound | done (2026-12-30): `ml/minicpm_o.js` and `ml/lib/minicpm_o.js`, the catalog's `minicpm-o-5.5-q4_k_m`; how it works is in [Built-In-Models](../docs/ai/Built-In-Models.md#a-model-that-hears-too). Pictures reach it from the whole server, sound only through a helper's own API: a sound or a video in a message of the server is VI2 |
| MO3 | Its voice, and live sessions with pictures, in the drawer first | done (2026-12-30): `ml/lib/minicpm_voice.js` and `minicpm_live.js`; a chat model holds conversations beside its chats ([Built-In-Models](../docs/ai/Built-In-Models.md#live-conversation)); the drawer shows it a camera or the screen ([Assist](../docs/ai/Assist.md#talking)). In calls it talks in the call's voice and sees nothing |
| VI4 | Video in calls: about a picture a second of a camera or a shared screen to the live model | done 2026-12-31 from the page of who is shown: the switches, the notice, each person's no; tried in calls with MiniCPM-o. A source on the server is open |

VI1 to VI3 do not need MiniCPM-o and can go beside the LC steps. A model that sees pictures gets a video's frames as
pictures; only MiniCPM-o takes sound with them.

**To settle before the step they are in**

- **VI4, decided by the user on 2026-12-31.** It changes a rule: Assist's look at a shared screen is one picture for one
  request, "never a watch" ([Assist](../docs/ai/Assist.md#a-shared-screen)), and that look stays as it is.
  - Turning it on: a switch of its own in each call, off by default, which a host turns on apart from Assist's listening.
    Everyone in the call sees a notice for as long as it lasts.
  - Consent: each person may say no for their own camera and share, and no host can undo that.
  - What is watched: the shared screen while there is one, else the camera of whoever speaks. About one picture a second in all.
  - Where the pictures come from: the sender's own page now, which leaves out guests and phones. The interface is made so that the
    server can be a second source later. No C library may be linked, so a decoder there would be a new job of the media helper.
- **VI4, how it is built.**
  - *Switches.* `CallCaptions.assistWatchOn`, a host's (`set#CallAssistWatch`), only while Assist talks in the call with a model that
    sees, and off with Assist. `CallParticipant.assistWatchOff`, each person's own no for the call, kept over devices and page loads
    as `assistLookOff` is. The notice is for every leg, guests and later ones too, for as long as the switch is on.
  - *When pictures flow.* Only while a live conversation is open, from `live.began` to `live.ended`: no other time has a use for
    them. The model gets the newest picture and none is kept.
  - *Whose.* The media node chooses: the leg whose screen is on the stage, else the active speaker's camera, and never one that is
    not on the list the server sent of legs that may be watched (signed in, on a web page, no "no" of theirs). It asks that page
    alone (`assistWatch` `from`), and tells it when to rest. A picture from any other leg, or past two a second, is dropped.
  - *The page* holds to its own switch at once. It sends a JPEG of at most 90 KB over the call's socket (`assistPicture`), whose
    frames are bounded at 128 KB already. The node of a leg that is not on the call's own passes it on to that one.
  - *What the live tries found (2026-12-31, MiniCPM-o on this machine).* Making the model ready took its one place for a
    conversation, so who called it by name as it loaded was refused as busy: a conversation now waits for that. The instructions
    sent every question about a shared screen to the agent, which has no pictures: now it is told of the one way that holds as the
    conversation opens, to look itself while it may watch, else to ask the agent. Told of both, it did both. The question is
    spoken before the conversation it opens, and went in before the first picture came, so four of four answers saw nothing: that
    sound now waits for the picture, at most 1.2 s, and eight of eight read the shared invoice itself. Small print was not read
    safely: of five answers with the total (92.85), four said 98.85. A picture is put into the conversation again each second, so
    it was seen whole and small only. Now one of a screen that changed is seen once in slices too, and pages send a screen at up
    to 1600 pixels: the total was right in the next call, and all 12 numbers on the model alone, after changes of the screen too.
    The makers keep one layout for a whole session; mixing the two did no harm that was seen. The time of the voice's own answer
    counted as quiet, which cut long ones off: it counts from the answer's end now. From the opening of a conversation to the
    first picture: under 0.1 s. It said what was on the camera (a skier on a snowy slope), and after the refusal no more pictures
    came while it went on talking.
  - *A second source later.* The bridge takes a picture with its leg and kind, wherever it came from, so a decoder on the server
    would hand it the same.
- **VI2 with an outside model.** The frames leave the server and cost tokens. The number is shown before they are sent,
  and the rules for pictures hold. HOME's stays: nothing goes to a model through a share.
- **What is kept.** The words of a live conversation are kept as an Assist conversation is. The sound is not.

### Larger Qwen4 files

UD-Q6_K_XL (30.5 GB) and Q8_0 (38.2 GB), each with the Q8_0 n-gram table (21.8 GB), from the catalog's pinned
repository. Every type they use has kernels already.

1. Check Q8_0 experts on CUDA (the indexed product and MMQ) against the CPU, and add their layout to the CPU's
   expert-major kernel. UD-Q6_K_XL's experts are all Q6_K, which both have, so it goes first.
2. Measure the row cache of the n-gram table at 136 bytes a row (IQ4_NL's are 72). The Q5_1 table goes with
   UD-Q5_K_XL.
3. Add the catalog entries to Qwen4's group, so that the Set up page offers them by what fits.
4. On the 48 GB machine: `agrees_on_gpu` and `long_context_on_gpu`, a 512-token prompt and decode, and the Assist
   evaluation beside UD-Q4_K_XL's.
5. Keep an entry only where it does better than UD-Q4_K_XL on the evaluation.

### Where speed work resumes

After 0.1.0, as the kernels take only fixes until then. Compare full logits and replay recorded Assist requests for each
change; the commands are in the archived plans.

| Model | Now, against llama.cpp on the same cards (Vulkan, tokens a second) | Next |
|---|---|---|
| Qwen4 GSQ-RCO IQ3_S | 512-token prompt 5,087 against 4,816 on one 5070 Ti; decode 104 | The IQ3_S products are the largest cost, then Gated DeltaNet, on varied routes ([Vulkan-Qwen4](archive/Vulkan-Qwen4.md#throughput-at-512-tokens)) |
| Glimmer IQ3_XXS | 512-token prompt 1,362 against 1,804; decode 41; with drafts on two cards 41 after 512 tokens and 132 after 2,560 | llama.cpp adds up in FP16, which changes the logits. A gain has to come from the products themselves ([Vulkan-Glimmer](archive/Vulkan-Glimmer.md#next-experiments-1)) |
| Glimmer INT4, two cards | 512-token prompt 1,447 against 1,603; 2,560 tokens 1,749 against 1,535; decode 34, and 98 with drafts | Idle time of each card at the first and last rows ([Vulkan-Glimmer](archive/Vulkan-Glimmer.md#next-experiments)) |
| NemoChonk Q3_K, two cards and the CPU | 512-token prompt 530 against 486; decode 41.4 against 42.3 | The wait on the second card; drafts on real conversations ([NemoChonk](archive/NemoChonk.md#where-to-resume)) |

### The archived plans

[Qwen4-Local](archive/Qwen4-Local.md), [Qwen4-Metal](archive/Qwen4-Metal.md), [Vulkan-Qwen4](archive/Vulkan-Qwen4.md),
[Glimmer-Validation](archive/Glimmer-Validation.md), [Vulkan-Glimmer](archive/Vulkan-Glimmer.md),
[NemoChonk](archive/NemoChonk.md), [Candle-Vulkan](archive/Candle-Vulkan.md), [Candle-Upstream](archive/Candle-Upstream.md),
[ML-Helper-Validation](archive/ML-Helper-Validation.md) and [Image-Generation](archive/Image-Generation.md), with the earlier
[ML-Helper](archive/ML-Helper.md) and [Machine-Learning](archive/Machine-Learning.md). Speech ideas, the training strategy and
Inkling are in [Future-Plans](Future-Plans.md#machine-learning); checks on other machines in [Testing-Needed](Testing-Needed.md).
